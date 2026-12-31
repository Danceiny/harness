//! Validate the original task's next revision away from its working tree. The
//! only input from the member is a commit id, never a command, URL or ref name.
use crate::{
    bail,
    evidence::{self, CommandSpec},
    leases,
    paths::{self, Project},
    tasks::{self, Task},
    team,
    util::{self, Result},
};
use std::os::unix::fs::DirBuilderExt;
use std::path::Path;
use std::time::Duration;

fn git(root: &Path, args: &[&str]) -> Result<String> {
    let options = [
        "-c",
        "core.hooksPath=/dev/null",
        "-c",
        "rerere.enabled=false",
        "-c",
        "merge.autoStash=false",
    ];
    let (code, out, _) = util::git_timed(
        root,
        &[&options[..], args].concat(),
        Duration::from_secs(120),
        &[
            ("GIT_TERMINAL_PROMPT".into(), "0".into()),
            ("GIT_NO_REPLACE_OBJECTS".into(), "1".into()),
        ],
    );
    if code != 0 {
        // A remote's error can contain credentials or text from another host.
        bail!(
            "team: git {} failed in the local update (exit {code})",
            args[0]
        );
    }
    Ok(out)
}

fn clean_head(task: &Task, root: &Path) -> Result<String> {
    if task.state != "blocked"
        || tasks::load(&task.id)? != *task
        || tasks::focused_in(root).is_some_and(|t| t.id != task.id && t.state == "active")
        || !root.is_absolute()
        || util::git_toplevel(root).as_deref() != Some(root)
        || task.branch.is_empty()
        || git(root, &["symbolic-ref", "--short", "HEAD"])? != task.branch
    {
        bail!("team: task, checkout or branch changed, or another task is active");
    }
    let dir = git(root, &["rev-parse", "--absolute-git-dir"])?;
    for marker in [
        "MERGE_HEAD",
        "CHERRY_PICK_HEAD",
        "REVERT_HEAD",
        "rebase-apply",
        "rebase-merge",
        "sequencer",
        "BISECT_START",
    ] {
        if Path::new(&dir).join(marker).try_exists()? {
            bail!("team: finish the current git operation before applying the fix");
        }
    }
    if !git(
        root,
        &[
            "status",
            "--porcelain=v1",
            "--untracked-files=all",
            "--ignore-submodules=none",
        ],
    )?
    .is_empty()
    {
        bail!("team: local changes in the original checkout; preserve them before resuming");
    }
    git(root, &["rev-parse", "--verify", "HEAD"])
}

fn candidate(tree: &Path, before: &str, fix: &str) -> Result<String> {
    if fix.is_empty() {
        return Ok(before.into());
    }
    // FETCH_HEAD belongs to the isolated worktree. Fetch only the default
    // branch, without refreshing the user's tags or remote tracking branches.
    git(
        tree,
        &[
            "fetch",
            "--no-tags",
            "--no-recurse-submodules",
            "--refmap=",
            "origin",
            "HEAD",
        ],
    )?;
    let tip = git(tree, &["rev-parse", "--verify", "FETCH_HEAD^{commit}"])?;
    if git(tree, &["cat-file", "-t", fix])? != "commit"
        || git(tree, &["merge-base", "--is-ancestor", fix, &tip]).is_err()
    {
        bail!("team: the reported fix is not on origin's default branch");
    }
    if git(tree, &["merge-base", "--is-ancestor", fix, before]).is_ok() {
        return Ok(before.into());
    }
    if git(
        tree,
        &["merge", "--ff", "--no-edit", "--no-autostash", &tip],
    )
    .is_err()
    {
        let conflicts = git(tree, &["diff", "--name-only", "--diff-filter=U"])?;
        if conflicts.is_empty() {
            bail!("team: could not merge origin's default branch in the temporary worktree");
        }
        bail!(
            "team: resolve merge conflicts in {}",
            util::one_line(&conflicts, 240)
        );
    }
    let merged = git(tree, &["rev-parse", "--verify", "HEAD"])?;
    git(tree, &["merge-base", "--is-ancestor", &tip, &merged])?;
    git(tree, &["merge-base", "--is-ancestor", before, &merged])?;
    Ok(merged)
}

pub(super) fn apply(
    task: &Task,
    commit: &str,
    check: &str,
    still_valid: impl Fn() -> bool,
) -> Result<String> {
    if check.trim().is_empty() {
        bail!("team: configure a local check for the original obstacle");
    }
    if !commit.is_empty()
        && (!matches!(commit.len(), 40 | 64) || !commit.bytes().all(|b| b.is_ascii_hexdigit()))
    {
        bail!("team: expected a full fix commit id");
    }
    if !still_valid() {
        bail!("team: the original request is no longer current");
    }
    let root = Path::new(&task.root);
    let project = Project::new(root);
    let checkout = paths::checkout(root);
    let before = clean_head(task, root)?;
    if !commit.is_empty() && commit.len() != before.len() {
        bail!("team: fix commit id does not match the repository format");
    }
    let origin = || {
        if commit.is_empty() {
            Ok(String::new())
        } else {
            git(root, &["config", "--local", "--get", "remote.origin.url"])
        }
    };
    let remote = origin()?;
    if !commit.is_empty() && remote.is_empty() {
        bail!("team: configure origin before applying the fix");
    }
    let base = paths::home().join("scratch");
    team::private_dir(&base)?;
    let tree = base.join(format!("team-update-{}", util::random_hex(12)?));
    let name = tree
        .to_str()
        .ok_or_else(|| team::failed("invalid scratch path"))?;
    // Reserve a new private directory. Never lease or force-remove a
    // pre-existing checkout if adding the detached worktree was refused.
    std::fs::DirBuilder::new().mode(0o700).create(&tree)?;
    let lease = leases::add(
        Some(&project),
        "worktree",
        name,
        "1h",
        &task.id,
        "",
        "team: verify a proposed repair",
    )
    .inspect_err(|_| {
        let _ = std::fs::remove_dir(&tree);
    })?;
    if let Err(error) = git(root, &["worktree", "add", "--detach", name, &before]) {
        let _ = std::fs::remove_dir(&tree);
        if !tree.try_exists()? {
            leases::release(&lease.id, Some(&project))?;
        }
        return Err(error);
    }
    let result = (|| -> Result<(String, String)> {
        let tested = candidate(&tree, &before, commit)?;
        if !still_valid() {
            bail!("team: request changed before the local check");
        }
        let receipt = evidence::run_recorded_env(
            &Project::named(&tree, project.id()),
            &CommandSpec::Shell(check.to_owned()),
            "team-update",
            &task.id,
            Some(900.0),
            &[],
            false,
            Some(&tree),
            &[("GIT_TERMINAL_PROMPT".into(), "0".into())],
        )?;
        if receipt.exit_code != 0
            || receipt.timed_out
            || receipt.pipeline
            || receipt.head != tested
            || git(&tree, &["diff", "--quiet", "HEAD", "--"]).is_err()
        {
            bail!(
                "team: local verification failed or changed the candidate ({})",
                receipt.id
            );
        }
        Ok((tested, receipt.id))
    })();
    // Only our private detached tree may contain conflict stages or test
    // output. Never reset, stash, clean or force checkout the user's work.
    if tree.try_exists()? {
        git(root, &["worktree", "remove", "--force", name])?;
    }
    leases::release(&lease.id, Some(&project))?;
    let (tested, proof) = result?;
    // A pause, cancellation or task move must not race the final read and
    // update. Use the same file lock as tasks::save_touch, only for this step.
    let _record = util::locked(
        &tasks::task_dir(&task.id).join(tasks::TASK_FILE),
        util::LOCK_TIMEOUT,
    )?;
    if !still_valid()
        || paths::checkout(root) != checkout
        || origin()? != remote
        || clean_head(task, root)? != before
    {
        bail!("team: original request, checkout or HEAD changed during verification ({proof})");
    }
    if tested != before {
        git(
            root,
            &[
                "merge",
                "--ff-only",
                "--no-autostash",
                "--no-overwrite-ignore",
                &tested,
            ],
        )?;
    }
    if git(root, &["rev-parse", "--verify", "HEAD"])? != tested {
        bail!("team: could not confirm the verified revision in the original checkout ({proof})");
    }
    Ok(format!("Verified {before} -> {tested} ({proof})"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil;
    use std::{cell::Cell, fs, path::PathBuf};

    struct Case {
        _home: testutil::Home,
        origin: PathBuf,
        repo: PathBuf,
        task: Task,
    }

    fn change(at: &Path, file: &str, text: &str) -> String {
        fs::write(at.join(file), text).unwrap();
        git(at, &["add", file]).unwrap();
        git(at, &["commit", "-qm", text]).unwrap();
        util::git_head(at)
    }

    impl Case {
        fn new() -> Self {
            let mut home = testutil::Home::new("team-update-");
            home.set_more("HARNESS_PROJECT", "");
            let origin = home.dir.path().join("origin");
            let repo = home.dir.path().join("project");
            testutil::repository(&origin);
            git(&origin, &["clone", "-q", ".", repo.to_str().unwrap()]).unwrap();
            for dir in [&repo, &origin] {
                git(dir, &["config", "user.name", "test"]).unwrap();
                git(dir, &["config", "user.email", "team@example.invalid"]).unwrap();
            }
            git(&repo, &["checkout", "-qb", "feat/order"]).unwrap();
            let mut task = tasks::create(
                &repo,
                None,
                "Order",
                "Use the dependency",
                "3h",
                None,
                true,
                &["retry passed"],
                &[],
                &[],
                Some(true),
            )
            .unwrap();
            tasks::block_with_evidence(
                &mut task,
                "no read access",
                "dependency",
                "verify",
                &["retried".into()],
                "owner only",
            )
            .unwrap();
            Self {
                _home: home,
                origin,
                repo,
                task,
            }
        }

        fn clean(&self, head: &str) {
            assert_eq!(util::git_head(&self.repo), head);
            assert_eq!(util::git_branch(&self.repo), "feat/order");
            assert_eq!(
                git(&self.repo, &["worktree", "list", "--porcelain"])
                    .unwrap()
                    .matches("worktree ")
                    .count(),
                1
            );
            assert_eq!(tasks::load(&self.task.id).unwrap(), self.task);
        }
    }

    #[test]
    fn verifies_the_fix_and_fast_forwards_only_the_original_local_branch() {
        let c = Case::new();
        let start = util::git_head(&c.repo);
        let fix = change(&c.origin, "dependency", "fixed");
        assert!(apply(&c.task, &fix, "false", || true).is_err());
        c.clean(&start);
        let proof = apply(
            &c.task,
            &fix,
            "test -f dependency && test -z \"$(git branch --show-current)\"",
            || true,
        )
        .unwrap();
        assert!(proof.contains(&start) && proof.contains(&fix) && proof.contains("E-"));
        c.clean(&fix);
        let next = change(&c.origin, "later", "unrelated");
        apply(&c.task, &fix, "test ! -f later", || true).unwrap();
        c.clean(&fix);
        assert_eq!(util::git_head(&c.origin), next);
        git(&c.repo, &["remote", "remove", "origin"]).unwrap();
        apply(&c.task, "", "test -f dependency", || true).unwrap();
        c.clean(&fix);
    }

    #[test]
    fn a_diverged_task_keeps_both_parents_without_publishing_the_merge() {
        let c = Case::new();
        let own = change(&c.repo, "order", "local");
        let fix = change(&c.origin, "dependency", "fixed");
        apply(&c.task, &fix, "test -f dependency && test -f order", || {
            true
        })
        .unwrap();
        let result = util::git_head(&c.repo);
        assert_eq!(
            git(&c.repo, &["show", "-s", "--format=%P", "HEAD"]).unwrap(),
            format!("{own} {fix}")
        );
        c.clean(&result);
        assert_eq!(util::git_head(&c.origin), fix);
        assert_eq!(
            git(&c.origin, &["branch", "--list", "feat/order"]).unwrap(),
            ""
        );
    }

    #[test]
    fn conflict_or_untrusted_revision_never_runs_a_check_or_changes_local_work() {
        let c = Case::new();
        let own = change(&c.repo, "dependency", "local");
        let fix = change(&c.origin, "dependency", "remote");
        let error = apply(&c.task, &fix, "true", || true).unwrap_err();
        assert!(error.message.contains("dependency"), "{error}");
        for invalid in [&own[..], "--help", "origin/main", "HEAD"] {
            assert!(apply(&c.task, invalid, "true", || true).is_err());
        }
        assert!(apply(&c.task, "", "  ", || true).is_err());
        assert_eq!(
            fs::read_to_string(c.repo.join("dependency")).unwrap(),
            "local"
        );
        c.clean(&own);
    }

    #[test]
    fn cancellation_and_concurrent_local_edits_prevent_installing_a_verified_commit() {
        let c = Case::new();
        let before = util::git_head(&c.repo);
        let fix = change(&c.origin, "dependency", "fixed");
        let calls = Cell::new(0);
        assert!(apply(&c.task, &fix, "true", || {
            calls.set(calls.get() + 1);
            calls.get() < 3
        })
        .is_err());
        assert_eq!(calls.get(), 3);
        c.clean(&before);
        let edit = c.repo.join("dependency");
        let check = format!(
            "echo mine > {}",
            crate::shell::quote(edit.to_str().unwrap())
        );
        assert!(apply(&c.task, &fix, &check, || true).is_err());
        assert_eq!(fs::read_to_string(edit).unwrap(), "mine\n");
        c.clean(&before);
    }
}

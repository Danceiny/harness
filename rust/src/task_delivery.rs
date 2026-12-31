//! Closing a task checks the agreed delivery. It never publishes, contacts a server,
//! changes the index, or relaxes the separate pre-push gate.
use crate::{
    bail, contract, evidence,
    paths::Project,
    tasks::{Baseline, Task},
    util::{self, Result},
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{fs, path::Path};

const KEY: &str = "git_delivery";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "lowercase", deny_unknown_fields)]
pub enum Policy {
    Patch {
        patch: String,
    },
    Commit {},
    Branch {
        remote: String,
        branch: String,
    },
    Pr {
        remote: String,
        branch: String,
        pr: String,
    },
}

impl Policy {
    pub(crate) fn local(&self) -> bool {
        matches!(self, Self::Patch { .. } | Self::Commit {})
    }

    pub(crate) fn terms(&self) -> Value {
        // A contract is portable. Do not copy a private absolute filename into it.
        match self {
            Self::Patch { patch } => json!({"mode":"patch","path_digest":util::digest(patch, 64)}),
            _ => json!(self),
        }
    }

    pub(crate) fn validate(&self) -> Result<()> {
        let name = |s: &str| {
            !s.is_empty()
                && s.len() <= 255
                && !s.starts_with(['-', '.', '/'])
                && !s.ends_with(['.', '/'])
                && !s.contains("..")
                && !s.contains("//")
                && s.split('/')
                    .all(|part| !part.starts_with('.') && !part.ends_with(".lock"))
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_./".contains(&b))
        };
        match self {
            Self::Commit {} => (),
            Self::Patch { patch } => {
                if !Path::new(patch).is_absolute() || patch.chars().any(char::is_control) {
                    bail!("[git_delivery] patch needs the absolute path of a file outside the checkout");
                }
            }
            Self::Branch { remote, branch } | Self::Pr { remote, branch, .. } => {
                if !name(remote) || remote.contains('/') || !name(branch) || branch == "HEAD" {
                    bail!("[git_delivery] specify a remote name and a short branch name");
                }
                if let Self::Pr { pr, .. } = self {
                    let parts: Vec<_> = pr
                        .strip_prefix("https://")
                        .unwrap_or_default()
                        .split('/')
                        .collect();
                    if !matches!(parts.as_slice(), [host, owner, repo, "pull", number]
                        if host.contains('.') && name(host) && name(owner) && name(repo)
                        && number.parse::<u64>().is_ok_and(|n| n > 0))
                    {
                        bail!("[git_delivery] pr needs the exact HTTPS pull request URL");
                    }
                }
            }
        }
        Ok(())
    }
}

/// Only adding a remote obligation to the default can take effect without approval.
/// Include the exact targets in the decision's fingerprint, not just the two modes.
pub(crate) fn change(old: &Value, new: &Value) -> Option<String> {
    let (before, after) = (&old[KEY], &new[KEY]);
    if before == after
        || (before.is_null() && matches!(after["mode"].as_str(), Some("branch" | "pr")))
    {
        return None;
    }
    Some(format!("Git delivery requirement {before} -> {after}"))
}

type Item = (bool, String, String);

#[derive(Default)]
pub(crate) struct Verdict {
    pub source: String,
    pub committed: Option<Item>,
    pub pushed: Option<Item>,
}

fn item(ok: bool, why: &str, detail: impl Into<String>) -> Option<Item> {
    Some((ok, why.into(), detail.into()))
}

fn blocked(reason: &str, detail: &str) -> Verdict {
    Verdict {
        source: "git_delivery".into(),
        committed: item(false, reason, detail),
        pushed: item(false, reason, detail),
    }
}

fn endpoint(repo: &Path, remote: &str) -> Option<String> {
    let (code, url, _) = util::git_ask(repo, &["remote", "get-url", "--all", remote]);
    (code == 0 && !url.is_empty() && url.lines().count() == 1).then_some(url)
}

fn has_remote(repo: &Path) -> Option<bool> {
    let (code, names, _) = util::git_ask(repo, &["remote"]);
    (code == 0).then_some(!names.trim().is_empty())
}

/// This is called only when taking the original baseline. Do not reconstruct it on resume.
pub(crate) fn capture(repo: &Path, baseline: &mut Baseline) {
    if baseline.rest.contains_key(KEY) {
        return;
    }
    let project = Project::new(repo);
    let terms = contract::in_force(&project);
    let url = terms[KEY]["remote"]
        .as_str()
        .and_then(|name| endpoint(repo, name));
    baseline.rest.insert(
        KEY.into(),
        json!({
            "policy": terms[KEY], "had_remote": has_remote(repo),
            "endpoint": url.map(|s| util::digest(&s, 64)),
        }),
    );
}

/// Caller already established this task has work in this repository. None delegates
/// to the ordinary check, including the project's approved disabled items.
pub(crate) fn check(
    repo: &Path,
    baseline: Option<&Baseline>,
    task: &Task,
    owned_dirty: &[String],
) -> Verdict {
    let project = Project::new(repo);
    let Ok(cfg) = project.config() else {
        return blocked(
            "delivery_unreadable",
            "Repair the unreadable project delivery contract.",
        );
    };
    let initial = baseline.and_then(|b| b.rest.get(KEY));
    let policy = cfg.git_delivery.as_ref();
    let terms = policy.map(Policy::terms).unwrap_or(Value::Null);
    if initial.is_some_and(|s| !s["policy"].is_null() && s["policy"] != terms)
        || contract::in_force(&project)[KEY] != terms
    {
        return blocked(
            "delivery_conflict",
            "The delivery agreement changed or is not approved. Reconcile it with the owner.",
        );
    }
    let mut verdict = Verdict::default();
    match policy {
        None => {
            verdict.pushed = match has_remote(repo) {
                None => item(false, "remote_unreadable", "Cannot read Git remotes. Check repository access."),
                Some(false) if initial.is_some_and(|s| s["had_remote"] != false) =>
                    item(false, "remote_removed", "No remote remains and its original absence cannot be established. Check the delivery agreement."),
                _ => None,
            };
        }
        Some(p @ (Policy::Patch { .. } | Policy::Commit {})) => {
            if !initial.is_some_and(|s| s["policy"] == terms) {
                return blocked(
                    "delivery_conflict",
                    "A local delivery exception must be accepted before starting this task.",
                );
            }
            verdict.pushed = item(
                true,
                "local_delivery",
                "The agreed local delivery does not require publication.",
            );
            if let Policy::Patch { patch } = p {
                verdict.source = "git_delivery.patch".into();
                verdict.committed = if baseline
                    .is_some_and(|b| patch_matches(repo, b, owned_dirty, Path::new(patch)))
                {
                    item(
                        true,
                        "patch_delivered",
                        "The agreed patch matches this task's changes. No commit is required.",
                    )
                } else {
                    item(false, "patch_mismatch", "The agreed patch is absent or differs from the complete task change. Check its base and contents.")
                };
            } else {
                verdict.source = "git_delivery.commit".into();
                let head = util::git_head(repo);
                if owned_dirty.is_empty()
                    && (head.is_empty() || baseline.is_none_or(|b| b.head == head))
                {
                    verdict.committed = item(
                        false,
                        "commit_missing",
                        "No new commit for the agreed local delivery. Check the task's change.",
                    );
                }
            }
        }
        Some(p @ (Policy::Branch { remote, branch } | Policy::Pr { remote, branch, .. })) => {
            verdict.source = format!(
                "git_delivery.{} {remote}/{branch}",
                terms["mode"].as_str().unwrap_or_default()
            );
            let head = util::git_head(repo);
            verdict.pushed = if head.is_empty() || !owned_dirty.is_empty() {
                item(false, "commit_missing", "The task's complete change needs a commit before remote delivery can be confirmed.")
            } else if let Some(url) = endpoint(repo, remote) {
                if initial.is_none_or(|s| s["endpoint"] != util::digest(&url, 64)) {
                    item(false, "remote_changed", "The agreed repository could not be matched to its initial remote. Check the target with the owner.")
                } else {
                    let receipt = readback(&project, task, &url, remote, branch, &head);
                    match p {
                        Policy::Pr { pr, .. }
                            if receipt.0
                                && !task.outputs.values().any(|out| {
                                    out.url == *pr
                                        && out.read_back
                                        && out.revision == crate::remote::revision(&head)
                                }) =>
                        {
                            item(
                                false,
                                "pr_readback_missing",
                                "The agreed pull request needs a readback matching this commit.",
                            )
                        }
                        _ => Some(receipt),
                    }
                }
            } else {
                item(false, "remote_missing", "The agreed Git remote is missing or unreadable. Check its configuration and permissions.")
            };
        }
    }
    verdict
}

/// Compare the final task change against the original commit, not just the work left
/// over after its most recent commit. Exclude untouched pre-existing files.
fn patch_matches(repo: &Path, baseline: &Baseline, dirty: &[String], path: &Path) -> bool {
    let Ok(path) = path.canonicalize() else {
        return false;
    };
    if path.starts_with(util::realpath(repo)) || !path.is_file() || baseline.head.is_empty() {
        return false;
    }
    let head = util::git_head(repo);
    if head.is_empty() {
        return false;
    }
    let Some(mut paths) = util::git_files_between(repo, &baseline.head, &head) else {
        return false;
    };
    let Some(status) = util::git_status(repo) else {
        return false;
    };
    // The shared status reader names each rename by its destination. A patch
    // limited to that path would keep the old path in the recipient's tree.
    if status
        .iter()
        .any(|e| e.code.contains('R') && dirty.contains(&e.path))
    {
        let raw = util::git_ask_raw(
            repo,
            &["status", "--porcelain=v1", "-z", "--untracked-files=all"],
        );
        if raw.code != 0 {
            return false;
        }
        let mut fields = raw.out.split(|&b| b == 0);
        for entry in &status {
            if fields.next() != Some(format!("{} {}", entry.code, entry.path).as_bytes()) {
                return false;
            }
            if entry.code.contains(['R', 'C']) {
                let Some(source) = fields.next().and_then(|s| std::str::from_utf8(s).ok()) else {
                    return false;
                };
                if entry.code.contains('R') && dirty.contains(&entry.path) {
                    paths.push(source.to_string());
                }
            }
        }
    }
    paths.extend_from_slice(dirty);
    paths.sort();
    paths.dedup();
    if paths.is_empty() {
        return false;
    }
    let literals: Vec<_> = paths
        .iter()
        .map(|name| format!(":(top,literal){name}"))
        .collect();
    let mut args = vec![
        "diff",
        "--binary",
        "--no-ext-diff",
        "--no-textconv",
        &baseline.head,
        "--",
    ];
    args.extend(literals.iter().map(String::as_str));
    let mut diff = util::git_ask_raw(repo, &args);
    if diff.code != 0 {
        return false;
    }
    // A plain git diff omits entirely new, untracked files. Never approve a partial patch.
    for entry in status {
        if !dirty.contains(&entry.path) {
            continue;
        }
        if entry.code != "??" {
            // Neither an unresolved merge nor two different versions in the
            // index and working tree can be represented by this one patch.
            if !entry.code.contains(' ') {
                return false;
            }
            continue;
        }
        let addition = util::git_ask_raw(
            repo,
            &[
                "diff",
                "--binary",
                "--no-ext-diff",
                "--no-textconv",
                "--no-index",
                "--",
                "/dev/null",
                &entry.path,
            ],
        );
        if addition.code != 1 || addition.out.is_empty() {
            return false;
        }
        diff.out.extend(addition.out);
    }
    !diff.out.is_empty()
        && fs::metadata(&path).is_ok_and(|m| m.len() == diff.out.len() as u64)
        && fs::read(path).is_ok_and(|bytes| bytes == diff.out)
}

fn readback(
    project: &Project,
    task: &Task,
    url: &str,
    remote: &str,
    branch: &str,
    head: &str,
) -> Item {
    let reference = format!("refs/heads/{branch}");
    let local = url.strip_prefix("file://").unwrap_or(url);
    if Path::new(local).is_absolute() || !url.contains(':') {
        let path = project.root.join(local);
        if !path.is_dir() || !(path.join(".git").exists() || path.join("HEAD").is_file()) {
            return (
                false,
                "remote_unreadable".into(),
                "The local remote repository is unavailable. Check the path and access.".into(),
            );
        }
        let (code, found, error) =
            util::git_ask(&path, &["show-ref", "--verify", "--hash", &reference]);
        return match (code, found == head) {
            (0, true) => (
                true,
                "branch_delivered".into(),
                format!("Confirmed {remote}/{branch} at {head}."),
            ),
            _ if permission_denied(&error) => (
                false,
                "remote_permission".into(),
                "The remote refused access. Check read permission.".into(),
            ),
            _ => (
                false,
                "branch_mismatch".into(),
                format!("Cannot confirm {remote}/{branch} at {head}. Check the exact target."),
            ),
        };
    }
    // The gate itself stays offline. Only a sealed task receipt at the project root
    // for this command and this revision can stand in for a network read.
    let command = format!("git ls-remote --exit-code --refs {remote} {reference}");
    let missing = || {
        (
            false,
            "remote_readback_missing".into(),
            format!(
                "Record a fresh branch readback with `harness prove -- {command}` where permitted."
            ),
        )
    };
    let Some(row) = evidence::entries(project, 0, &task.id)
        .into_iter()
        .rev()
        .find(|r| r["command"] == util::one_line(&command, 160))
    else {
        return missing();
    };
    let Ok(meta) = evidence::load_intact(project, row["id"].as_str().unwrap_or("")) else {
        return missing();
    };
    if !meta.sealed
        || meta.task != task.id
        || meta.command != command
        || meta.cwd != "."
        || meta.head != head
        || meta.timed_out
        || !util::parse_iso(&meta.started)
            .is_ok_and(|t| (0..=3600).contains(&(util::now() - t).num_seconds()))
    {
        return (
            false,
            "remote_readback_stale".into(),
            "The remote receipt is stale or mismatched. Record a fresh readback.".into(),
        );
    }
    let log = meta
        .path
        .and_then(|dir| fs::read_to_string(Path::new(&dir).join("output.log")).ok())
        .unwrap_or_default();
    if meta.exit_code != 0 && permission_denied(&log) {
        return (
            false,
            "remote_permission".into(),
            "The remote refused access. Check read permission.".into(),
        );
    }
    if !matches!(meta.exit_code, 0 | 2) {
        return (
            false,
            "remote_unreadable".into(),
            "Cannot read the named remote. Check availability and access.".into(),
        );
    }
    if meta.exit_code != 0 || log.trim() != format!("{head}\t{reference}") {
        return (
            false,
            "branch_mismatch".into(),
            format!("The agreed branch {remote}/{branch} was not confirmed at {head}."),
        );
    }
    (
        true,
        "branch_delivered".into(),
        format!("Remote branch confirmed by {}.", meta.id),
    )
}

fn permission_denied(message: &str) -> bool {
    let message = message.to_ascii_lowercase();
    [
        "permission denied",
        "access denied",
        "authentication failed",
        "403",
    ]
    .iter()
    .any(|s| message.contains(s))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{self, Home};
    use std::path::PathBuf;

    fn git(repo: &Path, args: &[&str]) {
        let (code, _, err) = util::git(repo, args);
        assert_eq!(code, 0, "{args:?}: {err}");
    }

    fn repo(home: &Home) -> PathBuf {
        let root = home.dir.path().join("work");
        testutil::repository(&root);
        fs::create_dir(root.join(".harness")).unwrap();
        git(&root, &["config", "user.name", "Test"]);
        git(&root, &["config", "user.email", "test@example.invalid"]);
        root
    }

    fn declare(root: &Path, policy: &str) -> Project {
        let text = format!("[project]\nid = 'test'\n{policy}\n");
        fs::write(root.join(".harness/project.toml"), text).unwrap();
        Project::new(root)
    }

    fn start(root: &Path) -> Baseline {
        let mut b = Baseline {
            head: util::git_head(root),
            ..Default::default()
        };
        capture(root, &mut b);
        b
    }

    #[test]
    fn local_commit_requires_an_accepted_start_and_a_commit() {
        let home = Home::new("local-commit-");
        let root = repo(&home);
        let p = declare(&root, "[git_delivery]\nmode='commit'");
        assert!(!contract::dispute(&p).is_empty());
        assert!(contract::in_force(&p).get(KEY).is_none());
        let forged = start(&root);
        let task = Task::default();
        let check_with = |base| check(&root, base, &task, &[]);
        assert!(!check_with(Some(&forged)).pushed.unwrap().0);
        contract::accept(&p, "tty").unwrap();
        assert!(!check_with(None).pushed.unwrap().0);
        assert!(!check_with(Some(&forged)).pushed.unwrap().0);
        let approved = start(&root);
        assert_eq!(
            check_with(Some(&approved)).committed.unwrap().1,
            "commit_missing"
        );
        git(&root, &["add", ".harness/project.toml"]);
        git(&root, &["commit", "-qm", "contract"]);
        let verdict = check_with(Some(&approved));
        assert!(verdict.committed.is_none());
        assert_eq!(verdict.pushed.unwrap().1, "local_delivery");
        let p = declare(&root, "[git_delivery]\nmode='patch'\npatch='/unsafe.patch'");
        assert!(!contract::dispute(&p).is_empty());
        assert_eq!(contract::in_force(&p)[KEY]["mode"], "commit");
        assert!(!check_with(Some(&approved)).pushed.unwrap().0);
    }

    #[test]
    fn patch_includes_committed_dirty_and_untracked_but_not_inherited_work() {
        let home = Home::new("local-patch-");
        let root = repo(&home);
        let file = home.dir.path().join("only-this-task.patch");
        let p = declare(
            &root,
            &format!("[git_delivery]\nmode='patch'\npatch='{}'", file.display()),
        );
        contract::accept(&p, "tty").unwrap();
        fs::write(root.join("inherited"), "other").unwrap();
        let start = start(&root);
        assert!(!json!(start).to_string().contains("only-this-task"));
        fs::write(root.join("tracked"), "first").unwrap();
        git(&root, &["add", "tracked"]);
        git(&root, &["commit", "-qm", "first"]);
        fs::write(root.join("tracked"), "second").unwrap();
        fs::write(root.join("new"), "another").unwrap();
        let dirty = ["tracked".to_string(), "new".to_string()];
        let task = Task::default();
        let passes = || {
            check(&root, Some(&start), &task, &dirty)
                .committed
                .unwrap()
                .0
        };
        assert!(!passes());
        let mut patch =
            util::git_ask_raw(&root, &["diff", "--binary", &start.head, "--", "tracked"]).out;
        fs::write(&file, &patch).unwrap();
        assert!(!passes(), "untracked change missing");
        let tail = util::git_ask_raw(
            &root,
            &["diff", "--binary", "--no-index", "--", "/dev/null", "new"],
        )
        .out;
        let mut partial =
            util::git_ask_raw(&root, &["diff", "--binary", "HEAD", "--", "tracked"]).out;
        partial.extend(&tail);
        fs::write(&file, partial).unwrap();
        assert!(!passes(), "earlier commit missing");
        patch.extend(tail);
        fs::write(&file, patch).unwrap();
        assert!(passes());
        fs::write(root.join("new"), "late").unwrap();
        assert!(!passes(), "stale patch");
    }

    #[test]
    fn a_patch_for_a_rename_must_remove_the_original() {
        let home = Home::new("rename-patch-");
        let root = repo(&home);
        let file = home.dir.path().join("rename.patch");
        fs::write(root.join("old"), "before").unwrap();
        git(&root, &["add", "old"]);
        git(&root, &["commit", "-qm", "before"]);
        let base = start(&root);
        git(&root, &["mv", "old", "new"]);
        let dirty = crate::tasks::uncommitted(&root).unwrap();
        let addition = util::git_ask_raw(&root, &["diff", "--binary", "HEAD", "--", "new"]);
        fs::write(&file, addition.out).unwrap();
        assert!(!patch_matches(&root, &base, &dirty, &file));
        let whole = util::git_ask_raw(&root, &["diff", "--binary", "HEAD"]);
        fs::write(&file, whole.out).unwrap();
        assert!(patch_matches(&root, &base, &dirty, &file));
    }

    #[test]
    fn a_named_remote_requires_the_right_repository_branch_commit_and_pr_readback() {
        let home = Home::new("branch-delivery-");
        let root = repo(&home);
        for name in ["origin", "elsewhere"] {
            let path = home.dir.path().join(name);
            git(&root, &["init", "-q", "--bare", path.to_str().unwrap()]);
            git(&root, &["remote", "add", name, path.to_str().unwrap()]);
        }
        let url = "https://github.com/a/b/pull/7";
        let p = declare(
            &root,
            &format!("[git_delivery]\nmode='pr'\nremote='origin'\nbranch='topic'\npr='{url}'"),
        );
        contract::accept(&p, "tty").unwrap();
        let base = start(&root);
        git(&root, &["add", ".harness/project.toml"]);
        git(&root, &["commit", "-qm", "deliver"]);
        git(&root, &["push", "-q", "origin", "HEAD:refs/heads/other"]);
        git(&root, &["push", "-q", "elsewhere", "HEAD:refs/heads/topic"]);
        let mut task = Task::default();
        let status = |t: &Task| check(&root, Some(&base), t, &[]).pushed.unwrap();
        assert_eq!(status(&task).1, "branch_mismatch");
        git(&root, &["push", "-q", "origin", "HEAD:refs/heads/topic"]);
        assert_eq!(status(&task).1, "pr_readback_missing");
        task.outputs.insert(
            "pr".into(),
            crate::remote::Output {
                url: url.into(),
                provider: "github".into(),
                source: "tool".into(),
                recorded: String::new(),
                created_here: false,
                read_back: true,
                revision: crate::remote::revision(&base.head),
            },
        );
        assert!(!status(&task).0);
        task.outputs.get_mut("pr").unwrap().revision =
            crate::remote::revision(&util::git_head(&root));
        assert!(status(&task).0);
        git(
            &root,
            &[
                "--git-dir=../origin",
                "update-ref",
                "-d",
                "refs/heads/topic",
            ],
        );
        assert!(
            !status(&task).0,
            "a stale local tracking ref cannot stand in for the branch"
        );
        git(
            &root,
            &[
                "remote",
                "set-url",
                "origin",
                home.dir.path().join("elsewhere").to_str().unwrap(),
            ],
        );
        assert_eq!(status(&task).1, "remote_changed");
        git(&root, &["remote", "remove", "origin"]);
        assert_eq!(status(&task).1, "remote_missing");
    }

    #[test]
    fn default_distinguishes_no_remote_from_removed_or_unreadable() {
        let home = Home::new("remote-default-");
        let root = repo(&home);
        let task = Task::default();
        let first = start(&root);
        assert!(check(&root, Some(&first), &task, &[]).pushed.is_none());
        git(
            &root,
            &[
                "remote",
                "add",
                "origin",
                "https://example.invalid/project.git",
            ],
        );
        let base = start(&root);
        git(&root, &["remote", "remove", "origin"]);
        assert_eq!(
            check(&root, Some(&base), &task, &[]).pushed.unwrap().1,
            "remote_removed"
        );
        assert!(check(&root, None, &task, &[]).pushed.is_none());
        assert_eq!(
            check(home.dir.path(), None, &task, &[]).pushed.unwrap().1,
            "remote_unreadable"
        );
    }

    #[test]
    fn network_evidence_must_be_sealed_fresh_and_for_this_task_target_and_revision() {
        let mut home = Home::new("branch-receipt-");
        home.set_more("HARNESS_NOW", "2026-12-25T10:00:00Z");
        let root = repo(&home);
        let project = declare(&root, "");
        // Exercise the network receipt path with a real ls-remote against a local bare fixture.
        let path = home.dir.path().join("target");
        git(&root, &["init", "-q", "--bare", path.to_str().unwrap()]);
        git(&root, &["remote", "add", "origin", path.to_str().unwrap()]);
        git(&root, &["push", "-q", "origin", "HEAD:refs/heads/topic"]);
        let task = Task {
            id: "example".into(),
            ..Default::default()
        };
        let head = util::git_head(&root);
        let status = |t: &Task, revision: &str| {
            readback(
                &project,
                t,
                "https://example.invalid/project.git",
                "origin",
                "topic",
                revision,
            )
        };
        assert_eq!(
            status(&task, &head).1,
            "remote_readback_missing",
            "a tracking ref alone is insufficient"
        );
        let proof = evidence::run_recorded(
            &project,
            &evidence::CommandSpec::Args(util::strings(&[
                "git",
                "ls-remote",
                "--exit-code",
                "--refs",
                "origin",
                "refs/heads/topic",
            ])),
            "proof",
            &task.id,
            None,
            &[],
            false,
            None,
        )
        .unwrap();
        assert_eq!(proof.exit_code, 0);
        assert!(status(&task, &head).0);
        assert!(
            !status(
                &Task {
                    id: "other".into(),
                    ..Default::default()
                },
                &head
            )
            .0
        );
        assert_eq!(status(&task, "different").1, "remote_readback_stale");
        home.set_more("HARNESS_NOW", "2026-12-25T11:00:01Z");
        assert_eq!(status(&task, &head).1, "remote_readback_stale");
        home.set_more("HARNESS_NOW", "2026-12-25T10:00:30Z");
        let log = PathBuf::from(proof.path.unwrap()).join("output.log");
        fs::write(log, format!("{head}\trefs/heads/topic\n\n")).unwrap();
        assert!(
            !status(&task, &head).0,
            "an altered record cannot attest delivery"
        );
    }

    #[test]
    fn replacing_or_removing_an_accepted_target_needs_approval() {
        let home = Home::new("delivery-policy-");
        let root = repo(&home);
        let p = declare(
            &root,
            "[git_delivery]\nmode='branch'\nremote='origin'\nbranch='main'",
        );
        assert!(contract::dispute(&p).is_empty());
        contract::accept(&p, "tty").unwrap();
        for replacement in [
            "",
            "[git_delivery]\nmode='commit'",
            "[git_delivery]\nmode='branch'\nremote='origin'\nbranch='other'",
        ] {
            let p = declare(&root, replacement);
            assert!(!contract::dispute(&p).is_empty());
            assert_eq!(contract::in_force(&p)[KEY]["branch"], "main");
            assert_eq!(
                check(&root, None, &Task::default(), &[]).pushed.unwrap().1,
                "delivery_conflict"
            );
        }
        for bad in [
            "[git_delivery]\nmode='commit'\n[dod]\ndisable=['pushed']",
            "[git_delivery]\nmode='branch'\nremote='origin'\nbranch='--all'",
            "[git_delivery]\nmode='patch'\npatch='relative.patch'",
        ] {
            assert!(declare(&root, bad).config().is_err());
        }
    }
}

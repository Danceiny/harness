//! The index and worktree differences a new task found in one checkout.
//!
//! HEAD's tree already names every clean file. A porcelain v2 record gives us the
//! modes and object ids on both sides of the index, but cannot tell two edits of
//! the same file apart. Fingerprint the worktree bytes separately. No temporary
//! index, writes to the object store or git process per file.
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Component, Path};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::{paths, tasks, util};
use tasks::Baseline;

const KEY: &str = "git_snapshot";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Delta {
    pub inherited: BTreeSet<String>,
    pub changed: BTreeSet<String>,
    pub overlap: BTreeSet<String>,
    pub unknown: bool,
    pub problem: Option<&'static str>,
}

#[derive(Default, Serialize, Deserialize, PartialEq, Eq)]
struct FileState {
    index: String,
    worktree: String,
}

type Files = BTreeMap<String, FileState>;

/// Preserve ordinary relative paths for reporting removals. A filename can
/// itself contain a credential. The '=' in a masked key keeps it disjoint
/// from every name we store verbatim.
fn stored_name(path: &str) -> String {
    if !path.contains('=') && crate::summary::redact(path) == path {
        return path.to_owned();
    }
    let name = format!("[path={}]", util::digest(path, 64));
    if Path::new(path).starts_with(paths::PROJECT_DIR) {
        format!("{}/{name}", paths::PROJECT_DIR)
    } else {
        name
    }
}

/// Bind the sparse list to the tree it describes. In particular, losing one
/// entry to a damaged record must not turn a later removal into a clean bill.
fn checksum(base: &Baseline, checkout: &str, files: &Files) -> String {
    let payload = (
        &base.path,
        &base.place,
        checkout,
        &base.head,
        &base.tree,
        files,
    );
    util::digest(&serde_json::to_string(&payload).expect("string map"), 64)
}

/// Only at task creation. Old tasks and moves cannot attest to earlier dirt.
pub(crate) fn capture(repo: &Path, base: &mut Baseline, exclude: &str) {
    if base.rest.contains_key(KEY) {
        return;
    }
    let value = match read(repo, &base.head, exclude) {
        None => json!({"version": 1, "problem": "snapshot_unreadable"}),
        Some(files) => {
            // Re-read a dirty starting point before trusting its files as one
            // baseline. A later comparison must never repair a torn snapshot.
            if !files.is_empty() {
                util::forget_said();
                if read(repo, &base.head, exclude).as_ref() != Some(&files) {
                    base.rest.insert(
                        KEY.into(),
                        json!({"version": 1, "problem": "snapshot_changed_during_capture"}),
                    );
                    return;
                }
            }
            let checkout = paths::checkout(repo);
            let files: Files = files
                .into_iter()
                .map(|(name, state)| (stored_name(&name), state))
                .collect();
            json!({
                "version": 1, "checkout": checkout, "files": files,
                "checksum": checksum(base, &checkout, &files),
            })
        }
    };
    base.rest.insert(KEY.into(), value);
}

/// Missing legacy evidence and unreadable evidence are distinct. Neither
/// authorises ignoring a change. HEAD movement is judged by the caller.
pub(crate) fn compare(repo: &Path, base: &Baseline, exclude: &str) -> Option<Delta> {
    let record = base.rest.get(KEY)?;
    let unknown = |problem| {
        Some(Delta {
            unknown: true,
            problem: Some(problem),
            ..Delta::default()
        })
    };
    match record.get("problem").and_then(Value::as_str) {
        Some("snapshot_unreadable") => return unknown("snapshot_unreadable"),
        Some("snapshot_changed_during_capture") => {
            return unknown("snapshot_changed_during_capture")
        }
        Some(_) => return unknown("snapshot_corrupt"),
        None => {}
    }
    let checkout = paths::checkout(repo);
    if record["version"] != 1 || !record["checkout"].is_string() {
        return unknown("snapshot_corrupt");
    }
    if record["checkout"] != checkout || base.place != paths::place(repo) {
        return unknown("snapshot_checkout_mismatch");
    }
    let Ok(mut before) = Files::deserialize(&record["files"]) else {
        return unknown("snapshot_corrupt");
    };
    if record["checksum"] != checksum(base, &checkout, &before) {
        return unknown("snapshot_corrupt");
    }
    // A clean start and clean finish need no per-file comparison. Share
    // the status read by the commit and pre-push checks. A missing status
    // is never clean, and a dirty start must detect even a clean reversal.
    if before.is_empty() && current_status(repo).is_some_and(|entries| entries.is_empty()) {
        return Some(Delta::default());
    }
    let head = util::git_head(repo);
    let Some(now) = read(repo, &head, exclude) else {
        return unknown("snapshot_unreadable");
    };
    // An initial contract still has to be delivered. So do the first files
    // of a repository that has never had a commit. If they simply vanish
    // without a commit, report that loss too.
    let protected = |name: &str| {
        base.tree.is_empty()
            || name == "AGENTS.md"
            || Path::new(name).starts_with(paths::PROJECT_DIR)
    };
    let mut delta = Delta::default();
    for (path, state) in now {
        match before.remove(&stored_name(&path)) {
            Some(_) if protected(&path) => delta.changed.insert(path),
            Some(old) if old == state => delta.inherited.insert(path),
            Some(_) => delta.overlap.insert(path),
            None => delta.changed.insert(path),
        };
    }
    // Disappeared from status, e.g. restoring somebody's edit to HEAD.
    delta.overlap.extend(
        before
            .into_keys()
            .filter(|path| head == base.head || !protected(path)),
    );
    Some(delta)
}

fn status(repo: &Path, submodules: &str) -> util::Captured {
    util::git_ask_raw(
        repo,
        &[
            "-c",
            "core.fsmonitor=false",
            "status",
            "--porcelain=v2",
            "-z",
            "--branch",
            "--no-ahead-behind",
            "--untracked-files=all",
            "--no-renames",
            submodules,
        ],
    )
}

/// Verification, signing, and uncertain or dirty worktrees keep the full index path.
pub(crate) fn content_id(repo: &Path, exclude: &str) -> String {
    let _timer = crate::review_timing::stage("snapshot");
    if tasks::reviewing(repo) {
        if let Some(tree) = clean_tree(repo, exclude) {
            return tree;
        }
        crate::review_timing::count("index_fallback", 1);
        return util::git_content_id_unwritten(repo, exclude);
    }
    util::git_content_id(repo, exclude)
}

/// Only for a read-only review. Git already stores a tree for every committed
/// snapshot. Use its index to check for deltas first, sharing the exact status
/// with the ownership check. Raw records matter: even an untracked file that
/// ownership would filter out can change the content id. Never reuse a previous
/// page's verdict, a LayerFS count or a directory timestamp.
pub(crate) fn clean_review_head(repo: &Path) -> Option<String> {
    if !tasks::reviewing(repo) {
        return None;
    }
    clean_pair(repo).map(|(head, _)| head)
}

/// A fully clean status already covers untracked files and submodule dirt.
/// Preserve the original porcelain-v1 entries for every other case.
pub(crate) fn current_status(repo: &Path) -> Option<Vec<util::StatusEntry>> {
    if clean_review_head(repo).is_some() {
        Some(Vec::new())
    } else {
        util::git_status(repo)
    }
}

fn valid(id: &str) -> bool {
    matches!(id.len(), 40 | 64) && id.bytes().all(|b| b.is_ascii_hexdigit())
}

fn clean_oid(status: &util::Captured) -> Option<&str> {
    if status.code != 0 || !status.err.is_empty() || !status.out.ends_with(&[0]) {
        return None;
    }
    let mut rows = std::str::from_utf8(&status.out)
        .ok()?
        .split_terminator('\0');
    let oid = rows.next()?.strip_prefix("# branch.oid ")?;
    if !valid(oid) || rows.any(|row| !row.starts_with("# ")) {
        return None;
    }
    Some(oid)
}

fn clean_pair(repo: &Path) -> Option<(String, String)> {
    let status = status(repo, "--ignore-submodules=none");
    let oid = clean_oid(&status)?;
    let tree = util::git_ask_raw(repo, &["rev-parse", "HEAD", "HEAD^{tree}"]);
    let text = std::str::from_utf8(&tree.out).ok()?;
    let (head, id) = text.strip_suffix('\n')?.split_once('\n')?;
    if tree.code != 0 || !tree.err.is_empty() || head != oid || !valid(id) {
        return None;
    }
    Some((head.to_owned(), id.to_owned()))
}

fn clean_tree(repo: &Path, exclude: &str) -> Option<String> {
    let (_, id) = clean_pair(repo)?;
    // A tracked state directory must be removed from the temporary index
    // even on an otherwise clean tree. Use the same pathspec as git rm.
    if !exclude.is_empty() {
        let tracked = util::git_ask_raw(repo, &["ls-files", "-z", "--", exclude]);
        if tracked.code != 0 || !tracked.out.is_empty() || !tracked.err.is_empty() {
            return None;
        }
    }
    crate::review_timing::count("committed_tree", 1);
    Some(id)
}

fn read(repo: &Path, head: &str, exclude: &str) -> Option<Files> {
    // Split a rename into its old and new paths. A nested checkout owns its
    // own dirt; a change to the gitlink still belongs to the superproject.
    // Only a fully clean observation can answer the less strict ownership
    // question. Otherwise keep Git's own distinction between gitlink and dirt.
    if clean_review_head(repo).as_deref() == Some(head) {
        return Some(Files::new());
    }
    let status = status(repo, "--ignore-submodules=dirty");
    if status.code != 0 || !status.err.is_empty() || !status.out.ends_with(&[0]) {
        return None;
    }
    let mut rows = std::str::from_utf8(&status.out)
        .ok()?
        .split_terminator('\0');
    let oid = rows.next()?.strip_prefix("# branch.oid ")?;
    if oid != if head.is_empty() { "(initial)" } else { head } {
        return None;
    }
    let mut files = Files::new();
    for row in rows {
        if row.starts_with("# ") {
            continue;
        }
        let (path, index, mode) = if let Some(name) = row.strip_prefix("? ") {
            (name, None, "")
        } else {
            // An unmerged index has no single staged version.
            let mut fields = row.strip_prefix("1 ")?.splitn(8, ' ');
            let mode = fields.nth(4)?;
            let name = fields.nth(2)?;
            (name, Some(row.strip_suffix(name)?), mode)
        };
        let relative = Path::new(path);
        if path.is_empty()
            || !relative
                .components()
                .all(|c| matches!(c, Component::Normal(_)))
        {
            return None;
        }
        if (!exclude.is_empty() && relative.starts_with(exclude))
            || relative.starts_with(".harness/local")
        {
            continue;
        }
        let file = repo.join(relative);
        if path.ends_with('/') && tasks::is_repo_root(&file) {
            continue;
        }
        // A staged deletion and a new untracked file may have the same name.
        let state = files.entry(path.into()).or_default();
        if let Some(summary) = index {
            state.index = util::digest(summary, 64);
        }
        match mode {
            "000000" => {}
            "160000" => {
                if tasks::is_repo_root(&file) {
                    state.worktree = util::git_head(&file);
                    if state.worktree.is_empty() {
                        return None;
                    }
                }
            }
            _ => state.worktree = worktree(&file)?,
        }
    }
    Some(files)
}

fn worktree(path: &Path) -> Option<String> {
    let meta = fs::symlink_metadata(path).ok()?;
    let mut hash = Sha256::new();
    if meta.is_symlink() {
        hash.update(b"link");
        hash.update(fs::read_link(path).ok()?.as_os_str().as_encoded_bytes());
    } else if meta.is_file() {
        hash.update([u8::from(meta.mode() & 0o100 != 0)]);
        let mut input = fs::File::options()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)
            .ok()?;
        std::io::copy(&mut input, &mut hash).ok()?;
    } else {
        return None;
    }
    let after = fs::symlink_metadata(path).ok()?;
    let stamp = |m: &fs::Metadata| (m.ino(), m.len(), m.ctime(), m.ctime_nsec());
    (stamp(&meta) == stamp(&after)).then(|| format!("{:x}", hash.finalize()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{self, Home};
    use std::os::unix::fs::{symlink, PermissionsExt};
    use std::path::PathBuf;

    const EXCLUDE: &str = ".harness/tasks";

    fn git(repo: &Path, args: &[&str]) {
        let (code, _, err) = util::git(repo, args);
        assert_eq!(code, 0, "git {args:?}: {err}");
    }

    fn fixture() -> (Home, PathBuf) {
        let home = Home::new("task-snapshot-");
        let repo = home.dir.path().join("repo");
        testutil::repository(&repo);
        fs::write(repo.join("file"), "A").unwrap();
        git(&repo, &["add", "file"]);
        git(
            &repo,
            &[
                "-c",
                "user.name=test",
                "-c",
                "user.email=t@example.invalid",
                "commit",
                "-qm",
                "base",
            ],
        );
        (home, repo)
    }

    #[test]
    fn review_shares_the_clean_index_but_never_a_prior_verdict() {
        let (_home, repo) = fixture();
        let expected = util::git_content_id(&repo, EXCLUDE);
        assert!(!expected.is_empty());
        {
            let _roots = tasks::review_roots(&repo).unwrap();
            let _reads = util::Reading::begin();
            assert_eq!(clean_tree(&repo, EXCLUDE), Some(expected.clone()));
            assert_eq!(content_id(&repo, EXCLUDE), expected);
        }
        assert!(!tasks::reviewing(&repo));
        fs::write(repo.join("new"), "untracked").unwrap();
        {
            let _roots = tasks::review_roots(&repo).unwrap();
            let _reads = util::Reading::begin();
            assert!(clean_tree(&repo, EXCLUDE).is_none());
            assert_ne!(content_id(&repo, EXCLUDE), expected);
            git(&repo, &["add", "new"]);
            assert!(clean_tree(&repo, EXCLUDE).is_none());
            git(&repo, &["reset", "-q", "--", "new"]);
        }
        fs::remove_file(repo.join("new")).unwrap();
        fs::write(repo.join("file"), "B").unwrap();
        assert!(clean_tree(&repo, "").is_none());
        git(&repo, &["restore", "file"]);
        assert_eq!(clean_tree(&repo, ""), Some(expected));
        assert!(
            clean_tree(&repo, "file").is_none(),
            "tracked state must be excluded"
        );
        git(&repo, &["mv", "file", "renamed"]);
        assert!(clean_tree(&repo, EXCLUDE).is_none());
    }

    fn start(repo: &Path) -> Baseline {
        let mut base = tasks::baselines(repo).remove(0);
        capture(repo, &mut base, EXCLUDE);
        serde_json::from_value(json!(base)).unwrap()
    }

    fn delta(repo: &Path, base: &Baseline) -> Delta {
        let result = compare(repo, base, EXCLUDE).unwrap();
        assert!(!result.unknown, "{result:?}");
        result
    }

    fn names(names: &[&str]) -> BTreeSet<String> {
        names.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn clean_and_mixed_snapshots_survive_reload_without_writing_git() {
        let (home, repo) = fixture();
        for dirty in [false, true] {
            if dirty {
                fs::write(repo.join("file"), "worktree secret").unwrap();
                fs::write(repo.join("staged"), "index secret").unwrap();
                git(&repo, &["add", "staged"]);
                fs::write(repo.join("new\nname"), "untracked secret").unwrap();
            }
            let index = || fs::read(repo.join(".git/index")).unwrap();
            let previous = index();
            let mut base = tasks::baselines(&repo).remove(0);
            let mut elapsed = std::time::Duration::ZERO;
            let asked = testutil::asked_of_git(home.env(), &repo, || {
                let start = std::time::Instant::now();
                capture(&repo, &mut base, EXCLUDE);
                elapsed = start.elapsed();
            });
            let record = serde_json::to_string(&base).unwrap();
            eprintln!(
                "capture dirty={dirty} elapsed={elapsed:?} git={} baseline_bytes={}",
                asked.len(),
                record.len()
            );
            assert!(asked.len() <= 2, "{asked:?}");
            assert!(!record.contains("secret"));
            let recovered = serde_json::from_str(&record).unwrap();
            let mut expected = Delta::default();
            if dirty {
                expected.inherited = names(&["file", "staged", "new\nname"]);
            }
            for _ in 0..2 {
                assert_eq!(delta(&repo, &recovered), expected);
            }
            assert_eq!(index(), previous);
            assert_eq!(util::git_head(&repo), base.head);
            assert_eq!(util::git_branch(&repo), base.branch);
            assert_eq!(
                fs::read_to_string(repo.join("file")).unwrap(),
                if dirty { "worktree secret" } else { "A" }
            );
        }
    }

    #[test]
    fn staging_identical_worktree_bytes_and_replacing_inherited_edits_are_visible() {
        let (_home, repo) = fixture();
        let file = repo.join("file");
        fs::write(&file, "B").unwrap();
        git(&repo, &["add", "file"]);
        let staged = start(&repo);
        assert_eq!(delta(&repo, &staged).inherited, names(&["file"]));
        fs::write(&file, "C").unwrap();
        let both = start(&repo);
        assert_eq!(delta(&repo, &both).inherited, names(&["file"]));
        git(&repo, &["add", "file"]);
        assert_eq!(delta(&repo, &both).overlap, names(&["file"]));
        git(&repo, &["restore", "--staged", "file"]);
        let mut base = start(&repo);
        assert_eq!(delta(&repo, &base).inherited, names(&["file"]));
        for bytes in ["A", "D"] {
            fs::write(&file, bytes).unwrap();
            // Even if asked to capture again, do not reset the starting point.
            capture(&repo, &mut base, EXCLUDE);
            assert_eq!(delta(&repo, &base).overlap, names(&["file"]));
        }
        fs::rename(&file, repo.join("renamed file")).unwrap();
        for staged in [false, true] {
            if staged {
                git(&repo, &["add", "-A"]);
            }
            let renamed = delta(&repo, &base);
            assert_eq!(renamed.overlap, names(&["file"]));
            assert_eq!(renamed.changed, names(&["renamed file"]));
        }
    }

    #[test]
    fn a_staged_deletion_can_share_its_name_with_an_untracked_replacement() {
        let (_home, repo) = fixture();
        git(&repo, &["rm", "--cached", "file"]);
        let name = "token=example";
        fs::write(repo.join(name), "outside").unwrap();
        let base = start(&repo);
        assert!(!serde_json::to_string(&base).unwrap().contains(name));
        assert_eq!(delta(&repo, &base).inherited, names(&["file", name]));
        fs::write(repo.join("file"), "changed").unwrap();
        assert_eq!(delta(&repo, &base).overlap, names(&["file"]));
        fs::write(repo.join("file"), "A").unwrap();
        git(&repo, &["restore", "--staged", "file"]);
        assert_eq!(delta(&repo, &base).overlap, names(&["file"]));
    }

    #[test]
    fn untracked_content_includes_modes_and_links_but_does_not_follow_links() {
        let (home, repo) = fixture();
        let file = repo.join("note");
        fs::write(&file, "old").unwrap();
        let base = start(&repo);
        assert_eq!(delta(&repo, &base).inherited, names(&["note"]));
        fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(delta(&repo, &base).overlap, names(&["note"]));
        fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap();
        git(&repo, &["add", "note"]);
        assert_eq!(delta(&repo, &base).overlap, names(&["note"]));
        git(&repo, &["restore", "--staged", "note"]);
        fs::write(&file, "new").unwrap();
        assert_eq!(delta(&repo, &base).overlap, names(&["note"]));
        fs::remove_file(&file).unwrap();
        assert_eq!(delta(&repo, &base).overlap, names(&["note"]));
        let target = home.dir.path().join("external");
        symlink(&target, &file).unwrap();
        let link = start(&repo);
        fs::write(target, "outside").unwrap();
        assert_eq!(delta(&repo, &link).inherited, names(&["note"]));
        fs::remove_file(&file).unwrap();
        symlink("another", &file).unwrap();
        assert_eq!(delta(&repo, &link).overlap, names(&["note"]));
    }

    #[test]
    fn project_initialization_is_owed_but_nested_repos_and_local_state_are_separate() {
        let (_home, repo) = fixture();
        for file in [
            "AGENTS.md",
            ".harness/project.toml",
            ".harness/tasks/state",
            ".harness/local/log",
        ] {
            fs::create_dir_all(repo.join(file).parent().unwrap()).unwrap();
            fs::write(repo.join(file), "test").unwrap();
        }
        let child = repo.join("child");
        testutil::repository(&child);
        fs::write(child.join("own"), "test").unwrap();
        let base = start(&repo);
        let change = delta(&repo, &base);
        assert_eq!(
            change.changed,
            names(&["AGENTS.md", ".harness/project.toml"])
        );
        assert!(change.inherited.is_empty());
        assert_eq!(delta(&child, &start(&child)).inherited, names(&["own"]));
        fs::remove_file(repo.join("AGENTS.md")).unwrap();
        assert_eq!(delta(&repo, &base).overlap, names(&["AGENTS.md"]));
    }

    #[test]
    fn missing_corrupt_unreadable_and_other_checkout_are_never_clean_evidence() {
        let (home, repo) = fixture();
        let mut base = tasks::baselines(&repo).remove(0);
        assert!(compare(&repo, &base, EXCLUDE).is_none());
        fs::write(repo.join("file"), "change").unwrap();
        capture(&repo, &mut base, EXCLUDE);
        let other = home.dir.path().join("other");
        git(
            &repo,
            &["worktree", "add", "--detach", other.to_str().unwrap()],
        );
        assert_eq!(paths::place(&repo), paths::place(&other));
        assert_eq!(
            compare(&other, &base, EXCLUDE).unwrap().problem,
            Some("snapshot_checkout_mismatch")
        );
        let mut broken = base.clone();
        broken.rest.get_mut(KEY).unwrap()["files"] = json!({});
        assert_eq!(
            compare(&repo, &broken, EXCLUDE).unwrap().problem,
            Some("snapshot_corrupt")
        );
        let mut wrong_head = tasks::baselines(&repo).remove(0);
        wrong_head.head.clear();
        capture(&repo, &mut wrong_head, EXCLUDE);
        assert_eq!(
            compare(&repo, &wrong_head, EXCLUDE).unwrap().problem,
            Some("snapshot_unreadable")
        );
    }
}

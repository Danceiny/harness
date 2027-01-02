//! Whether a kept run is still what was recorded.
//!
//! When a run is recorded, one line goes into `<evidence store>/seals.jsonl`: the SHA-256 of its
//! `meta.json`, its `output.log` and every artifact, and a seal over those digests and the seal of the
//! line before. The seals form a chain, outside the record's own directory: a changed file no longer
//! matches its digest, a rewritten line no longer matches its seal, and a line rewritten together with
//! its seal no longer matches the line after it.
//!
//! What this cannot see: harness runs as the user, so whoever can write the store can rebuild the chain
//! from any line to the end. A seal quoted somewhere else (a pull request, a message) shows that too: it
//! covers every line before it. `docs/architecture.md` says this to the reader.
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::Path;

use serde::{Deserialize, Serialize};
use sha2::Digest;

use crate::evidence::Evidence;
use crate::util::{self, HarnessError, Result};

const FILE: &str = "seals.jsonl";

/// One line of the chain.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Seal {
    id: String,
    at: String,
    /// File in the record's directory → SHA-256. Dropped once retention removed the record; the line
    /// stays, because the ones after it build on it.
    #[serde(skip_serializing_if = "Option::is_none")]
    files: Option<BTreeMap<String, String>>,
    /// The digest of `files`.
    digest: String,
    prev: String,
    seal: String,
}

impl Seal {
    fn compute(&self) -> String {
        sha256(format!("{}\n{}\n{}\n{}", self.prev, self.id, self.at, self.digest).as_bytes())
    }
}

/// What can be said about a kept run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Standing {
    /// Every file is what was recorded; the seal, to quote elsewhere.
    Verified(String),
    /// Recorded before harness kept digests: nothing to compare with, so neither changed nor verified.
    Unverified,
    /// The record arrived in a bundle that did not carry its raw output (`harness task export`
    /// without `--with-logs`): the command, exit code, commit and the log's digest are here, the
    /// log itself is not. Neither changed nor verified.
    Omitted,
    /// Not what was recorded, and what differs.
    Altered(Vec<String>),
}

impl Standing {
    /// `verified`, `unverified`, `omitted` or `altered`.
    pub fn word(&self) -> &'static str {
        match self {
            Standing::Verified(_) => "verified",
            Standing::Unverified => "unverified",
            Standing::Omitted => "omitted",
            Standing::Altered(_) => "altered",
        }
    }

    /// The seal of the record's line, when it is still whole.
    pub fn seal(&self) -> Option<String> {
        match self {
            Standing::Verified(seal) => Some(seal.clone()),
            _ => None,
        }
    }
}

fn sha256(bytes: &[u8]) -> String {
    hex(&sha2::Sha256::digest(bytes))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// A file's digest, read in pieces: a log can be large.
fn file_digest(path: &Path) -> io::Result<String> {
    let mut file = File::open(path)?;
    let mut hasher = sha2::Sha256::new();
    let mut buffer = vec![0u8; 1 << 16];
    loop {
        match file.read(&mut buffer)? {
            0 => return Ok(hex(&hasher.finalize())),
            read => hasher.update(&buffer[..read]),
        }
    }
}

/// What a copy of a kept record takes with it wherever it goes: its `meta.json` and its
/// `output.log`. A bundle carries these two and nothing else (`harness task export` does not carry
/// artifacts), and `crate::evidence::bundled_present` compares an import against these two, so this
/// is the part of a record that can be held to a digest in another store.
const CARRIED: &[&str] = &["meta.json", "output.log"];

/// The digests of a record's files: `meta.json`, `output.log` and everything under `artifacts/`. A link
/// is digested as the place it names: what it points at is not part of the record.
fn digests(directory: &Path) -> io::Result<BTreeMap<String, String>> {
    digests_of(directory, &["meta.json", "output.log", "artifacts"])
}

fn digests_of(directory: &Path, names: &[&str]) -> io::Result<BTreeMap<String, String>> {
    fn walk(path: &Path, name: String, out: &mut BTreeMap<String, String>) -> io::Result<()> {
        let kind = match fs::symlink_metadata(path) {
            Ok(meta) => meta.file_type(),
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error),
        };
        if kind.is_symlink() {
            let target = fs::read_link(path)?;
            out.insert(
                name,
                sha256(format!("link\0{}", target.display()).as_bytes()),
            );
        } else if kind.is_dir() {
            for entry in fs::read_dir(path)? {
                let entry = entry?;
                let inner = format!("{name}/{}", entry.file_name().to_string_lossy());
                walk(&entry.path(), inner, out)?;
            }
        } else if kind.is_file() {
            out.insert(name, file_digest(path)?);
        }
        Ok(())
    }
    let mut out = BTreeMap::new();
    for name in names {
        walk(&directory.join(name), (*name).to_string(), &mut out)?;
    }
    Ok(out)
}

fn digest_of(files: &BTreeMap<String, String>) -> String {
    let text: String = files
        .iter()
        .map(|(name, sha)| format!("{name}\0{sha}\n"))
        .collect();
    sha256(text.as_bytes())
}

/// The chain, oldest first. A torn line is left out, as in every JSON Lines file harness keeps: nothing
/// was built on it, or the line after it says so.
fn chain(store: &Path) -> Vec<Seal> {
    util::read_jsonl(&store.join(FILE))
        .into_iter()
        .filter_map(|row| serde_json::from_value(row).ok())
        .collect()
}

/// Compare only the sealed metadata of a bounded set of runs, for display hints.
/// Never use this for a verdict. Logs and artifacts are not inspected here.
pub(crate) fn checked_metadata(
    store: &Path,
    mut wanted: BTreeMap<&str, &str>,
) -> BTreeMap<String, Evidence> {
    use std::io::{Seek, SeekFrom};
    use std::os::unix::fs::OpenOptionsExt;

    fn regular(path: &Path) -> Option<File> {
        let file = File::options()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)
            .ok()?;
        file.metadata().ok()?.is_file().then_some(file)
    }

    // Read one suffix of the chain, newest first, even when there are many old
    // attempts. A line straddling the cutoff cannot vouch for anything.
    fn suffix(path: &Path) -> Option<Vec<u8>> {
        const LIMIT: u64 = 4 * 1024 * 1024;
        let mut file = regular(path)?;
        let start = file.metadata().ok()?.len().saturating_sub(LIMIT);
        file.seek(SeekFrom::Start(start)).ok()?;
        let mut bytes = Vec::new();
        file.take(LIMIT).read_to_end(&mut bytes).ok()?;
        if start > 0 {
            let newline = bytes.iter().position(|b| *b == b'\n')?;
            bytes.drain(..=newline);
        }
        Some(bytes)
    }

    fn read_meta(store: &Path, row: &Seal, at: &str) -> Option<Evidence> {
        const LIMIT: u64 = 64 * 1024;
        let files = row.files.as_ref()?;
        if row.at != at || row.digest != digest_of(files) {
            return None;
        }
        let day = store.join(util::parse_iso(at).ok()?.format("%Y-%m-%d").to_string());
        let dir = day.join(&row.id);
        if !day.symlink_metadata().ok()?.is_dir() || !dir.symlink_metadata().ok()?.is_dir() {
            return None;
        }
        let file = regular(&dir.join("meta.json"))?;
        let mut bytes = Vec::new();
        file.take(LIMIT + 1).read_to_end(&mut bytes).ok()?;
        if bytes.len() as u64 > LIMIT || sha256(&bytes) != *files.get("meta.json")? {
            return None;
        }
        let meta: Evidence = serde_json::from_slice(&bytes).ok()?;
        (meta.sealed && meta.log_omitted.is_none() && meta.id == row.id && meta.started == at)
            .then_some(meta)
    }

    let mut found = BTreeMap::new();
    if wanted.is_empty() || !store.symlink_metadata().is_ok_and(|m| m.is_dir()) {
        return found;
    }
    let Some(bytes) = suffix(&store.join(FILE)) else {
        return found;
    };
    let mut next_prev = None;
    for line in bytes
        .rsplit(|b| *b == b'\n')
        .filter(|line| !line.is_empty())
    {
        let Ok(row) = serde_json::from_slice::<Seal>(line) else {
            break;
        };
        if next_prev.is_some_and(|prev| prev != row.seal) || row.compute() != row.seal {
            break;
        }
        if let Some(at) = wanted.remove(row.id.as_str()) {
            if let Some(meta) = read_meta(store, &row, at) {
                found.insert(row.id, meta);
            }
            if wanted.is_empty() {
                break;
            }
        }
        next_prev = Some(row.prev);
    }
    found
}

/// Seal the record in `directory`, whose files are all written. `store` is the project's evidence store.
pub fn add(store: &Path, id: &str, at: &str, directory: &Path) -> Result<()> {
    let files = digests(directory)
        .map_err(|error| HarnessError::new(format!("{}: {error}", directory.display())))?;
    let path = store.join(FILE);
    let _guard = util::locked(&path, util::LOCK_TIMEOUT)?;
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(HarnessError::new(format!("{}: {error}", path.display()))),
    };
    let last = text
        .lines()
        .rev()
        .find_map(|line| serde_json::from_str::<Seal>(line.trim()).ok());
    let mut row = Seal {
        id: id.to_string(),
        at: at.to_string(),
        digest: digest_of(&files),
        files: Some(files),
        prev: last.map(|row| row.seal).unwrap_or_default(),
        seal: String::new(),
    };
    row.seal = row.compute();
    let value = serde_json::to_value(&row).map_err(|error| HarnessError::new(error.to_string()))?;
    // A line another process died in the middle of must not take this one with it.
    let start = if text.is_empty() || text.ends_with('\n') {
        ""
    } else {
        "\n"
    };
    util::append_text(&path, &format!("{start}{}", util::json_line(&value)?))
}

/// Retention removed these records: their lines keep the seal and lose the digests.
pub fn forget(store: &Path, ids: &[String]) -> Result<()> {
    let path = store.join(FILE);
    if ids.is_empty() || !path.is_file() {
        return Ok(());
    }
    let _guard = util::locked(&path, util::LOCK_TIMEOUT)?;
    let mut text = String::new();
    for mut row in util::read_jsonl(&path) {
        let gone = row["id"]
            .as_str()
            .is_some_and(|id| ids.iter().any(|one| one == id));
        if let (true, Some(fields)) = (gone, row.as_object_mut()) {
            fields.remove("files");
        }
        text.push_str(&util::json_line(&row)?);
    }
    util::atomic_write(&path, &text, util::PRIVATE_MODE)
}

/// Whether a loaded record is still what was recorded, in whichever engineer's store it lies.
pub fn standing(meta: &Evidence) -> Standing {
    let Some(directory) = meta.path.as_deref().map(Path::new) else {
        return Standing::Unverified;
    };
    standing_in(directory, meta.sealed, meta.log_omitted.is_some())
}

/// Whether the record in `directory` is still what was recorded, when its `meta.json` cannot be
/// read: the chain names the record by its directory, so the files are compared anyway.
pub fn standing_at(directory: &Path) -> Standing {
    standing_in(directory, true, false)
}

fn standing_in(directory: &Path, sealed: bool, omitted: bool) -> Standing {
    // `<store>/<day>/<id>`: the directory's name is the id, whatever a changed `meta.json` says.
    let (Some(id), Some(store)) = (directory.file_name(), directory.ancestors().nth(2)) else {
        return Standing::Unverified;
    };
    let id = id.to_string_lossy();
    let rows = chain(store);
    let Some(at) = rows.iter().rposition(|row| row.id == id) else {
        return if sealed {
            Standing::Altered(vec![format!("its line in {FILE} is gone")])
        } else {
            Standing::Unverified
        };
    };
    let row = &rows[at];
    let mut wrong = Vec::new();
    match &row.files {
        None => wrong.push(format!("its digests in {FILE} were removed")),
        Some(kept) => {
            match digests(directory) {
                Err(error) => wrong.push(format!("its files cannot be read ({error})")),
                Ok(now) => {
                    for (name, sha) in kept {
                        match now.get(name) {
                            None => wrong.push(format!("{name} is gone")),
                            Some(found) if found != sha => {
                                wrong.push(format!("{name} was changed"))
                            }
                            Some(_) => {}
                        }
                    }
                    for name in now.keys().filter(|name| !kept.contains_key(*name)) {
                        wrong.push(format!("{name} was added"));
                    }
                }
            }
            if digest_of(kept) != row.digest || row.compute() != row.seal {
                wrong.push(format!("its line in {FILE} was changed"));
            }
        }
    }
    // Every later line vouches for this one. A break further on means lines up to there were rewritten
    // or removed, and nothing tells which.
    if let Some(pair) = rows[at..]
        .windows(2)
        .find(|pair| pair[1].prev != pair[0].seal)
    {
        wrong.push(format!(
            "{FILE} was rewritten somewhere before {}",
            pair[1].id
        ));
    }
    if wrong.is_empty() {
        if omitted && !directory.join("output.log").exists() {
            Standing::Omitted
        } else {
            Standing::Verified(row.seal.clone())
        }
    } else {
        Standing::Altered(wrong)
    }
}

/// Why a record that cannot be loaded is still not what was written when it ran: `Some` when the
/// store's chain holds digests for `id` (the record was sealed), `None` when it never was or
/// retention removed it.
pub fn sealed_record(store: &Path, id: &str) -> Option<String> {
    let rows = chain(store);
    let row = rows.iter().rev().find(|row| row.id == id)?;
    let files = row.files.as_ref()?;
    if files.is_empty() {
        return None;
    }
    Some(format!(
        "its line in {FILE} holds digests for {} file(s), and the record is gone or unreadable",
        files.len()
    ))
}

/// Whether the record arrived without its raw output: a bundle exported without logs. Neither
/// changed nor verified, so nothing may rest on it as if it were checked here.
pub fn omitted(meta: &Evidence) -> bool {
    matches!(standing(meta), Standing::Omitted)
}

/// The seal a kept record carries when it travels: the digest over the two files a copy of it takes
/// with it ([`CARRIED`]).
///
/// The seal of its line in the chain is not this, and cannot be: that seal covers the line before
/// it, so it belongs to the store that wrote it, and a record imported into another store is sealed
/// again there under a different one. This digest is the same in every store the record reaches, so
/// it is what a carried record can be held to — the record and its output are the ones that were
/// sealed, or they are not. Artifacts are outside it, because a bundle does not carry them; they
/// are covered by the chain of a store that holds them ([`standing`]).
pub fn carried_digest(directory: &Path) -> Option<String> {
    digests_of(directory, CARRIED)
        .ok()
        .map(|files| digest_of(&files))
}

/// What changed in a record since it was made, as one phrase; None when nothing shows that it did.
pub fn altered(meta: &Evidence) -> Option<String> {
    match standing(meta) {
        Standing::Altered(wrong) => Some(wrong.join("; ")),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::evidence::{self, CommandSpec};
    use crate::paths::{self, Project};
    use crate::testutil::{self, Home};

    fn world(prefix: &str) -> (Home, Project) {
        let home = Home::new(prefix);
        let repo = home.dir.path().join("repo");
        testutil::repository(&repo);
        fs::create_dir_all(paths::home()).unwrap();
        fs::write(paths::engineer_config(), "[engineer]\nid = \"ada-test\"\n").unwrap();
        (home, Project::new(&repo))
    }

    fn run(project: &Project, line: &str, artifacts: &[&str]) -> Evidence {
        let command = CommandSpec::Shell(line.to_string());
        evidence::run_recorded(project, &command, "", "", None, artifacts, false, None).unwrap()
    }

    fn at(meta: &Evidence, name: &str) -> PathBuf {
        Path::new(meta.path.as_deref().unwrap()).join(name)
    }

    fn store(project: &Project) -> PathBuf {
        paths::evidence_dir(&project.id())
    }

    fn wrong(project: &Project, id: &str) -> String {
        altered(&evidence::load(project, id).unwrap()).unwrap_or_default()
    }

    /// Rewrite the chain's rows, as somebody who knows the format would.
    fn rewrite(project: &Project, edit: impl FnOnce(&mut Vec<Seal>)) {
        let mut rows = chain(&store(project));
        edit(&mut rows);
        let text: String = rows
            .iter()
            .map(|row| util::json_line(&serde_json::to_value(row).unwrap()).unwrap())
            .collect();
        fs::write(store(project).join(FILE), text).unwrap();
    }

    /// The digests of the files as they are now, with a seal that fits them.
    fn reseal(row: &mut Seal, meta: &Evidence) {
        let files = digests(Path::new(meta.path.as_deref().unwrap())).unwrap();
        row.digest = digest_of(&files);
        row.files = Some(files);
        row.seal = row.compute();
    }

    #[test]
    fn each_file_of_a_record_is_named_when_it_changes() {
        let (_home, project) = world("seal-files-");
        fs::create_dir(project.root.join("shots")).unwrap();
        fs::write(project.root.join("shots/one.txt"), "one").unwrap();
        for (name, change) in [
            ("output.log", "all green\n"),
            ("artifacts/shots/one.txt", "two"),
        ] {
            let meta = run(&project, "echo red", &["shots"]);
            assert!(matches!(standing(&meta), Standing::Verified(_)));
            fs::write(at(&meta, name), change).unwrap();
            assert_eq!(wrong(&project, &meta.id), format!("{name} was changed"));
            fs::remove_file(at(&meta, name)).unwrap();
            assert_eq!(wrong(&project, &meta.id), format!("{name} is gone"));
        }
        let failed = run(&project, "exit 3", &[]);
        let text = fs::read_to_string(at(&failed, "meta.json")).unwrap();
        fs::write(
            at(&failed, "meta.json"),
            text.replace("\"exit_code\": 3", "\"exit_code\": 0"),
        )
        .unwrap();
        assert_eq!(
            evidence::load(&project, &failed.id).unwrap().exit_code,
            0,
            "the edit took"
        );
        assert_eq!(wrong(&project, &failed.id), "meta.json was changed");
        assert!(evidence::load_intact(&project, &failed.id).is_err());

        let more = run(&project, "true", &["shots"]);
        fs::write(at(&more, "artifacts/planted.txt"), "x").unwrap();
        assert_eq!(wrong(&project, &more.id), "artifacts/planted.txt was added");
    }

    #[test]
    fn a_log_changed_together_with_its_digest_breaks_the_chain() {
        let (_home, project) = world("seal-chain-");
        let before = run(&project, "echo before", &[]);
        let target = run(&project, "echo red", &[]);
        let after = run(&project, "echo after", &[]);
        let last = run(&project, "echo last", &[]);
        fs::write(at(&target, "output.log"), "green\n").unwrap();

        // The digests alone: the seal of that line does not fit.
        let original = fs::read(store(&project).join(FILE)).unwrap();
        rewrite(&project, |rows| {
            let seal = rows[1].seal.clone();
            reseal(&mut rows[1], &target);
            rows[1].seal = seal;
        });
        assert_eq!(
            wrong(&project, &target.id),
            "its line in seals.jsonl was changed"
        );
        assert_eq!(
            wrong(&project, &before.id),
            "",
            "one bad line does not taint the others"
        );

        // The seal too: the next line does not fit.
        fs::write(store(&project).join(FILE), &original).unwrap();
        rewrite(&project, |rows| reseal(&mut rows[1], &target));
        assert!(wrong(&project, &target.id).contains(&format!("before {}", after.id)));

        // The next line too: the one after it does not fit.
        rewrite(&project, |rows| {
            rows[2].prev = rows[1].seal.clone();
            rows[2].seal = rows[2].compute();
        });
        assert!(wrong(&project, &target.id).contains(&format!("before {}", last.id)));
        assert_eq!(wrong(&project, &last.id), "");

        // The line removed: the record itself says there was one.
        fs::write(store(&project).join(FILE), &original).unwrap();
        rewrite(&project, |rows| drop(rows.remove(1)));
        assert_eq!(
            wrong(&project, &target.id),
            "its line in seals.jsonl is gone"
        );
    }

    /// The limit the documentation states: rebuilt to its end, the chain fits again. A seal quoted
    /// elsewhere is what still differs.
    #[test]
    fn a_chain_rebuilt_to_its_end_differs_only_from_a_quoted_seal() {
        let (_home, project) = world("seal-rebuilt-");
        let target = run(&project, "echo red", &[]);
        let last = run(&project, "echo last", &[]);
        let Standing::Verified(quoted) = standing(&last) else {
            panic!("verified")
        };
        fs::write(at(&target, "output.log"), "green\n").unwrap();
        rewrite(&project, |rows| {
            reseal(&mut rows[0], &target);
            rows[1].prev = rows[0].seal.clone();
            rows[1].seal = rows[1].compute();
        });
        assert!(matches!(standing(&target), Standing::Verified(_)));
        let Standing::Verified(now) = standing(&last) else {
            panic!("fits again")
        };
        assert_ne!(now, quoted);
    }

    #[test]
    fn a_record_from_before_there_were_digests_is_neither_changed_nor_verified() {
        let (_home, project) = world("seal-old-");
        let old = run(&project, "echo old", &[]);
        let text = fs::read_to_string(at(&old, "meta.json")).unwrap();
        let mut value: serde_json::Value = serde_json::from_str(&text).unwrap();
        value.as_object_mut().unwrap().remove("sealed");
        fs::write(at(&old, "meta.json"), value.to_string()).unwrap();
        fs::remove_file(store(&project).join(FILE)).unwrap();
        run(&project, "echo new", &[]);
        let old = evidence::load(&project, &old.id).unwrap();
        assert_eq!(standing(&old), Standing::Unverified);
        assert_eq!(standing(&old).word(), "unverified");
        assert!(evidence::load_intact(&project, &old.id).is_ok());
    }

    #[test]
    fn retention_and_a_torn_line_leave_the_chain_whole() {
        let (_home, project) = world("seal-purge-");
        let first = run(&project, "echo first", &[]);
        let day = at(&first, "").parent().unwrap().to_path_buf();
        let old_day = store(&project).join("2020-01-01");
        fs::rename(&day, &old_day).unwrap();
        let path = store(&project).join(FILE);
        util::append_text(&path, "{\"id\": \"E-torn").unwrap();
        let second = run(&project, "echo second", &[]);
        evidence::purge(&[(old_day, 0)]).unwrap();
        let rows = chain(&store(&project));
        assert_eq!(rows.len(), 2);
        assert!(rows[0].files.is_none() && rows[1].files.is_some());
        run(&project, "echo third", &[]);
        assert_eq!(wrong(&project, &second.id), "");
    }

    #[test]
    fn runs_recorded_at_the_same_time_form_one_chain() {
        let (_home, project) = world("seal-together-");
        let store = store(&project);
        let made: Vec<Evidence> = (0..4).map(|_| run(&project, "true", &[])).collect();
        fs::remove_file(store.join(FILE)).unwrap();
        std::thread::scope(|scope| {
            for meta in &made {
                let store = &store;
                scope.spawn(move || {
                    add(
                        store,
                        &meta.id,
                        &meta.started,
                        Path::new(meta.path.as_deref().unwrap()),
                    )
                    .unwrap()
                });
            }
        });
        for meta in &made {
            assert!(matches!(standing(meta), Standing::Verified(_)));
        }
    }

    #[test]
    fn an_artifact_that_cannot_be_kept_is_on_the_record_with_the_reason() {
        let (_home, project) = world("seal-artifacts-");
        fs::create_dir(project.root.join("other")).unwrap();
        fs::write(project.root.join("kept.txt"), "first").unwrap();
        fs::write(project.root.join("other/kept.txt"), "second").unwrap();
        let meta = run(
            &project,
            "true",
            &["kept.txt", "missing.png", "other/kept.txt"],
        );
        let read = evidence::load(&project, &meta.id).unwrap();
        assert_eq!(read.artifacts, ["kept.txt"]);
        let lost: Vec<(&str, &str)> = read
            .artifacts_not_kept
            .iter()
            .map(|one| (one.path.as_str(), one.why.as_str()))
            .collect();
        assert_eq!(
            lost,
            [
                ("missing.png", "no such file or directory"),
                (
                    "other/kept.txt",
                    "another artifact of this run has the same name"
                ),
            ]
        );
        assert_eq!(
            fs::read_to_string(at(&meta, "artifacts/kept.txt")).unwrap(),
            "first"
        );
    }

    #[test]
    fn an_unreadable_or_removed_record_is_altered_and_a_legacy_one_is_not() {
        let (_home, project) = world("seal-unreadable-");
        let meta = run(&project, "echo kept", &[]);
        let directory = Path::new(meta.path.as_deref().unwrap()).to_path_buf();
        let altered = evidence::altered_here(&project, &meta.id);
        assert_eq!(altered, None, "intact");

        // meta.json is no longer JSON: the chain still knows the record by its directory.
        fs::write(at(&meta, "meta.json"), "{broken").unwrap();
        let why = evidence::altered_here(&project, &meta.id).unwrap();
        assert!(why.contains("meta.json cannot be read"), "{why}");
        assert!(why.contains("meta.json was changed"), "{why}");
        assert!(matches!(standing_at(&directory), Standing::Altered(_)));
        assert!(evidence::load_intact(&project, &meta.id).is_err());

        // The directory is gone, but the chain still holds digests for it.
        fs::remove_dir_all(&directory).unwrap();
        let why = evidence::altered_here(&project, &meta.id).unwrap();
        assert!(why.contains("seals.jsonl holds digests"), "{why}");

        // A record from before digests, with no chain line, is unknown rather than altered.
        let old = run(&project, "echo old", &[]);
        let old_dir = Path::new(old.path.as_deref().unwrap()).to_path_buf();
        rewrite(&project, |rows| rows.retain(|row| row.id != old.id));
        fs::remove_dir_all(&old_dir).unwrap();
        assert_eq!(evidence::altered_here(&project, &old.id), None);
    }
}

//! Optional, operator-owned checks for recurring, objectively testable files.
//! No program, labels or verdicts supplied by the task are executed or trusted.
use crate::{
    paths, table_check,
    tasks::{Item, Task},
    util,
};
use serde::Deserialize;
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
};

const PIN: &str = "file_check_v1";
const LIMIT: u64 = 1 << 20;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Contract {
    root: PathBuf,
    file: PathBuf,
    item: String,
    rules: table_check::Rules,
    positive: Vec<String>,
    negative: Vec<String>,
    #[serde(default)]
    accept_delivery: bool,
}

fn read(path: &Path, limit: u64) -> Result<String, String> {
    if !path.is_absolute() || path.canonicalize().ok().as_deref() != Some(path) || !path.is_file() {
        return Err("expected a canonical regular file".into());
    }
    let mut content = String::new();
    fs::File::open(path)
        .and_then(|f| f.take(limit + 1).read_to_string(&mut content))
        .map_err(|_| "cannot read UTF-8 file")?;
    if content.len() as u64 > limit {
        return Err("file exceeds size limit".into());
    }
    Ok(content)
}

fn registry() -> PathBuf {
    util::realpath(paths::engineer_config().parent().unwrap()).join("file-checks.json")
}

fn load() -> Result<(String, Vec<Contract>), String> {
    let path = registry();
    let content = read(&path, 4 * LIMIT).map_err(|e| format!("file-checks.json: {e}"))?;
    let contracts: Vec<Contract> = serde_json::from_str(&content).map_err(|e| {
        format!(
            "invalid file-checks.json at line {}, column {}",
            e.line(),
            e.column()
        )
    })?;
    Ok((util::digest(&content, 64), contracts))
}

// An engineer can tighten checks locally. Delegation also requires an independent
// installation outside the checkout and engineer home, both at creation and use.
#[cfg(unix)]
fn approved(digest: &str) -> bool {
    use std::os::unix::fs::MetadataExt;
    let Ok(base) = Path::new("/etc").canonicalize() else {
        return false;
    };
    let policy = base.join("harness/approved-file-checks");
    if !policy.ancestors().all(|p| {
        p.symlink_metadata()
            .is_ok_and(|m| m.uid() == 0 && m.mode() & 0o022 == 0 && !m.file_type().is_symlink())
    }) {
        return false;
    }
    read(&policy, 65536).is_ok_and(|s| s.lines().any(|line| line.trim() == digest))
}
#[cfg(not(unix))]
fn approved(_: &str) -> bool {
    false
}

fn delegated(item: &Item, rule: &Contract, digest: &str) -> bool {
    rule.accept_delivery
        && rule.rules.closed()
        && item.rest[PIN]["approved"] == true
        && approved(digest)
}

/// Bind the original item to an exact root and file, before the first task save.
/// Never adopt a rule introduced later. Keep the control documents out of task records.
pub(crate) fn freeze(task: &mut Task) -> util::Result<()> {
    match registry().symlink_metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e.into()),
        Ok(_) => {}
    }
    let (digest, contracts) = load().map_err(util::HarnessError::new)?;
    let root = util::realpath(Path::new(&task.root));
    for contract in contracts.iter().filter(|c| c.root == root) {
        for item in task
            .dod
            .iter_mut()
            .filter(|i| i.text == contract.item && i.check.is_empty())
        {
            if bound(item) || !contract.file.is_absolute() {
                crate::bail!(
                    "file-checks.json: ambiguous item or non-absolute file for {}",
                    item.id
                );
            }
            item.rest.insert(
                PIN.into(),
                serde_json::json!({"digest":digest, "file":contract.file,"approved":contract.accept_delivery && contract.rules.closed() && approved(&digest)}),
            );
        }
    }
    Ok(())
}

pub(crate) fn bound(item: &Item) -> bool {
    item.rest.contains_key(PIN)
}

pub(crate) fn covers(item: &Item, file: &Path) -> bool {
    bound(item) && item.rest[PIN]["file"].as_str() == file.to_str()
}

fn contract(item: &Item, root: &Path) -> Result<(String, Contract), String> {
    let pin = item.rest.get(PIN).ok_or("missing file check")?;
    let (digest, all) = load()?;
    if pin["digest"].as_str() != Some(&digest) {
        return Err("file-checks.json changed after task creation; restore the original or start a new task".into());
    }
    let root = util::realpath(root);
    let rule = all
        .into_iter()
        .find(|c| c.root == root && c.item == item.text && c.file.to_str() == pin["file"].as_str())
        .ok_or("file check scope changed")?;
    Ok((digest, rule))
}

impl Contract {
    fn qualify(&self) -> Result<(), String> {
        if self.positive.is_empty() || self.negative.is_empty() {
            return Err(
                "unqualified verifier: both positive and negative controls are required".into(),
            );
        }
        for (i, sample) in self.positive.iter().enumerate() {
            if table_check::check(&self.rules, sample).is_err() {
                return Err(format!(
                    "unqualified verifier: rejected positive control {}",
                    i + 1
                ));
            }
        }
        for (i, sample) in self.negative.iter().enumerate() {
            if sample.is_empty() || sample.len() as u64 > LIMIT {
                return Err("invalid negative control".into());
            }
            if table_check::check(&self.rules, sample).is_ok() {
                return Err(format!(
                    "unqualified verifier: accepted negative control {}",
                    i + 1
                ));
            }
        }
        Ok(())
    }

    fn judge(&self, digest: &str) -> Result<String, String> {
        self.qualify()?;
        let bytes = read(&self.file, LIMIT)?;
        if self
            .positive
            .iter()
            .any(|sample| sample.trim() == bytes.trim())
        {
            return Err("candidate duplicates a positive control".into());
        }
        let receipt = format!(
            "contract {digest}, file {}, controls +{}/-{}",
            util::digest(&bytes, 64),
            self.positive.len(),
            self.negative.len()
        );
        table_check::check(&self.rules, &bytes).map_err(|why| format!("{why} ({receipt})"))?;
        Ok(format!("table verified ({receipt})"))
    }
}

pub(crate) fn check(item: &Item, root: &Path) -> Result<String, String> {
    let (digest, rule) = contract(item, root)?;
    let receipt = rule.judge(&digest)?;
    if let Some(review) = &item.review {
        if Path::new(&review.file) != rule.file {
            return Err("review must cover the configured file".into());
        }
    } else if !delegated(item, &rule, &digest) {
        return Err(format!(
            "{receipt}. Independent review required for {}. Run harness dod review {} --file {}",
            rule.file.display(),
            item.id,
            rule.file.display()
        ));
    }
    Ok(receipt)
}

/// Only a delegation for this exact file may satisfy an output review. A matching rule
/// that fails is a veto, never an invitation to collect a second agent's signature.
pub(crate) fn delivery(task: &Task, file: &Path) -> Option<Result<String, String>> {
    let mut delegated = None;
    let mut needs_review = false;
    for item in task
        .dod
        .iter()
        .filter(|i| bound(i) && i.rest[PIN]["file"].as_str() == file.to_str())
    {
        let (digest, rule) = match contract(item, Path::new(&task.root)) {
            Ok(rule) => rule,
            Err(e) => return Some(Err(e)),
        };
        match rule.judge(&digest) {
            Err(e) => return Some(Err(e)),
            Ok(receipt) if self::delegated(item, &rule, &digest) => delegated = Some(Ok(receipt)),
            Ok(_) => needs_review = true,
        }
    }
    if needs_review {
        return None;
    }
    delegated.filter(|_| {
        !task.dod.iter().any(|item| {
            !item.signer.is_empty()
                || item
                    .review
                    .as_ref()
                    .is_some_and(|r| Path::new(&r.file) == file)
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::Home;
    use serde_json::json;

    #[test]
    fn file_check_requires_discriminating_controls_and_current_bytes() {
        let home = Home::new("machine-check-");
        let root = home.dir.path().canonicalize().unwrap();
        let file = root.join("table.md");
        fs::create_dir_all(registry().parent().unwrap()).unwrap();
        let good = "|Name|\n|---|\n|A|\n|B|";
        let duplicate = "|Name|\n|---|\n|A|\n|A|";
        let policy = |unique: bool, delegate: bool| {
            json!([{
                "root":root,"file":file,"item":"table","accept_delivery":delegate,
                "rules":{"rows":2,"columns":[{"name":"Name","unique":unique,"allowed":["A","B","C"]}]},
                "positive":[good],"negative":[duplicate]
            }])
            .to_string()
        };
        let mut original = Task::default();
        original.root = root.display().to_string();
        original.dod.push(Item {
            id: "D1".into(),
            text: "table".into(),
            ..Item::default()
        });
        original.expected.push(format!("file={}", file.display()));
        freeze(&mut original).unwrap();
        fs::write(&file, good.replace('A', "C")).unwrap();
        let mut open: serde_json::Value = serde_json::from_str(&policy(true, true)).unwrap();
        open[0]["rules"]["columns"][0]
            .as_object_mut()
            .unwrap()
            .remove("allowed");
        fs::write(registry(), open.to_string()).unwrap();
        let mut free = original.clone();
        freeze(&mut free).unwrap();
        assert!(check(&free.dod[0], &root)
            .unwrap_err()
            .contains("Independent review required"));
        assert!(delivery(&free, &file).is_none());
        let (request, _) = crate::tasks::require_output(&mut free, &file, "writer").unwrap();
        assert_eq!(request.id, "D1");
        assert_eq!(free.dod.len(), 1);
        for (unique, delegate) in [(false, true), (true, false), (true, true)] {
            fs::write(registry(), policy(unique, delegate)).unwrap();
            assert!(delivery(&original, &file).is_none());
            let mut task = original.clone();
            freeze(&mut task).unwrap();
            let judge = || check(&task.dod[0], &root);
            if !unique {
                assert!(judge().unwrap_err().contains("accepted negative control"));
                continue;
            }
            assert!(judge().unwrap_err().contains("Independent review required"));
            assert!(!crate::expected::gaps(&task).is_empty());
            if !delegate {
                continue;
            }
            assert!(delivery(&task, &file).is_none());
            let mut forged = task.clone();
            forged.dod[0].rest.get_mut(PIN).unwrap()["approved"] = json!(true);
            assert!(delivery(&forged, &file).is_none());
            assert!(crate::tasks::dod_waive(&mut task.clone(), "D1", "reader agrees").is_err());
            let mut signed = task.clone();
            signed.dod[0].signer = "owner".into();
            assert!(delivery(&signed, &file).is_none());
            for bad in [good, duplicate, "This is an isolated review fixture."] {
                fs::write(&file, bad).unwrap();
                assert!(judge().is_err());
                assert!(delivery(&task, &file).unwrap().is_err());
                assert!(!crate::expected::gaps(&task).is_empty());
                assert!(crate::delivery::require(
                    &mut task.clone(),
                    std::slice::from_ref(&file),
                    "reader"
                )
                .unwrap()
                .is_some());
            }
            fs::write(registry(), policy(false, true)).unwrap();
            assert!(judge().unwrap_err().contains("changed"));
            fs::remove_file(registry()).unwrap();
            assert!(judge().is_err());
        }
    }
}

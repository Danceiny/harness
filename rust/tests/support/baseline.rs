//! Golden areas replay in parallel. Share one byte-for-byte inventory and serialize
//! only the final check and any explicitly selected recording, never the replays.
use serde_json::Value;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

type Files = BTreeMap<PathBuf, Vec<u8>>;
static BASELINE: OnceLock<Mutex<Files>> = OnceLock::new();

fn snapshot(root: &Path) -> Result<Files, String> {
    let mut files = Files::new();
    let mut dirs = vec![root.to_owned()];
    while let Some(dir) = dirs.pop() {
        let entries = fs::read_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        for entry in entries {
            let entry = entry.map_err(|e| e.to_string())?;
            let path = entry.path();
            let kind = entry.file_type().map_err(|e| e.to_string())?;
            if kind.is_dir() {
                dirs.push(path);
            } else if kind.is_file() {
                let bytes = fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
                files.insert(path, bytes);
            } else {
                return Err(format!("unexpected fixture type: {}", path.display()));
            }
        }
    }
    Ok(files)
}

pub fn begin() {
    BASELINE.get_or_init(|| Mutex::new(snapshot(&super::golden_dir()).unwrap()));
}

pub fn finish(area: &str, entries: &[(String, Value)]) -> Result<(), String> {
    let mut files = BASELINE.get().expect("begin before replay").lock().unwrap();
    check(
        &mut files,
        &super::golden_dir(),
        area,
        entries,
        crate::accepts,
    )
}

fn check(
    files: &mut Files,
    root: &Path,
    area: &str,
    entries: &[(String, Value)],
    accepts: impl Fn(&str) -> bool,
) -> Result<(), String> {
    let current = snapshot(root)?;
    for path in current.keys().chain(files.keys()) {
        if current.get(path) != files.get(path) {
            return Err(format!("replay changed fixture: {}", path.display()));
        }
    }
    if entries.is_empty() {
        return Ok(());
    }
    let path = root.join("expected").join(format!("{area}.json"));
    let mut wanted: Value = serde_json::from_slice(&files[&path]).map_err(|e| e.to_string())?;
    for (id, result) in entries {
        if !accepts(id) {
            return Err(format!("unselected recording: {id}"));
        }
        wanted["cases"][id] = result.clone();
    }
    super::record_in(&path, entries)?;
    let recorded = fs::read(&path).map_err(|e| e.to_string())?;
    if serde_json::from_slice::<Value>(&recorded).map_err(|e| e.to_string())? != wanted {
        return Err(format!(
            "recording changed unrelated cases: {}",
            path.display()
        ));
    }
    files.insert(path, recorded);
    Ok(())
}

#[test]
fn replay_rejects_changes_even_outside_the_area_under_test() {
    let root = super::unique("golden-replay-check");
    fs::create_dir(&root).unwrap();
    let file = root.join("cases.json");
    fs::write(&file, "original").unwrap();
    let mut files = snapshot(&root).unwrap();
    let mut unchanged = || check(&mut files, &root, "sample", &[], |_| true);
    unchanged().unwrap();
    fs::write(&file, "modified").unwrap();
    assert!(unchanged().unwrap_err().contains("cases.json"));
    fs::remove_file(&file).unwrap();
    assert!(unchanged().unwrap_err().contains("cases.json"));
    fs::write(&file, "original").unwrap();
    fs::write(root.join("extra"), "").unwrap();
    assert!(unchanged().unwrap_err().contains("extra"));
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn recording_advances_only_the_selected_case_for_other_parallel_areas() {
    let root = super::unique("golden-accept-check");
    fs::create_dir(&root).unwrap();
    fs::create_dir(root.join("expected")).unwrap();
    let path = root.join("expected/sample.json");
    let initial = serde_json::json!({"area":"sample","cases":{"a":{"exit":1},"b":{"exit":2}}});
    fs::write(&path, serde_json::to_vec_pretty(&initial).unwrap()).unwrap();
    let mut files = snapshot(&root).unwrap();
    let entries = [(
        "a".into(),
        serde_json::json!({"expect":[],"after":{"result":"ok"}}),
    )];
    assert!(check(&mut files, &root, "sample", &entries, |id| id == "b").is_err());
    check(&mut files, &root, "sample", &entries, |id| id == "a").unwrap();
    check(&mut files, &root, "other", &[], |_| false).unwrap();
    let changed: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(changed["cases"]["a"], entries[0].1);
    assert_eq!(changed["cases"]["b"], initial["cases"]["b"]);
    fs::write(&path, serde_json::to_vec_pretty(&initial).unwrap()).unwrap();
    assert!(check(&mut files, &root, "sample", &entries, |_| true).is_err());
    fs::remove_dir_all(root).unwrap();
}

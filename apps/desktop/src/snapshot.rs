//! A startup hint, never the authoritative Board. Keep only aggregate counts.
//! Resolve a scope only for an explicit or sole engineer. In particular, never
//! guess the active engineer on a shared machine while waiting for the CLI.
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Snapshot {
    pub(crate) at: u64,
    pub(crate) open: usize,
    pub(crate) blocked: usize,
    pub(crate) closed: usize,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    identity: Vec<u8>,
    summary: Snapshot,
}

struct Scope {
    home: PathBuf,
    identity: Vec<u8>,
}

impl Scope {
    fn current() -> Option<Self> {
        let home = match std::env::var_os("HARNESS_HOME").filter(|v| !v.is_empty()) {
            Some(path) => PathBuf::from(path),
            None => PathBuf::from(std::env::var_os("HOME")?).join(".harness"),
        };
        // Relative paths and shell expansion belong to the CLI.
        if !home.is_absolute() {
            return None;
        }
        let engineer = std::env::var_os("HARNESS_ENGINEER").unwrap_or_default();
        Self::resolve(&home, engineer.to_str()?.trim())
    }

    fn resolve(machine: &Path, selected: &str) -> Option<Self> {
        let mut found = None;
        for entry in fs::read_dir(machine.join("engineers")).ok()? {
            let entry = entry.ok()?;
            if !selected.is_empty() && entry.file_name() != selected {
                continue;
            }
            let config = entry.path().join("engineer.toml");
            if !config.try_exists().ok()? {
                continue;
            }
            if found.is_some() || !entry.file_type().ok()?.is_dir() {
                return None;
            }
            let meta = fs::symlink_metadata(&config).ok()?;
            if !meta.is_file() || meta.len() > 1024 * 1024 {
                return None;
            }
            let bytes = fs::read(config).ok()?;
            let identity = aws_lc_rs::digest::digest(&aws_lc_rs::digest::SHA256, &bytes);
            found = Some(Self {
                home: entry.path(),
                identity: identity.as_ref().to_vec(),
            });
        }
        found
    }

    fn file(&self) -> PathBuf {
        self.home.join("desktop-summary-v1.json")
    }

    fn load(&self, now: u64) -> Option<Snapshot> {
        let file = self.file();
        let meta = fs::symlink_metadata(&file).ok()?;
        if !meta.is_file() || meta.len() > 1024 {
            return None;
        }
        let entry: Entry = serde_json::from_slice(&fs::read(file).ok()?).ok()?;
        let summary = entry.summary;
        (entry.identity == self.identity
            && now.checked_sub(summary.at)? <= 86400
            && summary.blocked <= summary.open)
            .then_some(summary)
    }

    fn save(&self, board: &Value, at: u64) -> Option<()> {
        if Path::new(board["engineer"]["home"].as_str()?) != self.home {
            return None;
        }
        let open = board["open"].as_array()?;
        let summary = Snapshot {
            at,
            open: open.len(),
            blocked: open
                .iter()
                .filter(|task| task["blocked"].is_object())
                .count(),
            closed: board["closed"].as_array()?.len(),
        };
        if self.load(at).is_some_and(|last| {
            last.open == summary.open
                && last.closed == summary.closed
                && last.blocked == summary.blocked
                && at - last.at < 300
        }) {
            return Some(());
        }
        let bytes = serde_json::to_vec(&Entry {
            identity: self.identity.clone(),
            summary,
        })
        .ok()?;
        let tmp = self
            .home
            .join(format!(".desktop-summary-{}.tmp", std::process::id()));
        let mut options = fs::OpenOptions::new();
        options.create_new(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        use std::io::Write;
        let mut file = options.open(&tmp).ok()?;
        let result = file.write_all(&bytes);
        drop(file);
        if result.and_then(|_| fs::rename(&tmp, self.file())).is_err() {
            let _ = fs::remove_file(tmp);
            return None;
        }
        Some(())
    }
}

fn now() -> Option<u64> {
    Some(SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs())
}

pub(crate) fn remember(board: &Value) {
    if let (Some(scope), Some(at)) = (Scope::current(), now()) {
        scope.save(board, at);
    }
}

#[tauri::command(async)]
pub(crate) fn startup_snapshot() -> Option<Snapshot> {
    Scope::current()?.load(now()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summary_excludes_task_content_and_never_crosses_accounts() {
        let machine = std::env::temp_dir().join(format!(
            "desktop-summary-{}-{:?}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let home = machine.join("engineers/first");
        fs::create_dir_all(&home).unwrap();
        fs::write(home.join("engineer.toml"), "user-a").unwrap();
        let first = Scope::resolve(&machine, "").unwrap();
        let board = serde_json::json!({"engineer":{"home":home}, "open":[
            {"title":"secret", "blocked":{"reason":"private"}}], "closed":[]});
        first.save(&board, 100).unwrap();
        let bytes = fs::read_to_string(first.file()).unwrap();
        assert!(!bytes.contains("secret") && !bytes.contains("user-a"));
        let summary = first.load(101).unwrap();
        assert_eq!((summary.open, summary.blocked, summary.closed), (1, 1, 0));
        assert!(first.load(99).is_none());
        assert!(first.load(86501).is_none());
        let other = machine.join("engineers/second");
        fs::create_dir_all(&other).unwrap();
        fs::write(other.join("engineer.toml"), "user-b").unwrap();
        assert!(Scope::resolve(&machine, "").is_none());
        let second = Scope::resolve(&machine, "second").unwrap();
        assert!(second.save(&board, 110).is_none());
        assert!(second.load(111).is_none());
        fs::write(home.join("engineer.toml"), "changed").unwrap();
        assert!(Scope::resolve(&machine, "first")
            .unwrap()
            .load(111)
            .is_none());
        fs::write(first.file(), "{").unwrap();
        assert!(first.load(111).is_none());
        fs::remove_dir_all(machine).unwrap();
    }
}

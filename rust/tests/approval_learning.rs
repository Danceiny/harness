//! Exercise the real CLI against an isolated, synthetic approval history.
use serde_json::{json, Value};
use std::{fs, path::PathBuf, process::Command};

struct Home(PathBuf);

impl Drop for Home {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

impl Home {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "harness-approval-{}",
            harness::util::random_hex(12).unwrap()
        ));
        fs::create_dir_all(path.join("user/repo")).unwrap();
        let home = Self(path.canonicalize().unwrap());
        home.run("git", &["init", "-q", "-b", "main"]);
        home.run(env!("CARGO_BIN_EXE_harness"), &["setup", "--name", "ada"]);
        home.run(
            env!("CARGO_BIN_EXE_harness"),
            &["init", "--verify", "true", "--id", "demo"],
        );
        home
    }

    fn run(&self, program: &str, args: &[&str]) -> Vec<u8> {
        let out = Command::new(program)
            .args(args)
            .current_dir(self.0.join("user/repo"))
            .env_clear()
            .env("HARNESS_PATIENCE", "600")
            .env("PATH", std::env::var_os("PATH").unwrap())
            .env("HOME", self.0.join("user"))
            .env("HARNESS_HOME", self.0.join("home"))
            .env("HARNESS_NOW", "2027-01-02T00:00:00Z")
            .env("HARNESS_DISTILL", "on")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?}: {out:?}");
        assert!(!String::from_utf8_lossy(&out.stderr).contains("private-fixture"));
        out.stdout
    }
}

#[test]
fn replay_uses_only_answers_known_at_request_time_and_leaves_authority_untouched() {
    let home = Home::new();
    let project = format!("demo@{}", harness::paths::place(&home.0.join("user/repo")));
    let mut ledger = json!({"requests": {}, "grants": [], "streaks": {}, "agents": []});
    let at = |minute: u8| format!("2027-01-01T00:{minute:02}:00Z");
    let mut record = |repo: &str, created: u8, decided: u8, state: &str, via: &str| {
        let id = format!("R-20270101-{created:06x}");
        ledger["requests"][&id] = json!({
            "id": id, "project": repo, "scenario": "shared-change",
            "scope": "publish:private-fixture", "what": "private-fixture content",
            "command": "echo private-fixture", "note": "private-fixture note",
            "origin": "declared", "state": state, "via": via, "once": true,
            "created": at(created), "decided": at(decided),
        });
    };
    // Same project name elsewhere must neither count nor prime this history.
    record("demo@other", 0, 1, "denied", "tty");
    record(&project, 2, 8, "used", "tty");
    record(&project, 3, 7, "used", "tty"); // At 00:03 the 00:02 question was unanswered.
    record(&project, 7, 9, "used", "tty"); // A same-second answer is too late to use.
    record(&project, 10, 11, "expired", ""); // Unanswered expiry has no label.
    record(&project, 12, 13, "expired", "tty"); // Human approval expired before use.
    record(&project, 14, 15, "denied", "tty"); // A real error against the prior consensus.
    record(&project, 16, 17, "used", "tty"); // Conflicting history requires abstention.
    record(&project, 18, 19, "withdrawn", "asker");
    record(&project, 20, 19, "used", "tty"); // Malformed decision predating its request.
    let path = home.0.join("home/engineers/default/auth.json");
    let bytes = serde_json::to_vec(&ledger).unwrap();
    fs::write(&path, &bytes).unwrap();

    let stdout = home.run(env!("CARGO_BIN_EXE_harness"), &["auth", "replay"]);
    assert!(!String::from_utf8_lossy(&stdout).contains("private-fixture"));
    let report: Value = serde_json::from_slice(&stdout).unwrap();
    for (key, count) in [
        ("total", 9),
        ("labeled", 6),
        ("unscored_or_duplicate", 3),
        ("denied", 1),
        ("correct", 1),
        ("wrong", 1),
        ("abstained", 4),
    ] {
        assert_eq!(report[key], count, "{key}: {report}");
    }
    assert_eq!(report["exact"]["false_positive"], 1);
    assert_eq!(report["target_met"], false);
    let all = home.run(
        env!("CARGO_BIN_EXE_harness"),
        &["auth", "replay", "--everywhere"],
    );
    let combined: Value = serde_json::from_slice(&all).unwrap();
    assert_eq!(combined["total"], 10);
    assert_eq!(combined["wrong"], 1);
    assert_eq!(combined["correct"], 1);
    assert_eq!(combined["abstained"], 5);
    assert_eq!(fs::read(path).unwrap(), bytes);
}

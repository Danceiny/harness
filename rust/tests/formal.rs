//! `harness formal init|check` end to end with the real binary and a fake `tlc` on PATH.
//!
//! TLC is not installed on every machine that runs the suite, so these tests put a small script
//! named `tlc` first on PATH and have it answer like TLC: exit 0 with "No error has been found",
//! exit 12 with an invariant violation, or exit 150 with a parse error. A real TLC run is a
//! separate CI job (see `.github/workflows/ci.yml`, job `formal`).
#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

const BIN: &str = env!("CARGO_BIN_EXE_harness");

struct Scratch {
    base: PathBuf,
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.base);
    }
}

impl Scratch {
    fn new(name: &str) -> Scratch {
        let base =
            std::env::temp_dir().join(format!("harness-formal-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(base.join("repo")).unwrap();
        fs::create_dir_all(base.join("home")).unwrap();
        Scratch { base }
    }

    fn repo(&self) -> PathBuf {
        self.base.join("repo")
    }

    fn home(&self) -> PathBuf {
        self.base.join("home")
    }

    /// Write an executable `tlc` script in a fresh bin directory and return its path.
    fn fake_tlc(&self, name: &str, script: &str) -> PathBuf {
        let bin = self.base.join(format!("bin-{name}"));
        fs::create_dir_all(&bin).unwrap();
        let path = bin.join("tlc");
        fs::write(&path, format!("#!/bin/sh\n{script}\n")).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        bin
    }

    fn run(&self, path: &Path, args: &[&str]) -> (i32, String, String) {
        let mut command = Command::new(BIN);
        command
            .args(args)
            .current_dir(self.repo())
            .env_clear()
            .env("HARNESS_PATIENCE", "600")
            .env("PATH", path)
            .env("HOME", self.base.join("user-home"))
            .env("HARNESS_HOME", self.home())
            .env("LANG", "en_US.UTF-8")
            .env("TZ", "UTC");
        let out = command.output().expect("the harness binary runs");
        (
            out.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    }
}

fn real_path(extra: &Path) -> String {
    format!(
        "{}:{}",
        extra.display(),
        std::env::var("PATH").unwrap_or_default()
    )
}

#[test]
fn init_writes_a_module_named_after_its_file_for_any_legal_name() {
    let scratch = Scratch::new("names");
    let (code, out, err) = scratch.run(
        &PathBuf::from(real_path(&scratch.base)),
        &["formal", "init", "retry-queue"],
    );
    assert_eq!(code, 0, "{out}{err}");
    let dir = scratch.repo().join(".harness/formal/retry-queue");
    for file in [
        "retry_queue.tla",
        "retry_queue_broken.tla",
        "retry_queue.cfg",
        "README.md",
    ] {
        assert!(
            dir.join(file).is_file(),
            "missing {}",
            dir.join(file).display()
        );
    }
    let model = fs::read_to_string(dir.join("retry_queue.tla")).unwrap();
    assert!(
        model.starts_with("---- MODULE retry_queue ----\n"),
        "{model}"
    );
    assert!(model.contains("INVARIANT") == false);
    let broken = fs::read_to_string(dir.join("retry_queue_broken.tla")).unwrap();
    assert!(
        broken.starts_with("---- MODULE retry_queue_broken ----\n"),
        "{broken}"
    );
    let cfg = fs::read_to_string(dir.join("retry_queue.cfg")).unwrap();
    assert!(cfg.contains("INVARIANT Bound"), "{cfg}");

    for (name, module) in [
        ("9lives", "m_9lives"),
        ("module", "m_module"),
        ("payment-client", "payment_client"),
    ] {
        let (code, out, err) = scratch.run(
            &PathBuf::from(real_path(&scratch.base)),
            &["formal", "init", name],
        );
        assert_eq!(code, 0, "{name}: {out}{err}");
        let dir = scratch.repo().join(format!(".harness/formal/{name}"));
        assert!(
            dir.join(format!("{module}.tla")).is_file(),
            "{name}: {module}.tla"
        );
        let text = fs::read_to_string(dir.join(format!("{module}.tla"))).unwrap();
        assert!(
            text.starts_with(&format!("---- MODULE {module} ----\n")),
            "{text}"
        );
        assert!(dir.join(format!("{module}_broken.tla")).is_file());
        assert!(dir.join(format!("{module}.cfg")).is_file());
    }

    let (code, out, err) = scratch.run(
        &PathBuf::from(real_path(&scratch.base)),
        &["formal", "init", "retry-queue"],
    );
    assert_ne!(code, 0, "a second init must refuse to overwrite");
    assert!(
        format!("{out}{err}").contains("already exists"),
        "{out}{err}"
    );
}

#[test]
fn check_passes_when_the_model_holds_and_the_broken_variant_violates() {
    let scratch = Scratch::new("pass");
    let path = PathBuf::from(real_path(&scratch.base));
    assert_eq!(scratch.run(&path, &["formal", "init", "retry-queue"]).0, 0);
    let bin = scratch.fake_tlc(
        "pass",
        "case \"$*\" in\n  *_broken.tla*) echo 'Error: Invariant Bound is violated.'; exit 12 ;;\n  *) echo 'Model checking completed. No error has been found.'; exit 0 ;;\nesac",
    );
    let (code, out, err) = scratch.run(
        &PathBuf::from(real_path(&bin)),
        &["formal", "check", "retry-queue"],
    );
    assert_eq!(code, 0, "{out}{err}");
    assert!(out.contains("retry_queue.tla holds"), "{out}");
    assert!(
        out.contains("retry_queue_broken.tla violates a property"),
        "{out}"
    );
    assert!(
        out.contains("model retry_queue.tla: exit 0 (held)"),
        "{out}"
    );
    assert!(
        out.contains("broken variant retry_queue_broken.tla: exit 12 (violated a property)"),
        "{out}"
    );
}

#[test]
fn check_fails_on_a_parse_error_in_the_model_or_the_broken_variant() {
    let scratch = Scratch::new("parse");
    let path = PathBuf::from(real_path(&scratch.base));
    assert_eq!(scratch.run(&path, &["formal", "init", "parse-model"]).0, 0);

    let main_parse = scratch.fake_tlc(
        "main-parse",
        "echo '***Parse Error***'\necho 'Error: Parsing or semantic analysis failed.'\nexit 150",
    );
    let (code, out, err) = scratch.run(
        &PathBuf::from(real_path(&main_parse)),
        &["formal", "check", "parse-model"],
    );
    assert_eq!(
        code, 1,
        "a parse error in the model is a failure: {out}{err}"
    );
    assert!(out.contains("did not parse"), "{out}");
    assert!(
        out.contains("a parse error is a failure, not a pass"),
        "{out}"
    );

    let broken_parse = scratch.fake_tlc(
        "broken-parse",
        "case \"$*\" in\n  *_broken.tla*) echo '***Parse Error***'; echo 'Error: Parsing or semantic analysis failed.'; exit 150 ;;\n  *) echo 'Model checking completed. No error has been found.'; exit 0 ;;\nesac",
    );
    let (code, out, err) = scratch.run(
        &PathBuf::from(real_path(&broken_parse)),
        &["formal", "check", "parse-model"],
    );
    assert_eq!(
        code, 1,
        "a parse error in the broken variant is not a violation: {out}{err}"
    );
    assert!(out.contains("did not parse"), "{out}");
    assert!(
        out.contains("a parse error is not a property violation"),
        "{out}"
    );
}

#[test]
fn check_fails_when_the_model_violates_or_the_broken_variant_passes() {
    let scratch = Scratch::new("violate");
    let path = PathBuf::from(real_path(&scratch.base));
    assert_eq!(scratch.run(&path, &["formal", "init", "bad-model"]).0, 0);

    let main_violates = scratch.fake_tlc(
        "main-violates",
        "echo 'Error: Invariant Bound is violated.'; exit 12",
    );
    let (code, out, err) = scratch.run(
        &PathBuf::from(real_path(&main_violates)),
        &["formal", "check", "bad-model"],
    );
    assert_eq!(code, 1, "{out}{err}");
    assert!(out.contains("violates a property"), "{out}");

    let broken_holds = scratch.fake_tlc(
        "broken-holds",
        "echo 'Model checking completed. No error has been found.'; exit 0",
    );
    let (code, out, err) = scratch.run(
        &PathBuf::from(real_path(&broken_holds)),
        &["formal", "check", "bad-model"],
    );
    assert_eq!(
        code, 1,
        "a broken variant that passes proves nothing: {out}{err}"
    );
    assert!(
        out.contains("its property does not catch the fault"),
        "{out}"
    );
}

#[test]
fn check_refuses_a_model_with_no_property_before_running_tlc() {
    let scratch = Scratch::new("empty");
    let path = PathBuf::from(real_path(&scratch.base));
    assert_eq!(scratch.run(&path, &["formal", "init", "empty-model"]).0, 0);
    fs::write(
        scratch
            .repo()
            .join(".harness/formal/empty-model/empty_model.cfg"),
        "SPECIFICATION Spec\n\\* INVARIANT Bound\n",
    )
    .unwrap();
    let marker = scratch.base.join("tlc-ran");
    let bin = scratch.fake_tlc(
        "marker",
        &format!(
            "touch '{}'\necho 'No error has been found.'\nexit 0",
            marker.display()
        ),
    );
    let (code, out, err) = scratch.run(
        &PathBuf::from(real_path(&bin)),
        &["formal", "check", "empty-model"],
    );
    assert_eq!(code, 1, "{out}{err}");
    let said = format!("{out}{err}");
    assert!(said.contains("no invariant or property"), "{said}");
    assert!(!marker.exists(), "TLC ran on a model with nothing to check");
}

#[test]
fn check_names_a_missing_tlc_instead_of_passing() {
    let scratch = Scratch::new("missing-tlc");
    let path = PathBuf::from(real_path(&scratch.base));
    assert_eq!(scratch.run(&path, &["formal", "init", "no-tlc"]).0, 0);
    let empty_bin = scratch.base.join("empty-bin");
    fs::create_dir_all(&empty_bin).unwrap();
    let (code, out, err) = scratch.run(&empty_bin, &["formal", "check", "no-tlc"]);
    assert_eq!(code, 1, "{out}{err}");
    assert!(
        format!("{out}{err}").contains("tlc is not on PATH"),
        "{out}{err}"
    );
}

#[test]
fn intake_suggestion_matches_whole_words() {
    let scratch = Scratch::new("intake");
    let path = PathBuf::from(real_path(&scratch.base));
    let (code, out, err) = scratch.run(
        &path,
        &[
            "intake",
            "Fix the trace view",
            "--done",
            "trace renders",
            "--evidence",
            "make test",
        ],
    );
    assert_eq!(code, 0, "{out}{err}");
    assert!(
        !out.contains("formal init"),
        "trace must not trigger the formal suggestion:\n{out}"
    );
    let (code, out, err) = scratch.run(
        &path,
        &[
            "intake",
            "Fix the race condition",
            "--done",
            "test passes",
            "--evidence",
            "make test",
        ],
    );
    assert_eq!(code, 0, "{out}{err}");
    assert!(
        out.contains("consider: `harness formal init <name>`"),
        "race must trigger it:\n{out}"
    );
}

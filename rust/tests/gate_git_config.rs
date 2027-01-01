//! No test reads the git configuration of whoever runs it, and the gate holds every test to that. A commit hook of
//! theirs made a commit in a scratch repository take three times as long, and their `submodule.recurse` turned a
//! suite red that was green on every other machine.
//!
//! `scripts/rust-test.sh` gives each part a git configuration that has git write down who reads it.
//!
//! Nor is any test about how fast the machine is: the gate has harness wait for git for as long as it takes, and a
//! test that clears the environment hands that on.
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

/// What the gate says of a test program that runs `work`: the line about it, and its log.
fn part(name: &str, work: &str) -> (String, String) {
    let dir = std::env::temp_dir().join(format!("harness-gate-{name}-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let program = dir.join("program");
    fs::write(
        &program,
        format!("#!/bin/sh\ncd '{}' && {work}\n", dir.display()),
    )
    .unwrap();
    fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
    fs::write(
        dir.join("programs"),
        format!("tests/{name}.rs {}\n", program.display()),
    )
    .unwrap();
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../scripts/rust-test.sh");
    let out = Command::new("sh")
        .arg(script)
        .arg("--part")
        .arg(&dir)
        .arg(name)
        .output()
        .expect("sh runs the gate's part");
    let log = fs::read_to_string(dir.join(format!("{name}.log"))).unwrap();
    // What a test leaves is removed in the background.
    let scratch = dir.join(format!("{name}.tmp"));
    let until = Instant::now() + Duration::from_secs(600);
    while scratch.exists() {
        assert!(Instant::now() < until, "part left a scratch directory");
        std::thread::sleep(Duration::from_millis(20));
    }
    fs::remove_dir_all(&dir).unwrap();
    (String::from_utf8_lossy(&out.stdout).into_owned(), log)
}

#[test]
fn each_part_uses_its_own_scratch_and_cleans_it_even_on_failure() {
    for (name, code, expected) in [("good", 0, "ok"), ("bad", 1, "FAILED")] {
        let work = format!(
            r#"test "$TMPDIR" -ef "$PWD/{name}.tmp" || exit 2
mkdir "$TMPDIR/readonly" && echo test >"$TMPDIR/readonly/file" || exit 3
chmod 555 "$TMPDIR/readonly" || exit 4
echo ran
exit {code}"#
        );
        let (said, log) = part(name, &work);
        assert_eq!(log.trim(), "ran", "{said}");
        assert!(said.starts_with(expected), "{said}");
    }
}

#[test]
fn a_git_that_reads_the_configuration_of_whoever_runs_the_tests_is_named() {
    let (said, log) = part("reads", "git init -q repo && echo made");
    assert!(said.starts_with("FAILED  reads "), "{said}\n{log}");
    assert!(log.starts_with("made\n"), "{log}");
    assert!(log.contains("GIT_CONFIG_GLOBAL=/dev/null"), "{log}");
    assert!(log.contains("git init -q repo"), "{log}");
}

#[test]
fn a_git_that_is_kept_from_it_is_not() {
    let kept = "GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1 git init -q repo && echo made";
    let (said, log) = part("isolated", kept);
    assert!(said.starts_with("ok      isolated "), "{said}\n{log}");
    assert_eq!(log, "made\n");
}

#[test]
fn a_test_that_clears_the_environment_hands_the_patience_on() {
    let tests = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
    let clears = concat!(".env_clear", "()");
    let (mut seen, mut without, mut hooks_without) = (0, Vec::new(), Vec::new());
    for file in fs::read_dir(tests)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|end| end == "rs"))
    {
        let text = fs::read_to_string(&file).unwrap();
        let spawns_hooks = text.contains("\"hook\"");
        for rest in text.split(clears).skip(1) {
            seen += 1;
            if !rest.trim_start().starts_with(".env(\"HARNESS_PATIENCE\", ") {
                without.push(file.file_name().unwrap().to_owned());
            }
            // A test that starts the hook binary has no tool cutting it off: what the tool would give
            // the hook must be declared, or on a loaded machine the hook ends a wait the gate meant to
            // be patient (it set `HARNESS_PATIENCE` for that).
            let head: String = rest.chars().take(600).collect();
            if spawns_hooks && !head.contains(".env(\"HARNESS_HOOK_TIMEOUT\", ") {
                hooks_without.push(file.file_name().unwrap().to_owned());
            }
        }
    }
    assert!(seen > 0);
    assert!(without.is_empty(), "write `.env(\"HARNESS_PATIENCE\", \"600\")` after `{clears}` in {without:?}: a git that answers late is no finding");
    assert!(hooks_without.is_empty(), "a test that starts `harness hook` declares what the tool would give the hook: write `.env(\"HARNESS_HOOK_TIMEOUT\", \"600\")` beside `HARNESS_PATIENCE` after `{clears}` in {hooks_without:?}");
}

#[test]
fn mac_endpoint_security_limits_active_parts_and_preserves_shards() {
    // Run the gate's own detection on every platform. Only the three host queries are fixtures.
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../scripts/rust-test.sh");
    let plan = |os: &str, cores: &str, state: &str, overrides: &[(&str, &str)]| {
        let out = Command::new("sh")
            .arg("-c")
            .arg(
                r#"getconf() { echo "$CORES"; }
uname() { echo "$OS"; }
systemextensionsctl() {
    echo "--- com.apple.system_extension.endpoint_security"
    echo "agent [$STATE]"
    echo "--- com.apple.system_extension.network_extension"
    echo "other [activated enabled]"
}
set -- --parallelism
. "$0""#,
            )
            .arg(&script)
            .env("OS", os)
            .env("CORES", cores)
            .env("STATE", state)
            .env_remove("HARNESS_TEST_JOBS")
            .env_remove("HARNESS_RESOURCE_JOBS")
            .env_remove("RUST_TEST_THREADS")
            .env_remove("HARNESS_TEST_SHARDS")
            .envs(overrides.iter().copied())
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        String::from_utf8(out.stdout).unwrap()
    };

    let enabled = "activated enabled";
    assert_eq!(plan("Darwin", "14", enabled, &[]), "8 2 56\n");
    assert_eq!(plan("Darwin", "4", enabled, &[]), "4 2 16\n");
    assert_eq!(plan("Darwin", "14", "disabled", &[]), "14 14 28\n");
    assert_eq!(plan("Linux", "14", enabled, &[]), "14 14 28\n");
    let overrides = [
        ("HARNESS_RESOURCE_JOBS", "12"),
        ("HARNESS_TEST_JOBS", "9"),
        ("RUST_TEST_THREADS", "3"),
        ("HARNESS_TEST_SHARDS", "6"),
    ];
    assert_eq!(plan("Darwin", "14", enabled, &overrides[..1]), "12 2 56\n");
    assert_eq!(plan("Darwin", "14", enabled, &overrides), "9 3 6\n");
}

#[test]
fn timings_only_reorder_current_parts_and_keep_ties_stable() {
    let dir = std::env::temp_dir().join(format!("gate-order-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let history = dir.join("times");
    let parts = dir.join("parts");
    fs::write(&history, "gone 999\na 2\nb 10\nc 10\nd invalid\n").unwrap();
    fs::write(&parts, "new\na\nc\nb\nd\n").unwrap();
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../scripts/rust-test.sh");
    for (times, expected) in [
        ("saved", "c\nb\na\nnew\nd\n"),
        ("empty", "new\na\nc\nb\nd\n"),
    ] {
        if times == "empty" {
            fs::write(&history, "").unwrap();
        }
        let out = Command::new("sh")
            .arg(&script)
            .arg("--schedule")
            .arg(&history)
            .arg(&parts)
            .output()
            .unwrap();
        assert!(out.status.success());
        assert_eq!(out.stdout, expected.as_bytes());
    }
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn the_trial_that_rebuilds_the_cli_runs_after_its_readers() {
    // A tiny integration gate with a warm history ranking sell05 first. With one worker,
    // an ordinary queue would always run the nested Cargo build before the other parts.
    let dir = std::env::temp_dir().join(format!("gate-trial-{}", std::process::id()));
    for sub in ["scripts", "rust/tests", "target", "bin"] {
        fs::create_dir_all(dir.join(sub)).unwrap();
    }
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../scripts/rust-test.sh");
    fs::copy(script, dir.join("scripts/rust-test.sh")).unwrap();
    fs::write(dir.join("scripts/fmt-check.sh"), "").unwrap();
    fs::write(dir.join("rust/tests/sell05.rs"), "").unwrap();
    fs::write(
        dir.join("target/rust-test-integration-1.times"),
        "sell05 99\n",
    )
    .unwrap();
    for (name, body) in [
        ("cargo", "echo 'Executable unittests src/lib.rs (list-tests)'\necho 'Executable unittests src/main.rs (true)'\necho 'Executable tests/sell05.rs (trial)'"),
        ("list-tests", "echo 'fixture: test'"),
        ("trial", r#"test -f "$TMPDIR/../fmt.ok" && test -f "$TMPDIR/../rest.ok""#),
    ] {
        let path = dir.join("bin").join(name);
        fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    }
    let out = Command::new("sh")
        .current_dir(&dir)
        .args(["scripts/rust-test.sh", "--integration"])
        .env(
            "PATH",
            format!(
                "{}:{}",
                dir.join("bin").display(),
                std::env::var("PATH").unwrap()
            ),
        )
        .env("HARNESS_TEST_SHARDS", "1")
        .env("HARNESS_TEST_JOBS", "1")
        .output()
        .unwrap();
    fs::remove_dir_all(dir).unwrap();
    assert!(out.status.success(), "{out:?}");
    assert_eq!(
        String::from_utf8_lossy(&out.stdout)
            .matches("ok      sell05 (")
            .count(),
        1
    );
}

/// An experiment that installs harness moves `HOME` as well as `HARNESS_HOME`, and the installer's
/// own test is held to it. `HARNESS_HOME` moves the engineer home and nothing else: the agent tools
/// are wired under `HOME`, so an install with `HARNESS_HOME` alone writes the real `~/.claude` —
/// eight hooks, a skill and a `CLAUDE.md` section — and harness then refuses to take itself back
/// out, which is the human's to do. A session following `AGENTS.md`, which prescribed
/// `HARNESS_HOME` alone, landed in exactly that and could not undo it.
#[test]
fn an_installer_run_moves_the_whole_home() {
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/installer.sh");
    let text = fs::read_to_string(&script).expect("the installer's test is read");
    let mut alone: Vec<&str> = Vec::new();
    for line in text.lines() {
        if !line.contains("HARNESS_HOME=") {
            continue;
        }
        // `HARNESS_HOME=` holds `HOME=` inside it: take the longer name out before looking for the
        // shorter one, or every line passes for the wrong reason.
        if !line.replace("HARNESS_HOME=", " ").contains("HOME=") {
            alone.push(line.trim());
        }
    }
    assert!(
        alone.is_empty(),
        "{} moves HARNESS_HOME without moving HOME, so the install writes the real agent-tool settings:\n  {}",
        script.display(),
        alone.join("\n  ")
    );
}

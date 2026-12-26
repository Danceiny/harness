//! HOST-106 (#106): remote Linux worker eligibility/routing model (`experiments/host-106/`).
//!
//! Runs `experiments/host-106/tests/test_host106.py` and `experiments/host-106/replay.sh`
//! offline, and holds the pure Rust policy in `harness::remote_route` to the Python model:
//! the named refusal codes, the boundary classification and the decision on the same inputs
//! agree. Standard library Python only; skipped with a message when no python3 is on PATH.
//! Nothing here runs a real remote host, touches the network or the real home.

use harness::remote_route::{
    self, Boundary, Budget, InputFile, Job, Limits, Platform, Proven, Route, Worker,
};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;

static SERIAL: Mutex<()> = Mutex::new(());

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("the checkout above rust/")
        .to_path_buf()
}

fn python() -> Option<String> {
    ["python3", "/usr/bin/python3"]
        .into_iter()
        .find(|program| {
            Command::new(program)
                .arg("--version")
                .output()
                .map(|out| out.status.success())
                .unwrap_or(false)
        })
        .map(str::to_string)
}

#[test]
fn the_host106_tests_hold() {
    let _serial = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(python) = python() else {
        eprintln!("python3 not found on PATH: skipping the HOST-106 tests");
        return;
    };
    let script = root().join("experiments/host-106/tests/test_host106.py");
    let mut cmd = Command::new(&python);
    cmd.arg("-B").arg(&script).current_dir(root());
    let output = cmd.output().expect("python3 runs");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "experiments/host-106/tests/test_host106.py failed:\n{stdout}\n{stderr}"
    );
    let summary = stdout
        .lines()
        .rev()
        .find(|line| line.starts_with("host106 tests:"))
        .unwrap_or_else(|| panic!("no summary line in:\n{stdout}"));
    let counts = summary.trim_start_matches("host106 tests: ").trim();
    let (passed, total) = counts.split_once('/').unwrap_or(("0", "0"));
    let total = total.trim_end_matches(" passed");
    assert_eq!(passed, total, "not every HOST-106 test passed: {summary}");
    let passed: usize = passed.parse().unwrap_or(0);
    assert!(
        passed >= 36,
        "expected at least 36 HOST-106 tests, got {passed}:\n{stdout}"
    );
    for name in [
        "test_paths_are_classified_secret_private_or_public",
        "test_secret_in_inputs_is_refused_local",
        "test_a_secret_is_refused_until_separately_authorized_for_that_content",
        "test_manifest_carries_no_secret_values",
        "test_platform_matrix_accepts_and_refuses",
        "test_incompatible_platform_falls_back_local",
        "test_tampered_input_is_refused_on_receiver_before_execution",
        "test_tampered_output_is_rejected_by_local_verification",
        "test_a_self_consistent_but_different_output_is_refused",
        "test_bytes_limit_refuses_and_falls_back_local",
        "test_time_limit_uses_preflight_estimate",
        "test_request_limit_is_shared_across_jobs",
        "test_runtime_time_overrun_falls_back_after_the_attempt",
        "test_local_fallback_is_always_available_and_equivalent",
        "test_provenance_names_worker_digests_time_and_refusal",
        "test_routing_is_off_until_the_proof_passes",
        "test_proof_checks_fallback_provenance_and_equivalence",
        "test_every_case_is_equivalent_to_local",
        "test_eligible_jobs_beat_local_end_to_end_including_transfer_and_queue",
        "test_adversarial_fallbacks_cost_more_and_are_reported_honestly",
        "test_every_named_refusal_situation_is_present",
    ] {
        assert!(stdout.contains(name), "missing {name} in:\n{stdout}");
    }
}

#[test]
fn the_host106_replay_runs_end_to_end() {
    let _serial = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let root = root();
    let script = root.join("experiments/host-106/replay.sh");
    let mut cmd = Command::new("sh");
    cmd.arg(&script).current_dir(&root);
    cmd.env("PATH", std::env::var("PATH").unwrap_or_default());
    let output = cmd.output().expect("sh runs");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "experiments/host-106/replay.sh failed:\n{stdout}\n{stderr}"
    );
    let last = stdout
        .lines()
        .rev()
        .find(|line| !line.trim().is_empty())
        .unwrap_or("");
    assert!(
        last.starts_with("host106-replay-ok "),
        "the replay's last line must be assertable: {last:?}\n{stdout}"
    );
    assert!(
        last.contains("tests=36/36"),
        "unexpected test count: {last}"
    );
    assert!(last.contains("cases=23 eligible=6 refused=17"), "{last}");
    assert!(last.contains("equivalent=true"), "{last}");
    for key in [
        "speedup=",
        "transfer_ms=",
        "queue_ms=",
        "fallback_extra_ms=",
        "bytes_out=",
        "bytes_back=",
    ] {
        assert!(last.contains(key), "missing {key}: {last}");
    }
    assert!(stdout.contains("ok - proof:"), "{stdout}");
    assert!(stdout.contains("ok - eligible jobs (6):"), "{stdout}");
}

#[test]
fn the_rust_policy_agrees_with_the_python_model() {
    let Some(python) = python() else {
        eprintln!("python3 not found on PATH: skipping the HOST-106 parity check");
        return;
    };
    // 1. The same named refusal codes, in the same order.
    let script = "import json, sys; sys.path.insert(0, sys.argv[1]); import router; print(json.dumps(list(router.REFUSALS)))";
    let output = Command::new(&python)
        .arg("-B")
        .arg("-c")
        .arg(script)
        .arg(root().join("experiments/host-106"))
        .output()
        .expect("python3 runs");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let codes: Vec<String> = serde_json::from_slice(&output.stdout).expect("a JSON list of codes");
    assert_eq!(
        codes,
        remote_route::REFUSALS,
        "the Rust and Python refusal codes differ"
    );

    // 2. The same boundary classification on representative paths.
    let script = "import json, sys; sys.path.insert(0, sys.argv[1]); import router; print(json.dumps({p: router.classify_path(p) for p in sys.argv[2:]}))";
    let paths = [
        ".env",
        "config/.env.production",
        "keys/id_rsa",
        "certs/api.pem",
        "private/pii/c.csv",
        "src/app.ts",
        "./src/app.ts",
        "docs/readme.md",
    ];
    let output = Command::new(&python)
        .arg("-B")
        .arg("-c")
        .arg(script)
        .arg(root().join("experiments/host-106"))
        .args(paths)
        .output()
        .expect("python3 runs");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let classified: std::collections::BTreeMap<String, String> =
        serde_json::from_slice(&output.stdout).expect("a JSON map");
    for path in paths {
        let rust = match remote_route::classify_path(path) {
            remote_route::Classification::Secret => "secret",
            remote_route::Classification::Private => "private",
            remote_route::Classification::Public => "public",
        };
        assert_eq!(
            classified.get(path).map(String::as_str),
            Some(rust),
            "{path}"
        );
    }

    // 3. The same decision on the same explicit inputs: a portable job goes remote, a
    //    secret is refused, an incompatible platform is refused, and an over-budget job is
    //    refused, with identical named refusal codes.
    let local = Platform::new("darwin", "arm64", "node-26");
    let linux = Platform::new("linux", "x86_64", "node-22");
    let mut worker = Worker::remote("linux-x64", linux);
    worker.queue_ms = 60;
    let mut boundary = Boundary::default();
    boundary.allow("src/**");
    let job = Job::new("frontend-build", 4_200, 1_500, "node-22");
    let inputs = vec![InputFile::new("src/a.ts", &vec![b'x'; 20_000])];
    let limits = Limits {
        max_bytes: Some(1_000_000),
        max_seconds: Some(30),
        max_requests: Some(2),
    };

    let d = remote_route::decide(
        &job,
        &inputs,
        &boundary,
        &local,
        &[worker.clone()],
        limits,
        &Budget::default(),
        Proven(true),
    );
    assert_eq!(d.route, Route::Remote(0), "{}", d.detail);

    let mut with_env = inputs.clone();
    with_env.push(InputFile::new(".env", b"API_KEY=secret\n"));
    let d = remote_route::decide(
        &job,
        &with_env,
        &boundary,
        &local,
        &[worker.clone()],
        limits,
        &Budget::default(),
        Proven(true),
    );
    assert_eq!(d.refusal(), Some(remote_route::SECRET_LOCAL));

    let mut sensitive = job.clone();
    sensitive.requires_toolchain = Some(vec!["node-26".to_string()]);
    sensitive.platform_sensitive = true;
    let d = remote_route::decide(
        &sensitive,
        &inputs,
        &boundary,
        &local,
        &[worker.clone()],
        limits,
        &Budget::default(),
        Proven(true),
    );
    assert_eq!(d.refusal(), Some(remote_route::PLATFORM_INCOMPATIBLE));

    let d = remote_route::decide(
        &job,
        &inputs,
        &boundary,
        &local,
        &[worker.clone()],
        limits,
        &Budget::default(),
        Proven(false),
    );
    assert_eq!(d.refusal(), Some(remote_route::ROUTING_NOT_PROVEN));

    // 4. The Rust estimate is the same end-to-end time as the Python model for the same inputs.
    let estimate = remote_route::estimate_ms(&worker, &job, &inputs);
    let script = "import json, sys; sys.path.insert(0, sys.argv[1]); import router; inputs=[router.InputFile('src/a.ts', b'x'*20000)]; job=router.Job('frontend-build', 4200, 1500, requires_toolchain=('node-22',)); w=router.Worker('linux-x64', router.Platform('linux','x86_64','node-22'), 'remote', rtt_ms=25, queue_ms=60, bandwidth_bytes_per_ms=20000); print(router.estimate_ms(w, job, inputs))";
    let output = Command::new(&python)
        .arg("-B")
        .arg("-c")
        .arg(script)
        .arg(root().join("experiments/host-106"))
        .output()
        .expect("python3 runs");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let python_estimate: u64 = String::from_utf8_lossy(&output.stdout)
        .trim()
        .parse()
        .expect("a number");
    assert_eq!(
        estimate, python_estimate,
        "the Rust and Python end-to-end estimates differ"
    );
}

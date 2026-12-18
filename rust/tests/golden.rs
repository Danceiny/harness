//! The golden corpus: what the Python harness (the oracle) does on the wire, replayed here.
//!
//! The cases and their recorded results live in `tests/golden/`; the recorder is
//! `tests/golden/record.py`. One test per area, so a failure names the area. While the port is
//! early every case fails; the counts say how far each area is from parity.

mod support;

use serde_json::Value;
use support::{load_area, run_case, Case, Template};

/// The rules both sides must agree on, as pairs the Python normalizer produced.
#[test]
fn normalizer_matches_the_recorded_samples() {
    let path = support::golden_dir().join("normalize_samples.json");
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| {
        panic!(
            "cannot read {} (run the recorder first): {}",
            path.display(),
            e
        )
    });
    let samples: Vec<Value> = serde_json::from_str(&text).expect("parse normalize_samples.json");
    assert!(
        !samples.is_empty(),
        "normalize_samples.json holds no samples"
    );
    let mut checked = 0;
    for sample in &samples {
        let raw = sample["raw"]
            .as_str()
            .unwrap_or_else(|| panic!("a sample without a raw: {}", sample));
        let normalized = sample["normalized"]
            .as_str()
            .unwrap_or_else(|| panic!("a sample without a normalized result: {}", raw));
        let ours = support::normalize(raw, support::SAMPLE_ROOT, support::SAMPLE_REPO);
        assert_eq!(
            ours, normalized,
            "the normalizer disagrees with the recorder on {:?}",
            raw
        );
        checked += 1;
    }
    println!("normalizer: {} sample pair(s) agree", checked);
}

/// Replays one area's cases against the harness binary and prints `golden <area>: …` at the end.
fn replay(area: &str) {
    let bin = env!("CARGO_BIN_EXE_harness");
    let (cases, expected) = load_area(area);
    assert!(!cases.is_empty(), "area {} has no cases", area);
    let template = Template::build(bin);
    let (mut pass, mut failures): (usize, Vec<String>) = (0, Vec::new());
    for case in &cases {
        match replay_case(&template, bin, case, &expected) {
            Ok(()) => pass += 1,
            Err(problem) => failures.push(format!("FAIL {}\n{}", case.id, problem)),
        }
    }
    for failure in &failures {
        println!("{}", failure);
    }
    println!(
        "golden {}: {} pass, {} fail of {}",
        area,
        pass,
        failures.len(),
        pass + failures.len()
    );
    if !failures.is_empty() {
        panic!(
            "golden {}: {} case(s) differ from the Python oracle",
            area,
            failures.len()
        );
    }
}

fn replay_case(
    template: &Template,
    bin: &str,
    case: &Case,
    expected: &serde_json::Map<String, Value>,
) -> Result<(), String> {
    let recorded = match expected.get(&case.id) {
        Some(recorded) => recorded,
        None => {
            let failed = format!("__failed__:{}", case.id);
            return match expected.get(&failed).and_then(Value::as_object) {
                Some(error) => Err(format!(
                    "  the recorder failed on this case: {}",
                    error.get("error").and_then(Value::as_str).unwrap_or("?")
                )),
                None => Err(
                    "  no recorded result (run the recorder: python3 rust/tests/golden/record.py)"
                        .into(),
                ),
            };
        }
    };
    if let Some(error) = recorded.get("error").and_then(Value::as_str) {
        return Err(format!("  the recorder failed on this case: {}", error));
    }
    let (expect, after) = run_case(template.path(), bin, case)
        .map_err(|e| format!("  the replay could not run: {}", e))?;
    let want_expect = recorded
        .get("expect")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if expect.len() != want_expect.len() {
        return Err(format!(
            "  {} step result(s), the recording has {}\n{}",
            expect.len(),
            want_expect.len(),
            steps_summary(&case.raw)
        ));
    }
    for (want, got) in want_expect.iter().zip(expect.iter()) {
        let at = want.get("step").and_then(Value::as_i64).unwrap_or_default();
        let kind = step_kind(&case.raw, at);
        if let Err(problem) = support::compare(kind, want, got) {
            return Err(format!(
                "  step {} ({}):\n{}\n{}",
                at,
                kind,
                problem,
                steps_summary(&case.raw)
            ));
        }
    }
    let want_after = recorded
        .get("after")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    for (path, want) in &want_after {
        let got = after
            .get(path)
            .ok_or_else(|| format!("  after {:?}: the replay produced no such file", path))?;
        if want != got {
            let (expected_text, actual_text) =
                (want.as_str().unwrap_or(""), got.as_str().unwrap_or(""));
            return Err(format!(
                "  after {:?}:\n{}",
                path,
                support::diff("after", expected_text, actual_text)
            ));
        }
    }
    Ok(())
}

fn step_kind(case: &Value, at: i64) -> &'static str {
    case.get("steps")
        .and_then(Value::as_array)
        .and_then(|steps| steps.get(at as usize))
        .map(|step| {
            if step.get("argv").is_some() {
                "argv"
            } else if step.get("hook").is_some() {
                "hook"
            } else {
                "sh"
            }
        })
        .unwrap_or("step")
}

fn steps_summary(case: &Value) -> String {
    let steps: Vec<String> = case
        .get("steps")
        .and_then(Value::as_array)
        .map(|steps| {
            steps
                .iter()
                .enumerate()
                .map(|(index, step)| {
                    let head = if let Some(argv) = step.get("argv").and_then(Value::as_array) {
                        let words: Vec<String> = argv
                            .iter()
                            .map(|word| word.as_str().unwrap_or("?").to_string())
                            .collect();
                        format!("harness {}", words.join(" "))
                    } else if let Some(event) = step.get("hook").and_then(Value::as_str) {
                        format!("harness hook {}", event)
                    } else {
                        "(sh)".to_string()
                    };
                    format!("    {}: {}", index, head)
                })
                .collect()
        })
        .unwrap_or_default();
    steps.join("\n")
}

#[test]
#[ignore = "the Rust command line is not ported yet; run with --ignored to see how far the port is"]
fn golden_auth_check() {
    replay("auth-check");
}

#[test]
#[ignore = "the Rust command line is not ported yet; run with --ignored to see how far the port is"]
fn golden_auth() {
    replay("auth");
}

#[test]
#[ignore = "the Rust command line is not ported yet; run with --ignored to see how far the port is"]
fn golden_memory() {
    replay("memory");
}

#[test]
#[ignore = "the Rust command line is not ported yet; run with --ignored to see how far the port is"]
fn golden_report() {
    replay("report");
}

#[test]
#[ignore = "the Rust command line is not ported yet; run with --ignored to see how far the port is"]
fn golden_leases() {
    replay("leases");
}

#[test]
#[ignore = "the Rust command line is not ported yet; run with --ignored to see how far the port is"]
fn golden_setup() {
    replay("setup");
}

#[test]
#[ignore = "the Rust command line is not ported yet; run with --ignored to see how far the port is"]
fn golden_hooks_v1() {
    replay("hooks-v1");
}

#[test]
#[ignore = "the Rust command line is not ported yet; run with --ignored to see how far the port is"]
fn golden_tasks_v1() {
    replay("tasks-v1");
}

#[test]
#[ignore = "the Rust command line is not ported yet; run with --ignored to see how far the port is"]
fn golden_evidence_v1() {
    replay("evidence-v1");
}

#[test]
#[ignore = "the Rust command line is not ported yet; run with --ignored to see how far the port is"]
fn golden_init_v1() {
    replay("init-v1");
}

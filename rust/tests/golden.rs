//! The golden corpus: what the `harness` binary does on the wire, replayed against the results
//! recorded for it.
//!
//! The cases and their recorded results live in `tests/golden/`. One test per area, so a failure
//! names the area. Every area runs with the rest of the suite: the binary is the product, and
//! this is the proof that a change changed only what it meant to. A case has a seat of its own, so the
//! cases of an area run beside each other: `HARNESS_TEST_JOBS` of them in all, or one for each core.
//!
//! What the binary does differently from what was recorded on purpose is written down once, in
//! `support::decided` — each difference with the decision behind it. Everything else is compared
//! byte for byte after normalization. Set `HARNESS_GOLDEN_DUMP=<dir>` to keep both sides of a
//! failing comparison as they were compared, and `HARNESS_GOLDEN_ACCEPT=<case id, …>` to make
//! what the binary printed the recorded result of the cases named (`*` for every case, a glob
//! for a family): read the `git diff` of `expected/` before you commit it.

mod support;

use serde_json::Value;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Condvar, Mutex};
use support::{compare, load_area, run_case, Case, Template};

/// The rules both sides must agree on, as pairs the Python normalizer produced.
#[test]
fn normalizer_matches_the_recorded_samples() {
    let path = support::golden_dir().join("normalize_samples.json");
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("cannot read {}: {}", path.display(), e));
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
        let ours = support::normalize_for(
            raw,
            support::SAMPLE_ROOT,
            support::SAMPLE_REPO,
            support::SAMPLE_MACHINE,
        );
        assert_eq!(
            ours, normalized,
            "the normalizer disagrees with the recording on {:?}",
            raw
        );
        checked += 1;
    }
    println!("normalizer: {} sample pair(s) agree", checked);
}

/// How one case came out: as recorded; differing, and made the recorded result; differing.
enum Verdict {
    Same,
    Accepted(Value),
    Differs(String),
}

/// How many cases run at once, over all the areas: one for each core, or fewer where fewer jobs are asked for.
fn at_once() -> usize {
    let cores = std::thread::available_parallelism().map_or(1, |cores| cores.get());
    let jobs = std::env::var("HARNESS_TEST_JOBS")
        .ok()
        .and_then(|jobs| jobs.trim().parse().ok());
    jobs.unwrap_or(cores).clamp(1, cores)
}

/// One of the places `at_once` counts, held while a case runs.
struct Place;

static TAKEN: Mutex<usize> = Mutex::new(0);
static GIVEN_BACK: Condvar = Condvar::new();

impl Place {
    fn take() -> Place {
        let mut taken = GIVEN_BACK
            .wait_while(TAKEN.lock().unwrap(), |taken| *taken >= at_once())
            .unwrap();
        *taken += 1;
        Place
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        *TAKEN.lock().unwrap() -= 1;
        GIVEN_BACK.notify_one();
    }
}

/// The verdict on every case, in the order of the corpus.
fn verdicts(cases: &[Case], judge: impl Fn(&Case) -> Verdict + Sync) -> Vec<Verdict> {
    let next = AtomicUsize::new(0);
    let done: Mutex<Vec<(usize, Verdict)>> = Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..at_once().min(cases.len()) {
            scope.spawn(|| loop {
                let place = Place::take();
                let at = next.fetch_add(1, Ordering::Relaxed);
                let Some(case) = cases.get(at) else { return };
                let verdict = judge(case);
                drop(place);
                done.lock().unwrap().push((at, verdict));
            });
        }
    });
    let mut done = done.into_inner().unwrap();
    done.sort_by_key(|(at, _)| *at);
    assert_eq!(done.len(), cases.len(), "every case has a verdict");
    done.into_iter().map(|(_, verdict)| verdict).collect()
}

/// Replays one area's cases against the harness binary and prints `golden <area>: …` at the end.
fn replay(area: &str) {
    let bin = env!("CARGO_BIN_EXE_harness");
    support::baseline::begin();
    let (cases, expected) = load_area(area);
    assert!(!cases.is_empty(), "area {} has no cases", area);
    let template = Template::build(bin);
    let mut accepted: Vec<(String, Value)> = Vec::new();
    let (mut pass, mut failures): (usize, Vec<String>) = (0, Vec::new());
    let verdicts = verdicts(&cases, |case| replay_case(&template, bin, case, &expected));
    for (case, verdict) in cases.iter().zip(verdicts) {
        match verdict {
            Verdict::Same => pass += 1,
            Verdict::Accepted(entry) => accepted.push((case.id.clone(), entry)),
            Verdict::Differs(problem) => failures.push(format!("FAIL {}\n{}", case.id, problem)),
        }
    }
    for failure in &failures {
        println!("{}", failure);
    }
    support::baseline::finish(area, &accepted).unwrap_or_else(|e| panic!("golden {}: {}", area, e));
    if !accepted.is_empty() {
        let ids: Vec<&str> = accepted.iter().map(|(id, _)| id.as_str()).collect();
        println!(
            "golden {}: accepted {} case(s) — read the diff of expected/{}.json: {}",
            area,
            ids.len(),
            area,
            ids.join(", ")
        );
    }
    println!(
        "golden {}: {} pass, {} fail of {}",
        area,
        pass + accepted.len(),
        failures.len(),
        pass + accepted.len() + failures.len()
    );
    if !failures.is_empty() {
        panic!(
            "golden {}: {} case(s) differ from what was recorded",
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
) -> Verdict {
    let recorded = expected.get(&case.id);
    let failed = expected
        .get(&format!("__failed__:{}", case.id))
        .and_then(Value::as_object);
    // A difference is a failure, or — for a case `HARNESS_GOLDEN_ACCEPT` names — the new recorded
    // result. `run` is what this replay produced, when it got that far.
    let verdict = |problem: String, run: Option<(Vec<Value>, Value)>| -> Verdict {
        if !accepts(&case.id) {
            return Verdict::Differs(problem);
        }
        let run = match run {
            Some(run) => Some(run),
            None => run_case(template.path(), bin, case).ok(),
        };
        match run {
            Some((expect, after)) => {
                Verdict::Accepted(serde_json::json!({ "expect": expect, "after": after }))
            }
            None => Verdict::Differs(format!(
                "{}\n  and it cannot be accepted: the replay could not run",
                problem
            )),
        }
    };
    let Some(recorded) = recorded else {
        let problem = match failed {
            Some(error) => format!(
                "  the recorder failed on this case: {}",
                error.get("error").and_then(Value::as_str).unwrap_or("?")
            ),
            None => "  no recorded result (accept it: HARNESS_GOLDEN_ACCEPT=<case id>)".to_string(),
        };
        return verdict(problem, None);
    };
    if let Some(error) = recorded.get("error").and_then(Value::as_str) {
        return verdict(
            format!("  the recorder failed on this case: {}", error),
            None,
        );
    }
    let (expect, after) = match run_case(template.path(), bin, case) {
        Ok(run) => run,
        Err(e) => return Verdict::Differs(format!("  the replay could not run: {}", e)),
    };
    let run = Some((expect.clone(), after.clone()));
    let want_expect = recorded
        .get("expect")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if expect.len() != want_expect.len() {
        return verdict(
            format!(
                "  {} step result(s), the recording has {}\n{}",
                expect.len(),
                want_expect.len(),
                steps_summary(&case.raw)
            ),
            run,
        );
    }
    for (want, got) in want_expect.iter().zip(expect.iter()) {
        let at = want.get("step").and_then(Value::as_i64).unwrap_or_default();
        let kind = step_kind(&case.raw, at);
        if let Err(problem) = compare(kind, want, got) {
            // `HARNESS_GOLDEN_DUMP=<dir>` keeps both sides of a failing step as they were compared.
            if let Some(dir) = std::env::var_os("HARNESS_GOLDEN_DUMP") {
                let name = format!("{}__step{}", case.id.replace('/', "__"), at);
                let _ = std::fs::create_dir_all(&dir);
                let _ = std::fs::write(
                    Path::new(&dir).join(format!("{name}.want.json")),
                    want.to_string(),
                );
                let _ = std::fs::write(
                    Path::new(&dir).join(format!("{name}.got.json")),
                    got.to_string(),
                );
            }
            return verdict(
                format!(
                    "  step {} ({}):\n{}\n{}",
                    at,
                    kind,
                    problem,
                    steps_summary(&case.raw)
                ),
                run,
            );
        }
    }
    let want_after = recorded
        .get("after")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    for (path, want) in &want_after {
        let Some(got) = after.get(path) else {
            return verdict(
                format!("  after {:?}: the replay produced no such file", path),
                run,
            );
        };
        let (want, got) = match (want.as_str(), got.as_str()) {
            (Some(want), Some(got)) => (
                Value::String(support::decided::text(want)),
                Value::String(support::decided::text(got)),
            ),
            _ => (want.clone(), got.clone()),
        };
        if want == got {
            continue;
        }
        let (expected_text, actual_text) =
            (want.as_str().unwrap_or(""), got.as_str().unwrap_or(""));
        if let Some(dir) = std::env::var_os("HARNESS_GOLDEN_DUMP") {
            let _ = std::fs::create_dir_all(&dir);
            let name = format!("{}__after", case.id.replace('/', "__"));
            let _ = std::fs::write(
                Path::new(&dir).join(format!("{name}.want.txt")),
                expected_text,
            );
            let _ = std::fs::write(Path::new(&dir).join(format!("{name}.got.txt")), actual_text);
        }
        return verdict(
            format!(
                "  after {:?}:\n{}",
                path,
                support::diff("after", expected_text, actual_text).replace('\n', "\n  ")
            ),
            run,
        );
    }
    Verdict::Same
}

use support::step_kind;
use support::steps_summary;

/// Whether `HARNESS_GOLDEN_ACCEPT` names this case: itself, a glob over the area's cases, or `*`.
fn accepts(case_id: &str) -> bool {
    std::env::var("HARNESS_GOLDEN_ACCEPT")
        .map(|selected| {
            selected
                .split(',')
                .map(str::trim)
                .filter(|pattern| !pattern.is_empty())
                .any(|pattern| pattern == "*" || harness::util::glob_match(case_id, pattern))
        })
        .unwrap_or(false)
}

#[test]
fn golden_auth_check() {
    replay("auth-check");
}

#[test]
fn golden_auth() {
    replay("auth");
}

#[test]
fn golden_memory() {
    replay("memory");
}

#[test]
fn golden_report() {
    replay("report");
}

#[test]
fn golden_leases() {
    replay("leases");
}

#[test]
fn golden_setup() {
    replay("setup");
}

#[test]
fn golden_hooks_v1() {
    replay("hooks-v1");
}

#[test]
fn golden_tasks_v1() {
    replay("tasks-v1");
}

#[test]
fn golden_evidence_v1() {
    replay("evidence-v1");
}

#[test]
fn golden_init_v1() {
    replay("init-v1");
}

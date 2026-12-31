//! Optimistic validation and observation windows.
//!
//! Nothing is locked. A run reads the facts it depends on (with their versions) before it starts,
//! reads them again after it ends, and counts only if nothing moved. A window is observed by polling
//! a provider's `observe` until the condition holds or the deadline passes; every sample is kept. That
//! is waiting for something to become true, never retrying a failure.
use serde::{Deserialize, Serialize};

use super::protocol::{Op, Request, Response};
use super::provider::Manifest;
use super::{Fact, Fingerprint};
use crate::util::Result;

/// What changed between two readings of the same facts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Drift {
    pub key: String,
    pub before: String,
    pub after: String,
}

/// The verdict of comparing `before` and `after`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Validation {
    /// Keys whose version or value changed, or that vanished.
    pub drifted: Vec<Drift>,
    /// Keys with no version on either side: compared by value only, and a concurrent change that
    /// left the value equal cannot be ruled out.
    pub unversioned: Vec<String>,
}

impl Validation {
    pub fn holds(&self) -> bool {
        self.drifted.is_empty()
    }
}

/// Compare two readings. A key in `before` is compared by version when both sides have one, else by
/// value (and listed as unversioned). A key absent from `after` has drifted. Keys only in `after` are
/// ignored.
pub fn compare(before: &Fingerprint, after: &Fingerprint) -> Validation {
    let mut validation = Validation::default();
    for (key, was) in before {
        let Some(now) = after.get(key) else {
            validation.drifted.push(Drift {
                key: key.clone(),
                before: shown(was),
                after: "(gone)".to_string(),
            });
            continue;
        };
        let moved = if !was.version.is_empty() && !now.version.is_empty() {
            was.version != now.version
        } else {
            validation.unversioned.push(key.clone());
            was.value != now.value
        };
        if moved {
            validation.drifted.push(Drift {
                key: key.clone(),
                before: shown(was),
                after: shown(now),
            });
        }
    }
    validation.unversioned.sort();
    validation
}

/// `value@version`, or the value alone when the fact has no version.
fn shown(fact: &Fact) -> String {
    if fact.version.is_empty() {
        fact.value.clone()
    } else {
        format!("{}@{}", fact.value, fact.version)
    }
}

/// One sample of a window.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Sample {
    /// Seconds since the window opened.
    pub t_s: f64,
    pub satisfied: bool,
    /// What the provider read, one line.
    pub note: String,
}

/// A window observed to its end.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Window {
    pub key: String,
    pub until: String,
    pub within_s: u64,
    pub satisfied: bool,
    /// True when the deadline passed with the condition never holding: not yet, not failed.
    pub timed_out: bool,
    pub samples: Vec<Sample>,
}

/// Poll `observe` for `key` every `every_s` seconds (at least 1) until the provider says the
/// condition holds or `within_s` passes. A provider error ends the window as not satisfied, with the
/// error as the last sample's note. `sleep` is injectable for tests: it is called with the seconds to
/// wait.
pub fn observe(
    manifest: &Manifest,
    task: &str,
    instance: &str,
    key: &str,
    until: &str,
    within_s: u64,
    every_s: u64,
    sleep: &mut dyn FnMut(u64),
) -> Result<Window> {
    let mut call = || {
        let request = Request {
            task: task.to_string(),
            instance: instance.to_string(),
            keys: vec![key.to_string()],
            params: serde_json::json!({ "until": until }),
            ..Request::default()
        };
        super::provider::call(manifest, Op::Observe, request)
    };
    Ok(observe_with(
        key, until, within_s, every_s, &mut call, sleep,
    ))
}

/// The window itself, with the provider call injected. Time is what `sleep` was asked to wait, so a
/// sample's `t_s` is the seconds slept before it; the last sample is taken at the deadline. A call
/// that fails, or answers not ok, is a provider error: it ends the window, neither satisfied nor
/// timed out.
fn observe_with(
    key: &str,
    until: &str,
    within_s: u64,
    every_s: u64,
    call: &mut dyn FnMut() -> Result<Response>,
    sleep: &mut dyn FnMut(u64),
) -> Window {
    let every_s = every_s.max(1);
    let mut window = Window {
        key: key.to_string(),
        until: until.to_string(),
        within_s,
        ..Window::default()
    };
    let mut elapsed = 0u64;
    loop {
        let (satisfied, failed, note) = match call() {
            Err(error) => (false, true, error.to_string()),
            Ok(response) if !response.ok || response.error.is_some() => {
                let error = response
                    .error
                    .unwrap_or_else(|| "the provider answered not ok".to_string());
                (false, true, error)
            }
            Ok(response) => (
                response.satisfied == Some(true),
                false,
                facts_note(&response),
            ),
        };
        window.samples.push(Sample {
            t_s: elapsed as f64,
            satisfied,
            note,
        });
        if satisfied {
            window.satisfied = true;
            return window;
        }
        if failed {
            return window;
        }
        if elapsed >= within_s {
            window.timed_out = true;
            return window;
        }
        let wait = every_s.min(within_s - elapsed);
        sleep(wait);
        elapsed += wait;
    }
}

/// `k=v, k=v` of what the provider read.
fn facts_note(response: &Response) -> String {
    if response.facts.is_empty() {
        return "(no facts)".to_string();
    }
    response
        .facts
        .iter()
        .map(|(key, fact)| format!("{}={}", key, fact.value))
        .collect::<Vec<_>>()
        .join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fact(value: &str, version: &str) -> Fact {
        Fact {
            value: value.to_string(),
            provider: "p".to_string(),
            version: version.to_string(),
            ..Fact::default()
        }
    }

    fn print(facts: &[(&str, Fact)]) -> Fingerprint {
        facts
            .iter()
            .map(|(k, f)| (k.to_string(), f.clone()))
            .collect()
    }

    #[test]
    fn an_unchanged_reading_holds() {
        let before = print(&[
            ("route.lane", fact("t42", "rv-1")),
            ("config.flag", fact("on", "")),
        ]);
        let validation = compare(&before, &before.clone());
        assert!(validation.holds());
        assert_eq!(validation.unversioned, vec!["config.flag".to_string()]);
    }

    #[test]
    fn a_moved_version_drifts_even_when_the_value_is_equal() {
        let before = print(&[("route.lane", fact("t42", "rv-1"))]);
        let after = print(&[("route.lane", fact("t42", "rv-2"))]);
        let validation = compare(&before, &after);
        assert_eq!(
            validation.drifted,
            vec![Drift {
                key: "route.lane".into(),
                before: "t42@rv-1".into(),
                after: "t42@rv-2".into()
            }]
        );
        assert!(validation.unversioned.is_empty());
    }

    #[test]
    fn versions_decide_when_both_sides_have_one() {
        let before = print(&[("data.row", fact("a", "7"))]);
        let after = print(&[("data.row", fact("b", "7"))]);
        assert!(compare(&before, &after).holds());
    }

    #[test]
    fn without_a_version_the_value_decides_and_the_key_is_listed() {
        let before = print(&[("z.key", fact("1", "")), ("hw", fact("x", "v1"))]);
        let after = print(&[("z.key", fact("2", "")), ("hw", fact("x", ""))]);
        let validation = compare(&before, &after);
        assert_eq!(
            validation.drifted,
            vec![Drift {
                key: "z.key".into(),
                before: "1".into(),
                after: "2".into()
            }]
        );
        assert_eq!(
            validation.unversioned,
            vec!["hw".to_string(), "z.key".to_string()]
        );
    }

    #[test]
    fn a_vanished_key_drifts_and_new_keys_are_ignored() {
        let before = print(&[("route.lane", fact("t42", "rv-1"))]);
        let after = print(&[("code.search", fact("abc", "1"))]);
        let validation = compare(&before, &after);
        assert_eq!(
            validation.drifted,
            vec![Drift {
                key: "route.lane".into(),
                before: "t42@rv-1".into(),
                after: "(gone)".into()
            }]
        );
    }

    fn answer(satisfied: bool, value: &str) -> Result<Response> {
        let mut facts = std::collections::BTreeMap::new();
        facts.insert("data.order".to_string(), fact(value, ""));
        Ok(Response {
            ok: true,
            facts,
            satisfied: Some(satisfied),
            ..Response::default()
        })
    }

    /// Run a window over scripted answers (the last repeats); returns it and what was slept.
    fn run(
        answers: Vec<Result<Response>>,
        within_s: u64,
        every_s: u64,
    ) -> (Window, Vec<u64>, usize) {
        let mut answers = answers
            .into_iter()
            .collect::<std::collections::VecDeque<_>>();
        let mut calls = 0usize;
        let mut call = || {
            calls += 1;
            if answers.len() > 1 {
                answers.pop_front().unwrap()
            } else {
                match answers.front().unwrap() {
                    Ok(response) => Ok(response.clone()),
                    Err(error) => Err(crate::util::HarnessError::new(error.to_string())),
                }
            }
        };
        let mut slept = Vec::new();
        let mut sleep = |s: u64| slept.push(s);
        let window = observe_with(
            "data.order",
            "paid",
            within_s,
            every_s,
            &mut call,
            &mut sleep,
        );
        (window, slept, calls)
    }

    #[test]
    fn satisfied_on_the_first_sample_does_not_wait() {
        let (window, slept, calls) = run(vec![answer(true, "paid")], 60, 5);
        assert!(window.satisfied && !window.timed_out);
        assert_eq!(calls, 1);
        assert!(slept.is_empty());
        assert_eq!(
            window.samples,
            vec![Sample {
                t_s: 0.0,
                satisfied: true,
                note: "data.order=paid".into()
            }]
        );
        assert_eq!(
            (window.key.as_str(), window.until.as_str(), window.within_s),
            ("data.order", "paid", 60)
        );
    }

    #[test]
    fn satisfied_on_the_third_sample_keeps_every_sample() {
        let (window, slept, _) = run(
            vec![
                answer(false, "new"),
                answer(false, "pending"),
                answer(true, "paid"),
            ],
            60,
            5,
        );
        assert!(window.satisfied && !window.timed_out);
        assert_eq!(slept, vec![5, 5]);
        let seen: Vec<(f64, bool, &str)> = window
            .samples
            .iter()
            .map(|s| (s.t_s, s.satisfied, s.note.as_str()))
            .collect();
        assert_eq!(
            seen,
            vec![
                (0.0, false, "data.order=new"),
                (5.0, false, "data.order=pending"),
                (10.0, true, "data.order=paid")
            ]
        );
    }

    #[test]
    fn never_satisfied_times_out_with_a_sample_at_the_deadline() {
        let (window, slept, _) = run(vec![answer(false, "new")], 10, 3);
        assert!(!window.satisfied && window.timed_out);
        assert_eq!(slept, vec![3, 3, 3, 1]);
        let times: Vec<f64> = window.samples.iter().map(|s| s.t_s).collect();
        assert_eq!(times, vec![0.0, 3.0, 6.0, 9.0, 10.0]);
    }

    #[test]
    fn a_provider_error_ends_the_window_early() {
        let failed = Ok(Response {
            ok: false,
            error: Some("lane t42 is gone".into()),
            ..Response::default()
        });
        let (window, slept, calls) = run(vec![answer(false, "new"), failed], 60, 5);
        assert!(!window.satisfied && !window.timed_out);
        assert_eq!(calls, 2);
        assert_eq!(slept, vec![5]);
        assert_eq!(window.samples.last().unwrap().note, "lane t42 is gone");
    }

    #[test]
    fn a_failed_call_ends_the_window_with_its_message() {
        let (window, _, calls) = run(
            vec![Err(crate::util::HarnessError::new(
                "provider lane: observe timed out",
            ))],
            60,
            5,
        );
        assert!(!window.satisfied && !window.timed_out);
        assert_eq!(calls, 1);
        assert!(window.samples[0].note.contains("observe timed out"));
    }

    #[test]
    fn every_zero_seconds_is_taken_as_one() {
        let (window, slept, _) = run(vec![answer(false, "new")], 3, 0);
        assert!(window.timed_out);
        assert_eq!(slept, vec![1, 1, 1]);
        assert_eq!(window.samples.len(), 4);
    }
}

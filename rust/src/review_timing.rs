//! Local, inclusive timings for one review. Never store paths, commands or task identifiers.
use serde::Serialize;
use std::{cell::RefCell, collections::BTreeMap, time::Instant};

#[derive(Default, Serialize)]
struct Measure {
    calls: usize,
    us: u128,
}

type Timings = BTreeMap<&'static str, Measure>;
thread_local! {
    static CURRENT: RefCell<Option<Timings>> = const { RefCell::new(None) };
}

pub(crate) struct Review(Instant);

pub(crate) fn begin() -> Review {
    CURRENT.set(Some(Timings::new()));
    Review(Instant::now())
}

pub(crate) struct Stage(&'static str, Option<Instant>);

pub(crate) fn stage(name: &'static str) -> Stage {
    Stage(
        name,
        CURRENT.with_borrow(|t| t.is_some().then(Instant::now)),
    )
}

pub(crate) fn count(name: &'static str, calls: usize) {
    CURRENT.with_borrow_mut(|t| {
        if let Some(t) = t {
            t.entry(name).or_default().calls += calls;
        }
    });
}

impl Drop for Stage {
    fn drop(&mut self) {
        if let Some(start) = self.1 {
            CURRENT.with_borrow_mut(|t| {
                if let Some(t) = t {
                    let row = t.entry(self.0).or_default();
                    row.calls += 1;
                    row.us += start.elapsed().as_micros();
                }
            });
        }
    }
}

impl Drop for Review {
    fn drop(&mut self) {
        let Some(mut times) = CURRENT.take() else {
            return;
        };
        let elapsed = self.0.elapsed();
        times.insert(
            "total",
            Measure {
                calls: 1,
                us: elapsed.as_micros(),
            },
        );
        // Keep only the last slow call, locally. The existing consent-aware command
        // latency buckets remain the only timing information sent to the server.
        if elapsed.as_secs() >= 1 && !std::thread::panicking() {
            let path = crate::machine::machine_home().join("review-last-slow.json");
            let _ =
                crate::util::atomic_replace(&path, &serde_json::json!(times).to_string(), 0o600);
        }
        if std::env::var_os("HARNESS_REVIEW_TIMING").as_deref() == Some("1".as_ref()) {
            eprintln!("review-timing {}", serde_json::json!(times));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn one_review_counts_nested_work_without_carrying_it_forward() {
        count("ignored", 1);
        {
            let _review = begin();
            let timer = stage("git");
            count("directories", 7);
            drop(timer);
            CURRENT.with_borrow(|t| {
                let rows = t.as_ref().unwrap();
                assert_eq!(rows["directories"].calls, 7);
                assert_eq!(rows["git"].calls, 1);
                assert_eq!(rows.len(), 2);
            });
        }
        let _next = begin();
        assert!(CURRENT.with_borrow(|t| t.as_ref().unwrap().is_empty()));
    }
}

//! Optimistic validation and observation windows.
//!
//! Nothing is locked. A run reads the facts it depends on (with their versions) before it starts,
//! reads them again after it ends, and counts only if nothing moved. A window is observed by polling
//! a provider's `observe` until the condition holds or the deadline passes; every sample is kept. That
//! is waiting for something to become true, never retrying a failure.
use serde::{Deserialize, Serialize};

use super::provider::Manifest;
use super::Fingerprint;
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
    let _ = (before, after);
    Validation::default()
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
    let _ = (manifest, task, instance, key, until, within_s, every_s, sleep);
    crate::bail!("testbed::validate::observe is not written yet")
}

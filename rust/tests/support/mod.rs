//! The golden test binary's shim over `harness::golden`: the corpus lives beside this checkout's
//! `rust/tests/golden/`, the binary is the one Cargo built beside the test, and a differing case
//! can be recorded there with `HARNESS_GOLDEN_ACCEPT`. The replay engine itself is in the library
//! (`rust/src/golden.rs`), so `harness rsi reverify` runs the same engine against a candidate.

use std::fs;
use std::path::{Path, PathBuf};

pub use harness::golden::{
    compare, decided, diff, normalize_for, record_in, step_kind, steps_summary, Case, Template,
    SAMPLE_MACHINE, SAMPLE_REPO, SAMPLE_ROOT,
};

/// A seat root of the process's own (`<temp>/harness-golden-<pid>-<seq>`), the replay engine's.
/// Kept here as the named private-seat symbol the sell-05 and sell-08 checks look for.
#[allow(dead_code)]
fn private_seat_root() -> PathBuf {
    harness::golden::private_seat_root()
}

/// This checkout's golden corpus.
pub fn golden_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("golden")
}

/// This checkout's root, which the normalizer writes as `<REPO>`: `harness doctor` may name
/// `<repo>/bin/harness`.
pub fn repo_dir() -> String {
    // `CARGO_MANIFEST_DIR` is `<checkout>/rust`, so one step up is the checkout. A second step gave
    // the directory that holds it, and the normalizer then wrote that directory as `<REPO>`. From
    // `/home/user/harness` that is `/home/user`, which never appears in a case's output, so it cost
    // nothing. From a checkout at `/tmp/<name>` it is `/tmp`, and the leases cases name literal
    // paths under `$ROOT/tmp`: five of them normalized to `<ROOT><REPO>/wt` and failed, on `main`,
    // because of where the checkout sat on disk.
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .map(|root| root.to_string_lossy().into_owned())
        .unwrap_or_default()
}

pub fn load_area(area: &str) -> (Vec<Case>, serde_json::Map<String, serde_json::Value>) {
    harness::golden::load_area_in(&golden_dir(), area)
}

pub fn run_case(
    template: &Path,
    bin: &str,
    case: &Case,
) -> Result<(Vec<serde_json::Value>, serde_json::Value), String> {
    harness::golden::run_case(template, bin, case, &repo_dir())
}

/// Write a case's recorded result into `expected/<area>.json` (`HARNESS_GOLDEN_ACCEPT`).
pub fn record(area: &str, entries: &[(String, serde_json::Value)]) -> Result<(), String> {
    let path = golden_dir().join("expected").join(format!("{}.json", area));
    record_in(&path, entries)
}

/// Test-only access to the seat helpers the shim's own tests use.
#[cfg(test)]
pub use harness::golden::sweep_stale_seat_roots_in;

#[cfg(test)]
fn unique(prefix: &str) -> PathBuf {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static SEQUENCE: AtomicUsize = AtomicUsize::new(0);
    std::env::temp_dir().join(format!(
        "{}-{}-{}",
        prefix,
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ))
}

#[cfg(test)]
fn seat_in(root: &Path, case_id: &str) -> PathBuf {
    root.join(case_id.replace('/', "__"))
}

#[cfg(test)]
mod seats {
    use super::*;

    #[test]
    fn a_world_removes_only_its_own_seat_root_and_never_the_shared_one() {
        let base = unique("harness-seat-test");
        fs::create_dir_all(&base).unwrap();
        let shared = base.join("shared-harness-golden");
        fs::create_dir_all(shared.join("setup__whoami")).unwrap();
        let first = base.join("replay-a");
        let second = base.join("replay-b");
        fs::create_dir_all(seat_in(&first, "setup/whoami")).unwrap();
        fs::write(seat_in(&first, "setup/whoami/marker"), "a").unwrap();
        fs::create_dir_all(seat_in(&second, "setup/whoami")).unwrap();
        fs::write(seat_in(&second, "setup/whoami/marker"), "b").unwrap();
        let world = harness::golden::World::seat_world_for_test(
            seat_in(&first, "setup/whoami"),
            Some(first.clone()),
        );
        drop(world);
        assert!(!first.exists(), "the World's own root is removed");
        assert_eq!(
            fs::read_to_string(seat_in(&second, "setup/whoami/marker")).unwrap(),
            "b",
            "the other replay's seat is untouched"
        );
        assert!(
            shared.join("setup__whoami").is_dir(),
            "the shared root is never removed"
        );
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn stale_roots_of_dead_replays_are_reclaimed_and_live_ones_are_kept() {
        let base = unique("harness-seat-sweep");
        fs::create_dir_all(&base).unwrap();
        let dead = base.join("harness-golden-4294967290-7");
        let dead_template = base.join("harness-golden-template-4294967291-1");
        let mine = base.join(format!("harness-golden-{}-1", std::process::id()));
        let live = base.join(format!("harness-golden-{}-2", std::process::id()));
        let unrelated = base.join("harness-golden-verify.lock");
        let other = base.join("something-else");
        for dir in [&dead, &dead_template, &mine, &live, &other] {
            fs::create_dir_all(dir).unwrap();
            fs::write(dir.join("x"), "x").unwrap();
        }
        fs::write(&unrelated, "").unwrap();
        let removed = sweep_stale_seat_roots_in(&base);
        assert!(removed.contains(&dead), "{:?}", removed);
        assert!(!dead.exists());
        assert!(removed.contains(&dead_template));
        assert!(!dead_template.exists());
        assert!(mine.join("x").exists(), "this process's root is kept");
        assert!(live.join("x").exists(), "a live process's root is kept");
        assert!(unrelated.exists(), "the lock file is not a seat root");
        assert!(other.join("x").exists(), "unrelated directories are kept");
        let _ = fs::remove_dir_all(&base);
    }
}

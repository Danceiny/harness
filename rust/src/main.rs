//! The `harness` binary: the command line's entry point, mirroring Python's `cli.main`.
//!
//! Everything the invocation does lives in [`harness::cli::main_outcome`]; this file only carries
//! its [`Outcome`](harness::cli::Outcome) to the streams and exits with its code. A closed pipe
//! ends the process quietly, as it does every Unix tool: the commands print while they run, and
//! `harness board | head -1` must not end in a panic.
use std::io::Write;

fn main() {
    // SAFETY: `signal` sets one disposition, to the default one.
    unsafe {
        libc::signal(libc::SIGPIPE, libc::SIG_DFL);
    }
    if let Some(code) = harness::testbed::broker::worker() {
        std::process::exit(code);
    }
    if let Some(code) = harness::verify_audit::worker() {
        std::process::exit(code);
    }
    if let Some(code) = harness::commands::cache_recovery_worker() {
        std::process::exit(code);
    }
    let argv: Vec<String> = std::env::args().skip(1).collect();
    // Using harness keeps it current: a detached check, at most hourly, that nothing here waits for.
    if !argv.iter().any(|word| word == "uninstall") {
        harness::update::when_due(&argv);
    }
    let outcome = harness::cli::main_outcome(&argv);
    if !outcome.stdout.is_empty() {
        let _ = std::io::stdout().write_all(outcome.stdout.as_bytes());
        let _ = std::io::stdout().flush();
    }
    if !outcome.stderr.is_empty() {
        let _ = std::io::stderr().write_all(outcome.stderr.as_bytes());
    }
    harness::update::tell_terminal(&argv);
    std::process::exit(outcome.code);
}

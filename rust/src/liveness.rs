//! Agent liveness: one execution instance classified from real signals (REC-08, #503).
//!
//! The pure classifier behind `experiments/rec-08/`. It reads no clock, opens nothing and starts
//! nothing: the host passes a [`Signal`] (pid liveness, the lane record's standing, Claude Code's
//! `result.is_error`, the exit status, the last progress moment) and the moment `now`, and gets a
//! [`Verdict`] that says whether the instance is `completed`, `explicit_error`, `process_dead`,
//! `no_progress` or `running`.
//!
//! Two rules carry the issue's point:
//!
//! * **Delivery is proven only by a passed check, a recorded delivery or a `done` lane standing.**
//!   A count of tool calls is a diagnostic, never proof: a worker that made five hundred calls and
//!   exited 0 without a check that passed has not delivered.
//! * **A live pid is never preempted.** `pid_alive: Some(true)` overrides a confirmed exit; when
//!   the host cannot confirm the process ended, the verdict is what may be escalated, never a
//!   reason to start a second writer.
//!
//! The watchdog (alerts once per execution instance, backoff, generation budget, previous-round
//! record, redaction) lives in `experiments/rec-08/liveness.py`; this module mirrors its pure
//! classification so Rust callers and tests agree with the reference model. `rust/tests/rec_08.rs`
//! holds the two to the same answers.

use chrono::{DateTime, Duration, Utc};

/// The state words a verdict can carry, in a stable order.
pub const STATES: [&str; 5] = [
    "completed",
    "explicit_error",
    "process_dead",
    "no_progress",
    "running",
];

/// The stall threshold: how long without progress makes an unended instance `no_progress`.
pub const STALL_AFTER_SECS: i64 = 30 * 60;
/// Takeover backoff after the first lost generation, doubled per generation and capped.
pub const BACKOFF_BASE_SECS: i64 = 30;
pub const BACKOFF_FACTOR: i64 = 2;
pub const BACKOFF_MAX_SECS: i64 = 10 * 60;
/// How many generations one work item may have (generation 1 is the first instance).
pub const MAX_GENERATIONS: i64 = 3;

/// One observation of an execution instance, from real signals only.
///
/// Fields that are not signals — prompt text, transcripts, commands, environment values, output —
/// are deliberately absent: a caller cannot pass them and they cannot reach a verdict, an alert
/// or a carried record.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Signal {
    pub work_item: String,
    pub generation: i64,
    pub run: String,
    /// `Some(true)` alive, `Some(false)` confirmed gone, `None` the host cannot tell.
    pub pid_alive: Option<bool>,
    /// The host confirmed the old process ended (wait status collected or pid confirmed absent).
    pub exit_confirmed: Option<bool>,
    /// Exit status when the process exited normally; `None` for a signal or no status.
    pub exit_code: Option<i32>,
    /// Claude Code's final `result.is_error`: `Some(true)`, `Some(false)` or unknown.
    pub result_is_error: Option<bool>,
    /// An error record from another source arrived.
    pub error_reported: bool,
    /// Delivery proven by a recorded delivery.
    pub delivered: bool,
    /// Checks on the final tree passed: `Some(true)`, `Some(false)` or not run.
    pub checks_passed: Option<bool>,
    /// How many tool calls the executor made. Diagnostic only, never proof of delivery.
    pub tool_calls: i64,
    /// The lane record's standing word (`done`, `stopped`, `interrupted`, `not done`, ...).
    pub lane_standing: String,
    /// A human explicitly stopped the work.
    pub explicit_stop: bool,
    pub started_at: Option<DateTime<Utc>>,
    pub last_progress_at: Option<DateTime<Utc>>,
    pub lane_updated_at: Option<DateTime<Utc>>,
}

impl Signal {
    pub fn new(work_item: &str, generation: i64) -> Self {
        Self {
            work_item: work_item.to_string(),
            generation,
            ..Self::default()
        }
    }
}

/// What one observation says about the instance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Verdict {
    pub state: &'static str,
    pub reason: &'static str,
    /// Delivery proven (a passed check, a recorded delivery or a `done` lane standing).
    pub delivered: bool,
    /// The error signal present, in precedence order, or `None`.
    pub error_signal: Option<&'static str>,
    /// The old process is confirmed gone. A live pid always overrides a confirmation.
    pub ended_confirmed: bool,
    /// Which timestamp measured silence, or empty when there is none to measure against.
    pub silence_reference: &'static str,
    /// How long the instance has been silent at `now`, when there is a reference.
    pub silence_seconds: Option<i64>,
}

/// What is wrong with a signal, as a stable reason word; `None` when it is sound.
pub fn signal_problem(signal: &Signal) -> Option<&'static str> {
    if work_item_problem(&signal.work_item) {
        return Some("work_item_invalid");
    }
    if signal.generation < 1 {
        return Some("generation_not_positive_integer");
    }
    if signal.tool_calls < 0 {
        return Some("tool_calls_not_non_negative_integer");
    }
    None
}

fn work_item_problem(value: &str) -> bool {
    let value = value.trim();
    value.is_empty()
        || value.chars().all(|c| c.is_ascii_digit())
        || value.contains('/')
        || value.contains('\\')
        || value.starts_with('~')
        || value.starts_with('.')
        || value.contains('@')
}

/// Delivery is proven by a passed check, a recorded delivery or a `done` lane standing.
///
/// A failed check voids every claim, and a count of tool calls is never consulted.
pub fn delivery_proof(signal: &Signal) -> bool {
    if signal.checks_passed == Some(false) {
        return false;
    }
    signal.delivered || signal.checks_passed == Some(true) || signal.lane_standing == "done"
}

/// The error signal present, in precedence order: `result.is_error`, then a non-zero exit code,
/// then an explicit error report.
pub fn error_signal(signal: &Signal) -> Option<&'static str> {
    if signal.result_is_error == Some(true) {
        return Some("result_is_error");
    }
    if matches!(signal.exit_code, Some(code) if code != 0) {
        return Some("non_zero_exit");
    }
    if signal.error_reported {
        return Some("error_reported");
    }
    None
}

/// The old process is confirmed gone. A live pid overrides every confirmation.
pub fn ended_confirmed(signal: &Signal) -> bool {
    if signal.pid_alive == Some(true) {
        return false;
    }
    signal.pid_alive == Some(false)
        || signal.exit_confirmed == Some(true)
        || signal.lane_standing == "interrupted"
        || signal.exit_code.is_some()
}

/// Which timestamp measures silence: the last progress, else the lane record's update, else the
/// start. Progress is never inferred from tool calls or from a process merely existing.
pub fn silence_reference(signal: &Signal) -> (&'static str, Option<DateTime<Utc>>) {
    if let Some(at) = signal.last_progress_at {
        return ("last_progress_at", Some(at));
    }
    if let Some(at) = signal.lane_updated_at {
        return ("lane_updated_at", Some(at));
    }
    if let Some(at) = signal.started_at {
        return ("started_at", Some(at));
    }
    ("", None)
}

/// Classify one execution instance at `now` with the default policy.
pub fn classify(signal: &Signal, now: DateTime<Utc>) -> Verdict {
    classify_with(signal, now, STALL_AFTER_SECS)
}

/// Classify with an explicit stall threshold, in seconds.
pub fn classify_with(signal: &Signal, now: DateTime<Utc>, stall_after_secs: i64) -> Verdict {
    let proof = delivery_proof(signal);
    let error = error_signal(signal);
    let ended = ended_confirmed(signal);
    let (reference, reference_at) = silence_reference(signal);
    let silence_seconds = reference_at.map(|at| (now - at).num_seconds());

    let (state, reason) = if proof && error.is_none() {
        ("completed", "delivery_proven")
    } else if let Some(error) = error {
        ("explicit_error", error)
    } else if ended {
        if signal.exit_code == Some(0) {
            ("process_dead", "ended_without_delivery")
        } else {
            ("process_dead", "process_gone")
        }
    } else if let Some(seconds) = silence_seconds {
        if seconds >= stall_after_secs {
            ("no_progress", "silent_past_stall")
        } else {
            ("running", "progress_within_stall")
        }
    } else {
        ("running", "no_reference_time")
    };

    Verdict {
        state,
        reason,
        delivered: proof,
        error_signal: error,
        ended_confirmed: ended,
        silence_reference: reference,
        silence_seconds,
    }
}

/// Whether this stamp of the work is allowed to write: only the active generation of an open
/// work item. The host that owns the write checks it atomically before writing.
pub fn may_write(
    active_generation: i64,
    generation: i64,
    closed: bool,
    takeover_pending: bool,
) -> bool {
    !closed && !takeover_pending && generation == active_generation
}

/// How long takeover from `generation` to its successor waits: base * factor^(generation-1),
/// capped at `backoff_max`.
pub fn backoff_secs(generation: i64) -> i64 {
    backoff_with(
        generation,
        BACKOFF_BASE_SECS,
        BACKOFF_FACTOR,
        BACKOFF_MAX_SECS,
    )
}

pub fn backoff_with(generation: i64, base_secs: i64, factor: i64, max_secs: i64) -> i64 {
    if generation < 1 {
        return base_secs.min(max_secs);
    }
    let mut seconds = base_secs.min(max_secs);
    for _ in 1..generation {
        seconds = seconds.saturating_mul(factor.max(1));
        if seconds >= max_secs {
            break;
        }
    }
    seconds.min(max_secs)
}

/// Whether a lost generation may still be taken over: the budget allows another generation.
pub fn budget_allows(generation: i64) -> bool {
    budget_allows_with(generation, MAX_GENERATIONS)
}

pub fn budget_allows_with(generation: i64, max_generations: i64) -> bool {
    generation >= 1 && generation < max_generations
}

/// Backoff until a takeover is due, or `None` when the budget is spent.
pub fn takeover_due(first_seen: DateTime<Utc>, generation: i64) -> Option<DateTime<Utc>> {
    if !budget_allows(generation) {
        return None;
    }
    Some(first_seen + Duration::seconds(backoff_secs(generation)))
}

/// Free text as one safe line: credential shapes become `[redacted]` and the line is cut at 200
/// characters. Prompt text never reaches this function: records copy an allow-list of fields.
pub fn redact(text: &str) -> String {
    let mut line: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.is_empty() {
        return line;
    }
    line = redact_credentials(&line);
    if line.chars().count() > 200 {
        line = line.chars().take(200).collect();
    }
    line
}

fn redact_credentials(line: &str) -> String {
    let mut out = line.to_string();
    let rules = [
        ("sk-", "[redacted]"),
        ("ghp_", "[redacted]"),
        ("gho_", "[redacted]"),
        ("ghu_", "[redacted]"),
        ("ghs_", "[redacted]"),
        ("ghr_", "[redacted]"),
        ("github_pat_", "[redacted]"),
        ("AKIA", "[redacted]"),
        ("xoxb-", "[redacted]"),
        ("xoxp-", "[redacted]"),
    ];
    for (prefix, replacement) in rules {
        out = replace_token(&out, prefix, replacement);
    }
    // Bearer/Basic values first: `Authorization: Bearer x` -> `Authorization: [redacted]`.
    for scheme in ["Bearer ", "Basic "] {
        out = redact_after_key(&out, scheme);
    }
    for key in [
        "password=",
        "password:",
        "passwd=",
        "secret=",
        "token=",
        "token:",
        "api_key=",
        "api_key:",
        "authorization:",
        "Authorization:",
    ] {
        out = redact_after_key(&out, key);
    }
    redact_url_userinfo(&out)
}

/// Replace every `prefix`-started token up to the next whitespace or quote with `[redacted]`.
fn replace_token(line: &str, prefix: &str, replacement: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(at) = rest.find(prefix) {
        let boundary = at == 0
            || !rest[..at]
                .chars()
                .next_back()
                .is_some_and(|c| c.is_alphanumeric());
        if !boundary {
            out.push_str(&rest[..at + prefix.len()]);
            rest = &rest[at + prefix.len()..];
            continue;
        }
        out.push_str(&rest[..at]);
        out.push_str(replacement);
        rest = &rest[at + prefix.len()..];
        let end = rest
            .find(|c: char| c.is_whitespace() || c == '"' || c == '\'' || c == ',' || c == ';')
            .unwrap_or(rest.len());
        rest = &rest[end..];
    }
    out.push_str(rest);
    out
}

/// Replace the value after `key` up to whitespace, quote or punctuation with `[redacted]`.
fn redact_after_key(line: &str, key: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(at) = rest.find(key) {
        out.push_str(&rest[..at]);
        out.push_str("[redacted]");
        rest = &rest[at + key.len()..];
        let trimmed = rest.trim_start();
        let skipped = rest.len() - trimmed.len();
        rest = trimmed;
        let end = rest
            .find(|c: char| c.is_whitespace() || c == '"' || c == '\'' || c == ',' || c == ';')
            .unwrap_or(rest.len());
        let _ = skipped;
        rest = &rest[end..];
    }
    out.push_str(rest);
    out
}

/// `scheme://user:password@` -> `[redacted]@`, matching the Python model's rule.
fn redact_url_userinfo(line: &str) -> String {
    let Some(scheme_at) = line.find("://") else {
        return line.to_string();
    };
    let mut start = scheme_at;
    while start > 0 {
        let c = line[..start].chars().next_back().unwrap();
        if c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-') {
            start -= c.len_utf8();
        } else {
            break;
        }
    }
    let authority_start = scheme_at + 3;
    let authority_end = line[authority_start..]
        .find(['/', ' ', '\t'])
        .map(|offset| authority_start + offset)
        .unwrap_or(line.len());
    let authority = &line[authority_start..authority_end];
    let Some((userinfo, host)) = authority.rsplit_once('@') else {
        return line.to_string();
    };
    if !userinfo.contains(':') {
        return line.to_string();
    }
    format!(
        "{}[redacted]@{}{}",
        &line[..start],
        host,
        &line[authority_end..]
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn moment(minutes: i64) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, 1, 0, 0, 0).unwrap() + Duration::minutes(minutes)
    }

    #[test]
    fn delivery_needs_a_passed_check_a_delivery_or_a_done_lane() {
        let mut signal = Signal::new("rec08#demo", 1);
        signal.pid_alive = Some(false);
        signal.exit_confirmed = Some(true);
        signal.exit_code = Some(0);
        signal.tool_calls = 500;
        let verdict = classify(&signal, moment(60));
        assert_eq!(
            (verdict.state, verdict.reason),
            ("process_dead", "ended_without_delivery")
        );
        assert!(!verdict.delivered);

        signal.checks_passed = Some(true);
        assert_eq!(classify(&signal, moment(60)).state, "completed");

        signal.checks_passed = Some(false);
        signal.delivered = true;
        signal.lane_standing = "done".to_string();
        assert_eq!(classify(&signal, moment(60)).state, "process_dead");
    }

    #[test]
    fn result_is_error_and_non_zero_exit_are_explicit_errors() {
        let mut signal = Signal::new("rec08#demo", 1);
        signal.exit_code = Some(0);
        signal.result_is_error = Some(true);
        let verdict = classify(&signal, moment(0));
        assert_eq!(
            (verdict.state, verdict.reason),
            ("explicit_error", "result_is_error")
        );

        signal.result_is_error = Some(false);
        signal.exit_code = Some(2);
        let verdict = classify(&signal, moment(0));
        assert_eq!(
            (verdict.state, verdict.reason),
            ("explicit_error", "non_zero_exit")
        );
    }

    #[test]
    fn a_live_pid_overrides_a_confirmed_exit() {
        let mut signal = Signal::new("rec08#demo", 1);
        signal.pid_alive = Some(true);
        signal.exit_confirmed = Some(true);
        signal.exit_code = Some(1);
        let verdict = classify(&signal, moment(0));
        assert!(!verdict.ended_confirmed);
        assert_eq!(verdict.state, "explicit_error");
    }

    #[test]
    fn silence_past_the_stall_window_is_no_progress() {
        let mut signal = Signal::new("rec08#demo", 1);
        signal.pid_alive = Some(true);
        signal.started_at = Some(moment(0));
        signal.last_progress_at = Some(moment(10));
        let verdict = classify(&signal, moment(60));
        assert_eq!(
            (verdict.state, verdict.reason),
            ("no_progress", "silent_past_stall")
        );
        assert_eq!(verdict.silence_seconds, Some(3000));
        assert_eq!(verdict.silence_reference, "last_progress_at");
    }

    #[test]
    fn the_lane_updated_time_is_the_reference_without_progress() {
        let mut signal = Signal::new("rec08#demo", 1);
        signal.pid_alive = Some(true);
        signal.started_at = Some(moment(0));
        signal.lane_updated_at = Some(moment(50));
        let verdict = classify(&signal, moment(60));
        assert_eq!(verdict.silence_reference, "lane_updated_at");
        assert_eq!(verdict.silence_seconds, Some(600));
        assert_eq!(verdict.state, "running");

        signal.lane_updated_at = None;
        let verdict = classify(&signal, moment(60));
        assert_eq!(verdict.silence_reference, "started_at");
        assert_eq!(verdict.state, "no_progress");
    }

    #[test]
    fn no_reference_time_stays_running() {
        let mut signal = Signal::new("rec08#demo", 1);
        signal.pid_alive = Some(true);
        let verdict = classify(&signal, moment(600));
        assert_eq!(
            (verdict.state, verdict.reason),
            ("running", "no_reference_time")
        );
        assert_eq!(verdict.silence_seconds, None);
    }

    #[test]
    fn backoff_grows_and_is_capped() {
        assert_eq!(backoff_secs(1), 30);
        assert_eq!(backoff_secs(2), 60);
        assert_eq!(backoff_secs(3), 120);
        assert_eq!(backoff_with(1, 3600, 2, 7200), 3600);
        assert_eq!(backoff_with(2, 3600, 2, 7200), 7200);
        assert_eq!(backoff_with(3, 3600, 2, 7200), 7200);
    }

    #[test]
    fn the_generation_budget_bounds_takeover() {
        assert!(budget_allows(1));
        assert!(budget_allows(2));
        assert!(!budget_allows(3));
        assert!(!budget_allows_with(2, 2));
        assert_eq!(
            takeover_due(moment(0), 1),
            Some(moment(0) + Duration::seconds(30))
        );
        assert_eq!(takeover_due(moment(0), 3), None);
    }

    #[test]
    fn only_the_active_generation_may_write() {
        assert!(may_write(2, 2, false, false));
        assert!(!may_write(2, 1, false, false));
        assert!(!may_write(2, 2, true, false));
        assert!(!may_write(2, 2, false, true));
    }

    #[test]
    fn redaction_removes_credentials_and_keeps_a_plain_sentence() {
        assert_eq!(
            redact("worker exited with code 3"),
            "worker exited with code 3"
        );
        for raw in [
            "failed with sk-proj-abcdefgh12345678 here",
            "token=supersecretvalue123456",
            "Authorization: Bearer abcdef123456",
            "https://user:hunter2@example.com/repo",
            "key AKIAABCDEFGHIJKLMNOP leaked",
            "ghp_abcdefgh12345678",
        ] {
            let out = redact(raw);
            assert!(out.contains("[redacted]"), "{raw} -> {out}");
            for needle in [
                "abcdefgh12345678",
                "supersecretvalue123456",
                "abcdef123456",
                "hunter2",
                "AKIAABCDEFGHIJKLMNOP",
            ] {
                assert!(!out.contains(needle), "{raw} -> {out}");
            }
        }
        let long = redact(&"x ".repeat(300));
        assert!(long.chars().count() <= 200);
        assert!(!long.contains('\n'));
    }

    #[test]
    fn a_malformed_signal_is_named() {
        assert_eq!(signal_problem(&Signal::new("rec08#demo", 1)), None);
        assert_eq!(
            signal_problem(&Signal::new("rec08#demo", 0)),
            Some("generation_not_positive_integer")
        );
        assert_eq!(
            signal_problem(&Signal::new("48213", 1)),
            Some("work_item_invalid")
        );
        assert_eq!(
            signal_problem(&Signal::new("/tmp/x", 1)),
            Some("work_item_invalid")
        );
        assert_eq!(
            signal_problem(&Signal::new("a@b", 1)),
            Some("work_item_invalid")
        );
    }
}

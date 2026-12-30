//! The time one hook has to answer in.
//!
//! Every tool gives its hooks a timeout, and when one passes the tool takes the silence for an answer:
//! Claude Code says that the hook "didn't answer in time, so it didn't check this action", and the action
//! runs. Nothing in that sentence is harness's, and none of it is a decision — a gate that was cut off
//! reads as a gate that passed.
//!
//! So a hook keeps its own time. [`start`] sets it from what the tool's own hooks file gives the hook;
//! everything harness waits for (a program, a lock) is cut off at [`left`], and whoever asks [`expired`]
//! afterwards knows that what it read is not a whole answer. A hook that passes its deadline while it
//! computes is not cut off — the thread in `hooks::main` answers for it — but it has stopped waiting by then.
//!
//! The clock is this thread's: a hook does its work on one thread, and a test that sets a deadline
//! cannot shorten the wait of another test running beside it.

use std::cell::Cell;
use std::time::{Duration, Instant};

thread_local! {
    static CLOCK: Cell<Option<Clock>> = const { Cell::new(None) };
    static PASSED: Cell<bool> = const { Cell::new(false) };
}

#[derive(Clone, Copy)]
struct Clock {
    started: Instant,
    soft: Instant,
    host: Duration,
}

/// What a hook keeps to answer in once it stops waiting: a fifth of what the tool gives it, a second at
/// least and three at most. A tool that gives less than a second keeps half of it.
///
/// A second is what a thread needs to be scheduled on a machine that is busy, and the answer needs to be
/// written after that; three seconds is long enough for that and short enough to be no part of what a
/// person waits for. It grows with the budget up to that.
pub fn margin(host: Duration) -> Duration {
    (host / 5)
        .clamp(Duration::from_secs(1), Duration::from_secs(3))
        .min(host / 2)
}

/// When a hook stops waiting (`soft`) and when it answers whatever it is doing (`hard`), counted from the
/// moment it starts. Between the two it says what it found; after the second it says what it could not.
pub fn limits(host: Duration) -> (Duration, Duration) {
    let hard = host.saturating_sub(margin(host));
    (hard * 4 / 5, hard)
}

/// A deadline, for as long as it lives. Dropping it stops the clock.
#[must_use = "the deadline lasts as long as the guard"]
pub struct Deadline {
    hard: Duration,
}

impl Deadline {
    /// When the hook answers, counted from the moment [`start`] was called.
    pub fn hard(&self) -> Duration {
        self.hard
    }
}

impl Drop for Deadline {
    fn drop(&mut self) {
        CLOCK.with(|clock| clock.set(None));
        PASSED.with(|passed| passed.set(false));
    }
}

/// Start the clock with what the tool gives this hook.
pub fn start(host: Duration) -> Deadline {
    let (soft, hard) = limits(host);
    let started = Instant::now();
    CLOCK.with(|clock| {
        clock.set(Some(Clock {
            started,
            soft: started + soft,
            host,
        }))
    });
    PASSED.with(|passed| passed.set(false));
    Deadline { hard }
}

/// How long this thread may still wait; `None` when nothing is counting.
pub fn left() -> Option<Duration> {
    CLOCK.with(|clock| {
        clock
            .get()
            .map(|clock| clock.soft.saturating_duration_since(Instant::now()))
    })
}

/// `limit`, or what is left of the deadline when that is less.
pub fn within(limit: Duration) -> Duration {
    match left() {
        Some(left) => left.min(limit),
        None => limit,
    }
}

/// That a wait was cut off by the deadline, so that what was read is not a whole answer. The deadline
/// passing while the hook computes says nothing: what it found by then is what it found.
pub fn expired() -> bool {
    PASSED.with(|passed| passed.get())
}

/// Remember that a wait was cut off by the deadline rather than by a limit of its own.
pub fn passed() {
    PASSED.with(|passed| passed.set(true));
}

/// How long the hook has been at it, and what the tool gives it; `None` when nothing is counting.
pub fn spent() -> Option<(Duration, Duration)> {
    CLOCK.with(|clock| {
        clock
            .get()
            .map(|clock| (clock.started.elapsed(), clock.host))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hook_answers_before_the_tool_stops_listening() {
        for host in [1.0, 3.0, 10.0, 15.0, 20.0, 120.0] {
            let host = Duration::from_secs_f64(host);
            let (soft, hard) = limits(host);
            assert!(soft < hard, "{host:?}: stops waiting before it answers");
            assert!(hard < host, "{host:?}: answers before the tool gives up");
            assert!(
                soft > Duration::ZERO,
                "{host:?}: has something to wait with"
            );
        }
    }

    #[test]
    fn a_three_second_hook_keeps_a_second_and_a_long_one_keeps_three() {
        assert_eq!(margin(Duration::from_secs(3)), Duration::from_secs(1));
        assert_eq!(margin(Duration::from_secs(15)), Duration::from_secs(3));
        assert_eq!(margin(Duration::from_secs(120)), Duration::from_secs(3));
        // Less than a second: half of it.
        assert_eq!(
            margin(Duration::from_millis(400)),
            Duration::from_millis(200)
        );
    }

    #[test]
    fn a_wait_is_cut_off_at_the_deadline_and_says_so() {
        let _deadline = start(Duration::from_secs(1));
        assert!(!expired());
        assert!(within(Duration::from_secs(60)) < Duration::from_secs(1));
        assert!(within(Duration::from_millis(10)) <= Duration::from_millis(10));
        passed();
        assert!(expired());
        assert!(spent().is_some_and(|(_, host)| host == Duration::from_secs(1)));
    }

    #[test]
    fn no_deadline_waits_as_long_as_asked() {
        assert_eq!(left(), None);
        assert_eq!(within(Duration::from_secs(60)), Duration::from_secs(60));
        assert!(!expired());
    }

    #[test]
    fn dropping_the_deadline_stops_the_clock() {
        drop(start(Duration::from_secs(1)));
        assert_eq!(left(), None);
        assert!(!expired());
    }
}

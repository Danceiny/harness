//! Stopping a command that harness runs, together with everything the command started.
//!
//! Such a command leads a process group of its own, so that a timeout ends all of it and never a neighbour. The
//! other side of that: a Ctrl-C, a `kill` or a closed terminal reaches harness alone, and the command would run on
//! without it. So while a command runs, [`Watch`] notes these signals. The command is stopped first, with
//! [`group`], and then the signal ends this process as it always did.
//!
//! `kill -9` cannot be noted. What it leaves running is found through the slot that it still holds
//! ([`crate::place_slots`]).

#[cfg(target_os = "macos")]
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use libc::{c_int, pid_t};

use crate::util;

/// Ctrl-C, `kill`, and a terminal that was closed.
const SIGNALS: [c_int; 3] = [libc::SIGINT, libc::SIGTERM, libc::SIGHUP];

/// Between two looks at a group that is stopping.
const LOOK: Duration = Duration::from_millis(10);

/// How long the system may take over what was killed. On a Mac that is busy it takes seconds.
const KILLED: Duration = Duration::from_secs(60);

/// How long a command may take to end before it is killed: five seconds, and a second less for each run that may be
/// waiting for this one, because a run that waits kills this one when its own time is over. `above` is how many those
/// are. In the gate of a place slot there are two more: the `queue run`, and whoever ran that.
pub fn grace(above: u64) -> Duration {
    let inside = std::env::var_os(crate::place_slots::SLOT_PID).is_some_and(|pid| !pid.is_empty());
    Duration::from_secs(5 - above - 2 * u64::from(inside))
}

/// Is any process of `group` still there?
pub fn alive(group: u32) -> bool {
    // To the system these are "our own group" and "everybody", and no run of ours leads either.
    if group <= 1 {
        return false;
    }
    // SAFETY: signal 0 asks whether any process in the group can be signalled.
    let asked = unsafe { libc::kill(-(group as pid_t), 0) };
    asked == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

/// Send `signal` to every process of `group`.
fn tell(group: u32, signal: c_int) {
    #[cfg(target_os = "macos")]
    if tell_each(group, signal) {
        return;
    }
    // SAFETY: a process group that a run of ours started.
    unsafe { libc::kill(-(group as pid_t), signal) };
}

/// The same with a call for each process, many at once. False when the system does not say which they are.
///
/// A company's Mac asks its security software about each process that is signalled, and one call for the group waits
/// for one answer after the other. An answer took up to 0.3 s and a gate had 150 processes: the `queue run` that was
/// stopping it had reached few of them when it was itself killed for taking too long, and the others ran on.
#[cfg(target_os = "macos")]
fn tell_each(group: u32, signal: c_int) -> bool {
    const AT_ONCE: usize = 64;
    let mut members: Vec<pid_t> = vec![0; 8192];
    let room = std::mem::size_of_val(&members[..]) as c_int;
    // SAFETY: the call is told how much room there is.
    let found =
        unsafe { libc::proc_listpgrppids(group as pid_t, members.as_mut_ptr().cast(), room) };
    members.truncate(found.max(0) as usize);
    // The newest comes first in this list. It has to hear last: a shell whose command hears before it does starts
    // the next one.
    members.reverse();
    let next = AtomicUsize::new(0);
    let work = || {
        while let Some(pid) = members.get(next.fetch_add(1, Ordering::Relaxed)) {
            // SAFETY: a process that is in this group now, and not one that has got the number since.
            unsafe {
                if libc::getpgid(*pid) == group as pid_t {
                    libc::kill(*pid, signal);
                }
            }
        }
    };
    std::thread::scope(|scope| {
        for _ in 1..members.len().min(AT_ONCE) {
            // Without another thread the work is done all the same, by this one.
            let _ = std::thread::Builder::new().spawn_scoped(scope, work);
        }
        work();
    });
    !members.is_empty()
}

/// End every process of `group`: with `signal`, then with TERM, which a shell's background jobs do not ignore as
/// they do INT, and after `grace` with KILL.
///
/// `reap` is called between two looks. A child of this process that has ended stays in its group until this process
/// has asked how it ended.
pub fn group(group: u32, signal: c_int, grace: Duration, mut reap: impl FnMut()) {
    // SAFETY: getpgrp only answers.
    if group <= 1 || group == unsafe { libc::getpgrp() } as u32 {
        return;
    }
    let steps = match signal {
        libc::SIGTERM => vec![(signal, grace)],
        _ => vec![(signal, grace / 2), (libc::SIGTERM, grace / 2)],
    };
    for (signal, patience) in steps.into_iter().chain([(libc::SIGKILL, KILLED)]) {
        let until = Instant::now() + patience;
        let mut again = true;
        loop {
            if again {
                tell(group, signal);
            }
            // KILL is sent until nobody is left. The system reaches one process after the other, and a shell whose
            // command was killed first has started the next one, unsignalled, before its own turn came.
            again = signal == libc::SIGKILL;
            reap();
            if !alive(group) {
                return;
            }
            if Instant::now() >= until {
                break;
            }
            std::thread::sleep(LOOK);
        }
    }
}

/// The signal that came while somebody watched, or 0.
static TOLD: AtomicI32 = AtomicI32::new(0);

/// How many runs of this process watch, and what the signals did before the first of them.
static WATCHES: Mutex<(usize, Vec<(c_int, libc::sigaction)>)> = Mutex::new((0, Vec::new()));

extern "C" fn note(signal: c_int) {
    TOLD.store(signal, Ordering::SeqCst);
}

fn watches() -> MutexGuard<'static, (usize, Vec<(c_int, libc::sigaction)>)> {
    WATCHES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// For as long as one lives, a signal that would end this process is noted instead. When the last one goes, a signal
/// that was noted does what it would have done.
///
/// Take it before the command starts, and look at [`Watch::told`] while the command runs.
pub struct Watch {
    /// When it began, in the form that the queue writes.
    pub since: String,
}

impl Watch {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        let mut watches = watches();
        if watches.0 == 0 {
            TOLD.store(0, Ordering::SeqCst);
            for signal in SIGNALS {
                // SAFETY: both structures are initialised, and `note` only stores a number.
                unsafe {
                    let mut before: libc::sigaction = std::mem::zeroed();
                    libc::sigaction(signal, std::ptr::null(), &mut before);
                    // Ignored on purpose, under `nohup` or behind a script's `&`, and it stays so.
                    if before.sa_sigaction == libc::SIG_IGN {
                        continue;
                    }
                    let mut noted: libc::sigaction = std::mem::zeroed();
                    noted.sa_sigaction = note as extern "C" fn(c_int) as usize;
                    noted.sa_flags = libc::SA_RESTART;
                    libc::sigemptyset(&mut noted.sa_mask);
                    libc::sigaction(signal, &noted, std::ptr::null_mut());
                    watches.1.push((signal, before));
                }
            }
        }
        watches.0 += 1;
        Self {
            since: util::iso(util::now()),
        }
    }

    /// The signal that told this process to stop.
    pub fn told(&self) -> Option<c_int> {
        Some(TOLD.load(Ordering::SeqCst)).filter(|signal| *signal != 0)
    }

    /// The command has stopped, and the signal it was for ends this process: at once, or as soon as the other
    /// commands that this process runs have stopped too.
    pub fn end(self) -> ! {
        drop(self);
        loop {
            std::thread::sleep(KILLED);
        }
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        let mut watches = watches();
        watches.0 -= 1;
        if watches.0 > 0 {
            return;
        }
        for (signal, before) in watches.1.drain(..) {
            // SAFETY: what the system said the signal did before.
            unsafe { libc::sigaction(signal, &before, std::ptr::null_mut()) };
        }
        if let Some(signal) = self.told() {
            // SAFETY: the signal came, and nobody is left who would act on it.
            unsafe { libc::raise(signal) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::Home;
    use std::io::Read;
    use std::os::unix::process::{CommandExt, ExitStatusExt};
    use std::process::{Child, Command, ExitStatus, Stdio};

    /// `script` in a process group of its own, once it has said that it is ready.
    fn started(script: &str) -> Child {
        let mut child = Command::new("sh")
            .args(["-c", script])
            .process_group(0)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut said = [0u8; 1];
        child
            .stdout
            .as_mut()
            .unwrap()
            .read_exact(&mut said)
            .unwrap();
        child
    }

    fn stopped(child: &mut Child, signal: c_int, grace: Duration) {
        let id = child.id();
        group(id, signal, grace, || {
            let _ = child.try_wait();
        });
        let left = alive(id);
        if left {
            // Not even a test that fails leaves something running.
            tell(id, libc::SIGKILL);
        }
        assert!(!left, "something of the group is still there");
    }

    /// The leader of a group that is stopped ends as `expected`, because it was asked to and not because it was killed.
    fn asked(script: &str, signal: c_int, expected: impl Fn(ExitStatus) -> bool) {
        // Longer and longer, for a machine that is too busy to answer in the short time.
        let heard = [0.4, 4.0, 40.0].into_iter().any(|grace| {
            let mut child = started(script);
            stopped(&mut child, signal, Duration::from_secs_f64(grace));
            expected(child.wait().unwrap())
        });
        assert!(heard, "it was killed, not asked to end");
    }

    #[test]
    fn a_group_is_stopped_when_its_last_process_is_gone_and_not_when_its_leader_is() {
        // The leader ends at the first TERM. What it left in the background was told to ignore that.
        let script = "(trap '' TERM; echo; while :; do sleep 600; done) & exec sleep 600";
        asked(script, libc::SIGTERM, |ended| {
            ended.signal() == Some(libc::SIGTERM)
        });
    }

    #[test]
    fn what_ignores_the_signal_is_told_with_term_before_it_is_killed() {
        // A shell without job control starts its background jobs like this one: they do not hear an INT.
        let script = "trap '' INT; trap 'exit 7' TERM; sleep 600 & echo; while :; do wait; done";
        asked(script, libc::SIGINT, |ended| ended.code() == Some(7));
    }

    #[test]
    fn a_crowd_is_told_to_the_last_process() {
        // More than are told at once. Each waits for a line that nobody writes, and none is a program to start.
        let script = "exec 3<&0; n=0; while [ $n -lt 150 ]; do (read -r line <&3) & n=$((n + 1)); done; echo; wait";
        let mut child = started(script);
        let began = Instant::now();
        stopped(&mut child, libc::SIGTERM, util::HANGS);
        assert!(
            began.elapsed() < util::HANGS,
            "somebody had to be killed, because nobody told them to end"
        );
    }

    #[test]
    fn a_run_has_less_time_than_the_one_that_waits_for_it() {
        let mut home = Home::new("stop-");
        home.set_more(crate::place_slots::SLOT_PID, "");
        // Its own time is over; it was told to stop; a `queue run`, which was told to by one of these.
        let mut times = vec![grace(0), grace(1), grace(2)];
        // It was told to stop, and it runs in the gate of that `queue run`.
        home.set_more(crate::place_slots::SLOT_PID, "4242");
        times.push(grace(1));
        assert!(times.windows(2).all(|two| two[0] > two[1]), "{times:?}");
    }

    #[test]
    fn a_group_is_never_everybody_nor_our_own() {
        // SAFETY: getpgrp only answers.
        for id in [0, 1, unsafe { libc::getpgrp() } as u32] {
            group(id, libc::SIGKILL, Duration::ZERO, || {
                panic!("{id} was signalled")
            });
        }
    }
}

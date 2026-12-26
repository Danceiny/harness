// Decomposition probe for `util::run_timed` (issue #406).
//
// `as_is` below is `util::run_timed` as `main` had it at 61ef2ef, copied statement for statement. The only
// additions are `Instant::now()` readings at the phase boundaries, so that the overshoot the issue measured
// as one number can be split into the costs the issue names but does not separate:
//
//   spawn     `.spawn()` itself, before `let deadline = Instant::now() + timeout`. Never charged to the budget.
//   threads   taking the two pipes and starting the two drain threads. Also before the deadline.
//   late      how long past `deadline` the polling thread took to notice it: the 5 ms sleep is a floor and the
//             deadline is only read on waking, so this holds the granularity and the scheduler's share of it.
//   kill      `child.kill()`                 |
//   reap      `child.wait()`                 |  all three after the deadline has already passed
//   join      joining the two drain threads  |
//
// The identity is exact for a killed child: total - budget == spawn + threads + late + kill + reap + join.
//
// Two candidates:
//   kept   the poll never sleeps past the deadline, and the timeout path does not join the drain threads —
//          on that path their output is discarded anyway, so the join only waits for two helper threads to
//          be scheduled on a machine that has nothing to spare. The deadline is still taken after the spawn,
//          so no call that would have succeeded becomes a timeout.
//   fixed  `kept`, and the deadline is taken before the spawn as well, so the spawn is charged to the budget.
//
// Standalone on purpose: `rustc -O --edition 2021 probe.rs -o probe`, std only, no crate, no harness home,
// no network. It never reads or writes ~/.harness.

use std::io::Read;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

fn drain(mut stream: Option<impl Read>) -> Vec<u8> {
    let mut bytes = Vec::new();
    if let Some(stream) = stream.as_mut() {
        let _ = stream.read_to_end(&mut bytes);
    }
    bytes
}

/// A strict partition of the wall clock between entry and return: `spawn_only + threads + wait + kill +
/// reap + join == total`, in both variants, so the two can be compared on the same footing. `late` is a
/// derived diagnostic — how far past the deadline the decision to kill was taken — and is NOT a member of
/// the partition: in the candidate the deadline is taken before the spawn, so lateness overlaps the spawn.
#[derive(Default)]
struct Phases {
    outcome: &'static str,
    total_us: u128,
    spawn_only_us: u128,
    threads_us: u128,
    wait_us: u128,
    kill_us: u128,
    reap_us: u128,
    join_us: u128,
    late_us: u128,
}

impl Phases {
    fn row(&self, arm: &str, variant: &str, kind: &str, budget_ms: u64, threads: usize) -> String {
        format!(
            "{arm},{variant},{kind},{budget_ms},{threads},{},{},{},{},{},{},{},{},{},{},{}",
            self.outcome,
            self.total_us,
            self.total_us as i128 - (budget_ms as i128) * 1000,
            self.spawn_only_us,
            self.threads_us,
            self.wait_us,
            self.kill_us,
            self.reap_us,
            self.join_us,
            self.kill_us + self.reap_us + self.join_us,
            self.late_us,
        )
    }
}

/// `run_timed` as it stands on `main`, instrumented.
fn as_is(command: &mut Command, timeout: Duration) -> Phases {
    let mut phases = Phases::default();
    let t0 = Instant::now();
    let child = command.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn();
    let t_spawned = Instant::now();
    phases.spawn_only_us = (t_spawned - t0).as_micros();
    let mut child = match child {
        Ok(child) => child,
        Err(_) => {
            phases.outcome = "spawn-failed";
            return phases;
        }
    };
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let out = std::thread::spawn(move || drain(stdout));
    let err = std::thread::spawn(move || drain(stderr));
    let t_dl = Instant::now();
    phases.threads_us = (t_dl - t_spawned).as_micros();
    let deadline = t_dl + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(5)),
            Ok(None) => {
                let t_notice = Instant::now();
                phases.wait_us = (t_notice - t_dl).as_micros();
                phases.late_us = t_notice.saturating_duration_since(deadline).as_micros();
                let _ = child.kill();
                let t_killed = Instant::now();
                let _ = child.wait();
                let t_reaped = Instant::now();
                let _ = out.join();
                let _ = err.join();
                let t_ret = Instant::now();
                phases.kill_us = (t_killed - t_notice).as_micros();
                phases.reap_us = (t_reaped - t_killed).as_micros();
                phases.join_us = (t_ret - t_reaped).as_micros();
                phases.total_us = (t_ret - t0).as_micros();
                phases.outcome = "timed-out";
                return phases;
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = out.join();
                let _ = err.join();
                phases.outcome = "wait-error";
                phases.total_us = t0.elapsed().as_micros();
                return phases;
            }
        }
    };
    let t_seen = Instant::now();
    phases.wait_us = (t_seen - t_dl).as_micros();
    let _ = status;
    let _ = out.join().unwrap_or_default();
    let _ = err.join().unwrap_or_default();
    let t_ret = Instant::now();
    phases.join_us = (t_ret - t_seen).as_micros();
    phases.total_us = (t_ret - t0).as_micros();
    phases.outcome = "exited";
    phases
}

/// The candidate: deadline before the spawn, no sleep past the deadline, no join on the timeout path.
fn fixed(command: &mut Command, timeout: Duration) -> Phases {
    let mut phases = Phases::default();
    let t0 = Instant::now();
    let deadline = t0 + timeout;
    let child = command.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn();
    let t_spawned = Instant::now();
    phases.spawn_only_us = (t_spawned - t0).as_micros();
    let mut child = match child {
        Ok(child) => child,
        Err(_) => {
            phases.outcome = "spawn-failed";
            return phases;
        }
    };
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let out = std::thread::spawn(move || drain(stdout));
    let err = std::thread::spawn(move || drain(stderr));
    let t_dl = Instant::now();
    phases.threads_us = (t_dl - t_spawned).as_micros();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                let now = Instant::now();
                let left = deadline.saturating_duration_since(now);
                if left.is_zero() {
                    phases.wait_us = (now - t_dl).as_micros();
                    phases.late_us = now.saturating_duration_since(deadline).as_micros();
                    let _ = child.kill();
                    let t_killed = Instant::now();
                    let _ = child.wait();
                    let t_reaped = Instant::now();
                    // The drain threads are left to finish on their own: their output is discarded on this
                    // path, and the pipes reach EOF once the killed child's ends are closed.
                    phases.kill_us = (t_killed - now).as_micros();
                    phases.reap_us = (t_reaped - t_killed).as_micros();
                    phases.join_us = 0;
                    phases.total_us = (t_reaped - t0).as_micros();
                    debug_assert_eq!(
                        phases.total_us,
                        phases.spawn_only_us + phases.threads_us + phases.wait_us + phases.kill_us + phases.reap_us
                    );
                    phases.outcome = "timed-out";
                    return phases;
                }
                std::thread::sleep(left.min(Duration::from_millis(5)));
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                phases.outcome = "wait-error";
                phases.total_us = t0.elapsed().as_micros();
                return phases;
            }
        }
    };
    let t_seen = Instant::now();
    phases.wait_us = (t_seen - t_dl).as_micros();
    let _ = status;
    let _ = out.join().unwrap_or_default();
    let _ = err.join().unwrap_or_default();
    let t_ret = Instant::now();
    phases.join_us = (t_ret - t_seen).as_micros();
    phases.total_us = (t_ret - t0).as_micros();
    phases.outcome = "exited";
    phases
}

/// The narrower candidate: the deadline is still taken after the spawn, exactly as today, so no call that
/// would have succeeded is turned into a timeout. Only the two costs that buy nothing are dropped: the poll
/// never sleeps past the deadline, and the timeout path does not join the drain threads whose output it
/// then discards.
fn kept(command: &mut Command, timeout: Duration) -> Phases {
    let mut phases = Phases::default();
    let t0 = Instant::now();
    let child = command.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn();
    let t_spawned = Instant::now();
    phases.spawn_only_us = (t_spawned - t0).as_micros();
    let mut child = match child {
        Ok(child) => child,
        Err(_) => {
            phases.outcome = "spawn-failed";
            return phases;
        }
    };
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let out = std::thread::spawn(move || drain(stdout));
    let err = std::thread::spawn(move || drain(stderr));
    let t_dl = Instant::now();
    phases.threads_us = (t_dl - t_spawned).as_micros();
    let deadline = t_dl + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                let now = Instant::now();
                let left = deadline.saturating_duration_since(now);
                if left.is_zero() {
                    phases.wait_us = (now - t_dl).as_micros();
                    phases.late_us = now.saturating_duration_since(deadline).as_micros();
                    let _ = child.kill();
                    let t_killed = Instant::now();
                    let _ = child.wait();
                    let t_reaped = Instant::now();
                    phases.kill_us = (t_killed - now).as_micros();
                    phases.reap_us = (t_reaped - t_killed).as_micros();
                    phases.join_us = 0;
                    phases.total_us = (t_reaped - t0).as_micros();
                    phases.outcome = "timed-out";
                    return phases;
                }
                std::thread::sleep(left.min(Duration::from_millis(5)));
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                phases.outcome = "wait-error";
                phases.total_us = t0.elapsed().as_micros();
                return phases;
            }
        }
    };
    let t_seen = Instant::now();
    phases.wait_us = (t_seen - t_dl).as_micros();
    let _ = status;
    let _ = out.join().unwrap_or_default();
    let _ = err.join().unwrap_or_default();
    let t_ret = Instant::now();
    phases.join_us = (t_ret - t_seen).as_micros();
    phases.total_us = (t_ret - t0).as_micros();
    phases.outcome = "exited";
    phases
}

fn child_for(kind: &str, repo: &str) -> Command {
    match kind {
        // A child that cannot finish inside any budget here: the pure timeout path.
        "hang" => {
            let mut c = Command::new("sleep");
            c.arg("10");
            c
        }
        // A child that is already gone: the success path, so spawn and the joins stand alone.
        "quick" => Command::new("true"),
        // What the issue measured: a real git read of a real repository.
        "git" => {
            let mut c = Command::new("git");
            c.args(["-C", repo, "ls-files", "-z"]);
            c.env("GIT_OPTIONAL_LOCKS", "0");
            c
        }
        other => panic!("unknown child kind: {}", other),
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    // probe <arm> <variant> <child> <budget_ms> <threads> <iters-per-thread> <repo>
    let arm = args[1].clone();
    let variant = args[2].clone();
    let kind = args[3].clone();
    let budget_ms: u64 = args[4].parse().unwrap();
    let threads: usize = args[5].parse().unwrap();
    let iters: usize = args[6].parse().unwrap();
    let repo = args[7].clone();
    let timeout = Duration::from_millis(budget_ms);

    let mut workers = Vec::new();
    for _ in 0..threads {
        let (arm, variant, kind, repo) = (arm.clone(), variant.clone(), kind.clone(), repo.clone());
        workers.push(std::thread::spawn(move || {
            let mut rows = Vec::with_capacity(iters * 3);
            for _ in 0..iters {
                // Both variants in turn, in the same worker, so neither gets a quieter machine than the
                // other: running them one after the other confounds the variant with whatever the machine
                // was doing at the time, and at this parallelism that drift is wider than the difference.
                for (name, run) in [
                    ("as-is", as_is as fn(&mut Command, Duration) -> Phases),
                    ("kept", kept as fn(&mut Command, Duration) -> Phases),
                    ("fixed", fixed as fn(&mut Command, Duration) -> Phases),
                ] {
                    if variant != "both" && variant != name {
                        continue;
                    }
                    let mut command = child_for(&kind, &repo);
                    let p = run(&mut command, timeout);
                    rows.push(p.row(&arm, name, &kind, budget_ms, threads));
                }
            }
            rows
        }));
    }
    let mut out = String::new();
    for worker in workers {
        for row in worker.join().unwrap() {
            out.push_str(&row);
            out.push('\n');
        }
    }
    print!("{out}");
}

//! The local broker schedules only interchangeable reads. A project is a
//! fairness boundary; the caller's key must ALSO cover identity, target,
//! effective configuration and all request semantics. No completed read is
//! kept for subsequent requests.
use std::{
    collections::VecDeque,
    io,
    panic::{catch_unwind, AssertUnwindSafe},
    sync::{Arc, Condvar, Mutex, OnceLock},
    time::{Duration, Instant},
};

const GLOBAL: usize = 8;
const PER_PROJECT: usize = 4;
const MAX_WAITING: usize = 64;

struct Flight {
    project: String,
    key: String,
    result: OnceLock<io::Result<String>>,
}

struct Pending {
    flight: Arc<Flight>,
    callers: usize,
}

#[derive(Default)]
struct State {
    running: Vec<Arc<Flight>>,
    // One FIFO per project. The front project moves to the back after
    // dispatching one read, skipping projects at their own limit.
    queues: VecDeque<VecDeque<Pending>>,
    waiting: usize,
}

impl State {
    fn join(&mut self, project: &str, key: &str) -> io::Result<Arc<Flight>> {
        if self.waiting >= MAX_WAITING {
            return Err(io::Error::new(io::ErrorKind::WouldBlock, "read queue full"));
        }
        self.waiting += 1;
        if let Some(found) = self
            .running
            .iter()
            .find(|f| f.project == project && f.key == key)
        {
            return Ok(found.clone());
        }
        let queue = match self
            .queues
            .iter_mut()
            .find(|q| q[0].flight.project == project)
        {
            Some(q) => q,
            None => {
                self.queues.push_back(VecDeque::new());
                self.queues.back_mut().unwrap()
            }
        };
        if let Some(found) = queue.iter_mut().find(|p| p.flight.key == key) {
            found.callers += 1;
            return Ok(found.flight.clone());
        }
        let flight = Arc::new(Flight {
            project: project.into(),
            key: key.into(),
            result: OnceLock::new(),
        });
        queue.push_back(Pending {
            flight: flight.clone(),
            callers: 1,
        });
        Ok(flight)
    }

    fn start(&mut self, flight: &Arc<Flight>) -> bool {
        if self.running.len() >= GLOBAL {
            return false;
        }
        let Some(index) = self.queues.iter().position(|q| {
            self.running
                .iter()
                .filter(|f| f.project == q[0].flight.project)
                .count()
                < PER_PROJECT
        }) else {
            return false;
        };
        if !Arc::ptr_eq(&self.queues[index][0].flight, flight) {
            return false;
        }
        let mut q = self.queues.remove(index).unwrap();
        q.pop_front();
        if !q.is_empty() {
            self.queues.push_back(q);
        }
        self.running.push(flight.clone());
        true
    }

    // A waiting caller can withdraw without cancelling another caller's work.
    fn withdraw(&mut self, flight: &Arc<Flight>) {
        if let Some(q) = self
            .queues
            .iter_mut()
            .find(|q| q[0].flight.project == flight.project)
        {
            if let Some(p) = q.iter_mut().find(|p| Arc::ptr_eq(&p.flight, flight)) {
                p.callers -= 1;
                q.retain(|p| p.callers > 0);
            }
        }
        self.queues.retain(|q| !q.is_empty());
    }
}

#[derive(Default)]
struct Scheduler {
    state: Mutex<State>,
    changed: Condvar,
}

impl Scheduler {
    fn run(
        &self,
        project: &str,
        key: &str,
        timeout: Duration,
        work: impl FnOnce() -> io::Result<String>,
    ) -> io::Result<String> {
        let start = Instant::now();
        let mut state = self.state.lock().unwrap();
        let flight = state.join(project, key)?;
        loop {
            let remaining = timeout.saturating_sub(start.elapsed());
            if remaining.is_zero() {
                state.waiting -= 1;
                state.withdraw(&flight);
                self.changed.notify_all();
                return Err(io::ErrorKind::TimedOut.into());
            }
            if let Some(result) = flight.result.get() {
                state.waiting -= 1;
                drop(state);
                return result
                    .as_ref()
                    .cloned()
                    .map_err(|e| io::Error::new(e.kind(), e.to_string()));
            }
            if state.start(&flight) {
                state.waiting -= 1;
                self.changed.notify_all();
                break;
            }
            state = self.changed.wait_timeout(state, remaining).unwrap().0;
        }
        drop(state);
        let result = catch_unwind(AssertUnwindSafe(work))
            .unwrap_or_else(|_| Err(io::Error::other("provider read panicked")));
        let mut state = self.state.lock().unwrap();
        state.running.retain(|f| !Arc::ptr_eq(f, &flight));
        if state.waiting > 0 {
            self.changed.notify_all();
        }
        // With no joiner, return the response without copying its body.
        if Arc::strong_count(&flight) > 1 {
            let _ = flight.result.set(
                result
                    .as_ref()
                    .cloned()
                    .map_err(|e| io::Error::new(e.kind(), e.to_string())),
            );
        }
        result
    }
}

/// The timeout limits queueing and joining. The winning closure must bound
/// its own I/O. No worker thread or retry is created by the scheduler.
pub fn run(
    project: &str,
    key: &str,
    timeout: Duration,
    work: impl FnOnce() -> io::Result<String>,
) -> io::Result<String> {
    static SCHEDULER: OnceLock<Scheduler> = OnceLock::new();
    SCHEDULER
        .get_or_init(Scheduler::default)
        .run(project, key, timeout, work)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread;

    const BUDGET: Duration = Duration::from_secs(10);

    #[test]
    fn round_robin_skips_saturated_projects_and_bounds_total_work() {
        let mut state = State::default();
        let jobs: Vec<_> = (0..6)
            .map(|i| state.join("a", &i.to_string()).unwrap())
            .collect();
        let b = state.join("b", "0").unwrap();
        assert!(state.start(&jobs[0]));
        assert!(!state.start(&jobs[1]));
        assert!(state.start(&b));
        for job in &jobs[1..PER_PROJECT] {
            assert!(state.start(job));
        }
        assert!(!state.start(&jobs[PER_PROJECT]));
        for i in 1..PER_PROJECT {
            let job = state.join("b", &i.to_string()).unwrap();
            assert!(state.start(&job));
        }
        let c = state.join("c", "0").unwrap();
        assert_eq!(state.running.len(), GLOBAL);
        assert!(!state.start(&c));
        state.running.retain(|f| !Arc::ptr_eq(f, &b));
        assert!(state.start(&c));
    }

    #[test]
    fn overload_rejects_without_ever_starting_extra_work() {
        let scheduler = Scheduler::default();
        for _ in 0..MAX_WAITING {
            scheduler.state.lock().unwrap().join("a", "1").unwrap();
        }
        let error = scheduler
            .run("a", "2", BUDGET, || panic!("full"))
            .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::WouldBlock);
    }

    #[test]
    fn queued_cancellation_keeps_other_callers_and_removes_empty_queues() {
        let mut state = State::default();
        let first = state.join("p", "a").unwrap();
        let next = state.join("p", "a").unwrap();
        let other = state.join("q", "a").unwrap();
        state.withdraw(&first);
        state.withdraw(&other);
        assert!(state.start(&next));
        assert!(state.queues.is_empty());
    }

    #[test]
    fn a_follower_times_out_alone_and_a_finished_read_is_not_cached() {
        let scheduler = Scheduler::default();
        let result = scheduler
            .run("p", "k", BUDGET, || {
                let error = scheduler
                    .run("p", "k", Duration::from_millis(5), || panic!("duplicate"))
                    .unwrap_err();
                assert_eq!(error.kind(), io::ErrorKind::TimedOut);
                scheduler.run("q", "k", BUDGET, || Ok("q".into()))
            })
            .unwrap();
        assert_eq!(result, "q");
        assert_eq!(
            scheduler
                .run("p", "k", BUDGET, || Ok("new".into()))
                .unwrap(),
            "new"
        );
        assert_eq!(scheduler.state.lock().unwrap().waiting, 0);
    }

    #[test]
    fn simultaneous_reads_share_the_result_and_release_slots_after_failure() {
        let scheduler = Scheduler::default();
        for fail in [false, true] {
            thread::scope(|scope| {
                let (tx, rx) = std::sync::mpsc::channel();
                let scheduler = &scheduler;
                let leader = scope.spawn(move || {
                    scheduler.run("p", "x", BUDGET, || {
                        tx.send(()).unwrap();
                        let start = Instant::now();
                        while scheduler.state.lock().unwrap().waiting == 0 {
                            assert!(start.elapsed() < BUDGET);
                            thread::yield_now();
                        }
                        if fail {
                            panic!("simulated read failure")
                        }
                        Ok("one".into())
                    })
                });
                rx.recv_timeout(BUDGET).unwrap();
                let joined = scheduler.run("p", "x", BUDGET, || Ok("two".into()));
                let original = leader.join().unwrap();
                for result in [original, joined] {
                    if fail {
                        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::Other);
                    } else {
                        assert_eq!(result.unwrap(), "one");
                    }
                }
            });
            let state = scheduler.state.lock().unwrap();
            assert!(state.running.is_empty() && state.queues.is_empty());
            assert_eq!(state.waiting, 0);
        }
    }
}

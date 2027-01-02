//! One worker reads for the tray, WebView and paired phones. Never run the
//! CLI, serialize a board, enter AppKit or wait for a reply under this lock.
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde_json::Value;
use tauri::async_runtime::{channel, Receiver, Sender};

use super::{harness, Reading};

#[derive(Default)]
pub(super) struct Desk {
    state: Mutex<Shown>,
    wake: Condvar,
}

#[derive(Default)]
pub(super) struct Shown {
    pub recent: Option<(Instant, Arc<Reading>)>,
    /// Last successful board, retained across read errors.
    pub board: Arc<Value>,
    epoch: u64,
    pending: bool,
    busy: bool,
    replies: Vec<Sender<Arc<Reading>>>,
}

impl Desk {
    pub fn lock(&self) -> MutexGuard<'_, Shown> {
        self.state.lock().unwrap_or_else(|err| err.into_inner())
    }

    fn enqueue(&self, reply: Option<Sender<Arc<Reading>>>) {
        let mut state = self.lock();
        if let Some((_, reading)) = state
            .recent
            .as_ref()
            .filter(|(at, _)| at.elapsed() < Duration::from_secs(1))
        {
            if let Some(tx) = reply {
                let _ = tx.try_send(reading.clone());
            }
            return;
        }
        if let Some(tx) = reply {
            state.replies.push(tx);
        }
        if !state.busy {
            state.pending = true;
            self.wake.notify_one();
        }
    }

    pub fn request(&self) -> Receiver<Arc<Reading>> {
        let (tx, rx) = channel(1);
        self.enqueue(Some(tx));
        rx
    }

    /// Focus only needs a notification when the content changes.
    pub fn focus(&self) {
        self.enqueue(None);
    }

    pub fn invalidate(&self) {
        let mut state = self.lock();
        state.epoch = state.epoch.wrapping_add(1);
        state.recent = None;
        state.pending = true;
        self.wake.notify_one();
    }

    /// Called only by the worker. A pending request beats the poll timer.
    pub fn begin(&self, delay: Duration) -> u64 {
        let (mut state, _) = self
            .wake
            .wait_timeout_while(self.lock(), delay, |s| !s.pending)
            .unwrap_or_else(|err| err.into_inner());
        state.busy = true;
        state.pending = false;
        state.epoch
    }

    /// A write during a read supersedes the entire result. Keep all waiters
    /// attached until the worker finishes the immediate post-write read.
    pub fn publish(&self, epoch: u64, reading: &Arc<Reading>) -> bool {
        let board = reading.board.clone().map(Arc::new);
        let mut state = self.lock();
        state.busy = false;
        if state.epoch != epoch {
            return false;
        }
        let previous = state.recent.replace((Instant::now(), reading.clone()));
        let old_board = board.map(|board| std::mem::replace(&mut state.board, board));
        let replies = std::mem::take(&mut state.replies);
        drop(state);
        drop((previous, old_board));
        for tx in replies {
            let _ = tx.try_send(reading.clone());
        }
        true
    }
}

pub(super) fn response(reply: Option<Arc<Reading>>) -> Reading {
    reply.as_deref().cloned().unwrap_or_else(|| Reading {
        board: None,
        problem: Some(harness::failed("Board reader unavailable.")),
    })
}

/// A poll changes the timestamp even if all task and decision data stayed
/// identical. Compare without cloning or serializing a second full board.
pub(super) fn changed(last: Option<&Reading>, next: &Reading) -> bool {
    let Some(last) = last else { return true };
    if last.problem != next.problem {
        return true;
    }
    match (
        last.board.as_ref().and_then(Value::as_object),
        next.board.as_ref().and_then(Value::as_object),
    ) {
        (Some(a), Some(b)) => {
            a.iter().any(|(k, v)| k != "at" && b.get(k) != Some(v))
                || b.keys().any(|k| k != "at" && !a.contains_key(k))
        }
        _ => last.board != next.board,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sample(n: u32) -> Arc<Reading> {
        Arc::new(Reading {
            board: Some(json!({"at": n, "open": [n]})),
            problem: None,
        })
    }

    #[test]
    fn concurrent_requests_and_focus_join_one_flight_without_blocking_state() {
        let desk = Desk::default();
        let mut window = desk.request();
        let epoch = desk.begin(Duration::ZERO);
        let phone = desk.request();
        desk.focus();
        assert!(!desk.lock().pending);
        assert!(window.try_recv().is_err());
        let value = sample(1);
        assert!(desk.publish(epoch, &value));
        for mut rx in [window, phone, desk.request()] {
            assert!(Arc::ptr_eq(&rx.try_recv().unwrap(), &value));
        }
        assert!(!desk.lock().pending);
    }

    #[test]
    fn request_wakes_a_sleeping_poller_and_does_not_lock_the_last_board() {
        let desk = Desk::default();
        let (started, flight) = std::sync::mpsc::channel();
        let (release, allow) = std::sync::mpsc::channel();
        std::thread::scope(|scope| {
            let service = &desk;
            scope.spawn(move || {
                let epoch = service.begin(Duration::from_secs(30));
                started.send(()).unwrap();
                allow.recv_timeout(Duration::from_secs(5)).unwrap();
                assert!(service.publish(epoch, &sample(5)));
            });
            let mut window = desk.request();
            flight.recv_timeout(Duration::from_secs(5)).unwrap();
            assert!(desk.state.try_lock().is_ok());
            let mut phone = desk.request();
            release.send(()).unwrap();
            assert!(Arc::ptr_eq(
                &window.blocking_recv().unwrap(),
                &phone.blocking_recv().unwrap()
            ));
        });
    }

    #[test]
    fn write_during_read_discards_obsolete_result_and_retries_for_all_waiters() {
        let desk = Desk::default();
        let mut before = desk.request();
        let epoch = desk.begin(Duration::ZERO);
        desk.invalidate();
        let mut after = desk.request();
        assert!(!desk.publish(epoch, &sample(1)));
        assert!(before.try_recv().is_err());
        assert!(after.try_recv().is_err());
        assert!(desk.lock().recent.is_none());
        assert!(desk.lock().pending);
        let fresh = sample(2);
        assert!(desk.publish(desk.begin(Duration::ZERO), &fresh));
        assert!(Arc::ptr_eq(&before.try_recv().unwrap(), &fresh));
        assert!(Arc::ptr_eq(&after.try_recv().unwrap(), &fresh));
    }

    #[test]
    fn ignore_clock_ticks_but_emit_content_changes_errors_and_recovery() {
        let first = sample(1);
        let mut tick = (*first).clone();
        tick.board.as_mut().unwrap()["at"] = json!(2);
        assert!(!changed(Some(&first), &tick));
        assert!(changed(Some(&first), &sample(2)));
        tick.board.as_mut().unwrap()["extra"] = json!(true);
        assert!(changed(Some(&tick), &first));
        let error = Arc::new(response(None));
        assert!(changed(Some(&first), &error));
        assert!(!changed(Some(&error), &error));
        assert!(changed(Some(&error), &first));
        let desk = Desk::default();
        assert!(desk.publish(desk.begin(Duration::ZERO), &first));
        assert!(desk.publish(desk.begin(Duration::ZERO), &error));
        assert_eq!(desk.lock().board.as_ref(), first.board.as_ref().unwrap());
        assert!(Arc::ptr_eq(&desk.request().try_recv().unwrap(), &error));
    }
}

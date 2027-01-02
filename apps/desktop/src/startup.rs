//! Measure startup from main() without recording the board, URLs or account.
use std::sync::Mutex;
#[cfg(any(test, target_os = "macos"))]
use std::time::Duration;
use std::time::Instant;
use tauri::{Manager, WebviewWindow};

pub struct Startup {
    start: Instant,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    #[cfg(any(test, target_os = "macos"))]
    attempt: u64,
    painted: bool,
    #[cfg(any(test, target_os = "macos"))]
    last_recovery: Option<Instant>,
}

#[cfg(any(test, target_os = "macos"))]
impl State {
    fn recover(&mut self, now: Instant) -> bool {
        self.attempt += 1;
        self.painted = false;
        if self
            .last_recovery
            .is_some_and(|last| now.duration_since(last) < Duration::from_secs(60))
        {
            return false;
        }
        self.last_recovery = Some(now);
        true
    }
}

impl Startup {
    pub fn new() -> Self {
        Self {
            start: Instant::now(),
            state: Mutex::default(),
        }
    }
    fn mark(&self, stage: &str) {
        let ms = self.start.elapsed().as_millis();
        eprintln!("harness.startup stage={stage} elapsed_ms={ms}");
        #[cfg(target_os = "macos")]
        {
            extern "C" {
                fn harness_metric(stage: *const std::ffi::c_char, ms: u64);
            }
            // Only fixed labels reach the system log.
            if let Ok(label) = std::ffi::CString::new(stage) {
                unsafe {
                    harness_metric(label.as_ptr(), ms as u64);
                }
            }
        }
    }
}

#[cfg(target_os = "macos")]
pub fn launch(startup: &Startup, width: f64, height: f64) {
    extern "C" {
        fn harness_launch(width: f64, height: f64);
        fn harness_hint(at: u64, open: u64, blocked: u64, closed: u64);
    }
    // SAFETY: setup runs on the AppKit thread. Pass only scalar values.
    unsafe { harness_launch(width, height) };
    startup.mark("skeleton");
    if let Some(hint) = crate::snapshot::startup_snapshot() {
        unsafe {
            harness_hint(
                hint.at,
                hint.open as u64,
                hint.blocked as u64,
                hint.closed as u64,
            )
        };
        startup.mark("cached_counts");
    }
}

pub fn show(window: &WebviewWindow) -> tauri::Result<()> {
    let startup = window.state::<Startup>();
    #[cfg(target_os = "macos")]
    super::startup_cover(window, true);
    #[cfg(target_os = "macos")]
    extern "C" {
        fn harness_transfer(window: *mut std::ffi::c_void);
        fn harness_end_launch();
    }
    #[cfg(target_os = "macos")]
    if let Ok(ptr) = window.ns_window() {
        // SAFETY: transfer only uses this window on the setup thread.
        unsafe { harness_transfer(ptr) };
    }
    window.show()?;
    #[cfg(target_os = "macos")]
    unsafe {
        harness_end_launch()
    };
    startup.mark("window_shown");
    #[cfg(target_os = "macos")]
    watch(window);
    Ok(())
}

// A missing handshake gets one retry. A slow board cannot trip this timer.
// Never reload an interactive session because of slow JS or a background tab.
#[cfg(target_os = "macos")]
fn watch(window: &WebviewWindow) {
    let attempt = window.state::<Startup>().state.lock().unwrap().attempt;
    let window = window.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(35));
        let app = window.app_handle().clone();
        let _ = app.run_on_main_thread(move || {
            let startup = window.state::<Startup>();
            let state = startup.state.lock().unwrap();
            if state.attempt != attempt || state.painted {
                return;
            }
            drop(state);
            if window.is_visible().unwrap_or(false) && !window.is_minimized().unwrap_or(true) {
                recover(&window, "handshake_timeout");
            }
        });
    });
}

#[cfg(target_os = "macos")]
pub fn recover(window: &WebviewWindow, reason: &str) {
    let startup = window.state::<Startup>();
    startup.mark(reason);
    super::startup_cover(window, true);
    let retry = startup.state.lock().unwrap().recover(Instant::now());
    if retry && window.reload().is_ok() {
        startup.mark("reloading");
        watch(window);
        return;
    }
    startup.mark("manual_reload_required");
}

#[tauri::command]
pub fn startup_metric(window: WebviewWindow, stage: String) {
    if matches!(
        stage.as_str(),
        "snapshot" | "interactive" | "module_error" | "slow" | "frame" | "timer"
    ) {
        window.state::<Startup>().mark(&stage);
    }
}

#[tauri::command]
pub fn startup_painted(window: WebviewWindow) {
    let startup = window.state::<Startup>();
    startup.state.lock().unwrap().painted = true;
    #[cfg(target_os = "macos")]
    super::startup_cover(&window, false);
    startup.mark("handoff");
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_crash_loop_stops_but_later_crashes_can_recover() {
        let mut s = State {
            painted: true,
            ..State::default()
        };
        let now = Instant::now();
        assert!(s.recover(now));
        assert!(!s.painted);
        assert!(!s.recover(now + Duration::from_secs(35)));
        assert_eq!(s.attempt, 2);
        assert!(s.recover(now + Duration::from_secs(61)));
    }
}

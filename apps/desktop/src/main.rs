//! The acceptance desk: a window and a menu bar item over the harness CLI. It is not a service. It
//! reads, delegates selected work and passes on decisions once the human has allowed them in
//! their own terminal. A paired phone gets the same, through this app. Close it and harness works as before.
#![cfg_attr(windows, windows_subsystem = "windows")]

mod harness;
#[cfg(target_os = "macos")]
mod install_update;
mod merge;
mod orca;
mod phone;
#[cfg(target_os = "macos")]
mod update;

use std::sync::{mpsc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::{json, Value};
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::TrayIconBuilder;
use tauri::{AppHandle, Emitter, Manager, State, Wry};

use harness::{Kind, Problem};
use phone::Phones;

/// One reading of the board, as the window gets it.
#[derive(Clone, PartialEq, Serialize)]
struct Reading {
    board: Option<Value>,
    problem: Option<Problem>,
}

/// One at a time: what the menu bar and the window show is always the newest reading.
#[derive(Default)]
struct Desk(Mutex<Shown>);

#[derive(Default)]
struct Shown {
    recent: Option<(Instant, Reading)>,
    waiting: Option<Vec<(String, String)>>,
    /// The last board that could be read.
    board: Value,
}

impl Desk {
    fn lock(&self) -> MutexGuard<'_, Shown> {
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

fn binary() -> Result<std::path::PathBuf, Problem> {
    harness::find().ok_or(Problem {
        kind: Kind::Missing,
        text: String::new(),
    })
}

fn read(app: &AppHandle) -> Reading {
    let desk = app.state::<Desk>();
    let mut shown = desk.lock();
    // Startup, focus and the webview can all request the same slow read. Join it,
    // including a failed read, instead of running a queue of identical CLI calls.
    if let Some((at, reading)) = &shown.recent {
        if at.elapsed() < Duration::from_secs(1) {
            return reading.clone();
        }
    }
    let reading = match binary().and_then(|binary| harness::board(&binary)) {
        Ok(board) => {
            let waiting = harness::waiting(&board);
            if shown.waiting.as_ref() != Some(&waiting) {
                show_waiting(app, &waiting);
                shown.waiting = Some(waiting);
            }
            shown.board = board.clone();
            if let Some(home) = board["engineer"]["home"].as_str() {
                app.state::<Phones>().belong_to(home.as_ref());
            }
            Reading {
                board: Some(board),
                problem: None,
            }
        }
        // The menu bar keeps its last count: a board that cannot be read is not an empty one.
        Err(problem) => Reading {
            board: None,
            problem: Some(problem),
        },
    };
    shown.recent = Some((Instant::now(), reading.clone()));
    reading
}

#[tauri::command(async)]
fn board(app: AppHandle) -> Reading {
    read(&app)
}

#[tauri::command(async)]
fn impact(days: u32, usage: bool) -> Result<Value, Problem> {
    harness::impact(&binary()?, days, usage)
}

#[tauri::command(async)]
fn govern(app: AppHandle, input: Value) -> Result<Value, Problem> {
    let result = harness::govern(&binary()?, &input)?;
    if input["action"] != "overview" {
        app.state::<Desk>().lock().recent = None;
    }
    Ok(result)
}

/// Desktop only. Recheck the selected block against the last good board and on disk.
#[tauri::command(async)]
fn continue_task(app: AppHandle, id: String, revision: String) -> Result<Value, Problem> {
    {
        let desk = app.state::<Desk>();
        let shown = desk.lock();
        if shown
            .recent
            .as_ref()
            .is_some_and(|(_, r)| r.problem.is_some())
            || !shown.board["open"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|row| {
                    row["id"] == id
                        && row["next_action"] == "check"
                        && row["block_revision"] == revision
                })
        {
            return Err(harness::failed(
                "Task changed. Refresh and select it again.",
            ));
        }
    }
    let result = harness::continue_task(&binary()?, &id, &revision);
    app.state::<Desk>().lock().recent = None;
    result
}

/// One acceptance step at a time, so two windows' worth of clicks never run the same checks twice.
static ACCEPTING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Desktop only. The folder is the board's, never one the window names.
#[tauri::command(async)]
fn accept(app: AppHandle, step: harness::Step) -> Result<Value, Problem> {
    use std::sync::atomic::Ordering;
    let root = {
        let desk = app.state::<Desk>();
        let shown = desk.lock();
        if shown
            .recent
            .as_ref()
            .is_some_and(|(_, r)| r.problem.is_some())
        {
            return Err(harness::failed("Refresh the board first."));
        }
        shown.board["open"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|row| row["id"] == step.id)
            .and_then(|row| row["root"].as_str())
            .map(str::to_string)
            .ok_or_else(|| harness::failed("Task changed. Refresh and select it again."))?
    };
    if ACCEPTING.swap(true, Ordering::SeqCst) {
        return Err(harness::failed("Another acceptance step is still running."));
    }
    let result = binary().and_then(|binary| harness::accept(&binary, &root, &step));
    ACCEPTING.store(false, Ordering::SeqCst);
    app.state::<Desk>().lock().recent = None;
    result
}

#[tauri::command(async)]
fn check_merge(app: AppHandle, id: String, revision: String, number: u32) -> Option<Value> {
    let board = app.state::<Desk>().lock().board.clone();
    let row = board["open"]
        .as_array()?
        .iter()
        .find(|r| r["id"] == id && r["block_revision"] == revision && !revision.is_empty())?;
    let block = if row["blocked"].is_null() {
        &row["previous_block"]
    } else {
        &row["blocked"]
    };
    let mentioned = [&row["title"], &block["need"], &block["reason"]]
        .into_iter()
        .filter_map(Value::as_str)
        .any(|s| {
            s.split(|c: char| !c.is_ascii_digit())
                .any(|n| n.parse::<u32>().ok() == Some(number))
        });
    if !mentioned || number == 0 {
        return None;
    }
    merge::lookup(&board, row, number)
}

#[tauri::command(async)]
fn setup_approvals(app: AppHandle) -> Result<(), Problem> {
    team(app, serde_json::json!({"action":"enable"})).map(|_| ())
}

#[tauri::command(async)]
fn evidence(id: String, root: String) -> Result<Value, Problem> {
    harness::evidence(&binary()?, &root, &id)
}

#[tauri::command(async)]
fn handoff(id: String) -> Result<Value, Problem> {
    harness::handoff(&binary()?, &id)
}

/// A button of the window. What it may do is harness's to say: the red line's target, the request as it
/// was shown, the channel the human registered.
#[tauri::command(async)]
fn decide(
    app: AppHandle,
    id: String,
    digest: String,
    approve: bool,
    target: String,
) -> Result<(), Problem> {
    harness::decide(&binary()?, harness::DESKTOP, &id, &digest, approve, &target)?;
    app.state::<Desk>().lock().recent = None;
    Ok(())
}

#[tauri::command(async)]
fn team(app: AppHandle, input: Value) -> Result<Value, Problem> {
    let result = harness::team(&binary()?, &input)?;
    if !matches!(
        input["action"].as_str(),
        Some("compact" | "snapshot" | "claim_list" | "wake_status" | "preview")
    ) {
        app.state::<Desk>().lock().recent = None;
    }
    Ok(result)
}

#[tauri::command]
fn phones(phones: State<Phones>) -> Value {
    phones.show()
}

#[tauri::command(async)]
fn phone_pair(phones: State<Phones>) -> Result<Value, Problem> {
    phones.pair()?;
    Ok(phones.show())
}

#[tauri::command]
fn phone_stop(phones: State<Phones>) -> Value {
    phones.stop_pairing();
    phones.show()
}

#[tauri::command(async)]
fn phone_remove(phones: State<Phones>, id: String) -> Result<Value, Problem> {
    phones.remove(&id)?;
    Ok(phones.show())
}

/// The questions a paired phone may ask. Acceptance writes and settings are desktop-only.
const PHONE_ASKS: [&str; 4] = ["board", "handoff", "evidence", "decide"];

fn phone_may_ask(ask: &str) -> bool {
    PHONE_ASKS.contains(&ask)
}

/// All a paired phone can ask: what the window can, with an answer under the phone's own name.
fn for_phone(app: &AppHandle, ask: &str, with: &Value) -> Result<Value, Problem> {
    if !phone_may_ask(ask) {
        return Err(harness::failed(format!("not a question: {ask}")));
    }
    let text = |name: &str| with[name].as_str().unwrap_or_default();
    match ask {
        "board" => Ok(json!(read(app))),
        "handoff" => harness::phone_handoff(&binary()?, text("id")),
        "evidence" => {
            // The CLI runs in this folder, and runs what is configured there: only a task's own.
            let board = app.state::<Desk>().lock().board.clone();
            match harness::is_task_root(&board, text("root")) {
                true => harness::evidence(&binary()?, text("root"), text("id")),
                false => Err(harness::failed("not the folder of a task")),
            }
        }
        "decide" => harness::decide(
            &binary()?,
            harness::PHONE,
            text("id"),
            text("digest"),
            with["approve"] == true,
            text("target"),
        )
        .map(|()| Value::Null),
        _ => Err(harness::failed(format!("not a question: {ask}"))),
    }
}

/// The menu: what waits for the human, by name, then the window and the way out.
fn menu(app: &AppHandle, waiting: &[(String, String)]) -> tauri::Result<Menu<Wry>> {
    let menu = Menu::new(app)?;
    for (index, (task, title)) in waiting.iter().take(8).enumerate() {
        let title: String = title.chars().take(60).collect();
        menu.append(&MenuItem::with_id(
            app,
            format!("task {index} {task}"),
            title,
            true,
            None::<&str>,
        )?)?;
    }
    if !waiting.is_empty() {
        menu.append(&PredefinedMenuItem::separator(app)?)?;
    }
    menu.append(&MenuItem::with_id(
        app,
        "open",
        "Open Harness",
        true,
        None::<&str>,
    )?)?;
    menu.append(&MenuItem::with_id(
        app,
        "reload-window",
        "Reload window",
        true,
        None::<&str>,
    )?)?;
    #[cfg(target_os = "macos")]
    {
        let updates = app.state::<update::Updates>();
        menu.append(&updates.item)?;
        menu.append(&updates.automatic)?;
    }
    menu.append(&MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?)?;
    Ok(menu)
}

/// Only the number of things that wait; with none, no number.
fn show_waiting(app: &AppHandle, waiting: &[(String, String)]) {
    let Some(tray) = app.tray_by_id("desk") else {
        return;
    };
    let _ = tray.set_title((!waiting.is_empty()).then(|| waiting.len().to_string()));
    if let Ok(menu) = menu(app, waiting) {
        let _ = tray.set_menu(Some(menu));
    }
}

fn open(app: &AppHandle, task: Option<&str>) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
        if let Some(task) = task {
            let _ = window.emit("task", task);
        }
    }
}

/// Network work never holds the desk lock. Wait after each run so slow checks cannot overlap.
fn sync_github(changed: mpsc::Sender<()>) {
    loop {
        if harness::find().as_deref().is_some_and(harness::sync_github) && changed.send(()).is_err()
        {
            return;
        }
        std::thread::sleep(Duration::from_secs(300));
    }
}

/// Read again and again, for the menu bar while the window is closed. A slow board is asked for less
/// often, but a timeout must not leave the window waiting twenty minutes for a retry.
fn watch(app: AppHandle, changes: mpsc::Receiver<()>) {
    let mut last = None;
    loop {
        let started = Instant::now();
        let reading = read(&app);
        let mut same = reading.clone();
        // Every reading carries its own time: that alone is not news.
        if let Some(board) = same.board.as_mut() {
            board["at"] = Value::Null;
        }
        if last.as_ref() != Some(&same) {
            let _ = app.emit("board", &reading);
            last = Some(same);
        }
        let delay = (started.elapsed() * 4).clamp(Duration::from_secs(15), Duration::from_secs(60));
        match changes.recv_timeout(delay) {
            Ok(()) => app.state::<Desk>().lock().recent = None,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => std::thread::sleep(delay),
        }
    }
}

// A deep link may select an existing item. It cannot select a chat or send text.
#[derive(Default)]
struct TaskLink(Mutex<Option<String>>);

#[tauri::command]
fn take_task_link(app: AppHandle) -> Option<String> {
    app.state::<TaskLink>().0.lock().ok()?.take()
}

fn on_board(app: &AppHandle, id: &str, open_only: bool) -> Result<String, String> {
    let desk = app.state::<Desk>();
    let shown = desk.lock();
    if shown
        .recent
        .as_ref()
        .is_none_or(|(_, r)| r.problem.is_some())
    {
        return Err("stale".into());
    }
    ["open", "closed"]
        .into_iter()
        .filter(|k| !open_only || *k == "open")
        .flat_map(|k| shown.board[k].as_array().into_iter().flatten())
        .find(|t| t["id"] == id)
        .and_then(|t| t["root"].as_str())
        .map(str::to_owned)
        .ok_or_else(|| "stale".into())
}

#[tauri::command(async)]
fn orca_chats(app: AppHandle, id: String) -> Result<Value, String> {
    orca::list(&on_board(&app, &id, false)?)
}

#[tauri::command(async)]
fn orca_read(app: AppHandle, id: String, session: String, tree: String) -> Result<Value, String> {
    on_board(&app, &id, false)?;
    orca::read(&session, &tree)
}

#[tauri::command(async)]
fn orca_send(
    app: AppHandle,
    id: String,
    session: String,
    tree: String,
    text: String,
    direct: Option<bool>,
) -> Result<(), String> {
    let direct = direct.unwrap_or(false);
    let root = on_board(&app, &id, direct)?;
    orca::send(&session, &tree, &text, direct.then_some(root.as_str()))
}

// Resolve the project only against the last board. No client-supplied path can
// select a different organization, and global controls always run outside a repo.
#[tauri::command(async)]
fn surface(app: AppHandle, action: String, result: String, root: String) {
    if !root.is_empty() && !harness::is_task_root(&app.state::<Desk>().lock().board, &root) {
        return;
    }
    if let Ok(file) = binary() {
        harness::surface(&file, &root, &action, &result);
    }
}

#[cfg(target_os = "macos")]
fn startup_cover(window: &tauri::WebviewWindow, visible: bool) {
    extern "C" {
        fn harness_startup(window: *mut std::ffi::c_void, visible: bool);
    }
    if let Ok(ptr) = window.ns_window() {
        // SAFETY: setup and the synchronous IPC handler run on the AppKit
        // main thread. The live window owns its NSWindow for this call.
        unsafe { harness_startup(ptr, visible) }
    }
}

#[tauri::command]
fn startup_painted(_window: tauri::WebviewWindow) {
    #[cfg(target_os = "macos")]
    startup_cover(&_window, false);
}

fn main() {
    #[cfg(target_os = "macos")]
    install_update::wait_for_previous();
    tauri::Builder::default()
        .manage(Desk::default())
        .manage(TaskLink::default())
        .invoke_handler(tauri::generate_handler![
            startup_painted,
            board,
            surface,
            impact,
            govern,
            orca_chats,
            orca_read,
            orca_send,
            take_task_link,
            continue_task,
            accept,
            check_merge,
            setup_approvals,
            evidence,
            handoff,
            decide,
            phones,
            team,
            phone_pair,
            phone_stop,
            phone_remove
        ])
        .setup(|app| {
            if let Some(window) = app.get_webview_window("main") {
                #[cfg(target_os = "macos")]
                startup_cover(&window, true);
                window.show()?;
            }
            let handle = app.handle().clone();
            let (asked, told) = (handle.clone(), handle.clone());
            app.manage(Phones::new(
                move |ask, with| for_phone(&asked, ask, with),
                move || {
                    let _ = told.emit("phones", told.state::<Phones>().show());
                },
            ));
            #[cfg(target_os = "macos")]
            app.manage(update::Updates::new(&handle)?);
            TrayIconBuilder::with_id("desk")
                .icon_templated(tauri::include_image!("icons/tray.png"))
                .menu(&menu(&handle, &[])?)
                .on_menu_event(|app, event| match event.id().as_ref() {
                    "open" => open(app, None),
                    "reload-window" => {
                        if let Some(window) = app.get_webview_window("main") {
                            let _ = window.reload();
                            open(app, None);
                        }
                    }
                    #[cfg(target_os = "macos")]
                    "desktop-update" => app.state::<update::Updates>().request(app, true),
                    #[cfg(target_os = "macos")]
                    "desktop-auto" => app.state::<update::Updates>().toggle(app),
                    "quit" => app.exit(0),
                    // `task <index> <id>`: two requests of one task are two entries.
                    other => open(app, other.splitn(3, ' ').nth(2)),
                })
                .build(app)?;
            #[cfg(target_os = "macos")]
            update::Updates::start(handle.clone());
            let (changed, changes) = mpsc::channel();
            std::thread::spawn(move || watch(handle, changes));
            std::thread::spawn(move || sync_github(changed));
            Ok(())
        })
        .on_window_event(|window, event| match event {
            // On macOS the menu bar item brings the window back. Elsewhere there may be no tray to do that.
            #[cfg(target_os = "macos")]
            tauri::WindowEvent::CloseRequested { api, .. } => {
                api.prevent_close();
                let _ = window.hide();
            }
            tauri::WindowEvent::Focused(true) => {
                let app = window.app_handle().clone();
                std::thread::spawn(move || {
                    let reading = read(&app);
                    let _ = app.emit("board", reading);
                });
            }
            _ => {}
        })
        .build(tauri::generate_context!())
        .expect("the window could not be opened")
        .run(|_app, _event| {
            #[cfg(target_os = "macos")]
            if let tauri::RunEvent::Exit = _event {
                _app.state::<update::Updates>().exit();
            }
            #[cfg(target_os = "macos")]
            if let tauri::RunEvent::Opened { ref urls } = _event {
                for url in urls {
                    if url.scheme() != "harness-desk" || url.host_str() != Some("task") {
                        continue;
                    }
                    let id = url.path().trim_start_matches('/');
                    if id.starts_with("T-")
                        && id.len() <= 256
                        && id
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
                    {
                        if let Ok(mut pending) = _app.state::<TaskLink>().0.lock() {
                            *pending = Some(id.to_owned());
                        }
                        open(_app, None);
                        let _ = _app.emit("open-task-link", ());
                        break;
                    }
                }
            }
            #[cfg(target_os = "macos")]
            if let tauri::RunEvent::Reopen { .. } = _event {
                open(_app, None);
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Acceptance writes are desktop-only: neither the phone endpoint nor the ordinary board
    /// exposes them, so the phone's allow-list cannot name `accept` or `setup_approvals`.
    #[test]
    fn a_phone_may_not_ask_for_acceptance_writes() {
        for allowed in ["board", "handoff", "evidence", "decide"] {
            assert!(phone_may_ask(allowed), "{allowed}");
        }
        for denied in [
            "accept",
            "setup_approvals",
            "continue_task",
            "govern",
            "team",
            "impact",
        ] {
            assert!(!phone_may_ask(denied), "{denied}");
        }
    }
}

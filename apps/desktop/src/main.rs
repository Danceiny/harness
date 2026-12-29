//! The acceptance desk: a window and a menu bar item over the harness CLI. It is not a service. It
//! reads, delegates selected work and passes on decisions once the human has allowed them in
//! their own terminal. A paired phone gets the same, through this app. Close it and harness works as before.
#![cfg_attr(windows, windows_subsystem = "windows")]

mod harness;
mod merge;
mod orca;
mod panel;
mod phone;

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
    let reading = read_board(&app.state::<Desk>(), |waiting| show_waiting(app, waiting));
    if let Some(home) = reading.home() {
        app.state::<Phones>().belong_to(home);
    }
    reading
}

impl Reading {
    fn home(&self) -> Option<&std::path::Path> {
        self.board.as_ref()?["engineer"]["home"]
            .as_str()
            .map(AsRef::as_ref)
    }
}

fn read_board(desk: &Desk, changed: impl FnOnce(&[(String, String)])) -> Reading {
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
                changed(&waiting);
                shown.waiting = Some(waiting);
            }
            shown.board = board.clone();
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

#[must_use]
struct Exclusive {
    _file: std::fs::File,
}

#[cfg(unix)]
impl Drop for Exclusive {
    fn drop(&mut self) {
        use std::os::fd::AsRawFd;
        // A process being spawned by another thread can inherit the open
        // description until exec. Closing only our descriptor would leave
        // the next action blocked until that process releases its copy.
        // SAFETY: this guard owns the live descriptor until drop returns.
        unsafe { libc::flock(self._file.as_raw_fd(), libc::LOCK_UN) };
    }
}

// The Mac app and each Orca panel are separate processes. Never queue a second
// acceptance or delegation behind the first: an earlier selection may now be stale.
fn exclusive(home: &std::path::Path, file: &str) -> Result<Exclusive, Problem> {
    if !home.is_absolute() {
        return Err(harness::failed("Invalid engineer directory"));
    }
    let mut open = std::fs::OpenOptions::new();
    open.create(true).truncate(false).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        open.mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        open.share_mode(0);
    }
    let lock = open
        .open(home.join(file))
        .map_err(|e| harness::failed(e.to_string()))?;
    #[cfg(unix)]
    {
        use std::os::fd::AsRawFd;
        // SAFETY: the descriptor stays open in the returned handle for the entire operation.
        if unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
            return Err(harness::failed(
                "Another window is already updating this account.",
            ));
        }
    }
    Ok(Exclusive { _file: lock })
}

impl Shown {
    fn hold_action(&self) -> Result<Exclusive, Problem> {
        let home = self.board["engineer"]["home"]
            .as_str()
            .ok_or_else(|| harness::failed("Refresh the board first."))?;
        exclusive(home.as_ref(), "desktop-action.lock")
    }
}

/// Desktop only. Recheck the selected block against the last good board and on disk.
#[tauri::command(async)]
fn continue_task(app: AppHandle, id: String, revision: String) -> Result<Value, Problem> {
    continue_shown(&app.state::<Desk>(), &id, &revision)
}

fn continue_shown(desk: &Desk, id: &str, revision: &str) -> Result<Value, Problem> {
    let _action = {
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
        shown.hold_action()?
    };
    let result = harness::continue_task(&binary()?, id, revision);
    desk.lock().recent = None;
    result
}

/// Desktop only. The folder is the board's, never one the window names.
#[tauri::command(async)]
fn accept(app: AppHandle, step: harness::Step) -> Result<Value, Problem> {
    accept_shown(&app.state::<Desk>(), step)
}

fn accept_shown(desk: &Desk, step: harness::Step) -> Result<Value, Problem> {
    let (root, _action) = {
        let shown = desk.lock();
        if shown
            .recent
            .as_ref()
            .is_some_and(|(_, r)| r.problem.is_some())
        {
            return Err(harness::failed("Refresh the board first."));
        }
        let root = shown.board["open"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|row| row["id"] == step.id)
            .and_then(|row| row["root"].as_str())
            .map(str::to_string)
            .ok_or_else(|| harness::failed("Task changed. Refresh and select it again."))?;
        (root, shown.hold_action()?)
    };
    let result = binary().and_then(|binary| harness::accept(&binary, &root, &step));
    desk.lock().recent = None;
    result
}

#[tauri::command(async)]
fn check_merge(app: AppHandle, id: String, revision: String, number: u32) -> Option<Value> {
    lookup_shown(&app.state::<Desk>(), &id, &revision, number)
}

fn lookup_shown(desk: &Desk, id: &str, revision: &str, number: u32) -> Option<Value> {
    let board = desk.lock().board.clone();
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
fn evidence(app: AppHandle, id: String, root: String) -> Result<Value, Problem> {
    evidence_shown(&app.state::<Desk>(), &id, &root)
}

fn evidence_shown(desk: &Desk, id: &str, root: &str) -> Result<Value, Problem> {
    {
        let shown = desk.lock();
        if shown
            .recent
            .as_ref()
            .is_none_or(|(_, r)| r.problem.is_some())
            || !std::path::Path::new(root).is_absolute()
            || !harness::is_task_root(&shown.board, root)
        {
            return Err(harness::failed("not the folder of a task"));
        }
    }
    harness::evidence(&binary()?, root, id)
}

#[tauri::command(async)]
fn handoff(app: AppHandle, id: String) -> Result<Value, Problem> {
    handoff_shown(&app.state::<Desk>(), &id)
}

fn handoff_shown(desk: &Desk, id: &str) -> Result<Value, Problem> {
    on_board(desk, id, false).map_err(harness::failed)?;
    harness::handoff(&binary()?, id)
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
    decide_shown(
        &app.state::<Desk>(),
        harness::DESKTOP,
        &id,
        &digest,
        approve,
        &target,
    )
}

fn decide_shown(
    desk: &Desk,
    channel: &str,
    id: &str,
    digest: &str,
    approve: bool,
    target: &str,
) -> Result<(), Problem> {
    {
        let shown = desk.lock();
        if digest.is_empty()
            || shown
                .recent
                .as_ref()
                .is_none_or(|(_, r)| r.problem.is_some())
            || !shown.board["requests"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|request| request["id"] == id && request["digest"] == digest)
        {
            return Err(harness::failed(
                "Request changed. Refresh and select it again.",
            ));
        }
    }
    harness::decide(&binary()?, channel, id, digest, approve, target)?;
    desk.lock().recent = None;
    Ok(())
}

#[tauri::command(async)]
fn team(app: AppHandle, input: Value) -> Result<Value, Problem> {
    team_action(&app.state::<Desk>(), &input)
}

fn team_read(input: &Value) -> bool {
    matches!(
        input["action"].as_str(),
        Some("compact" | "snapshot" | "claim_list" | "claim_verify" | "wake_status" | "preview")
    )
}

fn team_action(desk: &Desk, input: &Value) -> Result<Value, Problem> {
    if matches!(
        input["action"].as_str(),
        Some("checkpoint" | "compact" | "claim_publish" | "offer" | "pause_wake")
    ) {
        let id = input["task"].as_str().unwrap_or_default();
        on_board(desk, id, true).map_err(harness::failed)?;
    }
    let result = harness::team(&binary()?, input)?;
    if input["action"] == "enable" {
        // The first confirmed action follows registration without an intervening board read.
        // Its selection is still valid, but the next refresh must pick up the new channel.
        if let Some((at, _)) = &mut desk.lock().recent {
            *at -= Duration::from_secs(1);
        }
    } else if !team_read(input) {
        desk.lock().recent = None;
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

/// All a paired phone can ask: what the window can, with an answer under the phone's own name.
fn for_phone(app: &AppHandle, ask: &str, with: &Value) -> Result<Value, Problem> {
    phone_answer(&app.state::<Desk>(), || read(app), ask, with)
}

fn phone_answer(
    desk: &Desk,
    read: impl FnOnce() -> Reading,
    ask: &str,
    with: &Value,
) -> Result<Value, Problem> {
    let text = |name: &str| with[name].as_str().unwrap_or_default();
    match ask {
        "board" => Ok(json!(read())),
        "handoff" => handoff_shown(desk, text("id")),
        "evidence" => evidence_shown(desk, text("id"), text("root")),
        "decide" => decide_shown(
            desk,
            harness::PHONE,
            text("id"),
            text("digest"),
            with["approve"] == true,
            text("target"),
        )
        .map(|()| Value::Null),
        other => Err(harness::failed(format!("not a question: {other}"))),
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

fn on_board(desk: &Desk, id: &str, open_only: bool) -> Result<String, String> {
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
    orca::list(&on_board(&app.state::<Desk>(), &id, false)?)
}

#[tauri::command(async)]
fn orca_read(app: AppHandle, id: String, session: String, tree: String) -> Result<Value, String> {
    on_board(&app.state::<Desk>(), &id, false)?;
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
    send_shown(&app.state::<Desk>(), &id, &session, &tree, &text, direct)
}

fn send_shown(
    desk: &Desk,
    id: &str,
    session: &str,
    tree: &str,
    text: &str,
    direct: Option<bool>,
) -> Result<(), String> {
    let direct = direct.unwrap_or(false);
    let root = on_board(desk, id, direct)?;
    orca::send(session, tree, text, direct.then_some(root.as_str()))
}

fn main() {
    if std::env::args_os()
        .nth(1)
        .is_some_and(|arg| arg == "--orca-panel")
    {
        let _ = panel::serve();
        return;
    }

    tauri::Builder::default()
        .manage(Desk::default())
        .manage(TaskLink::default())
        .invoke_handler(tauri::generate_handler![
            board,
            impact,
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
            let handle = app.handle().clone();
            let (asked, told) = (handle.clone(), handle.clone());
            app.manage(Phones::new(
                move |ask, with| for_phone(&asked, ask, with),
                move || {
                    let _ = told.emit("phones", told.state::<Phones>().show());
                },
            ));
            TrayIconBuilder::with_id("desk")
                .icon_templated(tauri::include_image!("icons/tray.png"))
                .menu(&menu(&handle, &[])?)
                .on_menu_event(|app, event| match event.id().as_ref() {
                    "open" => open(app, None),
                    "quit" => app.exit(0),
                    // `task <index> <id>`: two requests of one task are two entries.
                    other => open(app, other.splitn(3, ' ').nth(2)),
                })
                .build(app)?;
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

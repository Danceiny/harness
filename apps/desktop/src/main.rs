//! The acceptance desk: a window and a menu bar item over the harness CLI. It is not a service. It
//! reads, and it passes on one thing: the human's yes or no to a request, once they have allowed that in
//! their own terminal. Close it and harness works as before.
#![cfg_attr(windows, windows_subsystem = "windows")]

mod harness;

use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::Value;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::TrayIconBuilder;
use tauri::{AppHandle, Emitter, Manager, Wry};

use harness::{Kind, Problem};

/// One reading of the board, as the window gets it.
#[derive(Clone, PartialEq, Serialize)]
struct Reading {
    board: Option<Value>,
    problem: Option<Problem>,
}

/// One at a time: what the menu bar and the window show is always the newest reading.
struct Desk(Mutex<Option<Vec<(String, String)>>>);

fn binary() -> Result<std::path::PathBuf, Problem> {
    harness::find().ok_or(Problem {
        kind: Kind::Missing,
        text: String::new(),
    })
}

fn read(app: &AppHandle) -> Reading {
    let desk = app.state::<Desk>();
    let mut shown = desk
        .0
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    match binary().and_then(|binary| harness::board(&binary)) {
        Ok(board) => {
            let waiting = harness::waiting(&board);
            if shown.as_ref() != Some(&waiting) {
                show_waiting(app, &waiting);
                *shown = Some(waiting);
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
    }
}

#[tauri::command(async)]
fn board(app: AppHandle) -> Reading {
    read(&app)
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
fn decide(id: String, digest: String, approve: bool, target: String) -> Result<(), Problem> {
    harness::decide(&binary()?, &id, &digest, approve, &target)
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

/// Read again and again, for the menu bar while the window is closed. A slow board is asked for less
/// often, so that reading never takes more than a twentieth of the time.
fn watch(app: AppHandle) {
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
        std::thread::sleep(Duration::from_secs(15).max(started.elapsed() * 20));
    }
}

fn main() {
    tauri::Builder::default()
        .manage(Desk(Mutex::new(None)))
        .invoke_handler(tauri::generate_handler![board, evidence, handoff, decide])
        .setup(|app| {
            let handle = app.handle().clone();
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
            std::thread::spawn(move || watch(handle));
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
        .run(tauri::generate_context!())
        .expect("the window could not be opened");
}

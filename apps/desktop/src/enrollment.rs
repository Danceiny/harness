//! Open only the CLI's ordinary human flow. The webview cannot supply a
//! command, credentials, organization, receiver or response.
use super::{harness, Problem};
use serde_json::Value;
use std::path::Path;
use std::process::Command;

pub fn checkout<'a>(board: &'a Value, id: &str, shown: &str) -> Result<&'a str, Problem> {
    board["open"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|row| !id.is_empty() && row["id"] == id)
        .and_then(|row| row["root"].as_str())
        .filter(|root| *root == shown && safe(Path::new(root)))
        .ok_or_else(|| harness::failed("Project changed. Refresh the board first."))
}

fn safe(path: &Path) -> bool {
    path.is_absolute()
        && path
            .to_str()
            .is_some_and(|s| !s.chars().any(char::is_control))
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Scope {
    Organization,
    Community,
    Project,
}

impl Scope {
    fn args(self) -> &'static [&'static str] {
        match self {
            Self::Organization => &["telemetry", "enable", "--all"],
            Self::Community => &["telemetry", "project", "--to", "community"],
            Self::Project => &["telemetry", "project"],
        }
    }
}

pub fn open(binary: &Path, root: &str, scope: Scope) -> Result<(), Problem> {
    let args = scope.args();
    if !safe(binary) || !safe(Path::new(root)) || !Path::new(root).is_dir() {
        return Err(harness::failed(
            "Check your project folder and CLI installation.",
        ));
    }
    let failed =
        || harness::failed("Could not open a terminal. Check your terminal permissions and retry.");
    #[cfg(target_os = "macos")]
    {
        // Pass paths as argv. Quote both inside Terminal and never send
        // keystrokes to an existing tab (which may be running another job).
        let result = Command::new("/usr/bin/osascript").args(["-e", r#"on run argv
set cmd to "cd " & quoted form of (item 1 of argv) & " && " & quoted form of (item 2 of argv) & " " & (item 3 of argv)
tell application "Terminal"
    do script cmd
    activate
end tell
end run"#, "--", root]).arg(binary).arg(args.join(" ")).output().map_err(|_|failed())?;
        if !result.status.success() {
            return Err(failed());
        }
    }
    #[cfg(target_os = "windows")]
    let child = Command::new("wt.exe")
        .args(["new-tab", "-d", root])
        .arg(binary)
        .args(args)
        .spawn();
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let child = Command::new("x-terminal-emulator")
        .current_dir(root)
        .arg("-e")
        .args([
            "/bin/sh",
            "-c",
            r#""$@"; printf '\nPress Enter to close'; read -r _"#,
            "harness",
        ])
        .arg(binary)
        .args(args)
        .spawn();
    #[cfg(not(target_os = "macos"))]
    {
        let mut child = child.map_err(|_| failed())?;
        std::thread::spawn(move || {
            let _ = child.wait();
        });
    }
    Ok(())
}

#[test]
fn matches_only_the_displayed_open_checkout() {
    let board = serde_json::json!({"open":[{"id":"a","root":"/project with ' quotes"}],
        "closed":[{"id":"b","root":"/closed"}]});
    if cfg!(unix) {
        assert!(checkout(&board, "a", "/project with ' quotes").is_ok());
    }
    assert!(checkout(&board, "a", "/another").is_err());
    assert!(checkout(&board, "b", "/closed").is_err());
    assert!(!safe(Path::new("relative")));
    assert!(!safe(Path::new("/a\ncmd")));
}

#[test]
fn enrollment_arguments_are_fixed() {
    assert_eq!(
        Scope::Community.args().join(" "),
        "telemetry project --to community"
    );
    assert_eq!(
        Scope::Organization.args().join(" "),
        "telemetry enable --all"
    );
    assert_eq!(Scope::Project.args().join(" "), "telemetry project");
    assert!(serde_json::from_str::<Scope>(r#""project; echo injected""#).is_err());
}

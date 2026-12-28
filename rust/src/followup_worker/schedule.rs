//! Wake a short-lived worker immediately. The optional per-user scheduler
//! recovers work missed during logout or reboot, using the original identity.
use super::Result;
use crate::{machine, util};
use serde_json::{json, Value};
use std::{
    os::unix::process::CommandExt,
    path::Path,
    process::{Command, Stdio},
};

pub(super) fn wake(dir: &Path, root: Option<&Path>) -> std::io::Result<()> {
    let mut command = Command::new(std::env::current_exe()?);
    if let Some(root) = root {
        command.current_dir(root);
    }
    let mut child = command
        .env(
            "HARNESS_FOLLOWUP_SCOPE",
            scope(dir).map_err(std::io::Error::other)?,
        )
        .args(["followup", "tick"])
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

fn path(p: &Path) -> Result<&str> {
    p.to_str()
        .filter(|s| p.is_absolute() && !s.chars().any(char::is_control))
        .ok_or_else(|| "scheduler requires absolute UTF-8 paths without control characters".into())
}

fn xml(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn unit(s: &str) -> String {
    s.replace('%', "%%")
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
}

pub(super) fn scope(dir: &Path) -> Result<String> {
    Ok(util::digest(path(dir)?, 20))
}

pub(super) fn render(root: &Path, exe: &Path, dir: &Path) -> Result<Value> {
    let scope = scope(dir)?;
    let label = format!("org.harness.followup.{scope}");
    let mut engineer = machine::current().map_err(|e| e.to_string())?;
    // A fresh installation can resolve implicit "default" before there
    // is any engineer.toml. Explicitly naming it would reject the identity.
    if engineer == machine::DEFAULT_NAME
        && !machine::engineer_home(&engineer)
            .join("engineer.toml")
            .is_file()
    {
        engineer.clear();
    }
    let home = machine::machine_home();
    let home = path(&home)?;
    let root = path(root)?;
    let exe = path(exe)?;
    let plist = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
<key>Label</key><string>{label}</string>
<key>WorkingDirectory</key><string>{}</string>
<key>ProgramArguments</key><array><string>{}</string><string>followup</string><string>tick</string></array>
<key>EnvironmentVariables</key><dict>
<key>HARNESS_HOME</key><string>{}</string>
<key>HARNESS_FOLLOWUP_SCOPE</key><string>{scope}</string>
<key>HARNESS_ENGINEER</key><string>{}</string></dict>
<key>RunAtLoad</key><true/><key>StartInterval</key><integer>60</integer>
</dict></plist>
"#,
        xml(root),
        xml(exe),
        xml(home),
        xml(&engineer)
    );
    // WorkingDirectory is a path field, not an ExecStart command line.
    let service = format!(
        r#"[Service]
Type=oneshot
WorkingDirectory={}
Environment="HARNESS_FOLLOWUP_SCOPE={scope}" "HARNESS_HOME={}" "HARNESS_ENGINEER={}"
ExecStart="{}" followup tick
TimeoutStartSec=20min
"#,
        root.replace('%', "%%"),
        unit(home),
        unit(&engineer),
        unit(exe).replace('$', "$$")
    );
    let timer = format!(
        r#"[Timer]
OnStartupSec=5s
OnUnitInactiveSec=60s
AccuracySec=1s
Unit={label}.service
[Install]
WantedBy=timers.target
"#
    );
    Ok(json!({"label":label,"plist":plist,"service":service,"timer":timer}))
}

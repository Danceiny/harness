//! The listener as a service of the operating system: `launchd` on macOS, `systemd` on Linux.
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::{dir, failed};
use crate::bail;
use crate::machine;
use crate::util::{self, Result};

/// The engineer a service runs as; empty for the implicit default.
pub fn engineer() -> Result<String> {
    let name = machine::current()?;
    if name == machine::DEFAULT_NAME
        && !machine::engineer_home(&name)
            .join("engineer.toml")
            .is_file()
    {
        return Ok(String::new());
    }
    Ok(name)
}

fn plain(path: &Path) -> Result<String> {
    match path.to_str() {
        Some(text) if path.is_absolute() && !text.chars().any(char::is_control) => {
            Ok(text.to_string())
        }
        _ => bail!("team: a service needs absolute paths"),
    }
}

fn xml(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn unit(text: &str) -> String {
    text.replace('%', "%%")
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
}

fn label(home: &Path) -> String {
    format!(
        "org.harness.team.{}",
        util::digest(&home.to_string_lossy(), 16)
    )
}

fn root() -> bool {
    // SAFETY: geteuid has no preconditions.
    unsafe { libc::geteuid() == 0 }
}

/// Where the service's file goes. The server's is a system service when root sets it up.
pub fn path(home: &Path, server: bool) -> PathBuf {
    let label = label(home);
    let user = crate::paths::user_home();
    if cfg!(target_os = "macos") {
        if server && root() {
            PathBuf::from(format!("/Library/LaunchDaemons/{label}.plist"))
        } else {
            user.join(format!("Library/LaunchAgents/{label}.plist"))
        }
    } else if server && root() {
        PathBuf::from(format!("/etc/systemd/system/{label}.service"))
    } else {
        user.join(format!(".config/systemd/user/{label}.service"))
    }
}

/// A hosted hub and the owner's node must never resolve to the same engineer.
pub fn hosted_home(member: &Path) -> PathBuf {
    member
        .join("desktop-host")
        .join(machine::ENGINEERS)
        .join(machine::DEFAULT_NAME)
}

pub fn render(home: &Path, server: bool, exe: &Path) -> Result<String> {
    let label = label(home);
    let exe = plain(exe)?;
    let hosted = server && home == hosted_home(&crate::paths::home());
    let machine_home = if hosted {
        plain(&crate::paths::home().join("desktop-host"))?
    } else {
        plain(&machine::machine_home())?
    };
    let work = plain(&dir(home))?;
    let log = plain(&dir(home).join("service.log"))?;
    let engineer = if hosted { String::new() } else { engineer()? };
    let path_env = std::env::var("PATH").unwrap_or_else(|_| "/usr/bin:/bin".into());
    if cfg!(target_os = "macos") {
        return Ok(format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
<key>Label</key><string>{label}</string>
<key>WorkingDirectory</key><string>{}</string>
<key>ProgramArguments</key><array><string>{}</string><string>peer</string><string>serve</string></array>
<key>EnvironmentVariables</key><dict>
<key>HARNESS_HOME</key><string>{}</string>
<key>HARNESS_ENGINEER</key><string>{}</string>
<key>PATH</key><string>{}</string></dict>
<key>RunAtLoad</key><true/><key>KeepAlive</key><true/>
<key>StandardOutPath</key><string>{}</string>
<key>StandardErrorPath</key><string>{}</string>
</dict></plist>
"#,
            xml(&work),
            xml(&exe),
            xml(&machine_home),
            xml(&engineer),
            xml(&path_env),
            xml(&log),
            xml(&log)
        ));
    }
    let target = if server && root() {
        "multi-user.target"
    } else {
        "default.target"
    };
    Ok(format!(
        r#"[Unit]
Description=harness team listener
After=network-online.target

[Service]
WorkingDirectory={}
Environment="HARNESS_HOME={}" "HARNESS_ENGINEER={}" "PATH={}"
ExecStart="{}" peer serve
Restart=always
RestartSec=5

[Install]
WantedBy={target}
"#,
        work.replace('%', "%%"),
        unit(&machine_home),
        unit(&engineer),
        unit(&path_env),
        unit(&exe).replace('$', "$$"),
    ))
}

fn run(argv: &[&str]) -> Result<()> {
    let (code, out, err) = util::capture(
        &util::strings(argv),
        Path::new("/"),
        Duration::from_secs(30),
        &[],
    );
    if code != 0 {
        bail!(
            "team: {}: {}",
            argv.join(" "),
            util::one_line(&format!("{err}{out}"), 200)
        );
    }
    Ok(())
}

fn domain(server: bool) -> String {
    if server && root() {
        "system".into()
    } else {
        // SAFETY: getuid has no preconditions.
        format!("gui/{}", unsafe { libc::getuid() })
    }
}

fn systemctl(server: bool, args: &[&str]) -> Result<()> {
    let mut argv = vec!["systemctl"];
    if !(server && root()) {
        argv.push("--user");
    }
    argv.extend_from_slice(args);
    run(&argv)
}

pub fn install(home: &Path, server: bool) -> Result<PathBuf> {
    let exe = std::env::current_exe().map_err(failed)?;
    let file = path(home, server);
    let text = render(home, server, &exe)?;
    if file.is_file() {
        stop(home, server);
    }
    util::atomic_write(&file, &text, 0o644)?;
    let name = format!("{}.service", label(home));
    let started = if cfg!(target_os = "macos") {
        run(&[
            "launchctl",
            "bootstrap",
            &domain(server),
            &file.to_string_lossy(),
        ])
    } else {
        systemctl(server, &["daemon-reload"])
            .and_then(|_| systemctl(server, &["enable", "--now", &name]))
    };
    if let Err(error) = started {
        stop(home, server);
        return Err(error);
    }
    Ok(file)
}

pub fn stop(home: &Path, server: bool) {
    let file = path(home, server);
    if !file.is_file() {
        return;
    }
    if cfg!(target_os = "macos") {
        let _ = run(&[
            "launchctl",
            "bootout",
            &format!("{}/{}", domain(server), label(home)),
        ]);
        let _ = std::fs::remove_file(file);
    } else {
        let _ = systemctl(
            server,
            &["disable", "--now", &format!("{}.service", label(home))],
        );
        let _ = std::fs::remove_file(file);
        let _ = systemctl(server, &["daemon-reload"]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hosted_service_uses_a_separate_machine_home_at_login() {
        let scratch = crate::testutil::Home::new("hosted-service-");
        let owner = scratch.engineer();
        let server = hosted_home(&owner);
        let exe = Path::new("/opt/harness/bin/harness");
        let registration = render(&server, true, exe).unwrap();
        let listener = render(&owner, false, exe).unwrap();
        assert_ne!(label(&server), label(&owner));
        assert!(registration
            .lines()
            .any(|line| line.contains("HARNESS_HOME")
                && line.contains(&owner.join("desktop-host").to_string_lossy().to_string())));
        assert!(!listener.contains("desktop-host"));
    }
}

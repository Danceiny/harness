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
    let member = crate::paths::home();
    let hosted = server && home == hosted_home(&member);
    let engineer = if hosted { String::new() } else { engineer()? };
    registration(home, server, exe, &engineer, hosted)
}

fn registration(
    home: &Path,
    server: bool,
    exe: &Path,
    engineer: &str,
    hosted: bool,
) -> Result<String> {
    let label = label(home);
    let exe = plain(exe)?;
    let machine_home = if hosted {
        plain(
            home.parent()
                .and_then(Path::parent)
                .ok_or_else(|| crate::util::HarnessError::new("invalid hosted home"))?,
        )?
    } else {
        plain(&machine::machine_home())?
    };
    let work = plain(&dir(home))?;
    let log = plain(&dir(home).join("service.log"))?;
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
            xml(engineer),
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
        unit(engineer),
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

/// The installer snapshots PATH. A later uninstall may have a different one;
/// only allow that single value to differ, never an extra directive or argument.
fn owned(file: &Path, expected: &str) -> Result<String> {
    let text = std::fs::read_to_string(file)?;
    let (start, end) = if cfg!(target_os = "macos") {
        ("<key>PATH</key><string>", "</string>")
    } else {
        (" \"PATH=", "\"\n")
    };
    let shape = |s: &str| -> Option<String> {
        let (before, tail) = s.split_once(start)?;
        let (value, after) = tail.split_once(end)?;
        if value.contains(['\n', '\r', '"', '<', '>']) {
            return None;
        }
        Some(format!("{before}{start}{end}{after}"))
    };
    if text != expected && (shape(&text).is_none() || shape(&text) != shape(expected)) {
        bail!(
            "keep {}: modified service or another installation",
            file.display()
        );
    }
    Ok(text)
}

/// Unlike the best-effort stop used during installation, retain the file until
/// the service manager confirms the listener is gone.
fn stop_checked(home: &Path, server: bool, file: &Path, original: &str) -> Result<()> {
    let name = label(home);
    if cfg!(target_os = "macos") {
        let job = format!("{}/{}", domain(server), name);
        let unloaded = || {
            let (code, _, err) = util::capture(
                &util::strings(&["launchctl", "print", &job]),
                Path::new("/"),
                Duration::from_secs(30),
                &[],
            );
            code != 0 && err.contains("Could not find service") && err.contains(&name)
        };
        if !unloaded() {
            run(&["launchctl", "bootout", &job])?;
            if !unloaded() {
                bail!("could not verify unload of {job}");
            }
        }
    } else {
        let name = format!("{name}.service");
        systemctl(server, &["disable", "--now", &name])?;
        let mut args = vec!["systemctl"];
        if !(server && root()) {
            args.push("--user");
        }
        args.extend(["show", "--property=ActiveState", "--value", &name]);
        let (code, state, _) = util::capture(
            &util::strings(&args),
            Path::new("/"),
            Duration::from_secs(30),
            &[],
        );
        if code != 0 || state != "inactive" {
            bail!("could not verify stop of {name}");
        }
    }
    if file.is_symlink() || std::fs::read_to_string(file)? != original {
        bail!("service changed while stopping: {}", file.display());
    }
    std::fs::remove_file(file)?;
    if !cfg!(target_os = "macos") {
        if let Err(error) = systemctl(server, &["daemon-reload"]) {
            // Retain the registration for a retry without replacing a concurrent edit.
            use std::io::Write;
            std::fs::File::create_new(file)?.write_all(original.as_bytes())?;
            return Err(error);
        }
    }
    Ok(())
}

/// Look up deterministic service paths only. Never glob other installations.
pub fn uninstall_services(dry: bool) -> Result<()> {
    let dir = machine::engineers_dir();
    if !dir.try_exists()? {
        return Ok(());
    }
    if dir.is_symlink() {
        bail!("linked engineers directory {}", dir.display());
    }
    let exe = std::env::current_exe()?;
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        if !entry.file_type()?.is_dir() {
            continue;
        }
        let member = entry.path();
        let name = entry.file_name();
        let engineer = name.to_string_lossy();
        for (home, server, hosted) in [
            (member.clone(), false, false),
            (member.clone(), true, false),
            (hosted_home(&member), true, true),
        ] {
            let file = path(&home, server);
            if found.iter().any(|(_, _, p, _)| p == &file) {
                continue;
            }
            if file.is_symlink() {
                bail!("keep linked service {}", file.display());
            }
            if !file.try_exists()? {
                continue;
            }
            let identity = if hosted
                || (engineer == machine::DEFAULT_NAME && !member.join("engineer.toml").is_file())
            {
                ""
            } else {
                &engineer
            };
            let expected = registration(&home, server, &exe, identity, hosted)?;
            let text = owned(&file, &expected)?;
            println!("Stop and remove service {}", file.display());
            found.push((home, server, file, text));
        }
    }
    if !dry {
        for (home, server, file, text) in found {
            stop_checked(&home, server, &file, &text)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_registered_executable_and_template_can_be_uninstalled() {
        let mut scratch = crate::testutil::Home::new("service-uninstall-");
        let member = scratch.engineer();
        let exe = Path::new("/opt/harness/bin/harness");
        let file = scratch.dir.path().join("registration");
        let text = render(&member, false, exe).unwrap();
        std::fs::write(&file, &text).unwrap();
        scratch.set_more("PATH", "/another/bin");
        let expected = render(&member, false, exe).unwrap();
        assert_eq!(owned(&file, &expected).unwrap(), text);
        let foreign = render(&member, false, Path::new("/another/harness")).unwrap();
        assert!(owned(&file, &foreign).is_err());
        std::fs::write(&file, format!("{text}# manually added")).unwrap();
        assert!(owned(&file, &expected).is_err());
    }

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

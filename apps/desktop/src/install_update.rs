//! Install a verified, private update archive on macOS.
//! The caller checks the release checksum or signature. The bundle signature
//! (which can be ad hoc) checks the extracted files, not the publisher.
use std::ffi::CString;
use std::fs::{self, File};
use std::io::{self, Error, Read};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::os::unix::io::AsRawFd;
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

const REPLACING: &str = "--harness-replacing-pid";

// Launch Services may start the replacement before the old process releases
// the phone listener. Bound the wait in case a PID is recycled.
pub fn wait_for_previous() {
    let mut args = std::env::args_os().skip(1);
    if args.next().as_deref() != Some(REPLACING.as_ref()) {
        return;
    }
    let Some(pid) = args.next().and_then(|v| v.to_str()?.parse::<i32>().ok()) else {
        return;
    };
    let start = Instant::now();
    // SAFETY: a positive PID and signal zero only check whether a process exists.
    while pid > 1 && start.elapsed() < Duration::from_secs(5) && unsafe { libc::kill(pid, 0) } == 0
    {
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn run(command: &mut Command) -> io::Result<String> {
    let out = command.output()?;
    if !out.status.success() {
        return Err(Error::other(format!(
            "{} failed: {}",
            command.get_program().to_string_lossy(),
            String::from_utf8_lossy(&out.stderr).trim()
        )));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

fn bundle_version(app: &Path) -> io::Result<String> {
    for path in [
        app.to_owned(),
        app.join("Contents"),
        app.join("Contents/MacOS"),
        app.join("Contents/Info.plist"),
    ] {
        if path.symlink_metadata()?.is_symlink() {
            return Err(Error::other("Unexpected symlink in Harness.app"));
        }
    }
    let field = |key: &str| {
        run(Command::new("/usr/bin/plutil")
            .args(["-extract", key, "raw", "-expect", "string"])
            .arg(app.join("Contents/Info.plist")))
    };
    if field("CFBundleIdentifier")? != "local.harness.desk"
        || field("CFBundleExecutable")? != "harness-desktop"
    {
        return Err(Error::other("Unexpected application identity"));
    }
    field("CFBundleShortVersionString")
}

pub(super) fn version_parts(version: &str) -> io::Result<[u64; 3]> {
    let mut parts = version.split('.');
    let mut values = [0; 3];
    for value in &mut values {
        *value = parts
            .next()
            .filter(|v| !v.starts_with('+') && (v.len() == 1 || !v.starts_with('0')))
            .and_then(|v| v.parse().ok())
            .ok_or_else(|| Error::other("Invalid Desktop version"))?;
    }
    if parts.next().is_some() {
        return Err(Error::other("Invalid Desktop version"));
    }
    Ok(values)
}

// package-macos.sh ships thin 64-bit Mach-O binaries. Read the header directly:
// lipo requires developer tools, which a packaged build must not depend on.
fn check_binary(path: &Path) -> io::Result<()> {
    let meta = path.symlink_metadata()?;
    if !meta.is_file() || meta.permissions().mode() & 0o111 == 0 {
        return Err(Error::other("Missing executable in Harness.app"));
    }
    let mut header = [0; 8];
    File::open(path)?.read_exact(&mut header)?;
    let cpu: u32 = if cfg!(target_arch = "aarch64") {
        0x0100_000c
    } else {
        0x0100_0007
    };
    if header[..4] != libc::MH_MAGIC_64.to_le_bytes() || header[4..] != cpu.to_le_bytes() {
        return Err(Error::other("Incorrect Desktop architecture"));
    }
    Ok(())
}

fn exchange(a: &Path, b: &Path) -> io::Result<()> {
    let a = CString::new(a.as_os_str().as_bytes())?;
    let b = CString::new(b.as_os_str().as_bytes())?;
    // SAFETY: both NUL-terminated paths live through the syscall. RENAME_SWAP
    // leaves both names intact on error, even on unsupported filesystems.
    if unsafe { libc::renamex_np(a.as_ptr(), b.as_ptr(), libc::RENAME_SWAP) } != 0 {
        return Err(Error::last_os_error());
    }
    Ok(())
}

fn launch(app: &Path) -> io::Result<()> {
    run(Command::new("/usr/bin/open").arg("-n").arg(app).args([
        "--args",
        REPLACING,
        &std::process::id().to_string(),
    ]))?;
    Ok(())
}

pub fn install(app: &Path, archive: &Path, version: &str, restart: bool) -> Result<(), String> {
    replace(app, archive, version, |path| {
        if restart {
            launch(path)
        } else {
            Ok(())
        }
    })
    .map_err(|e| e.to_string())
}

// macOS can unmount the volume but report an error ejecting its backing
// device. rmdir refuses a live mount, a nonempty directory or a symlink.
fn clear_mountpoint(mount: &Path) -> bool {
    match fs::remove_dir(mount) {
        Ok(()) => true,
        Err(e) => e.kind() == io::ErrorKind::NotFound,
    }
}

fn extract(archive: &Path, stage: &Path) -> io::Result<()> {
    match archive.extension().and_then(|ext| ext.to_str()) {
        Some("zip") => {
            run(Command::new("/usr/bin/ditto")
                .args(["-x", "-k"])
                .arg(archive)
                .arg(stage))?;
            return Ok(());
        }
        Some("dmg") => {}
        _ => return Err(Error::other("Unknown Desktop update format")),
    }

    // The private mount belongs to this installation. Never copy the DMG's
    // Applications symlink, or detach an existing Finder mount of the image.
    let mount = stage.join("image");
    fs::create_dir(&mount)?;
    let device = stage.metadata()?.dev();
    let attached = run(Command::new("/usr/bin/hdiutil")
        .args([
            "attach",
            "-readonly",
            "-nobrowse",
            "-noautoopen",
            "-mountpoint",
        ])
        .arg(&mount)
        .arg(archive));
    if mount.metadata()?.dev() == device {
        attached?;
        return Err(Error::other("Desktop image did not mount privately"));
    }
    // Even a partially successful attach or a failed copy must be detached.
    let copied = attached.and_then(|_| {
        let source = mount.join("Harness.app");
        if !source.symlink_metadata()?.is_dir() {
            return Err(Error::other("Missing Harness.app in Desktop image"));
        }
        run(Command::new("/usr/bin/ditto")
            .arg(source)
            .arg(stage.join("Harness.app")))
    });
    for attempt in 0..3 {
        match run(Command::new("/usr/bin/hdiutil").arg("detach").arg(&mount)) {
            Ok(_) => return copied.map(|_| ()),
            Err(_) if clear_mountpoint(&mount) => return copied.map(|_| ()),
            Err(err) if attempt == 2 => {
                return Err(Error::other(format!(
                    "Cannot detach {}: {err}",
                    mount.display()
                )))
            }
            Err(_) => std::thread::sleep(Duration::from_millis(250)),
        }
    }
    unreachable!()
}

fn replace(
    app: &Path,
    archive: &Path,
    version: &str,
    after: impl FnOnce(&Path) -> io::Result<()>,
) -> io::Result<()> {
    if !app.is_absolute() || app.file_name().is_none_or(|name| name != "Harness.app") {
        return Err(Error::other("Expected an installed Harness.app"));
    }
    let parent = app.parent().unwrap();
    let dir = File::open(parent)?;
    // Lock the stable parent, not the bundle whose inode changes during the swap.
    // SAFETY: dir owns this live descriptor through installation and rollback.
    if unsafe { libc::flock(dir.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        return Err(Error::last_os_error());
    }
    let previous = bundle_version(app)?;
    if version_parts(version)? <= version_parts(&previous)? {
        return Err(Error::other("Desktop update is no longer newer"));
    }

    let stage = parent.join(format!(".harness-update-{}", std::process::id()));
    fs::DirBuilder::new().mode(0o700).create(&stage)?;
    let next = stage.join("Harness.app");
    let mut preserve_backup = false;
    let result = (|| {
        extract(archive, &stage)?;
        if bundle_version(&next)? != version {
            return Err(Error::other("Incorrect Desktop release version"));
        }
        let bin = next.join("Contents/MacOS");
        check_binary(&bin.join("harness-desktop"))?;
        check_binary(&bin.join("harness"))?;
        run(Command::new("/usr/bin/codesign")
            .args(["--verify", "--strict"])
            .arg(bin.join("harness")))?;
        run(Command::new("/usr/bin/codesign")
            .args(["--verify", "--deep", "--strict"])
            .arg(&next))?;
        exchange(app, &next)?;
        if let Err(error) = after(app) {
            if let Err(rollback) = exchange(app, &next) {
                preserve_backup = true;
                return Err(Error::other(format!(
                    "{error}. Rollback failed: {rollback}. Backup: {}",
                    next.display()
                )));
            }
            return Err(error);
        }
        Ok(())
    })();
    if !preserve_backup && clear_mountpoint(&stage.join("image")) {
        let _ = fs::remove_dir_all(stage);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;
    use std::path::PathBuf;

    struct Scratch(PathBuf);

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn scratch() -> Scratch {
        Scratch(
            run(Command::new("/usr/bin/mktemp").arg("-d"))
                .unwrap()
                .into(),
        )
    }

    fn bundle(app: &Path, version: &str, binary: &Path) {
        let bin = app.join("Contents/MacOS");
        fs::create_dir_all(&bin).unwrap();
        let plist = format!(
            r#"<?xml version="1.0"?>
            <plist version="1.0"><dict>
            <key>CFBundleIdentifier</key><string>local.harness.desk</string>
            <key>CFBundleExecutable</key><string>harness-desktop</string>
            <key>CFBundlePackageType</key><string>APPL</string>
            <key>CFBundleShortVersionString</key><string>{version}</string>
            </dict></plist>"#
        );
        fs::write(app.join("Contents/Info.plist"), plist).unwrap();
        for name in ["harness-desktop", "harness"] {
            fs::copy(binary, bin.join(name)).unwrap();
        }
        for path in [bin.join("harness"), app.to_path_buf()] {
            run(Command::new("/usr/bin/codesign")
                .args(["--force", "--sign", "-"])
                .arg(path))
            .unwrap();
        }
    }

    #[test]
    fn version_is_three_canonical_unsigned_numbers() {
        for version in [
            "1.2",
            "1.2.3.4",
            "1.02.3",
            "+1.2.3",
            "1.2.3-beta",
            " 1.2.3",
            "1..3",
        ] {
            assert!(version_parts(version).is_err(), "{version}");
        }
        assert_eq!(version_parts("0.10.123").unwrap(), [0, 10, 123]);
    }

    fn fixture(root: &Scratch) -> PathBuf {
        let tool = root.0.join("fixture");
        let source = root.0.join("fixture.c");
        fs::write(&source, "int main(void) { return 0; }").unwrap();
        run(Command::new("/usr/bin/clang")
            .arg(source)
            .arg("-o")
            .arg(&tool))
        .unwrap();
        tool
    }

    #[test]
    fn dmg_copies_only_the_app_and_detaches_even_when_it_is_missing() {
        let root = scratch();
        let tool = fixture(&root);
        let app = root.0.join("My Applications/Harness.app");
        bundle(&app, "0.0.9", &tool);
        let contents = root.0.join("image contents");
        fs::create_dir(&contents).unwrap();
        symlink("/Applications", contents.join("Applications")).unwrap();
        let archive = root.0.join("update.dmg");
        let pack = || {
            run(Command::new("/usr/bin/hdiutil")
                .args(["create", "-ov", "-volname", "Harness Test", "-srcfolder"])
                .arg(&contents)
                .args(["-format", "UDZO"])
                .arg(&archive))
            .unwrap();
        };
        pack();
        assert!(install(&app, &archive, "0.0.10", false).is_err());
        assert_eq!(bundle_version(&app).unwrap(), "0.0.9");
        assert_eq!(fs::read_dir(app.parent().unwrap()).unwrap().count(), 1);

        bundle(&contents.join("Harness.app"), "0.0.10", &tool);
        pack();
        replace(&app, &archive, "0.0.10", |installed| {
            let stage = installed
                .parent()
                .unwrap()
                .join(format!(".harness-update-{}", std::process::id()));
            assert!(!stage.join("Applications").is_symlink());
            assert!(!stage.join("image/Harness.app").exists());
            Ok(())
        })
        .unwrap();
        assert_eq!(bundle_version(&app).unwrap(), "0.0.10");
        assert_eq!(fs::read_dir(app.parent().unwrap()).unwrap().count(), 1);
    }

    #[test]
    fn update_and_rollback_real_signed_bundles() {
        let root = scratch();
        let tool = fixture(&root);

        let app = root.0.join("My Applications/Harness.app");
        let next = root.0.join("Harness.app");
        bundle(&app, "0.0.9", &tool);
        bundle(&next, "0.0.10", &tool);
        let archive = root.0.join("update.zip");
        let pack = || {
            run(Command::new("/usr/bin/ditto")
                .args(["-c", "-k", "--keepParent"])
                .arg(&next)
                .arg(&archive))
            .unwrap();
        };
        pack();
        assert!(install(&app, &archive, "0.0.11", false)
            .unwrap_err()
            .contains("release version"));
        let failed = replace(&app, &archive, "0.0.10", |installed| {
            assert_eq!(bundle_version(installed)?, "0.0.10");
            Err(Error::other("launch failed"))
        });
        assert_eq!(failed.unwrap_err().to_string(), "launch failed");
        assert_eq!(bundle_version(&app).unwrap(), "0.0.9");

        install(&app, &archive, "0.0.10", false).unwrap();
        assert_eq!(bundle_version(&app).unwrap(), "0.0.10");
        run(&mut Command::new(app.join("Contents/MacOS/harness"))).unwrap();
        for version in ["0.0.10", "0.0.9"] {
            assert!(install(&app, &archive, version, false)
                .unwrap_err()
                .contains("no longer newer"));
        }

        // Changing a sealed file leaves the inner signature invalid.
        let info = next.join("Contents/Info.plist");
        fs::write(
            &info,
            fs::read_to_string(&info)
                .unwrap()
                .replace("0.0.10", "0.0.11"),
        )
        .unwrap();
        pack();
        assert!(install(&app, &archive, "0.0.11", false)
            .unwrap_err()
            .contains("codesign"));
        fs::remove_file(next.join("Contents/MacOS/harness")).unwrap();
        pack();
        assert!(install(&app, &archive, "0.0.11", false).is_err());
        assert_eq!(bundle_version(&app).unwrap(), "0.0.10");
        assert_eq!(fs::read_dir(app.parent().unwrap()).unwrap().count(), 1);
    }

    #[test]
    fn refuse_symlinks_and_non_native_executables() {
        let root = scratch();
        let link = root.0.join("Harness.app");
        symlink(&root.0, &link).unwrap();
        assert!(bundle_version(&link)
            .unwrap_err()
            .to_string()
            .contains("symlink"));
        let binary = root.0.join("binary");
        fs::write(&binary, [0; 8]).unwrap();
        fs::set_permissions(&binary, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(check_binary(&binary)
            .unwrap_err()
            .to_string()
            .contains("architecture"));
    }
}

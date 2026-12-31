//! Only a verified download crosses from the worker to the Quit handler.
use std::fs;
use std::io::Read;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::Duration;

use serde::Deserialize;
use tauri::{
    menu::{CheckMenuItem, MenuItem},
    AppHandle, Manager, Wry,
};

const PUBLIC_KEY: Option<&str> = option_env!("HARNESS_UPDATE_PUBLIC_KEY");
const CURRENT: &str = env!("CARGO_PKG_VERSION");
const ARCH: &str = if cfg!(target_arch = "aarch64") {
    "arm64"
} else {
    "x86_64"
};

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    draft: bool,
    prerelease: bool,
}

fn latest(releases: &[Release], current: &str) -> Option<String> {
    use crate::install_update::version_parts;
    let installed = version_parts(current).ok()?;
    releases
        .iter()
        .filter(|r| !r.draft && !r.prerelease)
        .filter_map(|r| r.tag_name.strip_prefix("desktop-v"))
        .filter_map(|v| Some((version_parts(v).ok()?, v)))
        .filter(|(v, _)| *v > installed)
        .max()
        .map(|(_, v)| v.to_owned())
}

// Ignore curl configuration, refuse insecure redirects and cap chunked bodies.
fn fetch(url: &str, limit: u64) -> Result<Vec<u8>, String> {
    let mut curl = Command::new("/usr/bin/curl")
        .args([
            "-q",
            "-fsL",
            "--proto",
            "=https",
            "--proto-redir",
            "=https",
            "--connect-timeout",
            "10",
            "--max-time",
            "180",
            url,
        ])
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    let mut bytes = Vec::new();
    let read = curl
        .stdout
        .take()
        .unwrap()
        .take(limit + 1)
        .read_to_end(&mut bytes);
    let status = curl.wait().map_err(|e| e.to_string())?;
    read.map_err(|e| e.to_string())?;
    if !status.success() || bytes.is_empty() || bytes.len() as u64 > limit {
        return Err(format!("Could not download {url}"));
    }
    Ok(bytes)
}

enum Verification {
    Release([u8; 32]),
    Signed(&'static str),
}

impl Verification {
    fn checksum(bytes: &[u8]) -> Result<Self, String> {
        let invalid = "Invalid Desktop checksum file";
        let line = std::str::from_utf8(bytes).map_err(|_| invalid)?;
        let hex = line
            .strip_suffix('\n')
            .unwrap_or(line)
            .strip_suffix(&format!("  Harness-{ARCH}.dmg"))
            .ok_or(invalid)?;
        if hex.len() != 64 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(invalid.into());
        }
        let mut expected = [0; 32];
        for (i, byte) in expected.iter_mut().enumerate() {
            *byte = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).map_err(|_| invalid)?;
        }
        Ok(Self::Release(expected))
    }
}

struct Package {
    verification: Verification,
    dir: PathBuf,
    version: String,
}

impl Drop for Package {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

impl Package {
    fn stage(
        version: String,
        archive: &[u8],
        proof: &[u8],
        key: Option<&'static str>,
    ) -> Result<Self, String> {
        let verification = match key {
            Some(key) => Verification::Signed(key),
            None => Verification::checksum(proof)?,
        };
        let dir = std::env::temp_dir().join(format!(
            "harness-update-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::DirBuilder::new()
            .mode(0o700)
            .create(&dir)
            .map_err(|e| e.to_string())?;
        let package = Self {
            dir,
            version,
            verification,
        };
        fs::write(package.archive(), archive).map_err(|e| e.to_string())?;
        if key.is_some() {
            fs::write(package.dir.join("update.sig"), proof).map_err(|e| e.to_string())?;
        }
        package.verify()?;
        Ok(package)
    }

    fn archive(&self) -> PathBuf {
        self.dir.join(match self.verification {
            Verification::Signed(_) => "update.zip",
            Verification::Release(_) => "update.dmg",
        })
    }

    fn verify(&self) -> Result<(), String> {
        let key = match self.verification {
            Verification::Release(expected) => {
                use aws_lc_rs::digest::{Context, SHA256};
                let mut ctx = Context::new(&SHA256);
                let mut file = fs::File::open(self.archive()).map_err(|e| e.to_string())?;
                let mut buf = [0; 65536];
                loop {
                    let n = file.read(&mut buf).map_err(|e| e.to_string())?;
                    if n == 0 {
                        break;
                    }
                    ctx.update(&buf[..n]);
                }
                if ctx.finish().as_ref() != expected {
                    return Err("Desktop checksum mismatch".into());
                }
                return Ok(());
            }
            Verification::Signed(key) => key,
        };
        fs::write(self.dir.join("public.pem"), key).map_err(|e| e.to_string())?;
        let result = Command::new("/usr/bin/openssl")
            .current_dir(&self.dir)
            .args([
                "dgst",
                "-sha256",
                "-verify",
                "public.pem",
                "-signature",
                "update.sig",
                "update.zip",
            ])
            .output()
            .map_err(|e| e.to_string())?;
        if !result.status.success() {
            return Err("Invalid Desktop update signature".into());
        }
        Ok(())
    }

    fn install(&self, app: &Path, restart: bool) -> Result<(), String> {
        self.verify()?;
        crate::install_update::install(app, &self.archive(), &self.version, restart)
    }
}

fn check(
    key: Option<&'static str>,
    get: impl Fn(&str, u64) -> Result<Vec<u8>, String>,
) -> Result<Option<Package>, String> {
    // Desktop and CLI releases share this feed. Don't report "current"
    // just because a full page contained only CLI releases.
    let mut page = 1;
    let version = loop {
        let feed = get(
            &format!(
                "https://api.github.com/repos/Danceiny/harness/releases?per_page=100&page={page}"
            ),
            16 << 20,
        )?;
        let releases: Vec<Release> = serde_json::from_slice(&feed).map_err(|e| e.to_string())?;
        if let Some(version) = latest(&releases, CURRENT) {
            break version;
        }
        if releases.len() < 100
            || releases
                .iter()
                .any(|r| r.tag_name.strip_prefix("desktop-v") == Some(CURRENT))
        {
            return Ok(None);
        }
        if page == 10 {
            return Err("Could not locate the Desktop release channel".into());
        }
        page += 1;
    };
    // An explicitly configured signing key always requires a signed ZIP.
    let key = key.filter(|k| !k.is_empty());
    let (extension, proof) = if key.is_some() {
        ("app.zip", "sig")
    } else {
        ("dmg", "sha256")
    };
    let url = format!("https://github.com/Danceiny/harness/releases/download/desktop-v{version}/Harness-{ARCH}.{extension}");
    let proof = get(&format!("{url}.{proof}"), 8192)?;
    let archive = get(&url, 256 << 20)?;
    Package::stage(version, &archive, &proof, key).map(Some)
}

#[derive(Default)]
enum Phase {
    #[default]
    Idle,
    Checking,
    Ready(Package),
    Restart(Package),
    Exiting,
}

// An opt-out belongs to this user and survives replacement of the app.
struct Preference(PathBuf);

impl Preference {
    fn automatic(&self) -> bool {
        matches!(self.0.try_exists(), Ok(false))
    }

    fn set(&self, automatic: bool) -> std::io::Result<()> {
        if automatic {
            fs::remove_file(&self.0)
        } else {
            fs::create_dir_all(self.0.parent().unwrap())?;
            fs::File::create_new(&self.0).map(drop)
        }
    }
}

pub struct Updates {
    preference: Preference,
    pub automatic: CheckMenuItem<Wry>,
    phase: Mutex<Phase>,
    pub item: MenuItem<Wry>,
}

impl Updates {
    pub fn new(app: &AppHandle) -> tauri::Result<Self> {
        let preference = Preference(app.path().app_config_dir()?.join("disable-desktop-updates"));
        Ok(Self {
            automatic: CheckMenuItem::with_id(
                app,
                "desktop-auto",
                "Automatically Update on Quit",
                true,
                preference.automatic(),
                None::<&str>,
            )?,
            preference,
            phase: Mutex::default(),
            item: MenuItem::with_id(
                app,
                "desktop-update",
                "Check for Updates…",
                true,
                None::<&str>,
            )?,
        })
    }

    pub fn start(app: AppHandle) {
        std::thread::spawn(move || loop {
            app.state::<Self>().request(&app, false);
            std::thread::sleep(Duration::from_secs(6 * 3600));
        });
    }

    pub fn toggle(&self, app: &AppHandle) {
        let Ok(enabled) = self.automatic.is_checked() else {
            return;
        };
        if let Err(error) = self.preference.set(enabled) {
            eprintln!("Desktop update preference: {error}");
            let _ = self.automatic.set_checked(self.preference.automatic());
            return;
        }
        self.refresh_offer();
        if enabled {
            self.request(app, false);
        }
    }

    fn refresh_offer(&self) {
        let version = match &*self.phase.lock().unwrap() {
            Phase::Ready(package) => package.version.clone(),
            _ => return,
        };
        let when = if self.preference.automatic() {
            " on Quit"
        } else {
            " available"
        };
        let _ = self.item.set_text(format!(
            "{version}{when} · Update and Restart Now (disconnects phones)"
        ));
    }

    pub fn request(&self, app: &AppHandle, manual: bool) {
        if !manual && !self.preference.automatic() {
            return;
        }
        let mut phase = self.phase.lock().unwrap();
        match &*phase {
            Phase::Ready(_) if manual => {
                let Phase::Ready(package) = std::mem::take(&mut *phase) else {
                    unreachable!()
                };
                *phase = Phase::Restart(package);
                drop(phase);
                app.exit(0);
            }
            Phase::Idle => {
                *phase = Phase::Checking;
                drop(phase);
                let _ = self.item.set_text("Checking for Updates…");
                let _ = self.item.set_enabled(false);
                let app = app.clone();
                std::thread::spawn(move || {
                    let result = check(PUBLIC_KEY, fetch);
                    let updates = app.state::<Self>();
                    let mut phase = updates.phase.lock().unwrap();
                    if !matches!(*phase, Phase::Checking) {
                        return;
                    }
                    let label = match result {
                        Ok(Some(package)) => {
                            *phase = Phase::Ready(package);
                            None
                        }
                        Ok(None) => Some(format!("{CURRENT} is current · Check Again")),
                        Err(error) => {
                            eprintln!("Desktop update: {error}");
                            Some("Update failed · Retry".into())
                        }
                    };
                    if label.is_some() {
                        *phase = Phase::Idle;
                    }
                    drop(phase);
                    if let Some(label) = label {
                        let _ = updates.item.set_text(label);
                    } else {
                        updates.refresh_offer();
                    }
                    let _ = updates.item.set_enabled(true);
                });
            }
            _ => {}
        }
    }

    pub fn exit(&self) {
        let previous = std::mem::replace(&mut *self.phase.lock().unwrap(), Phase::Exiting);
        let restart = matches!(previous, Phase::Restart(_));
        if !restart && !self.preference.automatic() {
            return;
        }
        if let Phase::Ready(package) | Phase::Restart(package) = previous {
            let result = application().and_then(|app| package.install(&app, restart));
            if let Err(error) = result {
                eprintln!("Desktop installation: {error}");
                let _ = Command::new("/usr/bin/osascript")
                    .args(["-e", r#"display notification "Update failed. Reopen Harness to retry." with title "Harness""#])
                    .spawn();
            }
        }
    }
}

fn application() -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    if !exe.ends_with("Harness.app/Contents/MacOS/harness-desktop") {
        return Err("Run Harness from the installed application".into());
    }
    Ok(exe.ancestors().nth(3).unwrap().to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_strictly_newer_stable_desktop_versions_in_numeric_order() {
        let release = |tag: &str| Release {
            tag_name: tag.into(),
            draft: false,
            prerelease: false,
        };
        let feed = [
            release("v100.0.0"),
            release("desktop-v1.10.0"),
            release("desktop-v1.9.1"),
            release("desktop-v2.0.0-beta"),
            release("desktop-v3.0.0/other"),
            Release {
                draft: true,
                ..release("desktop-v3.0.0")
            },
            Release {
                prerelease: true,
                ..release("desktop-v4.0.0")
            },
        ];
        assert_eq!(latest(&feed, "1.9.0").as_deref(), Some("1.10.0"));
        assert_eq!(latest(&feed, "1.10.0"), None);
        assert_eq!(latest(&feed, "2.0.0"), None);
    }

    #[test]
    fn a_full_page_of_cli_releases_does_not_hide_desktop() {
        let cli = serde_json::json!({"tag_name":"v5.0.0","draft":false,"prerelease":false});
        let result = check(None, |url, _| {
            if url.ends_with("&page=1") {
                return Ok(serde_json::to_vec(&vec![cli.clone(); 100]).unwrap());
            }
            if url.ends_with("&page=2") {
                return Ok(
                    br#"[{"tag_name":"desktop-v99.0.0","draft":false,"prerelease":false}]"#
                        .to_vec(),
                );
            }
            assert!(url.ends_with(".dmg.sha256"));
            Err("found the update".into())
        });
        assert_eq!(result.err().as_deref(), Some("found the update"));
    }

    #[test]
    fn default_channel_pins_the_release_checksum_until_install() {
        let checksum = format!("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad  Harness-{ARCH}.dmg\n");
        for key in [None, Some("")] {
            let package = check(key, |url, _| {
                if url.starts_with("https://api.github.com/") {
                    return Ok(br#"[{"tag_name":"desktop-v99.0.0","draft":false,"prerelease":false}]"#.to_vec());
                }
                let url = url.strip_prefix(&format!("https://github.com/Danceiny/harness/releases/download/desktop-v99.0.0/Harness-{ARCH}")).unwrap();
                match url {
                    ".dmg.sha256" => Ok(checksum.as_bytes().to_vec()),
                    ".dmg" => Ok(b"abc".to_vec()),
                    _ => panic!("unexpected asset {url}"),
                }
            }).unwrap().unwrap();
            fs::write(package.archive(), b"changed").unwrap();
            assert!(package.verify().is_err());
        }
        for bad in [
            checksum.repeat(2),
            checksum.replace(ARCH, "other"),
            checksum.replace("ba78", "zzzz"),
        ] {
            assert!(Verification::checksum(bad.as_bytes()).is_err());
        }
    }

    #[test]
    fn failed_or_incomplete_checks_do_not_offer_an_update() {
        assert!(check(None, |_, _| Err("offline".into())).is_err());
        assert!(check(None, |_, _| Ok(b"{}".to_vec())).is_err());
        assert!(check(None, |_, _| Ok(b"[]".to_vec())).unwrap().is_none());
        let feed = br#"[{"tag_name":"desktop-v99.0.0","draft":false,"prerelease":false}]"#;
        let result = check(Some("invalid"), |url, _| {
            if url.starts_with("https://api.github.com/") {
                Ok(feed.to_vec())
            } else {
                assert!(url.ends_with(&format!("desktop-v99.0.0/Harness-{ARCH}.app.zip.sig")));
                Err("signature not published".into())
            }
        });
        assert!(result.is_err());
    }
}

//! The overlay network the team link runs over: EasyTier, downloaded at a pinned release and run as a program
//! of its own, without a TUN device. `direct` is for machines that already reach each other.
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream, ToSocketAddrs, UdpSocket};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::Value;

use super::{dir, failed, private_dir, seal, Overlay};
use crate::bail;
use crate::util::{self, Result};

pub const VERSION: &str = "2.7.2";
pub const EASYTIER: &str = "easytier";
pub const DIRECT: &str = "direct";
pub const SERVER_PORT: u16 = 11010;
pub const HUB_IP: &str = "10.144.0.1";
pub const CREDENTIAL_DAYS: i64 = 30;

const RELEASES: [(&str, &str, &str); 4] = [
    (
        "linux",
        "aarch64",
        "61e122eb92a778f8128629ebf4e606ba9f16adf1ca734e0b8a120cef0cd22234",
    ),
    (
        "linux",
        "x86_64",
        "5778924eea15fc83f5019cbc26f578bb7d20e9e597c9306244d3561304b1329f",
    ),
    (
        "macos",
        "aarch64",
        "03f862277038030a58b875c2d091a3933727669bc1ad1ec77dda90bd15ccf9ab",
    ),
    (
        "macos",
        "x86_64",
        "e9b7faff2c159d5a50d4a14c276f9115931d368df1950e717bca9895276f4797",
    ),
];

pub fn member_ip(index: u8) -> String {
    format!("10.144.0.{index}")
}

pub fn free_port() -> Result<u16> {
    let listener = TcpListener::bind(("127.0.0.1", 0)).map_err(failed)?;
    Ok(listener.local_addr().map_err(failed)?.port())
}

fn free_pair() -> Result<u16> {
    for _ in 0..20 {
        let port = free_port()?;
        if UdpSocket::bind(("0.0.0.0", port)).is_ok() {
            return Ok(port);
        }
    }
    Err(failed("no free port"))
}

pub fn ports(overlay: &mut Overlay) -> Result<()> {
    if overlay.kind == EASYTIER {
        overlay.socks = free_port()?;
        overlay.rpc = free_port()?;
        overlay.listen = free_pair()?;
    }
    Ok(())
}

pub fn bin_dir(home: &Path) -> PathBuf {
    dir(home).join(format!("easytier-{VERSION}"))
}

fn release() -> Result<(&'static str, &'static str, &'static str)> {
    RELEASES
        .into_iter()
        .find(|(os, arch, _)| *os == std::env::consts::OS && *arch == std::env::consts::ARCH)
        .ok_or_else(|| {
            failed(format!(
                "no EasyTier release is pinned for {} {}",
                std::env::consts::OS,
                std::env::consts::ARCH
            ))
        })
}

pub fn release_url() -> Result<String> {
    let (os, arch, _) = release()?;
    Ok(format!(
        "https://github.com/EasyTier/EasyTier/releases/download/v{VERSION}/easytier-{os}-{arch}-v{VERSION}.zip"
    ))
}

/// Make sure the pinned EasyTier is here. `HARNESS_EASYTIER_ZIP` names an archive already downloaded; it is
/// held to the same checksum.
pub fn install(home: &Path) -> Result<PathBuf> {
    let target = bin_dir(home);
    if target.join("easytier-core").is_file() && target.join("easytier-cli").is_file() {
        return Ok(target);
    }
    let (_, _, digest) = release()?;
    private_dir(&dir(home))?;
    let given = std::env::var("HARNESS_EASYTIER_ZIP").unwrap_or_default();
    let archive = dir(home).join("easytier.zip");
    if given.is_empty() {
        let url = release_url()?;
        let to = archive.to_string_lossy().into_owned();
        let run = |argv: &[&str]| {
            util::capture(
                &util::strings(argv),
                Path::new("/"),
                Duration::from_secs(900),
                &[],
            )
        };
        let (mut code, _, mut err) = run(&[
            "curl",
            "-fsSL",
            "--connect-timeout",
            "15",
            "--retry",
            "2",
            "-o",
            &to,
            &url,
        ]);
        if code == 127 {
            (code, _, err) = run(&["wget", "-q", "-T", "30", "-O", &to, &url]);
        }
        if code != 0 {
            let _ = std::fs::remove_file(&archive);
            bail!("team: could not download {url}: {}", err.trim());
        }
    } else {
        std::fs::copy(&given, &archive).map_err(|e| failed(format!("{given}: {e}")))?;
    }
    let bytes = std::fs::read(&archive).map_err(failed)?;
    let _ = std::fs::remove_file(&archive);
    if seal::sha(&bytes) != digest {
        bail!(
            "team: the EasyTier download does not match the pinned checksum; nothing was installed"
        );
    }
    private_dir(&target)?;
    for name in ["easytier-core", "easytier-cli"] {
        let content = unzip(&bytes, name)?;
        let path = target.join(name);
        std::fs::write(&path, content).map_err(failed)?;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).map_err(failed)?;
    }
    Ok(target)
}

/// One file out of a zip archive, by its base name.
pub fn unzip(bytes: &[u8], wanted: &str) -> Result<Vec<u8>> {
    let bad = || failed("the EasyTier archive cannot be read");
    let u16_at = |at: usize| -> Result<usize> {
        let b = bytes.get(at..at + 2).ok_or_else(bad)?;
        Ok(usize::from(u16::from_le_bytes([b[0], b[1]])))
    };
    let u32_at = |at: usize| -> Result<usize> {
        let b = bytes.get(at..at + 4).ok_or_else(bad)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize)
    };
    let end = (0..bytes.len().saturating_sub(21))
        .rev()
        .take(70_000)
        .find(|&at| bytes[at..at + 4] == [0x50, 0x4b, 0x05, 0x06])
        .ok_or_else(bad)?;
    let count = u16_at(end + 10)?;
    let mut at = u32_at(end + 16)?;
    for _ in 0..count {
        if u32_at(at)? != 0x0201_4b50 {
            return Err(bad());
        }
        let method = u16_at(at + 10)?;
        let packed = u32_at(at + 20)?;
        let size = u32_at(at + 24)?;
        let name_len = u16_at(at + 28)?;
        let skip = u16_at(at + 30)? + u16_at(at + 32)?;
        let local = u32_at(at + 42)?;
        let name = bytes.get(at + 46..at + 46 + name_len).ok_or_else(bad)?;
        at += 46 + name_len + skip;
        if String::from_utf8_lossy(name).rsplit('/').next() != Some(wanted) {
            continue;
        }
        let start = local + 30 + u16_at(local + 26)? + u16_at(local + 28)?;
        let data = bytes.get(start..start + packed).ok_or_else(bad)?;
        let mut out = Vec::with_capacity(size.min(256 << 20));
        match method {
            0 => out.extend_from_slice(data),
            8 => {
                flate2::read::DeflateDecoder::new(data)
                    .take(size as u64 + 1)
                    .read_to_end(&mut out)
                    .map_err(failed)?;
            }
            _ => return Err(bad()),
        }
        if out.len() != size {
            return Err(bad());
        }
        return Ok(out);
    }
    Err(failed(format!("{wanted} is not in the EasyTier archive")))
}

fn quote(text: &str) -> String {
    serde_json::to_string(text).unwrap_or_default()
}

pub fn network(team: &str) -> String {
    format!("harness-{team}")
}

/// The server's EasyTier configuration.
pub fn server_config(home: &Path, team: &str, secret: &str, key: &str, port: u16) -> String {
    let credentials = dir(home).join("hub/credentials.json");
    format!(
        "hostname = \"hub\"\nipv4 = \"{HUB_IP}/24\"\nlisteners = [\"tcp://0.0.0.0:{port}\", \"udp://0.0.0.0:{port}\"]\n\
         tcp_whitelist = [\"{}\"]\nudp_whitelist = [\"1\"]\ncredential_file = {}\n\n\
         [network_identity]\nnetwork_name = {}\nnetwork_secret = {}\n\n\
         [secure_mode]\nenabled = true\nlocal_private_key = {}\n\n\
         [flags]\nenable_ipv6 = false\nno_tun = true\nprivate_mode = true\nrelay_network_whitelist = {}\n",
        super::PORT,
        quote(&credentials.to_string_lossy()),
        quote(&network(team)),
        quote(secret),
        quote(key),
        quote(&network(team)),
    )
}

/// A member's EasyTier configuration.
pub fn member_config(team: &str, name: &str, addr: &str, overlay: &Overlay, port: u16) -> String {
    let ip = addr.split(':').next().unwrap_or(addr);
    format!(
        "hostname = {}\nipv4 = \"{ip}/24\"\nlisteners = [\"tcp://0.0.0.0:{l}\", \"udp://0.0.0.0:{l}\"]\n\
         socks5_proxy = \"socks5://127.0.0.1:{}\"\ntcp_whitelist = [\"{port}\"]\nudp_whitelist = [\"1\"]\n\n\
         [network_identity]\nnetwork_name = {}\n\n\
         [secure_mode]\nenabled = true\nlocal_private_key = {}\n\n\
         [[peer]]\nuri = {}\npeer_public_key = {}\n\n\
         [flags]\nenable_ipv6 = false\nno_tun = true\nprivate_mode = true\nneed_p2p = true\nrelay_network_whitelist = {}\n",
        quote(name),
        overlay.socks,
        quote(&network(team)),
        quote(&overlay.credential),
        quote(&format!("tcp://{}", overlay.endpoint)),
        quote(&overlay.pin),
        quote(&network(team)),
        l = overlay.listen,
    )
}

/// An EasyTier key pair, as EasyTier writes them.
pub fn easytier_keys() -> Result<(String, String)> {
    let pair = crate::peer::keypair()?;
    Ok((
        crate::bundle::base64_encode(&pair.private),
        crate::bundle::base64_encode(&pair.public),
    ))
}

/// A running EasyTier, stopped when dropped.
pub struct Running {
    child: Child,
}

impl Running {
    pub fn alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        // SAFETY: the child is ours and not yet reaped.
        unsafe { libc::kill(self.child.id() as i32, libc::SIGTERM) };
        let end = Instant::now() + Duration::from_secs(3);
        while Instant::now() < end {
            if !self.alive() {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Stop an EasyTier that outlived the harness that started it.
pub fn reap_stale(home: &Path, config: &Path) {
    let pid_file = dir(home).join("easytier.pid");
    let Some(pid) = std::fs::read_to_string(&pid_file)
        .ok()
        .and_then(|text| text.trim().parse::<i32>().ok())
        .filter(|pid| *pid > 1)
    else {
        return;
    };
    let argv = util::strings(&["ps", "-o", "command=", "-p", &pid.to_string()]);
    let (code, out, _) = util::capture(&argv, Path::new("/"), Duration::from_secs(5), &[]);
    if code == 0 && out.contains("easytier-core") && out.contains(&*config.to_string_lossy()) {
        // SAFETY: the process was checked to be the EasyTier started from this home.
        unsafe { libc::kill(pid, libc::SIGTERM) };
        std::thread::sleep(Duration::from_millis(500));
    }
    let _ = std::fs::remove_file(pid_file);
}

pub fn start(home: &Path, config: &str, rpc: u16, id: &str) -> Result<Running> {
    let bin = bin_dir(home);
    let core = bin.join("easytier-core");
    if !core.is_file() {
        bail!("team: EasyTier is missing; run the setup again");
    }
    let path = dir(home).join("easytier.toml");
    reap_stale(home, &path);
    util::atomic_write(&path, config, util::PRIVATE_MODE)?;
    let log = std::fs::File::create(dir(home).join("easytier.log")).map_err(failed)?;
    let child = Command::new(core)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", dir(home))
        .arg("-c")
        .arg(&path)
        .arg("--disable-env-parsing")
        .args(["-r", &format!("127.0.0.1:{rpc}")])
        .args(["--rpc-portal-whitelist", "127.0.0.1/32"])
        .args(["--machine-id", id])
        .args(["--console-log-level", "warn"])
        .stdin(Stdio::null())
        .stdout(log.try_clone().map_err(failed)?)
        .stderr(log)
        .spawn()
        .map_err(failed)?;
    let _ = util::atomic_write(
        &dir(home).join("easytier.pid"),
        &child.id().to_string(),
        util::PRIVATE_MODE,
    );
    let mut running = Running { child };
    let end = Instant::now() + Duration::from_secs(15);
    while Instant::now() < end {
        if !running.alive() {
            let said = std::fs::read_to_string(dir(home).join("easytier.log")).unwrap_or_default();
            bail!(
                "team: EasyTier stopped: {}",
                util::one_line(said.lines().last().unwrap_or(""), 200)
            );
        }
        if TcpStream::connect_timeout(
            &SocketAddr::from(([127, 0, 0, 1], rpc)),
            Duration::from_millis(200),
        )
        .is_ok()
        {
            return Ok(running);
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Err(failed("EasyTier did not start"))
}

pub fn cli(home: &Path, rpc: u16, args: &[&str]) -> Result<Value> {
    let mut argv = vec![
        bin_dir(home)
            .join("easytier-cli")
            .to_string_lossy()
            .into_owned(),
        "-p".into(),
        format!("127.0.0.1:{rpc}"),
        "-o".into(),
        "json".into(),
    ];
    argv.extend(args.iter().map(|arg| arg.to_string()));
    let (code, out, err) = util::capture(&argv, &dir(home), Duration::from_secs(10), &[]);
    if code != 0 {
        bail!(
            "team: EasyTier: {}",
            util::one_line(&format!("{err}{out}"), 200)
        );
    }
    Ok(serde_json::from_str(&out).unwrap_or(Value::Null))
}

/// A credential for one member: its id, secret and expiry.
pub fn credential(
    home: &Path,
    rpc: u16,
    name: &str,
    seconds: i64,
) -> Result<(String, String, i64)> {
    let id = format!("{name}-{}", util::random_hex(4)?);
    let made = cli(
        home,
        rpc,
        &[
            "credential",
            "generate",
            "--ttl",
            &seconds.to_string(),
            "--credential-id",
            &id,
            "--reusable",
            "false",
        ],
    )?;
    let secret = super::text_of(&made, "credential_secret");
    if secret.is_empty() {
        bail!("team: EasyTier made no credential");
    }
    let expires = made["expiry_unix"]
        .as_str()
        .and_then(|text| text.parse().ok())
        .or_else(|| made["expiry_unix"].as_i64())
        .unwrap_or(super::now() + seconds);
    Ok((id, secret, expires))
}

pub fn revoke(home: &Path, rpc: u16, id: &str) -> Result<()> {
    cli(home, rpc, &["credential", "revoke", id]).map(|_| ())
}

/// How each overlay address is reached: `direct` or `relayed`.
pub fn paths(home: &Path, overlay: &Overlay) -> Vec<(String, String)> {
    if overlay.kind != EASYTIER {
        return Vec::new();
    }
    let Ok(Value::Array(peers)) = cli(home, overlay.rpc, &["peer"]) else {
        return Vec::new();
    };
    peers
        .iter()
        .filter_map(|peer| {
            let ip = super::text_of(peer, "ipv4");
            let cost = super::text_of(peer, "cost");
            if cost == "Local" || ip.is_empty() {
                return None;
            }
            let how = if cost == "p2p" { "direct" } else { "relayed" };
            Some((
                ip.split('/').next().unwrap_or(&ip).to_string(),
                how.to_string(),
            ))
        })
        .collect()
}

pub fn up(overlay: &Overlay) -> bool {
    overlay.kind != EASYTIER
        || TcpStream::connect_timeout(
            &SocketAddr::from(([127, 0, 0, 1], overlay.socks)),
            Duration::from_millis(300),
        )
        .is_ok()
}

/// A TCP connection to an address on the overlay network.
pub fn connect(overlay: &Overlay, addr: &str, wait: Duration) -> Result<TcpStream> {
    let target = addr
        .to_socket_addrs()
        .map_err(|e| failed(format!("{addr}: {e}")))?
        .next()
        .ok_or_else(|| failed(format!("{addr}: no address")))?;
    if overlay.kind != EASYTIER {
        return TcpStream::connect_timeout(&target, wait)
            .map_err(|e| failed(format!("{addr}: {e}")));
    }
    let SocketAddr::V4(target) = target else {
        bail!("team: {addr} is not an overlay address");
    };
    let proxy = SocketAddr::from(([127, 0, 0, 1], overlay.socks));
    let mut stream = TcpStream::connect_timeout(&proxy, wait)
        .map_err(|e| failed(format!("EasyTier is not running: {e}")))?;
    stream.set_read_timeout(Some(wait)).map_err(failed)?;
    stream.set_write_timeout(Some(wait)).map_err(failed)?;
    let mut hello = [0u8; 2];
    stream.write_all(&[5, 1, 0]).map_err(failed)?;
    stream.read_exact(&mut hello).map_err(failed)?;
    if hello != [5, 0] {
        bail!("team: the overlay proxy refused");
    }
    let mut ask = vec![5, 1, 0, 1];
    ask.extend_from_slice(&target.ip().octets());
    ask.extend_from_slice(&target.port().to_be_bytes());
    stream.write_all(&ask).map_err(failed)?;
    let mut head = [0u8; 4];
    stream.read_exact(&mut head).map_err(failed)?;
    if head[1] != 0 {
        bail!("team: {addr} cannot be reached");
    }
    let rest = match head[3] {
        1 => 6,
        4 => 18,
        3 => {
            let mut n = [0u8; 1];
            stream.read_exact(&mut n).map_err(failed)?;
            usize::from(n[0]) + 2
        }
        _ => bail!("team: the overlay proxy answered oddly"),
    };
    let mut skip = vec![0u8; rest];
    stream.read_exact(&mut skip).map_err(failed)?;
    Ok(stream)
}

/// `host` or `host:port`, as the server's public endpoint.
pub fn endpoint(text: &str) -> Result<(String, u16)> {
    let text = text.trim();
    let (host, port) = match text.rsplit_once(':') {
        Some((host, port)) => (host, port.parse::<u16>().map_err(|_| failed("not a port"))?),
        None => (text, SERVER_PORT),
    };
    if host.is_empty()
        || port == 0
        || !host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
    {
        bail!("team: name the server's public address as host or host:port");
    }
    Ok((format!("{host}:{port}"), port))
}

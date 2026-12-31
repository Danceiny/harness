//! Reading the process table and redacting command arguments (#637).
//!
//! Everything here is read-only. `lsof` is asked once for all stdio descriptors and pipe/socket
//! endpoint holders; the process table is read once. The hooks never call this module.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::Path;
#[cfg(target_os = "macos")]
use std::time::Duration;

use super::types::{ProcRow, StdioInfo};
use crate::util::Result;
#[cfg(target_os = "macos")]
use crate::util::{self, HarnessError};

pub fn euid() -> u32 {
    // SAFETY: geteuid reads this process's own effective user id.
    unsafe { libc::geteuid() }
}

fn strip_path(word: &str) -> &str {
    word.rsplit('/').next().unwrap_or(word)
}

/// Parse `ps -axww -o pid=,ppid=,pgid=,uid=,stat=,lstart=,%cpu=,rss=,command=`.
///
/// `lstart` is five words (`Wed Dec 30 01:52:00 2026`); what follows RSS is the command with its
/// spaces. Only the caller's own uid is kept, and zombies are left out.
pub fn parse_ps(text: &str, my_uid: u32) -> Vec<ProcRow> {
    let mut out = Vec::new();
    for line in text.lines() {
        let t: Vec<&str> = line.split_whitespace().collect();
        if t.len() < 13 {
            continue;
        }
        let (Ok(pid), Ok(ppid), Ok(pgid), Ok(uid)) = (
            t[0].parse::<u32>(),
            t[1].parse::<u32>(),
            t[2].parse::<u32>(),
            t[3].parse::<u32>(),
        ) else {
            continue;
        };
        if uid != my_uid {
            continue;
        }
        let state = t[4].to_string();
        if state.starts_with('Z') || state.starts_with('X') {
            continue;
        }
        let started = super::analysis::norm_start(&t[5..10].join(" "));
        let cpu_percent = t[10].parse::<f64>().unwrap_or(0.0);
        let rss_kib = t[11].parse::<u64>().unwrap_or(0);
        let words: Vec<String> = t[12..].iter().map(|s| s.to_string()).collect();
        if words.is_empty() {
            continue;
        }
        let name = strip_path(&words[0]).to_string();
        out.push(ProcRow {
            pid,
            ppid,
            pgid,
            uid,
            state,
            started,
            cpu_percent: (cpu_percent * 10.0).round() / 10.0,
            rss_kib,
            name,
            command: words.join(" "),
            words,
        });
    }
    out
}

/// Read a Linux `/proc`-shaped tree (the real one, or a fixture in a test).
#[cfg(any(test, not(target_os = "macos")))]
pub fn parse_proc_root(root: &Path, my_uid: u32) -> Vec<ProcRow> {
    use std::os::unix::fs::MetadataExt;
    // SAFETY: reads a constant of the system.
    let clk = unsafe { libc::sysconf(libc::_SC_CLK_TCK) }.max(1) as f64;
    // SAFETY: reads a constant of the system.
    let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) }.max(1) as u64;
    let uptime: f64 = std::fs::read_to_string(root.join("uptime"))
        .ok()
        .and_then(|text| text.split_whitespace().next().and_then(|n| n.parse().ok()))
        .unwrap_or(0.0);
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(root) else {
        return out;
    };
    for entry in entries.flatten() {
        let Some(pid) = entry
            .file_name()
            .to_str()
            .and_then(|name| name.parse::<u32>().ok())
        else {
            continue;
        };
        let Ok(meta) = entry.metadata() else { continue };
        if meta.uid() != my_uid {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(entry.path().join("stat")) else {
            continue;
        };
        let Some(open) = text.find('(') else { continue };
        let Some(close) = text.rfind(')') else {
            continue;
        };
        let comm = text[open + 1..close].to_string();
        let fields: Vec<&str> = text[close + 2..].split_whitespace().collect();
        if fields.len() < 22 {
            continue;
        }
        let state = fields[0].to_string();
        if state == "Z" || state == "X" {
            continue;
        }
        let ppid = fields[1].parse::<u32>().unwrap_or(0);
        let pgid = fields[2].parse::<u32>().unwrap_or(0);
        let utime = fields[11].parse::<u64>().unwrap_or(0);
        let stime = fields[12].parse::<u64>().unwrap_or(0);
        let start_ticks = fields[19].parse::<u64>().unwrap_or(0);
        let rss_pages = fields[21].parse::<u64>().unwrap_or(0);
        let elapsed = (uptime - start_ticks as f64 / clk).max(0.0);
        let cpu = if elapsed > 0.0 {
            ((utime + stime) as f64 / clk) / elapsed * 100.0
        } else {
            0.0
        };
        let raw_cmdline = std::fs::read(entry.path().join("cmdline")).unwrap_or_default();
        let mut words: Vec<String> = raw_cmdline
            .split(|byte| *byte == 0)
            .filter(|part| !part.is_empty())
            .map(|part| String::from_utf8_lossy(part).into_owned())
            .collect();
        if words.is_empty() {
            words = vec![comm.clone()];
        }
        let name = strip_path(&words[0]).to_string();
        out.push(ProcRow {
            pid,
            ppid,
            pgid,
            uid: my_uid,
            state,
            started: format!("tick {start_ticks}"),
            cpu_percent: (cpu * 10.0).round() / 10.0,
            rss_kib: rss_pages.saturating_mul(page) / 1024,
            name,
            command: words.join(" "),
            words,
        });
    }
    out
}

#[cfg(target_os = "macos")]
pub fn scan_table() -> Result<Vec<ProcRow>> {
    let argv = util::strings(&[
        "ps",
        "-axww",
        "-o",
        "pid=,ppid=,pgid=,uid=,stat=,lstart=,%cpu=,rss=,command=",
    ]);
    let (code, out, err) = util::capture(
        &argv,
        Path::new("/"),
        util::patience(Duration::from_secs(5)),
        &[],
    );
    if code != 0 {
        return Err(HarnessError::new(format!(
            "cannot list the processes: {}",
            util::one_line(&err, 160)
        )));
    }
    Ok(parse_ps(&out, euid()))
}

#[cfg(not(target_os = "macos"))]
pub fn scan_table() -> Result<Vec<ProcRow>> {
    Ok(parse_proc_root(Path::new("/proc"), euid()))
}

/// Parse a macOS `KERN_PROCARGS2` buffer: argc, the exec path, padding, then argv words.
pub fn parse_procargs(data: &[u8]) -> Option<Vec<String>> {
    if data.len() < 4 {
        return None;
    }
    let argc = u32::from_ne_bytes(data[..4].try_into().ok()?) as usize;
    let rest = &data[4..];
    let first = rest.iter().position(|b| *b == 0)?;
    let mut at = first + 1;
    while at < rest.len() && rest[at] == 0 {
        at += 1;
    }
    let mut out = Vec::with_capacity(argc.min(4096));
    for _ in 0..argc {
        let rel = rest.get(at..)?.iter().position(|b| *b == 0)?;
        out.push(String::from_utf8_lossy(&rest[at..at + rel]).into_owned());
        at += rel + 1;
    }
    (!out.is_empty()).then_some(out)
}

/// The exact argv of a process where the system tells it, else `fallback`.
#[cfg(target_os = "macos")]
pub fn exact_argv(pid: u32, fallback: &[String]) -> Vec<String> {
    let mut mib = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid as libc::c_int];
    let mut size: usize = 0;
    // SAFETY: the call is told the mib length; null pointers ask for the size only.
    let asked = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            mib.len() as libc::c_uint,
            std::ptr::null_mut(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    if asked != 0 || size == 0 || size > 8 * 1024 * 1024 {
        return fallback.to_vec();
    }
    let mut buf = vec![0u8; size];
    // SAFETY: buf is writable for exactly `size` bytes reported by the first call.
    let read = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            mib.len() as libc::c_uint,
            buf.as_mut_ptr().cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    if read != 0 {
        return fallback.to_vec();
    }
    buf.truncate(size);
    parse_procargs(&buf).unwrap_or_else(|| fallback.to_vec())
}

#[cfg(not(target_os = "macos"))]
pub fn exact_argv(pid: u32, fallback: &[String]) -> Vec<String> {
    let words: Vec<String> = std::fs::read(format!("/proc/{pid}/cmdline"))
        .unwrap_or_default()
        .split(|byte| *byte == 0)
        .filter(|part| !part.is_empty())
        .map(|part| String::from_utf8_lossy(part).into_owned())
        .collect();
    if words.is_empty() {
        fallback.to_vec()
    } else {
        words
    }
}

// --- stdio ownership through lsof ------------------------------------------------------------

#[derive(Debug, Clone, Default, PartialEq)]
pub struct LsofFd {
    pub fd: u32,
    pub kind: String,
    pub own: String,
    pub peer: Option<String>,
    /// A named FIFO's path: all holders of either end show it.
    pub fifo: Option<String>,
}

/// The parts of `lsof -w -n -P -Fpftnd` this module uses: stdio descriptors (0 and 1) of each
/// process, and which pids hold each pipe/socket endpoint (`d0x...`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LsofSnapshot {
    pub stdio: HashMap<u32, Vec<LsofFd>>,
    /// (`t` type, `d` endpoint) -> pids holding that endpoint.
    pub holders: HashMap<(String, String), BTreeSet<u32>>,
    pub seen: HashSet<u32>,
}

pub fn parse_lsof(text: &str) -> LsofSnapshot {
    let mut snap = LsofSnapshot::default();
    let mut pid: Option<u32> = None;
    let mut fd: Option<u32> = None;
    let mut kind = String::new();
    let mut own = String::new();
    let mut name = String::new();
    fn flush(
        pid: Option<u32>,
        fd: Option<u32>,
        kind: &str,
        own: &str,
        name: &str,
        snap: &mut LsofSnapshot,
    ) {
        let (Some(pid), Some(fd)) = (pid, fd) else {
            return;
        };
        let shared_kind = matches!(kind, "PIPE" | "unix" | "FIFO");
        if shared_kind && own.starts_with("0x") {
            snap.holders
                .entry((kind.to_string(), own.to_string()))
                .or_default()
                .insert(pid);
        }
        if kind == "FIFO" && !name.is_empty() && !name.starts_with("->") {
            snap.holders
                .entry((kind.to_string(), name.to_string()))
                .or_default()
                .insert(pid);
        }
        if fd == 0 || fd == 1 {
            // Pipes on macOS print `->0x...`; Linux prints `->>0x...` for socketpairs and `0x...` for pipes.
            // A named FIFO prints its path for every holder of either end, so the path pairs them.
            let peer = name.strip_prefix("->").and_then(|rest| {
                let rest = rest.trim().trim_start_matches('>').trim();
                (shared_kind && rest.starts_with("0x")).then(|| rest.to_string())
            });
            let fifo = (kind == "FIFO" && !name.is_empty() && !name.starts_with("->"))
                .then(|| name.to_string());
            snap.stdio.entry(pid).or_default().push(LsofFd {
                fd,
                kind: kind.to_string(),
                own: own.to_string(),
                peer,
                fifo,
            });
        }
    }
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix('p') {
            flush(pid, fd.take(), &kind, &own, &name, &mut snap);
            kind.clear();
            own.clear();
            name.clear();
            pid = rest.trim().parse::<u32>().ok();
            if let Some(pid) = pid {
                snap.seen.insert(pid);
            }
        } else if let Some(rest) = line.strip_prefix('f') {
            flush(pid, fd.take(), &kind, &own, &name, &mut snap);
            kind.clear();
            own.clear();
            name.clear();
            fd = rest.trim().parse::<u32>().ok();
        } else if let Some(rest) = line.strip_prefix('t') {
            kind = rest.trim().to_string();
        } else if let Some(rest) = line.strip_prefix('d') {
            let value = rest.trim();
            own = if value.starts_with("0x") {
                value.to_string()
            } else {
                String::new()
            };
        } else if let Some(rest) = line.strip_prefix('n') {
            name = rest.trim().to_string();
        }
    }
    flush(pid, fd, &kind, &own, &name, &mut snap);
    snap
}

#[cfg(target_os = "macos")]
pub fn run_lsof(_table: &[ProcRow]) -> Option<LsofSnapshot> {
    let argv = util::strings(&["lsof", "-w", "-n", "-P", "-Fpftnd"]);
    // Same wait as `ps`: five seconds on a quiet machine, and `HARNESS_PATIENCE` on a busy one.
    // A shorter wait left stdio unchecked, and every orphan then read as unknown.
    let captured = util::capture_raw(
        &argv,
        Path::new("/"),
        util::patience(Duration::from_secs(5)),
        &[],
    );
    if captured.code == 127 && captured.out.is_empty() {
        return None; // lsof not installed, or did not answer
    }
    let text = String::from_utf8_lossy(&captured.out);
    if text.trim().is_empty() {
        return None;
    }
    Some(parse_lsof(&text))
}

/// On Linux `/proc` links both ends of a pipe by the same `pipe:[inode]`; socketpair ends are not
/// linked, so a socket end is reported as unproven rather than closed.
#[cfg(not(target_os = "macos"))]
pub fn run_lsof(table: &[ProcRow]) -> Option<LsofSnapshot> {
    use std::os::unix::fs::FileTypeExt;
    let mut snap = LsofSnapshot::default();
    for row in table {
        let Ok(entries) = std::fs::read_dir(format!("/proc/{}/fd", row.pid)) else {
            continue;
        };
        snap.seen.insert(row.pid);
        for entry in entries.flatten() {
            let Some(fd) = entry
                .file_name()
                .to_str()
                .and_then(|s| s.parse::<u32>().ok())
            else {
                continue;
            };
            let Ok(target) = std::fs::read_link(entry.path()) else {
                continue;
            };
            let target = target.to_string_lossy().into_owned();
            let kind = if target.starts_with("pipe:[") {
                "PIPE"
            } else if target.starts_with("socket:[") {
                "socket"
            } else if std::fs::metadata(entry.path()).is_ok_and(|meta| meta.file_type().is_fifo()) {
                "FIFO"
            } else {
                continue;
            };
            // A named FIFO shows its path for both ends, like a pipe inode: pair by that name.
            let key = target.clone();
            snap.holders
                .entry((kind.to_string(), key.clone()))
                .or_default()
                .insert(row.pid);
            if fd == 0 || fd == 1 {
                snap.stdio.entry(row.pid).or_default().push(LsofFd {
                    fd,
                    kind: kind.to_string(),
                    own: target.clone(),
                    peer: match kind {
                        "PIPE" | "FIFO" => Some(key),
                        _ => None,
                    },
                    fifo: (kind == "FIFO").then(|| target.clone()),
                });
            }
        }
    }
    Some(snap)
}

/// What the stdio descriptors say about one server, when they could be checked.
///
/// Pipes and Unix-domain sockets are both tracked (MCP clients use pipes on Linux and Unix socket
/// pairs on macOS/Node). `None` when lsof did not list the pid at all: stdio is unknown, not closed.
pub fn stdio_for(
    snap: &LsofSnapshot,
    pid: u32,
    live: &HashMap<u32, ProcRow>,
    family: &std::collections::HashSet<u32>,
) -> Option<StdioInfo> {
    if !snap.seen.contains(&pid) {
        return None;
    }
    let fds = snap.stdio.get(&pid).cloned().unwrap_or_default();
    if fds.is_empty() {
        // lsof listed the pid with no 0/1 descriptors at all: both are closed.
        return Some(StdioInfo {
            connected: false,
            proven: true,
            holders: Vec::new(),
            shared: false,
            detail: "stdio: no open standard input or output descriptors".to_string(),
        });
    }
    let describe = |fd_number: u32| -> (bool, bool, Vec<u32>, String) {
        let Some(entry) = fds.iter().find(|one| one.fd == fd_number) else {
            return (false, true, Vec::new(), "closed".to_string());
        };
        if entry.kind == "socket" {
            return (
                false,
                false,
                Vec::new(),
                "socket whose peer end Linux /proc does not link".to_string(),
            );
        }
        if !matches!(entry.kind.as_str(), "PIPE" | "unix" | "FIFO") {
            return (
                false,
                true,
                Vec::new(),
                format!(
                    "{} (not a pipe or socket)",
                    if entry.kind.is_empty() {
                        "unknown"
                    } else {
                        &entry.kind
                    }
                ),
            );
        }
        // The peer endpoint is what `lsof` prints after `->` (macOS pipes/sockets) and what
        // `/proc` records as the pipe inode (Linux, where both ends carry the same name, so the
        // Linux snapshot sets `peer` to that shared name too). A named FIFO pairs by its path.
        // No key means the other end is gone.
        let key = if entry.kind == "FIFO" {
            entry.fifo.clone().or_else(|| entry.peer.clone())
        } else {
            entry.peer.clone()
        };
        let Some(key) = key else {
            return (
                false,
                true,
                Vec::new(),
                format!("{} whose peer end is closed", entry.kind),
            );
        };
        let holders: BTreeSet<u32> = snap
            .holders
            .get(&(entry.kind.clone(), key))
            .map(|pids| {
                pids.iter()
                    .copied()
                    .filter(|holder| {
                        *holder != pid && !family.contains(holder) && live.contains_key(holder)
                    })
                    .collect()
            })
            .unwrap_or_default();
        if holders.is_empty() {
            (
                false,
                true,
                Vec::new(),
                format!("{} whose peer is held by no live process", entry.kind),
            )
        } else {
            let list: Vec<u32> = holders.iter().copied().collect();
            let detail = format!("{} held by {}", entry.kind, join_pids(&list));
            (true, true, list, detail)
        }
    };
    let (in_connected, in_proven, in_holders, in_detail) = describe(0);
    let (out_connected, out_proven, out_holders, out_detail) = describe(1);
    let mut all: BTreeSet<u32> = BTreeSet::new();
    all.extend(in_holders);
    all.extend(out_holders);
    let holders: Vec<u32> = all.into_iter().collect();
    Some(StdioInfo {
        connected: in_connected && out_connected,
        proven: in_proven && out_proven,
        shared: holders.len() > 1,
        detail: format!("stdio: stdin {in_detail}; stdout {out_detail}"),
        holders,
    })
}

pub fn join_pids(pids: &[u32]) -> String {
    pids.iter()
        .map(|pid| pid.to_string())
        .collect::<Vec<_>>()
        .join(", ")
}

// --- redaction --------------------------------------------------------------------------------

static URL_USERINFO: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();

fn redact_url_userinfo(text: &str) -> String {
    let re = URL_USERINFO.get_or_init(|| {
        regex::Regex::new(r"(?i)([a-z][a-z0-9+.-]*://[^/\s:@]*):[^@\s/]+@")
            .expect("url userinfo pattern")
    });
    re.replace_all(text, "${1}:[redacted]@").into_owned()
}

/// Whether an option or assignment name marks its value as a secret.
pub fn secret_name(name: &str) -> bool {
    let lower = name
        .trim_start_matches('-')
        .to_ascii_lowercase()
        .replace('_', "-");
    let secret = [
        "key",
        "token",
        "secret",
        "password",
        "passwd",
        "pwd",
        "auth",
        "authorization",
        "credential",
        "credentials",
        "signature",
        "cookie",
        "bearer",
        "api-key",
        "access-key",
        "private-key",
    ];
    lower.split('-').any(|part| secret.contains(&part))
}

/// `--api-key=abc` -> `--api-key=[redacted]`; `token=abc` -> `token=[redacted]`; a bare
/// `--api-key` masks the next word instead. `(text, hides_next)`.
fn mask_secret_word(word: &str) -> Option<(String, bool)> {
    if let Some((left, _)) = word.split_once('=') {
        let name = left.trim_start_matches('-');
        if secret_name(name) {
            return Some((format!("{left}=[redacted]"), false));
        }
    }
    if let Some((left, _)) = word.split_once(':') {
        if left
            .trim_start_matches('-')
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-')
            && secret_name(left)
        {
            return Some((format!("{left}:[redacted]"), false));
        }
    }
    if word.starts_with('-') && secret_name(word) {
        return Some((word.to_string(), true));
    }
    let lower = word.to_ascii_lowercase();
    if matches!(lower.as_str(), "bearer" | "basic") {
        return Some((word.to_string(), true));
    }
    None
}

/// Redact credential shapes, registered secret values, high-entropy spans and URL userinfo from one
/// piece of text, using the rules the rest of harness uses.
pub fn redact_text(text: &str) -> String {
    let (clean, _) = crate::mirror::redact("argv", text.as_bytes());
    let mut out = String::from_utf8_lossy(&clean).into_owned();
    let mut redactor = crate::secrets::Redactor::inherited();
    let mut bytes = redactor.push(out.as_bytes());
    bytes.extend(redactor.finish());
    out = String::from_utf8_lossy(&bytes).into_owned();
    let spans = crate::sensitive::spans(&out);
    for span in spans.into_iter().rev() {
        if span.end <= out.len()
            && out.is_char_boundary(span.start)
            && out.is_char_boundary(span.end)
        {
            out.replace_range(span, "[redacted]");
        }
    }
    redact_url_userinfo(&out)
}

/// Redact argv word by word. A word that names a secret option or assignment masks its value, and
/// a bare secret option masks the word after it.
pub fn redact_argv(words: &[String]) -> Vec<String> {
    let mut out = Vec::with_capacity(words.len());
    let mut hide_next = false;
    for word in words {
        if hide_next {
            out.push("[redacted]".to_string());
            hide_next = false;
            continue;
        }
        if let Some((masked, hides_next)) = mask_secret_word(word) {
            if hides_next {
                out.push(masked);
                hide_next = true;
            } else {
                out.push(redact_text(&masked));
            }
            continue;
        }
        out.push(redact_text(word));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn argv_redaction_hides_secret_options_and_shapes() {
        let words: Vec<String> = [
            "/usr/bin/kimi-cu",
            "mcp",
            "-s",
            "user",
            "--api-key=sk-ant-THIS-MUST-NEVER-PRINT-0123456789",
            "--token",
            "plain-secret-value",
            "token=abc123",
            "ghp_ExampleTokenValue0123456789abcd",
            "https://user:pw@example.invalid/mcp?next=1",
            "--mode",
            "stdio",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let shown = redact_argv(&words);
        let joined = shown.join(" ");
        assert!(!joined.contains("THIS-MUST-NEVER-PRINT"), "{joined}");
        assert!(!joined.contains("plain-secret-value"), "{joined}");
        assert!(!joined.contains("abc123"), "{joined}");
        assert!(!joined.contains("ghp_ExampleTokenValue"), "{joined}");
        assert!(!joined.contains("user:pw@"), "{joined}");
        assert!(shown.iter().any(|word| word.contains("kimi-cu")));
        assert!(shown.contains(&"stdio".to_string()));
        assert!(joined.contains("--api-key=[redacted]"), "{joined}");
    }
}

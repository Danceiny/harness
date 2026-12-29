//! Which process started this one.
//!
//! A terminal is how harness tells that a human is answering. A terminal is also
//! something an agent can make for itself (`script`, `expect`, a pty opened from a
//! program). So the hooks note which process runs the agent, and a command only
//! the human may run refuses when that process is among its ancestors: a terminal
//! the agent made is not the human's terminal.
//!
//! Everything here only reads the process table, and answers "unknown" (an empty
//! list, `None`) rather than raising when it cannot.
use std::ffi::OsString;
use std::io::Read;
#[cfg(test)]
use std::path::Path;
use std::path::PathBuf;
use std::process::{Command, Stdio};
#[cfg(test)]
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// How deep the ancestry walk goes before it gives up on a table that never ends.
pub const MAX_DEPTH: usize = 25;
/// All Linux keeps of a process name.
pub const COMM_LENGTH: usize = 15;

/// Where Linux describes its processes.
const PROC: &str = "/proc";

// Between a hook and the agent tool that ran it there is at most a shell or a wrapper.
const SHELLS: [&str; 21] = [
    "sh", "bash", "zsh", "dash", "ash", "fish", "ksh", "mksh", "tcsh", "csh", "env", "nice",
    "timeout", "gtimeout", "time", "stdbuf", "nohup", "setsid", "sudo", "doas", "busybox",
];

// Processes a human's own shell hangs under as well. One of these is never taken for an agent tool:
// doing so would lock the human out of their own terminal.
const HOSTS: [&str; 46] = [
    "launchd",
    "systemd",
    "init",
    "login",
    "sshd",
    "sshd-session",
    "mosh-server",
    "terminal",
    "iterm2",
    "itermserver",
    "tmux",
    "screen",
    "zellij",
    "alacritty",
    "kitty",
    "wezterm",
    "wezterm-gui",
    "ghostty",
    "konsole",
    "xterm",
    "gnome-terminal",
    "gnome-terminal-server",
    "hyper",
    "warp",
    "tabby",
    "cron",
    "crond",
    "atd",
    "supervisord",
    "containerd-shim",
    "containerd-shim-runc-v2",
    "dockerd",
    "docker",
    "docker-init",
    "runc",
    "tini",
    "dumb-init",
    "s6-svscan",
    "zed",
    "code",
    "code helper",
    "electron",
    "explorer",
    "wininit",
    "kernel_task",
    "su",
];

/// Tests point the `/proc` reader at a directory of laid-out records; `None` is Linux's own.
#[cfg(test)]
static PROC_ROOT: Mutex<Option<PathBuf>> = Mutex::new(None);

#[cfg(test)]
pub fn set_proc_root(root: Option<&Path>) {
    let mut held = PROC_ROOT
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    *held = root.map(Path::to_path_buf);
}

fn proc_root() -> PathBuf {
    #[cfg(test)]
    if let Some(root) = PROC_ROOT
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone()
    {
        return root;
    }
    PathBuf::from(PROC)
}

/// `-zsh` and `/bin/zsh` are `zsh`; `tmux: server` is `tmux`.
fn name(command: &str) -> String {
    let trimmed = command.trim();
    let base = match trimmed.rsplit_once('/') {
        Some((_before, after)) => after,
        None => trimmed,
    };
    let base = if base.is_empty() { trimmed } else { base };
    base.trim_start_matches('-')
        .split(':')
        .next()
        .unwrap_or_default()
        .trim()
        .to_string()
}

/// `(state, parent pid, start time, name)` as Linux's /proc records them, or None where it does not.
pub fn proc_stat(pid: u32) -> Option<(String, i32, String, String)> {
    let text = std::fs::read_to_string(proc_root().join(pid.to_string()).join("stat")).ok()?;
    let open = text.find('(')?;
    let close = text.rfind(')')?;
    // The name may hold spaces and brackets; from the third field on: state, parent, ...
    let name = text[open + 1..close].to_string();
    let fields: Vec<&str> = text[close + 2..].split_whitespace().collect();
    Some((
        fields.first()?.to_string(),
        fields.get(1)?.parse().ok()?,
        fields.get(19)?.to_string(),
        name,
    ))
}

/// The processor time a process has used so far, in clock ticks, from Linux's /proc.
pub fn proc_ticks(pid: u32) -> Option<u64> {
    let text = std::fs::read_to_string(proc_root().join(pid.to_string()).join("stat")).ok()?;
    let fields: Vec<&str> = text[text.rfind(')')? + 1..].split_whitespace().collect();
    Some(fields.get(11)?.parse::<u64>().ok()? + fields.get(12)?.parse::<u64>().ok()?)
}

/// A shell, or a program that only starts another one.
pub fn is_shell(command: &str) -> bool {
    SHELLS.contains(&name(command).to_lowercase().as_str())
}

/// (parent pid, start time, name) from Linux's /proc, or None.
fn from_proc(pid: u32) -> Option<(u32, String, String)> {
    proc_stat(pid)
        .map(|(_state, parent, started, comm)| (parent.max(0) as u32, started, name(&comm)))
}

/// `str.split(None, max)`: whitespace runs, at most `max` splits, the last part keeping its inner spaces.
fn split_words_max(text: &str, max: usize) -> Vec<&str> {
    let mut parts: Vec<&str> = Vec::new();
    let mut rest = text;
    while parts.len() < max {
        rest = rest.trim_start();
        if rest.is_empty() {
            break;
        }
        match rest.find(char::is_whitespace) {
            Some(at) => {
                parts.push(&rest[..at]);
                rest = &rest[at..];
            }
            None => {
                parts.push(rest);
                rest = "";
            }
        }
    }
    if !rest.is_empty() {
        parts.push(rest.trim_start());
    }
    parts
}

/// Run `ps` once, or None when it could not be asked, or did not answer, within `timeout`.
///
/// `scrub_env` gives it nothing but PATH and LC_ALL, the way the Python's reading was run: a slim
/// container has no `ps`, and nothing of ours must matter to it.
fn run_ps(args: &[&str], timeout: Duration, scrub_env: bool) -> Option<(i32, Vec<u8>)> {
    let mut command = Command::new("ps");
    command
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(Stdio::piped());
    if scrub_env {
        command.env_clear();
        command.env(
            "PATH",
            std::env::var_os("PATH")
                .filter(|path| !path.is_empty())
                .unwrap_or_else(|| OsString::from("/usr/bin:/bin")),
        );
        command.env("LC_ALL", "C");
    }
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(_) => return None,
    };
    let until = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if Instant::now() < until => std::thread::sleep(Duration::from_millis(10)),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
            Err(_) => break None,
        }
    };
    let mut out = Vec::new();
    if let Some(mut pipe) = child.stdout.take() {
        let _ = pipe.read_to_end(&mut out);
    }
    Some((status?.code().unwrap_or(-1), out))
}

/// (parent pid, start time, name) from `ps`, or None.
fn from_ps(pid: u32) -> Option<(u32, String, String)> {
    let (code, out) = run_ps(
        &["-o", "ppid=,lstart=,comm=", "-p", &pid.to_string()],
        crate::util::patience(Duration::from_secs(5)),
        true,
    )?;
    let text = String::from_utf8_lossy(&out).trim().to_string();
    let words = split_words_max(&text, 6);
    if code != 0 || words.len() < 7 {
        // ppid, five words of time, the command
        return None;
    }
    Some((
        words[0].parse().ok()?,
        words[1..6].join(" "),
        name(words[6]),
    ))
}

/// (parent pid, start time, name) of a live process, or None when that cannot be told.
pub fn describe(pid: u32) -> Option<(u32, String, String)> {
    if pid == 0 {
        return None;
    }
    from_proc(pid).or_else(|| from_ps(pid))
}

/// Why a walk up the process tree stopped. Only `Top` is an answer. The other two say the tree
/// above was not seen whole, and whoever decides from it who is speaking must not take what was
/// not seen for a human's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stop {
    /// The system itself: a parent of 0, or a process the walk has already met.
    Top,
    /// `MAX_DEPTH` processes up, with no end in sight.
    Depth,
    /// This process could not be described: the table could not be read, or the process left.
    Unread(u32),
}

/// The processes above `pid` (default: this one), nearest first — and what stopped the walk.
pub fn walk(
    pid: Option<u32>,
    lookup: impl Fn(u32) -> Option<(u32, String, String)>,
) -> (Vec<(u32, String, String)>, Stop) {
    let mut out: Vec<(u32, String, String)> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut looking_up = pid.unwrap_or_else(std::process::id);
    loop {
        if out.len() >= MAX_DEPTH {
            return (out, Stop::Depth);
        }
        let Some(found) = lookup(looking_up) else {
            return (out, Stop::Unread(looking_up));
        };
        let parent = found.0;
        if parent == 0 || seen.contains(&parent) {
            return (out, Stop::Top);
        }
        seen.insert(parent);
        // The tuple names the parent: its own start time and name, not the child's.
        let Some(above) = lookup(parent) else {
            return (out, Stop::Unread(parent));
        };
        out.push((parent, above.1, above.2));
        looking_up = parent;
    }
}

/// The processes above `pid` (default: this one), nearest first.
pub fn ancestors(
    pid: Option<u32>,
    lookup: impl Fn(u32) -> Option<(u32, String, String)>,
) -> Vec<(u32, String, String)> {
    walk(pid, lookup).0
}

/// A terminal, a multiplexer or the system; `name` arrives lower case.
/// `gnome-terminal-` is `gnome-terminal-server` as Linux keeps it.
fn is_host(name: &str) -> bool {
    HOSTS.contains(&name)
        || HOSTS
            .iter()
            .any(|host| name.starts_with(&format!("{} ", host)))
        || (name.chars().count() == COMM_LENGTH && HOSTS.iter().any(|host| host.starts_with(name)))
}

/// The agent tool that ran this hook: (pid, start time, name), or None.
///
/// The nearest ancestor that is not a shell. None when that is a terminal, a
/// multiplexer or the system itself — a human ran the hook by hand.
pub fn runner(
    pid: Option<u32>,
    lookup: impl Fn(u32) -> Option<(u32, String, String)>,
) -> Option<(u32, String, String)> {
    for candidate in ancestors(pid, lookup) {
        let name = name(&candidate.2).to_lowercase();
        if SHELLS.contains(&name.as_str()) {
            continue;
        }
        if candidate.0 <= 1 || is_host(&name) {
            return None;
        }
        return Some(candidate);
    }
    None
}

/// Is `pid` on the process table right now (zombies included: signal 0 cannot tell)?
pub fn alive(pid: u32) -> bool {
    // SAFETY: signal 0 only asks whether the pid could be signalled.
    let asked = unsafe { libc::kill(pid as libc::pid_t, 0) };
    asked == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util;
    use std::collections::HashMap;

    type Table = HashMap<u32, (u32, String, String)>;

    fn table(entries: &[(u32, u32, &str, &str)]) -> impl Fn(u32) -> Option<(u32, String, String)> {
        let mapped: Table = entries
            .iter()
            .map(|(pid, parent, started, name)| {
                (*pid, (*parent, started.to_string(), name.to_string()))
            })
            .collect();
        move |pid| mapped.get(&pid).cloned()
    }

    #[test]
    fn ancestors_are_listed_nearest_first() {
        let lookup = table(&[
            (1, 0, "t0", "launchd"),
            (100, 1, "t1", "Terminal"),
            (200, 100, "t2", "zsh"),
            (300, 200, "t3", "claude"),
            (400, 300, "t4", "sh"),
            (500, 400, "t5", "python3.12"),
            (600, 300, "t6", "zsh"),
            (700, 600, "t7", "script"),
            (800, 700, "t8", "python3.12"),
            (900, 100, "t9", "zsh"),
            (950, 900, "t10", "python3.12"),
        ]);
        let got = ancestors(Some(800), &lookup);
        assert_eq!(
            got.iter().map(|entry| entry.0).collect::<Vec<_>>(),
            vec![700, 600, 300, 200, 100, 1]
        );
        assert_eq!(got[2], (300, "t3".to_string(), "claude".to_string()));
        assert!(ancestors(Some(1), &lookup).is_empty());
        assert!(
            ancestors(Some(4242), &lookup).is_empty(),
            "an unknown process has no known ancestors"
        );
    }

    #[test]
    fn a_walk_says_what_stopped_it() {
        let whole = table(&[
            (1, 0, "t0", "launchd"),
            (10, 1, "t1", "Terminal"),
            (20, 10, "t2", "zsh"),
            (30, 20, "t3", "python3"),
        ]);
        let above = vec![
            (20, "t2".to_string(), "zsh".to_string()),
            (10, "t1".to_string(), "Terminal".to_string()),
            (1, "t0".to_string(), "launchd".to_string()),
        ];
        assert_eq!(walk(Some(30), &whole), (above, Stop::Top));
        // The process itself would not answer.
        assert_eq!(walk(Some(31), &whole), (Vec::new(), Stop::Unread(31)));
        // Its parent left between two reads: what is above it was not seen.
        let orphaned = table(&[
            (1, 0, "t0", "launchd"),
            (10, 1, "t1", "Terminal"),
            (30, 20, "t3", "python3"),
        ]);
        assert_eq!(walk(Some(30), &orphaned), (Vec::new(), Stop::Unread(20)));
        // Deeper than anyone reads.
        let endless: Vec<(u32, u32, &str, &str)> =
            (2..500).map(|pid| (pid, pid + 1, "t", "p")).collect();
        let (above, stop) = walk(Some(2), &table(&endless));
        assert_eq!((above.len(), stop), (MAX_DEPTH, Stop::Depth));
        let looped = table(&[(1, 2, "a", "x"), (2, 1, "b", "y")]);
        assert_eq!(walk(Some(1), &looped).1, Stop::Top);
    }

    #[test]
    fn the_agent_tool_is_the_nearest_ancestor_that_is_not_a_shell() {
        let lookup = table(&[
            (1, 0, "t0", "launchd"),
            (100, 1, "t1", "Terminal"),
            (200, 100, "t2", "zsh"),
            (300, 200, "t3", "claude"),
            (400, 300, "t4", "sh"),
            (500, 400, "t5", "python3.12"),
        ]);
        assert_eq!(
            runner(Some(500), &lookup),
            Some((300, "t3".to_string(), "claude".to_string()))
        );
    }

    #[test]
    fn a_hook_run_by_hand_names_nobody() {
        // Taking the terminal itself for an agent would lock the human out of every tab.
        let lookup = table(&[
            (1, 0, "t0", "launchd"),
            (100, 1, "t1", "Terminal"),
            (900, 100, "t9", "zsh"),
            (950, 900, "t10", "python3.12"),
        ]);
        assert_eq!(runner(Some(950), &lookup), None);
        let by_ssh = table(&[
            (1, 0, "a", "systemd"),
            (10, 1, "b", "sshd-session"),
            (20, 10, "c", "-bash"),
            (30, 20, "d", "python3"),
        ]);
        assert_eq!(runner(Some(30), &by_ssh), None);
        let in_tmux = table(&[
            (1, 0, "a", "launchd"),
            (10, 1, "b", "tmux"),
            (20, 10, "c", "fish"),
            (30, 20, "d", "python3"),
        ]);
        assert_eq!(runner(Some(30), &in_tmux), None);
        let orphan = table(&[(30, 1, "d", "python3"), (1, 0, "a", "init")]);
        assert_eq!(runner(Some(30), &orphan), None);
    }

    #[test]
    fn a_terminal_whose_name_linux_cut_short_is_still_a_terminal() {
        // Linux keeps fifteen characters of a process name: `gnome-terminal-server` reads `gnome-terminal-`.
        let gnome = table(&[
            (1, 0, "a", "systemd"),
            (10, 1, "b", "gnome-terminal-"),
            (20, 10, "c", "bash"),
            (30, 20, "d", "python3"),
        ]);
        assert_eq!(runner(Some(30), &gnome), None);
        let shim = table(&[
            (1, 0, "a", "systemd"),
            (10, 1, "b", "containerd-shim"),
            (20, 10, "c", "sh"),
            (30, 20, "d", "python3"),
        ]);
        assert_eq!(runner(Some(30), &shim), None);
    }

    #[test]
    fn an_agent_tool_with_a_fifteen_character_name_is_still_an_agent_tool() {
        let tool = table(&[
            (1, 0, "a", "systemd"),
            (5, 1, "b", "sshd"),
            (10, 5, "c", "my-agent-tool-x"),
            (20, 10, "d", "sh"),
            (30, 20, "e", "python3"),
        ]);
        assert_eq!(
            runner(Some(30), &tool),
            Some((10, "c".to_string(), "my-agent-tool-x".to_string()))
        );
        let short = table(&[
            (1, 0, "a", "systemd"),
            (5, 1, "b", "sshd"),
            (10, 5, "c", "gnome"),
            (20, 10, "d", "python3"),
        ]);
        assert_eq!(
            runner(Some(20), &short),
            Some((10, "c".to_string(), "gnome".to_string())),
            "only a name of full length was cut"
        );
    }

    #[test]
    fn a_table_that_loops_or_never_ends_is_walked_once() {
        let looped = table(&[(1, 2, "a", "x"), (2, 1, "b", "y")]);
        assert!(ancestors(Some(1), &looped).len() <= 2);
        let endless: Vec<(u32, u32, &str, &str)> =
            (2..500).map(|pid| (pid, pid + 1, "t", "p")).collect();
        assert_eq!(ancestors(Some(2), &table(&endless)).len(), MAX_DEPTH);
    }

    #[test]
    fn names_are_read_the_way_ps_prints_them() {
        for (written, want) in [
            ("-zsh", "zsh"),
            ("/bin/zsh", "zsh"),
            ("tmux: server", "tmux"),
            ("claude", "claude"),
            ("/Applications/Claude.app/Contents/MacOS/Claude", "Claude"),
        ] {
            assert_eq!(name(written), want, "{}", written);
        }
    }

    #[test]
    fn this_process_can_be_described() {
        let _serial = crate::testutil::Env::none();
        let mine = match describe(std::process::id()) {
            Some(mine) => mine,
            None => return, // neither /proc nor ps describes a process here
        };
        // SAFETY: getppid takes no arguments and cannot fail.
        let parent = unsafe { libc::getppid() };
        assert_eq!(mine.0 as libc::pid_t, parent);
        assert!(
            !mine.1.is_empty(),
            "a start time tells this process from a later one with the same number"
        );
        assert_eq!(
            describe(std::process::id()),
            Some(mine),
            "and it reads the same twice"
        );
        assert!(!ancestors(None, describe).is_empty());
        assert_eq!(
            walk(None, describe).1,
            Stop::Top,
            "from a live process the walk reads its way to the system"
        );
        assert_eq!(describe(0), None);
        assert!(alive(std::process::id()));
        assert!(
            !alive(2_000_000_000),
            "far above every pid_max, nothing is there"
        );
    }

    /// A directory of /proc records laid out as proc(5) says, read instead of the real one.
    struct FakeProc(util::TempDir);

    impl FakeProc {
        fn new() -> Self {
            let dir = util::TempDir::new("harness-proc-").expect("a scratch directory");
            set_proc_root(Some(dir.path()));
            Self(dir)
        }

        fn record(&self, pid: u32, text: &str) {
            std::fs::create_dir_all(self.0.path().join(pid.to_string())).unwrap();
            std::fs::write(self.0.path().join(pid.to_string()).join("stat"), text).unwrap();
        }

        fn process(&self, pid: u32, name: &str, parent: u32, state: &str, started: u64) {
            self.record(
                pid,
                &format!(
                    "{} ({}) {} {} {} {} {}\n",
                    pid,
                    name,
                    state,
                    parent,
                    vec!["0"; 17].join(" "),
                    started,
                    vec!["0"; 30].join(" ")
                ),
            );
        }
    }

    impl Drop for FakeProc {
        fn drop(&mut self) {
            set_proc_root(None);
        }
    }

    #[test]
    fn a_record_is_read_the_way_proc_lays_it_out() {
        let _serial = crate::testutil::Env::none();
        let proc = FakeProc::new();
        proc.record(
            4218,
            "4218 (bash) S 4214 4218 4218 34817 4250 4194304 2578 12187 0 3 6 2 22 14 20 0 1 0 1047923 11517952 \
             1407 18446744073709551615 1 1 0 0 0 0 65536 3670020 1266777851 0 0 0 17 2 0 0 0 0 0 0 0 0 0 0 0 0 0\n",
        );
        assert_eq!(
            proc_stat(4218),
            Some((
                "S".to_string(),
                4214,
                "1047923".to_string(),
                "bash".to_string()
            ))
        );
        assert_eq!(
            describe(4218),
            Some((4214, "1047923".to_string(), "bash".to_string()))
        );
    }

    #[test]
    fn a_name_with_spaces_and_brackets_is_read_whole() {
        let _serial = crate::testutil::Env::none();
        let proc = FakeProc::new();
        proc.process(11, "tmux: server", 1, "S", 5);
        proc.process(12, "Web Content (x)", 11, "R", 6);
        assert_eq!(
            proc_stat(11),
            Some((
                "S".to_string(),
                1,
                "5".to_string(),
                "tmux: server".to_string()
            ))
        );
        assert_eq!(describe(11), Some((1, "5".to_string(), "tmux".to_string())));
        assert_eq!(
            proc_stat(12),
            Some((
                "R".to_string(),
                11,
                "6".to_string(),
                "Web Content (x)".to_string()
            ))
        );
    }

    #[test]
    fn a_missing_or_torn_record_is_unknown_not_an_error() {
        let _serial = crate::testutil::Env::none();
        let proc = FakeProc::new();
        assert_eq!(proc_stat(4242), None);
        let torn = format!("24 (x) S one {} ", "0 ".repeat(40));
        for (pid, text) in [
            (21, ""),
            (22, "garbage"),
            (23, "23 (x) S 1 2 3\n"),
            (24, torn.as_str()),
        ] {
            proc.record(pid, text);
            assert_eq!(proc_stat(pid), None, "{}", text);
        }
    }

    #[test]
    fn the_agent_tool_is_found_through_proc() {
        let _serial = crate::testutil::Env::none();
        let proc = FakeProc::new();
        for (pid, name, parent) in [
            (1u32, "systemd", 0u32),
            (100, "sshd", 1),
            (200, "bash", 100),
            (300, "claude", 200),
            (400, "sh", 300),
            (500, "python3", 400),
        ] {
            proc.process(pid, name, parent, "S", pid as u64 * 7);
        }
        assert_eq!(
            runner(Some(500), describe),
            Some((300, "2100".to_string(), "claude".to_string()))
        );
        assert_eq!(
            ancestors(Some(500), describe)
                .iter()
                .map(|entry| entry.0)
                .collect::<Vec<_>>(),
            vec![400, 300, 200, 100, 1]
        );
        assert_eq!(
            runner(Some(200), describe),
            None,
            "typed by the human over ssh"
        );
    }
}

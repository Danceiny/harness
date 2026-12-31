//! What a session leaves running, through the real binary: registered by the hook of the command that
//! started it, and given back by the process a later hook starts.
//!
//! Linux only: macOS hides the environment of the programs it ships, `sleep` among them, and that is what
//! ties a process to its session.
#![cfg(target_os = "linux")]
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use harness::util::HANGS;

const HARNESS: &str = env!("CARGO_BIN_EXE_harness");

/// An agent tool as harness sees one: a process that is no shell, above the hooks and the commands. It
/// runs one script and ends.
fn agent(dir: &Path, script: &str) -> Output {
    let program = dir.join("agent");
    if !program.exists() {
        std::os::unix::fs::symlink("/bin/sh", &program).unwrap(); // a copy may still be open for writing elsewhere
    }
    let mut command = Command::new(program);
    command
        .args(["-c", script])
        .current_dir(dir.join("repo"))
        .env_clear()
        .env("HARNESS_PATIENCE", "600")
        .env("HARNESS_HOOK_TIMEOUT", "600")
        .env("PATH", std::env::var("PATH").unwrap())
        .env("HOME", dir.join("user"))
        .env("HARNESS_HOME", dir.join("home"))
        .env("HARNESS", HARNESS)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .stdin(Stdio::null());
    let out = command.output().unwrap();
    assert!(
        out.status.success(),
        "{script}\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    out
}

fn hook(event: &str, session: &str, more: &str) -> String {
    format!(
        "printf '%s' '{{\"session_id\":\"{session}\",\"cwd\":\"'\"$PWD\"'\"{more}}}' | \"$HARNESS\" hook {event} --agent claude; "
    )
}

fn world(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("harness-reclaim-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("repo")).unwrap();
    std::fs::create_dir_all(dir.join("user")).unwrap();
    agent(
        &dir,
        "git init -q -b main; git config user.email a@example.invalid; git config user.name t; \
         \"$HARNESS\" setup --name ada >/dev/null; \"$HARNESS\" init --verify true --id demo >/dev/null; \
         git add -A; git commit -q -m start",
    );
    dir
}

/// The hook before a command (its answer goes nowhere), or the one after it.
fn call(event: &str, session: &str, command: &str) -> String {
    let more = format!(",\"tool_name\":\"Bash\",\"tool_input\":{{\"command\":\"{command}\"}},\"tool_response\":{{\"stdout\":\"\"}}");
    hook(event, session, &more)
}

/// A server left behind, with a worktree beside it, and the hooks that see the command begin and return.
fn leaves_things(session: &str) -> String {
    let command = "nohup sleep 300 & git worktree add -b side ../side";
    hook("session-start", session, "")
        + &call("pre-tool", session, command)
        + &format!(
            "HARNESS_SESSION={session} sh -c 'nohup sleep 300 >/dev/null 2>&1 & echo $! >../pid; \
             git worktree add -q -b side ../side'; sleep 0.3; "
        )
        + &call("post-tool", session, command)
}

fn running(dir: &Path) -> bool {
    let pid = std::fs::read_to_string(dir.join("pid")).unwrap();
    std::fs::read_to_string(format!("/proc/{}/stat", pid.trim()))
        .is_ok_and(|stat| !stat.contains(") Z "))
}

fn given_back(dir: &Path) -> bool {
    let until = Instant::now() + HANGS;
    while Instant::now() < until {
        if !running(dir) && !dir.join("side").exists() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    false
}

/// The process that gives things back works in the background and may still be writing down what it did.
fn clear(dir: &Path) {
    let until = Instant::now() + HANGS;
    while let Err(error) = std::fs::remove_dir_all(dir) {
        assert!(Instant::now() < until, "{}: {error}", dir.display());
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn what_a_session_started_is_given_back_when_it_ends() {
    let dir = world("end");
    let out = agent(
        &dir,
        &(leaves_things("S1")
            + "\"$HARNESS\" lease list; "
            + &hook("session-end", "S1", ",\"reason\":\"exit\"")),
    );
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(
        said.contains("Registered: process") && said.contains("registered by a hook (sleep)"),
        "{said}"
    );
    assert!(given_back(&dir), "{said}");
    clear(&dir);
}

#[test]
fn what_a_crashed_session_started_is_given_back_at_the_next_hook() {
    let dir = world("crash");
    agent(&dir, &leaves_things("S1"));
    assert!(
        running(&dir) && dir.join("side").is_dir(),
        "nothing told harness that the session is over"
    );
    agent(&dir, &hook("session-start", "S2", ""));
    assert!(given_back(&dir));
    clear(&dir);
}

#[test]
fn the_switch_in_the_configuration_leaves_everything_to_the_human() {
    let dir = world("off");
    agent(&dir, "\"$HARNESS\" doctor >/dev/null; printf '\\n[resources]\\nauto_reclaim = false\\ndisk_percent = 0\\n' >> ../home/engineers/default/engineer.toml");
    agent(
        &dir,
        &(leaves_things("S1")
            + &hook("session-end", "S1", ",\"reason\":\"exit\"")
            + "\"$HARNESS\" gc --auto"),
    );
    assert!(running(&dir) && dir.join("side").is_dir());
    let out = agent(&dir, "\"$HARNESS\" gc");
    assert!(given_back(&dir), "{}", String::from_utf8_lossy(&out.stdout));
    clear(&dir);
}

/// `docker compose up -d` prints no ids: compose is asked which containers the project has, and the engine
/// when and where each was made. Only the one made while the command ran, in its directory, is taken.
#[test]
fn what_compose_started_in_a_session_is_given_back_and_what_was_there_before_stays() {
    let dir = world("compose");
    let bin = dir.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let (new, old) = ("a".repeat(64), "b".repeat(64));
    // A docker that knows one project of two containers, in the repository, and writes down what it removes.
    let docker = format!(
        "#!/bin/sh\n\
         case \"$1 $2\" in\n\
         'compose ps') printf '%s\\n%s\\n' {new} {old} ;;\n\
         inspect*) printf '%s %s %s\\n' {new} \"$(date -u +%Y-%m-%dT%H:%M:%S.000000000Z)\" \"$PWD\"; \
                   printf '%s %s %s\\n' {old} 2020-01-01T00:00:00.000000000Z \"$PWD\" ;;\n\
         'rm -f') echo \"$3\" >> \"$(dirname \"$0\")/removed\" ;;\n\
         esac\n"
    );
    std::fs::write(bin.join("docker"), docker).unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(bin.join("docker"), std::fs::Permissions::from_mode(0o755)).unwrap();
    let command = "docker compose up -d";
    let script = format!("export PATH=\"{}:$PATH\"; ", bin.display())
        + &hook("session-start", "S1", "")
        + &call("pre-tool", "S1", command)
        + "sleep 1; " // this engine tells the time to the second
        + &call("post-tool", "S1", command)
        + &hook("session-end", "S1", ",\"reason\":\"exit\"");
    let out = agent(&dir, &script);
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(
        said.contains(&format!("container {}", &new[..12])),
        "{said}"
    );
    assert!(
        said.contains(
            "whether the 1 other container(s) of that compose project are this session's"
        ),
        "{said}"
    );
    let until = Instant::now() + HANGS;
    while !bin.join("removed").exists() && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(50));
    }
    std::thread::sleep(Duration::from_millis(300));
    let removed = std::fs::read_to_string(bin.join("removed")).unwrap_or_default();
    assert_eq!(removed.trim(), new, "{said}");
    clear(&dir);
}

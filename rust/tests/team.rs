//! A small team's network through the real binary: a server and members, each in a home of its own.
#![cfg(unix)]
use std::fs::File;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::fd::FromRawFd;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use harness::team::{self, features, node, Envelope, State};
use harness::util::HANGS;
use serde_json::{json, Value};

struct World(PathBuf);

impl World {
    fn new(name: &str) -> World {
        let at = std::env::temp_dir().join(format!("harness-team-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&at);
        std::fs::create_dir_all(&at).unwrap();
        World(at)
    }

    fn machine(&self, name: &str) -> Machine {
        let at = self.0.join(name);
        std::fs::create_dir_all(at.join("repo")).unwrap();
        let machine = Machine { at, listener: None };
        machine.git(&["init", "-q", "-b", "main"]);
        machine.run(&["setup", "--name", name]);
        machine.run(&["init", "--verify", "true", "--id", "demo"]);
        machine.git(&["add", "-A"]);
        machine.git(&["commit", "-q", "-m", "x"]);
        machine
    }
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct Machine {
    at: PathBuf,
    listener: Option<Child>,
}

impl Drop for Machine {
    fn drop(&mut self) {
        self.stop();
    }
}

fn port() -> u16 {
    TcpListener::bind(("127.0.0.1", 0))
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

fn until(what: &str, mut done: impl FnMut() -> bool) {
    let end = Instant::now() + HANGS;
    while !done() {
        assert!(Instant::now() < end, "waited for {what}");
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// [`until`], saying what it last saw when it gives up. A wait that only says it waited leaves nothing to
/// diagnose: by the time anyone reads the failure the state it was watching is gone with the sandbox.
fn until_seen<T: std::fmt::Debug>(
    what: &str,
    mut look: impl FnMut() -> T,
    done: impl Fn(&T) -> bool,
) {
    let end = Instant::now() + HANGS;
    loop {
        let seen = look();
        if done(&seen) {
            return;
        }
        assert!(
            Instant::now() < end,
            "waited for {what}. last saw: {seen:?}"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn invitation(said: &str) -> String {
    said.split_whitespace()
        .find(|word| word.starts_with("harness-team:"))
        .unwrap_or_else(|| panic!("no invitation in {said}"))
        .to_string()
}

fn word(said: &str, start: &str) -> String {
    said.split(|c: char| !c.is_ascii_alphanumeric() && c != '-')
        .find(|word| word.starts_with(start))
        .unwrap()
        .to_string()
}

impl Machine {
    fn repo(&self) -> PathBuf {
        self.at.join("repo")
    }

    fn home(&self) -> PathBuf {
        self.at.join("home/engineers/default")
    }

    fn git(&self, args: &[&str]) {
        let done = Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
            .args(args)
            .current_dir(self.repo())
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .status()
            .unwrap();
        assert!(done.success(), "{args:?}");
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_harness"));
        command
            .args(args)
            .current_dir(self.repo())
            .env_clear()
            .env("HARNESS_PATIENCE", "600")
            .env("HARNESS_HOOK_TIMEOUT", "600")
            .env("PATH", std::env::var("PATH").unwrap())
            .env("HOME", self.at.join("user"))
            .env("HARNESS_HOME", self.at.join("home"))
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("HARNESS_TEAM_EVERY_MS", "200")
            .stdin(Stdio::null());
        command
    }

    fn told(&self, args: &[&str]) -> (String, Option<i32>) {
        let out = self.command(args).env("CLAUDECODE", "1").output().unwrap();
        (
            format!(
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            ),
            out.status.code(),
        )
    }

    fn run(&self, args: &[&str]) -> String {
        let (said, code) = self.told(args);
        assert_eq!(code, Some(0), "{args:?}\n{said}");
        said
    }

    /// As the human, at a terminal of their own, answering yes.
    fn human(&self, args: &[&str]) -> (String, Option<i32>) {
        let (mut master, mut slave) = (0, 0);
        // SAFETY: both descriptors are written by openpty and owned here.
        let opened = unsafe {
            libc::openpty(
                &mut master,
                &mut slave,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        };
        assert_eq!(opened, 0);
        let mut master = unsafe { File::from_raw_fd(master) };
        let slave = unsafe { File::from_raw_fd(slave) };
        master.write_all(b"y\n").unwrap();
        let out = self
            .command(args)
            .stdin(Stdio::from(slave))
            .output()
            .unwrap();
        drop(master);
        (
            format!(
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            ),
            out.status.code(),
        )
    }

    fn does(&self, args: &[&str]) -> String {
        let (said, code) = self.human(args);
        assert_eq!(code, Some(0), "{args:?}\n{said}");
        said
    }

    fn listen(&mut self) {
        let port = match State::load(&self.home()) {
            Ok(state) => state.port,
            Err(_) => team::hub::Hub::load(&self.home()).unwrap().port,
        };
        let log = File::create(self.at.join("listener.log")).unwrap();
        let child = self
            .command(&["peer", "serve"])
            .stdout(log.try_clone().unwrap())
            .stderr(log)
            .spawn()
            .unwrap();
        self.listener = Some(child);
        until("the listener", || {
            TcpStream::connect(("127.0.0.1", port)).is_ok()
        });
    }

    fn stop(&mut self) {
        if let Some(mut child) = self.listener.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    fn sync(&self) -> String {
        self.run(&["team", "sync"])
    }

    fn task(&self, title: &str) -> String {
        word(
            &self.run(&["task", "new", title, "--check", "ok :: true", "--due", "2h"]),
            "T-",
        )
    }

    fn ask(&self, what: &str) -> String {
        let said = self.run(&["ask", "add", what, "--who", "bob"]);
        said.split("Written as draft ")
            .nth(1)
            .unwrap()
            .split(':')
            .next()
            .unwrap()
            .to_string()
    }

    fn mailbox(&self) -> String {
        std::fs::read_to_string(self.home().join("inbox/peer.jsonl")).unwrap_or_default()
    }

    fn name(&self) -> String {
        State::load(&self.home()).unwrap().name
    }
}

fn team_of(world: &World, names: &[&str], followup: Option<&Path>) -> (Machine, Vec<Machine>) {
    team_in_org(world, names, followup, "")
}

fn team_in_org(
    world: &World,
    names: &[&str],
    followup: Option<&Path>,
    org: &str,
) -> (Machine, Vec<Machine>) {
    let mut server = world.machine("server");
    let address = format!("127.0.0.1:{}", port());
    let mut args = vec![
        "team",
        "server",
        &address,
        "--direct",
        "--foreground",
        "--owner",
        names[0],
    ];
    if !org.is_empty() {
        args.extend(["--org", org]);
    }
    let followup = followup.map(|p| p.to_string_lossy().into_owned());
    if let Some(path) = &followup {
        args.extend(["--followup", path.as_str()]);
    }
    let claim = invitation(&server.does(&args));
    server.listen();
    let mut owner = world.machine(names[0]);
    owner.does(&["team", "join", &claim, "--foreground"]);
    owner.listen();
    let mut members = vec![owner];
    for name in &names[1..] {
        let invite = invitation(&members[0].does(&["team", "invite", name]));
        let mut member = world.machine(name);
        member.does(&["team", "join", &invite, "--foreground"]);
        member.listen();
        until_seen(
            "the roster",
            || State::load(&member.home()).unwrap().joining,
            |joining| joining.is_empty(),
        );
        members.push(member);
    }
    for member in &members {
        member.sync();
        let state = State::load(&member.home()).unwrap();
        assert_eq!(
            team::roster(&member.home(), &state).unwrap().members.len(),
            names.len()
        );
    }
    (server, members)
}

#[test]
fn an_agent_cannot_set_up_or_change_a_team() {
    let world = World::new("agent");
    let machine = world.machine("ada");
    for args in [
        &["team", "server", "127.0.0.1:1", "--direct"][..],
        &["team", "join", "x"],
        &["team", "invite", "bob"],
        &["team", "remove", "bob"],
        &["team", "leave"],
        &["team", "publish", "on"],
        &["team", "exchange", "git@example.com:team/knowledge.git"],
        &["team", "accept", "x"],
        &["team", "assist", "grant", "--member", "bob"],
        &["team", "wake", "on", "--check", "true"],
        &["team", "offer", "web", "--port", "80", "--to", "@bob"],
    ] {
        let (said, code) = machine.told(args);
        assert_eq!(code, Some(4), "{args:?}\n{said}");
    }
    assert!(!team::dir(&machine.home()).exists());
}

#[test]
fn assistance_reconnects_both_ways_and_resumes_the_bound_task_once() {
    let world = World::new("assist");
    let (_server, mut members) = team_in_org(&world, &["ada", "bob"], None, "orders");
    let mut bob = members.pop().unwrap();
    let mut ada = members.pop().unwrap();
    // Only a local Git transport. Each endpoint has a different filesystem path,
    // but both name the same project in their local origin configuration.
    let origin = world.0.join("upstream");
    let upstream = origin.to_str().unwrap();
    ada.git(&["clone", "-q", ".", upstream]);
    std::fs::write(origin.join("dependency"), "repaired").unwrap();
    ada.git(&["-C", upstream, "add", "dependency"]);
    ada.git(&["-C", upstream, "commit", "-qm", "dependency repair"]);
    let revision = |at: &Path| {
        let output = Command::new("git")
            .args(["rev-parse", "HEAD"])
            .current_dir(at)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .output()
            .unwrap();
        assert!(output.status.success());
        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    };
    let fix = revision(&origin);
    ada.git(&["checkout", "-qb", "feat/order"]);
    std::fs::write(ada.repo().join("order"), "local work").unwrap();
    ada.git(&["add", "order"]);
    ada.git(&["commit", "-qm", "local feature"]);
    let own = revision(&ada.repo());
    for member in [&mut ada, &mut bob] {
        member.stop();
        let url = "https://example.invalid/orders/checkout.git";
        member.git(&["remote", "add", "origin", url]);
        member.git(&["config", &format!("url.{upstream}.insteadOf"), url]);
        member.git(&["config", "user.name", "Test Engineer"]);
        member.git(&["config", "user.email", "test@example.invalid"]);
        let script = member.at.join("runner");
        // Only the local authorization hooks see the operation. The simulated
        // tool's entire side effect is one line in the fixture's calls file.
        let payload = json!({"session_id":"assist-test","cwd":member.repo(),
            "tool_use_id":"visibility","tool_name":"Bash",
            "tool_input":{"command":"gh repo edit orders/dependency --visibility public"}})
        .to_string();
        let bin = env!("CARGO_BIN_EXE_harness");
        std::fs::write(
            &script,
            format!(
                r#"set -e
calls='{}'
if [ -n "$HARNESS_TEAM_ASSIST" ]; then
    if ! printf '%s' '{payload}' | '{bin}' hook pre-tool --agent claude; then
        echo 'RESULT: waiting'
        exit 0
    fi
    echo ran >> "$calls"
    printf '%s' '{payload}' | '{bin}' hook post-tool --agent claude
    echo 'RESULT: resolved'
    echo 'COMMIT: {fix}'
    echo 'EVIDENCE: verified access'
    echo 'REPLY: access restored'
else
    echo ran >> "$calls"
    echo 'RESULT: done'
    echo 'CHANGED: verified preview'
    echo 'EVIDENCE: preview passed'
    echo 'OPEN: none'
fi
"#,
                member.at.join("calls").display()
            ),
        )
        .unwrap();
        std::fs::write(
            member.home().join("engineer.toml"),
            format!(
                r#"[tiers.flash]
agent = "fake"
model = "local"
[runners.fake]
command = ["sh", "{}", "{{prompt}}"]
"#,
                script.display()
            ),
        )
        .unwrap();
    }
    bob.does(&["team", "assist", "grant", "--member", "ada"]);
    ada.does(&[
        "team",
        "wake",
        "on",
        "--daily-limit",
        "2",
        "--check",
        "test -f dependency && test -f order",
    ]);
    let task = ada.task("Ship");
    let ask = ada.ask("Restore access to staging");
    let send = ["ask", "send", &ask, "--to", "@bob", "--assist"];
    let (said, code) = ada.told(&send);
    assert_eq!(code, Some(3), "{said}");
    ada.does(&["auth", "approve", &word(&said, "R-"), "--once"]);
    ada.run(&send);
    ada.sync();
    bob.listen();
    let status = || bob.run(&["team", "assist", "status"]);
    until_seen("local permission", status, |s| {
        s.contains("Waiting for a local decision")
            || s.contains("review")
            || s.contains("permission to send")
    });
    let pending = status();
    assert!(
        pending.contains("Waiting for a local decision"),
        "{pending}"
    );
    let approval = word(&pending, "R-");
    let (shown, code) = bob.told(&["auth", "show", &approval]);
    assert_eq!(code, Some(3), "{shown}");
    assert!(
        shown.contains("orders/dependency") && shown.contains(&ask) && shown.contains("@ada"),
        "{shown}"
    );
    assert!(!bob.at.join("calls").exists());
    let mailbox_id = format!("{ask}.{task}@ada");
    bob.does(&["ask", "reply", &mailbox_id, "Checking the request"]);
    assert!(bob.run(&["brief"]).contains("Restore access to staging"));
    let (plan, code) = bob.told(&[
        "auth",
        "plan",
        &approval,
        "--impact",
        "Test repository would become public",
        "--no-rollback",
        "Copies cannot be recalled",
    ]);
    assert_eq!(code, Some(3), "{plan}");
    assert_ne!(
        bob.human(&["auth", "approve", &approval, "orders/other"]).1,
        Some(0)
    );
    bob.does(&["auth", "approve", &approval, "orders/dependency", "--once"]);
    until_seen("reply approval", status, |s| {
        s.contains("Waiting for permission to send") || s.contains("review")
    });
    let pending = bob.run(&["auth", "list", "--json"]);
    assert!(
        pending.contains("external-message"),
        "{pending} {}",
        status()
    );
    bob.does(&["auth", "approve", &word(&pending, "R-"), "--once"]);
    until_seen("the delivered resolution", status, |s| {
        s.contains("Resolution queued")
    });
    bob.sync();
    ada.listen();
    until_seen(
        "the progress update",
        || ada.mailbox(),
        |s| s.contains("Checking the request"),
    );
    let wake = || ada.run(&["team", "wake", "status"]);
    until_seen("early reply", wake, |s| {
        s.contains("Waiting for the original question")
    });
    // A part of its id or title names a task here too.
    ada.does(&["team", "wake", "pause", "--task", "ship"]);
    ada.run(&[
        "checkpoint",
        "-m",
        "Fetch failed",
        "--next",
        "Retry the staging dependency",
    ]);
    ada.run(&[
        "task",
        "block",
        "--task",
        &task,
        "--ask",
        &ask,
        "--reason",
        "Dependency denied",
        "--need",
        "Access",
        "--recommend",
        "Restore access",
        "--why-human",
        "Only an administrator can grant it",
        "--tried",
        "Fetch failed",
    ]);
    assert!(wake().contains("Paused by user"));
    ada.does(&["team", "wake", "resume", "--task", &task]);
    until_seen("the next step", wake, |s| {
        s.contains("checked") || s.contains("failed")
    });
    let result: Value = serde_json::from_str(&wake()).unwrap();
    let event = &result["events"][0];
    assert_eq!(event["status"], "checked", "{result}");
    assert_eq!(event["task"], task);
    for field in ["verification", "evidence"] {
        assert!(event[field].as_str().unwrap().contains("E-"), "{result}");
    }
    assert!(ada.run(&["task", "show", &task]).contains("active"));
    let head = revision(&ada.repo());
    assert_ne!(head, own);
    assert_ne!(head, fix);
    ada.git(&["merge-base", "--is-ancestor", &own, &head]);
    ada.git(&["merge-base", "--is-ancestor", &fix, &head]);
    assert_eq!(revision(&origin), fix);
    assert_eq!(
        std::fs::read_to_string(ada.repo().join("dependency")).unwrap(),
        "repaired"
    );
    assert_eq!(
        std::fs::read_to_string(ada.repo().join("order")).unwrap(),
        "local work"
    );
    assert_eq!(result["used"], 1);
    assert_eq!(result["daily_limit"], 2);
    assert_eq!(
        std::fs::read_dir(ada.home().join("tasks"))
            .unwrap()
            .flatten()
            .filter(|entry| entry.path().join("task.json").is_file())
            .count(),
        1
    );
    for member in [&mut bob, &mut ada] {
        member.stop();
        member.listen();
        member.sync();
        assert_eq!(
            std::fs::read_to_string(member.at.join("calls")).unwrap(),
            "ran\n"
        );
    }
}

#[test]
fn asks_and_replies_cross_machines_even_without_the_server() {
    let world = World::new("asks");
    let (mut server, mut members) = team_of(&world, &["ada", "bob"], None);
    let bob = members.pop().unwrap();
    let ada = members.pop().unwrap();
    let task = ada.task("Ship");
    let ask = ada.ask("Open the staging firewall");
    let said = ada.does(&["ask", "send", &ask, "--to", "@bob"]);
    assert!(said.contains("delivery: received"), "{said}");
    let brief = bob.run(&["brief"]);
    assert!(brief.contains("Open the staging firewall"), "{brief}");
    let local = format!("{ask}.{task}@ada");
    let reply = ["ask", "reply", &local, "Opened it"];
    let (approval, code) = bob.told(&reply);
    assert_eq!(code, Some(3), "{approval}");
    assert!(!ada.mailbox().contains("Opened it"));
    bob.does(&["auth", "approve", &word(&approval, "R-"), "--once"]);
    bob.run(&reply);
    until_seen(
        "the reply",
        || ada.mailbox(),
        |mail| mail.contains("Opened it"),
    );

    // The same message again shows once.
    let state = State::load(&ada.home()).unwrap();
    let envelope = Envelope::new(
        &state.team,
        "ada",
        "bob",
        "ask",
        json!({ "id": "A-9", "task": task, "what": "Twice sent" }),
    )
    .unwrap();
    let signed = envelope.signed(&state.keys).unwrap();
    node::take(&bob.home(), &signed).unwrap();
    node::take(&bob.home(), &signed).unwrap();
    assert_eq!(bob.mailbox().matches("Twice sent").count(), 1);

    // A withdrawal that arrives first keeps the ask away.
    let early = Envelope::new(
        &state.team,
        "ada",
        "bob",
        "withdraw",
        json!({ "id": "A-8", "task": task }),
    )
    .unwrap();
    node::take(&bob.home(), &early.signed(&state.keys).unwrap()).unwrap();
    let late = Envelope::new(
        &state.team,
        "ada",
        "bob",
        "ask",
        json!({ "id": "A-8", "task": task, "what": "Never shown" }),
    )
    .unwrap();
    node::take(&bob.home(), &late.signed(&state.keys).unwrap()).unwrap();
    assert!(!bob.mailbox().contains("Never shown"));

    // Only the one asked may reply.
    let forged = Envelope::new(
        &state.team,
        "ada",
        "bob",
        "reply",
        json!({ "id": ask, "task": task, "what": "Forged" }),
    )
    .unwrap();
    node::take(&bob.home(), &forged.signed(&state.keys).unwrap()).unwrap();
    assert!(!bob.mailbox().contains("Forged"));

    // Somebody not on the roster is refused, and so is the link of one's own machines.
    let mut stranger = state.clone();
    stranger.keys = team::seal::Keys::new().unwrap();
    assert!(node::hub(&stranger, "fetch", Value::Null).is_err());
    let bob_state = State::load(&bob.home()).unwrap();
    let mut stream = TcpStream::connect(("127.0.0.1", bob_state.port)).unwrap();
    let kind = b"harness-peer-1 sync";
    stream
        .write_all(&(kind.len() as u16).to_be_bytes())
        .unwrap();
    stream.write_all(kind).unwrap();
    stream.set_read_timeout(Some(HANGS)).unwrap();
    let mut byte = [0u8; 1];
    assert!(matches!(stream.read(&mut byte), Ok(0) | Err(_)));

    server.stop();
    let again = ada.ask("Rotate the deploy key");
    let said = ada.does(&["ask", "send", &again, "--to", "@bob"]);
    assert!(said.contains("delivery: received"), "{said}");
    assert!(bob.mailbox().contains("Rotate the deploy key"));
    ada.run(&["ask", "withdraw", &again, "--why", "we took another route"]);
    until("the withdrawal", || {
        !bob.run(&["brief"]).contains("Rotate the deploy key")
    });

    let mut bob = bob;
    bob.stop();
    bob.does(&["team", "leave"]);
    assert!(!team::dir(&bob.home()).exists());
}

#[test]
fn what_waits_for_an_absent_member_is_sealed_on_the_server() {
    let world = World::new("mailbox");
    let (server, mut members) = team_of(&world, &["ada", "bob"], None);
    let mut bob = members.pop().unwrap();
    let ada = members.pop().unwrap();
    bob.stop();
    ada.task("Ship");
    let ask = ada.ask("Approve the budget line");
    let said = ada.does(&["ask", "send", &ask, "--to", "@bob"]);
    assert!(said.contains("waiting on the server"), "{said}");
    let folder = team::hub::hub_dir(&server.home()).join("mail/bob");
    let files: Vec<PathBuf> = std::fs::read_dir(&folder)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
        .collect();
    assert_eq!(files.len(), 1);
    assert!(!std::fs::read_to_string(&files[0])
        .unwrap()
        .contains("budget"));

    bob.listen();
    until("the ask", || {
        bob.mailbox().contains("Approve the budget line")
    });
    until("the receipt", || {
        ada.run(&["ask", "board"]).contains("delivery: received")
    });

    bob.stop();
    let filler = folder.join("filler.bin");
    File::create(&filler)
        .unwrap()
        .set_len(team::MAILBOX)
        .unwrap();
    let next = ada.ask("Check the invoice");
    let said = ada.does(&["ask", "send", &next, "--to", "@bob"]);
    assert!(said.contains("mailbox on the server is full"), "{said}");
    assert_eq!(node::outgoing(&ada.home()).len(), 1);
    std::fs::remove_file(filler).unwrap();
    bob.listen();
    until("the kept ask", || {
        bob.mailbox().contains("Check the invoice")
    });
}

#[test]
fn progress_announcements_and_messages_reach_the_team() {
    let world = World::new("news");
    let (_server, mut members) = team_of(&world, &["ada", "bob", "cy"], None);
    let mut cy = members.pop().unwrap();
    let bob = members.pop().unwrap();
    let ada = members.pop().unwrap();
    for member in [&ada, &bob, &cy] {
        member.task(&format!("Work of {}", member.name()));
        member.does(&["team", "publish", "on"]);
    }
    let sources = |m: &Machine| -> Vec<Value> {
        let merged: Value = serde_json::from_str(&m.run(&["team", "progress", "--json"])).unwrap();
        merged["sources"].as_array().unwrap().clone()
    };
    for member in [&ada, &bob, &cy] {
        until("three summaries", || sources(member).len() == 3);
    }
    cy.stop();
    let path = team::dir(&ada.home()).join("summaries/cy.json");
    let mut old: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    old["generated_at"] = json!("2020-01-01T00:00:00Z");
    // Stopping cy does not unsend what cy published before it stopped: a summary still in flight
    // lands in ada's home after this edit and restores a fresh stamp, so a single write and read
    // is a race the test does not own. The stamp is written until the read agrees; what is
    // asserted is unchanged — a summary stamped 2020 is reported stale, and nothing else is.
    let end = Instant::now() + HANGS;
    loop {
        std::fs::write(&path, old.to_string()).unwrap();
        let seen = sources(&ada);
        if seen
            .iter()
            .any(|s| s["engineer"]["id"] == "cy" && s["stale"] == true)
        {
            break;
        }
        assert!(
            Instant::now() < end,
            "cy was never reported stale. last read: {}",
            serde_json::to_string(&seen).unwrap()
        );
        std::thread::sleep(Duration::from_millis(100));
    }

    let state = State::load(&bob.home()).unwrap();
    let mut wrong = old.clone();
    wrong["engineer"]["id"] = json!("ada");
    let envelope = Envelope::new(&state.team, "bob", "ada", "summary", wrong).unwrap();
    let refused = node::take(&ada.home(), &envelope.signed(&state.keys).unwrap()).unwrap_err();
    assert!(
        refused.message.contains("another member"),
        "{}",
        refused.message
    );

    bob.does(&["team", "publish", "off"]);
    let end = Instant::now() + HANGS;
    loop {
        let seen = sources(&ada);
        if seen.len() == 2 {
            break;
        }
        assert!(
            Instant::now() < end,
            "the withdrawal left {} sources. last read: {}",
            seen.len(),
            serde_json::to_string(&seen).unwrap()
        );
        std::thread::sleep(Duration::from_millis(100));
    }

    let said = ada.does(&[
        "team",
        "announce",
        "Release freeze",
        "--text",
        "Until Friday",
    ]);
    let id = said.split_whitespace().nth(1).unwrap().to_string();
    until_seen(
        "the announcement",
        || bob.run(&["brief"]),
        |brief| brief.contains("@ada: Release freeze"),
    );
    cy.listen();
    until_seen(
        "the late announcement",
        || cy.run(&["team", "announcements"]),
        |said| said.contains("Release freeze"),
    );
    ada.does(&["team", "retract", &id]);
    until_seen(
        "the retraction",
        || cy.run(&["team", "announcements"]),
        |said| said.contains("No announcements"),
    );

    let (said, code) = ada.told(&["team", "announce", "Agent news"]);
    assert_eq!(code, Some(3), "{said}");

    ada.does(&["team", "say", "@bob", "lunch", "tomorrow?"]);
    ada.does(&["team", "say", "channel", "hello everyone"]);
    until("the messages", || {
        features::messages(&bob.home(), "ada").len() == 1
            && features::messages(&cy.home(), "channel").len() == 1
    });
    assert!(features::messages(&cy.home(), "ada").is_empty());
    let brief = bob.run(&["brief"]);
    assert!(!brief.contains("lunch") && !brief.contains("hello everyone"));
    assert_eq!(bob.told(&["team", "messages"]).1, Some(4));
    bob.does(&["team", "allow", "channel"]);
    assert!(bob.run(&["team", "messages"]).contains("hello everyone"));
    let (said, code) = ada.told(&["team", "say", "@bob", "from an agent"]);
    assert_eq!(code, Some(3), "{said}");
    assert!(said.contains("team:bob"), "{said}");
    ada.does(&["auth", "approve", &word(&said, "R-")]);
    ada.run(&["team", "say", "@bob", "from an agent"]);
    until("the approved message", || {
        features::messages(&bob.home(), "ada").len() == 2
    });
}

#[test]
fn a_notice_of_the_exchange_leads_to_a_sync() {
    let world = World::new("exchange");
    let (_server, mut members) = team_of(&world, &["ada", "bob"], None);
    let bob = members.pop().unwrap();
    let ada = members.pop().unwrap();
    let between = world.0.join("between.git");
    ada.git(&[
        "init",
        "-q",
        "--bare",
        "-b",
        "main",
        &between.to_string_lossy(),
    ]);
    for member in [&ada, &bob] {
        let message = json!({"session_id": "s1", "cwd": member.repo(), "prompt": "yes, share it"})
            .to_string();
        let mut child = member
            .command(&["hook", "prompt", "--agent", "claude"])
            .env("CLAUDECODE", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(message.as_bytes())
            .unwrap();
        child.wait_with_output().unwrap();
        member.run(&["inbox", "triage", "M-1", "--kind", "other"]);
        member.run(&[
            "exchange",
            "join",
            &between.to_string_lossy(),
            "--as",
            &member.name(),
            "--from",
            "M-1",
        ]);
    }
    ada.run(&["exchange", "sync"]);
    bob.does(&["team", "follow", "on"]);
    ada.run(&[
        "memory",
        "add",
        "--type",
        "reference",
        "--name",
        "staging",
        "Staging resets at 02:00 UTC",
    ]);
    ada.run(&[
        "memory", "share", "staging", "--to", "@bob", "--from", "M-1",
    ]);
    ada.run(&["exchange", "sync"]);
    until("the sync", || {
        bob.run(&["memory", "list", "--all"])
            .contains("Staging resets at 02:00 UTC")
    });
    // The other direction uses the CLI alone. No question or reply carries the lesson.
    bob.run(&["lesson", "add", "Verify the dependency in a clean checkout"]);
    let proof = word(
        &bob.run(&["prove", "--", "test", "-f", ".harness/project.toml"]),
        "E-",
    );
    let lesson = ["lesson", "share", "L-1", "--to", "@ada", "--run", &proof];
    assert_eq!(bob.told(&lesson).1, Some(4));
    bob.run(&["exchange", "sync"]);
    ada.run(&["exchange", "sync"]);
    assert!(!ada.run(&["brief"]).contains("Verify the dependency"));
    bob.run(&[&lesson[..], &["--from", "M-1"]].concat());
    bob.run(&["exchange", "sync"]);
    ada.run(&["exchange", "sync"]);
    ada.run(&["exchange", "sync"]);
    let brief = ada.run(&["brief"]);
    assert_eq!(
        brief
            .matches("Verify the dependency in a clean checkout (L-1, from @bob)")
            .count(),
        1,
        "{brief}"
    );
    let mut stack = vec![team::dir(&ada.home())];
    while let Some(at) = stack.pop() {
        for entry in std::fs::read_dir(at).unwrap().flatten() {
            if entry.path().is_dir() {
                stack.push(entry.path());
            } else {
                let text = std::fs::read_to_string(entry.path()).unwrap_or_default();
                assert!(!text.contains("Staging resets"), "{:?}", entry.path());
            }
        }
    }
}

fn bare(world: &World, name: &str) -> String {
    let between = world.0.join(name);
    let done = std::process::Command::new("git")
        .args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.invalid",
            "init",
            "-q",
            "--bare",
            "-b",
            "main",
            &between.to_string_lossy(),
        ])
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .status()
        .unwrap();
    assert!(done.success());
    between.to_string_lossy().into_owned()
}

fn human_join(member: &Machine, repository: &str) {
    let message =
        json!({"session_id": "s1", "cwd": member.repo(), "prompt": "yes, share it"}).to_string();
    let mut child = member
        .command(&["hook", "prompt", "--agent", "claude"])
        .env("CLAUDECODE", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(message.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap();
    member.run(&["inbox", "triage", "M-1", "--kind", "other"]);
    member.run(&[
        "exchange",
        "join",
        repository,
        "--as",
        &member.name(),
        "--from",
        "M-1",
    ]);
}

#[test]
fn the_owner_sets_the_exchange_and_members_join_it() {
    let world = World::new("team-exchange");
    let (_server, mut members) = team_of(&world, &["ada", "bob"], None);
    let bob = members.pop().unwrap();
    let ada = members.pop().unwrap();
    let between = bare(&world, "between.git");
    let (said, code) = bob.human(&["team", "exchange", &between]);
    assert_ne!(code, Some(0), "{said}");
    ada.does(&["team", "exchange", &between]);
    until("bob joins the exchange", || {
        bob.run(&["exchange", "list"]).contains(&between)
            && ada.run(&["exchange", "list"]).contains(&between)
    });
    until("each member sees the other", || {
        ada.run(&["exchange", "list"]).contains("  @bob:")
            && bob.run(&["exchange", "list"]).contains("  @ada:")
    });
    assert!(bob.run(&["exchange", "list"]).contains("@bob"));
    // Bob records his own membership before publishing it. Sharing resolves
    // recipients from Ada's checkout, which can still predate that first push.
    until_seen(
        "ada sees bob in the exchange",
        || {
            ada.run(&["exchange", "sync"]);
            ada.run(&["exchange", "list"])
        },
        |listed| {
            listed
                .lines()
                .any(|line| line.trim_start().starts_with("@bob:"))
        },
    );
    let invite = invitation(&ada.does(&["team", "invite", "cy"]));
    let mut cy = world.machine("cy");
    cy.does(&["team", "join", &invite, "--foreground"]);
    cy.listen();
    until("cy joins the exchange", || {
        cy.run(&["exchange", "list"]).contains(&between)
    });
    ada.run(&[
        "memory",
        "add",
        "--type",
        "reference",
        "--name",
        "staging",
        "Staging resets at 02:00 UTC",
    ]);
    let message =
        json!({"session_id": "s1", "cwd": ada.repo(), "prompt": "yes, share it"}).to_string();
    let mut child = ada
        .command(&["hook", "prompt", "--agent", "claude"])
        .env("CLAUDECODE", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(message.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap();
    ada.run(&["inbox", "triage", "M-1", "--kind", "other"]);
    ada.run(&[
        "memory", "share", "staging", "--to", "@bob", "--from", "M-1",
    ]);
    ada.run(&["exchange", "sync"]);
    until("the sync", || {
        bob.run(&["memory", "list", "--all"])
            .contains("Staging resets at 02:00 UTC")
    });
}

#[test]
fn a_member_already_on_another_exchange_is_not_moved() {
    let world = World::new("team-exchange-held");
    let (_server, mut members) = team_of(&world, &["ada", "bob"], None);
    let bob = members.pop().unwrap();
    let ada = members.pop().unwrap();
    let held = bare(&world, "held.git");
    let between = bare(&world, "between.git");
    human_join(&bob, &held);
    ada.does(&["team", "exchange", &between]);
    until("ada joins the team exchange", || {
        ada.run(&["exchange", "list"]).contains(&between)
    });
    bob.sync();
    let listed = bob.run(&["exchange", "list"]);
    assert!(listed.contains(&held), "{listed}");
    assert!(!listed.contains(&between), "{listed}");
    assert!(bob.run(&["team", "status"]).contains("@ada"));
}

#[test]
fn a_git_failure_keeps_the_team() {
    let world = World::new("team-exchange-git");
    let (_server, mut members) = team_of(&world, &["ada", "bob"], None);
    let bob = members.pop().unwrap();
    let ada = members.pop().unwrap();
    let missing = world.0.join("missing.git").to_string_lossy().into_owned();
    let said = ada.does(&["team", "exchange", &missing]);
    assert!(
        said.contains("The team shares") && !ada.run(&["exchange", "list"]).contains(&missing),
        "{said}"
    );
    bob.sync();
    assert!(bob.run(&["team", "status"]).contains("@ada"));
    assert!(bob
        .run(&["exchange", "list"])
        .contains("Not joined to a repository"));
}

#[test]
fn leaving_the_team_leaves_the_exchange_it_named() {
    let world = World::new("team-exchange-leave");
    let (_server, mut members) = team_of(&world, &["ada", "bob"], None);
    let mut bob = members.pop().unwrap();
    let ada = members.pop().unwrap();
    let between = bare(&world, "between.git");
    ada.does(&["team", "exchange", &between]);
    until("bob joins the exchange", || {
        bob.run(&["exchange", "list"]).contains(&between)
    });
    bob.stop();
    bob.does(&["team", "leave"]);
    assert!(bob
        .run(&["exchange", "list"])
        .contains("Not joined to a repository"));
}

#[test]
fn a_task_handed_on_has_one_working_copy() {
    let world = World::new("transfer");
    let (_server, mut members) = team_of(&world, &["ada", "bob"], None);
    let mut bob = members.pop().unwrap();
    let mut ada = members.pop().unwrap();
    let task = ada.task("Migrate");
    let on = |m: &Machine| m.home().join("tasks").join(&task).is_dir();
    let stage = |m: &Machine, id: &str| {
        features::transfers(&m.home())
            .into_iter()
            .find(|t| t.id == id)
            .map(|t| t.stage)
            .unwrap_or_default()
    };
    let offer = |ada: &Machine| {
        let said = ada.run(&["task", "transfer", &task, "--to", "@bob"]);
        said.split(" as ")
            .nth(1)
            .unwrap()
            .split('.')
            .next()
            .unwrap()
            .to_string()
    };

    let first = offer(&ada);
    assert!(!on(&ada));
    until("the offer", || stage(&bob, &first) == "offered");
    bob.does(&["team", "refuse", &first]);
    until("the task back", || on(&ada));

    let second = offer(&ada);
    until("the offer", || stage(&bob, &second) == "offered");
    ada.does(&["team", "cancel", &second]);
    assert!(on(&ada));
    until("the cancellation", || stage(&bob, &second) == "cancelled");

    let third = offer(&ada);
    until("the offer", || stage(&bob, &third) == "offered");
    // The connection breaks: each side goes away in turn.
    ada.stop();
    bob.stop();
    let root = bob.repo().to_string_lossy().into_owned();
    bob.does(&["team", "accept", &third, "--root", &root]);
    ada.sync();
    ada.sync();
    assert_eq!(stage(&ada, &third), "sent");
    assert!(!on(&ada) && !on(&bob));
    let (said, code) = ada.human(&["team", "cancel", &third]);
    assert_ne!(code, Some(0), "{said}");
    assert!(said.contains("two copies"), "{said}");
    bob.sync();
    assert!(on(&bob) && !on(&ada));
    ada.sync();
    assert_eq!(stage(&ada, &third), "done");
    assert!(ada.run(&["team", "transfers"]).contains("handed to @bob"));
    assert!(!on(&ada));
}

#[test]
fn a_named_service_is_reached_by_named_members_only() {
    let world = World::new("service");
    let (_server, mut members) = team_of(&world, &["ada", "bob", "cy"], None);
    let cy = members.pop().unwrap();
    let bob = members.pop().unwrap();
    let ada = members.pop().unwrap();
    let site = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let at = site.local_addr().unwrap().port().to_string();
    std::thread::spawn(move || {
        for mut stream in site.incoming().flatten() {
            let _ = stream.write_all(b"staging");
        }
    });
    ada.does(&["team", "offer", "web", "--port", &at, "--to", "@bob"]);
    let fetch = |m: &Machine| -> String {
        let local = port();
        m.does(&["team", "use", "@ada/web", "--port", &local.to_string()]);
        until("the forward", || {
            TcpStream::connect(("127.0.0.1", local)).is_ok()
        });
        let mut stream = TcpStream::connect(("127.0.0.1", local)).unwrap();
        stream.set_read_timeout(Some(HANGS)).unwrap();
        let mut text = String::new();
        let _ = stream.read_to_string(&mut text);
        text
    };
    assert_eq!(fetch(&bob), "staging");
    assert_eq!(fetch(&cy), "");
    ada.does(&["team", "remove", "@bob"]);
    let state = State::load(&bob.home()).unwrap();
    assert!(node::hub(&state, "fetch", Value::Null).is_err());
    // A removed machine reaches nothing, and which way it learns that is a race this test does not
    // own: the hub refuses it, and once the removal reaches its own copy of the roster `team use`
    // refuses before opening a port at all. Either way is the property this test is named for; only
    // reaching the service is a failure.
    let local = port();
    // The human path, as `fetch` uses: `told` would be refused for being an agent's shell, which
    // says nothing about the roster.
    let (said, code) = bob.human(&["team", "use", "@ada/web", "--port", &local.to_string()]);
    if code == Some(0) {
        until("the forward", || {
            TcpStream::connect(("127.0.0.1", local)).is_ok()
        });
        let mut stream = TcpStream::connect(("127.0.0.1", local)).unwrap();
        stream.set_read_timeout(Some(HANGS)).unwrap();
        let mut text = String::new();
        let _ = stream.read_to_string(&mut text);
        assert_eq!(text, "", "a removed member still read the service");
    } else {
        assert!(
            said.contains("no longer on the roster"),
            "a removed member was refused for some other reason: {said}"
        );
    }
}

/// Real CLI, separate machine homes, actual loopback listeners. No central relation index.
#[test]
fn relations_flow_only_to_the_authorized_peer_and_resume_one_waiting_step() {
    let world = World::new("relations");
    let (server, mut members) = team_in_org(&world, &["front", "back", "third"], None, "orders");
    let third = members.pop().unwrap();
    let back = members.pop().unwrap();
    let mut front = members.pop().unwrap();
    let target = "git:example.test/orders/front";
    for member in [&front, &back, &third] {
        let url = format!("https://example.test/orders/{}.git", member.name());
        member.git(&["remote", "add", "origin", &url]);
    }
    let json_out = |m: &Machine, args: &[&str]| -> Value {
        let text = m.run(args);
        serde_json::from_str(&text).unwrap_or_else(|_| panic!("{args:?} {text}"))
    };
    assert_eq!(
        json_out(&front, &["relation", "projects"])["current"],
        target
    );
    let settings = |name| {
        [
            "relation", "access", "--target", target, "--member", name, "--mode", "all",
        ]
    };
    assert_eq!(back.told(&settings("front")).1, Some(4));
    back.does(&settings("front"));
    front.does(&settings("back"));
    for member in [&back, &front] {
        member.does(&[
            "relation", "route", "--target", target, "--member", "front", "--epoch", "1",
        ]);
    }
    let owner = json_out(
        &front,
        &[
            "relation",
            "record",
            "--kind",
            "api",
            "--component",
            "orders",
            "--target",
            "git:example.test/orders/back",
            "--resource",
            "cancelFee",
            "--version",
            "2",
            "--environment",
            "test",
            "--confidence",
            "observed",
            "--evidence",
            "private/front/parser:31",
            "--share",
        ],
    );
    let id = owner["id"].as_str().unwrap();
    front.run(&["relation", "sync"]);
    until_seen(
        "the permitted observation",
        || back.told(&["relation", "show", "--id", id]),
        |(_, code)| *code == Some(0),
    );
    let copy = json_out(&back, &["relation", "show", "--id", id]);
    assert_eq!(copy["evidence"], "");
    assert_eq!(copy["owner"], "front");
    for m in [&third, &server] {
        assert_ne!(m.told(&["relation", "show", "--id", id]).1, Some(0));
        assert!(!m.home().join("relations/observations.json").exists());
    }
    let schema = back.repo().join("order.proto");
    std::fs::write(&schema, "message Order {\n  int32 cancelFee = 1;\n}\n").unwrap();
    back.git(&["add", "order.proto"]);
    back.git(&["commit", "-qm", "fee contract"]);
    let task = back.task("Check removal of cancelFee");
    std::fs::write(&schema, "message Order {\n}\n").unwrap();
    let trace = json_out(&back, &["relation", "trace", "--task", &task]);
    assert_eq!(trace["steps"][0]["relation"], id, "{trace}");
    assert!(back
        .run(&["checkpoint", "-t", &task, "-m", "checked orders"])
        .contains(id));
    front.stop();
    let ask = json_out(
        &back,
        &[
            "relation",
            "assess",
            "-t",
            &task,
            "--id",
            id,
            "--outcome",
            "check",
            "--version",
            "2",
            "--environment",
            "test",
            "--step",
            "remove",
            "--goal",
            "Does the parser accept an absent fee?",
        ],
    );
    let request = ask["request"]["id"].as_str().unwrap();
    let waits = ["relation", "waits", "-t", &task];
    assert_eq!(json_out(&back, &waits)[0]["resumed"], false);
    back.run(&[
        "checkpoint",
        "-t",
        &task,
        "-m",
        "Independent documentation work continues",
    ]);
    front.listen();
    back.run(&["relation", "sync"]);
    until_seen(
        "the same request after reconnect",
        || front.run(&["relation", "waits"]),
        |s| s.contains(request),
    );
    let reply = [
        "relation",
        "reply",
        "--id",
        request,
        "--version",
        "2",
        "--environment",
        "test",
        "--result",
        "parser accepts absent fee",
        "--verdict",
        "clear",
    ];
    let mut obsolete = reply;
    obsolete[5] = "1";
    assert_ne!(front.told(&obsolete).1, Some(0));
    front.run(&reply);
    until_seen(
        "a matching reply",
        || json_out(&back, &waits),
        |s| s[0]["resumed"] == true,
    );
    assert!(!back
        .run(&["checkpoint", "-t", &task, "-m", "reply reviewed"])
        .contains("Investigate L-"));
    // Import is a separate path. Two scoped checks confirm the field was
    // removed. Repeat one request and retain both sources' acceptance.
    let mut repair_ids = vec![];
    let mut sources = vec![];
    for label in ["Validate order import", "Acceptance of imported orders"] {
        let source = back.task(label);
        let revision = format!("revision={}", trace["revision"].as_str().unwrap());
        let relation = format!("relation={id}");
        let run = back.run(&["prove","-t",&source,"--on",&relation,"--on",&revision,
            "--on","version=2","--on","environment=test","--on","outcome=contract","--",
            "sh","-c","git grep -q cancelFee HEAD -- order.proto && test -s order.proto && ! grep -q cancelFee order.proto"]);
        let proof = word(&run, "E-");
        let submit = [
            "relation",
            "assess",
            "-t",
            &source,
            "--id",
            id,
            "--version",
            "2",
            "--environment",
            "test",
            "--outcome",
            "contract",
            "--evidence",
            &proof,
            "--step",
            "import",
            "--goal",
            "Accept imported orders with absent cancelFee",
        ];
        let mut wrong = submit;
        wrong[11] = "runtime";
        assert_ne!(back.told(&wrong).1, Some(0));
        let repair = json_out(&back, &submit);
        let queued = repair["request"]["id"].as_str().unwrap();
        assert_eq!(json_out(&back, &submit)["request"]["id"], queued);
        repair_ids.push(queued.to_owned());
        sources.push(source.clone());
        assert_eq!(
            json_out(&back, &["relation", "waits", "-t", &source])[0]["resumed"],
            false
        );
    }
    assert_ne!(repair_ids[0], repair_ids[1]);
    back.run(&["relation", "sync"]);
    until_seen(
        "both independent obligations",
        || front.run(&["relation", "waits"]),
        |s| repair_ids.iter().all(|id| s.contains(id)),
    );
    let orders = json_out(&front, &["relation", "waits"]);
    let work: Vec<_> = orders
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|o| o["task"].as_str())
        .collect();
    assert_eq!(work.len(), 2);
    assert!(work[0].starts_with("T-relation-"));
    assert_eq!(work[0], work[1]);
    for source in &sources {
        until_seen(
            "same reservation returned to both sources",
            || json_out(&back, &["relation", "waits", "-t", source]),
            |rows| {
                rows[0]["answer"]["verdict"] == "accepted"
                    && rows[0]["resumed"] == false
                    && rows[0]["answer"]["dispatch"] == work[0].trim_start_matches("T-relation-")
            },
        );
    }
    assert!(!orders.to_string().contains("private/front/parser"));
    front.run(&["relation", "withdraw", "--id", id]);
    front.run(&["relation", "sync"]);
    until_seen(
        "withdrawal",
        || back.told(&["relation", "show", "--id", id]),
        |(_, code)| *code != Some(0),
    );
    let expired = json_out(&back, &waits);
    assert_eq!(expired[0]["stale"], true);
    assert_eq!(expired[0]["resumed"], false);
}

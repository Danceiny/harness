//! MCP stdio instance ownership and reclamation (#637), through the real binary and harmless
//! stand-in child processes (`sh` scripts). Nothing here touches a real `kimi-cu`, a real agent's
//! MCP processes or the real `~/.harness`: every run gets a scratch `HARNESS_HOME` and a scratch
//! temp directory of its own, and kills only the children it spawned.
//!
//! What is covered:
//! - the scan reports count, RSS/CPU, ownership and evidence, and hides secret arguments;
//! - a live client's servers are active and never reclaimed; a redundant group names its origin
//!   and the remedy;
//! - a client that exits abnormally (SIGKILL) leaves external servers diagnose-only, and a relayed
//!   harness-managed server observed orphaned for the grace period is reclaimed idempotently,
//!   while an existing client still makes tool calls;
//! - a server whose stdio peer is still held by a live consumer stays active;
//! - PID reuse: a receipt whose recorded start token differs from the live process is stale, not
//!   matched, and the process is left alone.

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::Value;

const HARNESS: &str = env!("CARGO_BIN_EXE_harness");
/// Hang detector for process observation. The test waits `HARNESS_PATIENCE` 60s
/// for `ps` and `lsof`; a scan can still owe an answer after ninety seconds.
const WAIT: Duration = Duration::from_secs(180);

/// A scratch machine home and workspace, removed when dropped after stopping its children.
struct World {
    dir: PathBuf,
    home: PathBuf,
    tag: String,
    clients: std::cell::RefCell<Vec<PathBuf>>,
}

impl World {
    fn new(name: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("harness-mcp637-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("home")).unwrap();
        std::fs::create_dir_all(dir.join("user")).unwrap();
        std::fs::create_dir_all(dir.join("bin")).unwrap();
        std::fs::create_dir_all(dir.join("run")).unwrap();
        let home = dir.join("home");
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() % 1_000_000)
            .unwrap_or(0);
        let tag = format!("{}-{}", std::process::id(), nanos);
        let world = World {
            dir,
            home,
            tag,
            clients: std::cell::RefCell::new(Vec::new()),
        };
        world.ok(&["setup", "--name", "Ada", "--id", "tester"]);
        world
    }

    fn dir(&self) -> &Path {
        &self.dir
    }

    /// A service name unique to this test run: another run's leftovers can never be counted.
    fn name(&self, base: &str) -> String {
        format!("{base}-{}", self.tag)
    }

    fn command(&self, program: &str, args: &[&str]) -> Command {
        let mut command = Command::new(program);
        command
            .args(args)
            .current_dir(self.dir.join("run"))
            .env_clear()
            .env("HARNESS_PATIENCE", "60")
            .env(
                "PATH",
                std::env::var("PATH").unwrap_or_else(|_| "/usr/bin:/bin".into()),
            )
            .env("HOME", self.dir.join("user"))
            .env("HARNESS_HOME", &self.home)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1");
        command
    }

    fn run(&self, args: &[&str]) -> (i32, String, String) {
        let out = self.command(HARNESS, args).output().expect("harness runs");
        (
            out.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    }

    fn ok(&self, args: &[&str]) -> String {
        let (code, out, err) = self.run(args);
        assert_eq!(code, 0, "{args:?}\nstdout: {out}\nstderr: {err}");
        out
    }

    fn json(&self, args: &[&str]) -> Value {
        let out = self.ok(args);
        serde_json::from_str(&out)
            .unwrap_or_else(|error| panic!("{args:?} did not print JSON: {error}\n{out}"))
    }

    /// A harmless stdio MCP stand-in: reads JSON-RPC lines on stdin, answers every numeric request
    /// id with a `pong` result. After stdin EOF it lingers (like a real server that does not exit
    /// on EOF): that is what a crashed client leaves behind. Tests kill it explicitly.
    fn standin(&self, name: &str) -> PathBuf {
        let path = self.dir.join("bin").join(name);
        let script = r#"#!/bin/sh
while IFS= read -r line; do
  id=$(printf '%s\n' "$line" | sed -n 's/.*"id": *\([0-9][0-9]*\).*/\1/p')
  if [ -n "$id" ]; then
    printf '{"jsonrpc":"2.0","id":%s,"result":{"content":[{"type":"text","text":"pong"}]}}\n' "$id"
  fi
done
while :; do sleep 600; done
"#;
        std::fs::write(&path, script).unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    fn kill(&self, pid: u32) {
        // Only pids this test spawned are passed here.
        let _ = self.command("kill", &["-9", &pid.to_string()]).status();
    }

    fn alive(&self, pid: u32) -> bool {
        let out = self
            .command("ps", &["-o", "stat=", "-p", &pid.to_string()])
            .output()
            .expect("ps runs");
        let state = String::from_utf8_lossy(&out.stdout).trim().to_string();
        !state.is_empty() && !state.starts_with('Z')
    }

    fn ppid(&self, pid: u32) -> String {
        let out = self
            .command("ps", &["-o", "ppid=", "-p", &pid.to_string()])
            .output()
            .expect("ps runs");
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    fn until(&self, what: &str, mut ready: impl FnMut() -> bool) {
        let until = Instant::now() + WAIT;
        while Instant::now() < until {
            if ready() {
                return;
            }
            std::thread::sleep(Duration::from_millis(40));
        }
        panic!("timed out waiting for {what}");
    }

    /// Start a long-lived client shell that owns a FIFO-fed MCP stand-in (directly or through
    /// `harness mcp relay`), can make one tool call on request and can stop or crash.
    fn spawn_client(&mut self, service: &str, relay: bool, extra: &[&str]) -> Client {
        let standin = self.standin(service);
        let suffix = if relay { "relay" } else { "direct" };
        let count = self.clients.borrow().len();
        let dir = self.dir.join(format!("client-{count}-{suffix}"));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let args = extra
            .iter()
            .map(|w| shell_quote(w))
            .collect::<Vec<_>>()
            .join(" ");
        let invocation = if relay {
            format!(
                "{} mcp relay --service {} -- {} mcp -s user {}",
                shell_quote(HARNESS),
                shell_quote(service),
                shell_quote(standin.to_str().unwrap()),
                args
            )
        } else {
            format!(
                "{} mcp -s user {}",
                shell_quote(standin.to_str().unwrap()),
                args
            )
        };
        let script = format!(
            "#!/bin/sh\ncd \"$(dirname \"$0\")\"\nmkfifo in.pipe out.pipe\n{invocation} <in.pipe >out.pipe 2>/dev/null &\necho $! > child.pid\necho $$ > client.pid\nexec 3>in.pipe 4<out.pipe\necho ready > ready.txt\nwhile [ ! -f stop.txt ]; do\n  if [ -f go.txt ]; then\n    rm -f go.txt\n    printf '{{\"jsonrpc\":\"2.0\",\"id\":7,\"method\":\"tools/call\",\"params\":{{\"name\":\"ping\",\"arguments\":{{}}}}}}\\n' >&3\n    IFS= read -r reply <&4\n    printf '%s\\n' \"$reply\" > reply.txt\n  fi\n  sleep 0.05 3>&- 4<&-\ndone\n"
        );
        std::fs::write(dir.join("client.sh"), script).unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(
            dir.join("client.sh"),
            std::fs::Permissions::from_mode(0o755),
        )
        .unwrap();
        let child = self
            .command(dir.join("client.sh").to_str().unwrap(), &[])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("client shell starts");
        let pid = child.id();
        self.clients.borrow_mut().push(dir.clone());
        self.until("client ready", || dir.join("ready.txt").exists());
        // For a relayed client, wait until `harness mcp relay` has exec'd the server: until then
        // the child's command line is harness itself and is deliberately not reported as a server.
        let child_pid: u32 = std::fs::read_to_string(dir.join("child.pid"))
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        self.until("the client child is the stand-in, not the relay", || {
            let out = self
                .command("ps", &["-o", "command=", "-p", &child_pid.to_string()])
                .output()
                .expect("ps runs");
            let line = String::from_utf8_lossy(&out.stdout).into_owned();
            !line.is_empty() && !line.contains(" relay ")
        });
        Client { dir, child, pid }
    }
}

impl Drop for World {
    fn drop(&mut self) {
        for entry in std::fs::read_dir(&self.dir).into_iter().flatten().flatten() {
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            for file in ["child.pid", "client.pid"] {
                if let Some(pid) = std::fs::read_to_string(path.join(file))
                    .ok()
                    .and_then(|s| s.trim().parse::<u32>().ok())
                {
                    self.kill(pid);
                }
            }
        }
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn shell_quote(word: &str) -> String {
    if !word.is_empty()
        && word
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "_-./@:=,+".contains(c))
    {
        return word.to_string();
    }
    format!("'{}'", word.replace('\'', "'\\''"))
}

struct Client {
    dir: PathBuf,
    child: Child,
    pid: u32,
}

impl Client {
    fn child_pid(&self) -> u32 {
        std::fs::read_to_string(self.dir.join("child.pid"))
            .unwrap()
            .trim()
            .parse()
            .unwrap()
    }

    fn client_pid(&self) -> u32 {
        self.pid
    }

    /// Ask the running server for one tool call and wait for its reply.
    fn call(&self) -> String {
        let _ = std::fs::remove_file(self.dir.join("reply.txt"));
        std::fs::write(self.dir.join("go.txt"), "").unwrap();
        let until = Instant::now() + WAIT;
        while Instant::now() < until {
            if let Ok(text) = std::fs::read_to_string(self.dir.join("reply.txt")) {
                if !text.trim().is_empty() {
                    return text;
                }
            }
            std::thread::sleep(Duration::from_millis(40));
        }
        panic!("no reply from the stand-in MCP server");
    }

    /// Let the client shell exit normally: it closes the stdio pipes and the server sees EOF.
    fn stop(&mut self) {
        std::fs::write(self.dir.join("stop.txt"), "").unwrap();
        let until = Instant::now() + WAIT;
        while Instant::now() < until {
            if self.child.try_wait().ok().flatten().is_some() {
                return;
            }
            std::thread::sleep(Duration::from_millis(40));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }

    fn stop_shell(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn find_instance<'a>(doc: &'a Value, pid: u32) -> &'a Value {
    doc["instances"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|row| row["pid"].as_u64() == Some(pid as u64))
        .unwrap_or_else(|| panic!("no instance for pid {pid} in {doc}"))
}

fn instance_pid<'a>(doc: &'a Value, pid: u32) -> Option<&'a Value> {
    doc["instances"]
        .as_array()?
        .iter()
        .find(|row| row["pid"].as_u64() == Some(pid as u64))
}

#[test]
fn a_live_client_keeps_its_server_active_and_secret_arguments_are_hidden() {
    let mut world = World::new("active");
    let svc = world.name("kimi");
    let mut a = world.spawn_client(
        &svc,
        false,
        &[
            "--api-key=sk-ant-TOPSECRET0123456789abcdef",
            "--mode",
            "stdio",
        ],
    );
    let mut b = world.spawn_client(
        &svc,
        false,
        &[
            "--api-key=sk-ant-ANOTHER0123456789abcdef",
            "--mode",
            "stdio",
        ],
    );
    let (pa, pb) = (a.child_pid(), b.child_pid());

    let mut doc = Value::Null;
    world.until(
        "both live servers are scanned with their stdio peers",
        || {
            doc = world.json(&["resource", "mcp", "--service", svc.as_str(), "--json"]);
            [pa, pb].into_iter().all(|pid| {
                instance_pid(&doc, pid).is_some_and(|row| row["stdio"]["connected"] == true)
            })
        },
    );
    assert_eq!(doc["schema"], "harness.resource.mcp/v1");
    assert_eq!(doc["count"].as_u64(), Some(2), "{doc}");
    assert_eq!(doc["counts"]["active"].as_u64(), Some(2));
    assert_eq!(doc["counts"]["managed"].as_u64(), Some(0));
    assert_eq!(doc["counts"]["external"].as_u64(), Some(2));
    assert_eq!(doc["counts"]["reclaimable"].as_u64(), Some(0));
    assert!(
        doc["rss_kib"].as_u64().unwrap() > 0,
        "RSS of real children is measured: {doc}"
    );
    for (pid, client_pid) in [(pa, a.client_pid()), (pb, b.client_pid())] {
        let row = find_instance(&doc, pid);
        assert_eq!(row["ownership"], "external");
        assert_eq!(row["state"], "active");
        assert_eq!(row["eligible_for_reclaim"], false);
        assert_eq!(row["parent"]["alive"], true);
        assert_eq!(row["parent"]["pid"].as_u64(), Some(client_pid as u64));
        assert_eq!(row["stdio"]["connected"], true);
        assert!(row["stdio"]["held_by"]
            .as_array()
            .unwrap()
            .contains(&serde_json::json!(client_pid)));
        assert!(row["started"].as_str().is_some_and(|s| !s.is_empty()));
        let command = row["command"].as_str().unwrap();
        assert!(
            !command.contains("TOPSECRET") && !command.contains("ANOTHER"),
            "{command}"
        );
        assert!(command.contains("--api-key=[redacted]"), "{command}");
        assert!(command.contains("--mode stdio"), "{command}");
        let evidence = row["evidence"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase();
        assert!(
            evidence.contains("parent")
                && evidence.contains("stdio")
                && evidence.contains("identity"),
            "{evidence}"
        );
    }
    assert!(
        doc["groups"]
            .as_array()
            .unwrap()
            .iter()
            .all(|g| g["redundant"] == false),
        "{doc}"
    );

    // The live client still makes tool calls through the untouched stdio session.
    assert!(a.call().contains("pong"));
    assert!(b.call().contains("pong"));

    let text = world.ok(&["resource", "mcp", "--service", svc.as_str()]);
    assert!(
        text.contains(&format!("MCP service {svc}: 2 instance(s)")),
        "{text}"
    );
    assert!(text.contains("active 2"), "{text}");
    assert!(
        !text.contains("TOPSECRET") && !text.contains("ANOTHER"),
        "{text}"
    );

    a.stop();
    b.stop();
    world.kill(pa);
    world.kill(pb);
    world.until("stopped stand-ins are gone", || {
        let doc = world.json(&["resource", "mcp", "--service", svc.as_str(), "--json"]);
        doc["count"].as_u64() == Some(0)
    });
}

#[test]
fn one_parent_with_several_servers_is_redundant_with_origin_and_advice() {
    let world = World::new("redundant");
    let svc = world.name("many");
    let standin = world.standin(&svc);
    let dir = world.dir().join("many");
    std::fs::create_dir_all(&dir).unwrap();
    let srv = shell_quote(standin.to_str().unwrap());
    let script = format!(
        "#!/bin/sh\ncd \"$(dirname \"$0\")\"\nmkfifo a.in a.out b.in b.out\n{srv} mcp -s user <a.in >a.out 2>/dev/null &\necho $! > a.pid\n{srv} mcp -s user <b.in >b.out 2>/dev/null &\necho $! > b.pid\necho $$ > client.pid\nexec 3>a.in 4<a.out 5>b.in 6<b.out\necho ready > ready.txt\nwhile [ ! -f stop.txt ]; do sleep 0.05 3>&- 4<&- 5>&- 6<&-; done\n"
    );
    std::fs::write(dir.join("client.sh"), script).unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(
        dir.join("client.sh"),
        std::fs::Permissions::from_mode(0o755),
    )
    .unwrap();
    let mut shell = world
        .command(dir.join("client.sh").to_str().unwrap(), &[])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    world.until("many-client ready", || dir.join("ready.txt").exists());
    let a: u32 = std::fs::read_to_string(dir.join("a.pid"))
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    let b: u32 = std::fs::read_to_string(dir.join("b.pid"))
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    let client: u32 = std::fs::read_to_string(dir.join("client.pid"))
        .unwrap()
        .trim()
        .parse()
        .unwrap();

    let mut doc = Value::Null;
    world.until("both servers of the one parent are scanned", || {
        doc = world.json(&["resource", "mcp", "--service", svc.as_str(), "--json"]);
        [a, b]
            .into_iter()
            .all(|pid| instance_pid(&doc, pid).is_some_and(|row| row["state"] == "active"))
    });
    assert_eq!(doc["count"].as_u64(), Some(2), "{doc}");
    let group = doc["groups"]
        .as_array()
        .unwrap()
        .iter()
        .find(|g| g["redundant"] == true)
        .expect("a redundant group");
    assert_eq!(group["count"].as_u64(), Some(2));
    assert_eq!(group["service"], svc.as_str());
    assert_eq!(group["parent"]["pid"].as_u64(), Some(client as u64));
    let origin = group["origin"].as_str().unwrap();
    assert!(
        origin.contains("launched by live parent") && origin.contains(&format!("pid {client}")),
        "{origin}"
    );
    let advice = group["advice"].as_str().unwrap();
    assert!(
        advice.contains(&format!("2 instances of `{svc}` share one parent")),
        "{advice}"
    );
    assert!(
        advice.contains("restart the client") && advice.contains("harness mcp relay"),
        "{advice}"
    );
    let text = world.ok(&["resource", "mcp", "--service", svc.as_str()]);
    assert!(
        text.contains(&format!("REDUNDANT: 2 instances of \"{svc}\"")),
        "{text}"
    );
    assert!(text.contains("advice:"), "{text}");
    for pid in [a, b] {
        let row = find_instance(&doc, pid);
        assert_eq!(
            (row["state"].as_str(), row["ownership"].as_str()),
            (Some("active"), Some("external"))
        );
        assert_eq!(row["eligible_for_reclaim"], false);
    }
    std::fs::write(dir.join("stop.txt"), "").unwrap();
    let until = Instant::now() + WAIT;
    while Instant::now() < until && shell.try_wait().ok().flatten().is_none() {
        std::thread::sleep(Duration::from_millis(40));
    }
    let _ = shell.kill();
    let _ = shell.wait();
    world.kill(a);
    world.kill(b);
}

#[test]
fn an_abnormally_exited_parent_leaves_external_servers_diagnose_only_and_never_killed() {
    let mut world = World::new("crash");
    let svc = world.name("crashy");
    let mut c = world.spawn_client(&svc, false, &[]);
    let server = c.child_pid();
    c.stop_shell();
    world.until("server reparented after the client died", || {
        let ppid = world.ppid(server);
        ppid == "1" || !world.alive(server)
    });
    assert!(
        world.alive(server),
        "the stand-in server survives its crashed client"
    );
    let mut doc = Value::Null;
    world.until(
        "the crashed client's server is classified as an orphan",
        || {
            doc = world.json(&["resource", "mcp", "--service", svc.as_str(), "--json"]);
            instance_pid(&doc, server).is_some_and(|row| row["state"] == "orphan")
        },
    );
    let row = find_instance(&doc, server);
    assert_eq!(row["ownership"], "external");
    assert_eq!(row["state"], "orphan");
    assert_eq!(row["eligible_for_reclaim"], false, "{row}");
    assert_eq!(row["reclaimable"], false);
    assert!(
        row["reason"].as_str().unwrap().contains("diagnose only"),
        "{row}"
    );
    assert!(
        row["reason"]
            .as_str()
            .unwrap()
            .contains(&format!("kill {server}")),
        "{row}"
    );
    // --apply with a zero grace still never kills an external process.
    let doc = world.json(&[
        "resource",
        "mcp",
        "--service",
        svc.as_str(),
        "--apply",
        "--grace",
        "0s",
        "--json",
    ]);
    assert_eq!(doc["reclaimed"].as_array().unwrap().len(), 0, "{doc}");
    assert!(
        world.alive(server),
        "external orphan must still be alive after --apply"
    );
    assert_eq!(find_instance(&doc, server)["ownership"], "external");
    world.kill(server);
}

#[test]
fn a_relayed_orphan_is_reclaimed_only_after_the_grace_period_and_only_once() {
    let mut world = World::new("reclaim");
    let svc = world.name("relayed");
    let mut c = world.spawn_client(
        &svc,
        true,
        &["--api-key=sk-ant-RELAYSECRET0123456789abcdef"],
    );
    let server = c.child_pid();
    // While the client lives, the relayed server is managed and active.
    let mut doc = Value::Null;
    world.until(
        "the live relayed server is scanned as harness-managed",
        || {
            doc = world.json(&["resource", "mcp", "--service", svc.as_str(), "--json"]);
            instance_pid(&doc, server)
                .is_some_and(|row| row["ownership"] == "harness" && row["state"] == "active")
        },
    );
    let row = find_instance(&doc, server);
    assert_eq!(
        (row["ownership"].as_str(), row["state"].as_str()),
        (Some("harness"), Some("active")),
        "{row}"
    );
    assert_eq!(
        row["receipt"]["id"].as_str().map(|s| s.starts_with("MC-")),
        Some(true)
    );
    assert!(
        !row["command"].as_str().unwrap().contains("RELAYSECRET"),
        "{row}"
    );
    assert_eq!(doc["receipts"]["matched"].as_u64(), Some(1));

    // Stop the client: the relayed server is now an orphan managed by harness.
    c.stop();
    let mut doc = Value::Null;
    world.until(
        "the relayed server is observed without a live client",
        || {
            doc = world.json(&["resource", "mcp", "--service", svc.as_str(), "--json"]);
            instance_pid(&doc, server).is_some_and(|row| row["state"] == "orphan")
        },
    );
    let row = find_instance(&doc, server);
    assert_eq!(row["ownership"], "harness", "{row}");
    assert_eq!(row["eligible_for_reclaim"], true);
    assert_eq!(
        row["reclaimable"], false,
        "grace has not started before --apply"
    );
    assert_eq!(row["reclaim_via"]["kind"], "receipt");
    assert!(
        row["reason"]
            .as_str()
            .unwrap()
            .contains("grace period has not started"),
        "{row}"
    );

    // First --apply: records the first observation, reclaims nothing yet.
    let doc = world.json(&[
        "resource",
        "mcp",
        "--service",
        svc.as_str(),
        "--apply",
        "--grace",
        "2m",
        "--json",
    ]);
    assert_eq!(doc["reclaimed"].as_array().unwrap().len(), 0, "{doc}");
    assert_eq!(doc["recorded"].as_array().unwrap().len(), 1, "{doc}");
    let pending = &doc["pending"][0];
    assert_eq!(pending["pid"].as_u64(), Some(server as u64));
    let since = pending["since"].as_str().unwrap().to_string();
    let after = pending["reclaim_after"].as_str().unwrap().to_string();
    assert!(world.alive(server), "not reclaimed within the grace period");

    // Run again right away: still pending, same `since` (never reset by a second observation).
    let doc = world.json(&[
        "resource",
        "mcp",
        "--service",
        svc.as_str(),
        "--apply",
        "--grace",
        "2m",
        "--json",
    ]);
    assert_eq!(doc["reclaimed"].as_array().unwrap().len(), 0, "{doc}");
    assert_eq!(
        doc["pending"][0]["since"].as_str(),
        Some(since.as_str()),
        "first-observation time must not move"
    );

    // Injected clock past the grace: reclaimed now, and the report shows the state after.
    let later = chrono::DateTime::parse_from_rfc3339(&after)
        .unwrap()
        .to_utc()
        + chrono::Duration::seconds(5);
    let now = later.format("%Y-%m-%dT%H:%M:%SZ").to_string();
    let mut command = world.command(
        HARNESS,
        &[
            "resource",
            "mcp",
            "--service",
            svc.as_str(),
            "--apply",
            "--grace",
            "2m",
            "--json",
        ],
    );
    command.env("HARNESS_NOW", &now);
    let out = command.output().unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
    let reclaimed = doc["reclaimed"][0].clone();
    assert_eq!(reclaimed["pid"].as_u64(), Some(server as u64), "{doc}");
    assert_eq!(reclaimed["via"], "receipt");
    assert_eq!(reclaimed["ok"], true, "{doc}");
    assert_eq!(
        doc["count"].as_u64(),
        Some(0),
        "the report describes the state after reclaim: {doc}"
    );
    assert_eq!(
        doc["receipts"]["total"].as_u64(),
        Some(0),
        "the receipt is removed once reclaimed"
    );
    world.until("the reclaimed server is gone", || !world.alive(server));

    // Reclaiming again is a no-op: nothing reclaimed, nothing kept, no receipt, no observation.
    let mut command = world.command(
        HARNESS,
        &[
            "resource",
            "mcp",
            "--service",
            svc.as_str(),
            "--apply",
            "--grace",
            "2m",
            "--json",
        ],
    );
    command.env("HARNESS_NOW", &now);
    let out = command.output().unwrap();
    let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(doc["reclaimed"].as_array().unwrap().len(), 0, "{doc}");
    assert_eq!(doc["pending"].as_array().unwrap().len(), 0, "{doc}");
    assert_eq!(doc["count"].as_u64(), Some(0));
    let orphans = world.json(&["resource", "mcp", "--json"]);
    assert_eq!(orphans["receipts"]["total"].as_u64(), Some(0));
}

#[test]
fn a_server_whose_stdio_peer_is_still_held_by_a_live_consumer_stays_active() {
    let mut world = World::new("consumer");
    let svc = world.name("consumed");
    let mut client = world.spawn_client(&svc, true, &[]);
    let server = client.child_pid();
    // Hold the server's stdio peer ends through the client's FIFOs is not possible once the client
    // is gone; instead keep the client alive while a second shell also reads the same out.pipe.
    let dir = client.dir.clone();
    let holder = world
        .command(
            "sh",
            &[
                "-c",
                &format!(
                    "exec 5<>\"{}/in.pipe\" 6<>\"{}/out.pipe\"; echo held > \"{}/held.txt\"; exec /bin/sleep 600",
                    dir.display(),
                    dir.display(),
                    dir.display()
                ),
            ],
        )
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    world.until("second holder holds the pipes", || {
        dir.join("held.txt").exists()
    });
    let mut doc = Value::Null;
    world.until("the scan sees both holders of the stdio peer", || {
        doc = world.json(&["resource", "mcp", "--service", svc.as_str(), "--json"]);
        instance_pid(&doc, server).is_some_and(|row| {
            row["stdio"]["held_by"]
                .as_array()
                .is_some_and(|held| held.len() >= 2)
        })
    });
    let row = find_instance(&doc, server);
    let held_by = row["stdio"]["held_by"]
        .as_array()
        .expect("the scan that saw both holders still names them");
    assert!(
        held_by.len() >= 2,
        "both the client and the second holder hold the peer ends: {row}"
    );
    assert_eq!(row["stdio"]["shared"], true, "{row}");
    assert!(
        row["state"].as_str() == Some("shared") || row["state"] == "active",
        "{row}"
    );
    assert_eq!(row["eligible_for_reclaim"], false, "{row}");
    assert!(
        row["reason"].as_str().unwrap().contains("never reclaimed"),
        "{row}"
    );
    // --apply with zero grace does not reclaim a shared/active server.
    let doc = world.json(&[
        "resource",
        "mcp",
        "--service",
        svc.as_str(),
        "--apply",
        "--grace",
        "0s",
        "--json",
    ]);
    assert_eq!(doc["reclaimed"].as_array().unwrap().len(), 0, "{doc}");
    assert!(world.alive(server));
    let _ = world
        .command("kill", &["-9", &holder.id().to_string()])
        .status();
    let mut holder = holder;
    let _ = holder.wait();
    client.stop();
    world.kill(server);
    world.until("the stand-in exits", || !world.alive(server));
}

#[test]
fn a_receipt_for_a_reused_pid_is_stale_never_matched_and_leaves_the_process_alone() {
    let mut world = World::new("reuse");
    let svc = world.name("reused");
    let mut client = world.spawn_client(&svc, false, &[]);
    let server = client.child_pid();
    let receipt_id = "MC-20261229-reused1";
    let receipts = world.home.join("engineers/default/mcp-instances");
    std::fs::create_dir_all(&receipts).unwrap();
    // A receipt naming the live pid with a different start token: the number was reused.
    let receipt = serde_json::json!({
        "schema": "harness.mcp.receipt/v1",
        "id": receipt_id,
        "service": svc.as_str(),
        "pid": server,
        "started": "Mon Jan  1 00:00:00 2001",
        "parent_pid": 1,
        "parent_started": "",
        "parent_name": "init",
        "session": "",
        "command": "reused mcp -s user",
        "argv": ["reused", "mcp", "-s", "user"],
        "cwd": "/tmp",
        "created": "2026-12-29T00:00:00Z"
    });
    std::fs::write(
        receipts.join(format!("{receipt_id}.json")),
        serde_json::to_string_pretty(&receipt).unwrap(),
    )
    .unwrap();

    let mut doc = Value::Null;
    world.until("the reused-pid process is in the scan", || {
        doc = world.json(&["resource", "mcp", "--service", svc.as_str(), "--json"]);
        instance_pid(&doc, server).is_some()
    });
    let row = find_instance(&doc, server);
    assert_eq!(
        row["ownership"], "external",
        "a receipt with another start token never matches: {row}"
    );
    assert!(
        row["receipt"].is_null(),
        "a stale receipt is not attached to the reused-pid process: {row}"
    );
    assert_eq!(doc["receipts"]["matched"].as_u64(), Some(0), "{doc}");
    let stale = &doc["receipts"]["stale"][0];
    assert_eq!(stale["id"], receipt_id);
    assert!(
        stale["reason"].as_str().unwrap().contains("reused"),
        "{stale}"
    );

    // --apply with a zero grace prunes the stale receipt but never touches the live process.
    let doc = world.json(&[
        "resource",
        "mcp",
        "--service",
        svc.as_str(),
        "--apply",
        "--grace",
        "0s",
        "--json",
    ]);
    assert_eq!(doc["reclaimed"].as_array().unwrap().len(), 0, "{doc}");
    assert_eq!(
        doc["pruned_receipts"],
        serde_json::json!([receipt_id]),
        "{doc}"
    );
    assert!(
        world.alive(server),
        "the reused-pid process is not signalled"
    );
    assert!(
        !receipts.join(format!("{receipt_id}.json")).exists(),
        "the stale receipt is pruned"
    );
    let doc = world.json(&["resource", "mcp", "--service", svc.as_str(), "--json"]);
    assert_eq!(
        doc["receipts"]["stale"].as_array().unwrap().len(),
        0,
        "{doc}"
    );
    assert_eq!(find_instance(&doc, server)["ownership"], "external");
    client.stop();
    world.kill(server);
    world.until("the stand-in exits", || !world.alive(server));
}

#[test]
fn a_process_lease_also_marks_harness_management_and_is_released_when_due() {
    let mut world = World::new("lease");
    let svc = world.name("leased");
    let mut client = world.spawn_client(&svc, false, &[]);
    let server = client.child_pid();
    let text = world.ok(&[
        "lease",
        "add",
        "process",
        &server.to_string(),
        "--ttl",
        "2h",
        "--note",
        "test stand-in",
    ]);
    assert!(text.contains("holds process"), "{text}");
    let mut doc = Value::Null;
    world.until(
        "the leased live server is scanned as harness-managed",
        || {
            doc = world.json(&["resource", "mcp", "--service", svc.as_str(), "--json"]);
            instance_pid(&doc, server)
                .is_some_and(|row| row["ownership"] == "harness" && row["state"] == "active")
        },
    );
    let row = find_instance(&doc, server);
    assert_eq!(row["ownership"], "harness", "{row}");
    assert_eq!(row["state"], "active");
    assert_eq!(row["leases"][0]["held"], true);

    // Stop the client: the leased server is an orphan, kept while the lease holds.
    client.stop();
    world.until("the leased server is an orphan", || {
        let doc = world.json(&["resource", "mcp", "--service", svc.as_str(), "--json"]);
        instance_pid(&doc, server).is_some_and(|row| row["state"] == "orphan")
    });
    let mut doc = Value::Null;
    world.until("apply still sees the leased orphan", || {
        doc = world.json(&[
            "resource",
            "mcp",
            "--service",
            svc.as_str(),
            "--apply",
            "--grace",
            "0s",
            "--json",
        ]);
        instance_pid(&doc, server).is_some_and(|row| row["state"] == "orphan")
    });
    let row = find_instance(&doc, server);
    assert_eq!(row["state"], "orphan", "{row}");
    assert_eq!(
        row["eligible_for_reclaim"], false,
        "an active lease keeps the orphan: {row}"
    );
    assert!(
        row["reason"].as_str().unwrap().contains("active lease"),
        "{row}"
    );
    assert!(world.alive(server));

    // Expire the lease on a pinned clock: the grace is recorded at the first observation, and a
    // second --apply at a later clock releases the lease and reclaims the process.
    let expiry =
        chrono::DateTime::parse_from_rfc3339(row["leases"][0]["expires"].as_str().unwrap())
            .unwrap()
            .to_utc();
    let first = (expiry + chrono::Duration::seconds(5))
        .format("%Y-%m-%dT%H:%M:%SZ")
        .to_string();
    let mut command = world.command(
        HARNESS,
        &[
            "resource",
            "mcp",
            "--service",
            svc.as_str(),
            "--apply",
            "--grace",
            "0s",
            "--json",
        ],
    );
    command.env("HARNESS_NOW", &first);
    let out = command.output().unwrap();
    let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(doc["reclaimed"].as_array().unwrap().len(), 0, "{doc}");
    assert_eq!(doc["pending"][0]["since"], first, "{doc}");

    let second = (expiry + chrono::Duration::seconds(65))
        .format("%Y-%m-%dT%H:%M:%SZ")
        .to_string();
    let mut command = world.command(
        HARNESS,
        &[
            "resource",
            "mcp",
            "--service",
            svc.as_str(),
            "--apply",
            "--grace",
            "0s",
            "--json",
        ],
    );
    command.env("HARNESS_NOW", &second);
    let out = command.output().unwrap();
    let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
    let reclaimed = &doc["reclaimed"][0];
    assert_eq!(reclaimed["pid"].as_u64(), Some(server as u64), "{doc}");
    assert_eq!(reclaimed["via"], "lease", "{doc}");
    assert_eq!(reclaimed["ok"], true, "{doc}");
    world.until("leased orphan stopped", || !world.alive(server));
    let mut listed = world.command(HARNESS, &["lease", "list"]);
    listed.env("HARNESS_NOW", &second);
    let out = listed.output().unwrap();
    let listed = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(
        !listed.contains(&format!("process {server}")),
        "the lease is released: {listed}"
    );
}

#[test]
fn the_scan_is_read_only_and_leaves_existing_clients_able_to_call_tools() {
    let mut world = World::new("readonly");
    let svc = world.name("livecall");
    let mut client = world.spawn_client(&svc, true, &["--token", "do-not-print-this-token"]);
    let server = client.child_pid();
    let mut before = Value::Null;
    world.until("the live client server is in the scan", || {
        before = world.json(&["resource", "mcp", "--service", svc.as_str(), "--json"]);
        instance_pid(&before, server).is_some_and(|row| row["state"] == "active")
    });
    let after = world.json(&[
        "resource",
        "mcp",
        "--service",
        svc.as_str(),
        "--apply",
        "--grace",
        "0s",
        "--json",
    ]);
    let stable = |doc: &Value| -> Value {
        Value::Array(doc["instances"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|row| {
                serde_json::json!({
                    "pid": row["pid"], "started": row["started"], "ownership": row["ownership"],
                    "state": row["state"], "command": row["command"], "reason": row["reason"],
                    "eligible_for_reclaim": row["eligible_for_reclaim"], "receipt": row["receipt"],
                })
            })
            .collect::<Vec<_>>())
    };
    assert_eq!(
        stable(&before),
        stable(&after),
        "a live client is not touched by --apply and its row is unchanged"
    );
    assert_eq!(after["reclaimed"].as_array().unwrap().len(), 0, "{after}");
    assert_eq!(after["pending"].as_array().unwrap().len(), 0, "{after}");
    let before_text = serde_json::to_string(&before).unwrap();
    let reply = client.call();
    assert!(
        reply.contains("pong"),
        "the existing client still makes tool calls: {reply}"
    );
    assert!(world.alive(server));
    assert!(
        !before_text.contains("do-not-print"),
        "the secret token is redacted in every form: {before_text}"
    );
    client.stop();
    world.kill(server);
    world.until("the stand-in exits", || !world.alive(server));
}

#[test]
fn a_scan_in_a_scratch_home_never_marks_external_processes_reclaimable() {
    let world = World::new("guard");
    let doc = world.json(&["resource", "mcp", "--json"]);
    assert_eq!(doc["schema"], "harness.resource.mcp/v1");
    assert_eq!(doc["receipts"]["total"].as_u64(), Some(0));
    // Only harness-managed processes (a receipt or lease from this scratch home) can be eligible;
    // any real agent-tool process seen in the table is external and diagnose-only.
    for row in doc["instances"].as_array().into_iter().flatten() {
        if row["eligible_for_reclaim"] == true {
            assert_eq!(row["ownership"], "harness");
            assert!(
                !row["receipt"].is_null() || !row["leases"].as_array().unwrap().is_empty(),
                "{row}"
            );
        }
    }
}

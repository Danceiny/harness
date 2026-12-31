//! A change on another machine, through the real binary: the host, the rehearsal and the way back in the question, no
//! question for looking, and no second run while nobody knows how the first one ended. `ssh` is a stand-in that runs the
//! command in a directory of this test; `tests/remote-drill.sh` does the same against a real sshd.
#![cfg(unix)]

use std::fs;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

use serde_json::{json, Value};

const BIN: &str = env!("CARGO_BIN_EXE_harness");
const RESTART: &str = "ssh deploy@prod-1 'systemctl restart api'";

struct World {
    base: PathBuf,
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.base);
    }
}

impl World {
    fn new(name: &str) -> World {
        let base = std::env::temp_dir().join(format!("harness-far-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        for directory in ["home", "bin", "far", "repo/.harness"] {
            fs::create_dir_all(base.join(directory)).unwrap();
        }
        let world = World {
            base: fs::canonicalize(&base).unwrap(),
        };
        // The last word is the remote command. With `far/broken` there, the line drops after it ran.
        world.program(
            "ssh",
            "for word; do last=$word; done\ncd \"$(dirname \"$0\")/../far\" || exit 1\nsh -c \"$last\"; code=$?\n\
             if [ -e broken ]; then echo 'client_loop: send disconnect: Broken pipe' >&2; exit 255; fi\nexit $code",
        );
        world.program(
            "systemctl",
            "case \"$1\" in cat|status) echo \"api is $(cat state 2>/dev/null || echo old)\";; *) echo \"$1\" >> runs; echo new > state;; esac",
        );
        fs::write(
            world.base.join("repo/.harness/project.toml"),
            "[project]\nname = \"demo\"\n",
        )
        .unwrap();
        assert!(world
            .command("git")
            .args(["init", "-q"])
            .status()
            .unwrap()
            .success());
        assert!(world
            .run(&["task", "new", "Restart the API"])
            .status
            .success());
        world
    }

    fn program(&self, name: &str, body: &str) {
        let path = self.base.join("bin").join(name);
        fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    }

    fn command(&self, program: &str) -> Command {
        let mut command = Command::new(program);
        let path = format!(
            "{}:{}",
            self.base.join("bin").display(),
            std::env::var("PATH").unwrap()
        );
        command
            .env_clear()
            .env("HARNESS_PATIENCE", "600")
            .env("HARNESS_HOOK_TIMEOUT", "600")
            .env("PATH", path)
            .env("HOME", self.base.join("home"))
            .env("HARNESS_HOME", self.base.join("engineer"))
            .env("CLAUDECODE", "1")
            .current_dir(self.base.join("repo"))
            .stdin(Stdio::null());
        command
    }

    fn run(&self, args: &[&str]) -> Output {
        self.command(BIN).args(args).output().unwrap()
    }

    fn hook(&self, event: &str, more: Value) -> Output {
        let mut payload = json!({"session_id": "S1", "tool_name": "Bash", "tool_use_id": "T1", "cwd": self.base.join("repo")});
        payload
            .as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        let mut child = self
            .command(BIN)
            .args(["hook", event, "--agent", "claude"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(payload.to_string().as_bytes())
            .unwrap();
        child.wait_with_output().unwrap()
    }

    fn before(&self, command: &str) -> String {
        said(&self.hook("pre-tool", json!({"tool_input": {"command": command}})))
    }

    fn failed(&self, command: &str, error: &str) -> String {
        said(&self.hook(
            "post-tool-failure",
            json!({"tool_input": {"command": command}, "error": error}),
        ))
    }

    fn after(&self, command: &str) -> String {
        said(&self.hook("post-tool", json!({"tool_input": {"command": command}, "tool_response": {"stdout": "", "stderr": ""}})))
    }

    /// The id of the request a refusal names.
    fn request(&self, refusal: &str) -> String {
        let at = refusal
            .find("Request R-")
            .unwrap_or_else(|| panic!("no request in: {refusal}"))
            + "Request ".len();
        refusal[at..].split_whitespace().next().unwrap().to_string()
    }

    /// Runs a command as evidence; the id of the run.
    fn prove(&self, args: &[&str]) -> (String, String) {
        let out = said(&self.run(&[&["prove", "--"], args].concat()));
        let at = out
            .find("(E-")
            .unwrap_or_else(|| panic!("no run in: {out}"))
            + 1;
        (out[at..].split(')').next().unwrap().to_string(), out)
    }

    fn approve(&self, id: &str) {
        let mut command = self.command(BIN);
        command
            .env_remove("CLAUDECODE")
            .env("HARNESS_HUMAN_CHANNEL", "test");
        let out = command.args(["auth", "approve", id]).output().unwrap();
        assert!(out.status.success(), "{}", said(&out));
    }

    fn runs(&self) -> usize {
        fs::read_to_string(self.base.join("far/runs"))
            .unwrap_or_default()
            .lines()
            .count()
    }
}

fn said(out: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

fn channel(world: &World) {
    // The human answers through a channel of theirs.
    let file = fs::read_dir(world.base.join("engineer/engineers"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path()
        .join("engineer.toml");
    let text = fs::read_to_string(&file).unwrap_or_default();
    assert!(!text.contains("[auth]"), "{text}");
    fs::write(&file, format!("{text}\n[auth]\nchannels = [\"test\"]\n")).unwrap();
}

#[test]
fn a_change_on_another_machine_is_put_to_the_human_with_host_rehearsal_and_way_back() {
    let world = World::new("plan");
    let wrapped = world.before("harness prove -- ssh deploy@prod-1 'systemctl restart api'");
    assert!(
        wrapped.contains("changes another machine: prod-1"),
        "{wrapped}"
    );
    let refused = world.before(RESTART);
    assert!(
        refused.contains("changes another machine: prod-1") && refused.contains("--rehearsal"),
        "{refused}"
    );
    let id = world.request(&refused);
    let plan = |more: &[&str]| {
        said(
            &world.run(
                &[
                    &[
                        "auth",
                        "plan",
                        &id,
                        "--impact",
                        "The API is away for two seconds",
                        "--rollback",
                        "systemctl start api",
                    ],
                    more,
                ]
                .concat(),
            ),
        )
    };

    assert!(plan(&[]).contains("this changes prod-1: rehearse it there"));
    let (elsewhere, _) = world.prove(&["true"]);
    assert!(plan(&["--rehearsal", &elsewhere]).contains("did not run on prod-1"));
    let (look, _) = world.prove(&["ssh", "deploy@prod-1", "systemctl cat api"]);
    let shown = plan(&["--rehearsal", &look]);
    assert!(
        shown.contains("Host: prod-1")
            && shown.contains("| api is old")
            && shown.contains("exit 0"),
        "{shown}"
    );
    let (read, asker) = shown.split_once("Said by the agent, not checked:").unwrap();
    assert!(
        read.contains("Rehearsal:") && asker.contains("Impact:") && asker.contains("Rollback:"),
        "{shown}"
    );

    channel(&world);
    world.approve(&id);
    assert_eq!(world.before(RESTART), "", "approved: it runs");
}

#[test]
fn what_cannot_be_rehearsed_is_said_and_the_change_is_no_rehearsal() {
    let world = World::new("without");
    let id = world.request(&world.before(RESTART));
    let (itself, _) = world.prove(&["ssh", "deploy@prod-1", "systemctl restart api"]);
    let plan = |more: &[&str]| {
        said(
            &world.run(
                &[
                    &[
                        "auth",
                        "plan",
                        &id,
                        "--impact",
                        "The API is away",
                        "--rollback",
                        "systemctl start api",
                    ],
                    more,
                ]
                .concat(),
            ),
        )
    };
    assert!(plan(&["--rehearsal", &itself]).contains("is the change itself"));
    let shown = plan(&["--no-rehearsal", "systemctl has no dry run for a restart"]);
    assert!(
        shown.contains("NOT REHEARSED: systemctl has no dry run"),
        "{shown}"
    );
}

#[test]
fn looking_at_another_machine_asks_nothing() {
    let world = World::new("look");
    for command in [
        "ssh prod-1 uptime",
        "ssh prod-1 'systemctl status api; journalctl -u api | tail -20'",
        "ssh prod-1 'docker ps && docker logs api'",
        "ssh prod-1 'docker compose --dry-run up -d'",
        "ssh prod-1 'cat /etc/nginx/nginx.conf'",
    ] {
        assert_eq!(world.before(command), "", "{command}");
    }
}

#[test]
fn a_broken_connection_leaves_the_result_unknown_until_somebody_looks() {
    let world = World::new("broken");
    channel(&world);
    let ask = || {
        let id = world.request(&world.before(RESTART));
        world.run(&[
            "auth",
            "plan",
            &id,
            "--impact",
            "The API is away",
            "--rollback",
            "systemctl start api",
            "--no-rehearsal",
            "no dry run",
        ]);
        id
    };
    let id = ask();
    world.approve(&id);
    assert_eq!(world.before(RESTART), "");
    let told = world.failed(
        RESTART,
        "Exit code 255\nclient_loop: send disconnect: Broken pipe",
    );
    assert!(
        told.contains("Result unknown on prod-1") && told.contains("Do not run it again yet"),
        "{told}"
    );

    let held = world.before(RESTART);
    assert!(
        held.contains("the result of an earlier run on prod-1 is unknown"),
        "{held}"
    );
    assert!(
        world
            .before("ssh prod-1 'systemctl stop api'")
            .contains("is unknown"),
        "nor another change there"
    );
    assert!(
        world
            .before("ssh prod-2 'systemctl restart api'")
            .contains("Request R-"),
        "another host is asked about as ever"
    );

    // Something that shows nothing settles nothing, and neither does a look that failed the same way.
    world.after("ssh prod-1 true");
    world.failed(
        "ssh prod-1 'systemctl status api'",
        "Exit code 255\nssh: connect to host prod-1 port 22: Connection refused",
    );
    assert!(world.before(RESTART).contains("is unknown"));

    // `systemctl status` ends with 3 for a service that is down: that is an answer too.
    world.failed(
        "ssh deploy@prod-1 'systemctl status api'",
        "Exit code 3\napi is down",
    );
    let asked = world.before(RESTART);
    assert!(
        asked.contains("Request R-") && asked.contains("ran before, result unknown"),
        "{asked}"
    );
}

#[test]
fn a_recorded_run_that_lost_its_connection_says_so_and_is_not_repeated() {
    let world = World::new("record");
    fs::write(world.base.join("far/broken"), "").unwrap();
    let staging = ["ssh", "staging", "systemctl restart api"];
    let (_, out) = world.prove(&staging);
    assert!(
        out.contains("RESULT UNKNOWN(255)") && out.contains("Result unknown on staging"),
        "{out}"
    );
    assert_eq!(world.runs(), 1, "it did run there");
    // Staging asks nobody, and still the same command does not run twice blindly.
    assert!(world
        .before("ssh staging 'systemctl restart api'")
        .contains("is unknown"));
    assert_eq!(world.before("ssh staging 'systemctl start worker'"), "");
    fs::remove_file(world.base.join("far/broken")).unwrap();
    let (_, seen) = world.prove(&["ssh", "staging", "systemctl status api"]);
    assert!(seen.contains("api is new"), "{seen}");
    assert_eq!(world.before("ssh staging 'systemctl restart api'"), "");
}

/// dsh hands the refusal of a stop back as a prompt. That is no new word of the human: the gate gives way in the end.
#[test]
fn a_refused_stop_that_comes_back_as_a_prompt_does_not_start_the_count_again() {
    let world = World::new("stop");
    let mut refused = 0;
    for _ in 0..20 {
        let out = world.hook("stop", json!({}));
        if out.status.code() != Some(2) {
            assert!((1..=12).contains(&refused), "refused {refused} times");
            return;
        }
        refused += 1;
        world.hook(
            "prompt",
            json!({"prompt": String::from_utf8_lossy(&out.stderr)}),
        );
    }
    panic!("the stop was refused {refused} times and would be for ever");
}

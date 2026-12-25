//! Two machines and the git repository between them, through the real binary: what one engineer knows reaches
//! the other machine on the human's word, shows what came of it, and can be taken back.
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::{json, Value};

struct World(PathBuf);

impl World {
    fn new(name: &str) -> World {
        let world = World(std::env::temp_dir().join(format!("harness-{name}-{}", std::process::id())));
        std::fs::create_dir_all(&world.0).unwrap();
        world.git(&world.0, &["init", "-q", "--bare", "-b", "main", "between.git"]);
        world
    }

    fn git(&self, at: &Path, args: &[&str]) {
        let who = ["-c", "user.name=t", "-c", "user.email=t@example.invalid"];
        let done = Command::new("git").args(who).args(args).current_dir(at).env("GIT_CONFIG_GLOBAL", "/dev/null").status().unwrap();
        assert!(done.success(), "{args:?}");
    }

    /// One machine: a home and a clone of the same project of its own.
    fn machine(&self, name: &str) -> Machine {
        let at = self.0.join(name);
        std::fs::create_dir_all(at.join("repo")).unwrap();
        let machine = Machine(at);
        self.git(&machine.repo(), &["init", "-q", "-b", "main"]);
        machine.run(&["setup", "--name", name]);
        machine.run(&["init", "--verify", "true", "--id", "demo"]);
        self.git(&machine.repo(), &["add", "-A"]);
        self.git(&machine.repo(), &["commit", "-q", "-m", "x"]);
        let message = json!({"session_id": "s1", "cwd": machine.repo(), "prompt": "yes, share it"}).to_string();
        assert!(machine.told(&["hook", "prompt", "--agent", "claude"], &message).0.contains("M-1"));
        machine.run(&["inbox", "triage", "M-1", "--kind", "other"]);
        machine
    }

    fn between(&self) -> String {
        self.0.join("between.git").display().to_string()
    }
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct Machine(PathBuf);

impl Machine {
    fn repo(&self) -> PathBuf {
        self.0.join("repo")
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_harness"));
        command.args(args).current_dir(self.repo()).env_clear().env("PATH", std::env::var("PATH").unwrap());
        command.env("HOME", self.0.join("user")).env("HARNESS_HOME", self.0.join("home")).env("GIT_CONFIG_GLOBAL", "/dev/null");
        command.env("GIT_CONFIG_NOSYSTEM", "1").env("CLAUDECODE", "1").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        command
    }

    fn told(&self, args: &[&str], input: &str) -> (String, Option<i32>) {
        let mut child = self.command(args).spawn().unwrap();
        let _ = child.stdin.take().unwrap().write_all(input.as_bytes());
        let out = child.wait_with_output().unwrap();
        (format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)), out.status.code())
    }

    fn run(&self, args: &[&str]) -> String {
        let (said, code) = self.told(args, "");
        assert_eq!(code, Some(0), "{args:?}\n{said}");
        said
    }

    fn sync(&self) -> String {
        self.run(&["exchange", "sync"])
    }

    fn join(&self, world: &World) -> String {
        let name = self.0.file_name().unwrap().to_str().unwrap();
        self.run(&["exchange", "join", &world.between(), "--as", name, "--from", "M-1"])
    }
}

#[test]
fn what_one_machine_knows_reaches_another_and_can_be_taken_back() {
    let world = World::new("exchange");
    let (ada, bob) = (world.machine("ada"), world.machine("bob"));
    assert!(ada.told(&["memory", "share", "x", "--to", "@bob"], "").1 != Some(0));
    let (said, code) = ada.told(&["exchange", "join", &world.between()], "");
    assert!(code == Some(4) && said.contains("whoever can push to it can put text in front of"), "{said}");
    assert!(ada.told(&["exchange", "join", "https://me:secret@example.invalid/x.git", "--from", "M-1"], "").0.contains("written down"));
    assert!(ada.join(&world).contains("as @ada"));
    assert!(bob.join(&world).contains("1 other(s) there"));
    ada.sync();
    assert!(ada.run(&["exchange", "list"]).contains("@bob: last synced"));

    ada.run(&["lesson", "add", "Round once, at the end"]);
    ada.run(&["memory", "add", "--type", "reference", "--name", "staging", "Staging resets at 02:00 UTC"]);
    ada.run(&["memory", "add", "--type", "reference", "--name", "ports", "The API listens on 8081"]);
    bob.run(&["memory", "add", "--type", "reference", "--name", "staging", "Mine"]);
    bob.run(&["memory", "add", "--type", "reference", "--name", "api-port", "The API listens on 8081"]);
    std::fs::write(ada.repo().join("money.md"), "# Moving money\n\n1. Write the ledger line first.\n").unwrap();
    ada.run(&["playbook", "add", "money", "--file", "money.md", "--title", "Moving money", "--when", "refunds"]);
    std::fs::remove_file(ada.repo().join("money.md")).unwrap();
    let id = |said: &str, start: &str| said.split(|c: char| !c.is_ascii_alphanumeric() && c != '-').find(|word| word.starts_with(start)).unwrap().to_string();
    let run = id(&ada.run(&["prove", "--", "true"]), "E-");
    let task = id(&ada.run(&["task", "new", "Sort", "--check", "sorted :: true", "--due", "2h"]), "T-");
    ada.run(&["checkpoint", "-m", "sorted"]);
    ada.run(&["done", "--summary", "Sorted by name"]);

    let lesson = ["lesson", "share", "L-1", "--to", "@bob", "--run", &run];
    let (said, code) = ada.told(&lesson, "");
    assert!(code == Some(4) && said.contains("to @bob") && said.contains("it leaves this machine"), "{said}");
    ada.sync();
    assert!(!bob.sync().contains("From @ada"), "nothing leaves before the human says so");
    assert!(ada.told(&["memory", "share", "staging", "--to", "@cy", "--from", "M-1"], "").0.contains("no @cy in the repository"));
    ada.run(&[&lesson[..], &["--from", "M-1"]].concat());
    ada.run(&["memory", "share", "staging", "--to", "@all", "--from", "M-1"]);
    ada.run(&["memory", "share", "ports", "--to", "@bob", "--from", "M-1"]);
    ada.run(&["playbook", "share", "money", "--to", "@bob", "--task", &task, "--from", "M-1"]);
    ada.sync();
    assert!(ada.run(&["lesson", "shared"]).contains("@bob: not taken in yet"));

    let said = bob.sync();
    assert!(said.contains("staging, here ada-1-staging") && said.contains("known here already as api-port"), "{said}");
    let brief = bob.run(&["brief"]);
    assert!(brief.contains("Round once, at the end (L-1, from @ada)") && brief.contains("Staging resets at 02:00 UTC (ada-1-staging, from @ada)"), "{brief}");
    assert!(bob.run(&["playbook"]).contains("Moving money (from @ada)"));
    assert!(bob.run(&["playbook", "money"]).contains("ledger line first"));
    assert!(bob.told(&["memory", "share", "ada-1-staging", "--to", "@ada", "--from", "M-1"], "").0.contains("came from @ada"));
    assert!(!bob.sync().contains("From @ada"), "a second sync changes nothing");
    ada.sync();
    assert!(ada.run(&["lesson", "shared"]).contains("no task closed since"));
    assert!(ada.run(&["playbook", "shared"]).contains("opened 1 time(s)"));
    let page = ada.run(&["memory", "shared"]);
    assert!(page.contains("@bob (ada-1-staging, since ") && page.contains("@bob: knew it already"), "{page}");

    // An update needs the human's word again, and lands under the same name.
    ada.run(&["memory", "add", "--type", "reference", "--name", "staging", "Staging resets at 03:00 UTC"]);
    ada.sync();
    assert!(!bob.sync().contains("changed"));
    assert!(ada.run(&["memory", "shared"]).contains("you changed yours since"));
    ada.run(&["memory", "share", "staging", "--to", "@bob", "--from", "M-1"]);
    ada.sync();
    assert!(bob.sync().contains("ada-1-staging is up to date"));
    assert!(bob.run(&["memory", "show", "ada-1-staging"]).contains("03:00"));

    // What the receiver rewrote is theirs; what they removed is not put back.
    bob.run(&["memory", "add", "--type", "reference", "--name", "ada-1-staging", "Never resets"]);
    bob.run(&["playbook", "rm", "money"]);
    let said = bob.sync();
    assert!(!said.contains("From @ada"), "{said}");
    ada.sync();
    assert!(ada.run(&["playbook", "shared"]).contains("@bob: removed or rewritten there"));

    for args in [&["lesson", "withdraw", "L-1"][..], &["memory", "withdraw", "staging"], &["memory", "withdraw", "ports"], &["playbook", "withdraw", "money"]] {
        assert!(ada.run(args).contains("at their next sync"));
    }
    ada.sync();
    assert!(bob.sync().contains("@ada took L-1 back"));
    assert!(!bob.run(&["brief"]).contains("Round once"));
    assert!(bob.run(&["memory", "show", "ada-1-staging"]).contains("Never resets"));
    assert!(bob.run(&["memory", "show", "api-port"]).contains("8081"), "what was bob's own stays");
}

#[test]
fn another_machine_can_break_neither_the_home_nor_the_sync() {
    let world = World::new("exchange-odd");
    let (ada, bob) = (world.machine("ada"), world.machine("bob"));
    ada.join(&world);
    bob.join(&world);

    // Both at once: whoever is second starts again from what the first pushed.
    ada.run(&["memory", "add", "--type", "reference", "--name", "one", "One"]);
    ada.run(&["memory", "share", "one", "--to", "@all", "--from", "M-1"]);
    let children: Vec<_> = [&ada, &bob, &ada, &bob].iter().map(|machine| machine.command(&["exchange", "sync"]).spawn().unwrap()).collect();
    for child in children {
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    }
    bob.sync();
    assert!(bob.run(&["memory", "show", "one"]).contains("One"));

    // From a git hook, whose variables point at the user's repository: that one is left alone.
    std::fs::write(ada.repo().join("mine.txt"), "not committed").unwrap();
    let dir = ada.repo().join(".git");
    let mut hooked = ada.command(&["exchange", "sync"]);
    hooked.env("GIT_DIR", &dir).env("GIT_INDEX_FILE", dir.join("index")).env("GIT_WORK_TREE", ada.repo());
    let out = hooked.output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(ada.repo().join("mine.txt").is_file() && ada.repo().join(".harness/project.toml").is_file());

    // Somebody who can push writes what harness never would.
    let evil = world.0.join("evil");
    world.git(&world.0, &["clone", "-q", &world.between(), "evil"]);
    let given = |name: &str, kind: &str, sort: &str, text: &str| json!({"kind": kind, "name": name, "to": ["all"], "text": text, "project": "*", "sort": sort, "title": "t", "when": "w"});
    let write = |id: &str, value: &Value| {
        std::fs::create_dir_all(evil.join(id)).unwrap();
        std::fs::write(evil.join(id).join("given.json"), value.to_string()).unwrap();
    };
    write("mal", &json!({"schema": "harness.exchange/v1", "key": "k", "given": [
        given("../../../engineer", "playbook", "", "climbs"),
        given("testing", "playbook", "", "stands in for one that ships"),
        given("two\nlines", "memory", "reference", "breaks the front matter"),
        given("person", "memory", "user", "about a person"),
        given("long", "playbook", "", &"x".repeat(20_000)),
    ]}));
    write("later", &json!({"schema": "harness.exchange/v9", "given": [given("n", "memory", "reference", "new")]}));
    std::fs::create_dir_all(evil.join("broken")).unwrap();
    std::fs::write(evil.join("broken/given.json"), "{").unwrap();
    std::os::unix::fs::symlink("/etc", evil.join("link")).unwrap();
    world.git(&evil, &["add", "-A"]);
    world.git(&evil, &["commit", "-q", "-m", "odd"]);
    world.git(&evil, &["push", "-q", "origin", "HEAD:main"]);
    let said = bob.sync();
    assert_eq!(said.matches("not taken in").count(), 3, "{said}");
    assert!(said.contains("@later is not read") && said.contains("@broken is not read"), "{said}");
    let list = bob.run(&["playbook"]);
    assert!(list.contains("  engineer ") && list.contains("  mal-1-testing "), "{list}");
    assert!(bob.run(&["whoami"]).contains("bob"));
    let brief = bob.run(&["brief"]);
    assert!(!brief.contains("about a person") && !brief.contains("breaks the front matter"), "{brief}");

    // A directory that can no longer be read takes nothing away; one that is gone does.
    std::fs::write(evil.join("mal/given.json"), "{").unwrap();
    world.git(&evil, &["pull", "-q", "--rebase", "--autostash", "origin", "main"]);
    world.git(&evil, &["commit", "-qam", "odd"]);
    world.git(&evil, &["push", "-q", "origin", "HEAD:main"]);
    bob.sync();
    assert!(bob.run(&["playbook"]).contains("mal-1-testing"));

    // The same name is another engineer's; and an agent does not write where harness keeps what was let out.
    let cy = world.machine("cy");
    let (said, code) = cy.told(&["exchange", "join", &world.between(), "--as", "bob", "--from", "M-1"], "");
    assert!(code != Some(0) && said.contains("another engineer"), "{said}");
    bob.run(&["exchange", "leave"]);
    let list = bob.run(&["playbook"]);
    assert!(!list.contains("mal-1-testing"), "{list}");
    assert!(bob.told(&["memory", "show", "one"], "").1 != Some(0));
    ada.sync();
    assert!(!ada.run(&["exchange", "list"]).contains("@bob"));
    assert!(bob.run(&["exchange", "list"]).contains("Not joined"));
}

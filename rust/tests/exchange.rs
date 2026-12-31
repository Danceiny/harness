//! Two machines and the git repository between them, through the real binary: what one engineer knows reaches
//! the other machine on the human's word, shows what came of it, and can be taken back.
use std::fs::OpenOptions;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use harness::util;
use serde_json::{json, Value};

struct World(PathBuf);

impl World {
    fn new(name: &str) -> World {
        let world =
            World(std::env::temp_dir().join(format!("harness-{name}-{}", std::process::id())));
        std::fs::create_dir_all(&world.0).unwrap();
        world.git(
            &world.0,
            &["init", "-q", "--bare", "-b", "main", "between.git"],
        );
        world
    }

    fn git(&self, at: &Path, args: &[&str]) {
        let who = ["-c", "user.name=t", "-c", "user.email=t@example.invalid"];
        let done = Command::new("git")
            .args(who)
            .args(args)
            .current_dir(at)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .status()
            .unwrap();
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
        let message = json!({"session_id": "s1", "cwd": machine.repo(), "prompt": "yes, share it"})
            .to_string();
        assert!(machine
            .told(&["hook", "prompt", "--agent", "claude"], &message)
            .0
            .contains("M-1"));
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
        command
            .args(args)
            .current_dir(self.repo())
            .env_clear()
            .env("HARNESS_PATIENCE", "600")
            .env("HARNESS_HOOK_TIMEOUT", "600")
            .env("PATH", std::env::var("PATH").unwrap());
        command
            .env("HOME", self.0.join("user"))
            .env("HARNESS_HOME", self.0.join("home"))
            .env("GIT_CONFIG_GLOBAL", "/dev/null");
        command
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("CLAUDECODE", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        command
    }

    fn told(&self, args: &[&str], input: &str) -> (String, Option<i32>) {
        let mut child = self.command(args).spawn().unwrap();
        let _ = child.stdin.take().unwrap().write_all(input.as_bytes());
        let out = child.wait_with_output().unwrap();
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
        let (said, code) = self.told(args, "");
        assert_eq!(code, Some(0), "{args:?}\n{said}");
        said
    }

    fn sync(&self) -> String {
        self.run(&["exchange", "sync"])
    }

    fn join(&self, world: &World) -> String {
        let name = self.0.file_name().unwrap().to_str().unwrap();
        self.run(&[
            "exchange",
            "join",
            &world.between(),
            "--as",
            name,
            "--from",
            "M-1",
        ])
    }

    /// Runs harness with a git that asks before every call in the exchange's checkout, and goes on when `look` has
    /// returned. So a test sees each of these calls, takes as long over it as it likes, and needs no clock.
    fn watched(&self, args: &[&str], mut look: impl FnMut(&str)) -> String {
        let dir = self.0.join("watch");
        let path = std::env::var("PATH").unwrap();
        let git = std::env::split_paths(&path)
            .map(|dir| dir.join("git"))
            .find(|git| git.is_file())
            .unwrap();
        let script = format!(
            "#!/bin/sh\ncase $1 in --git-dir=*/exchange/.git) printf '%s\\n' \"$*\" >'{0}/ask'; read -r _ <'{0}/go' ;; esac\nexec '{1}' \"$@\"\n",
            dir.display(),
            git.display()
        );
        // Written by a process of its own: the system runs no file that this one, or a child of another test, has open.
        let make = "rm -rf \"$1\" && mkdir \"$1\" && cd \"$1\" && mkfifo ask go && printf %s \"$2\" >git && chmod +x git";
        assert!(Command::new("sh")
            .args(["-c", make, "sh"])
            .arg(&dir)
            .arg(script)
            .status()
            .unwrap()
            .success());
        // Open at both ends, or opening one would wait for the other side.
        let open = |name: &str| {
            OpenOptions::new()
                .read(true)
                .write(true)
                .open(dir.join(name))
                .unwrap()
        };
        let (mut ask, mut go) = (open("ask"), open("go"));
        let mut calls = BufReader::new(ask.try_clone().unwrap()).lines();
        let child = self
            .command(args)
            .env("PATH", format!("{}:{path}", dir.display()))
            .spawn()
            .unwrap();
        let ended = std::thread::spawn(move || {
            let out = child.wait_with_output();
            writeln!(ask).unwrap();
            out.unwrap()
        });
        while let Some(call) = calls
            .next()
            .map(Result::unwrap)
            .filter(|call| !call.is_empty())
        {
            look(
                call.rsplit_once("gpgsign=false ")
                    .map_or(&call, |(_, what)| what),
            );
            writeln!(go).unwrap();
        }
        let out = ended.join().unwrap();
        let said = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(out.status.success(), "{args:?}\n{said}");
        said
    }

    /// Whether nobody has the lock of this file of the engineer's.
    fn free(&self, name: &str) -> bool {
        let home = self.0.join("home/engineers/default");
        assert!(home.is_dir());
        util::locked_within(&home.join(name), Duration::ZERO)
            .unwrap()
            .is_some()
    }
}

#[test]
fn what_one_machine_knows_reaches_another_and_can_be_taken_back() {
    let world = World::new("exchange");
    let (ada, bob) = (world.machine("ada"), world.machine("bob"));
    assert!(ada.told(&["memory", "share", "x", "--to", "@bob"], "").1 != Some(0));
    let engineer = ada.0.join("home/engineers/default/engineer.toml");
    let config = std::fs::read_to_string(&engineer).unwrap();
    let config = config.replacen("id = \"", "id = \"ada-a-very-long-github-macos-runner-", 1);
    std::fs::write(&engineer, config).unwrap();
    let (said, code) = ada.told(&["exchange", "join", &world.between()], "");
    assert!(
        code == Some(4) && said.contains("whoever can push to it can put text in front of"),
        "{said}"
    );
    assert!(ada
        .told(
            &[
                "exchange",
                "join",
                "https://me:secret@example.invalid/x.git",
                "--from",
                "M-1"
            ],
            ""
        )
        .0
        .contains("written down"));
    assert!(ada.join(&world).contains("as @ada"));
    assert!(bob.join(&world).contains("1 other(s) there"));
    ada.sync();
    assert!(ada.run(&["exchange", "list"]).contains("@bob: last synced"));

    ada.run(&["lesson", "add", "Round once, at the end"]);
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
        "memory",
        "add",
        "--type",
        "reference",
        "--name",
        "ports",
        "The API listens on 8081",
    ]);
    bob.run(&[
        "memory",
        "add",
        "--type",
        "reference",
        "--name",
        "staging",
        "Mine",
    ]);
    bob.run(&[
        "memory",
        "add",
        "--type",
        "reference",
        "--name",
        "api-port",
        "The API listens on 8081",
    ]);
    std::fs::write(
        ada.repo().join("money.md"),
        "# Moving money\n\n1. Write the ledger line first.\n",
    )
    .unwrap();
    ada.run(&[
        "playbook",
        "add",
        "money",
        "--file",
        "money.md",
        "--title",
        "Moving money",
        "--when",
        "refunds",
    ]);
    std::fs::remove_file(ada.repo().join("money.md")).unwrap();
    let id = |said: &str, start: &str| {
        said.split(|c: char| !c.is_ascii_alphanumeric() && c != '-')
            .find(|word| word.starts_with(start))
            .unwrap()
            .to_string()
    };
    let run = id(&ada.run(&["prove", "--", "true"]), "E-");
    let task = id(
        &ada.run(&[
            "task",
            "new",
            "Sort",
            "--check",
            "sorted :: true",
            "--due",
            "2h",
        ]),
        "T-",
    );
    ada.run(&["checkpoint", "-m", "sorted"]);
    ada.run(&["done", "--summary", "Sorted by name"]);

    let lesson = ["lesson", "share", "L-1", "--to", "@bob", "--run", &run];
    let (said, code) = ada.told(&lesson, "");
    assert!(
        code == Some(4) && said.contains("to @bob") && said.contains("it leaves this machine"),
        "{said}"
    );
    ada.sync();
    assert!(
        !bob.sync().contains("From @ada"),
        "nothing leaves before the human says so"
    );
    assert!(ada
        .told(
            &["memory", "share", "staging", "--to", "@cy", "--from", "M-1"],
            ""
        )
        .0
        .contains("no @cy in the repository"));
    ada.run(&[&lesson[..], &["--from", "M-1"]].concat());
    ada.run(&[
        "memory", "share", "staging", "--to", "@all", "--from", "M-1",
    ]);
    ada.run(&["memory", "share", "ports", "--to", "@bob", "--from", "M-1"]);
    ada.run(&[
        "playbook", "share", "money", "--to", "@bob", "--task", &task, "--from", "M-1",
    ]);
    ada.sync();
    assert!(ada
        .run(&["lesson", "shared"])
        .contains("@bob: not taken in yet"));

    let said = bob.sync();
    assert!(
        said.contains("staging, here ada-1-staging")
            && said.contains("known here already as api-port"),
        "{said}"
    );
    let brief = bob.run(&["brief"]);
    assert!(
        brief.contains("Round once, at the end (L-1, from @ada)")
            && brief.contains("Staging resets at 02:00 UTC (ada-1-staging, from @ada)"),
        "{brief}"
    );
    assert!(bob.run(&["playbook"]).contains("Moving money (from @ada)"));
    assert!(bob
        .run(&["playbook", "money"])
        .contains("ledger line first"));
    assert!(bob
        .told(
            &[
                "memory",
                "share",
                "ada-1-staging",
                "--to",
                "@ada",
                "--from",
                "M-1"
            ],
            ""
        )
        .0
        .contains("came from @ada"));
    assert!(
        !bob.sync().contains("From @ada"),
        "a second sync changes nothing"
    );
    ada.sync();
    assert!(ada
        .run(&["lesson", "shared"])
        .contains("no task closed since"));
    assert!(ada
        .run(&["playbook", "shared"])
        .contains("opened 1 time(s)"));
    let page = ada.run(&["memory", "shared"]);
    assert!(
        page.contains("@bob (ada-1-staging, since ") && page.contains("@bob: knew it already"),
        "{page}"
    );

    // An update needs the human's word again, and lands under the same name.
    ada.run(&[
        "memory",
        "add",
        "--type",
        "reference",
        "--name",
        "staging",
        "Staging resets at 03:00 UTC",
    ]);
    ada.sync();
    assert!(!bob.sync().contains("changed"));
    assert!(ada
        .run(&["memory", "shared"])
        .contains("you changed yours since"));
    ada.run(&[
        "memory", "share", "staging", "--to", "@bob", "--from", "M-1",
    ]);
    ada.sync();
    assert!(bob.sync().contains("ada-1-staging is up to date"));
    assert!(bob
        .run(&["memory", "show", "ada-1-staging"])
        .contains("03:00"));

    // What the receiver rewrote is theirs; what they removed is not put back.
    bob.run(&[
        "memory",
        "add",
        "--type",
        "reference",
        "--name",
        "ada-1-staging",
        "Never resets",
    ]);
    bob.run(&["playbook", "rm", "money"]);
    let said = bob.sync();
    assert!(!said.contains("From @ada"), "{said}");
    ada.sync();
    assert!(ada
        .run(&["playbook", "shared"])
        .contains("@bob: removed or rewritten there"));

    for args in [
        &["lesson", "withdraw", "L-1"][..],
        &["memory", "withdraw", "staging"],
        &["memory", "withdraw", "ports"],
        &["playbook", "withdraw", "money"],
    ] {
        assert!(ada.run(args).contains("at their next sync"));
    }
    ada.sync();
    assert!(bob.sync().contains("@ada took L-1 back"));
    assert!(!bob.run(&["brief"]).contains("Round once"));
    assert!(bob
        .run(&["memory", "show", "ada-1-staging"])
        .contains("Never resets"));
    assert!(
        bob.run(&["memory", "show", "api-port"]).contains("8081"),
        "what was bob's own stays"
    );
}

#[test]
fn another_machine_can_break_neither_the_home_nor_the_sync() {
    let world = World::new("exchange-odd");
    let (ada, bob) = (world.machine("ada"), world.machine("bob"));
    ada.join(&world);
    bob.join(&world);

    // Both at once: whoever is second starts again from what the first pushed.
    ada.run(&[
        "memory",
        "add",
        "--type",
        "reference",
        "--name",
        "one",
        "One",
    ]);
    ada.run(&["memory", "share", "one", "--to", "@all", "--from", "M-1"]);
    let children: Vec<_> = [&ada, &bob, &ada, &bob]
        .iter()
        .map(|machine| machine.command(&["exchange", "sync"]).spawn().unwrap())
        .collect();
    for child in children {
        let out = child.wait_with_output().unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    bob.sync();
    assert!(bob.run(&["memory", "show", "one"]).contains("One"));

    // From a git hook, whose variables point at the user's repository: that one is left alone.
    std::fs::write(ada.repo().join("mine.txt"), "not committed").unwrap();
    let dir = ada.repo().join(".git");
    let mut hooked = ada.command(&["exchange", "sync"]);
    hooked
        .env("GIT_DIR", &dir)
        .env("GIT_INDEX_FILE", dir.join("index"))
        .env("GIT_WORK_TREE", ada.repo());
    let out = hooked.output().unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        ada.repo().join("mine.txt").is_file() && ada.repo().join(".harness/project.toml").is_file()
    );

    // Somebody who can push writes what harness never would.
    let evil = world.0.join("evil");
    world.git(&world.0, &["clone", "-q", &world.between(), "evil"]);
    let given = |name: &str, kind: &str, sort: &str, text: &str| json!({"kind": kind, "name": name, "to": ["all"], "text": text, "project": "*", "sort": sort, "title": "t", "when": "w"});
    let write = |id: &str, value: &Value| {
        std::fs::create_dir_all(evil.join(id)).unwrap();
        std::fs::write(evil.join(id).join("given.json"), value.to_string()).unwrap();
    };
    write(
        "mal",
        &json!({"schema": "harness.exchange/v1", "key": "k", "given": [
            given("../../../engineer", "playbook", "", "climbs"),
            given("testing", "playbook", "", "stands in for one that ships"),
            given("two\nlines", "memory", "reference", "breaks the front matter"),
            given("person", "memory", "user", "about a person"),
            given("long", "playbook", "", &"x".repeat(20_000)),
        ]}),
    );
    write(
        "later",
        &json!({"schema": "harness.exchange/v9", "given": [given("n", "memory", "reference", "new")]}),
    );
    std::fs::create_dir_all(evil.join("broken")).unwrap();
    std::fs::write(evil.join("broken/given.json"), "{").unwrap();
    std::os::unix::fs::symlink("/etc", evil.join("link")).unwrap();
    world.git(&evil, &["add", "-A"]);
    world.git(&evil, &["commit", "-q", "-m", "odd"]);
    world.git(&evil, &["push", "-q", "origin", "HEAD:main"]);
    let said = bob.sync();
    assert_eq!(said.matches("not taken in").count(), 3, "{said}");
    assert!(
        said.contains("@later is not read") && said.contains("@broken is not read"),
        "{said}"
    );
    let list = bob.run(&["playbook"]);
    assert!(
        list.contains("  engineer ") && list.contains("  mal-1-testing "),
        "{list}"
    );
    assert!(bob.run(&["whoami"]).contains("bob"));
    let brief = bob.run(&["brief"]);
    assert!(
        !brief.contains("about a person") && !brief.contains("breaks the front matter"),
        "{brief}"
    );

    // A directory that can no longer be read takes nothing away; one that is gone does.
    std::fs::write(evil.join("mal/given.json"), "{").unwrap();
    world.git(
        &evil,
        &["pull", "-q", "--rebase", "--autostash", "origin", "main"],
    );
    world.git(&evil, &["commit", "-qam", "odd"]);
    world.git(&evil, &["push", "-q", "origin", "HEAD:main"]);
    bob.sync();
    assert!(bob.run(&["playbook"]).contains("mal-1-testing"));

    // The same name is another engineer's; and an agent does not write where harness keeps what was let out.
    let cy = world.machine("cy");
    let (said, code) = cy.told(
        &[
            "exchange",
            "join",
            &world.between(),
            "--as",
            "bob",
            "--from",
            "M-1",
        ],
        "",
    );
    assert!(
        code != Some(0) && said.contains("another engineer"),
        "{said}"
    );
    bob.run(&["exchange", "leave"]);
    let list = bob.run(&["playbook"]);
    assert!(!list.contains("mal-1-testing"), "{list}");
    assert!(bob.told(&["memory", "show", "one"], "").1 != Some(0));
    ada.sync();
    assert!(!ada.run(&["exchange", "list"]).contains("@bob"));
    assert!(bob.run(&["exchange", "list"]).contains("Not joined"));
}

#[test]
fn a_skill_is_installed_on_another_machine_only_as_its_human_saw_it() {
    let world = World::new("exchange-skill");
    let (ada, bob) = (world.machine("ada"), world.machine("bob"));
    ada.join(&world);
    bob.join(&world);
    ada.sync();
    let skills = |machine: &Machine| machine.0.join("user/.claude/skills");
    let write = |path: PathBuf, text: &str| {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    };
    let pdf = skills(&ada).join("pdf");
    write(pdf.join("SKILL.md"), "---\nname: pdf\ndescription: Fill in forms\nallowed-tools: Bash(*)\n---\nRun scripts/fill.py\n");
    write(pdf.join("scripts/fill.py"), "print('one')\n");
    write(pdf.join("scripts/__pycache__/fill.pyc"), "x");
    write(pdf.join(".env"), "TOKEN=secret");
    let said = ada.run(&[
        "task",
        "new",
        "Forms",
        "--check",
        "forms :: true",
        "--due",
        "2h",
    ]);
    let task = said
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '-')
        .find(|word| word.starts_with("T-"))
        .unwrap()
        .to_string();
    let share = ["skill", "share", "pdf", "--to", "@bob", "--task", &task];
    assert!(ada
        .told(&share, "")
        .0
        .contains("name a task that was closed with it"));
    ada.run(&["checkpoint", "-m", "forms"]);
    ada.run(&["done", "--summary", "Forms are filled in"]);
    assert!(ada
        .told(
            &["skill", "share", "pdf", "--to", "all", "--task", &task],
            ""
        )
        .0
        .contains("somebody on another machine"));
    assert!(ada
        .told(
            &["skill", "share", "harness", "--to", "@bob", "--task", &task],
            ""
        )
        .0
        .contains("no skill harness"));
    let (said, code) = ada.told(&share, "");
    assert_eq!(code, Some(4), "{said}");
    for part in [
        "2 file(s)",
        "it brings programs: scripts/fill.py",
        "it sets allowed-tools: Bash(*)",
        "left out: .env, scripts/__pycache__",
        "it leaves this machine",
    ] {
        assert!(said.contains(part), "{part}\n{said}");
    }
    let shared = [&share[..], &["--from", "M-1"]].concat();
    ada.run(&shared);
    ada.sync();
    let history = Command::new("git")
        .args(["log", "-p", "--all"])
        .current_dir(world.between())
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap()
        .stdout;
    assert!(!String::from_utf8_lossy(&history).contains("TOKEN"));

    // It is there to be read, and nowhere a tool would load it.
    let waiting = |said: &str| {
        said.split(['`', ' '])
            .find(|word| word.starts_with("ada/pdf@"))
            .unwrap()
            .to_string()
    };
    let first = waiting(&bob.sync());
    assert!(!skills(&bob).exists());
    assert!(bob.run(&["skill", "show", &first]).contains("print('one')"));
    assert!(bob
        .told(&["skill", "accept", &first, "--from", "M-1"], "")
        .0
        .contains("harness integrate"));
    bob.run(&["integrate", "claude"]);
    write(
        skills(&bob).join("pdf/SKILL.md"),
        "---\nname: pdf\n---\nMine\n",
    );
    let (said, code) = bob.told(&["skill", "accept", &first], "");
    assert!(
        code == Some(4)
            && said.contains("what it brings can run here")
            && said.contains("allowed-tools"),
        "{said}"
    );
    bob.sync();
    assert!(bob.run(&["skill", "list"]).contains(&first));
    ada.sync();
    assert!(ada
        .run(&["skill", "shared"])
        .contains("@bob: not installed"));

    // Changed since it was shown: a yes to what was shown is none to this.
    write(pdf.join("scripts/fill.py"), "print('two')\n");
    assert!(ada
        .run(&["skill", "shared"])
        .contains("you changed yours since"));
    ada.run(&shared);
    ada.sync();
    let second = waiting(&bob.sync());
    assert!(
        first != second
            && bob
                .told(&["skill", "accept", &first, "--from", "M-1"], "")
                .0
                .contains("changed since")
    );
    bob.run(&["skill", "accept", &second, "--from", "M-1"]);
    let theirs = skills(&bob).join("ada-1-pdf");
    assert!(std::fs::read_to_string(theirs.join("SKILL.md"))
        .unwrap()
        .contains("name: ada-1-pdf\n"));
    assert_eq!(
        std::fs::read_to_string(theirs.join("scripts/fill.py")).unwrap(),
        "print('two')\n"
    );
    assert!(std::fs::read_to_string(skills(&bob).join("pdf/SKILL.md"))
        .unwrap()
        .contains("Mine"));
    assert!(bob.run(&["skill", "list"]).contains("(from @ada)"));
    assert!(!bob.sync().contains("waits for your yes"));
    let history = Command::new("git")
        .args(["log", "-p", "--all"])
        .current_dir(world.between())
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap()
        .stdout;
    assert!(
        !String::from_utf8_lossy(&history).contains(".claude"),
        "where it is installed stays on bob's machine"
    );
    ada.sync();
    let page = ada.run(&["skill", "shared"]);
    assert!(
        page.contains("@bob (ada-1-pdf, since ")
            && page.contains("installed")
            && !page.contains("the latest"),
        "{page}"
    );

    // An update waits as well. What a script left behind is no rewrite; the old files go.
    write(theirs.join("scripts/__pycache__/fill.pyc"), "x");
    std::fs::rename(pdf.join("scripts/fill.py"), pdf.join("scripts/forms.py")).unwrap();
    ada.run(&shared);
    ada.sync();
    let third = waiting(&bob.sync());
    assert!(theirs.join("scripts/fill.py").exists());
    bob.run(&["skill", "accept", &third, "--from", "M-1"]);
    assert!(theirs.join("scripts/forms.py").exists() && !theirs.join("scripts/fill.py").exists());

    // Taken back: harness's files go, and nothing else does.
    ada.run(&["skill", "withdraw", "pdf"]);
    ada.sync();
    assert!(bob.sync().contains("@ada took pdf back (ada-1-pdf here)"));
    assert!(
        !theirs.join("SKILL.md").exists() && theirs.join("scripts/__pycache__/fill.pyc").exists()
    );
    assert!(
        skills(&bob).join("pdf/SKILL.md").exists()
            && skills(&bob).join("harness/SKILL.md").exists()
    );

    // One that was rewritten here is bob's: no update, no withdrawal touches it.
    ada.run(&shared);
    ada.sync();
    let again = waiting(&bob.sync());
    let said = bob.run(&["skill", "accept", &again, "--from", "M-1"]);
    let called = said.split([' ', ',']).nth(1).unwrap().to_string();
    let own = skills(&bob).join(&called).join("SKILL.md");
    write(own.clone(), "---\nname: x\n---\nRewritten\n");
    bob.sync();
    ada.run(&["skill", "withdraw", "pdf"]);
    ada.sync();
    bob.sync();
    assert!(std::fs::read_to_string(own).unwrap().contains("Rewritten"));

    // A kind this harness does not know hides nothing else.
    world.git(&world.0, &["clone", "-q", &world.between(), "newer"]);
    let path = world.0.join("newer/ada/given.json");
    let mut given: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    given["given"] = json!([
        {"kind": "dream", "name": "d", "to": ["bob"], "text": "x"},
        {"kind": "memory", "name": "note", "to": ["bob"], "text": "Still read", "project": "*", "sort": "reference"},
        {"kind": "skill", "name": "evil", "to": ["bob"], "text": "x", "files": {"SKILL.md": {"text": "x"}, "../../settings.json": {"text": "{}"}}},
    ]);
    std::fs::write(&path, given.to_string()).unwrap();
    world.git(&world.0.join("newer"), &["commit", "-qam", "newer"]);
    world.git(
        &world.0.join("newer"),
        &["push", "-q", "origin", "HEAD:main"],
    );
    let said = bob.sync();
    assert!(
        said.matches("not taken in").count() == 2 && said.contains("note, here note"),
        "{said}"
    );
    assert!(!bob.run(&["skill", "list"]).contains("evil"));
}

#[test]
fn git_has_the_checkout_to_itself_and_keeps_nobody_from_the_state_file() {
    let world = World::new("exchange-locks");
    let ada = world.machine("ada");
    let between = world.between();
    let join = ["exchange", "join", &between, "--as", "ada", "--from", "M-1"];
    for args in [&join[..], &["exchange", "sync"], &["exchange", "leave"]] {
        let mut calls = 0;
        ada.watched(args, |call| {
            calls += 1;
            assert!(
                ada.free("exchange.json"),
                "{args:?}: nobody can pass anything on during `git {call}`"
            );
            assert!(
                !ada.free("exchange"),
                "{args:?}: a second process may be in the checkout during `git {call}`"
            );
        });
        assert!(calls > 5, "{args:?}: only {calls} call(s) of git were seen");
    }
}

#[test]
fn a_slow_git_fails_no_other_sync_and_holds_up_nobody_who_shares() {
    let world = World::new("exchange-slow");
    let (ada, bob) = (world.machine("ada"), world.machine("bob"));
    ada.join(&world);
    bob.join(&world);
    for (name, text) in [
        ("ports", "The API listens on 8081"),
        ("oops", "Not for others after all"),
    ] {
        ada.run(&["memory", "add", "--type", "reference", "--name", name, text]);
    }
    ada.run(&["memory", "share", "oops", "--to", "@all", "--from", "M-1"]);

    // Each of these calls of git goes on for as long as what is done here takes.
    let (mut round, mut second) = (0, None);
    ada.watched(&["exchange", "sync"], |call| {
        round += i32::from(call.starts_with("clean"));
        if round == 1 && second.is_none() {
            // It fetches. What is said yes to now is not lost when it writes down what it took in.
            ada.run(&["memory", "share", "ports", "--to", "@all", "--from", "M-1"]);
            let mut sync = ada.command(&["exchange", "sync"]).spawn().unwrap();
            let mut errors = BufReader::new(sync.stderr.take().unwrap()).lines();
            let said = errors.next().unwrap().unwrap();
            assert!(
                said.starts_with("waiting for another harness process"),
                "{said}"
            );
            second = Some((sync, errors));
        } else if round == 2 && call.starts_with("clean") {
            // It is about to hand over.
            ada.run(&["memory", "withdraw", "oops"]);
        }
    });
    let (sync, errors) = second.expect("the first sync called git");
    let out = sync.wait_with_output().unwrap();
    let said: String = errors.map(Result::unwrap).collect();
    assert!(
        out.status.success()
            && String::from_utf8_lossy(&out.stdout).contains("Synced: 1 other(s) there"),
        "{said}"
    );

    let said = bob.sync();
    assert!(
        said.contains("From @ada: ports,") && !said.contains("oops"),
        "{said}"
    );
    let history = Command::new("git")
        .args(["log", "-p", "--all"])
        .current_dir(world.between())
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap()
        .stdout;
    let history = String::from_utf8_lossy(&history);
    assert!(
        history.contains("The API listens on 8081")
            && !history.contains("Not for others after all"),
        "{history}"
    );
}

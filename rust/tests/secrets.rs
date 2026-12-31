//! `harness secret` end to end with the real binary and made-up credentials: what is asked, what a yes is good
//! for, and that no value reaches the output or anything harness writes.
#![cfg(unix)]

use std::fs;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const BIN: &str = env!("CARGO_BIN_EXE_harness");
const VALUE: &str = "f4ke/Cred+ential==42";
const ASK: i32 = 3;

struct World {
    base: PathBuf,
    now: String,
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.base);
    }
}

impl World {
    /// A repository with one open task, and the credentials `db` (a command prints it), `prod` and `bare`.
    fn new(name: &str) -> World {
        let base =
            std::env::temp_dir().join(format!("harness-secrets-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(base.join("home")).unwrap();
        let world = World {
            base: fs::canonicalize(&base).unwrap(),
            now: "2026-01-05T10:00:00Z".to_string(),
        };
        fs::create_dir_all(world.repo().join(".harness")).unwrap();
        world.project("");
        fs::write(world.repo().join("a.txt"), "one\n").unwrap();
        for args in [
            &["init", "-q", "-b", "main"][..],
            &["add", "-A"],
            &["commit", "-qm", "init"],
        ] {
            assert!(world.command("git").args(args).status().unwrap().success());
        }
        // Outside harness's home, as the keychain is, so that a search of that home finds only leaks.
        let keep = world.base.join("keep.sh");
        fs::write(&keep, format!("#!/bin/sh\necho '{VALUE}'\n")).unwrap();
        fs::set_permissions(&keep, fs::Permissions::from_mode(0o755)).unwrap();
        let home = world.base.join("engineer/engineers/default");
        fs::create_dir_all(&home).unwrap();
        fs::write(
            home.join("policy.toml"),
            format!(
                "[secret.db]\nfrom = \"command:{0}\"\nenv = \"DB\"\npurpose = \"staging migrations\"\n\
                 [secret.prod]\nfrom = \"command:{0}\"\nproduction = true\n[secret.bare]\nfrom = \"env:NOT_SET_ANYWHERE\"\n",
                keep.display()
            ),
        )
        .unwrap();
        world.ok(&["task", "new", "Migrate"]);
        world
    }

    fn repo(&self) -> PathBuf {
        self.base.join("repo")
    }

    fn project(&self, more: &str) {
        fs::write(
            self.repo().join(".harness/project.toml"),
            format!("[project]\nid = \"demo\"\n{more}"),
        )
        .unwrap();
    }

    fn command(&self, program: &str) -> Command {
        let mut command = Command::new(program);
        command
            .current_dir(self.repo())
            .env_clear()
            .env("HARNESS_PATIENCE", "600")
            .env("HARNESS_HOOK_TIMEOUT", "600")
            .env("PATH", std::env::var("PATH").unwrap())
            .env("HOME", self.base.join("home"))
            .env("HARNESS_HOME", self.base.join("engineer"))
            .env("HARNESS_NOW", &self.now)
            .env("TZ", "UTC")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@example.com")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@example.com")
            .stdin(Stdio::null());
        command
    }

    /// The exit code, and both streams.
    fn run(&self, args: &[&str]) -> (i32, String) {
        let out = self.command(BIN).args(args).output().unwrap();
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        (out.status.code().unwrap_or(-1), text)
    }

    fn ok(&self, args: &[&str]) -> String {
        let (code, text) = self.run(args);
        assert_eq!(code, 0, "harness {args:?}: {text}");
        text
    }

    fn id(&self, title: &str) -> String {
        let list: serde_json::Value =
            serde_json::from_str(&self.ok(&["task", "list", "--json"])).unwrap();
        let rows = list
            .as_array()
            .or_else(|| list["tasks"].as_array())
            .unwrap();
        rows.iter().find(|row| row["title"] == title).unwrap()["id"]
            .as_str()
            .unwrap()
            .to_string()
    }

    fn task(&self, title: &str, more: &[&str]) -> String {
        self.ok(&[&["task", "new", title][..], more].concat());
        self.id(title)
    }

    /// `harness secret run --use <name> <more> -- sh -c <script>`
    fn uses(&self, name: &str, more: &[&str], script: &str) -> (i32, String) {
        let mut args = vec!["secret", "run", "--use", name];
        args.extend(more);
        args.extend(["--", "sh", "-c", script]);
        self.run(&args)
    }

    /// What the human types in the chat; the number of the message.
    fn says(&self, text: &str) -> String {
        let mut child = self
            .command(BIN)
            .args(["hook", "prompt", "--agent", "claude"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let payload =
            serde_json::json!({"session_id": "front", "cwd": self.repo(), "prompt": text});
        child
            .stdin
            .take()
            .unwrap()
            .write_all(payload.to_string().as_bytes())
            .unwrap();
        assert!(child.wait_with_output().unwrap().status.success());
        let inbox = self.ok(&["inbox", "list", "--all"]);
        let numbers = inbox.split("M-").skip(1);
        let last = numbers
            .filter_map(|rest| {
                rest.split(|c: char| !c.is_ascii_digit())
                    .next()?
                    .parse::<u32>()
                    .ok()
            })
            .max();
        format!("M-{}", last.expect("the message is logged"))
    }

    /// The human approves the request that `text` shows, with the words it asks for.
    fn approve(&self, text: &str) {
        let answer = text
            .split_once("without backticks:\n")
            .and_then(|(_, rest)| rest.lines().next())
            .unwrap_or_else(|| panic!("no request in {text}"));
        self.says(answer);
    }

    fn allow(&self, name: &str, more: &[&str], script: &str) {
        let (code, text) = self.uses(name, more, script);
        assert_eq!(code, ASK, "{text}");
        self.approve(&text);
        let (code, text) = self.uses(name, more, script);
        assert_eq!(code, 0, "{text}");
    }

    /// Every file under harness's home and the repository that holds `needle`.
    fn holding(&self, needle: &str) -> Vec<PathBuf> {
        fn walk(dir: &Path, needle: &[u8], found: &mut Vec<PathBuf>) {
            for entry in fs::read_dir(dir).unwrap().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    walk(&path, needle, found);
                } else if fs::read(&path)
                    .unwrap_or_default()
                    .windows(needle.len())
                    .any(|part| part == needle)
                {
                    found.push(path);
                }
            }
        }
        let mut found = Vec::new();
        walk(&self.base.join("engineer"), needle.as_bytes(), &mut found);
        walk(&self.repo(), needle.as_bytes(), &mut found);
        found
    }
}

#[test]
fn a_value_reaches_the_command_and_nothing_else() {
    let world = World::new("leak");
    let encoded = "ZjRrZS9DcmVkK2VudGlhbD09NDI="; // VALUE in Base64
    let script = "test ${#DB} = 20 || exit 9; echo \"echo $DB\"; echo \"error: $DB refused\" >&2; printf %s \"$DB\" | base64; exit 7";
    let (code, text) = world.uses("db", &[], script);
    assert_eq!(code, ASK, "{text}");
    assert!(
        text.contains("staging migrations")
            && text.contains("until the task closes, for this command only"),
        "{text}"
    );
    world.approve(&text);
    let (code, text) = world.uses("db", &[], script);
    assert_eq!(code, 7, "the command's own exit code: {text}");
    assert!(
        text.contains("echo [secret:db]") && text.contains("error: [secret:db] refused"),
        "{text}"
    );
    assert!(
        !text.contains(VALUE) && !text.contains(&encoded[..20]),
        "{text}"
    );

    // As evidence, and with harness itself inside the command.
    let inner = format!("{BIN} prove -- sh -c 'echo inner $DB'");
    world.allow("db", &[], &inner);
    let id = world.id("Migrate");
    world.ok(&["handoff"]);
    let bundle = world.ok(&["task", "export", &id]);
    assert!(!bundle.contains(VALUE));
    assert_eq!(
        world.holding("inner [secret:db]").len(),
        1,
        "the evidence log was written"
    );
    for needle in [VALUE, &encoded[..20]] {
        assert_eq!(world.holding(needle), Vec::<PathBuf>::new());
    }

    let list = world.ok(&["secret", "list"]);
    assert!(
        list.contains("last used: 2026-01-05T10:00:00Z") && list.contains("allowed: task"),
        "{list}"
    );
}

#[test]
fn a_yes_is_for_one_command_of_one_task_until_it_is_taken_back() {
    let world = World::new("scope");
    world.allow("db", &[], "true");
    assert_eq!(
        world.uses("db", &[], "true").0,
        0,
        "it holds while the task is open"
    );
    let (code, text) = world.uses("db", &[], "echo other");
    assert_eq!(code, ASK, "another command: {text}");
    assert!(text.contains("Nothing ran"), "{text}");

    world.ok(&["secret", "revoke", "db"]);
    assert_eq!(world.uses("db", &[], "true").0, ASK, "taken back");
    let (code, text) = world.uses("db", &[], "true");
    assert_eq!(code, ASK);
    world.approve(&text);
    world.ok(&["secret", "revoke", "db"]);
    assert_eq!(
        world.uses("db", &[], "true").0,
        ASK,
        "a yes nobody used is taken back too"
    );

    world.approve(&world.uses("db", &[], "true").1);
    assert_eq!(world.uses("db", &[], "true").0, 0);
    let other = world.task("Another", &[]);
    assert_eq!(
        world.uses("db", &["--task", &other], "true").0,
        ASK,
        "another task"
    );
}

#[test]
fn the_humans_words_make_it_longer_or_wider_and_an_agents_do_not() {
    let mut world = World::new("words");
    world.project("[secrets]\nfor = \"2h\"\n");
    let (code, text) = world.uses("db", &["--commands", "any"], "true");
    assert!(code == 1 && text.contains("--from M-n"), "{text}");
    assert!(world
        .uses("db", &["--for", "3h"], "true")
        .1
        .contains("--from M-n"));
    world.allow("db", &[], "true");
    // The yes itself says nothing about how far it goes, and the agent does not get to read more into it.
    let (code, text) = world.uses("db", &["--commands", "any", "--from", "M-1"], "echo a");
    assert!(code == 1 && text.contains("answers a request"), "{text}");
    let word = world.says("the staging db is fine for everything today");
    assert_eq!(
        world
            .uses(
                "db",
                &["--commands", "any", "--for", "today", "--from", &word],
                "echo a"
            )
            .0,
        0
    );
    assert_eq!(world.uses("db", &[], "echo b").0, 0, "any command now");
    world.now = "2026-01-05T23:00:00Z".to_string();
    assert_eq!(
        world.uses("db", &[], "echo c").0,
        0,
        "longer than the baseline"
    );
    world.now = "2026-01-06T00:00:01Z".to_string();
    assert_eq!(
        world.uses("db", &[], "echo c").0,
        ASK,
        "and over at midnight"
    );
    // Naming the same message again does not start a new day.
    let (code, text) = world.uses(
        "db",
        &["--commands", "any", "--for", "today", "--from", &word],
        "echo c",
    );
    assert!(
        code == ASK && text.contains("fine for everything today"),
        "{text}"
    );
}

#[test]
fn an_agent_can_take_less_and_the_latest_word_holds() {
    let mut world = World::new("less");
    let first = world.says("use the staging db for anything in this task");
    world.allow("db", &["--commands", "any", "--from", &first], "true");
    let later = world.says("only for one more hour please");
    assert_eq!(
        world
            .uses(
                "db",
                &["--commands", "any", "--for", "1h", "--from", &later],
                "true"
            )
            .0,
        0
    );
    let (code, text) = world.uses("db", &["--commands", "any", "--from", &first], "true");
    assert!(
        code == 1 && text.contains("the latest word holds"),
        "{text}"
    );
    assert_eq!(world.uses("db", &["--for", "10m"], "true").0, 0);
    world.now = "2026-01-05T10:11:00Z".to_string();
    assert_eq!(
        world.uses("db", &[], "true").0,
        ASK,
        "the agent's own ten minutes"
    );
}

#[test]
fn a_deadline_or_a_riskier_change_ends_a_yes_early() {
    let mut world = World::new("tighter");
    world.project("[risk.high]\npath = [\"db/**\"]\nrun = [\"true\"]\n");
    for args in [&["add", "-A"][..], &["commit", "-qm", "risk"]] {
        assert!(world.command("git").args(args).status().unwrap().success());
    }
    let task = world.task("Due soon", &["--due", "1h"]);
    let task = ["--task", task.as_str()];
    world.allow("db", &task, "true");
    fs::create_dir_all(world.repo().join("db")).unwrap();
    fs::write(world.repo().join("db/schema.sql"), "x\n").unwrap();
    let (code, text) = world.uses("db", &task, "true");
    assert_eq!(code, ASK, "the change reached a high-risk path: {text}");
    world.approve(&text);
    assert_eq!(world.uses("db", &task, "true").0, 0);
    world.now = "2026-01-05T11:00:00Z".to_string();
    assert_eq!(
        world.uses("db", &task, "true").0,
        ASK,
        "the deadline came first"
    );
}

#[test]
fn production_asks_every_time_with_a_plan_and_its_name() {
    let world = World::new("production");
    let word = world.says("prod is fine for everything today");
    for _ in 0..2 {
        let (code, text) = world.uses(
            "prod",
            &["--commands", "any", "--for", "today", "--from", &word],
            "echo $PROD",
        );
        assert_eq!(code, ASK, "{text}");
        let id = text
            .split("R-")
            .nth(1)
            .map(|rest| format!("R-{}", &rest[..15]))
            .unwrap();
        let planned = world
            .run(&[
                "auth",
                "plan",
                &id,
                "--impact",
                "reads one table",
                "--no-rollback",
                "a read changes nothing",
            ])
            .1;
        assert!(planned.contains(&format!("approve {id} prod")), "{planned}");
        world.says(&format!("approve {id}"));
        assert_eq!(
            world
                .uses(
                    "prod",
                    &["--commands", "any", "--for", "today", "--from", &word],
                    "echo $PROD"
                )
                .0,
            ASK,
            "without its name"
        );
        world.says(&format!("approve {id} prod"));
        let (code, text) = world.uses(
            "prod",
            &["--commands", "any", "--for", "today", "--from", &word],
            "echo $PROD",
        );
        assert!(code == 0 && text.contains("[secret:prod]"), "{text}");
    }
}

#[test]
fn a_missing_value_says_what_the_human_runs_and_keeps_the_yes() {
    let world = World::new("missing");
    world.approve(&world.uses("bare", &["--for", "once"], "true").1);
    for _ in 0..2 {
        let (code, text) = world.uses("bare", &["--for", "once"], "true");
        assert!(
            code == 1
                && text.contains("export NOT_SET_ANYWHERE=")
                && text.contains("Do not ask for the value here"),
            "{text}"
        );
    }
    let (code, text) = world.uses("nobody", &[], "true");
    assert!(
        code == 1 && text.contains("harness auth policy --edit"),
        "{text}"
    );
    // Reading one to look at it is the human's, in their own terminal.
    assert_eq!(world.run(&["secret", "check", "db"]).0, 4);
}

#[test]
fn a_value_is_masked_however_the_command_spells_or_cuts_it() {
    let world = World::new("spelled");
    let key = [
        "-----BEGIN KEY-----",
        "MIIEvQIBADANBgkqhkiG9w0B",
        "AAAAbbbbCCCCddddEEEE1234",
        "-----END KEY-----",
    ];
    fs::write(world.base.join("key"), key.join("\n")).unwrap();
    let policy = world.base.join("engineer/engineers/default/policy.toml");
    let more = format!(
        "\n[secret.key]\nfrom = \"command:cat {}\"\nenv = \"KEY\"\n",
        world.base.join("key").display()
    );
    fs::OpenOptions::new()
        .append(true)
        .open(policy)
        .unwrap()
        .write_all(more.as_bytes())
        .unwrap();
    for (name, script, leaks) in [
        // VALUE after `u:`, `us:` and `use:`, in Base64: the three ways it can fall.
        (
            "db",
            r#"for p in u: us: use:; do printf %s "$p$DB" | base64; done"#,
            &[
                "RrZS9DcmVkK2VudGlhb",
                "Y0a2UvQ3JlZCtlbnRpY",
                "ZjRrZS9DcmVkK2VudGlhb",
            ][..],
        ),
        (
            "db",
            r#"printf %s "$DB" | od -An -v -tx1 | tr -d ' \n'"#,
            &["66346b652f437265642b"],
        ),
        (
            "db",
            r#"printf %s "$DB" | sed 's/+/%2B/;s/\//%2F/;s/=/%3D/g'"#,
            &["f4ke%2FCred%2Bential"],
        ),
        (
            "db",
            r#"printf %s "${DB%ential*}"; sleep 0.2; echo "${DB#*Cred+}""#,
            &["f4ke", "ential"],
        ),
        ("db", "set -x; : \"$DB\"", &["Cred+ential"]),
        ("key", r#"echo "$KEY"; echo "$KEY" | tail -n 2"#, &key[1..3]),
    ] {
        world.allow(name, &[], script);
        let (_, text) = world.uses(name, &[], script);
        assert!(
            text.contains(&format!("[secret:{name}]")),
            "{script}: {text}"
        );
        for leak in leaks {
            assert!(!text.contains(leak), "{script}: {leak} in {text}");
        }
    }
}

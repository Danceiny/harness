//! Seven kinds of engineer, one piece of work each, through the real binary: what each is asked, what it
//! is not asked, and a change of wording, which asks nobody for anything.
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const BASICS: [&str; 18] = [
    "scope",
    "reproduced",
    "measured",
    "tested",
    "reviewed",
    "debt",
    "rollback",
    "rollout",
    "decided",
    "observed",
    "agreed",
    "adoption",
    "worth",
    "parts",
    "accepted",
    "versions",
    "timeline",
    "aftermath",
];

struct World(PathBuf);

impl World {
    fn new(position: &str) -> Self {
        // Two tests can be about the same position, and run at the same time.
        static MADE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let made = MADE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "harness-positions-{position}-{}-{made}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("repo")).unwrap();
        let world = World(dir);
        for args in [
            &["init", "-q", "-b", "main"][..],
            &["config", "user.email", "a@example.invalid"],
            &["config", "user.name", "t"],
        ] {
            assert!(Command::new("git")
                .args(args)
                .current_dir(world.repo())
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .status()
                .unwrap()
                .success());
        }
        world.run(&["setup", "--name", "ada", "--as", position]);
        world.run(&["init", "--verify", "true", "--id", "demo"]);
        world.commit();
        world
    }

    fn repo(&self) -> PathBuf {
        self.0.join("repo")
    }

    fn output(&self, args: &[&str]) -> (bool, String) {
        let out = Command::new(env!("CARGO_BIN_EXE_harness"))
            .args(args)
            .current_dir(self.repo())
            .env_clear()
            .env("HARNESS_PATIENCE", "600")
            .env("PATH", std::env::var("PATH").unwrap())
            .env("HOME", self.0.join("user"))
            .env("HARNESS_HOME", self.0.join("home"))
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("CLAUDECODE", "1")
            .stdin(Stdio::null())
            .output()
            .unwrap();
        (
            out.status.success(),
            format!(
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            ),
        )
    }

    fn run(&self, args: &[&str]) -> String {
        let (passed, said) = self.output(args);
        assert!(passed, "{args:?}\n{said}");
        said
    }

    fn commit(&self) {
        for args in [
            &["add", "-A"][..],
            &["commit", "-q", "--allow-empty", "-m", "x"],
        ] {
            assert!(Command::new("git")
                .args(args)
                .current_dir(self.repo())
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .status()
                .unwrap()
                .success());
        }
    }

    fn write(&self, file: &str, text: &str) {
        let path = self.repo().join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    /// The basics that are open once a new task at `layer` has changed `files`, and all that was said.
    fn asked(&self, title: &str, layer: &str, files: &[&str]) -> (String, String) {
        let mut args = vec![
            "task",
            "new",
            title,
            "--dod",
            "it works",
            "--due",
            "2h",
            "--no-focus",
        ];
        if !layer.is_empty() {
            args.extend(["--layer", layer]);
        }
        let said = self.run(&args);
        let id = said
            .split(|c: char| c.is_whitespace() || "()`".contains(c))
            .find(|word| word.starts_with("T-"))
            .unwrap()
            .to_string();
        for file in files {
            self.write(file, title);
        }
        let said = self.output(&["dod", "check", "--no-run", "-t", &id]).1;
        let ids = said
            .lines()
            .filter_map(|line| line.trim().strip_prefix("FAIL"))
            .filter_map(|line| line.split_whitespace().next());
        let open = ids
            .filter(|id| BASICS.contains(id))
            .collect::<Vec<_>>()
            .join(" ");
        self.commit();
        (open, said)
    }
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn one(position: &str, title: &str, layer: &str, files: &[&str], owed: &str) -> (World, String) {
    let world = World::new(position);
    let (open, said) = world.asked(title, layer, files);
    assert_eq!(open, owed, "{position}\n{said}");
    let (open, said) = world.asked("Reword the button", "", &["src/button.tsx"]);
    assert!(open.is_empty(), "{position}: wording\n{said}");
    (world, said)
}

/// Whatever somebody works as, a schema asks for the same.
fn schema_is_asked_of_everybody(world: &World) {
    let (open, said) = world.asked("Store partial refunds", "", &["db/migrations/2_add.sql"]);
    assert_eq!(open, "tested reviewed rollback decided", "{said}");
}

#[test]
fn a_founder_looks_after_a_release_and_has_no_other_team_to_agree_with() {
    let (world, _) = one(
        "founder",
        "Partial refund",
        "module",
        &["src/orders.ts"],
        "scope tested rollback observed",
    );
    let (open, said) = world.asked("Split billing out", "system", &["src/plans.ts"]);
    assert_eq!(open, "scope tested rollback decided observed", "{said}");
    schema_is_asked_of_everybody(&world);
}

#[test]
fn an_engineer_in_a_large_organization_answers_for_the_contract_and_the_layer_stays_theirs() {
    let (world, _) = one(
        "ic",
        "Partial refund",
        "module",
        &["src/orders.ts"],
        "scope tested rollback",
    );
    // What a change touches is its risk. It says nothing about the layer: that is how somebody thinks about the work.
    let (open, said) = world.asked("Add a refund field", "", &["api/openapi.yaml"]);
    assert_eq!(open, "reviewed decided", "{said}");
    assert!(!said.contains("--layer"), "{said}");
    // Taking a stated layer down asks for less, so an agent cannot.
    world.run(&[
        "task",
        "new",
        "Rework search",
        "--dod",
        "x",
        "--layer",
        "system",
    ]);
    let (passed, said) = world.output(&["task", "edit", "--layer", "task"]);
    assert!(!passed && said.contains("the human's word"), "{said}");
    world.run(&["task", "edit", "--layer", "P8"]);
    schema_is_asked_of_everybody(&world);
}

#[test]
fn the_owner_of_a_direction_sees_which_part_nobody_carries() {
    let (world, _) = one(
        "owner",
        "Checkout v2",
        "module",
        &["src/orders.ts"],
        "scope tested rollback decided observed",
    );
    world.run(&[
        "task",
        "new",
        "Refunds this quarter",
        "--dod",
        "buyers refund a part",
        "--dod",
        "finance sees it",
        "--due",
        "5d",
    ]);
    world.run(&[
        "task",
        "fork",
        "Refund service",
        "--carries",
        "D1",
        "--dod",
        "x",
        "--due",
        "2d",
        "--no-focus",
    ]);
    let said = world.run(&["task", "plan"]);
    assert!(
        said.contains("carries D1") && said.contains("## Nobody carries\n- D2 finance sees it"),
        "{said}"
    );
    let said = world.output(&["dod", "check", "--no-run"]).1;
    assert!(said.contains("nobody carries D2 finance sees it"), "{said}");
}

#[test]
fn a_lead_sees_what_is_late_and_who_must_answer_and_not_what_is_fine() {
    let (world, _) = one(
        "lead",
        "One login for two teams",
        "system",
        &["src/orders.ts"],
        "scope tested reviewed rollback rollout decided observed agreed",
    );
    world.run(&[
        "task",
        "new",
        "Move the search index",
        "--dod",
        "x",
        "--due",
        "3d",
    ]);
    world.run(&[
        "ask",
        "add",
        "Which week can the data team move?",
        "--who",
        "Li Si",
    ]);
    world.run(&[
        "task",
        "new",
        "Everything is fine here",
        "--dod",
        "x",
        "--due",
        "9d",
        "--no-focus",
    ]);
    let said = world.run(&["task", "plan", "--all"]);
    assert!(
        said.contains("Which week can the data team move? (Li Si"),
        "{said}"
    );
    assert!(!said.contains("Everything is fine here"), "{said}");
}

#[test]
fn an_engineer_at_the_customers_names_who_confirmed_which_version() {
    let (world, said) = one(
        "field",
        "Export for the plant",
        "module",
        &["src/export.ts"],
        "scope tested rollback accepted",
    );
    assert!(!said.contains("## Acceptance"), "{said}");
    schema_is_asked_of_everybody(&world);
}

#[test]
fn a_cio_is_asked_what_it_is_worth_and_nothing_about_code_when_none_changed() {
    let (world, _) = one(
        "cio",
        "Replace the ticket system",
        "system",
        &["plans/tickets.md"],
        "decided worth",
    );
    let said = world.run(&["report"]);
    assert!(said.to_lowercase().contains("business"), "{said}");
}

#[test]
fn software_on_devices_names_the_versions_tried_together_and_goes_out_in_steps() {
    let (world, _) = one(
        "device",
        "Pair over Bluetooth",
        "module",
        &["app/pair.kt"],
        "scope tested rollback rollout observed versions",
    );
    schema_is_asked_of_everybody(&world);
}

#[test]
fn only_the_human_says_what_somebody_works_as() {
    let world = World::new("none");
    let engineer =
        || std::fs::read_to_string(find(&world.0.join("home"), "engineer.toml")).unwrap();
    assert!(engineer().contains("works_as = \"\""));
    let (passed, said) = world.output(&["engineer", "as", "cio"]);
    assert!(
        !passed && said.contains("the human's to say") && engineer().contains("works_as = \"\""),
        "{said}"
    );
    let said = world.run(&["engineer", "as"]);
    assert_eq!(
        said.lines()
            .filter(|line| line.contains("reports for"))
            .count(),
        7,
        "{said}"
    );
}

fn find(dir: &Path, name: &str) -> PathBuf {
    let mut next = vec![dir.to_path_buf()];
    while let Some(dir) = next.pop() {
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            if entry.file_name() == name {
                return entry.path();
            }
            if entry.path().is_dir() {
                next.push(entry.path());
            }
        }
    }
    panic!("no {name}");
}

#[test]
fn what_an_engineer_closed_shows_who_could_take_such_work_again() {
    let world = World::new("ic");
    let settings = world.repo().join(".harness/project.toml");
    let before = std::fs::read_to_string(&settings).unwrap();
    std::fs::write(
        &settings,
        format!("{before}\n[[owners.area]]\nowner = \"catalog\"\npath = [\"catalog/**\"]\n"),
    )
    .unwrap();
    world.commit();
    world.run(&[
        "task",
        "new",
        "Sort by name",
        "--check",
        "sorted :: true",
        "--due",
        "2h",
        "--layer",
        "P5",
    ]);
    world.write("catalog/sort.py", "names.sort()\n");
    world.commit();
    world.run(&["checkpoint", "-m", "sorted by name"]);
    world.run(&["done", "--summary", "Sorted by name"]);

    let said = world.run(&["engineer", "record", "--area", "catalog"]);
    let row = format!("demo/catalog\n    P5        1 closed, 1 without a correction, 0 reviewed by somebody else; with harness {}", env!("CARGO_PKG_VERSION"));
    assert!(said.contains(&row), "{said}");
    let said = world.run(&["engineer", "record", "--area", "catalog", "--layer", "P7"]);
    assert!(said.contains("Nothing on record for this: "), "{said}");
}

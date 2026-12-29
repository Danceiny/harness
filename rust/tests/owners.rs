//! Owner areas and the owner map through the real binary (M4, #258): removing or changing a
//! declared area keeps the accepted one in force and files one request; adding one applies at once;
//! the map is checked cell by cell, and a blank cell or a bare `unknown` names where it is; a
//! project with no areas is asked nothing.
#![cfg(unix)]

use std::fs;
use std::path::PathBuf;
use std::process::Command;

use serde_json::Value;

const BIN: &str = env!("CARGO_BIN_EXE_harness");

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
        static MADE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let made = MADE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let base = std::env::temp_dir().join(format!(
            "harness-owners-{name}-{}-{made}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(base.join("home")).unwrap();
        let world = World {
            base: fs::canonicalize(&base).unwrap(),
        };
        fs::create_dir_all(world.repo()).unwrap();
        for args in [
            &["init", "-q", "-b", "main"][..],
            &["config", "user.email", "t@example.invalid"],
            &["config", "user.name", "t"],
        ] {
            assert!(world.command("git").args(args).status().unwrap().success());
        }
        world.ok(&["setup", "--name", "Ada", "--role", "backend engineer"]);
        world
    }

    fn repo(&self) -> PathBuf {
        self.base.join("repo")
    }

    fn command(&self, program: &str) -> Command {
        let mut command = Command::new(program);
        command
            .current_dir(self.repo())
            .env_clear()
            .env("HARNESS_PATIENCE", "600")
            .env("PATH", std::env::var("PATH").unwrap())
            .env("HOME", self.base.join("user"))
            .env("HARNESS_HOME", self.base.join("home"))
            .env("HARNESS_NOW", "2026-12-27T12:00:00Z")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@example.invalid")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@example.invalid")
            .env("CLAUDECODE", "")
            .env("HARNESS_HUMAN_CHANNEL", "test")
            .stdin(std::process::Stdio::null());
        command
    }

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

    fn write(&self, path: &str, text: &str) {
        let path = self.repo().join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn project(&self, areas: &str) {
        self.write(
            ".harness/project.toml",
            &format!("[project]\nid = \"demo\"\n[gates]\nverify = \"true\"\n{areas}"),
        );
    }

    fn commit(&self) {
        for args in [
            &["add", "-A"][..],
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@example.invalid",
                "commit",
                "-q",
                "-m",
                "work",
            ],
        ] {
            assert!(self.command("git").args(args).status().unwrap().success());
        }
    }

    fn task(&self, title: &str) -> String {
        let said = self.ok(&["task", "new", title, "--no-focus", "--due", "2d"]);
        said.split(|c: char| c.is_whitespace() || "()`".contains(c))
            .find(|word| word.starts_with("T-"))
            .unwrap_or_else(|| panic!("a task id in {said}"))
            .to_string()
    }

    /// One item of `harness dod check --json` for `task`: its status and detail.
    fn item(&self, task: &str, id: &str) -> Option<(String, String)> {
        let (code, said) = self.run(&["dod", "check", "--task", task, "--no-run", "--json"]);
        assert!(code == 0 || code == 2, "{said}");
        let parsed: Value = serde_json::from_str(&said).unwrap_or_else(|e| panic!("{e}: {said}"));
        parsed["results"]
            .as_array()
            .unwrap()
            .iter()
            .find(|result| result["id"] == id)
            .map(|result| {
                (
                    result["status"].as_str().unwrap().to_string(),
                    result["detail"].as_str().unwrap_or("").to_string(),
                )
            })
    }

    fn owners(&self, task: &str) -> (String, String) {
        self.item(task, "owners").expect("an owners item")
    }

    /// Pending contract requests, as (id, what).
    fn contract_requests(&self) -> Vec<(String, String)> {
        let (code, said) = self.run(&["auth", "list", "--json"]);
        assert_eq!(code, 0, "{said}");
        let parsed: Value = serde_json::from_str(&said).unwrap();
        parsed["requests"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|request| request["origin"] == "contract")
            .map(|request| {
                (
                    request["id"].as_str().unwrap().to_string(),
                    request["what"].as_str().unwrap_or("").to_string(),
                )
            })
            .collect()
    }

    /// The task's handoff file, wherever the engineer home keeps it.
    fn handoff(&self, task: &str) -> PathBuf {
        self.base
            .join("home/engineers/default/tasks")
            .join(task)
            .join("HANDOFF.md")
    }

    /// Replace whatever stands under `## Owner map` in the handoff with `table`.
    fn map(&self, task: &str, table: &str) {
        let path = self.handoff(task);
        let text = fs::read_to_string(&path).unwrap();
        let heading = "## Owner map";
        let next = text.find("\n## ").expect("a following section");
        let updated = if let Some(at) = text.find(heading) {
            let end = text[at + heading.len()..]
                .find("\n## ")
                .map(|offset| at + heading.len() + offset)
                .unwrap_or(text.len());
            format!("{}{heading}\n\n{}\n{}", &text[..at], table, &text[end..])
        } else {
            format!("{}{heading}\n\n{}\n{}", &text[..next], table, &text[next..])
        };
        fs::write(path, updated).unwrap();
    }
}

const TWO_AREAS: &str = "\n[[owners.area]]\nowner = \"payments\"\npath = [\"payments/**\"]\n\n\
[[owners.area]]\nowner = \"platform\"\npath = [\"infra/**\"]\n";

const HEADER: &str = "| behavior | owner | consumers | decider | evidence |\n|---|---|---|---|---|";

fn setup_two(name: &str) -> (World, String) {
    let world = World::new(name);
    world.project(TWO_AREAS);
    world.commit();
    let task = world.task("Charge through the platform");
    world.ok(&["task", "focus", &task]);
    world.write("payments/charge.go", "package payments\n");
    world.write("infra/queue.go", "package infra\n");
    (world, task)
}

#[test]
fn deleting_an_area_keeps_the_old_one_in_force_and_files_one_request() {
    let (world, task) = setup_two("delete");
    // The change crosses payments and platform, and has no map yet.
    let (status, detail) = world.owners(&task);
    assert_eq!(status, "fail", "{detail}");
    assert!(detail.contains("payments, platform"), "{detail}");
    // Delete the platform area: the gate must not turn into a pass.
    world.project("\n[[owners.area]]\nowner = \"payments\"\npath = [\"payments/**\"]\n");
    let (status, detail) = world.owners(&task);
    assert_eq!(status, "fail", "the accepted area still counts: {detail}");
    assert!(detail.contains("payments, platform"), "{detail}");
    let contract = world.item(&task, "contract").expect("the contract item");
    assert_eq!(contract.0, "fail", "{}", contract.1);
    assert!(
        contract
            .1
            .contains("owner area of `platform` (infra/**) removed or changed"),
        "{}",
        contract.1
    );
    let requests = world.contract_requests();
    assert_eq!(requests.len(), 1, "{requests:?}");
    assert!(requests[0].1.contains("platform"), "{requests:?}");
}

#[test]
fn changing_an_owner_or_a_glob_keeps_the_old_declaration_and_asks() {
    let (world, task) = setup_two("change");
    world.map(
        &task,
        &format!("{HEADER}\n| charge | payments | platform | lead | E-1 |\n| queue | platform | payments | lead | E-2 |"),
    );
    assert_eq!(world.owners(&task).0, "pass", "{:?}", world.owners(&task));
    // Change the owner name of platform to platform-team: the old area holds and a request is filed.
    world.project(
        "\n[[owners.area]]\nowner = \"payments\"\npath = [\"payments/**\"]\n\n\
         [[owners.area]]\nowner = \"platform-team\"\npath = [\"infra/**\"]\n",
    );
    let (status, detail) = world.owners(&task);
    assert_eq!(
        status, "fail",
        "the old owner area is still in force: {detail}"
    );
    assert!(detail.contains("payments, platform"), "{detail}");
    let contract = world.item(&task, "contract").expect("the contract item");
    assert_eq!(contract.0, "fail", "{}", contract.1);
    assert!(
        contract
            .1
            .contains("owner area of `platform` (infra/**) removed or changed"),
        "{}",
        contract.1
    );
    assert_eq!(
        world.contract_requests().len(),
        1,
        "{:?}",
        world.contract_requests()
    );
}

#[test]
fn changing_a_glob_keeps_the_old_glob_and_one_owner_is_not_counted_twice() {
    let (world, task) = setup_two("glob");
    // The baseline is what harness saw first: the file as it stands before the edit.
    let (status, detail) = world.owners(&task);
    assert_eq!(status, "fail", "{detail}");
    assert!(detail.contains("payments, platform"), "{detail}");
    // Only the platform glob widens; the old area stays in force beside the new one. The same
    // owner with two areas is still one owner, so a change inside infra/ does not look like a
    // crossing.
    world.project(
        "\n[[owners.area]]\nowner = \"payments\"\npath = [\"payments/**\"]\n\n\
         [[owners.area]]\nowner = \"platform\"\npath = [\"infra/**\", \"ops/**\"]\n",
    );
    let (status, detail) = world.owners(&task);
    assert_eq!(status, "fail", "{detail}");
    assert!(
        detail.contains("payments, platform and the handoff does not map payments, platform"),
        "{detail}"
    );
    assert!(
        !detail.contains("platform, platform"),
        "one owner is named once: {detail}"
    );
    let contract = world.item(&task, "contract").expect("the contract item");
    assert_eq!(contract.0, "fail", "{}", contract.1);
    assert!(
        contract
            .1
            .contains("owner area of `platform` (infra/**) removed or changed"),
        "{}",
        contract.1
    );
    assert_eq!(
        world.contract_requests().len(),
        1,
        "{:?}",
        world.contract_requests()
    );
    // Narrowing the glob is a change too: `infra/**` is still old, `infra/*.go` the new one.
    world.project(
        "\n[[owners.area]]\nowner = \"payments\"\npath = [\"payments/**\"]\n\n\
         [[owners.area]]\nowner = \"platform\"\npath = \"infra/*.go\"\n",
    );
    let contract = world.item(&task, "contract").expect("the contract item");
    assert_eq!(contract.0, "fail", "{}", contract.1);
    assert!(
        contract
            .1
            .contains("owner area of `platform` (infra/**) removed or changed"),
        "{}",
        contract.1
    );
}

#[test]
fn a_new_area_applies_at_once_and_asks_nothing() {
    let world = World::new("add");
    world.project("\n[[owners.area]]\nowner = \"payments\"\npath = [\"payments/**\"]\n");
    world.commit();
    let task = world.task("Charge through the platform");
    world.ok(&["task", "focus", &task]);
    // Inside payments only: passes.
    world.write("payments/charge.go", "package payments\n");
    let (status, detail) = world.owners(&task);
    assert_eq!(status, "pass", "{detail}");
    // Adding an area is no question: the accepted contract takes the file as it stands.
    world.project(
        "\n[[owners.area]]\nowner = \"payments\"\npath = [\"payments/**\"]\n\n\
         [[owners.area]]\nowner = \"platform\"\npath = [\"infra/**\"]\n",
    );
    world.write("infra/queue.go", "package infra\n");
    let (status, detail) = world.owners(&task);
    assert_eq!(status, "fail", "the new area applies at once: {detail}");
    assert!(detail.contains("payments, platform"), "{detail}");
    assert!(
        world
            .item(&task, "contract")
            .is_none_or(|(status, _)| status != "fail"),
        "no request: {:?}",
        world.contract_requests()
    );
    assert!(
        world.contract_requests().is_empty(),
        "adding is nobody's question: {:?}",
        world.contract_requests()
    );
}

#[test]
fn a_blank_cell_fails_and_names_its_row_and_column() {
    let (world, task) = setup_two("cells");
    world.ok(&["checkpoint", "-m", "started"]);
    world.map(
        &task,
        &format!(
            "{HEADER}\n| charge | payments | platform | lead | E-1 |\n| queue | platform |  | lead | E-2 |"
        ),
    );
    let (status, detail) = world.owners(&task);
    assert_eq!(status, "fail", "{detail}");
    assert!(
        detail.contains("platform (consumers) in row 2"),
        "names the row and column: {detail}"
    );
}

#[test]
fn a_bare_unknown_is_open_and_an_explained_unknown_is_not() {
    let (world, task) = setup_two("unknown");
    world.ok(&["checkpoint", "-m", "started"]);
    world.map(
        &task,
        &format!(
            "{HEADER}\n| charge | payments | platform | lead | E-1 |\n| queue | platform | unknown | lead | E-2 |"
        ),
    );
    let (status, detail) = world.owners(&task);
    assert_eq!(status, "fail", "{detail}");
    assert!(detail.contains("platform (consumers) in row 2"), "{detail}");
    // `unknown:` with nothing after it is still open.
    world.map(
        &task,
        &format!(
            "{HEADER}\n| charge | payments | platform | lead | E-1 |\n| queue | platform | unknown: | lead | E-2 |"
        ),
    );
    let (status, detail) = world.owners(&task);
    assert_eq!(status, "fail", "{detail}");
    // How to find out: filled.
    world.map(
        &task,
        &format!(
            "{HEADER}\n| charge | payments | platform | lead | E-1 |\n| queue | platform | unknown: ask the platform lead | lead | E-2 |"
        ),
    );
    let (status, detail) = world.owners(&task);
    assert_eq!(status, "pass", "{detail}");
}

#[test]
fn a_row_with_a_blank_owner_cell_is_named_instead_of_skipped() {
    let (world, task) = setup_two("blank-owner");
    world.ok(&["checkpoint", "-m", "started"]);
    world.map(
        &task,
        &format!("{HEADER}\n| charge | payments | platform | lead | E-1 |\n| queue |  | payments | lead | E-2 |"),
    );
    let (status, detail) = world.owners(&task);
    assert_eq!(status, "fail", "{detail}");
    assert!(detail.contains("does not map platform"), "{detail}");
    assert!(
        detail.contains("a row with no owner (owner) in row 2"),
        "{detail}"
    );
}

#[test]
fn a_list_under_the_heading_is_not_a_map() {
    let (world, task) = setup_two("list");
    world.ok(&["checkpoint", "-m", "started"]);
    world.map(
        &task,
        "- payments: charge, platform, lead, E-1\n- platform: queue, payments, lead, E-2",
    );
    let (status, detail) = world.owners(&task);
    assert_eq!(
        status, "fail",
        "a list is refused, as the documentation says: {detail}"
    );
    assert!(
        detail.contains("does not map payments, platform"),
        "{detail}"
    );
}

#[test]
fn a_project_without_owners_is_asked_nothing() {
    let world = World::new("none");
    world.project("");
    world.write("payments/charge.go", "package payments\n");
    world.write("infra/queue.go", "package infra\n");
    world.commit();
    let task = world.task("Anywhere");
    world.ok(&["task", "focus", &task]);
    assert!(
        world.item(&task, "owners").is_none(),
        "no owners item when no area is declared"
    );
    assert!(world.contract_requests().is_empty());
}

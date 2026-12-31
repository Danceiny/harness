//! Taking on a system through the real binary: the page says what git, the files and the record hold, names what
//! they do not, and writes nothing.
use std::path::PathBuf;
use std::process::Command;

struct Place(PathBuf);

impl Place {
    fn new(name: &str) -> Self {
        let root =
            std::env::temp_dir().join(format!("harness-takeover-{name}-{}", std::process::id()));
        std::fs::create_dir_all(root.join("repo")).unwrap();
        Self(std::fs::canonicalize(root).unwrap())
    }

    fn repo(name: &str) -> Self {
        let place = Self::new(name);
        place.git(&["init", "-q", "-b", "main"]);
        place
    }

    fn command(&self, program: &str) -> Command {
        let mut command = Command::new(program);
        command
            .current_dir(self.0.join("repo"))
            .env_clear()
            .env("HARNESS_PATIENCE", "600")
            .env("PATH", std::env::var("PATH").unwrap())
            .env("HOME", self.0.join("user"))
            .env("HARNESS_HOME", self.0.join("home"))
            .env("HARNESS_NOW", "2027-03-01T00:00:00Z")
            .env("GIT_CONFIG_GLOBAL", "/dev/null");
        command
    }

    fn git(&self, args: &[&str]) {
        assert!(
            self.command("git").args(args).status().unwrap().success(),
            "{args:?}"
        );
    }

    fn write(&self, file: &str, text: &str) {
        let file = self.0.join("repo").join(file);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    }

    fn commit(&self, day: &str, who: &str, subject: &str) {
        self.git(&["add", "-A"]);
        let done = self
            .command("git")
            .args(["commit", "-q", "--allow-empty", "-m", subject])
            .envs([
                ("GIT_AUTHOR_NAME", who),
                ("GIT_AUTHOR_EMAIL", "a@example.invalid"),
                ("GIT_COMMITTER_NAME", "t"),
                ("GIT_COMMITTER_EMAIL", "t@example.invalid"),
            ])
            .envs([
                ("GIT_AUTHOR_DATE", format!("{day}T10:00:00Z")),
                ("GIT_COMMITTER_DATE", format!("{day}T10:00:00Z")),
            ])
            .status();
        assert!(done.unwrap().success());
    }

    fn told(&self, args: &[&str]) -> (String, Option<i32>) {
        let out = self
            .command(env!("CARGO_BIN_EXE_harness"))
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.code().is_some(), "{args:?}: {}", out.status);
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
}

impl Drop for Place {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn has(page: &str, wanted: &[&str]) {
    for text in wanted {
        assert!(page.contains(text), "no `{text}` in:\n{page}");
    }
}

#[test]
fn a_directory_is_told_from_git_the_files_and_the_record() {
    let place = Place::repo("full");
    place.write("Makefile", "verify:\n\ttrue\n");
    place.write("pay/main.py", "1\n");
    place.write("pay/refund.py", "1\n");
    place.write("pay/old.py", "1\n");
    place.write("shop/cart.py", "1\n");
    place.write(
        "docs/adr/0001-round-down.md",
        "# Round down\nIn pay/refund.py.\n",
    );
    place.commit("2026-01-01", "Ada", "start");
    place.write("pay/refund.py", "2\n");
    place.commit("2026-12-01", "Ada", "Refund in parts");
    place.write("pay/refund.py", "3\n");
    place.commit("2027-01-02", "bo@example.invalid", "fix: refund twice");
    place.write("shop/cart.py", "2\n");
    place.commit("2027-01-03", "Cy", "Cart");
    place.run(&["setup", "--name", "ada"]);
    place.run(&["init", "--verify", "true", "--id", "demo"]);
    place.run(&["verify"]);
    place.run(&[
        "task",
        "new",
        "Refund waits for the ledger",
        "--goal",
        "pay/refund.py blocks",
        "--dod",
        "x",
    ]);
    place.run(&[
        "task",
        "debt",
        "The retry in pay/refund.py is a fixed sleep",
        "--cost",
        "slow",
        "--in",
        "30d",
    ]);
    place.run(&[
        "incident",
        "Refunds of pay/refund.py fail",
        "--fact",
        "500s",
        "--done",
        "none fail",
    ]);
    place.run(&["memory", "add", "pay/refund.py rounds down, by contract"]);
    place.run(&["memory", "add", "the cart is slow"]);

    let page = place.run(&["takeover", "pay"]);
    has(
        &page,
        &[
            "# Taking on `pay` in demo",
            "Gate: `true` (declared) — last passed 2027-03-01",
            "Entry points, by their names: `pay/main.py`",
            "Documents: `docs/adr/0001-round-down.md`",
            "`pay/refund.py` — 2 commit(s), 1 named a fix",
            "2 of 3 such files had no commit",
            "Decided: `docs/adr/0001-round-down.md`",
            "Open: Refund waits for the ledger (T-",
            "Left for later: Debt: The retry in pay/refund.py",
            "Incidents: Refunds of pay/refund.py fail (T-",
            "Learned: pay/refund.py rounds down, by contract",
            "Ada, whose last commit here is of 2026-12-01",
            "bo, whose last commit here is of 2027-01-02",
            "A lead to ask",
            "Who answers for it? — no owner is declared",
            "Who relies on it from outside this repository?",
            "harness task new 'Take over pay'",
            "--dod 'Answered: Who answers for it?'",
        ],
    );
    for absent in [
        "Cy",
        "@",
        "cart",
        "What broke here",
        "Why is it built",
        "verification pass today",
    ] {
        assert!(!page.contains(absent), "`{absent}` in:\n{page}");
    }

    // The printed line works as it stands, and only when a person runs it.
    assert!(!place.run(&["board"]).contains("Take over pay"));
    let line = page
        .split("  harness task new")
        .nth(1)
        .unwrap()
        .split("\n- ")
        .next()
        .unwrap();
    let made = place
        .command("sh")
        .args([
            "-c",
            &format!("{} task new{line}", env!("CARGO_BIN_EXE_harness")),
        ])
        .output()
        .unwrap();
    assert!(
        made.status.success(),
        "{}",
        String::from_utf8_lossy(&made.stderr)
    );

    place.write(
        ".github/CODEOWNERS",
        "* @org/shop\n/pay/ @org/payments ana@example.invalid\n",
    );
    let page = place.run(&["takeover", "pay/refund.py"]);
    has(&page, &["Named in .github/CODEOWNERS: ana, payments\n"]);
    assert!(
        !page.contains("Who answers for it?") && !page.contains("Ada") && !page.contains('@'),
        "{page}"
    );
    has(
        &place.run(&["takeover", "shop"]),
        &[
            "Named in .github/CODEOWNERS: shop\n",
            "do not name this path",
        ],
    );
}

#[test]
fn where_nothing_is_known_the_page_says_so_and_writes_nothing() {
    let place = Place::repo("bare");
    let page = place.run(&["takeover"]);
    has(
        &page,
        &[
            "git tracks nothing here",
            "the repository has no commit yet",
            "Which one command says this is good?",
            "no owner is declared, and no commit names anybody",
        ],
    );
    place.write("a.py", "1\n");
    place.commit("2020-01-01", "Ada", "start");
    has(
        &place.run(&["takeover"]),
        &[
            "No commit here in 365 days; the last one is of 2020-01-01",
            "Ada, whose last commit",
        ],
    );
    assert!(
        !place.0.join("home").exists() && !place.0.join("repo/.harness").exists(),
        "it only reads"
    );
    let (said, code) = place.told(&["takeover", "--days", "0"]);
    assert!(code != Some(0) && said.contains("--days"), "{said}");
}

#[test]
fn a_place_that_is_not_here_is_refused_in_words() {
    let place = Place::repo("refused");
    place.write("a.py", "1\n");
    place.commit("2027-01-01", "Ada", "start");
    std::fs::create_dir_all(place.0.join("elsewhere")).unwrap();
    std::fs::create_dir_all(place.0.join("repo/inner")).unwrap();
    assert!(place
        .command("git")
        .args(["init", "-q", "inner"])
        .status()
        .unwrap()
        .success());
    std::os::unix::fs::symlink(place.0.join("elsewhere"), place.0.join("repo/link")).unwrap();
    for (path, why) in [
        ("gone", "there is no gone here"),
        ("../elsewhere", "is not part of the repository"),
        ("link", "is not part of the repository"),
        ("inner", "is not part of the repository"),
        ("/", "is not part of the repository"),
    ] {
        let (said, code) = place.told(&["takeover", path]);
        assert!(
            code == Some(1) && said.contains(why),
            "{path}: {code:?} {said}"
        );
    }
    let outside = place
        .command(env!("CARGO_BIN_EXE_harness"))
        .arg("takeover")
        .current_dir(place.0.join("elsewhere"))
        .output()
        .unwrap();
    assert!(
        !outside.status.success()
            && String::from_utf8_lossy(&outside.stderr).contains("not inside a repository")
    );
}

#[test]
fn a_shallow_clone_blames_nobody_for_what_it_cannot_see() {
    let place = Place::repo("shallow");
    for (day, file, who) in [
        ("2027-01-01", "a.py", "Ada"),
        ("2027-01-02", "b.py", "Bo"),
        ("2027-01-03", "c.py", "Cy"),
    ] {
        place.write(file, "1\n");
        place.commit(day, who, "fix it");
    }
    let from = format!("file://{}", place.0.join("repo").display());
    place.git(&["clone", "-q", "--depth", "2", &from, "../clone"]);
    let out = place
        .command(env!("CARGO_BIN_EXE_harness"))
        .arg("takeover")
        .current_dir(place.0.join("clone"))
        .output()
        .unwrap();
    let page = String::from_utf8_lossy(&out.stdout);
    has(
        &page,
        &[
            "it is shallow",
            "`c.py` — 1 commit(s)",
            "Cy, whose last commit",
        ],
    );
    assert!(
        !page.contains("Bo,") && !page.contains("such files had no commit"),
        "{page}"
    );
}

#[test]
fn hostile_names_stay_on_their_line_and_out_of_the_shell() {
    let place = Place::repo("hostile");
    place.write("$(touch owned)/a'b;c\n## Forged\x1b[2J.py", "1\n");
    place.write("-n/x.py", "1\n");
    place.commit("2027-01-01", "start", "start");
    place.write("$(touch owned)/a'b;c\n## Forged\x1b[2J.py", "2\n");
    place.write("-n/x.py", "2\n");
    place.commit("2027-01-02", "Eve\u{1b}[31m\u{202e}", "fix \x1b]0;x\x07");
    let page = place.run(&["takeover", "$(touch owned)"]);
    has(
        &page,
        &[
            "## Forged [2J.py` — 1 commit(s)",
            "harness task new 'Take over $(touch owned)'",
        ],
    );
    assert!(
        !page.contains(['\x1b', '\x07', '\u{202e}']) && !page.contains("\n## Forged"),
        "{page}"
    );
    has(
        &place.run(&["takeover", "--", "-n"]),
        &["# Taking on `-n`", "`-n/x.py` — 1 commit(s)"],
    );
    has(
        &place.run(&["takeover", "./-n"]),
        &["`-n/x.py` — 1 commit(s)"],
    );
}

#[test]
fn a_gate_that_failed_last_and_a_configuration_nobody_can_read_are_said() {
    let place = Place::repo("gate");
    place.write("a.py", "1\n");
    place.run(&["setup", "--name", "ada"]);
    place.run(&["init", "--verify", "test ! -e broken", "--id", "demo"]);
    let owners = "\n[[owners.area]]\nowner = \"core\"\npath = [\"*.py\"]\n";
    let config =
        std::fs::read_to_string(place.0.join("repo/.harness/project.toml")).unwrap() + owners;
    place.write(".harness/project.toml", &config);
    place.commit("2027-01-01", "Ada", "start");
    place.run(&["verify"]);
    place.write("broken", "");
    assert_ne!(place.told(&["verify"]).1, Some(0));
    let page = place.run(&["takeover", "a.py"]);
    has(
        &page,
        &[
            "the last run FAILED 2027-03-01",
            "; last passed 2027-03-01",
            "Declared owners: core — ",
        ],
    );
    assert!(!page.contains("Who answers for it?"), "{page}");
    place.write(".harness/project.toml", "[gates\n");
    has(
        &place.run(&["takeover"]),
        &["What does the project declare? — its configuration cannot be read"],
    );
}

//! The golden corpus replay engine: what a `harness` binary does on the wire, replayed against
//! the results recorded for it.
//!
//! The cases and their recorded results live under a repository's `rust/tests/golden/` directory
//! (`cases/<area>.json` and `expected/<area>.json`). The engine takes that directory and the binary
//! to run from the caller, so `harness rsi reverify` can replay the baseline commit's corpus against
//! a candidate binary built elsewhere; `rust/tests/golden.rs` is the same engine run against the
//! binary Cargo built beside it. One replay implementation, in [`crate`] and shipped in the binary.

use regex::Regex;
use serde_json::Value;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

pub const BASE_TIME: &str = "2026-12-18T10:00:00Z";
pub const GIT_DATES: &str = "2026-12-18T10:00:00+00:00";
pub const SAMPLE_ROOT: &str = "/h/golden-root";
pub const SAMPLE_REPO: &str = "/h/golden-repo";
pub const SAMPLE_MACHINE: &str = "ada-laptop";

/// The engineer the seat's commands run as: the one `harness setup` makes in the template.
pub const ENGINEER: &str = "default";
/// The project every case that has one adopted, by the id the cases give (`harness init --id demo`).
const PROJECT: &str = "demo";

// --- normalization ---------------------------------------------------------------------------

/// The rules that make one run of the binary comparable with a recording: paths first, then the
/// identifiers whose tail is random or whose value is the machine's, then measurements. Everything
/// else compares byte for byte — the point of the corpus is to catch wording differences.
pub fn normalize(text: &str, root: &str, repo: &str) -> String {
    normalize_for(text, root, repo, &machine_id())
}

/// The engineer id the binary suggests on this machine (`<login>-<host>`), from its own code.
fn machine_id() -> String {
    crate::config::default_engineer_id("")
}

/// [`normalize`] with the machine's default engineer id given, as the samples give a fixed one.
pub fn normalize_for(text: &str, root: &str, repo: &str, machine: &str) -> String {
    let root_real = realpath_or_self(root);
    let repo_real = realpath_or_self(repo);
    let mut substitutions: Vec<(&str, &str)> = vec![
        (root, "<ROOT>"),
        (&root_real, "<ROOT>"),
        (repo, "<REPO>"),
        (&repo_real, "<REPO>"),
    ];
    substitutions.sort_by_key(|(path, _tag)| std::cmp::Reverse(path.len()));
    let mut out = text.to_string();
    for (path, tag) in &substitutions {
        if !path.is_empty() {
            out = out.replace(path, tag);
        }
    }
    // The id a machine without an engineer answers with is made of the login and the host: the same
    // function on both sides, a different value on every machine. A longer id that starts with it is
    // another engineer's and stays.
    if !machine.is_empty() {
        out = regex(&format!(
            r"(?<![A-Za-z0-9-]){}(?![A-Za-z0-9-])",
            regex::escape(machine)
        ))
        .replace_all(&out, "<ID:MACHINE>")
        .into_owned();
    }
    out = regex(r"(^|[^A-Za-z0-9])([A-Z]{1,2})-[0-9]{8}-[0-9a-f]{6}(?![0-9a-f])")
        .replace_all(&out, "$1<ID:$2>")
        .into_owned();
    out = regex(r"@[0-9a-f]{8}(?![0-9a-f])")
        .replace_all(&out, "@<PLACE>")
        .into_owned();
    out = regex(r#"("checkout": ")[0-9a-f]{8}(")"#)
        .replace_all(&out, "${1}<CHECKOUT>${2}")
        .into_owned();
    out = regex(r"#[0-9a-f]{10}(?![0-9a-f])")
        .replace_all(&out, "#<FP>")
        .into_owned();
    out = regex(r"(?<![\d.])\d+\.\d+s(?![\d])")
        .replace_all(&out, "<DUR>")
        .into_owned();
    out = regex(r#"("duration_s": )\d+\.\d+"#)
        .replace_all(&out, "${1}<DUR>")
        .into_owned();
    // The commit hashes of harness's own record commits cover randomly named evidence ids, so the
    // hash itself cannot be reproducible. Code commits (pinned dates, fixed seat) stay verbatim.
    out = regex(r"\([0-9a-f]{10}\)")
        .replace_all(&out, "(<SHA>)")
        .into_owned();
    out = regex(r"(?<![\d.])\d+\.\d+ GB\b")
        .replace_all(&out, "<GB>")
        .into_owned();
    // A seal covers the record's times.
    out = regex(r"seal: [0-9a-f]{64}")
        .replace_all(&out, "seal: <SEAL>")
        .into_owned();
    out = regex(r"\bharness \d+\.\d+\.\d+\b")
        .replace_all(&out, "harness <VER>")
        .into_owned();
    out = regex(r"\bPython \d+\.\d+\.\d+\b")
        .replace_all(&out, "Python <VER>")
        .into_owned();
    out
}

/// The normalizer's patterns carry look-around, so they need fancy-regex, as the harness's own
/// rule patterns do.
fn regex(pattern: &str) -> fancy_regex::Regex {
    fancy_regex::Regex::new(pattern).expect("a static normalizer pattern")
}

fn realpath_or_self(path: &str) -> String {
    fs::canonicalize(path)
        .map(|resolved| resolved.to_string_lossy().into_owned())
        .unwrap_or_else(|_| path.to_string())
}

// --- what differs from the Python on purpose --------------------------------------------------

/// The decisions that make the Rust's behaviour on the wire differ from the old recordings'.
/// Every difference the replay accepts is written here with the decision behind it; a difference
/// that is not here fails the area it shows in.
///
/// The text rules run over both sides of a comparison, so what they leave is compared byte for
/// byte.
pub mod decided {
    use super::regex;
    use serde_json::Value;

    /// The command line is clap's (decision of 2026-12-18): what argparse wrote as a usage
    /// error, exiting 64, clap writes its own way, exiting 2. A bare group still prints its help
    /// and exits 64. So a recorded usage error asks only for *a* usage error.
    pub fn usage_error(want: &Value) -> bool {
        want.get("exit").and_then(Value::as_i64) == Some(64)
            && want
                .get("err")
                .and_then(Value::as_str)
                .is_some_and(|text| text.starts_with("usage: harness"))
    }

    /// Whether the Rust's answer to a recorded usage error is one: clap's code (or 64), said on
    /// stderr, with nothing on stdout.
    pub fn answers_a_usage_error(got: &Value) -> bool {
        let code = got.get("exit").and_then(Value::as_i64);
        let err = got.get("err").and_then(Value::as_str).unwrap_or("");
        let out = got.get("out").and_then(Value::as_str).unwrap_or("");
        matches!(code, Some(2) | Some(64))
            && (err.starts_with("error: ") || err.contains("usage: harness"))
            && out.is_empty()
    }

    /// A10 (built in the Rust, not in the Python): a task that is blocked has asked somebody. The
    /// Python let a session stop on a block nobody had heard of, exit 0; the Rust refuses that
    /// stop once, exit 2, and says to send the ask.
    pub fn block_without_ask(want: &Value, got: &Value) -> bool {
        matches!(want.get("exit").and_then(Value::as_i64), Some(0) | Some(2))
            && got.get("exit").and_then(Value::as_i64) == Some(2)
            && got
                .get("err")
                .and_then(Value::as_str)
                .is_some_and(|text| text.contains("but nobody has been asked"))
            && got
                .get("out")
                .and_then(Value::as_str)
                .unwrap_or("")
                .is_empty()
    }

    fn every(text: &str, pattern: &str, with: &str) -> String {
        regex(pattern).replace_all(text, with).into_owned()
    }

    /// Every line that starts like `pattern`, and the end of the line with it.
    fn drop_lines(text: &str, pattern: &str) -> String {
        every(&format!("{text}\n"), &format!("(?m)^{pattern}[^\n]*\n"), "")
            .trim_end_matches('\n')
            .to_string()
    }

    /// One text under every rule below.
    pub fn text(text: &str) -> String {
        let mut out = text.to_string();

        // --- the model of 2026-12-18: a machine hosts engineers, an engineer works in any
        // repository, a repository keeps nothing ---

        // Tasks belong to the engineer. `harness init` says where the records live; the sentence
        // changed with the place.
        out = every(
            &out,
            r"(?m)^task records and handoffs live in [^\n]*",
            "task records and handoffs live in <TASKS>",
        );
        // And so do the paths a message names: the Python's were in the repository, the Rust's
        // are in the engineer's home (which the seat writes back as `<ROOT>/engineer`).
        out = every(&out, r"\.harness/local/sessions", "<SESSIONS>");
        out = every(&out, r"<ROOT>/engineer/sessions/demo", "<SESSIONS>");
        out = every(&out, r"\.harness/tasks", "<TASKS>");
        out = every(&out, r"<ROOT>/engineer/tasks", "<TASKS>");
        // A task record says where it began: the repository, and the trees it measures from.
        out = every(
            &out,
            r#",\n\s+"root": "[^"]*",\n\s+"baselines": \[\n(?:.*\n)*?\s+\]"#,
            "",
        );
        // A repository that holds only its contract is untouched by a task. So where the Python
        // saw its own record dirtying the tree — verify to run, a commit and a push to make —
        // the Rust sees nothing to verify, commit or push: three items become one note.
        // A listing line, with the detail lines indented under it.
        out = every(
            &out,
            r"(?m)^  (?:PASS|FAIL|SKIP) +(?:verify|committed|pushed|untouched)\s[^\n]*\n(?:        [^\n]*\n)*",
            "",
        );
        // The same items, named in what a stall notification lists.
        for _ in 0..3 {
            out = every(
                &out,
                r#"(open items: [^\\]*?)(?:, |\b)(?:verify|committed|pushed|untouched)(?=[,."\\])"#,
                "$1",
            );
        }
        // A session's stop counter starts empty in the Python and zeroed in the Rust.
        out = every(&out, r#"("stop": )\{[^}]*\}"#, "$1{}");
        // A session remembers the clock mode it runs in, and when it ended and where its
        // transcript was kept (0.3); the Python's remembered none of that until the end.
        out = every(&out, r#"(?m)^\s*"(?:ended|kept)":\s*"",\n"#, "");
        out = every(&out, r#",\n\s*"kept":\s*"""#, "");
        out = every(&out, r#"(?m)^\s*"mode":\s*"[^"]*",\n"#, "");
        // How many items a listing or a refusal counts: fewer, by the same three.
        out = every(&out, r"\d+ item\(s\) open", "<N> item(s) open");
        out = every(
            &out,
            r"Definition of Done — ([^\n]+ \(T-\S+\)) \(\d+/\d+\)",
            "Definition of Done — $1",
        );
        out = drop_lines(&out, r"^- (?:verify|committed|pushed) ");
        out = drop_lines(&out, r"^- DoD (?:verify|committed|pushed|untouched): ");
        out = every(
            &out,
            r#"(?s)\{\n\s+"id": "(?:verify|committed|pushed|untouched)",.*?\n\s+\},?\n"#,
            "",
        );
        out = drop_lines(&out, r"^  evidence: <ID:E>");
        out = drop_lines(&out, r"^  committed <TASKS>/\S+ \(<SHA>\)");
        out = every(&out, r"(DONE [^\n]+ \(T-\S+\) )@[0-9a-f]{12}", "$1@<HEAD>");
        // Nothing of a task is committed any more, so there is nothing to sync.
        out = drop_lines(&out, r"^committed <TASKS>/\S+ \(<SHA>\)");
        out = drop_lines(&out, r"^ *pushed");
        out = drop_lines(
            &out,
            r"^Task records and handoffs live in <ROOT>/engineer \(the engineer's home, never committed\): nothing to sync\.",
        );
        // The handoff names the repository the task is in, since it no longer sits beside it.
        out = every(&out, r"(?m)^\| Workspace \| [^\n]*\n", "");
        out = every(&out, r"(?m)^\*\*Repositories\*\* — [^\n]*\n\n", "");
        // The inbox is the engineer's: one log for every repository, each record saying where it
        // was said.
        out = every(&out, r#", ?"dir": ?"[^"]*""#, "");

        // A repository that volunteers no contract is not a warning any more.
        out = every(
            &out,
            r"(?m)^Project\n  WARN \S+ has not adopted harness — run `harness init` there\n\n",
            "",
        );
        // The machine and its roster of engineers (the model of 2026-12-18).
        out = every(
            &out,
            r"(?m)^Machine\n  OK   machine roster at [^\n]*\n\n",
            "",
        );
        // An engineer that is missing is made again: the Python said `harness setup`, the Rust
        // names the roster command.
        out = every(
            &out,
            r"FAIL no engineer at [^\n]*— run `harness setup`",
            "FAIL no engineer — run `harness setup`",
        );
        out = every(
            &out,
            r"FAIL no engineer named `[^`]*` on this machine — run `harness engineer add <name>`",
            "FAIL no engineer — run `harness setup`",
        );

        // --- what the Rust carries that the Python had not built ---

        // A10: what the task needs from someone else is asked for when it is found.
        out = drop_lines(&out, r"^  Asks: ");
        // M14: how the repository builds, tests and deploys is learned once and kept as tools.
        out = drop_lines(&out, r"^Tool: ");
        // A closed task hands over the next one (the stop gate's queue).
        out = drop_lines(&out, r"^  Next by priority: ");
        // ZCode's hooks are documented, not a contract only: its row says so, and what it wires
        // changed with that.
        out = drop_lines(&out, r"(?m)^zcode +\[\w+\] +ZCode\n +[^\n]*");
        out = every(&out, r"ZCode \[\w+\]", "ZCode [<level>]");

        // The TOML parser is the `toml` crate's: a policy that does not parse is reported in its
        // words, where the Python's were `tomllib`'s.
        out = every(
            &out,
            r#"(?s)FAIL (\S*/policy\.toml): .* — fix \S*/policy\.toml \(`harness auth policy` shows what is in force\)"#,
            "FAIL $1: <it does not parse> — fix $1 (`harness auth policy` shows what is in force)",
        );

        // A small or nearly full runner can legitimately warn. Match the complete
        // capacity line and the precise remedy, keeping all other warnings visible.
        let size = r"(?:<GB>|\d+\.\d+ (?:KB|MB|GB)|\d+ B)";
        let disk = format!(r"disk free: {size} of {size} \(capacity-only warning at {size}\)");
        out = every(
            &out,
            &format!(
                r"(?m)^  (?:OK   {disk}|WARN {disk} — low: inspect disk usage and idle build caches)$"
            ),
            "  <disk capacity status>",
        );
        // What doctor counts at the end follows from the lines above.
        out = every(
            &out,
            r"\d+ failure\(s\), \d+ warning\(s\)\.",
            "<N> failure(s), <M> warning(s).",
        );
        // The JSON parser's words for a file that is not JSON, as the TOML parser's above.
        out = every(
            &out,
            r"is not valid JSON \(.*\) — restore",
            "is not valid JSON (<it is not>) — restore",
        );
        // The Python's serializer indented the first of a task's own items twice over.
        out = every(&out, r"(?m)^ {16}(?=\{)", "        ");

        // --- one binary, no interpreter ---

        // The platform a record names is the machine's and the build's: the operating system
        // with its kernel release, and the runtime that ran — the Python's interpreter or the
        // Rust compiler that built the binary. One corpus replays on both, so none of it compares.
        out = every(
            &out,
            r"platform: \S+ \S+ / (?:python|rust) [\w.]+",
            "platform: <PLATFORM>",
        );
        out = drop_lines(&out, r"^  OK   Python <VER>");
        // The binary is its own launcher: there is no hook launcher to start from another shell.
        out = drop_lines(
            &out,
            r"^  OK   the hook launcher starts outside this shell too",
        );
        out = every(
            &out,
            r"link (?:<REPO>/)?bin/harness into",
            "link the launcher into",
        );

        // JSON as each writes it: Python's `json.dumps` spaces its separators, the Rust does not.
        out = every(&out, r#"(:|,)( +)(?=")"#, "$1");
        out
    }
}

// --- the scratch world -----------------------------------------------------------------------

static SEQUENCE: AtomicUsize = AtomicUsize::new(0);

fn unique(prefix: &str) -> PathBuf {
    std::env::temp_dir().join(format!(
        "{}-{}-{}",
        prefix,
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ))
}

pub struct World {
    pub root: PathBuf,
    /// Whether ending the World removes its tree. The template builder borrows a World for its
    /// environment; that one must leave the tree behind.
    remove_on_drop: bool,
    /// The private root this World's seat lives under, removed with the World. `None` for the
    /// template's borrowed World.
    private_root: Option<PathBuf>,
}

/// A seat root of the process's own: `<temp>/harness-golden-<pid>-<seq>`.
///
/// The root is created on demand and belongs to exactly one World: two replays at once — two
/// worktrees running `make verify` in parallel — never share a directory, and a World removes
/// only its own root. (Before, every replay used the fixed `/tmp/harness-golden/<case>` and
/// deleted and re-copied it per case, so a second replay corrupted the first.)
pub fn private_seat_root() -> PathBuf {
    unique("harness-golden")
}

/// Where a case runs inside one World: `<private root>/<case id>`. The path within a World is
/// stable, but the root belongs to that World alone. harness ties grants to where a repository
/// lives (`demo@<digest of the path>`), so the digest differs from the old fixed
/// `/tmp/harness-golden/<case>` path — every case that records one puts it in a
/// `root`/`baselines` block `decided` drops, or under `@<PLACE>` and `#<FP>`, which the
/// normalizer masks. The commit hashes stay the same: they cover content, not paths.
fn seat_in(root: &Path, case_id: &str) -> PathBuf {
    root.join(case_id.replace('/', "__"))
}

/// Removes the roots of earlier replays whose process is gone: a replay that was killed leaves
/// its `harness-golden-<pid>-<seq>` root behind, and the next replay reclaims it.
///
/// Only names this test writes (`harness-golden-<digits>-<digits>`) under the system temp
/// directory are candidates, and only when the pid in the name no longer answers. The shared
/// `/tmp/harness-golden` of older builds and the lock file are never touched.
pub fn sweep_stale_seat_roots() -> Vec<PathBuf> {
    sweep_stale_seat_roots_in(&std::env::temp_dir())
}

pub fn sweep_stale_seat_roots_in(base: &Path) -> Vec<PathBuf> {
    let mut removed = Vec::new();
    let Ok(entries) = fs::read_dir(base) else {
        return removed;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some(rest) = name.strip_prefix("harness-golden-") else {
            continue;
        };
        // The template root (`harness-golden-template-<pid>-<seq>`) is swept the same way.
        let rest = rest.strip_prefix("template-").unwrap_or(rest);
        let Some((pid, seq)) = rest.split_once('-') else {
            continue;
        };
        if pid.is_empty()
            || seq.is_empty()
            || !pid.chars().all(|c| c.is_ascii_digit())
            || !seq.chars().all(|c| c.is_ascii_digit())
        {
            continue;
        }
        let Ok(pid) = pid.parse::<u32>() else {
            continue;
        };
        if pid == std::process::id() || process_running(pid) {
            continue;
        }
        let path = entry.path();
        if entry.file_type().map(|kind| kind.is_dir()).unwrap_or(false) {
            if fs::remove_dir_all(&path).is_ok() {
                removed.push(path);
            }
        }
    }
    removed
}

/// Whether `pid` is a live process (a zombie counts as gone: it holds nothing).
fn process_running(pid: u32) -> bool {
    if let Some((state, _parent, _started, _name)) = crate::lineage::proc_stat(pid) {
        return state != "Z" && state != "X";
    }
    // SAFETY: signal 0 asks whether the pid could be signalled; it delivers nothing.
    let asked = unsafe { libc::kill(pid as libc::pid_t, 0) };
    asked == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

impl World {
    /// A borrowed World for tests of the seat helpers: `remove_on_drop` on, one private root.
    #[doc(hidden)]
    pub fn seat_world_for_test(root: PathBuf, private_root: Option<PathBuf>) -> World {
        World {
            root,
            remove_on_drop: true,
            private_root,
        }
    }
    /// A fresh copy of the template at the case's seat, under a private root of its own: same
    /// commits, same engineer, same path within the World.
    pub fn from_template(template: &Path, case_id: &str) -> World {
        let private_root = private_seat_root();
        let root = seat_in(&private_root, case_id);
        let _ = fs::remove_dir_all(&root);
        copy_dir(template, &root);
        // The template's git config points at the template's bare remote; point it here instead.
        let config = root.join("proj/.git/config");
        let text = fs::read_to_string(&config).unwrap();
        let template = template.to_string_lossy().into_owned();
        let here = root.to_string_lossy().into_owned();
        fs::write(&config, text.replace(&template, &here)).unwrap();
        World {
            root,
            remove_on_drop: true,
            private_root: Some(private_root),
        }
    }

    pub fn proj(&self) -> PathBuf {
        self.root.join("proj")
    }

    /// The Rust home of the seat's engineer. The Python's engineer lived in `<root>/engineer`
    /// itself; since the decision of 2026-12-18 that is the machine's home, and its engineers
    /// live under it (`engineers/<name>`), so a case's `$HOME` and `$ROOT/engineer` land here.
    pub fn engineer(&self) -> PathBuf {
        self.root.join("engineer/engineers").join(ENGINEER)
    }

    /// A case's own text — a file's content, a setup line, command words — with the Python's
    /// paths in this world's places: the engineer's home, and what moved out of the repository
    /// into it (the task records, a session's state). `$HOME` stays as written, as the recordings
    /// have it: only a file's *path* anchors there.
    fn seat(&self, text: &str) -> String {
        let engineer = self.engineer().to_string_lossy().into_owned();
        text.replace("$ROOT/engineer", &engineer)
            .replace("$ROOT", &self.root.to_string_lossy())
            .replace(".harness/tasks", &format!("{engineer}/tasks"))
            .replace(
                ".harness/local/sessions",
                &format!("{engineer}/sessions/{PROJECT}"),
            )
    }

    /// What a step printed, with the engineer's home written as the recordings have it
    /// (`<root>/engineer`), so the normalizer sees on both sides what it saw when recording.
    fn unfold(&self, text: &str) -> String {
        let engineer = self.engineer().to_string_lossy().into_owned();
        let written = self.root.join("engineer").to_string_lossy().into_owned();
        let mut out = text.replace(&realpath_or_self(&engineer), &written);
        out = out.replace(&engineer, &written);
        out
    }

    /// The environment every step runs in: minimal, pinned, nothing inherited.
    pub fn command(&self, program: &str, now: &str) -> Command {
        let mut command = Command::new(program);
        command.current_dir(self.proj());
        command.env_clear();
        command.env("PATH", "/usr/bin:/bin");
        command.env("HOME", self.root.join("user-home"));
        command.env("LANG", "en_US.UTF-8");
        command.env("TZ", "UTC");
        command.env("TMPDIR", self.root.join("tmp"));
        command.env("HARNESS_HOME", self.root.join("engineer"));
        command.env("HARNESS_NOW", now);
        // How full and how busy the machine is must not show in a recording.
        command.env("HARNESS_HOUSEKEEPING", "off");
        // No app bundle: what a machine has in `/Applications` is not the seat's to know.
        command.env("HARNESS_APPLICATIONS", self.root.join("applications"));
        command.env("GIT_CONFIG_NOSYSTEM", "1");
        command.env("GIT_CONFIG_GLOBAL", "/dev/null");
        command.env("GIT_TEMPLATE_DIR", ""); // no sample hooks: files to write and delete for each case
        command.env("GIT_TERMINAL_PROMPT", "0");
        command.env("GIT_AUTHOR_NAME", "Test");
        command.env("GIT_AUTHOR_EMAIL", "test@example.invalid");
        command.env("GIT_COMMITTER_NAME", "Test");
        command.env("GIT_COMMITTER_EMAIL", "test@example.invalid");
        command.env("GIT_AUTHOR_DATE", GIT_DATES);
        command.env("GIT_COMMITTER_DATE", GIT_DATES);
        command
    }
}

impl Drop for World {
    fn drop(&mut self) {
        if self.remove_on_drop {
            let _ = fs::remove_dir_all(&self.root);
        }
        // Only the root this World made: never a shared directory, never another replay's.
        if let Some(private_root) = &self.private_root {
            let _ = fs::remove_dir_all(private_root);
        }
    }
}

/// One scratch world, built with the real commands (git and the harness binary), copied per case.
pub struct Template(PathBuf);

impl Template {
    pub fn build(bin: &str) -> Template {
        Self::try_build(bin).unwrap_or_else(|error| panic!("golden template: {error}"))
    }

    /// [`Template::build`] without panicking: a binary that cannot set up its engineer home or a
    /// git failure is a replay error (the product reports it as a case that did not run).
    pub fn try_build(bin: &str) -> Result<Template, String> {
        // A replay that was killed left its private root behind; the next one reclaims it.
        sweep_stale_seat_roots();
        let base = unique("harness-golden-template");
        for name in ["home", "user-home", "tmp"] {
            fs::create_dir_all(base.join(name))
                .map_err(|e| format!("cannot create seat dirs: {e}"))?;
        }
        let world = World {
            root: base.clone(),
            remove_on_drop: false,
            private_root: None,
        };
        // The World's steps run with cwd = <base>/proj; it must exist before anything is spawned.
        fs::create_dir_all(base.join("proj"))
            .map_err(|e| format!("cannot create seat proj: {e}"))?;
        let git = |cwd: &Path, args: &[&str]| -> Result<(), String> {
            let status = world
                .command("git", BASE_TIME)
                .current_dir(cwd)
                .args(args)
                .status()
                .map_err(|e| format!("cannot run git {:?}: {e}", args))?;
            if status.success() {
                Ok(())
            } else {
                Err(format!("git {:?} failed", args))
            }
        };
        let engineer = world
            .command(bin, BASE_TIME)
            .args([
                "setup",
                "--name",
                "Ada",
                "--role",
                "backend engineer",
                "--id",
                "ada-test",
            ])
            .output()
            .map_err(|e| format!("cannot run the harness binary {bin}: {e}"))?;
        let _ = &engineer;
        // The channels line is what lets a step speak as the human (`HARNESS_HUMAN_CHANNEL=test`).
        if world.engineer().join("engineer.toml").is_file() {
            append(
                world.engineer().join("engineer.toml"),
                "\n[auth]\nchannels = [\"test\"]\n",
            );
        }
        if !world.engineer().join("engineer.toml").is_file() {
            let _ = fs::remove_dir_all(&base);
            return Err(format!(
                "the harness binary {bin} could not create the engineer home: {}",
                crate::util::one_line(&String::from_utf8_lossy(&engineer.stderr), 200)
            ));
        }
        let result = (|| -> Result<(), String> {
            // Without git's templates: every case copies this seat, and would copy their sample hooks too.
            git(
                &base.join("proj"),
                &["init", "-q", "--template=", "-b", "main", "."],
            )?;
            fs::write(base.join("proj/app.txt"), "hello\n")
                .map_err(|e| format!("cannot write app.txt: {e}"))?;
            git(&base.join("proj"), &["add", "-A"])?;
            git(&base.join("proj"), &["commit", "-q", "-m", "initial"])?;
            git(
                &base,
                &[
                    "init",
                    "-q",
                    "--template=",
                    "--bare",
                    "-b",
                    "main",
                    "remote.git",
                ],
            )?;
            git(
                &base.join("proj"),
                &[
                    "remote",
                    "add",
                    "origin",
                    &base.join("remote.git").to_string_lossy(),
                ],
            )?;
            git(&base.join("proj"), &["push", "-q", "-u", "origin", "main"])?;
            Ok(())
        })();
        if let Err(error) = result {
            let _ = fs::remove_dir_all(&base);
            return Err(error);
        }
        Ok(Template(base))
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Template {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn append(path: PathBuf, text: &str) {
    let mut handle = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .unwrap();
    handle.write_all(text.as_bytes()).unwrap();
}

fn copy_dir(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir(&entry.path(), &target);
            // A home that holds authority is created private; a copy that forgot would trip doctor.
            let _ = fs::set_permissions(&target, fs::metadata(entry.path()).unwrap().permissions());
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

// --- running a case --------------------------------------------------------------------------

pub struct Case {
    pub id: String,
    pub raw: Value,
}

struct Outcome {
    exit: Option<i32>,
    out: String,
    err: String,
}

/// Runs one case in a fresh world and returns its normalized results, or a message saying what
/// could not even be attempted (a step nobody knows, an `after` file that is not there).
pub fn run_case(
    template: &Path,
    bin: &str,
    case: &Case,
    repo: &str,
) -> Result<(Vec<Value>, Value), String> {
    let world = World::from_template(template, &case.id);
    let root = world.root.to_string_lossy().into_owned();
    let mut variables: Vec<(String, String)> = Vec::new();
    for (path, content) in case
        .raw
        .get("files")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
    {
        let target = anchored(&world, path);
        fs::create_dir_all(target.parent().ok_or("a file with no directory")?)
            .map_err(|e| format!("files {:?}: {}", path, e))?;
        fs::write(&target, world.seat(content.as_str().unwrap_or("")))
            .map_err(|e| format!("files {:?}: {}", path, e))?;
    }
    for command in case
        .raw
        .get("setup")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let script = command.as_str().ok_or("a setup entry must be a string")?;
        run_step(
            &world,
            bin,
            "sh",
            &serde_json::json!({ "sh": script }),
            &mut variables,
            BASE_TIME,
        )?;
    }
    let mut expect: Vec<Value> = Vec::new();
    let mut now = case
        .raw
        .get("now")
        .and_then(Value::as_str)
        .unwrap_or(BASE_TIME)
        .to_string();
    for (index, step) in case
        .raw
        .get("steps")
        .and_then(Value::as_array)
        .expect("steps")
        .iter()
        .enumerate()
    {
        if let Some(later) = step.get("now").and_then(Value::as_str) {
            now = later.to_string();
        }
        let kind = if step.get("argv").is_some() {
            "argv"
        } else if step.get("hook").is_some() {
            "hook"
        } else if step.get("sh").is_some() {
            "sh"
        } else {
            return Err(format!("step {} has none of: argv, hook, sh", index));
        };
        if let Some(outcome) = run_step(&world, bin, kind, step, &mut variables, &now)? {
            if let Some(captures) = step.get("capture").and_then(Value::as_object) {
                for (name, spec) in captures {
                    capture(&mut variables, name, spec.as_str().unwrap_or(""), &outcome);
                }
            }
            expect.push(serde_json::json!({
                "step": index,
                "exit": outcome.exit,
                "out": normalize(&world.unfold(&outcome.out), &root, repo),
                "err": normalize(&world.unfold(&outcome.err), &root, repo),
            }));
        }
    }
    let mut after = serde_json::Map::new();
    for path in case
        .raw
        .get("after")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let path = path
            .as_str()
            .expect("after entries are strings")
            .to_string();
        let content = read_after(&world, &path)?;
        after.insert(
            path.clone(),
            Value::String(normalize(&world.unfold(&content), &root, repo)),
        );
    }
    Ok((expect, Value::Object(after)))
}

fn run_step(
    world: &World,
    bin: &str,
    kind: &str,
    step: &Value,
    variables: &mut Vec<(String, String)>,
    now: &str,
) -> Result<Option<Outcome>, String> {
    let substitute = |text: &str| {
        let mut out = text.to_string();
        for (name, value) in variables.iter() {
            out = out.replace(&format!("${}", name), value);
        }
        world.seat(&out)
    };
    let mut command = match kind {
        "sh" => {
            // A `sh` step moves the repository on; its output is nobody's business, so None.
            let script = step
                .get("sh")
                .and_then(Value::as_str)
                .ok_or("a sh step needs a string")?;
            let script = substitute(script);
            let mut command = world.command("/bin/sh", now);
            command.arg("-c").arg(script);
            apply_env(&mut command, step, &substitute);
            command.stdin(crate::util::null());
            command
                .stdout(crate::util::null())
                .stderr(crate::util::null());
            command.output().map_err(|e| format!("spawn: {}", e))?;
            return Ok(None);
        }
        "argv" => {
            let mut command = world.command(bin, now);
            for word in step.get("argv").and_then(Value::as_array).expect("argv") {
                command.arg(substitute(word.as_str().expect("argv words are strings")));
            }
            command
        }
        "hook" => {
            let event = step
                .get("hook")
                .and_then(Value::as_str)
                .expect("hook event");
            let agent = step
                .get("agent")
                .and_then(Value::as_str)
                .unwrap_or("claude");
            let stdin = match step.get("stdin") {
                Some(Value::String(raw)) => substitute(raw),
                other => {
                    let mut payload = other.cloned().unwrap_or(Value::Object(Default::default()));
                    if let Some(object) = payload.as_object_mut() {
                        object
                            .entry("session_id")
                            .or_insert_with(|| Value::String("S1".into()));
                        object.entry("cwd").or_insert_with(|| {
                            Value::String(world.proj().to_string_lossy().into_owned())
                        });
                    }
                    substitute_payload(&payload, variables, world).to_string()
                }
            };
            let mut command = world.command(bin, now);
            command.args(["hook", event, "--agent", agent]);
            apply_env(&mut command, step, &substitute);
            return spawn_with_stdin(&mut command, &stdin).map(Some);
        }
        other => return Err(format!("unknown step kind {}", other)),
    };
    apply_env(&mut command, step, &substitute);
    match step.get("stdin") {
        Some(Value::String(stdin)) => spawn_with_stdin(&mut command, &substitute(stdin)).map(Some),
        _ => {
            // A step that declares no stdin gets end of file, not the replaying process's own
            // stdin: a corpus command that reads stdin would otherwise block on an inherited pipe
            // and hang the whole run. The same rule is held by
            // `a_command_that_reads_stdin_gets_end_of_file_instead_of_hanging` in `evidence`.
            command.stdin(crate::util::null());
            command.stdout(Stdio::piped());
            command.stderr(Stdio::piped());
            let output = command.output().map_err(|e| format!("spawn: {}", e))?;
            Ok(Some(finish(output)))
        }
    }
}

fn apply_env(command: &mut Command, step: &Value, substitute: &dyn Fn(&str) -> String) {
    command.envs(
        step.get("env")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
            .filter_map(|(key, value)| value.as_str().map(|text| (key.clone(), substitute(text)))),
    );
}

/// Spawns a command with its stdin fed, waits for it, and records the outcome.
/// (A step's output is compared only for argv and hook steps; `run_step` returns it either way and
/// the caller decides.)
fn spawn_with_stdin(command: &mut Command, stdin: &str) -> Result<Outcome, String> {
    command.stdin(Stdio::piped());
    command.stdout(Stdio::piped());
    command.stderr(Stdio::piped());
    let mut child: Child = command.spawn().map_err(|e| format!("spawn: {}", e))?;
    let mut pipe = child.stdin.take().expect("stdin was piped");
    crate::util::feed(&mut pipe, stdin.as_bytes()).map_err(|e| format!("write stdin: {}", e))?;
    // Close the write end before waiting. A step that reads its stdin to the end waits for that
    // close, and this process waits for the step: holding the pipe open past the write is a
    // deadlock with no output to say so, and `hook session-start` is such a step.
    drop(pipe);
    Ok(finish(child.wait_with_output().expect("wait for the step")))
}

fn substitute_payload(payload: &Value, variables: &[(String, String)], world: &World) -> Value {
    match payload {
        Value::String(text) => {
            let mut out = text.clone();
            for (name, value) in variables {
                out = out.replace(&format!("${}", name), value);
            }
            Value::String(world.seat(&out))
        }
        Value::Array(items) => Value::Array(
            items
                .iter()
                .map(|item| substitute_payload(item, variables, world))
                .collect(),
        ),
        Value::Object(map) => Value::Object(
            map.iter()
                .map(|(key, value)| (key.clone(), substitute_payload(value, variables, world)))
                .collect(),
        ),
        other => other.clone(),
    }
}

fn finish(output: std::process::Output) -> Outcome {
    Outcome {
        exit: output.status.code(),
        out: String::from_utf8_lossy(&output.stdout).into_owned(),
        err: String::from_utf8_lossy(&output.stderr).into_owned(),
    }
}

/// Values a later step needs: `{"R": "err:R-…"}` names the request id the refusal printed.
fn capture(variables: &mut Vec<(String, String)>, name: &str, spec: &str, outcome: &Outcome) {
    let (source, pattern) = match spec.split_once(':') {
        Some((head, rest)) if head == "out" || head == "err" => (head, rest),
        _ => ("out", spec),
    };
    let text = if source == "out" {
        &outcome.out
    } else {
        &outcome.err
    };
    let Some(regex) = Regex::new(pattern).ok() else {
        return;
    };
    let Some(found) = regex.captures(text) else {
        return;
    };
    let value = if regex.captures_len() > 1 {
        found.get(1)
    } else {
        found.get(0)
    }
    .expect("a capture group or the whole match")
    .as_str()
    .to_string();
    variables.retain(|(existing, _)| existing != name);
    variables.push((name.to_string(), value));
}

/// Where a case's path is in this world. `$HOME/…` and `$ROOT/engineer/…` are the engineer's
/// home, `$ROOT/…` the scratch root, the rest is in the project; what the Python kept in the
/// project (`.harness/tasks`, `.harness/local/sessions`) the Rust keeps in the engineer's home.
fn anchored(world: &World, path: &str) -> PathBuf {
    let engineer = world.engineer();
    if let Some(rest) = path.strip_prefix("$HOME/") {
        engineer.join(rest)
    } else if let Some(rest) = path.strip_prefix("$ROOT/engineer/inbox/") {
        // The Python kept one inbox per project (`<id>.jsonl`); the engineer has one.
        let _ = rest;
        engineer.join("inbox").join("inbox.jsonl")
    } else if let Some(rest) = path.strip_prefix("$ROOT/engineer/") {
        engineer.join(rest)
    } else if let Some(rest) = path.strip_prefix("$ROOT/") {
        world.root.join(rest)
    } else if let Some(rest) = path.strip_prefix(".harness/tasks/") {
        engineer.join("tasks").join(rest)
    } else if let Some(rest) = path.strip_prefix(".harness/local/sessions/") {
        engineer.join("sessions").join(PROJECT).join(rest)
    } else {
        world.proj().join(path)
    }
}

/// The content a path — or a glob with one `*` in it — names once every step has run. `$HOME/…` is
/// the scratch engineer home, `$ROOT/…` the scratch root, anything else is in the project.
fn read_after(world: &World, path: &str) -> Result<String, String> {
    let anchored = anchored(world, path);
    let mut matches: Vec<PathBuf> = Vec::new();
    glob_one(&anchored.to_string_lossy(), &mut matches);
    if matches.len() != 1 {
        return Err(format!(
            "after {:?} matches {} files, want exactly 1",
            path,
            matches.len()
        ));
    }
    fs::read_to_string(matches.remove(0)).map_err(|e| format!("after {:?}: {}", path, e))
}

/// Matches a path pattern with at most one `*` per segment, one level at a time: the levels
/// above the last are directories, the last is a file.
fn glob_one(pattern: &str, out: &mut Vec<PathBuf>) {
    glob_kind(pattern, out, false)
}

fn glob_kind(pattern: &str, out: &mut Vec<PathBuf>, directory: bool) {
    if !pattern.contains('*') {
        let path = PathBuf::from(pattern);
        if if directory {
            path.is_dir()
        } else {
            path.is_file()
        } {
            out.push(path);
        }
        return;
    }
    let (head, tail) = match pattern.rfind('/') {
        Some(index) => (&pattern[..index], &pattern[index + 1..]),
        None => ("", pattern),
    };
    let base = if head.is_empty() {
        PathBuf::from(".")
    } else {
        PathBuf::from(head)
    };
    if head.contains('*') {
        let mut found: Vec<PathBuf> = Vec::new();
        glob_kind(head, &mut found, true);
        for parent in found {
            match_segment(&parent, tail, out, directory);
        }
    } else {
        match_segment(&base, tail, out, directory);
    }
}

fn match_segment(base: &Path, tail: &str, out: &mut Vec<PathBuf>, directory: bool) {
    let (prefix, suffix) = match tail.split_once('*') {
        Some((before, after)) => (before, after),
        None => {
            let full = base.join(tail);
            if if directory {
                full.is_dir()
            } else {
                full.is_file()
            } {
                out.push(full);
            }
            return;
        }
    };
    let Ok(entries) = fs::read_dir(base) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.len() >= prefix.len() + suffix.len()
            && name.starts_with(prefix)
            && name.ends_with(suffix)
        {
            let full = base.join(&name);
            if if directory {
                full.is_dir()
            } else {
                full.is_file()
            } {
                out.push(full);
            }
        }
    }
}

// --- loading and comparing -------------------------------------------------------------------

pub fn load_area_in(golden: &Path, area: &str) -> (Vec<Case>, serde_json::Map<String, Value>) {
    let read = |sub: &str| -> String {
        let path = golden.join(sub).join(format!("{}.json", area));
        fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("cannot read {}: {}", path.display(), e))
    };
    let parsed = |text: String, what: &str| -> Value {
        serde_json::from_str(&text)
            .unwrap_or_else(|e| panic!("cannot parse the {} for {}: {}", what, area, e))
    };
    let cases = parsed(read("cases"), "cases");
    let expected = parsed(read("expected"), "expected results");
    let list = cases
        .get("cases")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .map(|raw| Case {
                    id: raw["id"].as_str().unwrap_or("").to_string(),
                    raw: raw.clone(),
                })
                .collect()
        })
        .unwrap_or_default();
    let expected = expected
        .get("cases")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    (list, expected)
}

/// A compact diff: the lines around the first difference, expected against actual.
pub fn diff(field: &str, expected: &str, actual: &str) -> String {
    let expected_lines: Vec<&str> = expected.lines().collect();
    let actual_lines: Vec<&str> = actual.lines().collect();
    let mut first = 0;
    while first < expected_lines.len()
        && first < actual_lines.len()
        && expected_lines[first] == actual_lines[first]
    {
        first += 1;
    }
    let mut out = Vec::new();
    for at in first..first + 3 {
        let expected_line = expected_lines
            .get(at)
            .copied()
            .unwrap_or("<end of expected>");
        let actual_line = actual_lines.get(at).copied().unwrap_or("<end of actual>");
        let mark = if expected_line == actual_line {
            ' '
        } else {
            '!'
        };
        out.push(format!("{} {} | expected | {}", mark, field, expected_line));
        out.push(format!("{} {} | actual   | {}", mark, field, actual_line));
    }
    if expected_lines == actual_lines {
        out.insert(0, format!("  {} differs only outside whole lines", field));
    }
    out.join("\n")
}

/// Compares one recorded expectation with a freshly produced one; Ok when they agree.
pub fn compare(step_kind: &str, want: &Value, got: &Value) -> Result<(), String> {
    if decided::block_without_ask(want, got) {
        return Ok(());
    }
    if decided::usage_error(want) {
        return if decided::answers_a_usage_error(got) {
            Ok(())
        } else {
            Err(format!(
                "  [{step_kind}] recorded as a usage error; the Rust answered:\n{}",
                diff(
                    "err",
                    want["err"].as_str().unwrap_or(""),
                    got["err"].as_str().unwrap_or(""),
                )
                .replace('\n', "\n  ")
            ))
        };
    }
    let mut problems: Vec<String> = Vec::new();
    for field in ["exit", "out", "err"] {
        let expected = want.get(field).cloned().unwrap_or(Value::Null);
        let actual = got.get(field).cloned().unwrap_or(Value::Null);
        // What differs by decision reads the same on both sides.
        let (expected, actual) = match (expected.as_str(), actual.as_str()) {
            (Some(expected), Some(actual)) => (
                Value::String(decided::text(expected)),
                Value::String(decided::text(actual)),
            ),
            _ => (expected, actual),
        };
        if expected != actual {
            match (
                expected.as_str(),
                actual.as_str(),
                expected.as_i64(),
                actual.as_i64(),
            ) {
                (Some(expected), Some(actual), _, _) => {
                    problems.push(diff(field, expected, actual).replace('\n', "\n  "))
                }
                (_, _, Some(expected), Some(actual)) => problems.push(format!(
                    "  exit differs: expected {}, actual {}",
                    expected, actual
                )),
                _ => problems.push(format!(
                    "  {} differs: expected {:?}, actual {:?}",
                    field,
                    want.get(field),
                    got.get(field)
                )),
            }
        }
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(format!("  [{}] {}", step_kind, problems.join("\n  ")))
    }
}
// --- replaying the corpus against any binary -----------------------------------------------------

/// Where a repository keeps its golden corpus, relative to the repository root.
pub const CORPUS_DIR: &str = "rust/tests/golden";

/// How one case came out against the binary under test.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaseStatus {
    /// The binary answered what the base commit recorded.
    Same,
    /// The binary answered differently from the recording.
    Changed,
    /// The case could not be compared: it did not run, or its recording is unusable.
    NotRun,
}

/// One golden case's result against the binary under test.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaseOutcome {
    pub id: String,
    pub area: String,
    pub status: CaseStatus,
    /// Why it changed or why it did not run; empty for `Same`.
    pub detail: String,
}

/// Every case of one corpus directory, replayed against one binary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CorpusRun {
    pub areas: Vec<String>,
    pub outcomes: Vec<CaseOutcome>,
}

impl CorpusRun {
    pub fn count(&self, status: CaseStatus) -> usize {
        self.outcomes
            .iter()
            .filter(|outcome| outcome.status == status)
            .count()
    }
}

/// The area names of a corpus directory: every `<area>.json` under `cases/`, sorted.
pub fn corpus_areas(golden: &Path) -> Result<Vec<String>, String> {
    let dir = golden.join("cases");
    let entries =
        fs::read_dir(&dir).map_err(|e| format!("cannot list {}: {}", dir.display(), e))?;
    let mut areas: Vec<String> = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if let Some(area) = name.strip_suffix(".json") {
            areas.push(area.to_string());
        }
    }
    areas.sort();
    Ok(areas)
}

/// Replay every area of the corpus at `golden` against `bin` (an absolute or relative path to any
/// harness binary — Cargo's or an external one), normalizing paths against `repo`. `template` is
/// the scratch seat every case is copied from; it is built once with `bin`.
pub fn replay_corpus_with(
    template: &Path,
    golden: &Path,
    bin: &str,
    repo: &str,
) -> Result<CorpusRun, String> {
    let areas = corpus_areas(golden)?;
    if areas.is_empty() {
        return Err(format!(
            "{} has no area files under cases/",
            golden.display()
        ));
    }
    // Read every area first, in area order: the cases, and either that area's recording or the
    // reason there is none. Reading them all before any runs is what lets the outcomes keep the
    // corpus's order no matter which worker judges which case.
    type Recording = Result<serde_json::Map<String, Value>, String>;
    let mut loaded: Vec<(&String, Vec<Case>, Recording)> = Vec::new();
    for area in &areas {
        let cases_path = golden.join("cases").join(format!("{area}.json"));
        let expected_path = golden.join("expected").join(format!("{area}.json"));
        let cases = load_cases(&cases_path, area)?;
        let recording = match fs::read_to_string(&expected_path) {
            Ok(text) => Ok(parse_expected(&text, area)?),
            Err(error) => Err(format!(
                "no recording file {}: {error}",
                expected_path.display()
            )),
        };
        loaded.push((area, cases, recording));
    }

    // One slot per case, in that order. A case whose area has no recording did not run and needs
    // no worker, so it is settled in its own slot here rather than ahead of the rest.
    let mut outcomes: Vec<Option<CaseOutcome>> = Vec::new();
    let mut work: Vec<(usize, &Case, &serde_json::Map<String, Value>)> = Vec::new();
    for (area, cases, recording) in &loaded {
        for case in cases {
            let at = outcomes.len();
            match recording {
                Ok(expected) => {
                    outcomes.push(None);
                    work.push((at, case, expected));
                }
                Err(detail) => outcomes.push(Some(CaseOutcome {
                    id: case.id.clone(),
                    area: (*area).clone(),
                    status: CaseStatus::NotRun,
                    detail: detail.clone(),
                })),
            }
        }
    }

    // The cases are independent: each copies the template into a scratch root of its own
    // (`private_seat_root`) and removes it when it ends, so several run at once without sharing a
    // directory. One core judges 500-odd cases in over a minute, and the work is mostly copying
    // that seat and starting the binary, so it spreads well over the cores the machine has. The
    // outcomes keep the corpus's order whichever worker judged which case.
    let workers = replay_workers().min(work.len().max(1));
    let next = AtomicUsize::new(0);
    let done: Mutex<Vec<(usize, CaseOutcome)>> = Mutex::new(Vec::with_capacity(work.len()));
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| loop {
                let which = next.fetch_add(1, Ordering::Relaxed);
                let Some((at, case, expected)) = work.get(which) else {
                    return;
                };
                let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    judge_case(template, bin, repo, case, expected)
                }))
                .unwrap_or_else(|_| CaseOutcome {
                    id: case.id.clone(),
                    area: case.id.split('/').next().unwrap_or("").to_string(),
                    status: CaseStatus::NotRun,
                    detail: "the replay panicked on this case".to_string(),
                });
                done.lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .push((*at, outcome));
            });
        }
    });
    for (at, outcome) in done
        .into_inner()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
    {
        outcomes[at] = Some(outcome);
    }
    let outcomes: Vec<CaseOutcome> = outcomes.into_iter().flatten().collect();
    Ok(CorpusRun { areas, outcomes })
}

/// How many cases a corpus replay judges at once: the machine's cores, at most 8.
///
/// `HARNESS_GOLDEN_JOBS=1` puts it back to one case at a time, which reads better under a
/// debugger; that name is the knob, so it is taken as given. Under `harness resource run` the
/// budget it was given is the budget, the same way `scripts/rust-test.sh` reads it, so a replay
/// inside a host budget does not take the machine — but a budget is a ceiling on what may be used,
/// not an instruction to use it, and every case costs a copied seat and a child process, so it is
/// held to the same 8 the machine's own core count is.
fn replay_workers() -> usize {
    workers_from(
        std::env::var("HARNESS_GOLDEN_JOBS").ok().as_deref(),
        std::env::var("HARNESS_RESOURCE_JOBS").ok().as_deref(),
        std::thread::available_parallelism()
            .map(|cores| cores.get())
            .unwrap_or(1),
    )
}

/// The decision behind `replay_workers`, with the three things it reads passed in so that a test
/// can ask what a given budget comes to without setting a variable for the whole process.
fn workers_from(golden_jobs: Option<&str>, resource_jobs: Option<&str>, cores: usize) -> usize {
    if let Some(jobs) = golden_jobs.and_then(|jobs| jobs.trim().parse::<usize>().ok()) {
        return jobs.max(1);
    }
    if let Some(jobs) = resource_jobs.and_then(|jobs| jobs.trim().parse::<usize>().ok()) {
        return jobs.clamp(1, MOST_WORKERS);
    }
    cores.clamp(1, MOST_WORKERS)
}

/// The most cases a replay judges at once when nobody names a number: past this, each extra worker
/// buys less than the seat it copies costs.
const MOST_WORKERS: usize = 8;

/// [`replay_corpus_with`], building the scratch seat from `bin` first.
pub fn replay_corpus(golden: &Path, bin: &str, repo: &str) -> Result<CorpusRun, String> {
    if bin.contains('/') && !Path::new(bin).is_file() {
        return Err(format!(
            "the binary to replay against does not exist: {bin}"
        ));
    }
    let template = Template::try_build(bin)?;
    replay_corpus_with(template.path(), golden, bin, repo)
}

/// Every case id the corpus holds, in the corpus's order, without running any of them. A caller
/// that already knows the answer for every case still has to tell a declared id the corpus holds
/// from one it does not, and that is a question the files answer on their own.
pub fn corpus_case_ids(golden: &Path) -> Result<Vec<String>, String> {
    let mut ids = Vec::new();
    for area in corpus_areas(golden)? {
        let path = golden.join("cases").join(format!("{area}.json"));
        ids.extend(load_cases(&path, &area)?.into_iter().map(|case| case.id));
    }
    Ok(ids)
}

fn load_cases(path: &Path, area: &str) -> Result<Vec<Case>, String> {
    let text =
        fs::read_to_string(path).map_err(|e| format!("cannot read {}: {}", path.display(), e))?;
    let parsed: Value = serde_json::from_str(&text)
        .map_err(|e| format!("cannot parse the cases for {}: {}", area, e))?;
    Ok(parsed
        .get("cases")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .map(|raw| Case {
                    id: raw["id"].as_str().unwrap_or("").to_string(),
                    raw: raw.clone(),
                })
                .collect()
        })
        .unwrap_or_default())
}

fn parse_expected(text: &str, area: &str) -> Result<serde_json::Map<String, Value>, String> {
    let parsed: Value = serde_json::from_str(text)
        .map_err(|e| format!("cannot parse the expected results for {}: {}", area, e))?;
    Ok(parsed
        .get("cases")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default())
}

/// The kind of step `at` in a case: `argv`, `hook` or `sh`.
pub fn step_kind(case: &Value, at: i64) -> &'static str {
    case.get("steps")
        .and_then(Value::as_array)
        .and_then(|steps| steps.get(at as usize))
        .map(|step| {
            if step.get("argv").is_some() {
                "argv"
            } else if step.get("hook").is_some() {
                "hook"
            } else {
                "sh"
            }
        })
        .unwrap_or("step")
}

/// A short list of a case's steps, for a failure that names the step count.
pub fn steps_summary(case: &Value) -> String {
    let steps: Vec<String> = case
        .get("steps")
        .and_then(Value::as_array)
        .map(|steps| {
            steps
                .iter()
                .enumerate()
                .map(|(index, step)| {
                    let head = if let Some(argv) = step.get("argv").and_then(Value::as_array) {
                        let words: Vec<String> = argv
                            .iter()
                            .map(|word| word.as_str().unwrap_or("?").to_string())
                            .collect();
                        format!("harness {}", words.join(" "))
                    } else if let Some(event) = step.get("hook").and_then(Value::as_str) {
                        format!("harness hook {}", event)
                    } else {
                        "(sh)".to_string()
                    };
                    format!("    {}: {}", index, head)
                })
                .collect()
        })
        .unwrap_or_default();
    steps.join("\n")
}

/// Compare one case against its recorded result, without ever accepting a difference.
fn judge_case(
    template: &Path,
    bin: &str,
    repo: &str,
    case: &Case,
    expected: &serde_json::Map<String, Value>,
) -> CaseOutcome {
    let outcome = |status: CaseStatus, detail: String| CaseOutcome {
        id: case.id.clone(),
        area: case.id.split('/').next().unwrap_or("").to_string(),
        status,
        detail,
    };
    let recorded = expected.get(&case.id);
    let failed = expected
        .get(&format!("__failed__:{}", case.id))
        .and_then(Value::as_object);
    let Some(recorded) = recorded else {
        let detail = match failed {
            Some(error) => format!(
                "the recorder failed on this case: {}",
                error.get("error").and_then(Value::as_str).unwrap_or("?")
            ),
            None => "no recorded result".to_string(),
        };
        return outcome(CaseStatus::NotRun, detail);
    };
    if let Some(error) = recorded.get("error").and_then(Value::as_str) {
        return outcome(
            CaseStatus::NotRun,
            format!("the recorder failed on this case: {}", error),
        );
    }
    let (expect, after) = match run_case(template, bin, case, repo) {
        Ok(run) => run,
        Err(e) => {
            return outcome(
                CaseStatus::NotRun,
                format!("the replay could not run: {}", e),
            )
        }
    };
    let want_expect = recorded
        .get("expect")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if expect.len() != want_expect.len() {
        return outcome(
            CaseStatus::Changed,
            format!(
                "{} step result(s), the recording has {}\n{}",
                expect.len(),
                want_expect.len(),
                steps_summary(&case.raw)
            ),
        );
    }
    for (want, got) in want_expect.iter().zip(expect.iter()) {
        let at = want.get("step").and_then(Value::as_i64).unwrap_or_default();
        let kind = step_kind(&case.raw, at);
        if let Err(problem) = compare(kind, want, got) {
            return outcome(
                CaseStatus::Changed,
                format!("step {} ({}):\n{}", at, kind, problem),
            );
        }
    }
    let want_after = recorded
        .get("after")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    for (path, want) in &want_after {
        let Some(got) = after.get(path) else {
            return outcome(
                CaseStatus::Changed,
                format!("after {:?}: the replay produced no such file", path),
            );
        };
        let (want, got) = match (want.as_str(), got.as_str()) {
            (Some(want), Some(got)) => (
                Value::String(decided::text(want)),
                Value::String(decided::text(got)),
            ),
            _ => (want.clone(), got.clone()),
        };
        if want == got {
            continue;
        }
        let (expected_text, actual_text) =
            (want.as_str().unwrap_or(""), got.as_str().unwrap_or(""));
        return outcome(
            CaseStatus::Changed,
            format!(
                "after {:?}:\n{}",
                path,
                diff("after", expected_text, actual_text)
            ),
        );
    }
    outcome(CaseStatus::Same, String::new())
}

// --- recording what the binary prints ---------------------------------------------------------

/// Rewrites the recorded result of each entry (case id → `{"expect": …, "after": …}`) in the
/// area's `expected/<area>.json`: one that exists in place, one that does not at the end of the
/// area's cases.
/// [`record`] on one file. The file keeps the format the corpus was recorded in — Python's
/// `json.dumps(…, indent=2)`, everything outside ASCII escaped — so that accepting one case
/// changes one entry in `git diff`.
pub fn record_in(path: &Path, entries: &[(String, Value)]) -> Result<(), String> {
    let text =
        fs::read_to_string(path).map_err(|e| format!("cannot read {}: {}", path.display(), e))?;
    let mut lines: Vec<String> = text.split('\n').map(str::to_string).collect();
    let newline = lines.last().is_some_and(|line| line.is_empty());
    if newline {
        lines.pop();
    }
    // The area's cases close with `  }`, the file with `}`: a new entry goes before the former.
    let mut close = lines
        .len()
        .checked_sub(2)
        .filter(|&close| lines.get(close).map(String::as_str) == Some("  }"))
        .ok_or_else(|| format!("{} does not end with the area's cases", path.display()))?;
    for (id, entry) in entries {
        let mut rendered: Vec<String> = python_entry(id, entry)
            .lines()
            .map(str::to_string)
            .collect();
        match entry_lines(&lines, id)? {
            Some((from, to)) => {
                if lines[to].ends_with(',') {
                    rendered
                        .last_mut()
                        .expect("an entry is written in lines")
                        .push(',');
                }
                close = close + rendered.len() - (to - from + 1);
                lines.splice(from..=to, rendered);
            }
            None => {
                // What was the last entry of the area is no longer: it needs a comma now.
                if !lines[close - 1].ends_with(',') {
                    lines[close - 1].push(',');
                }
                let added = rendered.len();
                lines.splice(close..close, rendered);
                close += added;
            }
        }
    }
    let mut out = lines.join("\n");
    if newline {
        out.push('\n');
    }
    fs::write(path, out).map_err(|e| format!("cannot write {}: {}", path.display(), e))
}

/// Where the recorded result of `id` is in `lines`: the line it opens on (`    "<id>": {`) and
/// the line its closing brace is on. `None` when the area has no result for it.
fn entry_lines(lines: &[String], id: &str) -> Result<Option<(usize, usize)>, String> {
    let head = format!("    {}: {{", python_string(id));
    let Some(from) = lines.iter().position(|line| *line == head) else {
        return Ok(None);
    };
    // What the entry holds may put any character inside a string, so strings are skipped and
    // not counted.
    let mut depth = 0usize;
    let mut in_string = false;
    let mut escaped = false;
    for (offset, line) in lines[from..].iter().enumerate() {
        for c in line.chars() {
            if in_string {
                if escaped {
                    escaped = false;
                } else if c == '\\' {
                    escaped = true;
                } else if c == '"' {
                    in_string = false;
                }
            } else {
                match c {
                    '"' => in_string = true,
                    '{' | '[' => depth += 1,
                    '}' | ']' => {
                        depth = depth.checked_sub(1).ok_or_else(|| {
                            format!("the recorded result of {:?} does not open", id)
                        })?;
                        if depth == 0 {
                            return Ok(Some((from, from + offset)));
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    Err(format!("the recorded result of {:?} does not close", id))
}

/// One recorded result as it takes its place in the area's file: the line that names the case,
/// what it holds, and a closing brace without a comma.
fn python_entry(id: &str, entry: &Value) -> String {
    let member = |out: &mut String, indent: usize, key: &str, value: &str, comma: bool| {
        out.push_str(&" ".repeat(indent));
        out.push_str(&python_string(key));
        out.push_str(": ");
        out.push_str(value);
        if comma {
            out.push(',');
        }
        out.push('\n');
    };
    let mut out = format!("    {}: {{\n", python_string(id));
    let steps = entry
        .get("expect")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if steps.is_empty() {
        member(&mut out, 6, "expect", "[]", true);
    } else {
        member(&mut out, 6, "expect", "[", false);
        for (at, step) in steps.iter().enumerate() {
            out.push_str("        {\n");
            let keys = [
                ("step", step.get("step").cloned().unwrap_or(Value::Null)),
                ("exit", step.get("exit").cloned().unwrap_or(Value::Null)),
                ("out", step.get("out").cloned().unwrap_or(Value::Null)),
                ("err", step.get("err").cloned().unwrap_or(Value::Null)),
            ];
            for (at, (key, value)) in keys.iter().enumerate() {
                member(
                    &mut out,
                    10,
                    key,
                    &python_scalar(value),
                    at + 1 < keys.len(),
                );
            }
            out.push_str("        }");
            if at + 1 < steps.len() {
                out.push(',');
            }
            out.push('\n');
        }
        out.push_str("      ],\n");
    }
    let after = entry
        .get("after")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    if after.is_empty() {
        member(&mut out, 6, "after", "{}", false);
    } else {
        member(&mut out, 6, "after", "{", false);
        for (at, (path, content)) in after.iter().enumerate() {
            member(
                &mut out,
                8,
                path,
                &python_scalar(content),
                at + 1 < after.len(),
            );
        }
        out.push_str("      }\n");
    }
    out.push_str("    }");
    out
}

/// A scalar as Python's `json.dumps` writes it: a string, a number, or null.
fn python_scalar(value: &Value) -> String {
    match value {
        Value::String(text) => python_string(text),
        Value::Number(number) => number.to_string(),
        Value::Null => "null".to_string(),
        other => format!("<not a scalar: {}>", other),
    }
}

/// A string as Python's `json.dumps` writes it by default: the quote and the backslash escaped,
/// the short escapes, and everything outside printable ASCII as `\uXXXX` (a character outside
/// the BMP as its surrogate pair).
fn python_string(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            ' '..='~' => out.push(c),
            _ => {
                let mut units = [0u16; 2];
                for unit in c.encode_utf16(&mut units) {
                    out.push_str(&format!("\\u{unit:04x}"));
                }
            }
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod recording {
    use super::{entry_lines, python_entry, python_string, record_in};
    use serde_json::json;
    use std::path::PathBuf;

    const FILE: &str = "{\n  \"area\": \"one\",\n  \"cases\": {\n    \"one/a\": {\n      \"expect\": [\n        {\n          \"step\": 0,\n          \"exit\": 0,\n          \"out\": \"a{b}c\\\"\",\n          \"err\": \"\"\n        }\n      ],\n      \"after\": {}\n    },\n    \"one/b\": {\n      \"expect\": [],\n      \"after\": {\n        \"x/y.json\": \"{}\"\n      }\n    }\n  }\n}\n";

    #[test]
    fn a_string_is_written_as_python_writes_it() {
        assert_eq!(python_string("plain"), "\"plain\"");
        assert_eq!(
            python_string("a\"b\\c\n\t\u{8}\u{c}\r"),
            "\"a\\\"b\\\\c\\n\\t\\b\\f\\r\""
        );
        assert_eq!(python_string("\u{7f}"), "\"\\u007f\"");
        assert_eq!(python_string("—≤"), "\"\\u2014\\u2264\"");
        assert_eq!(python_string("\u{1f600}"), "\"\\ud83d\\ude00\"");
    }

    #[test]
    fn an_entry_is_found_by_its_braces_not_by_what_its_strings_say() {
        let lines: Vec<String> = FILE.split('\n').map(str::to_string).collect();
        assert_eq!(entry_lines(&lines, "one/a"), Ok(Some((3, 13))));
        assert_eq!(entry_lines(&lines, "one/b"), Ok(Some((14, 19))));
        assert_eq!(entry_lines(&lines, "one/c"), Ok(None));
    }

    #[test]
    fn an_entry_is_written_the_way_the_recorder_wrote_it() {
        let entry =
            json!({"expect": [{"step": 0, "exit": 2, "out": "new", "err": ""}], "after": {}});
        assert_eq!(
            python_entry("one/a", &entry),
            "    \"one/a\": {\n      \"expect\": [\n        {\n          \"step\": 0,\n          \"exit\": 2,\n          \"out\": \"new\",\n          \"err\": \"\"\n        }\n      ],\n      \"after\": {}\n    }"
        );
    }

    #[test]
    fn recording_rewrites_one_entry_in_place_and_adds_one_at_the_end() {
        let path = PathBuf::from(std::env::temp_dir())
            .join(format!("harness-golden-record-{}.json", std::process::id()));
        std::fs::write(&path, FILE).unwrap();
        record_in(
            &path,
            &[
                (
                    "one/a".to_string(),
                    json!({"expect": [{"step": 0, "exit": 2, "out": "new", "err": ""}], "after": {}}),
                ),
                (
                    "one/c".to_string(),
                    json!({"expect": [], "after": {"p": "—"}}),
                ),
            ],
        )
        .unwrap();
        let written = std::fs::read_to_string(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert_eq!(
            written,
            "{\n  \"area\": \"one\",\n  \"cases\": {\n    \"one/a\": {\n      \"expect\": [\n        {\n          \"step\": 0,\n          \"exit\": 2,\n          \"out\": \"new\",\n          \"err\": \"\"\n        }\n      ],\n      \"after\": {}\n    },\n    \"one/b\": {\n      \"expect\": [],\n      \"after\": {\n        \"x/y.json\": \"{}\"\n      }\n    },\n    \"one/c\": {\n      \"expect\": [],\n      \"after\": {\n        \"p\": \"\\u2014\"\n      }\n    }\n  }\n}\n"
        );
    }
}

#[cfg(test)]
mod workers {
    use super::{workers_from, MOST_WORKERS};

    /// A budget is a ceiling on what may be used, not an instruction to use it: a host that offers
    /// 64 jobs must not put 64 copied seats and 64 child processes on a four-core box. Asking for
    /// the replay's own number is the one way past that ceiling, because it names the replay.
    #[test]
    fn a_host_budget_cannot_raise_the_number_of_seats_past_the_ceiling() {
        assert_eq!(
            workers_from(None, None, 4),
            4,
            "the machine's own cores are taken as they are"
        );
        assert_eq!(
            workers_from(None, None, 64),
            MOST_WORKERS,
            "up to the ceiling"
        );
        assert_eq!(
            workers_from(None, Some("64"), 4),
            MOST_WORKERS,
            "a host budget is held to it"
        );
        assert_eq!(
            workers_from(None, Some("2"), 64),
            2,
            "a host budget below it is kept"
        );
        assert_eq!(
            workers_from(None, Some("0"), 4),
            1,
            "nobody judges zero cases at a time"
        );
        assert_eq!(
            workers_from(Some("16"), Some("2"), 4),
            16,
            "the replay's own number is final"
        );
        assert_eq!(
            workers_from(Some("1"), None, 64),
            1,
            "and one of them means one at a time"
        );
        assert_eq!(
            workers_from(Some("x"), Some("y"), 4),
            4,
            "what does not parse is not a number"
        );
    }
}

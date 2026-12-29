//! Optional formal checks (TLA+/TLC) for concurrency and state-machine tasks.
//!
//! Default off. A repository opts in by placing specs under `.harness/formal/<name>/` and, when a
//! task touches retry/state-machine paths, attaching a Definition-of-Done item that runs
//! [`check`]. The TLC binary is never embedded: it is a toolchain entry in `.harness/tools.toml`.
//!
//! A green run means something only when a broken variant of the same model violates a property.
//! [`check`] runs TLC on both files, refuses a configuration with no invariant or property, and
//! treats a parse error as a failure — never as a violation.
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

use regex::Regex;

use crate::bail;
use crate::util::{self, HarnessError, Result};

pub const ROOT: &str = ".harness/formal";

/// How long one TLC run may take before it counts as failed (a state space too large).
const TLC_TIMEOUT: Duration = Duration::from_secs(300);

/// Words that make a task worth considering a formal check. Matched as whole words only.
const SUGGESTION_WORDS: [&str; 11] = [
    "retry",
    "exactly-once",
    "at-most-once",
    "at-least-once",
    "state machine",
    "state-machine",
    "deadlock",
    "race",
    "concurrent",
    "idempotent",
    "distributed lock",
];

/// TLA+ keywords (lower-cased) that a module name must not be.
const TLA_KEYWORDS: [&str; 36] = [
    "assume",
    "assumption",
    "axiom",
    "by",
    "case",
    "choose",
    "constant",
    "constants",
    "define",
    "domain",
    "else",
    "enabled",
    "except",
    "extends",
    "fairness",
    "forall",
    "function",
    "if",
    "in",
    "instance",
    "lambda",
    "let",
    "local",
    "module",
    "other",
    "pick",
    "recursive",
    "sf_",
    "state",
    "subset",
    "then",
    "theorem",
    "unchanged",
    "union",
    "until",
    "variable",
];

/// The TLA+ module identifier for a slug. TLC needs the module name to equal the file name, and a
/// TLA+ identifier does not hold a hyphen; a leading digit or a keyword gets an `m_` prefix so the
/// identifier stays conventional across TLA+ tools.
pub fn module_name(name: &str) -> String {
    let slug = util::slugify(name, 40);
    let mut ident: String = slug
        .chars()
        .map(|c| if c == '-' { '_' } else { c })
        .collect();
    if ident.is_empty() {
        return "spec".to_string();
    }
    if ident.chars().next().is_some_and(|c| c.is_ascii_digit())
        || TLA_KEYWORDS.contains(&ident.as_str())
    {
        ident = format!("m_{ident}");
    }
    ident
}

/// Create a skeleton spec directory: the model, a broken variant that violates its property, the
/// configuration that names the property, and a README. Refuses to overwrite an existing spec.
pub fn init(repo: &Path, name: &str) -> Result<PathBuf> {
    if name.trim().is_empty() {
        bail!("formal init needs a name");
    }
    let name = util::slugify(name, 40);
    let dir = repo.join(ROOT).join(&name);
    if dir.exists() {
        bail!("{} already exists — refuse to overwrite", dir.display());
    }
    let module = module_name(&name);
    fs::create_dir_all(&dir).map_err(|error| HarnessError::new(error.to_string()))?;
    let write = |file: &str, text: String| -> Result<()> {
        fs::write(dir.join(file), text).map_err(|error| HarnessError::new(error.to_string()))
    };
    write(&format!("{module}.tla"), skeleton(&module, false))?;
    write(&format!("{module}_broken.tla"), skeleton(&module, true))?;
    write(
        &format!("{module}.cfg"),
        "SPECIFICATION Spec\nINVARIANT Bound\n\\* PROPERTY Liveness\n".to_string(),
    )?;
    write(
        "README.md",
        format!(
            "# Formal check: {name}\n\n\
             Files:\n\
             - `{module}.tla` — the model (module name `{module}` equals the file name, as TLC requires).\n\
             - `{module}_broken.tla` — the same model with a deliberately broken `Next`; its property must fail.\n\
             - `{module}.cfg` — the property TLC checks (`INVARIANT Bound`; add `PROPERTY <name>` for a temporal property).\n\n\
             Run through harness (TLC must be on PATH or declared in `.harness/tools.toml`):\n\n\
             ```\nharness formal check {name}\n```\n\n\
             The check passes only when `{module}.tla` holds and `{module}_broken.tla` violates a property. A parse error in either file is a failure, and a configuration with no invariant or property is refused. Keep the broken variant: it runs every time, so a weakened property shows.\n"
        ),
    )?;
    Ok(dir)
}

fn skeleton(module: &str, broken: bool) -> String {
    if broken {
        format!(
            "---- MODULE {module}_broken ----\nEXTENDS Integers\n\n\\* Same variables and property as {module}.tla; Next is deliberately wrong so Bound fails.\nVARIABLE x\n\nInit == x = 0\nNext == x' = IF x < 3 THEN x + 1 ELSE x\nSpec == Init /\\ [][Next]_x\n\nBound == x \\in 0..2\n====\n"
        )
    } else {
        format!(
            "---- MODULE {module} ----\nEXTENDS Integers\n\n\\* Replace the variables and Next with the real ones. Bound must hold in every reachable state.\nVARIABLE x\n\nInit == x = 0\nNext == x' = IF x < 2 THEN x + 1 ELSE x\nSpec == Init /\\ [][Next]_x\n\nBound == x \\in 0..2\n====\n"
        )
    }
}

/// Run TLC against `.harness/formal/<name>/<module>.tla` and its broken variant.
///
/// Refuses a model whose config names no invariant or property, and a directory with no broken
/// variant. Passes only when the model holds and the broken variant violates a property.
pub fn check(repo: &Path, name: &str) -> Result<CheckResult> {
    if name.trim().is_empty() {
        bail!("formal check needs a name");
    }
    let name = util::slugify(name, 40);
    let dir = repo.join(ROOT).join(&name);
    let module = module_name(&name);
    let (spec, cfg, broken_spec) = locate(&dir, &module, &name)?;
    let cfg_text = fs::read_to_string(&cfg)
        .map_err(|error| HarnessError::new(format!("{}: {error}", cfg.display())))?;
    let properties = cfg_properties(&cfg_text);
    if properties.is_empty() {
        bail!(
            "{} names no invariant or property — a model with nothing to check is refused; add `INVARIANT <name>` or `PROPERTY <name>`",
            cfg.display()
        );
    }
    let tlc = find_tlc()?;
    let main = run_model(&tlc, &dir, &spec, &cfg, "model")?;
    let broken = run_model(&tlc, &dir, &broken_spec, &cfg, "broken variant")?;
    let (passed, reason) = judge(&main, &broken);
    Ok(CheckResult {
        name,
        checker: tlc.display().to_string(),
        properties,
        main,
        broken,
        passed,
        reason,
    })
}

/// Names checked by a TLC configuration: the operands of `INVARIANT(S)` and `PROPERTY/PROPERTIES`.
/// Comment lines (`\* …` and `(* … *)`) are ignored.
pub fn cfg_properties(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut cleaned = String::with_capacity(text.len());
    let mut index = 0;
    while index < chars.len() {
        if chars[index] == '\\' && chars.get(index + 1) == Some(&'*') {
            while index < chars.len() && chars[index] != '\n' {
                index += 1;
            }
        } else if chars[index] == '(' && chars.get(index + 1) == Some(&'*') {
            index += 2;
            while index + 1 < chars.len() && !(chars[index] == '*' && chars[index + 1] == ')') {
                index += 1;
            }
            index = if index + 1 < chars.len() {
                index + 2
            } else {
                chars.len()
            };
        } else {
            cleaned.push(chars[index]);
            index += 1;
        }
    }
    let mut names = Vec::new();
    for line in cleaned.lines() {
        let mut words = line.split_whitespace();
        let Some(keyword) = words.next() else {
            continue;
        };
        if matches!(
            keyword.to_ascii_uppercase().as_str(),
            "INVARIANT" | "INVARIANTS" | "PROPERTY" | "PROPERTIES"
        ) {
            names.extend(words.map(str::to_string));
        }
    }
    names
}

fn locate(dir: &Path, module: &str, name: &str) -> Result<(PathBuf, PathBuf, PathBuf)> {
    let named = dir.join(format!("{module}.tla"));
    let legacy = dir.join("spec.tla");
    let (spec, stem) = if named.is_file() {
        (named, module.to_string())
    } else if legacy.is_file() {
        (legacy, "spec".to_string())
    } else {
        bail!(
            "no formal spec at {} — `harness formal init {name}` first",
            named.display()
        );
    };
    let cfg = dir.join(format!("{stem}.cfg"));
    if !cfg.is_file() {
        bail!(
            "no formal config at {} — add `{stem}.cfg` with `SPECIFICATION Spec` and `INVARIANT <name>` or `PROPERTY <name>`",
            cfg.display()
        );
    }
    let broken = dir.join(format!("{stem}_broken.tla"));
    if !broken.is_file() {
        bail!(
            "no broken variant at {} — a check that never failed proves nothing; keep `{stem}_broken.tla` beside the model",
            broken.display()
        );
    }
    Ok((spec, cfg, broken))
}

fn run_model(tlc: &Path, dir: &Path, spec: &Path, cfg: &Path, label: &str) -> Result<RunResult> {
    let metadir = util::TempDir::new("formal-tlc-")?;
    let file = |path: &Path| {
        path.file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default()
            .to_string()
    };
    let argv = vec![
        tlc.display().to_string(),
        "-config".to_string(),
        file(cfg),
        "-metadir".to_string(),
        metadir.path().display().to_string(),
        file(spec),
    ];
    let (exit_code, stdout, stderr) = util::capture(&argv, dir, TLC_TIMEOUT, &[]);
    let verdict = classify(exit_code, &stdout, &stderr);
    Ok(RunResult {
        label: label.to_string(),
        file: file(spec),
        exit_code,
        stdout,
        stderr,
        verdict,
    })
}

fn classify(exit_code: i32, stdout: &str, stderr: &str) -> Verdict {
    let all = format!("{stdout}\n{stderr}").to_lowercase();
    let parse_error = matches!(exit_code, 150 | 151)
        || all.contains("parse error")
        || all.contains("parsing or semantic analysis failed")
        || all.contains("fatal errors while parsing")
        || all.contains("semantic errors")
        || all.contains("could not parse module");
    if parse_error {
        return Verdict::ParseError;
    }
    let violated = matches!(exit_code, 10..=14)
        || all.contains("is violated")
        || all.contains("were violated")
        || all.contains("deadlock reached");
    if violated {
        return Verdict::Violated;
    }
    if exit_code == 0 {
        Verdict::Held
    } else {
        Verdict::Failed
    }
}

fn judge(main: &RunResult, broken: &RunResult) -> (bool, String) {
    if main.verdict != Verdict::Held {
        let why = match main.verdict {
            Verdict::ParseError => format!(
                "{} did not parse — a parse error is a failure, not a pass",
                main.file
            ),
            Verdict::Violated => format!("{} violates a property", main.file),
            Verdict::Failed => format!(
                "{} failed to check (exit {}){}",
                main.file,
                main.exit_code,
                detail(&main.stderr)
            ),
            Verdict::Held => unreachable!(),
        };
        return (false, why);
    }
    if broken.verdict != Verdict::Violated {
        let why = match broken.verdict {
            Verdict::Held => format!(
                "the broken variant {} passed — its property does not catch the fault, so the green run proves nothing",
                broken.file
            ),
            Verdict::ParseError => format!(
                "the broken variant {} did not parse — a parse error is not a property violation",
                broken.file
            ),
            Verdict::Failed => format!(
                "the broken variant {} failed for another reason (exit {}){}",
                broken.file,
                broken.exit_code,
                detail(&broken.stderr)
            ),
            Verdict::Violated => unreachable!(),
        };
        return (false, why);
    }
    (
        true,
        format!(
            "{} holds and the broken variant {} violates a property",
            main.file, broken.file
        ),
    )
}

fn detail(stderr: &str) -> String {
    let line = stderr.lines().next().unwrap_or("").trim();
    if line.is_empty() {
        String::new()
    } else {
        format!(": {line}")
    }
}

/// Whether this task text should consider a formal check (heuristic trigger, whole words only).
pub fn suggested(goal_or_dod: &str) -> bool {
    static PATTERN: OnceLock<Regex> = OnceLock::new();
    let pattern = PATTERN.get_or_init(|| {
        let parts: Vec<String> = SUGGESTION_WORDS
            .iter()
            .map(|word| format!("(?:^|[^a-z0-9_]){}(?:$|[^a-z0-9_])", regex::escape(word)))
            .collect();
        Regex::new(&format!("(?i){}", parts.join("|"))).expect("formal suggestion pattern")
    });
    pattern.is_match(goal_or_dod)
}

/// What one TLC run said.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// Exit 0 and no error: the model or variant holds.
    Held,
    /// TLC found a property violation (exit 10–14 or a violation message).
    Violated,
    /// TLC could not parse or analyse the model or configuration (exit 150/151 or a parse message).
    ParseError,
    /// Another non-zero exit, or a timeout.
    Failed,
}

impl Verdict {
    pub fn as_str(self) -> &'static str {
        match self {
            Verdict::Held => "held",
            Verdict::Violated => "violated a property",
            Verdict::ParseError => "parse error",
            Verdict::Failed => "failed",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunResult {
    pub label: String,
    pub file: String,
    pub exit_code: i32,
    pub stdout: String,
    pub stderr: String,
    pub verdict: Verdict,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckResult {
    pub name: String,
    pub checker: String,
    pub properties: Vec<String>,
    pub main: RunResult,
    pub broken: RunResult,
    pub passed: bool,
    pub reason: String,
}

fn find_tlc() -> Result<PathBuf> {
    for candidate in ["tlc", "tlc2"] {
        if let Some(path) = crate::route::which(candidate) {
            return Ok(path);
        }
    }
    if crate::route::which("java").is_some() {
        bail!(
            "tlc is not on PATH (java is, but no tla2tools jar is known); install TLA+ Toolbox / tla2tools and expose `tlc`, or add a toolchain step in .harness/tools.toml"
        );
    }
    bail!(
        "tlc is not on PATH; install TLA+ Toolbox / tla2tools and expose `tlc`, or add a toolchain step in .harness/tools.toml"
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::Home;
    use crate::util::TempDir;
    use std::os::unix::fs::PermissionsExt;

    fn fake_tlc(dir: &Path, script: &str) -> String {
        let bin = dir.join("bin");
        fs::create_dir_all(&bin).unwrap();
        let path = bin.join("tlc");
        fs::write(&path, format!("#!/bin/sh\n{script}\n")).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        bin.to_str().unwrap().to_string()
    }

    #[test]
    fn init_writes_skeleton_once() {
        let scratch = TempDir::new("formal-").unwrap();
        let dir = init(scratch.path(), "RetryQueue").unwrap();
        assert!(dir.join("retryqueue.tla").is_file());
        assert!(dir.join("retryqueue_broken.tla").is_file());
        assert!(dir.join("retryqueue.cfg").is_file());
        assert!(dir.join("README.md").is_file());
        assert!(init(scratch.path(), "RetryQueue").is_err());
    }

    #[test]
    fn any_legal_name_gives_a_module_that_matches_its_file() {
        let scratch = TempDir::new("formal-names-").unwrap();
        for (name, module) in [
            ("retry-queue", "retry_queue"),
            ("9lives", "m_9lives"),
            ("module", "m_module"),
            ("payment_client", "payment_client"),
        ] {
            let dir = init(scratch.path(), name).unwrap();
            let spec = dir.join(format!("{module}.tla"));
            let broken = dir.join(format!("{module}_broken.tla"));
            let cfg = dir.join(format!("{module}.cfg"));
            assert!(spec.is_file(), "{name}: {}", spec.display());
            assert!(broken.is_file(), "{name}: {}", broken.display());
            assert!(cfg.is_file(), "{name}: {}", cfg.display());
            let text = fs::read_to_string(&spec).unwrap();
            assert!(
                text.starts_with(&format!("---- MODULE {module} ----\n")),
                "{name}: module header does not match file stem {module}:\n{text}"
            );
            let broken_text = fs::read_to_string(&broken).unwrap();
            assert!(
                broken_text.starts_with(&format!("---- MODULE {module}_broken ----\n")),
                "{name}: broken module header does not match file stem:\n{broken_text}"
            );
            assert!(!cfg_properties(&fs::read_to_string(&cfg).unwrap()).is_empty());
        }
    }

    #[test]
    fn suggested_triggers_on_retry_language() {
        assert!(suggested("make the payment client retry idempotently"));
        assert!(suggested("the state machine must not deadlock"));
        assert!(!suggested("rename the helper"));
    }

    #[test]
    fn suggested_matches_whole_words_only() {
        assert!(!suggested("fix the trace view"), "trace contains race");
        assert!(!suggested("the tracer shows a brace"));
        assert!(suggested("fix a race condition"));
        assert!(suggested("two concurrent writers"));
        assert!(suggested("deliver exactly-once"));
        assert!(suggested("an at-most-once queue"));
        assert!(!suggested("retrying the request"));
    }

    #[test]
    fn cfg_properties_reads_invariants_and_properties() {
        assert_eq!(
            cfg_properties("SPECIFICATION Spec\nINVARIANT TypeOK\nPROPERTY Liveness\n"),
            vec!["TypeOK".to_string(), "Liveness".to_string()]
        );
        assert_eq!(
            cfg_properties("\\* INVARIANT TypeOK\n(* PROPERTY Liveness *)\nSPECIFICATION Spec\n"),
            Vec::<String>::new()
        );
        assert_eq!(
            cfg_properties("INVARIANTS A B\nPROPERTIES C\n"),
            vec!["A".to_string(), "B".to_string(), "C".to_string()]
        );
    }

    #[test]
    fn check_without_spec_names_the_path() {
        let scratch = TempDir::new("formal-miss-").unwrap();
        let error = check(scratch.path(), "missing").unwrap_err();
        assert!(error.to_string().contains("no formal spec"));
    }

    #[test]
    fn check_refuses_a_model_with_no_properties() {
        let scratch = TempDir::new("formal-empty-").unwrap();
        let _home = Home::new("formal-empty-home-");
        let dir = init(scratch.path(), "empty-model").unwrap();
        fs::write(dir.join("empty_model.cfg"), "SPECIFICATION Spec\n").unwrap();
        let error = check(scratch.path(), "empty-model").unwrap_err();
        let message = error.to_string();
        assert!(
            message.contains("no invariant or property"),
            "unexpected error: {message}"
        );
    }

    #[test]
    fn check_refuses_a_missing_broken_variant() {
        let scratch = TempDir::new("formal-nobroken-").unwrap();
        let dir = init(scratch.path(), "no-broken").unwrap();
        fs::remove_file(dir.join("no_broken_broken.tla")).unwrap();
        let error = check(scratch.path(), "no-broken").unwrap_err();
        assert!(error.to_string().contains("no broken variant"), "{error}");
    }

    #[test]
    fn check_passes_only_when_the_model_holds_and_the_broken_variant_violates() {
        let scratch = TempDir::new("formal-pass-").unwrap();
        let mut home = Home::new("formal-pass-home-");
        init(scratch.path(), "retry-queue").unwrap();
        let path = fake_tlc(
            scratch.path(),
            "case \"$*\" in\n  *_broken.tla*) echo 'Error: Invariant Bound is violated.'; exit 12 ;;\n  *) echo 'Model checking completed. No error has been found.'; exit 0 ;;\nesac",
        );
        home.set_more("PATH", &path);
        let result = check(scratch.path(), "retry-queue").unwrap();
        assert!(result.passed, "{}", result.reason);
        assert_eq!(result.main.verdict, Verdict::Held);
        assert_eq!(result.broken.verdict, Verdict::Violated);
        assert_eq!(result.properties, vec!["Bound".to_string()]);
    }

    #[test]
    fn check_fails_on_a_parse_error_in_either_file() {
        let scratch = TempDir::new("formal-parse-").unwrap();
        let mut home = Home::new("formal-parse-home-");
        init(scratch.path(), "parse-model").unwrap();
        let all_parse = fake_tlc(
            scratch.path(),
            "echo '***Parse Error***'; echo 'Error: Parsing or semantic analysis failed.'; exit 150",
        );
        home.set_more("PATH", &all_parse);
        let result = check(scratch.path(), "parse-model").unwrap();
        assert!(!result.passed);
        assert_eq!(result.main.verdict, Verdict::ParseError);
        assert!(result.reason.contains("parse"), "{}", result.reason);
        let broken_parse = fake_tlc(
            scratch.path(),
            "case \"$*\" in\n  *_broken.tla*) echo '***Parse Error***'; exit 150 ;;\n  *) echo 'No error has been found.'; exit 0 ;;\nesac",
        );
        home.set_more("PATH", &broken_parse);
        let result = check(scratch.path(), "parse-model").unwrap();
        assert!(!result.passed);
        assert_eq!(result.main.verdict, Verdict::Held);
        assert_eq!(result.broken.verdict, Verdict::ParseError);
        assert!(
            result.reason.contains("not a property violation"),
            "{}",
            result.reason
        );
    }

    #[test]
    fn check_fails_when_the_model_violates_or_the_broken_variant_passes() {
        let scratch = TempDir::new("formal-bad-").unwrap();
        let mut home = Home::new("formal-bad-home-");
        init(scratch.path(), "bad-model").unwrap();
        let main_violates = fake_tlc(
            scratch.path(),
            "echo 'Error: Invariant Bound is violated.'; exit 12",
        );
        home.set_more("PATH", &main_violates);
        let result = check(scratch.path(), "bad-model").unwrap();
        assert!(!result.passed);
        assert_eq!(result.main.verdict, Verdict::Violated);
        assert!(result.reason.contains("violates a property"));
        let broken_holds = fake_tlc(scratch.path(), "echo 'No error has been found.'; exit 0");
        home.set_more("PATH", &broken_holds);
        let result = check(scratch.path(), "bad-model").unwrap();
        assert!(!result.passed);
        assert_eq!(result.broken.verdict, Verdict::Held);
        assert!(
            result.reason.contains("broken variant"),
            "{}",
            result.reason
        );
    }
}

//! One independent audit per active project per UTC day. Only the launcher's
//! inventory is executable. Shared files never supply commands or paths.
//! The project store must provide atomic rename and inter-host flock.
use crate::evidence::{self, CommandSpec};
use crate::paths::Project;
use crate::util::{self, Result};
use crate::{bail, place_slots};
use serde_json::json;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

const WORKER: &str = "--internal-verify-audit";
const INSIDE: &str = "HARNESS_VERIFY_AUDITING";
const INVENTORY: &str = "HARNESS_VERIFY_AUDIT_COMMANDS";

/// Including this generation in receipt keys invalidates previous receipts on
/// every reader of this store. A malformed state must never enable reuse.
pub fn epoch(store: &Path) -> Option<String> {
    match util::read_json(&store.join("audit-generation.json")).ok()? {
        None => Some("0".into()),
        Some(value) => Some(value["generation"].as_u64()?.to_string()),
    }
}

fn revoke(store: &Path, day: &str, tree: &str, inventory: &str) -> Result<()> {
    let path = store.join("audit-generation.json");
    util::update_json(&path, json!({"generation":0}), 0o600, |state| {
        let Some(next) = state["generation"].as_u64().and_then(|n| n.checked_add(1)) else {
            bail!("invalid verification generation")
        };
        state["generation"] = json!(next);
        state["day"] = json!(day);
        state["tree"] = json!(tree);
        state["blocked"][tree] = json!(inventory);
        Ok(())
    })
}

// A simple generation bump is insufficient: a short gate that just missed
// a failure cannot clear it by repeating the same short check.
fn blocked(store: &Path, tree: &str) -> Result<Option<String>> {
    let Some(state) = util::read_json(&store.join("audit-generation.json"))? else {
        return Ok(None);
    };
    if state["generation"].as_u64().is_none()
        || (state.get("blocked").is_some() && !state["blocked"].is_object())
    {
        bail!("unreadable audit generation")
    }
    match state["blocked"].get(tree) {
        None => Ok(None),
        Some(value) if value.is_string() => Ok(value.as_str().map(String::from)),
        _ => bail!("unreadable audit hold"),
    }
}

pub fn held(project: &Project, tree: &str, command: &str, recheck: bool) -> Result<bool> {
    if tree.is_empty() {
        return Ok(false);
    }
    let store = crate::verify_share::store(project);
    let Some(expected) = blocked(&store, tree)? else {
        return Ok(false);
    };
    if recheck {
        let commands = [command.to_string()];
        let checks = inventory(project, &commands)?;
        if expected != util::digest(&format!("{checks:?}"), 64) {
            bail!("restore the original audit inventory before rechecking")
        }
        // The count is what makes this one its own. `util::now` is truncated to whole seconds
        // everywhere in harness, and `HARNESS_NOW` can pin it outright, so two rechecks a second
        // apart -- or every recheck of a pinned run -- would otherwise carry the same id, and the
        // second would find the first's report concluded and do nothing, leaving the hold that the
        // inventory now passes (#640).
        static RECHECKS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let id = format!(
            "{}-recheck-{}-{}-{}",
            day(),
            std::process::id(),
            util::now().timestamp_micros(),
            RECHECKS.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        );
        audit(project, &store, &commands, tree, &id)?;
    }
    Ok(blocked(&store, tree)?.is_some())
}

fn day() -> String {
    util::now().date_naive().to_string()
}

fn concluded(report: &Path) -> bool {
    util::read_json(report)
        .ok()
        .flatten()
        .is_some_and(|v| matches!(v["outcome"].as_str(), Some("pass" | "fail")))
}

fn report_path(store: &Path, day: &str) -> std::path::PathBuf {
    store.join("audits").join(format!("{day}.json"))
}

/// Called after a successful incremental gate. No shell, source or log content
/// is persisted to the shared audit directory. Workers arbitrate the actual run.
pub fn schedule(project: &Project, store: &Path, commands: &[String], snapshot: &str) {
    if std::env::var_os(INSIDE).is_some()
        || snapshot.is_empty()
        || commands.is_empty()
        || !store.is_absolute()
        || concluded(&report_path(store, &day()))
    {
        return;
    }
    if inventory(project, commands).is_err() {
        // An unavailable adapter is a gap, not a green audit. Don't overwrite
        // another machine's attempt while it is still executing.
        if let Ok(Some(_guard)) = util::locked_within(&store.join("audit"), Duration::ZERO) {
            let report = report_path(store, &day());
            if !report.exists() {
                let _ = util::write_json(
                    &report,
                    &json!({
                        "day":day(),"tree":snapshot,"outcome":"incomplete",
                        "reason":"missing exhaustive inventory","checks":[]
                    }),
                    0o600,
                );
            }
        }
        return;
    }
    let (Ok(exe), Ok(plan)) = (std::env::current_exe(), serde_json::to_string(commands)) else {
        return;
    };
    let mut cmd = Command::new(exe);
    cmd.arg(WORKER)
        .arg(store)
        .arg(snapshot)
        .env(INSIDE, "1")
        .env("HARNESS_VERIFY_AUDIT_HEAD", util::git_head(&project.root))
        .env("HARNESS_VERIFY_AUDIT_PLAN", plan)
        .env_remove(place_slots::SLOT_PID)
        .env_remove(place_slots::SLOT_PLACE)
        .env_remove("HARNESS_SESSION")
        .current_dir(&project.root)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // SAFETY: setsid is async-signal-safe and touches only the forked child.
    unsafe {
        use std::os::unix::process::CommandExt;
        cmd.pre_exec(|| {
            if libc::setsid() < 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    if let Err(error) = cmd.spawn() {
        eprintln!("harness: cannot start daily verification audit: {error}");
    }
}

/// Internal re-exec before normal CLI parsing, never a public command.
pub fn worker() -> Option<i32> {
    let mut args = std::env::args_os().skip(1);
    if args.next()? != WORKER || std::env::var(INSIDE).as_deref() != Ok("1") {
        return None;
    }
    let mut start = || -> Result<()> {
        let (Some(store), Some(tree)) = (args.next(), args.next()) else {
            bail!("missing audit location")
        };
        let plan = std::env::var("HARNESS_VERIFY_AUDIT_PLAN").unwrap_or_default();
        let Ok(commands) = serde_json::from_str::<Vec<String>>(&plan) else {
            bail!("missing audit inventory")
        };
        std::env::remove_var("HARNESS_VERIFY_AUDIT_PLAN");
        let project = Project::new(std::env::current_dir()?);
        if Path::new(&store) != crate::verify_share::store(&project) {
            bail!("audit store no longer matches the project")
        }
        let terms = crate::contract::in_force(&project);
        if commands.len() != 1
            || terms["verify"].as_str() != Some(commands[0].trim())
            || tree.is_empty()
            || std::env::var("HARNESS_VERIFY_AUDIT_HEAD").ok()
                != Some(util::git_head(&project.root))
        {
            bail!("audit snapshot or contract changed")
        }
        audit(
            &project,
            Path::new(&store),
            &commands,
            &tree.to_string_lossy(),
            &day(),
        )
    };
    Some(if start().is_ok() { 0 } else { 1 })
}

// The accepted whole command covers the contract's parts. Project wrappers
// with their own internal selectors need an exhaustive executor-side inventory.
// Additional commands are argv lists, scoped to a project by the executor.
fn inventory(project: &Project, commands: &[String]) -> Result<Vec<CommandSpec>> {
    let mut checks = Vec::new();
    let mut complete = true;
    for cmd in commands {
        if cmd.trim().is_empty() {
            bail!("empty audit command")
        }
        if let Some(parts) = crate::verify_plan::inferred(&project.root, cmd) {
            // Audit every predicate even if an earlier one would short circuit.
            checks.extend(parts.into_iter().map(|part| CommandSpec::Shell(part.run)));
            continue;
        }
        complete &= known_suite(project, cmd.trim());
        let spec = if cmd.trim() == "go test ./..." {
            CommandSpec::Args(util::strings(&["go", "test", "-count=1", "./..."]))
        } else {
            CommandSpec::Shell(cmd.clone())
        };
        if !checks.contains(&spec) {
            checks.push(spec);
        }
    }
    if checks.is_empty() {
        bail!("missing audit command")
    }
    if let Some(raw) = std::env::var_os(INVENTORY) {
        let Ok(by_project) = serde_json::from_str::<
            std::collections::BTreeMap<String, Vec<Vec<String>>>,
        >(&raw.to_string_lossy()) else {
            bail!("invalid project audit inventory")
        };
        if let Some(additional) = by_project.get(&project.id()) {
            complete |= !additional.is_empty();
            for argv in additional {
                if argv.first().is_none_or(|s| s.trim().is_empty()) {
                    bail!("empty audit program")
                }
                let spec = CommandSpec::Args(argv.clone());
                if !checks.contains(&spec) {
                    checks.push(spec);
                }
            }
        }
    }
    if !complete {
        bail!("no exhaustive audit inventory for this wrapper")
    }
    Ok(checks)
}

fn known_suite(project: &Project, command: &str) -> bool {
    // Only recognize selectors with known all-check semantics. An opaque
    // wrapper may filter by changed files internally. Never call it a full
    // audit, or run it a second time, without a trusted inventory.
    match command {
        "cargo test --workspace --all-targets" | "cargo test --workspace" | "go test ./..." => true,
        "make verify" => {
            let script = project.root.join("scripts/rust-test.sh");
            std::fs::read(script)
                .is_ok_and(|content| content == include_bytes!("../../scripts/rust-test.sh"))
                && std::fs::read(project.root.join("Makefile"))
                    .is_ok_and(|content| content == include_bytes!("../../Makefile"))
        }
        _ => false,
    }
}

fn audit(
    project: &Project,
    store: &Path,
    commands: &[String],
    tree: &str,
    day: &str,
) -> Result<()> {
    let report = report_path(store, day);
    let Some(_guard) = util::locked_within(&store.join("audit"), Duration::ZERO)? else {
        return Ok(());
    };
    if concluded(&report) {
        return Ok(());
    }
    let mut record = json!({"day":day, "tree":tree, "outcome":"incomplete","checks":[]});
    util::write_json(&report, &record, 0o600)?;
    let checks = inventory(project, commands)?;
    let inventory_id = util::digest(&format!("{checks:?}"), 64);
    if blocked(store, tree)?.is_some_and(|expected| expected != inventory_id) {
        bail!("audit inventory no longer matches failed checks")
    }
    let config = project.config()?;
    let slot = place_slots::admit(&project.root, "daily verification audit", "")?;
    let mut env = slot.child_env();
    env.push((INSIDE.into(), "1".into()));

    let inputs = crate::verif_cache::inputs(&project.root, Some(config));
    let stable = || {
        !tree.is_empty()
            && !inputs.unknown
            && util::git_content_id(&project.root, &config.state.dir) == tree
            && inputs == crate::verif_cache::inputs(&project.root, Some(config))
    };
    let head = util::git_head(&project.root);
    record["head"] = json!(head);
    record["expected"] = json!(checks.len());
    util::write_json(&report, &record, 0o600)?;
    let mut failed = false;
    let mut missing = false;
    for (index, spec) in checks.iter().enumerate() {
        if !stable() || head != util::git_head(&project.root) {
            bail!("audit snapshot changed")
        }
        let result = evidence::run_recorded_env(
            project,
            spec,
            &format!("audit:{day}:{index}"),
            "",
            Some(config.gates.timeout_minutes.max(0) as f64 * 60.),
            &[],
            false,
            None,
            &env,
        );
        let entry = match result {
            Ok(meta) => {
                if meta.exit_code != 0 || meta.pipeline {
                    if !failed {
                        revoke(store, day, tree, &inventory_id)?;
                    }
                    failed = true;
                }
                missing |= meta.timed_out || meta.pipeline || matches!(meta.exit_code, 126 | 127);
                json!({"id":meta.id,"exit":meta.exit_code,"timeout":meta.timed_out,"pipeline":meta.pipeline})
            }
            Err(_) => {
                missing = true;
                json!({"error":"no evidence"})
            }
        };
        record["checks"].as_array_mut().unwrap().push(entry);
        util::write_json(&report, &record, 0o600)?;
    }
    if !stable() || head != util::git_head(&project.root) || missing {
        bail!("audit evidence incomplete")
    }
    record["outcome"] = json!(if failed { "fail" } else { "pass" });
    util::write_json(&report, &record, 0o600)?;
    if !failed && blocked(store, tree)?.is_some() {
        util::update_json(
            &store.join("audit-generation.json"),
            json!({}),
            0o600,
            |state| {
                if let Some(map) = state["blocked"].as_object_mut() {
                    map.remove(tree);
                }
                Ok(())
            },
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{self, Home};

    fn sandbox() -> (Home, Project, String) {
        let mut home = Home::new("daily-audit-");
        let root = home.dir.path().join("project");
        testutil::repository(&root);
        let project = Project::named(&root, "demo");
        let tree = util::git_content_id(&root, &project.config().unwrap().state.dir);
        assert!(!tree.is_empty());
        home.set_more(INVENTORY, r#"{"demo":[["false"],["true"]]}"#);
        (home, project, tree)
    }

    #[test]
    fn independent_predicates_are_replayed_without_short_circuiting() {
        let (mut home, project, _) = sandbox();
        home.set_more(INVENTORY, "{}");
        std::fs::write(project.root.join("first"), "").unwrap();
        std::fs::write(project.root.join("second"), "checked").unwrap();
        let tree = util::git_content_id(&project.root, &project.config().unwrap().state.dir);
        let store = home.dir.path().join("state");
        audit(
            &project,
            &store,
            &util::strings(&["test -s first && test -f second"]),
            &tree,
            "2026-12-01",
        )
        .unwrap();
        let result = util::read_json(&report_path(&store, "2026-12-01"))
            .unwrap()
            .unwrap();
        assert_eq!(result["checks"][0]["exit"], 1);
        assert_eq!(result["checks"][1]["exit"], 0);
    }

    #[test]
    fn inactive_claims_retry_and_exhaustive_checks_run_even_after_failure() {
        let (home, project, tree) = sandbox();
        let store = home.dir.path().join("state");
        let commands = util::strings(&["true"]);
        let report = report_path(&store, "2026-12-01");
        let held = util::locked(&store.join("audit"), Duration::ZERO).unwrap();
        audit(&project, &store, &commands, &tree, "2026-12-01").unwrap();
        assert!(!report.exists());
        drop(held);
        assert_eq!(epoch(&store).unwrap(), "0");
        audit(&project, &store, &commands, &tree, "2026-12-01").unwrap();
        let result = util::read_json(&report).unwrap().unwrap();
        assert_eq!(result["outcome"], "fail");
        assert_eq!(result["checks"][0]["exit"], 0);
        assert_eq!(result["checks"][1]["exit"], 1);
        assert_eq!(result["checks"][2]["exit"], 0);
        assert_eq!(epoch(&store).unwrap(), "1");
        audit(&project, &store, &commands, &tree, "2026-12-01").unwrap();
        assert_eq!(epoch(&store).unwrap(), "1");
        audit(&project, &store, &commands, &tree, "2026-12-02").unwrap();
        assert_eq!(epoch(&store).unwrap(), "2");
    }

    #[test]
    fn a_short_gate_cannot_clear_an_audit_failure() {
        let (mut home, project, tree) = sandbox();
        home.set_more("HARNESS_VERIFY_STORE", "");
        let store = crate::verify_share::store(&project);
        let marker = home.dir.path().join("external-ready");
        let original = json!({"demo":[["test","-f",marker]]}).to_string();
        home.set_more(INVENTORY, &original);
        audit(&project, &store, &["true".into()], &tree, "2026-12-01").unwrap();
        assert!(held(&project, &tree, "true", false).unwrap());
        home.set_more(INVENTORY, r#"{"demo":[["true"]]}"#);
        assert!(held(&project, &tree, "true", true).is_err());
        home.set_more(INVENTORY, &original);
        assert!(held(&project, &tree, "true", true).unwrap());
        std::fs::write(marker, "available").unwrap();
        assert!(!held(&project, &tree, "true", true).unwrap());
        assert!(!held(&project, &tree, "true", false).unwrap());
    }

    #[test]
    fn a_recheck_is_not_taken_for_the_one_before_it_on_a_pinned_clock() {
        let (mut home, project, tree) = sandbox();
        home.set_more("HARNESS_VERIFY_STORE", "");
        // Pinned, so every recheck of this run reads the same instant. The id has to tell them
        // apart on its own (#640); the case above only catches this when two rechecks happen to
        // straddle a second boundary, which on this machine was 1 run in 25.
        home.set_more("HARNESS_NOW", "2026-12-01T00:00:00Z");
        let store = crate::verify_share::store(&project);
        let marker = home.dir.path().join("external-ready");
        let inventory = json!({"demo":[["test","-f",&marker]]}).to_string();
        home.set_more(INVENTORY, &inventory);
        audit(&project, &store, &["true".into()], &tree, "2026-12-01").unwrap();
        assert!(held(&project, &tree, "true", false).unwrap());
        assert!(
            held(&project, &tree, "true", true).unwrap(),
            "the check still fails"
        );
        std::fs::write(&marker, "available").unwrap();
        assert!(
            !held(&project, &tree, "true", true).unwrap(),
            "the recheck was taken for the one before it, so the hold could not be lifted"
        );
    }

    #[test]
    fn unknown_inventory_or_a_moving_tree_cannot_pass() {
        let (mut home, project, tree) = sandbox();
        let store = home.dir.path().join("state");
        let commands = util::strings(&["true"]);
        let report = report_path(&store, "2026-12-01");
        home.set_more(INVENTORY, r#"{"other":[["false"]]}"#);
        assert!(audit(&project, &store, &commands, &tree, "2026-12-01").is_err());
        assert!(!concluded(&report));
        home.set_more(INVENTORY, r#"{"demo":[["true"]]}"#);
        assert!(audit(&project, &store, &commands, "changed", "2026-12-01").is_err());
        assert!(!concluded(&report));
        audit(&project, &store, &commands, &tree, "2026-12-01").unwrap();
        assert!(concluded(&report));
        assert_eq!(epoch(&store).unwrap(), "0");
        std::fs::write(store.join("audit-generation.json"), "{").unwrap();
        assert_eq!(epoch(&store), None);
    }
}

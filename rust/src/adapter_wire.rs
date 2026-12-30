//! Borrowed hook-adapter wiring: prefer agent-hooks, else agentseam.
//!
//! Does not vendor either tool. Writes a local hooks entry that points at
//! `harness hook auto`, then asks the adapter's own installer to register its
//! shim for Gemini CLI / OpenCode / Copilot. See
//! `docs/integrations-landscape.md`.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{json, Map, Value};

use crate::bail;
use crate::integrations::launcher;
use crate::paths;
use crate::util::{self, HarnessError, Result};

/// Tools that should ride a borrowed adapter instead of an in-kernel dialect.
pub const ADAPTER_TOOLS: &[&str] = &["gemini", "opencode", "copilot", "antigravity"];

/// agent-hooks harness ids for each experimental tool.
const AGENT_HOOKS_HARNESS: &[(&str, &str)] = &[
    ("gemini", "gemini-cli"),
    ("opencode", "opencode"),
    ("copilot", "copilot"),
    ("antigravity", "antigravity"),
];

/// Where agent-hooks keeps its user tier (honours `AGENT_HOOKS_HOME`).
pub fn agent_hooks_home() -> PathBuf {
    match std::env::var("AGENT_HOOKS_HOME") {
        Ok(chosen) if !chosen.trim().is_empty() => paths::expand_user(&chosen),
        _ => paths::user_home().join(".agent-hooks"),
    }
}

fn which(program: &str) -> Option<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    let search = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&search) {
        let dir = if dir.as_os_str().is_empty() {
            PathBuf::from(".")
        } else {
            dir
        };
        let candidate = dir.join(program);
        let ok = fs::metadata(&candidate)
            .map(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
            .unwrap_or(false);
        if ok {
            return Some(candidate);
        }
    }
    None
}

/// Preferred adapter binary on PATH, if any.
pub fn preferred_adapter() -> Option<(&'static str, PathBuf)> {
    if let Some(path) = which("agent-hooks") {
        return Some(("agent-hooks", path));
    }
    if let Some(path) = which("agentseam") {
        return Some(("agentseam", path));
    }
    None
}

fn harness_command() -> Result<String> {
    let found = launcher();
    if found.is_empty() {
        bail!("harness is not on PATH and no absolute launcher was found");
    }
    Ok(format!("{found} hook auto"))
}

/// Merge harness into `~/.agent-hooks/hooks.json` (or AGENT_HOOKS_HOME).
pub fn write_agent_hooks_local(dry_run: bool) -> Result<String> {
    let home = agent_hooks_home();
    let path = home.join("hooks.json");
    let command = harness_command()?;
    let entry = json!({ "command": command, "timeout": crate::integrations::ADAPTER_HOOK_TIMEOUT_S });
    let events = [
        "SessionStart",
        "UserPromptSubmit",
        "PreToolUse",
        "PostToolUse",
        "Stop",
        "PreCompact",
        "SessionEnd",
    ];
    let mut root = if path.is_file() {
        util::read_json(&path)?
            .unwrap_or_else(|| json!({"version": 1, "hooks": {}}))
    } else {
        json!({"version": 1, "hooks": {}})
    };
    let hooks = root
        .as_object_mut()
        .ok_or_else(|| HarnessError::new("agent-hooks hooks.json root must be an object"))?
        .entry("hooks")
        .or_insert_with(|| json!({}));
    let hooks_obj = hooks
        .as_object_mut()
        .ok_or_else(|| HarnessError::new("agent-hooks hooks.json hooks must be an object"))?;
    for event in events {
        let list = hooks_obj.entry(event.to_string()).or_insert_with(|| json!([]));
        let arr = list
            .as_array_mut()
            .ok_or_else(|| HarnessError::new(format!("hooks.{event} must be an array")))?;
        let already = arr.iter().any(|item| {
            item.get("command")
                .and_then(Value::as_str)
                .is_some_and(|cmd| cmd.contains("harness hook"))
        });
        if !already {
            arr.push(entry.clone());
        }
    }
    if dry_run {
        return Ok(format!("would write {}", path.display()));
    }
    fs::create_dir_all(&home).map_err(|error| HarnessError::new(error.to_string()))?;
    let text = serde_json::to_string_pretty(&root).map_err(|error| {
        HarnessError::new(format!("cannot serialize agent-hooks hooks.json: {error}"))
    })?;
    fs::write(&path, text + "\n").map_err(|error| HarnessError::new(error.to_string()))?;
    Ok(format!("wrote {}", path.display()))
}

/// Remove harness entries from agent-hooks hooks.json.
pub fn remove_agent_hooks_local(dry_run: bool) -> Result<String> {
    let path = agent_hooks_home().join("hooks.json");
    if !path.is_file() {
        return Ok("nothing to remove".to_string());
    }
    let mut root = util::read_json(&path)?
        .ok_or_else(|| HarnessError::new("agent-hooks hooks.json is empty"))?;
    let Some(hooks) = root.get_mut("hooks").and_then(Value::as_object_mut) else {
        return Ok("nothing to remove".to_string());
    };
    let mut changed = false;
    for (_event, list) in hooks.iter_mut() {
        let Some(arr) = list.as_array_mut() else {
            continue;
        };
        let before = arr.len();
        arr.retain(|item| {
            !item
                .get("command")
                .and_then(Value::as_str)
                .is_some_and(|cmd| cmd.contains("harness hook"))
        });
        if arr.len() != before {
            changed = true;
        }
    }
    if !changed {
        return Ok("nothing to remove".to_string());
    }
    if dry_run {
        return Ok(format!("would update {}", path.display()));
    }
    let text = serde_json::to_string_pretty(&root).map_err(|error| {
        HarnessError::new(format!("cannot serialize agent-hooks hooks.json: {error}"))
    })?;
    fs::write(&path, text + "\n").map_err(|error| HarnessError::new(error.to_string()))?;
    Ok(format!("updated {}", path.display()))
}

fn install_agent_hooks_harnesses(tools: &[&str], dry_run: bool) -> Result<Vec<String>> {
    let Some(bin) = which("agent-hooks") else {
        bail!("agent-hooks is not on PATH");
    };
    let mut lines = Vec::new();
    for tool in tools {
        let Some((_, harness)) = AGENT_HOOKS_HARNESS.iter().find(|(name, _)| name == tool) else {
            continue;
        };
        if dry_run {
            lines.push(format!("would run agent-hooks install --harness {harness}"));
            continue;
        }
        let (code, out, err) = util::capture(
            &util::strings(&[
                &bin.to_string_lossy(),
                "install",
                "--harness",
                harness,
            ]),
            Path::new("."),
            Duration::from_secs(60),
            &[],
        );
        if code != 0 {
            lines.push(format!(
                "agent-hooks install --harness {harness} failed: {}",
                util::one_line(&if err.is_empty() { out } else { err }, 200)
            ));
        } else {
            lines.push(format!("agent-hooks install --harness {harness}: ok"));
        }
    }
    Ok(lines)
}

/// Write an agentseam handler that shells out to harness hook, then install for known agents.
pub fn write_agentseam_handler(dry_run: bool) -> Result<String> {
    let dir = paths::home().join("adapters").join("agentseam");
    let path = dir.join("harness_handler.py");
    let harness = launcher();
    if harness.is_empty() {
        bail!("harness is not on PATH and no absolute launcher was found");
    }
    let body = format!(
        r#"#!/usr/bin/env python3
# Generated by harness — bridges agentseam events to `harness hook auto`.
import json, os, subprocess, sys

def main():
    raw = sys.stdin.read()
    try:
        payload = json.loads(raw) if raw.strip() else {{}}
    except json.JSONDecodeError:
        payload = {{}}
    # Prefer agentseam's agent token on argv; else leave auto-detect to harness.
    agent = sys.argv[1] if len(sys.argv) > 1 else "auto"
    env = os.environ.copy()
    if agent and agent != "auto":
        env["HARNESS_ADAPTER_AGENT"] = agent
    proc = subprocess.run(
        [{harness:?}, "hook", "auto"],
        input=raw.encode(),
        env=env,
        capture_output=True,
    )
    sys.stdout.buffer.write(proc.stdout)
    sys.stderr.buffer.write(proc.stderr)
    raise SystemExit(proc.returncode)

if __name__ == "__main__":
    main()
"#
    );
    if dry_run {
        return Ok(format!("would write {}", path.display()));
    }
    fs::create_dir_all(&dir).map_err(|error| HarnessError::new(error.to_string()))?;
    fs::write(&path, body).map_err(|error| HarnessError::new(error.to_string()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = fs::metadata(&path)
            .map_err(|error| HarnessError::new(error.to_string()))?
            .permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&path, perms).map_err(|error| HarnessError::new(error.to_string()))?;
    }
    Ok(format!("wrote {}", path.display()))
}

fn install_agentseam(tools: &[&str], dry_run: bool) -> Result<Vec<String>> {
    let Some(bin) = which("agentseam") else {
        bail!("agentseam is not on PATH");
    };
    let handler = paths::home().join("adapters").join("agentseam").join("harness_handler.py");
    let mut lines = Vec::new();
    // agentseam agent ids (underscored) for the experimental set
    let map = [
        ("gemini", "gemini_cli"),
        ("opencode", "opencode"),
        ("copilot", "github_copilot"),
    ];
    let agents: Vec<&str> = tools
        .iter()
        .filter_map(|tool| map.iter().find(|(name, _)| name == tool).map(|(_, id)| *id))
        .collect();
    if agents.is_empty() {
        return Ok(lines);
    }
    let agent_list = agents.join(",");
    let cmd = format!(
        "{} install {} {} --events pre_tool,stop,session_start,prompt_submit,post_tool",
        bin.display(),
        agent_list,
        handler.display()
    );
    if dry_run {
        lines.push(format!("would run {cmd}"));
        return Ok(lines);
    }
    let argv = vec![
        bin.to_string_lossy().into_owned(),
        "install".to_string(),
        agent_list,
        handler.to_string_lossy().into_owned(),
        "--events".to_string(),
        "pre_tool,stop,session_start,prompt_submit,post_tool".to_string(),
    ];
    let (code, out, err) = util::capture(&argv, Path::new("."), Duration::from_secs(90), &[]);
    if code != 0 {
        lines.push(format!(
            "agentseam install failed: {}",
            util::one_line(&if err.is_empty() { out } else { err }, 240)
        ));
    } else {
        lines.push("agentseam install: ok".to_string());
    }
    Ok(lines)
}

/// Wire borrowed adapters for the named experimental tools.
pub fn wire(tools: &[&str], dry_run: bool, remove: bool) -> Result<Vec<String>> {
    let wanted: Vec<&str> = tools
        .iter()
        .copied()
        .filter(|name| ADAPTER_TOOLS.contains(name))
        .collect();
    if wanted.is_empty() {
        return Ok(Vec::new());
    }
    let mut lines = Vec::new();
    if remove {
        if which("agent-hooks").is_some() {
            lines.push(remove_agent_hooks_local(dry_run)?);
        }
        lines.push(
            "borrowed-adapter remove: vendor uninstall is left to `agent-hooks uninstall` / `agentseam uninstall` (not forced)"
                .to_string(),
        );
        return Ok(lines);
    }
    match preferred_adapter() {
        Some(("agent-hooks", _)) => {
            lines.push(write_agent_hooks_local(dry_run)?);
            lines.extend(install_agent_hooks_harnesses(&wanted, dry_run)?);
        }
        Some(("agentseam", _)) => {
            lines.push(write_agentseam_handler(dry_run)?);
            lines.extend(install_agentseam(&wanted, dry_run)?);
        }
        _ => {
            lines.push(
                "no borrowed adapter on PATH (install agent-hooks or agentseam); skill-only wiring kept"
                    .to_string(),
            );
        }
    }
    Ok(lines)
}

/// Whether a tool was successfully pointed at a borrowed adapter this session (marker file).
pub fn marker_path() -> PathBuf {
    paths::home().join("adapters").join("wired.json")
}

pub fn record_wired(tools: &[&str], adapter: &str) -> Result<()> {
    let path = marker_path();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| HarnessError::new(error.to_string()))?;
    }
    let mut map = Map::new();
    map.insert("adapter".to_string(), Value::from(adapter));
    map.insert(
        "tools".to_string(),
        Value::Array(tools.iter().map(|t| Value::from(*t)).collect()),
    );
    map.insert("at".to_string(), Value::from(util::iso(util::now())));
    fs::write(
        &path,
        serde_json::to_string_pretty(&Value::Object(map)).unwrap_or_default() + "\n",
    )
    .map_err(|error| HarnessError::new(error.to_string()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::Home;

    #[test]
    fn agent_hooks_local_file_gains_harness_entries() {
        let mut home = Home::new("adapter-ah-");
        let ah = home.dir.path().join("agent-hooks-home");
        home.set_more("AGENT_HOOKS_HOME", ah.to_str().unwrap());
        // Fake launcher: put a harness binary on PATH
        let bin = home.dir.path().join("bin");
        fs::create_dir_all(&bin).unwrap();
        fs::write(bin.join("harness"), "#!/bin/sh\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(bin.join("harness"), fs::Permissions::from_mode(0o755)).unwrap();
        }
        let mut path = std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
            .collect::<Vec<_>>();
        path.insert(0, bin);
        home.set_more(
            "PATH",
            &std::env::join_paths(&path).unwrap().to_string_lossy(),
        );
        let msg = write_agent_hooks_local(false).unwrap();
        assert!(msg.contains("wrote"), "{msg}");
        let text = fs::read_to_string(ah.join("hooks.json")).unwrap();
        assert!(text.contains("harness hook auto"), "{text}");
        assert!(text.contains("PreToolUse"), "{text}");
        let again = write_agent_hooks_local(false).unwrap();
        assert!(again.contains("wrote"), "{again}");
        let text2 = fs::read_to_string(ah.join("hooks.json")).unwrap();
        assert_eq!(
            text2.matches("harness hook auto").count(),
            text.matches("harness hook auto").count(),
            "idempotent"
        );
        let removed = remove_agent_hooks_local(false).unwrap();
        assert!(removed.contains("updated"), "{removed}");
        let text3 = fs::read_to_string(ah.join("hooks.json")).unwrap();
        assert!(!text3.contains("harness hook auto"), "{text3}");
    }

    #[test]
    fn wire_without_adapter_reports_skill_only() {
        let mut home = Home::new("adapter-none-");
        let empty = home.dir.path().join("empty");
        fs::create_dir_all(&empty).unwrap();
        home.set_more("PATH", empty.to_str().unwrap());
        let lines = wire(&["gemini", "claude"], false, false).unwrap();
        assert!(
            lines.iter().any(|line| line.contains("no borrowed adapter")),
            "{lines:?}"
        );
    }

    #[test]
    fn wire_runs_agent_hooks_install_for_experimental_tools() {
        let mut home = Home::new("adapter-install-");
        let ah = home.dir.path().join("agent-hooks-home");
        home.set_more("AGENT_HOOKS_HOME", ah.to_str().unwrap());
        let bin = home.dir.path().join("bin");
        fs::create_dir_all(&bin).unwrap();
        let log = home.dir.path().join("ah-install.log");
        fs::write(
            bin.join("harness"),
            "#!/bin/sh\nexit 0\n",
        )
        .unwrap();
        fs::write(
            bin.join("agent-hooks"),
            format!(
                "#!/bin/sh\nprintf '%s\\n' \"$@\" >> '{log}'\nexit 0\n",
                log = log.display()
            ),
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            for name in ["harness", "agent-hooks"] {
                fs::set_permissions(bin.join(name), fs::Permissions::from_mode(0o755)).unwrap();
            }
        }
        home.set_more("PATH", bin.to_str().unwrap());
        let lines = wire(&["gemini", "copilot"], false, false).unwrap();
        assert!(
            lines.iter().any(|l| l.contains("hooks.json") || l.contains("wrote")),
            "{lines:?}"
        );
        assert!(
            lines.iter().any(|l| l.contains("gemini-cli")),
            "{lines:?}"
        );
        let logged = fs::read_to_string(&log).unwrap();
        assert!(logged.contains("install"), "{logged}");
        assert!(logged.contains("gemini-cli"), "{logged}");
        assert!(logged.contains("copilot"), "{logged}");
        assert!(ah.join("hooks.json").is_file());
    }
}

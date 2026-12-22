#!/usr/bin/env python3
"""ECO-01 (issue #27) read-only inventory of the agent tools CC Switch manages on this machine.

Probes, without writing anything to the real home or any tool's config:
  * app bundle versions (Info.plist) and CLI versions (--version) that are installed here;
  * which config/home directories exist for each of the 19 tools CC Switch supports;
  * hook ownership in the real tool settings files (harness vs Orca vs other) — commands are
    counted by owner, never printed;
  * CC Switch: app version, provider rows per app_type (read-only sqlite), the local proxy port;
  * `harness integrate --list` and `harness doctor` run with a scratch HARNESS_HOME.

Writes experiments/eco-01/results/inventory.json (sanitized: no home paths, no secrets).
"""
from __future__ import annotations

import json
import os
import plistlib
import shutil
import sqlite3
import subprocess
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent
HOME = Path.home()
APPLICATIONS = Path("/Applications")
SYSTEM_PATH = "/usr/bin:/bin:/usr/sbin:/sbin"

CC_SWITCH_TOOLS = [
    ("Claude Code", "claude", "~/.claude"),
    ("Claude Desktop", "claude-desktop", "/Applications/Claude.app"),
    ("Codex", "codex", "~/.codex"),
    ("Gemini CLI", "gemini", "~/.gemini"),
    ("Grok Build", "grok", "~/.grok"),
    ("OpenCode", "opencode", "~/.config/opencode"),
    ("OpenClaw", "openclaw", "~/.openclaw"),
    ("Hermes", "hermes", "~/.hermes"),
    ("Pi", "pi", "~/.pi"),
    ("MiniMax Code", "minimax", "~/.minimax"),
    ("Kimi Code", "kimi", "~/.kimi-code"),
    ("DeepSeek Harness", "dsh", "~/.dsh"),
    ("Antigravity", "antigravity", "~/.gemini/antigravity-cli"),
    ("Oh My Pi", "oh-my-pi", "~/.omp"),
    ("GitHub Copilot CLI", "copilot", "~/.copilot"),
    ("WorkBuddy", "workbuddy", "~/.workbuddy"),
    ("CodeBuddy CLI", "codebuddy", "~/.codebuddy"),
    ("ZCode", "zcode", "~/.zcode"),
    ("Qoder CLI", "qoder", "~/.qoder"),
]
CLI_NAMES = ["claude", "codex", "gemini", "grok", "opencode", "openclaw", "hermes", "pi", "minimax",
             "kimi", "dsh", "agy", "omp", "copilot", "workbuddy", "codebuddy", "zcode", "qoder", "loopx"]


def which(name: str) -> str:
    found = shutil.which(name)
    return found or ""


def run(argv, timeout=20, env=None):
    try:
        proc = subprocess.run(argv, capture_output=True, text=True, timeout=timeout, env=env)
        return {"exit": proc.returncode, "stdout": proc.stdout.strip()[:400], "stderr": proc.stderr.strip()[:300]}
    except Exception as exc:  # noqa: BLE001
        return {"exit": -1, "stdout": "", "stderr": f"{type(exc).__name__}: {exc}"[:200]}


def bundle_version(app: Path) -> str:
    info = app / "Contents" / "Info.plist"
    if not info.is_file():
        return ""
    try:
        data = plistlib.loads(info.read_bytes())
        return str(data.get("CFBundleShortVersionString") or "")
    except Exception:  # noqa: BLE001
        return ""


def hooks_owner_counts(path: Path):
    """event -> {owner: count}; owner by command text: orca, harness, other. Never returns commands."""
    try:
        data = json.loads(path.read_text(encoding="utf-8"))
    except Exception:  # noqa: BLE001
        return None
    hooks = data.get("hooks") if isinstance(data, dict) else None
    if isinstance(hooks, dict) and isinstance(hooks.get("events"), dict):
        # ZCode: hooks: {enabled, events: {...}}
        hooks = hooks["events"]
    if not isinstance(hooks, dict):
        hooks = {}
    out = {}
    for event, groups in hooks.items():
        counts = {"orca": 0, "harness": 0, "other": 0}
        if not isinstance(groups, list):
            continue
        for group in groups:
            cmds = []
            if isinstance(group, dict):
                if isinstance(group.get("hooks"), list):
                    cmds = [h.get("command", "") for h in group["hooks"] if isinstance(h, dict)]
                elif "command" in group:
                    cmds = [group.get("command", "")]
            for command in cmds:
                low = str(command).lower()
                if "orca" in low or ".orca/agent-hooks" in low:
                    counts["orca"] += 1
                elif "harness" in low and "hook" in low:
                    counts["harness"] += 1
                else:
                    counts["other"] += 1
        out[event] = counts
    return out


def main() -> int:
    result = {"schema": "harness.eco01.inventory/v1", "date": "2026-12-22", "host": "owner mac (darwin arm64)",
              "sources": {
                  "cc_switch_docs": "https://ccswitch.io/en/docs?section=getting-started",
                  "cc_switch_repo": "https://github.com/farion1231/cc-switch",
                  "cc_switch_readme_tools": "README 'Why CC Switch? — One App, Nineteen Tools' (main @ bada5729556f14da78a1c2223058a76f97ebe3f0, 2026-12-22)",
                  "integrations": "docs/integrations.md + docs/ecosystem-capability-matrix.md",
                  "local": "probes run 2026-12-22 in experiments/eco-01/inventory.py",
              }}
    # --- CC Switch
    cc = {"app": bundle_version(APPLICATIONS / "CC Switch.app"), "home_dir": (HOME / ".cc-switch").is_dir()}
    db = HOME / ".cc-switch" / "cc-switch.db"
    if db.is_file():
        try:
            con = sqlite3.connect(f"file:{db}?mode=ro", uri=True)
            cc["providers_by_app_type"] = dict(con.execute("select app_type, count(*) from providers group by app_type order by 2 desc").fetchall())
            con.close()
        except Exception as exc:  # noqa: BLE001
            cc["providers_by_app_type"] = {"error": str(exc)[:120]}
    cc["proxy_15721"] = run(["/usr/sbin/lsof", "-nP", "-iTCP:15721", "-sTCP:LISTEN"])["stdout"].splitlines()[0] if run(["/usr/sbin/lsof", "-nP", "-iTCP:15721", "-sTCP:LISTEN"])["stdout"] else ""
    result["cc_switch"] = cc

    # --- Orca
    result["orca"] = {
        "app": bundle_version(APPLICATIONS / "Orca.app"),
        "hook_scripts": sorted(p.name for p in (HOME / ".orca" / "agent-hooks").glob("*.sh")) if (HOME / ".orca" / "agent-hooks").is_dir() else [],
        "hook_events_by_tool": {},
    }
    for label, rel in (("claude", ".claude/settings.json"), ("codex", ".codex/hooks.json"), ("grok", ".grok/hooks/orca-status.json")):
        counts = hooks_owner_counts(HOME / rel)
        if counts:
            result["orca"]["hook_events_by_tool"][label] = {k: v["orca"] for k, v in counts.items() if v["orca"]}

    # --- installed CLIs (PATH lookup and direct known locations)
    cli = {}
    for name in CLI_NAMES:
        path = which(name)
        entry = {"on_path": path}
        if path:
            entry["version"] = run([path, "--version"])["stdout"].splitlines()[0] if run([path, "--version"])["stdout"] else run([path, "--version"])["stderr"].splitlines()[0] if run([path, "--version"])["stderr"] else ""
        cli[name] = entry
    cli["claude"]["pinned_versions"] = sorted(p.name for p in (HOME / ".local/share/claude/versions").iterdir()) if (HOME / ".local/share/claude/versions").is_dir() else []
    cli["claude"]["homebrew"] = run(["/opt/homebrew/bin/claude", "--version"])["stdout"] if Path("/opt/homebrew/bin/claude").exists() else ""
    cli["codex"]["homebrew"] = run(["/opt/homebrew/bin/codex", "--version"])["stdout"] if Path("/opt/homebrew/bin/codex").exists() else ""
    cli["hermes"]["direct"] = run([str(HOME / ".hermes" / "hermes-agent" / "hermes"), "--version"])["stdout"]
    cli["hermes"]["help"] = run([str(HOME / ".hermes" / "hermes-agent" / "hermes"), "--help"])
    cli["qoder"]["entry"] = run([str(HOME / ".qoder" / "entry" / "qoder"), "--version"])
    cli["grok"]["downloads"] = sorted(p.name for p in (HOME / ".grok" / "downloads").iterdir()) if (HOME / ".grok" / "downloads").is_dir() else []
    cli["codebuddy"]["shim"] = sorted(p.name for p in (HOME / ".codebuddy" / "bin").iterdir()) if (HOME / ".codebuddy" / "bin").is_dir() else []
    if (HOME / ".codebuddy" / "bin" / "buddycn").is_symlink():
        cli["codebuddy"]["shim_target_exists"] = (HOME / ".codebuddy" / "bin" / "buddycn").resolve().exists()
    cli["dsh"]["profile_modules"] = "broken symlinks into removed pnpm temp dir" if (HOME / ".dsh" / "profiles" / "node_modules" / "@deepseek-ai" / "dsh").is_symlink() and not (HOME / ".dsh" / "profiles" / "node_modules" / "@deepseek-ai" / "dsh").resolve().exists() else "ok"
    result["clis"] = cli

    # --- apps
    result["apps"] = {name: bundle_version(APPLICATIONS / name) for name in
                      ("Claude.app", "MiniMax Code.app", "WorkBuddy.app", "ZCode.app", "Qoder.app", "Kimi.app", "Orca.app", "CC Switch.app")
                      if (APPLICATIONS / name).exists()}

    # --- per CC Switch tool: home dir present, app present, hooks ownership in known config files
    tools = {}
    for title, name, home_hint in CC_SWITCH_TOOLS:
        entry = {"title": title, "harness_name": name, "probe": home_hint}
        for probe in [home_hint.replace("~", str(HOME))]:
            if probe.endswith(".app"):
                entry["app"] = bundle_version(Path(probe)) if Path(probe).exists() else ""
            else:
                entry["dir_exists"] = Path(probe).is_dir()
        tools[name] = entry
    tools["claude"]["hooks_real"] = hooks_owner_counts(HOME / ".claude" / "settings.json")
    tools["codex"]["hooks_real"] = hooks_owner_counts(HOME / ".codex" / "hooks.json")
    tools["grok"]["hooks_real"] = hooks_owner_counts(HOME / ".grok" / "hooks" / "orca-status.json")
    tools["zcode"]["hooks_real"] = hooks_owner_counts(HOME / ".zcode" / "cli" / "config.json")
    tools["zcode"]["hooks_enabled"] = bool(json.loads((HOME / ".zcode" / "cli" / "config.json").read_text(encoding="utf-8")).get("hooks", {}).get("enabled")) if (HOME / ".zcode" / "cli" / "config.json").is_file() else None
    tools["opencode"]["orca_plugins"] = sorted(p.name for p in (HOME / ".config" / "opencode" / "plugins").iterdir()) if (HOME / ".config" / "opencode" / "plugins").is_dir() else []
    tools["pi"]["orca_extensions"] = sorted(p.name for p in (HOME / ".pi" / "agent" / "extensions").iterdir()) if (HOME / ".pi" / "agent" / "extensions").is_dir() else []
    tools["claude"]["shared_skill_present"] = (HOME / ".agents" / "skills" / "harness" / "SKILL.md").is_file()
    result["tools"] = tools

    # --- harness CLI (scratch HARNESS_HOME only; read-only on the real tool dirs)
    harness_bin = ROOT / "target" / "debug" / "harness"
    if not harness_bin.is_file():
        candidate = HOME / ".local" / "bin" / "harness"
        harness_bin = candidate if candidate.is_file() else harness_bin
    scratch = Path("/tmp/eco01-inventory-hh")
    shutil.rmtree(scratch, ignore_errors=True)
    scratch.mkdir(parents=True)
    env = {"PATH": SYSTEM_PATH, "HOME": str(HOME), "HARNESS_HOME": str(scratch), "LANG": "en_US.UTF-8", "TZ": "UTC"}
    def full(argv, timeout=30):
        proc = subprocess.run(argv, capture_output=True, text=True, timeout=timeout, env=env)
        return proc.returncode, proc.stdout

    v_code, v_out = full([str(harness_bin), "--version"])
    l_code, l_out = full([str(harness_bin), "integrate", "--list"])
    d_code, d_out = full([str(harness_bin), "doctor"])
    result["harness"] = {
        "binary": "target/debug/harness" if str(harness_bin).startswith(str(ROOT)) else "~/.local/bin/harness",
        "version": v_out.strip(),
        "integrate_list": l_out,
        "integrate_list_exit": l_code,
        "doctor": d_out,
        "doctor_exit": d_code,
    }
    shutil.rmtree(scratch, ignore_errors=True)

    # sanitize: replace home path with ~ in strings
    text = json.dumps(result, indent=2, ensure_ascii=False)
    text = text.replace(str(HOME), "~").replace("/private" + str(scratch), "<SCRATCH>").replace(str(scratch), "<SCRATCH>")
    out = HERE / "results" / "inventory.json"
    out.write_text(text + "\n", encoding="utf-8")
    print(f"wrote {out.relative_to(ROOT)} ({len(text)} bytes)")
    return 0


if __name__ == "__main__":
    sys.exit(main())

#!/usr/bin/env python3
"""Scratch-only round trip: for each tool, plant a foreign file where it applies, integrate,
check harness/foreign state, remove, check the tool's own file is restored byte-for-byte.
Never touches the real HOME (HOME/HARNESS_HOME/CLAUDE_CONFIG_DIR under /tmp/eco01-rt).
Writes experiments/eco-01/results/roundtrip.json (sanitized).
"""
import json
import os
import shutil
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent.parent
HARNESS = ROOT / "target" / "debug" / "harness"
SCRATCH = Path("/tmp/eco01-rt")
SYSTEM_PATH = "/usr/bin:/bin:/usr/sbin:/sbin"
TOOLS = ["claude", "codex", "zcode", "gemini", "opencode", "copilot", "qoder", "minimax", "dsh", "claude-desktop",
         "grok", "antigravity", "openclaw", "hermes", "pi", "oh-my-pi", "kimi", "codebuddy", "workbuddy", "agents",
         "loopx", "openviking", "orca", "cc-switch"]


def env(home: Path, extra=None):
    e = {"PATH": SYSTEM_PATH, "HOME": str(home), "HARNESS_HOME": str(home / "hh"),
         "CLAUDE_CONFIG_DIR": str(home / ".claude"), "LANG": "en_US.UTF-8", "TZ": "UTC"}
    if extra:
        e.update(extra)
    return e


def run(argv, cwd, e, timeout=60):
    p = subprocess.run(argv, cwd=str(cwd), env=e, capture_output=True, text=True, timeout=timeout)
    return {"exit": p.returncode, "stdout": p.stdout[-600:], "stderr": p.stderr[-400:]}


def read_tree(paths):
    out = {}
    for p in paths:
        if p.is_file() and not p.is_symlink():
            out[str(p)] = p.read_bytes()
    return out


def main():
    if SCRATCH.exists():
        shutil.rmtree(SCRATCH)
    results = {}
    for tool in TOOLS:
        home = SCRATCH / tool
        for d in (home / "hh", home / "repo", home / ".claude", home / ".codex", home / ".zcode" / "cli",
                  home / ".grok" / "skills" / "other", home / ".qoder" / "skills" / "other",
                  home / ".minimax" / "skills" / "other", home / ".hermes" / "skills" / "other",
                  home / ".pi" / "agent" / "skills" / "other", home / ".codebuddy" / "skills" / "other",
                  home / ".workbuddy" / "skills" / "other", home / ".agents" / "skills" / "other",
                  home / ".openclaw" / "skills" / "other", home / ".omp" / "agent" / "skills" / "other"):
            d.mkdir(parents=True, exist_ok=True)
        # plant foreign content where this tool keeps its own settings/skills
        planted = []
        coexist = tool in ("claude-desktop", "loopx", "openviking", "orca", "cc-switch")
        if coexist:
            pass  # nothing to install: there is no hooks file or skill file for a coexist tool
        elif tool == "claude":
            f = home / ".claude" / "settings.json"
            f.write_text('{"theme":"x","hooks":{"Stop":[{"hooks":[{"type":"command","command":"foreign-stop"}]}]}}\n', encoding="utf-8")
            planted.append(f)
        elif tool == "codex":
            f = home / ".codex" / "hooks.json"
            f.write_text('{"theme":"x","hooks":{"Stop":[{"hooks":[{"type":"command","command":"foreign-stop"}]}]}}\n', encoding="utf-8")
            planted.append(f)
            g = home / ".codex" / "AGENTS.md"
            g.write_text("# My own agents file\n", encoding="utf-8")
            planted.append(g)
        elif tool == "zcode":
            f = home / ".zcode" / "cli" / "config.json"
            f.write_text('{"theme":"x","hooks":{"enabled":false,"events":{"Stop":[{"type":"process","command":"foreign-zcode"}]}}}\n', encoding="utf-8")
            planted.append(f)
            g = home / ".zcode" / "AGENTS.md"
            g.write_text("# My zcode agents\n", encoding="utf-8")
            planted.append(g)
        elif tool == "dsh":
            g = home / "repo" / "AGENTS.md"
            g.write_text("# Repo agents\n", encoding="utf-8")
            planted.append(g)
        else:
            base = {"grok": home / ".grok" / "skills", "qoder": home / ".qoder" / "skills",
                    "minimax": home / ".minimax" / "skills", "hermes": home / ".hermes" / "skills",
                    "pi": home / ".pi" / "agent" / "skills", "codebuddy": home / ".codebuddy" / "skills",
                    "workbuddy": home / ".workbuddy" / "skills", "agents": home / ".agents" / "skills",
                    "gemini": home / ".agents" / "skills", "opencode": home / ".agents" / "skills",
                    "copilot": home / ".agents" / "skills", "antigravity": home / ".agents" / "skills",
                    "kimi": home / ".agents" / "skills", "openclaw": home / ".openclaw" / "skills",
                    "oh-my-pi": home / ".omp" / "agent" / "skills"}[tool]
            f = base / "other" / "SKILL.md"
            f.write_text("existing skill\n", encoding="utf-8")
            planted.append(f)
        before = {str(p): p.read_bytes() for p in planted}
        # setup engineer + init repo
        e = env(home)
        run([str(HARNESS), "setup", "--name", "RT", "--role", "tester", "--id", "rt"], home / "repo", e)
        run([str(HARNESS), "init", "--verify", "true", "--name", "rt", "--id", "rt"], home / "repo", e)
        scope = ["--scope", "project"] if tool == "dsh" else []
        integ = run([str(HARNESS), "integrate", tool, *scope], home / "repo", e)
        after = read_tree(planted)
        # hook counts for settings-shaped tools
        details = {}
        if tool == "claude":
            s = json.loads((home / ".claude" / "settings.json").read_text())
            details["stop_groups"] = [g["hooks"][0]["command"][:40] for g in s["hooks"]["Stop"]]
            details["hooks"] = {k: len(v) for k, v in s["hooks"].items()}
        if tool == "codex":
            s = json.loads((home / ".codex" / "hooks.json").read_text())
            details["stop_groups"] = [g["hooks"][0]["command"][:40] for g in s["hooks"]["Stop"]]
            details["hooks"] = {k: len(v) for k, v in s["hooks"].items()}
            details["agents_has_our_block"] = "<!-- harness:begin -->" in (home / ".codex" / "AGENTS.md").read_text() and "# My own agents file" in (home / ".codex" / "AGENTS.md").read_text()
        if tool == "zcode":
            s = json.loads((home / ".zcode" / "cli" / "config.json").read_text())
            details["enabled_after_integrate"] = s.get("hooks", {}).get("enabled")
            details["foreign_stop_kept"] = any(g.get("command") == "foreign-zcode" for g in s.get("hooks", {}).get("events", {}).get("Stop", []))
            details["events"] = sorted(s.get("hooks", {}).get("events", {}).keys())
        # simulated human channel so remove is allowed (scratch engineer only)
        et = home / "hh" / "engineers" / "default" / "engineer.toml"
        et.write_text(et.read_text(encoding="utf-8") + '\n[auth]\nchannels = ["chat"]\n', encoding="utf-8")
        e_human = env(home, {"HARNESS_HUMAN_CHANNEL": "chat"})
        dry = run([str(HARNESS), "integrate", tool, "--remove", "--dry-run", *scope], home / "repo", e_human)
        rem = run([str(HARNESS), "integrate", tool, "--remove", *scope], home / "repo", e_human)
        restored = all((Path(p).read_bytes() == before[p]) for p in before)
        if tool == "zcode" and not restored:
            after_remove = json.loads((home / ".zcode" / "cli" / "config.json").read_text())
            details["after_remove_enabled"] = after_remove.get("hooks", {}).get("enabled")
            details["after_remove_foreign_stop_kept"] = any(
                g.get("command") == "foreign-zcode"
                for g in after_remove.get("hooks", {}).get("events", {}).get("Stop", []))
            details["note"] = ("hooks.enabled was false before integrate; integrate sets it true to switch the "
                               "harness hooks on (a documented side effect); remove takes the harness hooks out "
                               "but leaves enabled=true — the file is semantically not byte-for-byte restored")
        leftovers = []
        for cand in [home / ".grok" / "skills" / "harness", home / ".qoder" / "skills" / "harness",
                     home / ".minimax" / "skills" / "harness", home / ".hermes" / "skills" / "harness",
                     home / ".pi" / "agent" / "skills" / "harness", home / ".codebuddy" / "skills" / "harness",
                     home / ".workbuddy" / "skills" / "harness", home / ".agents" / "skills" / "harness",
                     home / ".codex" / "skills" / "harness", home / ".zcode" / "skills" / "harness",
                     home / ".claude" / "skills" / "harness"]:
            if cand.exists():
                leftovers.append(str(cand).replace(str(home), "~"))
        results[tool] = {
            "integrate_exit": integ["exit"],
            "integrate_tail": integ["stdout"].strip().splitlines()[-1] if integ["stdout"].strip() else "",
            "remove_dry_exit": dry["exit"],
            "remove_exit": rem["exit"],
            "remove_tail": rem["stdout"].strip().splitlines()[-1] if rem["stdout"].strip() else "",
            "restored_byte_for_byte": restored,
            "leftovers": leftovers,
            "details": details,
        }
    out = ROOT / "experiments" / "eco-01" / "results" / "roundtrip.json"
    text = json.dumps(results, indent=2) + "\n"
    text = text.replace("/private" + str(SCRATCH), "<SCRATCH>").replace(str(ROOT), "<REPO>").replace(str(SCRATCH), "<SCRATCH>").replace(str(Path.home()), "~")
    out.write_text(text, encoding="utf-8")
    for tool, r in results.items():
        print(tool, r["integrate_exit"], r["remove_exit"], r["restored_byte_for_byte"], r["leftovers"], r["details"].get("hooks", ""), r["details"].get("events", ""))
    shutil.rmtree(SCRATCH, ignore_errors=True)
    return 0


if __name__ == "__main__":
    sys.exit(main())

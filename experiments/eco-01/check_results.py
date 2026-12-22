#!/usr/bin/env python3
"""Check the committed ECO-01 artifacts (issue #27) without touching any real home or network.

  * the capability matrix document lists every CC Switch tool from the 19-tool source;
  * the drill index names two pinned Claude Code versions, and each summary carries the fields
    the README cites: wiring, probes, live result, evidence, session, rollback, uninstall;
  * the two live results ran the same task prompt (same prompt_sha256) and both closed the task;
  * a live result never reports the Stop hook blocking during the run (no double stop gate), and
    the wiring has exactly one harness Stop command next to the foreign Stop hook;
  * the sanitized artifacts contain no machine-specific home paths or e-mail addresses.
    Standard library only. Exit 0 when every check passes.
"""
from __future__ import annotations

import json
import re
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent
CC_SWITCH_TOOLS = [
    "Claude Code", "Claude Desktop", "Codex", "Gemini CLI", "Grok Build", "OpenCode", "OpenClaw",
    "Hermes", "Pi", "MiniMax Code", "Kimi Code", "DeepSeek Harness", "Antigravity", "Oh My Pi",
    "GitHub Copilot CLI", "WorkBuddy", "CodeBuddy CLI", "ZCode", "Qoder CLI",
]
HARNESS_TOOL_NAMES = [
    "claude", "claude-desktop", "codex", "gemini", "grok", "opencode", "openclaw", "hermes", "pi",
    "minimax", "kimi", "dsh", "antigravity", "oh-my-pi", "copilot", "workbuddy", "codebuddy", "zcode", "qoder",
]


def main() -> int:
    passed = 0
    failed = []

    def ok(name, condition, detail=""):
        nonlocal passed
        if condition:
            passed += 1
        else:
            failed.append(f"{name}: {detail}")

    matrix = (ROOT / "docs" / "ecosystem-capability-matrix.md").read_text(encoding="utf-8")
    for tool in CC_SWITCH_TOOLS:
        ok(f"matrix names {tool}", tool in matrix, "missing from docs/ecosystem-capability-matrix.md")
    for name in HARNESS_TOOL_NAMES:
        ok(f"integrate --list name {name}", f'name: "{name}"' in (ROOT / "rust" / "src" / "integrations.rs").read_text(encoding="utf-8"),
           "not in rust/src/integrations.rs")
    for word in ("Discover", "Invoke", "Stop", "Evidence", "Uninstall"):
        ok(f"matrix column {word}", word in matrix)

    index = json.loads((HERE / "results" / "drill-index.json").read_text(encoding="utf-8"))
    versions = index["versions"]
    ok("two pinned versions", versions == ["2.1.352", "2.1.353"], str(versions))

    summaries = {v: json.loads((HERE / "results" / v / "summary.json").read_text(encoding="utf-8"))
                 for v in versions}
    prompts = set()
    for version, s in summaries.items():
        ok(f"{version} schema", s["schema"] == "harness.eco01.drill/v1")
        ok(f"{version} hashed binary", len(s["binary"]["sha256"]) == 64)
        ok(f"{version} version line", s["binary"]["version_line"].startswith(version), s["binary"]["version_line"])
        w = s["wiring"]
        ok(f"{version} 7 harness hooks", w["harness_commands"] == 7, str(w["harness_commands"]))
        ok(f"{version} one harness Stop", w["harness_stop_commands"] == 1, str(w["harness_stop_commands"]))
        ok(f"{version} foreign Stop kept", w["foreign_stop_kept"] is True)
        ok(f"{version} foreign hooks count", w["foreign_commands"] == 2, str(w["foreign_commands"]))
        p = s["probes"]
        ok(f"{version} Stop refuses open DoD", p["stop_open_dod"]["exit"] == 2, str(p["stop_open_dod"]["exit"]))
        ok(f"{version} Stop releases on stop_hook_active", p["stop_hook_active_release"]["exit"] == 0,
           str(p["stop_hook_active_release"]["exit"]))
        ok(f"{version} headless force-push refused", p["pretool_force_push_headless"]["exit"] == 2,
           str(p["pretool_force_push_headless"]["exit"]))
        ok(f"{version} interactive force-push asks", p["pretool_force_push_interactive"]["exit"] == 0
           and "permissionDecision" in p["pretool_force_push_interactive"]["stdout_head"])
        live = s["live"]
        ok(f"{version} live success", live["exit"] == 0 and live["result"]["subtype"] == "success",
           f"exit={live['exit']} subtype={live['result']['subtype']}")
        ok(f"{version} live within budget", (live["result"]["total_cost_usd"] or 0) <= s["budget_usd"])
        hs = live["hook_summary"]
        ok(f"{version} SessionStart brief saw the task", hs["task_in_brief"] is True)
        ok(f"{version} live Stop never blocked", hs["stop_responses_block"] == 0, str(hs["stop_responses_block"]))
        ok(f"{version} live had one Stop per turn", hs["by_event"].get("Stop", 0) == hs["stop_responses_allow"] + hs["stop_responses_block"])
        ok(f"{version} live PreToolUse fired", hs["by_event"].get("PreToolUse", 0) >= 1)
        post = s["post"]
        ok(f"{version} task closed", post["task_state"] == "done" and post["task_closed"], str(post["task_state"]))
        ok(f"{version} DoD done", post["dod_done"] is True)
        evid = [r["evidence"] for r in post["dod_results"] if r["evidence"]]
        ok(f"{version} verify evidence", bool(evid) and all(re.match(r"^E-\d{8}-[0-9a-f]{6}$", e) for e in evid), str(evid))
        ok(f"{version} pre-fix file was wrong", "2 ** (attempt - 1)" in (HERE / "fixture" / "retry.py").read_text(encoding="utf-8"))
        ok(f"{version} retry.py changed", "min(2 ** (attempt - 1), 8)" in post["retry_py"], post["retry_py"][:80])
        ok(f"{version} transcript kept", post["session"]["transcript_kept"] and post["session"]["kept_file_exists"])
        ok(f"{version} integrate current after run", "up to date" in post["integrate_dry_run_after"]["stdout"])
        ok(f"{version} uninstall byte-for-byte", s["uninstall"]["settings_restored_byte_for_byte"] is True)
        ok(f"{version} uninstall removes contract and skill",
           s["uninstall"]["contract_file_removed"] and s["uninstall"]["skill_removed"])
        ok(f"{version} uninstall refused for non-human", s["uninstall"]["agent_refused_exit"] == 4,
           str(s["uninstall"]["agent_refused_exit"]))
        dah = s["disable_all_hooks_precedence"]
        ok(f"{version} disableAllHooks probe has 3 cases", len(dah) == 3)
        prompts.add(live["prompt_sha256"])
        ok(f"{version} stream has hook events", any(json.loads(line).get("subtype") == "hook_response"
                                                 for line in (HERE / "results" / version / "stream.jsonl").read_text(encoding="utf-8").splitlines()
                                                 if line.startswith("{")))
    ok("same prompt on both versions", len(prompts) == 1, str(prompts))
    # Measured upstream change: user disableAllHooks=true is overridden by project false in 2.1.352, not in 2.1.353.
    d352 = summaries["2.1.352"]["disable_all_hooks_precedence"]["user_true_project_false"]
    d353 = summaries["2.1.353"]["disable_all_hooks_precedence"]["user_true_project_false"]
    ok("2.1.352 user=true project=false fires both", d352["user_hook_fired"] and d352["project_hook_fired"], str(d352["hooks_fired"]))
    ok("2.1.353 user=true project=false silences hooks", not d353["user_hook_fired"] and not d353["project_hook_fired"], str(d353["hooks_fired"]))
    # Rollback probe on the older binary in the newer scratch machine.
    rb = summaries["2.1.353"]["rollback"]
    ok("rollback ran 2.1.352", rb is not None and rb["version"].startswith("2.1.352"), str(rb and rb["version"]))
    ok("rollback hooks fired", any(h.get("event") == "SessionStart" and h.get("exit_code") == 0 for h in rb["hook_events"]))
    ok("rollback task state intact", rb["task_state_unchanged"] == "done", str(rb["task_state_unchanged"]))
    ok("rollback wiring still current", rb["integrate_still_current"] is True)
    # Sanitization: no home paths or e-mail addresses in any committed text artifact.
    bad = []
    home_path = re.compile(r"(?<![\w.])/(?:Users|home)/(?!you\b|me\b|user\b|alice\b|\.\.\.|<)[A-Za-z0-9._-]+/")
    address = re.compile(r"[\w.+-]+@(?!users\.noreply\.github\.com|example\.(?:com|org|invalid)|github\.com)[\w-]+\.(?:com|org|net|io|cn)\b")
    for path in HERE.rglob("*"):
        if not path.is_file() or path.suffix not in (".md", ".json", ".jsonl", ".py", ".txt", ".sh"):
            continue
        text = path.read_text(encoding="utf-8", errors="replace")
        for pattern, what in ((home_path, "home path"), (address, "e-mail")):
            for found in pattern.finditer(text):
                bad.append(f"{path.relative_to(HERE)}: {what}: {found.group(0)}")
    ok("artifacts are sanitized", not bad, "; ".join(bad[:5]))
    # The README documents the drill and the matrix; the matrix has measured rows for the drill tool.
    readme = HERE / "README.md"
    ok("README exists", readme.is_file())
    if readme.is_file():
        text = readme.read_text(encoding="utf-8")
        for needle in ("2.1.352", "2.1.353", "E-", "回退", "适配顺序", "可删除或避免自研"):
            ok(f"README names {needle!r}", needle.lower() in text.lower(), "missing")
        zh = HERE / "capability-matrix.zh-CN.md"
        ok("capability-matrix.zh-CN exists", zh.is_file())

    print(f"eco01 checks: {passed}/{passed + len(failed)} passed")
    for problem in failed:
        print("FAIL", problem)
    return 0 if not failed else 1


if __name__ == "__main__":
    sys.exit(main())

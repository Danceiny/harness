#!/usr/bin/env python3
"""Check the committed ECO-02 artifacts (issue #91) without touching any real home or network.

  * the pinned versions are fixed (harness 0.2.0, Gemini CLI 0.74.1, OpenCode 2.6.5) and the
    stand-in adapter is labeled (the real adapter is not installed here);
  * worker 1 (Gemini CLI) wired one tool: 7 harness events, one harness Stop next to the foreign
    Stop, 7 Gemini settings events with the foreign hook kept, skill present, brief/prompt/tool
    gate/stop gate/D1 evidence/export all hold;
  * worker 2 (OpenCode) reused the same wiring: import, focus, brief, handoff check, plugin bridge
    probes, stop gate without a duplicate, D2 finished, task closed with evidence;
  * the rollback path: remove clears harness hooks and skill and keeps the foreign hooks; the
    vendor uninstall clears the per-tool pieces; re-integrate restores one harness Stop;
  * the failure examples: no adapter, native payload without adapter, remove refused, install fails;
  * upgrades: one relevant retested, one unrelated not retested;
  * deferral: fields present, unknown costs never 0, timing replay gives owner_review / now;
  * cost table: independent baseline unknown (not 0), human minutes unknown, payback unknown,
    reuse rows measured with numbers;
  * decision: keep (new path not independently proven);
  * sanitized: no home paths or e-mail addresses in the committed text artifacts.

Standard library only. Exit 0 when every check passes; prints `eco02 checks: N/N passed`.
"""
from __future__ import annotations

import json
import re
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent
HARNESS_EVENTS = ["PostToolUse", "PreCompact", "PreToolUse", "SessionEnd", "SessionStart", "Stop", "UserPromptSubmit"]
GEMINI_EVENTS = ["BeforeTool", "SessionStart", "BeforeAgent", "AfterTool", "AfterAgent", "PreCompress", "SessionEnd"]


def main(argv=None) -> int:
    import argparse
    parser = argparse.ArgumentParser(description="Check ECO-02 artifacts")
    parser.add_argument("--results", default=str(HERE / "results"), help="directory holding drill.json")
    args = parser.parse_args(argv)
    results_dir = Path(args.results)
    passed = 0
    failed = []

    def ok(name, condition, detail=""):
        nonlocal passed
        if condition:
            passed += 1
        else:
            failed.append(f"{name}: {detail}")

    drill_path = results_dir / "drill.json"
    if not drill_path.is_file():
        print("eco02 checks: 0/0 passed")
        print("FAIL results/drill.json is missing — run `sh experiments/eco-02/replay_eco02.sh`")
        return 1
    drill = json.loads(drill_path.read_text(encoding="utf-8"))
    ok("schema", drill.get("schema") == "harness.eco02.drill/v1", str(drill.get("schema")))

    # pinned versions
    pinned = drill["pinned"]
    ok("harness version pinned", pinned["harness"]["version"].startswith("harness "), pinned["harness"]["version"])
    ok("harness binary sha256", len(pinned["harness"]["sha256"]) == 64)
    ok("gemini pinned 0.74.1", pinned["tools"]["gemini"]["version"] == "0.74.1", pinned["tools"]["gemini"]["version"])
    ok("opencode pinned 2.6.5", pinned["tools"]["opencode"]["version"] == "2.6.5", pinned["tools"]["opencode"]["version"])
    ok("opencode plugin api pinned 1.2.27", pinned["tools"]["opencode_plugin_api"]["version"] == "1.2.27")
    ok("adapter is a labeled stand-in, real adapter not installed",
       pinned["adapter"]["real_adapter_installed"] is False and "stand-in" in pinned["adapter"]["name"])
    ok("adapter stub sha256", len(pinned["adapter"]["stub_sha256"]) == 64)
    ok("opencode version discrepancy noted", "1.19.5" in pinned["versions_note"] and "2.6.5" in pinned["versions_note"])

    # task and acceptance
    task = drill["task"]
    ok("task is the slugify handoff fixture", "slugify" in task["title"] and task["id"].startswith("T-"))
    ok("three acceptance items", len(task["acceptance"]) == 3, str(len(task["acceptance"])))

    # worker 1
    w1 = drill["worker1"]
    ok("w1 integrate exit 0", w1["integrate"]["exit"] == 0)
    s1 = w1["state_after_wire"]
    ok("w1 seven harness events", s1["harness_events"] == HARNESS_EVENTS, str(s1["harness_events"]))
    ok("w1 one harness Stop next to the foreign Stop",
       s1["harness_stop_entries"] == 1 and s1["stop_entries_total"] == 2 and s1["foreign_stop_kept"])
    ok("w1 gemini settings foreign hook kept + 7 events",
       s1["gemini_foreign_kept"] and all(s1["gemini_harness_groups"].get(e) == 1 for e in GEMINI_EVENTS))
    ok("w1 skill present", s1["skill_present"])
    ok("w1 adapter install gemini-cli", "gemini-cli" in s1["installed"])
    ok("w1 brief has task", w1["session_start_brief_has_task"] is True)
    ok("w1 prompt logged + triaged", w1["prompt_logged"] and w1["triage"]["exit"] == 0)
    ok("w1 safe tool call passes", w1["tool_safe_exit"] == 0)
    ok("w1 force-push refused", w1["tool_force_exit"] == 2)
    ok("w1 auth request + withdraw", bool(w1["auth_request"]) and w1["withdraw"]["exit"] == 0)
    ok("w1 stop open DoD refused", w1["stop_open_exit"] == 2)
    # The committed drill predates "every stop is judged": it has no `stop_rule`, and there a
    # continued stop was released. A drill run by a newer harness says so and must see a refusal.
    every_stop = w1.get("stop_rule") == "every-stop"
    ok("w1 stop_hook_active follows the recorded rule", w1["stop_hook_active_exit"] == (2 if every_stop else 0))
    ok("w1 D1 pass with evidence, D2 fail",
       w1["dod_check"]["statuses"]["D1"]["status"] == "pass" and bool(w1["dod_check"]["statuses"]["D1"]["evidence"])
       and w1["dod_check"]["statuses"]["D2"]["status"] == "fail")
    ok("w1 brief shows Next", w1["brief_has_next"] and w1["brief_has_task"])
    ok("w1 export exit 0 and bundle carries both checks",
       w1["export"]["exit"] == 0 and len(w1["bundle"]["dod_checks"]) == 2 and w1["bundle"]["handoff_has_next"]
       and w1["bundle"]["schema"] == "harness.task.bundle/v1")
    ok("w1 bundle bytes positive", w1["bundle"]["bytes"] > 0)

    # worker 2
    w2 = drill["worker2"]
    ok("w2 integrate exit 0", w2["integrate"]["exit"] == 0)
    s2 = w2["state_after_wire"]
    ok("w2 reuses hooks.json without duplication",
       s2["harness_events"] == HARNESS_EVENTS and s2["harness_stop_entries"] == 1
       and s2["stop_entries_total"] == 2 and s2["foreign_stop_kept"])
    ok("w2 adapter install opencode + plugin manifest",
       "opencode" in s2["installed"] and s2["opencode_manifest"] is not None)
    ok("w2 import exit 0", w2["import"]["exit"] == 0)
    ok("w2 task before: 2 DoD checks, active, imported history",
       len(w2["task_before"]["dod"]) == 2 and w2["task_before"]["state"] == "active"
       and any("imported from a portable bundle" in h for h in w2["task_before"]["history"]))
    ok("w2 focus, handoff check, brief next",
       w2["focus"]["exit"] == 0 and w2["handoff_check"]["exit"] == 0 and w2["brief_has_task"] and w2["brief_has_next"])
    ok("w2 session created brief has task", w2["session_created_brief_has_task"] is True)
    ok("w2 chat logged + triaged", w2["chat_logged"] and w2["triage"]["exit"] == 0)
    ok("w2 safe tool allowed", w2["tool_safe_exit"] == 0 and w2["tool_safe_decision"] == "allow")
    ok("w2 force-push blocked by bridge",
       w2["tool_force_exit"] == 0 and w2["tool_force_decision"] == "block" and w2["tool_force_action"] == "throw")
    ok("w2 auth request + withdraw", bool(w2["auth_request"]) and w2["withdraw"]["exit"] == 0)
    ok("w2 stop gate refuses open DoD, no duplicate",
       w2["stop_open_exit"] == 0 and w2["stop_open_decision"] == "block" and w2["stop_open_action"] == "continue"
       and "Do not stop here" in w2["stop_open_reason"])
    ok("w2 stop_hook_active follows the recorded rule", w2["stop_hook_active_exit"] == 0
       and w2["stop_hook_active_decision"] == ("block" if every_stop else "allow"))
    ok("w2 re-verifies D1 pass, D2 fail",
       w2["dod_after_import"]["statuses"]["D1"]["status"] == "pass"
       and w2["dod_after_import"]["statuses"]["D2"]["status"] == "fail")
    ok("w2 done exit 0 and task done",
       w2["done"]["exit"] == 0 and w2["task_after"]["state"] == "done")
    result_items = {i["id"]: i for i in w2["task_after"]["result_items"]}
    ok("w2 close items: D1/D2/verify pass with evidence",
       result_items.get("D1", {}).get("status") == "pass" and result_items.get("D1", {}).get("evidence")
       and result_items.get("D2", {}).get("status") == "pass" and result_items.get("D2", {}).get("evidence")
       and result_items.get("verify", {}).get("status") == "pass" and result_items.get("verify", {}).get("evidence"))
    ok("w2 session end exit 0", w2["session_end_exit"] == 0)
    ok("fixture repo clean after done: no stray bytecode, .gitignore tracked",
       w2["repo_after_done"]["git_status"] == [] and w2["repo_after_done"]["pycache_ignored"]
       and w2["repo_after_done"]["gitignore_tracked"], str(w2["repo_after_done"])[:200])

    # rollback
    rb = drill["rollback"]
    after = rb["after_remove"]
    ok("rollback remove exit 0", rb["remove_exit"] == 0)
    ok("rollback clears harness hooks + skill, keeps foreign hooks",
       after["harness_events"] == [] and after["harness_stop_entries"] == 0 and after["stop_entries_total"] == 1
       and after["foreign_stop_kept"] and after["gemini_foreign_kept"] and not after["skill_present"])
    ok("rollback leaves per-tool pieces to vendor uninstall",
       all(v == 1 for v in after["gemini_harness_groups"].values()) and after["opencode_manifest"] is not None
       and rb.get("remove_left_to_vendor") is True)
    ok("vendor uninstall clears markers and per-tool pieces",
       all(e["exit"] == 0 for e in rb["vendor_uninstall"])
       and rb["after_vendor_uninstall"]["installed"] == []
       and all(v == 0 for v in rb["after_vendor_uninstall"]["gemini_harness_groups"].values())
       and rb["after_vendor_uninstall"]["opencode_manifest"] is None
       and rb["after_vendor_uninstall"]["gemini_foreign_kept"])
    ok("re-integrate restores one harness Stop, foreign Stop kept",
       rb["reintegrate_exit"] == 0 and rb["after_reintegrate"]["harness_events"] == HARNESS_EVENTS
       and rb["after_reintegrate"]["harness_stop_entries"] == 1
       and rb["after_reintegrate"]["stop_entries_total"] == 2
       and rb["after_reintegrate"]["foreign_stop_kept"])
    ok("doctor after rollback says not wired",
       any("not wired in" in line for line in rb["doctor_after_remove"]["gemini"]))

    # failure examples
    f = drill["failures"]
    ok("failure: no adapter -> skill only, no hooks.json",
       f["adapter_absent"]["integrate_exit"] == 0 and "no borrowed hook adapter on PATH" in f["adapter_absent"]["stdout"]
       and not f["adapter_absent"]["hooks_json_exists"] and f["adapter_absent"]["skill_present"])
    ok("failure: native payload without adapter is a no-op",
       f["native_payload_without_adapter"]["exit"] == 0 and f["native_payload_without_adapter"]["stdout"] == ""
       and f["native_payload_without_adapter"]["stderr"] == "")
    ok("failure: remove refused for non-human exit 4",
       f["remove_refused_non_human"]["exit"] == 4 and f["remove_refused_non_human"]["skill_present"])
    ok("failure: install fails -> integrate 0, doctor wired, settings untouched",
       f["adapter_install_fails"]["integrate_exit"] == 0
       and "agent-hooks install --harness gemini-cli failed" in f["adapter_install_fails"]["stdout"]
       and f["adapter_install_fails"]["hooks_json_exists"] and f["adapter_install_fails"]["wired_json_exists"]
       and not f["adapter_install_fails"]["gemini_settings_exists"]
       and any("wired in" in line for line in f["adapter_install_fails"]["doctor"]))

    # upgrades
    up = drill["upgrades"]
    ok("upgrade relevant retested", up["relevant"]["retested"] is True and up["relevant"]["affects_target_capability"] is True)
    ok("upgrade relevant probe facts",
       up["relevant"]["probe"]["subagent_stop_maps_to"] == "AfterAgent"
       and up["relevant"]["probe"]["stop_open_dod_exit"] == 2 and up["relevant"]["probe"]["stop_hook_active_exit"] == (2 if every_stop else 0)
       and len(up["relevant"]["probe"]["wired_events_present"]) == 7)
    ok("upgrade unrelated not retested", up["unrelated"]["retested"] is False and up["unrelated"]["affects_target_capability"] is False)

    # deferral
    de = drill["deferral"]
    rec = de["record"]
    for field in ("owner", "waiting_for", "trigger", "next_review_at", "wait_cap_at", "fallback", "fallback_executor"):
        ok(f"deferral field {field}", bool(rec.get(field)), str(rec.get(field)))
    ok("deferral schema matches rsi-014", rec.get("schema") == "harness.rsi014.deferral/v1")
    ok("deferral costs unknown, not 0", de["costs"]["human_minutes"]["save"].get("unknown"))
    ok("deferral timing replay unknown -> owner_review",
       de["timing_replay"]["unknown_case"]["decision"] == "owner_review")
    ok("deferral timing replay customer blocked -> now",
       de["timing_replay"]["customer_blocked_case"]["decision"] == "now")
    ok("deferral timing exit 0", de["timing_replay"]["exit"] == 0)

    # author interventions
    ai = drill["author_interventions"]
    ok("author interventions 0 for worker 2", ai["interventions"] == 0)
    ok("author minutes unknown", bool(ai["author_minutes"].get("unknown")))

    # cost
    cost = drill["cost"]
    ind = cost["rows"]["independent"]
    reuse = cost["rows"]["reuse"]
    for row in ("implementation", "handoff", "reverify", "maintenance", "human_minutes"):
        ok(f"cost independent {row} unknown", ind[row]["value"] is None and ind[row]["source"].startswith("unknown"),
           str(ind[row]))
    ok("cost independent proxy measured (zcode lines)",
       ind["proxy"]["source_lines"]["rust/src/hooks.rs (zcode mentions)"] > 0
       and ind["proxy"]["source_lines"]["rust/src/integrations.rs (zcode mentions)"] > 0)
    for row in ("implementation", "handoff", "reverify", "maintenance"):
        ok(f"cost reuse {row} measured", isinstance(reuse[row]["value"], (int, float)) and reuse[row]["source"].startswith("measured"),
           str(reuse[row]))
    ok("cost reuse human minutes unknown", reuse["human_minutes"]["value"] is None)
    ok("cost payback unknown", cost["payback"]["verdict"] == "unknown")
    ok("cost exploration cost bearer recorded", "organization" in cost["exploration_cost"]["bearer"])
    ok("cost measured commands counted", cost["exploration_cost"]["replay_commands"]["worker1"] > 0
       and cost["exploration_cost"]["replay_commands"]["worker2"] > 0)

    # borrow list + decision
    borrow = drill["borrow_list"]
    ok("borrow list today/wait/build present",
       len(borrow["today"]) >= 5 and len(borrow["wait_upstream"]) >= 3 and len(borrow["build_ourselves"]) >= 3)
    ok("support levels stay measured/documented/unknown",
       borrow["support_level"]["gemini"]["level"] == "experimental"
       and borrow["support_level"]["opencode"]["level"] == "experimental")
    dec = drill["decision"]
    ok("decision keep + not independently proven",
       dec["verdict"] == "keep" and dec["new_path_independently_proven"] is False)
    ok("decision names delete conditions", len(dec["delete_conditions"]) >= 3)

    # checks summary in the drill itself
    ok("drill internal checks all pass", all(c["ok"] for c in drill["checks"]),
       str([c["name"] for c in drill["checks"] if not c["ok"]][:3]))

    # committed text artifacts are sanitized
    bad = []
    home_path = re.compile(r"(?<![\w.])/(?:Users|home)/(?!you\b|me\b|user\b|alice\b|\.\.\.|<)[A-Za-z0-9._-]+/")
    address = re.compile(r"[\w.+-]+@(?!users\.noreply\.github\.com|example\.(?:com|org|invalid)|github\.com)[\w-]+\.(?:com|org|net|io|cn)\b")
    for path in list(HERE.rglob("*")) + list(results_dir.glob("drill.json")):
        if not path.is_file() or path.suffix not in (".md", ".json", ".jsonl", ".py", ".txt", ".sh"):
            continue
        text = path.read_text(encoding="utf-8", errors="replace")
        for pattern, what in ((home_path, "home path"), (address, "e-mail")):
            for found in pattern.finditer(text):
                bad.append(f"{path.relative_to(HERE)}: {what}: {found.group(0)}")
    ok("artifacts are sanitized", not bad, "; ".join(bad[:5]))

    # versioned files are present and readable
    for name in ("deferral.json", "upgrades.json", "minimal/config.json",
                 "samples/gemini/events.json", "samples/opencode/events.json",
                 "samples/author-interventions.json"):
        path = HERE / name
        ok(f"versioned file {name}", path.is_file(), "missing")
        if path.is_file():
            json.loads(path.read_text(encoding="utf-8"))

    # README names the key facts
    readme = HERE / "README.md"
    ok("README exists", readme.is_file())
    if readme.is_file():
        text = readme.read_text(encoding="utf-8")
        for needle in ("Gemini CLI", "OpenCode", "0.74.1", "2.6.5", "replay_eco02.sh", "收益未知", "回退"):
            ok(f"README names {needle!r}", needle in text, "missing")

    print(f"eco02 checks: {passed}/{passed + len(failed)} passed")
    for problem in failed:
        print("FAIL", problem)
    return 0 if not failed else 1


if __name__ == "__main__":
    sys.exit(main())

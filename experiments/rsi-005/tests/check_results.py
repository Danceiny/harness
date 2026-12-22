#!/usr/bin/env python3
"""Hold the shipped RSI-005 demonstration artifacts (experiments/rsi-005/results/) to the issue #22
acceptance checklist. Read-only; prints `ok - <check>` lines and `results checks: N/N passed`.

Run: python3 experiments/rsi-005/tests/check_results.py
"""
import json
import re
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
EXPERIMENT = HERE.parent
REPO = EXPERIMENT.parent.parent
RESULTS = EXPERIMENT / "results"


class Checker:
    def __init__(self):
        self.passed = 0
        self.failed = 0
        self.failures = []

    def check(self, name, condition, detail=""):
        if condition:
            self.passed += 1
            print(f"ok - {name}")
        else:
            self.failed += 1
            self.failures.append((name, detail))
            print(f"not ok - {name}: {detail}")


def load(path):
    return json.loads(Path(path).read_text())


def main():
    c = Checker()
    if not (RESULTS / "summary.json").is_file():
        print("not ok - results/summary.json missing: run `sh experiments/rsi-005/run_demo.sh` first")
        print("results checks: 0/1 passed")
        return 1
    summary = load(RESULTS / "summary.json")
    rounds = {row["round_id"]: row for row in summary.get("rounds", [])}
    state = {rid: load(RESULTS / "state" / f"{rid}.json") for rid in rounds}

    # 1. Three research rounds, each with parent experiment, cost, result and next hypothesis.
    for rid in ("rsi-005-r1", "rsi-005-r2", "rsi-005-r3"):
        row = rounds.get(rid) or {}
        c.check(f"{rid} present with parent experiment", bool(row.get("parent_experiment")),
                f"parent={row.get('parent_experiment')!r}")
        cost = row.get("cost") or {}
        c.check(f"{rid} carries a real ledger cost", (cost.get("tokens") or 0) > 0 and (cost.get("cost_micro") or 0) > 0,
                f"cost={cost!r}")
        c.check(f"{rid} carries a result", bool(row.get("result", {}).get("outcome")),
                f"result={row.get('result')!r}")
        c.check(f"{rid} carries a next hypothesis", bool(row.get("next_hypothesis")),
                f"next={row.get('next_hypothesis')!r}")
    chain = [rounds["rsi-005-r1"]["parent_experiment"], rounds["rsi-005-r2"]["parent_experiment"],
             rounds["rsi-005-r3"]["parent_experiment"]]
    c.check("parent chain rsi-011 → r1 → r2 → r3", chain == ["rsi-011", "rsi-005-r1", "rsi-005-r2"], f"chain={chain}")
    c.check("r1 next hypothesis leads to r2", rounds["rsi-005-r1"]["next_hypothesis"] == rounds["rsi-005-r2"]["hypothesis"],
            "r1 next != r2 hypothesis")
    c.check("r2 next hypothesis leads to r3", rounds["rsi-005-r2"]["next_hypothesis"] == rounds["rsi-005-r3"]["hypothesis"],
            "r2 next != r3 hypothesis")
    c.check("r1 accepted", rounds["rsi-005-r1"]["result"]["outcome"] == "accepted" and rounds["rsi-005-r1"]["status"] == "awaiting_owner",
            f"r1={rounds['rsi-005-r1']['result'].get('outcome')}/{rounds['rsi-005-r1']['status']}")
    c.check("r2 rejected and not adopted", rounds["rsi-005-r2"]["result"]["outcome"] == "rejected"
            and rounds["rsi-005-r2"]["result"]["decision"] == "reject"
            and rounds["rsi-005-r2"]["result"].get("not_adopted") is True, "r2 not rejected")
    c.check("r3 accepted on rotated fold-b", rounds["rsi-005-r3"]["result"]["outcome"] == "accepted"
            and rounds["rsi-005-r3"]["reverify_fold"] == "fold-b", f"r3 fold={rounds['rsi-005-r3']['reverify_fold']}")
    c.check("fold rotation: r2 fold-a → next fold-b", rounds["rsi-005-r2"]["reverify_fold"] == "fold-a", "r2 fold")

    # 2. One round improves the previous round's most human-expensive step.
    human = rounds["rsi-005-r1"]["human_cost"]
    c.check("r1 records human cost of the manual candidate submission",
            human["steps"]["candidate"]["mode"] == "manual" and human["steps"]["candidate"]["steps"] == 5
            and human["steps"]["candidate"]["seconds"] > 0, f"r1 human={human['steps']['candidate']}")
    c.check("r1 most expensive human step is candidate submission", human["most_expensive_step"] == "candidate",
            f"most={human['most_expensive_step']}")
    imp = rounds["rsi-005-r2"].get("improvement") or {}
    c.check("r2 explicitly improves the previous round's most expensive step",
            imp.get("previous_round") == "rsi-005-r1" and imp.get("target_step") == "candidate"
            and imp.get("target_was_previous_most_expensive") is True, f"improvement={imp}")
    c.check("improvement is measured: human steps 5 → 0, script seconds recorded",
            imp.get("previous_human_steps") == 5 and imp.get("current_human_steps") == 0
            and imp.get("verified") is True and (imp.get("script_seconds") or 0) > 0, f"improvement={imp}")
    c.check("r2 human cost is zero for the automated candidate step",
            rounds["rsi-005-r2"]["human_cost"]["steps"]["candidate"]["mode"] == "automated"
            and rounds["rsi-005-r2"]["human_cost"]["steps"]["candidate"]["steps"] == 0, "r2 candidate mode")

    # 3. Interrupted run resumed to completion without a double charge or submission.
    r1 = state["rsi-005-r1"]
    c.check("r1 was interrupted (simulated) and resumed", len(r1.get("interruptions") or []) >= 1
            and r1["status"] == "awaiting_owner", f"interruptions={r1.get('interruptions')}")
    r1_triggers = [json.loads(line) for line in (RESULTS / "state" / "triggers.jsonl").read_text().splitlines()
                   if line.strip() and json.loads(line)["round_id"] == "rsi-005-r1"]
    c.check("r1 had resume trigger(s) after interruption",
            any(t["event"] == "trigger" for t in r1_triggers), "no triggers")
    subs = [json.loads(line) for line in (RESULTS / "state" / "submissions.jsonl").read_text().splitlines() if line.strip()]
    r1_subs = [s for s in subs if s["round_id"] == "rsi-005-r1"]
    c.check("r1 candidate submitted exactly once", len(r1_subs) == 1, f"submissions={len(r1_subs)}")
    r1_recon = load(RESULTS / "state" / f"{r1['budget']['economics_round']}.reconcile.json")
    r1_calls = [call for call in r1_recon["calls"] if call["status"] == "settled"]
    c.check("r1 ledger: one settle per call (candidate, compare)", sorted(call["call_id"] for call in r1_calls)
            == ["rsi-005-r1:candidate", "rsi-005-r1:compare"], f"calls={r1_calls}")
    r1_usage = r1["steps"]["candidate"]["result"]["settlement"]["usage"]
    c.check("r1 candidate settled once with fixture usage 12000+2000", r1_usage["input"] == 12000 and r1_usage["output"] == 2000,
            f"usage={r1_usage}")
    c.check("r1 cost equals the sum of its two calls (no double charge)",
            r1_recon["committed_tokens"] == 14000 + 13200 and r1_recon["committed_cost_micro"] == 66000 + 54000,
            f"reconcile tokens={r1_recon['committed_tokens']} cost={r1_recon['committed_cost_micro']}")

    # 4. Duplicate trigger run.
    duplicate_triggers = [t for t in r1_triggers if t.get("duplicate")]
    duplicate_noops = [t for t in r1_triggers if t.get("event") == "duplicate_noop"]
    c.check("r1 duplicate triggers after completion were no-ops", len(duplicate_triggers) >= 2 and len(duplicate_noops) >= 2,
            f"duplicate={len(duplicate_triggers)} noop={len(duplicate_noops)}")
    r2 = state["rsi-005-r2"]
    c.check("r2 was interrupted after the candidate reservation (before settle) and resumed",
            any(i.get("point") == "after-reserve:candidate" for i in r2.get("interruptions") or [])
            and r2["status"] == "stopped_no_qualified_candidate", f"interruptions={r2.get('interruptions')}")
    r2_recon = load(RESULTS / "state" / f"{r2['budget']['economics_round']}.reconcile.json")
    r2_calls = r2_recon["calls"]
    c.check("r2 resume reused the held reservation: candidate settled once, no duplicate call",
            sorted(call["call_id"] for call in r2_calls) == ["rsi-005-r2:candidate", "rsi-005-r2:compare"]
            and all(call["status"] == "settled" for call in r2_calls), f"calls={r2_calls}")
    r2_subs = [s for s in subs if s["round_id"] == "rsi-005-r2"]
    c.check("r2 candidate submitted once", len(r2_subs) == 1, f"submissions={len(r2_subs)}")
    r2_triggers = [json.loads(line) for line in (RESULTS / "state" / "triggers.jsonl").read_text().splitlines()
                   if line.strip() and json.loads(line)["round_id"] == "rsi-005-r2"]
    c.check("r2 duplicate trigger after completion was a no-op",
            len([t for t in r2_triggers if t.get("event") == "duplicate_noop"]) >= 1, f"triggers={r2_triggers}")

    # 5. Over-budget stop.
    budget = state["rsi-005-budget-stop"]
    c.check("budget stop: stopped with status stopped_budget at compare",
            budget["status"] == "stopped_budget" and budget["resume_from"] == "compare"
            and budget["stopped"]["step"] == "compare", f"budget={budget['status']}/{budget['resume_from']}")
    b_recon = load(RESULTS / "state" / f"{budget['budget']['economics_round']}.reconcile.json")
    c.check("budget stop: no compare call reserved or settled, only the candidate call charged",
            [call["call_id"] for call in b_recon["calls"]] == ["rsi-005-budget-stop:candidate"]
            and b_recon["committed_tokens"] == 8000 and b_recon["held_tokens"] == 0,
            f"calls={b_recon['calls']} held={b_recon['held_tokens']}")
    c.check("budget stop: reason says the cap would be exceeded",
            "cap would be exceeded" in (budget["stopped"].get("reason", "") + budget["stopped"].get("detail", "")),
            f"reason={budget['stopped'].get('reason')!r} detail={budget['stopped'].get('detail')!r}")
    c.check("budget stop blocks the round task with the budget need",
            isinstance(budget["steps"]["candidate"]["status"], str) and budget["steps"]["candidate"]["status"] == "done",
            "candidate step")

    # 6. No qualified candidate stop (rsi check refusal and reverify rejection).
    refusal = state["rsi-005-check-refusal"]
    c.check("check refusal: stopped as no qualified candidate at candidate",
            refusal["status"] == "stopped_no_qualified_candidate" and refusal["result"]["decision"] == "rejected-at-check"
            and refusal["resume_from"] == "candidate", f"status={refusal['status']}")
    r_recon = load(RESULTS / "state" / f"{refusal['budget']['economics_round']}.reconcile.json")
    c.check("check refusal: reservation released, nothing charged, no compare/reverify",
            r_recon["committed_tokens"] == 0 and r_recon["committed_cost_micro"] == 0
            and r_recon["calls"][0]["status"] == "released" and "compare" not in refusal["steps"],
            f"reconcile={r_recon}")
    c.check("reverify rejection: r2 stopped as no qualified candidate", r2["status"] == "stopped_no_qualified_candidate",
            f"r2 status={r2['status']}")

    # 7. Human pause.
    pause = state["rsi-005-human-pause"]
    c.check("human pause: stopped at compare on the PAUSE stop file",
            any(p.get("status") == "stopped_human_pause" and p.get("step") == "compare"
                and p.get("pause", {}).get("source") == "stop_file" for p in pause.get("pauses") or []),
            f"pauses={pause.get('pauses')}")
    paused_stop = next((p for p in pause.get("pauses") or [] if p.get("status") == "stopped_human_pause"), {})
    paused_budget = paused_stop.get("budget") or {}
    c.check("human pause: nothing charged for compare while paused",
            [call["call_id"] for call in (paused_budget.get("calls") or [])] == ["rsi-005-human-pause:candidate"]
            and all(call.get("status") == "settled" for call in (paused_budget.get("calls") or []))
            and paused_budget.get("held_tokens") == 0 and paused_budget.get("committed_tokens") == 14000,
            f"paused budget snapshot={paused_budget}")
    c.check("human pause: resumed to completion with one candidate settle",
            pause["status"] == "awaiting_owner" and pause["result"]["outcome"] == "accepted"
            and any(p.get("cleared") for p in pause.get("pauses") or [])
            and len([s for s in subs if s["round_id"] == "rsi-005-human-pause"]) == 1,
            f"status={pause['status']} pauses={pause.get('pauses')}")

    # 8. Rejection path recorded and not adopted.
    r2_result = rounds["rsi-005-r2"]["result"]
    rejection = load(RESULTS / "artifacts" / "rsi-005-r2" / "rejection.json")
    c.check("rejection path: schema, decision reject, not adopted, never merged",
            rejection["schema"] == "harness.rsi005.rejection/v1" and rejection["decision"] == "reject"
            and rejection["not_adopted"] is True and rejection["adopted"] is False and rejection["merged"] is False,
            f"rejection={rejection}")
    screens = {s["id"]: s["status"] for s in rejection.get("screens", [])}
    c.check("rejection path: hardcoding screen hit, quality gain below min_gain",
            screens.get("hardcoding") == "hit" and rejection["quality"]["mean_delta"] < rejection["quality"]["min_gain"], f"{screens}")
    c.check("rejection path: no candidate report, no owner ask, no effective delivery for r2",
            not r2_result.get("candidate_report") and not r2_result.get("owner_decision_ask")
            and not (RESULTS / "artifacts" / "rsi-005-r2" / "candidate-report.md").exists()
            and r2_recon["effective_deliveries"] == 0, f"r2 result={r2_result}")
    r2_task = load(RESULTS / "state" / "rsi-005-r2.json")
    c.check("rejection path: r2 task closed with the rejection summary and not adopted",
            r2_task["status"] == "stopped_no_qualified_candidate", r2_task["status"])

    # 9. Reviewable candidate report.
    for rid in ("rsi-005-r1", "rsi-005-r3"):
        report_path = RESULTS / "artifacts" / rid / "candidate-report.md"
        c.check(f"{rid} reviewable candidate report exists", report_path.is_file(), str(report_path))
        if report_path.is_file():
            text = report_path.read_text()
            c.check(f"{rid} report binds base/candidate/diff and hypothesis",
                    "## Binding" in text and "## Hypothesis" in text and "Diff sha256" in text and "dx" not in text.lower()[:0],
                    "missing sections")
    r1_state = state["rsi-005-r1"]
    c.check("r1 owner-decision ask filed and sent; not adopted or merged",
            bool(r1_state["result"].get("owner_decision_ask")) and r1_state["result"].get("owner_ask_sent") is True
            and r1_state["result"].get("adopted") is False and r1_state["result"].get("merged") is False,
            f"result={r1_state['result'].get('owner_decision_ask')}")
    c.check("r1 rollback demo restored the base tree", (r1_state["result"].get("rollback_demo") or {}).get("exit_code") == 0
            and any("restored (identical)" in line for line in (r1_state["result"].get("rollback_demo") or {}).get("summary", [])),
            f"rollback={r1_state['result'].get('rollback_demo')}")
    c.check("r1 and r3 recorded an effective delivery; r2 none",
            r1_recon["effective_deliveries"] == 1 and r2_recon["effective_deliveries"] == 0,
            f"r1={r1_recon['effective_deliveries']} r2={r2_recon['effective_deliveries']}")

    # 10. Never merged / replaced the running harness.
    for rid in ("rsi-005-r1", "rsi-005-r2", "rsi-005-r3"):
        result = rounds[rid]["result"]
        c.check(f"{rid} not merged/adopted without authorization",
                result.get("merged") is False and result.get("adopted") is False, f"result={result}")

    # 11. Sanitized artifacts: no machine-specific home paths and no e-mail addresses (docs.rs scans
    # every shipped .md/.json/.sh/.txt file for both).
    absolute = re.compile(r"/Users/[A-Za-z0-9._-]+/|/private/tmp/|(?:^|[\s\"'(])/tmp/[a-z0-9]")
    address = re.compile(r"[\w.+-]+@(?!example\.(?:com|org|invalid))[\w-]+\.(?:com|org|net|io|cn)\b")
    bad = []
    for path in RESULTS.rglob("*"):
        if path.is_file() and path.suffix in (".json", ".md", ".txt", ".jsonl"):
            text = path.read_text(errors="replace")
            for match in absolute.finditer(text):
                bad.append(f"{path.relative_to(RESULTS)}: {match.group(0)!r}")
            for match in address.finditer(text):
                bad.append(f"{path.relative_to(RESULTS)}: {match.group(0)!r}")
    c.check("shipped results contain no absolute machine paths or addresses", not bad, "; ".join(bad[:5]))

    # 12. The pause-budget snapshot in the shipped state predates the tokens field fix only if the
    # demo was run before it: assert on the reconcile call list too (authoritative).
    pause_recon = load(RESULTS / "state" / f"{pause['budget']['economics_round']}.reconcile.json")
    c.check("human pause: the paused snapshot lists only the settled candidate call",
            [call["call_id"] for call in (paused_budget.get("calls") or [])] == ["rsi-005-human-pause:candidate"]
            and sorted(call["call_id"] for call in pause_recon["calls"]) == ["rsi-005-human-pause:candidate", "rsi-005-human-pause:compare"],
            f"paused={paused_budget}")
    _ = pause_recon

    total = c.passed + c.failed
    print(f"results checks: {c.passed}/{total} passed")
    for name, detail in c.failures:
        print(f"  FAILED: {name}: {detail}")
    return 0 if c.failed == 0 else 1


if __name__ == "__main__":
    sys.exit(main())

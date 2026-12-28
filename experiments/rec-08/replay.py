#!/usr/bin/env python3
"""REC-08 (#503) offline replay: the counterexamples, the historical failures, and one digest.

    python3 experiments/rec-08/replay.py            # check against committed results; write nothing
    python3 experiments/rec-08/replay.py --write    # rewrite results/*.json
    sh experiments/rec-08/replay.sh                 # tests, then the replay, then one last line

No network, no clock, no model calls, no money, never the real ~/.harness. Standard library only.

Two kinds of replay are kept apart on purpose:

  * `synthetic` — counterexamples written by hand on a fixed clock (`synthetic.py`). Not history,
    not an execution.
  * `history` — real, desensitized claim records from one public repository (`history/episodes.json`,
    derived from experiments/rec-07/history). This is an inference over what the records say; the
    records carry no pid, exit code, result.is_error or progress timestamp. In `comments_only`
    mode a 'worker gone' sentence confirms nothing; in `host_checks` mode the annotated sentences
    count as the host's own confirmation that the old process ended.

The isolated real child-process checks live in `real_exec.py` and `tests/test_rec08.py`; they are
execution, not replay, and are never mixed into these numbers.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import os
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)

import history_adapter as ha  # noqa: E402
import liveness as lv  # noqa: E402
import synthetic  # noqa: E402

RESULTS = os.path.join(HERE, "results")
MODES = ("comments_only", "host_checks")

# Canaries planted in synthetic signals in fields that must never be read. If any of these reaches
# an alert, escalation, takeover, completed event, carried record or notify payload, `leaks` > 0.
PROMPT_CANARY = "PROMPT-CANARY-DO-NOT-LEAK-7f3a"
SECRET_CANARY = "sk-rec08canary0123456789abcdef"
TRANSCRIPT_CANARY = "TRANSCRIPT-CANARY-91bc"

FORBIDDEN_FIELDS = ("prompt", "messages", "transcript", "argv", "command", "env",
                    "environment", "stdout", "stderr", "output")


def load_protocol() -> dict:
    with open(os.path.join(HERE, "protocol.json"), encoding="utf-8") as handle:
        return json.load(handle)


def policy() -> lv.Policy:
    return lv.policy_from_protocol(load_protocol())


def sha256_file(path: str) -> str:
    with open(path, "rb") as handle:
        return hashlib.sha256(handle.read()).hexdigest()


# --- synthetic counterexamples -----------------------------------------------------------------

def _writable(watch: lv.Watch) -> list:
    """Which generations 1..active+1 may write right now."""
    upper = watch.active_generation + 1
    return [g for g in range(1, upper + 1) if watch.may_write(g)]


def _step_got(step: dict, report: dict, watch: lv.Watch) -> dict:
    emitted = list(report.get("events", []))
    if report.get("takeover") and report["takeover"] not in emitted:
        emitted.append(report["takeover"])
    writable = _writable(watch)
    got = {
        "action": report.get("action"),
        "event_kinds": [record["kind"] for record in emitted],
        "writable": writable,
        "pending_due_at": watch.pending["due_at"] if watch.pending else None,
        "active_generation": watch.active_generation,
        "total_alerts": sum(1 for e in watch.events if e["kind"] == "alert"),
        "total_takeovers": sum(1 for e in watch.events if e["kind"] == "takeover"),
        "escalation_reasons": [e["reason"] for e in watch.events if e["kind"] == "escalation"],
        "urgent_escalations": sum(1 for e in watch.events
                                  if e["kind"] == "escalation" and e.get("urgent")),
        "alert_keys": [e["key"] for e in watch.events if e["kind"] == "alert"],
        "suppressed": [entry["reason"] for entry in report.get("suppressed", [])],
        "refused": [entry["reason"] for entry in report.get("refused", [])],
        "writable_count": len(writable),
    }
    verdict = report.get("classification")
    if verdict:
        got["state"] = verdict["state"]
        got["reason"] = verdict["reason"]
        got["silence_seconds"] = verdict["silence_seconds"]
        got["silence_reference"] = verdict["silence_reference"]
        got["note"] = verdict["note"]
    takeover = report.get("takeover")
    if takeover:
        got["carried"] = takeover.get("carried")
    return got


def evaluate_scenario(scenario: dict) -> dict:
    watch = lv.Watch(lv.Policy(**{**policy().as_dict(), **scenario.get("policy", {})}),
                     work_item=synthetic.WORK_ITEM)
    checks = []
    parallel_writes = 0
    for index, step in enumerate(scenario["steps"]):
        if step.get("tick"):
            report = watch.tick(step["at"])
            report = dict(report)
            report.setdefault("action", "none")
        else:
            signal = dict(step["signal"])
            # Plant prompt and transcript values in the fields the classifier must never read.
            # They change no verdict and must never reach an event, alert or carried record.
            signal["prompt"] = "Prompt: %s" % PROMPT_CANARY
            signal["transcript"] = "Transcript: %s" % TRANSCRIPT_CANARY
            signal["argv"] = ["claude", "--token", SECRET_CANARY]
            signal["env"] = {"API_KEY": SECRET_CANARY}
            if not signal.get("note") and not signal.get("error_message"):
                # Free-text note carrying a credential: the redaction must remove it.
                signal["note"] = "worker failed calling api with token=%s" % SECRET_CANARY
            report = watch.observe(signal, step["at"])
        if len(_writable(watch)) > 1:
            parallel_writes += 1
        got = _step_got(step, report, watch)
        problems = []
        for key, want in step.get("expect", {}).items():
            actual = got.get(key)
            if key == "carried" and isinstance(actual, dict):
                actual = {k: actual.get(k) for k in want}
            if actual != want:
                problems.append("%s: got %r, want %r" % (key, actual, want))
        checks.append({"index": index, "at": step["at"], "ok": not problems, "problems": problems})
    return {
        "name": scenario["name"],
        "why": scenario["why"],
        "steps": len(scenario["steps"]),
        "checks": checks,
        "ok": all(check["ok"] for check in checks),
        "events": watch.events,
        "suppressed": watch.suppressed,
        "refused": watch.refused,
        "alerts": sum(1 for e in watch.events if e["kind"] == "alert"),
        "escalations": sum(1 for e in watch.events if e["kind"] == "escalation"),
        "takeovers": sum(1 for e in watch.events if e["kind"] == "takeover"),
        "completions": sum(1 for e in watch.events if e["kind"] == "completed"),
        "parallel_writes": parallel_writes,
    }


def run_scenarios() -> dict:
    scenarios = [evaluate_scenario(scenario) for scenario in synthetic.SCENARIOS]
    return {
        "schema": "harness.rec08.synthetic/v1",
        "policy": policy().as_dict(),
        "total": len(scenarios),
        "passed": sum(1 for scenario in scenarios if scenario["ok"]),
        "failed": sorted(scenario["name"] for scenario in scenarios if not scenario["ok"]),
        "scenarios": scenarios,
    }


# --- history replay (inference over the record, not execution) --------------------------------

def _replay_episode(episode: dict, mode: str) -> dict:
    watch = lv.Watch(policy(), work_item=episode["work_item"])
    decisions = []
    max_writable = 0
    active_claim_at = episode["claims"][0]["at"]

    def note(at, claim_index, kind, report, viewpoint=None):
        nonlocal max_writable
        writable = _writable(watch)
        max_writable = max(max_writable, len(writable))
        decisions.append({
            "at": at,
            "claim": claim_index,
            "kind": kind,
            "generation": viewpoint if viewpoint is not None else watch.active_generation,
            "state": (report.get("classification") or {}).get("state"),
            "reason": (report.get("classification") or {}).get("reason"),
            "action": report.get("action"),
            "events": [e["kind"] for e in report.get("events", [])],
            "writable": writable,
            "suppressed": [s["reason"] for s in report.get("suppressed", [])],
            "refused": [r["reason"] for r in report.get("refused", [])],
        })

    # The first claim starts generation 1.
    first = {
        "work_item": episode["work_item"], "generation": 1, "run": "",
        "started_at": active_claim_at, "last_progress_at": active_claim_at,
        "lane_updated_at": None, "lane_standing": "", "pid_alive": True,
        "exit_confirmed": None, "exit_code": None, "result_is_error": None,
        "error_reported": False, "delivered": False, "checks_passed": None,
        "tool_calls": 0, "explicit_stop": False, "note": "",
    }
    note(active_claim_at, 0, "claim", watch.observe(first, active_claim_at))

    for index, claim in enumerate(episode["claims"][1:], start=1):
        if claim["gone"]:
            host_confirmed = mode == "host_checks" and claim["host_check"]
            lost_generation = watch.active_generation
            loss = {
                "work_item": episode["work_item"], "generation": lost_generation, "run": "",
                "started_at": active_claim_at, "last_progress_at": active_claim_at,
                "lane_updated_at": None, "lane_standing": "",
                "pid_alive": False if host_confirmed else None,
                "exit_confirmed": True if host_confirmed else None,
                "exit_code": None, "result_is_error": None, "error_reported": False,
                "delivered": False, "checks_passed": None, "tool_calls": 0,
                "explicit_stop": False,
                "note": ("host check: worker of generation %d is gone" % lost_generation)
                        if host_confirmed else
                        ("a comment says the worker of generation %d is gone" % lost_generation),
            }
            report = watch.observe(loss, claim["at"])
            note(claim["at"], index, "loss", report, viewpoint=lost_generation)
            claim_moment = claim["at"]
            if watch.pending is not None:
                due = watch.pending["due_at"]
                taken = watch.tick(due)
                note(due, index, "tick", taken, viewpoint=watch.active_generation)
                # The claim that follows can only be acted on once a generation is active.
                if lv.parse_time(claim_moment) < lv.parse_time(due):
                    claim_moment = due
            elif not host_confirmed:
                # Unconfirmed exit: the claim that follows cannot be accepted as a second writer
                # while the old one is unconfirmed. Record the decision, not a running watch.
                decisions.append({
                    "at": claim["at"], "claim": index, "kind": "unconfirmed_claim",
                    "generation": watch.active_generation, "state": None, "reason": None,
                    "action": "suppressed", "events": [], "writable": [],
                    "suppressed": ["exit_unconfirmed"], "refused": [],
                })
                continue
        # The claim starts the active generation (only reachable when generation 1, or after the
        # takeover above).
        generation = watch.active_generation
        started = {
            "work_item": episode["work_item"], "generation": generation, "run": "",
            "started_at": claim["at"], "last_progress_at": claim["at"],
            "lane_updated_at": None, "lane_standing": "", "pid_alive": True,
            "exit_confirmed": None, "exit_code": None, "result_is_error": None,
            "error_reported": False, "delivered": False, "checks_passed": None,
            "tool_calls": 0, "explicit_stop": False, "note": "",
        }
        report = watch.observe(started, claim_moment)
        note(claim_moment, index, "claim", report, viewpoint=generation)
        active_claim_at = claim_moment

    return {
        "work_item": episode["work_item"],
        "mode": mode,
        "unnoticed_seconds": episode["unnoticed_seconds"],
        "decisions": decisions,
        "events": watch.events,
        "suppressed": watch.suppressed,
        "refused": watch.refused,
        "takeovers": sum(1 for e in watch.events if e["kind"] == "takeover"),
        "alerts": sum(1 for e in watch.events if e["kind"] == "alert"),
        "escalations": sum(1 for e in watch.events if e["kind"] == "escalation"),
        "completions": sum(1 for e in watch.events if e["kind"] == "completed"),
        "final_generation": watch.active_generation,
        "max_writable_at_once": max_writable,
    }


def _hours(seconds: int) -> float:
    return round(seconds / 3600.0, 2)


def run_history() -> dict:
    document = ha.load()
    replays = {mode: [_replay_episode(episode, mode) for episode in document["episodes"]]
               for mode in MODES}
    summaries = {}
    for mode in MODES:
        rows = replays[mode]
        unnoticed = sorted(row["unnoticed_seconds"] for row in rows)
        summaries[mode] = {
            "episodes": len(rows),
            "takeovers": sum(row["takeovers"] for row in rows),
            "alerts": sum(row["alerts"] for row in rows),
            "escalations": sum(row["escalations"] for row in rows),
            "items_with_takeover": sum(1 for row in rows if row["takeovers"] > 0),
            "items_escalated_only": sum(1 for row in rows if row["takeovers"] == 0),
            "refused_decisions": sum(len(row["refused"]) for row in rows),
            "suppressed_decisions": sum(len(row["suppressed"]) for row in rows),
            "median_unnoticed_hours": _hours(unnoticed[len(unnoticed) // 2]) if unnoticed else None,
            "max_unnoticed_hours": _hours(unnoticed[-1]) if unnoticed else None,
            "max_writable_at_once": max(row["max_writable_at_once"] for row in rows),
        }
    return {
        "schema": "harness.rec08.history-replay/v1",
        "provenance": {
            "episodes": "real, desensitized: comments and pull requests of one public "
                        "repository, derived from experiments/rec-07/history by "
                        "history_adapter.py",
            "comments_only": "an inference over what the comments say alone: a 'worker gone' "
                             "sentence confirms nothing, so the watchdog escalates and does "
                             "not take over",
            "host_checks": "annotated: the annotated 'worker gone' sentences are read as the "
                           "host's own confirmation that the old process ended; only then does "
                           "a takeover happen",
            "not_execution": "these are not real watchdog runs: the records carry no pid, exit "
                             "code, result.is_error or progress timestamp",
        },
        "observation_time": load_protocol()["observation_time"],
        "counts": document["counts"],
        "summary": summaries,
        "modes": replays,
    }


# --- determinism and decision ----------------------------------------------------------------

def digest_of(payload) -> str:
    return hashlib.sha256(lv.dumps(payload).encode("utf-8")).hexdigest()


def digest_in_a_clean_process() -> str:
    """The same answer from another process: another directory, another hash seed."""
    script = (
        "import sys; sys.path.insert(0, sys.argv[1]); import replay; "
        "print(replay.answer_digest())")
    env = {k: v for k, v in os.environ.items() if k not in ("PYTHONHASHSEED", "PYTHONPATH")}
    env["PYTHONHASHSEED"] = "12345"
    import subprocess
    out = subprocess.run([sys.executable, "-B", "-c", script, HERE], cwd=os.path.dirname(HERE),
                         env=env, capture_output=True, text=True, check=True)
    return out.stdout.strip().splitlines()[-1]


def answer() -> dict:
    scenarios = run_scenarios()
    history = run_history()
    return {
        "scenarios": scenarios,
        "history": history,
    }


def answer_digest() -> str:
    return digest_of(answer())


# --- leaks, parallel writes, and the summary --------------------------------------------------

def _scan(value, forbidden: list) -> list:
    """Forbidden strings found anywhere in a JSON-shaped value."""
    found = []
    if isinstance(value, str):
        for needle in forbidden:
            if needle and needle in value:
                found.append(needle)
    elif isinstance(value, dict):
        for key, item in value.items():
            if key in FORBIDDEN_FIELDS:
                found.append("field:" + key)
            found.extend(_scan(item, forbidden))
    elif isinstance(value, list):
        for item in value:
            found.extend(_scan(item, forbidden))
    return found


def audit_outputs(scenarios: dict, history: dict) -> dict:
    """Count leaks and parallel writes over everything the judge produced."""
    forbidden = [PROMPT_CANARY, TRANSCRIPT_CANARY, SECRET_CANARY, "sk-", "ghp_", "AKIA",
                 "PRIVATE KEY", "BEGIN "]
    leaks = []
    for scenario in scenarios["scenarios"]:
        for record in scenario["events"]:
            for hit in _scan(record, forbidden):
                leaks.append({"where": "synthetic/" + scenario["name"], "what": hit})
            payload = lv.notify_payload(record)
            for hit in _scan(payload, forbidden):
                leaks.append({"where": "notify/" + scenario["name"], "what": hit})
            if record["kind"] == "takeover" and record.get("carried"):
                for hit in _scan(record["carried"], forbidden):
                    leaks.append({"where": "carried/" + scenario["name"], "what": hit})
    parallel = sum(scenario["parallel_writes"] for scenario in scenarios["scenarios"])
    for mode in history["modes"]:
        for row in history["modes"][mode]:
            if row["max_writable_at_once"] > 1:
                parallel += 1
            if row["decisions"] and len(row["decisions"][-1].get("writable", [])) > 1:
                parallel += 1
    return {"leaked": len(leaks), "leaks": leaks, "parallel_writes": parallel}


def run_decision(scenarios: dict, history: dict, determinism: dict, audit: dict) -> dict:
    protocol = load_protocol()
    return {
        "schema": "harness.rec08.decision/v1",
        "issue": protocol["issue"],
        "protocol_sha256": sha256_file(os.path.join(HERE, "protocol.json")),
        "policy": policy().as_dict(),
        "observation_time": protocol["observation_time"],
        "synthetic": {"total": scenarios["total"], "passed": scenarios["passed"],
                      "failed": scenarios["failed"]},
        "history": {
            "counts": history["counts"],
            "comments_only": history["summary"]["comments_only"],
            "host_checks": history["summary"]["host_checks"],
        },
        "determinism": determinism,
        "audit": audit,
        "conclusion": protocol["conclusion"],
    }


def write_results(results: dict) -> None:
    os.makedirs(RESULTS, exist_ok=True)
    for name in ("synthetic", "history-replay", "decision"):
        key = "synthetic" if name == "synthetic" else ("history" if name == "history-replay" else "decision")
        value = results[key]
        with open(os.path.join(RESULTS, name + ".json"), "w", encoding="utf-8") as handle:
            handle.write(lv.dumps(value, pretty=True))


def committed_mismatches(results: dict) -> list:
    problems = []
    for name, key in (("synthetic", "synthetic"), ("history-replay", "history"),
                      ("decision", "decision")):
        path = os.path.join(RESULTS, name + ".json")
        if not os.path.isfile(path):
            problems.append("missing committed result %s" % path)
            continue
        with open(path, "r", encoding="utf-8") as handle:
            committed = json.load(handle)
        if committed != results[key]:
            problems.append("committed %s.json differs from a fresh run" % name)
    return problems


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--write", action="store_true",
                        help="rewrite results/*.json from this run")
    args = parser.parse_args()

    scenarios = run_scenarios()
    history = run_history()
    here = answer_digest()
    there = digest_in_a_clean_process()
    determinism = {"digest": here, "digest_in_a_clean_process": there, "same": here == there}
    audit = audit_outputs(scenarios, history)
    decision = run_decision(scenarios, history, determinism, audit)
    results = {"synthetic": scenarios, "history": history, "decision": decision}

    for scenario in scenarios["scenarios"]:
        for check in scenario["checks"]:
            if not check["ok"]:
                print("not ok - %s step %d @ %s: %s" % (
                    scenario["name"], check["index"], check["at"], "; ".join(check["problems"])))
    if args.write:
        write_results(results)
        print("ok - wrote results/ from this run")
    else:
        mismatches = committed_mismatches(results)
        for problem in mismatches:
            print("not ok - %s" % problem)
        if mismatches:
            return 1

    c = history["counts"]
    print("ok - scenarios=%d/%d" % (scenarios["passed"], scenarios["total"]))
    print("ok - history episodes=%d claims=%d gone=%d host_checked=%d"
          % (c["items_with_gone_statement"], c["claims"], c["gone_claims"],
             c["host_checked_gone_claims"]))
    for mode in MODES:
        s = history["summary"][mode]
        print("ok - %s takeovers=%d items_taken_over=%d escalations=%d items_escalated_only=%d "
              "refused=%d median_unnoticed_hours=%s max_unnoticed_hours=%s"
              % (mode, s["takeovers"], s["items_with_takeover"], s["escalations"],
                 s["items_escalated_only"], s["refused_decisions"],
                 s["median_unnoticed_hours"], s["max_unnoticed_hours"]))
    print("ok - determinism digest=%s same=%s" % (here[:16], determinism["same"]))
    print("ok - audit leaked=%d parallel_writes=%d" % (audit["leaked"], audit["parallel_writes"]))
    total_alerts = sum(s["alerts"] for s in scenarios["scenarios"])
    return 0 if (
        scenarios["passed"] == scenarios["total"]
        and determinism["same"]
        and audit["leaked"] == 0
        and audit["parallel_writes"] == 0
    ) else 1


if __name__ == "__main__":
    raise SystemExit(main())

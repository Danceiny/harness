#!/usr/bin/env python3
"""REC-07 (#427) offline replay: the real history, the counterexamples, and one digest.

    python3 experiments/rec-07/replay.py            # rewrite results/*.json
    sh experiments/rec-07/replay.sh                 # the same, then the tests, then one line

No network, no clock, no model calls, no money, and never the real ~/.harness: the real history
is the desensitized files under `history/`, read as they are. Standard library only.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import os
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)

import claim_lease as cl  # noqa: E402
import history_adapter as ha  # noqa: E402
import synthetic  # noqa: E402

RESULTS = os.path.join(HERE, "results")


def load_protocol() -> dict:
    with open(os.path.join(HERE, "protocol.json"), encoding="utf-8") as handle:
        return json.load(handle)


def policy() -> cl.Policy:
    return cl.Policy(**load_protocol()["policy"])


def sha256_file(path: str) -> str:
    with open(path, "rb") as handle:
        return hashlib.sha256(handle.read()).hexdigest()


# --- the counterexamples ---------------------------------------------------------------------

def carriers_variant(events: list[dict]) -> list[dict]:
    """The same events as four carriers would deliver them, plus a mirror copy that carries no
    event id, in the opposite order."""
    out = []
    for event in events:
        base = {k: v for k, v in event.items() if k != "source"}
        for source in cl.SOURCES:
            out.append(dict(base, source=source))
        out.append(dict({k: v for k, v in base.items() if k != "event_id"}, source="local_mirror"))
    out.reverse()
    return out


def _got(report: dict, judgment: dict, key: str, want):
    if key == "state":
        return report["state"]
    if key == "holder":
        if want is None or report["holder"] is None:
            return report["holder"]
        return {k: report["holder"].get(k) for k in want}
    if key == "generation":
        return report["generation"]
    if key == "next_change_at":
        return report["next_change_at"]
    if key == "trace":
        return [entry["verdict"] for entry in report["trace"]]
    if key == "reasons":
        return {entry["seq"]: entry["reasons"] for entry in report["trace"]
                if entry["seq"] in want}
    if key == "detail":
        return {entry["seq"]: {k: (entry.get("detail") or {}).get(k) for k in keys}
                for entry in report["trace"] for seq, keys in want.items()
                if entry["seq"] == seq}
    if key == "resolved":
        return {entry["seq"]: entry.get("resolved_at") for entry in report["trace"]
                if entry["seq"] in want}
    if key == "open_prs":
        return [p["pr"] for p in report["open_prs"]]
    if key == "merged_prs":
        return [p["pr"] for p in report["merged_prs"]]
    if key == "covered_prs":
        return [p["pr"] for p in report["open_prs"] if p["covered_by_holder"]]
    if key == "may_write":
        return [(w["executor"], w["run"], w["generation"]) for w in report["may_write"]]
    if key == "last_end":
        return report["last_end"]["reason"] if report["last_end"] else None
    if key == "future_events":
        return report["future_events"]
    if key == "holder_problems":
        return report["holder"]["problems"] if report["holder"] else None
    if key == "no_probe":
        return "probe" not in (report["holder"] or {})
    if key == "disagreements":
        return len(judgment["warnings"])
    if key == "resume":
        return [(e, r, g, cl.resume_check(report, e, r, g)["verdict"],
                 cl.resume_check(report, e, r, g)["reason"]) for e, r, g, _, _ in want]
    if key == "identify":
        return [(e, r, cl.identify(report, e, r)["relation"]) for e, r, _ in want]
    raise KeyError(key)


def expect_problems(scenario: dict, report: dict, judgment: dict, expect: dict) -> list[str]:
    problems = []
    for key, want in expect.items():
        if key == "same_through_carriers":
            other = cl.judge(carriers_variant(scenario["events"]), judgment["now"], policy())
            twin = other["items"][report["work_item"]]
            for field in ("state", "holder", "generation", "next_change_at"):
                if twin[field] != report[field]:
                    problems.append("through four carriers %s is %r, not %r"
                                    % (field, twin[field], report[field]))
            if [e["verdict"] for e in twin["trace"]] != [e["verdict"] for e in report["trace"]]:
                problems.append("through four carriers the verdicts differ")
            continue
        got = _got(report, judgment, key, want)
        if got != want:
            problems.append("%s: got %r, want %r" % (key, got, want))
    return problems


def evaluate(scenario: dict) -> dict:
    checks = []
    for check in scenario["checks"]:
        events = [e for e in scenario["events"]
                  if e.get("seq", 0) <= check.get("upto_seq", 10 ** 9)]
        judgment = cl.judge(events, check["now"], policy())
        report = judgment["items"].get(synthetic.WORK_ITEM)
        problems = []
        if report is None:
            problems.append("the work item is missing from the judgment")
        else:
            problems += expect_problems(scenario, report, judgment, check["expect"])
        for work_item, want in scenario.get("other", {}).items():
            other = judgment["items"].get(work_item)
            if other is None:
                problems.append("%s is missing from the judgment" % work_item)
                continue
            for key, value in want.items():
                got = _got(other, judgment, key, value)
                if got != value:
                    problems.append("%s %s: got %r, want %r" % (work_item, key, got, value))
        want_ignored = scenario.get("ignored")
        if want_ignored is not None:
            got_ignored = [sorted(r["reasons"]) for r in judgment["ignored"]]
            if got_ignored != want_ignored:
                problems.append("ignored: got %r, want %r" % (got_ignored, want_ignored))
        checks.append({"now": check["now"], "upto_seq": check.get("upto_seq"),
                       "ok": not problems, "problems": problems})
    return {"name": scenario["name"], "why": scenario["why"], "events": len(scenario["events"]),
            "checks": checks, "ok": all(c["ok"] for c in checks)}


def run_scenarios() -> dict:
    scenarios = [evaluate(s) for s in synthetic.SCENARIOS]
    return {
        "schema": "harness.rec07.scenarios/v1",
        "policy": policy().as_dict(),
        "total": len(scenarios),
        "passed": sum(1 for s in scenarios if s["ok"]),
        "failed": sorted(s["name"] for s in scenarios if not s["ok"]),
        "scenarios": scenarios,
    }


# --- the real history ------------------------------------------------------------------------

def _hours(a: str, b: str) -> float:
    return round((cl.parse_time(a) - cl.parse_time(b)).total_seconds() / 3600.0, 4)


def _pr_state_at(pull: dict, moment: str) -> str | None:
    if pull["created_at"] > moment:
        return None
    if pull["merged_at"] and pull["merged_at"] <= moment:
        return "merged"
    if pull["closed_at"] and pull["closed_at"] <= moment:
        return "closed"
    return "open"


def real_mode(mode: str) -> dict:
    built = ha.build(mode)
    events = [e for work_item in sorted(built) for e in built[work_item]["events"]]
    now = load_protocol()["observation_time"]
    judgment = cl.judge(events, now, policy())
    reclaims, competing = [], []
    for work_item in sorted(built):
        report = judgment["items"][work_item]
        by_event = {entry["event"]: entry for entry in report["trace"]}
        claims = built[work_item]["claims"]
        for index, claim in enumerate(claims):
            if index == 0:
                continue
            entry = by_event["gh-comment-%d#claim" % claim["comment_id"]]
            effective = entry.get("resolved_at")
            if effective is None and entry["verdict"] in ("accepted", "incomplete"):
                effective = entry["at"]
            row = {
                "work_item": work_item, "comment_id": claim["comment_id"], "at": claim["at"],
                "run_named": bool(claim["run"]),
                "gap_hours": _hours(claim["at"], claims[index - 1]["at"]),
                "verdict": entry["verdict"], "reasons": entry["reasons"],
                "settled_at": effective,
                "wait_hours": _hours(effective, claim["at"]) if effective else None,
            }
            (reclaims if claim["reclaim"] else competing).append(row)
    states: dict[str, list[str]] = {}
    for work_item, report in judgment["items"].items():
        states.setdefault(report["state"], []).append(work_item)
    return {
        "mode": mode,
        "states_at_observation": {state: sorted(items) for state, items in sorted(states.items())},
        "reclaims": reclaims,
        "competing_claims": competing,
        "summary": {"reclaims": _summary(reclaims), "competing_claims": _summary(competing)},
        "warnings": judgment["warnings"],
        "ignored": judgment["ignored"],
    }


def _summary(rows: list[dict]) -> dict:
    """How the claims of one kind came out: effective at once, effective after waiting, or
    refused; a refused claim may have been refused at once or after waiting."""
    waited = sorted(r["wait_hours"] for r in rows if r["wait_hours"])
    verdicts: dict[str, int] = {}
    for row in rows:
        verdicts[row["verdict"]] = verdicts.get(row["verdict"], 0) + 1
    effective = [r for r in rows if r["verdict"] != "refused"]
    return {
        "claims": len(rows),
        "verdicts": dict(sorted(verdicts.items())),
        "effective_at_once": sum(1 for r in effective if r["wait_hours"] == 0),
        "effective_after_waiting": sum(1 for r in effective if r["wait_hours"]),
        "refused": len(rows) - len(effective),
        "median_wait_hours": waited[len(waited) // 2] if waited else None,
        "max_wait_hours": waited[-1] if waited else None,
    }


def real_findings() -> dict:
    built = ha.build("comments_only")
    pulls = ha.load_jsonl("pulls.jsonl")
    contradicted, branch_work, duplicate_reclaims = [], [], []
    for work_item in sorted(built):
        claims = built[work_item]["claims"]
        item_pulls = [p for p in pulls if p["work_item"] == work_item]
        for index, claim in enumerate(claims):
            if claim["gone"]:
                present = [{"pr": p["pr"], "state": _pr_state_at(p, claim["at"])}
                           for p in item_pulls if _pr_state_at(p, claim["at"]) in ("open", "merged")]
                if present:
                    contradicted.append({"work_item": work_item, "comment_id": claim["comment_id"],
                                         "at": claim["at"], "pull_requests": present})
            if claim["branch_has_work"]:
                on_branch = [p["pr"] for p in item_pulls if p["head"] == claim["branch"]
                             and p["created_at"] <= claim["at"]]
                branch_work.append({"work_item": work_item, "comment_id": claim["comment_id"],
                                    "at": claim["at"], "branch": claim["branch"],
                                    "pull_requests_open_at_that_time": on_branch})
        reclaims = [c for c in claims if c["reclaim"]]
        if len(reclaims) > 1:
            duplicate_reclaims.append({
                "work_item": work_item,
                "comment_ids": [c["comment_id"] for c in reclaims],
                "minutes_apart": round(_hours(reclaims[-1]["at"], reclaims[0]["at"]) * 60, 1),
            })
    return {
        "gone_statements_contradicted_by_the_stream": contradicted,
        "branch_work_with_no_pull_request": branch_work,
        "items_reclaimed_twice_within_minutes": duplicate_reclaims,
    }


def real_counts() -> dict:
    built = ha.build("comments_only")
    claims = [c for w in built for c in built[w]["claims"]]
    events = [e for w in built for e in built[w]["events"]]
    return {
        "work_items": len(built),
        "claim_comments": len(claims),
        "events": len(events),
        "claims_naming_a_run": sum(1 for c in claims if c["run"]),
        "claims_naming_a_branch": sum(1 for c in claims if c["branch"]),
        "claims_naming_an_executor": 0,
        "claims_naming_a_generation": 0,
        "claims_naming_a_timeout": 0,
        "items_with_more_than_one_claim": sum(1 for w in built if len(built[w]["claims"]) > 1),
        "reclaim_comments": sum(1 for c in claims if c["reclaim"]),
        "items_with_pull_requests": len({p["work_item"] for p in ha.load_jsonl("pulls.jsonl")}),
    }


def run_real() -> dict:
    return {
        "schema": "harness.rec07.real-replay/v1",
        "provenance": {
            "events": "real: comments and pull requests of one public repository, desensitized, "
                      "read by history_adapter.py",
            "host_checks": "annotated: the 'gone' sentences were written after a look outside the "
                           "comments; only the host_checks mode promotes them",
            "counterexamples": "synthetic: experiments/rec-07/synthetic.py, never part of the "
                               "real history",
        },
        "observation_time": load_protocol()["observation_time"],
        "policy": policy().as_dict(),
        "counts": real_counts(),
        "findings": real_findings(),
        "modes": {mode: real_mode(mode) for mode in ha.MODES},
    }


# --- determinism -----------------------------------------------------------------------------

def real_events() -> list[dict]:
    built = ha.build("comments_only")
    return [e for work_item in sorted(built) for e in built[work_item]["events"]]


def digest() -> str:
    """One number for the judge's whole answer over the real history, at the observation time."""
    judgment = cl.judge(real_events(), load_protocol()["observation_time"], policy())
    return hashlib.sha256(cl.dumps(judgment).encode("utf-8")).hexdigest()


def digest_in_a_clean_process() -> str:
    """The same number from another process: another directory, another hash seed, another
    order of the events."""
    script = (
        "import sys; sys.path.insert(0, sys.argv[1]); import replay, claim_lease as cl; "
        "events = replay.real_events(); events.reverse(); "
        "print(replay.digest_of(events))")
    env = {k: v for k, v in os.environ.items() if k not in ("PYTHONHASHSEED", "PYTHONPATH")}
    env["PYTHONHASHSEED"] = "12345"
    out = subprocess.run([sys.executable, "-B", "-c", script, HERE], cwd=os.path.dirname(HERE),
                         env=env, capture_output=True, text=True, check=True)
    return out.stdout.strip().splitlines()[-1]


def digest_of(events: list[dict]) -> str:
    judgment = cl.judge(events, load_protocol()["observation_time"], policy())
    return hashlib.sha256(cl.dumps(judgment).encode("utf-8")).hexdigest()


def run_decision(scenarios: dict, real: dict, determinism: dict) -> dict:
    protocol = load_protocol()
    return {
        "schema": "harness.rec07.decision/v1",
        "issue": protocol["issue"],
        "protocol_sha256": sha256_file(os.path.join(HERE, "protocol.json")),
        "policy": policy().as_dict(),
        "observation_time": protocol["observation_time"],
        "scenarios": {"total": scenarios["total"], "passed": scenarios["passed"],
                      "failed": scenarios["failed"]},
        "real": {
            "counts": real["counts"],
            "comments_only": real["modes"]["comments_only"]["summary"],
            "host_checks": real["modes"]["host_checks"]["summary"],
            "states_at_observation": real["modes"]["comments_only"]["states_at_observation"],
            "findings": {k: len(v) for k, v in real["findings"].items()},
        },
        "determinism": determinism,
        "conclusion": protocol["conclusion"],
    }


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--out", default=RESULTS, help="where the results are written")
    args = parser.parse_args()
    os.makedirs(args.out, exist_ok=True)
    scenarios = run_scenarios()
    real = run_real()
    here = digest()
    there = digest_in_a_clean_process()
    determinism = {"digest": here, "digest_in_a_clean_process": there, "same": here == there}
    decision = run_decision(scenarios, real, determinism)
    for name, value in (("scenarios", scenarios), ("real-replay", real), ("decision", decision)):
        with open(os.path.join(args.out, name + ".json"), "w", encoding="utf-8") as handle:
            handle.write(cl.dumps(value))
    for scenario in scenarios["scenarios"]:
        for check in scenario["checks"]:
            if not check["ok"]:
                print("not ok - %s @ %s: %s" % (scenario["name"], check["now"],
                                                "; ".join(check["problems"])))
    counts = real["counts"]
    print("ok - scenarios=%d/%d" % (scenarios["passed"], scenarios["total"]))
    print("ok - real work_items=%d claims=%d naming_a_run=%d naming_a_generation=%d"
          % (counts["work_items"], counts["claim_comments"], counts["claims_naming_a_run"],
             counts["claims_naming_a_generation"]))
    for mode in ha.MODES:
        s = real["modes"][mode]["summary"]["reclaims"]
        print("ok - %s reclaims=%d effective_at_once=%d effective_after_waiting=%d refused=%d"
              % (mode, s["claims"], s["effective_at_once"], s["effective_after_waiting"],
                 s["refused"]))
    print("ok - determinism digest=%s same=%s" % (here[:16], determinism["same"]))
    return 0 if (scenarios["passed"] == scenarios["total"] and determinism["same"]) else 1


if __name__ == "__main__":
    raise SystemExit(main())

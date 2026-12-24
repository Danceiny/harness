"""IDV x ATT: one failed delivery verification is one human decision until a NEW check passes.

Reads experiments/idv (never writes there) and speaks ATT-01's protocol:
  fail / insufficient  -> one `needs_human` item; the same or a smaller problem is not a new
                          reminder, a problem that grows or comes back is
  pass                 -> `resolved`, but only for the same contract and manifest, and only when
                          every check that had failed was observed again after it failed

It takes a claim and evaluates it itself. It does not take a ready-made report, because
`pilot.recheck_only()` compares bare values and cannot see that a quote is an old one.
Nothing is sent: `step` prints the reminders that would have been delivered.

  python3 -B idv_bridge.py step --state S --claim C --manifest M --now SECONDS --clock MINUTES
"""
from __future__ import annotations

import argparse
import json
from pathlib import Path
import sys

import scheduler
from scheduler import decisions

sys.dont_write_bytecode = True
IDV = Path(__file__).resolve().parent.parent / "idv"
sys.path.insert(0, str(IDV))
sys.path.insert(0, str(IDV / "verifier"))

import pilot  # noqa: E402
from report import render  # noqa: E402


def observed_at(claim, now):
    """Check -> when it was last observed, never later than now."""
    rows = claim.get("observations") if isinstance(claim, dict) else None
    seen = {}
    for row in rows if isinstance(rows, list) else []:
        if isinstance(row, dict) and row.get("id") in pilot.ORDER and type(row.get("at")) is int:
            seen[row["id"]] = max(seen.get(row["id"], 0), min(row["at"], now))
    return seen


def poll(state, claim, contract, manifest, now, clock, deadline=None, active_harm=False):
    """(report, ATT-01 events) for one look at one delivery. Pure."""
    if contract is None:
        return {"result": "unevaluated"}, []
    pins = (pilot.digest(contract), pilot.digest(manifest))
    report = pilot.evaluate(claim, contract, pins, now, manifest=manifest)
    key = dict(task=contract["task"], kind="verification", scope="idv/" + contract["environment"],
               request="delivery:" + contract["task"])
    row = next((item for item in state["pending"]
                if all(item[field] == key[field] for field in key)), None)
    seen = observed_at(claim, now)
    same_target = row is not None and row["pins"] == list(pins)

    if report["result"] == "pass":
        renewed = same_target and all(seen[check] > row["failed_at"][check]
                                      for check in row["recheck"])
        return report, [dict(key, revision=row["revision"], action="resolved")] if renewed else []

    recheck = report["recheck"]
    known = same_target and set(recheck) <= set(row["recheck"])
    if known:
        revision, arrived = row["revision"], row["at"]
    else:
        used = [token[4] for token in state["notified"] if token[:4] == list(key.values())]
        revision = max(used + [row["revision"] if row else 0]) + 1
        arrived = clock
    before = row["failed_at"] if known else {}
    checks = report.get("checks") or {}

    def failed(check):
        """The time a new observation has to beat: that of the observation that failed, or `now`
        when there was none to trust (missing, stale, unbound, behind a failed dependency)."""
        usable = (checks.get(check) or {}).get("reason") in ("mismatch", "incompatible")
        return max(seen[check] if usable else now, before.get(check, 0))

    item = dict(
        key, revision=revision, action="needs_human", at=arrived, active_harm=active_harm,
        deadline=deadline, reversible=True, owner="human",
        delay_cost="delivery %s is not accepted: %s" % (contract["task"], report["result"]),
        recommendation="check the deployment, then observe again: " + ", ".join(recheck),
        evidence=", ".join("%s=%s" % (check, (checks.get(check) or {}).get("evidence") or "none")
                           for check in recheck),
        summary_zh=render(report), pins=list(pins), recheck=recheck,
        failed_at={check: failed(check) for check in recheck})
    if row == item:
        return report, []
    if known:   # same decision, fresher facts: replace the row, keep its revision and its receipt
        return report, [dict(key, revision=revision, action="resolved"), item]
    return report, [item]


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = parser.add_subparsers(dest="command", required=True)
    step = sub.add_parser("step", help="one poll in a process of its own")
    step.add_argument("--state", required=True)
    step.add_argument("--claim", required=True)
    step.add_argument("--manifest", required=True)
    step.add_argument("--now", required=True, type=int, help="IDV clock, seconds")
    step.add_argument("--clock", required=True, type=int, help="scheduler clock, minutes")
    step.add_argument("--policy-file")
    args = parser.parse_args(argv)
    try:
        claim, manifest = (json.loads(Path(path).read_text(encoding="utf-8"))
                           for path in (args.claim, args.manifest))
        policy, config = scheduler.load_policy(args.policy_file) if args.policy_file \
            else (scheduler.DEFAULT_POLICY, None)
        state = decisions.load_state(args.state)
        report, events = poll(state, claim, pilot.CONTRACT, manifest, args.now, args.clock)
        decisions.save_state(args.state, scheduler.ingest(state, events, args.clock))
        notices = scheduler.plan(decisions.queue_rows(state), args.clock, policy, config)
        print(json.dumps({"result": report["result"], "recheck": report.get("recheck", []),
                          "reminders": [[item["request"], item["revision"]]
                                        for notice in notices for item in notice["items"]],
                          "pending": [[item["request"], item["revision"], item["recheck"]]
                                      for item in state["pending"]]}))
        sys.stdout.flush()   # a crash from here on repeats a reminder; it never loses one
        decisions.save_state(args.state, decisions.apply_events(state, scheduler.receipts(notices)))
        return 0
    except (ValueError, OSError) as error:
        print("error: %s" % error, file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main())

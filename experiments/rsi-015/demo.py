#!/usr/bin/env python3
"""RSI-015 (#90) demo: three schedulings on isolated data, before any reserve or paid call.

Scheduling 1  A (ranked first) is deferred by the #86 timing decision (`wait`); B (the
              exploration slot) starts: reserved and settled in the real economics ledger.
Scheduling 2  same clock, no new evidence: B is not redone and A is not reserved; scheduling
              ends normally and reports the next review time, the trigger signal and the owner.
Scheduling 3  A receives relevant evidence and passes re-review (RSI-014 trigger_met): A starts
              exactly once; a repeated trigger starts nothing.

Real: the local `harness` binary (evolve queue, evolve queue --timing, economics round/reserve/
settle/reconcile), the RSI-014 clock/engine, the policy selection.
Simulated: proposal token usage (fixture-declared, no model is called); no reverify/adopt is
run by this scheduling demo, so effective deliveries stay 0 (measured from the ledger).

Usage: python3 experiments/rsi-015/demo.py [--out DIR] [--binary PATH] [--samples DIR]
Writes results/summary.json and per-scheduling state, ledger reconcile snapshots and samples.
"""
from __future__ import annotations

import argparse
import json
import os
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO = HERE.parent.parent
SAMPLES = HERE / "samples"
RESULTS = HERE / "results"
sys.path.insert(0, str(HERE))

import policy  # noqa: E402

# Ends what hangs, and says nothing else: how long a program takes is the machine's business.
HANG_SECONDS = 1800


def load(path):
    return json.loads(Path(path).read_text(encoding="utf-8"))


def write_json(path, value):
    path = Path(path)
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(value, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")


def run(argv, env, cwd=None, timeout=HANG_SECONDS):
    proc = subprocess.run([str(a) for a in argv], cwd=str(cwd) if cwd else None, env=env,
                          capture_output=True, text=True, timeout=timeout)
    return proc.returncode, proc.stdout, proc.stderr


def seed_home(home, samples, task_root):
    """An isolated HARNESS_HOME with a journal fixture that folds into two real queue entries."""
    eng = home / "engineers" / "default"
    (eng / "tasks" / "T-20261222-a").mkdir(parents=True, exist_ok=True)
    (eng / "journal").mkdir(parents=True, exist_ok=True)
    (eng / "engineer.toml").write_text('[engineer]\nid = "rsi-015-demo"\n', encoding="utf-8")
    (home / "machine.toml").write_text('default = "default"\n', encoding="utf-8")
    task = load(samples / "task.json")
    task["root"] = str(task_root)
    (eng / "tasks" / "T-20261222-a" / "task.json").write_text(json.dumps(task, indent=2), encoding="utf-8")
    shutil.copyfile(samples / "journal-2026-12.jsonl", eng / "journal" / "2026-12.jsonl")


class Harness:
    def __init__(self, binary, home, user_home, now):
        self.binary = str(binary)
        self.home = home
        self.user_home = user_home
        self.env = dict(os.environ)
        self.env.update({"HOME": str(user_home), "HARNESS_HOME": str(home), "HARNESS_NOW": now})
        self.env.pop("HARNESS_SESSION", None)

    def at(self, now):
        self.env["HARNESS_NOW"] = now
        return self

    def call(self, *args):
        code, out, err = run([self.binary, *args], self.env, cwd=self.home.parent)
        return code, out, err

    def json_call(self, *args):
        code, out, err = self.call(*args)
        try:
            return code, json.loads(out), err
        except ValueError:
            return code, None, err or out


def reconcile_snapshot(harness, econ_round):
    code, doc, err = harness.json_call("economics", "reconcile", "--round", econ_round, "--json")
    if code != 0 or not isinstance(doc, dict):
        return {"error": err.strip() or f"exit {code}"}
    rsi = next((s for s in doc.get("sessions") or [] if s.get("session") == "rsi"), {})
    return {
        "capped": doc.get("capped"),
        "token_cap": doc.get("token_cap"),
        "cost_ceiling_micro": doc.get("cost_ceiling_micro"),
        "committed_tokens": doc.get("committed_tokens"),
        "committed_cost_micro": doc.get("committed_cost_micro"),
        "held_tokens": doc.get("held_tokens"),
        "held_cost_micro": doc.get("held_cost_micro"),
        "rsi_share_tokens": rsi.get("token_cap"),
        "rsi_share_cost_micro": rsi.get("cost_ceiling_micro"),
        "rsi_committed_tokens": rsi.get("committed_tokens"),
        "rsi_committed_cost_micro": rsi.get("committed_cost_micro"),
        "sessions": [
            {"session": s.get("session"), "token_cap": s.get("token_cap"),
             "cost_ceiling_micro": s.get("cost_ceiling_micro"),
             "committed_tokens": s.get("committed_tokens"),
             "committed_cost_micro": s.get("committed_cost_micro")}
            for s in (doc.get("sessions") or [])
        ],
        "settled_calls": doc.get("settled_calls"),
        "reserved_calls": doc.get("reserved_calls"),
        "effective_deliveries": doc.get("effective_deliveries"),
        "calls": [
            {"call_id": c.get("call_id"), "candidate": c.get("candidate"), "status": c.get("status"),
             "tokens": c.get("tokens"), "cost_micro": c.get("cost_micro"),
             "event_id": c.get("event_id")}
            for c in (doc.get("calls") or [])
        ],
        "dedupe": doc.get("dedupe"),
    }


def main(argv=None):
    parser = argparse.ArgumentParser(description="RSI-015 three-scheduling demo")
    parser.add_argument("--out", default=str(RESULTS))
    parser.add_argument("--samples", default=str(SAMPLES))
    parser.add_argument("--binary", default=os.environ.get("HARNESS_BIN") or str(REPO / "target" / "debug" / "harness"))
    args = parser.parse_args(argv)
    binary = Path(args.binary)
    if not binary.is_file():
        print(f"harness binary not found at {binary}; build it with cargo build --locked --bin harness", file=sys.stderr)
        return 1
    out = Path(args.out)
    samples = Path(args.samples)
    timing_s1 = load(samples / "timing.json")
    timing_s3 = load(samples / "timing-s3.json")
    mapping = load(samples / "mapping.json")
    events = load(samples / "events.json")
    protocol = load(samples / "protocol.json")
    econ_round = protocol["economics_round"]
    model = protocol["model"]
    run_tokens = int(protocol["candidate_reserve_tokens"])
    run_usage = protocol["candidate_usage"]

    scratch = Path(tempfile.mkdtemp(prefix="rsi015-demo-"))
    warnings = []
    try:
        home = scratch / "harness"
        user_home = scratch / "user"
        user_home.mkdir(parents=True)
        seed_home(home, samples, REPO)
        kern = Harness(binary, home, user_home, protocol["now_s1"])

        # Persist the queue layout (2 slots, 50% exploration -> 1 ranked + 1 exploration pick),
        # then read the real queue once to confirm the two ids the mapping names.
        code, out_q, err_q = kern.call("evolve", "queue", "--slots", "2", "--explore", "50")
        if code != 0:
            raise SystemExit(f"evolve queue --slots failed: {err_q.strip()}")
        code, plain, err_q = kern.json_call("evolve", "queue", "--json")
        if code != 0 or not isinstance(plain, dict):
            raise SystemExit(f"evolve queue --json failed: {err_q.strip()}")
        ranked_ids = [e["id"] for e in plain.get("ranked") or []]
        exploration_ids = [e["id"] for e in plain.get("exploration") or []]
        mapped = {c["queue_id"] for c in mapping["candidates"]}
        if set(ranked_ids) | set(exploration_ids) != mapped:
            raise SystemExit(
                f"queue layout does not match the mapping: ranked={ranked_ids} exploration={exploration_ids} mapped={sorted(mapped)}"
            )

        # Create the real capped economics round once (absolute token and cost caps).
        code, budget, err = kern.at(protocol["now_s1"]).json_call(
            "economics", "round", "--id", econ_round,
            "--tokens", str(protocol["round_tokens"]), "--cost", str(protocol["round_cost_usd"]), "--json",
        )
        if code != 0 or not isinstance(budget, dict):
            raise SystemExit(f"economics round failed: {err.strip()}")
        if budget.get("capped") is not True:
            raise SystemExit("the demo needs an absolutely capped round")

        deferrals_path = out / "state" / "deferrals.json"
        started_path = out / "state" / "started.json"
        write_json(deferrals_path, policy.empty_deferral_state())
        write_json(started_path, {"schema": "harness.rsi015.started/v1", "started": {}})

        state_doc = policy.load_deferral_state(str(deferrals_path))
        started = {}
        events_all = events["events"]
        schedulings = []

        def read_queue(timing):
            # `evolve queue --timing FILE --json` is read-only; the settings from `--slots` are
            # in force and no summary flags are mixed with --timing.
            tpath = scratch / f"timing-{timing['as_of'].replace(':', '').replace('-', '')}.json"
            write_json(tpath, timing)
            c, q, e = kern.at(timing["as_of"]).json_call("evolve", "queue", "--timing", str(tpath), "--json")
            if c != 0 or not isinstance(q, dict):
                raise SystemExit(f"evolve queue --timing failed: {e.strip()}")
            return q

        def run_scheduling(name, now, timing, *, settle_usage=None):
            queue_doc = read_queue(timing)
            reconcile = reconcile_snapshot(kern.at(now), econ_round)
            pause = {"paused": False}
            parent = {"parent": "rsi-015-prior", "match": True, "parent_next_hypothesis": protocol["hypothesis"]}
            decision = policy.select(
                queue_doc, "", mapping, policy.validate_mapping(mapping), {}, reconcile, pause, parent,
                started, state_doc, events_all, now, model=model,
                # Only the cases this --timing file declares count as #86 decisions; a default the
                # binary synthesized for an undecided queue entry is refused, not read as evidence.
                timing_cases=policy.explicit_case_ids(timing),
            )
            policy.save_deferral_state(str(deferrals_path), state_doc)
            row = {
                "scheduling": name,
                "at": now,
                "decision_outcome": decision["outcome"],
                "outcome_detail": decision.get("detail", ""),
                "selected": None,
                "skipped": [
                    {"candidate_id": s.get("candidate_id"), "queue_id": s.get("queue_id"),
                     "slot": s.get("slot"), "decision": s.get("decision"), "reason": s.get("reason"),
                     "detail": s.get("detail", ""),
                     "next_review": s.get("next_review")}
                    for s in decision.get("skipped", [])
                ],
                "next_review": decision.get("next_review"),
                "timing_decisions": [
                    {k: r.get(k) for k in ("id", "decision", "reason", "authorization", "signal")}
                    for r in ((queue_doc.get("timing") or {}).get("decisions") or [])
                ],
                "reconcile_before": reconcile,
                "reservations": [],
                "settlements": [],
                "effective_deliveries": [],
                "human_minutes": {"measured": 0.0, "source": "no operator action required for this scheduling (automated)"},
                "simulated_usage": [],
                "measured_usage": {"tokens": 0, "cost_micro": 0, "source": "real economics ledger (settled calls)"},
                "next_step": {},
            }
            if decision["outcome"] == "selected":
                chosen = decision["selected"]
                plan = chosen["plan"]
                call_id = f"{name}:candidate"
                code, reserve, err = kern.at(now).json_call(
                    "economics", "reserve", "--round", econ_round, "--session", "rsi", "--call", call_id,
                    "--run", name, "--candidate", chosen["candidate_id"], "--model", model,
                    "--tokens", str(plan["reserve_tokens"]), "--json",
                )
                if code != 0 or not isinstance(reserve, dict) or not reserve.get("ok"):
                    raise SystemExit(f"economics reserve failed: {json.dumps(reserve) if reserve else err}")
                row["reservations"].append({
                    "call_id": call_id, "candidate": chosen["candidate_id"], "tokens": plan["reserve_tokens"],
                    "estimate_cost_micro": (reserve.get("reservation") or {}).get("estimate_cost_micro"),
                    "reservation": (reserve.get("reservation") or {}).get("reservation"),
                    "real": True,
                })
                usage = settle_usage or run_usage
                code, settle, err = kern.at(now).json_call(
                    "economics", "settle", "--round", econ_round, "--session", "rsi", "--call", call_id,
                    "--input", str(usage["input"]), "--output", str(usage["output"]),
                    "--cache-read", str(usage.get("cache_read", 0)), "--cache-write", str(usage.get("cache_write", 0)),
                    "--event-id", f"{name}:candidate:settle", "--json",
                )
                if code != 0 or not isinstance(settle, dict) or not settle.get("ok"):
                    raise SystemExit(f"economics settle failed: {json.dumps(settle) if settle else err}")
                settlement = settle.get("settlement") or {}
                row["settlements"].append({
                    "call_id": call_id, "reason": settle.get("reason"),
                    "usage": settlement.get("usage"), "cost_micro": settlement.get("cost_micro"),
                    "cost_kind": settlement.get("cost_kind"), "event_id": settlement.get("event_id"),
                    "real": True,
                })
                row["simulated_usage"].append({
                    "step": "candidate", "candidate_id": chosen["candidate_id"],
                    "provenance": "simulated-fixture-declared",
                    "usage": usage,
                    "note": "no model is called; the proposal usage is fixture-declared (as in RSI-005)",
                })
                row["measured_usage"] = {
                    "tokens": int((settlement.get("usage") or {}).get("input", 0)) + int((settlement.get("usage") or {}).get("output", 0)),
                    "cost_micro": settlement.get("cost_micro") or 0,
                    "source": "real economics ledger (reserved + settled call)",
                }
                nt = plan.get("next_hypothesis")
                row["selected"] = {
                    "candidate_id": chosen["candidate_id"],
                    "queue_id": chosen.get("queue_id"),
                    "slot": chosen.get("slot"),
                    "decision": chosen.get("decision"),
                    "reason": chosen.get("reason"),
                    "via": chosen.get("via"),
                    "reservation": row["reservations"][-1],
                    "settlement": row["settlements"][-1],
                }
                row["next_step"] = {
                    "action": "candidate started; this scheduling demo does not run compare/reverify/adopt (adoption, merge and authorization stay in the original flow)",
                    "hypothesis": protocol["hypothesis"],
                    "next_hypothesis": nt,
                }
                started[chosen["candidate_id"]] = {"round_id": name, "status": "started", "at": now}
                write_json(started_path, {"schema": "harness.rsi015.started/v1", "started": started})
            else:
                if row["next_review"]:
                    nr = row["next_review"]
                    row["next_step"] = {
                        "action": "wait until next review; no worker, no reserve, no experiment slot consumed",
                        "next_review_at": nr.get("at"),
                        "trigger_signal": nr.get("signal"),
                        "owner": nr.get("owner"),
                        "fallback": nr.get("fallback"),
                        "fallback_executor": nr.get("fallback_executor"),
                        "candidate_id": nr.get("candidate_id"),
                    }
                else:
                    row["next_step"] = {"action": "nothing dispatched this scheduling", "detail": decision.get("detail", "")}
            row["reconcile_after"] = reconcile_snapshot(kern.at(now), econ_round)
            write_json(out / "state" / f"{name}.json", {
                "scheduling": name, "at": now, "decision": decision,
                "deferral_state": state_doc,
                "started": started,
            })
            write_json(out / "state" / f"{name}.reconcile.json", row["reconcile_after"])
            schedulings.append(row)
            return row

        s1 = run_scheduling("s1", protocol["now_s1"], timing_s1)
        s2 = run_scheduling("s2", protocol["now_s2"], timing_s1)
        s3 = run_scheduling("s3", protocol["now_s3"], timing_s3)
        s4 = run_scheduling("s4", protocol["now_s4"], timing_s3)

        summary = {
            "schema": "harness.rsi015.demo/v1",
            "provenance": {
                "real": ["evolve queue --timing (real binary, isolated HARNESS_HOME)",
                         "economics round/reserve/settle/reconcile (real binary, real ledger files)",
                         "RSI-014 deferral clock/engine (experiments/rsi-014)",
                         "policy selection (experiments/rsi-015/policy.py)"],
                "simulated": ["candidate proposal token usage is fixture-declared (no model call)",
                              "no rsi compare / rsi reverify is run by this scheduling demo",
                              "effective deliveries reflect only what the ledger was told (see effective_deliveries)"],
            },
            "protocol": protocol,
            "schedulings": schedulings,
            "effective_deliveries_note": "no candidate was reverified by this scheduling demo, so the ledger holds 0 effective deliveries; a started candidate is reported under selected, not as a qualified delivery",
            "human_minutes_total": {
                "measured": 0.0,
                "source": "no operator action required for this scheduling demo (automated); review minutes are recorded on the deferral clock records in #88 terms, not claimed as human time here",
            },
            "checks": {
                "s1_a_deferred_b_starts": (
                    s1["decision_outcome"] == "selected"
                    and s1["selected"]["candidate_id"] == protocol["candidate_b"]
                    and s1["selected"]["slot"] == "exploration"
                    and any(s["candidate_id"] == protocol["candidate_a"] and s["reason"] == "wait" for s in s1["skipped"])
                    and len(s1["reconcile_after"]["calls"]) == 1
                    and s1["reconcile_after"]["calls"][0]["candidate"] == protocol["candidate_b"]
                    and s1["reconcile_after"]["calls"][0]["status"] == "settled"
                    and s1["reconcile_before"]["committed_tokens"] == 0
                    and s1["reconcile_after"]["committed_tokens"] == run_usage["input"] + run_usage["output"]
                ),
                "s2_no_new_evidence_b_not_redone_a_not_reserved": (
                    s2["decision_outcome"] != "selected"
                    and s2["reconcile_after"]["committed_tokens"] == s2["reconcile_before"]["committed_tokens"]
                    and s2["reconcile_after"]["committed_cost_micro"] == s2["reconcile_before"]["committed_cost_micro"]
                    and s2["reconcile_after"]["held_tokens"] == 0
                    and s2["next_review"] is not None
                    and s2["next_review"]["at"] == protocol["next_review_at"]
                    and s2["next_review"]["signal"] == protocol["trigger_signal"]
                    and s2["next_review"]["owner"] == protocol["owner"]
                    and not s2["reservations"]
                    and {x["candidate_id"]: x["reason"] for x in s2["skipped"]} == {
                        protocol["candidate_a"]: "wait", protocol["candidate_b"]: "already_started"}
                ),
                "s3_a_review_passed_a_starts_exactly_once": (
                    s3["decision_outcome"] == "selected"
                    and s3["selected"]["candidate_id"] == protocol["candidate_a"]
                    and s3["selected"]["via"] == "re_review"
                    and s3["reconcile_before"]["committed_tokens"] == s1["reconcile_after"]["committed_tokens"]
                    and s3["reconcile_after"]["committed_tokens"]
                    == s1["reconcile_after"]["committed_tokens"] + run_usage["input"] + run_usage["output"]
                ),
                "s4_duplicate_trigger_starts_nothing": (
                    s4["decision_outcome"] != "selected"
                    and s4["reconcile_after"]["committed_tokens"] == s3["reconcile_after"]["committed_tokens"]
                    and not s4["reservations"]
                ),
            },
            "caveats": warnings,
        }
        ok = all(summary["checks"].values())
        summary["all_ok"] = ok
        write_json(out / "summary.json", summary)
        print(
            "ok - s1 deferred_a=%s started=%s reserved_tokens=%d"
            % (protocol["candidate_a"], s1["selected"]["candidate_id"], s1["reconcile_after"]["committed_tokens"])
        )
        print(
            "ok - s2 outcome=%s next_review=%s owner=%s signal=%s committed_tokens=%d"
            % (s2["decision_outcome"], (s2["next_review"] or {}).get("at"), (s2["next_review"] or {}).get("owner"),
               (s2["next_review"] or {}).get("signal"), s2["reconcile_after"]["committed_tokens"])
        )
        print(
            "ok - s3 started=%s via=%s committed_tokens=%d"
            % (s3["selected"]["candidate_id"], s3["selected"]["via"], s3["reconcile_after"]["committed_tokens"])
        )
        print(
            "ok - s4 outcome=%s committed_tokens=%d"
            % (s4["decision_outcome"], s4["reconcile_after"]["committed_tokens"])
        )
        print(
            "rsi015-demo-ok all_ok=%s schedulings=%d committed_tokens=%d effective_deliveries=%s"
            % (str(ok).lower(), len(schedulings), s4["reconcile_after"]["committed_tokens"],
               s4["reconcile_after"]["effective_deliveries"])
        )
        return 0 if ok else 1
    finally:
        shutil.rmtree(scratch, ignore_errors=True)


if __name__ == "__main__":
    sys.exit(main())

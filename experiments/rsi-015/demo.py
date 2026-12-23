#!/usr/bin/env python3
"""RSI-015 (#90) three-schedule demonstration on the real harness binary.

Three isolated schedules against one scratch HARNESS_HOME (sample queue home copied from
samples/home) with a fixed clock; the timing policy in experiments/rsi-005/loop.py is enabled.

  schedule 1 (2026-12-23T00:00:00Z): A is deferred, B starts (with a simulated crash after the
              reservation, resumed once); a duplicate trigger of B changes nothing.
  schedule 2 (2026-12-23T12:00:00Z): no new evidence: B is not repeated (duplicate trigger) and
              no reservation is made for A (it is still deferred).
  schedule 3 (2026-12-24T00:30:00Z): A's relevant evidence arrived and the review met the trigger:
              A starts once, completes, and a duplicate trigger changes nothing.
  pilot      (2026-12-23T00:00:00Z): the registered small experiment runs once, retries once,
              stops at its answer; every attempt settles its own usage.

Writes a sanitized report (harness.rsi015.report/v1) to --out (default results/report.json) and
prints `ok - ...` lines plus a summary. No network, no model calls, never the real ~/.harness.
Simulated usage (fixture-declared proposal and pilot usage, fake compare agent) is reported
separately from measured ledger numbers.

CLI: python3 experiments/rsi-015/demo.py [--out PATH] [--keep] [--binary PATH]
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
LOOP = REPO / "experiments" / "rsi-005" / "loop.py"

SCHEDULES = [
    {
        "schedule": 1,
        "at": "2026-12-23T00:00:00Z",
        "timing": "timing-schedule1.json",
        "world": "world-schedule1.json",
        "comment": "A deferred, B starts (crash after reserve, resumed once); duplicate of B is a no-op",
    },
    {
        "schedule": 2,
        "at": "2026-12-23T12:00:00Z",
        "timing": "timing-schedule1.json",
        "world": "world-schedule1.json",
        "comment": "no new evidence: B is not repeated, A stays deferred (no reservation)",
    },
    {
        "schedule": 3,
        "at": "2026-12-24T00:30:00Z",
        "timing": "timing-schedule3.json",
        "world": "world-schedule3.json",
        "comment": "A's relevant evidence arrived and the review met the trigger: A starts once",
    },
]


def read_json(path):
    return json.loads(Path(path).read_text(encoding="utf-8"))


def run(cmd, env=None, timeout=1800):
    proc = subprocess.run(cmd, env=env, text=True, capture_output=True, timeout=timeout)
    return proc.returncode, proc.stdout, proc.stderr


class Demo:
    def __init__(self, binary, keep=False):
        self.binary = str(binary)
        self.keep = keep
        self.root = Path(tempfile.mkdtemp(prefix="rsi015-demo-"))
        self.harness_home = self.root / "harness"
        shutil.copytree(SAMPLES / "home", self.harness_home)
        self.home = self.root / "home"
        self.home.mkdir()
        self.state_dir = self.root / "state"
        self.state_dir.mkdir()
        shutil.copy(SAMPLES / "state" / "rsi-015-seed.json", self.state_dir / "rsi-015-seed.json")
        self.scratch = self.root / "work"
        self.target = self.root / "target"
        self.config = SAMPLES / "rounds.json"
        self.env = os.environ.copy()
        self.env["HARNESS_HOME"] = str(self.harness_home)
        self.env.pop("HARNESS_NOW", None)
        self.trigger_counts = {}
        self.triggers = []

    def cleanup(self):
        if not self.keep:
            shutil.rmtree(self.root, ignore_errors=True)

    def state(self, round_id):
        return read_json(self.state_dir / f"{round_id}.json")

    def state_path(self, round_id):
        return self.state_dir / f"{round_id}.json"

    def run_loop(self, round_id, now, timing, world, *extra):
        self.trigger_counts[round_id] = self.trigger_counts.get(round_id, 0) + 1
        cmd = [
            sys.executable, str(LOOP), "run",
            "--round", round_id,
            "--config", str(self.config),
            "--state-dir", str(self.state_dir),
            "--scratch", str(self.scratch),
            "--home", str(self.home),
            "--repo", str(REPO),
            "--harness", self.binary,
            "--harness-home", str(self.harness_home),
            "--target-dir", str(self.target),
            "--now", now,
            "--timing", str(SAMPLES / timing),
            "--world", str(SAMPLES / world),
            *extra,
        ]
        code, out, err = run(cmd, env=self.env)
        state = self.state(round_id) if self.state_path(round_id).is_file() else {}
        record = {
            "round": round_id,
            "trigger": self.trigger_counts[round_id],
            "exit": code,
            "status": state.get("status"),
            "resume_from": state.get("resume_from"),
            "duplicate": "duplicate trigger ignored" in out,
        }
        self.triggers.append((now, record))
        return code, out, err, state

    def reconcile(self, econ_id, now):
        env = os.environ.copy()
        env["HARNESS_HOME"] = str(self.harness_home)
        env["HOME"] = str(self.home)
        env["HARNESS_NOW"] = now
        code, out, err = run([self.binary, "economics", "reconcile", "--round", econ_id, "--json"], env=env)
        if code != 0:
            return None
        return json.loads(out)

    def round_ledger(self, econ_id, now):
        rec = self.reconcile(econ_id, now)
        if rec is None:
            return {"reservations": [], "settlements": [], "effective_deliveries": [], "reconcile": None}
        reservations = []
        settlements = []
        for call in rec.get("calls") or []:
            reservations.append({
                "round": econ_id.removeprefix("econ-"),
                "call_id": call.get("call_id"),
                "status": call.get("status"),
                "tokens": call.get("estimate_tokens"),
                "cost_micro": call.get("estimate_cost_micro"),
            })
            usage = call.get("usage") or {}
            settled_tokens = (int(usage.get("input", 0) or 0) + int(usage.get("output", 0) or 0)
                              + int(usage.get("cache_read", 0) or 0) + int(usage.get("cache_write", 0) or 0))
            settlements.append({
                "round": econ_id.removeprefix("econ-"),
                "call_id": call.get("call_id"),
                "status": call.get("status"),
                "tokens": settled_tokens if call.get("status") == "settled" else None,
                "cost_micro": call.get("cost_micro") if call.get("status") == "settled" else None,
                "event_id": call.get("event_id") or "",
            })
        deliveries = [str(d.get("delivery") if isinstance(d, dict) else d) for d in (rec.get("deliveries") or [])]
        return {
            "reservations": reservations,
            "settlements": settlements,
            "effective_deliveries": deliveries,
            "reconcile": {
                "effective_deliveries": rec.get("effective_deliveries", 0),
                "cost_per_effective_micro": rec.get("cost_per_effective_micro"),
                "committed_tokens": rec.get("committed_tokens", 0),
                "committed_cost_micro": rec.get("committed_cost_micro", 0),
                "capped": rec.get("capped"),
            },
        }

    def decision_summary(self, round_id, exit_code):
        state = self.state(round_id)
        selection = state.get("selection") or {}
        selected = selection.get("selected") or {}
        stopped = state.get("stopped") or {}
        return {
            "round": round_id,
            "exit": exit_code,
            "status": state.get("status"),
            "selected": selected.get("candidate_id"),
            "selected_kind": selected.get("kind"),
            "stop_reason": selection.get("stop_reason"),
            "detail": selection.get("detail") or stopped.get("detail") or "",
            "next_review_at": (selection.get("next_review_at") or stopped.get("next_review_at")),
            "signals": selection.get("signals") or stopped.get("signals") or [],
            "owners": selection.get("owners") or stopped.get("owners") or [],
            "skipped": [
                {"queue_id": s.get("queue_id"), "reason": s.get("reason"), "detail": s.get("detail", "")}
                for s in (selection.get("skipped") or [])
            ],
        }


def say(ok, text):
    print(("ok - " if ok else "not ok - ") + text)
    if not ok:
        raise SystemExit(1)


def main(argv=None):
    parser = argparse.ArgumentParser(description="RSI-015 three-schedule demonstration (real binary, fixed clock)")
    parser.add_argument("--out", default=str(HERE / "results" / "report.json"))
    parser.add_argument("--keep", action="store_true", help="keep the scratch directory")
    parser.add_argument("--binary", default="")
    args = parser.parse_args(argv)

    binary = args.binary or os.environ.get("HARNESS_BIN") or str(REPO / "target" / "debug" / "harness")
    if not Path(binary).is_file():
        raise SystemExit(f"harness binary not found at {binary}; build target/debug/harness or set HARNESS_BIN")

    demo = Demo(binary, keep=args.keep)
    try:
        schedules = []
        econ_dir = demo.harness_home / "engineers" / "default" / "rounds"

        # --- schedule 1: A deferred, B starts (crash after reserve, then resume) -----------------
        s1 = SCHEDULES[0]
        code, out, err, state = demo.run_loop("rsi-015-a", s1["at"], s1["timing"], s1["world"])
        say(code == 2 and state.get("status") == "stopped_deferred",
            "schedule 1: round A stopped deferred before any reservation (exit %s, status %s)" % (code, state.get("status")))
        say(not (econ_dir / "econ-rsi-015-a").exists(), "schedule 1: A created no economics round")
        say(state.get("task_id") is None, "schedule 1: A created no task (no worker held)")

        code, out, err, state = demo.run_loop("rsi-015-b", s1["at"], s1["timing"], s1["world"],
                                              "--crash-after-reserve")
        say(code == 75 and state.get("resume_from") == "candidate",
            "schedule 1: B interrupted after reserve, resume_from=candidate (exit %s)" % code)
        code, out, err, state = demo.run_loop("rsi-015-b", s1["at"], s1["timing"], s1["world"])
        say(code == 0 and state.get("status") == "awaiting_owner"
            and (state.get("result") or {}).get("decision") == "accept",
            "schedule 1: B resumed and accepted by reverify (status %s)" % state.get("status"))
        say(state["steps"]["candidate"]["result"]["reservation"]["status"] == "already_reserved",
            "schedule 1: B's held reservation was reused on resume, not taken twice")
        before = demo.state("rsi-015-b")
        code, out, err, state = demo.run_loop("rsi-015-b", s1["at"], s1["timing"], s1["world"])
        say(code == 0 and "duplicate trigger ignored" in out and state["cost"] == before["cost"],
            "schedule 1: duplicate trigger of B is a no-op (no resubmission, no reservation)")
        ledger_b1 = demo.round_ledger("econ-rsi-015-b", s1["at"])
        say(len(ledger_b1["reservations"]) == 2 and len(ledger_b1["settlements"]) == 2
            and all(s["status"] == "settled" for s in ledger_b1["settlements"]),
            "schedule 1: B ledger has 2 calls, both settled once (candidate + compare)")
        say(ledger_b1["reconcile"]["effective_deliveries"] == 1,
            "schedule 1: B recorded 1 effective delivery (cost_per_effective_micro=%s)"
            % ledger_b1["reconcile"]["cost_per_effective_micro"])
        # A's decision in schedule 1 selected B and skipped A/E as deferred.
        sel_a1 = demo.state("rsi-015-a")["selection"]
        say((sel_a1.get("selected") or {}).get("candidate_id") == "cand_rsi015_b"
            and {s["queue_id"]: s["reason"] for s in sel_a1["skipped"]} ==
            {"Q-508b3387": "deferred", "Q-d43636eb": "deferred"},
            "schedule 1: A's policy decision selected cand_rsi015_b, skipped A and E as deferred")
        d1 = {
            "round": "rsi-015-a",
            "exit": 2,
            "status": "stopped_deferred",
            "selected": (sel_a1.get("selected") or {}).get("candidate_id"),
            "selected_kind": (sel_a1.get("selected") or {}).get("kind"),
            "stop_reason": None,
            "detail": "",
            "next_review_at": None,
            "skipped": [{"queue_id": s["queue_id"], "reason": s["reason"], "detail": s["detail"]}
                        for s in sel_a1.get("skipped", [])],
        }
        schedules.append({
            "schedule": 1,
            "at": s1["at"],
            "decisions": [d1],
            "selection": sel_a1,
            "triggers": [],
            "reservations": ledger_b1["reservations"],
            "settlements": ledger_b1["settlements"],
            "effective_deliveries": ledger_b1["effective_deliveries"],
            "human_minutes": round((demo.state("rsi-015-b").get("human_cost") or {}).get("total_seconds", 0.0) / 60.0, 4),
            "next_step": "Review B's owner-decision ask; A stays deferred until 2026-12-24T00:00:00Z "
                         "(owner rsi-owner, signal: relevant evidence about the D1 wall on task A).",
        })

        # --- schedule 2: no new evidence -> B not repeated, A still deferred, no reservation ------
        s2 = SCHEDULES[1]
        cost_b_before = demo.state("rsi-015-b")["cost"]
        ledger_b_before = demo.round_ledger("econ-rsi-015-b", s2["at"])
        code, out, err, state = demo.run_loop("rsi-015-b", s2["at"], s2["timing"], s2["world"])
        say(code == 0 and "duplicate trigger ignored" in out and state["cost"] == cost_b_before,
            "schedule 2: B is not repeated (duplicate trigger is a no-op)")
        code, out, err, state = demo.run_loop("rsi-015-a", s2["at"], s2["timing"], s2["world"])
        sel_a2 = demo.state("rsi-015-a")["selection"]
        reasons2 = {s["queue_id"]: s["reason"] for s in sel_a2.get("skipped", [])}
        say(code == 2 and state.get("status") == "stopped_deferred"
            and sel_a2.get("selected") is None and sel_a2.get("stop_reason") == "deferred",
            "schedule 2: A stops deferred with no selection (status %s)" % state.get("status"))
        second_code = code
        say(reasons2 == {"Q-508b3387": "deferred", "Q-9e2334f7": "already_completed", "Q-d43636eb": "deferred"},
            "schedule 2: B is already_completed, A and E are deferred")
        say(not (econ_dir / "econ-rsi-015-a").exists(), "schedule 2: no economics round and no reservation for A")
        say(sel_a2.get("next_review_at") == "2026-12-24T00:00:00Z" and "rsi-owner" in sel_a2.get("owners", []),
            "schedule 2: next review 2026-12-24T00:00:00Z, owner rsi-owner")
        ledger_b2 = demo.round_ledger("econ-rsi-015-b", s2["at"])
        say(ledger_b2["reservations"] == ledger_b_before["reservations"]
            and ledger_b2["settlements"] == ledger_b_before["settlements"],
            "schedule 2: B's ledger is unchanged (no second reservation)")
        schedules.append({
            "schedule": 2,
            "at": s2["at"],
            "decisions": [demo.decision_summary("rsi-015-a", second_code)],
            "selection": sel_a2,
            "triggers": [],
            "reservations": [],
            "settlements": [],
            "effective_deliveries": [],
            "human_minutes": 0.0,
            "next_step": "Wait for the next review at 2026-12-24T00:00:00Z (signal: relevant evidence about "
                         "the D1 wall on task A arrives and a review meets the trigger; owner rsi-owner).",
        })

        # --- schedule 3: A's evidence arrived -> A starts once -----------------------------------
        s3 = SCHEDULES[2]
        code, out, err, state = demo.run_loop("rsi-015-a", s3["at"], s3["timing"], s3["world"])
        sel_a3 = state.get("selection") or {}
        chosen3 = sel_a3.get("selected") or {}
        third_code = code
        say(code == 0 and state.get("status") == "awaiting_owner"
            and (state.get("result") or {}).get("decision") == "accept",
            "schedule 3: A starts and is accepted by reverify (status %s)" % state.get("status"))
        say(chosen3.get("candidate_id") == "cand_rsi015_a" and chosen3.get("parent_relation") == "matches_parent",
            "schedule 3: A selected (parent suggestion matched)")
        reasons3 = {s["queue_id"]: s["reason"] for s in sel_a3.get("skipped", [])}
        say(reasons3.get("Q-9e2334f7") == "already_completed" and reasons3.get("Q-d43636eb") == "deferred",
            "schedule 3: B already_completed, E deferred")
        before = demo.state("rsi-015-a")
        code, out, err, state = demo.run_loop("rsi-015-a", s3["at"], s3["timing"], s3["world"])
        say(code == 0 and "duplicate trigger ignored" in out and state["cost"] == before["cost"],
            "schedule 3: duplicate trigger of A is a no-op (started once)")
        ledger_a3 = demo.round_ledger("econ-rsi-015-a", s3["at"])
        say(len(ledger_a3["reservations"]) == 2 and all(s["status"] == "settled" for s in ledger_a3["settlements"]),
            "schedule 3: A ledger has 2 calls, both settled once")
        say(ledger_a3["reconcile"]["effective_deliveries"] == 1,
            "schedule 3: A recorded 1 effective delivery")
        ledger_b3 = demo.round_ledger("econ-rsi-015-b", s3["at"])
        say(ledger_b3["reservations"] == ledger_b_before["reservations"],
            "schedule 3: B's ledger is unchanged (not restarted)")
        schedules.append({
            "schedule": 3,
            "at": s3["at"],
            "decisions": [demo.decision_summary("rsi-015-a", third_code)],
            "selection": sel_a3,
            "triggers": [],
            "reservations": ledger_a3["reservations"],
            "settlements": ledger_a3["settlements"],
            "effective_deliveries": ledger_a3["effective_deliveries"],
            "human_minutes": round((demo.state("rsi-015-a").get("human_cost") or {}).get("total_seconds", 0.0) / 60.0, 4),
            "next_step": "Review A's owner-decision ask; E stays deferred until 2026-12-25T00:00:00Z. "
                         "Adoption and merge remain with the owner (rsi adopt filed the ask, nothing merged).",
        })

        # attach this schedule's triggers
        for item in schedules:
            item["triggers"] = [r for (at, r) in demo.triggers if at == item["at"]]

        # --- the registered pilot ("先试"): bounded attempts, settle each, stop at the answer ----
        pilot_at = "2026-12-23T00:00:00Z"
        code, out, err, state = demo.run_loop("rsi-015-pilot", pilot_at, "timing-pilot.json", "world-pilot.json",
                                              "--crash-after-reserve")
        say(code == 75 and state.get("resume_from") == "pilot",
            "pilot: interrupted after reserve on attempt 1 (exit %s)" % code)
        code, out, err, state = demo.run_loop("rsi-015-pilot", pilot_at, "timing-pilot.json", "world-pilot.json")
        say(code == 2 and state.get("status") == "pilot_retry_ready",
            "pilot: attempt 1 settled without an answer; retry allowed (status %s)" % state.get("status"))
        code, out, err, state = demo.run_loop("rsi-015-pilot", pilot_at, "timing-pilot.json", "world-pilot.json")
        say(code == 0 and state.get("status") == "pilot_complete"
            and (state.get("result") or {}).get("outcome") == "answer",
            "pilot: attempt 2 answered; pilot stops (status %s)" % state.get("status"))
        ledger_p = demo.round_ledger("econ-rsi-015-pilot", pilot_at)
        pilot_ledger = read_json(demo.state_dir / "pilot-ledger.json")
        say([a["event_id"] for a in pilot_ledger["attempts"]] == ["rsi-015-pilot:pilot:1", "rsi-015-pilot:pilot:2"]
            and [a["cost_micro"] for a in pilot_ledger["attempts"]] == [2700, 3300],
            "pilot: ledger records 2 attempts, settled 2700 + 3300 micro-USD")
        say(len(ledger_p["settlements"]) == 2 and all(s["status"] == "settled" for s in ledger_p["settlements"]),
            "pilot: both attempts settled once through the real ledger")
        before = demo.state("rsi-015-pilot")
        code, out, err, state = demo.run_loop("rsi-015-pilot", pilot_at, "timing-pilot.json", "world-pilot.json")
        say(code == 0 and "duplicate trigger ignored" in out and state["cost"] == before["cost"],
            "pilot: duplicate trigger is a no-op")
        pilot = {
            "at": pilot_at,
            "attempts": [
                {"attempt": int(str(a.get("event_id", "")).rsplit(":", 1)[-1]) if str(a.get("event_id", "")).rsplit(":", 1)[-1].isdigit() else None,
                 "outcome": a.get("outcome"), "tokens": a.get("tokens"),
                 "cost_micro": a.get("cost_micro"), "event_id": a.get("event_id")}
                for a in pilot_ledger["attempts"]
            ],
            "reservations": ledger_p["reservations"],
            "settlements": ledger_p["settlements"],
            "limits": state.get("result", {}).get("limits"),
            "final_status": demo.state("rsi-015-pilot").get("status"),
            "next_step": "The registered pilot answered the D1 question; a full experiment needs its own "
                         "round and the owner's decision (nothing was adopted or merged).",
        }

        # --- report ------------------------------------------------------------------------------
        totals = {
            "rounds_started": sum(1 for r in ("rsi-015-b", "rsi-015-a")
                                  if (econ_dir / f"econ-{r}").exists()),
            "reservations": sum(len(s["reservations"]) for s in schedules),
            "settled_tokens": sum(s["tokens"] or 0 for item in schedules for s in item["settlements"]),
            "settled_cost_micro": sum(s["cost_micro"] or 0 for item in schedules for s in item["settlements"]),
            "effective_deliveries": sum(len(s["effective_deliveries"]) for s in schedules),
            "human_minutes": round(sum(s["human_minutes"] for s in schedules), 4),
        }
        report = {
            "schema": "harness.rsi015.report/v1",
            "provenance": {
                "selection_policy": "real harness binary: evolve queue --timing + the RSI-015 policy over "
                                    "the #88 deferral world and the real economics ledger, fixed clock per schedule",
                "ledger": "real economics ledger (capped rounds, reserve, settle, dedupe, reconcile) in a scratch HARNESS_HOME",
                "usage": "simulated: fixture-declared proposal and pilot usage, fake compare agent; "
                         "measured: ledger caps, reservations, settlements, reconcile and effective deliveries",
            },
            "schedules": schedules,
            "pilot": pilot,
            "totals": totals,
            "simulated_vs_measured": {
                "simulated": [
                    "proposal usage (candidate reserve/settle) is fixture-declared in samples/rounds.json",
                    "compare usage (4 runs) is the deterministic fake agent's stream-json envelope",
                    "pilot usage is fixture-declared in samples/mapping.json (simulated_attempts)",
                ],
                "measured": [
                    "economics ledger: caps, reservations, settlements, committed tokens and micro-USD (real binary)",
                    "reconcile: effective deliveries and cost per effective delivery (real binary)",
                    "human minutes: 0 (automated rounds; the owner-decision review is pending and not counted)",
                ],
            },
        }
        out_path = Path(args.out)
        out_path.parent.mkdir(parents=True, exist_ok=True)
        out_path.write_text(json.dumps(report, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
        print("ok - report written: %s" % out_path)
        print("totals: " + json.dumps(totals, sort_keys=True))
        print("rsi015-demo-ok schedules=%d pilot=%s" % (len(schedules), pilot["final_status"]))
        if args.keep:
            print("scratch kept at %s" % demo.root)
        return 0
    finally:
        demo.cleanup()


if __name__ == "__main__":
    sys.exit(main())

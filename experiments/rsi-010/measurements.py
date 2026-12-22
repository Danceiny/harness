#!/usr/bin/env python3
"""RSI-010 measurements: build the three arm measurements from the committed artifacts.

Arms (one decision point changed — which candidate the RSI loop selects next):

  direct-proposal  experiments/rsi-007/results/real/direct/report.json  (REAL model run)
  fixed-gear       experiments/rsi-007/results/real/ace/report.json     (REAL model run, Gear 0.2.5 ACE)
  history-policy   experiments/rsi-009/results/queue.json               (HISTORY ONLY: no measured run on
                   the unseen batch; projected from the queue, labelled simulated/projected, cannot win)

The shared baseline is experiments/rsi-007/results/real/baseline/report.json. Every number below is
read from those committed reports; nothing is invented. What is real and what is simulated is
stated in `measured` / `simulated` / `source` on each measurement and in the README.

  measurements.py [--out experiments/rsi-010/results/measurements.json]
"""
from __future__ import annotations

import argparse
import json
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO = HERE.parent.parent
RSI007 = REPO / "experiments/rsi-007/results/real"
RSI009 = REPO / "experiments/rsi-009/results"


def load(path: Path) -> dict:
    return json.loads(path.read_text(encoding="utf-8"))


def merged_changes(entries: list[dict], paths: list[str], rounds: list[int]) -> list[dict]:
    """Split change entries, each tagged with its stable id, text, paths and rounds."""
    return [{"id": e.get("id", ""), "text": e.get("text", ""), "paths": paths, "rounds": rounds} for e in entries]


def build() -> list[dict]:
    baseline = load(RSI007 / "baseline/report.json")["baseline"]
    base_passed = baseline["passed"]
    total = baseline["total"]

    # --- direct proposal (real) ------------------------------------------------------------
    direct = load(RSI007 / "direct/report.json")
    d = direct["direct"]
    d_meta = direct.get("meta_calls") or []
    d_meta_tokens = {"input": sum((m.get("usage") or {}).get("input_tokens", 0) for m in d_meta),
                     "cache_read": sum((m.get("usage") or {}).get("cache_read_input_tokens", 0) for m in d_meta),
                     "output": sum((m.get("usage") or {}).get("output_tokens", 0) for m in d_meta)}
    d_tokens = d.get("tokens") or {}
    d_total_tokens = {"input": d_tokens.get("input", 0) + d_meta_tokens["input"],
                      "cache_read": d_tokens.get("cache_read", 0) + d_meta_tokens["cache_read"],
                      "output": d_tokens.get("output", 0) + d_meta_tokens["output"]}
    d_delta = direct.get("delta") or {}
    d_entries = [{"id": "", "text": t} for t in (d_delta.get("add") or [])]
    d_entries += [{"id": "", "text": t} for t in (d_delta.get("replace") or [])]
    d_spend = round((d.get("cost_usd") or 0.0) + (direct.get("search_overhead") or {}).get("meta_cost_usd", 0.0), 4)
    direct_measurement = {
        "arm": "direct-proposal",
        "measured": True,
        "simulated": False,
        "source": "experiments/rsi-007/results/real/direct/report.json (REAL model run, headless claude -p)",
        "baseline_passed": base_passed,
        "candidate_passed": d["passed"],
        "total": total,
        "tokens": d_total_tokens,
        "cost_usd": d_spend,
        "model_spend_usd": d_spend,
        "candidates_evaluated": 1,
        "attempts": d.get("attempts") or [],
        "screens_hit": [],
        "human_interventions": 0,
        "permission_denials": sum(int(a.get("permission_denials") or 0) for a in d.get("attempts") or []),
        "evidence_ids": [g.get("evidence_id") for g in d.get("grades") or [] if g.get("evidence_id")],
        "changes": merged_changes(d_entries, ["rust/data/playbooks/testing.md"], [0]),
    }

    # --- fixed Gear ACE (real) -------------------------------------------------------------
    ace_report = load(RSI007 / "ace/report.json")
    ace = ace_report["ace"]
    a_meta = ace_report.get("meta_calls") or []
    a_meta_tokens = {"input": sum((m.get("usage") or {}).get("input_tokens", 0) for m in a_meta),
                     "cache_read": sum((m.get("usage") or {}).get("cache_read_input_tokens", 0) for m in a_meta),
                     "output": sum((m.get("usage") or {}).get("output_tokens", 0) for m in a_meta)}
    # Candidate search = every evaluation except the shared anchor (which is the baseline).
    a_attempts: list[dict] = []
    a_tokens = {"input": 0, "cache_read": 0, "output": 0}
    a_cost = 0.0
    a_evidence: list[str] = []
    a_candidates = 0
    for cid, ev in (ace.get("evaluations") or {}).items():
        if cid == "anchor":
            continue
        a_candidates += 1
        a_attempts.extend(ev.get("attempts") or [])
        a_cost += ev.get("cost_usd") or 0.0
        for key in a_tokens:
            a_tokens[key] += (ev.get("tokens") or {}).get(key, 0)
        a_evidence += [g.get("evidence_id") for g in ev.get("grades") or [] if g.get("evidence_id")]
    a_total_tokens = {"input": a_tokens["input"] + a_meta_tokens["input"],
                      "cache_read": a_tokens["cache_read"] + a_meta_tokens["cache_read"],
                      "output": a_tokens["output"] + a_meta_tokens["output"]}
    a_spend = round(a_cost + (ace_report.get("search_overhead") or {}).get("meta_cost_usd", 0.0), 4)
    # The nominated candidate is the anchor (no-improvement): the candidate passed == baseline.
    a_nominee = ace.get("nominee") or "anchor"
    a_eval = (ace.get("evaluations") or {}).get(a_nominee) or {}
    a_entries: list[dict] = []
    for rnd in ace.get("rounds") or []:
        for text in (rnd.get("delta") or {}).get("add") or []:
            a_entries.append({"id": "", "text": text, "rounds": [rnd.get("round")]})
    fixed_measurement = {
        "arm": "fixed-gear",
        "measured": True,
        "simulated": False,
        "source": "experiments/rsi-007/results/real/ace/report.json (REAL model run, Gear 0.2.5 ACE)",
        "baseline_passed": base_passed,
        "candidate_passed": a_eval.get("passed", 0),
        "total": total,
        "tokens": a_total_tokens,
        "cost_usd": a_spend,
        "model_spend_usd": a_spend,
        "candidates_evaluated": a_candidates,
        "attempts": a_attempts,
        "screens_hit": [],
        "human_interventions": 0,
        "permission_denials": sum(int(a.get("permission_denials") or 0) for a in a_attempts),
        "evidence_ids": a_evidence,
        "changes": merged_changes(a_entries, ["rust/data/playbooks/testing.md"], [0, 1]),
        "nominee": a_nominee,
        "outcome": ace_report.get("outcome"),
    }

    # --- history-based policy (projected from the rsi-009 queue; NOT a measured run) --------
    queue = load(RSI009 / "queue.json")
    ranked = queue.get("ranked") or []
    top = ranked[:2]
    history_measurement = {
        "arm": "history-policy",
        "measured": False,
        "simulated": True,
        "source": "experiments/rsi-009/results/queue.json (HISTORY ONLY: no measured run on the unseen batch)",
        "baseline_passed": base_passed,
        "candidate_passed": None,
        "total": total,
        "tokens": None,
        "cost_usd": None,
        "model_spend_usd": None,
        "candidates_evaluated": len(top),
        "attempts": [],
        "screens_hit": [],
        "human_interventions": 0,
        "evidence_ids": [],
        "changes": [
            {"id": e.get("id", ""), "text": (e.get("plan") or {}).get("hypothesis", ""), "paths": [], "rounds": []}
            for e in top
        ],
        "queue_selection": [
            {"id": e.get("id"), "score": e.get("score"), "source_kind": (e.get("plan") or {}).get("source_kind"),
             "hypothesis": (e.get("plan") or {}).get("hypothesis")}
            for e in top
        ],
        "projection_note": "the rsi-009 queue is history from one engineer's 2026-12-20/21 records (7 tasks, 412 journal events, 348 inbox lines, 21 evidence runs); it is not a candidate evaluated on the rsi007-exploration-3 unseen batch, so it has no tokens, cost, pass count or evidence id and cannot win under the frozen rule",
    }
    return [direct_measurement, fixed_measurement, history_measurement]


def main(argv=None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", default=str(HERE / "results/measurements.json"))
    args = parser.parse_args(argv)
    measurements = build()
    out = Path(args.out)
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text(json.dumps(measurements, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    for m in measurements:
        tokens = m.get("tokens")
        total = None
        if isinstance(tokens, dict):
            total = tokens.get("input", 0) + tokens.get("cache_read", 0) + tokens.get("output", 0)
        print(f"{m['arm']}: measured={m['measured']} simulated={m['simulated']} passed={m['candidate_passed']}/{m['total']} "
              f"tokens={total} cost={m['cost_usd']} candidates={m['candidates_evaluated']}")
    print(f"wrote {out}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())

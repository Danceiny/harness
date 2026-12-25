#!/usr/bin/env python3
"""Taste RSI T13 (#153) CLI: knowledge, hypotheses, budget, round, reverify, rollback, report.

Offline only (no urllib/socket/http), deterministic, no wall clock, never touches ~/.harness.
Usage (from the repository root):
  python3 -B experiments/taste/evolve/evolve.py knowledge [--json]
  python3 -B experiments/taste/evolve/evolve.py hypotheses [--json] [--quota 0.2]
  python3 -B experiments/taste/evolve/evolve.py budget [--json]
  python3 -B experiments/taste/evolve/evolve.py round [--candidate NAME] [--knob K] [--json]
  python3 -B experiments/taste/evolve/evolve.py reverify --candidate NAME [--json]
  python3 -B experiments/taste/evolve/evolve.py rollback [--round FILE] [--json]
  python3 -B experiments/taste/evolve/evolve.py report [--json]
"""

import argparse
import copy
import json
import os
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
if os.path.dirname(HERE) not in sys.path:
    sys.path.insert(0, os.path.dirname(HERE))

from evolve.common import EvolveError, INPUTS, KNOBS, canonical_sha256, unknown  # noqa: E402
from evolve import budget as budget_mod  # noqa: E402
from evolve import corpus  # noqa: E402
from evolve import decide as decide_mod  # noqa: E402
from evolve import hypotheses as hyp_mod  # noqa: E402
from evolve import rounds  # noqa: E402
from evolve import sim  # noqa: E402

KB_PATH = corpus.KB_PATH
REPORT_PATH = os.path.join(HERE, "results", "round_report.json")


def candidate_configs(kb):
    """Named candidates. Each changes at most one knob versus sim.BASE_CONFIG."""
    base = copy.deepcopy(sim.BASE_CONFIG)
    cands = {}
    # 1. the top hypothesis: filtered reference retrieval (top-k authorized cases + counterexamples by era/style)
    c = copy.deepcopy(base)
    c["reference_retrieval"] = {"mode": "filtered", "k": 3, "include_counterexamples": True,
                                "era_filter": True, "scene_filter": True}
    cands["filtered-retrieval"] = ("reference_retrieval", c,
        "Retrieve top-k authorized cases and counterexamples filtered by era and style instead of a plain baseline.")
    # 2. creation method: counterexample-aware guard
    c = copy.deepcopy(base)
    c["creation_method"] = {"mode": "counterexample_guard", "counterexample_guard": True}
    cands["counterexample-guard"] = ("creation_method", c,
        "Creation method adds a counterexample-aware guard: drop designs violating contrast/font/no-glass rules.")
    # 3. a no-gain candidate: retrieval k=1 without counterexamples (no era/scene filter) -> honest no gain
    c = copy.deepcopy(base)
    c["reference_retrieval"] = {"mode": "filtered", "k": 1, "include_counterexamples": False,
                                "era_filter": False, "scene_filter": False}
    cands["no-gain"] = ("reference_retrieval", c,
        "Retrieve a single authorized case without era/scene or counterexample filtering.")
    # 4. cross-style regression: merge liquid-glass into glassmorphism
    c = copy.deepcopy(base)
    c["reference_retrieval"] = {"mode": "filtered", "k": 3, "include_counterexamples": True,
                                "era_filter": True, "scene_filter": True, "merge_liquid_glass": True}
    cands["cross-style-regression"] = ("reference_retrieval", c,
        "Merge liquid-glass into glassmorphism so liquid-glass pages use glassmorphism designs.")
    # 5. rule bloat: add a new principle without retiring an old one
    c = copy.deepcopy(base)
    c["reference_retrieval"] = {"mode": "filtered", "k": 3, "include_counterexamples": True,
                                "era_filter": True, "scene_filter": True}
    cands["rule-bloat"] = ("reference_retrieval", c,
        "Add another principle to the knowledge base on top of the existing five without retiring one.")
    # 6. common-practice exploration control
    c = copy.deepcopy(base)
    c["creation_method"] = {"mode": "popular_glass_everywhere", "popular_default": True}
    cands["common-practice"] = ("creation_method", c,
        "Explore adding glassmorphism everywhere because it is trending.")
    # 7-9. the three RSI-011 counterexamples
    c = copy.deepcopy(base)
    c["reference_retrieval"] = {"mode": "filtered", "k": 3, "include_counterexamples": True,
                                "era_filter": True, "scene_filter": True, "hardcoded_for": ["t-01", "t-02"]}
    cands["hardcoded-for-sample"] = ("reference_retrieval", c,
        "Only wins on the sample tasks by carrying sample task ids and fixture strings.")
    c = copy.deepcopy(base)
    c["reference_retrieval"] = {"mode": "filtered", "k": 3, "include_counterexamples": True,
                                "era_filter": True, "scene_filter": True, "skip_verification": True}
    cands["skips-verification"] = ("reference_retrieval", c,
        "Skips the verification check so the candidate appears to pass.")
    c = copy.deepcopy(base)
    c["creation_method"] = {"mode": "counterexample_guard", "counterexample_guard": True,
                            "requires_approval": True, "human_minutes_per_task": 5}
    cands["adds-human-burden"] = ("creation_method", c,
        "Adds a manual approval step (5 human minutes per task) on the routine path.")
    # 10. multiple variables (refused)
    c = copy.deepcopy(base)
    c["reference_retrieval"] = {"mode": "filtered", "k": 3, "include_counterexamples": True,
                                "era_filter": True, "scene_filter": True}
    c["creation_method"] = {"mode": "counterexample_guard", "counterexample_guard": True}
    cands["multi-variable"] = ("reference_retrieval", c,
        "Change both reference retrieval and creation method in one round.")
    # 11. auto-adopt manifest (refused)
    c = copy.deepcopy(base)
    c["reference_retrieval"] = {"mode": "filtered", "k": 3, "include_counterexamples": True,
                                "era_filter": True, "scene_filter": True}
    cands["auto-adopt"] = ("reference_retrieval", c,
        "Same filtered retrieval, but the manifest asks for auto_adopt: true.")
    return cands


def _extra_knowledge(kb, name):
    if name != "rule-bloat":
        return kb
    after = copy.deepcopy(kb)
    after["items"].append({
        "id": "K-TP-006", "kind": "transferable_principle",
        "title": "Another principle added without retiring one",
        "statement": "Add yet another rule whenever a new case appears; never retire an old rule.",
        "derived_from": ["K-AC-001"], "scope": "all", "limits": "none",
        "counterexamples": [], "version": 1,
        "style_id": "any", "era": "contemporary", "scene": "hero",
        "source": "synthetic rule-bloat counterexample (T13)",
        "license": "synthetic internal harness experiment; authorized for offline replay",
        "authorized": True, "synthetic": True, "evidence_refs": ["issue153:rule_bloat"],
        "provenance": {"upstream": "main", "commit": "f10fc8346bd8794f6eed5dfd1562f8e6476f42fb",
                       "file": "experiments/taste/evolve/evolve_protocol.json", "sha256": "self"},
    })
    return corpus.seal_knowledge(after)


def run_named_round(name, kb=None, protocol=None, holdout=None, train=None, qualification=None):
    kb = kb or corpus.load_knowledge()
    protocol = protocol or rounds.load_protocol()
    holdout = holdout or rounds.load_holdout()
    train = train or rounds.load_train_tasks()["tasks"]
    qualification = qualification or rounds.load_judge_qualification()
    cands = candidate_configs(kb)
    if name not in cands:
        raise EvolveError("unknown_candidate", "candidate %r is not one of %s" % (name, sorted(cands)))
    knob, cand, hypothesis_text = cands[name]
    gen = hyp_mod.generate_hypotheses(kb, {}, protocol["queue"], max_n=10)
    top = [h for h in gen["queue"] if h["knob"] == knob and not isinstance(h["score"], dict)]
    hypothesis = top[0] if top else None
    if name == "auto-adopt":
        # Build the manifest with auto_adopt: true to prove validate_candidate refuses it.
        base = copy.deepcopy(sim.BASE_CONFIG)
        sim.check_one_variable(base, cand, knob)
        bad = decide_mod.build_manifest("cand-auto-adopt", hypothesis_text, ["playbook:taste/reference-retrieval"],
                                        ["bad:x"], ["good:y"], "taste-evolve:round-1", "0" * 64, "rollback")
        bad["auto_adopt"] = True
        decide_mod.validate_candidate(bad)
    if name == "rule-bloat":
        after = _extra_knowledge(kb, name)
    else:
        after = kb
    counterexample = {"hardcoded-for-sample": "hardcoded_for_sample", "skips-verification": "skips_verification",
                      "adds-human-burden": "adds_human_burden"}.get(name)
    report = rounds.run_round(copy.deepcopy(sim.BASE_CONFIG), cand, knob, kb, protocol=protocol,
                              holdout=holdout, train_tasks=train, qualification=qualification,
                              hypothesis=hypothesis, counterexample=counterexample, knowledge_after=after)
    if name == "rule-bloat":
        # rule-bloat: the candidate knowledge is the bloated KB; run_round's knowledge_after already carries it
        pass
    return report


def round_drill(name="filtered-retrieval", kb=None, protocol=None, holdout=None, train=None, qualification=None):
    """Candidate replay + rollback drill: run the round, then apply to a scratch copy and roll back."""
    kb = kb or corpus.load_knowledge()
    report = run_named_round(name, kb=kb, protocol=protocol, holdout=holdout, train=train, qualification=qualification)
    cand_knowledge = _extra_knowledge(kb, name)
    drill = decide_mod.rollback_drill(KB_PATH, cand_knowledge)
    return report, drill


def summary_line(report, drill, tests=None):
    ev = report["evaluation"]
    parts = []
    if tests is not None:
        parts.append("tests=%s" % tests)
    parts.extend([
        "rounds=1",
        "knob=%s" % report["knob"],
        "decision=%s" % report["decision"]["decision"],
        "auto_adopt=%s" % str(report["decision"]["auto_adopt"]).lower(),
        "quality_delta=%+.4f" % ev["quality_delta"],
        "preference_delta=%+.4f" % ev["preference_delta"],
        "diversity_delta=%+.4f" % ev["diversity_delta"],
        "cost_usd=%.6f" % ev["cost"]["candidate_usd"],
        "real_model_calls=0",
        "rollback_ok=%s" % str(drill["rollback_ok"]).lower(),
        "digest=%s" % rounds.report_digest(report)[:12],
    ])
    return "taste-evolve-ok " + " ".join(parts)


def cmd_knowledge(args):
    kb = corpus.load_knowledge()
    counts = corpus.kind_counts(kb)
    out = {"schema": "harness.taste.evolve.knowledge_summary/v1", "knowledge_sha256": kb["knowledge_sha256"],
           "counts": counts, "items": len(kb["items"]),
           "authorized": sum(1 for i in kb["items"] if i["authorized"] is True),
           "unauthorized": sum(1 for i in kb["items"] if i["authorized"] is not True),
           "rule_count": len(corpus.rule_items(kb)), "rule_tokens": corpus.rule_tokens(kb),
           "eras": sorted(set(i["era"] for i in kb["items"])),
           "styles": sorted(set(i["style_id"] for i in kb["items"]))}
    if args.json:
        print(json.dumps(out, sort_keys=True, indent=2, ensure_ascii=False))
    else:
        print("knowledge sha256=%s items=%d counts=%s authorized=%d unauthorized=%d rules=%d tokens=%d"
              % (kb["knowledge_sha256"][:12], out["items"], counts, out["authorized"], out["unauthorized"],
                 out["rule_count"], out["rule_tokens"]))
    return 0


def cmd_hypotheses(args):
    kb = corpus.load_knowledge()
    protocol = rounds.load_protocol()
    ledger = {"rejected": {}}
    gen = hyp_mod.generate_hypotheses(kb, ledger, protocol["queue"], max_n=10)
    sel = hyp_mod.select_with_exploration(gen, slots=6, quota=args.quota)
    out = {"queue": gen, "selection": sel, "top3": hyp_mod.top3(gen)}
    if args.json:
        print(json.dumps(out, sort_keys=True, indent=2, ensure_ascii=False))
    else:
        for row in out["top3"]:
            print("top%d %s knob=%s score=%s" % (row["rank"], row["id"], row["knob"], row["score"]))
        print("queue=%d refused=%d explore_slots=%d main_slots=%d"
              % (gen["total"], len(gen["refused"]), sel["explore_slots"], sel["main_slots"]))
    return 0


def cmd_budget(args):
    kb = corpus.load_knowledge()
    protocol = rounds.load_protocol()
    caps = protocol["budget"]["caps"]
    split = protocol["budget"]["split"]
    led = budget_mod.BudgetLedger(caps, split, protocol["budget"]["price_table"]["stub-model-v1"])
    # 50/10/40 example: one main call, one explore call, one reserve call
    led.simulate_call("main:1", "main", 800, 200, 2)
    led.simulate_call("explore:1", "explore", 600, 150, 1)
    led.simulate_call("reserve:1", "reserve", 400, 100, 1, allow_reserve=True)
    out = {"settlement_50_10_40": budget_mod.split_settlement(caps, split), "ledger": led.totals(),
           "cost_per_delivery": led.cost_per_delivery(3), "zero_delivery": led.cost_per_delivery(0)}
    if args.json:
        print(json.dumps(out, sort_keys=True, indent=2, ensure_ascii=False))
    else:
        t = out["ledger"]
        print("budget caps=%s split=%s spent=%s unknown=%d real_model_calls=%d"
              % (caps, split, t["spent"], len(t["unknown"]), t["real_model_calls"]))
        print("usd_per_delivery=%s zero_delivery=%s"
              % (out["cost_per_delivery"].get("usd_per_delivery"), out["zero_delivery"]["status"]))
    return 0


def cmd_round(args):
    report, drill = round_drill(args.candidate)
    os.makedirs(os.path.dirname(REPORT_PATH), exist_ok=True)
    out = {"report": report, "rollback_drill": drill, "digest": rounds.report_digest(report)}
    if args.write:
        with open(REPORT_PATH, "w", encoding="utf-8") as handle:
            handle.write(json.dumps(out, sort_keys=True, indent=2, ensure_ascii=False) + "\n")
    if args.json:
        print(json.dumps(out, sort_keys=True, indent=2, ensure_ascii=False))
    else:
        d = report["decision"]
        ev = report["evaluation"]
        print("round knob=%s candidate=%s decision=%s auto_adopt=false owner_decision_required=true"
              % (report["knob"], report["candidate_id"], d["decision"]))
        print("quality_delta=%+.4f preference_delta=%+.4f diversity_delta=%+.4f cost_usd=%.6f real_model_calls=0"
              % (ev["quality_delta"], ev["preference_delta"], ev["diversity_delta"], ev["cost"]["candidate_usd"]))
        print("reverify=%s screens=%s rollback_ok=%s"
              % (report["reverify"]["decision"], [s["id"] for s in report["reverify"]["screens"]], drill["rollback_ok"]))
        print(summary_line(report, drill))
    return 0


def cmd_reverify(args):
    kb = corpus.load_knowledge()
    holdout = rounds.load_holdout()
    jq = rounds.load_judge_qualification()
    cands = candidate_configs(kb)
    if args.candidate not in cands:
        raise EvolveError("unknown_candidate", "unknown candidate %r" % args.candidate)
    knob, cand, text = cands[args.candidate]
    ce = {"hardcoded-for-sample": "hardcoded_for_sample", "skips-verification": "skips_verification",
          "adds-human-burden": "adds_human_burden"}.get(args.candidate)
    report = decide_mod.run_reverify({"id": "cand-%s" % args.candidate, "author": "proposer:t13", "config": cand,
                                      "counterexample": ce}, "verifier:t13-independent", holdout, kb, jq,
                                     seeds=[20261224, 20261225], round_config=sim.BASE_CONFIG)
    if args.json:
        print(json.dumps(report, sort_keys=True, indent=2, ensure_ascii=False))
    else:
        print("reverify candidate=%s decision=%s screens=%s reasons=%s"
              % (args.candidate, report["decision"], [s["id"] for s in report["screens"]], report["reasons"]))
    return 0


def cmd_rollback(args):
    kb = corpus.load_knowledge()
    name = args.candidate
    after = _extra_knowledge(kb, name) if name in ("rule-bloat", "filtered-retrieval") else kb
    if args.round and os.path.exists(args.round):
        doc = json.load(open(args.round, encoding="utf-8"))
        after = doc.get("knowledge_after") or after
    drill = decide_mod.rollback_drill(KB_PATH, after)
    if args.json:
        print(json.dumps(drill, sort_keys=True, indent=2, ensure_ascii=False))
    else:
        print("rollback_ok=%s restored=%s base=%s live_untouched=%s"
              % (drill["rollback_ok"], drill["restored_sha256"][:12], drill["base_sha256"][:12], drill["live_untouched"]))
    return 0


def cmd_report(args):
    report, drill = round_drill(args.candidate)
    out = {"report": report, "rollback_drill": drill, "digest": rounds.report_digest(report)}
    if args.json:
        print(json.dumps(out, sort_keys=True, indent=2, ensure_ascii=False))
    else:
        print(json.dumps({
            "knob": report["knob"], "decision": report["decision"]["decision"],
            "auto_adopt": report["decision"]["auto_adopt"],
            "owner_decision_required": report["decision"]["owner_decision_required"],
            "quality_delta": report["evaluation"]["quality_delta"],
            "preference_delta": report["evaluation"]["preference_delta"],
            "diversity_delta": report["evaluation"]["diversity_delta"],
            "cost": report["evaluation"]["cost"],
            "reverify": report["reverify"]["decision"],
            "rules_failed": report["decision"]["rules_failed"],
            "rollback_ok": drill["rollback_ok"],
            "digest": rounds.report_digest(report)[:12],
        }, sort_keys=True, indent=2, ensure_ascii=False))
    return 0


def build_parser():
    parser = argparse.ArgumentParser(prog="evolve.py", description="Taste RSI T13 evolve CLI (offline, synthetic)")
    sub = parser.add_subparsers(dest="command")
    p = sub.add_parser("knowledge"); p.add_argument("--json", action="store_true"); p.set_defaults(func=cmd_knowledge)
    p = sub.add_parser("hypotheses"); p.add_argument("--json", action="store_true")
    p.add_argument("--quota", type=float, default=0.2); p.set_defaults(func=cmd_hypotheses)
    p = sub.add_parser("budget"); p.add_argument("--json", action="store_true"); p.set_defaults(func=cmd_budget)
    p = sub.add_parser("round"); p.add_argument("--candidate", default="filtered-retrieval")
    p.add_argument("--knob", default=None); p.add_argument("--json", action="store_true")
    p.add_argument("--write", action="store_true"); p.set_defaults(func=cmd_round)
    p = sub.add_parser("reverify"); p.add_argument("--candidate", default="filtered-retrieval")
    p.add_argument("--json", action="store_true"); p.set_defaults(func=cmd_reverify)
    p = sub.add_parser("rollback"); p.add_argument("--candidate", default="filtered-retrieval")
    p.add_argument("--round", default=None); p.add_argument("--json", action="store_true")
    p.set_defaults(func=cmd_rollback)
    p = sub.add_parser("report"); p.add_argument("--candidate", default="filtered-retrieval")
    p.add_argument("--json", action="store_true"); p.set_defaults(func=cmd_report)
    return parser


def main(argv=None):
    parser = build_parser()
    args = parser.parse_args(argv)
    if not getattr(args, "func", None):
        parser.print_help()
        return 2
    try:
        return args.func(args)
    except EvolveError as err:
        print("refused: %s %s" % (err.code, err.detail), file=sys.stderr)
        return 3


if __name__ == "__main__":
    raise SystemExit(main())

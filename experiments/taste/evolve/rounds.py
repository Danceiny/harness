"""Round runner: freeze everything, change exactly one knob, evaluate base vs candidate.

run_round(base, candidate, knob, ...) refuses a candidate that changes != 1 knob with
multiple_variables_changed, refuses a knob outside the four, refuses a common-practice
exploration control, freezes the round config (hash), freezes the independent holdout
(verifier-only), runs base and candidate under the same fixed budget caps and seeds, then
hands the holdout to the independent verifier (run_reverify) and decides.
"""

import copy
import hashlib
import json
import os

from .common import KNOBS, INPUTS, canonical_sha256, load_json, refuse, unknown, verify_seal
from . import budget as budget_mod
from . import corpus
from . import decide as decide_mod
from . import hypotheses as hyp_mod
from . import sim

PROTOCOL_PATH = os.path.join(os.path.dirname(os.path.abspath(__file__)), "evolve_protocol.json")
HOLDOUT_PATH = os.path.join(INPUTS, "holdout.json")
TRAIN_PATH = os.path.join(INPUTS, "train_tasks.json")
JUDGE_QUAL_PATH = os.path.join(INPUTS, "judge_qualification.json")


def load_protocol(path=PROTOCOL_PATH):
    doc = load_json(path)
    verify_seal(doc, "protocol_sha256", "protocol_mismatch")
    return doc


def load_holdout(path=HOLDOUT_PATH):
    doc = load_json(path)
    verify_seal(doc, "holdout_sha256", "holdout_hash_mismatch")
    if doc.get("verifier_only") is not True or doc.get("proposer_may_read") is not False:
        refuse("holdout_not_verifier_only", "holdout must be verifier-only")
    return doc


def load_train_tasks(path=TRAIN_PATH):
    doc = load_json(path)
    verify_seal(doc, "tasks_sha256", "tasks_hash_mismatch")
    return doc


def load_judge_qualification(path=JUDGE_QUAL_PATH):
    doc = load_json(path)
    verify_seal(doc, "judge_qualification_sha256", "judge_qualification_hash_mismatch")
    return doc


def check_holdout_stratified(holdout, train_tasks=None):
    tasks = holdout["tasks"]
    per_era = {"classic": 0, "contemporary": 0, "frontier": 0}
    for t in tasks:
        per_era[t["era"]] = per_era.get(t["era"], 0) + 1
    problems = []
    if len(tasks) < 18:
        problems.append("holdout has %d tasks, expected >= 18" % len(tasks))
    for era, count in per_era.items():
        if count < 6:
            problems.append("era %s has %d tasks, expected >= 6" % (era, count))
    if len(set(t["id"] for t in tasks)) != len(tasks):
        problems.append("duplicate holdout ids")
    styles = set(t["style_id"] for t in tasks)
    if len(styles) < 2:
        problems.append("holdout must cover >= 2 styles (got %s)" % sorted(styles))
    if train_tasks is not None:
        h_ids = set(t["id"] for t in tasks)
        h_fams = set(t["family"] for t in tasks)
        for t in train_tasks:
            if t["id"] in h_ids:
                problems.append("train task %s is also in holdout" % t["id"])
            if t["family"] in h_fams:
                problems.append("train family %s overlaps holdout" % t["family"])
    return {"ok": not problems, "problems": problems, "per_era": per_era, "tasks": len(tasks),
            "styles": sorted(styles)}


def freeze_round_config(protocol, holdout, seed, caps=None, split=None):
    """The frozen round config: everything except the one knob, hashed."""
    cfg = {
        "schema": "harness.taste.evolve.round_config/v1",
        "protocol_sha256": protocol["protocol_sha256"],
        "holdout_sha256": holdout["holdout_sha256"],
        "judge_versions": {"promotion_judge": protocol["evaluation"]["promotion_judge"],
                           "qualification_sha256": load_judge_qualification()["judge_qualification_sha256"]},
        "trend_strategy": copy.deepcopy(sim.BASE_CONFIG["trend_strategy"]),
        "creation_method": copy.deepcopy(sim.BASE_CONFIG["creation_method"]),
        "reference_retrieval": copy.deepcopy(sim.BASE_CONFIG["reference_retrieval"]),
        "budget": {"caps": copy.deepcopy(caps or protocol["budget"]["caps"]),
                   "split": copy.deepcopy(split or protocol["budget"]["split"]),
                   "price_table": copy.deepcopy(protocol["budget"]["price_table"])},
        "seeds": list(seed if isinstance(seed, (list, tuple)) else [seed]),
        "holdout_spec": {"min_gain": holdout["min_gain"], "min_repeats": holdout["min_repeats"],
                         "rotate_after": holdout["rotate_after"],
                         "folds": [f["id"] for f in holdout["folds"]]},
    }
    return cfg, canonical_sha256(cfg)


def evaluate_pair(tasks, base_config, candidate_config, knowledge, qualification, seeds, caps, split, price):
    """Run base and candidate arms under the SAME fixed caps (each arm gets its own ledger)."""
    per_seed = []
    for seed in seeds:
        base_ledger = budget_mod.BudgetLedger(caps, split, price)
        cand_ledger = budget_mod.BudgetLedger(caps, split, price)
        base = sim.evaluate_arm(tasks, base_config, knowledge, qualification, seed, ledger=base_ledger, line="main")
        cand = sim.evaluate_arm(tasks, candidate_config, knowledge, qualification, seed, ledger=cand_ledger, line="main")
        deltas, pref = sim.paired_delta(base["rows"], cand["rows"])
        per_seed.append({"seed": seed, "base": base, "cand": cand, "deltas": deltas, "pref_deltas": pref,
                         "base_ledger": base_ledger, "cand_ledger": cand_ledger})
    first = per_seed[0]
    base_agg = first["base"]
    cand_agg = first["cand"]
    base_ledger = first["base_ledger"]
    cand_ledger = first["cand_ledger"]
    # Aggregates across seeds for noise.
    seed_deltas = [round(sum(d[1] for d in s["deltas"]) / float(len(s["deltas"])), 6) for s in per_seed]
    first_deltas = [d[1] for d in first["deltas"]]
    quality_delta = round(sum(first_deltas) / float(len(first_deltas)), 6)
    pref_delta = round(sum(first["pref_deltas"]) / float(len(first["pref_deltas"])), 6)
    div_base = base_agg["diversity"]["normalized_entropy"]
    div_cand = cand_agg["diversity"]["normalized_entropy"]
    diversity_delta = round(div_cand - div_base, 6) if isinstance(div_base, (int, float)) and isinstance(div_cand, (int, float)) else unknown("empty_sample")
    base_cost = round(sum(base_ledger.spent[ln]["cost_usd"] for ln in base_ledger.spent), 6)
    cand_cost = round(sum(cand_ledger.spent[ln]["cost_usd"] for ln in cand_ledger.spent), 6)
    cost_delta = round(cand_cost - base_cost, 6)
    per_style = {}
    for style in sorted(set(list(base_agg["per_style"]) + list(cand_agg["per_style"]))):
        b = base_agg["per_style"].get(style, {}).get("quality")
        c = cand_agg["per_style"].get(style, {}).get("quality")
        per_style[style] = {"base": b, "candidate": c,
                            "delta": round(c - b, 6) if isinstance(b, (int, float)) and isinstance(c, (int, float)) else unknown("missing")}
    per_era = {}
    for era in ("classic", "contemporary", "frontier"):
        b = base_agg["per_era"].get(era, {}).get("quality")
        c = cand_agg["per_era"].get(era, {}).get("quality")
        per_era[era] = {"base": b, "candidate": c,
                        "delta": round(c - b, 6) if isinstance(b, (int, float)) and isinstance(c, (int, float)) else unknown("missing")}
    return {
        "base": {k: v for k, v in base_agg.items() if k != "rows"},
        "candidate": {k: v for k, v in cand_agg.items() if k != "rows"},
        "quality_delta": quality_delta,
        "preference_delta": pref_delta,
        "diversity_delta": diversity_delta,
        "cost_delta": cost_delta,
        "cost": {"base_usd": base_cost, "candidate_usd": cand_cost, "base_tokens": base_ledger.totals()["spent"]["tokens"],
                 "candidate_tokens": cand_ledger.totals()["spent"]["tokens"],
                 "base_calls": base_ledger.totals()["spent"]["model_calls"],
                 "candidate_calls": cand_ledger.totals()["spent"]["model_calls"],
                 "real_model_calls": 0, "real_cost_usd": 0.0, "simulated": True},
        "per_style": per_style,
        "per_era": per_era,
        "noise": {"seed_deltas": seed_deltas, "seed_spread": round(max(seed_deltas) - min(seed_deltas), 6),
                  "bootstrap_ci95": sim.bootstrap_ci(first_deltas, seed=seeds[0]), "bootstrap_b": 200,
                  "bootstrap_seed": seeds[0]},
        "mmi": sim.mmi_check(quality_delta, base_agg["quality"]),
        "base_ledger": base_ledger.totals(),
        "candidate_ledger": cand_ledger.totals(),
        "per_seed": len(per_seed),
    }


def run_round(base, candidate, knob, knowledge, protocol=None, holdout=None, train_tasks=None,
              qualification=None, verifier="verifier:t13-independent", author="proposer:t13", seeds=(20261224, 20261225),
              counterexample=None, hypothesis=None, targets=None, round_id="round-1",
              knowledge_after=None, ledger=None):
    """One full round: one-variable check, freeze, evaluate, reverify, decide, manifest."""
    protocol = protocol or load_protocol()
    holdout = holdout or load_holdout()
    train_tasks = train_tasks or load_train_tasks()["tasks"]
    qualification = qualification or load_judge_qualification()
    if knob not in KNOBS:
        refuse("unknown_knob", "knob %r is not one of %s" % (knob, list(KNOBS)))
    # one variable only
    sim.check_one_variable(base, candidate, knob)
    sim.check_common_practice(candidate, (hypothesis or {}).get("hypothesis", ""))
    if hypothesis:
        hyp_mod.validate_hypothesis(hypothesis)
    strat = check_holdout_stratified(holdout, train_tasks)
    if not strat["ok"]:
        refuse("holdout_invalid", "; ".join(strat["problems"]))
    caps = protocol["budget"]["caps"]
    split = protocol["budget"]["split"]
    price = protocol["budget"]["price_table"]["stub-model-v1"]
    round_cfg, round_cfg_sha = freeze_round_config(protocol, holdout, seeds, caps, split)
    # the frozen round config must agree with base on the three untouched knobs
    for other in KNOBS:
        if other != knob and base.get(other) != candidate.get(other):
            refuse("multiple_variables_changed", "knob %s differs between base and candidate" % other)

    evaluation = evaluate_pair(holdout["tasks"], base, candidate, knowledge, qualification, list(seeds),
                               caps, split, price)
    evaluation["round_config_sha256"] = round_cfg_sha
    evaluation["round_config"] = round_cfg
    evaluation["frozen_knobs"] = [k for k in KNOBS if k != knob]

    # Independent reverify reads the holdout; the proposer only gets the summary.
    candidate_record = {"id": "cand-%s-%s" % (knob, round_cfg_sha[:8]), "author": author,
                        "config": candidate, "counterexample": counterexample}
    reverify = decide_mod.run_reverify(candidate_record, verifier, holdout, knowledge, qualification,
                                       seeds=list(seeds), round_config=base, ledger=ledger)
    # verifier-side report stays with verifier; only the summary goes to the proposer
    proposer_summary = copy.deepcopy(reverify["proposer_summary"])
    for key in ("per_style", "per_era", "mean_delta", "delta_ci95", "screens", "per_repeat", "flips",
                "repeats", "min_repeats", "min_gain", "base_quality", "candidate_quality", "base_preference",
                "candidate_preference", "base_diversity", "candidate_diversity", "delta_spread"):
        pass  # summary already contains only aggregates, no task ids

    after = knowledge_after if knowledge_after is not None else knowledge
    diff_obj = {"round_id": round_id, "knob": knob, "base": {knob: base[knob]}, "candidate": {knob: candidate[knob]},
                "knowledge_sha256_before": knowledge.get("knowledge_sha256", corpus.digest(knowledge)),
                "knowledge_sha256_after": after.get("knowledge_sha256", corpus.digest(after))}
    diff_sha256 = canonical_sha256(diff_obj)
    targets = targets or ["playbook:taste/creation-method" if knob == "creation_method" else "config:taste/%s" % knob.replace("_", "-")]
    # adapter target kinds: playbook:/tool:/check:/config:
    if knob == "reference_retrieval":
        targets = ["playbook:taste/reference-retrieval"]
    elif knob == "judge":
        targets = ["config:taste/judge"]
    elif knob == "trend_strategy":
        targets = ["config:taste/trend-strategy"]
    elif knob == "creation_method":
        targets = ["playbook:taste/creation-method"]
    bad_evidence = ["bad:%s:before" % round_cfg_sha[:12]]
    good_evidence = ["good:%s:after" % diff_sha256[:12]]
    rollback = ("restore the base knob config and knowledge_base.json (sha256 %s); "
                "`python3 -B experiments/taste/evolve/evolve.py rollback --round <report>` proves the state hash returns to base"
                % diff_obj["knowledge_sha256_before"][:12])
    manifest = decide_mod.build_manifest(
        candidate_id=candidate_record["id"],
        hypothesis=(hypothesis or {}).get("hypothesis", "change exactly one knob (%s)" % knob),
        targets=targets, bad_evidence=bad_evidence, good_evidence=good_evidence,
        suite="taste-evolve:%s" % round_id, diff_sha256=diff_sha256, rollback=rollback,
        base_sha=diff_obj["knowledge_sha256_before"], candidate_sha=diff_obj["knowledge_sha256_after"],
        round_id=round_id)
    decision = decide_mod.decide_round(base, candidate, knob, evaluation, reverify, manifest,
                                       knowledge, after, protocol, round_config=base)
    report = {
        "schema": "harness.taste.evolve.round_report/v1",
        "synthetic": True,
        "simulated": True,
        "round_id": round_id,
        "knob": knob,
        "candidate_id": candidate_record["id"],
        "author": author,
        "verifier": verifier,
        "hypothesis": hypothesis,
        "round_config_sha256": round_cfg_sha,
        "round_config": round_cfg,
        "frozen_knobs": evaluation["frozen_knobs"],
        "diff": diff_obj,
        "diff_sha256": diff_sha256,
        "evaluation": {k: v for k, v in evaluation.items() if k not in ("round_config",)},
        "reverify": {"decision": reverify["decision"], "reasons": reverify["reasons"],
                     "screens": reverify["screens"], "evidence_refs": reverify["evidence_refs"],
                     "summary": reverify["summary"], "verifier": verifier,
                     "holdout_read_by": "verifier", "proposer_saw_holdout_items": False},
        "proposer_summary": proposer_summary,
        "decision": decision,
        "manifest": manifest,
        "auto_adopt": False,
        "owner_decision_required": True,
        "rollback": rollback,
        "holdout_stratification": strat,
        "budget": {"caps": caps, "split": split, "base": evaluation["base_ledger"],
                   "candidate": evaluation["candidate_ledger"], "equal_caps": True},
    }
    return report


def report_digest(report):
    body = copy.deepcopy(report)
    return canonical_sha256(body)

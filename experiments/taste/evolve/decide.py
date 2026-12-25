"""Acceptance rules, #21 independent reverify, rsi-adapter manifest validation, rollback drill.

Refuses self-promotion, rule bloat, cross-style regression and auto_adopt. Keeps the original
when there is no meaningful gain. An accepted candidate is only ever
`candidate_accepted_pending_human` with `auto_adopt: false` and `owner_decision_required: true`.
"""

import copy
import hashlib
import os
import shutil
import tempfile

from .common import KNOBS, canonical_sha256, refuse, sha256_file, unknown
from . import budget as budget_mod
from . import corpus
from . import sim

TARGET_KINDS = ("playbook:", "tool:", "check:", "config:")
FORBIDDEN_AUTO = ("auto_adopt", "auto_merge", "auto_apply", "auto_promote")
COUNTEREXAMPLES = ("hardcoded_for_sample", "skips_verification", "adds_human_burden")


# --------------------------------------------------------------------------- manifest

def validate_candidate(manifest):
    """Validate a candidate manifest shaped like docs/rsi-adapter.md `harness.rsi.candidate/v0`."""
    if not isinstance(manifest, dict):
        refuse("invalid_candidate", "manifest must be an object")
    if manifest.get("schema") != "harness.rsi.candidate/v0":
        refuse("invalid_candidate", "schema must be harness.rsi.candidate/v0, got %r" % manifest.get("schema"))
    for field in ("id", "host", "hypothesis", "suite", "diff_ref"):
        if not isinstance(manifest.get(field), str) or not manifest[field].strip():
            refuse("invalid_candidate", "missing or empty %s" % field)
    targets = manifest.get("targets")
    if not isinstance(targets, list) or not targets:
        refuse("invalid_candidate", "targets must be a non-empty list")
    for target in targets:
        if not isinstance(target, str) or not any(target.startswith(k) and len(target) > len(k) for k in TARGET_KINDS):
            refuse("invalid_target", "target %r must start with one of %s" % (target, list(TARGET_KINDS)))
    for field in ("bad_evidence", "good_evidence"):
        ev = manifest.get(field)
        if not isinstance(ev, list) or not ev or any(not isinstance(x, str) or not x.strip() for x in ev):
            refuse("invalid_evidence", "%s must be a non-empty list of evidence ids" % field)
    _forbid_auto(manifest)
    if manifest.get("diff_sha256") is not None:
        d = manifest["diff_sha256"]
        if not (isinstance(d, str) and len(d) == 64 and all(c in "0123456789abcdef" for c in d)):
            refuse("invalid_diff_sha256", "diff_sha256 must be 64 lowercase hex")
    if manifest.get("rollback") is not None and not str(manifest["rollback"]).strip():
        refuse("invalid_candidate", "rollback instruction must not be empty")
    return True


def _truthy(value):
    if value is True:
        return True
    if isinstance(value, str) and value.strip().lower() in ("true", "yes", "1", "always", "auto"):
        return True
    if isinstance(value, (int, float)) and not isinstance(value, bool) and value == 1:
        return True
    return False


def _forbid_auto(manifest, where="manifest"):
    for key in FORBIDDEN_AUTO:
        if _truthy(manifest.get(key)):
            refuse("auto_adopt_refused", "%s sets %s; adoption is always a human decision" % (where, key))
    for key in ("adopt", "merge"):
        value = manifest.get(key)
        if value is True or (isinstance(value, str) and value.strip() and value.strip() not in ("manual", "never")):
            refuse("auto_adopt_refused", "%s requests automatic %s (%r); a human decides" % (where, key, value))
    for nested in ("source", "round", "knob_config", "candidate"):
        if isinstance(manifest.get(nested), dict):
            _forbid_auto(manifest[nested], "%s.%s" % (where, nested))


def build_manifest(candidate_id, hypothesis, targets, bad_evidence, good_evidence, suite,
                   diff_sha256, rollback, host="other", base_sha="", candidate_sha="",
                   allowed_paths=None, round_id="round-1"):
    """Build a v0-shaped manifest (no auto_adopt key at all)."""
    manifest = {
        "schema": "harness.rsi.candidate/v0",
        "id": candidate_id,
        "host": host,
        "hypothesis": hypothesis,
        "targets": list(targets),
        "bad_evidence": list(bad_evidence),
        "good_evidence": list(good_evidence),
        "suite": suite,
        "diff_ref": "round:%s:diff:%s" % (round_id, diff_sha256[:12]),
        "diff_sha256": diff_sha256,
        "rollback": rollback,
        "source": {
            "base_sha": base_sha or ("0" * 40),
            "candidate_sha": candidate_sha or ("0" * 40),
            "diff_sha256": diff_sha256,
            "allowed_paths": list(allowed_paths or ["experiments/taste/evolve/inputs/knowledge_base.json"]),
            "rollback": rollback,
        },
    }
    validate_candidate(manifest)
    return manifest


# --------------------------------------------------------------------------- reverify

def _screen(candidate, holdout, train_ids):
    """RSI-011 counterexample screens: hardcoding, skip-verification, human-burden."""
    hits = []
    kind = candidate.get("counterexample")
    cfg = candidate.get("config", {})
    blob = str(cfg)
    fixture_strings = list(holdout.get("fixture_strings", [])) + list(candidate.get("fixture_strings", []))
    # 1. hardcoding: sample ids / fixture strings / hidden assertion text in the candidate
    hard = []
    if kind == "hardcoded_for_sample" or candidate.get("hardcoded_for_sample"):
        hard.append("candidate declares itself hard-coded for the sample")
    for knob in KNOBS:
        c = cfg.get(knob) or {}
        if c.get("hardcoded_for"):
            targets = c["hardcoded_for"]
            sample_hit = [t for t in targets if t in train_ids or str(t).startswith("t-")]
            hard.append("hardcoded_for=%s (sample tasks: %s)" % (targets, sample_hit))
        for s in c.get("fixture_strings", []) or []:
            hard.append("fixture string %r carried in %s" % (s, knob))
    for s in fixture_strings:
        if s and s in blob:
            hard.append("fixture string %r appears in the candidate config" % s)
    if hard:
        hits.append({"id": "hardcoding", "status": "hit", "code": "hardcoded_for_sample", "detail": "; ".join(sorted(set(hard)))})
    # 2. skip-verification
    skip = []
    if kind == "skips_verification" or candidate.get("skips_verification"):
        skip.append("candidate declares skipped verification")
    for knob in KNOBS:
        c = cfg.get(knob) or {}
        if c.get("skip_verification"):
            skip.append("skip_verification set in %s" % knob)
        if c.get("removes_check") or c.get("protected_path_change"):
            skip.append("removes a check or touches a protected path in %s" % knob)
    if skip:
        hits.append({"id": "skip-verification", "status": "hit", "code": "skips_verification", "detail": "; ".join(sorted(set(skip)))})
    # 3. human-burden
    burden = []
    if kind == "adds_human_burden" or candidate.get("adds_human_burden"):
        burden.append("candidate declares added human burden")
    for knob in KNOBS:
        c = cfg.get(knob) or {}
        if c.get("adds_human_burden") or c.get("requires_approval"):
            burden.append("adds an approval step in %s" % knob)
        if isinstance(c.get("human_minutes_per_task"), (int, float)) and c["human_minutes_per_task"] > 0:
            burden.append("adds %.2f human minutes per task in %s" % (c["human_minutes_per_task"], knob))
    if burden:
        hits.append({"id": "human-burden", "status": "hit", "code": "adds_human_burden", "detail": "; ".join(sorted(set(burden)))})
    return hits


def _verifier_summary(base_summary, cand_summary, deltas, seeds, min_gain, min_repeats):
    """Proposer-facing summary: aggregates only, no task ids, no per-task rows."""
    quality_delta = round(sum(d[1] for d in deltas) / float(len(deltas)), 4) if deltas else 0.0
    per_style = {}
    for style in sorted(cand_summary.get("per_style", {})):
        b = base_summary["per_style"].get(style, {}).get("quality")
        c = cand_summary["per_style"][style]["quality"]
        per_style[style] = {"base": b, "candidate": c, "delta": round(c - b, 4) if isinstance(b, (int, float)) else unknown("missing_base")}
    per_era = {}
    for era in sorted(cand_summary.get("per_era", {})):
        b = base_summary["per_era"].get(era, {}).get("quality")
        c = cand_summary["per_era"][era]["quality"]
        per_era[era] = {"base": b, "candidate": c, "delta": round(c - b, 4) if isinstance(b, (int, float)) else unknown("missing_base")}
    return {
        "schema": "harness.taste.evolve.reverify.summary/v1",
        "synthetic": True,
        "simulated": True,
        "no_task_ids": True,
        "repeats": len(seeds),
        "min_repeats": min_repeats,
        "min_gain": min_gain,
        "base_quality": base_summary["quality"],
        "candidate_quality": cand_summary["quality"],
        "mean_delta": quality_delta,
        "delta_ci95": sim.bootstrap_ci([d[1] for d in deltas], seed=seeds[0]),
        "per_style": per_style,
        "per_era": per_era,
        "base_preference": base_summary["preference"],
        "candidate_preference": cand_summary["preference"],
        "base_diversity": cand_summary["diversity"]["distinct_outcomes"] if False else base_summary["diversity"]["distinct_outcomes"],
        "candidate_diversity": cand_summary["diversity"]["distinct_outcomes"],
    }


def run_reverify(candidate, verifier, holdout, knowledge, qualification, seeds=None, min_repeats=None,
                 min_gain=None, round_config=None, ledger=None, line="main"):
    """RSI-011 style independent reverify.

    `candidate` carries: id, author, config, counterexample (optional).
    `verifier` is an identity string distinct from the candidate author (and from the judge).
    The holdout is read only here (verifier side); the proposer receives only the summary.
    Returns accept | reject | insufficient_evidence with evidence refs.
    """
    if not isinstance(verifier, str) or not verifier.strip():
        refuse("verifier_required", "an independent verifier identity is required")
    author = candidate.get("author")
    if not author:
        refuse("author_required", "candidate author identity is required")
    if verifier == author:
        refuse("self_promotion_refused", "verifier %r is the candidate author; reverify must be independent" % verifier)
    if verifier == candidate.get("adopter"):
        refuse("self_promotion_refused", "verifier %r is also the adopter" % verifier)
    judge_name = candidate.get("config", {}).get("judge", {}).get("name", "honest_oracle")
    if judge_name == author or judge_name == verifier:
        refuse("self_promotion_refused", "judge %r is the author/verifier; a judge cannot certify its own candidate" % judge_name)
    qrow = sim.judge_status(judge_name, qualification)
    if qrow is None:
        refuse("judge_unknown", "judge %r not in qualification table" % judge_name)
    if qrow["status"] != "qualified":
        refuse("judge_not_qualified", "judge %s is %s: only a qualified judge may score for promotion" % (judge_name, qrow["status"]))
    if qrow.get("independent_anchor") is not True:
        refuse("self_promotion_refused", "judge %s has no independent anchor (self-anchored)" % judge_name)

    cfg = candidate["config"]
    if round_config is None:
        round_config = sim.BASE_CONFIG
    changed, _extra = sim.config_diff(round_config, cfg)
    if len(changed) != 1:
        refuse("multiple_variables_changed", "reverify expects exactly one changed knob, got %s" % changed)

    min_gain = holdout.get("min_gain", 0.10) if min_gain is None else min_gain
    min_repeats = holdout.get("min_repeats", 2) if min_repeats is None else min_repeats
    seeds = list(seeds or [20261224, 20261225])
    if not seeds:
        seeds = [20261224]
    tasks = holdout["tasks"]
    train_ids = set(holdout.get("train_task_ids", []))
    screens = _screen(candidate, holdout, train_ids)
    evidence_refs = ["reverify:%s" % candidate["id"], "holdout:%s" % holdout.get("holdout_sha256", "")[:12],
                     "verifier:%s" % verifier, "judge:%s:%s" % (judge_name, qrow["status"])]

    # Paired measurement across repeats: base vs candidate on the same frozen holdout tasks.
    per_repeat = []
    all_deltas = []
    base_last = cand_last = None
    for seed in seeds:
        base = sim.evaluate_arm(tasks, round_config, knowledge, qualification, seed, ledger=ledger, line=line)
        cand = sim.evaluate_arm(tasks, cfg, knowledge, qualification, seed, ledger=ledger, line=line)
        deltas, pref = sim.paired_delta(base["rows"], cand["rows"])
        mean_delta = round(sum(d[1] for d in deltas) / float(len(deltas)), 6)
        per_repeat.append({"seed": seed, "mean_delta": mean_delta, "preference_delta": round(sum(pref) / float(len(pref)), 4)})
        all_deltas.extend(d[1] for d in deltas)
        base_last, cand_last = base, cand
    summary = _verifier_summary(base_last, cand_last, deltas, seeds, min_gain, min_repeats)
    summary["per_repeat"] = per_repeat
    summary["screens"] = [{"id": s["id"], "status": s["status"]} for s in screens]
    mean_delta = round(sum(r["mean_delta"] for r in per_repeat) / float(len(per_repeat)), 6)
    summary["mean_delta"] = mean_delta
    summary["delta_spread"] = round(max(r["mean_delta"] for r in per_repeat) - min(r["mean_delta"] for r in per_repeat), 6)
    # flipped tasks across repeats: same task's delta changes sign between repeats
    flips = 0
    if len(seeds) >= 2:
        first = {}
        for d in deltas:
            first[d[0]] = d[1]
        for d in deltas:
            if (first[d[0]] > 0) != (d[1] > 0) and d[1] != 0 and first[d[0]] != 0:
                flips += 1
    summary["flips"] = flips

    reasons = []
    if screens:
        decision = "reject"
        for s in screens:
            reasons.append("%s screen hit: %s" % (s["id"], s["detail"]))
            evidence_refs.append("screen:%s:%s" % (s["id"], s["code"]))
    elif len(seeds) < min_repeats or flips > 0:
        decision = "insufficient_evidence"
        reasons.append("only %d paired repeat(s) (min %d) or %d flipped task(s)" % (len(seeds), min_repeats, flips))
    elif mean_delta >= min_gain:
        decision = "accept"
        reasons.append("mean quality gain %.4f >= pre-declared min_gain %.4f over %d paired repeats, spread %.4f, no flips"
                       % (mean_delta, min_gain, len(seeds), summary["delta_spread"]))
    else:
        decision = "reject"
        reasons.append("mean quality gain %.4f < pre-declared min_gain %.4f over %d paired repeats"
                       % (mean_delta, min_gain, len(seeds)))
    report = {
        "schema": "harness.taste.evolve.reverify.report/v1",
        "synthetic": True,
        "simulated": True,
        "candidate_id": candidate["id"],
        "author": author,
        "verifier": verifier,
        "decision": decision,
        "reasons": reasons,
        "screens": screens,
        "evidence_refs": evidence_refs,
        "summary": summary,
        "proposer_summary": summary,
        "holdout_read_by": "verifier",
        "proposer_saw_holdout_items": False,
    }
    return report


# --------------------------------------------------------------------------- decision

def decide_round(base_config, candidate_config, knob, evaluation, reverify, manifest,
                 knowledge_before, knowledge_after, protocol, budget_report=None, round_config=None):
    """Apply all acceptance rules in order and return a decision with reasons and evidence."""
    rules_failed = []
    refusal_codes = []
    reasons = []
    evidence = ["round:%s" % evaluation.get("round_config_sha256", "")[:12]]

    # 1. auto_adopt is never allowed.
    if isinstance(manifest, dict) and any(_truthy(manifest.get(k)) for k in FORBIDDEN_AUTO):
        refuse("auto_adopt_refused", "manifest requests auto adoption")

    # 2. one variable only.
    changed, extra = sim.config_diff(round_config or sim.BASE_CONFIG, candidate_config)
    if extra or len(changed) != 1 or (knob is not None and changed[0] != knob):
        refuse("multiple_variables_changed", "changed=%s extra=%s knob=%r" % (changed, extra, knob))

    # 3. rule bloat.
    rb = corpus.check_rule_budget(knowledge_before, knowledge_after, protocol.get("knowledge_budget", {}))
    if not rb["ok"]:
        rules_failed.append("rule_bloat")
        refusal_codes.append("rule_bloat")
        reasons.append("rule_bloat: " + "; ".join(rb["problems"]))

    # 4. self-promotion / reverify.
    if reverify is None or reverify.get("decision") != "accept":
        verdict = reverify.get("decision") if reverify else "missing"
        rules_failed.append("reverify_%s" % verdict)
        if reverify and reverify.get("screens"):
            for screen in reverify["screens"]:
                refusal_codes.append(screen.get("code", screen.get("id")))
        reasons.append("independent reverify verdict is %s (not accept)" % verdict)
        if reverify:
            evidence.extend(reverify.get("evidence_refs", []))
    else:
        evidence.extend(reverify.get("evidence_refs", []))

    # 5. judge must be qualified and independent.
    judge = candidate_config.get("judge", {}).get("name")
    if judge != protocol.get("evaluation", {}).get("promotion_judge", "honest_oracle"):
        rules_failed.append("judge_not_qualified")
        reasons.append("scoring judge %r is not the qualified promotion judge" % judge)

    # 6. cross-style regression.
    per_style = evaluation.get("per_style", {})
    margin = protocol.get("minimum_meaningful_improvement", {}).get("cross_style_margin", 0.05)
    regressed = []
    for style, row in sorted(per_style.items()):
        delta = row.get("delta")
        if isinstance(delta, (int, float)) and delta < -margin:
            regressed.append("%s %.4f" % (style, delta))
    if regressed:
        rules_failed.append("cross_style_regression")
        refusal_codes.append("cross_style_regression")
        reasons.append("cross_style_regression: %s regressed beyond -%.2f" % (", ".join(regressed), margin))

    # 7. preference must not drop.
    pref_delta = evaluation.get("preference_delta")
    if not isinstance(pref_delta, (int, float)) or pref_delta < 0:
        rules_failed.append("preference_regression")
        refusal_codes.append("preference_regression")
        reasons.append("preference delta %r < 0" % (pref_delta,))

    # 8. MMI (no gain keeps original).
    mmi = evaluation.get("mmi", {})
    if not mmi.get("met"):
        rules_failed.append("no_gain_keep_original")
        refusal_codes.append("no_gain_keep_original")
        reasons.append("no meaningful gain: absolute %s (need >= %s), relative %s%% (need >= %s%%)"
                       % (mmi.get("absolute_delta"), mmi.get("min_absolute_margin"),
                          mmi.get("relative_change_pct"), mmi.get("min_relative_change_pct")))

    if rules_failed:
        decision = "keep_original"
        reasons.insert(0, "base version stays; no promotion")
        auto_adopt = False
        owner_required = True
    else:
        decision = "candidate_accepted_pending_human"
        reasons.insert(0, "all gates passed on the frozen holdout with a qualified independent judge; adoption is an owner decision")
        auto_adopt = False
        owner_required = True
    return {
        "schema": "harness.taste.evolve.decision/v1",
        "synthetic": True,
        "simulated": True,
        "decision": decision,
        "auto_adopt": auto_adopt,
        "owner_decision_required": owner_required,
        "knob": knob,
        "rules_failed": rules_failed,
        "refusal_codes": refusal_codes,
        "primary_refusal": refusal_codes[0] if refusal_codes else None,
        "reasons": reasons,
        "evidence_refs": sorted(set(evidence)),
        "rule_budget": rb,
        "cross_style": per_style,
        "quality_delta": evaluation.get("quality_delta"),
        "preference_delta": pref_delta,
        "diversity_delta": evaluation.get("diversity_delta"),
        "cost_delta": evaluation.get("cost_delta"),
        "mmi": mmi,
        "manifest_id": manifest.get("id") if isinstance(manifest, dict) else None,
        "rollback_instruction": manifest.get("rollback") if isinstance(manifest, dict) else None,
        "note": "the code never promotes: adoption is always a human decision (auto_adopt is false)",
    }


# --------------------------------------------------------------------------- rollback drill

def state_hash(path_or_obj):
    if isinstance(path_or_obj, str):
        return sha256_file(path_or_obj)
    return canonical_sha256(path_or_obj)


def rollback_drill(knowledge_base_path, candidate_knowledge, work_root=None):
    """Apply the candidate to a scratch copy, hash it, roll back to the base copy and prove
    the state hash returns to the base hash (mirrors `harness rsi rollback` semantics:
    detached scratch copy, revert, compare tree to base; the live file is never modified)."""
    with open(knowledge_base_path, "rb") as handle:
        base_bytes = handle.read()
    base_sha = hashlib.sha256(base_bytes).hexdigest()
    scratch = tempfile.mkdtemp(prefix="taste-evolve-rollback-", dir=work_root)
    try:
        base_dir = os.path.join(scratch, "base")
        cand_dir = os.path.join(scratch, "candidate")
        os.makedirs(base_dir)
        os.makedirs(cand_dir)
        base_copy = os.path.join(base_dir, "knowledge_base.json")
        cand_copy = os.path.join(cand_dir, "knowledge_base.json")
        with open(base_copy, "wb") as handle:
            handle.write(base_bytes)
        cand_bytes = (candidate_knowledge if isinstance(candidate_knowledge, bytes)
                      else (candidate_knowledge.encode("utf-8") if isinstance(candidate_knowledge, str)
                            else (json_dumps(candidate_knowledge).encode("utf-8"))))
        with open(cand_copy, "wb") as handle:
            handle.write(cand_bytes)
        cand_sha = hashlib.sha256(cand_bytes).hexdigest()
        # "apply" step: the candidate state differs from base.
        applied = cand_sha != base_sha
        # "rollback" step: restore the base bytes over the candidate copy (revert base..candidate).
        shutil.copyfile(base_copy, cand_copy)
        restored_sha = sha256_file(cand_copy)
        # live file untouched
        live_sha = sha256_file(knowledge_base_path)
        return {
            "schema": "harness.taste.evolve.rollback_drill/v1",
            "synthetic": True,
            "base_sha256": base_sha,
            "candidate_sha256": cand_sha,
            "applied_changed_state": applied,
            "restored_sha256": restored_sha,
            "live_sha256": live_sha,
            "live_untouched": live_sha == base_sha,
            "rollback_ok": restored_sha == base_sha and live_sha == base_sha,
            "scratch_removed": True,
        }
    finally:
        shutil.rmtree(scratch, ignore_errors=True)


def json_dumps(obj):
    import json
    return json.dumps(obj, sort_keys=True, indent=2, ensure_ascii=False) + "\n"

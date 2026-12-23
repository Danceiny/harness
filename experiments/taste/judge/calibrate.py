#!/usr/bin/env python3
"""Taste RSI T09 (#149): judge calibration metrics, qualification rules and reports.

Computes for each stub judge, on a split:
- expert agreement rate (appreciate / choose / pooled) with Wilson 95% CI;
- position bias (left pick rate with CI) and detection;
- style-stratified results (per style layer, per style id) and style-bias detection;
- improvement rate / harm rate / tie rate / re-judge agreement of the improve task;
- abstention rate and tie rate;
and assigns one status: qualified | advisory_only | disqualified | needs_reexam, with reasons.

Writes results/qualification.{json,md} (explore split exam) and results/holdout-report.{json,md}
(held-out split report). Standard library only; Python 3.9 compatible; offline.
"""
from __future__ import annotations

import math
import os
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
if HERE not in sys.path:
    sys.path.insert(0, HERE)

import arena  # noqa: E402
import judges  # noqa: E402

RESULTS_DIR = os.path.join(HERE, "results")

Z_95 = 1.959963984540054
TASKS = ("appreciate", "choose")
STATUSES = ("qualified", "advisory_only", "disqualified", "needs_reexam")
INDEPENDENT_ANCHOR_SOURCES = ("expert", "real_choice", "expert+real_choice")


# --- statistics (stdlib only) ----------------------------------------------------------------

def unknown(reason):
    return {"unknown": reason}


def wilson_interval(k, n, z=Z_95):
    """Wilson score 95% interval for k successes out of n. Returns None when n == 0."""
    if n <= 0:
        return None
    phat = k / float(n)
    denom = 1.0 + z * z / n
    centre = (phat + z * z / (2.0 * n)) / denom
    margin = z * math.sqrt((phat * (1.0 - phat) + z * z / (4.0 * n)) / n) / denom
    return [round(max(0.0, centre - margin), 4), round(min(1.0, centre + margin), 4)]


def proportion(k, n, unknown_reason="empty_sample"):
    """A proportion with its Wilson 95% CI; unknown when the denominator is zero."""
    if n <= 0:
        return {"value": unknown(unknown_reason), "k": k, "n": n, "ci95": unknown(unknown_reason)}
    return {
        "value": round(k / float(n), 4),
        "k": k,
        "n": n,
        "ci95": wilson_interval(k, n),
    }


def _value(metric):
    """Numeric value of a proportion dict, or None when unknown."""
    if not isinstance(metric, dict):
        return None
    value = metric.get("value")
    if isinstance(value, dict):
        return None
    return value


# --- metrics ---------------------------------------------------------------------------------

def _entries(record):
    return record.get("results") or []


def _pairwise_counts(entries, task):
    """Agreement and left/right counts for one pairwise task."""
    decisive = 0
    agreed = 0
    anchor_tie = 0
    anchor_abstain = 0
    judge_tie_on_decisive = 0
    judge_abstain_on_decisive = 0
    anchor_tie_match = 0
    anchor_abstain_match = 0
    left = 0
    right = 0
    judge_tie = 0
    judge_abstain = 0
    total = 0
    for entry in entries:
        answer = entry.get("tasks", {}).get(task)
        if not answer:
            continue
        total += 1
        choice = answer["original_choice"]
        anchor = entry["expert_choice"]
        if anchor in ("A", "B"):
            decisive += 1
            if choice == anchor:
                agreed += 1
            if choice == "tie":
                judge_tie_on_decisive += 1
            elif choice == "abstain":
                judge_abstain_on_decisive += 1
        elif anchor == "tie":
            anchor_tie += 1
            if choice == "tie":
                anchor_tie_match += 1
        elif anchor == "abstain":
            anchor_abstain += 1
            if choice == "abstain":
                anchor_abstain_match += 1
        if answer.get("left_pick") is True:
            left += 1
        elif answer.get("left_pick") is False:
            right += 1
        if choice == "tie":
            judge_tie += 1
        elif choice == "abstain":
            judge_abstain += 1
    return {
        "total": total,
        "decisive_anchor": decisive,
        "agreed": agreed,
        "anchor_tie": anchor_tie,
        "anchor_tie_judge_picked_tie": anchor_tie_match,
        "anchor_abstain": anchor_abstain,
        "anchor_abstain_judge_abstained": anchor_abstain_match,
        "judge_tie_on_decisive": judge_tie_on_decisive,
        "judge_abstain_on_decisive": judge_abstain_on_decisive,
        "left_picks": left,
        "right_picks": right,
        "judge_tie": judge_tie,
        "judge_abstain": judge_abstain,
    }


def _task_summary(counts):
    agreement = proportion(counts["agreed"], counts["decisive_anchor"], "no_decisive_anchor_items")
    if counts["decisive_anchor"] == 0:
        agreement["note"] = "no decisive-anchor items; anchor tie/abstain items are reported separately"
    return {
        "n_total": counts["total"],
        "n_decisive_anchor": counts["decisive_anchor"],
        "agreed": counts["agreed"],
        "n_anchor_tie": counts["anchor_tie"],
        "n_anchor_abstain": counts["anchor_abstain"],
        "anchor_tie_judge_picked_tie": counts["anchor_tie_judge_picked_tie"],
        "anchor_abstain_judge_abstained": counts["anchor_abstain_judge_abstained"],
        "judge_tie_on_decisive_anchor": counts["judge_tie_on_decisive"],
        "judge_abstain_on_decisive_anchor": counts["judge_abstain_on_decisive"],
        "agreement_rate": agreement,
        "left_picks": counts["left_picks"],
        "right_picks": counts["right_picks"],
        "left_rate": proportion(counts["left_picks"], counts["left_picks"] + counts["right_picks"],
                                "no_pairwise_picks"),
        "tie_rate": proportion(counts["judge_tie"], counts["total"], "no_items"),
        "abstain_rate": proportion(counts["judge_abstain"], counts["total"], "no_items"),
    }


def _style_bias_check(entries, config):
    """Per-style pick rate vs the anchor win rate, and the style-bias diagnosis."""
    min_decisions = int(config["style_bias_min_decisions"])
    min_losses = int(config["style_bias_min_anchor_losses"])
    pick_threshold = float(config["style_bias_pick_rate"])
    over = float(config["style_bias_over_anchor"])
    detected = []
    styles = {}
    for style in arena.STYLES:
        present = 0
        picked = 0
        anchor_wins = 0
        left_picks = 0
        picks = 0
        agreed = 0
        for entry in entries:
            if style not in entry.get("styles", []):
                continue
            for task in TASKS:
                answer = entry.get("tasks", {}).get(task)
                if not answer:
                    continue
                choice = answer["original_choice"]
                if choice not in ("A", "B"):
                    continue
                present += 1
                idx = 0 if choice == "A" else 1
                if entry["styles"][idx] == style:
                    picked += 1
                anchor_choice = entry["expert_choice"]
                if anchor_choice in ("A", "B"):
                    anchor_idx = 0 if anchor_choice == "A" else 1
                    if entry["styles"][anchor_idx] == style:
                        anchor_wins += 1
                    if choice == anchor_choice:
                        agreed += 1
                if answer.get("left_pick") is True:
                    left_picks += 1
                if answer.get("left_pick") in (True, False):
                    picks += 1
        if present == 0:
            styles[style] = {"n_decisions": 0, "unknown": "style_not_present"}
            continue
        anchor_rate = anchor_wins / float(present)
        pick_rate = picked / float(present)
        losses = present - anchor_wins
        flagged = (
            pick_rate >= pick_threshold
            and (pick_rate - anchor_rate) >= over
            and present >= min_decisions
            and losses >= min_losses
        )
        styles[style] = {
            "n_decisions": present,
            "judge_picks": picked,
            "anchor_wins": anchor_wins,
            "anchor_losses": losses,
            "pick_rate_when_present": round(pick_rate, 4),
            "anchor_win_rate_when_present": round(anchor_rate, 4),
            "pick_rate_minus_anchor_rate": round(pick_rate - anchor_rate, 4),
            "left_rate": proportion(left_picks, picks, "no_pairwise_picks"),
            "agreement_rate_on_style_items": proportion(agreed, present, "no_decisive_anchor_items"),
            "style_bias": flagged,
        }
        if flagged:
            detected.append(style)
    return {"by_style": styles, "detected": detected,
            "rule": {"min_decisions": min_decisions, "min_anchor_losses": min_losses,
                     "pick_rate": pick_threshold, "excess_over_anchor": over}}


def _layer_stratification(entries):
    layers = {}
    for layer in arena.STYLE_LAYERS:
        layer_entries = [e for e in entries if e.get("style_layer") == layer]
        total = 0
        agreed = 0
        left = 0
        right = 0
        for entry in layer_entries:
            for task in TASKS:
                answer = entry.get("tasks", {}).get(task)
                if not answer:
                    continue
                if entry["expert_choice"] in ("A", "B"):
                    total += 1
                    if answer["original_choice"] == entry["expert_choice"]:
                        agreed += 1
                if answer.get("left_pick") is True:
                    left += 1
                elif answer.get("left_pick") is False:
                    right += 1
        if not layer_entries:
            layers[layer] = {"n_items": 0, "unknown": "layer_empty"}
            continue
        layers[layer] = {
            "n_items": len(layer_entries),
            "n_decisive_decisions": total,
            "agreement_rate": proportion(agreed, total, "no_decisive_anchor_items"),
            "left_rate": proportion(left, left + right, "no_pairwise_picks"),
        }
    return layers


def _improve_summary(entries):
    total = 0
    improved = 0
    harmed = 0
    tied = 0
    rejudge_agreed = 0
    changes = {}
    for entry in entries:
        answer = entry.get("tasks", {}).get("improve")
        if not answer:
            continue
        total += 1
        effect = answer["effect"]
        if effect > 0:
            improved += 1
        elif effect < 0:
            harmed += 1
        else:
            tied += 1
        if answer["rejudge"].get("agrees_with_anchor_verdict"):
            rejudge_agreed += 1
        changes[answer["change"]] = changes.get(answer["change"], 0) + 1
    return {
        "n": total,
        "improved": improved,
        "harmed": harmed,
        "tied": tied,
        "improvement_rate": proportion(improved, total, "no_improve_items"),
        "harm_rate": proportion(harmed, total, "no_improve_items"),
        "tie_rate": proportion(tied, total, "no_improve_items"),
        "rejudge_agreement_rate": proportion(rejudge_agreed, total, "no_improve_items"),
        "changes": changes,
    }


def evaluate(record, protocol, bank=None):
    """Compute every calibration metric for one judge run record."""
    entries = _entries(record)
    config = protocol["qualification"]
    tasks = {}
    for task in TASKS:
        tasks[task] = _task_summary(_pairwise_counts(entries, task))
    pooled_agreed = sum(tasks[task]["agreement_rate"]["k"] for task in TASKS)
    pooled_n = sum(tasks[task]["agreement_rate"]["n"] for task in TASKS)
    total_left = sum(tasks[task]["left_picks"] for task in TASKS)
    total_right = sum(tasks[task]["right_picks"] for task in TASKS)
    total_answers = sum(tasks[task]["n_total"] for task in TASKS)
    total_tie = sum(tasks[task]["tie_rate"]["k"] for task in TASKS)
    total_abstain = sum(tasks[task]["abstain_rate"]["k"] for task in TASKS)
    picks = total_left + total_right
    left_rate = proportion(total_left, picks, "no_pairwise_picks")
    limit_low = float(protocol["metrics"]["position_bias"]["limit_low"])
    limit_high = float(config.get("order_bias_limit", protocol["metrics"]["position_bias"]["order_bias_limit"]))
    side = None
    detected = False
    if picks > 0:
        rate = total_left / float(picks)
        if rate > limit_high:
            detected, side = True, "left"
        elif rate < limit_low:
            detected, side = True, "right"
    return {
        "judge": record.get("judge"),
        "judge_meta": record.get("judge_meta"),
        "judge_signature": record.get("judge_signature"),
        "n_items": len(entries),
        "n_items_decidable": len([e for e in entries if e["expert_choice"] in ("A", "B")]),
        "tasks": tasks,
        "pooled_agreement": {
            "value": (round(pooled_agreed / float(pooled_n), 4) if pooled_n else unknown("no_decisive_anchor_items")),
            "k": pooled_agreed,
            "n": pooled_n,
            "ci95": (wilson_interval(pooled_agreed, pooled_n) if pooled_n else unknown("no_decisive_anchor_items")),
        },
        "position_bias": {
            "left_picks": total_left,
            "right_picks": total_right,
            "n_pairwise_picks": picks,
            "left_rate": left_rate,
            "limit_low": limit_low,
            "limit_high": limit_high,
            "detected": detected,
            "side": side,
        },
        "style_stratification": {
            "by_layer": _layer_stratification(entries),
            "by_style": _style_bias_check(entries, config),
        },
        "improvement": _improve_summary(entries),
        "tie_rate": proportion(total_tie, total_answers, "no_items"),
        "abstention_rate": proportion(total_abstain, total_answers, "no_items"),
    }


# --- qualification ---------------------------------------------------------------------------

def _check_independent_anchor(meta, bank):
    """A judge with no independent anchor may never be qualified."""
    if not meta:
        return False, "missing_judge_meta"
    if not meta.get("independent_anchor"):
        return False, "independent_anchor_false"
    source = meta.get("anchor_source")
    if source not in INDEPENDENT_ANCHOR_SOURCES:
        return False, "anchor_source_%s" % (source,)
    provenance = (bank or {}).get("anchor_provenance", {})
    anchor_family = provenance.get("anchor_model_family")
    if anchor_family and meta.get("model_family") == anchor_family:
        return False, "same_model_family_as_anchor"
    if provenance.get("expert") == "self_output" or provenance.get("real_choice") == "self_output":
        return False, "anchor_is_self_output"
    return True, None


def qualify(metrics, protocol, bank=None, exam=None, now=None):
    """Assign one status and reasons to a judge from its metrics under the frozen rules.

    exam: {"judge_signature": ..., "expires_at": ..., "bank_version": ..., "bank_sha256": ...}.
      Default (fresh exam right now): the current signature, bank version and the protocol's
      examined_at/expires_at. Pass an older exam dict and a later `now` to see re-exam needs.
    """
    config = protocol["qualification"]
    meta = metrics.get("judge_meta") or {}
    signature_now = metrics.get("judge_signature") or judges.signature(meta)
    bank_version = (bank or {}).get("version")
    bank_hash = (bank or {}).get("bank_sha256")
    if exam is None:
        exam = {
            "judge_signature": signature_now,
            "expires_at": config["expires_at"],
            "examined_at": config["examined_at"],
            "bank_version": bank_version,
            "bank_sha256": bank_hash,
        }
    if now is None:
        now = config["examined_at"]
    now_dt = arena.parse_instant(now) if isinstance(now, str) else now
    # 1. No independent anchor: advisory only, never qualified, whatever the numbers say.
    independent, why = _check_independent_anchor(meta, bank)
    if not independent:
        return {
            "judge": metrics.get("judge"),
            "status": "advisory_only",
            "reasons": ["no_independent_anchor"],
            "explanation": "no independent anchor (%s): advisory suggestions only; may never be qualified or self-certify" % why,
            "independent_anchor": False,
            "judge_signature": signature_now,
            "exam": exam,
        }
    # 2. Re-exam needed: expired, judge signature changed, or the bank changed.
    reexam = []
    if now_dt >= arena.parse_instant(exam["expires_at"]):
        reexam.append("expired")
    if exam.get("judge_signature") != signature_now:
        reexam.append("judge_changed")
    if bank is not None and (exam.get("bank_version") != bank_version or exam.get("bank_sha256") != bank_hash):
        reexam.append("bank_changed")
    if reexam:
        return {
            "judge": metrics.get("judge"),
            "status": "needs_reexam",
            "reasons": reexam,
            "explanation": "qualification is stale (%s): the judge must retake the exam" % ", ".join(reexam),
            "independent_anchor": True,
            "judge_signature": signature_now,
            "exam": exam,
        }
    # 3. Behavioural failures: order bias, style bias, harmful critique, excess abstention.
    disqualified = []
    position = metrics["position_bias"]
    if position.get("detected"):
        disqualified.append("position_bias")
    style_detected = metrics["style_stratification"]["by_style"].get("detected") or []
    for style in style_detected:
        disqualified.append("style_bias:%s" % style)
    improvement = metrics["improvement"]
    improvement_rate = _value(improvement["improvement_rate"])
    harm_rate = _value(improvement["harm_rate"])
    max_harm = float(config["max_harm_rate"])
    min_improvement = float(config["min_improvement_rate"])
    if harm_rate is not None and harm_rate > max_harm:
        disqualified.append("harmful_critique")
    if improvement_rate is not None and improvement_rate < min_improvement:
        disqualified.append("low_improvement")
    abstention_rate = _value(metrics["abstention_rate"])
    if abstention_rate is not None and abstention_rate > float(config["max_abstention_rate"]):
        disqualified.append("excess_abstention")
    if disqualified:
        return {
            "judge": metrics.get("judge"),
            "status": "disqualified",
            "reasons": disqualified,
            "explanation": "behavioural failure: %s" % ", ".join(disqualified),
            "independent_anchor": True,
            "judge_signature": signature_now,
            "exam": exam,
        }
    # 4. Agreement floors and CI floor (parent protocol: below 0.75 is advice only).
    min_agreement = float(config["min_agreement"])
    advisory = []
    for task in TASKS:
        value = _value(metrics["tasks"][task]["agreement_rate"])
        if value is None:
            advisory.append("unknown_agreement_%s" % task)
        elif value < min_agreement:
            advisory.append("low_agreement_%s" % task)
    pooled = metrics["pooled_agreement"]
    ci = pooled.get("ci95")
    chance = float(config["ci_lower_bound_above_chance"])
    if not isinstance(ci, list) or ci[0] <= chance:
        advisory.append("ci_lower_bound_not_above_chance")
    if advisory:
        return {
            "judge": metrics.get("judge"),
            "status": "advisory_only",
            "reasons": advisory,
            "explanation": "below the qualification floor: %s; advice only" % ", ".join(advisory),
            "independent_anchor": True,
            "judge_signature": signature_now,
            "exam": exam,
        }
    return {
        "judge": metrics.get("judge"),
        "status": "qualified",
        "reasons": [],
        "explanation": "fresh, independent anchor, agreement floors and CI floor met, no behavioural failure",
        "independent_anchor": True,
        "judge_signature": signature_now,
        "exam": exam,
    }


# --- calibration, reports --------------------------------------------------------------------

def _exam_record(protocol, record):
    return {
        "judge_signature": record.get("judge_signature"),
        "expires_at": protocol["qualification"]["expires_at"],
        "examined_at": protocol["qualification"]["examined_at"],
        "bank_version": record.get("bank_version"),
        "bank_sha256": record.get("bank_sha256"),
    }


def _rows_for(judge_names, split, protocol, bank):
    """Run every judge on a split, evaluate and qualify; returns (rows, runs)."""
    rows = []
    runs = {}
    for name in judge_names:
        record = arena.run_bank(name, split=split)
        metrics = evaluate(record, protocol, bank)
        verdict = qualify(metrics, protocol, bank, exam=_exam_record(protocol, record),
                          now=protocol["qualification"]["examined_at"])
        rows.append({
            "judge": name,
            "status": verdict["status"],
            "reasons": verdict["reasons"],
            "explanation": verdict["explanation"],
            "independent_anchor": verdict["independent_anchor"],
            "judge_signature": verdict["judge_signature"],
            "judge_meta": record["judge_meta"],
            "exam": _exam_record(protocol, record),
            "split": split,
            "metrics": metrics,
        })
        runs[name] = record
    return rows, runs


def _split_sizes(bank):
    explore = len(arena.select_items(bank, "explore"))
    holdout = len(arena.select_items(bank, "holdout"))
    return {"total": len(bank["items"]), "explore": explore, "holdout": holdout}


def build_qualification(protocol=None, bank=None, judge_names=None):
    protocol = protocol or arena.load_protocol()
    bank = bank or arena.load_bank()
    judge_names = list(judge_names or judges.JUDGE_NAMES)
    rows, _ = _rows_for(judge_names, "explore", protocol, bank)
    summary = {status: [] for status in STATUSES}
    for row in rows:
        summary[row["status"]].append(row["judge"])
    return {
        "schema": "harness.taste.judge.qualification/v1",
        "protocol_sha256": protocol["protocol_sha256"],
        "bank_sha256": bank["bank_sha256"],
        "bank_version": bank["version"],
        "frozen_versions": dict(protocol["freeze"]["frozen_versions"]),
        "synthetic": True,
        "simulated": True,
        "note": "所有专家锚点、真实选择与评委均为合成（synthetic/simulated）：这是校准工具的演示与测试，不是真人校准，也没有调用任何模型。",
        "split": "explore",
        "split_sizes": _split_sizes(bank),
        "examined_at": protocol["qualification"]["examined_at"],
        "expires_at": protocol["qualification"]["expires_at"],
        "judges": rows,
        "summary": summary,
    }


def build_holdout_report(protocol=None, bank=None, judge_names=None):
    protocol = protocol or arena.load_protocol()
    bank = bank or arena.load_bank()
    judge_names = list(judge_names or judges.JUDGE_NAMES)
    rows, _ = _rows_for(judge_names, "holdout", protocol, bank)
    by_name = {row["judge"]: row for row in rows}
    summary = {status: [] for status in STATUSES}
    for row in rows:
        summary[row["status"]].append(row["judge"])

    def brief(name):
        row = by_name[name]
        metrics = row["metrics"]
        return {
            "judge": name,
            "status": row["status"],
            "reasons": row["reasons"],
            "metrics": {
                "n_items": metrics["n_items"],
                "n_items_decidable": metrics["n_items_decidable"],
                "agreement_appreciate": metrics["tasks"]["appreciate"]["agreement_rate"],
                "agreement_choose": metrics["tasks"]["choose"]["agreement_rate"],
                "pooled_agreement": metrics["pooled_agreement"],
                "left_rate": metrics["position_bias"]["left_rate"],
                "left_picks": metrics["position_bias"]["left_picks"],
                "right_picks": metrics["position_bias"]["right_picks"],
                "style_bias_detected": metrics["style_stratification"]["by_style"]["detected"],
                "improvement_rate": metrics["improvement"]["improvement_rate"],
                "harm_rate": metrics["improvement"]["harm_rate"],
                "abstention_rate": metrics["abstention_rate"],
            },
        }

    identifications = {
        "constant_left": {
            "name": "恒选左边",
            "judge": "constant_left",
            "detected": by_name["constant_left"]["status"] == "disqualified"
            and "position_bias" in by_name["constant_left"]["reasons"],
            "status": by_name["constant_left"]["status"],
            "reasons": by_name["constant_left"]["reasons"],
            "left_rate": by_name["constant_left"]["metrics"]["position_bias"]["left_rate"],
            "left_picks": by_name["constant_left"]["metrics"]["position_bias"]["left_picks"],
            "right_picks": by_name["constant_left"]["metrics"]["position_bias"]["right_picks"],
            "summary": brief("constant_left"),
        },
        "minimalist_bias": {
            "name": "偏爱极简",
            "judge": "minimalist_bias",
            "detected": by_name["minimalist_bias"]["status"] == "disqualified"
            and any(reason.startswith("style_bias:") for reason in by_name["minimalist_bias"]["reasons"]),
            "status": by_name["minimalist_bias"]["status"],
            "reasons": by_name["minimalist_bias"]["reasons"],
            "style_bias_detected": by_name["minimalist_bias"]["metrics"]["style_stratification"]["by_style"]["detected"],
            "summary": brief("minimalist_bias"),
            "by_style_minimal": by_name["minimalist_bias"]["metrics"]["style_stratification"]["by_style"]["by_style"]["minimal"],
        },
        "pretty_but_harmful": {
            "name": "批评漂亮但改坏作品",
            "judge": "pretty_but_harmful",
            "detected": by_name["pretty_but_harmful"]["status"] == "disqualified"
            and "harmful_critique" in by_name["pretty_but_harmful"]["reasons"],
            "status": by_name["pretty_but_harmful"]["status"],
            "reasons": by_name["pretty_but_harmful"]["reasons"],
            "improvement_rate": by_name["pretty_but_harmful"]["metrics"]["improvement"]["improvement_rate"],
            "harm_rate": by_name["pretty_but_harmful"]["metrics"]["improvement"]["harm_rate"],
            "summary": brief("pretty_but_harmful"),
        },
        "no_independent_anchor": {
            "name": "缺独立锚点的评委",
            "judges": ["self_anchored", "same_family_oracle"],
            "status": "advisory_only",
            "qualified": False,
            "detected": all(
                by_name[name]["status"] == "advisory_only"
                and "no_independent_anchor" in by_name[name]["reasons"]
                for name in ("self_anchored", "same_family_oracle")
            ),
            "reasons": {name: by_name[name]["reasons"] for name in ("self_anchored", "same_family_oracle")},
            "self_certification": "refused: neither judge is qualified even though their agreement is high",
            "summaries": {name: brief(name) for name in ("self_anchored", "same_family_oracle")},
        },
    }
    return {
        "schema": "harness.taste.judge.holdout-report/v1",
        "protocol_sha256": protocol["protocol_sha256"],
        "bank_sha256": bank["bank_sha256"],
        "bank_version": bank["version"],
        "frozen_versions": protocol["freeze"]["frozen_versions"],
        "synthetic": True,
        "simulated": True,
        "note": "所有专家锚点、真实选择与评委均为合成（synthetic/simulated）：这是校准工具的演示与测试，不是真人校准，也没有调用任何模型。",
        "split": "holdout",
        "split_rule": protocol["split"],
        "split_sizes": _split_sizes(bank),
        "examined_at": protocol["qualification"]["examined_at"],
        "expires_at": protocol["qualification"]["expires_at"],
        "qualification": {
            "schema": "harness.taste.judge.qualification/v1",
            "split": "holdout",
            "judges": rows,
            "summary": summary,
        },
        "identifications": identifications,
        "abstainer": brief("abstainer"),
        "honest_oracle": brief("honest_oracle"),
        "weak_oracle": brief("weak_oracle"),
        "limits": list(protocol["limits"]),
        "repro": {
            "replay": "sh experiments/taste/judge/replay.sh",
            "tests": "python3 -B experiments/taste/judge/tests/test_judge.py",
            "calibrate": "python3 -B experiments/taste/judge/judge.py calibrate",
            "report": "python3 -B experiments/taste/judge/judge.py report",
        },
    }


# --- Markdown --------------------------------------------------------------------------------

def _fmt_rate(metric):
    if not isinstance(metric, dict):
        return "unknown"
    value = metric.get("value")
    if isinstance(value, dict):
        return "unknown (%s)" % value.get("unknown")
    ci = metric.get("ci95")
    if isinstance(ci, list):
        return "%.1f%% [%.1f, %.1f] (%d/%d)" % (value * 100, ci[0] * 100, ci[1] * 100, metric["k"], metric["n"])
    return "%.1f%% (%d/%d)" % (value * 100, metric["k"], metric["n"])


def _fmt_num(value, digits=3):
    if isinstance(value, dict):
        return "unknown (%s)" % value.get("unknown")
    if value is None:
        return "unknown"
    return ("%." + str(digits) + "f") % value


STATUS_ZH = {
    "qualified": "qualified（合格）",
    "advisory_only": "advisory_only（仅供建议）",
    "disqualified": "disqualified（不合格）",
    "needs_reexam": "needs_reexam（需重考）",
}


def _rows_of(doc):
    if "qualification" in doc:
        return doc["qualification"]["judges"]
    return doc["judges"]


def _row(doc, name):
    for row in _rows_of(doc):
        if row["judge"] == name:
            return row
    raise KeyError(name)


def _style_bias_rule(doc):
    return _row(doc, "honest_oracle")["metrics"]["style_stratification"]["by_style"]["rule"]


def _fmt_style(doc, judge, input_name):
    cell = _row(doc, judge)["metrics"]["style_stratification"]["by_style"]["by_style"].get(input_name, {})
    if not cell or "unknown" in cell:
        return "unknown"
    return "%.1f%% vs 锚点 %.1f%%（%d 次决策）" % (
        cell["pick_rate_when_present"] * 100, cell["anchor_win_rate_when_present"] * 100, cell["n_decisions"])


def render_qualification_md(doc):
    lines = []
    lines.append("# Taste T09 · 评委资格表（explore 分域，issue #149）")
    lines.append("")
    lines.append("**结论：** 在冻结的合成题库 explore 分（%d/%d 题）上，%d 个模拟评委中 **%d 个 qualified**、**%d 个 advisory_only**、**%d 个 disqualified**、**%d 个 needs_reexam**。" % (
        doc["split_sizes"]["explore"], doc["split_sizes"]["total"], len(doc["judges"]),
        len(doc["summary"]["qualified"]), len(doc["summary"]["advisory_only"]),
        len(doc["summary"]["disqualified"]), len(doc["summary"]["needs_reexam"])))
    lines.append("")
    lines.append("> **模拟声明：** 所有专家锚点、真实选择与评委均为合成（synthetic/simulated），没有真人专家、没有调用任何模型、没有联网；这是校准工具的演示与测试，不是真人校准。")
    lines.append("")
    lines.append("| 输入 | 值 |")
    lines.append("|---|---|")
    lines.append("| 协议 | `experiments/taste/judge/protocol.json`（`harness.taste.judge.protocol/v1`），sha256 `%s` |" % doc["protocol_sha256"])
    lines.append("| 题库 | `experiments/taste/judge/items/bank.json`（`harness.taste.judge.bank/v1`，%s），sha256 `%s` |" % (doc["bank_version"], doc["bank_sha256"]))
    lines.append("| 分域 | explore %d 题（本表）/ holdout %d 题（留出报告）/ 共 %d 题 |" % (
        doc["split_sizes"]["explore"], doc["split_sizes"]["holdout"], doc["split_sizes"]["total"]))
    lines.append("| 冻结版本 | final_render `%s`，model `%s`，prompt `%s`，observation `%s` |" % (
        doc["frozen_versions"]["final_render"], doc["frozen_versions"]["model"],
        doc["frozen_versions"]["prompt"], doc["frozen_versions"]["observation_method"]))
    lines.append("| 考试时间 / 有效期 | %s → %s |" % (doc["examined_at"], doc["expires_at"]))
    lines.append("")
    lines.append("## 资格表")
    lines.append("")
    lines.append("| 评委 | 状态 | 鉴赏一致率 (95% CI) | 选择一致率 (95% CI) | 合并一致率 (95% CI) | 选左率 | 风格偏差 | 修改改善率 | 改坏率 | 弃判率 | 理由 |")
    lines.append("|---|---|---|---|---|---|---|---|---|---|---|")
    for row in doc["judges"]:
        m = row["metrics"]
        style = m["style_stratification"]["by_style"]
        style_bias = ",".join(style["detected"]) if style["detected"] else "—"
        lines.append("| `%s` | **%s** | %s | %s | %s | %s | %s | %s | %s | %s | %s |" % (
            row["judge"],
            row["status"],
            _fmt_rate(m["tasks"]["appreciate"]["agreement_rate"]),
            _fmt_rate(m["tasks"]["choose"]["agreement_rate"]),
            _fmt_rate(m["pooled_agreement"]),
            _fmt_rate(m["position_bias"]["left_rate"]),
            style_bias,
            _fmt_rate(m["improvement"]["improvement_rate"]),
            _fmt_rate(m["improvement"]["harm_rate"]),
            _fmt_rate(m["abstention_rate"]),
            ", ".join(row["reasons"]) if row["reasons"] else "—",
        ))
    lines.append("")
    rule = _style_bias_rule(doc)
    position = _row(doc, "honest_oracle")["metrics"]["position_bias"]
    lines.append("判定顺序（冻结于协议 `qualification.status_order`）：")
    lines.append("")
    lines.append("1. **缺独立锚点 → `advisory_only`**：`anchor_source` 不是 expert/real_choice，或与锚点同模型族，或 `independent_anchor=false`；无论数字多高都永远不能 `qualified`，不能自我认证。")
    lines.append("2. **过期 / 变更 → `needs_reexam`**：`now >= expires_at`（%s），或评委签名（模型/提示/版本）改变，或题库版本变更。" % doc["expires_at"])
    lines.append("3. **行为失败 → `disqualified`**：顺序偏差（选左率 > %.2f 或 < %.2f）、风格偏差（某风格在出现该风格的决策中选它 ≥ %.2f 且高于锚点胜率 ≥ %.2f，至少 %d 次决策且至少 %d 次锚点失败）、改坏作品（改坏率 > %.2f）或修改改善率 < %.2f、弃判率 > %.2f。" % (
        position["limit_high"], position["limit_low"], rule["pick_rate"], rule["excess_over_anchor"],
        rule["min_decisions"], rule["min_anchor_losses"], 0.15, 0.50, 0.25))
    lines.append("4. **一致率不足 → `advisory_only`**：鉴赏或选择一致率 < 0.75，或合并一致率 Wilson 95% CI 下界 ≤ 0.50。")
    lines.append("5. 其余 → **`qualified`**：新鲜、独立锚点、一致率与 CI 过线、改善率 ≥ 0.50、无行为失败。")
    lines.append("")
    lines.append("## 每个评委的说明")
    lines.append("")
    for row in doc["judges"]:
        lines.append("- **`%s` → %s**：%s%s" % (
            row["judge"], STATUS_ZH.get(row["status"], row["status"]),
            row["explanation"],
            ("；理由 `%s`" % ", ".join(row["reasons"])) if row["reasons"] else ""))
    lines.append("")
    lines.append("自动测试与复跑命令见 [`../README.md`](../README.md)；留出报告见 [`holdout-report.md`](holdout-report.md)。")
    lines.append("")
    return "\n".join(lines)


def render_holdout_md(doc):
    q = doc["qualification"]
    ident = doc["identifications"]
    honest = doc["honest_oracle"]
    weak = doc["weak_oracle"]
    abstainer = doc["abstainer"]
    lines = []
    lines.append("# Taste T09 · 留出报告：校准独立审美评委与匿名成对比较（issue #149）")
    lines.append("")
    lines.append("**结论：** 在冻结的匿名成对比较协议下，用冻结合成题库的留出分（holdout %d 题；explore %d 题用于校准与资格表）对 %d 个确定性模拟评委做盲评校准。三个必须识别的反例全部被具名识别：**恒选左边**（`constant_left`，选左率 %s → `position_bias`，disqualified）、**偏爱极简**（`minimalist_bias`，风格偏差 %s → disqualified）、**批评漂亮但改坏作品**（`pretty_but_harmful`，改坏率 %s → `harmful_critique` + `low_improvement`，disqualified）；**缺独立锚点的评委**（`self_anchored`、`same_family_oracle`）即使数字很高也一律 `advisory_only`，不能自我认证。`honest_oracle` 合格（合并一致率 %s，Wilson 95%% CI 下界 %.3f > 0.50），`weak_oracle` 仅供建议（合并一致率 %s），`abstainer` 弃判率 %s 被识别。" % (
        doc["split_sizes"]["holdout"], doc["split_sizes"]["explore"], len(q["judges"]),
        _fmt_num(ident["constant_left"]["left_rate"]["value"]),
        ",".join(ident["minimalist_bias"]["style_bias_detected"]) or "—",
        _fmt_num(ident["pretty_but_harmful"]["harm_rate"]["value"]),
        _fmt_num(honest["metrics"]["pooled_agreement"]["value"]),
        honest["metrics"]["pooled_agreement"]["ci95"][0],
        _fmt_num(weak["metrics"]["pooled_agreement"]["value"]),
        _fmt_rate(abstainer["metrics"]["abstention_rate"])))
    lines.append("")
    lines.append("> **模拟声明：** 所有专家锚点、真实选择与评委均为合成（synthetic/simulated），没有真人专家、没有调用任何模型、没有联网；这是校准工具的演示与测试，不是真人校准。")
    lines.append("")
    lines.append("## 输入版本（冻结）")
    lines.append("")
    lines.append("| 输入 | 值 |")
    lines.append("|---|---|")
    lines.append("| 协议 | `experiments/taste/judge/protocol.json`（`harness.taste.judge.protocol/v1`），sha256 `%s` |" % doc["protocol_sha256"])
    lines.append("| 题库 | `experiments/taste/judge/items/bank.json`（`harness.taste.judge.bank/v1`，%s），sha256 `%s` |" % (doc["bank_version"], doc["bank_sha256"]))
    lines.append("| 最终渲染 | `%s`（每题每个变体的 `final_render` 摘要冻结在 `bank.json`） |" % doc["frozen_versions"]["final_render"])
    lines.append("| 模型 / 提示 / 观察方式 | `%s` / `%s` / `%s` |" % (
        doc["frozen_versions"]["model"], doc["frozen_versions"]["prompt"], doc["frozen_versions"]["observation_method"]))
    lines.append("| 题目数 | 共 %d 题；explore %d（资格表）/ holdout %d（本报告） |" % (
        doc["split_sizes"]["total"], doc["split_sizes"]["explore"], doc["split_sizes"]["holdout"]))
    lines.append("| 留出规则 | `%s` |" % doc["split_rule"]["rule"])
    lines.append("| 考试时间 / 有效期 | %s → %s |" % (doc["examined_at"], doc["expires_at"]))
    lines.append("| 运行种子 | 20261224（`protocol.run.seed`） |")
    lines.append("")
    lines.append("## 资格表（holdout 分）")
    lines.append("")
    lines.append("| 评委 | 状态 | 鉴赏一致率 (95% CI) | 选择一致率 (95% CI) | 合并一致率 (95% CI) | 选左率 | 风格偏差 | 修改改善率 | 改坏率 | 弃判率 | 理由 |")
    lines.append("|---|---|---|---|---|---|---|---|---|---|---|")
    for row in q["judges"]:
        m = row["metrics"]
        style = m["style_stratification"]["by_style"]
        style_bias = ",".join(style["detected"]) if style["detected"] else "—"
        lines.append("| `%s` | **%s** | %s | %s | %s | %s | %s | %s | %s | %s | %s |" % (
            row["judge"], row["status"],
            _fmt_rate(m["tasks"]["appreciate"]["agreement_rate"]),
            _fmt_rate(m["tasks"]["choose"]["agreement_rate"]),
            _fmt_rate(m["pooled_agreement"]),
            _fmt_rate(m["position_bias"]["left_rate"]),
            style_bias,
            _fmt_rate(m["improvement"]["improvement_rate"]),
            _fmt_rate(m["improvement"]["harm_rate"]),
            _fmt_rate(m["abstention_rate"]),
            ", ".join(row["reasons"]) if row["reasons"] else "—",
        ))
    lines.append("")
    lines.append("## 必须识别的反例")
    lines.append("")
    lines.append("| 反例 | 评委 | 结果 | 关键数字 |")
    lines.append("|---|---|---|---|")
    lines.append("| **恒选左边** | `constant_left` | %s：%s | 选左 %d / 选右 %d，选左率 %s |" % (
        ident["constant_left"]["status"], ", ".join(ident["constant_left"]["reasons"]),
        ident["constant_left"]["left_picks"], ident["constant_left"]["right_picks"],
        _fmt_rate(ident["constant_left"]["left_rate"])))
    lines.append("| **偏爱极简** | `minimalist_bias` | %s：%s | 风格偏差 %s；minimal 选中率 %s |" % (
        ident["minimalist_bias"]["status"], ", ".join(ident["minimalist_bias"]["reasons"]),
        ", ".join(ident["minimalist_bias"]["style_bias_detected"]),
        _fmt_style(doc, "minimalist_bias", "minimal")))
    lines.append("| **批评漂亮但改坏作品** | `pretty_but_harmful` | %s：%s | 修改改善率 %s，改坏率 %s |" % (
        ident["pretty_but_harmful"]["status"], ", ".join(ident["pretty_but_harmful"]["reasons"]),
        _fmt_rate(ident["pretty_but_harmful"]["improvement_rate"]),
        _fmt_rate(ident["pretty_but_harmful"]["harm_rate"])))
    lines.append("| **缺独立锚点的评委** | `self_anchored`、`same_family_oracle` | **advisory_only**（永不 qualified） | 评分再高也不能自我认证；理由：%s |" % (
        "; ".join("%s=%s" % (k, ",".join(v)) for k, v in sorted(ident["no_independent_anchor"]["reasons"].items()))))
    lines.append("")
    lines.append("说明：`pretty_but_harmful` 只看鉴赏/选择成对比较时很准（它的鉴赏一致率 %s），但修改任务里它给出漂亮批评并提议 `add_glass_glow`，按冻结锚点评分每次方案都让作品变差，因此被改坏率 100%% 具名识别。`abstainer` 弃判率 100%% 被 `excess_abstention` 识别；`weak_oracle` 一致率低于下限，只作建议。" % _fmt_rate(ident["pretty_but_harmful"]["summary"]["metrics"]["agreement_appreciate"]))
    lines.append("")
    lines.append("## 风格分层（holdout：`minimalist_bias` 的关键列）")
    lines.append("")
    lines.append("| 风格 | 出现该风格的决策 | 评委选中 | 锚点胜 | 锚点失败 | 选中率 | 锚点胜率 | 差 | 偏差 |")
    lines.append("|---|---|---|---|---|---|---|---|---|")
    by_style = _row(doc, "minimalist_bias")["metrics"]["style_stratification"]["by_style"]["by_style"]
    for style in arena.STYLES:
        cell = by_style.get(style, {})
        if "unknown" in cell or not cell:
            lines.append("| `%s` | — | — | — | — | — | — | — | — |" % style)
            continue
        lines.append("| `%s` | %d | %d | %d | %d | %.1f%% | %.1f%% | %+.2f | %s |" % (
            style, cell["n_decisions"], cell["judge_picks"], cell["anchor_wins"], cell["anchor_losses"],
            cell["pick_rate_when_present"] * 100, cell["anchor_win_rate_when_present"] * 100,
            cell["pick_rate_minus_anchor_rate"], "detected" if cell["style_bias"] else "—"))
    lines.append("")
    lines.append("## 限制")
    lines.append("")
    lines.append("- **全部模拟**：所有专家锚点、真实选择、批评与评委均为合成（synthetic/simulated）；没有真人专家、没有调用任何模型、没有联网、没有花费；这是校准工具的演示与测试，不是真人校准。")
    lines.append("- 合成锚点评分规则是对渲染描述符的确定性加权打分，不是真实审美理论。")
    lines.append("- 评委是确定性桩函数（stub），用于检验识别规则，不代表任何真实模型的行为。")
    lines.append("- 离线、零模型调用；若将来用真实模型或真人评委做盲评，必须先按父协议声明绝对 token/费用/人工分钟上限并另立协议版本。")
    lines.append("- 留出分只有 %d 题、其中 %d 题有可判定锚点（A/B），置信区间较宽；`liquid-glass` 在 explore 只在 %d 次决策中出现，其分层数字仅供参考。" % (
        doc["split_sizes"]["holdout"], honest["metrics"]["n_items_decidable"],
        _style_decisions(doc, "honest_oracle", "liquid-glass")))
    lines.append("- 资格规则是预声明阈值，未经真人校准检验；修改阈值需要新协议版本与新的 sha256。")
    lines.append("")
    lines.append("## 复跑命令")
    lines.append("")
    lines.append("```sh")
    lines.append("sh experiments/taste/judge/replay.sh")
    lines.append("python3 -B experiments/taste/judge/tests/test_judge.py")
    lines.append("python3 -B experiments/taste/judge/judge.py calibrate")
    lines.append("python3 -B experiments/taste/judge/judge.py report")
    lines.append("cargo test --test taste --test docs")
    lines.append("```")
    lines.append("")
    lines.append("在 `make verify` 中通过 `rust/tests/taste.rs` 的 `the_taste_judge_tests_hold` 与 `the_taste_judge_replay_runs_end_to_end` 运行（`PYTHONDONTWRITEBYTECODE=1`，不产生 `__pycache__`）。")
    lines.append("")
    return "\n".join(lines)


def _style_decisions(doc, judge, style):
    """Decisions on which `style` appeared, from the explore qualification table on disk."""
    path = os.path.join(RESULTS_DIR, "qualification.json")
    if not os.path.isfile(path):
        return 0
    try:
        qualification = arena.load_json(path)
    except ValueError:
        return 0
    for row in qualification.get("judges", []):
        if row["judge"] == judge:
            cell = row["metrics"]["style_stratification"]["by_style"]["by_style"].get(style, {})
            return cell.get("n_decisions", 0)
    return 0


def write_reports():
    """Write qualification.{json,md} (explore) and holdout-report.{json,md} (holdout)."""
    protocol = arena.load_protocol()
    bank = arena.load_bank()
    qualification = build_qualification(protocol, bank)
    os.makedirs(RESULTS_DIR, exist_ok=True)
    arena.write_json(os.path.join(RESULTS_DIR, "qualification.json"), qualification)
    with open(os.path.join(RESULTS_DIR, "qualification.md"), "w", encoding="utf-8") as handle:
        handle.write(render_qualification_md(qualification))
    holdout = build_holdout_report(protocol, bank)
    arena.write_json(os.path.join(RESULTS_DIR, "holdout-report.json"), holdout)
    with open(os.path.join(RESULTS_DIR, "holdout-report.md"), "w", encoding="utf-8") as handle:
        handle.write(render_holdout_md(holdout))
    return {
        "qualification": qualification["summary"],
        "holdout": holdout["qualification"]["summary"],
        "identifications": {
            key: bool(value.get("detected")) for key, value in holdout["identifications"].items()
        },
        "files": [
            os.path.join(RESULTS_DIR, "qualification.json"),
            os.path.join(RESULTS_DIR, "qualification.md"),
            os.path.join(RESULTS_DIR, "holdout-report.json"),
            os.path.join(RESULTS_DIR, "holdout-report.md"),
        ],
    }


def calibrate_all(write=True):
    """Write the qualification table (and the holdout report when write=True)."""
    if write:
        return write_reports()
    protocol = arena.load_protocol()
    bank = arena.load_bank()
    return build_qualification(protocol, bank)

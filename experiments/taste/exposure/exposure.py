#!/usr/bin/env python3
"""Taste RSI T10 (#150): pre-registered repeated-exposure protocol with an offline synthetic
rehearsal. Does repeated exposure to glass treatments really cause fatigue?

What this module is:
- the loader/validator of the frozen protocol `experiments/taste/exposure/protocol.json`
  (`harness.taste.exposure.protocol/v1`, sha256-checked);
- a deterministic, seeded simulator (`simulate`) that generates synthetic participant-level data
  for the three arms (full_screen_glass / partial_glass / no_glass) x five timepoints
  (T0, T1, T2, T3, T_re) under four planted scenarios plus the null control;
- the participant-level analysis (`analyze_dataset`): per-arm change from T0 to T_re, the
  difference-in-differences contrast against no_glass, a seeded bootstrap 95% CI over
  participants, T0 level differences, and the pre-declared four-way classification
  (first_sight_dislike / usability_issue / familiarity_gain / fatigue / null_effect / unknown);
- the CLI: `protocol`, `rehearse`, `analyze`, `classify`.

What this module is NOT:
- It is not a human study. Every rehearsal record is marked `synthetic: true` / `simulated: true`
  and the status is always `pending_real_audience` (待验证). A simulated judge or synthetic
  participant can never be reported as a human result; no code path can mark synthetic data as
  verified/confirmed.
- No network, no model calls, no wall clock, no real personal data, never the real ~/.harness.

Reuses without modifying: T01 `taste.py` (canonical JSON, sha256, private_content_hits,
SchemaChecker), T05 `fatigue/classify.py` (reason taxonomy), T08 `preference/exposure.py`
(decay factor), T09 `judge/` (stub judges, qualification rules).

Standard library only; Python 3.9 compatible.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import math
import os
import random
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
TASTE_DIR = os.path.dirname(HERE)
if TASTE_DIR not in sys.path:
    sys.path.insert(0, TASTE_DIR)

import taste  # noqa: E402

PROTOCOL_PATH = os.path.join(HERE, "protocol.json")
FIXTURE_PATH = os.path.join(HERE, "samples", "fixture.json")
PROTOCOL_SCHEMA = "harness.taste.exposure.protocol/v1"
DATASET_SCHEMA = "harness.taste.exposure.dataset/v1"
REPORT_SCHEMA = "harness.taste.exposure.rehearsal/v1"
PROTOCOL_STATUS = "pending_real_audience"
STATUS_LABEL_ZH = "待验证"
REHEARSAL_COHORT = "synthetic_rehearsal_cohort"

ARMS = ("full_screen_glass", "partial_glass", "no_glass")
GLASS_ARMS = ("full_screen_glass", "partial_glass")
CONTROL_ARM = "no_glass"
TIMEPOINTS = ("T0", "T1", "T2", "T3", "T_re")
SCENARIOS = ("first_sight_dislike", "usability_issue", "familiarity_gain", "fatigue", "null_effect")
OUTCOMES = ("choice_gap", "task_time_s", "readability_rating", "readability_errors",
            "fatigue_reason_lead", "churn")
# Orientation: +1 higher is better, -1 lower is better (raw units).
ORIENTATION = {
    "choice_gap": 1,
    "task_time_s": -1,
    "readability_rating": 1,
    "readability_errors": -1,
    "fatigue_reason_lead": -1,
    "churn": -1,
}
PROPORTION_OUTCOMES = ("choice_gap", "readability_errors", "fatigue_reason_lead", "churn")

# Baselines for the synthetic simulator (planted parameters, not real-world estimates).
BASE = {
    "choice_gap": 0.50,
    "task_time_s": 22.0,
    "readability_rating": 4.0,
    "readability_errors": 0.10,
    "fatigue_reason_lead": 0.06,
    "readability_reason": 0.06,
}
TAU_PROBIT = 0.62  # participant random intercept on the latent probit scale (latent corr ~ 0.28)
CHURN_MIN_TP_INDEX = 1  # dropout can start at T1; T0 is the first sight and always present
DEFAULT_BOOTSTRAP_ITERATIONS = 1000
DEFAULT_SEED = 20261224


class ExposureError(taste.TasteError):
    """A named refusal: `code` is a stable, assertable error code."""


# --- canonical JSON / protocol ------------------------------------------------------------------

def canonical_json(obj):
    return taste.canonical_json(obj)


def canonical_digest(obj):
    return taste.canonical_digest(obj)


def sha256_hex(data):
    return taste.sha256_hex(data)


def _read_json(path):
    with open(path, encoding="utf-8") as handle:
        return json.load(handle)


def protocol_sha256(path=None):
    """sha256 of the canonical JSON of protocol.json with `protocol_sha256` removed."""
    doc = _read_json(path or PROTOCOL_PATH)
    doc.pop("protocol_sha256", None)
    return canonical_digest(doc)


def load_protocol(path=None, check=True):
    path = path or PROTOCOL_PATH
    doc = _read_json(path)
    if doc.get("schema") != PROTOCOL_SCHEMA:
        raise ExposureError("invalid_schema", "not an exposure protocol: %r" % (doc.get("schema"),))
    if check:
        computed = protocol_sha256(path)
        if doc.get("protocol_sha256") != computed:
            raise ExposureError(
                "protocol_mismatch",
                "recorded protocol_sha256 %s != computed %s" % (doc.get("protocol_sha256"), computed),
            )
    return doc


def load_fixture(path=None):
    return _read_json(path or FIXTURE_PATH)


def schema_errors(doc, schema_name):
    """Validate a document against `schema/<name>.json` with T01's SchemaChecker."""
    checker = taste.SchemaChecker(os.path.join(HERE, "schema", schema_name))
    return checker.check(doc)


# --- small statistics helpers (stdlib only) -----------------------------------------------------

Z_95 = 1.959963984540054


def round4(value):
    if value is None:
        return None
    return round(float(value), 4)


def mean(values):
    if not values:
        return None
    return sum(values) / float(len(values))


def percentile(sorted_values, q):
    """Linear-interpolation percentile (same rule as numpy's default) on a sorted list."""
    if not sorted_values:
        return None
    if len(sorted_values) == 1:
        return float(sorted_values[0])
    pos = (len(sorted_values) - 1) * q
    low = int(math.floor(pos))
    high = int(math.ceil(pos))
    if low == high:
        return float(sorted_values[low])
    weight = pos - low
    return float(sorted_values[low]) * (1.0 - weight) + float(sorted_values[high]) * weight


def bootstrap_ci(values, iterations, rng, confidence=0.95):
    """Participant-level bootstrap percentile CI of the mean of `values`."""
    n = len(values)
    if n == 0:
        return None
    draws = []
    for _ in range(iterations):
        total = 0.0
        for _ in range(n):
            total += values[rng.randrange(n)]
        draws.append(total / float(n))
    draws.sort()
    alpha = (1.0 - confidence) / 2.0
    return [percentile(draws, alpha), percentile(draws, 1.0 - alpha)]


def wilson_interval(k, n, z=Z_95):
    """Wilson score 95% interval for k successes out of n; None when n == 0."""
    if n <= 0:
        return None
    phat = k / float(n)
    denom = 1.0 + z * z / n
    centre = (phat + z * z / (2.0 * n)) / denom
    margin = z * math.sqrt((phat * (1.0 - phat) + z * z / (4.0 * n)) / n) / denom
    return [round4(max(0.0, centre - margin)), round4(min(1.0, centre + margin))]


def unknown(reason):
    return {"unknown": reason}


# --- reuses from sibling Taste experiments (never modified) -------------------------------------

_CLASSIFY_CACHE = {}


def classify_reason(text):
    """Map a free-text reason to the T05 fatigue taxonomy via `fatigue/classify.py`.

    The T05 classifier is uncalibrated and outputs a LEAD (线索) only; this function never
    upgrades it to a calibrated verdict. Returns {cause, attitude, rule, ambiguous, object,
    output_kind, calibrated, lead}.
    """
    if not isinstance(text, str) or not text.strip():
        return {"cause": "unknown", "attitude": "unknown", "rule": None, "ambiguous": True,
                "object": "unknown", "output_kind": "线索", "calibrated": False,
                "lead": False, "reason": "empty_text"}
    if text in _CLASSIFY_CACHE:
        return dict(_CLASSIFY_CACHE[text])
    fatigue_dir = os.path.join(TASTE_DIR, "fatigue")
    if fatigue_dir not in sys.path:
        sys.path.insert(0, fatigue_dir)
    import classify as fatigue_classify  # noqa: E402
    record = fatigue_classify.classify_comment({"text": text, "id": "reason"})
    cause = record.get("cause", "unknown")
    attitude = record.get("attitude", "unknown")
    lead = bool(attitude == "negative" and cause in ("fatigue", "template_sameness"))
    out = {
        "cause": cause,
        "attitude": attitude,
        "rule": record.get("rule"),
        "ambiguous": bool(record.get("ambiguous")),
        "object": record.get("object", "unknown"),
        "output_kind": record.get("output_kind", "线索"),
        "calibrated": bool(record.get("calibrated", False)),
        "lead": lead,
    }
    _CLASSIFY_CACHE[text] = dict(out)
    return out


def exposure_weights_at(timepoints, at_timepoint="T_re", half_life_days=None):
    """Recency weight of each scheduled exposure at `at_timepoint`, via T08's decay factor.

    Reuses `preference/exposure.py:decay_factor`; no decay math is re-implemented here.
    """
    from preference import exposure as preference_exposure  # noqa: E402
    from preference.model import DEFAULT_HALF_LIFE_DAYS  # noqa: E402
    half_life = float(half_life_days if half_life_days is not None else DEFAULT_HALF_LIFE_DAYS)
    days = {tp["id"]: tp["day"] for tp in timepoints}
    target = days[at_timepoint]
    weights = {}
    for tp in timepoints:
        age = max(0.0, float(target - tp["day"]))
        weights[tp["id"]] = round(preference_exposure.decay_factor(age, half_life), 6)
    return {"half_life_days": half_life, "at": at_timepoint, "weights": weights}


def professional_judgment_check(seed=DEFAULT_SEED):
    """T09 stub judges: the simulated professional judgment stays independent of personal preference.

    A simulated judge result is NEVER a human result and never enters the preference/fatigue
    statistics of this protocol. This only re-checks, using T09's frozen bank and rules, that the
    qualified stub judge (honest_oracle) is independent and that a judge without an independent
    anchor is advisory only. Returns a small summary dict marked simulated/synthetic.
    """
    judge_dir = os.path.join(TASTE_DIR, "judge")
    if judge_dir not in sys.path:
        sys.path.insert(0, judge_dir)
    import arena  # noqa: E402
    import calibrate  # noqa: E402
    protocol = arena.load_protocol()
    bank = arena.load_bank()
    summary = {}
    for name in ("honest_oracle", "self_anchored"):
        record = arena.run_bank(name, split="explore", seed=seed)
        metrics = calibrate.evaluate(record, protocol, bank)
        verdict = calibrate.qualify(metrics, protocol, bank)
        summary[name] = {
            "status": verdict["status"],
            "reasons": list(verdict.get("reasons") or []),
            "independent_anchor": bool(verdict.get("independent_anchor")),
            "simulated": True,
            "synthetic": True,
        }
    return {
        "schema": "harness.taste.exposure.judge-check/v1",
        "simulated": True,
        "synthetic": True,
        "note": "T09 模拟评委只用于检查「专业审美判断独立于个人偏好」这一规则；不是人类结果，不参与本协议的偏好/疲劳统计。",
        "judges": summary,
        "protocol_sha256": protocol.get("protocol_sha256"),
        "bank_sha256": bank.get("bank_sha256"),
    }


# --- protocol summary ---------------------------------------------------------------------------

def protocol_summary(protocol=None):
    """The pre-registered protocol summary, always with status pending_real_audience."""
    protocol = protocol or load_protocol()
    schedule = protocol["schedule"]
    weights = exposure_weights_at(schedule["exposures"] + [schedule["retest"]], "T_re")
    return {
        "schema": "harness.taste.exposure.protocol-summary/v1",
        "protocol_sha256": protocol["protocol_sha256"],
        "frozen_at": protocol["frozen_at"],
        "status": PROTOCOL_STATUS,
        "status_label_zh": STATUS_LABEL_ZH,
        "synthetic": True,
        "simulated": True,
        "arms": [arm["id"] for arm in protocol["arms"]],
        "fixture": protocol["fixture"]["id"],
        "audience": {
            "definition": protocol["audience"]["definition"],
            "recruited_in_this_offline_experiment": protocol["audience"]["recruited_in_this_offline_experiment"],
            "rehearsal_cohort": protocol["audience"]["rehearsal_cohort"],
        },
        "sample_size": protocol["sample_size"]["n_per_arm"],
        "n_total": protocol["sample_size"]["n_total"],
        "schedule": [
            {"id": e["id"], "label": e["label"], "day": e["day"], "kind": e["kind"]}
            for e in schedule["exposures"] + [schedule["retest"]]
        ],
        "exposure_frequency": schedule["exposure_frequency"],
        "retest": schedule["retest"],
        "exit_conditions": [{"id": c["id"], "condition": c["condition"]} for c in protocol["exit_conditions"]],
        "outcomes": [protocol["outcomes"]["primary"]["id"]] + [o["id"] for o in protocol["outcomes"]["secondary"]],
        "analysis": {
            "unit_of_analysis": protocol["analysis"]["unit_of_analysis"],
            "difference_in_differences": protocol["analysis"]["difference_in_differences"],
            "confidence_interval": protocol["analysis"]["confidence_interval"]["method"],
            "bootstrap_iterations": protocol["analysis"]["confidence_interval"]["bootstrap_iterations"],
            "decision_rules": [
                # first mention of usability_issue is the override; report the four labels once each
                label for label in dict.fromkeys(r["label"] for r in protocol["analysis"]["decision_rules"]["rules"])
            ],
            "rule_order": [r.get("id", r["label"]) for r in protocol["analysis"]["decision_rules"]["rules"]],
        },
        "exposure_weights_at_retest": weights,
        "rehearsal_scenarios": list(protocol["simulated_judge_and_rehearsal"]["scenarios"]),
        "what_a_real_run_needs": protocol["audience"]["real_recruitment_requirements"],
        "rehearsal_does_not_change_status": "离线演练与合成参与者永远不能把状态从 pending_real_audience 改成 verified/confirmed。",
        "no_network": True,
        "no_model_calls": True,
    }


def format_protocol_summary(summary):
    lines = [
        "taste exposure protocol  sha256=%s  frozen_at=%s" % (summary["protocol_sha256"], summary["frozen_at"]),
        "status=%s (%s)  synthetic_rehearsal_only=true" % (summary["status"], summary["status_label_zh"]),
        "arms: %s" % ", ".join(summary["arms"]),
        "fixture: %s (same copy, same interactions, comparable completion; only glass differs)" % summary["fixture"],
        "audience: %s | rehearsal cohort: %s | recruited now: %s" % (
            summary["audience"]["definition"], summary["audience"]["rehearsal_cohort"],
            summary["audience"]["recruited_in_this_offline_experiment"]),
        "sample size: n=%d per arm, total=%d" % (summary["sample_size"], summary["n_total"]),
        "schedule: " + " -> ".join("%s(day %d)" % (e["id"], e["day"]) for e in summary["schedule"]),
        "exposure frequency: %s" % summary["exposure_frequency"],
        "re-test: %s at day %d (interval after last exposure %d days, after first sight %d days)" % (
            summary["retest"]["id"], summary["retest"]["day"],
            summary["retest"]["interval_after_last_exposure_days"],
            summary["retest"]["interval_after_first_sight_days"]),
        "outcomes: " + ", ".join(summary["outcomes"]),
        "analysis: %s; DID vs no_glass; %s (B=%d)" % (
            summary["analysis"]["unit_of_analysis"],
            summary["analysis"]["confidence_interval"], summary["analysis"]["bootstrap_iterations"]),
        "classification: " + " / ".join(summary["analysis"]["decision_rules"]),
        "rehearsal scenarios: " + ", ".join(summary["rehearsal_scenarios"]),
        "exposure weights at T_re (T08 decay): " + ", ".join(
            "%s=%s" % (k, v) for k, v in summary["exposure_weights_at_retest"]["weights"].items()),
        "to run for real (all required, needs human authorization):",
    ]
    for item in summary["what_a_real_run_needs"]:
        lines.append("  - %s" % item)
    lines.append("status=%s" % PROTOCOL_STATUS)
    return "\n".join(lines)


# --- simulation ---------------------------------------------------------------------------------

def _normal_dist():
    import statistics
    return statistics.NormalDist()


def _probit_arm_values(arm, rates, rng, n, tau=TAU_PROBIT):
    """Generate n participant trajectories (list of 5 binary values) with participant intercept."""
    nd = _normal_dist()
    scale = math.sqrt(1.0 + tau * tau)
    rows = []
    for _ in range(n):
        u = rng.gauss(0.0, tau)
        row = []
        for rate in rates:
            clipped = min(0.999, max(0.001, float(rate)))
            latent = scale * nd.inv_cdf(clipped) + u + rng.gauss(0.0, 1.0)
            row.append(1 if latent > 0.0 else 0)
        rows.append(row)
    return rows


def _probit_single_probabilities(arm, probabilities, rng, n, tau=TAU_PROBIT):
    """Like `_probit_arm_values` but for a single outcome's per-timepoint probability vector."""
    return _probit_arm_values(arm, probabilities, rng, n, tau=tau)


def _continuous_rows(means, rng, n, participant_sd, noise_sd, low, high):
    rows = []
    for _ in range(n):
        u = rng.gauss(0.0, participant_sd)
        row = []
        for mu in means:
            value = float(mu) + u + rng.gauss(0.0, noise_sd)
            value = max(low, min(high, value))
            row.append(round(value, 3))
        rows.append(row)
    return rows


def _rate_vector(table, key, arm, base_rate, design, scenario):
    table_planted = design["planted_effects"]["scenarios"][scenario]
    entry = table_planted.get(key)
    if isinstance(entry, dict):
        if arm in entry:
            return list(entry[arm])
        if arm == CONTROL_ARM:
            return [base_rate] * len(TIMEPOINTS)
        return [base_rate] * len(TIMEPOINTS)
    return [base_rate] * len(TIMEPOINTS)


def _delta_vector(table, key, arm, default_vector, design, scenario):
    entry = design["planted_effects"]["scenarios"][scenario].get(key)
    if isinstance(entry, dict):
        if arm in entry:
            return list(entry[arm])
        if arm == CONTROL_ARM:
            return [0.0] * len(TIMEPOINTS)
        return list(default_vector)
    return list(default_vector)


def _choose_reason(rng, lead_rate, readability_rate, is_glass, reason_texts):
    draw = rng.random()
    if draw < lead_rate:
        return rng.choice(reason_texts["fatigue"])
    if draw < lead_rate + readability_rate:
        return rng.choice(reason_texts["readability"])
    if is_glass and draw < lead_rate + readability_rate + (1.0 - lead_rate - readability_rate) * 0.5:
        return rng.choice(reason_texts["preference"])
    return rng.choice(reason_texts["neutral"])


def simulate(scenario, seed=DEFAULT_SEED, protocol=None, n_per_arm=None):
    """Generate a deterministic synthetic participant-level dataset for one planted scenario.

    Returns a dataset dict (`harness.taste.exposure.dataset/v1`) with `synthetic: true`,
    `simulated: true` and `status: pending_real_audience`. Never reads wall clock, network,
    models or real participants.
    """
    protocol = protocol or load_protocol()
    if scenario not in SCENARIOS:
        raise ExposureError("unknown_scenario", "unknown scenario %r; known: %s" % (scenario, ", ".join(SCENARIOS)))
    design = protocol["rehearsal_design"]
    n = int(n_per_arm if n_per_arm is not None else protocol["sample_size"]["n_per_arm"])
    if n <= 0:
        raise ExposureError("invalid_sample_size", "n_per_arm must be positive")
    rng = random.Random(int(seed))
    reason_texts = design["reason_texts"]
    participants = []
    for arm in ARMS:
        is_glass = arm != CONTROL_ARM
        # choice_gap: absolute probability per timepoint
        scenario_table = design["planted_effects"]["scenarios"][scenario]
        choice_probs = [BASE["choice_gap"]] * len(TIMEPOINTS)
        if arm != CONTROL_ARM and scenario != "null_effect":
            absolute = scenario_table.get("choice_gap")
            delta = scenario_table.get("choice_gap_delta")
            if isinstance(absolute, dict) and arm in absolute:
                choice_probs = list(absolute[arm])
            elif isinstance(delta, dict) and arm in delta:
                choice_probs = [BASE["choice_gap"] + d for d in delta[arm]]
        choice_rows = _probit_single_probabilities(arm, choice_probs, rng, n)

        # task_time_s: baseline + per-timepoint delta
        time_delta = _delta_vector(None, "task_time_s_delta", arm, [0.0] * 5, design, scenario)
        time_means = [BASE["task_time_s"] + d for d in time_delta]
        time_rows = _continuous_rows(time_means, rng, n, participant_sd=3.0, noise_sd=2.5, low=4.0, high=600.0)

        # readability_rating: baseline + delta, clipped to [1, 5]
        rating_delta = _delta_vector(None, "readability_rating_delta", arm, [0.0] * 5, design, scenario)
        rating_means = [BASE["readability_rating"] + d for d in rating_delta]
        rating_rows = _continuous_rows(rating_means, rng, n, participant_sd=0.5, noise_sd=0.5, low=1.0, high=5.0)

        # readability_errors indicator (binary error per exposure)
        error_rates = _rate_vector(None, "readability_errors_rate", arm, BASE["readability_errors"], design, scenario)
        error_rows = _probit_single_probabilities(arm, error_rates, rng, n)

        # fatigue reason lead rate & readability reason rate per timepoint
        lead_rates = _rate_vector(None, "fatigue_reason_lead_rate", arm, BASE["fatigue_reason_lead"], design, scenario)
        readability_rates = _rate_vector(None, "readability_reason_rate", arm, BASE["readability_reason"], design, scenario)

        churn_rate = float(design["planted_effects"]["scenarios"][scenario].get("churn_rate", {}).get(arm, 0.02))

        for index in range(n):
            pid = "%s-p%03d" % (arm, index + 1)
            # first missing exposure index (None = never churned)
            churn_at = None
            if rng.random() < churn_rate:
                churn_at = rng.randrange(CHURN_MIN_TP_INDEX, len(TIMEPOINTS))
            exposures = []
            for tp_index, tp in enumerate(TIMEPOINTS):
                if churn_at is not None and tp_index >= churn_at:
                    exposures.append({
                        "timepoint": tp, "day": _day_of(protocol, tp), "missing": True,
                        "churned": True, "choice_gap": None, "task_time_s": None,
                        "readability_rating": None, "readability_errors": None,
                        "fatigue_reason_text": None, "fatigue_reason_cause": "unknown",
                        "fatigue_reason_classified": None, "completed": False,
                        "synthetic": True,
                    })
                    continue
                text = _choose_reason(rng, lead_rates[tp_index], readability_rates[tp_index], is_glass, reason_texts)
                classified = classify_reason(text)
                # Synthetic completion: T0 completes unless the usability_failure pattern; we model a
                # small completion reward dependent on readability errors only for the usability
                # override check in a dedicated scenario option (see _simulate_completion).
                exposures.append({
                    "timepoint": tp,
                    "day": _day_of(protocol, tp),
                    "missing": False,
                    "churned": False,
                    "choice_gap": int(choice_rows[index][tp_index]),
                    "task_time_s": time_rows[index][tp_index],
                    "readability_rating": rating_rows[index][tp_index],
                    "readability_errors": int(error_rows[index][tp_index]),
                    "fatigue_reason_text": text,
                    "fatigue_reason_cause": classified["cause"],
                    "fatigue_reason_classified": classified,
                    "completed": True,
                    "synthetic": True,
                })
            participants.append({
                "participant_id": pid,
                "arm": arm,
                "synthetic": True,
                "simulated": True,
                "churned": churn_at is not None,
                "churned_at": TIMEPOINTS[churn_at] if churn_at is not None else None,
                "exposures": exposures,
            })
    dataset = {
        "schema": DATASET_SCHEMA,
        "id": "taste-t10-rehearsal-%s-seed%s" % (scenario, seed),
        "scenario": scenario,
        "synthetic": True,
        "simulated": True,
        "source": REHEARSAL_COHORT,
        "real_audience": False,
        "status": PROTOCOL_STATUS,
        "protocol_sha256": protocol["protocol_sha256"],
        "seed": int(seed),
        "n_per_arm": n,
        "arms": list(ARMS),
        "timepoints": list(TIMEPOINTS),
        "synthetic_note": "合成演练数据：不是人类结果；禁止用模拟参与者或模拟评委代替人类结果。",
        "participants": participants,
    }
    return dataset


def _day_of(protocol, tp):
    for item in protocol["schedule"]["exposures"] + [protocol["schedule"]["retest"]]:
        if item["id"] == tp:
            return item["day"]
    raise ExposureError("unknown_timepoint", "unknown timepoint %r" % (tp,))


# --- analysis -----------------------------------------------------------------------------------

def _exposure_of(participant, tp):
    for exposure in participant["exposures"]:
        if exposure["timepoint"] == tp:
            return exposure
    return None


def _outcome_value(participant, outcome, tp):
    """Raw value of an outcome at a timepoint; None when missing (never filled with 0)."""
    exposures = participant["exposures"]
    if outcome == "churn":
        # churn proportion at T0 is 0 by definition; at T_re it is 1 if the participant churned
        # at any point after T0 (T1..T_re), else 0.
        if tp == "T0":
            return 0.0
        return 1.0 if participant.get("churned") else 0.0
    if outcome == "fatigue_reason_lead":
        exposure = _exposure_of(participant, tp)
        if exposure is None or exposure.get("missing"):
            return None
        classified = exposure.get("fatigue_reason_classified") or {}
        return 1.0 if classified.get("lead") else 0.0
    exposure = _exposure_of(participant, tp)
    if exposure is None or exposure.get("missing"):
        return None
    if outcome == "readability_errors":
        value = exposure.get("readability_errors")
        if value is None:
            return None
        return 1.0 if int(value) >= 1 else 0.0
    value = exposure.get(outcome)
    return None if value is None else float(value)


def _change_for(participant, outcome, start_tp="T0", end_tp="T_re"):
    start = _outcome_value(participant, outcome, start_tp)
    end = _outcome_value(participant, outcome, end_tp)
    if start is None or end is None:
        return None
    raw_change = end - start
    return {"raw_change": raw_change, "oriented_change": ORIENTATION[outcome] * raw_change}


def _ci_contains_zero(ci):
    return ci is not None and ci[0] <= 0.0 <= ci[1]


def _ci_upper_below_zero(ci):
    return ci is not None and ci[1] < 0.0


def _ci_lower_above_zero(ci):
    return ci is not None and ci[0] > 0.0


def _ci_upper_at_least_zero(ci):
    return ci is not None and ci[1] >= 0.0


def analyze_dataset(dataset, protocol=None, bootstrap_iterations=None, bootstrap_seed=None):
    """Run the pre-registered analysis on a participant-level dataset.

    Works on synthetic rehearsal data and on imported data in the same schema. Returns a report
    dict (`harness.taste.exposure.rehearsal/v1` for synthetic data; the schema id stays the same
    for any imported dataset). The status can never become verified from synthetic data.
    """
    protocol = protocol or load_protocol()
    if dataset.get("schema") != DATASET_SCHEMA:
        raise ExposureError("invalid_schema", "not an exposure dataset: %r" % (dataset.get("schema"),))
    if dataset.get("protocol_sha256") and dataset.get("protocol_sha256") != protocol["protocol_sha256"]:
        raise ExposureError("protocol_mismatch", "dataset protocol_sha256 != frozen protocol")
    synthetic = bool(dataset.get("synthetic", True))
    if not synthetic and not dataset.get("real_audience"):
        # A dataset that is not synthetic but has no real-audience attestation is still not real:
        # keep the conservative status. Only an attested real dataset can ever be verified.
        synthetic = True
    iterations = int(bootstrap_iterations if bootstrap_iterations is not None
                     else protocol["analysis"]["confidence_interval"]["bootstrap_iterations"])
    bseed = int(bootstrap_seed if bootstrap_seed is not None
                else protocol["analysis"]["confidence_interval"]["seed"])
    rng = random.Random(bseed)

    participants = dataset.get("participants") or []
    by_arm = {arm: [] for arm in ARMS}
    for participant in participants:
        arm = participant.get("arm")
        if arm not in by_arm:
            raise ExposureError("unknown_arm", "unknown arm %r" % (arm,))
        by_arm[arm].append(participant)

    per_arm = {}
    draws = {}  # draws[arm][outcome] = list of bootstrap means of oriented change
    t0_draws = {}  # t0_draws[arm][outcome] = list of bootstrap means of T0 raw values
    compliance = {}
    for arm in ARMS:
        arm_participants = by_arm[arm]
        arm_out = {}
        draws[arm] = {}
        t0_draws[arm] = {}
        t0_present = sum(1 for p in arm_participants if _outcome_value(p, "choice_gap", "T0") is not None)
        t0_completed = 0
        for p in arm_participants:
            exposure = _exposure_of(p, "T0")
            if exposure is not None and exposure.get("completed") is True and not exposure.get("missing"):
                t0_completed += 1
        compliance[arm] = {
            "n_assigned": len(arm_participants),
            "t0_present": t0_present,
            "t0_completed": t0_completed,
            "t0_completed_rate": round4(t0_completed / float(len(arm_participants))) if arm_participants else None,
            "churned": sum(1 for p in arm_participants if p.get("churned")),
        }
        for outcome in OUTCOMES:
            changes = []
            raw_changes = []
            t0_values = []
            tre_values = []
            for p in arm_participants:
                change = _change_for(p, outcome, "T0", "T_re")
                if change is not None:
                    changes.append(change["oriented_change"])
                    raw_changes.append(change["raw_change"])
                t0_value = _outcome_value(p, outcome, "T0")
                tre_value = _outcome_value(p, outcome, "T_re")
                if t0_value is not None:
                    t0_values.append(t0_value)
                if tre_value is not None:
                    tre_values.append(tre_value)
            n_change = len(changes)
            if n_change == 0:
                arm_out[outcome] = {
                    "n": 0,
                    "t0_mean": unknown("empty_sample"),
                    "tre_mean": unknown("empty_sample"),
                    "raw_change": unknown("empty_sample"),
                    "oriented_change": unknown("empty_sample"),
                    "changes_available": 0,
                }
                draws[arm][outcome] = None
                t0_draws[arm][outcome] = None
                continue
            # Seeded bootstrap over participants. Each arm's participant rows are resampled
            # together: one index draw per draw picks the participant's T0 value, its oriented
            # change and its T_re value at once (so paired observations stay paired).
            boot_means = []
            boot_t0 = []
            t0_by_participant = []
            change_by_participant = []
            for p in arm_participants:
                change = _change_for(p, outcome, "T0", "T_re")
                t0_value = _outcome_value(p, outcome, "T0")
                if change is None:
                    continue
                change_by_participant.append(change["oriented_change"])
                t0_by_participant.append(t0_value if t0_value is not None else 0.0)
            m = len(change_by_participant)
            # Note: participants with a change are exactly the participants with T0 and T_re present.
            for _ in range(iterations):
                total = 0.0
                total0 = 0.0
                for _ in range(m):
                    index = rng.randrange(m)
                    total += change_by_participant[index]
                    total0 += t0_by_participant[index]
                boot_means.append(total / float(m))
                boot_t0.append(total0 / float(m))
            draws[arm][outcome] = boot_means
            t0_draws[arm][outcome] = boot_t0 if m else None
            arm_out[outcome] = {
                "n": n_change,
                "t0_mean": round4(mean(t0_values)),
                "tre_mean": round4(mean(tre_values)),
                "raw_change": round4(mean(raw_changes)),
                "oriented_change": round4(mean(changes)),
                "changes_available": n_change,
                "t0_n": len(t0_values),
                "t0_missing": len(arm_participants) - len(t0_values),
                "tre_n": len(tre_values),
                "tre_missing": len(arm_participants) - len(tre_values),
            }
            late_values = []
            for p in arm_participants:
                start = _outcome_value(p, outcome, "T0")
                if start is None:
                    continue
                repeat = [_outcome_value(p, outcome, tp) for tp in ("T1", "T2", "T3")]
                repeat = [value for value in repeat if value is not None]
                if repeat:
                    late_values.append(ORIENTATION[outcome] * (mean(repeat) - start))
            arm_out[outcome]["late_oriented_change"] = round4(mean(late_values)) if late_values else unknown("empty_sample")
            arm_out[outcome]["late_n"] = len(late_values)
            if outcome == "choice_gap":
                t0_ones = int(round(sum(t0_values)))
                arm_out[outcome]["t0_choice"] = {
                    "k": t0_ones,
                    "n": len(t0_values),
                    "mean": round4(mean(t0_values)),
                    "wilson_ci95": wilson_interval(t0_ones, len(t0_values)),
                }
        per_arm[arm] = arm_out

    contrasts = {}
    for arm in GLASS_ARMS:
        name = "%s_vs_%s" % (arm, CONTROL_ARM)
        out = {}
        for outcome in OUTCOMES:
            a = per_arm[arm][outcome]
            b = per_arm[CONTROL_ARM][outcome]
            if a["n"] == 0 or b["n"] == 0:
                out[outcome] = {
                    "did": unknown("empty_sample"),
                    "ci95": unknown("empty_sample"),
                    "raw_did": unknown("empty_sample"),
                    "t0_diff_raw": unknown("empty_sample"),
                    "t0_diff_ci95": unknown("empty_sample"),
                }
                continue
            did = a["oriented_change"] - b["oriented_change"]
            raw_did = a["raw_change"] - b["raw_change"]
            a_draws = draws[arm][outcome]
            b_draws = draws[CONTROL_ARM][outcome]
            did_draws = sorted(a_draws[i] - b_draws[i] for i in range(iterations))
            ci = [round4(percentile(did_draws, 0.025)), round4(percentile(did_draws, 0.975))]
            t0_diff_raw = None
            t0_diff_ci = None
            if isinstance(a.get("t0_mean"), (int, float)) and isinstance(b.get("t0_mean"), (int, float)):
                t0_diff_raw = round4(a["t0_mean"] - b["t0_mean"])
                if t0_draws[arm][outcome] and t0_draws[CONTROL_ARM][outcome]:
                    t0_draws_diff = sorted(
                        t0_draws[arm][outcome][i] - t0_draws[CONTROL_ARM][outcome][i]
                        for i in range(iterations))
                    t0_diff_ci = [round4(percentile(t0_draws_diff, 0.025)), round4(percentile(t0_draws_diff, 0.975))]
            late_did = None
            if isinstance(a.get("late_oriented_change"), (int, float)) and isinstance(b.get("late_oriented_change"), (int, float)):
                late_did = round4(a["late_oriented_change"] - b["late_oriented_change"])
            out[outcome] = {
                "did": round4(did),
                "ci95": ci,
                "raw_did": round4(raw_did),
                "t0_diff_raw": t0_diff_raw,
                "t0_diff_ci95": t0_diff_ci,
                "late_did": late_did,
            }
        contrasts[name] = out

    classification = classify_from_contrasts(per_arm, contrasts, compliance)
    report = {
        "schema": REPORT_SCHEMA,
        "protocol_sha256": protocol["protocol_sha256"],
        "dataset_id": dataset.get("id"),
        "scenario": dataset.get("scenario"),
        "expected_label": dataset.get("expected_label"),
        "synthetic": synthetic,
        "simulated": True if synthetic else False,
        "source": dataset.get("source"),
        "status": status_for_dataset(dataset),
        "status_label_zh": STATUS_LABEL_ZH if status_for_dataset(dataset) == PROTOCOL_STATUS else None,
        "human_results": False,
        "bootstrap": {"iterations": iterations, "seed": bseed,
                      "method": protocol["analysis"]["confidence_interval"]["method"]},
        "classification": classification,
        "classified_label": classification["label"],
        "estimate": contrasts["full_screen_glass_vs_no_glass"]["choice_gap"].get("did"),
        "ci": contrasts["full_screen_glass_vs_no_glass"]["choice_gap"].get("ci95"),
        "per_arm": per_arm,
        "contrasts": contrasts,
        "compliance": compliance,
        "rule_hits": classification["rule_hits"],
        "note": ("合成演练（synthetic=true, simulated=true）：不是人类结果；状态保持 pending_real_audience（待验证）。"
                 "合成参与者/模拟评委永远不能代替人类结果。") if synthetic else "imported dataset",
    }
    if synthetic:
        report["synthetic_note"] = "rehearsal only; NOT human results; status remains pending_real_audience"
    return report


def status_for_dataset(dataset):
    """The only status a dataset can receive.

    Synthetic data (or data without a real-audience attestation) is ALWAYS
    `pending_real_audience`. A verified status would require a non-synthetic dataset carrying
    explicit attestations (real_audience, ethics_approval_ref, randomization_ref, consent_ref,
    independent_audit_ref); this offline package never fabricates those and no synthetic path can
    reach `verified`.
    """
    if dataset.get("synthetic", True):
        return PROTOCOL_STATUS
    required = ("real_audience", "ethics_approval_ref", "randomization_ref", "consent_ref",
                "independent_audit_ref")
    if dataset.get("real_audience") is True and all(dataset.get(key) for key in required[1:]):
        return "verified_real_audience"
    return PROTOCOL_STATUS


def assert_no_auto_promotion(report):
    """Refuse any report where synthetic data claims a human/verified status."""
    if report.get("synthetic") and report.get("status") not in (PROTOCOL_STATUS,):
        raise ExposureError("synthetic_cannot_be_human",
                            "synthetic data cannot have status %r" % (report.get("status"),))
    if report.get("synthetic") and report.get("human_results"):
        raise ExposureError("synthetic_cannot_be_human", "synthetic data cannot be human results")
    return True


def classify_from_contrasts(per_arm, contrasts, compliance=None):
    """Apply the pre-declared four-way decision rules; returns label, zh label, rule_hits, reasons."""
    threshold = 0.05
    hits = {}
    compliance = compliance or {}

    def numeric(stats):
        return isinstance(stats, dict) and isinstance(stats.get("did"), (int, float))

    def has_ci(stats):
        return isinstance(stats, dict) and isinstance(stats.get("ci95"), list) and len(stats["ci95"]) == 2

    # 0. usability failure override: T0 completion rate < 90% in a glass arm.
    override = {}
    for arm in GLASS_ARMS:
        rate = compliance.get(arm, {}).get("t0_completed_rate")
        if rate is not None and rate < 0.90:
            override[arm] = rate
    hits["usability_failure_override"] = override
    if override:
        return _classification("usability_issue", "可用性问题", hits,
                               ["T0 completion rate below 90% in a glass arm: usability failure overrides fatigue"])

    # 1. fatigue
    fatigue = {"full_screen_glass_vs_no_glass": False, "partial_glass_vs_no_glass": False}
    fatigue_detail = {}
    for name in ("full_screen_glass_vs_no_glass", "partial_glass_vs_no_glass"):
        c = contrasts[name]
        choice, lead, rating = c["choice_gap"], c["fatigue_reason_lead"], c["readability_rating"]
        a = bool(numeric(choice) and has_ci(choice) and _ci_upper_below_zero(choice["ci95"])
                 and choice["did"] <= -threshold)
        b = bool(numeric(lead) and has_ci(lead) and _ci_upper_below_zero(lead["ci95"])
                 and ((numeric(choice) and has_ci(choice) and _ci_upper_below_zero(choice["ci95"]))
                      or (numeric(rating) and has_ci(rating) and _ci_upper_below_zero(rating["ci95"]))))
        fatigue[name] = bool(a or b)
        fatigue_detail[name] = {"a_choice_change_fatigue_direction": a,
                                "b_fatigue_reason_increase_plus_decline": b}
    hits["fatigue"] = fatigue_detail
    if any(fatigue.values()):
        return _classification("fatigue", "疲劳", hits,
                               ["decline from T0 to T_re in a glass arm beyond the no_glass change"])

    # 2. first_sight_dislike
    first_sight = {}
    for name in ("full_screen_glass_vs_no_glass", "partial_glass_vs_no_glass"):
        arm = name.split("_vs_")[0]
        c = contrasts[name]
        t0_choice = per_arm[arm]["choice_gap"].get("t0_choice") or {}
        wilson = t0_choice.get("wilson_ci95")
        choice, lead = c["choice_gap"], c["fatigue_reason_lead"]
        ok = bool(wilson is not None and wilson[1] < 0.5
                  and numeric(choice) and has_ci(choice) and _ci_contains_zero(choice["ci95"])
                  and numeric(lead) and has_ci(lead) and _ci_contains_zero(lead["ci95"]))
        first_sight[name] = ok
    hits["first_sight_dislike"] = first_sight
    if any(first_sight.values()):
        return _classification("first_sight_dislike", "初见不喜欢", hits,
                               ["T0 preference below 0.5 with no further decline and no fatigue-reason increase"])

    # 3. usability_issue: worse at T0 on time/errors, stable over exposures, no fatigue-reason increase
    usability = {}
    for name in ("full_screen_glass_vs_no_glass", "partial_glass_vs_no_glass"):
        c = contrasts[name]
        time_s, errors, lead = c["task_time_s"], c["readability_errors"], c["fatigue_reason_lead"]
        # Pre-registered practical-significance floors: >= 1.0 s slower or >= 0.05 more error rate
        # at T0, plus a 95% CI lower bound above zero.
        time_worse = (isinstance(time_s.get("t0_diff_raw"), (int, float))
                      and time_s["t0_diff_raw"] >= 1.0
                      and _ci_lower_above_zero(time_s.get("t0_diff_ci95")))
        errors_worse = (isinstance(errors.get("t0_diff_raw"), (int, float))
                        and errors["t0_diff_raw"] >= 0.05
                        and _ci_lower_above_zero(errors.get("t0_diff_ci95")))
        worse_at_t0 = bool(time_worse or errors_worse)
        stable = bool(numeric(time_s) and has_ci(time_s) and _ci_contains_zero(time_s["ci95"])
                      and numeric(errors) and has_ci(errors) and _ci_contains_zero(errors["ci95"])
                      and numeric(lead) and has_ci(lead) and _ci_contains_zero(lead["ci95"]))
        usability[name] = bool(worse_at_t0 and stable)
    hits["usability_issue"] = usability
    if any(usability.values()):
        return _classification("usability_issue", "可用性问题", hits,
                               ["T0 time/readability worse than no_glass, stable over exposures, no fatigue-reason increase"])

    # 4. familiarity_gain
    familiarity = {}
    for name in ("full_screen_glass_vs_no_glass", "partial_glass_vs_no_glass"):
        c = contrasts[name]
        time_s, rating, choice, lead = c["task_time_s"], c["readability_rating"], c["choice_gap"], c["fatigue_reason_lead"]
        faster = bool(numeric(time_s) and has_ci(time_s) and _ci_lower_above_zero(time_s["ci95"]))
        better_read = bool(numeric(rating) and has_ci(rating) and _ci_lower_above_zero(rating["ci95"])
                           and rating["did"] >= threshold)
        choice_not_down = bool(numeric(choice) and choice["did"] >= 0)
        no_fatigue_leads = bool(numeric(lead) and has_ci(lead) and _ci_upper_at_least_zero(lead["ci95"]))
        familiarity[name] = bool((faster or better_read) and choice_not_down and no_fatigue_leads)
    hits["familiarity_gain"] = familiarity
    if any(familiarity.values()):
        return _classification("familiarity_gain", "熟悉后提升", hits,
                               ["improvement over exposures in time/readability without preference decline or fatigue reasons"])

    # 5. null_effect / inconclusive / unknown
    primary_null = True
    no_fatigue_leads = True
    secondary_signals = {}
    for name in ("full_screen_glass_vs_no_glass", "partial_glass_vs_no_glass"):
        c = contrasts[name]
        choice, lead = c["choice_gap"], c["fatigue_reason_lead"]
        if not (numeric(choice) and has_ci(choice) and _ci_contains_zero(choice["ci95"])):
            primary_null = False
        if not (numeric(lead) and has_ci(lead) and _ci_contains_zero(lead["ci95"])):
            no_fatigue_leads = False
        for outcome in OUTCOMES:
            stats = c[outcome]
            if outcome in ("choice_gap", "fatigue_reason_lead"):
                continue
            if not (numeric(stats) and has_ci(stats)):
                continue
            if not _ci_contains_zero(stats["ci95"]):
                secondary_signals["%s:%s" % (name, outcome)] = {"did": stats["did"], "ci95": stats["ci95"]}
    hits["null_effect"] = {"primary_choice_intervals_include_zero": primary_null,
                           "fatigue_lead_intervals_include_zero": no_fatigue_leads,
                           "secondary_signals": secondary_signals}
    if primary_null and no_fatigue_leads:
        return _classification("null_effect", "无差异", hits,
                               ["primary choice and fatigue-lead difference-in-differences intervals include zero"])
    return _classification("unknown", "未知", hits, ["no pre-declared rule was settled by the data"])


def _classification(label, label_zh, rule_hits, reasons):
    return {"label": label, "label_zh": label_zh, "rule_hits": rule_hits, "reasons": reasons,
            "rules_version": "exposure-protocol/v1"}


def apply_usability_override(report, protocol=None):
    """Re-run classification with the compliance block so the usability override is applied."""
    classification = classify_from_contrasts(report["per_arm"], report["contrasts"], report.get("compliance"))
    report["classification"] = classification
    report["classified_label"] = classification["label"]
    report["rule_hits"] = classification["rule_hits"]
    return report


def rehearse_scenario(scenario, seed=DEFAULT_SEED, protocol=None, n_per_arm=None,
                      bootstrap_iterations=None, bootstrap_seed=None):
    """Simulate one planted scenario and analyze it with the pre-registered rules."""
    protocol = protocol or load_protocol()
    raw = simulate(scenario, seed=seed, protocol=protocol, n_per_arm=n_per_arm)
    raw["expected_label"] = scenario
    dataset = attest_synthetic(raw)
    report = analyze_dataset(dataset, protocol=protocol, bootstrap_iterations=bootstrap_iterations,
                             bootstrap_seed=bootstrap_seed)
    report = apply_usability_override(report, protocol)
    report["expected_label"] = scenario
    report["classified_label"] = report["classification"]["label"]
    report["rule_hits"] = report["classification"]["rule_hits"]
    assert_no_auto_promotion(report)
    report["scenario"] = scenario
    report["seed"] = int(seed)
    report["rehearsal_only"] = True
    report["not_human_results"] = True
    report["dataset_digest"] = dataset_digest(dataset)
    report["report_digest"] = report_digest(report)
    return report


def rehearse_all(seed=DEFAULT_SEED, protocol=None, n_per_arm=None, bootstrap_iterations=None,
                 bootstrap_seed=None):
    protocol = protocol or load_protocol()
    reports = []
    for scenario in SCENARIOS:
        reports.append(rehearse_scenario(scenario, seed=seed, protocol=protocol, n_per_arm=n_per_arm,
                                         bootstrap_iterations=bootstrap_iterations,
                                         bootstrap_seed=bootstrap_seed))
    out = {
        "schema": "harness.taste.exposure.rehearsal-bundle/v1",
        "protocol_sha256": protocol["protocol_sha256"],
        "seed": int(seed),
        "status": PROTOCOL_STATUS,
        "status_label_zh": STATUS_LABEL_ZH,
        "synthetic": True,
        "simulated": True,
        "rehearsal_only": True,
        "not_human_results": True,
        "scenarios": reports,
        "summary": {
            "scenarios": len(reports),
            "recovered": sum(1 for r in reports if r["classified_label"] == r["expected_label"]),
            "synthetic": True,
            "status": PROTOCOL_STATUS,
        },
        "note": "演练只是检验判定规则的可复跑性；不是人类结果；status 保持 pending_real_audience。",
    }
    return out


def dataset_digest(dataset):
    return canonical_digest(dataset)


def report_digest(report):
    """Digest of a report's stable content (everything except the digest itself)."""
    doc = dict(report)
    doc.pop("report_digest", None)
    return canonical_digest(doc)


def attest_synthetic(dataset):
    """Attach the synthetic attestation to a dataset: synthetic=true, simulated=true, rehearsal cohort."""
    out = dict(dataset)
    out["synthetic"] = True
    out["simulated"] = True
    out["real_audience"] = False
    out["source"] = REHEARSAL_COHORT
    out["status"] = PROTOCOL_STATUS
    return out


def scan_private(value, where="$"):
    """T01 private-data scan on any JSON value; returns a list of hits."""
    return taste.private_content_hits(value, where)


def assert_private_clean(value, where="$"):
    hits = scan_private(value, where)
    if hits:
        raise ExposureError("private_data_in_refusal", "; ".join(hits))
    return True


# --- CLI ----------------------------------------------------------------------------------------

def _emit(obj, as_json):
    if as_json:
        print(json.dumps(obj, indent=2, sort_keys=True, ensure_ascii=False))
    else:
        print(canonical_json(obj))


def cmd_protocol(args):
    try:
        protocol = load_protocol()
    except ExposureError as exc:
        print("not ok - %s: %s" % (exc.code, exc.message))
        return 1
    summary = protocol_summary(protocol)
    if args.json:
        _emit(summary, True)
    else:
        print(format_protocol_summary(summary))
    return 0


def cmd_rehearse(args):
    try:
        if args.scenario == "all":
            bundle = rehearse_all(seed=args.seed, n_per_arm=args.n, bootstrap_iterations=args.iterations)
            if args.out:
                assert_private_clean(bundle, "bundle")
                with open(args.out, "w", encoding="utf-8") as handle:
                    handle.write(json.dumps(bundle, indent=2, sort_keys=True, ensure_ascii=False) + "\n")
            if args.json:
                _emit(bundle, True)
            else:
                for report in bundle["scenarios"]:
                    print(format_report_line(report))
                print("taste-exposure-rehearsal scenarios=%d recovered=%d status=%s synthetic=true" % (
                    bundle["summary"]["scenarios"], bundle["summary"]["recovered"], bundle["status"]))
            return 0
        report = rehearse_scenario(args.scenario, seed=args.seed, n_per_arm=args.n,
                                   bootstrap_iterations=args.iterations)
        if args.out:
            assert_private_clean(report, "report")
            with open(args.out, "w", encoding="utf-8") as handle:
                handle.write(json.dumps(report, indent=2, sort_keys=True, ensure_ascii=False) + "\n")
        if args.json:
            _emit(report, True)
        else:
            print(format_report_line(report))
            print("status=%s classified=%s expected=%s synthetic=true simulated=true rehearsal_only=true not_human_results=true" % (
                report["status"], report["classified_label"], report["expected_label"]))
        return 0
    except ExposureError as exc:
        print("not ok - %s: %s" % (exc.code, exc.message))
        return 1


def format_report_line(report):
    est = report.get("estimate")
    ci = report.get("ci")
    return "scenario=%-20s expected=%-20s classified=%-20s did_choice=%s ci95=%s status=%s synthetic=true" % (
        report.get("scenario"), report.get("expected_label"), report.get("classified_label"),
        "%+.4f" % est if isinstance(est, (int, float)) else est,
        "[%+.4f, %+.4f]" % (ci[0], ci[1]) if isinstance(ci, list) else ci,
        report.get("status"))


def cmd_analyze(args):
    try:
        protocol = load_protocol()
        with open(args.data, encoding="utf-8") as handle:
            dataset = json.load(handle)
        report = analyze_dataset(dataset, protocol=protocol, bootstrap_iterations=args.iterations,
                                 bootstrap_seed=args.bootstrap_seed)
        report = apply_usability_override(report, protocol)
        report["classified_label"] = report["classification"]["label"]
        report["rule_hits"] = report["classification"]["rule_hits"]
        assert_no_auto_promotion(report)
        assert_private_clean(report, "report")
    except ExposureError as exc:
        print("not ok - %s: %s" % (exc.code, exc.message))
        return 1
    if args.out:
        with open(args.out, "w", encoding="utf-8") as handle:
            handle.write(json.dumps(report, indent=2, sort_keys=True, ensure_ascii=False) + "\n")
    if args.json:
        _emit(report, True)
    else:
        for key in ("scenario", "expected_label", "classified_label", "status", "synthetic", "estimate", "ci"):
            print("%s=%s" % (key, json.dumps(report.get(key), ensure_ascii=False)))
        print("classified=%s" % report["classified_label"])
    return 0


def cmd_classify(args):
    try:
        texts = list(args.text or [])
        if args.data:
            with open(args.data, encoding="utf-8") as handle:
                doc = json.load(handle)
            for participant in doc.get("participants", []):
                for exposure in participant.get("exposures", []):
                    text = exposure.get("fatigue_reason_text")
                    if text:
                        texts.append(text)
        if not texts:
            print("not ok - missing_text: pass --text or --data")
            return 1
        results = []
        for text in texts:
            record = classify_reason(text)
            results.append({"text": text, "classification": record})
        if args.json:
            _emit(results, True)
        else:
            for item in results:
                rec = item["classification"]
                print("cause=%-18s attitude=%-9s lead=%-5s rule=%s | %s" % (
                    rec["cause"], rec["attitude"], rec["lead"], rec["rule"], item["text"]))
        return 0
    except ExposureError as exc:
        print("not ok - %s: %s" % (exc.code, exc.message))
        return 1


def build_parser():
    parser = argparse.ArgumentParser(prog="exposure.py",
                                     description="Taste RSI T10 repeated-exposure protocol, offline rehearsal and analysis")
    sub = parser.add_subparsers(dest="command")
    p_protocol = sub.add_parser("protocol", help="print the pre-registered protocol summary (status pending_real_audience)")
    p_protocol.add_argument("--json", action="store_true")
    p_protocol.set_defaults(func=cmd_protocol)

    p_rehearse = sub.add_parser("rehearse", help="run the synthetic rehearsal for one scenario or all")
    p_rehearse.add_argument("--scenario", default="all", choices=("all",) + SCENARIOS)
    p_rehearse.add_argument("--seed", type=int, default=DEFAULT_SEED)
    p_rehearse.add_argument("--n", type=int, default=None, help="override n per arm (rehearsal only)")
    p_rehearse.add_argument("--iterations", type=int, default=None)
    p_rehearse.add_argument("--json", action="store_true")
    p_rehearse.add_argument("--out", default=None)
    p_rehearse.set_defaults(func=cmd_rehearse)

    p_analyze = sub.add_parser("analyze", help="analyze a participant-level dataset JSON (synthetic or imported)")
    p_analyze.add_argument("--data", required=True)
    p_analyze.add_argument("--iterations", type=int, default=None)
    p_analyze.add_argument("--bootstrap-seed", type=int, default=None)
    p_analyze.add_argument("--json", action="store_true")
    p_analyze.add_argument("--out", default=None)
    p_analyze.set_defaults(func=cmd_analyze)

    p_classify = sub.add_parser("classify", help="classify reason text(s) with the T05 taxonomy")
    p_classify.add_argument("--text", action="append", default=None)
    p_classify.add_argument("--data", default=None)
    p_classify.add_argument("--json", action="store_true")
    p_classify.set_defaults(func=cmd_classify)
    return parser


def main(argv=None):
    parser = build_parser()
    args = parser.parse_args(argv)
    if not getattr(args, "func", None):
        parser.print_help()
        return 2
    return args.func(args)


if __name__ == "__main__":
    raise SystemExit(main())

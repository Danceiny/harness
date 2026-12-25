#!/usr/bin/env python3
"""Taste RSI T12 (#152): event-time rolling backtest of frozen trend predictions and source value.

Public API:
  load_protocol() / protocol_sha256()
  load_ledger(path) / ledger_sha256(doc) / verify_ledger(doc) -> raises BacktestError("ledger_hash_mismatch")
  amend_ledger(ledger, amendments, amended_at) -> NEW ledger document (ledger_version + 1); input untouched
  run_backtest(ledger, observations, labels, now, protocol=None) -> result dict
  calibration(result) -> ECE, MCE, bins, Brier decomposition
  source_value(ledger, observations, labels, now, costs=None, protocol=None) -> leave-one-source-out + cost table
  cost_table(taste_dir=None) -> frozen per-source cost table computed from the T03/T04 ledgers and manifests
  decide(result) -> decision dict
  summary_line(result, decision, tests="0/0") -> assertable last line

Rules are frozen in backtest_protocol.json (backtest_protocol_sha256 verified on load).
Pure, deterministic, stdlib only, Python 3.9 compatible, no network, no wall clock.
"""
from __future__ import annotations

import argparse
import copy
import hashlib
import json
import math
import os
import sys
from datetime import datetime, timezone

HERE = os.path.dirname(os.path.abspath(__file__))
TASTE_DIR = os.path.dirname(HERE)
PROTOCOL_PATH = os.path.join(HERE, "backtest_protocol.json")
LEDGER_PATH = os.path.join(HERE, "predictions.json")
OBSERVATIONS_PATH = os.path.join(HERE, "observations.json")
LABELS_DIR = os.path.join(HERE, "labels")
SOURCES_PATH = os.path.join(HERE, "sources.json")

PREDICTIONS_SCHEMA = "harness.taste.backtest.predictions/v1"
OBSERVATIONS_SCHEMA = "harness.taste.backtest.observations/v1"
LABELS_SCHEMA = "harness.taste.backtest.labels/v1"
RESULT_SCHEMA = "harness.taste.backtest.result/v1"
CALIBRATION_SCHEMA = "harness.taste.backtest.calibration/v1"
SOURCES_SCHEMA = "harness.taste.backtest.sources/v1"
COSTS_SCHEMA = "harness.taste.backtest.source-costs/v1"
PROTOCOL_SCHEMA = "harness.taste.backtest.protocol/v1"

DIRECTIONS = ("up", "down", "flat")
LABEL_KINDS = ("independent_blind", "observed_measurement", "simulated_blind", "none")
REAL_KINDS = ("independent_blind", "observed_measurement")
FROZEN_IDENTITY_FIELDS = ("id", "issued_at", "due_at", "method", "sources")

# Cost provenance: which ledger.jsonl files and locked manifests back each source id. Paths are relative
# to experiments/taste/. A source with neither a ledger row nor a manifest entry has unknown cost.
COST_BINDINGS = {
    "github-search": {
        "ledgers": ["collector/demo/state/ledger.jsonl"],
        "manifests": [["snapshots/2026-12-23/manifest.json", "github-search-"]],
    },
    "chrome-csspopularity": {
        "ledgers": [],
        "manifests": [["snapshots/2026-12-23/manifest.json", "chrome-csspopularity"]],
    },
    "chrome-status-timeline-508": {
        "ledgers": [],
        "manifests": [["snapshots/2026-12-23/manifest.json", "chrome-timeline-508"]],
    },
    "npm-search": {
        "ledgers": ["supply/snapshots/2026-12-24/ledger.jsonl"],
        "manifests": [["supply/snapshots/2026-12-24/manifest.json", "npm-search--"]],
    },
    "wordpress-themes": {
        "ledgers": ["supply/snapshots/2026-12-24/ledger.jsonl"],
        "manifests": [["supply/snapshots/2026-12-24/manifest.json", "wordpress-themes--"]],
    },
    "hn-algolia-glassmorphism-2026-12-23": {
        "ledgers": [],
        "manifests": [["fatigue/snapshots/2026-12-23/manifest.json", "*"]],
    },
    "t09-judge": {
        "ledgers": [],
        "manifests": [],
    },
}


class BacktestError(Exception):
    """A named refusal: `code` is a stable, assertable error code."""

    def __init__(self, code, message, where=None):
        super().__init__(message)
        self.code = code
        self.message = message
        self.where = where

    def as_dict(self):
        out = {"code": self.code, "message": self.message}
        if self.where:
            out["where"] = self.where
        return out


# --- canonical JSON and instants -------------------------------------------------------------

def canonical_json(obj):
    return json.dumps(obj, sort_keys=True, separators=(",", ":"), ensure_ascii=False)


def canonical_bytes(obj):
    return canonical_json(obj).encode("utf-8")


def sha256_hex(data):
    return hashlib.sha256(data).hexdigest()


def canonical_digest(obj):
    return sha256_hex(canonical_bytes(obj))


def load_json(path):
    with open(path, encoding="utf-8") as handle:
        return json.load(handle)


def is_unknown(value):
    return (
        isinstance(value, dict)
        and set(value.keys()) == {"unknown"}
        and isinstance(value.get("unknown"), str)
        and bool(value["unknown"].strip())
    )


def unknown(reason):
    return {"unknown": reason}


def parse_instant(value, where=None):
    """Parse an RFC 3339 instant with offset into an aware UTC datetime."""
    if not isinstance(value, str) or "T" not in value or len(value) < 20:
        raise BacktestError("invalid_instant", "not an RFC 3339 instant with offset: %r" % (value,), where)
    text = value.replace("Z", "+00:00")
    if "." in text:
        head, tail = text.split(".", 1)
        frac, offset = tail, ""
        for sep in ("+", "-"):
            if sep in tail:
                frac, offset = tail.rsplit(sep, 1)
                offset = sep + offset
                break
        text = head + "." + (frac + "000000")[:6] + offset
    try:
        dt = datetime.fromisoformat(text)
    except ValueError:
        raise BacktestError("invalid_instant", "not an RFC 3339 instant with offset: %r" % (value,), where)
    if dt.tzinfo is None:
        raise BacktestError("invalid_instant", "instant lacks an offset: %r" % (value,), where)
    return dt.astimezone(timezone.utc)


def iso(dt):
    return dt.strftime("%Y-%m-%dT%H:%M:%SZ")


# --- protocol ---------------------------------------------------------------------------------

def protocol_sha256(path=None):
    doc = load_json(path or PROTOCOL_PATH)
    doc = {k: v for k, v in doc.items() if k != "backtest_protocol_sha256"}
    return canonical_digest(doc)


def load_protocol(path=None):
    doc = load_json(path or PROTOCOL_PATH)
    stated = doc.get("backtest_protocol_sha256")
    actual = protocol_sha256(path)
    if stated != actual:
        raise BacktestError("protocol_hash_mismatch",
                            "backtest_protocol_sha256 %r does not match content %r" % (stated, actual))
    return doc


# --- ledger hash and amendments ---------------------------------------------------------------

def ledger_sha256(doc):
    """sha256 of the canonical ledger document without its own ledger_sha256 field."""
    body = {k: v for k, v in doc.items() if k != "ledger_sha256"}
    return canonical_digest(body)


def verify_ledger(doc):
    stated = doc.get("ledger_sha256")
    actual = ledger_sha256(doc)
    if stated != actual:
        raise BacktestError("ledger_hash_mismatch",
                            "ledger_sha256 %r does not match content %r: the frozen ledger was edited in place"
                            % (stated, actual))
    return actual


def load_ledger(path, verify=True):
    doc = load_json(path)
    if verify:
        verify_ledger(doc)
    return doc


def amend_ledger(ledger, amendments, amended_at):
    """Create a NEW ledger version; the input ledger document is never modified.

    Each amendment: {amendment_id, prediction_id, reason, changes: {field: new_value}}.
    A change to a frozen identity field (id, issued_at, due_at, method, sources) is refused with
    amendment_invalid: a prediction cannot be re-issued or re-dated after the fact.
    The frozen `predictions` array is unchanged; the backtest always scores it.
    """
    verify_ledger(ledger)
    parse_instant(amended_at, where="amended_at")
    by_id = {p["id"]: p for p in ledger.get("predictions", [])}
    new = copy.deepcopy(ledger)
    entry_list = []
    existing = len(new.get("amendments", []))
    for index, item in enumerate(amendments):
        pid = item.get("prediction_id")
        if pid not in by_id:
            raise BacktestError("amendment_invalid", "unknown prediction_id %r" % (pid,))
        reason = item.get("reason")
        if not isinstance(reason, str) or not reason.strip():
            raise BacktestError("amendment_invalid", "amendment for %r needs a reason" % (pid,))
        changes = item.get("changes") or {}
        if not isinstance(changes, dict) or not changes:
            raise BacktestError("amendment_invalid", "amendment for %r needs changes" % (pid,))
        for field in sorted(changes):
            if field in FROZEN_IDENTITY_FIELDS:
                raise BacktestError("amendment_invalid",
                                    "field %r is frozen and cannot be amended in place for %r" % (field, pid))
        original = copy.deepcopy(by_id[pid])
        amended = copy.deepcopy(original)
        diff = {}
        for field in sorted(changes):
            diff[field] = {"from": original.get(field), "to": changes[field]}
            amended[field] = changes[field]
        entry = {
            "amendment_id": item.get("amendment_id") or ("am-%s-%d" % (pid, existing + index + 1)),
            "prediction_id": pid,
            "amended_at": amended_at,
            "reason": reason,
            "changes": diff,
            "original": original,
            "amended_prediction": amended,
        }
        entry_list.append(entry)
    new["amendments"] = list(ledger.get("amendments", [])) + entry_list
    new["ledger_version"] = int(ledger.get("ledger_version", 1)) + 1
    new["amended_at"] = amended_at
    new["predictions"] = copy.deepcopy(ledger.get("predictions", []))
    new["ledger_sha256"] = ledger_sha256(new)
    return new


# --- observations and labels ------------------------------------------------------------------

def _normalize_observations(observations):
    if isinstance(observations, dict) and "observations" in observations:
        observations = observations["observations"]
    out = []
    for o in observations:
        if not isinstance(o, dict) or "id" not in o or "metric" not in o or "event_at" not in o or "collected_at" not in o:
            raise BacktestError("invalid_observation",
                                "observation needs id, metric, event_at, collected_at: %r" % (o,))
        parse_instant(o["event_at"], where="observation %s event_at" % o["id"])
        parse_instant(o["collected_at"], where="observation %s collected_at" % o["id"])
        out.append(o)
    return out


def _normalize_labels(labels):
    if labels is None:
        return []
    if isinstance(labels, dict) and "labels" in labels:
        labels = labels["labels"]
    out = []
    for lab in labels:
        if not isinstance(lab, dict) or "prediction_id" not in lab or "labeled_at" not in lab:
            raise BacktestError("invalid_label", "label needs prediction_id and labeled_at: %r" % (lab,))
        parse_instant(lab["labeled_at"], where="label %s labeled_at" % lab.get("prediction_id"))
        out.append(lab)
    return out


def _obs_key(o):
    return (parse_instant(o["event_at"]), parse_instant(o["collected_at"]), o["id"])


def _admissible_at(obs, t):
    return parse_instant(obs["event_at"]) <= t and parse_instant(obs["collected_at"]) <= t


def _numeric_value(obs):
    v = obs.get("value")
    if isinstance(v, bool) or not isinstance(v, (int, float)):
        return None
    return float(v)


def _direction_from_pct(pct, band):
    if pct is None:
        return None
    if pct >= band:
        return "up"
    if pct <= -band:
        return "down"
    return "flat"


def _baseline_series(metric, obs, issued_dt):
    """Admissible observations of `metric` at issued_at, one point per period (latest by collection),
    ordered by (event_at, collected_at, id). This dedupes re-measurements of the same closed period."""
    admissible = [o for o in obs if o["metric"] == metric and _admissible_at(o, issued_dt)]
    by_period = {}
    for o in admissible:
        period = o.get("period")
        key = (period,)
        if key not in by_period or _obs_key(o)[:2] >= _obs_key(by_period[key])[:2]:
            by_period[key] = o
    return sorted(by_period.values(), key=_obs_key)


# --- the backtest -----------------------------------------------------------------------------

def bt_ref_known(ref):
    """True when a reference block is a known observation (dict with an observation_id)."""
    return isinstance(ref, dict) and "observation_id" in ref


def _mean(values):
    """Arithmetic mean of the defined (non-None) values; None when nothing is defined."""
    defined = [v for v in values if v is not None]
    return sum(defined) / float(len(defined)) if defined else None


def _fmt_opt(x):
    return ("%.4f" % x) if x is not None else "n/a"


def _brier(p, y):
    return (p - y) ** 2


def _log_loss(p, y, clip):
    pc = min(max(p, clip), 1.0 - clip)
    return -(y * math.log(pc) + (1 - y) * math.log(1.0 - pc))


def _round(x, places=6):
    if x is None:
        return None
    return round(float(x), places)


def _run_protocol_params(protocol):
    params = protocol.get("direction_rule", {})
    scoring = protocol.get("scoring", {})
    useful_rule = protocol.get("usefulness_rule", {})
    return {
        "flat_band": float(params.get("flat_band_pct", 2.0)),
        "clip": float(scoring.get("log_loss_clip", 0.01)),
        "min_improvement": float(useful_rule.get("min_brier_improvement", 0.05)),
    }


def run_backtest(ledger, observations, labels, now, protocol=None, _lenient_inputs=False):
    """Event-time rolling backtest of a frozen prediction ledger.

    ledger: predictions document (harness.taste.backtest.predictions/v1) with ledger_sha256
    observations: list or {observations: [...]} of {id, metric, period, value, unit, source,
        event_at, collected_at, ...} (harness.taste.backtest.observations/v1)
    labels: list or {labels: [...]} of {prediction_id, label_kind, outcome, labeled_at, ...}
    now: RFC 3339 instant; only predictions issued_at <= now and labels labeled_at <= now are used
    """
    if protocol is None:
        protocol = load_protocol()
    else:
        stated = protocol.get("backtest_protocol_sha256")
        if stated not in (None, protocol_sha256()):
            raise BacktestError("protocol_hash_mismatch", "supplied protocol hash does not match its content")
    if not isinstance(ledger, dict) or ledger.get("schema") != PREDICTIONS_SCHEMA:
        raise BacktestError("invalid_ledger", "ledger schema must be %s" % PREDICTIONS_SCHEMA)
    verify_ledger(ledger)

    now_dt = parse_instant(now, where="now")
    obs = _normalize_observations(observations)
    obs_by_id = {o["id"]: o for o in obs}
    labs = _normalize_labels(labels)
    labels_by_pid = {}
    for lab in labs:
        pid = lab.get("prediction_id")
        if pid in labels_by_pid:
            raise BacktestError("duplicate_label", "more than one label record for prediction %r" % (pid,))
        labels_by_pid[pid] = lab

    prm = _run_protocol_params(protocol)
    flat_band, clip, min_imp = prm["flat_band"], prm["clip"], prm["min_improvement"]

    results = []
    for pred in sorted(ledger.get("predictions", []), key=lambda p: (parse_instant(p["issued_at"]), p["id"])):
        pid = pred["id"]
        issued_dt = parse_instant(pred["issued_at"], where="prediction %s issued_at" % pid)
        due_dt = parse_instant(pred["due_at"], where="prediction %s due_at" % pid)
        if issued_dt > now_dt:
            raise BacktestError("prediction_issued_after_now",
                                "prediction %s issued_at %s is after now %s" % (pid, pred["issued_at"], now), pid)
        if due_dt < issued_dt:
            raise BacktestError("invalid_prediction", "prediction %s due_at is before issued_at" % pid)
        if pred.get("direction") not in DIRECTIONS:
            raise BacktestError("invalid_prediction",
                                "prediction %s direction %r is not one of %s" % (pid, pred.get("direction"), DIRECTIONS))
        prob = pred.get("probability")
        if isinstance(prob, bool) or not isinstance(prob, (int, float)) or not (0.0 <= float(prob) <= 1.0):
            raise BacktestError("invalid_prediction", "prediction %s probability must be in [0, 1]" % pid)

        item = {
            "id": pid,
            "issued_at": pred["issued_at"],
            "due_at": pred["due_at"],
            "audience": pred.get("audience"),
            "region": pred.get("region"),
            "metric": pred["metric"],
            "period": pred.get("period"),
            "hypothesis": pred.get("hypothesis"),
            "direction": pred["direction"],
            "probability": float(prob),
            "method": pred.get("method"),
            "sources": list(pred.get("sources") or []),
            "falsification": pred.get("falsification"),
            "label_source": pred.get("label_source"),
            "scored": False,
        }

        # lookahead check on explicitly declared inputs: nothing collected or evented after issued_at
        for ref in pred.get("input_refs") or []:
            if ref not in obs_by_id:
                if _lenient_inputs:
                    item["input_refs_missing"] = sorted(r for r in (pred.get("input_refs") or []) if r not in obs_by_id)
                    break
                raise BacktestError("unknown_observation_ref",
                                    "prediction %s input_ref %r is not an observation" % (pid, ref), pid)
            o = obs_by_id[ref]
            if parse_instant(o["event_at"]) > issued_dt or parse_instant(o["collected_at"]) > issued_dt:
                raise BacktestError("lookahead_refused",
                                    "prediction %s input %s has event_at %s / collected_at %s after issued_at %s"
                                    % (pid, ref, o["event_at"], o["collected_at"], pred["issued_at"]), pid)

        # baseline series at issued_at: one point per period, only records admissible at issued_at
        series = _baseline_series(pred["metric"], obs, issued_dt)
        ref_obs = series[-1] if series else None
        ref_val = _numeric_value(ref_obs) if ref_obs is not None else None
        item["series_at_issue"] = [{"period": o.get("period"), "observation_id": o["id"], "value": o.get("value"),
                                    "event_at": o["event_at"], "collected_at": o["collected_at"]} for o in series]

        if ref_obs is None or ref_val is None:
            if due_dt > now_dt:
                item["status"] = "not_due"
                item["reference"] = unknown("not_due")
            else:
                item["status"] = "reference_unavailable"
                item["reference"] = unknown("no_observation_of_metric_admissible_at_issued_at")
            item["baselines"] = {"constant": unknown("reference_unavailable"),
                                 "trend_extrapolation": unknown("reference_unavailable")}
            item["outcome"] = unknown("not_due" if due_dt > now_dt else "reference_unavailable")
            item["label"] = unknown("not_due" if due_dt > now_dt else "reference_unavailable")
            results.append(item)
            continue

        item["reference"] = {"observation_id": ref_obs["id"], "value": ref_val, "event_at": ref_obs["event_at"],
                             "collected_at": ref_obs["collected_at"], "source": ref_obs.get("source")}
        baseline = {"constant": {"direction": "flat", "value": ref_val, "basis": "keep the last observed value"}}
        if len(series) >= 2:
            prev_val = _numeric_value(series[-2])
            prev_id = series[-2]["id"]
            if prev_val is None or prev_val == 0:
                baseline["trend_extrapolation"] = unknown("previous_value_not_numeric_or_zero")
            else:
                step_pct = (ref_val - prev_val) / prev_val * 100.0
                proj = ref_val * (1.0 + step_pct / 100.0)
                baseline["trend_extrapolation"] = {
                    "direction": _direction_from_pct(step_pct, flat_band),
                    "value": _round(proj, 6),
                    "last_step_pct": _round(step_pct, 6),
                    "from_observation_id": prev_id,
                    "basis": "continue the last observed percentage change one step",
                }
        else:
            baseline["trend_extrapolation"] = unknown("fewer_than_two_points_at_issued_at")
        item["baselines"] = copy.deepcopy(baseline)

        if due_dt > now_dt:
            item["status"] = "not_due"
            item["outcome"] = unknown("not_due")
            item["label"] = unknown("not_due")
            results.append(item)
            continue

        # outcome at due_at: same metric+period, available at due_at, and not already readable at issued_at
        matching = [o for o in obs if o["metric"] == pred["metric"] and o.get("period") == pred.get("period")]
        prospective_all = [o for o in matching if not _admissible_at(o, issued_dt)]
        if not matching:
            item["status"] = "expired_no_label"
            item["outcome"] = unknown("no_outcome_observation_for_metric_period")
            item["label"] = unknown("no_outcome_observation")
            results.append(item)
            continue
        if not prospective_all:
            item["status"] = "outcome_known_at_issue"
            item["outcome"] = unknown("outcome_known_at_issue")
            item["label"] = unknown("outcome_known_at_issue")
            results.append(item)
            continue
        prospective_at_due = [o for o in prospective_all
                              if parse_instant(o["event_at"]) <= due_dt and parse_instant(o["collected_at"]) <= due_dt]
        if not prospective_at_due:
            # evidence for this metric+period exists only after due_at: future information, refused
            item["status"] = "lookahead_refused"
            raise BacktestError("lookahead_refused",
                                "prediction %s: observations for %s/%s exist but none has event_at <= due_at %s and collected_at <= due_at; earliest collected_at %s"
                                % (pid, pred["metric"], pred.get("period"), pred["due_at"],
                                   min(o["collected_at"] for o in prospective_all)), pid)
        outcome_obs = sorted(prospective_at_due,
                             key=lambda o: (parse_instant(o["event_at"]), parse_instant(o["collected_at"]), o["id"]))[-1]
        out_val = _numeric_value(outcome_obs)
        if out_val is None:
            item["status"] = "expired_no_label"
            item["outcome"] = unknown("outcome_value_not_numeric")
            item["label"] = unknown("outcome_value_not_numeric")
            results.append(item)
            continue
        pct = (out_val - ref_val) / ref_val * 100.0 if ref_val != 0 else None
        realized = _direction_from_pct(pct, flat_band)
        item["outcome"] = {
            "observation_id": outcome_obs["id"],
            "value": out_val,
            "event_at": outcome_obs["event_at"],
            "collected_at": outcome_obs["collected_at"],
            "source": outcome_obs.get("source"),
            "relative_change_pct": _round(pct, 6),
            "realized_direction": realized,
            "event_correct": realized == pred["direction"],
            "y": 1 if realized == pred["direction"] else 0,
        }

        # label: labels labeled after now are not yet known
        lab = labels_by_pid.get(pid)
        if lab is not None and parse_instant(lab["labeled_at"]) > now_dt:
            lab = None
        if lab is None:
            item["status"] = "expired_no_label"
            item["label"] = {"label_kind": "none", "outcome": unknown("no_label_at_now")}
            results.append(item)
            continue

        kind = lab.get("label_kind")
        if kind not in LABEL_KINDS:
            raise BacktestError("invalid_label",
                                "label %r for %s has unknown label_kind %r" % (lab.get("label_id"), pid, kind), pid)
        if kind == "none":
            item["status"] = "expired_no_label"
            item["label"] = {"label_kind": "none", "label_id": lab.get("label_id"),
                             "reason": lab.get("reason"), "outcome": unknown("no_label")}
            results.append(item)
            continue
        if kind == "simulated_blind":
            if not (lab.get("simulated") is True and lab.get("real_human") is False and lab.get("synthetic") is True):
                raise BacktestError("simulated_label_not_marked",
                                    "simulated_blind label %r must be simulated=true, real_human=false, synthetic=true"
                                    % (lab.get("label_id"),), pid)
            item["status"] = "simulated_only"
            item["label"] = {
                "label_id": lab.get("label_id"), "label_kind": "simulated_blind",
                "source": lab.get("source"), "outcome": lab.get("outcome"),
                "real_human": False, "simulated": True, "synthetic": True,
                "evidence_refs": list(lab.get("evidence_refs") or []),
                "note": "SIMULATED: never validated, never refuted, never counted in real scores or calibration",
            }
            results.append(item)
            continue

        # real label: independent_blind or observed_measurement
        if kind == "independent_blind":
            if not (lab.get("real_human") is True and lab.get("simulated") is False and lab.get("synthetic") is False):
                raise BacktestError("independent_label_not_real",
                                    "independent_blind label %r must be real_human=true, simulated=false, synthetic=false"
                                    % (lab.get("label_id"),), pid)
        if kind == "observed_measurement":
            if lab.get("simulated") is not False or lab.get("synthetic") is not False:
                raise BacktestError("observed_measurement_not_real",
                                    "observed_measurement label %r must be simulated=false, synthetic=false"
                                    % (lab.get("label_id"),), pid)
            if lab.get("outcome_observation_id") is not None and lab["outcome_observation_id"] != outcome_obs["id"]:
                raise BacktestError("label_outcome_mismatch",
                                    "label %r names outcome %r but event-time outcome is %r"
                                    % (lab.get("label_id"), lab["outcome_observation_id"], outcome_obs["id"]), pid)
            if lab.get("observed_direction") is not None and lab["observed_direction"] != realized:
                raise BacktestError("label_outcome_mismatch",
                                    "label %r observed_direction %r != realized %r"
                                    % (lab.get("label_id"), lab["observed_direction"], realized), pid)

        y = item["outcome"]["y"]
        p = float(prob)
        pred_brier = _brier(p, y)
        pred_ll = _log_loss(p, y, clip)
        base_scores = {}
        for name in ("constant", "trend_extrapolation"):
            b = baseline[name]
            if is_unknown(b):
                base_scores[name] = {"brier": None, "log_loss": None, "direction": None, "probability_of_event": None}
            else:
                pb = 1.0 if b["direction"] == pred["direction"] else 0.0
                base_scores[name] = {"brier": _brier(pb, y), "log_loss": _log_loss(pb, y, clip),
                                     "direction": b["direction"], "probability_of_event": pb}
        both = base_scores["constant"]["brier"] is not None and base_scores["trend_extrapolation"]["brier"] is not None
        useful = bool(both and pred_brier <= base_scores["constant"]["brier"] - min_imp
                      and pred_brier <= base_scores["trend_extrapolation"]["brier"] - min_imp)
        item["scored"] = True
        item["status"] = "scored"
        item["label"] = {"label_id": lab.get("label_id"), "label_kind": kind, "source": lab.get("source"),
                         "outcome": lab.get("outcome"), "real_human": bool(lab.get("real_human")),
                         "simulated": False, "synthetic": False,
                         "evidence_refs": list(lab.get("evidence_refs") or [])}
        item["scores"] = {
            "y": y,
            "probability": p,
            "prediction": {"brier": _round(pred_brier), "log_loss": _round(pred_ll)},
            "constant": {k: (_round(v) if isinstance(v, float) else v) for k, v in base_scores["constant"].items()},
            "trend_extrapolation": {k: (_round(v) if isinstance(v, float) else v) for k, v in base_scores["trend_extrapolation"].items()},
            "beats_constant_by": _round(base_scores["constant"]["brier"] - pred_brier) if base_scores["constant"]["brier"] is not None else None,
            "beats_trend_extrapolation_by": _round(base_scores["trend_extrapolation"]["brier"] - pred_brier) if base_scores["trend_extrapolation"]["brier"] is not None else None,
            "useful": useful,
        }
        results.append(item)

    # counts
    counts = {
        "total": len(results), "due": 0, "labeled_real": 0, "labeled_real_independent_blind": 0,
        "labeled_real_observed_measurement": 0, "simulated_only": 0, "expired_no_label": 0,
        "unknown_no_label": 0, "not_due": 0, "scored": 0, "outcome_known_at_issue": 0,
        "reference_unavailable": 0,
    }
    for r in results:
        st = r["status"]
        if st == "not_due":
            counts["not_due"] += 1
            continue
        counts["due"] += 1
        if st == "reference_unavailable":
            counts["reference_unavailable"] += 1
            counts["unknown_no_label"] += 1
        elif st == "outcome_known_at_issue":
            counts["outcome_known_at_issue"] += 1
            counts["unknown_no_label"] += 1
        elif st == "simulated_only":
            counts["simulated_only"] += 1
            counts["unknown_no_label"] += 1
        elif st == "expired_no_label":
            counts["expired_no_label"] += 1
            counts["unknown_no_label"] += 1
        elif st == "scored":
            counts["scored"] += 1
            counts["labeled_real"] += 1
            if r["label"]["label_kind"] == "independent_blind":
                counts["labeled_real_independent_blind"] += 1
            else:
                counts["labeled_real_observed_measurement"] += 1
    due = counts["due"]

    def aggregate(filter_fn=None):
        scored = [r for r in results if r.get("scored") and (filter_fn is None or filter_fn(r))]
        if not scored:
            return {"n": 0, "useful": 0, "prediction": {"brier": None, "log_loss": None, "n": 0},
                    "constant": {"brier": None, "log_loss": None, "n": 0},
                    "trend_extrapolation": {"brier": None, "log_loss": None, "n": 0},
                    "paired": {"n": 0, "note": unknown("no_scored_predictions_in_this_group")}}
        out = {"n": len(scored), "useful": sum(1 for r in scored if r["scores"]["useful"])}
        out["prediction"] = {
            "brier": _round(_mean([r["scores"]["prediction"]["brier"] for r in scored])),
            "log_loss": _round(_mean([r["scores"]["prediction"]["log_loss"] for r in scored])),
            "n": len(scored),
        }
        for name in ("constant", "trend_extrapolation"):
            vals = [r for r in scored if r["scores"][name]["brier"] is not None]
            out[name] = {
                "brier": _round(_mean([r["scores"][name]["brier"] for r in vals])) if vals else None,
                "log_loss": _round(_mean([r["scores"][name]["log_loss"] for r in vals])) if vals else None,
                "n": len(vals),
            }
        paired = [r for r in scored
                  if r["scores"]["constant"]["brier"] is not None and r["scores"]["trend_extrapolation"]["brier"] is not None]
        if paired:
            out["paired"] = {
                "n": len(paired),
                "prediction": _round(_mean([r["scores"]["prediction"]["brier"] for r in paired])),
                "constant": _round(_mean([r["scores"]["constant"]["brier"] for r in paired])),
                "trend_extrapolation": _round(_mean([r["scores"]["trend_extrapolation"]["brier"] for r in paired])),
                "gap_to_constant": _round(_mean([r["scores"]["beats_constant_by"] for r in paired])),
                "gap_to_trend_extrapolation": _round(_mean([r["scores"]["beats_trend_extrapolation_by"] for r in paired])),
            }
        else:
            out["paired"] = {"n": 0, "note": unknown("no_scored_prediction_with_both_baselines")}
        return out

    aggregates = {
        "all_scored": aggregate(),
        "by_kind": {
            "independent_blind": aggregate(lambda r: r["label"]["label_kind"] == "independent_blind"),
            "observed_measurement": aggregate(lambda r: r["label"]["label_kind"] == "observed_measurement"),
        },
        "by_method": {
            "trend": aggregate(lambda r: r["method"] == "trend"),
            "trend_extrapolation": aggregate(lambda r: r["method"] == "trend_extrapolation"),
            "constant": aggregate(lambda r: r["method"] == "constant"),
        },
    }

    coverage = {
        "total": counts["total"],
        "due": due,
        "labeled_real": counts["labeled_real"],
        "labeled_real_independent_blind": counts["labeled_real_independent_blind"],
        "labeled_real_observed_measurement": counts["labeled_real_observed_measurement"],
        "simulated_only": counts["simulated_only"],
        "expired_no_label": counts["expired_no_label"],
        "unknown_no_label": counts["unknown_no_label"],
        "not_due": counts["not_due"],
        "scored": counts["scored"],
        "outcome_known_at_issue": counts["outcome_known_at_issue"],
        "reference_unavailable": counts["reference_unavailable"],
        "usable_label_coverage": _round(counts["labeled_real"] / float(due)) if due else None,
        "real_independent_blind_coverage": _round(counts["labeled_real_independent_blind"] / float(due)) if due else None,
        "note": "expired_no_label, simulated_only, outcome_known_at_issue and due reference_unavailable are unknown and excluded from every score; not_due is not scored; simulated_blind never validates",
    }

    result = {
        "schema": RESULT_SCHEMA,
        "issue": 152,
        "now": iso(now_dt),
        "protocol_sha256": protocol.get("backtest_protocol_sha256") or protocol_sha256(),
        "ledger_sha256": ledger.get("ledger_sha256"),
        "ledger_version": ledger.get("ledger_version", 1),
        "amendments_ignored": [
            {"amendment_id": a.get("amendment_id"), "prediction_id": a.get("prediction_id"),
             "amended_at": a.get("amended_at"), "reason": a.get("reason"),
             "note": "recorded for audit only; the frozen original prediction is scored"}
            for a in ledger.get("amendments", [])
        ],
        "counts": counts,
        "coverage": coverage,
        "aggregates": aggregates,
        "predictions": results,
        "usefulness_rule": {
            "min_brier_improvement": min_imp,
            "per_prediction": (protocol.get("usefulness_rule") or {}).get("per_prediction"),
            "method_level": (protocol.get("usefulness_rule") or {}).get("method_level"),
        },
        "limits": [
            "offline only: reads locked files on disk; zero network calls; zero model calls",
            "only real independent_blind labels can make a prediction validated; observed_measurement is a real measurement, not a blind aesthetic judgment",
            "simulated_blind labels are reported separately and never validate or refute",
            "expired_no_label predictions are unknown and are not counted correct or wrong; not_due predictions are not scored",
        ],
    }
    result["result_digest"] = canonical_digest(result)
    return result


# --- calibration ------------------------------------------------------------------------------

def _calibration_for(scored, n_bins):
    if not scored:
        return {"n": 0, "bins": [], "ece": None, "mce": None, "brier": None,
                "brier_decomposition": None, "note": unknown("no_scored_predictions")}
    bins = []
    for i in range(n_bins):
        lo = i / float(n_bins)
        hi = (i + 1) / float(n_bins)
        members = []
        for r in scored:
            p = r["scores"]["probability"]
            if (lo <= p < hi) or (i == n_bins - 1 and p == 1.0):
                members.append(r)
        if members:
            mean_p = _mean([r["scores"]["probability"] for r in members])
            mean_y = _mean([float(r["scores"]["y"]) for r in members])
            spread = _mean([(r["scores"]["probability"] - mean_p) ** 2 for r in members])
            bins.append({
                "bin": i, "lo": _round(lo, 2), "hi": _round(hi, 2), "n": len(members),
                "mean_p": _round(mean_p), "mean_y": _round(mean_y),
                "gap": _round(abs(mean_p - mean_y)),
                "within_bin_spread": _round(spread),
                "members": [r["id"] for r in members],
            })
    n = len(scored)
    base_rate = _mean([float(r["scores"]["y"]) for r in scored])
    ece = mce = reliability = resolution = spread_total = 0.0
    for b in bins:
        w = b["n"] / float(n)
        ece += w * b["gap"]
        mce = max(mce, b["gap"])
        reliability += w * ((b["mean_p"] - b["mean_y"]) ** 2)
        resolution += w * ((b["mean_y"] - base_rate) ** 2)
        spread_total += w * b["within_bin_spread"]
    uncertainty = base_rate * (1.0 - base_rate)
    brier = _mean([r["scores"]["prediction"]["brier"] for r in scored])
    return {
        "n": n,
        "bins": bins,
        "ece": _round(ece),
        "mce": _round(mce),
        "brier": _round(brier),
        "brier_decomposition": {
            "reliability": _round(reliability),
            "within_bin_spread": _round(spread_total),
            "resolution": _round(resolution),
            "uncertainty": _round(uncertainty),
            "base_rate": _round(base_rate),
            "sum_check": _round(reliability + spread_total - resolution + uncertainty),
        },
    }


def calibration(result, protocol=None):
    """Expected calibration error, fixed-bin reliability table and Brier decomposition over scored predictions."""
    if protocol is None:
        protocol = load_protocol()
    n_bins = int((protocol.get("calibration") or {}).get("bins_count", 10))
    scored = [r for r in result.get("predictions", []) if r.get("scored")]
    out = {
        "schema": CALIBRATION_SCHEMA,
        "now": result.get("now"),
        "ledger_sha256": result.get("ledger_sha256"),
        "n_scored": len(scored),
        "bins_count": n_bins,
        "small_n": len(scored) < 20,
        "note": "descriptive only when small_n is true (N < 20); not a calibration claim",
        "by_kind": {},
    }
    out.update(_calibration_for(scored, n_bins))
    for kind in ("independent_blind", "observed_measurement"):
        sub = [r for r in scored if r["label"]["label_kind"] == kind]
        out["by_kind"][kind] = _calibration_for(sub, n_bins)
    return out


# --- per-source cost and leave-one-source-out --------------------------------------------------

def _sha256_file(path):
    h = hashlib.sha256()
    with open(path, "rb") as handle:
        for chunk in iter(lambda: handle.read(65536), b""):
            h.update(chunk)
    return h.hexdigest()


def _ledger_rows(path):
    rows = []
    if not os.path.isfile(path):
        return rows
    with open(path, encoding="utf-8") as handle:
        for line in handle:
            line = line.strip()
            if line:
                rows.append(json.loads(line))
    return rows


def _manifest_bytes(path, prefix):
    """Total bytes recorded in a locked manifest. T02: sources[].bytes by id prefix; T04: raw[].bytes by
    name prefix; T05: entries[].bytes (prefix '*')."""
    if not os.path.isfile(path):
        return None
    doc = load_json(path)
    if isinstance(doc.get("sources"), list) and doc["sources"] and "id" in doc["sources"][0]:
        vals = [int(s.get("bytes") or 0) for s in doc["sources"]
                if prefix == "*" or str(s.get("id", "")).startswith(prefix)]
        return {"bytes": sum(vals), "files": len(vals)}
    if isinstance(doc.get("raw"), list):
        vals = [int(e.get("bytes") or 0) for e in doc["raw"]
                if prefix == "*" or str(e.get("name", "")).startswith(prefix)]
        return {"bytes": sum(vals), "files": len(vals)}
    if isinstance(doc.get("entries"), list):
        vals = [int(e.get("bytes") or 0) for e in doc["entries"] if prefix == "*"]
        return {"bytes": sum(vals), "files": len(vals)}
    return None


def cost_table(taste_dir=None):
    """Frozen per-source cost table computed from the T03/T04 ledgers and the locked manifests.

    requests/bytes from ledger rows (tokens, cost_usd and human_minutes are 0 for base collection);
    manifest bytes from the locked snapshot manifests. A source with no ledger row is recorded with
    requests 0 (its cost is the one-time locked snapshot bytes, if any)."""
    taste_dir = taste_dir or TASTE_DIR
    out = {}
    for sid in sorted(COST_BINDINGS):
        binding = COST_BINDINGS[sid]
        requests = tokens = 0
        ledger_bytes = 0
        cost_usd = 0.0
        human_minutes = 0.0
        ledger_refs = []
        for rel in binding["ledgers"]:
            path = os.path.join(taste_dir, rel)
            rows = [r for r in _ledger_rows(path) if r.get("source") == sid]
            if rows:
                requests += len(rows)
                ledger_bytes += sum(int(r.get("bytes") or 0) for r in rows)
                tokens += sum(int(r.get("tokens") or 0) for r in rows)
                cost_usd += sum(float(r.get("cost_usd") or 0.0) for r in rows)
                human_minutes += sum(float(r.get("human_minutes") or 0.0) for r in rows)
                ledger_refs.append({"path": "experiments/taste/" + rel, "sha256": _sha256_file(path), "rows": len(rows)})
        manifest_refs = []
        manifest_bytes = 0
        manifest_known = False
        for rel, prefix in binding["manifests"]:
            path = os.path.join(taste_dir, rel)
            got = _manifest_bytes(path, prefix)
            if got is not None:
                manifest_known = True
                manifest_bytes += got["bytes"]
                manifest_refs.append({"path": "experiments/taste/" + rel, "prefix": prefix,
                                      "files": got["files"], "bytes": got["bytes"], "sha256": _sha256_file(path)})
        if requests == 0 and not manifest_known:
            out[sid] = unknown("no_ledger_row_and_no_manifest_for_this_source")
            continue
        out[sid] = {
            "requests": requests,
            "ledger_bytes": ledger_bytes,
            "locked_manifest_bytes": manifest_bytes,
            "total_bytes": ledger_bytes if requests > 0 else manifest_bytes,
            "tokens": tokens,
            "cost_usd": _round(cost_usd),
            "human_minutes": human_minutes,
            "ledger_refs": ledger_refs,
            "manifest_refs": manifest_refs,
        }
    return {"schema": COSTS_SCHEMA, "issue": 152,
            "rule": "requests and ledger_bytes from T03/T04 ledger.jsonl rows whose source == id (tokens, cost_usd, human_minutes are 0 for base collection); locked_manifest_bytes from the locked T02/T04/T05 manifests shown separately; total_bytes = ledger_bytes when the source has ledger rows, else locked_manifest_bytes (never double counted)",
            "sources": out}


def source_value(ledger, observations, labels, now, costs=None, protocol=None):
    """Leave-one-source-out marginal value and per-source cost.

    For each source named in any prediction's `sources`: drop observations whose source == id and
    labels whose source == id, rerun the backtest (lenient: missing input_refs are recorded, not
    refused), and compare. A source with zero marginal value and positive known cost is flagged low_value.
    """
    if protocol is None:
        protocol = load_protocol()
    base = run_backtest(ledger, observations, labels, now, protocol)
    obs_list = _normalize_observations(observations)
    lab_list = _normalize_labels(labels)
    if costs is None:
        costs = cost_table().get("sources", {})
    sources = []
    for pred in ledger.get("predictions", []):
        for s in pred.get("sources") or []:
            if s not in sources:
                sources.append(s)

    base_scored = {r["id"]: r for r in base["predictions"]
                   if r.get("scored") and r["label"]["label_kind"] in REAL_KINDS}
    base_brier = _mean([r["scores"]["prediction"]["brier"] for r in base_scored.values()])
    base_counts = base["counts"]
    not_due_ids = {r["id"] for r in base["predictions"] if r["status"] == "not_due"}
    used_by = {}
    for pred in ledger.get("predictions", []):
        for sid in pred.get("sources") or []:
            used_by.setdefault(sid, []).append(pred["id"])
    rows = []
    for sid in sources:
        kept_obs = [o for o in obs_list if o.get("source") != sid]
        kept_labs = [l for l in lab_list if l.get("source") != sid]
        try:
            loo = run_backtest(ledger, kept_obs, kept_labs, now, protocol, _lenient_inputs=True)
        except BacktestError as exc:
            rows.append({"source": sid, "marginal_value": unknown("loo_backtest_refused: %s" % exc.code),
                         "error": exc.as_dict(), "cost": costs.get(sid, unknown("source_cost_unknown")),
                         "low_value": False, "low_value_reason": "loo_refused"})
            continue
        loo_scored = {r["id"]: r for r in loo["predictions"]
                      if r.get("scored") and r["label"]["label_kind"] in REAL_KINDS}
        loo_brier = _mean([r["scores"]["prediction"]["brier"] for r in loo_scored.values()])
        brier_delta = None
        if base_brier is not None and loo_brier is not None:
            brier_delta = _round(loo_brier - base_brier)  # positive: removing the source makes Brier worse
        elif base_brier is not None and loo_brier is None:
            brier_delta = unknown("no_scored_real_labeled_predictions_without_source")
        outcomes_changed = []
        for pid in sorted(set(base_scored) | set(loo_scored)):
            b = base_scored.get(pid)
            l = loo_scored.get(pid)
            if b and l and b["outcome"]["observation_id"] != l["outcome"]["observation_id"]:
                outcomes_changed.append(pid)
            elif bool(b) != bool(l):
                outcomes_changed.append(pid)
        base_by_id = {r["id"]: r for r in base["predictions"]}
        # any prediction whose reference observation existed at issued_at in the base run and is gone
        # once this source is removed (reported for every status; real-labeled scored losses also show
        # in scored_lost)
        ref_lost = sorted(r["id"] for r in loo["predictions"]
                          if not bt_ref_known(r.get("reference"))
                          and bt_ref_known(base_by_id[r["id"]].get("reference")))
        real_lost = base_counts["labeled_real"] - loo["counts"]["labeled_real"]
        scored_lost = sorted(set(base_scored) - set(loo_scored))
        scored_gained = sorted(set(loo_scored) - set(base_scored))
        brier_unchanged = (base_brier is None and loo_brier is None) or (
            base_brier is not None and loo_brier is not None and abs(loo_brier - base_brier) <= 1e-9)
        # zero marginal value is measured on real-labeled due scored predictions only
        zero = (
            not scored_lost and not scored_gained and not outcomes_changed and brier_unchanged
        )
        cost = costs.get(sid)
        if cost is None:
            cost = unknown("source_cost_unknown_no_ledger_row_or_manifest")
        row = {
            "source": sid,
            "used_by": used_by.get(sid, []),
            "used_only_by_not_due": sorted(pid for pid in used_by.get(sid, []) if pid in not_due_ids),
            "marginal_value": {
                "zero_marginal_value": zero,
                "real_labeled_due_lost": real_lost,
                "scored_brier": _round(loo_brier),
                "brier_delta_if_removed": brier_delta,
                "simulated_only_lost": base_counts["simulated_only"] - loo["counts"]["simulated_only"],
                "expired_no_label_delta": base_counts["expired_no_label"] - loo["counts"]["expired_no_label"],
                "outcomes_changed": outcomes_changed,
                "reference_lost": ref_lost,
                "scored_lost": scored_lost,
                "scored_gained": scored_gained,
            },
            "cost": cost,
            "low_value": False,
        }
        if is_unknown(cost):
            row["low_value_reason"] = "cost_unknown"
        elif zero and (cost["total_bytes"] > 0 or cost["requests"] > 0):
            row["low_value"] = True
            row["low_value_reason"] = "zero marginal value with positive cost"
        elif zero:
            row["low_value_reason"] = "zero marginal value and zero cost"
        else:
            row["low_value_reason"] = "has marginal value"
        rows.append(row)

    return {
        "schema": SOURCES_SCHEMA,
        "now": base["now"],
        "ledger_sha256": base["ledger_sha256"],
        "base_counts": base["counts"],
        "base_scored_brier": _round(base_brier),
        "sources": rows,
        "low_value_sources": sorted(r["source"] for r in rows if r.get("low_value")),
        "zero_marginal_value_sources": sorted(r["source"] for r in rows if (r.get("marginal_value") or {}).get("zero_marginal_value") is True),
        "note": "leave-one-source-out drops observations and labels whose source == id and reruns the event-time backtest; marginal value is measured on real-labeled due predictions only; simulated_blind and expired_no_label are reported separately and never validate",
    }


# --- decision ---------------------------------------------------------------------------------

def decide(result):
    """Keep / drop / insufficient_evidence from the frozen backtest result.

    Only real independent_blind labels may make a prediction validated; observed_measurement and
    simulated_blind never validate. Without independent results -> insufficient_evidence.
    """
    preds = result.get("predictions", [])
    validated, refuted, unknown_no_label, not_due, simulated_only, outcome_known = [], [], [], [], [], []
    observed_scored_ids = []
    reasons = []
    for r in preds:
        status = r.get("status")
        if status == "not_due":
            not_due.append(r["id"])
        elif status == "simulated_only":
            simulated_only.append(r["id"])
            unknown_no_label.append(r["id"])
        elif status == "expired_no_label":
            unknown_no_label.append(r["id"])
        elif status == "outcome_known_at_issue":
            outcome_known.append(r["id"])
            unknown_no_label.append(r["id"])
        elif status == "reference_unavailable":
            unknown_no_label.append(r["id"])
        elif status == "scored":
            kind = r["label"]["label_kind"]
            if kind == "independent_blind":
                if r["scores"]["useful"]:
                    validated.append(r["id"])
                else:
                    refuted.append(r["id"])
            else:
                # observed_measurement: real measurement, not a blind aesthetic judgment -> never validated
                observed_scored_ids.append(r["id"])

    independent_scored = [r for r in preds if r.get("scored") and r["label"]["label_kind"] == "independent_blind"]
    observed_scored = [r for r in preds if r.get("scored") and r["label"]["label_kind"] == "observed_measurement"]
    min_imp = float((result.get("usefulness_rule") or {}).get("min_brier_improvement", 0.05))
    if observed_scored:
        reasons.append("observed_measurement scored n=%d (real observations, not blind judgments): prediction brier %.4f, constant %.4f, trend_extrapolation %s; not eligible for validation" % (
            len(observed_scored),
            _mean([r["scores"]["prediction"]["brier"] for r in observed_scored]),
            _mean([r["scores"]["constant"]["brier"] for r in observed_scored]),
            _fmt_opt(_mean([r["scores"]["trend_extrapolation"]["brier"] for r in observed_scored]))))
    method_ok = False
    if independent_scored:
        sc = [r for r in independent_scored if r.get("method") == "trend"]
        if sc and all(r["scores"]["constant"]["brier"] is not None and r["scores"]["trend_extrapolation"]["brier"] is not None for r in sc):
            mean_pred = _mean([r["scores"]["prediction"]["brier"] for r in sc])
            mean_const = _mean([r["scores"]["constant"]["brier"] for r in sc])
            mean_trend = _mean([r["scores"]["trend_extrapolation"]["brier"] for r in sc])
            method_ok = (mean_pred <= mean_const - min_imp and mean_pred <= mean_trend - min_imp)
            reasons.append("method-level (trend, independent_blind, n=%d): prediction brier %.4f vs constant %.4f, trend_extrapolation %.4f; margin %.2f -> %s" % (
                len(sc), mean_pred, mean_const, mean_trend, min_imp, "beats both" if method_ok else "does not beat both"))
        else:
            reasons.append("method-level: the trend method has no scored independent_blind prediction to compare against both baselines")
    else:
        reasons.append("no scored real independent_blind prediction exists yet (observed_measurement and simulated_blind never validate)")

    if not independent_scored:
        decision = "insufficient_evidence"
        declared_valid = False
        reasons.insert(0, "D-INSUFFICIENT-NO-INDEPENDENT-BLIND: no real independent blind judgment label is due and scored; observed_measurement and simulated_blind never validate a prediction")
    elif validated and method_ok:
        decision = "keep_trend_method"
        declared_valid = True
        reasons.insert(0, "D-KEEP: %d independent_blind prediction(s) beat both baselines and the trend method beats both baselines by the frozen margin" % len(validated))
    else:
        decision = "drop_trend_method"
        declared_valid = False
        reasons.insert(0, "D-DROP: real independent_blind predictions exist but none is validated or the trend method does not beat both baselines by the frozen margin")

    return {
        "validated": validated,
        "refuted": refuted,
        "unknown_no_label": unknown_no_label,
        "not_due": not_due,
        "simulated_only": simulated_only,
        "outcome_known_at_issue": outcome_known,
        "observed_measurement_scored": observed_scored_ids,
        "prediction_useful": bool(validated) and method_ok,
        "method_beats_both_baselines": method_ok,
        "decision": decision,
        "declared_valid": declared_valid,
        "reasons": reasons,
        "note": "validated requires a real independent blind judgment label AND beating both baselines by min_brier_improvement; observations are not blind judgments; simulated labels never validate",
    }


# --- loading the locked inputs -----------------------------------------------------------------

def load_observations(path=None):
    return load_json(path or OBSERVATIONS_PATH)


def load_labels(path=None):
    """Load every labels/*.json file (sorted by name) into one list of label records."""
    if path is None:
        path = LABELS_DIR
    if os.path.isfile(path):
        doc = load_json(path)
        return doc["labels"] if isinstance(doc, dict) and "labels" in doc else doc
    records = []
    for name in sorted(os.listdir(path)):
        if not name.endswith(".json"):
            continue
        doc = load_json(os.path.join(path, name))
        if doc.get("schema") != LABELS_SCHEMA:
            raise BacktestError("invalid_labels", "%s: schema must be %s" % (name, LABELS_SCHEMA))
        records.extend(doc.get("labels") or [])
    return records


def load_costs(path=None):
    path = path or SOURCES_PATH
    if os.path.isfile(path):
        return load_json(path).get("sources", {})
    return cost_table().get("sources", {})


# --- CLI --------------------------------------------------------------------------------------

def summary_line(result, decision, tests="0/0"):
    c = result["counts"]
    brier = result["aggregates"]["all_scored"]["prediction"]["brier"]
    return "taste-backtest-ok tests=%s predictions=%d due=%d labeled=%d unknown=%d not_due=%d brier=%s decision=%s" % (
        tests, c["total"], c["due"], c["labeled_real"], c["unknown_no_label"], c["not_due"],
        ("%.4f" % brier) if brier is not None else "none", decision["decision"])


def _parse_amendments(spec):
    """--amend 'prediction_id=field=value;field=value|reason' (repeatable, value parsed as JSON when possible)."""
    out = []
    for i, raw in enumerate(spec):
        body, _, reason = raw.partition("|")
        pid, _, rest = body.partition("=")
        changes = {}
        for part in rest.split(";"):
            if not part.strip():
                continue
            field, _, value = part.partition("=")
            try:
                changes[field.strip()] = json.loads(value)
            except ValueError:
                changes[field.strip()] = value
        out.append({"amendment_id": "am-%d" % (i + 1), "prediction_id": pid.strip(), "reason": reason.strip(), "changes": changes})
    return out


def build_parser():
    parser = argparse.ArgumentParser(prog="backtest.py",
                                     description="Taste RSI T12 (#152) event-time backtest of frozen trend predictions")
    sub = parser.add_subparsers(dest="command", required=True)
    for name in ("run", "calibration", "sources", "report"):
        p = sub.add_parser(name)
        p.add_argument("--ledger", default=LEDGER_PATH)
        p.add_argument("--observations", default=OBSERVATIONS_PATH)
        p.add_argument("--labels", default=LABELS_DIR)
        p.add_argument("--now", required=True)
        p.add_argument("--json", action="store_true")
    p_amend = sub.add_parser("amend", help="write a NEW ledger version; the original frozen ledger is never changed")
    p_amend.add_argument("--ledger", default=LEDGER_PATH)
    p_amend.add_argument("--out", required=True)
    p_amend.add_argument("--at", required=True)
    p_amend.add_argument("--amend", action="append", required=True,
                         help="prediction_id=field=value[;field=value]|reason")
    p_amend.add_argument("--json", action="store_true")
    return parser


def main(argv=None):
    parser = build_parser()
    args = parser.parse_args(argv)
    try:
        if args.command == "amend":
            ledger = load_ledger(args.ledger)
            if os.path.abspath(args.out) == os.path.abspath(args.ledger):
                raise BacktestError("amend_in_place_refused",
                                    "amend never writes back to the frozen ledger; choose a new --out path")
            new = amend_ledger(ledger, _parse_amendments(args.amend), args.at)
            with open(args.out, "w", encoding="utf-8") as handle:
                handle.write(canonical_json(new) + "\n")
            out = {"ok": True, "amended": len(new["amendments"]), "ledger_version": new["ledger_version"],
                   "ledger_sha256": new["ledger_sha256"], "original_ledger_sha256": ledger["ledger_sha256"],
                   "out": args.out}
            print(json.dumps(out, indent=2, sort_keys=True, ensure_ascii=False) if args.json else
                  "amended=%d ledger_version=%d ledger_sha256=%s original_ledger_sha256=%s" % (
                      out["amended"], out["ledger_version"], out["ledger_sha256"], out["original_ledger_sha256"]))
            return 0
        ledger = load_ledger(args.ledger)
        observations = load_observations(args.observations)
        labels = load_labels(args.labels)
        if args.command == "calibration":
            result = run_backtest(ledger, observations, labels, args.now)
            cal = calibration(result)
            if args.json:
                print(json.dumps(cal, indent=2, sort_keys=True, ensure_ascii=False))
            else:
                print("n_scored=%d ece=%s mce=%s brier=%s small_n=%s" % (
                    cal["n_scored"], cal["ece"], cal["mce"], cal["brier"], cal["small_n"]))
                for b in cal["bins"]:
                    print("  bin %d [%.1f,%.1f) n=%d mean_p=%.4f mean_y=%.4f gap=%.4f" % (
                        b["bin"], b["lo"], b["hi"], b["n"], b["mean_p"], b["mean_y"], b["gap"]))
            return 0
        if args.command == "sources":
            sv = source_value(ledger, observations, labels, args.now, costs=load_costs())
            if args.json:
                print(json.dumps(sv, indent=2, sort_keys=True, ensure_ascii=False))
            else:
                for r in sv["sources"]:
                    mv = r.get("marginal_value") or {}
                    cost = r.get("cost")
                    print("source %-38s zero_marginal=%-5s low_value=%-5s brier_delta=%s total_bytes=%s requests=%s" % (
                        r["source"], mv.get("zero_marginal_value"), r.get("low_value"),
                        mv.get("brier_delta_if_removed"),
                        cost.get("total_bytes") if isinstance(cost, dict) else cost,
                        cost.get("requests") if isinstance(cost, dict) else "-"))
                print("low_value_sources=%s" % ",".join(sv["low_value_sources"]))
            return 0
        result = run_backtest(ledger, observations, labels, args.now)
        decision = decide(result)
        if args.command == "run":
            out = {"result": result, "decision": decision}
            if args.json:
                print(json.dumps(out, indent=2, sort_keys=True, ensure_ascii=False))
            else:
                print("predictions=%d due=%d labeled_real=%d unknown=%d not_due=%d decision=%s" % (
                    result["counts"]["total"], result["counts"]["due"], result["counts"]["labeled_real"],
                    result["counts"]["unknown_no_label"], result["counts"]["not_due"], decision["decision"]))
                print(summary_line(result, decision))
            return 0
        cal = calibration(result)
        sv = source_value(ledger, observations, labels, args.now, costs=load_costs())
        out = {"result": result, "decision": decision, "calibration": cal, "sources": sv}
        if args.json:
            print(json.dumps(out, indent=2, sort_keys=True, ensure_ascii=False))
            return 0
        print("now=%s ledger_sha256=%s protocol_sha256=%s" % (result["now"], result["ledger_sha256"][:16], result["protocol_sha256"][:16]))
        print("decision=%s declared_valid=%s prediction_useful=%s" % (decision["decision"], decision["declared_valid"], decision["prediction_useful"]))
        print("coverage: %s" % json.dumps(result["coverage"], ensure_ascii=False))
        print("brier: %s" % json.dumps(result["aggregates"]["all_scored"], ensure_ascii=False))
        print("calibration: ece=%s mce=%s brier=%s small_n=%s" % (cal["ece"], cal["mce"], cal["brier"], cal["small_n"]))
        for r in result["predictions"]:
            print("  %-34s status=%-22s kind=%-20s dir=%-4s p=%.2f" % (
                r["id"], r["status"], (r.get("label") or {}).get("label_kind", "-"), r["direction"], r["probability"]))
        for r in sv["sources"]:
            mv = r.get("marginal_value") or {}
            print("  source %-38s zero_marginal=%-5s low_value=%-5s" % (
                r["source"], mv.get("zero_marginal_value"), r.get("low_value")))
        print(summary_line(result, decision))
        return 0
    except BacktestError as exc:
        if getattr(args, "json", False):
            print(json.dumps({"ok": False, "error": exc.as_dict()}, sort_keys=True, ensure_ascii=False))
        else:
            print("error: %s: %s" % (exc.code, exc.message))
            print("not ok - %s" % exc.code)
        return 2


if __name__ == "__main__":
    raise SystemExit(main())

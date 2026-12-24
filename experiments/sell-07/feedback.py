#!/usr/bin/env python3
"""SELL-07 feedback loop: market feedback -> one Builder schedule decision -> next-round re-measurement.

Offline, stdlib-only. Applies the frozen decision rules (experiments/sell-07/FREEZE.json and
rules.json) to a round of funnel data computed by experiments/sell-06/funnel.py, and records:

  * a decision record (harness.sell.feedback.decision/v1): Seller judgment, Builder accept/reject,
    RSI check, the outcome -> action mapping (understanding gap -> change the message; launch
    failure -> change onboarding; real delivery failure -> candidate for #25; no demand evidence
    -> pause expansion), the accountable owner and a counterexample for the branch taken;
  * a candidate for the #25 research queue (harness.sell.feedback.candidate/v1) when the branch is
    delivery_failure and Builder accepts it (scripts + fixtures only; no Rust core change);
  * a next-round re-measurement (harness.sell.feedback.remeasure/v1): the same metric, the delta
    against the baseline and keep / revert / insufficient.

Commands:
  check-freeze  verify the frozen thresholds, the rules hash and the sample generator hash; with
                --dry-run also verify the dry run started after the freeze
  digest        print the freeze digest (canonical hash of the frozen fields + rules hash)
  decide        evaluate one round and write the decision record (and candidate, when applicable)
  remeasure     re-measure the same metric on the next round and record keep / revert / insufficient

Exit codes: 0 ok, 1 refused (a check failed or a rule was violated), 2 unreadable file or bad usage.
Python 3 standard library only.
"""

import argparse
import hashlib
import importlib.util
import json
import os
import sys
from datetime import datetime, timezone

HERE = os.path.dirname(os.path.abspath(__file__))
FUNNEL_PATH = os.path.abspath(os.path.join(HERE, "..", "sell-06", "funnel.py"))

SCHEMA_FREEZE = "harness.sell.feedback.freeze/v1"
SCHEMA_RULES = "harness.sell.feedback.rules/v1"
SCHEMA_ROUND = "harness.sell.feedback.round/v1"
SCHEMA_DECISION = "harness.sell.feedback.decision/v1"
SCHEMA_CANDIDATE = "harness.sell.feedback.candidate/v1"
SCHEMA_REMEASURE = "harness.sell.feedback.remeasure/v1"

FIXED_KEYS = ("audience", "channel", "harness_version", "trial_action", "expected_output")


class Refused(Exception):
    """A frozen check or a rule was violated: exit 1."""


class InputError(Exception):
    """A file could not be read or is malformed: exit 2."""


def _funnel():
    spec = importlib.util.spec_from_file_location("sell06_funnel", FUNNEL_PATH)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def sha256_file(path):
    try:
        with open(path, "rb") as handle:
            return hashlib.sha256(handle.read()).hexdigest()
    except OSError as error:
        raise InputError("cannot read %s: %s" % (path, error.strerror or error))


def read_json(path):
    try:
        with open(path, "r", encoding="utf-8") as handle:
            return json.load(handle)
    except OSError as error:
        raise InputError("cannot read %s: %s" % (path, error.strerror or error))
    except ValueError as error:
        raise InputError("%s is not valid JSON: %s" % (path, error))


def write_text(path, text):
    if not path:
        return
    directory = os.path.dirname(os.path.abspath(path)) or "."
    os.makedirs(directory, exist_ok=True)
    with open(path, "w", encoding="utf-8") as handle:
        handle.write(text)


def write_json(path, doc):
    write_text(path, json.dumps(doc, indent=2, ensure_ascii=False) + "\n")


def parse_ts(value):
    if not isinstance(value, str) or not value.endswith("Z"):
        return None
    try:
        return datetime.fromisoformat(value.replace("Z", "+00:00")).astimezone(timezone.utc)
    except ValueError:
        return None


def fmt_ts(moment):
    return moment.astimezone(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def now_ts():
    return fmt_ts(datetime.now(timezone.utc).replace(microsecond=0))


def freeze_digest(freeze, rules_sha256):
    """Canonical hash of everything frozen: thresholds, observation window, minimum meaningful
    difference, stop conditions, fixed design, rules hash and generator hash."""
    payload = {
        "frozen_at": freeze.get("frozen_at"),
        "observation_window_days": freeze.get("observation_window_days"),
        "minimum_meaningful_difference_pp": freeze.get("minimum_meaningful_difference_pp"),
        "thresholds": freeze.get("thresholds"),
        "stop_conditions": freeze.get("stop_conditions"),
        "fixed_design": freeze.get("fixed_design"),
        "rules_sha256": rules_sha256,
        "sample_generator_sha256": freeze.get("sample_generator_sha256"),
    }
    text = json.dumps(payload, sort_keys=True, separators=(",", ":"), ensure_ascii=False)
    return hashlib.sha256(text.encode("utf-8")).hexdigest()


def _repo_root_for(path):
    return os.path.abspath(os.path.join(os.path.dirname(os.path.abspath(path)), "..", ".."))


def check_freeze(freeze_path, rules_path, dry_run_path=""):
    """Verify the freeze: the freeze and rules files sit on their frozen paths, the rules hash,
    sample generator hash and stored digest match, and (with dry_run_path) the dry run started
    after the freeze under the same digest."""
    freeze = read_json(freeze_path)
    if freeze.get("schema") != SCHEMA_FREEZE:
        raise Refused("freeze schema is %r, want %r" % (freeze.get("schema"), SCHEMA_FREEZE))
    rules_sha = sha256_file(rules_path)
    problems = []
    repo_root = _repo_root_for(freeze_path)
    expected_freeze = os.path.join(repo_root, "experiments", "sell-07", "FREEZE.json")
    expected_rules = os.path.join(repo_root, freeze.get("rules_file", ""))
    if os.path.realpath(freeze_path) != os.path.realpath(expected_freeze):
        problems.append("freeze file must be the frozen path experiments/sell-07/FREEZE.json, got %s" % freeze_path)
    if os.path.realpath(rules_path) != os.path.realpath(expected_rules):
        problems.append("rules file must be the frozen rules_file %s, got %s" % (freeze.get("rules_file"), rules_path))
    if rules_sha != freeze.get("rules_sha256"):
        problems.append("rules_sha256 mismatch: rules.json is %s, frozen %s" % (rules_sha, freeze.get("rules_sha256")))
    generator = freeze.get("sample_generator", "")
    if not os.path.isabs(generator):
        generator = os.path.join(repo_root, generator)
    generator_sha = sha256_file(generator)
    if generator_sha != freeze.get("sample_generator_sha256"):
        problems.append("sample_generator_sha256 mismatch: %s is %s, frozen %s" % (
            freeze.get("sample_generator", ""), generator_sha, freeze.get("sample_generator_sha256")))
    rules = read_json(rules_path)
    if rules.get("schema") != SCHEMA_RULES:
        problems.append("rules schema is %r, want %r" % (rules.get("schema"), SCHEMA_RULES))
    digest = freeze_digest(freeze, rules_sha)
    if freeze.get("freeze_digest") != digest:
        problems.append("freeze_digest mismatch: frozen fields hash to %s, FREEZE.json says %s" % (digest, freeze.get("freeze_digest")))
    frozen_at = parse_ts(freeze.get("frozen_at"))
    if frozen_at is None:
        problems.append("frozen_at is not a UTC timestamp")
    dry_run = None
    if dry_run_path:
        dry_run = read_json(dry_run_path)
        started = parse_ts(dry_run.get("started_at"))
        if started is None:
            problems.append("dry-run started_at is not a UTC timestamp")
        elif frozen_at is not None and not (frozen_at < started):
            problems.append("freeze is not before the dry run: frozen_at=%s started_at=%s" % (
                freeze.get("frozen_at"), dry_run.get("started_at")))
        if dry_run.get("freeze_digest") != digest:
            problems.append("dry-run was produced with freeze_digest %r, current freeze is %s" % (
                dry_run.get("freeze_digest"), digest))
        if dry_run.get("rules_sha256") != rules_sha:
            problems.append("dry-run rules_sha256 %r != current %s" % (dry_run.get("rules_sha256"), rules_sha))
    result = {
        "schema": "harness.sell.feedback.freeze-check/v1",
        "ok": not problems,
        "freeze_file": os.path.relpath(os.path.abspath(freeze_path), os.getcwd()),
        "rules_sha256": rules_sha,
        "freeze_digest": digest,
        "frozen_at": freeze.get("frozen_at"),
        "problems": problems,
    }
    if dry_run is not None:
        result["dry_run_started_at"] = dry_run.get("started_at")
        started = parse_ts(dry_run.get("started_at"))
        result["frozen_before_dry_run"] = bool(frozen_at is not None and started is not None and frozen_at < started)
        version, source = _trial_harness_version(dry_run, dry_run_path)
        frozen_version = (freeze.get("fixed_design") or {}).get("harness_version")
        result["trial_harness_version"] = version
        result["trial_harness_version_source"] = source
        # The trial runs whatever build is checked out; the freeze fixed one version. A different
        # (or unrecorded) version is a recorded deviation, not a refusal of the dry run: the frozen
        # thresholds and rules still apply, but the trial did not exercise the frozen build.
        deviations = []
        if version == "unknown":
            deviations.append("harness_version: the trial's version was not recorded; it cannot be compared with the frozen %s"
                              % frozen_version)
        elif version != frozen_version:
            deviations.append("harness_version: the trial built %s, the freeze fixed %s" % (version, frozen_version))
        result["deviations"] = deviations
    return result, freeze, rules


def _trial_harness_version(dry_run, dry_run_path):
    """(version, source) of the build the dry run's trial exercised: `trial_action.harness_version`,
    else the `version=` try.sh printed in the trial.log beside the dry run (dry runs recorded before
    the field), else ("unknown", "not recorded")."""
    trial = dry_run.get("trial_action") or {}
    if trial.get("harness_version") and trial["harness_version"] != "unknown":
        return trial["harness_version"], trial.get("harness_version_source") or "dry-run.json"
    log = os.path.join(os.path.dirname(os.path.abspath(dry_run_path)), "trial.log")
    try:
        with open(log, "r", encoding="utf-8") as handle:
            for line in handle:
                if line.startswith("commit="):
                    for token in line.split():
                        if token.startswith("version=") and token[len("version="):]:
                            return token[len("version="):], "trial.log"
    except OSError:
        pass
    return "unknown", "not recorded"


def _require(condition, message):
    if not condition:
        raise Refused(message)


def _validate_round(round_doc, freeze):
    if round_doc.get("schema") != SCHEMA_ROUND:
        raise Refused("round schema is %r, want %r" % (round_doc.get("schema"), SCHEMA_ROUND))
    provenance = round_doc.get("provenance")
    _require(provenance in ("synthetic", "authorized_import"), "round provenance must be synthetic or authorized_import, got %r" % (provenance,))
    if parse_ts(round_doc.get("as_of")) is None:
        raise Refused("round as_of must be a UTC timestamp ending in Z")
    fixed = round_doc.get("fixed") or {}
    frozen_fixed = freeze.get("fixed_design") or {}
    for key in FIXED_KEYS:
        _require(key in fixed, "round fixed.%s is required" % key)
        _require(fixed[key] == frozen_fixed.get(key), "round fixed.%s %r != frozen %r" % (key, fixed[key], frozen_fixed.get(key)))
    arms = round_doc.get("arms")
    _require(isinstance(arms, list) and len(arms) >= 1, "round needs at least one arm")
    known = {v["id"] for v in frozen_fixed.get("variants", [])}
    seen = set()
    for arm in arms:
        variant = arm.get("variant")
        _require(variant in known, "arm variant %r is not a frozen SELL-05 variant" % (variant,))
        _require(variant not in seen, "duplicate arm variant %r" % (variant,))
        seen.add(variant)
        for field in ("campaign_version", "events", "impressions"):
            _require(isinstance(arm.get(field), str) and arm.get(field), "arm %s needs %s" % (variant, field))
    # Provenance guard on every arm's declared sources before any evaluation (synthetic and
    # authorized-import data are never mixed; authorized imports must name their source).
    for arm in arms:
        declared = [arm.get("source")] if isinstance(arm.get("source"), str) and arm.get("source") else []
        if provenance == "synthetic":
            for s in declared:
                _require(s.startswith("synthetic") and "authorized" not in s.lower(),
                         "arm %s: synthetic round must contain only synthetic sources, got %r" % (arm["variant"], declared))
        else:
            for s in declared:
                _require(not s.startswith("synthetic"), "arm %s: authorized_import round must not contain synthetic sources, got %r" % (arm["variant"], declared))
    return provenance, fixed, arms


def _resolve(base_dir, path):
    return path if os.path.isabs(path) else os.path.normpath(os.path.join(base_dir, path))


def _arm_report(funnel, arm, base_dir, as_of, provenance):
    events_path = _resolve(base_dir, arm["events"])
    impressions_path = _resolve(base_dir, arm["impressions"])
    events, ev_problems, _ = funnel.load_events([events_path])
    impressions, imp_problems, _ = funnel.load_impressions([impressions_path])
    problems = ev_problems + imp_problems
    if problems:
        raise Refused("arm %s input did not validate: %s" % (arm["variant"], "; ".join(detail for _, detail in problems[:5])))
    as_of_dt = parse_ts(as_of)
    report = funnel.build_report(events, impressions, set(), as_of_dt, arm["campaign_version"],
                                 {"events": [arm["events"]], "impressions": [arm["impressions"]]})
    if report.get("ok") is not True:
        raise Refused("arm %s funnel report is not ok" % arm["variant"])
    dq = report["data_quality"]
    sources = list(dq.get("event_sources", [])) + list(dq.get("impression_sources", []))
    if provenance == "synthetic":
        _require(sources and all(s.startswith("synthetic") for s in sources),
                 "arm %s: synthetic round must contain only synthetic sources, got %r" % (arm["variant"], sources))
        _require(not any("authorized" in s.lower() for s in sources),
                 "arm %s: synthetic round must not contain authorized-import sources, got %r" % (arm["variant"], sources))
    else:
        _require(sources and all(not s.startswith("synthetic") for s in sources),
                 "arm %s: authorized_import round must not contain synthetic sources, got %r" % (arm["variant"], sources))
        _require(all(not s.lower().startswith("synthetic") for s in sources),
                 "arm %s: authorized_import round must not contain synthetic sources, got %r" % (arm["variant"], sources))
        _require(any("authorized" in s.lower() for s in sources),
                 "arm %s: authorized_import round must name an authorized import source (e.g. 'authorized import: ...'), got %r" % (arm["variant"], sources))
    return report, events


def _unqualified_by_week(funnel, events, report, campaign_version):
    """Distinct mature ISO weeks that had at least one unqualified task_accepted attempt."""
    cohort_weeks = {c["week"]: c for c in report["cohorts"]}
    starts = {}
    for event in events:
        if event["campaign_version"] != campaign_version:
            continue
        if event["event_type"] == "trial_started" and event["anonymous_trial_id"] not in starts:
            starts[event["anonymous_trial_id"]] = funnel.parse_ts(event["occurred_at"])
        elif event["event_type"] == "trial_started":
            first = starts[event["anonymous_trial_id"]]
            moment = funnel.parse_ts(event["occurred_at"])
            if moment < first:
                starts[event["anonymous_trial_id"]] = moment
    weeks = set()
    for event in events:
        if event["campaign_version"] != campaign_version or event["event_type"] != "task_accepted":
            continue
        if event.get("qualified") is not False:
            continue
        started = starts.get(event["anonymous_trial_id"])
        if started is None:
            continue
        iso = started.isocalendar()
        week = "%04d-W%02d" % (iso[0], iso[1])
        if week in cohort_weeks and cohort_weeks[week]["mature"]:
            weeks.add(week)
    return sorted(weeks)


def evaluate_arm(freeze, arm, report, unqualified_weeks):
    """Apply the frozen outcome rules in evaluation_order; return the evaluated list and outcome."""
    thresholds = freeze["thresholds"]
    metric = report["metric"]
    dq = report["data_quality"]
    eligible = metric["denominator"]
    qualified = metric["numerator"]
    rate = metric["rate"]
    unqualified = dq["unqualified_task_accepted"]
    signals = arm.get("signals") or {}
    restatement = signals.get("restatement")
    trial_runs = signals.get("trial_runs")
    min_eligible = thresholds["min_eligible_users_per_arm"]
    evaluated = []

    restate_small = False
    gap_detail = "restatement test did not run (no reader data)"
    if isinstance(restatement, dict) and restatement.get("readers", 0) > 0:
        readers = restatement["readers"]
        restated = restatement.get("restated_core_concept", 0)
        recalled = restatement.get("recalled_trial_action", 0)
        leaks = restatement.get("claim_leaks", 0)
        if readers < thresholds["restatement_readers_min"]:
            restate_small = True
            gap_detail = "restatement test ran with %d readers (< %d): too small to conclude" % (
                readers, thresholds["restatement_readers_min"])
            gap_fired = False
        else:
            restate_rate = restated / readers
            recall_rate = recalled / readers
            gap_fired = (restate_rate < thresholds["restatement_min_restate_rate"]
                         or recall_rate < thresholds["restatement_min_recall_rate"]
                         or leaks > thresholds["restatement_max_claim_leaks"])
            gap_detail = "restatement: restated %d/%d (%.2f), recalled trial action %d/%d (%.2f), claim leaks %d" % (
                restated, readers, restate_rate, recalled, readers, recall_rate, leaks)
    else:
        gap_fired = False
    evaluated.append({"outcome": "understanding_gap", "fired": gap_fired, "detail": gap_detail})

    launch_detail = "no trial run data recorded"
    launch_fired = False
    if isinstance(trial_runs, dict) and trial_runs.get("started", 0) > 0:
        started = trial_runs["started"]
        reached = trial_runs.get("reached_expected_output", started)
        failed = trial_runs.get("failed", [])
        launch_fired = (len(failed) >= thresholds["launch_failure_min_failed_runs"] or reached < started)
        launch_detail = "trial runs: %d started, %d reached %s, %d failed" % (
            started, reached, (arm.get("expected_output") or "the expected output"), len(failed))
    evaluated.append({"outcome": "launch_failure", "fired": launch_fired, "detail": launch_detail})

    delivery_ratio = (unqualified / eligible) if eligible else None
    delivery_fired = eligible >= min_eligible and (
        (qualified == 0 and unqualified > 0)
        or (delivery_ratio is not None and delivery_ratio >= thresholds["delivery_failure_max_unqualified_rate"]))
    delivery_detail = "eligible %d (min %d), qualified %d, unqualified attempts %d (ratio %s, max %.2f)" % (
        eligible, min_eligible, qualified, unqualified,
        "n/a" if delivery_ratio is None else "%.4f" % delivery_ratio, thresholds["delivery_failure_max_unqualified_rate"])
    evaluated.append({"outcome": "delivery_failure", "fired": delivery_fired, "detail": delivery_detail})

    insufficient_fired = eligible < min_eligible or restate_small
    insufficient_detail = "eligible %d (min %d), immature users %d%s" % (
        eligible, min_eligible, metric["immature_users"],
        "; restatement sample too small" if restate_small else "")
    evaluated.append({"outcome": "insufficient_evidence", "fired": insufficient_fired, "detail": insufficient_detail})

    no_demand_fired = eligible >= min_eligible and qualified == 0 and unqualified == 0
    no_demand_detail = "eligible %d, qualified %d, unqualified attempts %d" % (eligible, qualified, unqualified)
    evaluated.append({"outcome": "no_demand_evidence", "fired": no_demand_fired, "detail": no_demand_detail})

    weak_fired = eligible >= min_eligible and rate is not None and 0 < rate < thresholds["demand_signal_min_qualified_rate"]
    weak_detail = "rate %s vs demand signal threshold %.2f" % (
        "n/a" if rate is None else "%.4f" % rate, thresholds["demand_signal_min_qualified_rate"])
    evaluated.append({"outcome": "weak_demand", "fired": weak_fired, "detail": weak_detail})

    demand_fired = eligible >= min_eligible and rate is not None and rate >= thresholds["demand_signal_min_qualified_rate"]
    demand_detail = "rate %s vs demand signal threshold %.2f" % (
        "n/a" if rate is None else "%.4f" % rate, thresholds["demand_signal_min_qualified_rate"])
    evaluated.append({"outcome": "demand_signal", "fired": demand_fired, "detail": demand_detail})

    order = freeze.get("_evaluation_order") or ["understanding_gap", "launch_failure", "delivery_failure",
                                                 "insufficient_evidence", "no_demand_evidence", "weak_demand", "demand_signal"]
    by_name = {item["outcome"]: item for item in evaluated}
    outcome = None
    for name in order:
        if by_name[name]["fired"]:
            outcome = name
            break
    if outcome is None:
        raise Refused("no outcome rule fired for arm %s (evaluation order %r)" % (arm["variant"], order))
    return evaluated, outcome, unqualified_weeks


def _metric_summary(metric):
    return {
        "name": metric["name"],
        "status": metric["status"],
        "numerator": metric["numerator"],
        "denominator": metric["denominator"],
        "rate": metric["rate"],
        "rate_percent": metric["rate_percent"],
        "sample_size": metric["sample_size"],
        "eligible_sample_size": metric["eligible_sample_size"],
        "immature_users": metric["immature_users"],
        "human_minutes": metric["human_minutes"],
        "reuse": metric["reuse"],
        "paid_evidence": metric["paid_evidence"],
    }


def _market_validation(provenance, paid_users):
    real_paid = provenance != "synthetic" and paid_users > 0
    return {
        "status": "open",
        "todo": not real_paid,
        "provenance": provenance,
        "purchase_claimed": real_paid,
        "paid_evidence_users": paid_users,
        "trial_is_not_purchase": True,
        "note": ("only simulated data in this round: market validation remains a TODO and a trial is not a purchase"
                 if provenance == "synthetic" else
                 "authorized import: a trial is not a purchase; paid validation needs paid evidence"),
    }


def _candidate_for_25(freeze, arm, report, outcome, outcome_rule, unqualified_weeks, provenance):
    metric = report["metric"]
    dq = report["data_quality"]
    key = "sell07|%s|%s|unqualified=%d|eligible=%d|qualified=%d" % (
        arm["variant"], arm["campaign_version"], dq["unqualified_task_accepted"], metric["denominator"], metric["numerator"])
    cid = "Q-sell07-" + hashlib.sha256(key.encode("utf-8")).hexdigest()[:8]
    eligible = metric["denominator"]
    qualified = metric["numerator"]
    unqualified = dq["unqualified_task_accepted"]
    marks = ["sell07:%s" % arm["variant"], "delivery_failure"]
    budget_seconds = {"unknown": "no evidence runs recorded for this candidate yet"}
    budget_tokens = {"unknown": "evidence runs are not token-metered"}
    budget_cost = {"unknown": "the phrasing agent's model is not known yet"}
    hypothesis = ("a first-qualified-delivery onboarding or task-template fix on variant %s removes the "
                  "delivery failure seen in %d of %d eligible trial users (0 qualified, %d unqualified attempts)"
                  % (arm["variant"], unqualified, eligible, unqualified))
    falsification = ("with the proposed onboarding or task-template fix, the same metric on the same "
                     "variant and channel reaches at least %d eligible users with no unqualified ratio "
                     "above %.2f and a non-zero qualified rate; if the unqualified attempts persist, the "
                     "failure is not onboarding" % (
                         freeze["thresholds"]["min_eligible_users_per_arm"],
                         freeze["thresholds"]["delivery_failure_max_unqualified_rate"]))
    source = [
        "sell07:%s" % arm["campaign_version"],
        "eligible:%d" % eligible,
        "qualified:%d" % qualified,
        "unqualified_task_accepted:%d" % unqualified,
        "mature_cohorts_with_unqualified:%s" % ",".join(unqualified_weeks),
    ]
    evolve_entry = {
        "id": cid,
        "kind": "candidate",
        "plan": {
            "impact": float(unqualified),
            "repeat": float(len(unqualified_weeks)),
            "budget_seconds": budget_seconds,
            "budget_tokens": budget_tokens,
            "budget_cost_micro": budget_cost,
            "falsification": falsification,
            "hypothesis": hypothesis,
            "source": source,
            "source_kind": "repeated-failure",
            "task": "",
            "marks": marks,
        },
        "observations": unqualified,
        "score": None,
        "effective_score": None,
        "manual": False,
        "reasons": [
            "source: %d unqualified task_accepted attempt(s) among %d eligible trial users of variant %s (%s); 0 qualified"
            % (unqualified, eligible, arm["variant"], arm["campaign_version"]),
            "mature cohorts with unqualified attempts: %s" % ", ".join(unqualified_weeks),
            "budget: verify time unknown (no evidence runs recorded for this candidate yet); tokens unknown (evidence runs are not token-metered); cost unknown (the phrasing agent's model is not known yet)",
            "score unknown: an unknown factor makes the score unknown, never zero",
        ],
        "reopened": None,
        "evolve_id": "",
    }
    return {
        "schema": SCHEMA_CANDIDATE,
        "id": cid,
        "source_kind": "repeated-failure",
        "target_queue": "Danceiny/harness#25",
        "experiment": "SELL-07",
        "issue": "Danceiny/harness#38",
        "provenance": provenance,
        "variant": arm["variant"],
        "campaign_version": arm["campaign_version"],
        "outcome": outcome,
        "source": [
            "sell07:%s" % arm["campaign_version"],
            "eligible:%d" % eligible,
            "qualified:%d" % qualified,
            "unqualified_task_accepted:%d" % unqualified,
            "mature_cohorts_with_unqualified:%s" % ",".join(unqualified_weeks),
        ],
        "hypothesis": hypothesis,
        "impact": unqualified,
        "repeat": len(unqualified_weeks),
        "budget": {
            "unit": "worker-session",
            "amount": 1,
            "verify_seconds": "unknown (no evidence runs recorded for this candidate yet)",
            "tokens": "unknown (evidence runs are not token-metered)",
            "cost": "unknown (the phrasing agent's model is not known yet)",
        },
        "falsification": falsification,
        "evolve_entry": evolve_entry,
        "outcome_rule": outcome_rule,
        "owner": "RSI (research queue #25); Builder accepts or rejects the engineering suggestion",
        "next_step": ("RSI files this candidate into the #25 research queue (scripts + fixtures only; no Rust "
                      "core change in this PR); Builder accepts or rejects the engineering suggestion."),
        "synthetic": provenance == "synthetic",
    }


def decide(freeze_path, rules_path, round_path, now, trial_signal_path=""):
    check, freeze, rules = check_freeze(freeze_path, rules_path)
    if not check["ok"]:
        raise Refused("freeze check failed: %s" % "; ".join(check["problems"]))
    round_doc = read_json(round_path)
    provenance, fixed, arms = _validate_round(round_doc, freeze)
    freeze = dict(freeze)
    freeze["_evaluation_order"] = rules["evaluation_order"]
    trial_signal = None
    if trial_signal_path:
        trial_signal = read_json(trial_signal_path)
        if not isinstance(trial_signal, dict) or not isinstance(trial_signal.get("started"), int):
            raise InputError("--trial-signal must be a JSON object with integer started (and reached_expected_output, failed)")
    funnel = _funnel()
    base_dir = os.path.dirname(os.path.abspath(round_path))
    outcomes_rules = rules["outcomes"]
    thresholds = freeze["thresholds"]

    arm_records = []
    for arm in arms:
        if trial_signal is not None:
            arm = dict(arm)
            signals = dict(arm.get("signals") or {})
            signals["trial_runs"] = trial_signal
            arm["signals"] = signals
        report, events = _arm_report(funnel, arm, base_dir, round_doc["as_of"], provenance)
        weeks = _unqualified_by_week(funnel, events, report, arm["campaign_version"])
        evaluated, outcome, weeks = evaluate_arm(freeze, arm, report, weeks)
        rule = outcomes_rules[outcome]
        metric = report["metric"]
        dq = report["data_quality"]
        arm_records.append({
            "variant": arm["variant"],
            "campaign_version": arm["campaign_version"],
            "metric": _metric_summary(metric),
            "signals": arm.get("signals") or {},
            "data_quality": {
                "events_read": dq["events_read"],
                "unique_events": dq["unique_events"],
                "duplicate_event_ids": dq["duplicate_event_ids"],
                "events_after_as_of": dq["events_after_as_of"],
                "after_opt_out_ignored": dq["after_opt_out_ignored"],
                "unqualified_task_accepted": dq["unqualified_task_accepted"],
                "qualified_after_window": dq["qualified_after_window"],
                "tombstoned_ignored": dq["tombstoned_ignored"],
                "event_sources": dq["event_sources"],
                "impression_sources": dq["impression_sources"],
            },
            "cohorts": report["cohorts"],
            "mature_cohorts_with_unqualified": weeks,
            "evaluated": evaluated,
            "outcome": outcome,
            "action": rule["action"],
            "owner": rule["owner"],
            "rule": rule["rule"],
            "schedule_effect": rule["schedule_effect"],
            "counterexample": rule["counterexample"],
        })

    # The round-level decision: the highest-priority outcome among the arms (rules.primary_priority).
    primary = None
    primary_arm = None
    for name in rules["primary_priority"]:
        for record in arm_records:
            if record["outcome"] == name:
                primary, primary_arm = name, record
                break
        if primary:
            break
    if primary is None:
        raise Refused("no arm produced an outcome")
    rule = outcomes_rules[primary]

    roles = round_doc.get("roles") or {}
    builder = roles.get("builder_response") or {}
    builder_decision = builder.get("decision", "not_recorded")
    if builder_decision not in ("accept", "reject", "not_recorded"):
        raise Refused("roles.builder_response.decision must be accept or reject, got %r" % (builder_decision,))
    rsi_check = roles.get("rsi_check") or {}
    rsi_verdict = rsi_check.get("verdict", "not_recorded")
    if rsi_verdict not in ("confirmed", "disputed", "not_recorded"):
        raise Refused("roles.rsi_check.verdict must be confirmed or disputed, got %r" % (rsi_verdict,))

    candidate = None
    schedule_change = rule["schedule_effect"]
    decision_status = "decided"
    if rule["action"] == "candidate_for_25":
        if builder_decision == "reject":
            decision_status = "rejected_by_builder"
            schedule_change = ("next Builder schedule: no change — Builder rejected the engineering suggestion (%s)"
                               % (builder.get("note") or "no reason recorded"))
        elif rsi_verdict == "disputed":
            decision_status = "disputed_by_rsi"
            schedule_change = ("next Builder schedule: no change — RSI disputed the evidence (%s)"
                               % (rsi_check.get("note") or "no reason recorded"))
        elif builder_decision != "accept" or rsi_verdict != "confirmed":
            decision_status = "pending_roles"
            schedule_change = ("next Builder schedule: no change yet — the candidate for #25 needs Builder's "
                               "accept or reject (recorded: %s) and RSI's evidence check (recorded: %s)"
                               % (builder_decision, rsi_verdict))
        else:
            candidate = _candidate_for_25(freeze, {"variant": primary_arm["variant"],
                                                   "campaign_version": primary_arm["campaign_version"]},
                                          _rebuild_report_for_candidate(primary_arm), primary,
                                          rule["rule"], primary_arm["mature_cohorts_with_unqualified"], provenance)
            schedule_change = ("next Builder schedule: file %s in the #25 research queue with a bounded "
                               "experiment budget (1 worker-session); stop expanding variant %s until the "
                               "candidate is reviewed" % (candidate["id"], primary_arm["variant"]))

    paid_users = primary_arm["metric"]["paid_evidence"]["users"]
    decision = {
        "schema": SCHEMA_DECISION,
        "experiment": "SELL-07",
        "issue": "Danceiny/harness#38",
        "round_id": round_doc.get("round_id", ""),
        "opportunity_id": round_doc.get("opportunity_id", ""),
        "decided_at": now,
        "provenance": provenance,
        "authorization": freeze.get("authorization"),
        "fixed": fixed,
        "freeze": {
            "frozen_at": freeze["frozen_at"],
            "freeze_digest": check["freeze_digest"],
            "rules_sha256": check["rules_sha256"],
            "minimum_meaningful_difference_pp": freeze["minimum_meaningful_difference_pp"],
            "observation_window_days": freeze["observation_window_days"],
            "thresholds": thresholds,
        },
        "arms": arm_records,
        "decision": {
            "status": decision_status,
            "outcome": primary,
            "action": rule["action"],
            "owner": rule["owner"],
            "arm": primary_arm["variant"],
            "arms_with_this_outcome": [r["variant"] for r in arm_records if r["outcome"] == primary],
            "rule": rule["rule"],
            "counterexample": rule["counterexample"],
            "seller_judgment": roles.get("seller_judgment", "not_recorded"),
            "builder_response": {
                "decision": builder_decision,
                "note": builder.get("note", ""),
            },
            "rsi_check": {
                "verdict": rsi_verdict,
                "note": rsi_check.get("note", ""),
            },
            "schedule_change": schedule_change,
        },
        "candidate_for_25": candidate,
        "market_validation": _market_validation(provenance, paid_users),
        "next_round": {
            "same_metric": freeze["metric"]["name"],
            "as_of": freeze["fixed_design"].get("next_round_as_of"),
            "baseline": {
                "variant": primary_arm["variant"],
                "campaign_version": primary_arm["campaign_version"],
                "numerator": primary_arm["metric"]["numerator"],
                "denominator": primary_arm["metric"]["denominator"],
                "rate": primary_arm["metric"]["rate"],
            },
            "template": "experiments/sell-07/next-round-template.md",
            "verdicts": rules["next_round_verdicts"],
        },
    }
    return decision, candidate


def _rebuild_report_for_candidate(arm_record):
    """The candidate builder reads metric and data_quality; rebuild that minimal view."""
    return {"metric": arm_record["metric"], "data_quality": arm_record["data_quality"]}


def remeasure(freeze_path, rules_path, baseline_path, round_path, now):
    check, freeze, rules = check_freeze(freeze_path, rules_path)
    if not check["ok"]:
        raise Refused("freeze check failed: %s" % "; ".join(check["problems"]))
    baseline = read_json(baseline_path)
    if baseline.get("schema") != SCHEMA_DECISION:
        raise Refused("baseline is not a decision record (%r)" % (baseline.get("schema"),))
    if baseline.get("freeze", {}).get("freeze_digest") != check["freeze_digest"]:
        raise Refused("baseline was decided under freeze_digest %r, current freeze is %s" % (
            baseline.get("freeze", {}).get("freeze_digest"), check["freeze_digest"]))
    round_doc = read_json(round_path)
    provenance, fixed, arms = _validate_round(round_doc, freeze)
    freeze = dict(freeze)
    freeze["_evaluation_order"] = rules["evaluation_order"]
    funnel = _funnel()
    base_dir = os.path.dirname(os.path.abspath(round_path))
    mmd = freeze["minimum_meaningful_difference_pp"]
    min_eligible = freeze["thresholds"]["min_eligible_users_per_arm"]
    outcomes_rules = rules["outcomes"]
    baseline_arms = {a["variant"]: a for a in baseline.get("arms", [])}

    arm_records = []
    for arm in arms:
        base_arm = baseline_arms.get(arm["variant"])
        if base_arm is None:
            raise Refused("next round arm %s has no baseline arm in %s" % (arm["variant"], baseline_path))
        _require(arm["campaign_version"] != base_arm["campaign_version"],
                 "next round arm %s reuses the baseline campaign_version %r; the next round needs its own campaign version" % (arm["variant"], arm["campaign_version"]))
        report, events = _arm_report(funnel, arm, base_dir, round_doc["as_of"], provenance)
        weeks = _unqualified_by_week(funnel, events, report, arm["campaign_version"])
        evaluated, outcome, weeks = evaluate_arm(freeze, arm, report, weeks)
        rule = outcomes_rules[outcome]
        metric = report["metric"]
        base_metric = base_arm["metric"]
        base_rate, cur_rate = base_metric["rate"], metric["rate"]
        both_large = (base_metric["denominator"] >= min_eligible and metric["denominator"] >= min_eligible)
        if base_rate is None or cur_rate is None or not both_large:
            delta_pp = None
            verdict = "insufficient"
            verdict_reason = "denominator below %d or zero in one round (baseline %d, current %d)" % (
                min_eligible, base_metric["denominator"], metric["denominator"])
        else:
            delta_pp = round((cur_rate - base_rate) * 100.0, 2)
            if delta_pp >= mmd:
                verdict = "keep"
                verdict_reason = "delta %+.2f pp >= +%s pp minimum meaningful difference" % (delta_pp, mmd)
            elif delta_pp <= -mmd:
                verdict = "revert"
                verdict_reason = "delta %+.2f pp <= -%s pp minimum meaningful difference" % (delta_pp, mmd)
            else:
                verdict = "insufficient"
                verdict_reason = "|delta| %.2f pp < %s pp minimum meaningful difference" % (abs(delta_pp), mmd)
        arm_records.append({
            "variant": arm["variant"],
            "campaign_version": arm["campaign_version"],
            "baseline": {
                "campaign_version": base_arm["campaign_version"],
                "numerator": base_metric["numerator"],
                "denominator": base_metric["denominator"],
                "rate": base_rate,
                "rate_percent": base_metric["rate_percent"],
            },
            "current": _metric_summary(metric),
            "data_quality": {
                "unqualified_task_accepted": report["data_quality"]["unqualified_task_accepted"],
                "immature_users": metric["immature_users"],
                "event_sources": report["data_quality"]["event_sources"],
                "impression_sources": report["data_quality"]["impression_sources"],
            },
            "delta_pp": delta_pp,
            "minimum_meaningful_difference_pp": mmd,
            "verdict": verdict,
            "verdict_reason": verdict_reason,
            "outcome": outcome,
            "action": rule["action"],
            "owner": rule["owner"],
            "counterexample": rule["counterexample"],
            "evaluated": evaluated,
        })

    if any(r["verdict"] == "revert" for r in arm_records):
        overall = "revert"
    elif any(r["verdict"] == "insufficient" for r in arm_records):
        overall = "insufficient"
    else:
        overall = "keep"
    paid_users = sum(r["current"]["paid_evidence"]["users"] for r in arm_records)
    return {
        "schema": SCHEMA_REMEASURE,
        "experiment": "SELL-07",
        "issue": "Danceiny/harness#38",
        "round_id": round_doc.get("round_id", ""),
        "measured_at": now,
        "provenance": provenance,
        "metric": freeze["metric"]["name"],
        "freeze": {
            "frozen_at": freeze["frozen_at"],
            "freeze_digest": check["freeze_digest"],
            "rules_sha256": check["rules_sha256"],
            "minimum_meaningful_difference_pp": mmd,
            "min_eligible_users_per_arm": min_eligible,
            "verdicts": rules["next_round_verdicts"],
        },
        "baseline_round_id": baseline.get("round_id", ""),
        "arms": arm_records,
        "verdict": overall,
        "verdict_meaning": {
            "keep": "keep the variant: the change moved the same metric by at least the minimum meaningful difference",
            "revert": "revert the variant: the change moved the same metric down by at least the minimum meaningful difference",
            "insufficient": "insufficient evidence: the delta is smaller than the minimum meaningful difference or a round has too few eligible users",
        }[overall],
        "market_validation": _market_validation(provenance, paid_users),
    }


def render_decision_md(decision):
    lines = ["# SELL-07 decision record — %s" % decision["round_id"], ""]
    d = decision["decision"]
    lines.append("- decided_at: %s" % decision["decided_at"])
    lines.append("- provenance: **%s** (synthetic dry run only; not market validation)" % decision["provenance"])
    lines.append("- freeze: frozen_at %s, digest `%s`" % (decision["freeze"]["frozen_at"], decision["freeze"]["freeze_digest"]))
    lines.append("- status: **%s**" % d["status"])
    lines.append("- outcome: **%s** → action **%s**" % (d["outcome"], d["action"]))
    lines.append("- owner: %s" % d["owner"])
    lines.append("- arm: %s (arms with this outcome: %s)" % (d["arm"], ", ".join(d["arms_with_this_outcome"])))
    lines.append("- counterexample: %s" % d["counterexample"])
    lines.append("- schedule change: %s" % d["schedule_change"])
    lines.append("")
    lines.append("## Role responses")
    lines.append("")
    lines.append("- Seller judgment: %s" % d["seller_judgment"])
    lines.append("- Builder response: **%s** — %s" % (d["builder_response"]["decision"], d["builder_response"]["note"]))
    lines.append("- RSI check: **%s** — %s" % (d["rsi_check"]["verdict"], d["rsi_check"]["note"]))
    lines.append("")
    lines.append("## Arms")
    lines.append("")
    lines.append("| Variant | Campaign | Eligible | Qualified | Rate | Unqualified | Immature | Outcome | Action |")
    lines.append("|---|---|---|---|---|---|---|---|---|")
    for arm in decision["arms"]:
        m = arm["metric"]
        rate = "n/a" if m["rate"] is None else "%.2f%%" % m["rate_percent"]
        lines.append("| %s | %s | %d | %d | %s | %d | %d | %s | %s |" % (
            arm["variant"], arm["campaign_version"], m["denominator"], m["numerator"], rate,
            arm["data_quality"]["unqualified_task_accepted"], m["immature_users"], arm["outcome"], arm["action"]))
    lines.append("")
    lines.append("## Evaluated rules per arm")
    lines.append("")
    for arm in decision["arms"]:
        lines.append("### %s" % arm["variant"])
        for item in arm["evaluated"]:
            lines.append("- [%s] %s: %s" % ("x" if item["fired"] else " ", item["outcome"], item["detail"]))
        lines.append("")
    lines.append("## Market validation")
    lines.append("")
    mv = decision["market_validation"]
    lines.append("- status: %s, todo: %s, purchase_claimed: %s, paid_evidence_users: %d" % (
        mv["status"], mv["todo"], mv["purchase_claimed"], mv["paid_evidence_users"]))
    lines.append("- %s" % mv["note"])
    lines.append("")
    if decision.get("candidate_for_25"):
        c = decision["candidate_for_25"]
        lines.append("## Candidate for #25")
        lines.append("")
        lines.append("- id: %s, source_kind: %s, target: %s" % (c["id"], c["source_kind"], c["target_queue"]))
        lines.append("- hypothesis: %s" % c["hypothesis"])
        lines.append("- falsification: %s" % c["falsification"])
        lines.append("")
    lines.append("## Next round")
    lines.append("")
    nr = decision["next_round"]
    lines.append("- re-measure the same metric `%s` at as_of %s against baseline %s (%d/%d)" % (
        nr["same_metric"], nr["as_of"], nr["baseline"]["campaign_version"], nr["baseline"]["numerator"], nr["baseline"]["denominator"]))
    lines.append("- template: `%s` (verdicts: keep / revert / insufficient)" % nr["template"])
    lines.append("")
    return "\n".join(lines)


def render_remeasure_md(doc):
    lines = ["# SELL-07 next-round re-measurement — %s" % doc["round_id"], ""]
    lines.append("- measured_at: %s" % doc["measured_at"])
    lines.append("- provenance: **%s**" % doc["provenance"])
    lines.append("- metric: `%s` (same metric as the baseline round)" % doc["metric"])
    lines.append("- verdict: **%s** — %s" % (doc["verdict"], doc["verdict_meaning"]))
    lines.append("- minimum meaningful difference: %s pp" % doc["freeze"]["minimum_meaningful_difference_pp"])
    lines.append("")
    lines.append("| Variant | Baseline | Current | Delta (pp) | Verdict | Outcome | Action |")
    lines.append("|---|---|---|---|---|---|---|")
    for arm in doc["arms"]:
        b, c = arm["baseline"], arm["current"]
        lines.append("| %s | %d/%d = %.2f%% | %d/%d = %.2f%% | %s | %s | %s | %s |" % (
            arm["variant"], b["numerator"], b["denominator"], b["rate_percent"],
            c["numerator"], c["denominator"], c["rate_percent"],
            "n/a" if arm["delta_pp"] is None else "%+.2f" % arm["delta_pp"],
            arm["verdict"], arm["outcome"], arm["action"]))
    lines.append("")
    for arm in doc["arms"]:
        lines.append("- %s: %s" % (arm["variant"], arm["verdict_reason"]))
        lines.append("- counterexample: %s" % arm["counterexample"])
    lines.append("")
    mv = doc["market_validation"]
    lines.append("- market validation: status %s, todo %s, purchase_claimed %s (a trial is not a purchase)" % (
        mv["status"], mv["todo"], mv["purchase_claimed"]))
    lines.append("")
    return "\n".join(lines)


def cmd_check_freeze(args):
    result, _, _ = check_freeze(args.freeze, args.rules, args.dry_run)
    print(json.dumps(result, indent=2, ensure_ascii=False))
    return 0 if result["ok"] else 1


def cmd_digest(args):
    freeze = read_json(args.freeze)
    rules_sha = sha256_file(args.rules)
    print(freeze_digest(freeze, rules_sha))
    return 0


def cmd_decide(args):
    now = args.now or now_ts()
    if parse_ts(now) is None:
        raise InputError("--now must be a UTC timestamp ending in Z")
    decision, candidate = decide(args.freeze, args.rules, args.round, now, args.trial_signal)
    write_json(args.out, decision)
    if args.md:
        write_text(args.md, render_decision_md(decision))
    if args.candidate_out:
        if candidate is not None:
            write_json(args.candidate_out, candidate)
        else:
            write_text(args.candidate_out, json.dumps({"emitted": False, "reason": "decision status is %s" % decision["decision"]["status"]}, indent=2) + "\n")
    if not args.out:
        print(json.dumps(decision, indent=2, ensure_ascii=False))
    return 0


def cmd_remeasure(args):
    now = args.now or now_ts()
    if parse_ts(now) is None:
        raise InputError("--now must be a UTC timestamp ending in Z")
    doc = remeasure(args.freeze, args.rules, args.baseline, args.round, now)
    write_json(args.out, doc)
    if args.md:
        write_text(args.md, render_remeasure_md(doc))
    if not args.out:
        print(json.dumps(doc, indent=2, ensure_ascii=False))
    return 0


def build_parser():
    parser = argparse.ArgumentParser(prog="feedback.py", description="SELL-07 feedback loop: decision rules and next-round re-measurement.")
    sub = parser.add_subparsers(dest="command", required=True)
    p = sub.add_parser("check-freeze", help="verify frozen thresholds, rules hash and generator hash")
    p.add_argument("--freeze", default=os.path.join(HERE, "FREEZE.json"))
    p.add_argument("--rules", default=os.path.join(HERE, "rules.json"))
    p.add_argument("--dry-run", default="")
    p.set_defaults(handler=cmd_check_freeze)
    p = sub.add_parser("digest", help="print the freeze digest")
    p.add_argument("--freeze", default=os.path.join(HERE, "FREEZE.json"))
    p.add_argument("--rules", default=os.path.join(HERE, "rules.json"))
    p.set_defaults(handler=cmd_digest)
    p = sub.add_parser("decide", help="evaluate one round and write the decision record")
    p.add_argument("--freeze", required=True)
    p.add_argument("--rules", required=True)
    p.add_argument("--round", required=True)
    p.add_argument("--out", default="")
    p.add_argument("--md", default="")
    p.add_argument("--candidate-out", default="")
    p.add_argument("--trial-signal", default="", help="JSON {started, reached_expected_output, failed} from the offline trial action")
    p.add_argument("--now", default="")
    p.set_defaults(handler=cmd_decide)
    p = sub.add_parser("remeasure", help="re-measure the same metric on the next round")
    p.add_argument("--freeze", required=True)
    p.add_argument("--rules", required=True)
    p.add_argument("--baseline", required=True)
    p.add_argument("--round", required=True)
    p.add_argument("--out", default="")
    p.add_argument("--md", default="")
    p.add_argument("--now", default="")
    p.set_defaults(handler=cmd_remeasure)
    return parser


def main(argv=None):
    args = build_parser().parse_args(argv)
    try:
        return args.handler(args)
    except Refused as error:
        sys.stderr.write("feedback.py: refused: %s\n" % error)
        return 1
    except InputError as error:
        sys.stderr.write("feedback.py: %s\n" % error)
        return 2


if __name__ == "__main__":
    sys.exit(main())

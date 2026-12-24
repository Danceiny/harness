#!/usr/bin/env python3
"""Tests for the SELL-07 feedback loop (experiments/sell-07, issue #38).

Covers: the frozen-threshold check (rules hash, freeze digest, sample generator hash,
freeze-before-dry-run), every decision rule branch (understanding gap -> change the message,
launch failure -> change onboarding, real delivery failure -> candidate for #25, no demand
evidence -> pause expansion, weak demand -> pause expansion, demand signal -> continue,
insufficient evidence -> hold), Builder reject / RSI dispute suppressing the candidate, the
provenance guards (synthetic keeps the market-validation TODO; a trial is never a purchase),
the next-round verdicts (keep / revert / insufficient), the trial's harness version against the
frozen one (a recorded deviation), and that the dry run writes scratch output unless asked to
refresh the committed results. Python 3 standard library only.

    python3 experiments/sell-07/test_feedback.py
"""

import copy
import hashlib
import json
import os
import shutil
import subprocess
import sys
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
FEEDBACK = os.path.join(HERE, "feedback.py")
FREEZE = os.path.join(HERE, "FREEZE.json")
RULES = os.path.join(HERE, "rules.json")
SAMPLES = os.path.join(HERE, "samples")
MAKE_SAMPLE = os.path.join(SAMPLES, "make_sample.py")
RESULTS = os.path.join(HERE, "results")

FIXED = {
    "audience": "tech leads of small teams (2-5 engineers) running 2-4 coding agents in parallel worktrees on one repository (SELL-05 positioning v1 hypothesis)",
    "channel": "github",
    "harness_version": "0.2.0",
    "trial_action": "sh experiments/sell-05/try.sh",
    "expected_output": "sell05-try-ok",
}
SYNTH = "synthetic: sell-07 test fixture"
NOW = "2026-12-21T18:00:00Z"


def run_feedback(*args):
    proc = subprocess.run([sys.executable, FEEDBACK] + list(args), capture_output=True, text=True)
    return proc.returncode, proc.stdout, proc.stderr


def read_json(path):
    with open(path, "r", encoding="utf-8") as handle:
        return json.load(handle)


def write_json(path, doc):
    with open(path, "w", encoding="utf-8") as handle:
        json.dump(doc, handle, indent=2, ensure_ascii=False)


def write_jsonl(path, records):
    with open(path, "w", encoding="utf-8") as handle:
        for record in records:
            handle.write(json.dumps(record, ensure_ascii=False) + "\n")


def make_arm(tmp, name, campaign, starts, qualified, unqualified, week="2026-11-23", source=SYNTH, paid=0):
    """A synthetic arm in one mature week: `starts` users, `qualified` with a first qualified task
    within 7 days, `unqualified` with an unqualified attempt, `paid` paid events (synthetic)."""
    events = []
    n = 0

    def add(anon, event_type, occurred, **extra):
        nonlocal n
        n += 1
        record = {
            "schema": "harness.sell.funnel.event/v1",
            "event_id": "ev-%s-%04d" % (campaign, n),
            "campaign_version": campaign,
            "channel": "github",
            "anonymous_trial_id": anon,
            "occurred_at": occurred,
            "event_type": event_type,
            "source": source,
        }
        record.update(extra)
        events.append(record)

    for i in range(starts):
        anon = "at-%s-%02d" % (name, i + 1)
        add(anon, "trial_started", "%sT10:%02d:00Z" % (week, i))
        if i < qualified:
            add(anon, "task_accepted", "%sT12:%02d:00Z" % (week, i), qualified=True, human_minutes=20)
        elif i < qualified + unqualified:
            add(anon, "task_accepted", "%sT12:%02d:00Z" % (week, i), qualified=False, human_minutes=5)
        if i < paid:
            add(anon, "paid", "%sT13:%02d:00Z" % (week, i), evidence_ref="synthetic-invoice-%02d" % i, amount_usd=29.0)
    events_path = os.path.join(tmp, "%s-events.jsonl" % name)
    imp_path = os.path.join(tmp, "%s-impressions.jsonl" % name)
    write_jsonl(events_path, events)
    write_jsonl(imp_path, [{
        "schema": "harness.sell.funnel.impressions/v1", "record_id": "imp-%s-1" % name,
        "campaign_version": campaign, "channel": "github", "period_start": week, "period_end": week,
        "impressions": 1000, "followers": 100, "source": source,
    }])
    return {"events": os.path.basename(events_path), "impressions": os.path.basename(imp_path)}


def round_doc(arms, provenance="synthetic", as_of="2026-12-21T12:00:00Z", roles=None, round_id="r1", fixed=None):
    return {
        "schema": "harness.sell.feedback.round/v1",
        "round_id": round_id,
        "issue": "Danceiny/harness#38",
        "opportunity_id": "opp-parallel-verify-wait",
        "provenance": provenance,
        "as_of": as_of,
        "fixed": fixed or dict(FIXED),
        "arms": arms,
        "roles": roles or {},
    }


def decide_in(tmp, round_document, freeze=FREEZE, rules=RULES, now=NOW):
    round_path = os.path.join(tmp, "round-%s.json" % round_document.get("round_id", "r"))
    write_json(round_path, round_document)
    out = os.path.join(tmp, "decision-%s.json" % round_document.get("round_id", "r"))
    md = os.path.join(tmp, "decision-%s.md" % round_document.get("round_id", "r"))
    cand = os.path.join(tmp, "candidate-%s.json" % round_document.get("round_id", "r"))
    code, stdout, stderr = run_feedback("decide", "--freeze", freeze, "--rules", rules, "--round", round_path,
                                        "--out", out, "--md", md, "--candidate-out", cand, "--now", now)
    decision = read_json(out) if code == 0 and os.path.exists(out) else None
    candidate = read_json(cand) if code == 0 and os.path.exists(cand) else None
    return code, decision, candidate, stderr


def remeasure_in(tmp, baseline_path, round_document, freeze=FREEZE, rules=RULES, now=NOW):
    round_path = os.path.join(tmp, "next-%s.json" % round_document.get("round_id", "r"))
    write_json(round_path, round_document)
    out = os.path.join(tmp, "remeasure-%s.json" % round_document.get("round_id", "r"))
    code, stdout, stderr = run_feedback("remeasure", "--freeze", freeze, "--rules", rules,
                                        "--baseline", baseline_path, "--round", round_path, "--out", out, "--now", now)
    return code, (read_json(out) if code == 0 and os.path.exists(out) else None), stderr


# --- the committed sample and freeze ----------------------------------------------------------

def test_sample_regenerates_identically(tmp):
    out = os.path.join(tmp, "regen")
    proc = subprocess.run([sys.executable, MAKE_SAMPLE, "--out", out], capture_output=True, text=True)
    assert proc.returncode == 0, proc.stderr
    for name in ["round.json", "round-a/events.jsonl", "round-a/impressions.jsonl", "round-b/events.jsonl",
                 "round-b/impressions.jsonl", "next-round/events.jsonl", "next-round/impressions.jsonl",
                 "next-round/round.json"]:
        with open(os.path.join(out, name), "rb") as a, open(os.path.join(SAMPLES, name), "rb") as b:
            assert a.read() == b.read(), "%s regenerated differently" % name
    return "sample regenerates byte-identical (8 files)"


def test_freeze_check_holds_and_binds_hashes(tmp):
    code, out, err = run_feedback("check-freeze", "--freeze", FREEZE, "--rules", RULES)
    assert code == 0, err or out
    doc = json.loads(out)
    assert doc["ok"] is True and doc["problems"] == [], doc
    freeze = read_json(FREEZE)
    assert doc["freeze_digest"] == freeze["freeze_digest"], doc
    assert doc["rules_sha256"] == hashlib.sha256(open(RULES, "rb").read()).hexdigest(), doc
    # The committed dry run started after the freeze and carries the same digest.
    dry = read_json(os.path.join(RESULTS, "dry-run.json"))
    assert dry["ok"] is True and dry["problems"] == [], dry
    assert dry["frozen_before_dry_run"] is True, dry
    assert dry["started_at"] > freeze["frozen_at"], (dry["started_at"], freeze["frozen_at"])
    assert dry["freeze_digest"] == freeze["freeze_digest"] and dry["rules_sha256"] == doc["rules_sha256"], dry
    code, out, err = run_feedback("check-freeze", "--freeze", FREEZE, "--rules", RULES, "--dry-run", os.path.join(RESULTS, "dry-run.json"))
    assert code == 0, err or out
    return "freeze check ok: digest %s, frozen_at %s < dry-run started_at %s" % (doc["freeze_digest"][:12], freeze["frozen_at"], dry["started_at"])


def _freeze_copy(tmp, name, **changes):
    """A copy of FREEZE.json in tmp whose sample_generator is an absolute path, so the copy can
    be checked from anywhere; `changes` are applied on top."""
    fdoc = read_json(FREEZE)
    fdoc["sample_generator"] = MAKE_SAMPLE
    for key, value in changes.items():
        if isinstance(value, dict) and isinstance(fdoc.get(key), dict):
            fdoc[key] = dict(fdoc[key]); fdoc[key].update(value)
        else:
            fdoc[key] = value
    path = os.path.join(tmp, name)
    write_json(path, fdoc)
    return path


def test_freeze_check_catches_tampering(tmp):
    # 1. rules.json changed after the freeze -> hash mismatch.
    rules_copy = os.path.join(tmp, "rules-tampered.json")
    doc = read_json(RULES)
    doc["outcomes"]["delivery_failure"]["action"] = "pause_expansion"
    write_json(rules_copy, doc)
    code, out, err = run_feedback("check-freeze", "--freeze", _freeze_copy(tmp, "FREEZE-rules.json"), "--rules", rules_copy)
    assert code == 1, (code, out, err)
    result = json.loads(out)
    assert result["ok"] is False and any("rules_sha256 mismatch" in p for p in result["problems"]), result
    # 2. A threshold changed in FREEZE.json -> freeze_digest mismatch.
    freeze_copy = _freeze_copy(tmp, "FREEZE-tampered.json", thresholds={"min_eligible_users_per_arm": 5})
    code, out, err = run_feedback("check-freeze", "--freeze", freeze_copy, "--rules", RULES)
    assert code == 1 and "freeze_digest mismatch" in out, (code, out)
    # 3. Sample generator changed after the freeze -> generator hash mismatch.
    gen_copy = os.path.join(tmp, "make_sample.py")
    with open(MAKE_SAMPLE, "r", encoding="utf-8") as handle:
        text = handle.read()
    with open(gen_copy, "w", encoding="utf-8") as handle:
        handle.write(text + "\n# edited after freeze\n")
    freeze_copy = _freeze_copy(tmp, "FREEZE-gen.json", sample_generator=gen_copy)
    code, out, err = run_feedback("check-freeze", "--freeze", freeze_copy, "--rules", RULES)
    assert code == 1 and "sample_generator_sha256 mismatch" in out, (code, out)
    return "freeze check catches edited rules.json, edited threshold and edited sample generator"


def test_freeze_before_dry_run_is_enforced(tmp):
    dry = read_json(os.path.join(RESULTS, "dry-run.json"))
    # A dry run that started before the freeze is refused.
    early = dict(dry)
    early["started_at"] = "2026-12-21T16:00:00Z"
    early_path = os.path.join(tmp, "early-dry-run.json")
    write_json(early_path, early)
    code, out, err = run_feedback("check-freeze", "--freeze", FREEZE, "--rules", RULES, "--dry-run", early_path)
    assert code == 1, (code, out)
    result = json.loads(out)
    assert result["frozen_before_dry_run"] is False, result
    assert any("freeze is not before the dry run" in p for p in result["problems"]), result
    # A dry run produced under a different freeze digest is refused.
    stale = dict(dry)
    stale["freeze_digest"] = "0" * 64
    stale_path = os.path.join(tmp, "stale-dry-run.json")
    write_json(stale_path, stale)
    code, out, err = run_feedback("check-freeze", "--freeze", FREEZE, "--rules", RULES, "--dry-run", stale_path)
    assert code == 1 and any("freeze_digest" in p for p in json.loads(out)["problems"]), (code, out)
    # decide refuses to run against a tampered freeze.
    freeze_copy = _freeze_copy(tmp, "FREEZE-bad.json", minimum_meaningful_difference_pp=1)
    code, decision, candidate, err = decide_in(tmp, round_doc([]), freeze=freeze_copy)
    assert code == 1 and "freeze check failed" in err, (code, err)
    return "freeze-before-dry-run enforced: early start, stale digest and tampered freeze all refused (exit 1)"


def test_harness_version_mismatch_is_a_recorded_deviation(tmp):
    # The committed dry run predates the field: its version comes from try.sh's line in results/trial.log.
    code, out, err = run_feedback("check-freeze", "--freeze", FREEZE, "--rules", RULES, "--dry-run", os.path.join(RESULTS, "dry-run.json"))
    assert code == 0, err or out
    doc = json.loads(out)
    assert (doc["trial_harness_version"], doc["trial_harness_version_source"], doc["deviations"]) == ("0.2.0", "trial.log", []), doc
    dry = read_json(os.path.join(RESULTS, "dry-run.json"))
    # A trial on another build than the frozen 0.2.0 is a recorded deviation, not a refusal.
    for version, deviations in (("0.2.8", 1), ("0.2.0", 0)):
        moved = copy.deepcopy(dry)
        moved["trial_action"]["harness_version"] = version
        path = os.path.join(tmp, "dry-run-%s.json" % version)
        write_json(path, moved)
        code, out, err = run_feedback("check-freeze", "--freeze", FREEZE, "--rules", RULES, "--dry-run", path)
        result = json.loads(out)
        assert code == 0 and result["ok"] is True and result["frozen_before_dry_run"] is True, (code, out, err)
        assert result["trial_harness_version"] == version and len(result["deviations"]) == deviations, result
    assert "built 0.2.8, the freeze fixed 0.2.0" in json.dumps(json.loads(run_feedback(
        "check-freeze", "--freeze", FREEZE, "--rules", RULES, "--dry-run", os.path.join(tmp, "dry-run-0.2.8.json"))[1])["deviations"]), "deviation text"
    # No version and no trial.log beside the dry run: it cannot be compared, which is also recorded.
    bare = copy.deepcopy(dry)
    bare["trial_action"].pop("harness_version", None)
    path = os.path.join(tmp, "dry-run-bare.json")
    write_json(path, bare)
    code, out, err = run_feedback("check-freeze", "--freeze", FREEZE, "--rules", RULES, "--dry-run", path)
    result = json.loads(out)
    assert code == 0 and result["trial_harness_version"] == "unknown" and "not recorded" in result["deviations"][0], result
    return "trial harness_version vs frozen 0.2.0: committed 0.2.0 (trial.log) no deviation; 0.2.8 recorded as a deviation (still ok); unrecorded noted"


def test_dry_run_defaults_to_scratch_and_records_the_trial_version(tmp):
    def committed():
        return {name: hashlib.sha256(open(os.path.join(RESULTS, name), "rb").read()).hexdigest()
                for name in sorted(os.listdir(RESULTS)) if os.path.isfile(os.path.join(RESULTS, name))}
    before = committed()
    out = os.path.join(tmp, "out")
    proc = subprocess.run(["sh", os.path.join(HERE, "run_dry_run.sh"), "--no-trial", "--out", out],
                          capture_output=True, text=True)
    assert proc.returncode == 0, proc.stdout + proc.stderr
    assert committed() == before, "run_dry_run.sh without --results rewrote experiments/sell-07/results"
    dry = read_json(os.path.join(out, "results", "dry-run.json"))
    assert dry["ok"] is True and dry["trial_action"]["harness_version"] == "0.2.0" and dry["deviations"] == [], dry["trial_action"]
    last = proc.stdout.strip().splitlines()[-1]
    assert last.startswith("sell07-dry-run-ok ") and last.endswith(" harness_version=0.2.0 deviations=0"), last
    return "without --results the dry run writes <out>/results and leaves the committed results untouched; trial version 0.2.0, 0 deviations"


# --- the dry-run sample and the committed decision record -------------------------------------

def test_dry_run_decision_and_candidate(tmp):
    decision = read_json(os.path.join(RESULTS, "decision.json"))
    candidate = read_json(os.path.join(RESULTS, "candidate-for-25.json"))
    arms = {a["variant"]: a for a in decision["arms"]}
    a, b = arms["A-coordination-cost"], arms["B-locate-the-wait"]
    assert (a["metric"]["numerator"], a["metric"]["denominator"], a["metric"]["rate"]) == (21, 42, 0.5), a["metric"]
    assert (b["metric"]["numerator"], b["metric"]["denominator"], b["metric"]["rate"]) == (0, 40, 0.0), b["metric"]
    assert a["metric"]["immature_users"] == 6 and b["metric"]["immature_users"] == 5, arms
    assert a["outcome"] == "demand_signal" and a["action"] == "continue_next_round", a
    assert b["outcome"] == "delivery_failure" and b["action"] == "candidate_for_25", b
    assert b["data_quality"]["unqualified_task_accepted"] == 18 and a["data_quality"]["unqualified_task_accepted"] == 4, arms
    d = decision["decision"]
    assert d["status"] == "decided" and d["outcome"] == "delivery_failure" and d["action"] == "candidate_for_25", d
    assert d["arm"] == "B-locate-the-wait" and d["arms_with_this_outcome"] == ["B-locate-the-wait"], d
    assert "RSI" in d["owner"] and "Builder" in d["owner"], d["owner"]
    assert d["counterexample"].startswith("The unqualified attempts"), d["counterexample"]
    assert d["builder_response"]["decision"] == "accept" and d["rsi_check"]["verdict"] == "confirmed", d
    assert "Q-sell07-" in d["schedule_change"] and "#25" in d["schedule_change"], d["schedule_change"]
    assert decision["provenance"] == "synthetic", decision["provenance"]
    mv = decision["market_validation"]
    assert mv["status"] == "open" and mv["todo"] is True and mv["purchase_claimed"] is False and mv["paid_evidence_users"] == 0, mv
    assert candidate["schema"] == "harness.sell.feedback.candidate/v1" and candidate["id"].startswith("Q-sell07-"), candidate
    assert candidate["target_queue"] == "Danceiny/harness#25" and candidate["source_kind"] == "repeated-failure", candidate
    assert candidate["provenance"] == "synthetic" and candidate["synthetic"] is True, candidate
    assert candidate["impact"] == 18 and candidate["repeat"] == 3, candidate
    assert "mature_cohorts_with_unqualified:2026-W48,2026-W49,2026-W50" in candidate["source"], candidate["source"]
    assert "unknown" in candidate["budget"]["verify_seconds"] and "unknown" in candidate["budget"]["tokens"] and "unknown" in candidate["budget"]["cost"], candidate["budget"]
    assert "falsification" in candidate and candidate["falsification"], candidate
    assert "re-measure" in candidate["falsification"] or "same metric" in candidate["falsification"], candidate["falsification"]
    return "dry-run record: A 21/42=50.00%% demand_signal, B 0/40 delivery_failure -> candidate %s for #25; market validation TODO stays open" % candidate["id"]


def test_dry_run_remeasure_keep(tmp):
    doc = read_json(os.path.join(RESULTS, "remeasure.json"))
    assert doc["verdict"] == "keep" and doc["metric"] == "first_qualified_delivery_rate_within_7d", doc
    arm = doc["arms"][0]
    assert arm["variant"] == "B-locate-the-wait" and arm["verdict"] == "keep" and arm["delta_pp"] == 30.0, arm
    assert arm["baseline"]["numerator"] == 0 and arm["baseline"]["denominator"] == 40, arm["baseline"]
    assert arm["current"]["numerator"] == 12 and arm["current"]["denominator"] == 40, arm["current"]
    assert doc["freeze"]["minimum_meaningful_difference_pp"] == 10 and doc["freeze"]["freeze_digest"] == read_json(FREEZE)["freeze_digest"], doc["freeze"]
    assert doc["market_validation"]["todo"] is True and doc["market_validation"]["purchase_claimed"] is False, doc["market_validation"]
    return "dry-run next round: B 0/40 -> 12/40 = +30.00 pp >= 10 pp -> keep"


# --- the decision rules: every branch ----------------------------------------------------------

def _roles(decision="accept", verdict="confirmed"):
    return {
        "seller_judgment": "fixture seller judgment",
        "builder_response": {"decision": decision, "note": "fixture builder note"},
        "rsi_check": {"verdict": verdict, "note": "fixture rsi note"},
    }


def _arm_doc(tmp, name, starts, qualified, unqualified, campaign, **signals):
    paths = make_arm(tmp, name, campaign, starts, qualified, unqualified)
    arm = {"variant": "A-coordination-cost", "campaign_version": campaign,
           "events": paths["events"], "impressions": paths["impressions"],
           "signals": {"restatement": signals.get("restatement"), "trial_runs": signals.get("trial_runs")}}
    return arm


def test_rule_understanding_gap_changes_the_message(tmp):
    # 5 readers, 2 restated (0.40 < 0.60) -> understanding gap, even with no delivery failure.
    arm = _arm_doc(tmp, "ug", 30, 12, 0, "sell07-ug")
    arm["signals"]["restatement"] = {"readers": 5, "restated_core_concept": 2, "recalled_trial_action": 3, "claim_leaks": 0}
    code, decision, candidate, err = decide_in(tmp, round_doc([arm], roles=_roles()), now=NOW)
    assert code == 0, err
    a = decision["arms"][0]
    assert a["outcome"] == "understanding_gap" and a["action"] == "change_the_message", a
    assert decision["decision"]["action"] == "change_the_message", decision["decision"]
    assert "message" in decision["decision"]["schedule_change"], decision["decision"]["schedule_change"]
    assert candidate["emitted"] is False, candidate
    assert decision["decision"]["owner"].startswith("Seller"), decision["decision"]["owner"]
    assert "restatement" in decision["decision"]["counterexample"], decision["decision"]["counterexample"]
    # A claim leak alone is also an understanding gap.
    arm2 = _arm_doc(tmp, "ug2", 30, 12, 0, "sell07-ug2")
    arm2["signals"]["restatement"] = {"readers": 5, "restated_core_concept": 4, "recalled_trial_action": 3, "claim_leaks": 1}
    code, decision2, _, err = decide_in(tmp, round_doc([arm2], roles=_roles(), round_id="r1b"), now=NOW)
    assert code == 0 and decision2["arms"][0]["outcome"] == "understanding_gap", (code, err, decision2 and decision2["arms"][0]["outcome"])
    # Restatement passes (3/5 restate, 2/5 recall, 0 leaks) -> not understanding gap.
    arm3 = _arm_doc(tmp, "ug3", 30, 12, 0, "sell07-ug3")
    arm3["signals"]["restatement"] = {"readers": 5, "restated_core_concept": 3, "recalled_trial_action": 2, "claim_leaks": 0}
    code, decision3, _, err = decide_in(tmp, round_doc([arm3], roles=_roles(), round_id="r1c"), now=NOW)
    assert code == 0 and decision3["arms"][0]["outcome"] == "demand_signal", (code, err, decision3 and decision3["arms"][0]["outcome"])
    return "understanding gap -> change_the_message (low restatement, claim leak); passing restatement does not fire"


def test_rule_launch_failure_changes_onboarding(tmp):
    arm = _arm_doc(tmp, "lf", 30, 12, 0, "sell07-lf")
    arm["signals"]["trial_runs"] = {"started": 3, "reached_expected_output": 2, "failed": ["exit 2: cargo not found"]}
    code, decision, candidate, err = decide_in(tmp, round_doc([arm], roles=_roles()), now=NOW)
    assert code == 0, err
    a = decision["arms"][0]
    assert a["outcome"] == "launch_failure" and a["action"] == "change_onboarding", a
    assert "onboarding" in decision["decision"]["schedule_change"], decision["decision"]["schedule_change"]
    assert decision["decision"]["owner"].startswith("Builder"), decision["decision"]["owner"]
    assert candidate["emitted"] is False, candidate
    # reached < started also fires even with no explicit failed list.
    arm2 = _arm_doc(tmp, "lf2", 30, 12, 0, "sell07-lf2")
    arm2["signals"]["trial_runs"] = {"started": 4, "reached_expected_output": 3, "failed": []}
    code, decision2, _, err = decide_in(tmp, round_doc([arm2], roles=_roles(), round_id="r2"), now=NOW)
    assert code == 0 and decision2["arms"][0]["outcome"] == "launch_failure", (code, err)
    return "launch failure -> change_onboarding (failed run, and reached < started)"


def test_rule_delivery_failure_emits_candidate_and_builder_can_reject(tmp):
    # 40 eligible, 0 qualified, 10 unqualified attempts (ratio 0.25) -> delivery failure.
    arm = _arm_doc(tmp, "df", 40, 0, 10, "sell07-df")
    code, decision, candidate, err = decide_in(tmp, round_doc([arm], roles=_roles("accept", "confirmed")), now=NOW)
    assert code == 0, err
    assert decision["arms"][0]["outcome"] == "delivery_failure" and decision["arms"][0]["action"] == "candidate_for_25", decision["arms"][0]
    assert decision["decision"]["status"] == "decided" and candidate["schema"] == "harness.sell.feedback.candidate/v1", (decision["decision"], candidate)
    assert candidate["impact"] == 10 and candidate["repeat"] == 1 and candidate["synthetic"] is True, candidate
    # Builder rejects the engineering suggestion -> no candidate filed, no schedule change.
    code, decision2, candidate2, err = decide_in(tmp, round_doc([arm], roles=_roles("reject", "confirmed"), round_id="r2"), now=NOW)
    assert code == 0, err
    assert decision2["decision"]["status"] == "rejected_by_builder", decision2["decision"]
    assert candidate2["emitted"] is False, candidate2
    assert "no change" in decision2["decision"]["schedule_change"], decision2["decision"]["schedule_change"]
    # RSI disputes the evidence -> no candidate filed.
    code, decision3, candidate3, err = decide_in(tmp, round_doc([arm], roles=_roles("accept", "disputed"), round_id="r3"), now=NOW)
    assert code == 0, err
    assert decision3["decision"]["status"] == "disputed_by_rsi" and candidate3["emitted"] is False, (decision3["decision"], candidate3)
    assert "no change" in decision3["decision"]["schedule_change"], decision3["decision"]["schedule_change"]
    # Builder has not answered yet -> pending, no candidate filed.
    code, decision_p, candidate_p, err = decide_in(tmp, round_doc([arm], roles={"seller_judgment": "fixture"}, round_id="r3p"), now=NOW)
    assert code == 0, err
    assert decision_p["decision"]["status"] == "pending_roles" and candidate_p["emitted"] is False, (decision_p["decision"], candidate_p)
    assert "no change yet" in decision_p["decision"]["schedule_change"], decision_p["decision"]["schedule_change"]
    # Qualified > 0 but unqualified ratio >= 0.25 also fires (10 qualified, 6 unqualified, 40 eligible -> 0.15 no; 8/30=0.267 yes).
    arm2 = _arm_doc(tmp, "df2", 30, 8, 8, "sell07-df2")
    code, decision4, candidate4, err = decide_in(tmp, round_doc([arm2], roles=_roles(), round_id="r4"), now=NOW)
    assert code == 0 and decision4["arms"][0]["outcome"] == "delivery_failure" and candidate4["impact"] == 8, (code, err, decision4 and decision4["arms"][0]["outcome"])
    return "delivery failure -> candidate for #25; Builder reject and RSI dispute suppress it; ratio >= 0.25 fires too"


def test_rule_no_demand_and_weak_demand_pause_expansion(tmp):
    # 25 eligible, 0 qualified, 0 unqualified -> no demand evidence -> pause expansion.
    arm = _arm_doc(tmp, "nd", 25, 0, 0, "sell07-nd")
    code, decision, candidate, err = decide_in(tmp, round_doc([arm], roles=_roles()), now=NOW)
    assert code == 0, err
    a = decision["arms"][0]
    assert a["outcome"] == "no_demand_evidence" and a["action"] == "pause_expansion", a
    assert "pause" in decision["decision"]["schedule_change"].lower(), decision["decision"]["schedule_change"]
    assert candidate["emitted"] is False, candidate
    assert "distribution" in decision["decision"]["counterexample"], decision["decision"]["counterexample"]
    # 30 eligible, 3 qualified (0.10 < 0.30), no unqualified -> weak demand -> pause expansion.
    arm2 = _arm_doc(tmp, "wd", 30, 3, 0, "sell07-wd")
    code, decision2, _, err = decide_in(tmp, round_doc([arm2], roles=_roles(), round_id="r2"), now=NOW)
    assert code == 0, err
    assert decision2["arms"][0]["outcome"] == "weak_demand" and decision2["arms"][0]["action"] == "pause_expansion", decision2["arms"][0]
    assert "pause" in decision2["decision"]["schedule_change"].lower(), decision2["decision"]["schedule_change"]
    return "no demand evidence and weak demand -> pause_expansion"


def test_rule_demand_signal_and_insufficient_evidence(tmp):
    # 30 eligible, 10 qualified (0.33 >= 0.30), 1 unqualified (0.03) -> demand signal -> continue.
    arm = _arm_doc(tmp, "ds", 30, 10, 1, "sell07-ds")
    code, decision, _, err = decide_in(tmp, round_doc([arm], roles=_roles()), now=NOW)
    assert code == 0, err
    assert decision["arms"][0]["outcome"] == "demand_signal" and decision["arms"][0]["action"] == "continue_next_round", decision["arms"][0]
    # 12 eligible (< 20), 6 qualified -> insufficient evidence -> hold and re-measure, no schedule change.
    arm2 = _arm_doc(tmp, "ie", 12, 6, 0, "sell07-ie")
    code, decision2, _, err = decide_in(tmp, round_doc([arm2], roles=_roles(), round_id="r2"), now=NOW)
    assert code == 0, err
    assert decision2["arms"][0]["outcome"] == "insufficient_evidence" and decision2["arms"][0]["action"] == "hold_and_remeasure", decision2["arms"][0]
    assert "no change" in decision2["decision"]["schedule_change"], decision2["decision"]["schedule_change"]
    # Only immature cohorts (week 2026-12-14, as_of 2026-12-21) -> denominator 0 -> insufficient, never 0 %.
    paths = make_arm(tmp, "im", "sell07-im", 10, 4, 0, week="2026-12-14")
    arm3 = {"variant": "B-locate-the-wait", "campaign_version": "sell07-im", "events": paths["events"], "impressions": paths["impressions"], "signals": {}}
    code, decision3, _, err = decide_in(tmp, round_doc([arm3], roles=_roles(), round_id="r3"), now=NOW)
    assert code == 0, err
    m = decision3["arms"][0]["metric"]
    assert m["status"] == "no_eligible_sample" and m["denominator"] == 0 and m["rate"] is None and m["immature_users"] == 10, m
    assert decision3["arms"][0]["outcome"] == "insufficient_evidence", decision3["arms"][0]
    return "demand signal -> continue_next_round; small denominator and immature-only cohorts -> insufficient_evidence (rate null)"


def test_provenance_guards_and_round_validation(tmp):
    # Synthetic arm containing a non-synthetic source is refused.
    arm = _arm_doc(tmp, "syn", 30, 10, 0, "sell07-syn")
    events_path = os.path.join(tmp, arm["events"])
    records = [json.loads(line) for line in open(events_path, encoding="utf-8") if line.strip()]
    records[0]["source"] = "authorized import: csv 2026-12-01"
    write_jsonl(events_path, records)
    code, decision, _, err = decide_in(tmp, round_doc([arm], roles=_roles()), now=NOW)
    assert code == 1 and "synthetic round must contain only synthetic sources" in err, (code, err)
    # Authorized-import round containing synthetic sources is refused.
    arm2 = _arm_doc(tmp, "auth", 30, 10, 0, "sell07-auth")
    code, decision2, _, err = decide_in(tmp, round_doc([arm2], provenance="authorized_import", roles=_roles(), round_id="r2"), now=NOW)
    assert code == 1 and "must not contain synthetic sources" in err, (code, err)
    # An authorized-import round with real (non-synthetic) sources and paid evidence records the paid evidence.
    paths = make_arm(tmp, "real", "sell07-real", 30, 10, 0, source="authorized import: pilot ledger 2026-12-01", paid=2)
    arm3 = {"variant": "A-coordination-cost", "campaign_version": "sell07-real", "events": paths["events"], "impressions": paths["impressions"], "signals": {}}
    code, decision3, _, err = decide_in(tmp, round_doc([arm3], provenance="authorized_import", roles=_roles(), round_id="r3"), now=NOW)
    assert code == 0, err
    mv = decision3["market_validation"]
    assert mv["provenance"] == "authorized_import" and mv["paid_evidence_users"] == 2 and mv["purchase_claimed"] is True, mv
    # An authorized-import round whose source does not name an authorized import is refused.
    paths2 = make_arm(tmp, "noname", "sell07-noname", 30, 10, 0, source="csv export 2026-12-01")
    arm_na = {"variant": "A-coordination-cost", "campaign_version": "sell07-noname", "events": paths2["events"], "impressions": paths2["impressions"], "signals": {}}
    code, _, _, err = decide_in(tmp, round_doc([arm_na], provenance="authorized_import", roles=_roles(), round_id="r3n"), now=NOW)
    assert code == 1 and "must name an authorized import source" in err, (code, err)
    # Fixed design mismatch refused.
    arm4 = _arm_doc(tmp, "fix", 30, 10, 0, "sell07-fix")
    wrong = dict(FIXED); wrong["channel"] = "x"
    code, _, _, err = decide_in(tmp, round_doc([arm4], fixed=wrong, roles=_roles(), round_id="r4"), now=NOW)
    assert code == 1 and "round fixed.channel" in err, (code, err)
    # Unknown variant refused.
    arm5 = _arm_doc(tmp, "var", 30, 10, 0, "sell07-var")
    arm5["variant"] = "C-something-else"
    code, _, _, err = decide_in(tmp, round_doc([arm5], roles=_roles(), round_id="r5"), now=NOW)
    assert code == 1 and "not a frozen SELL-05 variant" in err, (code, err)
    return "provenance guards hold: synthetic/authorized_import never mix; paid evidence only counts in authorized_import; fixed design and variant validated"


def test_candidate_deterministic_and_two_arms(tmp):
    # Same input -> same candidate id; two arms, both delivery failures -> primary arm chosen by priority and both listed.
    a = _arm_doc(tmp, "twoa", 40, 0, 12, "sell07-twoa")
    b = _arm_doc(tmp, "twob", 40, 0, 15, "sell07-twob")
    b["variant"] = "B-locate-the-wait"
    rd = round_doc([a, b], roles=_roles(), round_id="two")
    code, d1, c1, err = decide_in(tmp, rd, now=NOW)
    assert code == 0, err
    code, d2, c2, err = decide_in(tmp, rd, now=NOW)
    assert code == 0, err
    assert c1["id"] == c2["id"] and c1["id"].startswith("Q-sell07-"), (c1["id"], c2["id"])
    assert d1["decision"]["outcome"] == "delivery_failure" and d1["decision"]["arm"] == "A-coordination-cost", d1["decision"]
    assert d1["decision"]["arms_with_this_outcome"] == ["A-coordination-cost", "B-locate-the-wait"], d1["decision"]
    assert d1["decision"]["schedule_change"] == d2["decision"]["schedule_change"], "deterministic schedule change"
    return "candidate id deterministic (%s); two failing arms: primary chosen by priority, both listed" % c1["id"]


# --- the next-round verdicts -------------------------------------------------------------------

def test_next_round_verdicts_keep_revert_insufficient(tmp):
    base_arm = _arm_doc(tmp, "base", 40, 12, 2, "sell07-base")
    code, decision, _, err = decide_in(tmp, round_doc([base_arm], roles=_roles(), round_id="base"), now=NOW)
    assert code == 0, err
    assert decision["arms"][0]["metric"]["rate"] == 0.3, decision["arms"][0]["metric"]
    baseline = os.path.join(tmp, "decision-base.json")

    def next_round(name, starts, qualified, unqualified, week="2026-12-14", as_of="2026-12-28T12:00:00Z", variant="A-coordination-cost"):
        paths = make_arm(tmp, name, "sell07-next-" + name, starts, qualified, unqualified, week=week)
        arm = {"variant": variant, "campaign_version": "sell07-next-" + name, "events": paths["events"],
               "impressions": paths["impressions"], "signals": {}}
        return remeasure_in(tmp, baseline, round_doc([arm], as_of=as_of, round_id="next-" + name, roles=_roles()))

    # 40 eligible, 18 qualified = 45.00% -> +15.00 pp >= 10 -> keep.
    code, doc, err = next_round("keep", 40, 18, 2)
    assert code == 0 and doc["verdict"] == "keep" and doc["arms"][0]["delta_pp"] == 15.0, (code, err, doc and doc.get("verdict"))
    # 40 eligible, 6 qualified = 15.00% -> -15.00 pp <= -10 -> revert.
    code, doc, err = next_round("revert", 40, 6, 2)
    assert code == 0 and doc["verdict"] == "revert" and doc["arms"][0]["delta_pp"] == -15.0, (code, err, doc and doc.get("verdict"))
    # 40 eligible, 14 qualified = 35.00% -> +5.00 pp < 10 -> insufficient.
    code, doc, err = next_round("small", 40, 14, 2)
    assert code == 0 and doc["verdict"] == "insufficient" and doc["arms"][0]["delta_pp"] == 5.0, (code, err, doc and doc.get("verdict"))
    # 15 eligible (< 20), 9 qualified = 60% -> insufficient (denominator below the minimum), delta null.
    code, doc, err = next_round("tiny", 15, 9, 0)
    assert code == 0 and doc["verdict"] == "insufficient" and doc["arms"][0]["delta_pp"] is None, (code, err, doc and doc.get("verdict"))
    # Only immature cohorts (week 2026-12-21, as_of 2026-12-28 -> eligible_at 2027-01-04) -> rate null -> insufficient.
    code, doc, err = next_round("immature", 30, 15, 0, week="2026-12-21")
    assert code == 0 and doc["verdict"] == "insufficient" and doc["arms"][0]["current"]["rate"] is None, (code, err, doc and doc.get("verdict"))
    # Same metric is recorded on every re-measurement.
    code, doc, err = next_round("metric", 40, 18, 2)
    assert doc["metric"] == decision["next_round"]["same_metric"] == "first_qualified_delivery_rate_within_7d", doc["metric"]
    return "next-round verdicts: +15 pp keep, -15 pp revert, +5 pp insufficient, small denominator insufficient, immature-only insufficient"


def test_remeasure_refuses_other_freeze_and_missing_baseline(tmp):
    base_arm = _arm_doc(tmp, "b2", 40, 12, 2, "sell07-b2")
    code, decision, _, err = decide_in(tmp, round_doc([base_arm], roles=_roles(), round_id="b2"), now=NOW)
    assert code == 0, err
    baseline = os.path.join(tmp, "decision-b2.json")
    # A baseline decided under a different freeze digest is refused.
    stale = read_json(baseline)
    stale["freeze"]["freeze_digest"] = "f" * 64
    stale_path = os.path.join(tmp, "decision-b2-stale.json")
    write_json(stale_path, stale)
    paths = make_arm(tmp, "n2", "sell07-n2", 40, 18, 2, week="2026-12-14")
    arm = {"variant": "A-coordination-cost", "campaign_version": "sell07-n2", "events": paths["events"], "impressions": paths["impressions"], "signals": {}}
    code, doc, err = remeasure_in(tmp, stale_path, round_doc([arm], as_of="2026-12-28T12:00:00Z", round_id="n2"))
    assert code == 1 and "freeze_digest" in err, (code, err)
    # An arm with no baseline arm is refused.
    arm2 = dict(arm); arm2["variant"] = "B-locate-the-wait"
    code, doc, err = remeasure_in(tmp, baseline, round_doc([arm2], as_of="2026-12-28T12:00:00Z", round_id="n3"))
    assert code == 1 and "no baseline arm" in err, (code, err)
    # A next round reusing the baseline campaign version is refused (the next round needs its own).
    arm3 = dict(arm); arm3["campaign_version"] = "sell07-b2"
    code, doc, err = remeasure_in(tmp, baseline, round_doc([arm3], as_of="2026-12-28T12:00:00Z", round_id="n4"))
    assert code == 1 and "reuses the baseline campaign_version" in err, (code, err)
    return "remeasure refuses a baseline under another freeze digest, an arm with no baseline and a reused baseline campaign version"


TESTS = [
    test_sample_regenerates_identically,
    test_freeze_check_holds_and_binds_hashes,
    test_freeze_check_catches_tampering,
    test_freeze_before_dry_run_is_enforced,
    test_harness_version_mismatch_is_a_recorded_deviation,
    test_dry_run_defaults_to_scratch_and_records_the_trial_version,
    test_dry_run_decision_and_candidate,
    test_dry_run_remeasure_keep,
    test_rule_understanding_gap_changes_the_message,
    test_rule_launch_failure_changes_onboarding,
    test_rule_delivery_failure_emits_candidate_and_builder_can_reject,
    test_rule_no_demand_and_weak_demand_pause_expansion,
    test_rule_demand_signal_and_insufficient_evidence,
    test_provenance_guards_and_round_validation,
    test_candidate_deterministic_and_two_arms,
    test_next_round_verdicts_keep_revert_insufficient,
    test_remeasure_refuses_other_freeze_and_missing_baseline,
]


def main():
    tmp = tempfile.mkdtemp(prefix="sell07-test-")
    passed = 0
    failed_cases = []
    try:
        for test in TESTS:
            case_tmp = os.path.join(tmp, test.__name__)
            os.makedirs(case_tmp, exist_ok=True)
            try:
                message = test(case_tmp)
                passed += 1
                print("ok - %s: %s" % (test.__name__, message))
            except AssertionError as error:
                failed_cases.append(test.__name__)
                print("not ok - %s: %s" % (test.__name__, error))
    finally:
        shutil.rmtree(tmp, ignore_errors=True)
    total = passed + len(failed_cases)
    print("feedback tests: %d/%d passed" % (passed, total))
    return 0 if not failed_cases else 1


if __name__ == "__main__":
    sys.exit(main())

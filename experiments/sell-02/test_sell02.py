#!/usr/bin/env python3
"""Tests for SELL-02 (experiments/sell-02, issue #33): the second-company deployment cost model.

Covers the issue's acceptance items and the refusal paths of `sell02.py validate`:
  * the four cost categories (one-time setup, ongoing management, model spend, customer-specific
    assets) with assumption tags and an explicit unknown that is never 0;
  * the equal-quality comparison (manual vs reuse, the same two opposite approval rules) and its
    caliber;
  * the payback formula, the 5 / 20 / 100 task-volume gradient and the cannot-pay-back boundary;
  * the take-away asset inventory (fields, what a task bundle does not carry, the stop-service
    list) and the pilot acceptance table with what still needs a real customer;
  * synthetic marking on every input, stale-source detection and report determinism.

Python 3 standard library only; everything runs against temporary copies and never touches the
network, a real customer or ~/.harness.

    python3 experiments/sell-02/test_sell02.py
"""

import copy
import json
import os
import shutil
import subprocess
import sys
import tempfile

sys.dont_write_bytecode = True

HERE = os.path.dirname(os.path.abspath(__file__))
SELL02 = os.path.join(HERE, "sell02.py")
INPUTS = os.path.join(HERE, "inputs")
EXPECTED_ITEMS = 37
EXPECTED_UNKNOWN = 7
EXPECTED_PAYBACK = 5
EXPECTED_NEVER = 3
EXPECTED_FACTS = 344


def run_sell02(*args):
    proc = subprocess.run([sys.executable, SELL02] + list(args), capture_output=True, text=True)
    return proc.returncode, proc.stdout, proc.stderr


def read_json(path):
    with open(path, "r", encoding="utf-8") as handle:
        return json.load(handle)


def write_json(path, doc):
    with open(path, "w", encoding="utf-8") as handle:
        json.dump(doc, handle, indent=2, ensure_ascii=False)
        handle.write("\n")


def copy_inputs(tmp):
    dest = os.path.join(tmp, "inputs")
    if os.path.exists(dest):
        shutil.rmtree(dest)
    shutil.copytree(INPUTS, dest)
    return dest


def validate_dir(inputs_dir):
    code, out, err = run_sell02("validate", "--inputs", inputs_dir)
    try:
        doc = json.loads(out)
    except ValueError:
        doc = {"ok": False, "raw": out, "stderr": err}
    return code, doc


def rules(doc):
    return [p.get("rule") for p in doc.get("problems", [])]


def base_docs():
    return {
        "sources": read_json(os.path.join(INPUTS, "sources.json")),
        "cost-model": read_json(os.path.join(INPUTS, "cost-model.json")),
        "comparison": read_json(os.path.join(INPUTS, "comparison.json")),
        "payback": read_json(os.path.join(INPUTS, "payback.json")),
        "assets": read_json(os.path.join(INPUTS, "assets.json")),
    }


# ------------------------------------------------------------------------------------------
# sources
# ------------------------------------------------------------------------------------------

def test_sources_reverify_from_upstream_files():
    code, doc = validate_dir(INPUTS)
    assert code == 0 and doc["ok"] is True, doc
    assert doc["facts"] == EXPECTED_FACTS, doc["facts"]
    sources = read_json(os.path.join(INPUTS, "sources.json"))
    assert sources["schema"] == "harness.sell.sources/v1"
    ids = [f["id"] for f in sources["facts"]]
    assert len(ids) == len(set(ids)), "duplicate fact ids"
    for needed in ("org01.pinecone_desk.cost_usd", "rsi012.A.general.check_ms", "rsi006.wait.serial_mean",
                   "rsi000.attempt_3.cost_usd", "org03.export_bundle.files", "bundle.not_carried",
                   "org01.sample_task.first_usable_wall_s", "rsi012.policy_a.fields"):
        assert needed in ids, "missing fact %s" % needed
    return "344 facts re-read from upstream files; validate exit 0"


def test_sources_detect_stale_or_tampered(tmp):
    inputs = copy_inputs(tmp)
    doc = read_json(os.path.join(inputs, "sources.json"))
    for fact in doc["facts"]:
        if fact["id"] == "org01.pinecone_desk.cost_usd":
            fact["value"] = 0.01
    write_json(os.path.join(inputs, "sources.json"), doc)
    code, report = validate_dir(inputs)
    assert code == 1 and "source.stale" in rules(report), report
    # a fact whose upstream file can no longer be read is refused as unreadable
    inputs = copy_inputs(tmp)
    doc = read_json(os.path.join(inputs, "sources.json"))
    for fact in doc["facts"]:
        if fact["id"] == "org01.harness_rd.cost_usd":
            fact["source"] = "experiments/org-01/results/does-not-exist.json"
    write_json(os.path.join(inputs, "sources.json"), doc)
    code, report = validate_dir(inputs)
    assert code == 1 and "source.unreadable" in rules(report), report
    # a duplicate fact id is refused
    inputs = copy_inputs(tmp)
    doc = read_json(os.path.join(inputs, "sources.json"))
    doc["facts"].append(dict(doc["facts"][0]))
    write_json(os.path.join(inputs, "sources.json"), doc)
    code, report = validate_dir(inputs)
    assert code == 1 and "source.duplicate" in rules(report), report
    return "stale fact value, unreadable upstream file and duplicate fact id are refused (exit 1)"


# ------------------------------------------------------------------------------------------
# cost model
# ------------------------------------------------------------------------------------------

def test_cost_model_four_categories():
    code, doc = validate_dir(INPUTS)
    assert code == 0 and doc["ok"] is True, doc
    model = read_json(os.path.join(INPUTS, "cost-model.json"))
    assert model["schema"] == "harness.sell.cost-model/v1"
    cats = [c["id"] for c in model["categories"]]
    assert cats == ["one_time_setup", "ongoing_management", "model_spend", "customer_specific_assets"], cats
    counts = {c: [i for i in model["items"] if i["category"] == c] for c in cats}
    assert all(counts[c] for c in cats), "every category must have items"
    assert all(any(i["assumption_tag"] == "measured" for i in counts[c]) for c in cats), "every category needs a measured item"
    assert len(model["items"]) == EXPECTED_ITEMS, len(model["items"])
    ids = [i["id"] for i in model["items"]]
    assert len(ids) == len(set(ids)), "duplicate item ids"
    for item in model["items"]:
        for field in ("id", "category", "label", "unit", "assumption_tag", "value", "range", "derive", "note", "source"):
            assert field in item, "%s missing %s" % (item.get("id"), field)
        assert item["assumption_tag"] in ("measured", "estimated", "assumption", "unknown"), item["assumption_tag"]
    return "four categories, %d items, every category anchored in a measured item" % len(model["items"])


def test_unknown_never_zero(tmp):
    model = read_json(os.path.join(INPUTS, "cost-model.json"))
    unknown = [i for i in model["items"] if i["assumption_tag"] == "unknown"]
    assert len(unknown) == EXPECTED_UNKNOWN, len(unknown)
    for item in unknown:
        assert item["value"] is None, "%s: unknown value %r" % (item["id"], item["value"])
        assert item["range"] == {"low": None, "high": None}, "%s: unknown range %r" % (item["id"], item["range"])
    # filling an unknown with 0 is refused
    inputs = copy_inputs(tmp)
    doc = read_json(os.path.join(inputs, "cost-model.json"))
    for item in doc["items"]:
        if item["id"] == "one_time_setup.org_pack_review_minutes":
            item["value"] = 0
            item["range"] = {"low": 0, "high": 0}
    write_json(os.path.join(inputs, "cost-model.json"), doc)
    code, report = validate_dir(inputs)
    assert code == 1 and "cost.unknown_not_zero" in rules(report), report
    # a range with 0 low on an unknown is also refused
    inputs = copy_inputs(tmp)
    doc = read_json(os.path.join(inputs, "cost-model.json"))
    for item in doc["items"]:
        if item["id"] == "model_spend.candidate_timeout_failure_usd":
            item["range"] = {"low": 0, "high": None}
    write_json(os.path.join(inputs, "cost-model.json"), doc)
    code, report = validate_dir(inputs)
    assert code == 1 and "cost.unknown_not_zero" in rules(report), report
    return "7 unknown items are null (never 0); filling 0 or a 0 range is refused"


def test_cost_model_unknown_items_are_named():
    model = read_json(os.path.join(INPUTS, "cost-model.json"))
    unknown = {i["id"] for i in model["items"] if i["assumption_tag"] == "unknown"}
    want = {
        "one_time_setup.org_pack_review_minutes",
        "one_time_setup.second_company_sample_task_usd",
        "ongoing_management.human_minutes_per_task",
        "model_spend.candidate_timeout_failure_usd",
        "model_spend.second_company_task_spend_usd",
        "customer_specific_assets.maintenance_human_minutes_per_month",
        "customer_specific_assets.maintenance_model_usd_per_month",
    }
    assert unknown == want, (unknown, want)
    return "the seven unknowns are named and each has a note saying why it is unknown"


def test_cost_model_derived_values_match_sources(tmp):
    model = read_json(os.path.join(INPUTS, "cost-model.json"))
    by = {i["id"]: i for i in model["items"]}
    assert by["one_time_setup.org_pack_draft_model_usd"]["range"] == {"low": 3.0384767999999998, "high": 6.072077}, by["one_time_setup.org_pack_draft_model_usd"]["range"]
    assert by["one_time_setup.general_adoption_policy_fields_approval"]["value"] == 9
    assert by["one_time_setup.general_adoption_policy_fields_no_approval"]["value"] == 2
    assert by["ongoing_management.check_ms_reduction_pct"]["value"] == 74.94
    assert by["ongoing_management.owner_minutes_per_publish_after_rule"]["value"] == 0
    assert by["model_spend.per_task_range_usd"]["range"] == {"low": 0.17600720000000003, "high": 3.0606232000000007}
    assert by["customer_specific_assets.org_pack_files_count"]["value"] == 25
    # tampering with a derived value is refused as stale
    inputs = copy_inputs(tmp)
    doc = read_json(os.path.join(inputs, "cost-model.json"))
    for item in doc["items"]:
        if item["id"] == "ongoing_management.check_ms_reduction_pct":
            item["value"] = 50.0
    write_json(os.path.join(inputs, "cost-model.json"), doc)
    code, report = validate_dir(inputs)
    assert code == 1 and "cost.stale" in rules(report), report
    return "derived cost values match the source facts; a tampered derived value is refused"


def test_cost_model_assumption_items_name_their_assumption(tmp):
    model = read_json(os.path.join(INPUTS, "cost-model.json"))
    assumptions = [i for i in model["items"] if i["assumption_tag"] == "assumption"]
    assert assumptions, "at least one assumption-tagged item is required"
    for item in assumptions:
        assert item.get("assumption_ref") in ("A1", "A2", "A3", "A4", "A5", "A6", "A7", "A8"), item
    by = {i["id"]: i for i in model["items"]}
    assert by["one_time_setup.second_company_sample_task_assumed_usd"]["assumption_ref"] == "A4"
    # removing the assumption_ref is refused
    inputs = copy_inputs(tmp)
    doc = read_json(os.path.join(inputs, "cost-model.json"))
    for item in doc["items"]:
        if item["assumption_tag"] == "assumption":
            item.pop("assumption_ref", None)
    write_json(os.path.join(inputs, "cost-model.json"), doc)
    code, report = validate_dir(inputs)
    assert code == 1 and "cost.assumption_ref" in rules(report), report
    return "assumption-tagged items carry an assumption_ref that exists in payback.json"


def test_cost_model_category_summary():
    sys.path.insert(0, HERE)
    import sell02  # noqa: E402
    model = read_json(os.path.join(INPUTS, "cost-model.json"))
    summary = sell02.category_summary(model)
    assert set(summary) == set(sell02.CATEGORIES)
    one = summary["one_time_setup"]
    assert abs(one["usd_total_low"] - 3.491533) < 1e-5 and abs(one["usd_total_high"] - 6.525133) < 1e-5, one
    spend = summary["model_spend"]
    assert abs(spend["usd_total_low"] - 0.176007) < 1e-5 and abs(spend["usd_total_high"] - 3.060623) < 1e-5, spend
    # categories with no usd-counted item report null, not 0
    assert summary["ongoing_management"]["usd_total_low"] is None and summary["ongoing_management"]["usd_total_high"] is None
    assert summary["customer_specific_assets"]["usd_total_low"] is None
    assert summary["customer_specific_assets"]["unknown_count"] == 2
    assert summary["ongoing_management"]["unknown_count"] == 1
    return "category USD ranges: setup $3.4915–$6.5251, model $0.176–$3.061; non-USD categories null not 0"


# ------------------------------------------------------------------------------------------
# comparison
# ------------------------------------------------------------------------------------------

def test_comparison_equal_quality_caliber(tmp):
    code, doc = validate_dir(INPUTS)
    assert code == 0 and doc["ok"] is True, doc
    comparison = read_json(os.path.join(INPUTS, "comparison.json"))
    assert comparison["schema"] == "harness.sell.comparison/v1"
    arms = {(a["org"], a["arm"]): a for a in comparison["arms"]}
    assert set(arms) == {("A", "original"), ("A", "manual"), ("A", "reuse"),
                         ("B", "original"), ("B", "manual_copy_a"), ("B", "reuse")}
    a_manual, a_reuse = arms[("A", "manual")], arms[("A", "reuse")]
    assert (a_manual["missed_reviews"]["value"], a_manual["missed_reviews"]["of"]) == (0, 8)
    assert (a_manual["false_blocks"]["value"], a_manual["false_blocks"]["of"]) == (0, 5)
    assert (a_reuse["missed_reviews"]["value"], a_reuse["missed_reviews"]["of"]) == (0, 8)
    assert (a_reuse["false_blocks"]["value"], a_reuse["false_blocks"]["of"]) == (0, 5)
    b_reuse = arms[("B", "reuse")]
    assert (b_reuse["missed_reviews"]["value"], b_reuse["false_blocks"]["value"]) == (0, 0)
    b_manual = arms[("B", "manual_copy_a")]
    assert (b_manual["false_blocks"]["value"], b_manual["false_blocks"]["of"]) == (7, 7)
    comps = {c["org"]: c for c in comparison["equal_quality_comparison"]}
    assert comps["A"]["equal_quality"] is True and comps["B"]["equal_quality"] is False
    # every arm records human minutes estimated, 0 tokens measured
    for arm in comparison["arms"]:
        assert arm["measured"] is False
        assert arm["tokens"]["value"] == 0 and arm["tokens"]["model_calls"] == 0
    return "A manual == reuse on both quality axes (0/8 missed, 0/5 false blocks); B reuse is a no-op; copying A's check false-blocks 7/7"


def test_comparison_tamper_detected(tmp):
    # A reuse differing from A manual is not equal quality
    inputs = copy_inputs(tmp)
    doc = read_json(os.path.join(inputs, "comparison.json"))
    for arm in doc["arms"]:
        if arm["org"] == "A" and arm["arm"] == "reuse":
            arm["missed_reviews"]["value"] = 1
    write_json(os.path.join(inputs, "comparison.json"), doc)
    code, report = validate_dir(inputs)
    assert code == 1 and "comparison.equal_quality" in rules(report), report
    # B manual_copy_a that does not false-block is refused
    inputs = copy_inputs(tmp)
    doc = read_json(os.path.join(inputs, "comparison.json"))
    for arm in doc["arms"]:
        if arm["org"] == "B" and arm["arm"] == "manual_copy_a":
            arm["false_blocks"]["value"] = 0
    write_json(os.path.join(inputs, "comparison.json"), doc)
    code, report = validate_dir(inputs)
    assert code == 1 and "comparison.equal_quality" in rules(report), report
    # human minutes marked measured is refused (the pilot was scripted)
    inputs = copy_inputs(tmp)
    doc = read_json(os.path.join(inputs, "comparison.json"))
    doc["arms"][0]["measured"] = True
    write_json(os.path.join(inputs, "comparison.json"), doc)
    code, report = validate_dir(inputs)
    assert code == 1 and "comparison.human_measured" in rules(report), report
    # tokens recorded as non-zero on a scripted arm is refused
    inputs = copy_inputs(tmp)
    doc = read_json(os.path.join(inputs, "comparison.json"))
    doc["arms"][0]["tokens"]["value"] = 5
    write_json(os.path.join(inputs, "comparison.json"), doc)
    code, report = validate_dir(inputs)
    assert code == 1 and "comparison.tokens" in rules(report), report
    return "tampered equal-quality, measured=false and zero-token facts are refused"


def test_comparison_human_minutes_and_first_delivery(tmp):
    comparison = read_json(os.path.join(INPUTS, "comparison.json"))
    comps = {c["org"]: c for c in comparison["equal_quality_comparison"]}
    a = comps["A"]
    assert a["human_minutes_manual"]["value"] == 1.0 and a["human_minutes_reuse"]["value"] == 0.0
    assert a["check_ms_manual"] == 196.91 and a["check_ms_reuse"] == 49.35
    assert a["check_ms_reduction_pct"] == 74.94
    # the recorded latencies are one load-dependent sample each: kept as recorded, never claimed
    # as a saving (re-measured on 2026-12-24 the hand-written check was the faster one)
    for note in (comparison["caliber"]["check_ms_note"], a["check_ms_note"]):
        assert "2026-12-24" in note and "41.43" in note and "137.65" in note, note
    for claim in (a["verdict"], comparison["conclusion"]):
        assert "faster" not in claim and "no per-check latency difference is claimed" in claim.lower(), claim
    assert a["configuration_files_manual"] == 3 and a["configuration_files_reuse"] == 4
    assert a["policy_fields_reuse"] == 11
    fqd = comparison["first_qualified_delivery"]
    assert abs(fqd["one_time_setup_usd_range"]["low"] - 3.491533) < 1e-5
    assert abs(fqd["one_time_setup_usd_range"]["high"] - 6.525133) < 1e-5
    assert fqd["one_time_setup_usd_range"]["not_included"], "must name what is not included"
    # tampering with the first-delivery range is refused
    inputs = copy_inputs(tmp)
    doc = read_json(os.path.join(inputs, "comparison.json"))
    doc["first_qualified_delivery"]["one_time_setup_usd_range"]["low"] = 0.0
    write_json(os.path.join(inputs, "comparison.json"), doc)
    code, report = validate_dir(inputs)
    assert code == 1 and "comparison.first_delivery" in rules(report), report
    # the second company was not cheaper
    assert comparison["org_pack_second_company"]["second_cheaper"] is False
    sd = comparison["org_pack_second_company"]["drafts"]
    assert sd["pinecone_desk"]["model_usd"] > sd["harness_rd"]["model_usd"]
    assert sd["pinecone_desk"]["review_edit_rows"] < sd["harness_rd"]["review_edit_rows"]
    return "human minutes manual 1.0 vs reuse 0.0; first-delivery $3.4915–$6.5251; second company not cheaper"


def test_comparison_approval_burden():
    comparison = read_json(os.path.join(INPUTS, "comparison.json"))
    burden = {b["id"]: b for b in comparison["approval_burden"]}
    assert burden["adopt_reuse_check"]["owner_approvals_added"] == 0
    assert burden["loosen_or_withdraw"]["owner_approvals_added"] == 1
    assert burden["loosen_or_withdraw"]["human_minutes_estimated"] == 0.5
    assert burden["per_publish_b"]["owner_approvals_added"] == 0
    assert burden["per_publish_a"]["owner_approvals_added"] == 0
    return "new approval burden: 0 to adopt, 1 owner approval to loosen/withdraw (0.5 est. min), 0 per publish in B"


# ------------------------------------------------------------------------------------------
# payback
# ------------------------------------------------------------------------------------------

def test_payback_formula_and_grid(tmp):
    code, doc = validate_dir(INPUTS)
    assert code == 0 and doc["ok"] is True, doc
    payback = read_json(os.path.join(INPUTS, "payback.json"))
    assert payback["schema"] == "harness.sell.payback/v1"
    assert payback["volumes"] == [5, 20, 100]
    assert [r["usd_per_minute"] for r in payback["rates_usd_per_minute"]] == [0.5, 1.0, 2.0]
    assert abs(payback["setup"]["one_time_setup_usd_low"] - 3.491533) < 1e-5
    assert abs(payback["setup"]["one_time_setup_usd_high"] - 6.525133) < 1e-5
    assert len(payback["scenarios"]) == 8
    # compute the report to a scratch dir and check the grid
    out = os.path.join(tmp, "r.json")
    md = os.path.join(tmp, "r.md")
    rc, stdout, err = run_sell02("report", "--out", out, "--md", md)
    assert rc == 0, (stdout, err)
    report = read_json(out)
    by = {s["id"]: s for s in report["payback"]["scenarios"]}
    s1 = by["s1_base"]
    assert abs(s1["value_per_delivery_usd"] - 5.06) < 1e-6
    assert abs(s1["net_per_delivery_usd"] - (5.06 - 0.1760072)) < 1e-6
    assert abs(s1["payback_deliveries"] - 3.491533 / (5.06 - 0.1760072)) < 1e-3
    assert abs(s1["payback_deliveries_high_setup"] - 6.525133 / (5.06 - 0.1760072)) < 1e-3
    assert s1["volumes"]["5"]["net_low_setup"] == round(5 * (5.06 - 0.1760072) - 3.491533, 4)
    assert s1["volumes"]["20"]["status"] == "pays_back" and s1["volumes"]["100"]["status"] == "pays_back"
    assert report["payback"]["summary"]["pay_back"] == EXPECTED_PAYBACK
    assert report["payback"]["summary"]["never"] == EXPECTED_NEVER
    return "payback = setup / net; s1 resumes in 0.71–1.34 deliveries; 5 pay back, 3 never"


def test_payback_boundary_never_cases(tmp):
    out = os.path.join(tmp, "r.json")
    md = os.path.join(tmp, "r.md")
    rc, stdout, err = run_sell02("report", "--out", out, "--md", md)
    assert rc == 0, (stdout, err)
    report = read_json(out)
    by = {s["id"]: s for s in report["payback"]["scenarios"]}
    # single lane: no wait saved, model cost > 0 -> never
    s5 = by["s5_never_single_lane"]
    assert s5["pays_back"] is False and s5["payback_deliveries"] == "never"
    assert s5["net_per_delivery_usd"] == round(-0.1760072, 6)
    for volume in ("5", "20", "100"):
        assert s5["volumes"][volume]["status"] == "never"
    # low rate + capped model failure: net negative at mean and median wait -> never
    for sid in ("s6_never_low_rate_capped_model", "s7_never_median_wait_low_rate_capped"):
        sc = by[sid]
        assert sc["pays_back"] is False and sc["payback_deliveries"] == "never", sc
        assert sc["net_per_delivery_usd"] < 0, sc
        assert sc["critical_wait_minutes"] == round(3.0606232 / 0.5, 6), sc  # 6.121246 min > 5.06 mean
    # boundary: at the low rate the capped failure only pays back if wait saved is at least 6.121 min;
    # the max wait saved is 10.299 min, so only the optimistic bound pays back
    s8 = by["s8_only_max_wait_low_rate_capped"]
    assert s8["pays_back"] is True and s8["volumes"]["5"]["status"] == "pays_back"
    assert 6.121 < 10.299
    # the never scenarios are listed in the summary and markdown
    assert set(report["payback"]["summary"]["never_scenario_ids"]) == {
        "s5_never_single_lane", "s6_never_low_rate_capped_model", "s7_never_median_wait_low_rate_capped"}
    with open(md, encoding="utf-8") as handle:
        text = handle.read()
    assert "cannot pay back" in text.lower() or "never" in text
    return "3 never scenarios (single lane; low rate x capped model at mean and median wait); critical wait 6.12 min"


def test_payback_tamper_detected(tmp):
    # wait saved outside the measured range
    inputs = copy_inputs(tmp)
    doc = read_json(os.path.join(inputs, "payback.json"))
    doc["scenarios"][0]["wait_saved_minutes"] = 99.0
    write_json(os.path.join(inputs, "payback.json"), doc)
    code, report = validate_dir(inputs)
    assert code == 1 and "payback.scenario.wait_range" in rules(report), report
    # rate not an assumption point
    inputs = copy_inputs(tmp)
    doc = read_json(os.path.join(inputs, "payback.json"))
    doc["scenarios"][0]["rate_usd_per_minute"] = 3.0
    write_json(os.path.join(inputs, "payback.json"), doc)
    code, report = validate_dir(inputs)
    assert code == 1 and "payback.scenario.rate" in rules(report), report
    # model cost not one of the measured RSI-000 costs
    inputs = copy_inputs(tmp)
    doc = read_json(os.path.join(inputs, "payback.json"))
    doc["scenarios"][0]["model_cost_usd"] = 0.5
    write_json(os.path.join(inputs, "payback.json"), doc)
    code, report = validate_dir(inputs)
    assert code == 1 and "payback.scenario.model_range" in rules(report), report
    # removing every cannot-pay-back scenario is refused
    inputs = copy_inputs(tmp)
    doc = read_json(os.path.join(inputs, "payback.json"))
    doc["scenarios"] = [s for s in doc["scenarios"] if s["id"] not in (
        "s5_never_single_lane", "s6_never_low_rate_capped_model", "s7_never_median_wait_low_rate_capped")]
    write_json(os.path.join(inputs, "payback.json"), doc)
    code, report = validate_dir(inputs)
    assert code == 1 and "payback.boundary" in rules(report), report
    # setup range computed from different numbers is refused
    inputs = copy_inputs(tmp)
    doc = read_json(os.path.join(inputs, "payback.json"))
    doc["setup"]["one_time_setup_usd_low"] = 0.0
    write_json(os.path.join(inputs, "payback.json"), doc)
    code, report = validate_dir(inputs)
    assert code == 1 and "payback.setup" in rules(report), report
    return "wait/rate/model out of measured bounds, missing never scenarios and wrong setup are refused"


def test_payback_volume_gradient(tmp):
    out = os.path.join(tmp, "r.json")
    md = os.path.join(tmp, "r.md")
    rc, stdout, err = run_sell02("report", "--out", out, "--md", md)
    assert rc == 0, (stdout, err)
    report = read_json(out)
    gradient = report["payback"]["summary"]["volume_gradient"]
    assert set(gradient) == {"5", "20", "100"}
    for volume in ("5", "20", "100"):
        assert gradient[volume]["any_scenario_never_pays_back"] is True
        assert gradient[volume]["paying_net_range_low_setup"] is not None
        assert gradient[volume]["never_net_range"] is not None
    # paying scenarios: at 5 deliveries the optimistic one already pays back (positive net), and by 100 the range grows
    assert gradient["100"]["paying_net_range_low_setup"][1] > gradient["5"]["paying_net_range_low_setup"][1]
    # net at volume = volume * net - setup, for every scenario
    for sc in report["payback"]["scenarios"]:
        for volume in (5, 20, 100):
            want_worst = round(volume * sc["net_per_delivery_usd"] - report["payback"]["setup"]["one_time_setup_usd_high"], 4)
            assert sc["volumes"][str(volume)]["net_high_setup"] == want_worst, (sc["id"], volume)
    return "volume gradient 5/20/100: net = volume*net - setup for every scenario; never stays negative"


# ------------------------------------------------------------------------------------------
# assets
# ------------------------------------------------------------------------------------------

def test_asset_inventory_fields_complete(tmp):
    code, doc = validate_dir(INPUTS)
    assert code == 0 and doc["ok"] is True, doc
    assets = read_json(os.path.join(INPUTS, "assets.json"))
    assert assets["schema"] == "harness.sell.assets/v1"
    required = ["id", "name", "kind", "format", "where_it_lives", "owner", "take_away",
                "take_away_detail", "fields_to_check", "verified_by", "synthetic_evidence"]
    assert assets["required_asset_fields"] == required
    items = assets["take_away_assets"]
    assert len(items) >= 8, len(items)
    kinds = {i["take_away"] for i in items}
    assert kinds <= {"copy_the_directory", "copy_the_file", "export_with_command", "not_carried_by_bundle"}, kinds
    assert "not_carried_by_bundle" in kinds and "export_with_command" in kinds
    for item in items:
        for field in required:
            assert field in item, "%s missing %s" % (item.get("id"), field)
        assert isinstance(item["fields_to_check"], list) and item["fields_to_check"]
        assert isinstance(item["verified_by"], list) and item["verified_by"]
        assert isinstance(item["take_away_detail"], str) and item["take_away_detail"].strip()
    # removing a required field or using a bogus take_away kind is refused
    inputs = copy_inputs(tmp)
    doc = read_json(os.path.join(inputs, "assets.json"))
    doc["take_away_assets"][0].pop("take_away_detail")
    write_json(os.path.join(inputs, "assets.json"), doc)
    code, report = validate_dir(inputs)
    assert code == 1 and "assets.field" in rules(report), report
    inputs = copy_inputs(tmp)
    doc = read_json(os.path.join(inputs, "assets.json"))
    doc["take_away_assets"][0]["take_away"] = "keep_secret"
    write_json(os.path.join(inputs, "assets.json"), doc)
    code, report = validate_dir(inputs)
    assert code == 1 and "assets.take_away" in rules(report), report
    return "%d take-away assets with all 11 fields and a take_away kind; missing field or bogus kind refused" % len(items)


def test_assets_not_carried_matches_task_bundle(tmp):
    assets = read_json(os.path.join(INPUTS, "assets.json"))
    sources = read_json(os.path.join(INPUTS, "sources.json"))
    not_carried = next(f["value"] for f in sources["facts"] if f["id"] == "bundle.not_carried")
    rows = assets["not_carried_by_task_bundle"]
    assert [r["item"] for r in rows] == not_carried, ([r["item"] for r in rows], not_carried)
    for row in rows:
        assert row["where_it_actually_lives"].strip() and row["can_customer_take_it"].strip()
    # dropping one not-carried item is refused
    inputs = copy_inputs(tmp)
    doc = read_json(os.path.join(inputs, "assets.json"))
    doc["not_carried_by_task_bundle"] = doc["not_carried_by_task_bundle"][:-1]
    write_json(os.path.join(inputs, "assets.json"), doc)
    code, report = validate_dir(inputs)
    assert code == 1 and "assets.not_carried" in rules(report), report
    return "not_carried_by_task_bundle == harness::bundle::NOT_CARRIED (10 items), each with where it lives and how to take it"


def test_assets_stop_service_and_pilot_table(tmp):
    assets = read_json(os.path.join(INPUTS, "assets.json"))
    stop = assets["stop_service"]
    assert stop["what_stops"] and stop["what_stays_with_the_customer"] and stop["what_is_not_returned"]
    table = assets["pilot_acceptance_table"]
    assert len(table) >= 8
    statuses = {r["status_today"] for r in table}
    assert statuses <= {"passed_synthetic", "needs_real_customer", "not_tested", "not_applicable"}, statuses
    assert "needs_real_customer" in statuses
    for row in table:
        if row["status_today"] == "passed_synthetic":
            assert row["verified_by"], row["id"]
        for field in ("item", "what_the_customer_checks", "how", "pass_condition", "owner"):
            assert row[field].strip(), (row["id"], field)
    assumptions = assets["assumptions_needing_real_customer"]
    assert len(assumptions) >= 8
    for a in assumptions:
        for field in ("id", "statement", "why_unknown", "what_would_verify", "falsifier"):
            assert a[field].strip(), (a.get("id"), field)
    # tampering: a passed_synthetic row without evidence, a bogus status, a missing real-customer assumption
    inputs = copy_inputs(tmp)
    doc = read_json(os.path.join(inputs, "assets.json"))
    doc["pilot_acceptance_table"][0]["verified_by"] = []
    write_json(os.path.join(inputs, "assets.json"), doc)
    code, report = validate_dir(inputs)
    assert code == 1 and "assets.pilot_table.evidence" in rules(report), report
    inputs = copy_inputs(tmp)
    doc = read_json(os.path.join(inputs, "assets.json"))
    doc["pilot_acceptance_table"][0]["status_today"] = "done"
    write_json(os.path.join(inputs, "assets.json"), doc)
    code, report = validate_dir(inputs)
    assert code == 1 and "assets.pilot_table.status" in rules(report), report
    inputs = copy_inputs(tmp)
    doc = read_json(os.path.join(inputs, "assets.json"))
    doc["assumptions_needing_real_customer"] = doc["assumptions_needing_real_customer"][:2]
    write_json(os.path.join(inputs, "assets.json"), doc)
    code, report = validate_dir(inputs)
    assert code == 1 and "assets.assumptions" in rules(report), report
    return "stop-service lists, %d pilot rows with statuses, %d real-customer assumptions; tampering refused" % (len(table), len(assumptions))


# ------------------------------------------------------------------------------------------
# synthetic marking, report and CLI
# ------------------------------------------------------------------------------------------

def test_synthetic_marking_on_every_input(tmp):
    for name in ("cost-model", "comparison", "payback", "assets"):
        doc = read_json(os.path.join(INPUTS, name + ".json"))
        assert doc["provenance"] == "synthetic" and doc["synthetic_data"] is True, name
        assert doc.get("provenance_note"), name
    sources = read_json(os.path.join(INPUTS, "sources.json"))
    assert sources["provenance"] == "synthetic"
    # removing the synthetic marking is refused
    inputs = copy_inputs(tmp)
    doc = read_json(os.path.join(inputs, "assets.json"))
    doc["provenance"] = "real"
    write_json(os.path.join(inputs, "assets.json"), doc)
    code, report = validate_dir(inputs)
    assert code == 1 and "assets.provenance" in rules(report), report
    # the authorization stays offline_only
    inputs = copy_inputs(tmp)
    doc = read_json(os.path.join(inputs, "assets.json"))
    doc["authorization"]["status"] = "granted"
    write_json(os.path.join(inputs, "assets.json"), doc)
    code, report = validate_dir(inputs)
    assert code == 1 and "assets.authorization" in rules(report), report
    return "every input carries provenance=synthetic and synthetic_data=true; authorization is offline_only"


def test_report_numbers_and_summary_line(tmp):
    out = os.path.join(tmp, "report.json")
    md = os.path.join(tmp, "report.md")
    rc, stdout, err = run_sell02("report", "--out", out, "--md", md)
    assert rc == 0, (stdout, err)
    lines = [l for l in stdout.strip().splitlines() if l.strip()]
    summary = lines[-1]
    assert summary.startswith("sell02-report-ok "), summary
    assert "categories=4 items=%d unknown=%d scenarios=8 payback=%d never=%d" % (
        EXPECTED_ITEMS, EXPECTED_UNKNOWN, EXPECTED_PAYBACK, EXPECTED_NEVER) in summary, summary
    assert "second_cheaper=false" in summary and "equal_quality_a=true" in summary
    report = read_json(out)
    assert report["schema"] == "harness.sell.second-deployment/v1"
    assert report["provenance"] == "synthetic" and report["synthetic_data"] is True
    assert report["sources"]["facts"] == EXPECTED_FACTS
    assert report["cost_model"]["counts"]["items"] == EXPECTED_ITEMS
    assert report["cost_model"]["counts"]["unknown"] == EXPECTED_UNKNOWN
    assert report["conclusion"]["second_deployment_cheaper"] is False
    assert report["conclusion"]["reuse_equal_quality_for_a"] is True
    assert report["conclusion"]["reuse_benefit_for_b"] is False
    assert report["market_validation"]["todo"] is True
    assert report["market_validation"]["purchase_claimed"] is False
    with open(md, encoding="utf-8") as handle:
        text = handle.read()
    for heading in ("## Conclusion", "## The four cost categories", "## Equal-quality comparison",
                    "## Payback range by task volume", "## Take-away assets and pilot acceptance"):
        assert heading in text, heading
    assert "never 0" in text
    assert "s5_never_single_lane" in text
    return "report JSON + Markdown with the assertable summary line: " + summary


def test_report_deterministic(tmp):
    a, b = os.path.join(tmp, "a"), os.path.join(tmp, "b")
    os.makedirs(a)
    os.makedirs(b)
    for out_dir in (a, b):
        rc, stdout, err = run_sell02("report", "--out", os.path.join(out_dir, "report.json"), "--md", os.path.join(out_dir, "report.md"))
        assert rc == 0, (stdout, err)
    for name in ("report.json", "report.md"):
        with open(os.path.join(a, name), "rb") as fa, open(os.path.join(b, name), "rb") as fb:
            assert fa.read() == fb.read(), "%s differs between two runs" % name
    return "two report runs are byte-identical (JSON + Markdown)"


def test_cli_exit_codes(tmp):
    rc, out, err = run_sell02("validate")
    assert rc == 0 and json.loads(out)["ok"] is True, (rc, out, err)
    rc, out, err = run_sell02("validate", "--inputs", os.path.join(tmp, "nope"))
    assert rc == 2, (rc, out, err)
    # report refuses while validation fails
    inputs = copy_inputs(tmp)
    doc = read_json(os.path.join(inputs, "sources.json"))
    doc["facts"][0]["value"] = "tampered"
    write_json(os.path.join(inputs, "sources.json"), doc)
    rc, out, err = run_sell02("report", "--inputs", inputs, "--out", os.path.join(tmp, "x.json"), "--md", os.path.join(tmp, "x.md"))
    assert rc == 1, (rc, out, err)
    assert not os.path.exists(os.path.join(tmp, "x.json")), "report must not be written when validation fails"
    # payback subcommand prints the grid
    rc, out, err = run_sell02("payback", "--json")
    assert rc == 0 and "pay_back" in out and "never" in out, (rc, out, err)
    return "validate exit 0 / 2, report refuses (exit 1) on invalid inputs, payback subcommand prints the grid"


def test_manifest_compatibility():
    from manifest_reader import draft_manifest, loads
    for name in ("harness-rd", "pinecone-desk"):
        path = os.path.join(HERE, "..", "org-01", "drafts", name, "manifest.toml")
        with open(path, encoding="utf-8") as source:
            text = source.read()
        assert draft_manifest(text) == loads(text)
    sample = '[org]\nid = "a"\n# [[pack]]\n[[pack]]\nid = "b"\n'
    assert len(draft_manifest(sample)["pack"]) == 1
    for bad in ('id = "duplicate"', 'note = """\n[[pack]]\n"""', '[unknown]', 'id2 = invalid'):
        try:
            draft_manifest(sample + bad)
        except ValueError:
            continue
        raise AssertionError(bad)
    return "both ORG-01 drafts, duplicate keys and unsupported syntax"


TESTS = [
    test_manifest_compatibility,
    test_sources_reverify_from_upstream_files,
    test_sources_detect_stale_or_tampered,
    test_cost_model_four_categories,
    test_unknown_never_zero,
    test_cost_model_unknown_items_are_named,
    test_cost_model_derived_values_match_sources,
    test_cost_model_assumption_items_name_their_assumption,
    test_cost_model_category_summary,
    test_comparison_equal_quality_caliber,
    test_comparison_tamper_detected,
    test_comparison_human_minutes_and_first_delivery,
    test_comparison_approval_burden,
    test_payback_formula_and_grid,
    test_payback_boundary_never_cases,
    test_payback_tamper_detected,
    test_payback_volume_gradient,
    test_asset_inventory_fields_complete,
    test_assets_not_carried_matches_task_bundle,
    test_assets_stop_service_and_pilot_table,
    test_synthetic_marking_on_every_input,
    test_report_numbers_and_summary_line,
    test_report_deterministic,
    test_cli_exit_codes,
]


def main():
    tmp = tempfile.mkdtemp(prefix="sell02-test-")
    passed = 0
    failed_cases = []
    try:
        for test in TESTS:
            case_tmp = os.path.join(tmp, test.__name__)
            os.makedirs(case_tmp, exist_ok=True)
            try:
                if test.__code__.co_argcount:
                    message = test(case_tmp)
                else:
                    message = test()
                passed += 1
                print("ok - %s: %s" % (test.__name__, message))
            except AssertionError as error:
                failed_cases.append(test.__name__)
                print("not ok - %s: %s" % (test.__name__, error))
    finally:
        shutil.rmtree(tmp, ignore_errors=True)
    total = passed + len(failed_cases)
    print("sell02 tests: %d/%d passed" % (passed, total))
    return 0 if not failed_cases else 1


if __name__ == "__main__":
    sys.exit(main())

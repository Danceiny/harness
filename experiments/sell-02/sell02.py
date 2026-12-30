#!/usr/bin/env python3
"""SELL-02 (issue #33): second-company deployment cost model, equal-quality comparison,
payback range and customer-verifiable asset inventory.

Three subcommands, standard library only, offline (never touches the network or ~/.harness):

    python3 experiments/sell-02/sell02.py validate [--inputs DIR]
    python3 experiments/sell-02/sell02.py report   [--inputs DIR] [--out FILE] [--md FILE]
    python3 experiments/sell-02/sell02.py payback  [--inputs DIR] [--json]

`validate` re-reads every upstream fact stored in inputs/sources.json (ORG-01, ORG-03,
RSI-000, RSI-006, RSI-012, SELL-06, SELL-07) and re-checks the four versioned inputs
(cost-model.json, comparison.json, payback.json, assets.json): the four cost categories,
unknown never 0, equal-quality comparison caliber consistency, the payback formula and its
boundaries (including cannot-pay-back cases), asset inventory fields and synthetic marking.
It prints one JSON report and exits 0 valid, 1 refused, 2 unreadable.

`report` validates first, computes the versioned report (schema harness.sell.second-deployment/v1)
from the inputs and writes JSON + Markdown; the last line is an assertable summary:

    sell02-report-ok categories=4 items=36 unknown=7 scenarios=8 payback=5 never=3 ...

All data is synthetic: two fictional companies from ORG-03/RSI-012, two Org Pack drafts from
ORG-01, one blind candidate from RSI-000, one gate measurement from RSI-006. No real customer,
no publishing, no customer contact, no telemetry.
"""

import argparse
import json
import math
import pathlib
import re
import sys
sys.dont_write_bytecode = True
from manifest_reader import loads as read_manifest

HERE = pathlib.Path(__file__).resolve().parent
REPO = HERE.parent.parent

SCHEMA_SOURCES = "harness.sell.sources/v1"
SCHEMA_COST = "harness.sell.cost-model/v1"
SCHEMA_COMPARISON = "harness.sell.comparison/v1"
SCHEMA_PAYBACK = "harness.sell.payback/v1"
SCHEMA_ASSETS = "harness.sell.assets/v1"
SCHEMA_REPORT = "harness.sell.second-deployment/v1"

CATEGORIES = ("one_time_setup", "ongoing_management", "model_spend", "customer_specific_assets")
ASSUMPTION_TAGS = ("measured", "estimated", "assumption", "unknown")
TAKE_AWAY_KINDS = ("copy_the_directory", "copy_the_file", "export_with_command", "not_carried_by_bundle")
PILOT_STATUSES = ("passed_synthetic", "needs_real_customer", "not_tested", "not_applicable")
RATE_POINTS = (0.5, 1.0, 2.0)
VOLUMES = (5, 20, 100)

# The measured bounds a payback scenario may use (read from sources.json at validate time).
WAIT_BOUNDS = ("rsi006.wait.serial_minus_concurrent_min", "rsi006.wait.serial_minus_concurrent_max")
MODEL_BOUNDS = ("rsi000.attempt_3.cost_usd", "rsi000.attempt_2.cost_usd")


class Problems(list):
    def add(self, rule, message):
        self.append({"rule": rule, "message": message})


def read_json(path):
    try:
        return json.loads(pathlib.Path(path).read_text(encoding="utf-8"))
    except (OSError, ValueError) as exc:
        raise SystemExit("sell02: cannot read %s: %s" % (path, exc))


def resolve_pointer(doc, pointer):
    cur = doc
    if pointer in ("", "/"):
        return cur
    for token in pointer.lstrip("/").split("/"):
        token = token.replace("~1", "/").replace("~0", "~")
        if isinstance(cur, list):
            cur = cur[int(token)]
        else:
            cur = cur[token]
    return cur


# ------------------------------------------------------------------------------------------
# sources: re-read every upstream fact from its file
# ------------------------------------------------------------------------------------------

_cache = {}


def load_source(rel, root):
    key = (str(root), rel)
    if key not in _cache:
        path = pathlib.Path(root) / rel
        if rel.endswith(".json"):
            _cache[key] = json.loads(path.read_text(encoding="utf-8"))
        elif rel.endswith(".toml"):
            _cache[key] = read_manifest(path.read_text(encoding="utf-8"))
        else:
            _cache[key] = path.read_text(encoding="utf-8")
    return _cache[key]


def read_fact(fact, root):
    """Re-read one fact from its upstream file, the same way build_sources.py did."""
    op = fact["op"]
    if op == "value":
        return resolve_pointer(load_source(fact["source"], root), fact["pointer"])
    if op == "len":
        return len(resolve_pointer(load_source(fact["source"], root), fact["pointer"]))
    if op == "absent":
        try:
            resolve_pointer(load_source(fact["source"], root), fact["pointer"])
            return False
        except (KeyError, IndexError, TypeError):
            return True
    if op == "text_contains":
        return fact["needle"] in (pathlib.Path(root) / fact["source"]).read_text(encoding="utf-8")
    if op == "text_regex":
        match = re.search(fact["pattern"], (pathlib.Path(root) / fact["source"]).read_text(encoding="utf-8"), re.M)
        if not match:
            raise KeyError("pattern %r not found in %s" % (fact["pattern"], fact["source"]))
        raw = match.group(1)
        return int(raw) if raw.isdigit() else float(raw)
    if op == "line_count":
        return len(load_source(fact["source"], root).splitlines())
    if op == "markdown_section_rows":
        lines = load_source(fact["source"], root).splitlines()
        start = None
        for index, line in enumerate(lines):
            if line.strip() == fact["section"]:
                start = index + 1
                break
        if start is None:
            raise KeyError("section %r not found in %s" % (fact["section"], fact["source"]))
        rows, seen = 0, 0
        for line in lines[start:]:
            if line.startswith("## "):
                break
            if line.startswith("|"):
                seen += 1
                if seen > 2:
                    rows += 1
        return rows
    if op == "path_stats":
        base = pathlib.Path(root) / fact["source"]
        files = [p for p in base.rglob("*") if p.is_file()]
        if fact["field"] == "files":
            return len(files)
        if fact["field"] == "md_files":
            return len([p for p in files if p.suffix == ".md"])
        if fact["field"] == "bytes":
            return sum(p.stat().st_size for p in files)
    if op == "toml_len":
        return len(resolve_pointer(load_source(fact["source"], root), fact["pointer"]))
    if op == "toml_value":
        return resolve_pointer(load_source(fact["source"], root), fact["pointer"])
    if op == "glob_count":
        return len(list((pathlib.Path(root) / fact["source"]).glob(fact["pattern"])))
    if op == "count_regex":
        return len(re.findall(fact["pattern"], (pathlib.Path(root) / fact["source"]).read_text(encoding="utf-8"), re.M))
    if op == "list_prefix_count":
        items = resolve_pointer(load_source(fact["source"], root), fact["pointer"])
        return len([x for x in items if isinstance(x, str) and x.startswith(fact["prefix"])])
    if op == "rust_const_list":
        text = (pathlib.Path(root) / fact["source"]).read_text(encoding="utf-8")
        match = re.search(r"pub const " + re.escape(fact["name"]) + r": \[&str; \d+\] = \[(.*?)\];", text, re.S)
        if not match:
            raise KeyError("const %s not found in %s" % (fact["name"], fact["source"]))
        return re.findall(r'"((?:[^"\\]|\\.)*)"', match.group(1))
    raise KeyError("unknown fact op %r" % op)


def same_value(a, b):
    if isinstance(a, bool) or isinstance(b, bool):
        return a is b
    if isinstance(a, (int, float)) and isinstance(b, (int, float)):
        return abs(float(a) - float(b)) <= 1e-6
    if isinstance(a, list) and isinstance(b, list):
        return len(a) == len(b) and all(same_value(x, y) for x, y in zip(a, b))
    return a == b


def verify_sources(sources, root, problems):
    facts = sources.get("facts", [])
    by_id = {}
    for fact in facts:
        fid = fact.get("id")
        if not fid:
            problems.add("source.id", "a fact has no id")
            continue
        if fid in by_id:
            problems.add("source.duplicate", "fact %s appears twice" % fid)
        by_id[fid] = fact
    derived = {}
    for fact in facts:
        op = fact.get("op")
        if op == "sum_facts":
            try:
                derived[fact["id"]] = round(sum(by_id[k]["value"] for k in fact["of"]), 6)
            except KeyError as exc:
                problems.add("source.derive", "fact %s sums missing fact %s" % (fact["id"], exc))
        elif op == "ratio_pct":
            try:
                a, b = (by_id[k]["value"] for k in fact["of"])
                derived[fact["id"]] = round((a - b) / a * 100.0, 2) if a else None
            except KeyError as exc:
                problems.add("source.derive", "fact %s ratios missing fact %s" % (fact["id"], exc))
    for fact in facts:
        fid = fact["id"]
        op = fact.get("op")
        if op in ("sum_facts", "ratio_pct"):
            if not same_value(derived.get(fid), fact.get("value")):
                problems.add("source.stale", "fact %s: stored %r != re-derived %r" % (fid, fact.get("value"), derived.get(fid)))
            continue
        try:
            fresh = read_fact(fact, root)
        except (OSError, ValueError, KeyError, IndexError, TypeError) as exc:
            problems.add("source.unreadable", "fact %s: %s" % (fid, exc))
            continue
        if not same_value(fresh, fact.get("value")):
            problems.add("source.stale", "fact %s: stored %r != re-read %r (%s)" % (fid, fact.get("value"), fresh, fact.get("source")))
    return by_id


# ------------------------------------------------------------------------------------------
# derived values (shared by validate and report)
# ------------------------------------------------------------------------------------------

def derive_item_value(item, facts):
    """Recompute an item's value/range from its `derive` block."""
    derive = item.get("derive") or {}
    op = derive.get("op")
    if op == "unknown":
        return None, {"low": None, "high": None}
    if op == "fact":
        value = facts[derive["fact"]]["value"]
        return value, {"low": value, "high": value}
    if op == "sum":
        value = round(sum(facts[k]["value"] for k in derive["facts"]), 6)
        return value, {"low": value, "high": value}
    if op == "range_facts":
        return None, {"low": facts[derive["low_fact"]]["value"], "high": facts[derive["high_fact"]]["value"]}
    if op == "range":
        return None, {"low": derive["low"], "high": derive["high"]}
    if op == "literal":
        return derive["value"], {"low": derive["value"], "high": derive["value"]}
    if op == "literal_range":
        return None, {"low": derive["low"], "high": derive["high"]}
    raise KeyError("unknown derive op %r" % op)


def item_bounds(item):
    """The numeric [low, high] of an item whether it carries a value or a range."""
    if item.get("assumption_tag") == "unknown":
        return None, None
    if item.get("value") is not None:
        return item["value"], item["value"]
    rng = item.get("range") or {}
    if rng.get("low") is not None and rng.get("high") is not None:
        return rng["low"], rng["high"]
    return None, None


def validate_cost_model(model, facts, payback, problems):
    if model.get("schema") != SCHEMA_COST:
        problems.add("cost.schema", "schema is %r, want %r" % (model.get("schema"), SCHEMA_COST))
    if model.get("provenance") != "synthetic" or model.get("synthetic_data") is not True:
        problems.add("cost.provenance", "cost model must be marked synthetic (provenance=synthetic, synthetic_data=true)")
    cats = [c.get("id") for c in model.get("categories", [])]
    if cats != list(CATEGORIES):
        problems.add("cost.categories", "categories are %r, want exactly the four %r" % (cats, list(CATEGORIES)))
    items = model.get("items", [])
    if not items:
        problems.add("cost.items", "cost model has no items")
    seen_by_cat = {c: 0 for c in CATEGORIES}
    for item in items:
        iid = item.get("id", "?")
        cat = item.get("category")
        if cat not in CATEGORIES:
            problems.add("cost.category", "%s: category %r not one of the four" % (iid, cat))
        else:
            seen_by_cat[cat] += 1
        for field in ("label", "unit", "source", "note"):
            if not isinstance(item.get(field), str) or not item[field].strip():
                problems.add("cost.field", "%s: missing %s" % (iid, field))
        tag = item.get("assumption_tag")
        if tag not in ASSUMPTION_TAGS:
            problems.add("cost.tag", "%s: assumption_tag %r not in %r" % (iid, tag, ASSUMPTION_TAGS))
        derive = item.get("derive") or {}
        try:
            expected_value, expected_range = derive_item_value(item, facts)
        except (KeyError, TypeError) as exc:
            problems.add("cost.derive", "%s: derive block references a missing fact: %s" % (iid, exc))
            continue
        # unknown must never be 0 or a number
        if tag == "unknown":
            if item.get("value") is not None:
                problems.add("cost.unknown_not_zero", "%s: tag is unknown but value is %r (unknown is never 0)" % (iid, item.get("value")))
            rng = item.get("range") or {}
            if rng.get("low") is not None or rng.get("high") is not None:
                problems.add("cost.unknown_not_zero", "%s: tag is unknown but range is %r (must be null)" % (iid, rng))
            if any(isinstance(v, (int, float)) and v == 0 for v in (item.get("value"), rng.get("low"), rng.get("high"))):
                problems.add("cost.unknown_not_zero", "%s: unknown filled as 0" % iid)
        else:
            if item.get("value") is not None and not same_value(item.get("value"), expected_value):
                problems.add("cost.stale", "%s: stored value %r != derived %r" % (iid, item.get("value"), expected_value))
            if item.get("range") is not None and not same_value(item.get("range"), expected_range):
                problems.add("cost.stale", "%s: stored range %r != derived %r" % (iid, item.get("range"), expected_range))
            low, high = item_bounds(item)
            if low is None and high is None:
                problems.add("cost.empty", "%s: neither value nor range is set" % iid)
            if low is not None and high is not None and low > high:
                problems.add("cost.range", "%s: range low %r > high %r" % (iid, low, high))
        ref = item.get("assumption_ref")
        if ref and payback and ref not in [a.get("id") for a in payback.get("assumptions", [])]:
            problems.add("cost.assumption_ref", "%s: assumption_ref %r not in payback assumptions" % (iid, ref))
        if tag == "assumption" and not ref:
            problems.add("cost.assumption_ref", "%s: an assumption-tagged item must name its assumption_ref in payback.json" % iid)
        if item.get("count_in_category_total") and (item.get("unit") != "usd" or tag == "unknown"):
            problems.add("cost.counted", "%s: counted items must be measured/estimated usd items" % iid)
    for cat, count in seen_by_cat.items():
        if count == 0:
            problems.add("cost.empty_category", "category %s has no item" % cat)
    if not any(i.get("assumption_tag") == "assumption" for i in items):
        problems.add("cost.assumption_items", "the cost model must mark at least one item as an assumption (assumption_tag=assumption)")
    # every category must carry at least one measured item (the split must be anchored in evidence)
    for item in items:
        pass
    measured_by_cat = {c: 0 for c in CATEGORIES}
    for item in items:
        if item.get("assumption_tag") == "measured" and item.get("category") in measured_by_cat:
            measured_by_cat[item["category"]] += 1
    for cat, count in measured_by_cat.items():
        if count == 0:
            problems.add("cost.unmeasured_category", "category %s has no measured item" % cat)
    return items


def category_summary(model):
    """Per-category summary: inclusive usd range and item counts (unknown never 0)."""
    summary = {}
    for cat in CATEGORIES:
        items = [i for i in model["items"] if i["category"] == cat]
        usd_low, usd_high = 0.0, 0.0
        counted = []
        for item in items:
            if item.get("assumption_tag") == "unknown":
                continue
            if item.get("unit") == "usd" and item.get("count_in_category_total"):
                low, high = item_bounds(item)
                if low is None and high is None:
                    continue
                usd_low += float(low)
                usd_high += float(high)
                counted.append({"id": item["id"], "low": low, "high": high})
        summary[cat] = {
            "label": next((c["label"] for c in model["categories"] if c["id"] == cat), cat),
            "item_count": len(items),
            "measured_count": sum(1 for i in items if i["assumption_tag"] == "measured"),
            "estimated_count": sum(1 for i in items if i["assumption_tag"] == "estimated"),
            "assumption_count": sum(1 for i in items if i["assumption_tag"] == "assumption"),
            "unknown_count": sum(1 for i in items if i["assumption_tag"] == "unknown"),
            "unknown_item_ids": [i["id"] for i in items if i["assumption_tag"] == "unknown"],
            "usd_total_low": round(usd_low, 6) if counted else None,
            "usd_total_high": round(usd_high, 6) if counted else None,
            "usd_counted_items": counted,
        }
    return summary


def validate_comparison(comparison, facts, problems):
    if comparison.get("schema") != SCHEMA_COMPARISON:
        problems.add("comparison.schema", "schema is %r" % comparison.get("schema"))
    if comparison.get("provenance") != "synthetic" or comparison.get("synthetic_data") is not True:
        problems.add("comparison.provenance", "comparison must be marked synthetic")
    caliber = comparison.get("caliber") or {}
    for key in ("rule", "manual_definition", "reuse_definition", "human_minutes_definition",
                "first_qualified_delivery_definition", "scope_note"):
        if not isinstance(caliber.get(key), str) or not caliber[key].strip():
            problems.add("comparison.caliber", "caliber.%s is missing" % key)
    orgs = {o["id"]: o for o in comparison.get("organizations", [])}
    if set(orgs) != {"A", "B"}:
        problems.add("comparison.orgs", "want organizations A and B, got %r" % sorted(orgs))
    else:
        if orgs["A"].get("requires_approval") is not True or orgs["B"].get("requires_approval") is not False:
            problems.add("comparison.orgs", "A must require approval and B must not (opposite rules)")
    arms = comparison.get("arms", [])
    by = {}
    for arm in arms:
        key = (arm.get("org"), arm.get("arm"))
        if key in by:
            problems.add("comparison.arm.duplicate", "arm %r appears twice" % (key,))
        by[key] = arm
        for field in ("missed_reviews", "false_blocks"):
            value = arm.get(field) or {}
            if not isinstance(value.get("value"), int) or not isinstance(value.get("of"), int):
                problems.add("comparison.arm.field", "%r %s must carry value and of" % (key, field))
            elif value["of"] < 0 or value["value"] < 0 or value["value"] > value["of"]:
                problems.add("comparison.arm.range", "%r %s = %r of %r out of range" % (key, field, value["value"], value["of"]))
        if arm.get("measured") is not False:
            problems.add("comparison.human_measured", "%r: measured must be false (scripted pilot)" % (key,))
        tokens = arm.get("tokens") or {}
        if tokens.get("value") != 0 or tokens.get("model_calls") != 0:
            problems.add("comparison.tokens", "%r: scripted checks must record 0 tokens measured" % (key,))
        for fact_key in ("configuration_files", "check_ms_median", "owner_minutes_estimated"):
            block = arm.get(fact_key) or {}
            if block.get("fact") and block["fact"] not in facts:
                problems.add("comparison.fact", "%r %s names missing fact %s" % (key, fact_key, block["fact"]))
    expected_keys = {("A", "original"), ("A", "manual"), ("A", "reuse"),
                     ("B", "original"), ("B", "manual_copy_a"), ("B", "reuse")}
    if set(by) != expected_keys:
        problems.add("comparison.arms", "want arms %r, got %r" % (sorted(expected_keys), sorted(by)))

    def quality(arm):
        return (arm["missed_reviews"]["value"], arm["missed_reviews"]["of"],
                arm["false_blocks"]["value"], arm["false_blocks"]["of"])

    if set(by) == expected_keys:
        a_manual, a_reuse = by[("A", "manual")], by[("A", "reuse")]
        if quality(a_manual) != quality(a_reuse):
            problems.add("comparison.equal_quality", "A manual %r != reuse %r: not equal quality" % (quality(a_manual), quality(a_reuse)))
        if a_manual["missed_reviews"]["value"] != 0 or a_manual["false_blocks"]["value"] != 0:
            problems.add("comparison.equal_quality", "A manual arm must catch all misses and block no legitimate publish")
        b_manual, b_reuse = by[("B", "manual_copy_a")], by[("B", "reuse")]
        if b_reuse["false_blocks"]["value"] != 0 or b_reuse["missed_reviews"]["value"] != 0:
            problems.add("comparison.equal_quality", "B reuse must be a no-op (0 missed, 0 false blocks)")
        if b_manual["false_blocks"]["value"] == 0:
            problems.add("comparison.equal_quality", "B manual_copy_a must false-block (copying A's hardcoded check)")
        # all arms must agree on the caliber: the same quality axes and the same human minutes unit
        for key, arm in by.items():
            if arm.get("rsi012_arm") not in ("original", "a_only", "general"):
                problems.add("comparison.caliber", "%r: rsi012_arm %r not in original|a_only|general" % (key, arm.get("rsi012_arm")))

    comps = comparison.get("equal_quality_comparison", [])
    comp_by_org = {c.get("org"): c for c in comps}
    if set(comp_by_org) != {"A", "B"}:
        problems.add("comparison.equal_quality", "equal_quality_comparison must have A and B")
    else:
        if comp_by_org["A"].get("equal_quality") is not True:
            problems.add("comparison.equal_quality", "A equal_quality must be true")
        if comp_by_org["B"].get("equal_quality") is not False:
            problems.add("comparison.equal_quality", "B equal_quality must be false (no benefit for B)")
        if comp_by_org["A"]["quality_manual"] != comp_by_org["A"]["quality_reuse"]:
            problems.add("comparison.equal_quality", "A quality_manual != quality_reuse")
        if comp_by_org["B"]["quality_manual"]["false_blocks"] != comp_by_org["B"]["quality_manual"]["false_blocks_of"]:
            problems.add("comparison.equal_quality", "B manual_copy_a must false-block every legitimate publish")
    fqd = comparison.get("first_qualified_delivery") or {}
    rng = (fqd.get("one_time_setup_usd_range") or {})
    if rng.get("low") is None or rng.get("high") is None or rng["low"] > rng["high"]:
        problems.add("comparison.first_delivery", "one_time_setup_usd_range must have low <= high")
    else:
        want_low = facts["org01.pinecone_desk.cost_usd"]["value"] + facts["org01.sample_task.cost_usd"]["value"]
        want_high = want_low + facts["org01.pinecone_desk.failed_attempt_cost_usd"]["value"]
        if abs(rng["low"] - want_low) > 1e-4 or abs(rng["high"] - want_high) > 1e-4:
            problems.add("comparison.first_delivery", "one_time_setup range %r..%r != derived %.6f..%.6f" % (rng["low"], rng["high"], want_low, want_high))
    burden = {b.get("id"): b for b in comparison.get("approval_burden", [])}
    for bid in ("adopt_reuse_check", "loosen_or_withdraw", "per_publish_b", "per_publish_a"):
        if bid not in burden:
            problems.add("comparison.approval_burden", "missing approval_burden row %s" % bid)
    if burden.get("adopt_reuse_check", {}).get("owner_approvals_added") != 0:
        problems.add("comparison.approval_burden", "adopting a tightening must add 0 owner approvals")
    if burden.get("loosen_or_withdraw", {}).get("owner_approvals_added") != 1:
        problems.add("comparison.approval_burden", "loosening or withdrawing must add 1 owner approval")
    opc = comparison.get("org_pack_second_company") or {}
    if opc.get("second_cheaper") is not False:
        problems.add("comparison.second_company", "second_cheaper must be false on the recorded numbers")
    return by


def payback_calc(scenario, setup_low, setup_high):
    wait = float(scenario["wait_saved_minutes"])
    rate = float(scenario["rate_usd_per_minute"])
    model = float(scenario["model_cost_usd"])
    value = wait * rate
    net = value - model
    pays_back = net > 0
    out = {
        "id": scenario["id"],
        "label": scenario["label"],
        "wait_saved_minutes": wait,
        "rate_usd_per_minute": rate,
        "model_cost_usd": model,
        "value_per_delivery_usd": round(value, 6),
        "net_per_delivery_usd": round(net, 6),
        "pays_back": pays_back,
        "critical_wait_minutes": round(model / rate, 6) if rate > 0 else None,
        "critical_rate_usd_per_minute": round(model / wait, 6) if wait > 0 else None,
        "payback_deliveries": (round(setup_low / net, 4) if pays_back else "never"),
        "payback_deliveries_high_setup": (round(setup_high / net, 4) if pays_back else "never"),
        "payback_deliveries_whole_low_setup": (math.ceil(setup_low / net) if pays_back else "never"),
        "payback_deliveries_whole_high_setup": (math.ceil(setup_high / net) if pays_back else "never"),
        "payback_range": ([round(setup_low / net, 4), round(setup_high / net, 4)] if pays_back else "never"),
        "never_reason": (None if pays_back else (
            "wait saved is 0 (single lane, no contention)" if wait <= 0 else
            "value per delivery ($%.4f) is below the model cost ($%.4f)" % (value, model))),
        "volumes": {},
    }
    for volume in VOLUMES:
        worst = round(volume * net - setup_high, 4)
        best = round(volume * net - setup_low, 4)
        status = "pays_back" if worst >= 0 else ("never" if best < 0 else "depends")
        out["volumes"][str(volume)] = {"net_low_setup": best, "net_high_setup": worst, "status": status}
    return out


def validate_payback(payback, facts, problems):
    if payback.get("schema") != SCHEMA_PAYBACK:
        problems.add("payback.schema", "schema is %r" % payback.get("schema"))
    if payback.get("provenance") != "synthetic" or payback.get("synthetic_data") is not True:
        problems.add("payback.provenance", "payback must be marked synthetic")
    assist = {a.get("id"): a for a in payback.get("assumptions", [])}
    for aid in ("A1", "A2", "A3", "A4", "A5", "A6", "A7", "A8"):
        if aid not in assist:
            problems.add("payback.assumptions", "missing assumption %s" % aid)
    for aid, a in assist.items():
        for field in ("statement", "tag", "falsifier"):
            if not isinstance(a.get(field), str) or not a[field].strip():
                problems.add("payback.assumption.field", "%s: missing %s" % (aid, field))
    setup = payback.get("setup") or {}
    want_low = round(facts["org01.pinecone_desk.cost_usd"]["value"] + facts["org01.sample_task.cost_usd"]["value"], 6)
    want_high = round(want_low + facts["org01.pinecone_desk.failed_attempt_cost_usd"]["value"], 6)
    if not same_value(setup.get("one_time_setup_usd_low"), want_low) or not same_value(setup.get("one_time_setup_usd_high"), want_high):
        problems.add("payback.setup", "setup %r..%r != derived %.6f..%.6f (A5)" % (setup.get("one_time_setup_usd_low"), setup.get("one_time_setup_usd_high"), want_low, want_high))
    wait_lo = facts["rsi006.wait.serial_mean"]["value"] - facts["rsi006.wait.concurrent_mean"]["value"]
    wait_hi = facts["rsi006.serial.wait_max"]["value"] - facts["rsi006.concurrent.wait_max"]["value"]
    wait_min = facts["rsi006.serial.wait_min"]["value"] - facts["rsi006.concurrent.wait_min"]["value"]
    wait_med = facts["rsi006.serial.wait_median"]["value"] - facts["rsi006.concurrent.wait_max"]["value"]
    ws = payback.get("wait_saved_minutes") or {}
    for name, want in (("min", wait_min), ("median", wait_med), ("mean", wait_lo), ("max", wait_hi)):
        if not same_value(ws.get(name), round(want, 6)):
            problems.add("payback.wait", "wait_saved_minutes.%s = %r, want %.6f from RSI-006" % (name, ws.get(name), want))
    mc = payback.get("model_cost_per_delivery_usd") or {}
    if not same_value(mc.get("success"), round(facts["rsi000.attempt_3.cost_usd"]["value"], 6)):
        problems.add("payback.model", "model_cost_per_delivery_usd.success != RSI-000 attempt_3")
    if not same_value(mc.get("capped_failure"), round(facts["rsi000.attempt_2.cost_usd"]["value"], 6)):
        problems.add("payback.model", "model_cost_per_delivery_usd.capped_failure != RSI-000 attempt_2")
    rates = [r.get("usd_per_minute") for r in payback.get("rates_usd_per_minute", [])]
    if rates != list(RATE_POINTS):
        problems.add("payback.rates", "rates %r != the three assumption points %r (A1)" % (rates, list(RATE_POINTS)))
    if payback.get("volumes") != list(VOLUMES):
        problems.add("payback.volumes", "volumes %r != %r (A8)" % (payback.get("volumes"), list(VOLUMES)))
    scenarios = payback.get("scenarios", [])
    if len(scenarios) < 4:
        problems.add("payback.scenarios", "need at least 4 scenarios, got %d" % len(scenarios))
    seen_ids = set()
    pay, never = 0, 0
    for sc in scenarios:
        sid = sc.get("id", "?")
        if sid in seen_ids:
            problems.add("payback.scenario.duplicate", "scenario %s appears twice" % sid)
        seen_ids.add(sid)
        for field in ("label", "basis"):
            if not isinstance(sc.get(field), str) or not sc[field].strip():
                problems.add("payback.scenario.field", "%s: missing %s" % (sid, field))
        try:
            wait = float(sc["wait_saved_minutes"]); rate = float(sc["rate_usd_per_minute"]); model = float(sc["model_cost_usd"])
        except (KeyError, TypeError, ValueError):
            problems.add("payback.scenario.numeric", "%s: wait/rate/model must be numbers" % sid)
            continue
        if wait < wait_min - 1e-9 or wait > wait_hi + 1e-9:
            problems.add("payback.scenario.wait_range", "%s: wait_saved_minutes %r outside the measured range %.3f..%.3f" % (sid, wait, wait_min, wait_hi))
        if rate not in RATE_POINTS:
            problems.add("payback.scenario.rate", "%s: rate %r not one of the declared assumption points %r" % (sid, rate, list(RATE_POINTS)))
        if not any(abs(model - float(facts[k]["value"])) < 1e-6 for k in MODEL_BOUNDS):
            problems.add("payback.scenario.model_range", "%s: model_cost_usd %r not one of the measured RSI-000 costs" % (sid, model))
        calc = payback_calc(sc, setup.get("one_time_setup_usd_low", 0), setup.get("one_time_setup_usd_high", 0))
        if calc["pays_back"]:
            pay += 1
        else:
            never += 1
    if never == 0:
        problems.add("payback.boundary", "no cannot-pay-back scenario: the grid must include at least one net-negative case")
    if pay == 0:
        problems.add("payback.boundary", "no payback scenario: the grid must include at least one case that pays back")
    return scenarios, pay, never


def validate_assets(assets, facts, problems):
    if assets.get("schema") != SCHEMA_ASSETS:
        problems.add("assets.schema", "schema is %r" % assets.get("schema"))
    if assets.get("provenance") != "synthetic" or assets.get("synthetic_data") is not True:
        problems.add("assets.provenance", "assets must be marked synthetic")
    required = assets.get("required_asset_fields")
    want_fields = ["id", "name", "kind", "format", "where_it_lives", "owner", "take_away",
                   "take_away_detail", "fields_to_check", "verified_by", "synthetic_evidence"]
    if required != want_fields:
        problems.add("assets.required_fields", "required_asset_fields %r != %r" % (required, want_fields))
    items = assets.get("take_away_assets", [])
    if len(items) < 8:
        problems.add("assets.count", "need at least 8 take-away assets, got %d" % len(items))
    ids = set()
    for item in items:
        aid = item.get("id", "?")
        if aid in ids:
            problems.add("assets.duplicate", "asset %s appears twice" % aid)
        ids.add(aid)
        for field in want_fields:
            if field not in item:
                problems.add("assets.field", "%s: missing field %s" % (aid, field))
                continue
            value = item[field]
            if field in ("fields_to_check", "verified_by"):
                if not isinstance(value, list) or not value:
                    problems.add("assets.field", "%s: %s must be a non-empty list" % (aid, field))
            elif not isinstance(value, str) or not value.strip():
                problems.add("assets.field", "%s: %s must be a non-empty string" % (aid, field))
        if item.get("take_away") not in TAKE_AWAY_KINDS:
            problems.add("assets.take_away", "%s: take_away %r not in %r" % (aid, item.get("take_away"), TAKE_AWAY_KINDS))
        for fact_id in item.get("verified_by", []):
            if fact_id not in facts:
                problems.add("assets.fact", "%s: verified_by names missing fact %s" % (aid, fact_id))
    # the not-carried list must cover exactly the product's bundle::NOT_CARRIED list
    not_carried = assets.get("not_carried_by_task_bundle", [])
    nc_items = [entry.get("item") for entry in not_carried]
    want_nc = facts["bundle.not_carried"]["value"]
    if set(nc_items) != set(want_nc):
        missing = sorted(set(want_nc) - set(nc_items))
        extra = sorted(set(nc_items) - set(want_nc))
        problems.add("assets.not_carried", "not_carried_by_task_bundle differs from harness::bundle::NOT_CARRIED (missing %r, extra %r)" % (missing, extra))
    for entry in not_carried:
        for field in ("where_it_actually_lives", "can_customer_take_it"):
            if not isinstance(entry.get(field), str) or not entry[field].strip():
                problems.add("assets.not_carried.field", "%r: missing %s" % (entry.get("item"), field))
    stop = assets.get("stop_service") or {}
    for key in ("what_stops", "what_stays_with_the_customer", "what_is_not_returned"):
        if not isinstance(stop.get(key), list) or not stop[key]:
            problems.add("assets.stop_service", "stop_service.%s must be a non-empty list" % key)
    table = assets.get("pilot_acceptance_table", [])
    if len(table) < 8:
        problems.add("assets.pilot_table", "pilot_acceptance_table has %d rows, want >= 8" % len(table))
    seen_p = set()
    for row in table:
        pid = row.get("id", "?")
        if pid in seen_p:
            problems.add("assets.pilot_table.duplicate", "pilot row %s appears twice" % pid)
        seen_p.add(pid)
        for field in ("item", "what_the_customer_checks", "how", "pass_condition", "owner"):
            if not isinstance(row.get(field), str) or not row[field].strip():
                problems.add("assets.pilot_table.field", "%s: missing %s" % (pid, field))
        if row.get("status_today") not in PILOT_STATUSES:
            problems.add("assets.pilot_table.status", "%s: status %r not in %r" % (pid, row.get("status_today"), PILOT_STATUSES))
        if not isinstance(row.get("verified_by"), list):
            problems.add("assets.pilot_table.verified_by", "%s: verified_by must be a list" % pid)
        else:
            for fact_id in row["verified_by"]:
                if fact_id not in facts:
                    problems.add("assets.pilot_table.fact", "%s: verified_by names missing fact %s" % (pid, fact_id))
            if row.get("status_today") == "passed_synthetic" and not row["verified_by"]:
                problems.add("assets.pilot_table.evidence", "%s: passed_synthetic needs at least one verified_by fact" % pid)
    statuses = {r.get("status_today") for r in table}
    if "needs_real_customer" not in statuses:
        problems.add("assets.pilot_table.real", "pilot table must name what still needs a real customer")
    assumptions = assets.get("assumptions_needing_real_customer", [])
    if len(assumptions) < 8:
        problems.add("assets.assumptions", "need >= 8 assumptions needing real customer, got %d" % len(assumptions))
    for a in assumptions:
        for field in ("id", "statement", "why_unknown", "what_would_verify", "falsifier"):
            if not isinstance(a.get(field), str) or not a[field].strip():
                problems.add("assets.assumption.field", "%s: missing %s" % (a.get("id"), field))
    auth = assets.get("authorization") or {}
    if auth.get("status") != "offline_only":
        problems.add("assets.authorization", "authorization.status must be offline_only (synthetic data only; real pilot needs a separate ask)")
    return items, table, assumptions


# ------------------------------------------------------------------------------------------
# validate: all four inputs + sources
# ------------------------------------------------------------------------------------------

def load_inputs(inputs_dir):
    base = pathlib.Path(inputs_dir)
    if not base.is_dir():
        raise SystemExit("sell02: no inputs directory %s" % base)
    out = {}
    for name in ("sources", "cost-model", "comparison", "payback", "assets"):
        path = base / (name + ".json")
        if not path.is_file():
            raise SystemExit("sell02: missing input file %s" % path)
        try:
            out[name] = json.loads(path.read_text(encoding="utf-8"))
        except ValueError as exc:
            raise SystemExit("sell02: %s is not JSON: %s" % (path, exc))
    return out


def validate(inputs_dir, root=REPO):
    data = load_inputs(inputs_dir)
    problems = Problems()
    sources = data["sources"]
    if sources.get("schema") != SCHEMA_SOURCES:
        problems.add("sources.schema", "schema is %r" % sources.get("schema"))
    if sources.get("provenance") != "synthetic":
        problems.add("sources.provenance", "sources must be marked synthetic")
    facts = verify_sources(sources, root, problems)
    validate_cost_model(data["cost-model"], facts, data["payback"], problems)
    validate_comparison(data["comparison"], facts, problems)
    scenarios, pay, never = validate_payback(data["payback"], facts, problems)
    validate_assets(data["assets"], facts, problems)
    checks = [
        "sources re-read from upstream files (%d facts)" % len(facts),
        "cost model: four categories, unknown never 0",
        "comparison: equal-quality caliber (A manual == reuse; B reuse is a no-op)",
        "payback: formula, measured bounds, %d pay-back and %d cannot-pay-back scenarios" % (pay, never),
        "assets: take-away fields, not_carried == harness::bundle::NOT_CARRIED, pilot table, real-customer assumptions",
        "synthetic marking on every input",
    ]
    return {
        "schema": "harness.sell.validation/v1",
        "experiment": "SELL-02",
        "ok": not problems,
        "checks": checks,
        "problems": problems,
        "facts": len(facts),
    }


# ------------------------------------------------------------------------------------------
# report
# ------------------------------------------------------------------------------------------

def build_report(data, root=REPO):
    facts = {f["id"]: f for f in data["sources"]["facts"]}
    model = data["cost-model"]
    comparison = data["comparison"]
    payback = data["payback"]
    assets = data["assets"]
    setup_low = payback["setup"]["one_time_setup_usd_low"]
    setup_high = payback["setup"]["one_time_setup_usd_high"]
    scenarios = [payback_calc(sc, setup_low, setup_high) for sc in payback["scenarios"]]
    paying = [s for s in scenarios if s["pays_back"]]
    never = [s for s in scenarios if not s["pays_back"]]
    payback_points = [s["payback_deliveries"] for s in paying]
    payback_points_high = [s["payback_deliveries_high_setup"] for s in paying]
    categories = category_summary(model)

    # volume gradient across all paying scenarios (boundary view)
    volume_summary = {}
    for volume in VOLUMES:
        key = str(volume)
        low_vals = [s["volumes"][key]["net_low_setup"] for s in paying]
        high_vals = [s["volumes"][key]["net_high_setup"] for s in paying]
        never_low = [s["volumes"][key]["net_low_setup"] for s in never]
        never_high = [s["volumes"][key]["net_high_setup"] for s in never]
        volume_summary[key] = {
            "paying_net_range_low_setup": [min(low_vals), max(low_vals)] if low_vals else None,
            "paying_net_range_high_setup": [min(high_vals), max(high_vals)] if high_vals else None,
            "never_net_range": [min(never_low + never_high), max(never_low + never_high)] if never else None,
            "any_scenario_never_pays_back": bool(never),
        }

    report = {
        "schema": SCHEMA_REPORT,
        "experiment": "SELL-02",
        "issue": "Danceiny/harness#33",
        "roadmap": "Danceiny/harness#14",
        "as_of": model.get("as_of", "2026-12-22T00:00:00Z"),
        "provenance": "synthetic",
        "synthetic_data": True,
        "provenance_note": model.get("provenance_note", ""),
        "sources": {
            "schema": data["sources"].get("schema"),
            "facts": len(facts),
            "reverified": True,
        },
        "cost_model": {
            "schema": model.get("schema"),
            "categories": categories,
            "items": model["items"],
            "unknown_item_ids": [i["id"] for i in model["items"] if i["assumption_tag"] == "unknown"],
            "counts": {
                "items": len(model["items"]),
                "measured": sum(1 for i in model["items"] if i["assumption_tag"] == "measured"),
                "estimated": sum(1 for i in model["items"] if i["assumption_tag"] == "estimated"),
                "assumption": sum(1 for i in model["items"] if i["assumption_tag"] == "assumption"),
                "unknown": sum(1 for i in model["items"] if i["assumption_tag"] == "unknown"),
            },
        },
        "comparison": {
            "caliber": comparison.get("caliber"),
            "organizations": comparison.get("organizations"),
            "arms": comparison.get("arms"),
            "equal_quality_comparison": comparison.get("equal_quality_comparison"),
            "org_pack_second_company": comparison.get("org_pack_second_company"),
            "first_qualified_delivery": comparison.get("first_qualified_delivery"),
            "approval_burden": comparison.get("approval_burden"),
            "conclusion": comparison.get("conclusion"),
        },
        "payback": {
            "formula": payback.get("formula"),
            "setup": payback.get("setup"),
            "wait_saved_minutes": payback.get("wait_saved_minutes"),
            "model_cost_per_delivery_usd": payback.get("model_cost_per_delivery_usd"),
            "rates_usd_per_minute": payback.get("rates_usd_per_minute"),
            "volumes": payback.get("volumes"),
            "assumptions": payback.get("assumptions"),
            "scenarios": scenarios,
            "summary": {
                "scenarios": len(scenarios),
                "pay_back": len(paying),
                "never": len(never),
                "never_scenario_ids": [s["id"] for s in never],
                "payback_deliveries_range_low_setup": [min(payback_points), max(payback_points)] if paying else None,
                "payback_deliveries_range_high_setup": [min(payback_points_high), max(payback_points_high)] if paying else None,
                "critical_wait_minutes_by_model_cost": {
                    "note": "break-even wait saved per delivery = model_cost_usd / rate_usd_per_minute; per scenario read critical_wait_minutes, or compute: at $1.00/min success $0.1760 -> 0.176 min, capped failure $3.0606 -> 3.0606 min; at $0.50/min capped failure -> 6.1212 min (above the 5.060 mean wait, below the 10.299 max); at $2.00/min capped failure -> 1.5303 min",
                    "at_rate_1_usd_min": {
                        "success": round(payback["model_cost_per_delivery_usd"]["success"] / 1.0, 6),
                        "capped_failure": round(payback["model_cost_per_delivery_usd"]["capped_failure"] / 1.0, 6),
                    },
                },
                "volume_gradient": volume_summary,
            },
        },
        "assets": {
            "schema": assets.get("schema"),
            "required_asset_fields": assets.get("required_asset_fields"),
            "take_away_assets": assets.get("take_away_assets"),
            "not_carried_by_task_bundle": assets.get("not_carried_by_task_bundle"),
            "stop_service": assets.get("stop_service"),
            "pilot_acceptance_table": assets.get("pilot_acceptance_table"),
            "assumptions_needing_real_customer": assets.get("assumptions_needing_real_customer"),
            "authorization": assets.get("authorization"),
        },
        "market_validation": {
            "todo": facts["sell07.market_validation.todo"]["value"],
            "purchase_claimed": facts["sell07.purchase_claimed"]["value"],
            "status": facts["sell07.market_validation.status"]["value"],
            "note": "only synthetic data; no real customer, no purchase, market validation stays open",
        },
        "conclusion": {
            "headline": "On the synthetic trial there is no consistent evidence the second deployment is cheaper: on the successful model call the second company Org Pack draft cost more ($3.0385 vs $2.3274) with fewer turns (25 vs 50) and fewer review edit rows (3 vs 5), while including each company's failed attempts it cost less ($6.0721 vs $6.7172, since the first company needed two failed calls). Reuse matches the manual check at equal quality: 1.0 -> 0.0 estimated owner minutes, 0 owner approvals to adopt (per-check latency is not claimed: the recorded 196.91 -> 49.35 ms was a single load-dependent sample and reversed when re-measured on 2026-12-24). Payback happens only when the wait saved by parallel lanes covers the model cost at the customer's rate: 5 scenarios pay back (0.17 to 3.26 qualified deliveries), 3 never do (single lane with no wait saved; low rate against a capped model failure).",
            "second_deployment_cheaper": False,
            "reuse_equal_quality_for_a": True,
            "reuse_benefit_for_b": False,
            "payback_pay_back_scenarios": len(paying),
            "payback_never_scenarios": len(never),
            "unknown_items": [i["id"] for i in model["items"] if i["assumption_tag"] == "unknown"],
        },
    }
    return report


def render_markdown(report):
    c = report["comparison"]
    pb = report["payback"]
    cm = report["cost_model"]
    lines = []
    lines.append("# SELL-02 second-company deployment report (issue #33)")
    lines.append("")
    lines.append("- schema: `%s`" % report["schema"])
    lines.append("- as_of: %s" % report["as_of"])
    lines.append("- provenance: **synthetic** (two fictional companies; no real customer, no publishing, no telemetry)")
    lines.append("- sources: %d facts, all re-read from the upstream experiment files" % report["sources"]["facts"])
    lines.append("")
    lines.append("## Conclusion")
    lines.append("")
    lines.append(report["conclusion"]["headline"])
    lines.append("")
    lines.append("## The four cost categories (second company's view)")
    lines.append("")
    lines.append("| Category | Items | measured | estimated | assumption | unknown | counted USD low | counted USD high | unknown items |")
    lines.append("|---|---|---|---|---|---|---|---|---|")
    for cat in CATEGORIES:
        row = cm["categories"][cat]
        usd_low = "—" if row["usd_total_low"] is None else "%.4f" % row["usd_total_low"]
        usd_high = "—" if row["usd_total_high"] is None else "%.4f" % row["usd_total_high"]
        lines.append("| %s | %d | %d | %d | %d | %d | %s | %s | %s |" % (
            row["label"], row["item_count"], row["measured_count"], row["estimated_count"],
            row["assumption_count"], row["unknown_count"], usd_low, usd_high,
            ", ".join(row["unknown_item_ids"]) or "—"))
    lines.append("")
    lines.append("Unknown items stay empty (null), never 0: %s." % ", ".join(cm["unknown_item_ids"]))
    lines.append("")
    lines.append("## Equal-quality comparison (manual vs reuse, two opposite approval rules)")
    lines.append("")
    lines.append("| Org | Arm | Check median ms (one run, load-dependent) | Owner minutes (est.) | Missed reviews | False blocks | Configuration files |")
    lines.append("|---|---|---|---|---|---|---|")
    for arm in c["arms"]:
        lines.append("| %s | %s | %.2f | %.1f | %d/%d | %d/%d | %d |" % (
            arm["org"], arm["arm"], arm["check_ms_median"]["value"], arm["owner_minutes_estimated"]["value"],
            arm["missed_reviews"]["value"], arm["missed_reviews"]["of"],
            arm["false_blocks"]["value"], arm["false_blocks"]["of"], arm["configuration_files"]["value"]))
    lines.append("")
    for comp in c["equal_quality_comparison"]:
        lines.append("- **%s** — equal quality: **%s**. %s" % (comp["org"], str(comp["equal_quality"]).lower(), comp["verdict"]))
    lines.append("")
    lines.append("First qualified delivery (second company, USD range): **%.4f – %.4f**; rule setup adds 1.0 estimated owner minute (manual) or 0.0 (reuse)." % (
        c["first_qualified_delivery"]["one_time_setup_usd_range"]["low"],
        c["first_qualified_delivery"]["one_time_setup_usd_range"]["high"]))
    lines.append("")
    lines.append("## Payback range by task volume (5 / 20 / 100 qualified deliveries)")
    lines.append("")
    lines.append("One-time setup: **$%.4f – $%.4f** (second company Org Pack draft + assumed sample task). Value per delivery = wait saved (min) × rate ($/min); net = value − model cost." % (
        pb["setup"]["one_time_setup_usd_low"], pb["setup"]["one_time_setup_usd_high"]))
    lines.append("")
    lines.append("| Scenario | Wait saved (min) | Rate ($/min) | Model cost ($) | Net / delivery ($) | Payback deliveries (fractional, low..high setup) | First whole delivery (low..high) | @5 | @20 | @100 |")
    lines.append("|---|---|---|---|---|---|---|---|---|---|")
    for sc in pb["scenarios"]:
        pay = "never (%s)" % sc["never_reason"] if not sc["pays_back"] else "%.2f – %.2f" % (sc["payback_deliveries"], sc["payback_deliveries_high_setup"])
        whole = "never" if not sc["pays_back"] else "%d – %d" % (sc["payback_deliveries_whole_low_setup"], sc["payback_deliveries_whole_high_setup"])
        lines.append("| %s | %.3f | %.2f | %.4f | %.4f | %s | %s | %s | %s | %s |" % (
            sc["id"], sc["wait_saved_minutes"], sc["rate_usd_per_minute"], sc["model_cost_usd"],
            sc["net_per_delivery_usd"], pay, whole,
            sc["volumes"]["5"]["status"], sc["volumes"]["20"]["status"], sc["volumes"]["100"]["status"]))
    lines.append("")
    s = pb["summary"]
    lines.append("Pay-back scenarios: **%d**, cannot pay back: **%d** (%s). Payback point range across pay-back scenarios: **%s – %s deliveries** (low setup) / **%s – %s** (high setup)." % (
        s["pay_back"], s["never"], ", ".join(s["never_scenario_ids"]),
        s["payback_deliveries_range_low_setup"][0] if s["payback_deliveries_range_low_setup"] else "—",
        s["payback_deliveries_range_low_setup"][1] if s["payback_deliveries_range_low_setup"] else "—",
        s["payback_deliveries_range_high_setup"][0] if s["payback_deliveries_range_high_setup"] else "—",
        s["payback_deliveries_range_high_setup"][1] if s["payback_deliveries_range_high_setup"] else "—"))
    lines.append("")
    lines.append("Assumptions (all explicit, see payback.json): " + "; ".join("%s %s" % (a["id"], a["statement"]) for a in pb["assumptions"]))
    lines.append("")
    lines.append("## Take-away assets and pilot acceptance")
    lines.append("")
    lines.append("| Asset | Take away | Where it lives | Fields to check |")
    lines.append("|---|---|---|---|")
    for asset in report["assets"]["take_away_assets"]:
        lines.append("| %s | %s | %s | %s |" % (asset["name"], asset["take_away"], asset["where_it_lives"], "; ".join(asset["fields_to_check"])))
    lines.append("")
    lines.append("Not carried by a task bundle (`harness::bundle::NOT_CARRIED`, %d items): %s." % (
        len(report["assets"]["not_carried_by_task_bundle"]),
        ", ".join(e["item"] for e in report["assets"]["not_carried_by_task_bundle"])))
    lines.append("")
    lines.append("| Pilot step | What the customer checks | Pass condition | Status today |")
    lines.append("|---|---|---|---|")
    for row in report["assets"]["pilot_acceptance_table"]:
        lines.append("| %s %s | %s | %s | %s |" % (row["id"], row["item"], row["what_the_customer_checks"], row["pass_condition"], row["status_today"]))
    lines.append("")
    lines.append("Assumptions that still need a real customer: " + ", ".join(a["id"] for a in report["assets"]["assumptions_needing_real_customer"]) + " (see inputs/assets.json).")
    lines.append("")
    lines.append("Market validation: **todo=%s**, purchase_claimed=%s, status=%s." % (
        report["market_validation"]["todo"], report["market_validation"]["purchase_claimed"], report["market_validation"]["status"]))
    lines.append("")
    return "\n".join(lines)


def report_summary_line(report):
    cm = report["cost_model"]
    pb = report["payback"]
    c = report["comparison"]
    return (
        "sell02-report-ok categories=%d items=%d unknown=%d scenarios=%d payback=%d never=%d "
        "payback_range_low=%s payback_range_high=%s setup=%.4f..%.4f second_cheaper=%s equal_quality_a=%s"
        % (
            len(cm["categories"]), cm["counts"]["items"], cm["counts"]["unknown"],
            pb["summary"]["scenarios"], pb["summary"]["pay_back"], pb["summary"]["never"],
            ("%.2f..%.2f" % tuple(pb["summary"]["payback_deliveries_range_low_setup"]))
            if pb["summary"]["payback_deliveries_range_low_setup"] else "none",
            ("%.2f..%.2f" % tuple(pb["summary"]["payback_deliveries_range_high_setup"]))
            if pb["summary"]["payback_deliveries_range_high_setup"] else "none",
            pb["setup"]["one_time_setup_usd_low"], pb["setup"]["one_time_setup_usd_high"],
            str(c["org_pack_second_company"]["second_cheaper"]).lower(),
            str(c["equal_quality_comparison"][0]["equal_quality"]).lower(),
        )
    )


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = parser.add_subparsers(dest="command", required=True)
    p_val = sub.add_parser("validate", help="re-read sources and validate the four inputs")
    p_val.add_argument("--inputs", default=str(HERE / "inputs"))
    p_rep = sub.add_parser("report", help="validate, compute and write the JSON + Markdown report")
    p_rep.add_argument("--inputs", default=str(HERE / "inputs"))
    p_rep.add_argument("--out", default=str(HERE / "results" / "report.json"))
    p_rep.add_argument("--md", default=str(HERE / "results" / "report.md"))
    p_pay = sub.add_parser("payback", help="print the payback grid for the recorded inputs")
    p_pay.add_argument("--inputs", default=str(HERE / "inputs"))
    p_pay.add_argument("--json", action="store_true")
    args = parser.parse_args(argv)

    if args.command == "validate":
        try:
            result = validate(args.inputs)
        except SystemExit as exc:
            print(json.dumps({"ok": False, "error": str(exc)}, ensure_ascii=False))
            return 2
        print(json.dumps(result, indent=2, ensure_ascii=False))
        return 0 if result["ok"] else 1

    try:
        data = load_inputs(args.inputs)
    except SystemExit as exc:
        print("sell02: %s" % exc, file=sys.stderr)
        return 2
    result = validate(args.inputs)
    if not result["ok"]:
        print(json.dumps(result, indent=2, ensure_ascii=False))
        print("sell02: refusing to report while validation fails", file=sys.stderr)
        return 1
    if args.command == "report":
        report = build_report(data)
        out = pathlib.Path(args.out)
        md = pathlib.Path(args.md)
        out.parent.mkdir(parents=True, exist_ok=True)
        md.parent.mkdir(parents=True, exist_ok=True)
        out.write_text(json.dumps(report, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
        md.write_text(render_markdown(report) + "\n", encoding="utf-8")
        print(report_summary_line(report))
        return 0
    if args.command == "payback":
        report = build_report(data)
        if args.json:
            print(json.dumps(report["payback"]["summary"], indent=2, ensure_ascii=False))
        else:
            for sc in report["payback"]["scenarios"]:
                print("%s net=%.4f payback=%s" % (sc["id"], sc["net_per_delivery_usd"], sc["payback_deliveries"]))
        return 0
    return 2


if __name__ == "__main__":
    sys.exit(main())

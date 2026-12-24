#!/usr/bin/env python3
"""Taste RSI T11 (#151): equal-budget blind paired comparison of the plain and trend arms.

`run_comparison(tasks, briefs_plain, briefs_trend, judge_fn, budget, seed)`:

For every task (all tasks stay in the denominator, failures included):
  1. Each arm gets the SAME absolute budget caps (`budget`); both arms' briefs are turned into
     candidate outputs by the deterministic stub creator (`creator.create`).
  2. Blind critique + improve: a stub critic sees only the delivered render (never the arm) and
     proposes one change; the modified render is re-judged against the original in a fresh
     seeded blind view. A modification that wins replaces the original; a tie, abstain, harmful
     change or constraint violation keeps the ORIGINAL (`keep_original`, never auto-replace).
  3. Anonymous head-to-head comparison: the two arms' final renders are presented in a seeded
     left/right order with arm labels, mode, author, version and popularity hidden. The judge
     returns left/right/tie/abstain; tie and abstain are counted separately and never as wins.
  4. Per-arm aggregates: wins/losses/ties/abstentions/both_failed, blind win rate (Wilson 95% CI),
     constraint adherence, brand consistency, improvement rate, diversity and simulated cost.
  5. Protocol MMI: `delivery_quality_blind_win_rate` must improve >= 10% relative AND >= +0.10
     absolute; tie/abstain/zero baseline/unknown never prove improvement.

Budget: offline replay makes zero model calls and zero network calls; usage is SIMULATED from
brief/output sizes and labelled `simulated: true`; the same caps apply to both arms.

Offline, stdlib only, Python 3.9 compatible, deterministic (no wall clock).
"""
from __future__ import annotations

import math

import budget as budget_mod
import constraints as constraints_mod
import creator as creator_mod
import critic as critic_mod
import judge as judge_mod
import protocol

COMPARISON_SCHEMA = "harness.taste.creation.comparison/v1"
Z_95 = 1.959963984540054

HIDDEN_KEYS = ("arm", "mode", "group", "plain", "trend", "experiment", "treatment", "control",
               "author", "version", "popularity", "popularity_label", "preferences", "profile",
               "profile_authorized", "trend_context")


# --- statistics ------------------------------------------------------------------------------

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
        return {"value": {"unknown": unknown_reason}, "k": k, "n": n, "ci95": {"unknown": unknown_reason}}
    return {"value": round(k / float(n), 4), "k": k, "n": n, "ci95": wilson_interval(k, n)}


# --- blind views -----------------------------------------------------------------------------

def _order_hash(item_id):
    return int(judge_mod.sha256_hex("order:%s" % item_id)[:8], 16)


def left_is_first(seed, item_id):
    """Seeded presentation order: parity of (hash(item_id) + seed).

    Changing the seed by 1 swaps left/right for every item; the hash keeps the base order varied
    across items. Deterministic, no RNG state.
    """
    return ((_order_hash(item_id) + int(seed)) % 2) == 0


def left_is_trend(seed, task_id):
    return left_is_first(seed, task_id)


def _render_view(descriptor):
    """The render fields a blind judge may see (whitelist; never arm/mode/variant/task id)."""
    keys = ("layout", "surfaces", "primary_surface", "radius", "density", "typography",
            "palette_tokens", "motion", "contrast_ratio", "hierarchy_clarity", "visual_noise",
            "tap_target_px")
    out = {}
    for key in keys:
        if key in descriptor:
            value = descriptor[key]
            out[key] = dict(value) if isinstance(value, dict) else value
    return out


def blind_view(task, render_left, render_right, item_id):
    """A blind pairwise view: public task + two renders in left/right slots. No arm/group key."""
    return {
        "item_id": item_id,
        "task": critic_mod.public_task(task),
        "variants": {
            "left": {"render": _render_view(render_left)},
            "right": {"render": _render_view(render_right)},
        },
    }


def view_leaks(view):
    """Return hidden keys found anywhere in a blind view (recursive); empty = blind."""
    found = []

    def walk(node, path):
        if isinstance(node, dict):
            for key, value in node.items():
                if key in HIDDEN_KEYS:
                    found.append("%s.%s" % (path, key) if path else key)
                walk(value, "%s.%s" % (path, key) if path else key)
        elif isinstance(node, list):
            for index, value in enumerate(node):
                walk(value, "%s[%d]" % (path, index))

    walk(view, "")
    return found


# --- per-arm pipeline ------------------------------------------------------------------------

def _normalise_briefs(briefs, tasks):
    if isinstance(briefs, dict):
        return {task["id"]: briefs.get(task["id"]) for task in tasks}
    if isinstance(briefs, list):
        return {task["id"]: briefs[index] if index < len(briefs) else None for index, task in enumerate(tasks)}
    return {task["id"]: None for task in tasks}


def _caps(budget):
    if isinstance(budget, dict) and "absolute_caps_per_task" in budget:
        return dict(budget["absolute_caps_per_task"])
    if isinstance(budget, dict):
        return dict(budget)
    return dict(budget_mod.DEFAULT_CAPS)


def _delivered_variant(brief):
    """Delivery rule: explore when the brief offers it (important tasks), else continue."""
    names = [variant["name"] for variant in (brief.get("variants") or [])]
    if "explore" in names:
        return "explore"
    if "continue" in names:
        return "continue"
    return names[0] if names else None


def _adherence(descriptor, task, brief):
    """Check one render descriptor against the task's constraints; returns a report dict."""
    constraints = brief.get("constraints") if brief else constraints_mod.constraints_from_task(task, [])
    violations = constraints_mod.check_descriptor(descriptor, constraints)
    brand = constraints_mod.brand_violations(descriptor, task, constraints)
    return {
        "ok": not violations and not brand,
        "violations": violations,
        "brand_violations": brand,
    }


def _improve(task, brief, output, judge_fn, critic_fn, seed, caps):
    """Blind critique -> modification -> blind re-judge; keep the original unless modified wins."""
    descriptor = output["descriptor"]
    constraints = brief.get("constraints") or constraints_mod.constraints_from_task(task, [])
    base = {"performed": False, "change": None, "critique": None}
    critique_view = critic_mod.blind_critique_view(output, task, task["id"] + ":critique", seed)
    proposal = critic_fn(critique_view)
    change = proposal["change"]
    critique_text = proposal.get("critique")
    modified = critic_mod.apply_change(descriptor, change)
    modified_check = _adherence(modified, task, brief)
    record = {
        "performed": True,
        "change": change,
        "critique": critique_text,
        "modified_descriptor": modified,
        "modified_violates_explicit_requirement": not modified_check["ok"],
        "modified_violations": modified_check["violations"],
        "modified_brand_violations": modified_check["brand_violations"],
    }
    if change == "keep":
        record.update({"outcome": "tie", "kept_original": True, "final_source": "original",
                       "kept_reason": "critic proposed no change"})
        return record, descriptor
    if not modified_check["ok"]:
        record.update({"outcome": "rejected_violation", "kept_original": True, "final_source": "original",
                       "kept_reason": "modified output violates an explicit requirement or brand rule"})
        return record, descriptor
    item_id = task["id"] + ":improve"
    original_on_left = left_is_first(seed, item_id)
    left_render, right_render = (descriptor, modified) if original_on_left else (modified, descriptor)
    view = blind_view(task, left_render, right_render, item_id)
    raw = judge_fn(view)
    choice = raw["choice"] if isinstance(raw, dict) else raw
    rationale = raw.get("rationale") if isinstance(raw, dict) else None
    record["view_leaks"] = view_leaks(view)
    record["original_on_left"] = original_on_left
    record["raw_choice"] = choice
    record["rationale"] = rationale
    if choice in ("tie", "abstain"):
        record.update({"outcome": choice, "kept_original": True, "final_source": "original",
                       "kept_reason": "blind re-judge %s: keep the original (never auto-replace)" % choice})
        return record, descriptor
    picked_original = (choice == "left" and original_on_left) or (choice == "right" and not original_on_left)
    if picked_original:
        record.update({"outcome": "harmed", "kept_original": True, "final_source": "original",
                       "kept_reason": "modified output lost the blind re-judge: keep the original"})
        return record, descriptor
    record.update({"outcome": "improved", "kept_original": False, "final_source": "modified",
                   "kept_reason": "modified output won the blind re-judge"})
    return record, modified


def _run_arm(task, brief, judge_fn, critic_fn, seed, caps, arm):
    """Run creator -> critique/improve -> final output for one task in one arm."""
    row = {
        "arm": arm,
        "brief_mode": brief.get("mode") if brief else None,
        "trend_injected": bool(brief and brief.get("trend_context", {}).get("injected")),
        "variants": [variant["name"] for variant in (brief.get("variants") or [])] if brief else [],
        "dropped_variants": [d.get("name") for d in (brief.get("dropped_variants") or [])] if brief else [],
        "failure": None,
        "output": None,
        "final": None,
        "final_source": None,
        "improvement": {"performed": False},
        "usage": None,
        "caps_exceeded": [],
        "adherence": None,
    }
    if brief is None:
        row["failure"] = "missing_brief"
        row["usage"] = budget_mod.estimate_usage(None, None)
        row["adherence"] = {"ok": False, "violations": [{"rule": "missing_brief", "detail": "no brief for task"}], "brand_violations": []}
        return row
    output = creator_mod.create(brief, seed=seed, variant_name=_delivered_variant(brief))
    row["output"] = output
    if output.get("refused"):
        row["failure"] = output["refused"]
        row["usage"] = budget_mod.estimate_usage(brief, None)
        row["caps_exceeded"] = budget_mod.check_caps(row["usage"], caps)
        row["adherence"] = {"ok": False, "violations": [{"rule": output["refused"], "detail": output.get("rationale")}], "brand_violations": []}
        return row
    improvement, final_descriptor = _improve(task, brief, output, judge_fn, critic_fn, seed, caps)
    row["improvement"] = improvement
    row["final"] = {
        "schema": output["schema"],
        "task_id": task["id"],
        "variant": output["variant"],
        "variant_zh": output.get("variant_zh"),
        "descriptor": final_descriptor,
        "rationale": output["rationale"],
        "simulated": True,
        "creator": output["creator"],
    }
    row["final_source"] = improvement["final_source"]
    row["usage"] = budget_mod.estimate_usage(brief, row["final"])
    row["caps_exceeded"] = budget_mod.check_caps(row["usage"], caps)
    if row["caps_exceeded"]:
        row["failure"] = "over_budget"
    row["adherence"] = _adherence(final_descriptor, task, brief)
    return row


# --- aggregation -----------------------------------------------------------------------------

def _aggregate(tasks, rows, caps, outcomes):
    n = len(tasks)
    delivered = [row for row in rows if row["final"] is not None and row["failure"] is None]
    failures = [{"task_id": row["task_id"], "failure": row["failure"]} for row in rows if row["failure"]]
    totals = budget_mod.empty_totals()
    per_task_cost = []
    for row in rows:
        usage = row["usage"] or budget_mod.estimate_usage(None, None)
        budget_mod.add_usage(totals, usage)
        per_task_cost.append({
            "task_id": row["task_id"], "failure": row["failure"], "caps_exceeded": row["caps_exceeded"],
            "simulated": True, "prompt_tokens": usage["prompt_tokens"], "output_tokens": usage["output_tokens"],
            "total_tokens": usage["total_tokens"], "simulated_cost_usd": usage["simulated_cost_usd"],
            "model_calls": usage["model_calls"], "network_calls": usage["network_calls"],
            "human_minutes": usage["human_minutes"],
        })
    wins = outcomes.get("wins", 0)
    losses = outcomes.get("losses", 0)
    ties = outcomes.get("ties", 0)
    abstentions = outcomes.get("abstentions", 0)
    both_failed = outcomes.get("both_failed", 0)
    walkovers = outcomes.get("walkovers", 0)
    win_rate = proportion(wins, n, "empty_sample")
    win_rate["definition"] = "blind wins / all tasks (wins, losses, ties, abstentions, walkovers and both_failed all stay in the denominator)"
    decisive_n = wins + losses
    decisive = proportion(wins, decisive_n, "no_decisive_comparisons")

    adherent = [row for row in delivered if row["adherence"] and row["adherence"]["ok"]]
    violations = []
    brand_violations = []
    for row in rows:
        if row["adherence"] and not row["adherence"]["ok"]:
            if row["adherence"]["violations"]:
                violations.append({"task_id": row["task_id"], "violations": row["adherence"]["violations"]})
            if row["adherence"]["brand_violations"]:
                brand_violations.append({"task_id": row["task_id"], "violations": row["adherence"]["brand_violations"]})
    adherence = proportion(len(adherent), len(delivered), "no_delivered_output")
    if len(delivered) > 0:
        adherence["violating_tasks"] = [v["task_id"] for v in violations]
        adherence["brand_violating_tasks"] = [v["task_id"] for v in brand_violations]
        adherence["note"] = "adherence is computed over delivered outputs; refused tasks are failures, not violations"

    improved = [row for row in rows if row["improvement"].get("outcome") == "improved"]
    harmed = [row for row in rows if row["improvement"].get("outcome") == "harmed"]
    tied = [row for row in rows if row["improvement"].get("outcome") == "tie"]
    abstained = [row for row in rows if row["improvement"].get("outcome") == "abstain"]
    rejected_violation = [row for row in rows if row["improvement"].get("outcome") == "rejected_violation"]
    kept_original = [row for row in rows if row["improvement"].get("kept_original")]
    kept_modified = [row for row in rows if row["improvement"].get("performed") and row["improvement"].get("kept_original") is False]
    improvement_rate = proportion(len(improved), n, "empty_sample")
    improvement_rate["definition"] = "critiques whose modified output won the blind re-judge / all tasks (failures stay in the denominator)"
    harm_rate = proportion(len(harmed), n, "empty_sample")
    kept_rate = proportion(len(kept_original), len(delivered), "no_delivered_output")

    finals = [row["final"] for row in delivered]
    variants = sorted(set(f["variant"] for f in finals if f.get("variant")))
    surfaces = sorted(set(f["descriptor"].get("surfaces") for f in finals))
    layouts = sorted(set(f["descriptor"].get("layout") for f in finals))
    families = sorted(set((f["descriptor"].get("typography") or {}).get("family") for f in finals))
    descriptors = sorted(set(protocol.canonical_digest(f["descriptor"]) for f in finals))
    diversity = {
        "distinct_variant_choices": variants,
        "distinct_variant_count": len(variants),
        "explore_count": len([f for f in finals if f.get("variant") == "explore"]),
        "distinct_surfaces": surfaces,
        "distinct_surface_count": len(surfaces),
        "distinct_layouts": layouts,
        "distinct_layout_count": len(layouts),
        "distinct_typography_families": families,
        "distinct_descriptor_count": len(descriptors),
        "delivered": len(delivered),
    }

    within = all(not row["caps_exceeded"] for row in rows)
    cost = {
        "simulated": True,
        "caps": dict(caps),
        "equal_budget": True,
        "totals": totals,
        "per_task": per_task_cost,
        "over_budget_tasks": [row["task_id"] for row in rows if row["caps_exceeded"]],
        "within_budget": within,
        "offline": {"model_calls": 0, "network_calls": 0, "real_cost_usd": 0.0, "human_minutes": 0.0,
                    "note": "offline replay: zero model calls, zero network calls, zero real cost; usage above is simulated"},
        "note": "usage is simulated from brief/output sizes (deterministic estimate); both arms have identical absolute caps per task",
    }
    failure_rate = proportion(len(failures), n, "empty_sample")
    return {
        "n_tasks": n,
        "delivered": len(delivered),
        "failures": failures,
        "failure_rate": failure_rate,
        "outcomes": {
            "wins": wins, "losses": losses, "ties": ties, "abstentions": abstentions,
            "both_failed": both_failed, "walkovers": walkovers,
        },
        "blind_win_rate": win_rate,
        "decisive_win_rate": decisive,
        "constraint_adherence": adherence,
        "violations": violations,
        "brand_violations": brand_violations,
        "brand_consistency_ok": not brand_violations and (len(delivered) == 0 or len(adherent) == len(delivered)),
        "brand_regression": bool(brand_violations) or (len(delivered) > 0 and len(adherent) < len(delivered)),
        "improvement": {
            "improved": len(improved), "harmed": len(harmed), "tied": len(tied), "abstained": len(abstained),
            "rejected_violation": len(rejected_violation),
            "kept_original": len(kept_original), "kept_modified": len(kept_modified),
            "improvement_rate": improvement_rate, "harm_rate": harm_rate, "kept_original_rate": kept_rate,
        },
        "diversity": diversity,
        "cost": cost,
    }


def _mmi(arm_plain, arm_trend, protocol_doc):
    """Protocol MMI on delivery_quality_blind_win_rate (trend vs plain)."""
    cfg = protocol_doc["minimum_meaningful_improvement"]["primary"]
    min_rel = float(cfg["min_relative_change_pct"])
    min_abs = float(cfg["min_absolute_margin"])
    n = arm_plain["n_tasks"]
    plain = arm_plain["blind_win_rate"]["value"]
    trend = arm_trend["blind_win_rate"]["value"]
    if n == 0 or isinstance(plain, dict) or isinstance(trend, dict):
        return {
            "metric": cfg["metric"], "outcome": "unknown", "meaningful_gain": False,
            "reason": "empty_sample: no tasks or unknown win rate",
            "plain_win_rate": plain, "trend_win_rate": trend,
            "absolute_margin": {"unknown": "empty_sample"},
            "relative_change_pct": {"unknown": "empty_sample"},
            "relative_met": False, "absolute_met": False,
            "min_relative_change_pct": min_rel, "min_absolute_margin": min_abs,
            "inconclusive": True,
        }
    absolute_margin = round(trend - plain, 4)
    if plain == 0:
        relative = {"unknown": "zero_baseline"}
        relative_met = False
        relative_reason = "plain arm win rate is 0: relative change is unknown and an unknown value cannot prove improvement"
    else:
        relative = round((trend - plain) / plain * 100.0, 4)
        relative_met = relative >= min_rel - 1e-9
        relative_reason = None
    absolute_met = absolute_margin >= min_abs - 1e-9
    decisive = arm_plain["outcomes"]["wins"] + arm_plain["outcomes"]["losses"] + arm_trend["outcomes"]["wins"] + arm_trend["outcomes"]["losses"]
    informative = decisive > 0 or arm_plain["outcomes"]["walkovers"] + arm_trend["outcomes"]["walkovers"] > 0
    meaningful = bool(relative_met and absolute_met)
    if meaningful:
        outcome = "meaningful_gain"
    elif not informative:
        outcome = "unknown"
    else:
        outcome = "no_meaningful_gain"
    return {
        "metric": cfg["metric"],
        "definition": cfg["definition"],
        "plain_win_rate": plain,
        "trend_win_rate": trend,
        "absolute_margin": absolute_margin,
        "relative_change_pct": relative,
        "relative_met": relative_met,
        "relative_reason": relative_reason,
        "absolute_met": absolute_met,
        "min_relative_change_pct": min_rel,
        "min_absolute_margin": min_abs,
        "meaningful_gain": meaningful,
        "outcome": outcome,
        "inconclusive": not meaningful,
        "rule": cfg["rule"],
        "inconclusive_rule": protocol_doc["minimum_meaningful_improvement"].get("inconclusive_rule"),
        "decisive_comparisons": decisive,
        "note": "tie, abstain, unknown or zero baseline never prove improvement",
    }


def _task_outcome(plain_row, trend_row, raw_choice, left_is_trend_flag, judge_rationale):
    """Map the presented choice to an arm outcome, counting failures separately."""
    plain_failed = plain_row["failure"] is not None
    trend_failed = trend_row["failure"] is not None
    base = {
        "left": "trend" if left_is_trend_flag else "plain",
        "right": "plain" if left_is_trend_flag else "trend",
        "left_is_trend": left_is_trend_flag,
        "raw_choice": raw_choice,
        "rationale": judge_rationale,
        "walkover": False,
    }
    if plain_failed and trend_failed:
        base.update({"outcome": "both_failed", "winner": None, "walkover": False,
                     "note": "both arms failed (refused / over budget); counted in failures and in the denominator"})
        return base
    if plain_failed:
        base.update({"outcome": "trend_win", "winner": "trend", "walkover": True,
                     "note": "plain arm failed and delivered nothing: trend wins by walkover; both failures stay in the denominator"})
        return base
    if trend_failed:
        base.update({"outcome": "plain_win", "winner": "plain", "walkover": True,
                     "note": "trend arm failed and delivered nothing: plain wins by walkover; both failures stay in the denominator"})
        return base
    if raw_choice == "tie":
        base.update({"outcome": "tie", "winner": None})
    elif raw_choice == "abstain":
        base.update({"outcome": "abstain", "winner": None})
    else:
        picked = "trend" if (raw_choice == "left") == left_is_trend_flag else "plain"
        base.update({"outcome": "%s_win" % picked, "winner": picked})
    return base


def run_comparison(tasks, briefs_plain, briefs_trend, judge_fn, budget, seed,
                   protocol_doc=None, critic_fn=None, critic_name="helpful",
                   judge_meta=None, now=None):
    """Run the equal-budget blind comparison of the plain and trend arms (see module docstring)."""
    protocol_doc = protocol_doc or protocol.load_protocol()
    tasks = list(tasks)
    if not tasks:
        raise protocol.CreationError("empty_sample", "run_comparison needs at least one task")
    caps = _caps(budget)
    plain_briefs = _normalise_briefs(briefs_plain, tasks)
    trend_briefs = _normalise_briefs(briefs_trend, tasks)
    if critic_fn is None:
        critic_fn = critic_mod.get_critic(critic_name, seed)
    rows = []
    arm_plain_rows = []
    arm_trend_rows = []
    outcomes_plain = {"wins": 0, "losses": 0, "ties": 0, "abstentions": 0, "both_failed": 0, "walkovers": 0}
    outcomes_trend = {"wins": 0, "losses": 0, "ties": 0, "abstentions": 0, "both_failed": 0, "walkovers": 0}
    leaks = []
    for task in tasks:
        plain_row = _run_arm(task, plain_briefs.get(task["id"]), judge_fn, critic_fn, seed, caps, "plain")
        trend_row = _run_arm(task, trend_briefs.get(task["id"]), judge_fn, critic_fn, seed, caps, "trend")
        for arm_row in (plain_row, trend_row):
            arm_row["task_id"] = task["id"]
            improvement = arm_row["improvement"]
            if improvement.get("view_leaks"):
                leaks.extend("%s:%s:%s" % (task["id"], arm_row["arm"], leak) for leak in improvement["view_leaks"])
        plain_failed = plain_row["failure"] is not None
        trend_failed = trend_row["failure"] is not None
        if not plain_failed and not trend_failed:
            order_flag = left_is_trend(seed, task["id"])
            left_render = trend_row["final"]["descriptor"] if order_flag else plain_row["final"]["descriptor"]
            right_render = plain_row["final"]["descriptor"] if order_flag else trend_row["final"]["descriptor"]
            view = blind_view(task, left_render, right_render, task["id"])
            leaked = view_leaks(view)
            if leaked:
                leaks.extend("%s:head_to_head:%s" % (task["id"], leak) for leak in leaked)
            raw = judge_fn(view)
            choice = raw["choice"] if isinstance(raw, dict) else raw
            rationale = raw.get("rationale") if isinstance(raw, dict) else None
            comparison = _task_outcome(plain_row, trend_row, choice, order_flag, rationale)
        else:
            comparison = _task_outcome(plain_row, trend_row, None, False, None)
        outcome = comparison["outcome"]
        if outcome == "trend_win":
            outcomes_trend["wins"] += 1
            outcomes_plain["losses"] += 1
        elif outcome == "plain_win":
            outcomes_plain["wins"] += 1
            outcomes_trend["losses"] += 1
        elif outcome == "tie":
            outcomes_plain["ties"] += 1
            outcomes_trend["ties"] += 1
        elif outcome == "abstain":
            outcomes_plain["abstentions"] += 1
            outcomes_trend["abstentions"] += 1
        elif outcome == "both_failed":
            outcomes_plain["both_failed"] += 1
            outcomes_trend["both_failed"] += 1
        if comparison.get("walkover"):
            if comparison["winner"] == "trend":
                outcomes_trend["walkovers"] += 1
            elif comparison["winner"] == "plain":
                outcomes_plain["walkovers"] += 1
        rows.append({
            "task_id": task["id"],
            "title": task.get("title"),
            "important": bool(plain_briefs.get(task["id"], {}).get("important") if plain_briefs.get(task["id"]) else None),
            "brand_critical": bool(task.get("brand_critical")),
            "profile_authorized": task.get("profile_authorized", True) is not False,
            "plain": plain_row,
            "trend": trend_row,
            "comparison": comparison,
        })
        arm_plain_rows.append(plain_row)
        arm_trend_rows.append(trend_row)
    arm_plain = _aggregate(tasks, arm_plain_rows, caps, outcomes_plain)
    arm_trend = _aggregate(tasks, arm_trend_rows, caps, outcomes_trend)
    mmi = _mmi(arm_plain, arm_trend, protocol_doc)
    judge_info = dict(judge_mod.JUDGE_META)
    if judge_meta:
        judge_info.update(judge_meta)
    judge_info["seed"] = seed
    result = {
        "schema": COMPARISON_SCHEMA,
        "id": "taste-t11-creation-comparison",
        "issue": 151,
        "synthetic": True,
        "simulated": True,
        "seed": seed,
        "now": now,
        "judge": judge_info,
        "critic": critic_name,
        "budget": {"caps": caps, "equal_budget": True, "simulated": True},
        "tasks": rows,
        "arms": {"plain": arm_plain, "trend": arm_trend},
        "mmi": mmi,
        "blind_check": {"leaks": leaks, "blind": not leaks},
        "protocol_sha256": protocol_doc.get("protocol_sha256"),
        "limits": list(protocol_doc.get("limits") or []),
    }
    result["result_digest"] = protocol.canonical_digest({k: v for k, v in result.items() if k != "result_digest"})
    return result

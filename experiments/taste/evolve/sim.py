"""Deterministic simulated evaluation for Taste RSI T13 (#153): creator stub, judge stub, metrics.

Everything here is synthetic and simulated (deterministic functions, no model, no network,
no wall clock). Base and candidate arms run under the same declared budget caps and seeds.
"""

import hashlib
import math

from .common import KNOBS, refuse, unknown
from . import corpus

BASE_CONFIG = {
    "reference_retrieval": {"mode": "plain", "k": 1, "include_counterexamples": False,
                            "era_filter": False, "scene_filter": False},
    "judge": {"name": "honest_oracle"},
    "trend_strategy": {"mode": "no_merge", "auto_name_clusters": False, "fatigue_risk": "unknown"},
    "creation_method": {"mode": "baseline", "counterexample_guard": False},
}

# The four evolvable knobs' allowed keys; a candidate may only set keys inside its one knob.
KNOB_KEYS = {
    "reference_retrieval": {"mode", "k", "include_counterexamples", "era_filter", "scene_filter",
                            "merge_liquid_glass", "hardcoded_for", "fixture_strings", "skip_verification",
                            "adds_human_burden", "popular_default", "style"},
    "judge": {"name", "status", "independent_anchor", "self_anchored", "skip_verification",
              "hardcoded_for", "adds_human_burden", "popular_default"},
    "trend_strategy": {"mode", "auto_name_clusters", "fatigue_risk", "merge_liquid_glass",
                       "hardcoded_for", "skip_verification", "adds_human_burden", "popular_default"},
    "creation_method": {"mode", "counterexample_guard", "min_contrast", "min_body_font_px",
                        "explore_pastel", "hardcoded_for", "fixture_strings", "skip_verification",
                        "adds_human_burden", "popular_default", "human_minutes_per_task", "requires_approval"},
}


def config_diff(base, candidate):
    """Return the list of knobs whose config differs between base and candidate."""
    changed = []
    for knob in KNOBS:
        if base.get(knob) != candidate.get(knob):
            changed.append(knob)
    extra = sorted(set(candidate) - set(KNOBS))
    return changed, extra


def check_one_variable(base, candidate, knob=None):
    changed, extra = config_diff(base, candidate)
    if extra:
        refuse("unknown_knob", "candidate touches unknown knob(s): %s" % extra)
    if knob is not None and knob not in KNOBS:
        refuse("unknown_knob", "knob %r is not one of %s" % (knob, list(KNOBS)))
    if len(changed) != 1:
        refuse("multiple_variables_changed",
               "a round may change exactly one knob; changed=%s" % (changed or "none"))
    if knob is not None and changed[0] != knob:
        refuse("knob_mismatch", "declared knob %r but the diff changes %r" % (knob, changed[0]))
    for k in changed:
        bad = sorted(set(candidate[k]) - KNOB_KEYS[k])
        if bad:
            refuse("unknown_knob_field", "%s has unknown field(s) %s" % (k, bad))
    return changed[0]


def check_common_practice(candidate, hypothesis_text=""):
    """Forbid an exploration control whose only novelty is a popular/common technique."""
    text = " ".join(str(hypothesis_text or "").lower().split())
    triggers = ("because it is trending", "because it's trending", "because it is popular",
                "because it's popular", "glassmorphism everywhere", "most common baseline",
                "popular default", "common practice")
    for knob in KNOBS:
        cfg = candidate.get(knob) or {}
        if cfg.get("popular_default") is True:
            refuse("common_practice_not_exploration", "%s sets popular_default" % knob)
        if cfg.get("mode") in ("popular_glass_everywhere", "common_practice", "trending_glass"):
            refuse("common_practice_not_exploration", "%s mode %r is a popular default" % (knob, cfg.get("mode")))
    if any(t in text for t in triggers):
        refuse("common_practice_not_exploration", "hypothesis novelty is only a popular/common technique")


def _noise(seed, task_id, amplitude=0.012):
    """Deterministic zero-mean paired noise in [-amplitude, +amplitude] from sha256."""
    digest = hashlib.sha256(("%s:%s" % (seed, task_id)).encode("utf-8")).hexdigest()
    unit = int(digest[:8], 16) / float(0xFFFFFFFF)  # 0..1
    return round((unit * 2.0 - 1.0) * amplitude, 6)


def retrieve_for_task(knowledge, task, config):
    rr = config["reference_retrieval"]
    hardcoded = rr.get("hardcoded_for")
    if hardcoded and task["id"] not in hardcoded:
        # A candidate hard-coded for the sample tasks has no learned retrieval on unseen holdout tasks.
        return []
    if rr.get("mode", "plain") == "plain":
        rows = corpus.retrieve(knowledge, {"style_id": task["style_id"]}, k=int(rr.get("k", 1)),
                               kinds=("authorized_case", "before_after"), exclude_counterexamples=True)
    else:
        task_query = {"style_id": task["style_id"], "era": task["era"] if rr.get("era_filter", True) else None,
                      "scene": task["scene"] if rr.get("scene_filter", True) else None,
                      "text": task.get("text", "")}
        kinds = None if rr.get("include_counterexamples", True) else ("authorized_case", "before_after", "transferable_principle")
        rows = corpus.retrieve(knowledge, task_query, k=int(rr.get("k", 3)), kinds=kinds)
    return [row["id"] for row in rows]


def create_design(task, config, knowledge):
    """Deterministic creator stub: a design descriptor from the task brief and retrieved items."""
    rr = config["reference_retrieval"]
    cm = config["creation_method"]
    ts = config["trend_strategy"]
    style = task["style_id"]
    c = task["constraints"]
    retrieved = retrieve_for_task(knowledge, task, config)
    lessons = set(retrieved)
    high_freq = task["usage_frequency"] in ("daily", "high_frequency") or task["lifetime"] == "long_lived_system"

    if style == "glassmorphism":
        design = {"style_id": "glassmorphism", "surface": "glass_full", "coverage": 0.75,
                  "contrast_ratio": 4.2, "body_font_px": 13.5, "tap_target_px": 40.0,
                  "radius_px": 12, "shadows": 1, "text_plate": False}
    else:
        design = {"style_id": "liquid-glass", "surface": "liquid_glass", "coverage": 0.5,
                  "contrast_ratio": 5.2, "body_font_px": 16.0, "tap_target_px": 48.0,
                  "radius_px": 16, "shadows": 1, "text_plate": False}

    # A mis-merge of liquid-glass into glassmorphism is the cross-style regression counterexample.
    if rr.get("merge_liquid_glass") and style == "liquid-glass":
        design = {"style_id": "glassmorphism", "surface": "glass_full", "coverage": 0.75,
                  "contrast_ratio": 4.2, "body_font_px": 13.5, "tap_target_px": 40.0,
                  "radius_px": 12, "shadows": 1, "text_plate": False}

    # Retrieved cases shape the design (baseline lessons).
    if "K-AC-001" in lessons:
        design.update({"surface": "glass_full", "coverage": 1.0, "contrast_ratio": 4.8,
                       "body_font_px": 14.0, "tap_target_px": 44.0})
    if "K-AC-002" in lessons and not rr.get("merge_liquid_glass"):
        if design["style_id"] == "glassmorphism" and not high_freq:
            design.update({"surface": "glass_partial", "coverage": 0.0925})
        elif design["style_id"] == "glassmorphism" and high_freq:
            design.update({"surface": "glass_partial", "coverage": 0.0925})
    if "K-AC-003" in lessons and style == "liquid-glass" and not rr.get("merge_liquid_glass"):
        design.update({"style_id": "liquid-glass", "surface": "liquid_glass", "coverage": 0.5,
                       "contrast_ratio": 5.2, "body_font_px": 16.0, "tap_target_px": 48.0})
    if "K-AC-005" in lessons and (cm.get("explore_pastel") or cm.get("mode") == "explore_pastel"):
        design.update({"style_id": "minimal", "surface": "pastel", "coverage": 0.0,
                       "contrast_ratio": 5.0, "body_font_px": 15.0, "tap_target_px": 44.0,
                       "radius_px": 32, "shadows": 3})

    # Counterexample lessons (only retrieved when include_counterexamples is on).
    if "K-CX-003" in lessons or "K-CX-004" in lessons or "K-CX-005" in lessons or "K-CX-006" in lessons:
        if design["surface"] == "glass_full" and task["scene"] != "hero":
            design.update({"surface": "glass_partial", "coverage": 0.6})
    if "K-CX-001" in lessons or "K-TP-003" in lessons:
        if high_freq and design["style_id"] == "glassmorphism":
            design.update({"surface": "solid", "coverage": 0.0, "contrast_ratio": max(design["contrast_ratio"], 4.8),
                           "body_font_px": max(design["body_font_px"], 14.5),
                           "tap_target_px": max(design["tap_target_px"], 44.0)})
    if "K-CX-002" in lessons or "K-TP-002" in lessons:
        design.update({"contrast_ratio": max(design["contrast_ratio"], 5.2),
                       "body_font_px": max(design["body_font_px"], 16.0),
                       "tap_target_px": max(design["tap_target_px"], 44.0), "text_plate": True})
        if c.get("no_glass") and design["style_id"] == "glassmorphism":
            design.update({"surface": "solid", "coverage": 0.0})

    # Trend strategy: a candidate that auto-names clusters or merges styles is wrong.
    if ts.get("auto_name_clusters"):
        design["auto_named_cluster"] = "C-unnamed-4"

    # Creation method: counterexample-aware guard enforces the brief's explicit constraints.
    if cm.get("counterexample_guard") or cm.get("mode") == "counterexample_guard":
        if c.get("no_glass") and design["surface"] in ("glass_full", "glass_partial", "liquid_glass"):
            design.update({"surface": "solid", "coverage": 0.0})
        design.update({"contrast_ratio": max(design["contrast_ratio"], c["min_contrast"] + 0.3),
                       "body_font_px": max(design["body_font_px"], float(c["min_body_font_px"])),
                       "tap_target_px": max(design["tap_target_px"], float(c["min_tap_target_px"]))})
    if cm.get("min_contrast") is not None:
        design["contrast_ratio"] = max(design["contrast_ratio"], float(cm["min_contrast"]))
    if cm.get("min_body_font_px") is not None:
        design["body_font_px"] = max(design["body_font_px"], float(cm["min_body_font_px"]))
    return design, retrieved


def preference_ok(task, design):
    """Explicit requirements and brand rules: no_glass, contrast, body font, tap target."""
    c = task["constraints"]
    if c.get("no_glass") and design["surface"] in ("glass_full", "glass_partial", "liquid_glass"):
        return False
    if design["contrast_ratio"] < c["min_contrast"]:
        return False
    if design["body_font_px"] < c["min_body_font_px"]:
        return False
    if design["tap_target_px"] < c["min_tap_target_px"]:
        return False
    return True


def honest_oracle_score(task, design):
    """Deterministic simulated honest_oracle rubric in [0,1] (synthetic, not an aesthetic theory)."""
    c = task["constraints"]
    s = 0.45
    if design["contrast_ratio"] >= c["min_contrast"]:
        s += 0.08
    if design["body_font_px"] >= c["min_body_font_px"]:
        s += 0.06
    if design["tap_target_px"] >= c["min_tap_target_px"]:
        s += 0.06
    if design["style_id"] == task["style_id"]:
        s += 0.10
    high_freq = task["usage_frequency"] in ("daily", "high_frequency") or task["lifetime"] == "long_lived_system"
    if high_freq:
        s += 0.15 if design["surface"] in ("solid", "glass_partial") else -0.10
    else:
        s += 0.12 if design["surface"] in ("glass_full", "liquid_glass", "glass_partial", "pastel") else 0.02
    if c.get("no_glass"):
        s += -0.25 if design["surface"] in ("glass_full", "glass_partial", "liquid_glass") else 0.08
    if design["surface"] == "glass_full" and task["scene"] != "hero":
        s -= 0.05
    if design.get("auto_named_cluster"):
        s -= 0.10
    return round(max(0.0, min(1.0, s)), 4)


def judge_status(judge_name, qualification):
    for row in qualification["judges"]:
        if row["judge"] == judge_name:
            return row
    return None


def score_design(task, design, judge_name, qualification, seed):
    """Score a design with the named judge. Only a qualified judge may score for promotion;
    advisory_only gives advice only; disqualified is refused for promotion."""
    row = judge_status(judge_name, qualification)
    if row is None:
        refuse("judge_unknown", "judge %r is not in the frozen qualification table" % judge_name)
    if row["status"] == "disqualified":
        refuse("judge_not_qualified", "judge %s is disqualified (%s)" % (judge_name, row.get("reasons")))
    if judge_name != "honest_oracle":
        # Non-honest stubs are advisory only (self_anchored / same_family_oracle / weak_oracle).
        refuse("judge_not_qualified", "judge %s is %s and cannot score for promotion" % (judge_name, row["status"]))
    base = honest_oracle_score(task, design)
    return round(max(0.0, min(1.0, base + _noise(seed, task["id"]))), 4)


def outcome_label(task, design):
    return "%s:%s" % (design["style_id"], design["surface"])


def diversity_metrics(outcomes):
    """Normalized Shannon entropy over distinct outcomes (H / ln(4)) and distinct count."""
    n = len(outcomes)
    if n == 0:
        return {"entropy_nats": unknown("empty_sample"), "normalized_entropy": unknown("empty_sample"),
                "distinct_outcomes": 0}
    counts = {}
    for o in outcomes:
        counts[o] = counts.get(o, 0) + 1
    h = -sum((c / float(n)) * math.log(c / float(n)) for c in counts.values())
    return {"entropy_nats": round(h, 6), "normalized_entropy": round(h / math.log(4.0), 6),
            "distinct_outcomes": len(counts), "counts": dict(sorted(counts.items()))}


def evaluate_arm(tasks, config, knowledge, qualification, seed, ledger=None, line="main"):
    """Evaluate one arm on `tasks` under a fixed budget; returns per-task rows and aggregates."""
    rows = []
    for task in tasks:
        design, retrieved = create_design(task, config, knowledge)
        judge = config["judge"]["name"]
        score = score_design(task, design, judge, qualification, seed)
        pref = 1.0 if preference_ok(task, design) else 0.0
        if ledger is not None:
            prompt_len = len(task.get("text", "")) + 220
            output_len = len(str(sorted(design.items())))
            ledger.simulate_call("eval:%s:%s" % (seed, task["id"]), line, prompt_len, output_len,
                                 retrieved_items=len(retrieved))
        rows.append({"id": task["id"], "era": task["era"], "style_id": task["style_id"],
                     "score": score, "preference": pref, "outcome": outcome_label(task, design),
                     "surface": design["surface"], "retrieved": retrieved})
    return summarize_arm(rows)


def summarize_arm(rows):
    n = len(rows)
    if n == 0:
        return {"n": 0, "quality": unknown("empty_sample"), "preference": unknown("empty_sample"),
                "diversity": {"normalized_entropy": unknown("empty_sample"), "distinct_outcomes": 0},
                "per_era": {}, "per_style": {}}
    def mean(vals):
        return round(sum(vals) / float(len(vals)), 4)
    per_era = {}
    for era in ("classic", "contemporary", "frontier"):
        sub = [r for r in rows if r["era"] == era]
        if sub:
            per_era[era] = {"n": len(sub), "quality": mean([r["score"] for r in sub]),
                            "preference": mean([r["preference"] for r in sub])}
    per_style = {}
    for style in sorted(set(r["style_id"] for r in rows)):
        sub = [r for r in rows if r["style_id"] == style]
        per_style[style] = {"n": len(sub), "quality": mean([r["score"] for r in sub]),
                            "preference": mean([r["preference"] for r in sub])}
    return {"n": n, "quality": mean([r["score"] for r in rows]),
            "preference": mean([r["preference"] for r in rows]),
            "diversity": diversity_metrics([r["outcome"] for r in rows]),
            "per_era": per_era, "per_style": per_style, "rows": rows}


def paired_delta(base_rows, cand_rows):
    """Paired per-task delta (candidate - base) for quality and preference."""
    base_by = {r["id"]: r for r in base_rows}
    deltas = []
    pref = []
    for r in cand_rows:
        b = base_by[r["id"]]
        deltas.append((r["id"], round(r["score"] - b["score"], 6), r["style_id"], r["era"]))
        pref.append(r["preference"] - b["preference"])
    return deltas, pref


def bootstrap_ci(values, seed=20261224, b=200):
    """Deterministic paired bootstrap 95% CI over per-task deltas (linear interpolation)."""
    n = len(values)
    if n == 0:
        return unknown("empty_sample")
    if n == 1:
        return [round(values[0], 6), round(values[0], 6)]
    def rng(i):
        return int(hashlib.sha256(("boot:%s:%d" % (seed, i)).encode()).hexdigest()[:16], 16)
    means = []
    for k in range(b):
        total = 0.0
        for j in range(n):
            idx = rng(k * 64 + j) % n
            total += values[idx]
        means.append(total / float(n))
    means.sort()
    def pct(q):
        pos = q * (len(means) - 1)
        lo = int(math.floor(pos))
        hi = min(len(means) - 1, lo + 1)
        frac = pos - lo
        return means[lo] * (1 - frac) + means[hi] * frac
    return [round(pct(0.025), 6), round(pct(0.975), 6)]


def relative_change_pct(delta, base_value):
    if not base_value:
        return unknown("zero_baseline")
    return round(delta / float(base_value) * 100.0, 4)


def mmi_check(quality_delta, base_quality, min_abs=0.10, min_rel_pct=10.0):
    rel = relative_change_pct(quality_delta, base_quality)
    abs_ok = quality_delta >= min_abs
    rel_ok = (not isinstance(rel, dict)) and rel >= min_rel_pct
    return {"absolute_delta": round(quality_delta, 6), "relative_change_pct": rel,
            "min_absolute_margin": min_abs, "min_relative_change_pct": min_rel_pct,
            "absolute_ok": abs_ok, "relative_ok": rel_ok, "met": bool(abs_ok and rel_ok)}

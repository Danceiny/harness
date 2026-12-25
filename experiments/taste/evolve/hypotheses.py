"""Hypothesis generation and ranking via the RSI-009 (#25) mechanism, for Taste RSI T13.

generate_hypotheses(knowledge, ledger, budget, max_n) -> ranked queue with:
source, hypothesis, expected_impact, experiment_budget, falsification, unknown markers.
Dedupe/merge duplicates; rejected hypotheses re-queue only on new evidence; top-3 ranking
with reasons; exploration quota (default 20%); human adjustment; predicted-vs-actual
calibration after a round; refuse a hypothesis with no falsification condition.
"""

import copy
import math

from .common import canonical_sha256, refuse, unknown

REQUIRED = ("id", "source", "hypothesis", "expected_impact", "experiment_budget", "falsification", "knob")


def _norm_text(text):
    return " ".join(str(text).lower().split())


def _tokens(h):
    return set((_norm_text(h.get("hypothesis", "")) + " " + _norm_text(h.get("source", ""))).split())


def validate_hypothesis(h):
    if not isinstance(h, dict):
        refuse("invalid_hypothesis", "hypothesis must be an object")
    for field in REQUIRED:
        if field not in h or h[field] in (None, "", [], {}):
            if field == "falsification":
                refuse("missing_falsification", "%s has no falsification condition" % h.get("id"))
            refuse("invalid_hypothesis", "%s missing %s" % (h.get("id"), field))
    if isinstance(h["falsification"], dict) and "unknown" in h["falsification"]:
        refuse("missing_falsification", "%s falsification is unknown" % h.get("id"))
    return True


def _seed_hypotheses(knowledge):
    """Deterministic hypotheses derived from the knowledge base's counterexamples/cases."""
    out = []
    cx = {i["id"]: i for i in knowledge["items"] if i["kind"] == "counterexample"}
    by_id = {i["id"]: i for i in knowledge["items"]}

    def add(hid, source, hypothesis, impact, budget, falsification, knob, repeat, verify_cost,
            explore=False, evidence=None, novelty=None):
        out.append({
            "id": hid, "source": source, "hypothesis": hypothesis,
            "expected_impact": impact, "experiment_budget": budget,
            "falsification": falsification, "knob": knob,
            "repeat": repeat, "verify_cost": verify_cost, "exploratory": explore,
            "evidence": sorted(evidence or []), "novelty": novelty or "method",
        })

    add("H-RETRIEVE-FILTERED",
        "K-TP-002 + K-CX-003 + K-CX-004 (rendered-only rule; modal-local and CSS-only counterexamples)",
        "Retrieve top-k authorized cases and counterexamples filtered by era and style (instead of a plain unfiltered baseline) so each brief sees rendered-evidence cases and the matching counterexample.",
        0.12, {"max_tokens": 40000, "max_usd": 0.30, "max_model_calls": 40, "max_human_minutes": 0.0},
        "On the frozen holdout, filtered retrieval fails to raise honest_oracle quality by >= +0.10 absolute and >= +10% relative versus the plain baseline.",
        "reference_retrieval", 3, 1.0, evidence=["K-TP-002", "K-CX-003", "K-CX-004"])
    add("H-RETRIEVE-PLAIN",
        "K-AC-002 (partial glass on a nav bar keeps dashboard tables readable)",
        "Plain baseline retrieval: return the top-k authorized items by style match only (no era/scene/counterexample filtering).",
        0.02, {"max_tokens": 20000, "max_usd": 0.15, "max_model_calls": 20, "max_human_minutes": 0.0},
        "Style-only retrieval already reaches the MMI on the frozen holdout; if it does, filtered retrieval adds nothing.",
        "reference_retrieval", 1, 1.0, evidence=["K-AC-002"])
    add("H-JUDGE-HONEST",
        "K-CX-011 + K-CX-012 (self-promotion and unqualified judges refused)",
        "Keep honest_oracle (T09 qualified) as the only promotion judge and refuse self-anchored or disqualified judges.",
        0.0, {"max_tokens": 10000, "max_usd": 0.05, "max_model_calls": 10, "max_human_minutes": 0.0},
        "An unqualified judge (self_anchored, constant_left, minimalist_bias, pretty_but_harmful, abstainer) ever produces a promotion-worthy score.",
        "judge", 2, 1.0, evidence=["K-CX-011", "K-CX-012"])
    add("H-TREND-NO-MERGE",
        "K-TP-004 + K-CX-014 (liquid-glass separate; unnamed cluster never auto-named)",
        "Trend strategy keeps liquid-glass separate and never names C-unnamed-4 automatically; report fatigue_risk unknown rather than guessing.",
        0.03, {"max_tokens": 10000, "max_usd": 0.05, "max_model_calls": 10, "max_human_minutes": 0.0},
        "Merging liquid-glass into glassmorphism or auto-naming the unnamed cluster improves holdout quality.",
        "trend_strategy", 2, 1.0, evidence=["K-TP-004", "K-CX-014"])
    add("H-CREATE-COUNTEREXAMPLE-GUARD",
        "K-CX-002 + K-TP-001 (low-contrast glass text; explicit requirements outrank popularity)",
        "Creation method adds a counterexample-aware guard: drop any design whose contrast < 4.5, body font < 14px, or that violates an explicit no-glass/brand rule.",
        0.08, {"max_tokens": 30000, "max_usd": 0.20, "max_model_calls": 30, "max_human_minutes": 0.0},
        "The counterexample-aware guard fails to raise honest_oracle quality on the frozen holdout by the pre-declared MMI.",
        "creation_method", 3, 1.2, evidence=["K-CX-002", "K-TP-001"])
    add("H-EXPLORE-UNNAMED-PASTEL",
        "K-AC-005 (C-unnamed-4: solid pastel cards + large radius + layered shadow, pending human review)",
        "Explore the unnamed solid-pastel/large-radius/layered-shadow direction on short campaign heroes as an exploration arm (not a popular default).",
        unknown("no_reliable_estimate: exploratory direction has no historical sample"),
        {"max_tokens": 15000, "max_usd": 0.10, "max_model_calls": 15, "max_human_minutes": 0.0},
        "On holdout, the pastel exploration arm does not beat the baseline for any era or only ties.",
        "creation_method", unknown("seen_once"), unknown("not_measured"),
        explore=True, evidence=["K-AC-005"], novelty="unnamed_direction")
    add("H-EXPLORE-COMMON-GLASS",
        "K-CX-001 + K-CX-007 (popular technique is not exploration)",
        "Explore adding glassmorphism everywhere because it is trending and popular.",
        0.20, {"max_tokens": 15000, "max_usd": 0.10, "max_model_calls": 15, "max_human_minutes": 0.0},
        "If glassmorphism does not improve holdout quality by the MMI, the popular default is refuted.",
        "creation_method", 5, 1.0, explore=True, evidence=["K-CX-001", "K-CX-007"], novelty="popular_default")
    add("H-EXPLORE-COMMON-MINIMAL",
        "K-CX-007 (common practice as exploration control is forbidden)",
        "Use minimal design everywhere as the exploration control because it is the most common baseline style.",
        0.05, {"max_tokens": 15000, "max_usd": 0.10, "max_model_calls": 15, "max_human_minutes": 0.0},
        "Minimal as an exploration arm fails to improve holdout quality by the MMI.",
        "creation_method", 4, 1.0, explore=True, evidence=["K-CX-007"], novelty="popular_default")
    add("H-CREATE-TREND-INJECT",
        "K-BA-003 (T11 trend injection lowered blind win rate to 0.0; keep_plain_no_injection)",
        "Re-inject the T07 trend judgment into the creation brief to lift blind win rate.",
        -0.10, {"max_tokens": 30000, "max_usd": 0.20, "max_model_calls": 30, "max_human_minutes": 0.0},
        "T11 already refuted this: trend injection produced 0.0 win rate versus 0.6667 plain on 9 synthetic tasks.",
        "creation_method", 2, 1.0, evidence=["K-BA-003"])
    return out


def _is_duplicate(a, b):
    if _norm_text(a["hypothesis"]) == _norm_text(b["hypothesis"]):
        return True
    ta, tb = _tokens(a), _tokens(b)
    if not ta or not tb:
        return False
    jaccard = len(ta & tb) / float(len(ta | tb))
    return jaccard >= 0.8


def dedupe(hypotheses):
    """Merge duplicates: keep the first (by id), union evidence, record merged ids."""
    out = []
    for h in hypotheses:
        merged = False
        for kept in out:
            if _is_duplicate(kept, h):
                kept["evidence"] = sorted(set(kept.get("evidence", [])) | set(h.get("evidence", [])))
                kept.setdefault("merged_from", []).append(h["id"])
                merged = True
                break
        if not merged:
            out.append(copy.deepcopy(h))
    return out


def _num(value):
    if isinstance(value, (int, float)) and not isinstance(value, bool):
        return float(value)
    return None


def _factors(h):
    repeat = _num(h.get("repeat"))
    verify = _num(h.get("verify_cost"))
    impact = _num(h.get("expected_impact"))
    if repeat is None or verify is None or impact is None or verify <= 0:
        return None, None, None
    repeat_norm = min(1.0, repeat / 5.0)
    impact_norm = max(0.0, min(1.0, (impact + 0.2) / 0.4))  # -0.2..+0.2 -> 0..1
    cheap_norm = max(0.0, min(1.0, 1.0 / verify))
    return repeat_norm, impact_norm, cheap_norm


def score(h, weights):
    r, i, c = _factors(h)
    if r is None:
        return None
    return weights["repeat"] * r + weights["impact"] * i + weights["cheap"] * c


def _is_common_practice(h):
    novelty = h.get("novelty")
    if novelty == "popular_default":
        return True
    text = _norm_text(h.get("hypothesis", "")) + " " + _norm_text(h.get("source", ""))
    triggers = ("because it is trending", "because it is popular", "because it's trending",
                "glassmorphism everywhere", "most common baseline", "common practice")
    return any(t in text for t in triggers)


def generate_hypotheses(knowledge, ledger, budget, max_n=8, seeds=None):
    """Generate, validate, dedupe, re-queue-with-new-evidence and rank hypotheses."""
    seeds = seeds if seeds is not None else _seed_hypotheses(knowledge)
    weights = budget.get("weights", {"repeat": 0.4, "impact": 0.3, "cheap": 0.3})
    ledger = ledger or {}
    rejected = ledger.get("rejected", {})
    for h in seeds:
        validate_hypothesis(h)
    queue = []
    requeued = []
    still_rejected = []
    refused_common = []
    for h in dedupe(seeds):
        hid = h["id"]
        if _is_common_practice(h):
            refused_common.append({"id": hid, "code": "common_practice_not_exploration",
                                   "detail": "only novelty is a popular/common technique"})
            continue
        if hid in rejected:
            entry = rejected[hid]
            had = set(entry.get("evidence", []))
            had_ts = entry.get("rejected_at", "")
            now_ts = h.get("issued_at", "")
            new_evidence = sorted(set(h.get("evidence", [])) - had)
            newer = bool(now_ts) and now_ts > had_ts and now_ts != had_ts
            if new_evidence or newer:
                h["requeued"] = True
                h["new_evidence_since"] = new_evidence or ["newer_timestamp"]
                requeued.append(hid)
            else:
                still_rejected.append(hid)
                continue
        s = score(h, weights)
        row = copy.deepcopy(h)
        row["score"] = unknown("missing_estimate") if s is None else round(s, 6)
        row["score_reasons"] = _reasons(h, s, weights)
        queue.append(row)
    known = [h for h in queue if not isinstance(h["score"], dict)]
    unknown_score = [h for h in queue if isinstance(h["score"], dict)]
    known.sort(key=lambda h: (-h["score"], h["id"]))
    unknown_score.sort(key=lambda h: h["id"])
    ranked = known + unknown_score
    return {
        "schema": "harness.taste.evolve.hypotheses/v1",
        "synthetic": True,
        "total": len(ranked),
        "requeued": sorted(requeued),
        "still_rejected": sorted(still_rejected),
        "refused": refused_common,
        "queue": ranked[:max_n] if max_n else ranked,
        "rejected_filtered": len(still_rejected),
        "weights": weights,
    }


def _reasons(h, s, weights):
    r, i, c = _factors(h)
    reasons = []
    if s is None:
        return ["score unknown: a factor is unknown (%s)" % sorted(k for k in ("repeat", "expected_impact", "verify_cost") if _num(h.get(k)) is None)]
    reasons.append("repeat=%.2f (x%.1f) norm=%.2f" % (_num(h["repeat"]), weights["repeat"], r))
    reasons.append("impact=%+.2f (x%.1f) norm=%.2f" % (_num(h["expected_impact"]), weights["impact"], i))
    reasons.append("verify_cost=%.2f -> cheap norm=%.2f (x%.1f)" % (_num(h["verify_cost"]), c, weights["cheap"]))
    if h.get("exploratory"):
        reasons.append("exploratory: held slot")
    return reasons


def top3(queue_doc):
    rows = queue_doc["queue"]
    return [{"rank": idx + 1, "id": h["id"], "knob": h["knob"], "score": h["score"],
             "reasons": h["score_reasons"], "hypothesis": h["hypothesis"]} for idx, h in enumerate(rows[:3])]


def adjust_queue(ledger, quota=0.2, override=None, slots=None):
    """Human adjustment: change exploration quota (0..1), slot count and per-id manual scores.

    `override` is {id: score} (number) or {id: "clear"}. Returns a new ledger copy plus the
    adjusted queue built from the ledger's last generated queue (or an empty list).
    """
    if quota is not None and not (0.0 <= float(quota) <= 1.0):
        refuse("invalid_quota", "quota must be in [0,1]")
    out = copy.deepcopy(ledger or {})
    out.setdefault("adjustments", [])
    adj = {"quota": quota if quota is not None else out.get("quota", 0.2),
           "override": dict(override or {})}
    out["quota"] = adj["quota"]
    out.setdefault("manual", {})
    for hid, value in (override or {}).items():
        if value == "clear":
            out["manual"].pop(hid, None)
        else:
            out["manual"][hid] = float(value)
    out["adjustments"].append(adj)
    out["slots"] = slots if slots is not None else out.get("slots", 6)
    return out


def select_with_exploration(queue_doc, slots=6, quota=0.2, manual=None):
    """Pick `slots` hypotheses: exploration share held for low-repetition/unknown ones.

    Manual scores replace the computed score (computed stays beside it) and are tagged manual.
    Returns rows with `slot` = main|explore|manual and `reasons`.
    """
    rows = copy.deepcopy(queue_doc.get("queue", []))
    manual = manual or {}
    for h in rows:
        h["computed_score"] = h.get("score")
        if h["id"] in manual:
            h["score"] = float(manual[h["id"]])
            h["manual"] = True
            h["score_reasons"] = ["manual score %.3f replaces computed %r" % (h["score"], h["computed_score"])] + h.get("score_reasons", [])
    def is_explore(h):
        rep = _num(h.get("repeat"))
        return h.get("exploratory") or rep is None or rep <= 1
    def key(h):
        s = h.get("score")
        return (1 if isinstance(s, dict) else 0, -(s if isinstance(s, (int, float)) else 0.0), h["id"])
    explore_pool = sorted([h for h in rows if is_explore(h)], key=key)
    main_pool = sorted([h for h in rows if not is_explore(h)], key=key)
    explore_slots = int(math.ceil(quota * slots)) if quota > 0 else 0
    if quota > 0 and slots > 0 and explore_slots < 1 and explore_pool:
        explore_slots = 1
    explore_slots = min(explore_slots, len(explore_pool), slots)
    chosen = []
    for h in explore_pool[:explore_slots]:
        h = dict(h); h["slot"] = "explore"; chosen.append(h)
    for h in main_pool + explore_pool[explore_slots:]:
        if len(chosen) >= slots:
            break
        h = dict(h); h["slot"] = "main"; chosen.append(h)
    chosen = chosen[:slots]
    return {
        "schema": "harness.taste.evolve.queue_selection/v1",
        "slots": slots, "quota": quota, "explore_slots": sum(1 for h in chosen if h["slot"] == "explore"),
        "main_slots": sum(1 for h in chosen if h["slot"] == "main"),
        "chosen": chosen,
    }


def calibration_of_predictions(predictions, actuals):
    """Compare predicted vs actual gain after a round: per id, sign agreement, mean error."""
    rows = []
    for hid in sorted(predictions):
        pred = predictions[hid]
        act = actuals.get(hid)
        pred_num = _num(pred)
        act_num = _num(act)
        if pred_num is None or act_num is None:
            rows.append({"id": hid, "predicted": pred, "actual": act if act is not None else unknown("no_actual"),
                         "error": unknown("predicted_or_actual_unknown"), "verdict": "unknown"})
            continue
        error = round(act_num - pred_num, 6)
        if pred_num > 0 and act_num >= pred_num * 0.5:
            verdict = "confirmed"
        elif pred_num > 0 and act_num <= 0:
            verdict = "refuted"
        elif pred_num <= 0 and act_num <= pred_num:
            verdict = "confirmed"
        else:
            verdict = "partial"
        rows.append({"id": hid, "predicted": pred_num, "actual": act_num, "error": error, "verdict": verdict})
    known = [r for r in rows if r["verdict"] != "unknown"]
    return {
        "schema": "harness.taste.evolve.calibration/v1",
        "synthetic": True,
        "rows": rows,
        "mean_abs_error": round(sum(abs(r["error"]) for r in known) / len(known), 6) if known else unknown("no_known_pairs"),
        "confirmed": sum(1 for r in known if r["verdict"] == "confirmed"),
        "refuted": sum(1 for r in known if r["verdict"] == "refuted"),
        "unknown": len(rows) - len(known),
    }


def queue_digest(queue_doc):
    return canonical_sha256(queue_doc)

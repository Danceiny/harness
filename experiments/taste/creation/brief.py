#!/usr/bin/env python3
"""Taste RSI T11 (#151): brief builder.

`build_brief(task, trend_judgment, preferences, playbook, mode)` builds a structured brief:

  {task_id, mode, explicit_requirements, constraints, preferences, profile, playbook, important,
   trend_context, variants, dropped_variants, word_budget, synthetic}

Modes:
  plain       baseline: no trend context at all.
  trend       trend-informed: the T07 judgment's cells are injected as ENVIRONMENT ONLY (label:
              "environment only — do not override explicit requirements") with source, freshness,
              uncertainty, counter-evidence and caveats; never as commands.
  no_profile  no-profile path: the brief is built from the current task's explicit constraints
              only; no stored preferences are read; inferred trends are never used as preference.
              Forced whenever the task's profile is not authorized (`profile_authorized=False`).

Rules enforced here (see protocol.json):
  - explicit requirements appear verbatim in `explicit_requirements`;
  - a variant that contradicts an explicit requirement or constraint is flagged
    `violates_explicit_requirement` and dropped (never rendered);
  - popularity can never override an explicit user requirement;
  - `fatigue_risk` unknown / leads_only is never stated as fact (labelled + caveat);
  - a stale or unknown trend judgment is said so and injects no cells;
  - plain mode has no trend context at all;
  - a trend judgment assessed after `now` is refused (lookahead_refused).

Offline, stdlib only, Python 3.9 compatible, no wall clock (instants passed in).
"""
from __future__ import annotations

import datetime
import os

import constraints as constraints_mod
import playbook as playbook_mod
import protocol

HERE = os.path.dirname(os.path.abspath(__file__))

MODES = ("plain", "trend", "no_profile")
ENVIRONMENT_LABEL = "environment only — do not override explicit requirements"
ENVIRONMENT_LABEL_ZH = "仅作环境信息——不得覆盖显式用户要求"
DEFAULT_WORD_BUDGET = {"max_chars": 6000, "max_words": 900}
CELL_FIELDS = ("dimension", "zh", "status", "value_summary", "source", "source_version", "window",
               "freshness", "uncertainty", "counter_evidence", "evidence_refs")
UNKNOWN_FATIGUE = ("unknown", "leads_only")


def _parse_instant(value):
    if not isinstance(value, str) or not value.endswith("Z"):
        raise protocol.CreationError("invalid_instant", "not a UTC instant ending in Z: %r" % (value,))
    try:
        return datetime.datetime.strptime(value, "%Y-%m-%dT%H:%M:%SZ").replace(tzinfo=datetime.timezone.utc)
    except ValueError:
        raise protocol.CreationError("invalid_instant", "not a UTC instant ending in Z: %r" % (value,))


def _dedupe(items):
    out = []
    for item in items or []:
        if item not in out:
            out.append(item)
    return out


def _value_summary(cell):
    value = cell.get("value")
    if isinstance(value, dict) and set(value.keys()) == {"unknown"}:
        return {"unknown": value["unknown"]}
    if isinstance(value, dict):
        keys = ("first", "latest", "previous", "relative_change_pct_latest_step",
                "relative_change_pct_window", "directions", "relative_change_pct_window")
        summary = {k: value[k] for k in keys if k in value}
        if "points" in value:
            summary["points"] = [[p.get("year"), p.get("value")] for p in value["points"]]
        if "directions" in value and "relative_change_pct_window" in value:
            summary["relative_change_pct_window"] = value["relative_change_pct_window"]
        return summary if summary else value
    return value


def _judgment_state(judgment, now):
    """Freshness / staleness / unknown state of a T07 judgment at `now`.

    Returns {"stale": bool, "unknown": bool, "stale_reason": str|None, "unknown_reason": str|None,
             "assessed_at": str, "age_seconds": float|None}.
    """
    assessed_at = judgment.get("assessed_at")
    if now is not None and assessed_at is not None:
        if _parse_instant(assessed_at) > _parse_instant(now):
            raise protocol.CreationError(
                "lookahead_refused",
                "trend judgment assessed_at %s is after now %s" % (assessed_at, now),
            )
    stage = (judgment.get("popularity_stage") or {}).get("value")
    cells = judgment.get("dimensions") or {}
    stage_cells = [cells.get(name) for name in ("stock", "new", "momentum") if isinstance(cells.get(name), dict)]
    stale_reasons = []
    for cell in stage_cells:
        freshness = cell.get("freshness") or {}
        if freshness.get("stale") is True:
            stale_reasons.append("%s:stale" % cell.get("dimension"))
        if now is not None and freshness.get("collected_at"):
            age = (_parse_instant(now) - _parse_instant(freshness["collected_at"])).total_seconds()
            ttl = freshness.get("ttl_seconds")
            if ttl is not None and age > ttl:
                stale_reasons.append("%s:age_%ds>ttl_%ds" % (cell.get("dimension"), int(age), int(ttl)))
    stale = bool(stale_reasons) or stage == "unknown"
    unknown = stage == "unknown"
    return {
        "stale": stale,
        "unknown": unknown,
        "stale_reason": "; ".join(stale_reasons) if stale_reasons else ("popularity_stage_unknown" if stale else None),
        "unknown_reason": (judgment.get("popularity_stage") or {}).get("reason") if unknown else None,
        "assessed_at": assessed_at,
        "age_seconds": ((_parse_instant(now) - _parse_instant(assessed_at)).total_seconds()
                        if now is not None and assessed_at else None),
    }


def _trend_cells(judgment):
    cells = []
    dimensions = judgment.get("dimensions") or {}
    for name in protocol.load_protocol()["trend_injection"]["injected_dimensions"]:
        cell = dimensions.get(name)
        if not isinstance(cell, dict):
            continue
        entry = {
            "dimension": name,
            "zh": cell.get("zh"),
            "status": cell.get("status"),
            "value_summary": _value_summary(cell),
            "source": cell.get("source"),
            "source_version": cell.get("source_version"),
            "window": cell.get("window"),
            "freshness": cell.get("freshness"),
            "uncertainty": cell.get("uncertainty"),
            "counter_evidence": _dedupe(cell.get("counter_evidence")),
            "evidence_refs": list(cell.get("evidence_refs") or []),
        }
        cells.append(entry)
    return cells


def _empty_trend_context(reason, fatigue="not_injected", stage=None):
    return {
        "injected": False,
        "label": ENVIRONMENT_LABEL,
        "label_zh": ENVIRONMENT_LABEL_ZH,
        "cells": [],
        "caveats": [],
        "fatigue_risk": fatigue,
        "fatigue_calibrated_verdict": False,
        "stage": stage,
        "growth_call": None,
        "stale": False,
        "unknown": False,
        "reason": reason,
        "source": None,
        "judgment_digest": None,
    }


def _trend_context(judgment, now, protocol_doc):
    if judgment is None:
        ctx = _empty_trend_context("no_trend_judgment")
        ctx["caveats"] = ["no trend judgment supplied: brief built without trend context"]
        return ctx
    state = _judgment_state(judgment, now)
    stage = judgment.get("popularity_stage") or {}
    fatigue = judgment.get("fatigue_risk") or {}
    growth = judgment.get("growth_call") or {}
    ctx = {
        "injected": False,
        "label": ENVIRONMENT_LABEL,
        "label_zh": ENVIRONMENT_LABEL_ZH,
        "cells": [],
        "caveats": [],
        "fatigue_risk": fatigue.get("value", "unknown"),
        "fatigue_calibrated_verdict": bool(fatigue.get("calibrated_verdict")),
        "stage": stage.get("value"),
        "stage_detail": stage.get("detail"),
        "stage_label_zh": stage.get("label_zh"),
        "growth_call": growth.get("value"),
        "stale": state["stale"],
        "unknown": state["unknown"],
        "stale_reason": state["stale_reason"],
        "unknown_reason": state["unknown_reason"],
        "assessed_at": state["assessed_at"],
        "age_seconds": state["age_seconds"],
        "key": judgment.get("key"),
        "source": {
            "judgment_schema": judgment.get("schema"),
            "judgment_digest": judgment.get("judgment_digest"),
            "protocol": judgment.get("protocol"),
            "assessed_at": state["assessed_at"],
        },
        "judgment_digest": judgment.get("judgment_digest"),
        "judgment_key": judgment.get("key"),
        "judgment_assessed_at": state["assessed_at"],
        "judgment_schema": judgment.get("schema"),
        "judgment_protocol": judgment.get("protocol"),
    }
    caveats = [
        "trend context is environment only — do not override explicit requirements",
        "仅作环境信息——不得覆盖显式用户要求",
        "popularity_stage is technical expansion from supply/usage signals only; it is not public preference, not a quality proof, not demand",
    ]
    if state["unknown"]:
        ctx["reason"] = "trend_judgment_unknown"
        caveats.append("trend judgment is unknown (%s): no cells injected, nothing stated as fact" % state["unknown_reason"])
        ctx["caveats"] = caveats
        return ctx
    if state["stale"]:
        ctx["reason"] = "trend_judgment_stale"
        caveats.append("trend judgment is stale (%s): not a current verdict, no cells injected" % state["stale_reason"])
        ctx["caveats"] = caveats
        return ctx
    # Fresh and known: inject the cells as environment only.
    ctx["injected"] = True
    ctx["cells"] = _trend_cells(judgment)
    fatigue_value = ctx["fatigue_risk"]
    if fatigue_value == "unknown":
        caveats.append(
            "fatigue_risk=unknown (公众疲劳未知): not stated as fact; no calibrated fatigue verdict, "
            "so fatigue is not evidence for or against the style"
        )
    elif fatigue_value == "leads_only":
        caveats.append(
            "fatigue_risk=leads_only: uncalibrated leads only (calibrated_verdict=false), not a verdict, not stated as fact"
        )
    elif fatigue_value in ("elevated", "none_observed"):
        caveats.append("fatigue_risk=%s (calibrated_verdict=true)" % fatigue_value)
    else:
        caveats.append("fatigue_risk=%s" % fatigue_value)
    unknown_dims = [c["dimension"] for c in ctx["cells"] if c["status"] == "unknown"]
    if unknown_dims:
        caveats.append(
            "unknown dimensions with reasons (never filled with zero or inferred from supply): %s"
            % ", ".join(unknown_dims)
        )
    if growth.get("value") == "meaningful_growth":
        caveats.append(
            "growth_call=meaningful_growth is the protocol MMI numeric judgment on two supply/usage sources; "
            "it is not user preference and not quality"
        )
    for cell in ctx["cells"]:
        if cell["dimension"] == "fatigue":
            caveats.append("fatigue cell: %s" % (
                cell["value_summary"].get("unknown") if isinstance(cell["value_summary"], dict) else cell["value_summary"]
            ))
            break
    caveats.extend(_dedupe((judgment.get("fatigue_risk") or {}).get("counter_evidence"))[:2])
    ctx["caveats"] = _dedupe(caveats)
    return ctx


def _preference_view(preferences, authorized):
    """Normalize the preference input into {authorized, preferences, stored_read, stored_preferences_read, note}."""
    if isinstance(preferences, dict) and "authorized" in preferences:
        source = preferences
        return {
            "authorized": bool(source.get("authorized")) and bool(authorized),
            "preferences": list(source.get("preferences") or []) if authorized else [],
            "stored_read": bool(source.get("stored_read")) if authorized else False,
            "stored_preferences_read": int(source.get("stored_preferences_read", 0)) if authorized else 0,
            "note": source.get("excluded_reason") if not authorized else None,
        }
    items = list(preferences or [])
    return {
        "authorized": bool(authorized),
        "preferences": items if authorized else [],
        "stored_read": bool(authorized and items),
        "stored_preferences_read": len(items) if authorized else 0,
        "note": None if authorized else "profile_not_authorized: no stored preference is read",
    }


def _base_surface(preference_items, constraints):
    """The user's existing preference, preserved by default: glass if explicitly preferred and allowed."""
    if constraints.get("require_glass") and not constraints.get("no_glass") and not constraints.get("minimal"):
        return "glass"
    if constraints.get("no_glass") or constraints.get("minimal"):
        return "solid"
    for item in preference_items:
        if item.get("subject") == "glassmorphism" and item.get("polarity") == "prefer":
            return "glass"
    return "solid"


def _variant_plan(name, base_surface, trend_injected, stage, constraints, zh, intent):
    """One planned variant: what surface direction it takes, before the constraint check."""
    if name == "continue":
        return {"name": "continue", "zh": zh, "intent": intent, "surface_intent": base_surface,
                "trend_cue": False}
    if name == "elevate":
        return {"name": "elevate", "zh": zh, "intent": intent, "surface_intent": base_surface,
                "trend_cue": False}
    # explore: try the environment cue when the trend context is injected and growing, else a
    # neutral alternative; it is still checked against every explicit requirement below.
    if constraints.get("require_glass") and not constraints.get("no_glass") and not constraints.get("minimal"):
        # the user explicitly asked to keep the glass look: an explore variant explores a different
        # glass treatment, never a solid one
        return {"name": "explore", "zh": zh, "intent": intent, "surface_intent": "glass",
                "trend_cue": bool(trend_injected and stage in ("growing", "mainstream"))}
    if trend_injected and stage == "growing":
        return {"name": "explore", "zh": zh, "intent": intent, "surface_intent": "trend_glass",
                "trend_cue": True}
    return {"name": "explore", "zh": zh, "intent": intent, "surface_intent": "solid_alt",
            "trend_cue": False}


def _variant_violations(plan, constraints):
    """Explicit-requirement check for a planned variant (before any descriptor exists)."""
    violations = []
    surface = plan["surface_intent"]
    if surface in ("solid", "solid_alt") and constraints.get("require_glass") and not constraints.get("no_glass"):
        violations.append({
            "rule": "require_glass",
            "detail": "variant %r proposes a solid surface while explicit requirements ask to keep the glass look" % plan["name"],
            "source": constraints_mod._source_for(constraints, "require_glass"),
        })
    if surface in ("glass", "trend_glass"):
        if constraints.get("no_glass"):
            violations.append({
                "rule": "no_glass",
                "detail": "variant %r proposes a glass surface (%s) while explicit requirements forbid glass/blur"
                          % (plan["name"], surface),
                "source": constraints_mod._source_for(constraints, "no_glass"),
            })
        if constraints.get("minimal"):
            violations.append({
                "rule": "minimal",
                "detail": "variant %r proposes a glass surface while the task says keep it minimal" % plan["name"],
                "source": constraints_mod._source_for(constraints, "minimal"),
            })
    return violations


def constraint_adherence(brief, task):
    """Check a brief against its task: explicit requirements verbatim and no variant contradicts a constraint.

    Returns {"ok": bool, "problems": [...], "dropped_variants": [...], "variants_checked": int}.
    """
    problems = []
    explicit = brief.get("explicit_requirements") or []
    for index, requirement in enumerate(task.get("explicit_requirements") or []):
        if requirement not in explicit:
            problems.append("explicit requirement #%d not verbatim in the brief: %r" % (index, requirement))
    constraints = brief.get("constraints") or {}
    for variant in brief.get("variants") or []:
        for violation in _variant_violations(variant, constraints):
            problems.append("variant %r contradicts %s: %s" % (variant.get("name"), violation["rule"], violation["detail"]))
    for dropped in brief.get("dropped_variants") or []:
        if dropped.get("violates_explicit_requirement") is not True:
            problems.append("dropped variant %r is not flagged violates_explicit_requirement" % dropped.get("name"))
    if brief.get("constraint_conflict") and brief.get("variants"):
        problems.append("constraint conflict must not produce variants")
    return {
        "ok": not problems,
        "problems": problems,
        "dropped_variants": list(brief.get("dropped_variants") or []),
        "variants_checked": len(brief.get("variants") or []),
    }


def build_brief(task, trend_judgment=None, preferences=None, playbook=None, mode="plain", *,
                now=None, protocol_doc=None, playbook_info=None, word_budget=None):
    """Build the structured brief for one task (see module docstring)."""
    if mode not in MODES:
        raise protocol.CreationError("invalid_mode", "mode must be one of %r, got %r" % (MODES, mode))
    protocol_doc = protocol_doc or protocol.load_protocol()
    requested_mode = mode
    task_profile_authorized = task.get("profile_authorized", True) is not False
    pref_input = preferences
    pref_authorized = task_profile_authorized
    if isinstance(pref_input, dict) and "authorized" in pref_input:
        pref_authorized = pref_authorized and bool(pref_input.get("authorized"))
    pref_view = _preference_view(pref_input, pref_authorized)

    # No-profile path: forced when the profile is not authorized, whatever mode was requested.
    if mode != "no_profile" and not pref_view["authorized"]:
        mode = "no_profile"
    if mode == "no_profile":
        pref_view = {
            "authorized": False,
            "preferences": [],
            "stored_read": False,
            "stored_preferences_read": 0,
            "note": "no_profile: brief built from the current task's explicit constraints only; "
                    "no stored preferences read; no inferred trends used as preference",
        }

    # Playbook selection (domain playbook by task domain/tags; generic fallback with a reason).
    if playbook_info is not None:
        info = dict(playbook_info)
    elif isinstance(playbook, dict) and "playbook" in playbook and "name" in playbook:
        info = dict(playbook)
    elif isinstance(playbook, dict) and playbook.get("schema") == playbook_mod.PLAYBOOK_SCHEMA:
        info = {"playbook": playbook, "name": playbook["name"], "fallback": playbook["name"] == playbook_mod.FALLBACK_NAME,
                "fallback_reason": playbook_mod.FALLBACK_REASON if playbook["name"] == playbook_mod.FALLBACK_NAME else None,
                "matched_on": []}
    elif isinstance(playbook, str):
        info = {"playbook": playbook_mod.load_playbook(playbook), "name": playbook, "fallback": False,
                "fallback_reason": None, "matched_on": []}
    else:
        info = playbook_mod.select_playbook(task)
    book = info["playbook"]

    explicit_requirements = list(task.get("explicit_requirements") or [])
    preference_items = pref_view["preferences"] if mode != "no_profile" else []
    constraints = constraints_mod.constraints_from_task(task, preference_items)
    conflict = bool(constraints.get("require_glass") and constraints.get("no_glass"))

    important = playbook_mod.is_important(task, protocol_doc)
    variant_names = protocol_doc["playbook"]["variants"]["important" if important else "routine"]

    trend_context = _empty_trend_context("not_injected")
    if mode == "trend":
        trend_context = _trend_context(trend_judgment, now, protocol_doc)
    elif mode == "plain":
        trend_context = _empty_trend_context("plain_mode_no_trend_context")
    else:
        trend_context = _empty_trend_context("no_profile_no_trend_context")

    variants = []
    dropped = []
    if conflict:
        dropped.append({
            "name": "continue", "violates_explicit_requirement": True, "rule": "constraint_conflict",
            "detail": "explicit requirements both require and forbid glass: %s" % (
                "; ".join(s["source"] for s in constraints.get("sources") or []
                          if s["constraint"] in ("no_glass", "require_glass"))
            ),
            "source": "task.explicit_requirements",
        })
    else:
        base_surface = _base_surface(preference_items, constraints)
        for name in variant_names:
            meta = book["variants"][name]
            plan = _variant_plan(name, base_surface, trend_context.get("injected"), trend_context.get("stage"),
                                 constraints, meta.get("zh", name), meta.get("intent", ""))
            violations = _variant_violations(plan, constraints)
            if violations:
                dropped.append({
                    "name": name,
                    "zh": plan["zh"],
                    "intent": plan["intent"],
                    "surface_intent": plan["surface_intent"],
                    "violates_explicit_requirement": True,
                    "rule": violations[0]["rule"],
                    "detail": violations[0]["detail"],
                    "source": violations[0]["source"],
                    "violations": violations,
                })
                continue
            variants.append(plan)

    brief = {
        "schema": "harness.taste.creation.brief/v1",
        "task_id": task["id"],
        "mode": mode,
        "requested_mode": requested_mode,
        "domain": task.get("domain"),
        "scene": task.get("scene", task.get("domain")),
        "audience": task.get("audience"),
        "lifetime": task.get("lifetime"),
        "usage_frequency": task.get("usage_frequency"),
        "explicit_requirements": explicit_requirements,
        "constraints": constraints,
        "constraint_conflict": conflict,
        "preferences": pref_view["preferences"],
        "profile": {
            "authorized": pref_view["authorized"],
            "stored_read": pref_view["stored_read"],
            "stored_preferences_read": pref_view["stored_preferences_read"],
            "note": pref_view["note"],
            "path": "no_profile" if mode == "no_profile" else "profile",
        },
        "playbook": {
            "name": info["name"],
            "title": book["title"],
            "fallback": bool(info.get("fallback")),
            "fallback_reason": info.get("fallback_reason"),
            "matched_on": info.get("matched_on", []),
            "audience": book["audience"],
            "lifetime": book["lifetime"],
            "usage_frequency": book["usage_frequency"],
            "rule_ids": [rule["id"] for rule in book["rules"]],
            "rules": [{"id": rule["id"], "zh": rule["zh"], "en": rule["en"]} for rule in book["rules"]],
        },
        "important": important,
        "importance_reason": "importance=high" if task.get("importance") == "high" else (
            "brand_critical=true" if task.get("brand_critical") else "routine"),
        "trend_context": trend_context,
        "variants": variants,
        "dropped_variants": dropped,
        "variants_status": "conflict" if conflict else ("ok" if variants else "no_valid_variant"),
        "word_budget": dict(word_budget or DEFAULT_WORD_BUDGET),
        "synthetic": True,
    }
    check = constraint_adherence(brief, task)
    if not check["ok"]:
        raise protocol.CreationError("constraint_adherence_failed", "; ".join(check["problems"]))
    return brief

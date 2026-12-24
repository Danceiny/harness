#!/usr/bin/env python3
"""Taste RSI T08 (#148): per-scene exposure, recency decay, confidence, rejection signal and
fatigue assessment.

Pure functions over record dicts: no store, no network, no model calls, no wall clock (every
function takes an explicit `now` instant). Python 3.9 compatible, standard library only.

Rules frozen in this module:
- Only events whose `counts_as_exposure` is true (i.e. `action == "shown"`) count as exposure.
  `generated` (produced but never displayed), `selected`, `modified` and `rejected` never add to
  exposure.
- Weight of one event at `now` is `0.5 ** (age_days / half_life_days)`; events after `now` are
  ignored (no lookahead).
- `rejected` events are a negative preference signal for that subject; they never modify a
  professional judgment record (professional aesthetic evaluation lives apart).
- Brand consistency (`brand_consistent: true`, the work follows the brand's own style
  guide/standard) is never fatigue by itself: repeated consistent brand styling raises exposure
  but cannot set the fatigue flag.
"""
from __future__ import annotations

from .model import (
    DEFAULT_HALF_LIFE_DAYS,
    PreferenceError,
    canonical_digest,
    parse_instant,
)

# Penalty multiplier applied to an inferred preference's confidence per rejection observed after
# it was created (within the same isolated namespace).
REJECTION_PENALTY = 0.5

# Confidence used for an exploration candidate opened by `reexplore`: deliberately low so it
# never acts as a strong preference; it sits below the default `min_confidence` threshold.
EXPLORATION_CONFIDENCE = 0.1

# Confidence for an inferred preference from n observations: n / (n + prior).
CONFIDENCE_PRIOR = 2.0

# Exposure thresholds used by `assess_fatigue`.
FATIGUE_MIN_EXPOSURE = 3.0
FATIGUE_MIN_NON_BRAND_EXPOSURE = 3.0

_NO_LOOKAHEAD_RULE = (
    "events with shown_at after now are ignored; only shown events count as exposure; "
    "rejected events are a negative preference signal; brand-consistent repeats never flag fatigue"
)


def _now(now):
    if now is None:
        raise PreferenceError("missing_clock", "every exposure decision needs an explicit `now` (no wall clock)")
    return parse_instant(now)


def _half_life(event_or_rule, half_life_days=None):
    if half_life_days is not None:
        if half_life_days <= 0:
            raise PreferenceError("invalid_schema", "half_life_days must be positive")
        return float(half_life_days)
    rule = event_or_rule.get("decay") if isinstance(event_or_rule, dict) else None
    if isinstance(rule, dict) and rule.get("half_life_days"):
        return float(rule["half_life_days"])
    return float(DEFAULT_HALF_LIFE_DAYS)


def decay_factor(age_days, half_life_days=DEFAULT_HALF_LIFE_DAYS):
    """Exponential decay weight: 1 at age 0, 0.5 after one half-life. Negative ages are 1."""
    if half_life_days is None or half_life_days <= 0:
        return 1.0
    if age_days <= 0:
        return 1.0
    return 0.5 ** (float(age_days) / float(half_life_days))


def event_weight(event, now, half_life_days=None):
    """Recency weight of one exposure event at `now`. Zero when the event is after `now`."""
    now_dt = _now(now)
    shown = parse_instant(event["shown_at"])
    if shown > now_dt:
        return 0.0
    age_days = (now_dt - shown).total_seconds() / 86400.0
    return decay_factor(age_days, _half_life(event, half_life_days))


def counts_as_exposure(event):
    """Only an actually shown event counts as exposure (the stored flag and action must agree)."""
    return event.get("counts_as_exposure") is True and event.get("action") == "shown"


def _matches(event, subject, scene, now_dt):
    if event.get("subject") != subject:
        return False
    if scene is not None and event.get("scene") != scene:
        return False
    shown = parse_instant(event["shown_at"])
    return shown <= now_dt


def exposure_events(events, subject, scene, now):
    """The exposure-counting events for (subject, scene) that happened at or before `now`."""
    now_dt = _now(now)
    return [e for e in events if counts_as_exposure(e) and _matches(e, subject, scene, now_dt)]


def exposure_score(subject, scene, now, events, half_life_days=None):
    """Recency-weighted recent exposure for (subject, scene): sum of shown-event weights at `now`.

    Generated-but-not-shown items, selections, modifications and rejections contribute 0.
    """
    now_dt = _now(now)
    total = 0.0
    for event in exposure_events(events, subject, scene, now_dt):
        total += event_weight(event, now_dt, half_life_days)
    return round(total, 6)


def exposure_count(subject, scene, now, events):
    """Plain count of shown exposure events at or before `now` (no decay)."""
    now_dt = _now(now)
    return len(exposure_events(events, subject, scene, now_dt))


def rejection_signal(subject, scene, now, events, half_life_days=None):
    """Weighted negative preference signal from `rejected` events for (subject, scene).

    Returns `{"weighted": float, "count": int, "reasons": [{"at", "reason", "ref"}]}`.
    This is a signal about the *user's preference* only; it never touches a professional
    judgment record.
    """
    now_dt = _now(now)
    weighted = 0.0
    count = 0
    reasons = []
    for event in events:
        if event.get("action") != "rejected":
            continue
        if not _matches(event, subject, scene, now_dt):
            continue
        count += 1
        weighted += event_weight(event, now_dt, half_life_days)
        reasons.append(
            {
                "at": event["shown_at"],
                "reason": event.get("reason") or unknown_reason("no_reason"),
                "ref": (event.get("source") or {}).get("ref"),
            }
        )
    return {"weighted": round(weighted, 6), "count": count, "reasons": reasons}


def unknown_reason(reason):
    return {"unknown": reason}


def confidence_from_observations(n, prior=CONFIDENCE_PRIOR):
    """Confidence for an inferred preference from n independent observations: n / (n + prior).

    0 observations -> 0.0 (not a preference yet); monotonic in n; never above 1.0.
    """
    if n < 0:
        raise PreferenceError("invalid_schema", "observation count cannot be negative")
    if n == 0:
        return 0.0
    return round(float(n) / (float(n) + float(prior)), 6)


def effective_confidence(preference, now, rejections=0):
    """Confidence of an inferred preference at `now`: base * time decay * rejection penalty.

    `rejections` is the number of `rejected` events observed for this subject after the
    preference was created (and at or before `now`), in the same isolated namespace.
    Returns 0.0 for non-inferred preferences (they carry no confidence).
    """
    base = preference.get("confidence")
    if base is None:
        return 0.0
    now_dt = _now(now)
    created = parse_instant(preference["created_at"])
    age_days = max(0.0, (now_dt - created).total_seconds() / 86400.0)
    half_life = (preference.get("decay") or {}).get("half_life_days")
    factor = decay_factor(age_days, half_life or DEFAULT_HALF_LIFE_DAYS)
    penalty = REJECTION_PENALTY ** int(rejections)
    return round(float(base) * factor * penalty, 6)


def rejections_since(preference, events, now):
    """Count `rejected` events for this preference's subject, after it was created, at or before `now`.

    Only events in the same isolated scope/owner/project are considered; a rejection from another
    user or project never lowers this preference's confidence.
    """
    now_dt = _now(now)
    created = parse_instant(preference["created_at"])
    scenes = set(preference.get("scenes") or [])
    count = 0
    for event in events:
        if event.get("action") != "rejected" or event.get("subject") != preference["subject"]:
            continue
        if event.get("scope") != preference.get("scope"):
            continue
        if event.get("owner_id") != preference.get("owner_id"):
            continue
        if event.get("project_id") != preference.get("project_id"):
            continue
        if scenes and "*" not in scenes and event.get("scene") not in scenes:
            continue
        shown = parse_instant(event["shown_at"])
        if shown > created and shown <= now_dt:
            count += 1
    return count


def preference_decay_state(preference, now, rejections=0, min_confidence=None):
    """Where a preference stands at `now`: state plus the numbers behind it.

    States: `revoked`, `expired` (expires_at <= now), `decayed` (inferred confidence fell below
    the effective threshold), `active`.
    """
    now_dt = _now(now)
    state = {"state": "active", "expires_at": preference.get("expires_at"), "revoked": bool(preference.get("revoked"))}
    if preference.get("revoked"):
        state["state"] = "revoked"
        state["revoked_at"] = preference.get("revoked_at")
        state["revoked_reason"] = preference.get("revoked_reason")
        return state
    expires_at = preference.get("expires_at")
    if expires_at is not None and parse_instant(expires_at) <= now_dt:
        state["state"] = "expired"
        return state
    if preference.get("kind") == "inferred_preference":
        confidence = effective_confidence(preference, now, rejections)
        decay = preference.get("decay") or {}
        threshold = decay.get("min_confidence")
        if threshold is None:
            threshold = min_confidence if min_confidence is not None else 0.2
        state["confidence"] = preference.get("confidence")
        state["effective_confidence"] = confidence
        state["min_confidence"] = threshold
        state["decay_factor"] = round(
            decay_factor(
                max(0.0, (now_dt - parse_instant(preference["created_at"])).total_seconds() / 86400.0),
                decay.get("half_life_days") or DEFAULT_HALF_LIFE_DAYS,
            ),
            6,
        )
        state["rejections"] = int(rejections)
        if confidence < threshold:
            state["state"] = "decayed"
    return state


def professional_score(judgments, subject):
    """The independent professional evaluation of a work: latest judgment score + record digest.

    `judgments` is a list of `harness.taste.professional_judgment/v1` records. Returns
    `{"score": ..., "judgment_id": ..., "digest": ..., "metric": ...}` or `{"unknown": ...}`
    when no judgment exists (never 0).
    """
    mine = [j for j in judgments if j.get("subject") == subject]
    if not mine:
        return {"unknown": "no_professional_judgment_for_subject"}
    mine.sort(key=lambda j: parse_instant(j["recorded_at"]))
    latest = mine[-1]
    return {
        "subject": subject,
        "metric": latest["metric"],
        "score": latest["score"],
        "judgment_id": latest["id"],
        "digest": canonical_digest(latest),
        "judges": list(latest["judges"]),
        "blind": bool(latest.get("blind")),
    }


def user_preference_signal(subject, scene, now, events, preferences=()):
    """What the user's own signals say about (subject, scene): exposure, rejections and an
    explicit/inferred avoid preference. Entirely separate from professional judgment."""
    score = exposure_score(subject, scene, now, events)
    rejection = rejection_signal(subject, scene, now, events)
    avoids = [
        p
        for p in preferences
        if p.get("subject") == subject and p.get("polarity") == "avoid" and not p.get("revoked")
    ]
    return {
        "subject": subject,
        "scene": scene,
        "exposure_score": score,
        "rejection": rejection,
        "explicit_avoid": bool(avoids),
        "negative": bool(rejection["count"] > 0 or avoids),
    }


def assess_fatigue(subject, scene, now, events, min_exposure=FATIGUE_MIN_EXPOSURE, half_life_days=None):
    """Assess whether recent exposure has become fatigue for (subject, scene).

    Conservative by construction:
    - no exposure -> `status: "unknown"` (never 0, never fatigued);
    - exposure is split into brand-consistent (`brand_consistent: true`) and the rest;
      brand-consistent repeats never count towards the fatigue basis;
    - fatigue is flagged only when the non-brand-consistent exposure weight reaches
      `min_exposure` AND at least one explicit `rejected` event exists at or before `now`.
      Repeated exposure alone never sets the flag.
    """
    now_dt = _now(now)
    all_events = list(events)
    shown = [e for e in all_events if counts_as_exposure(e) and _matches(e, subject, scene, now_dt)]
    if not shown:
        return {
            "subject": subject,
            "scene": scene,
            "flagged": False,
            "status": "unknown",
            "unknown": "no_exposure_events",
            "exposure_score": 0.0,
            "rule": _NO_LOOKAHEAD_RULE,
        }
    brand = [e for e in shown if e.get("brand_consistent") is True]
    non_brand = [e for e in shown if e.get("brand_consistent") is not True]
    brand_score = round(sum(event_weight(e, now_dt, half_life_days) for e in brand), 6)
    non_brand_score = round(sum(event_weight(e, now_dt, half_life_days) for e in non_brand), 6)
    total = round(brand_score + non_brand_score, 6)
    rejection = rejection_signal(subject, scene, now_dt, all_events)
    out = {
        "subject": subject,
        "scene": scene,
        "flagged": False,
        "exposure_score": total,
        "brand_consistent_exposure": brand_score,
        "non_brand_exposure": non_brand_score,
        "brand_consistent_events": len(brand),
        "non_brand_events": len(non_brand),
        "rejection_weight": rejection["weighted"],
        "rejection_count": rejection["count"],
        "rule": _NO_LOOKAHEAD_RULE,
    }
    if non_brand_score < min_exposure:
        if not non_brand:
            out["status"] = "brand_consistent_only"
            out["reason"] = "brand_consistent_styling_is_not_fatigue_by_itself"
        else:
            out["status"] = "below_threshold"
            out["reason"] = "non_brand_consistent_exposure_below_threshold"
        return out
    if rejection["count"] == 0:
        out["status"] = "no_explicit_rejection"
        out["reason"] = "exposure_without_explicit_rejection_is_not_fatigue"
        return out
    out["flagged"] = True
    out["status"] = "fatigued"
    out["reason"] = "non_brand_consistent_exposure_with_explicit_rejection"
    return out

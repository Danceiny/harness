#!/usr/bin/env python3
"""Taste RSI T08 (#148): preference / exposure / professional-judgment record model.

Standard library only (Python 3.9 compatible). No network, no model calls, no wall clock
(instants are always passed in), never the real ~/.harness.

Reuses T01's offline validator (`experiments/taste/taste.py`) without modifying it: its
hand-written JSON Schema subset checker (`SchemaChecker`), `canonical_digest`, `unknown`,
`private_content_hits`. T01's `validate_record` dispatches only the five T01 schema ids, so the
T08 records are validated by `validate_record` below on the same `SchemaChecker`; the shared
helpers are called directly, never copied.
"""
from __future__ import annotations

import copy
import json
import os
import sys
from datetime import datetime, timezone

HERE = os.path.dirname(os.path.abspath(__file__))
SCHEMA_DIR = os.path.join(HERE, "schema")
TASTE_DIR = os.path.dirname(HERE)
if TASTE_DIR not in sys.path:
    sys.path.insert(0, TASTE_DIR)

import taste  # noqa: E402


class PreferenceError(taste.TasteError):
    """A named refusal: `code` is a stable, assertable error code.

    Subclasses T01's `TasteError` so a caller catching either class sees the refusal.
    """


# Reused from T01 unchanged.
canonical_json = taste.canonical_json
canonical_bytes = taste.canonical_bytes
canonical_digest = taste.canonical_digest
unknown = taste.unknown
is_unknown = taste.is_unknown
private_content_hits = taste.private_content_hits
sha256_hex = taste.sha256_hex

SCHEMA_FILES = {
    "harness.taste.preference/v1": "preference.json",
    "harness.taste.exposure/v1": "exposure.json",
    "harness.taste.professional_judgment/v1": "professional_judgment.json",
    "harness.taste.exploration/v1": "exploration.json",
}

RECORD_KINDS = {
    "harness.taste.preference/v1": "preference",
    "harness.taste.exposure/v1": "exposure",
    "harness.taste.professional_judgment/v1": "professional_judgment",
    "harness.taste.exploration/v1": "exploration",
}

# The four preference kinds, kept apart: own kind value, own file, never rewritten into each other.
PREFERENCE_KINDS = (
    "explicit_requirement",
    "task_constraint",
    "project_standard",
    "inferred_preference",
)
KIND_ORDER = {kind: index for index, kind in enumerate(PREFERENCE_KINDS)}

POLARITIES = ("prefer", "avoid")
SCOPES = ("user", "project", "public_sample")
# Only an actually displayed item counts as exposure; `generated` was produced but never shown.
EXPOSURE_ACTIONS = ("shown", "selected", "modified", "rejected", "generated")
PERSONAL_SOURCE_KINDS = ("inbox_feedback", "user_message", "choice", "modification", "rejection")

DEFAULT_HALF_LIFE_DAYS = 30.0
DEFAULT_MIN_CONFIDENCE = 0.2

_CHECKERS = {}


def parse_instant(value):
    """RFC 3339 instant with offset (or an aware datetime) -> aware UTC datetime. Raises PreferenceError."""
    if isinstance(value, datetime):
        if value.tzinfo is None:
            raise PreferenceError("invalid_instant", "naive datetime has no offset")
        return value.astimezone(timezone.utc)
    try:
        return taste.parse_instant(value)
    except taste.TasteError as exc:
        raise PreferenceError(exc.code, exc.message)


def format_instant(dt):
    """Aware datetime -> canonical UTC instant string `YYYY-MM-DDTHH:MM:SSZ`."""
    if dt.tzinfo is None:
        raise PreferenceError("invalid_instant", "naive datetime")
    return dt.astimezone(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def require_now(now):
    if now is None:
        raise PreferenceError("missing_clock", "every decision needs an explicit `now` (no wall clock)")
    return parse_instant(now)


def days_between(earlier, later):
    """Days from earlier to later (both aware or RFC 3339 strings)."""
    if isinstance(earlier, str):
        earlier = parse_instant(earlier)
    if isinstance(later, str):
        later = parse_instant(later)
    return (later - earlier).total_seconds() / 86400.0


def _checker(schema_id):
    if schema_id not in SCHEMA_FILES:
        raise PreferenceError("unknown_schema", "unknown schema id %r" % (schema_id,))
    if schema_id not in _CHECKERS:
        _CHECKERS[schema_id] = taste.SchemaChecker(os.path.join(SCHEMA_DIR, SCHEMA_FILES[schema_id]))
    return _CHECKERS[schema_id]


def _require(condition, code, message):
    if not condition:
        raise PreferenceError(code, message)


def _scan_private(doc):
    """Private-looking content is refused in every stored record; public samples get the T01 code."""
    hits = private_content_hits(doc)
    if not hits:
        return
    if doc.get("scope") == "public_sample":
        raise PreferenceError(
            "private_data_in_public",
            "private-looking content in a public sample: %s" % "; ".join(hits[:5]),
        )
    raise PreferenceError(
        "private_data_refused",
        "private-looking content in a preference record: %s" % "; ".join(hits[:5]),
    )


def validate_record(doc, kind=None):
    """Validate one T08 record (schema + cross-field rules). Returns the schema id.

    Refusal codes: invalid_schema, unauthorized, inferred_without_source, confidence_out_of_range,
    kind_mismatch, private_data_in_public, private_data_refused, exposure_flag_mismatch,
    cross_project, cross_scope, public_sample_not_synthetic, expiry_before_created,
    revocation_inconsistent, judgment_not_independent, future_record.
    """
    if not isinstance(doc, dict):
        raise PreferenceError("invalid_schema", "record is not a JSON object")
    schema_id = doc.get("schema")
    if schema_id not in SCHEMA_FILES:
        raise PreferenceError("invalid_schema", "missing or unknown schema: %r" % (schema_id,))
    if kind is not None and RECORD_KINDS[schema_id] != kind:
        raise PreferenceError("invalid_schema", "expected %s, got %s" % (kind, schema_id))
    errors = _checker(schema_id).check(doc)
    if errors:
        raise PreferenceError("invalid_schema", "; ".join(errors[:8]))
    _scan_private(doc)
    record_kind = RECORD_KINDS[schema_id]
    if record_kind == "preference":
        _validate_preference(doc)
    elif record_kind == "exposure":
        _validate_exposure(doc)
    elif record_kind == "professional_judgment":
        _validate_judgment(doc)
    elif record_kind == "exploration":
        _validate_exploration(doc)
    return schema_id


def _validate_common_scope(doc):
    scope = doc["scope"]
    if scope == "public_sample":
        _require(doc["owner_id"] == "public", "cross_scope", "a public sample record must have owner_id=public")
        _require(doc["project_id"] is None, "cross_scope", "a public sample record must have project_id=null")
        _require(doc.get("synthetic") is True, "public_sample_not_synthetic", "public sample records must be synthetic=true")
    elif scope == "user":
        _require(doc["owner_id"] != "public", "cross_scope", "a user-scope record cannot be owned by 'public'")
        _require(doc["project_id"] is not None, "cross_scope", "a user-scope record needs a project_id (a slug or '*')")
    else:  # project
        _require(doc["project_id"] not in (None, "*"), "cross_scope", "a project-scope record needs a concrete project_id")
        _require(doc["owner_id"] != "public", "cross_scope", "a project-scope record needs an owner, not 'public'")
        _require(doc["owner_id"] == doc["project_id"], "cross_scope", "a project-scope record is owned by the project itself (owner_id == project_id)")


def _validate_authorization(doc):
    _require(doc.get("authorized") is True, "unauthorized", "a stored record requires authorized=true")
    ref = doc.get("authorization_ref")
    _require(isinstance(ref, str) and bool(ref.strip()), "unauthorized", "an authorized record needs a non-empty authorization_ref")


def _validate_preference(doc):
    _validate_common_scope(doc)
    _validate_authorization(doc)
    kind = doc["kind"]
    created = parse_instant(doc["created_at"])
    expires = doc.get("expires_at")
    if expires is not None:
        _require(parse_instant(expires) > created, "expiry_before_created", "expires_at must be later than created_at")
    decay = doc["decay"]
    confidence = doc.get("confidence")
    task_id = doc.get("task_id")
    if kind == "inferred_preference":
        _require(
            confidence is not None and isinstance(confidence, (int, float)) and not isinstance(confidence, bool)
            and 0.0 <= confidence <= 1.0,
            "inferred_without_source",
            "an inferred preference needs a numeric confidence in 0..1 and a source",
        )
        _require(
            decay["mode"] == "exponential" and decay.get("half_life_days") not in (None, 0),
            "inferred_without_source",
            "an inferred preference needs exponential decay with a positive half_life_days",
        )
        _require(task_id is None, "kind_mismatch", "inferred_preference must not carry a task_id")
    else:
        _require(confidence is None, "kind_mismatch", "only inferred_preference carries a confidence; %s must not" % kind)
    if kind == "task_constraint":
        _require(task_id is not None, "kind_mismatch", "task_constraint needs a task_id")
    else:
        _require(task_id is None, "kind_mismatch", "only task_constraint carries a task_id (%s)" % kind)
    if doc["scope"] == "public_sample":
        _require(
            doc["source"]["kind"] not in PERSONAL_SOURCE_KINDS,
            "private_data_in_public",
            "a public sample must not carry a personal source (feedback/message/choice/rejection)",
        )
    if doc["revoked"]:
        _require(doc.get("revoked_at") is not None, "revocation_inconsistent", "revoked=true needs revoked_at")
        _require(bool(doc.get("revoked_reason")), "revocation_inconsistent", "revoked=true needs revoked_reason")
    else:
        _require(doc.get("revoked_at") is None and doc.get("revoked_reason") is None, "revocation_inconsistent", "revoked=false must not carry revoked_at/revoked_reason")


def _validate_exposure(doc):
    _validate_common_scope(doc)
    _validate_authorization(doc)
    action = doc["action"]
    expected = action == "shown"
    _require(
        doc["counts_as_exposure"] is expected,
        "exposure_flag_mismatch",
        "only action=shown counts as exposure; %s must have counts_as_exposure=%s" % (action, expected),
    )
    if action == "rejected":
        _require(bool(doc.get("reason")), "invalid_schema", "a rejected exposure needs a reason")
    if doc["scope"] == "project" or (doc["scope"] == "user" and doc["project_id"] != "*"):
        _require(
            doc["context"]["project"] == doc["project_id"],
            "cross_project",
            "exposure context.project %r must match project_id %r" % (doc["context"]["project"], doc["project_id"]),
        )
    if doc["scope"] == "public_sample":
        _require(
            doc["source"]["kind"] not in PERSONAL_SOURCE_KINDS,
            "private_data_in_public",
            "a public sample must not carry a personal source",
        )
    decay = doc["decay"]
    if decay["mode"] == "exponential":
        _require(decay.get("half_life_days") not in (None, 0), "invalid_schema", "exponential decay needs half_life_days > 0")
    confidence = doc.get("confidence")
    if confidence is not None:
        _require(0.0 <= confidence <= 1.0, "confidence_out_of_range", "confidence %r outside 0..1" % (confidence,))


def _validate_judgment(doc):
    parse_instant(doc["recorded_at"])
    for judge in doc["judges"]:
        _require(
            not judge.lower().startswith("user:") and judge != "self",
            "judgment_not_independent",
            "professional judgment judges must be independent of the user (got %r)" % (judge,),
        )


def _validate_exploration(doc):
    _validate_common_scope(doc)
    opened = parse_instant(doc["opened_at"])
    closed = doc.get("closed_at")
    if closed is not None:
        _require(parse_instant(closed) >= opened, "invalid_schema", "closed_at must not be before opened_at")


# --- record builders (deterministic ids, no wall clock) --------------------------------------

def _id_for(prefix, body):
    return "%s-%s" % (prefix, canonical_digest(body)[:12])


def _clean(doc):
    """Drop unset optional fields so the record is explicit and stable."""
    return {key: value for key, value in doc.items() if value is not None or key in _NULLABLE_FIELDS}


_NULLABLE_FIELDS = {
    "confidence", "task_id", "authorization_ref", "expires_at", "revoked_at", "revoked_reason",
    "reason", "project_id", "closed_at", "revoked_preference_id",
}


def make_preference(
    *,
    subject,
    kind,
    polarity,
    source,
    scope,
    owner_id,
    project_id,
    scenes,
    authorization_ref,
    created_at,
    authorized=True,
    expires_at=None,
    decay=None,
    revoked=False,
    revoked_at=None,
    revoked_reason=None,
    task_id=None,
    confidence=None,
    reason=None,
    synthetic=True,
    notes=None,
    record_id=None,
):
    """Build a `harness.taste.preference/v1` record (not yet stored)."""
    if kind == "inferred_preference":
        if decay is None:
            decay = {"mode": "exponential", "half_life_days": DEFAULT_HALF_LIFE_DAYS, "min_confidence": DEFAULT_MIN_CONFIDENCE}
        elif decay.get("half_life_days") in (None, 0):
            decay = dict(decay, mode="exponential", half_life_days=DEFAULT_HALF_LIFE_DAYS)
    elif kind == "task_constraint" and decay is None:
        decay = {"mode": "none", "half_life_days": None}
    elif decay is None:
        decay = {"mode": "none", "half_life_days": None}
    doc = {
        "schema": "harness.taste.preference/v1",
        "subject": subject,
        "kind": kind,
        "polarity": polarity,
        "source": source,
        "confidence": confidence,
        "scope": scope,
        "owner_id": owner_id,
        "project_id": project_id,
        "scenes": list(scenes),
        "task_id": task_id,
        "authorized": bool(authorized),
        "authorization_ref": authorization_ref,
        "created_at": created_at,
        "expires_at": expires_at,
        "decay": decay,
        "revoked": bool(revoked),
        "revoked_at": revoked_at,
        "revoked_reason": revoked_reason,
        "reason": reason,
        "synthetic": bool(synthetic),
    }
    if notes is not None:
        doc["notes"] = notes
    if record_id is None:
        body = dict(doc)
        body.pop("notes", None)
        record_id = _id_for("P", body)
    doc["id"] = record_id
    return doc


def make_exposure(
    *,
    subject,
    scene,
    shown_at,
    action,
    scope,
    owner_id,
    project_id,
    context,
    authorization_ref,
    source,
    authorized=True,
    reason=None,
    counts_as_exposure=None,
    decay=None,
    confidence=None,
    brand_consistent=False,
    synthetic=True,
    notes=None,
    record_id=None,
):
    """Build a `harness.taste.exposure/v1` record (not yet stored)."""
    if counts_as_exposure is None:
        counts_as_exposure = action == "shown"
    if decay is None:
        decay = {"mode": "exponential", "half_life_days": DEFAULT_HALF_LIFE_DAYS}
    doc = {
        "schema": "harness.taste.exposure/v1",
        "subject": subject,
        "scene": scene,
        "shown_at": shown_at,
        "action": action,
        "reason": reason,
        "counts_as_exposure": bool(counts_as_exposure),
        "scope": scope,
        "owner_id": owner_id,
        "project_id": project_id,
        "context": dict(context),
        "confidence": confidence,
        "decay": decay,
        "brand_consistent": bool(brand_consistent),
        "source": source,
        "authorized": bool(authorized),
        "authorization_ref": authorization_ref,
        "synthetic": bool(synthetic),
    }
    if notes is not None:
        doc["notes"] = notes
    if record_id is None:
        body = dict(doc)
        body.pop("notes", None)
        record_id = _id_for("E", body)
    doc["id"] = record_id
    return doc


def make_judgment(
    *,
    subject,
    metric,
    score,
    judges,
    blind,
    basis,
    recorded_at,
    source,
    synthetic=True,
    notes=None,
    record_id=None,
):
    """Build a `harness.taste.professional_judgment/v1` record: independent of user preference."""
    doc = {
        "schema": "harness.taste.professional_judgment/v1",
        "subject": subject,
        "metric": metric,
        "score": score,
        "score_scale": "0-100",
        "judges": list(judges),
        "blind": bool(blind),
        "basis": basis,
        "recorded_at": recorded_at,
        "source": source,
        "synthetic": bool(synthetic),
    }
    if notes is not None:
        doc["notes"] = notes
    if record_id is None:
        body = dict(doc)
        body.pop("notes", None)
        record_id = _id_for("J", body)
    doc["id"] = record_id
    return doc


def make_exploration(
    *,
    subject,
    scene,
    scope,
    owner_id,
    project_id,
    opened_at,
    reason,
    revoked_preference_id=None,
    closed_at=None,
    synthetic=True,
    record_id=None,
):
    """Build a `harness.taste.exploration/v1` window record."""
    doc = {
        "schema": "harness.taste.exploration/v1",
        "subject": subject,
        "scene": scene,
        "scope": scope,
        "owner_id": owner_id,
        "project_id": project_id,
        "opened_at": opened_at,
        "closed_at": closed_at,
        "reason": reason,
        "revoked_preference_id": revoked_preference_id,
        "synthetic": bool(synthetic),
    }
    if record_id is None:
        record_id = _id_for("X", doc)
    doc["id"] = record_id
    return doc


def record_digest(record):
    """Canonical sha256 of one record (the same canonical JSON T01 uses)."""
    return canonical_digest(record)


def record_to_json(record):
    """Pretty, deterministic JSON text (sorted keys, UTF-8, trailing newline)."""
    return json.dumps(record, indent=2, sort_keys=True, ensure_ascii=False) + "\n"


def record_from_json(text):
    return json.loads(text)


def deep_copy(record):
    return copy.deepcopy(record)


# --- CLI validation entry point ---------------------------------------------------------------

def validate_file(path):
    try:
        with open(path, encoding="utf-8") as handle:
            doc = json.load(handle)
    except FileNotFoundError:
        raise PreferenceError("missing_file", "no such file: %s" % path)
    except ValueError as exc:
        raise PreferenceError("invalid_json", "%s: %s" % (path, exc))
    return validate_record(doc)


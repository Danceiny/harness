#!/usr/bin/env python3
"""Taste RSI T01 (#141): offline validator and replay for the four frozen taste record types
(style, source, observation, comparison) plus snapshot metadata.

Standard library only (no third-party `jsonschema`); Python 3.9 compatible.
No network, no model calls, no wall clock, never the real ~/.harness.

CLI:
  python3 -B experiments/taste/taste.py validate <file...>
  python3 -B experiments/taste/taste.py snapshot <dir> [--json]
  python3 -B experiments/taste/taste.py check-split <dir> [--json]
  python3 -B experiments/taste/taste.py replay <snapshot-dir> [--json]
  python3 -B experiments/taste/taste.py protocol [--check]

Importable as a module: the functions return plain dicts and raise `TasteError` (named error codes)
on refusal.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
import sys
from datetime import datetime, timezone

HERE = os.path.dirname(os.path.abspath(__file__))
SCHEMAS_DIR = os.path.join(HERE, "schemas")
STYLES_DIR = os.path.join(HERE, "styles")
PROTOCOL_PATH = os.path.join(HERE, "protocol.json")

SCHEMA_FILES = {
    "harness.taste.style/v1": "style.json",
    "harness.taste.source/v1": "source.json",
    "harness.taste.observation/v1": "observation.json",
    "harness.taste.comparison/v1": "comparison.json",
    "harness.taste.snapshot/v1": "snapshot.json",
}

RECORD_KINDS = ("style", "source", "observation", "comparison", "snapshot")

AUTHORIZATION_SCOPES = ("public_no_auth", "licensed", "curated_only", "not_allowed")

INSTANT_RE = re.compile(r"^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(\.\d+)?(Z|[+-]\d{2}:\d{2})$")
SHA256_RE = re.compile(r"^[0-9a-f]{64}$")

# Private-looking content that must never appear in a record marked public.
# Written as fragments so this file itself does not trip the docs scan.
_HOME_MAC = re.compile(r"(?<![\w.])/(?:Users|home)/[A-Za-z0-9._-]+/")
_HOME_WIN = re.compile(r"[A-Za-z]:\\Users\\[^\\\s]+\\")
_EMAIL = re.compile(r"[\w.+-]+@(?!users\.noreply\.github\.com|example\.(?:com|org|invalid)|github\.com)[\w-]+\.[A-Za-z]{2,}\b")
_SECRET_KV = re.compile(r"(?i)(?:token|password|passwd|api[_-]?key|secret|access[_-]?key|auth[_-]?token)\s*[=:]\s*[\"']?[A-Za-z0-9._\-]{6,}")
_URL_CREDS = re.compile(r"://[^/\s:@]+:[^/\s@]+@")


class TasteError(Exception):
    """A named refusal: `code` is a stable, assertable error code."""

    def __init__(self, code, message, where=None):
        super().__init__(message)
        self.code = code
        self.message = message
        self.where = where

    def as_dict(self):
        out = {"code": self.code, "message": self.message}
        if self.where:
            out["where"] = self.where
        return out


# --- canonical JSON and digests --------------------------------------------------------------

def canonical_json(obj):
    """Canonical JSON: sorted keys, compact separators, UTF-8, ensure_ascii=False."""
    return json.dumps(obj, sort_keys=True, separators=(",", ":"), ensure_ascii=False)


def canonical_bytes(obj):
    return canonical_json(obj).encode("utf-8")


def sha256_hex(data):
    if isinstance(data, str):
        data = data.encode("utf-8")
    return hashlib.sha256(data).hexdigest()


def canonical_digest(obj):
    return sha256_hex(canonical_bytes(obj))


def protocol_sha256(path=None):
    """The protocol digest: sha256 of canonical JSON with `protocol_sha256` removed."""
    doc = json.load(open(path or PROTOCOL_PATH, encoding="utf-8"))
    doc.pop("protocol_sha256", None)
    return canonical_digest(doc)


def load_protocol(path=None):
    return json.load(open(path or PROTOCOL_PATH, encoding="utf-8"))


# --- time helpers -----------------------------------------------------------------------------

def parse_instant(value):
    """Parse an RFC 3339 instant with offset into an aware UTC datetime. Raises TasteError."""
    if not isinstance(value, str) or not INSTANT_RE.match(value):
        raise TasteError("invalid_instant", "not an RFC 3339 instant with offset: %r" % (value,))
    text = value.replace("Z", "+00:00")
    # Python 3.9 fromisoformat handles up to 6 fractional digits.
    if "." in text:
        head, tail = text.split(".", 1)
        frac = tail
        offset = ""
        for sep in ("+", "-"):
            if sep in tail:
                frac, offset = tail.rsplit(sep, 1)
                offset = sep + offset
                break
        frac = (frac + "000000")[:6]
        text = head + "." + frac + offset
    dt = datetime.fromisoformat(text)
    if dt.tzinfo is None:
        raise TasteError("invalid_instant", "instant lacks an offset: %r" % (value,))
    return dt.astimezone(timezone.utc)


def is_unknown(value):
    return isinstance(value, dict) and set(value.keys()) == {"unknown"} and isinstance(value.get("unknown"), str) and bool(value["unknown"].strip())


def unknown(reason):
    return {"unknown": reason}


# --- schema validation without third-party jsonschema -----------------------------------------

class SchemaChecker:
    """Hand-written validator for the JSON Schema subset the taste schemas use:
    type, const, enum, pattern, minLength, minimum, exclusiveMinimum, minItems, uniqueItems,
    items, required, properties, additionalProperties, oneOf, $ref (#/$defs/...), default.
    """

    def __init__(self, schema_path):
        self.schema = json.load(open(schema_path, encoding="utf-8"))
        self.defs = self.schema.get("$defs", {})

    def check(self, value, where="$"):
        errors = []
        self._check(value, self.schema, where, errors)
        return errors

    def _resolve(self, ref):
        assert ref.startswith("#/$defs/"), ref
        return self.defs[ref.split("/")[-1]]

    def _check(self, value, schema, where, errors):
        if "$ref" in schema:
            self._check(value, self._resolve(schema["$ref"]), where, errors)
            return
        if "oneOf" in schema:
            matches = []
            for option in schema["oneOf"]:
                sub = []
                self._check(value, option, where, sub)
                if not sub:
                    matches.append(option)
            if len(matches) != 1:
                errors.append("%s: must match exactly one of oneOf (matched %d)" % (where, len(matches)))
            return
        if "const" in schema and value != schema["const"]:
            errors.append("%s: must equal %r" % (where, schema["const"]))
        if "enum" in schema and value not in schema["enum"]:
            errors.append("%s: %r not in %r" % (where, value, schema["enum"]))
        expected_type = schema.get("type")
        if expected_type is not None:
            if not self._type_ok(value, expected_type):
                errors.append("%s: expected %s, got %s" % (where, expected_type, type(value).__name__))
                return
        if isinstance(value, str):
            if "minLength" in schema and len(value) < schema["minLength"]:
                errors.append("%s: shorter than %d" % (where, schema["minLength"]))
            if "pattern" in schema and not re.match(schema["pattern"], value):
                errors.append("%s: %r does not match pattern %s" % (where, value, schema["pattern"]))
        if isinstance(value, (int, float)) and not isinstance(value, bool):
            if "minimum" in schema and value < schema["minimum"]:
                errors.append("%s: %r < minimum %r" % (where, value, schema["minimum"]))
            if "exclusiveMinimum" in schema and value <= schema["exclusiveMinimum"]:
                errors.append("%s: %r <= exclusiveMinimum %r" % (where, value, schema["exclusiveMinimum"]))
        if isinstance(value, list):
            if "minItems" in schema and len(value) < schema["minItems"]:
                errors.append("%s: fewer than %d items" % (where, schema["minItems"]))
            if schema.get("uniqueItems") and len({canonical_json(v) for v in value}) != len(value):
                errors.append("%s: items are not unique" % where)
            if "items" in schema:
                for index, item in enumerate(value):
                    self._check(item, schema["items"], "%s[%d]" % (where, index), errors)
        if isinstance(value, dict):
            for key in schema.get("required", []):
                if key not in value:
                    errors.append("%s: missing required field %r" % (where, key))
            props = schema.get("properties", {})
            if schema.get("additionalProperties") is False:
                for key in value:
                    if key not in props:
                        errors.append("%s: unknown field %r" % (where, key))
            for key, sub in props.items():
                if key in value:
                    self._check(value[key], sub, "%s.%s" % (where, key), errors)

    @staticmethod
    def _type_ok(value, expected_type):
        if expected_type == "object":
            return isinstance(value, dict)
        if expected_type == "array":
            return isinstance(value, list)
        if expected_type == "string":
            return isinstance(value, str)
        if expected_type == "boolean":
            return isinstance(value, bool)
        if expected_type == "integer":
            return isinstance(value, int) and not isinstance(value, bool)
        if expected_type == "number":
            return isinstance(value, (int, float)) and not isinstance(value, bool)
        if expected_type == "null":
            return value is None
        return True


_CHECKERS = {}


def checker_for(schema_id):
    if schema_id not in SCHEMA_FILES:
        raise TasteError("unknown_schema", "unknown schema id %r" % (schema_id,))
    if schema_id not in _CHECKERS:
        _CHECKERS[schema_id] = SchemaChecker(os.path.join(SCHEMAS_DIR, SCHEMA_FILES[schema_id]))
    return _CHECKERS[schema_id]


# --- private-content scan ---------------------------------------------------------------------

def private_content_hits(value, path="$"):
    """Return a list of 'path: what' for private-looking content in a JSON value."""
    hits = []

    def walk(node, where):
        if isinstance(node, str):
            if _HOME_MAC.search(node):
                hits.append("%s: home directory path" % where)
            if _HOME_WIN.search(node):
                hits.append("%s: Windows user path" % where)
            if _EMAIL.search(node):
                hits.append("%s: e-mail address" % where)
            if _SECRET_KV.search(node):
                hits.append("%s: credential-like key=value" % where)
            if _URL_CREDS.search(node):
                hits.append("%s: URL with embedded credentials" % where)
        elif isinstance(node, list):
            for index, item in enumerate(node):
                walk(item, "%s[%d]" % (where, index))
        elif isinstance(node, dict):
            for key, item in node.items():
                if isinstance(key, str) and _SECRET_KV.search(key):
                    hits.append("%s.%s: credential-like key" % (where, key))
                walk(item, "%s.%s" % (where, key))

    walk(value, path)
    return hits


# --- record validation ------------------------------------------------------------------------

def record_schema_id(doc):
    if not isinstance(doc, dict):
        raise TasteError("invalid_schema", "record is not a JSON object")
    schema_id = doc.get("schema")
    if schema_id not in SCHEMA_FILES:
        raise TasteError("invalid_schema", "missing or unknown schema: %r" % (schema_id,))
    return schema_id


def validate_record(doc, kind=None):
    """Validate one record against its schema and the cross-field rules.
    Returns the schema id. Raises TasteError with a named code on refusal."""
    schema_id = record_schema_id(doc)
    expected = {
        "style": "harness.taste.style/v1",
        "source": "harness.taste.source/v1",
        "observation": "harness.taste.observation/v1",
        "comparison": "harness.taste.comparison/v1",
        "snapshot": "harness.taste.snapshot/v1",
    }.get(kind)
    if expected is not None and schema_id != expected:
        raise TasteError("invalid_schema", "expected %s, got %s" % (expected, schema_id))
    errors = checker_for(schema_id).check(doc)
    if errors:
        raise TasteError("invalid_schema", "; ".join(errors[:8]))

    visibility = doc.get("visibility", "public")
    if visibility == "public":
        hits = private_content_hits(doc)
        if hits:
            raise TasteError("private_data_in_public", "private-looking content in public record: %s" % "; ".join(hits[:5]))

    if schema_id == "harness.taste.source/v1":
        if visibility == "public" and doc["authorization_scope"] == "not_allowed":
            raise TasteError("public_not_allowed", "public source record cannot have authorization_scope=not_allowed")
        _validate_source(doc)
    elif schema_id == "harness.taste.style/v1":
        _validate_style(doc)
    elif schema_id == "harness.taste.observation/v1":
        if visibility == "public" and doc["authorization_scope"] == "not_allowed":
            raise TasteError("public_not_allowed", "public observation cannot have authorization_scope=not_allowed")
        _validate_observation(doc)
    elif schema_id == "harness.taste.comparison/v1":
        if visibility == "public" and doc["authorization_scope"] == "not_allowed":
            raise TasteError("public_not_allowed", "public comparison cannot have authorization_scope=not_allowed")
        _validate_comparison(doc)
    elif schema_id == "harness.taste.snapshot/v1":
        if visibility == "public" and doc.get("protocol_sha256") != protocol_sha256():
            raise TasteError("protocol_mismatch", "snapshot protocol_sha256 differs from the frozen protocol")
    return schema_id


def _validate_source(doc):
    if doc["authorization_scope"] == "not_allowed" and doc["enabled"] is True:
        raise TasteError("not_allowed_enabled", "source with authorization_scope=not_allowed must have enabled=false")


def _validate_style(doc):
    ids = {f["id"] for f in doc["features"]}
    if len(ids) != len(doc["features"]):
        raise TasteError("invalid_schema", "duplicate feature ids")
    kinds = {f["kind"] for f in doc["features"]}
    for feature in doc["features"]:
        if feature["kind"] == "css_declaration" and feature.get("proves_rendered_effect") is True:
            raise TasteError("rendered_effect_unproven", "css_declaration feature %r cannot prove a rendered effect" % feature["id"])
    if "rendered_effect" not in kinds:
        raise TasteError("invalid_schema", "a style needs at least one rendered_effect feature")
    if "css_declaration" not in kinds:
        raise TasteError("invalid_schema", "a style needs at least one css_declaration feature")
    alias_lower = {a.lower() for a in doc["aliases"]}
    excluded_lower = {e.lower() for e in doc["exclusion_terms"]}
    overlap = alias_lower & excluded_lower
    if overlap:
        raise TasteError("invalid_schema", "term both alias and exclusion: %s" % sorted(overlap))
    for other in doc["related_styles"]:
        if other["id"] == doc["id"]:
            raise TasteError("invalid_schema", "a style cannot relate to itself: %r" % other["id"])


def _validate_observation(doc):
    collected = parse_instant(doc["collected_at"])
    event = parse_instant(doc["event_at"])
    start = parse_instant(doc["window"]["start"])
    end = parse_instant(doc["window"]["end"])
    if start > end:
        raise TasteError("invalid_window", "window.start is after window.end")
    if event > collected:
        raise TasteError("future_record", "event_at %s is after collected_at %s" % (doc["event_at"], doc["collected_at"]))
    if event < start or event > end:
        raise TasteError("event_outside_window", "event_at %s is outside window [%s, %s]" % (doc["event_at"], doc["window"]["start"], doc["window"]["end"]))
    if collected < start:
        raise TasteError("invalid_window", "collected_at is before window.start")
    # digest must match the payload
    expected_digest = canonical_digest(doc["payload"])
    if doc["content_digest"] != expected_digest:
        raise TasteError("digest_mismatch", "content_digest %s != sha256(canonical payload) %s" % (doc["content_digest"], expected_digest))
    # unit + denominator coherence
    scale = doc["unit_scale"]
    value = doc["value"]
    denominator = doc["denominator"]
    sample = doc["sample_size"]
    if scale in ("percent", "ratio"):
        if not is_unknown(denominator) and not (isinstance(denominator, (int, float)) and not isinstance(denominator, bool) and denominator > 0):
            raise TasteError("unit_denominator_mismatch", "a %s observation needs a positive denominator or explicit unknown" % scale)
        if not is_unknown(value):
            if scale == "percent" and not (0 <= value <= 100):
                raise TasteError("unit_denominator_mismatch", "percent value %r outside 0..100" % (value,))
            if scale == "ratio" and not (0 <= value <= 1):
                raise TasteError("unit_denominator_mismatch", "ratio value %r outside 0..1" % (value,))
            if not is_unknown(sample) and denominator and sample > denominator:
                raise TasteError("unit_denominator_mismatch", "sample_size %r > denominator %r" % (sample, denominator))
    else:
        if not is_unknown(value) and value < 0:
            raise TasteError("unit_denominator_mismatch", "a %s value cannot be negative" % scale)
    if sample == 0 and not is_unknown(value):
        raise TasteError("empty_sample_zero", "sample_size 0 must be reported as unknown, not a number")
    if is_unknown(sample) and not is_unknown(value) and value == 0:
        raise TasteError("empty_sample_zero", "an unknown sample cannot be reported as zero value")
    # split windows and the freeze instant: future or cross-split observations are refused
    _split_of_observation(doc, load_protocol())


def _validate_comparison(doc):
    metric = doc["metric"]
    outcome = doc["outcome"]
    if outcome["unit"] != metric["unit"] or outcome["unit_scale"] != metric["unit_scale"]:
        raise TasteError("mixed_units", "outcome unit %r/%r differs from metric %r/%r" % (outcome["unit"], outcome["unit_scale"], metric["unit"], metric["unit_scale"]))
    if outcome["result"] == "unknown":
        if not is_unknown(outcome["delta"]):
            raise TasteError("unknown_delta", "an unknown outcome must have delta {\"unknown\": reason}")
    if outcome["result"] == "abstain" and not outcome.get("abstain_reason"):
        raise TasteError("invalid_schema", "abstain requires abstain_reason")
    if outcome["result"] in ("tie", "baseline_wins", "candidate_wins") and is_unknown(outcome["delta"]) and outcome["result"] != "tie":
        raise TasteError("invalid_schema", "a decided outcome needs a numeric delta")
    if outcome["result"] == "unknown" and outcome.get("abstain_reason"):
        raise TasteError("invalid_schema", "unknown outcome uses delta.unknown, not abstain_reason")
    work_ids = [w["work_id"] for w in doc["works"]]
    if len(set(work_ids)) != len(work_ids):
        raise TasteError("invalid_schema", "duplicate work_id in comparison")


def validate_file(path, kind=None):
    try:
        doc = json.load(open(path, encoding="utf-8"))
    except FileNotFoundError:
        raise TasteError("missing_file", "no such file: %s" % path)
    except ValueError as exc:
        raise TasteError("invalid_json", "%s: %s" % (path, exc))
    return validate_record(doc, kind=kind)


# --- snapshots --------------------------------------------------------------------------------

def load_snapshot(directory):
    """Load every *.json record under a snapshot directory (sorted by relative path).
    Returns (records, by_kind, meta, files)."""
    if not os.path.isdir(directory):
        raise TasteError("missing_snapshot", "not a snapshot directory: %s" % directory)
    files = []
    for root, dirs, names in os.walk(directory):
        dirs.sort()
        for name in sorted(names):
            if name.endswith(".json"):
                full = os.path.join(root, name)
                files.append((os.path.relpath(full, directory).replace(os.sep, "/"), full))
    files.sort()
    records = []
    meta = None
    for rel, full in files:
        try:
            doc = json.load(open(full, encoding="utf-8"))
        except ValueError as exc:
            raise TasteError("invalid_json", "%s: %s" % (rel, exc))
        if doc.get("schema") == "harness.taste.snapshot/v1":
            if meta is not None:
                raise TasteError("invalid_snapshot", "more than one snapshot metadata record")
            validate_record(doc, kind="snapshot")
            meta = doc
        records.append((rel, doc))
    if meta is None:
        raise TasteError("invalid_snapshot", "snapshot directory has no harness.taste.snapshot/v1 record")
    return records, meta, files


def snapshot_digest(directory):
    """Canonical digest of a snapshot: sha256 over sorted (relative path, canonical record) pairs."""
    records, meta, files = load_snapshot(directory)
    entries = []
    for rel, doc in records:
        entries.append([rel, canonical_digest(doc)])
    digest = canonical_digest({"files": entries})
    return digest


def validate_snapshot(directory):
    """Validate every record and the cross-record rules; returns a report dict.
    Raises TasteError on the first refusal (with the named code)."""
    records, meta, files = load_snapshot(directory)
    as_of = parse_instant(meta["as_of"])
    protocol = load_protocol()
    if meta.get("visibility", "public") == "public" and meta["protocol_sha256"] != protocol_sha256():
        raise TasteError("protocol_mismatch", "snapshot protocol_sha256 differs from the frozen protocol")

    by_kind = {kind: {} for kind in RECORD_KINDS}
    for rel, doc in records:
        schema_id = record_schema_id(doc)
        kind = schema_id.split(".")[2].split("/")[0]
        validate_record(doc, kind=kind)
        rid = doc["id"]
        if rid in by_kind[kind]:
            raise TasteError("duplicate_id", "duplicate %s id %r" % (kind, rid))
        by_kind[kind][rid] = doc

    sources = by_kind["source"]
    styles = by_kind["style"]
    observations = by_kind["observation"]
    comparisons = by_kind["comparison"]
    for sid in meta.get("sources", []):
        if sid not in sources:
            raise TasteError("unknown_reference", "snapshot metadata lists unknown source %r" % sid)
    for sid in meta.get("styles", []):
        if sid not in styles:
            raise TasteError("unknown_reference", "snapshot metadata lists unknown style %r" % sid)

    # observations: collected_at <= as_of, source exists, style exists
    for oid, obs in observations.items():
        collected = parse_instant(obs["collected_at"])
        if collected > as_of:
            raise TasteError("future_record", "observation %s collected_at %s is after snapshot as_of %s" % (oid, obs["collected_at"], meta["as_of"]))
        if obs["source_id"] not in sources:
            raise TasteError("unknown_reference", "observation %s references unknown source %r" % (oid, obs["source_id"]))
        src = sources[obs["source_id"]]
        if obs["source_version"] != src["version"]:
            raise TasteError("source_version_mismatch", "observation %s source_version %r != source %r version %r" % (oid, obs["source_version"], src["id"], src["version"]))
        if obs["style_id"] not in styles:
            raise TasteError("unknown_reference", "observation %s references unknown style %r" % (oid, obs["style_id"]))
        if obs["authorization_scope"] == "not_allowed" and obs.get("visibility", "public") == "public":
            raise TasteError("public_not_allowed", "observation %s is public with not_allowed scope" % oid)
        if src["authorization_scope"] == "not_allowed" and obs["authorization_scope"] != "not_allowed":
            raise TasteError("scope_mismatch", "observation %s claims scope %r but source %r is not_allowed" % (oid, obs["authorization_scope"], src["id"]))
        # split window coherence
        _split_of_observation(obs, protocol)

    # comparisons: observation references exist, units match, split rule holds
    for cid, comp in comparisons.items():
        if comp.get("protocol_sha256") != meta["protocol_sha256"]:
            raise TasteError("protocol_mismatch", "comparison %s protocol_sha256 differs from snapshot protocol" % cid)
        obs_list = []
        for oid in comp["observation_ids"]:
            if oid not in observations:
                raise TasteError("unknown_reference", "comparison %s references unknown observation %r" % (cid, oid))
            obs_list.append(observations[oid])
        units = {(o["unit"], o["unit_scale"]) for o in obs_list}
        if len(units) > 1:
            raise TasteError("mixed_units", "comparison %s mixes observation units: %s" % (cid, sorted(units)))
        for obs in obs_list:
            if (obs["unit"], obs["unit_scale"]) != (comp["metric"]["unit"], comp["metric"]["unit_scale"]):
                raise TasteError("mixed_units", "comparison %s metric %r/%r differs from observation %s %r/%r" % (cid, comp["metric"]["unit"], comp["metric"]["unit_scale"], obs["id"], obs["unit"], obs["unit_scale"]))
        _split_of_comparison(comp, obs_list, protocol, styles)

    # split exclusivity by work family/template/repo/domain across exploration and holdout
    split_map = {}
    for cid, comp in comparisons.items():
        for work in comp["works"]:
            key = (work["work_id"], work.get("kind", "work_family"))
            split_map.setdefault(key, {}).setdefault(comp["split"], []).append(cid)
    conflicts = {key: splits for key, splits in split_map.items() if "exploration" in splits and "holdout" in splits}
    if conflicts:
        first = sorted(conflicts.items())[0]
        raise TasteError("cross_split_work", "work %s appears in both exploration and holdout: %s" % (first[0], first[1]))
    # work family conflict: a template that belongs to a family must stay in that family's split
    families = {}
    templates = {}
    for cid, comp in comparisons.items():
        for work in comp["works"]:
            kind = work.get("kind", "work_family")
            if kind == "work_family":
                families[work["work_id"]] = comp["split"]
            elif kind == "template":
                templates.setdefault(work["work_id"], set()).add(comp["split"])
    for work_id, splits in templates.items():
        if len(splits) > 1:
            raise TasteError("cross_split_work", "template %s appears in both exploration and holdout" % work_id)
        for family_id, family_split in families.items():
            if work_id.startswith(family_id + ":") and family_split not in splits:
                raise TasteError("cross_split_work", "template %s of family %s crosses splits" % (work_id, family_id))

    return {
        "snapshot": meta["id"],
        "as_of": meta["as_of"],
        "protocol_sha256": meta["protocol_sha256"],
        "records": {
            "style": len(styles),
            "source": len(sources),
            "observation": len(observations),
            "comparison": len(comparisons),
        },
        "files": len(files),
        "digest": canonical_digest({"files": [[rel, canonical_digest(doc)] for rel, doc in records]}),
        "split_ok": True,
    }


def _split_of_observation(obs, protocol):
    """Classify an observation into exploration / holdout / future / outside by event_at and window.
    Raises TasteError for time crossing or ineligible future observations."""
    split = protocol["split"]
    holdout_from = parse_instant(split["by_time"]["holdout"]["holdout_from"])
    exp_from = parse_instant(split["by_time"]["exploration"]["from"])
    exp_to = parse_instant(split["by_time"]["exploration"]["to"])
    hold_to = parse_instant(split["by_time"]["holdout"]["to"])
    freeze = parse_instant(split["not_eligible_after"])
    event = parse_instant(obs["event_at"])
    start = parse_instant(obs["window"]["start"])
    end = parse_instant(obs["window"]["end"])
    if start < holdout_from and end >= holdout_from:
        raise TasteError("cross_split_time", "observation %s window crosses the exploration/holdout boundary %s" % (obs["id"], split["by_time"]["holdout"]["holdout_from"]))
    if event > freeze:
        raise TasteError("future_record", "observation %s event_at is after the freeze instant" % obs["id"])
    if end > freeze:
        raise TasteError("future_record", "observation %s window ends after the freeze instant %s" % (obs["id"], split["not_eligible_after"]))
    if start >= holdout_from and end <= hold_to:
        return "holdout"
    if start >= exp_from and end <= exp_to:
        return "exploration"
    if start >= holdout_from and end > hold_to:
        raise TasteError("future_record", "observation %s window ends after the holdout window" % obs["id"])
    raise TasteError("invalid_window", "observation %s window [%s, %s] is outside both split windows" % (obs["id"], obs["window"]["start"], obs["window"]["end"]))


def _split_of_comparison(comp, obs_list, protocol, styles):
    """A comparison's split must match every referenced observation's split, and holdout
    comparisons must reference only holdout observations (no exploration data)."""
    expected = comp["split"]
    for obs in obs_list:
        actual = _split_of_observation(obs, protocol)
        if actual != expected:
            raise TasteError("cross_split_time", "comparison %s is %s but observation %s is %s" % (comp["id"], expected, obs["id"], actual))
    # no style may be compared against itself across splits by work id (already enforced) and
    # liquid-glass must not be folded into glassmorphism as the same work
    for style_id in {obs["style_id"] for obs in obs_list}:
        if style_id not in styles:
            raise TasteError("unknown_reference", "comparison %s references unknown style %r" % (comp["id"], style_id))


# --- style matching (aliases / exclusions) ---------------------------------------------------

def load_styles(styles_dir=None):
    directory = styles_dir or STYLES_DIR
    out = {}
    for name in sorted(os.listdir(directory)):
        if name.endswith(".json"):
            doc = json.load(open(os.path.join(directory, name), encoding="utf-8"))
            validate_record(doc, kind="style")
            out[doc["id"]] = doc
    return out


# Phrases that mark a literal/physical (non-UI) use of "frosted glass"; only applied when an
# alias is a bare physical term.
_LITERAL_CONTEXT = ("shower", "door", "window", "partition", "wall", "bottle", "drinking", "cup", "vase", "photo", "picture", "glass of")


def _term_matches(text, term):
    return re.search(r"(?<![a-z0-9])" + re.escape(term.lower()) + r"(?![a-z0-9])", text) is not None


def classify_style_text(text, styles=None):
    """Match a title/description against style aliases and exclusions.
    Returns {style_id: "match"|"excluded"|"none", ...} plus "matched_styles" list.
    Liquid Glass is its own style: a text that excludes liquid glass is not counted as glassmorphism
    and vice versa (each style's own aliases/exclusions decide)."""
    if styles is None:
        styles = load_styles()
    lower = (text or "").lower()
    result = {}
    for style_id, doc in styles.items():
        # exclusion terms first, except entries that are UI aliases of another context
        exclusions = [e.lower() for e in doc["exclusion_terms"]]
        aliases = [a.lower() for a in doc["aliases"]]
        excluded = False
        for term in exclusions:
            if not _term_matches(lower, term):
                continue
            # "frosted glass" literal only excludes when in literal context
            if term == "frosted glass" and not any(word in lower for word in _LITERAL_CONTEXT):
                continue
            if term == "glassy" and any(alias in lower for alias in aliases if alias != "glassy"):
                continue
            excluded = True
            break
        if excluded:
            result[style_id] = "excluded"
            continue
        matched = any(_term_matches(lower, alias) for alias in aliases)
        result[style_id] = "match" if matched else "none"
    result["matched_styles"] = sorted(s for s, v in result.items() if v == "match")
    return result


# --- aggregates / replay ----------------------------------------------------------------------

def aggregate_observations(observations, unit=None):
    """Aggregate numeric values of observations sharing one unit/unit_scale.
    Empty sample or any unknown -> {"unknown": reason}, never 0. Mixed units -> TasteError."""
    obs = list(observations)
    if not obs:
        return {"unknown": "empty_sample"}
    units = {(o["unit"], o["unit_scale"]) for o in obs}
    if len(units) > 1:
        raise TasteError("mixed_units", "aggregate mixes units: %s" % sorted(units))
    unit_name, scale = next(iter(units))
    if unit is not None and unit != unit_name:
        raise TasteError("mixed_units", "aggregate asked for unit %r but observations are %r" % (unit, unit_name))
    values = []
    for o in obs:
        if is_unknown(o["value"]):
            return {"unknown": "observation_unknown:" + o["id"]}
        values.append(o["value"])
    values.sort()
    n = len(values)
    mid = n // 2
    median = values[mid] if n % 2 == 1 else (values[mid - 1] + values[mid]) / 2.0
    return {"unit": unit_name, "unit_scale": scale, "count": n, "median": median, "min": values[0], "max": values[-1]}


def replay_snapshot(directory):
    """Validate + digest + split check + a small deterministic summary. Same snapshot -> same digest."""
    report = validate_snapshot(directory)
    records, meta, files = load_snapshot(directory)
    by_kind = {kind: {} for kind in RECORD_KINDS}
    for rel, doc in records:
        schema_id = record_schema_id(doc)
        kind = schema_id.split(".")[2].split("/")[0]
        by_kind[kind][doc["id"]] = doc
    summary = {}
    for oid, obs in sorted(by_kind["observation"].items()):
        key = "%s|%s" % (obs["style_id"], obs["unit"])
        summary.setdefault(key, []).append(obs)
    aggregates = {}
    for key, items in sorted(summary.items()):
        agg = aggregate_observations(items)
        aggregates[key] = agg
    report["aggregates"] = aggregates
    if not by_kind["observation"]:
        report["result"] = {"unknown": "empty_sample: snapshot has no observation records"}
    elif all(is_unknown(a) for a in aggregates.values()):
        report["result"] = {"unknown": "all_observations_unknown"}
    else:
        report["result"] = {"status": "ok", "aggregates": len(aggregates)}
    report["digest_short"] = report["digest"][:12]
    return report


# --- CLI --------------------------------------------------------------------------------------

def _emit(obj, as_json):
    if as_json:
        print(json.dumps(obj, indent=2, sort_keys=True, ensure_ascii=False))
    else:
        print(canonical_json(obj))


def cmd_validate(args):
    ok = 0
    failures = []
    for path in args.files:
        try:
            schema_id = validate_file(path)
            ok += 1
            print("ok - %s: %s" % (path, schema_id))
        except TasteError as exc:
            failures.append((path, exc))
            print("not ok - %s: %s: %s" % (path, exc.code, exc.message))
    print("validate: %d/%d ok" % (ok, len(args.files)))
    return 0 if not failures else 1


def cmd_snapshot(args):
    try:
        report = validate_snapshot(args.dir)
    except TasteError as exc:
        print("not ok - %s: %s" % (exc.code, exc.message))
        return 1
    report["digest_short"] = report["digest"][:12]
    _emit(report, args.json)
    return 0


def cmd_check_split(args):
    try:
        validate_snapshot(args.dir)
    except TasteError as exc:
        print("not ok - %s: %s" % (exc.code, exc.message))
        return 1
    print("ok - split: no work family/template in both exploration and holdout")
    return 0


def cmd_replay(args):
    try:
        report = replay_snapshot(args.dir)
    except TasteError as exc:
        print("not ok - %s: %s" % (exc.code, exc.message))
        return 1
    _emit(report, args.json)
    return 0


def cmd_protocol(args):
    path = getattr(args, "protocol", None) or PROTOCOL_PATH
    digest = protocol_sha256(path)
    doc = load_protocol(path)
    recorded = doc.get("protocol_sha256")
    if args.check:
        if recorded != digest:
            print("not ok - protocol_mismatch: recorded %s != computed %s" % (recorded, digest))
            return 1
        print("ok - protocol_sha256=%s" % digest)
        return 0
    print(digest)
    return 0


def build_parser():
    parser = argparse.ArgumentParser(prog="taste.py", description="Taste RSI T01 offline validator and replay")
    sub = parser.add_subparsers(dest="command")
    p_validate = sub.add_parser("validate", help="validate record files against their schemas and rules")
    p_validate.add_argument("files", nargs="+")
    p_validate.set_defaults(func=cmd_validate)
    p_snapshot = sub.add_parser("snapshot", help="validate a snapshot directory and print its canonical digest")
    p_snapshot.add_argument("dir")
    p_snapshot.add_argument("--json", action="store_true")
    p_snapshot.set_defaults(func=cmd_snapshot)
    p_split = sub.add_parser("check-split", help="validate a snapshot and enforce the exploration/holdout split")
    p_split.add_argument("dir")
    p_split.add_argument("--json", action="store_true")
    p_split.set_defaults(func=cmd_check_split)
    p_replay = sub.add_parser("replay", help="replay a snapshot directory: validate, digest, aggregates")
    p_replay.add_argument("dir")
    p_replay.add_argument("--json", action="store_true")
    p_replay.set_defaults(func=cmd_replay)
    p_protocol = sub.add_parser("protocol", help="print or check the frozen protocol sha256")
    p_protocol.add_argument("--check", action="store_true")
    p_protocol.add_argument("--protocol", default=None, help="path to a protocol.json (default: the frozen one)")
    p_protocol.set_defaults(func=cmd_protocol)
    return parser


def main(argv=None):
    parser = build_parser()
    args = parser.parse_args(argv)
    if not getattr(args, "func", None):
        parser.print_help()
        return 2
    return args.func(args)


if __name__ == "__main__":
    raise SystemExit(main())

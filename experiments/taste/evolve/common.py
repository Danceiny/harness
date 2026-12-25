"""Taste RSI T13 (#153) shared helpers: canonical JSON, sha256 seals, named refusals.

Stdlib only, Python 3.9 compatible, offline (no urllib/socket/http), no wall clock.
"""

import copy
import hashlib
import json
import os

HERE = os.path.dirname(os.path.abspath(__file__))
INPUTS = os.path.join(HERE, "inputs")

KNOBS = ("reference_retrieval", "judge", "trend_strategy", "creation_method")


class EvolveError(Exception):
    """A named refusal. `code` is the stable identifier tests and the CLI assert."""

    def __init__(self, code, detail=""):
        self.code = code
        self.detail = detail
        super().__init__("%s: %s" % (code, detail) if detail else code)


def refuse(code, detail=""):
    raise EvolveError(code, detail)


def unknown(reason):
    return {"unknown": reason}


def is_unknown(value):
    return isinstance(value, dict) and "unknown" in value


def canonical_bytes(obj):
    return json.dumps(obj, sort_keys=True, separators=(",", ":"), ensure_ascii=False).encode("utf-8")


def canonical_sha256(obj):
    return hashlib.sha256(canonical_bytes(obj)).hexdigest()


def sha256_bytes(data):
    return hashlib.sha256(data).hexdigest()


def sha256_file(path):
    with open(path, "rb") as handle:
        return hashlib.sha256(handle.read()).hexdigest()


def seal(doc, field):
    """Return a copy of `doc` with `field` = sha256 of the canonical doc without `field`."""
    body = copy.deepcopy(doc)
    body.pop(field, None)
    body[field] = canonical_sha256(body)
    return body


def verify_seal(doc, field, code="hash_mismatch"):
    if not isinstance(doc, dict) or field not in doc:
        refuse(code, "missing %s" % field)
    body = copy.deepcopy(doc)
    got = body.pop(field)
    want = canonical_sha256(body)
    if got != want:
        refuse(code, "%s mismatch: got %s want %s" % (field, got, want))
    return True


def load_json(path):
    with open(path, "r", encoding="utf-8") as handle:
        return json.load(handle)


def write_json(path, doc):
    """Deterministic pretty JSON (sorted keys, UTF-8, trailing newline)."""
    text = json.dumps(doc, sort_keys=True, indent=2, ensure_ascii=False) + "\n"
    with open(path, "w", encoding="utf-8") as handle:
        handle.write(text)
    return path


def canonical_copy(obj):
    return json.loads(canonical_bytes(obj).decode("utf-8"))

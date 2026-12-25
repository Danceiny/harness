"""Knowledge sedimentation for Taste RSI T13 (#153): validate, seal, budget, retrieve.

Four item kinds: authorized_case (授权案例), before_after (修改前后对照),
transferable_principle (可迁移原则), counterexample (反例).

Every item carries provenance: source, license, authorized, synthetic, evidence_refs and a
provenance {upstream, commit, file, sha256} record. Retrieval refuses unauthorized items and
is deterministic (no wall clock, no randomness).
"""

import re

from .common import (
    EvolveError,
    INPUTS,
    canonical_sha256,
    load_json,
    refuse,
    seal,
    sha256_file,
    verify_seal,
    write_json,
)

KB_SCHEMA = "harness.taste.evolve.knowledge/v1"
KB_PATH = INPUTS + "/knowledge_base.json"
KINDS = ("authorized_case", "before_after", "transferable_principle", "counterexample")
REQUIRED = (
    "id", "kind", "title", "style_id", "era", "source", "license",
    "authorized", "synthetic", "evidence_refs", "provenance",
)


def load_knowledge(path=KB_PATH):
    """Load and validate the knowledge base; verify its seal and the pinned file sha256."""
    doc = load_json(path)
    validate_knowledge(doc)
    return doc


def validate_knowledge(doc):
    if doc.get("schema") != KB_SCHEMA:
        refuse("invalid_knowledge", "schema must be %s" % KB_SCHEMA)
    verify_seal(doc, "knowledge_sha256", "knowledge_hash_mismatch")
    pins = doc.get("pinned_files") or {}
    if pins:
        for rel, want in sorted(pins.items()):
            path = _repo_root() + "/" + rel
            if sha256_file(path) != want:
                refuse("input_version_mismatch", "%s changed: %s" % (rel, want))
    seen = set()
    for item in doc.get("items", []):
        _validate_item(item, seen)
    return True


def _repo_root():
    import os
    return os.path.abspath(os.path.join(os.path.dirname(__file__), "..", "..", ".."))


def _validate_item(item, seen):
    if not isinstance(item, dict):
        refuse("invalid_knowledge", "item is not an object")
    for field in REQUIRED:
        if field not in item:
            refuse("invalid_knowledge", "item %s missing %s" % (item.get("id"), field))
    if item["kind"] not in KINDS:
        refuse("invalid_knowledge", "unknown kind %r" % item["kind"])
    if item["id"] in seen:
        refuse("invalid_knowledge", "duplicate id %s" % item["id"])
    seen.add(item["id"])
    if item["era"] not in ("classic", "contemporary", "frontier"):
        refuse("invalid_knowledge", "%s: bad era %r" % (item["id"], item["era"]))
    if not isinstance(item["authorized"], bool):
        refuse("invalid_knowledge", "%s: authorized must be bool" % item["id"])
    if item["synthetic"] is not True:
        refuse("synthetic_label_required", "%s must be synthetic: true" % item["id"])
    if not item["evidence_refs"]:
        refuse("invalid_knowledge", "%s: empty evidence_refs" % item["id"])
    if not str(item["source"]).strip():
        refuse("invalid_knowledge", "%s: empty source" % item["id"])
    prov = item["provenance"]
    for key in ("upstream", "commit", "file", "sha256"):
        if key not in prov:
            refuse("invalid_knowledge", "%s: provenance missing %s" % (item["id"], key))
    if item["kind"] == "authorized_case":
        for key in ("case_id", "before", "after", "outcome", "authorization_record"):
            if key not in item:
                refuse("invalid_knowledge", "%s: authorized_case missing %s" % (item["id"], key))
    elif item["kind"] == "before_after":
        for key in ("before", "after", "change", "effect"):
            if key not in item:
                refuse("invalid_knowledge", "%s: before_after missing %s" % (item["id"], key))
    elif item["kind"] == "transferable_principle":
        for key in ("statement", "derived_from", "scope", "limits", "counterexamples", "version"):
            if key not in item:
                refuse("invalid_knowledge", "%s: transferable_principle missing %s" % (item["id"], key))
    elif item["kind"] == "counterexample":
        for key in ("claim", "why_wrong", "refusal_code"):
            if key not in item:
                refuse("invalid_knowledge", "%s: counterexample missing %s" % (item["id"], key))


def seal_knowledge(doc):
    """Return a sealed copy: knowledge_sha256 over the canonical doc without the field."""
    return seal(doc, "knowledge_sha256")


def kind_counts(doc):
    counts = {kind: 0 for kind in KINDS}
    for item in doc["items"]:
        counts[item["kind"]] += 1
    return counts


def rule_items(doc):
    """The items that count as rules for the rule-bloat budget: transferable principles."""
    return [item for item in doc["items"] if item["kind"] == "transferable_principle"]


def rule_tokens(doc):
    """Approximate token count of rule text (whitespace + CJK-aware: len/3, ceil)."""
    total = 0
    for item in rule_items(doc):
        text = " ".join([item.get("title", ""), item.get("statement", ""),
                         item.get("scope", ""), item.get("limits", "")])
        total += (len(text) + 2) // 3
    return total


def _norm(text):
    return re.sub(r"[^a-z0-9]+", " ", str(text).lower()).strip()


def check_rule_budget(before, after, budget):
    """Rule bloat: net new rules > 0 without retiring one, over count/token caps, or duplicates."""
    b_rules = {r["id"]: r for r in rule_items(before)}
    a_rules = {r["id"]: r for r in rule_items(after)}
    added = [rid for rid in a_rules if rid not in b_rules]
    removed = [rid for rid in b_rules if rid not in a_rules]
    changed = [rid for rid in a_rules if rid in b_rules and a_rules[rid] != b_rules[rid]]
    problems = []
    net_new = len(added) + len(changed) - len(removed)
    if net_new > 0:
        problems.append("net new rules %d > 0 without retiring an old one (added=%d changed=%d removed=%d)"
                        % (net_new, len(added), len(changed), len(removed)))
    max_rules = budget.get("max_rules")
    max_tokens = budget.get("max_rule_tokens")
    if max_rules is not None and len(a_rules) > max_rules:
        problems.append("rules %d > max_rules %d" % (len(a_rules), max_rules))
    if max_tokens is not None and rule_tokens(after) > max_tokens:
        problems.append("rule tokens %d > max_rule_tokens %d" % (rule_tokens(after), max_tokens))
    statements = {}
    for item in rule_items(after):
        key = _norm(item.get("statement", ""))
        if key in statements and statements[key] != item["id"]:
            problems.append("duplicate rule statement: %s duplicates %s" % (item["id"], statements[key]))
        statements[key] = item["id"]
    return {
        "ok": not problems,
        "problems": problems,
        "added": sorted(added),
        "changed": sorted(changed),
        "removed": sorted(removed),
        "net_new": net_new,
        "rule_count": len(a_rules),
        "rule_tokens": rule_tokens(after),
    }


def authorized_items(doc):
    return [item for item in doc["items"] if item.get("authorized") is True]


def _tokens(text):
    return set(re.findall(r"[a-z0-9]+", str(text).lower()))


def _item_text(item):
    parts = [item.get("title", ""), item.get("statement", ""), item.get("claim", ""),
             item.get("why_wrong", ""), item.get("outcome", ""), item.get("scene", "")]
    return " ".join(str(p) for p in parts)


def retrieve(doc, task, k=3, kinds=None, exclude_counterexamples=False):
    """Return the top-k authorized knowledge items for `task`.

    `task` carries: style_id, era, scene, knob (optional), text (optional query terms).
    Ranking (deterministic, documented): authorized only; style match +3 (liquid-glass is never
    matched to glassmorphism); era match +2; scene match +2; knob match +1; token overlap with
    the task text (0..+3). Ties break by item id. Unauthorized items are never returned.
    """
    if k < 0:
        refuse("invalid_k", "k must be >= 0")
    style = task.get("style_id")
    era = task.get("era")
    scene = task.get("scene")
    knob = task.get("knob")
    query = _tokens(task.get("text", ""))
    scored = []
    for item in authorized_items(doc):
        if kinds and item["kind"] not in kinds:
            continue
        if exclude_counterexamples and item["kind"] == "counterexample":
            continue
        score = 0
        reasons = []
        if style and item.get("style_id") == style:
            score += 3
            reasons.append("style=%s" % style)
        if era and item.get("era") == era:
            score += 2
            reasons.append("era=%s" % era)
        if scene and item.get("scene") == scene:
            score += 2
            reasons.append("scene=%s" % scene)
        if knob and item.get("applies_to") == knob:
            score += 1
            reasons.append("knob=%s" % knob)
        overlap = len(query & _tokens(_item_text(item))) if query else 0
        if overlap:
            score += min(3, overlap)
            reasons.append("overlap=%d" % overlap)
        if score <= 0:
            continue
        scored.append((-score, item["id"], item, reasons))
    scored.sort(key=lambda row: (row[0], row[1]))
    out = []
    for neg, _id, item, reasons in scored[:k]:
        out.append({"id": item["id"], "kind": item["kind"], "score": -neg, "reasons": reasons,
                    "style_id": item.get("style_id"), "era": item.get("era")})
    return out


def retrieve_items(doc, task, k=3, **kwargs):
    """Same ranking as retrieve(), returning the full item records."""
    by_id = {item["id"]: item for item in doc["items"]}
    return [by_id[row["id"]] for row in retrieve(doc, task, k=k, **kwargs)]


def digest(doc):
    return canonical_sha256(doc)


__all__ = [
    "KB_PATH", "KB_SCHEMA", "KINDS", "EvolveError", "load_knowledge", "validate_knowledge",
    "seal_knowledge", "kind_counts", "rule_items", "rule_tokens", "check_rule_budget",
    "authorized_items", "retrieve", "retrieve_items", "digest", "write_json",
]

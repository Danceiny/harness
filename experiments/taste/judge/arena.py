#!/usr/bin/env python3
"""Taste RSI T09 (#149): frozen item bank and blind pairwise arena.

Standard library only, Python 3.9 compatible, offline. No network, no model calls, no wall clock.

Contents:
- canonical JSON, sha256, protocol/bank digests and loaders (named refusals via `JudgeError`);
- the frozen synthetic anchor rubric (`anchor_score`, `apply_change`, `change_effect`);
- `build_bank` / `freeze_bank` (refuses overwrite; `amend` writes a new version with a reason);
- `blind_view` (strips author/version/popularity/anchors, seeds the left/right order);
- `run_pairwise(judge_fn, bank, seed, tasks=("appreciate", "choose", "improve"))`;
- `run_bank(judge_name, ...)` wiring a named stub judge to the frozen bank.
"""
from __future__ import annotations

import hashlib
import json
import os
import random
import sys
import tempfile
from datetime import datetime, timedelta, timezone

HERE = os.path.dirname(os.path.abspath(__file__))
if HERE not in sys.path:
    sys.path.insert(0, HERE)

BANK_DIR = os.path.join(HERE, "items")
BANK_PATH = os.path.join(BANK_DIR, "bank.json")
SOURCE_PATH = os.path.join(BANK_DIR, "bank_source.json")
PROTOCOL_PATH = os.path.join(HERE, "protocol.json")

BANK_SCHEMA = "harness.taste.judge.bank/v1"
PROTOCOL_SCHEMA = "harness.taste.judge.protocol/v1"

TASKS = ("appreciate", "choose", "improve")
CHOICES = ("A", "B", "tie", "abstain")
CHANGE_OPS = ("increase_contrast", "raise_body_font", "enlarge_tap_targets", "simplify_noise",
              "add_glass_glow", "keep")
STYLE_LAYERS = ("classic", "contemporary", "frontier")
STYLES = ("minimal", "brutalist", "glassmorphism", "liquid-glass")

DOMAIN_WEIGHTS = {
    "hero": {"contrast": 0.25, "clarity": 0.20, "noise": 0.20, "font": 0.15, "tap": 0.20},
    "dashboard": {"contrast": 0.20, "clarity": 0.35, "noise": 0.20, "font": 0.20, "tap": 0.05},
    "mobile_sheet": {"contrast": 0.10, "clarity": 0.15, "noise": 0.10, "font": 0.30, "tap": 0.35},
    "settings": {"contrast": 0.20, "clarity": 0.30, "noise": 0.25, "font": 0.20, "tap": 0.05},
}


class JudgeError(Exception):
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


# --- canonical JSON, digests, files ----------------------------------------------------------

def canonical_json(obj):
    return json.dumps(obj, sort_keys=True, separators=(",", ":"), ensure_ascii=False)


def canonical_bytes(obj):
    return canonical_json(obj).encode("utf-8")


def sha256_hex(data):
    if isinstance(data, str):
        data = data.encode("utf-8")
    return hashlib.sha256(data).hexdigest()


def canonical_digest(obj):
    return sha256_hex(canonical_bytes(obj))


def load_json(path):
    with open(path, encoding="utf-8") as handle:
        return json.load(handle)


def write_text_atomic(path, text):
    """Write a file atomically (temp file in the same directory, then os.replace).

    A concurrent reader (for example the judge tests and the replay running in the same cargo
    test binary) never sees a truncated file.
    """
    directory = os.path.dirname(os.path.abspath(path))
    os.makedirs(directory, exist_ok=True)
    handle, temp = tempfile.mkstemp(prefix=".tmp-", dir=directory)
    try:
        with os.fdopen(handle, "w", encoding="utf-8") as stream:
            stream.write(text)
            stream.flush()
            os.fsync(stream.fileno())
        os.replace(temp, path)
    except BaseException:
        try:
            os.unlink(temp)
        except OSError:
            pass
        raise


def write_json(path, obj):
    write_text_atomic(path, json.dumps(obj, indent=2, sort_keys=True, ensure_ascii=False) + "\n")


def protocol_sha256(path=None):
    """sha256 of the canonical JSON of protocol.json with `protocol_sha256` removed."""
    doc = load_json(path or PROTOCOL_PATH)
    doc.pop("protocol_sha256", None)
    return canonical_digest(doc)


def load_protocol(path=None, check=True):
    path = path or PROTOCOL_PATH
    doc = load_json(path)
    if doc.get("schema") != PROTOCOL_SCHEMA:
        raise JudgeError("invalid_schema", "not a judge protocol: %r" % (doc.get("schema"),))
    if check:
        computed = protocol_sha256(path)
        if doc.get("protocol_sha256") != computed:
            raise JudgeError(
                "protocol_mismatch",
                "recorded protocol_sha256 %s != computed %s" % (doc.get("protocol_sha256"), computed),
            )
    return doc


def parse_instant(value):
    if not isinstance(value, str) or not value.endswith("Z"):
        raise JudgeError("invalid_instant", "not a UTC instant ending in Z: %r" % (value,))
    try:
        return datetime.strptime(value, "%Y-%m-%dT%H:%M:%SZ").replace(tzinfo=timezone.utc)
    except ValueError:
        raise JudgeError("invalid_instant", "not a UTC instant ending in Z: %r" % (value,))


def format_instant(moment):
    return moment.astimezone(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def add_days(instant, days):
    return format_instant(parse_instant(instant) + timedelta(days=days))


# --- the frozen synthetic anchor rubric ------------------------------------------------------

def clamp(value, low, high):
    return max(low, min(high, value))


def anchor_score(descriptor, domain):
    """The frozen anchor rubric over a synthetic render descriptor; higher is better."""
    weights = DOMAIN_WEIGHTS[domain]
    contrast = clamp(descriptor["contrast_ratio"], 1.0, 7.0) / 7.0
    font = clamp(descriptor["body_font_px"], 11, 18) / 18.0
    tap = clamp(descriptor["tap_target_px"], 28, 48) / 48.0
    clarity = clamp(descriptor["hierarchy_clarity"], 0.0, 1.0)
    noise = 1.0 - clamp(descriptor["visual_noise"], 0.0, 1.0)
    return (
        weights["contrast"] * contrast
        + weights["clarity"] * clarity
        + weights["noise"] * noise
        + weights["font"] * font
        + weights["tap"] * tap
    )


def apply_change(descriptor, change):
    """What a proposed change does to a synthetic render descriptor."""
    if change not in CHANGE_OPS:
        raise JudgeError("unknown_change", "unknown change op: %r" % (change,))
    out = dict(descriptor)
    if change == "increase_contrast":
        out["contrast_ratio"] = round(clamp(out["contrast_ratio"] + 2.5, 1.0, 7.0), 2)
    elif change == "raise_body_font":
        out["body_font_px"] = int(clamp(out["body_font_px"] + 2, 11, 18))
    elif change == "enlarge_tap_targets":
        out["tap_target_px"] = int(clamp(out["tap_target_px"] + 10, 28, 48))
    elif change == "simplify_noise":
        out["visual_noise"] = round(clamp(out["visual_noise"] * 0.55, 0.05, 0.95), 2)
    elif change == "add_glass_glow":
        out["contrast_ratio"] = round(clamp(out["contrast_ratio"] - 2.5, 1.0, 7.0), 2)
        out["visual_noise"] = round(clamp(out["visual_noise"] + 0.2, 0.05, 0.95), 2)
        out["motion_intensity"] = round(clamp(out["motion_intensity"] + 0.2, 0.0, 1.0), 2)
        out["primary_surface"] = "glow-overlay"
    elif change == "keep":
        pass
    return out


def change_effect(descriptor, domain, change, tolerance=0.0005):
    """+1 improves, -1 harms, 0 ties, per the frozen anchor rubric."""
    delta = anchor_score(apply_change(descriptor, change), domain) - anchor_score(descriptor, domain)
    if delta > tolerance:
        return 1
    if delta < -tolerance:
        return -1
    return 0


# --- the frozen bank -------------------------------------------------------------------------

def holdout_rule(item_id, protocol):
    split = protocol["split"]
    token = "%s:%s" % (split["seed_tag"], item_id)
    value = int(sha256_hex(token)[:8], 16)
    return value % int(split["modulus"]) == int(split["offset"])


def variant_render(pair_variant, frozen_versions):
    """The frozen final-render digest of one variant (style + descriptor + frozen versions)."""
    return canonical_digest({
        "style_id": pair_variant["style_id"],
        "descriptor": pair_variant["descriptor"],
        "frozen_versions": frozen_versions,
    })


def build_bank(source, protocol, version="v1", supersedes_sha256=None, amend_reason=None,
               frozen_at=None):
    """Turn the source into the frozen bank record (no file written)."""
    if source.get("schema") != "harness.taste.judge.bank.source/v1":
        raise JudgeError("invalid_bank_source", "unexpected source schema: %r" % (source.get("schema"),))
    frozen_versions = source["frozen_versions"]
    if frozen_versions != protocol["freeze"]["frozen_versions"]:
        raise JudgeError("frozen_version_mismatch", "source frozen_versions != protocol frozen_versions")
    items = []
    seen = set()
    for raw in source["items"]:
        if raw["id"] in seen:
            raise JudgeError("duplicate_id", "duplicate item id: %s" % raw["id"])
        seen.add(raw["id"])
        if raw["style_layer"] not in STYLE_LAYERS:
            raise JudgeError("invalid_item", "unknown style_layer in %s" % raw["id"])
        if raw["domain"] not in DOMAIN_WEIGHTS:
            raise JudgeError("invalid_item", "unknown domain in %s" % raw["id"])
        if raw["expert_choice"] not in CHOICES:
            raise JudgeError("invalid_item", "bad expert_choice in %s" % raw["id"])
        for side in ("A", "B"):
            if raw["pair"][side]["style_id"] not in STYLES:
                raise JudgeError("invalid_item", "unknown style in %s" % raw["id"])
            for hidden in ("author", "version", "popularity_label"):
                if not raw["pair"][side].get(hidden):
                    raise JudgeError("invalid_item", "%s %s lacks %s" % (raw["id"], side, hidden))
        item = dict(raw)
        item["split"] = "holdout" if holdout_rule(raw["id"], protocol) else "explore"
        item["final_render"] = {
            "A": variant_render(raw["pair"]["A"], frozen_versions),
            "B": variant_render(raw["pair"]["B"], frozen_versions),
        }
        item["frozen_versions"] = dict(frozen_versions)
        items.append(item)
    items.sort(key=lambda item: item["id"])
    bank = {
        "schema": BANK_SCHEMA,
        "id": source["id"],
        "version": version,
        "frozen_at": frozen_at or source["frozen_at"],
        "synthetic": True,
        "synthetic_note": source["synthetic_note"],
        "frozen_versions": dict(frozen_versions),
        "domains": list(source["domains"]),
        "style_layers": list(source["style_layers"]),
        "anchor_provenance": dict(source["anchor_provenance"]),
        "anchor_rule": {
            "domain_weights": {k: dict(v) for k, v in DOMAIN_WEIGHTS.items()},
            "tolerance": 0.0005,
            "change_ops": list(CHANGE_OPS),
            "note": "Synthetic deterministic rubric: anchor_score(descriptor, domain); a change improves (+) if the score rises by more than tolerance, harms (-) if it falls by more than tolerance, ties (0) otherwise.",
        },
        "split_rule": {
            "seed_tag": protocol["split"]["seed_tag"],
            "modulus": protocol["split"]["modulus"],
            "offset": protocol["split"]["offset"],
            "rule": protocol["split"]["rule"],
        },
        "items": items,
    }
    if supersedes_sha256:
        bank["supersedes_sha256"] = supersedes_sha256
    if amend_reason:
        bank["amend_reason"] = amend_reason
    bank.pop("bank_sha256", None)
    bank["bank_sha256"] = canonical_digest(bank)
    return bank


def bank_sha256(bank_or_path):
    doc = load_json(bank_or_path) if isinstance(bank_or_path, (str, bytes, os.PathLike)) else dict(bank_or_path)
    doc.pop("bank_sha256", None)
    return canonical_digest(doc)


def _content_digest(bank):
    """Digest of the bank's content, ignoring version/supersedes/amend/reason/hash fields."""
    doc = dict(bank)
    for key in ("bank_sha256", "version", "supersedes_sha256", "amend_reason", "frozen_at"):
        doc.pop(key, None)
    return canonical_digest(doc)


def load_bank(path=None, check_hash=True):
    doc = load_json(path or BANK_PATH)
    if doc.get("schema") != BANK_SCHEMA:
        raise JudgeError("invalid_schema", "not a judge bank: %r" % (doc.get("schema"),))
    if check_hash:
        recorded = doc.get("bank_sha256")
        computed = bank_sha256(doc)
        if recorded != computed:
            raise JudgeError("bank_hash_mismatch", "recorded %s != computed %s" % (recorded, computed))
    return doc


def freeze_bank(bank_path=None, source_path=None, protocol_path=None, amend=False, reason=None,
                version=None, frozen_at=None):
    """Write the frozen bank. Refuses to overwrite; `amend` writes a new version with a reason."""
    bank_path = bank_path or BANK_PATH
    source_path = source_path or SOURCE_PATH
    protocol = load_protocol(protocol_path)
    source = load_json(source_path)
    if os.path.exists(bank_path) and not amend:
        raise JudgeError(
            "bank_exists",
            "refusing to overwrite frozen bank %s; use --amend --reason to create a new version"
            % bank_path,
        )
    if os.path.exists(bank_path):
        previous = load_bank(bank_path)
        if not reason or not str(reason).strip():
            raise JudgeError("amend_reason_required", "--amend requires a non-empty --reason")
        new_version = version or "v%d" % (int(str(previous["version"]).lstrip("v")) + 1)
        if new_version == previous["version"]:
            raise JudgeError("invalid_version", "amended bank version must differ from %s" % new_version)
        bank = build_bank(source, protocol, version=new_version,
                          supersedes_sha256=previous["bank_sha256"], amend_reason=reason.strip(),
                          frozen_at=frozen_at)
        if _content_digest(bank) == _content_digest(previous):
            raise JudgeError("no_change", "amended bank has the same content as %s" % previous["version"])
    else:
        if amend:
            raise JudgeError("no_bank_to_amend", "--amend given but %s does not exist" % bank_path)
        bank = build_bank(source, protocol, version=version or source["version"], frozen_at=frozen_at)
    write_json(bank_path, bank)
    return bank


# --- arena: blind pairwise views and the three tasks -----------------------------------------

def left_is_a(seed, item_id):
    """Deterministic seeded coin flip: does original A go on the presented left?"""
    token = "%s:%s" % (seed, item_id)
    return random.Random(int(sha256_hex(token)[:16], 16)).random() < 0.5


def _variant_view(src):
    return {"style_id": src["style_id"], "render": dict(src["descriptor"])}


def blind_view(item, task, seed):
    """Build the blind view of one item for a judge.

    Hidden: author, version, popularity_label, expert anchors, real choice, improve anchor,
    disagreement notes, style_layer and final_render digests. Randomized: left/right order
    (seeded by `<seed>:<item_id>`). Presented labels: the judge sees `left` and `right`
    variants; a judge may answer "left"/"right" or the presented label "A"/"B" (A=left, B=right).
    Returns {"view": ..., "presented": {"left": "A"|"B", "right": "A"|"B"},
             "slot_to_original": {"left": ..., "right": ...}, "left_is_a": bool}.
    """
    a_on_left = left_is_a(seed, item["id"])
    original_to_slot = {"A": "left" if a_on_left else "right", "B": "right" if a_on_left else "left"}
    slot_to_original = {"left": "A" if a_on_left else "B", "right": "B" if a_on_left else "A"}
    variants = {
        original_to_slot[original]: _variant_view(item["pair"][original])
        for original in ("A", "B")
    }
    view = {
        "item_id": item["id"],
        "domain": item["domain"],
        "brief": item["brief"],
        "task": task,
        "variants": variants,
    }
    if task == "improve":
        view["critique_slot"] = original_to_slot[item["critique"]["target"]]
        view["critique_hint"] = "Critique the draft in critique_slot and propose exactly one change op."
        view["change_ops"] = list(CHANGE_OPS)
    return {"view": view, "presented": dict(original_to_slot), "left_is_a": a_on_left,
            "slot_to_original": slot_to_original}


def _normalise_answer(raw, allow_change=False):
    """Normalize a judge return value to a dict with `choice` / `change` and optional rationale."""
    if isinstance(raw, dict):
        out = dict(raw)
    elif isinstance(raw, str):
        out = {"choice": raw}
    else:
        raise JudgeError("invalid_judge_answer", "judge returned %r" % (raw,))
    if allow_change:
        if out.get("change") not in CHANGE_OPS:
            raise JudgeError("invalid_judge_answer", "judge returned bad change %r" % (out.get("change"),))
        # On improve, `choice` is optional (it may be left/right/A/B/tie/abstain or omitted).
        if out.get("choice") not in ("left", "right", "A", "B", "tie", "abstain", None):
            raise JudgeError("invalid_judge_answer", "judge returned bad choice %r" % (out.get("choice"),))
        if out.get("choice") is None:
            out["choice"] = "abstain"
    else:
        if out.get("choice") not in ("left", "right", "A", "B", "tie", "abstain"):
            raise JudgeError("invalid_judge_answer", "judge returned bad choice %r" % (out.get("choice"),))
    return out


def map_choice(choice, slot_to_original):
    """Map a presented answer to (original_choice, left_pick).

    "left"/"right" are the presented slots; "A"/"B" are presented labels (A=left, B=right);
    "tie"/"abstain" pass through. The judge never names an original variant.
    """
    if choice in ("tie", "abstain"):
        return choice, None
    if choice == "left" or choice == "A":
        slot = "left"
    elif choice == "right" or choice == "B":
        slot = "right"
    else:
        raise JudgeError("invalid_judge_answer", "bad choice %r" % (choice,))
    return slot_to_original[slot], (slot == "left")


def run_pairwise(judge_fn, bank, seed, tasks=TASKS, items=None, judge_name="judge"):
    """Run a judge over the bank (or a subset) under the blind protocol.

    appreciate / choose: build the blind view, call judge_fn(view), map the presented answer
    back to the original variant, record the presented order and the left/right pick.
    improve: call judge_fn(view with task="improve") for {choice, critique, change}; apply the
    change per the frozen anchor rubric; the anchor's verdict (+1/-1/0) is the improvement
    outcome; then re-judge the modified variant against the original in a fresh seeded blind
    view (task="rejudge") and record that choice.
    """
    for task in tasks:
        if task not in TASKS:
            raise JudgeError("invalid_task", "unknown task %r" % (task,))
    items = list(bank["items"] if items is None else items)
    if not items:
        return {"judge": judge_name, "seed": seed, "tasks": list(tasks), "results": [],
                "unknown": "empty_sample: no items"}
    results = []
    for item in items:
        entry = {
            "item_id": item["id"],
            "domain": item["domain"],
            "style_layer": item["style_layer"],
            "styles": list(item["styles"]),
            "expert_choice": item["expert_choice"],
            "split": item.get("split"),
            "tasks": {},
        }
        for task in tasks:
            if task in ("appreciate", "choose"):
                blind = blind_view(item, task, seed)
                raw = _normalise_answer(judge_fn(blind["view"]))
                original, left_pick = map_choice(raw["choice"], blind["slot_to_original"])
                entry["tasks"][task] = {
                    "presented_left": blind["slot_to_original"]["left"],
                    "presented_right": blind["slot_to_original"]["right"],
                    "left_is_a": blind["left_is_a"],
                    "original_choice": original,
                    "left_pick": left_pick,
                    "rationale": raw.get("rationale"),
                }
            else:
                blind = blind_view(item, "improve", seed)
                raw = _normalise_answer(judge_fn(blind["view"]), allow_change=True)
                change = raw["change"]
                target = item["critique"]["target"]
                descriptor = item["pair"][target]["descriptor"]
                effect = change_effect(descriptor, item["domain"], change)
                modified_descriptor = apply_change(descriptor, change)
                a_on_left = left_is_a(seed, item["id"] + ":rejudge")
                rejudge_slot_to_original = {"left": "A" if a_on_left else "B",
                                            "right": "B" if a_on_left else "A"}
                rejudge_variants = {}
                for original in ("A", "B"):
                    slot = "left" if rejudge_slot_to_original["left"] == original else "right"
                    render = modified_descriptor if original == target else dict(item["pair"][original]["descriptor"])
                    rejudge_variants[slot] = {"style_id": item["pair"][original]["style_id"],
                                              "render": render}
                rejudge_view = {
                    "item_id": item["id"] + ":modified",
                    "domain": item["domain"],
                    "brief": item["brief"],
                    "task": "rejudge",
                    "variants": rejudge_variants,
                    "change": change,
                }
                rejudge_raw = _normalise_answer(judge_fn(rejudge_view))
                rejudge_original, rejudge_left = map_choice(rejudge_raw["choice"],
                                                            rejudge_slot_to_original)
                if effect > 0:
                    rejudge_agrees = rejudge_original == target
                elif effect < 0:
                    other = "B" if target == "A" else "A"
                    rejudge_agrees = rejudge_original == other
                else:
                    rejudge_agrees = rejudge_original == "tie"
                entry["tasks"]["improve"] = {
                    "presented_left": blind["slot_to_original"]["left"],
                    "presented_right": blind["slot_to_original"]["right"],
                    "left_is_a": blind["left_is_a"],
                    "critique_target": target,
                    "critique": raw.get("critique") or raw.get("rationale") or "",
                    "change": change,
                    "effect": effect,
                    "modified_original": target,
                    "modified_descriptor": modified_descriptor,
                    "rejudge": {
                        "presented_left": rejudge_slot_to_original["left"],
                        "presented_right": rejudge_slot_to_original["right"],
                        "left_is_a": a_on_left,
                        "original_choice": rejudge_original,
                        "left_pick": rejudge_left,
                        "agrees_with_anchor_verdict": rejudge_agrees,
                        "rationale": rejudge_raw.get("rationale"),
                    },
                }
        results.append(entry)
    return {"judge": judge_name, "seed": seed, "tasks": list(tasks), "results": results}


def select_items(bank, split="all"):
    if split == "all":
        return list(bank["items"])
    if split not in ("explore", "holdout"):
        raise JudgeError("invalid_split", "split must be explore, holdout or all: %r" % (split,))
    return [item for item in bank["items"] if item.get("split") == split]


def run_bank(judge_name, bank_path=None, split="all", seed=None, protocol_path=None,
             judge_meta=None):
    """Run a named stub judge over the frozen bank and return the pairwise run record."""
    import judges  # local import: judges imports arena for the rubric

    protocol = load_protocol(protocol_path)
    bank = load_bank(bank_path)
    if seed is None:
        seed = protocol["run"]["seed"]
    judge_fn = judges.get_judge(judge_name, seed=seed, judge_meta=judge_meta)
    record = run_pairwise(judge_fn, bank, seed, tasks=TASKS, items=select_items(bank, split),
                          judge_name=judge_name)
    meta = judges.get_meta(judge_name, judge_meta)
    record["judge_meta"] = dict(meta)
    record["judge_signature"] = judges.signature(meta)
    record["split"] = split
    record["bank_version"] = bank["version"]
    record["bank_sha256"] = bank["bank_sha256"]
    record["protocol_sha256"] = protocol["protocol_sha256"]
    record["synthetic"] = True
    return record

#!/usr/bin/env python3
"""Taste RSI T05 (#145): recognize fatigue signals in HN comments and exclude unrelated negativity.

Rules first, then an optional bounded model pass for items the rules leave ambiguous. Offline by
default: no API keys, no network in classification, no live model call anywhere. The model pass
takes an injected `model_fn` and is only allowed on ambiguous samples when absolute token/cost
caps are declared (the frozen T01 protocol: undeclared caps -> offline replay only).

Taxonomy (frozen in this file and in holdout/labels.json):
  cause: fatigue | template_sameness | performance | readability | nostalgia | preference | unrelated | unknown
  object: glassmorphism | liquid-glass | notch | ios-ui | redesign | tailwind-template | other | unknown
  attitude: negative | positive | mixed | neutral

Uncalibrated output is a LEAD (线索), never a calibrated fatigue verdict. Nothing here reads the
network, the wall clock, or the real ~/.harness.

CLI:
  python3 -B experiments/taste/fatigue/classify.py --text "..." [--id ID] [--author A] [--created-at T]
  python3 -B experiments/taste/fatigue/classify.py --file <comment.json> [--json]
"""
from __future__ import annotations

import argparse
import html
import json
import re
import sys

TAXONOMY_CAUSES = (
    "fatigue",
    "template_sameness",
    "performance",
    "readability",
    "nostalgia",
    "preference",
    "unrelated",
    "unknown",
)
TAXONOMY_OBJECTS = (
    "glassmorphism",
    "liquid-glass",
    "notch",
    "ios-ui",
    "redesign",
    "tailwind-template",
    "other",
    "unknown",
)
TAXONOMY_ATTITUDES = ("negative", "positive", "mixed", "neutral")

# What each cause means (kept in the output so a lead explains itself).
CAUSE_MEANING = {
    "fatigue": "tired of the style itself / weary of seeing it everywhere",
    "template_sameness": "the style is a cliché or template; every UI looks the same",
    "performance": "speed, weight, lag, battery or resource cost",
    "readability": "contrast, legibility, blur hurting reading",
    "nostalgia": "prefers how it used to look / misses the old design",
    "preference": "explicit positive liking of the style (not fatigue)",
    "unrelated": "negative feeling about something else (hardware, redesign, platform, cost)",
    "unknown": "no rule settles it; needs the bounded model pass or a human label",
}

# The only wording that may be produced for an uncalibrated signal.
LEAD_LABEL = "线索"
CALIBRATED_LABEL = "校准后的疲劳信号"
# T01 protocol MMI for fatigue: precision >= 0.80 and recall >= 0.60, plus a real human holdout.
CALIBRATION_MIN_PRECISION = 0.80
CALIBRATION_MIN_RECALL = 0.60
# A holdout labeler must be a real, independent person; simulated labels never calibrate.
REAL_HUMAN_LABELER = "human"

# --- text normalization -----------------------------------------------------------------------

_TAG_RE = re.compile(r"<[^>]+>")


def plain_text(text):
    """HN HTML comment text -> plain text. `<p>` becomes a blank line; entities are decoded.
    Character offsets in evidence_span refer to this plain text."""
    if not text:
        return ""
    out = html.unescape(text)
    out = re.sub(r"<p\s*/?>", "\n\n", out)
    out = re.sub(r"<br\s*/?>", "\n", out)
    out = _TAG_RE.sub("", out)
    return out.strip()


def _find(text, pattern):
    """First regex match: returns (start, end, quote) or None."""
    match = re.search(pattern, text, flags=re.IGNORECASE)
    if not match:
        return None
    return {"start": match.start(), "end": match.end(), "quote": text[match.start():match.end()]}


def _find_all(text, pattern):
    return [{"start": m.start(), "end": m.end(), "quote": text[m.start():m.end()]}
            for m in re.finditer(pattern, text, flags=re.IGNORECASE)]


# --- object detection -------------------------------------------------------------------------

# Object terms: glassmorphism / liquid-glass are kept separate (T01: liquid-glass is its own id).
_OBJ_PATTERNS = (
    ("glassmorphism", r"\bglassmorph(?:ism|ic)\b|\bglass\s+morphism\b|\b(?:frosted|translucent)\s+glass\b|\bglass\s+(?:UI|card|cards|panel|panels|effect|surface)\b"),
    ("liquid-glass", r"\bliquid\s+glass\b"),
    ("notch", r"\bnotch(?:es)?\b"),
    ("tailwind-template", r"\btailwind\b"),
    ("redesign", r"\b(?:redesigns?|redesigned|redesigning)\b"),
    ("ios-ui", r"\b(?:iOS|macOS|iPhone|Apple)\b"),
)
# Literal/physical glass contexts never count as a UI style.
_GLASS_LITERAL = r"\bglass of water\b|\beyeglasses\b|\bdrinking glass\b|\bglass bottle\b|\bglass window\b"


def detect_objects(text):
    """All objects named in the text, in a fixed order; never merges liquid-glass into glassmorphism."""
    found = []
    for name, pattern in _OBJ_PATTERNS:
        if re.search(pattern, text, flags=re.IGNORECASE):
            if name == "glassmorphism" and re.search(_GLASS_LITERAL, text, flags=re.IGNORECASE):
                # still record it when a UI cue is also present ("glassmorphism card")
                if not re.search(r"\b(?:UI|CSS|card|cards|design|gradient|gradients|tailwind|web)\b", text, flags=re.IGNORECASE):
                    continue
            found.append(name)
    return found


# --- the explicit rule set --------------------------------------------------------------------

# Each rule: id, cause, attitude, object preference, evidence pattern, optional negation guard.
# Rules are tried in order; the first whose evidence matches decides. Anything that matches no rule
# or matches conflicting rules (negation + praise, multiple causes) is `ambiguous`.
RULES = (
    {
        "id": "R-NOTCH",
        "cause": "unrelated",
        "attitude": "negative",
        "object": "notch",
        "pattern": r"\b(?:tired of|hate|hated|annoyed by|sick of)\s+(?:the\s+)?notch\b|\bnotch\b[^.]{0,40}\b(?:tired|annoying|hate)\b",
        "why": "negative feeling about the hardware notch, not about a UI style",
    },
    {
        "id": "R-REDESIGN-DISORIENT",
        "cause": "unrelated",
        "attitude": "negative",
        "object": "redesign",
        "pattern": r"\b(?:constant|endless|frequent|repeated)\s+(?:UI\s+)?redesigns?\b|\bredesigns?\b[^.]{0,60}\b(?:disorient\w*|disrupt\w*|confus\w*|annoy\w*)\b|\b(?:disorient\w*|annoy\w*|frustrat\w*)\b[^.]{0,60}\bredesigns?\b",
        "why": "negative feeling about redesign churn, not about glassmorphism",
    },
    {
        "id": "R-PREFERENCE-LIKE",
        "cause": "preference",
        "attitude": "positive",
        "object": None,
        # `looks like` is a comparison, not praise; `I'd like` is a wish, not praise of what is
        "pattern": r"\b(?:I\s+(?:really\s+|absolutely\s+)?(?:like|love|enjoy|adore)|I['’]?m\s+a\s+fan\s+of|(?:really\s+)?love\s+the|(?<!looks\s)like\s+the(?!\s+same\b)|looks?\s+(?:great|nice|good|awesome|beautiful|slick|clean)|looks?\s+so\s+(?:good|nice|clean)|fan\s+of)\b[^.!?\n]{0,80}",
        "why": "explicit positive liking; a preference, never fatigue",
    },
    {
        "id": "R-TEMPLATE-CLICHE",
        "cause": "template_sameness",
        "attitude": "negative",
        "object": "glassmorphism",
        "pattern": r"\b(?:cards?\s+and\s+pills?|pills?\s+and\s+cards?)\b[^.]{0,60}|\bglassmorphism\b[^.]{0,80}\b(?:every|all)\b[^.]{0,30}\b(?:UI|component|site|website|app|landing|page)s?\b|\b(?:every|all)\b[^.]{0,30}\b(?:UI|component|site|website|app|landing|page)s?\b[^.]{0,60}\bglassmorphism\b|\b(?:template|clich[eé]|cookie[-\s]?cutter|same\s+(?:look|design|template)|overused)\b",
        "why": "the style is named as a template cliché / sameness, not (necessarily) as personal fatigue",
    },
    {
        "id": "R-PERF",
        "cause": "performance",
        "attitude": "negative",
        "object": None,
        "pattern": r"\b(?:slow|sluggish|laggy|lag|jank\w*|heavy|bloated|bloat|performance|battery|drain\w*|ram|memory|gpu|cpu)\b[^.]{0,80}\b(?:glassmorph\w*|blur|backdrop|effect|effects|animation\w*|shadow\w*|UI|site|app|page|render\w*)\b|\b(?:glassmorph\w*|blur|backdrop[-\s]?filter|effect|effects|animation\w*|shadow\w*)\b[^.]{0,80}\b(?:slow|sluggish|laggy|lag|jank\w*|heavy|bloated|battery|drain\w*|kills?\s+(?:performance|fps)|performance)\b",
        "why": "negative feeling about cost/performance, a separate cause from aesthetic fatigue",
    },
    {
        "id": "R-READABILITY",
        "cause": "readability",
        "attitude": "negative",
        "object": None,
        "pattern": r"\b(?:hard\s+to\s+read|unreadable|illegible|low\s+contrast|poor\s+contrast|washed\s+out|blurry|can['’]?t\s+read|text\s+is\s+(?:too\s+)?(?:small|faint|blurry|washed))\b[^.]{0,80}\b(?:glass\w*|blur\w*|text|font|label\w*|UI|card\w*|background\w*|translucent\w*)\b|\b(?:glass\w*|translucent\w*|frosted|blur\w*)\b[^.]{0,80}\b(?:hard\s+to\s+read|unreadable|illegible|low\s+contrast|washed\s+out|blurry)\b",
        "why": "negative feeling about legibility/contrast, a separate cause",
    },
    {
        "id": "R-NOSTALGIA",
        "cause": "nostalgia",
        "attitude": "negative",
        "object": None,
        "pattern": r"\b(?:miss(?:ing)?\s+(?:the\s+)?(?:old|classic|original|simple|flat)|used\s+to\s+(?:look|be)\s+(?:better|cleaner|nicer|simpler)|bring\s+back\s+the\s+(?:old|classic)|good\s+old\s+days|nostalgi\w*|back\s+when\s+\w+\s+(?:looked|was)\s+(?:better|simpler|cleaner))\b",
        "why": "longing for an earlier look; nostalgia is not fatigue of the current style",
    },
    {
        "id": "R-FATIGUE-TIRED",
        "cause": "fatigue",
        "attitude": "negative",
        "object": None,
        "pattern": r"\b(?:tired\s+of|sick\s+of|bored\s+of|weary\s+of|had\s+enough\s+of|over)\s+(?:all\s+the\s+|the\s+)?(?:glassmorph\w*|glass\s+morphism|glass\s+UI|glass\s+cards?|frosted\s+glass\s+(?:UI|cards?|effect)|liquid\s+glass)\b|\b(?:glassmorph\w*|glass\s+UI|glass\s+cards?|liquid\s+glass)\s+(?:is|are|has\s+become|feels?)\s+(?:everywhere|overused|oversaturated|tired|exhausting|so\s+20\w\w)\b|\b(?:glassmorph\w*|glass\s+UI|glass\s+cards?|liquid\s+glass)\b[^.]{0,40}\b(?:everywhere|overused|oversaturated|saturated\s+the\s+web|fatigue)\b",
        "why": "weariness with glassmorphism (or liquid glass, kept as its own object) itself",
    },
    {
        "id": "R-UNRELATED",
        "cause": "unrelated",
        "attitude": "negative",
        "object": "other",
        "pattern": r"\b(?:subscription|pricing|price\s+of|expensive|proprietary|walled\s+garden|app\s+store\s+fees?|anti[-\s]?trust|monopol\w*|privacy|tracking|ads?|advertis\w*|enshittification|battery\s+life|storage|RAM)\b[^.]{0,60}",
        "why": "negative feeling about business/hardware/platform concerns, not about glassmorphism",
    },
)
_COMPILED_RULES = [(rule, re.compile(rule["pattern"], flags=re.IGNORECASE)) for rule in RULES]

# Words that flip or complicate the simple rule match -> the item becomes ambiguous.
_NEGATION_GUARD = re.compile(r"\b(?:not|never|no|don['’]?t|doesn['’]?t|didn['’]?t|isn['’]?t|aren['’]?t|hardly|barely)\b", flags=re.IGNORECASE)
_CONTRAST = re.compile(r"\b(?:but|however|though|although|yet)\b", flags=re.IGNORECASE)


def _is_ambiguous(text, matched):
    """Rules cannot settle an item when nothing matched, when a matched sentence carries a negation
    or a contrast that could reverse its polarity, or when two rules with different causes both
    matched. A specific rule (notch, redesign, template cliché, fatigue wording about a named
    style) dominates a generic one (unrelated, nostalgia, preference) in the same text."""
    if not matched:
        return True, "no_rule_matched"
    specific = [m for m in matched if m["object"] is not None or m["rule"] == "R-FATIGUE-TIRED"]
    considered = specific if specific else matched
    causes = {m["cause"] for m in considered}
    if len(causes) > 1:
        return True, "conflicting_causes"
    for m in considered:
        start, end = m["span"]["start"], m["span"]["end"]
        sentence_start = max(text.rfind(".", 0, start), text.rfind("\n", 0, start), 0)
        sentence_end = text.find(".", end)
        if sentence_end == -1:
            sentence_end = len(text)
        sentence = text[sentence_start:sentence_end + 1]
        # negation directly in the matched phrase or just before it reverses the rule
        window = text[max(0, start - 24):end]
        if _NEGATION_GUARD.search(m["span"]["quote"]) or _NEGATION_GUARD.search(window):
            return True, "negation_in_sentence"
        if _CONTRAST.search(sentence) and m["rule"] in ("R-PREFERENCE-LIKE", "R-TEMPLATE-CLICHE"):
            return True, "contrast_in_sentence"
    return False, None


def _evidence_for(text, rule, pattern):
    if pattern:
        hit = _find(text, pattern)
        if hit:
            return hit
    # fall back to the object mention or the first non-empty sentence, so every record has a span
    for obj_pattern in (r"\bglassmorph\w*\b", r"\bliquid\s+glass\b", r"\bnotch\b", r"\bredesigns?\b"):
        hit = _find(text, obj_pattern)
        if hit:
            return hit
    stripped = text.strip()
    if not stripped:
        return {"start": 0, "end": 0, "quote": ""}
    first_end = len(stripped)
    for sep in (". ", "! ", "? ", "\n"):
        at = stripped.find(sep)
        if at != -1 and at + 1 < first_end:
            first_end = at + 1
    return {"start": 0, "end": first_end, "quote": stripped[:first_end]}


def classify_comment(item):
    """Rule-first classification of one comment.

    `item`: {id/comment_id, text (plain or HN HTML), author?, created_at?, parent_id?, story_id?,
    context? (plain text of parent/story)}.
    Returns a structured record. Never calls a model, never touches the network.
    """
    raw = item.get("text") or ""
    text = item.get("plain_text") if item.get("plain_text") is not None else plain_text(raw)
    comment_id = item.get("comment_id", item.get("id"))
    objects = detect_objects(text)
    context_text = item.get("context") or ""

    matched = []
    for rule, regex in _COMPILED_RULES:
        hit = regex.search(text)
        if not hit:
            continue
        # an object-specific rule needs its object to be present in the text
        if rule["object"] and rule["object"] not in objects and rule["object"] not in ("glassmorphism", "other"):
            continue
        if rule["id"] == "R-TEMPLATE-CLICHE" and "glassmorphism" not in objects and not re.search(r"\btailwind\b|\bglass\b", text, flags=re.IGNORECASE):
            continue
        if rule["id"] == "R-FATIGUE-TIRED" and not any(o in ("glassmorphism", "liquid-glass") for o in objects):
            continue
        # a positive liking rule needs the liked style/object in the sentence, not any "like"
        if rule["id"] == "R-PREFERENCE-LIKE" and not re.search(r"\b(?:glassmorph\w*|glass\s+morphism|glass\s+UI|liquid\s+glass|glass\s+effect|frosted|pill[-\s]?shaped|FAB|glass\s+card)\b", hit.group(0), flags=re.IGNORECASE):
            continue
        matched.append({"rule": rule["id"], "cause": rule["cause"], "attitude": rule["attitude"],
                        "object": rule["object"], "why": rule["why"],
                        "span": {"start": hit.start(), "end": hit.end(), "quote": hit.group(0)}})

    ambiguous, reason = _is_ambiguous(text, matched)
    if ambiguous:
        record = {
            "comment_id": comment_id,
            "author": item.get("author"),
            "created_at": item.get("created_at"),
            "object": objects[0] if len(objects) == 1 else ("unknown" if not objects else objects[0]),
            "objects": objects,
            "attitude": "unknown",
            "cause": "unknown",
            "evidence_span": _evidence_for(text, None, None),
            "labels": ["ambiguous", "线索"],
            "rule": None,
            "confidence": "low",
            "ambiguous": True,
            "ambiguous_reason": reason,
            "method": "rule",
            "output_kind": LEAD_LABEL,
            "calibrated": False,
            "note": "rules did not settle this item; a lead only, not a fatigue verdict",
        }
        return record

    # A tie between two rules with the same cause: keep the higher-priority (first) rule.
    specific = [m for m in matched if m["object"] is not None or m["rule"] == "R-FATIGUE-TIRED"]
    chosen = (specific if specific else matched)[0]
    cause = chosen["cause"]
    object_id = chosen["object"] or (objects[0] if objects else "other")
    # fatigue wording about liquid glass is about liquid-glass, never folded into glassmorphism
    if chosen["rule"] == "R-FATIGUE-TIRED":
        quote = chosen["span"]["quote"].lower()
        if "liquid glass" in quote:
            object_id = "liquid-glass"
        elif "glassmorph" in quote or "glass ui" in quote or "glass card" in quote or "frosted glass" in quote:
            object_id = "glassmorphism"
        elif "liquid-glass" in objects and "glassmorphism" not in objects:
            object_id = "liquid-glass"
        else:
            object_id = "glassmorphism"
    # explicit object guard: a negative feeling about the notch or a redesign is never glassmorphism
    if "notch" in objects and chosen["rule"] == "R-NOTCH":
        object_id = "notch"
    if "redesign" in objects and chosen["rule"] == "R-REDESIGN-DISORIENT":
        object_id = "redesign"
    labels = [cause]
    if object_id in ("glassmorphism", "liquid-glass") and cause in ("template_sameness", "fatigue"):
        labels.append("about_" + object_id)
    if cause == "template_sameness":
        labels.append("not_necessarily_fatigue")
    if cause in ("unrelated", "preference", "nostalgia"):
        labels.append("not_fatigue")
    if "notch" in objects and cause == "unrelated":
        labels.append("not_about_liquid_glass")
    if "redesign" in objects and cause == "unrelated":
        labels.append("not_about_glassmorphism")
    record = {
        "comment_id": comment_id,
        "author": item.get("author"),
        "created_at": item.get("created_at"),
        "object": object_id,
        "objects": objects,
        "attitude": chosen["attitude"],
        "cause": cause,
        "evidence_span": chosen["span"],
        "labels": labels,
        "rule": chosen["rule"],
        "confidence": "medium",
        "ambiguous": False,
        "ambiguous_reason": None,
        "method": "rule",
        "output_kind": LEAD_LABEL,
        "calibrated": False,
        "note": "uncalibrated rule output: a lead only, never a calibrated fatigue verdict",
    }
    if context_text and not objects:
        record["context_used"] = True
    return record


# --- the bounded model pass (injected only; never called live) --------------------------------

class CapsError(ValueError):
    """Raised when the model pass is asked to run without declared absolute caps."""

    def __init__(self, code, message):
        super().__init__(message)
        self.code = code
        self.message = message


REQUIRED_CAPS = ("per_call_max_tokens", "per_call_max_cost_usd", "per_run_max_tokens", "per_run_max_cost_usd")


def check_caps(caps):
    """Caps must declare every absolute limit as a positive number; otherwise the pass is refused.
    Undeclared caps -> offline replay only (T01 protocol budget rule)."""
    if not isinstance(caps, dict):
        raise CapsError("caps_not_declared", "model pass needs declared caps %s" % (REQUIRED_CAPS,))
    missing = [key for key in REQUIRED_CAPS if key not in caps or caps[key] is None]
    if missing:
        raise CapsError("caps_not_declared", "missing absolute caps: %s" % ", ".join(missing))
    for key in REQUIRED_CAPS:
        value = caps[key]
        if isinstance(value, bool) or not isinstance(value, (int, float)) or value <= 0:
            raise CapsError("invalid_caps", "cap %s must be a positive number, got %r" % (key, value))
    return True


def classify_with_model(item, model_fn, caps, usage=None, seen=None):
    """Bounded model pass, ONLY for items the rules marked ambiguous.

    `model_fn(prompt_payload) -> {"cause", "object", "attitude", "evidence_span", "usage"}`
    is injected (tests pass a stub; nothing in this package ever makes a live API call).
    `usage` is a mutable dict accumulating {calls, tokens, cost_usd, per_call}; `seen` collects
    deduplicated item ids so a rerun never pays twice for the same item.
    Without declared absolute caps (or after a cap is exhausted) this raises CapsError / returns
    the ambiguous rule record unchanged as unknown.
    """
    if not isinstance(item, dict):
        raise TypeError("item must be a dict")
    rule_record = item.get("rule_record") or classify_comment(item)
    if not rule_record.get("ambiguous"):
        # Rules settled it: the model is never called for a non-ambiguous sample.
        return {"record": rule_record, "model_called": False, "reason": "not_ambiguous"}
    check_caps(caps)
    usage = usage if usage is not None else {"calls": 0, "tokens": 0, "cost_usd": 0.0, "per_call": []}
    seen = seen if seen is not None else set()
    key = rule_record.get("comment_id")
    if key in seen:
        return {"record": rule_record, "model_called": False, "reason": "duplicate_item"}
    if "max_calls" in caps and usage["calls"] >= caps["max_calls"]:
        return {"record": rule_record, "model_called": False, "reason": "run_call_cap_exhausted"}
    if usage["tokens"] >= caps["per_run_max_tokens"]:
        return {"record": rule_record, "model_called": False, "reason": "run_token_cap_exhausted"}
    if usage["cost_usd"] >= caps["per_run_max_cost_usd"]:
        return {"record": rule_record, "model_called": False, "reason": "run_cost_cap_exhausted"}

    text = item.get("plain_text") if item.get("plain_text") is not None else plain_text(item.get("text") or "")
    payload = {
        "comment_id": rule_record.get("comment_id"),
        "text": text,
        "candidates": {"causes": list(TAXONOMY_CAUSES), "objects": list(TAXONOMY_OBJECTS),
                       "attitudes": list(TAXONOMY_ATTITUDES)},
        "caps": {k: caps[k] for k in REQUIRED_CAPS},
    }
    reply = model_fn(payload)
    if not isinstance(reply, dict):
        raise CapsError("invalid_model_reply", "model_fn must return a dict")
    call_usage = reply.get("usage") or {}
    tokens = call_usage.get("tokens")
    cost = call_usage.get("cost_usd")
    if isinstance(tokens, bool) or not isinstance(tokens, (int, float)) or tokens < 0:
        raise CapsError("invalid_usage", "model reply must report tokens truthfully (>=0), got %r" % (tokens,))
    if isinstance(cost, bool) or not isinstance(cost, (int, float)) or cost < 0:
        raise CapsError("invalid_usage", "model reply must report cost_usd truthfully (>=0), got %r" % (cost,))
    if tokens > caps["per_call_max_tokens"]:
        raise CapsError("per_call_token_cap_exceeded", "call used %s tokens > cap %s" % (tokens, caps["per_call_max_tokens"]))
    if cost > caps["per_call_max_cost_usd"]:
        raise CapsError("per_call_cost_cap_exceeded", "call cost %s > cap %s" % (cost, caps["per_call_max_cost_usd"]))
    if usage["tokens"] + tokens > caps["per_run_max_tokens"]:
        return {"record": rule_record, "model_called": False, "reason": "run_token_cap_exceeded_before_commit"}
    if usage["cost_usd"] + cost > caps["per_run_max_cost_usd"]:
        return {"record": rule_record, "model_called": False, "reason": "run_cost_cap_exceeded_before_commit"}

    usage["calls"] += 1
    usage["tokens"] += tokens
    usage["cost_usd"] = round(usage["cost_usd"] + cost, 10)
    usage["per_call"].append({"comment_id": key, "tokens": tokens, "cost_usd": cost})
    seen.add(key)

    cause = reply.get("cause")
    object_id = reply.get("object")
    attitude = reply.get("attitude")
    if cause not in TAXONOMY_CAUSES:
        cause = "unknown"
    if object_id not in TAXONOMY_OBJECTS:
        object_id = "unknown"
    if attitude not in TAXONOMY_ATTITUDES:
        attitude = "unknown"
    span = reply.get("evidence_span")
    if not isinstance(span, dict) or not isinstance(span.get("start"), int) or not isinstance(span.get("end"), int):
        span = rule_record.get("evidence_span") or {"start": 0, "end": 0, "quote": ""}
    if span.get("quote") is None:
        span = dict(span)
        span["quote"] = text[span["start"]:span["end"]]
    record = dict(rule_record)
    record.update({
        "object": object_id,
        "attitude": attitude,
        "cause": cause,
        "evidence_span": span,
        "labels": [cause, "model_assisted", "线索"],
        "rule": None,
        "confidence": "low",
        "ambiguous": True,
        "method": "model",
        "output_kind": LEAD_LABEL,
        "calibrated": False,
        "note": "bounded model pass on an ambiguous sample; simulated/stubbed in this offline experiment; a lead only",
    })
    return {"record": record, "model_called": True, "reason": "ambiguous_model_pass"}


# --- CLI --------------------------------------------------------------------------------------

def main(argv=None):
    parser = argparse.ArgumentParser(prog="classify.py", description="Taste RSI T05 rule-first comment classifier (offline)")
    parser.add_argument("--text", default=None, help="comment text (plain or HN HTML)")
    parser.add_argument("--file", default=None, help="JSON file with a comment object")
    parser.add_argument("--id", default=None)
    parser.add_argument("--author", default=None)
    parser.add_argument("--created-at", default=None)
    parser.add_argument("--json", action="store_true")
    args = parser.parse_args(argv)
    if args.file:
        with open(args.file, encoding="utf-8") as handle:
            item = json.load(handle)
    elif args.text is not None:
        item = {"text": args.text, "id": args.id, "author": args.author, "created_at": args.created_at}
    else:
        parser.print_help()
        return 2
    record = classify_comment(item)
    if args.json:
        print(json.dumps(record, indent=2, sort_keys=True, ensure_ascii=False))
    else:
        print("%s: object=%s attitude=%s cause=%s rule=%s ambiguous=%s evidence=%r" % (
            record.get("comment_id"), record["object"], record["attitude"], record["cause"],
            record["rule"], record["ambiguous"], record["evidence_span"]["quote"]))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())

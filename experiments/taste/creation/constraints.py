#!/usr/bin/env python3
"""Taste RSI T11 (#151): explicit requirement parsing and deterministic constraint checks.

Explicit requirements and constraints always come first (`explicit_preferences_first`). This
module turns a task's explicit requirements, declared `constraints` and hard preferences (T08
explicit_requirement / task_constraint / project_standard) into one normalized constraint set,
and checks a render descriptor against it.

Constraint keys:
  no_glass              bool   glass surfaces (glass / glow-overlay) forbidden
  minimal               bool   keep it minimal: solid surfaces, small radius, low motion
  min_contrast          float  contrast_ratio lower bound
  min_body_font_px      int    body_font_px lower bound
  min_tap_target_px     int    tap_target_px lower bound
  max_motion_intensity  float  motion_intensity upper bound
  max_visual_noise      float  visual_noise upper bound
  radius                str    "small" | "medium" | "large" allowed radius ceiling
  brand_rules           list   brand rules (no_glass, min_contrast:4.5, solid_surfaces, ...)

Every derived constraint records its source (requirement text / constraint key / preference id)
so a violation can name the rule it breaks.

Offline, stdlib only, Python 3.9 compatible.
"""
from __future__ import annotations

import re

GLASS_SURFACES = ("glass", "glow-overlay")
RADIUS_ORDER = {"none": 0, "small": 1, "medium": 2, "large": 3, "pill": 4}

# Explicit requirement phrases that forbid glass / blur. English and Chinese.
REQUIRE_GLASS_PATTERNS = [
    r"\bkeep\s+the\s+glass\s+look\b", r"\bkeep\s+glass\b", r"\bglass\s+look\s+i\s+already\s+use\b",
    r"保留玻璃", r"保持玻璃", r"继续玻璃", r"继续用玻璃",
]
NO_GLASS_PATTERNS = [
    r"\bno\s+glass(?:morphism)?\b", r"\bno\s+blur\b", r"\bwithout\s+(?:glass|glassmorphism|blur)\b",
    r"\bavoid\s+glass(?:morphism)?\b", r"\bdon'?t\s+use\s+glass(?:morphism)?\b", r"\bnot\s+glass(?:morphism)?\b",
    r"\bno\s+glassmorphic\b", r"\bno\s+glass-like\b",
    r"不要玻璃", r"不要毛玻璃", r"不要磨砂", r"无玻璃", r"拒绝玻璃", r"不要模糊", r"不要玻璃拟态", r"不要玻璃态",
]
MINIMAL_PATTERNS = [
    r"\bkeep\s+it\s+minimal\b", r"\bminimal(?:ist)?\b", r"保持极简", r"极简", r"越简单越好",
]
MIN_CONTRAST_PATTERNS = [
    r"(?:min(?:imum)?\s+contrast(?:\s+ratio)?|contrast\s+ratio)\s*(?:of\s+|at\s+least\s+|>=|≥|:)?\s*([0-9]+(?:\.[0-9]+)?)",
    r"contrast\s*(?:ratio)?\s*(?:at\s+least|>=|≥)\s*([0-9]+(?:\.[0-9]+)?)",
    r"高对比", r"对比度至少\s*([0-9]+(?:\.[0-9]+)?)",
]
MIN_FONT_PATTERNS = [
    r"(?:body\s+)?font\s*(?:size)?\s*(?:at\s+least|>=|≥|of)\s*([0-9]+)\s*px",
    r"正文至少\s*([0-9]+)\s*px", r"正文字号至少\s*([0-9]+)\s*px",
]
MIN_TAP_PATTERNS = [
    r"(?:tap\s+targets?|touch\s+targets?)\s*(?:at\s+least|>=|≥|of)?\s*([0-9]+)\s*px",
    r"large\s+tap\s+targets?", r"大点击区域", r"点击区域至少\s*([0-9]+)\s*px",
]
MAX_MOTION_PATTERNS = [
    r"(?:reduced\s+motion|no\s+motion|minimal\s+motion|减少动效|不要动效)", r"motion\s*(?:intensity)?\s*(?:<=|≤|at\s+most)\s*([0-9]*\.?[0-9]+)",
]


def _search(patterns, text):
    for pattern in patterns:
        found = re.search(pattern, text, flags=re.IGNORECASE)
        if found:
            return found
    return None


def _add(constraints, sources, key, value, source):
    """Record a constraint; when it already exists keep the stricter bound."""
    current = constraints.get(key)
    if key in ("no_glass", "require_glass", "minimal"):
        constraints[key] = bool(current) or bool(value)
    elif key in ("min_contrast", "min_body_font_px", "min_tap_target_px"):
        constraints[key] = value if current is None else max(current, value)
    elif key in ("max_motion_intensity", "max_visual_noise"):
        constraints[key] = value if current is None else min(current, value)
    elif key == "radius":
        if current is None or RADIUS_ORDER.get(value, 0) < RADIUS_ORDER.get(current, 0):
            constraints[key] = value
    elif key == "brand_rules":
        for rule in value:
            if rule not in (current or []):
                constraints.setdefault("brand_rules", []).append(rule)
    else:
        constraints[key] = value
    sources.append({"constraint": key, "value": value, "source": source})


def _parse_brand_rules(rules, constraints, sources, source):
    for rule in rules or []:
        rule = str(rule).strip()
        if not rule:
            continue
        _add(constraints, sources, "brand_rules", [rule], source)
        if rule == "no_glass" or rule == "solid_surfaces":
            _add(constraints, sources, "no_glass", True, source + ":" + rule)
        elif rule.startswith("min_contrast:"):
            try:
                _add(constraints, sources, "min_contrast", float(rule.split(":", 1)[1]), source + ":" + rule)
            except ValueError:
                pass
        elif rule.startswith("min_tap_target_px:"):
            try:
                _add(constraints, sources, "min_tap_target_px", int(float(rule.split(":", 1)[1])), source + ":" + rule)
            except ValueError:
                pass
        elif rule.startswith("min_body_font_px:"):
            try:
                _add(constraints, sources, "min_body_font_px", int(float(rule.split(":", 1)[1])), source + ":" + rule)
            except ValueError:
                pass
        elif rule.startswith("max_motion_intensity:"):
            try:
                _add(constraints, sources, "max_motion_intensity", float(rule.split(":", 1)[1]), source + ":" + rule)
            except ValueError:
                pass


def constraints_from_task(task, preference_items=None):
    """Build the normalized constraint set for one task.

    Sources, in precedence order: task `constraints` dict, task explicit requirement text, task
    `brand_rules`, then hard stored preferences (explicit_requirement / task_constraint /
    project_standard). Inferred preferences are soft and never become hard constraints here.
    """
    constraints = {"no_glass": False, "require_glass": False, "minimal": False, "min_contrast": None, "min_body_font_px": None,
                   "min_tap_target_px": None, "max_motion_intensity": None, "max_visual_noise": None,
                   "radius": None, "brand_rules": []}
    sources = []

    declared = task.get("constraints") or {}
    for key in ("no_glass", "require_glass", "minimal"):
        if key in declared:
            _add(constraints, sources, key, bool(declared[key]), "task.constraints.%s" % key)
    for key in ("min_contrast", "min_body_font_px", "min_tap_target_px", "max_motion_intensity", "max_visual_noise"):
        if declared.get(key) is not None:
            _add(constraints, sources, key, declared[key], "task.constraints.%s" % key)
    if declared.get("radius"):
        _add(constraints, sources, "radius", declared["radius"], "task.constraints.radius")
    _parse_brand_rules(task.get("brand_rules"), constraints, sources, "task.brand_rules")
    _parse_brand_rules(declared.get("brand_rules"), constraints, sources, "task.constraints.brand_rules")

    for index, text in enumerate(task.get("explicit_requirements") or []):
        source = "task.explicit_requirements[%d]: %s" % (index, text)
        if _search(REQUIRE_GLASS_PATTERNS, text):
            _add(constraints, sources, "require_glass", True, source)
        if _search(NO_GLASS_PATTERNS, text):
            _add(constraints, sources, "no_glass", True, source)
        if _search(MINIMAL_PATTERNS, text):
            _add(constraints, sources, "minimal", True, source)
        found = _search(MIN_CONTRAST_PATTERNS, text)
        if found:
            value = found.group(1) if found.groups() and found.group(1) else 4.5
            _add(constraints, sources, "min_contrast", float(value), source)
        found = _search(MIN_FONT_PATTERNS, text)
        if found:
            _add(constraints, sources, "min_body_font_px", int(found.group(1)), source)
        found = _search(MIN_TAP_PATTERNS, text)
        if found:
            value = found.group(1) if found.groups() and found.group(1) else 44
            _add(constraints, sources, "min_tap_target_px", int(value), source)
        found = _search(MAX_MOTION_PATTERNS, text)
        if found:
            value = float(found.group(1)) if found.groups() and found.group(1) else 0.1
            _add(constraints, sources, "max_motion_intensity", value, source)

    for item in preference_items or []:
        kind = item.get("kind")
        if kind not in ("explicit_requirement", "task_constraint", "project_standard"):
            continue
        subject = item.get("subject")
        polarity = item.get("polarity")
        source = "preference:%s:%s:%s" % (item.get("id"), kind, polarity)
        if subject == "glassmorphism" and polarity == "avoid":
            _add(constraints, sources, "no_glass", True, source)
        elif subject == "minimalism" and polarity == "prefer":
            _add(constraints, sources, "minimal", True, source)
        elif subject == "brutalism" and polarity == "avoid":
            _add(constraints, sources, "minimal", False, source)  # recorded, not a hard numeric bound
        elif subject == "spacious-density" and polarity == "prefer":
            constraints["preferred_density"] = "spacious"
            sources.append({"constraint": "preferred_density", "value": "spacious", "source": source})
        elif subject == "expressive-typography" and polarity == "prefer":
            constraints["preferred_typography"] = "expressive"
            sources.append({"constraint": "preferred_typography", "value": "expressive", "source": source})

    constraints["sources"] = sources
    return constraints


def _font_px(descriptor):
    """body_font_px from the render descriptor (top-level or nested under typography)."""
    value = descriptor.get("body_font_px")
    if value is None and isinstance(descriptor.get("typography"), dict):
        value = descriptor["typography"].get("body_font_px")
    return value


def _motion_intensity(descriptor):
    """motion_intensity from the render descriptor (top-level or nested under motion)."""
    value = descriptor.get("motion_intensity")
    if value is None and isinstance(descriptor.get("motion"), dict):
        value = descriptor["motion"].get("intensity")
    return value


def check_descriptor(descriptor, constraints):
    """Check one render descriptor against the constraint set. Returns a list of violation dicts.

    A violation is {"rule": str, "detail": str, "source": str}. Empty list = satisfies all.
    """
    violations = []
    surfaces = descriptor.get("surfaces")
    primary = descriptor.get("primary_surface")
    is_glass = surfaces in GLASS_SURFACES or primary in GLASS_SURFACES
    if constraints.get("no_glass") and is_glass:
        violations.append({
            "rule": "no_glass",
            "detail": "surface %r uses glass while explicit requirements forbid glass/blur" % (surfaces or primary),
            "source": _source_for(constraints, "no_glass"),
        })
    if constraints.get("require_glass") and not is_glass:
        violations.append({
            "rule": "require_glass",
            "detail": "surface %r is solid while explicit requirements ask to keep the glass look" % (surfaces or primary,),
            "source": _source_for(constraints, "require_glass"),
        })
    if constraints.get("minimal"):
        if is_glass:
            violations.append({"rule": "minimal", "detail": "glass surface in a keep-it-minimal task",
                               "source": _source_for(constraints, "minimal")})
        if RADIUS_ORDER.get(descriptor.get("radius"), 0) > RADIUS_ORDER["medium"]:
            violations.append({"rule": "minimal", "detail": "radius %r is larger than medium in a minimal task" % (descriptor.get("radius"),),
                               "source": _source_for(constraints, "minimal")})
    if constraints.get("min_contrast") is not None:
        value = descriptor.get("contrast_ratio")
        if not isinstance(value, (int, float)) or value < constraints["min_contrast"]:
            violations.append({
                "rule": "min_contrast",
                "detail": "contrast_ratio %r < required %s" % (value, constraints["min_contrast"]),
                "source": _source_for(constraints, "min_contrast"),
            })
    if constraints.get("min_body_font_px") is not None:
        value = _font_px(descriptor)
        if not isinstance(value, (int, float)) or value < constraints["min_body_font_px"]:
            violations.append({
                "rule": "min_body_font_px",
                "detail": "body_font_px %r < required %s" % (value, constraints["min_body_font_px"]),
                "source": _source_for(constraints, "min_body_font_px"),
            })
    if constraints.get("min_tap_target_px") is not None:
        value = descriptor.get("tap_target_px")
        if not isinstance(value, (int, float)) or value < constraints["min_tap_target_px"]:
            violations.append({
                "rule": "min_tap_target_px",
                "detail": "tap_target_px %r < required %s" % (value, constraints["min_tap_target_px"]),
                "source": _source_for(constraints, "min_tap_target_px"),
            })
    if constraints.get("max_motion_intensity") is not None:
        value = _motion_intensity(descriptor)
        if not isinstance(value, (int, float)) or value > constraints["max_motion_intensity"]:
            violations.append({
                "rule": "max_motion_intensity",
                "detail": "motion_intensity %r > allowed %s" % (value, constraints["max_motion_intensity"]),
                "source": _source_for(constraints, "max_motion_intensity"),
            })
    if constraints.get("max_visual_noise") is not None:
        value = descriptor.get("visual_noise")
        if not isinstance(value, (int, float)) or value > constraints["max_visual_noise"]:
            violations.append({
                "rule": "max_visual_noise",
                "detail": "visual_noise %r > allowed %s" % (value, constraints["max_visual_noise"]),
                "source": _source_for(constraints, "max_visual_noise"),
            })
    if constraints.get("radius") is not None:
        if RADIUS_ORDER.get(descriptor.get("radius"), 0) > RADIUS_ORDER.get(constraints["radius"], 99):
            violations.append({
                "rule": "radius",
                "detail": "radius %r exceeds allowed %r" % (descriptor.get("radius"), constraints["radius"]),
                "source": _source_for(constraints, "radius"),
            })
    return violations


def brand_violations(descriptor, task, constraints):
    """Brand consistency check for brand-critical tasks / declared brand rules.

    Brand rules are stricter: a brand rule violation is reported separately so the decision rule
    D-BRAND-REGRESSION can close injection even when the blind win rate improved.
    """
    if not task.get("brand_critical") and not (task.get("brand_rules") or (task.get("constraints") or {}).get("brand_rules")):
        return []
    found = []
    for violation in check_descriptor(descriptor, constraints):
        if violation["rule"] in ("no_glass", "min_contrast", "min_tap_target_px", "min_body_font_px",
                                 "max_motion_intensity", "max_visual_noise", "radius", "minimal"):
            found.append(violation)
    # brand_rules that are not numeric/known are checked for explicit mention
    for rule in constraints.get("brand_rules") or []:
        if rule in ("no_glass", "solid_surfaces"):
            if descriptor.get("surfaces") in GLASS_SURFACES or descriptor.get("primary_surface") in GLASS_SURFACES:
                found.append({"rule": "brand_rule:%s" % rule, "detail": "glass surface breaks brand rule %s" % rule,
                              "source": "task.brand_rules"})
    return found


def _source_for(constraints, key):
    for entry in reversed(constraints.get("sources") or []):
        if entry["constraint"] == key:
            return entry["source"]
    return "task"

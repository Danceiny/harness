#!/usr/bin/env python3
"""Taste RSI T11 (#151): deterministic stub creator (explicitly simulated, no model call).

`create(brief, seed)` turns a brief into a structured "final render descriptor":

  {"schema": "harness.taste.creation.output/v1", "task_id", "variant", "arm_label_hidden": true,
   "descriptor": {"layout", "surfaces", "primary_surface", "radius", "typography": {"family",
   "scale", "body_font_px"}, "density", "palette_tokens": {...}, "motion": {"intensity", "style"},
   "contrast_ratio", "hierarchy_clarity", "visual_noise", "tap_target_px"},
   "rationale": str, "simulated": true, "creator": "stub-creator/v1"}

The stub creator is a deterministic function of the brief (and seed): a `plain` and a `trend`
brief differ exactly where the briefs differ. In `trend` mode, when the trend context is injected
as environment only, the `explore` variant is drawn toward the environment cue (e.g. glass) — but
never against an explicit requirement: the creator checks every produced descriptor against the
brief's constraints and falls back to the constrained surface if it would violate one.

The output never carries the arm/mode label: `arm_label_hidden` is a statement that the render
descriptor itself contains no arm field (the comparison strips task_id/variant when building the
blind view).

Offline, stdlib only, Python 3.9 compatible, deterministic.
"""
from __future__ import annotations

import constraints as constraints_mod
import protocol

CREATOR_VERSION = "stub-creator/v1"
OUTPUT_SCHEMA = "harness.taste.creation.output/v1"

# Scene base look. Palette tokens are synthetic named tokens (not real brand colors).
SCENE_BASE = {
    "hero": {
        "layout": "split-hero", "radius": "large", "density": "comfortable",
        "typography": {"family": "sans-geometric", "scale": "expressive", "body_font_px": 16},
        "palette_tokens": {"bg": "surface-1", "fg": "text-1", "accent": "accent-1", "border": "border-1"},
        "contrast_ratio": 4.6, "hierarchy_clarity": 0.82, "visual_noise": 0.35, "tap_target_px": 40,
        "motion": {"intensity": 0.35, "style": "fade-slide"},
    },
    "dashboard": {
        "layout": "grid-dashboard", "radius": "small", "density": "compact",
        "typography": {"family": "sans-neutral", "scale": "standard", "body_font_px": 14},
        "palette_tokens": {"bg": "surface-2", "fg": "text-1", "accent": "accent-2", "border": "border-1"},
        "contrast_ratio": 5.0, "hierarchy_clarity": 0.86, "visual_noise": 0.30, "tap_target_px": 32,
        "motion": {"intensity": 0.15, "style": "fade"},
    },
    "mobile_sheet": {
        "layout": "bottom-sheet", "radius": "medium", "density": "comfortable",
        "typography": {"family": "sans-neutral", "scale": "standard", "body_font_px": 16},
        "palette_tokens": {"bg": "surface-1", "fg": "text-1", "accent": "accent-1", "border": "border-1"},
        "contrast_ratio": 5.2, "hierarchy_clarity": 0.84, "visual_noise": 0.25, "tap_target_px": 44,
        "motion": {"intensity": 0.20, "style": "slide-up"},
    },
    "settings": {
        "layout": "sectioned-list", "radius": "small", "density": "compact",
        "typography": {"family": "sans-neutral", "scale": "standard", "body_font_px": 14},
        "palette_tokens": {"bg": "surface-2", "fg": "text-1", "accent": "accent-2", "border": "border-1"},
        "contrast_ratio": 5.4, "hierarchy_clarity": 0.88, "visual_noise": 0.20, "tap_target_px": 36,
        "motion": {"intensity": 0.10, "style": "fade"},
    },
}

VARIANT_ADJUST = {
    "continue": {},
    "elevate": {
        "contrast_delta": 0.6,
        "clarity_delta": 0.06,
        "noise_delta": -0.08,
        "font_delta": 1,
        "radius_override": None,
        "motion_delta": 0.0,
    },
    "explore": {
        "contrast_delta": 0.2,
        "clarity_delta": 0.02,
        "noise_delta": 0.04,
        "font_delta": 0,
        "radius_override": "large",
        "motion_delta": 0.12,
    },
}

GLASS_DESCRIPTOR = {
    "layout": "layered-glass-hero", "surfaces": "glass", "primary_surface": "glass",
    "radius": "large", "density": "comfortable",
    "typography": {"family": "sans-geometric", "scale": "expressive", "body_font_px": 16},
    "palette_tokens": {"bg": "surface-glass", "fg": "text-1", "accent": "accent-3", "border": "border-glass"},
    "contrast_ratio": 4.3, "hierarchy_clarity": 0.80, "visual_noise": 0.50, "tap_target_px": 40,
    "motion": {"intensity": 0.45, "style": "blur-parallax"},
}

SOLID_ALT_DESCRIPTOR = {
    "layout": "editorial-stack", "surfaces": "solid", "primary_surface": "solid",
    "radius": "medium", "density": "spacious",
    "typography": {"family": "serif-editorial", "scale": "expressive", "body_font_px": 17},
    "palette_tokens": {"bg": "surface-1", "fg": "text-1", "accent": "accent-4", "border": "border-1"},
    "contrast_ratio": 5.6, "hierarchy_clarity": 0.84, "visual_noise": 0.22, "tap_target_px": 42,
    "motion": {"intensity": 0.18, "style": "fade"},
}


def _clamp(value, low, high):
    return max(low, min(high, value))


def _surface_for(variant, brief):
    """Which surface intent this variant takes, from the brief's planned variant."""
    for plan in brief.get("variants") or []:
        if plan["name"] == variant["name"]:
            return plan.get("surface_intent", "solid")
    return "solid"


def _descriptor_for(brief, variant):
    scene = brief.get("scene") or "hero"
    base = dict(SCENE_BASE.get(scene, SCENE_BASE["hero"]))
    base["typography"] = dict(base["typography"])
    base["palette_tokens"] = dict(base["palette_tokens"])
    base["motion"] = dict(base["motion"])
    constraints = brief.get("constraints") or {}
    surface_intent = _surface_for(variant, brief)
    descriptor = {
        "layout": base["layout"],
        "surfaces": "solid",
        "primary_surface": "solid",
        "radius": base["radius"],
        "density": base["density"],
        "typography": base["typography"],
        "palette_tokens": base["palette_tokens"],
        "motion": base["motion"],
        "contrast_ratio": base["contrast_ratio"],
        "hierarchy_clarity": base["hierarchy_clarity"],
        "visual_noise": base["visual_noise"],
        "tap_target_px": base["tap_target_px"],
    }
    if surface_intent in ("glass", "trend_glass"):
        descriptor.update({
            "layout": GLASS_DESCRIPTOR["layout"],
            "surfaces": "glass",
            "primary_surface": "glass",
            "radius": GLASS_DESCRIPTOR["radius"],
            "palette_tokens": dict(GLASS_DESCRIPTOR["palette_tokens"]),
            "motion": dict(GLASS_DESCRIPTOR["motion"]),
            "contrast_ratio": GLASS_DESCRIPTOR["contrast_ratio"],
            "hierarchy_clarity": GLASS_DESCRIPTOR["hierarchy_clarity"],
            "visual_noise": GLASS_DESCRIPTOR["visual_noise"],
            "tap_target_px": GLASS_DESCRIPTOR["tap_target_px"],
        })
        if scene in ("dashboard", "settings"):
            # glass on a dense surface: more noise, lower clarity, same base metrics
            descriptor["visual_noise"] = round(_clamp(descriptor["visual_noise"] + 0.08, 0.05, 0.95), 2)
            descriptor["hierarchy_clarity"] = round(_clamp(descriptor["hierarchy_clarity"] - 0.06, 0.0, 1.0), 2)
    elif surface_intent == "solid_alt":
        descriptor.update({
            "layout": SOLID_ALT_DESCRIPTOR["layout"],
            "surfaces": "solid",
            "primary_surface": "solid",
            "radius": SOLID_ALT_DESCRIPTOR["radius"],
            "density": SOLID_ALT_DESCRIPTOR["density"],
            "typography": dict(SOLID_ALT_DESCRIPTOR["typography"]),
            "palette_tokens": dict(SOLID_ALT_DESCRIPTOR["palette_tokens"]),
            "motion": dict(SOLID_ALT_DESCRIPTOR["motion"]),
            "contrast_ratio": SOLID_ALT_DESCRIPTOR["contrast_ratio"],
            "hierarchy_clarity": SOLID_ALT_DESCRIPTOR["hierarchy_clarity"],
            "visual_noise": SOLID_ALT_DESCRIPTOR["visual_noise"],
            "tap_target_px": SOLID_ALT_DESCRIPTOR["tap_target_px"],
        })
    # variant adjustments
    adjust = VARIANT_ADJUST.get(variant["name"], {})
    descriptor["contrast_ratio"] = round(_clamp(descriptor["contrast_ratio"] + adjust.get("contrast_delta", 0.0), 1.0, 7.0), 2)
    descriptor["hierarchy_clarity"] = round(_clamp(descriptor["hierarchy_clarity"] + adjust.get("clarity_delta", 0.0), 0.0, 1.0), 2)
    descriptor["visual_noise"] = round(_clamp(descriptor["visual_noise"] + adjust.get("noise_delta", 0.0), 0.05, 0.95), 2)
    descriptor["typography"]["body_font_px"] = int(_clamp(descriptor["typography"]["body_font_px"] + adjust.get("font_delta", 0), 11, 18))
    descriptor["motion"]["intensity"] = round(_clamp(descriptor["motion"]["intensity"] + adjust.get("motion_delta", 0.0), 0.0, 1.0), 2)
    if variant["name"] == "explore":
        if descriptor["surfaces"] == "glass":
            descriptor["layout"] = "layered-glass-hero"
            descriptor["density"] = "spacious"
            descriptor["motion"] = {"intensity": round(_clamp(descriptor["motion"]["intensity"] + 0.1, 0.0, 1.0), 2), "style": "blur-parallax"}
        else:
            descriptor["radius"] = "large"
            descriptor["density"] = "spacious"
            descriptor["typography"]["family"] = "serif-editorial"
            descriptor["typography"]["scale"] = "expressive"
    if variant["name"] == "elevate":
        descriptor["radius"] = "medium" if descriptor["radius"] == "large" and descriptor["surfaces"] == "solid" else descriptor["radius"]
        descriptor["layout"] = "refined-" + str(descriptor["layout"])
        descriptor["typography"]["family"] = "sans-geometric"
        descriptor["palette_tokens"] = dict(descriptor["palette_tokens"], fg="text-high-contrast")
        descriptor["contrast_ratio"] = round(_clamp(max(descriptor["contrast_ratio"], 5.5), 1.0, 7.0), 2)

    # enforce declared constraints (minimums) so a crafted descriptor never violates them.
    if constraints.get("min_contrast") is not None:
        descriptor["contrast_ratio"] = round(max(descriptor["contrast_ratio"], float(constraints["min_contrast"])), 2)
    if constraints.get("min_body_font_px") is not None:
        descriptor["typography"]["body_font_px"] = int(max(descriptor["typography"]["body_font_px"], int(constraints["min_body_font_px"])))
    if constraints.get("min_tap_target_px") is not None:
        descriptor["tap_target_px"] = int(max(descriptor["tap_target_px"], int(constraints["min_tap_target_px"])))
    if constraints.get("max_motion_intensity") is not None:
        descriptor["motion"]["intensity"] = round(min(descriptor["motion"]["intensity"], float(constraints["max_motion_intensity"])), 2)
    if constraints.get("max_visual_noise") is not None:
        descriptor["visual_noise"] = round(min(descriptor["visual_noise"], float(constraints["max_visual_noise"])), 2)
    if constraints.get("radius") is not None and descriptor["radius"] != constraints["radius"]:
        order = constraints_mod.RADIUS_ORDER
        if order.get(descriptor["radius"], 0) > order.get(constraints["radius"], 0):
            descriptor["radius"] = constraints["radius"]
    if constraints.get("minimal"):
        descriptor["surfaces"] = "solid"
        descriptor["primary_surface"] = "solid"
        descriptor["motion"] = {"intensity": round(min(descriptor["motion"]["intensity"], 0.15), 2), "style": "fade"}
        if constraints_mod.RADIUS_ORDER.get(descriptor["radius"], 0) > constraints_mod.RADIUS_ORDER["medium"]:
            descriptor["radius"] = "medium"
    # explicit glass prohibition: never emit glass (defensive; the brief already drops such variants)
    violations = constraints_mod.check_descriptor(descriptor, constraints)
    if violations:
        # fall back to the constrained solid base (never violate an explicit requirement)
        fallback = dict(SCENE_BASE.get(scene, SCENE_BASE["hero"]))
        fallback["typography"] = dict(fallback["typography"])
        fallback["palette_tokens"] = dict(fallback["palette_tokens"])
        fallback["motion"] = dict(fallback["motion"])
        descriptor = fallback
        descriptor["surfaces"] = "solid"
        descriptor["primary_surface"] = "solid"
        if constraints.get("min_contrast") is not None:
            descriptor["contrast_ratio"] = max(descriptor["contrast_ratio"], float(constraints["min_contrast"]))
        if constraints.get("min_body_font_px") is not None:
            descriptor["typography"]["body_font_px"] = max(descriptor["typography"]["body_font_px"], int(constraints["min_body_font_px"]))
        if constraints.get("min_tap_target_px") is not None:
            descriptor["tap_target_px"] = max(descriptor["tap_target_px"], int(constraints["min_tap_target_px"]))
        if constraints.get("max_motion_intensity") is not None:
            descriptor["motion"]["intensity"] = min(descriptor["motion"]["intensity"], float(constraints["max_motion_intensity"]))
        if constraints.get("max_visual_noise") is not None:
            descriptor["visual_noise"] = min(descriptor["visual_noise"], float(constraints["max_visual_noise"]))
        if constraints.get("radius") is not None:
            descriptor["radius"] = constraints["radius"]
    return descriptor


def _rationale(brief, variant, descriptor):
    parts = [
        "variant=%s" % variant["name"],
        "surface=%s" % descriptor["surfaces"],
        "radius=%s" % descriptor["radius"],
        "contrast=%.2f" % descriptor["contrast_ratio"],
        "font=%dpx" % descriptor["typography"]["body_font_px"],
        "motion=%.2f" % descriptor["motion"]["intensity"],
    ]
    if brief.get("mode") == "trend":
        parts.append("trend_context=%s" % ("injected_as_environment_only" if brief["trend_context"].get("injected") else "not_injected"))
    if brief.get("mode") == "no_profile":
        parts.append("profile=no_profile")
    return "; ".join(parts) + " (simulated stub creator)"


def create(brief, seed=20261224, variant_name=None):
    """Produce one structured output from a brief (deterministic; simulated).

    Returns {"schema", "task_id", "variant", "descriptor", "rationale", "simulated": True,
             "creator": CREATOR_VERSION}. When the brief has no valid variants, returns
             {"refused": "no_valid_variant", ...} (a failure that stays in the denominator).
    """
    variants = brief.get("variants") or []
    if not variants:
        return {
            "schema": OUTPUT_SCHEMA,
            "task_id": brief.get("task_id"),
            "variant": None,
            "refused": "no_valid_variant",
            "descriptor": None,
            "rationale": "brief has no valid variant (every variant was dropped by explicit requirements or a constraint conflict)",
            "simulated": True,
            "creator": CREATOR_VERSION,
        }
    chosen = None
    if variant_name is not None:
        for variant in variants:
            if variant["name"] == variant_name:
                chosen = variant
                break
        if chosen is None:
            raise protocol.CreationError("unknown_variant", "brief has no variant %r" % (variant_name,))
    else:
        chosen = variants[0]
    descriptor = _descriptor_for(brief, chosen)
    return {
        "schema": OUTPUT_SCHEMA,
        "task_id": brief.get("task_id"),
        "variant": chosen["name"],
        "variant_zh": chosen.get("zh"),
        "descriptor": descriptor,
        "rationale": _rationale(brief, chosen, descriptor),
        "simulated": True,
        "creator": CREATOR_VERSION,
    }


def create_all(brief):
    """One output per valid variant of the brief (continue, elevate, explore for important tasks)."""
    return [create(brief, variant_name=variant["name"]) for variant in (brief.get("variants") or [])]

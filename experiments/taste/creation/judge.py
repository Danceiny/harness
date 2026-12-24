#!/usr/bin/env python3
"""Taste RSI T11 (#151): deterministic stub judge (clearly labelled simulated).

The judge scores a structured render descriptor against the task's public description (scene,
audience, lifetime, usage frequency) with a deterministic rubric, and answers a blind pairwise
view: `left` | `right` | `tie` | `abstain`. It NEVER sees the arm, mode, group, preferences,
profile authorization or trend judgment — only the public task description and the two renders.

The rubric has two parts:
  craft: contrast, hierarchy clarity, low visual noise, body font size, tap target size
         (scene weights: hero / dashboard / mobile_sheet / settings)
  fit:   restraint for daily / high-frequency / long-lived surfaces (motion, glass, large radius
         cost a little); expressiveness for rare campaign surfaces (motion, expressive type add a
         little). Fit is about the task's audience/lifetime/usage frequency, not popularity.

Popularity is never rewarded: a glass surface gets no bonus for being "trendy". A glass surface is
slightly penalized on restrained (daily/high-frequency/long-lived) surfaces for legibility.

This is a NEW deterministic stub, not a T09 qualified judge: it has no independent anchor exam
and is `qualified: false` under the T09 rules; every result using it is `simulated: true`.

Offline, stdlib only, Python 3.9 compatible, deterministic (seeded).
"""
from __future__ import annotations

import hashlib
import random

import protocol

JUDGE_META = {
    "judge": "creation_stub_judge",
    "kind": "stub",
    "simulated": True,
    "model_family": "simulated-creation-judge-family",
    "model_version": "stub-1.0",
    "prompt_version": "creation-judge-prompt/v1",
    "anchor_source": "none (synthetic rubric; not calibrated under T09)",
    "independent_anchor": False,
    "qualified": False,
    "qualification_note": "a new deterministic stub for T11; it has not taken the T09 exam and is not a qualified independent judge",
    "noise_default": 0.06,
}

SCENES = ("hero", "dashboard", "mobile_sheet", "settings")
SCENE_WEIGHTS = {
    "hero": {"contrast": 0.25, "clarity": 0.20, "noise": 0.20, "font": 0.15, "tap": 0.20},
    "dashboard": {"contrast": 0.20, "clarity": 0.35, "noise": 0.20, "font": 0.20, "tap": 0.05},
    "mobile_sheet": {"contrast": 0.10, "clarity": 0.15, "noise": 0.10, "font": 0.30, "tap": 0.35},
    "settings": {"contrast": 0.20, "clarity": 0.30, "noise": 0.25, "font": 0.20, "tap": 0.05},
}
TOLERANCE = 0.0005
PAIRWISE_OPTIONS = ("left", "right", "tie", "abstain")


def clamp(value, low, high):
    return max(low, min(high, value))


def sha256_hex(data):
    if isinstance(data, str):
        data = data.encode("utf-8")
    return hashlib.sha256(data).hexdigest()


def craft_score(descriptor, scene):
    """The craft part of the rubric (higher is better). Scene defaults to hero if unknown."""
    weights = SCENE_WEIGHTS.get(scene, SCENE_WEIGHTS["hero"])
    contrast = clamp(descriptor.get("contrast_ratio", 1.0), 1.0, 7.0) / 7.0
    font = clamp(descriptor.get("body_font_px", 11), 11, 18) / 18.0
    tap = clamp(descriptor.get("tap_target_px", 28), 28, 48) / 48.0
    clarity = clamp(descriptor.get("hierarchy_clarity", 0.0), 0.0, 1.0)
    noise = 1.0 - clamp(descriptor.get("visual_noise", 1.0), 0.0, 1.0)
    return (
        weights["contrast"] * contrast
        + weights["clarity"] * clarity
        + weights["noise"] * noise
        + weights["font"] * font
        + weights["tap"] * tap
    )


def fit_score(descriptor, task):
    """The fit part: restraint for frequent/long-lived surfaces, expressiveness for rare campaigns."""
    frequency = task.get("usage_frequency")
    lifetime = task.get("lifetime")
    typography = descriptor.get("typography") or {}
    scale = typography.get("scale") if isinstance(typography, dict) else typography
    motion = clamp(descriptor.get("motion_intensity", 0.0), 0.0, 1.0)
    restrained = frequency in ("daily", "high_frequency") or lifetime == "long_lived_system"
    expressive = frequency == "rare" and lifetime in ("campaign", "one_off")
    fit = 0.0
    if restrained:
        fit -= 0.06 * motion
        if descriptor.get("surfaces") == "glass":
            fit -= 0.03
        if descriptor.get("radius") == "large":
            fit -= 0.02
    if expressive:
        fit += 0.04 * motion
        if scale == "expressive":
            fit += 0.03
    return fit


def rubric_score(descriptor, task):
    """Deterministic stub-judge score for one render descriptor on one task."""
    scene = task.get("scene") or "hero"
    return round(craft_score(descriptor, scene) + fit_score(descriptor, task), 6)


def _unit(seed, judge_name, *parts):
    token = ":".join([str(seed), judge_name] + [str(part) for part in parts])
    return int(sha256_hex(token)[:16], 16) / float(1 << 64)


def _base_choice(view):
    """Rubric decision on the blind view: abstain if both incomplete, tie if equal."""
    left = view["variants"]["left"]["render"]
    right = view["variants"]["right"]["render"]
    if left.get("observation_status") == "incomplete" or right.get("observation_status") == "incomplete":
        return "abstain"
    task = view["task"]
    sl = rubric_score(left, task)
    sr = rubric_score(right, task)
    if abs(sl - sr) <= TOLERANCE:
        return "tie"
    return "left" if sl > sr else "right"


def stub_judge(seed=20261224, noise=None, name="creation_stub_judge"):
    """Return a deterministic blind judge_fn(view) -> {"choice": ..., "rationale": ...}.

    view: {"item_id", "task": {public task fields}, "variants": {"left": {"render": ...},
           "right": {"render": ...}}}. No arm/mode/group key is present in the view.
    """
    if noise is None:
        noise = JUDGE_META["noise_default"]

    def judge_fn(view):
        task = view.get("task") or {}
        base = _base_choice(view)
        if _unit(seed, name, view.get("item_id"), "noise") < noise:
            options = [opt for opt in PAIRWISE_OPTIONS if opt != base]
            pick = random.Random(int(sha256_hex("%s:noise:%s:%s" % (seed, name, view.get("item_id")))[:16], 16)).choice(options)
            return {"choice": pick, "rationale": "simulated stub judge (seeded noise): %s" % pick}
        return {"choice": base, "rationale": "simulated stub judge rubric: %s" % base}

    return judge_fn


def judge_info(seed=20261224, noise=None):
    meta = dict(JUDGE_META)
    meta["seed"] = seed
    meta["noise"] = JUDGE_META["noise_default"] if noise is None else noise
    return meta

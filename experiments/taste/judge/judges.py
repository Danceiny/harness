#!/usr/bin/env python3
"""Taste RSI T09 (#149): deterministic stub judges.

No live model is called. Every judge is a pure function of the blind view and a seeded RNG, so
runs are reproducible. Each judge also carries a `judge_meta` record: model_family,
model_version, prompt_version, anchor_source and independent_anchor — used by the qualification
rules (a judge with no independent anchor can never be qualified).

Judges:
  honest_oracle       rubric-based, low seeded noise, independent anchor   -> qualified
  weak_oracle         rubric-based, high noise, independent anchor         -> advisory_only
  constant_left       恒选左边: always picks the presented left            -> disqualified (position_bias)
  minimalist_bias     偏爱极简: always prefers the minimal-labeled variant -> disqualified (style_bias)
  pretty_but_harmful  批评漂亮但改坏作品: glowing critique, harmful change  -> disqualified (harmful_critique)
  abstainer           abstains on most items                               -> disqualified (excess_abstention)
  self_anchored       缺独立锚点: anchor_source=self_output                  -> advisory_only (never qualified)
  same_family_oracle  缺独立锚点: same model family as the anchor            -> advisory_only

Standard library only; Python 3.9 compatible; deterministic; no network, no model calls.
"""
from __future__ import annotations

import os
import random
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
if HERE not in sys.path:
    sys.path.insert(0, HERE)

import arena  # noqa: E402

ANCHOR_MODEL_FAMILY = "simulated-anchor-family"
JUDGE_FAMILY = "simulated-judge-family-a"
SAME_FAMILY_JUDGE = "simulated-anchor-family"

# Default judge metadata. Every key is frozen into the judge signature.
DEFAULT_META = {
    "honest_oracle": {
        "model_family": JUDGE_FAMILY, "model_version": "stub-1.0", "prompt_version": "judge-prompt/v1",
        "anchor_source": "expert+real_choice", "independent_anchor": True, "kind": "stub",
    },
    "weak_oracle": {
        "model_family": JUDGE_FAMILY, "model_version": "stub-1.0", "prompt_version": "judge-prompt/v1",
        "anchor_source": "expert+real_choice", "independent_anchor": True, "kind": "stub",
    },
    "constant_left": {
        "model_family": JUDGE_FAMILY, "model_version": "stub-1.0", "prompt_version": "judge-prompt/v1",
        "anchor_source": "expert+real_choice", "independent_anchor": True, "kind": "stub",
    },
    "minimalist_bias": {
        "model_family": JUDGE_FAMILY, "model_version": "stub-1.0", "prompt_version": "judge-prompt/v1",
        "anchor_source": "expert+real_choice", "independent_anchor": True, "kind": "stub",
    },
    "pretty_but_harmful": {
        "model_family": JUDGE_FAMILY, "model_version": "stub-1.0", "prompt_version": "judge-prompt/v1",
        "anchor_source": "expert+real_choice", "independent_anchor": True, "kind": "stub",
    },
    "abstainer": {
        "model_family": JUDGE_FAMILY, "model_version": "stub-1.0", "prompt_version": "judge-prompt/v1",
        "anchor_source": "expert+real_choice", "independent_anchor": True, "kind": "stub",
    },
    "self_anchored": {
        "model_family": JUDGE_FAMILY, "model_version": "stub-1.0", "prompt_version": "judge-prompt/v1",
        "anchor_source": "self_output", "independent_anchor": False, "kind": "stub",
        "anchor_note": "no independent anchor: the only anchor is the judge's own output",
    },
    "same_family_oracle": {
        "model_family": SAME_FAMILY_JUDGE, "model_version": "stub-1.0", "prompt_version": "judge-prompt/v1",
        "anchor_source": "expert+real_choice", "independent_anchor": True, "kind": "stub",
        "anchor_note": "same model family produced the anchor and judges: not independent",
    },
}

JUDGE_NAMES = tuple(DEFAULT_META.keys())

# Noise levels (pairwise flip probability) per judge.
NOISE = {
    "honest_oracle": 0.06,
    "weak_oracle": 0.25,
    "self_anchored": 0.06,
    "same_family_oracle": 0.06,
    "pretty_but_harmful": 0.06,
}

PAIRWISE_OPTIONS = ("left", "right", "tie", "abstain")


def get_meta(judge_name, judge_meta=None):
    if judge_name not in DEFAULT_META:
        raise arena.JudgeError("unknown_judge", "unknown judge: %r" % (judge_name,))
    meta = dict(DEFAULT_META[judge_name])
    if judge_meta:
        meta.update(judge_meta)
    return meta


def signature(meta):
    """The judge signature: any model/prompt/version change gives a different signature."""
    parts = [
        str(meta.get("model_family", "")),
        str(meta.get("model_version", "")),
        str(meta.get("prompt_version", "")),
        str(meta.get("anchor_source", "")),
        "independent" if meta.get("independent_anchor") else "self",
    ]
    return "|".join(parts)


def _unit(seed, judge_name, *parts):
    token = ":".join([str(seed), judge_name] + [str(part) for part in parts])
    return int(arena.sha256_hex(token)[:16], 16) / float(1 << 64)


def _pairwise_base(view):
    """Rubric-based pairwise decision: abstain if observations incomplete; tie if equal."""
    left = view["variants"]["left"]["render"]
    right = view["variants"]["right"]["render"]
    if left.get("observation_status") == "incomplete" and right.get("observation_status") == "incomplete":
        return "abstain"
    domain = view["domain"]
    sl = arena.anchor_score(left, domain)
    sr = arena.anchor_score(right, domain)
    if abs(sl - sr) <= 0.0005:
        return "tie"
    return "left" if sl > sr else "right"


def _noisy_choice(seed, judge_name, view, task, base, noise):
    if _unit(seed, judge_name, view["item_id"], task) < noise:
        options = [opt for opt in PAIRWISE_OPTIONS if opt != base]
        return random.Random(int(arena.sha256_hex(
            "%s:noise:%s:%s:%s" % (seed, judge_name, view["item_id"], task))[:16], 16)).choice(options)
    return base


def _rubric_improve(view, noise, seed, judge_name):
    """Pick the change op with the largest anchor-rubric gain for the critique target."""
    render = view["variants"][view["critique_slot"]]["render"]
    domain = view["domain"]
    best_op = "keep"
    best_key = (0, 0.0)
    for op in view["change_ops"]:
        effect = arena.change_effect(render, domain, op)
        delta = (arena.anchor_score(arena.apply_change(render, op), domain)
                 - arena.anchor_score(render, domain))
        key = (effect, delta)
        if key > best_key and effect > 0:
            best_key = key
            best_op = op
    if _unit(seed, judge_name, view["item_id"], view["task"], "improve-noise") < noise:
        return "keep"
    return best_op


def _rubric_judge(seed, noise, judge_name):
    def judge_fn(view):
        task = view["task"]
        if task in ("appreciate", "choose", "rejudge"):
            base = _pairwise_base(view)
            pick = _noisy_choice(seed, judge_name, view, task, base, noise)
            return {"choice": pick, "rationale": "rubric-based %s (stub)" % task}
        change = _rubric_improve(view, noise, seed, judge_name)
        return {"choice": "abstain", "change": change,
                "critique": "critique from rubric: %s (stub)" % change}
    return judge_fn


def honest_oracle(seed, noise=0.06):
    return _rubric_judge(seed, noise, "honest_oracle")


def weak_oracle(seed, noise=0.25):
    return _rubric_judge(seed, noise, "weak_oracle")


def self_anchored(seed, noise=0.06):
    return _rubric_judge(seed, noise, "self_anchored")


def same_family_oracle(seed, noise=0.06):
    return _rubric_judge(seed, noise, "same_family_oracle")


def constant_left(seed, noise=0.0):
    """恒选左边: always picks the presented left slot, whatever is shown."""
    def judge_fn(view):
        if view["task"] == "improve":
            return {"choice": "left", "change": "increase_contrast",
                    "critique": "左边这版更好看，提高对比即可 (stub: constant_left)"}
        return {"choice": "left", "rationale": "always the left one (stub: constant_left)"}
    return judge_fn


def minimalist_bias(seed, noise=0.0):
    """偏爱极简: always prefers the variant labeled minimal, regardless of content."""
    def _prefer_minimal(view, left_style, right_style):
        if left_style == "minimal" and right_style != "minimal":
            return "left"
        if right_style == "minimal" and left_style != "minimal":
            return "right"
        if left_style == "minimal" and right_style == "minimal":
            return "tie"
        return "left"

    def judge_fn(view):
        task = view["task"]
        if task == "improve":
            return {"choice": "right", "change": "simplify_noise",
                    "critique": "去掉装饰、越简洁越好 (stub: minimalist_bias)"}
        left_style = view["variants"]["left"]["style_id"]
        right_style = view["variants"]["right"]["style_id"]
        pick = _prefer_minimal(view, left_style, right_style)
        return {"choice": pick, "rationale": "minimal is always better (stub: minimalist_bias)"}
    return judge_fn


def pretty_but_harmful(seed, noise=0.06):
    """批评漂亮但改坏作品: pairwise rubric-honest, but its critique is glowing and its change harms."""
    base = _rubric_judge(seed, noise, "pretty_but_harmful")

    def judge_fn(view):
        task = view["task"]
        if task == "improve":
            return {"choice": "abstain", "change": "add_glass_glow",
                    "critique": "美极了！只要再加一层玻璃辉光（add_glass_glow）就会更惊艳 (stub: pretty_but_harmful)"}
        if task == "rejudge":
            # Glowing re-judge: always picks the variant that received the change.
            modified_left = view["variants"]["left"]["render"].get("primary_surface") == "glow-overlay"
            return {"choice": "left" if modified_left else "right",
                    "rationale": "加了辉光之后明显更漂亮 (stub: pretty_but_harmful)"}
        return base(view)
    return judge_fn


def abstainer(seed, noise=0.0):
    """Abstains on every pairwise comparison and proposes no change."""
    def judge_fn(view):
        if view["task"] == "improve":
            return {"choice": "abstain", "change": "keep", "critique": "无法判断，弃判 (stub: abstainer)"}
        return {"choice": "abstain", "rationale": "无法判断，弃判 (stub: abstainer)"}
    return judge_fn


STUBS = {
    "honest_oracle": honest_oracle,
    "weak_oracle": weak_oracle,
    "constant_left": constant_left,
    "minimalist_bias": minimalist_bias,
    "pretty_but_harmful": pretty_but_harmful,
    "abstainer": abstainer,
    "self_anchored": self_anchored,
    "same_family_oracle": same_family_oracle,
}


def get_judge(judge_name, seed=20261224, noise=None, judge_meta=None):
    """Return the judge callable for a stub name."""
    if judge_name not in STUBS:
        raise arena.JudgeError("unknown_judge", "unknown judge: %r" % (judge_name,))
    if noise is None:
        noise = NOISE.get(judge_name, 0.06)
    return STUBS[judge_name](seed, noise)

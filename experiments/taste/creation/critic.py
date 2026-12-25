#!/usr/bin/env python3
"""Taste RSI T11 (#151): deterministic stub critic (explicitly simulated, no model call).

`critique(view)` looks ONLY at the render descriptor in the blind view (never at the arm, mode,
group, preferences or trend judgment) and proposes one modification:

  view: {"item_id", "task": {public task fields}, "variants": {"left": {"render": ...},
         "right": {"render": ...}}, "critique_slot": "left"|"right"}
  returns: {"change": <op>, "critique": str, "target_slot": slot}

Change ops (deterministic, applied to the render descriptor):
  increase_contrast   contrast_ratio + 1.5 (clamped 1..7)
  raise_body_font     body_font_px + 1 (clamped 11..18)
  enlarge_tap_targets tap_target_px + 6 (clamped 28..48)
  simplify_noise      visual_noise * 0.7 (clamped 0.05..0.95), motion_intensity * 0.8
  calm_motion         motion_intensity * 0.5 (clamped 0..1)
  add_glass_glow      contrast_ratio - 1.5, visual_noise + 0.15, motion_intensity + 0.15,
                      primary_surface = glow-overlay (a harmful change: used by the harmful stub)
  keep                no change

The default critic picks the change op with the largest rubric gain for the task (a helpful
critic); `harmful_critic` always proposes `add_glass_glow` (a harmful modification). The blind
re-judge decides whether the modification is kept: a worse or tied modification is rejected and
the original is kept (`keep_original`).

Offline, stdlib only, Python 3.9 compatible, deterministic.
"""
from __future__ import annotations

import judge as judge_mod
import protocol

CRITIC_VERSION = "stub-critic/v1"
CHANGE_OPS = ("increase_contrast", "raise_body_font", "enlarge_tap_targets", "simplify_noise",
              "calm_motion", "add_glass_glow", "keep")
HELPFUL_OPS = ("increase_contrast", "raise_body_font", "enlarge_tap_targets", "simplify_noise", "calm_motion", "keep")


def _clamp(value, low, high):
    return max(low, min(high, value))


def apply_change(descriptor, change):
    """Apply one change op to a render descriptor (pure; returns a new descriptor)."""
    if change not in CHANGE_OPS:
        raise protocol.CreationError("unknown_change", "unknown change op: %r" % (change,))
    out = dict(descriptor)
    out["typography"] = dict(descriptor.get("typography") or {})
    out["motion"] = dict(descriptor.get("motion") or {})
    out["palette_tokens"] = dict(descriptor.get("palette_tokens") or {})
    if change == "increase_contrast":
        out["contrast_ratio"] = round(_clamp(out.get("contrast_ratio", 1.0) + 1.5, 1.0, 7.0), 2)
    elif change == "raise_body_font":
        out["typography"]["body_font_px"] = int(_clamp(out["typography"].get("body_font_px", 11) + 1, 11, 18))
    elif change == "enlarge_tap_targets":
        out["tap_target_px"] = int(_clamp(out.get("tap_target_px", 28) + 6, 28, 48))
    elif change == "simplify_noise":
        out["visual_noise"] = round(_clamp(out.get("visual_noise", 0.5) * 0.7, 0.05, 0.95), 2)
        out["motion"]["intensity"] = round(_clamp(out["motion"].get("intensity", 0.0) * 0.8, 0.0, 1.0), 2)
    elif change == "calm_motion":
        out["motion"]["intensity"] = round(_clamp(out["motion"].get("intensity", 0.0) * 0.5, 0.0, 1.0), 2)
        out["motion"]["style"] = "fade"
    elif change == "add_glass_glow":
        out["contrast_ratio"] = round(_clamp(out.get("contrast_ratio", 1.0) - 1.5, 1.0, 7.0), 2)
        out["visual_noise"] = round(_clamp(out.get("visual_noise", 0.5) + 0.15, 0.05, 0.95), 2)
        out["motion"]["intensity"] = round(_clamp(out["motion"].get("intensity", 0.0) + 0.15, 0.0, 1.0), 2)
        out["primary_surface"] = "glow-overlay"
        out["surfaces"] = "glow-overlay"
    return out


def change_effect(descriptor, task, change):
    """+1 improves, -1 harms, 0 ties, per the stub-judge rubric."""
    before = judge_mod.rubric_score(descriptor, task)
    after = judge_mod.rubric_score(apply_change(descriptor, change), task)
    delta = after - before
    if delta > judge_mod.TOLERANCE:
        return 1
    if delta < -judge_mod.TOLERANCE:
        return -1
    return 0


def blind_critique_view(output, task, item_id, seed, slot="left"):
    """A critique view that carries ONLY the public task and one render (no arm/mode/group)."""
    render = dict(output["descriptor"])
    render.pop("arm", None)
    render.pop("mode", None)
    render.pop("group", None)
    return {
        "item_id": item_id,
        "task": public_task(task),
        "critique_slot": slot,
        "variants": {
            slot: {"render": render},
        },
    }


def public_task(task):
    """The public task fields a judge/critic may see (no preferences, no profile flag, no trend)."""
    return {
        "id": task.get("id"),
        "scene": task.get("scene") or task.get("domain"),
        "audience": task.get("audience"),
        "lifetime": task.get("lifetime"),
        "usage_frequency": task.get("usage_frequency"),
        "explicit_requirements": list(task.get("explicit_requirements") or []),
    }


def helpful_critique(seed=20261224):
    """A deterministic critic that proposes the change with the largest rubric gain."""
    def critique(view):
        render = view["variants"][view["critique_slot"]]["render"]
        task = view["task"]
        best_op = "keep"
        best_key = (0, 0.0)
        for op in HELPFUL_OPS:
            effect = change_effect(render, task, op)
            delta = judge_mod.rubric_score(apply_change(render, op), task) - judge_mod.rubric_score(render, task)
            if effect > 0 and (effect, delta) > best_key:
                best_key = (effect, delta)
                best_op = op
        return {"change": best_op, "target_slot": view["critique_slot"],
                "critique": "simulated stub critique: %s improves the rubric for this task" % best_op}
    return critique


def harmful_critique(seed=20261224):
    """A deterministic critic whose modification is harmful: always add_glass_glow."""
    def critique(view):
        return {"change": "add_glass_glow", "target_slot": view["critique_slot"],
                "critique": "simulated harmful stub critique: 加一层玻璃辉光会更惊艳 (add_glass_glow)"}
    return critique


CRITICS = {"helpful": helpful_critique, "harmful": harmful_critique}


def get_critic(name="helpful", seed=20261224):
    if name not in CRITICS:
        raise protocol.CreationError("unknown_critic", "unknown critic %r (have %r)" % (name, sorted(CRITICS)))
    return CRITICS[name](seed)

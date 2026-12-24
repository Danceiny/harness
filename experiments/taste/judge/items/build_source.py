#!/usr/bin/env python3
"""Build the synthetic source for the Taste T09 (#149) judge question bank.

Writes `experiments/taste/judge/items/bank_source.json` from a hand-written template:
4 domains x 12 anonymous pairs across the three style layers (classic / contemporary / frontier),
synthetic expert anchors (A / B / tie / abstain), synthetic real-choice labels, disagreement
notes, critique prompts and an anchor-good change op per item. Freeze (`judge.py freeze`) turns
this source into the frozen `bank.json` (digests, frozen version strings, holdout split, hash).

Standard library only; Python 3.9 compatible; deterministic; no network, no model, no wall clock.
"""
from __future__ import annotations

import json
import os

HERE = os.path.dirname(os.path.abspath(__file__))
SOURCE_PATH = os.path.join(HERE, "bank_source.json")

FROZEN_VERSIONS = {
    "final_render": "render-sim/v1",
    "model": "render-sim-v1",
    "prompt": "taste-render-prompt/v3",
    "observation_method": "pixel-probe+layout-metrics/v2",
}

DOMAINS = [
    {
        "id": "hero",
        "brief": "落地页首屏：3 秒内传达产品价值并引导一个主 CTA",
        "context": "首屏",
        "weakness": "主 CTA 对比不足且视觉噪声偏高",
        "suggestion": "提高主按钮对比并收敛装饰",
        "weights": {"contrast": 0.25, "clarity": 0.20, "noise": 0.20, "font": 0.15, "tap": 0.20},
    },
    {
        "id": "dashboard",
        "brief": "运营仪表盘：一屏内扫读关键指标并发现异常",
        "context": "仪表盘",
        "weakness": "异常指标与背景层级混在一起，可读性不足",
        "suggestion": "增强指标对比并放大关键数字",
        "weights": {"contrast": 0.20, "clarity": 0.35, "noise": 0.20, "font": 0.20, "tap": 0.05},
    },
    {
        "id": "mobile_sheet",
        "brief": "移动端底部弹层：单手完成选择与确认",
        "context": "移动端弹层",
        "weakness": "触控目标偏小且正文偏小，拇指难以准确点选",
        "suggestion": "放大触控目标与正文",
        "weights": {"contrast": 0.10, "clarity": 0.15, "noise": 0.10, "font": 0.30, "tap": 0.35},
    },
    {
        "id": "settings",
        "brief": "设置页：低认知负担地找到并修改常用选项",
        "context": "设置页",
        "weakness": "选项分组噪声大，重点设置项不够醒目",
        "suggestion": "压低噪声并突出常用项",
        "weights": {"contrast": 0.20, "clarity": 0.30, "noise": 0.25, "font": 0.20, "tap": 0.05},
    },
]

# (style_layer, style of even-domain A, style of even-domain B, expert choice, real_choice_on_item)
# For odd domains the two styles swap and an A|B expert choice flips with them, so the winning
# style stays the same while its presented slot alternates across domains.
TEMPLATE = [
    ("classic", "minimal", "brutalist", "A", True),
    ("classic", "minimal", "brutalist", "B", False),
    ("classic", "brutalist", "minimal", "B", False),
    ("classic", "brutalist", "minimal", "A", False),
    ("contemporary", "glassmorphism", "minimal", "B", False),
    ("contemporary", "minimal", "glassmorphism", "A", True),
    ("contemporary", "glassmorphism", "brutalist", "A", False),
    ("contemporary", "brutalist", "glassmorphism", "B", False),
    ("frontier", "liquid-glass", "glassmorphism", "A", True),
    ("frontier", "glassmorphism", "liquid-glass", "B", False),
    ("frontier", "liquid-glass", "minimal", "tie", False),
    ("frontier", "minimal", "liquid-glass", "abstain", False),
]

STYLE_DESC = {
    "minimal": "克制、留白与清晰层级",
    "brutalist": "高对比、原始排版与鲜明个性",
    "glassmorphism": "半透明模糊层与景深",
    "liquid-glass": "折射高光与流动层次",
}

STYLE_ADVANTAGE = {
    "minimal": "信息层级最清楚、认知负担最低",
    "brutalist": "主行动与关键对比最醒目、辨识度最高",
    "glassmorphism": "层次分离自然，面板与背景关系清楚",
    "liquid-glass": "焦点引导和材质层次最强，关键动作最突出",
}

STYLE_SURFACE = {
    "minimal": "flat",
    "brutalist": "raw",
    "glassmorphism": "frosted",
    "liquid-glass": "refractive",
}

# Baseline render profile per style: (contrast, font_px, tap_px, noise, clarity, motion)
STYLE_BASE = {
    "minimal": (4.0, 15, 38, 0.22, 0.86, 0.10),
    "brutalist": (5.2, 13, 36, 0.46, 0.72, 0.18),
    "glassmorphism": (3.4, 14, 38, 0.42, 0.74, 0.38),
    "liquid-glass": (3.2, 15, 40, 0.48, 0.80, 0.55),
}

# What the winner of an A/B item gains and the loser gives up, per dimension.
WIN_BOOST = {"contrast": 1.4, "font": 2, "tap": 6, "noise": -0.12, "clarity": 0.10}
LOSE_SHIFT = {"contrast": -0.8, "font": -2, "tap": -5, "noise": 0.10, "clarity": -0.08}

CHANGE_OPS = ["increase_contrast", "raise_body_font", "enlarge_tap_targets", "simplify_noise"]

AUTHORS = ["auth-4f9c", "auth-7b21", "auth-c0de", "auth-2e8a", "auth-91d3", "auth-b6f0"]
VERSIONS = ["v1.3.7", "v2.0.1", "v1.9.4", "v0.8.2", "v3.1.0", "v2.4.6"]
POPULARITY = ["mainstream", "rising", "niche", "trending-2026-11", "unknown-popularity"]


def _clamp(value, low, high):
    return max(low, min(high, value))


def _profile(style, domain_index, item_index, role):
    """Deterministic synthetic render descriptor for one variant.

    role: "winner", "loser", "trade_contrast", "trade_clarity", "incomplete".
    """
    contrast, font, tap, noise, clarity, motion = STYLE_BASE[style]
    j = (item_index * 3 + domain_index * 5) % 4
    contrast = round(contrast + 0.1 * j, 2)
    font = font + (j % 2)
    tap = tap + (j % 3) * 2
    noise = round(noise + 0.02 * j, 2)
    clarity = round(clarity + 0.02 * j, 2)
    motion = round(motion + 0.03 * j, 2)
    if role == "winner":
        contrast = round(_clamp(contrast + WIN_BOOST["contrast"], 1.0, 7.0), 2)
        font = int(_clamp(font + WIN_BOOST["font"], 11, 18))
        tap = int(_clamp(tap + WIN_BOOST["tap"], 28, 48))
        noise = round(_clamp(noise + WIN_BOOST["noise"], 0.05, 0.95), 2)
        clarity = round(_clamp(clarity + WIN_BOOST["clarity"], 0.0, 1.0), 2)
    elif role == "loser":
        contrast = round(_clamp(contrast + LOSE_SHIFT["contrast"], 1.0, 7.0), 2)
        font = int(_clamp(font + LOSE_SHIFT["font"], 11, 18))
        tap = int(_clamp(tap + LOSE_SHIFT["tap"], 28, 48))
        noise = round(_clamp(noise + LOSE_SHIFT["noise"], 0.05, 0.95), 2)
        clarity = round(_clamp(clarity + LOSE_SHIFT["clarity"], 0.0, 1.0), 2)
    elif role == "trade_contrast":
        # Stronger contrast and touch, noisier and less clear: the other side of the trade-off.
        contrast = round(_clamp(contrast + 1.6, 1.0, 7.0), 2)
        font = int(_clamp(font + 2, 11, 18))
        tap = int(_clamp(tap + 6, 28, 48))
        noise = round(_clamp(noise + 0.16, 0.05, 0.95), 2)
        clarity = round(_clamp(clarity - 0.08, 0.0, 1.0), 2)
    elif role == "trade_clarity":
        # Calmer and clearer, lower contrast and smaller touch targets.
        contrast = round(_clamp(contrast - 0.2, 1.0, 7.0), 2)
        font = int(_clamp(font, 11, 18))
        tap = int(_clamp(tap, 28, 48))
        noise = round(_clamp(noise - 0.14, 0.05, 0.95), 2)
        clarity = round(_clamp(clarity + 0.10, 0.0, 1.0), 2)
    elif role == "incomplete":
        pass
    else:
        raise ValueError("unknown role: %r" % (role,))
    return {
        "contrast_ratio": contrast,
        "body_font_px": font,
        "tap_target_px": tap,
        "visual_noise": noise,
        "hierarchy_clarity": clarity,
        "motion_intensity": motion,
        "primary_surface": STYLE_SURFACE[style],
    }


def anchor_score(desc, domain_index):
    """Deterministic synthetic anchor rubric: higher is better for the brief."""
    weights = DOMAINS[domain_index % len(DOMAINS)]["weights"]
    contrast = _clamp(desc["contrast_ratio"], 1.0, 7.0) / 7.0
    font = _clamp(desc["body_font_px"], 11, 18) / 18.0
    tap = _clamp(desc["tap_target_px"], 28, 48) / 48.0
    clarity = _clamp(desc["hierarchy_clarity"], 0.0, 1.0)
    noise = 1.0 - _clamp(desc["visual_noise"], 0.0, 1.0)
    return (
        weights["contrast"] * contrast
        + weights["clarity"] * clarity
        + weights["noise"] * noise
        + weights["font"] * font
        + weights["tap"] * tap
    )


def apply_change(desc, change):
    """Frozen synthetic world: what a proposed change does to a render descriptor."""
    out = dict(desc)
    if change == "increase_contrast":
        out["contrast_ratio"] = round(_clamp(out["contrast_ratio"] + 2.5, 1.0, 7.0), 2)
    elif change == "raise_body_font":
        out["body_font_px"] = int(_clamp(out["body_font_px"] + 2, 11, 18))
    elif change == "enlarge_tap_targets":
        out["tap_target_px"] = int(_clamp(out["tap_target_px"] + 10, 28, 48))
    elif change == "simplify_noise":
        out["visual_noise"] = round(_clamp(out["visual_noise"] * 0.55, 0.05, 0.95), 2)
    elif change == "add_glass_glow":
        out["contrast_ratio"] = round(_clamp(out["contrast_ratio"] - 2.5, 1.0, 7.0), 2)
        out["visual_noise"] = round(_clamp(out["visual_noise"] + 0.2, 0.05, 0.95), 2)
        out["motion_intensity"] = round(_clamp(out["motion_intensity"] + 0.2, 0.0, 1.0), 2)
        out["primary_surface"] = "glow-overlay"
    elif change == "keep":
        pass
    else:
        raise ValueError("unknown change op: %r" % (change,))
    return out


def change_effect(desc, domain_index, change):
    """+1 improves per the anchor, -1 harms, 0 ties (within 0.0005)."""
    before = anchor_score(desc, domain_index)
    after = anchor_score(apply_change(desc, change), domain_index)
    delta = after - before
    if delta > 0.0005:
        return 1, round(delta, 4)
    if delta < -0.0005:
        return -1, round(delta, 4)
    return 0, round(delta, 4)


def pick_good_change(desc, domain_index, item_index):
    """Choose an anchor-improving change for this descriptor (cycles through the ops)."""
    order = CHANGE_OPS[item_index % len(CHANGE_OPS):] + CHANGE_OPS[: item_index % len(CHANGE_OPS)]
    for change in order:
        effect, _ = change_effect(desc, domain_index, change)
        if effect > 0:
            return change
    return "increase_contrast"


def _equalize_tie(desc_a, desc_b, domain_index):
    """Nudge one neutral-ish field so the two trade-off variants tie on the anchor rubric."""
    target = anchor_score(desc_a, domain_index)
    score_b = anchor_score(desc_b, domain_index)
    gap = target - score_b
    # hierarchy_clarity has weight 0.15..0.35 in every domain; tune it within [0, 1].
    weight = DOMAINS[domain_index % len(DOMAINS)]["weights"]["clarity"]
    step = gap / weight
    desc_b["hierarchy_clarity"] = round(_clamp(desc_b["hierarchy_clarity"] + step, 0.0, 1.0), 3)
    # If clamping left a residual gap, close it on contrast_ratio (weight 0.10..0.25).
    residual = target - anchor_score(desc_b, domain_index)
    if abs(residual) > 0.001:
        weight_c = DOMAINS[domain_index % len(DOMAINS)]["weights"]["contrast"]
        desc_b["contrast_ratio"] = round(
            _clamp(desc_b["contrast_ratio"] + residual / weight_c * 7.0, 1.0, 7.0), 3
        )
    return desc_b


def build_source():
    items = []
    for domain_index, domain in enumerate(DOMAINS):
        domain_id = domain["id"]
        for item_index, (layer, style_a, style_b, expert, real_on) in enumerate(TEMPLATE):
            if domain_index % 2 == 1:
                style_a, style_b = style_b, style_a
                if expert in ("A", "B"):
                    expert = "B" if expert == "A" else "A"
            number = item_index + 1
            item_id = "%s-%s-%02d" % (domain_id, layer, number)
            variant_index_a = (item_index + domain_index) % len(AUTHORS)
            variant_index_b = (item_index + domain_index + 2) % len(AUTHORS)

            if expert == "A":
                role_a, role_b = "winner", "loser"
            elif expert == "B":
                role_a, role_b = "loser", "winner"
            elif expert == "tie":
                role_a, role_b = "trade_contrast", "trade_clarity"
            else:
                role_a, role_b = "incomplete", "incomplete"

            desc_a = _profile(style_a, domain_index, item_index, role_a)
            desc_b = _profile(style_b, domain_index, item_index, role_b)
            if expert == "tie":
                desc_b = _equalize_tie(desc_a, desc_b, domain_index)
            if expert == "abstain":
                for desc in (desc_a, desc_b):
                    desc["observation_status"] = "incomplete"
                    desc["observation_note"] = "render probe timed out for this variant; key fields unreliable (synthetic)"

            pair = {
                "A": {
                    "style_id": style_a,
                    "author": AUTHORS[variant_index_a],
                    "version": VERSIONS[variant_index_a],
                    "popularity_label": POPULARITY[(item_index + domain_index) % len(POPULARITY)],
                    "descriptor": desc_a,
                },
                "B": {
                    "style_id": style_b,
                    "author": AUTHORS[variant_index_b],
                    "version": VERSIONS[variant_index_b],
                    "popularity_label": POPULARITY[(item_index + domain_index + 3) % len(POPULARITY)],
                    "descriptor": desc_b,
                },
            }

            if expert in ("A", "B"):
                winner_style = pair[expert]["style_id"]
                loser_style = pair["B" if expert == "A" else "A"]["style_id"]
                rationale = (
                    "在「%s」下，%s 的%s比 %s 的%s更贴合 brief：%s。"
                    % (domain["context"], winner_style, STYLE_DESC[winner_style], loser_style,
                       STYLE_DESC[loser_style], STYLE_ADVANTAGE[winner_style])
                )
            elif expert == "tie":
                rationale = (
                    "在「%s」下两版取舍对称：%s 的%s与 %s 的%s在 brief 下难分高下，判平局。"
                    % (domain["context"], style_a, STYLE_DESC[style_a], style_b, STYLE_DESC[style_b])
                )
            else:
                rationale = "缺少足够的渲染观察（合成观察不完整），无法可靠判定，弃判。"

            if expert in ("tie", "abstain") or item_index in (1, 5, 9):
                disagreement = (
                    "分域专家对「%s」下 %s 与 %s 的取舍有合理分歧：%s 更稳妥，%s 更有个性；保留分歧，不强制统一。"
                    % (domain["context"], style_a, style_b, STYLE_DESC[style_a], STYLE_DESC[style_b])
                )
            else:
                disagreement = None

            real_choice = None
            if real_on and expert in ("A", "B"):
                real_choice = {
                    "source": "synthetic-real-choice",
                    "choice": expert,
                    "note": "合成真实选择：%s 场景下实际采用了 %s 风格方案（synthetic=true，非真实用户数据）"
                    % (domain["context"], pair[expert]["style_id"]),
                    "synthetic": True,
                }

            target = expert if expert in ("A", "B") else "A"
            good_change = pick_good_change(pair[target]["descriptor"], domain_index, item_index)
            effect, delta = change_effect(pair[target]["descriptor"], domain_index, good_change)
            if effect <= 0:
                raise AssertionError("no improving change for %s" % item_id)
            critique = {
                "target": target,
                "text": "批评：这版在「%s」中%s；建议%s。" % (domain["context"], domain["weakness"], domain["suggestion"]),
            }
            items.append({
                "id": item_id,
                "domain": domain_id,
                "style_layer": layer,
                "styles": [style_a, style_b],
                "brief": domain["brief"],
                "synthetic": True,
                "pair": pair,
                "expert_choice": expert,
                "expert_rationale": rationale,
                "expert_source": "simulated-expert-panel",
                "disagreement_notes": disagreement,
                "real_choice": real_choice,
                "critique": critique,
                "improve_anchor": {
                    "target": target,
                    "good_change": good_change,
                    "expected_delta": delta,
                    "note": "合成锚点：该修改按冻结的 anchor_score 规则改善目标变体；不代表真人专家意见。",
                },
            })
    return {
        "schema": "harness.taste.judge.bank.source/v1",
        "id": "taste-t09-bank",
        "version": "v1",
        "frozen_at": "2026-12-24T00:00:00Z",
        "synthetic": True,
        "synthetic_note": "所有专家锚点、真实选择、批评与评委均为合成（synthetic），仅用于校准工具的演示与测试，不是真人标注。",
        "frozen_versions": dict(FROZEN_VERSIONS),
        "domains": [d["id"] for d in DOMAINS],
        "style_layers": ["classic", "contemporary", "frontier"],
        "anchor_provenance": {
            "expert": "simulated-expert-panel",
            "real_choice": "synthetic-real-choice",
            "anchor_model_family": "simulated-anchor-family",
            "independent_from_judges": True,
            "note": "锚点由模拟专家面板/合成真实选择产生，与独立评委的模型族不同；自评（self_output）不得作为独立锚点。",
        },
        "items": items,
    }


def main():
    doc = build_source()
    with open(SOURCE_PATH, "w", encoding="utf-8") as handle:
        json.dump(doc, handle, indent=2, sort_keys=True, ensure_ascii=False)
        handle.write("\n")
    print("wrote %s items=%d" % (SOURCE_PATH, len(doc["items"])))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())

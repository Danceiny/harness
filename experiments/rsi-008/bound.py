#!/usr/bin/env python3
"""RSI-008 round 2: offline upper bound on moving resident text out of the first turn (issue #24).

Hypothesis (round 1's "next hypothesis"): only moving the resident contract/skill text out of
the first turn can cut first-call input tokens by 30% or more. Falsifier: on the same six
frozen scenarios, "default brief + no resident CLAUDE.md/skill injection" saves < 30% median.

Reads results/probe.json (round 1, real tokens) and results/resident.json (decompose.py, the
exact harness-owned texts of that first call) and writes results/bound.json. No model call.

Method (every number not recorded is an estimate and is labelled so):
  * Recorded: first-call input tokens per (scenario, arm, repeat) and the brief text of both arms.
    The two arms differ in nothing but the brief, so the paired token difference over the
    paired character difference is a measured tokens-per-character ratio for harness's own text
    on this model's tokenizer (one ratio per scenario).
  * Estimate: tokens of each other harness-owned part = its characters x a ratio. The decision
    uses the densest per-scenario ratio (most tokens per character: the largest harness share,
    so the largest saving); the pooled ratio is reported as the central estimate.
  * Allowances (estimates, chosen high): Claude Code's wrapper around user memory, around a
    skill listing and around each hook's additional context goes with the text it wraps, so it
    is counted as removable too; the brief's real handoff path (recorded as `<SCRATCH>`) is
    given a generous length for the ceiling row.
  * The saving of a set of parts = estimated tokens of those parts / recorded first-call input
    tokens (median of the default arm's two repeats), per scenario; the median over six decides.

Usage: python3 bound.py [--out FILE] [--quiet]. Standard library only.
"""

import argparse
import json
import os
import statistics

HERE = os.path.dirname(os.path.abspath(__file__))

THRESHOLD = 0.30
ALLOWANCE_CHARS = {
    # Claude Code's preamble + "Contents of <path> (user's private global instructions ...):"
    "memory_wrapper": 512,
    # "The following skills are available for use with the Skill tool:" + "- " per entry
    "skill_listing_wrapper": 128,
    # the hook-context framing around each additionalContext
    "hook_wrapper": 128,
    # the real handoff path the recorded brief shows as `<SCRATCH>` (9 characters)
    "handoff_path": 256,
}

SETS = {
    "falsifier_arm": {
        "parts": ["contract_block", "memory_wrapper", "skill_listing", "skill_listing_wrapper"],
        "admissible": True,
        "meaning": "round 1's falsifier literally: default brief kept, no resident CLAUDE.md contract and no skill listing",
    },
    "best_case": {
        "parts": ["contract_block", "memory_wrapper", "skill_listing", "skill_listing_wrapper",
                  "prompt_line", "hook_wrapper"],
        "admissible": True,
        "meaning": "every harness-owned byte of the first call except the brief: the contract, the skill listing "
                   "and the UserPromptSubmit line all gone; the brief stays because it carries the frozen must-have fields",
    },
    "ceiling_no_harness": {
        "parts": ["contract_block", "memory_wrapper", "skill_listing", "skill_listing_wrapper",
                  "prompt_line", "hook_wrapper", "brief_real", "hook_wrapper"],
        "admissible": False,
        "meaning": "harness not installed at all (brief gone too); inadmissible: a first turn without the brief "
                   "has none of the frozen must-have fields, which the frozen veto rule rejects",
    },
    "sensitivity_skill_body_resident": {
        "parts": ["contract_block", "memory_wrapper", "skill_listing", "skill_listing_wrapper",
                  "prompt_line", "hook_wrapper", "skill_body"],
        "admissible": False,
        "meaning": "best case plus the SKILL.md body, as if Claude Code loaded it into the first turn; contrary to "
                   "how Claude Code lists skills (name and description; the body is read when the Skill tool is "
                   "invoked) and to round 1's record (Skill was not in --tools, 0 tool calls in 24 runs)",
    },
}


def load(name):
    with open(os.path.join(HERE, "results", name), encoding="utf-8") as fh:
        return json.load(fh)


def first_tokens(probe):
    """{scenario: {arm: [first-call input tokens of each repeat]}} and the recorded brief chars."""
    tokens, chars = {}, {}
    for run in probe["runs"]:
        first = run["first"]
        tokens.setdefault(run["scenario"], {}).setdefault(run["arm"], []).append(first["first_call_input_tokens"])
        chars.setdefault(run["scenario"], {})[run["arm"]] = len(first["brief_text"])
    return tokens, chars


def compute(probe, resident):
    tokens, brief_chars = first_tokens(probe)
    order = [row["scenario"] for row in resident["scenarios"]]
    pairs = []
    for scenario in order:
        default = statistics.median(tokens[scenario]["default"])
        trimmed = statistics.median(tokens[scenario]["trimmed"])
        d_tok = default - trimmed
        d_chars = brief_chars[scenario]["default"] - brief_chars[scenario]["trimmed"]
        pairs.append({
            "scenario": scenario,
            "default_first_call_input_tokens": default,
            "trimmed_first_call_input_tokens": trimmed,
            "delta_tokens": d_tok,
            "delta_brief_chars": d_chars,
            "tokens_per_char": round(d_tok / d_chars, 4),
        })
    pooled = sum(p["delta_tokens"] for p in pairs) / sum(p["delta_brief_chars"] for p in pairs)
    densest = max(p["tokens_per_char"] for p in pairs)
    ratios = {
        "pooled_tokens_per_char": round(pooled, 4),
        "densest_tokens_per_char": densest,
        "lightest_tokens_per_char": min(p["tokens_per_char"] for p in pairs),
        "pooled_chars_per_token": round(1 / pooled, 3),
        "densest_chars_per_token": round(1 / densest, 3),
        "source": "recorded: paired first-call input tokens (median of 2 repeats per arm) over the paired "
                  "recorded brief characters; the two arms differ only in the brief",
    }

    rows = []
    for row in resident["scenarios"]:
        scenario = row["scenario"]
        total = statistics.median(tokens[scenario]["default"])
        parts = {name: part["chars"] for name, part in row["parts"].items()}
        parts["brief_recorded"] = brief_chars[scenario]["default"]
        parts["brief_real"] = brief_chars[scenario]["default"] - len("<SCRATCH>") + ALLOWANCE_CHARS["handoff_path"]
        parts.update(ALLOWANCE_CHARS)
        est = {name: round(chars * pooled, 1) for name, chars in parts.items()}
        harness_first_turn = sum(
            parts[name] for name in ("contract_block", "memory_wrapper", "skill_listing",
                                     "skill_listing_wrapper", "prompt_line", "brief_real")
        ) + 2 * ALLOWANCE_CHARS["hook_wrapper"]
        sets = {}
        for key, spec in SETS.items():
            chars = sum(parts[name] for name in spec["parts"])
            sets[key] = {
                "chars": chars,
                "saving_pooled": round(chars * pooled / total, 4),
                "saving_densest": round(chars * densest / total, 4),
                "break_even_chars_per_token": round(chars / (THRESHOLD * total), 3),
            }
        rows.append({
            "scenario": scenario,
            "split": row["split"],
            "default_first_call_input_tokens": total,
            "chars": parts,
            "decomposition_tokens_estimate": {
                "contract_block": est["contract_block"],
                "skill_listing": est["skill_listing"],
                "prompt_line": est["prompt_line"],
                "brief_real": est["brief_real"],
                "claude_code_wrappers_allowance": round(
                    (ALLOWANCE_CHARS["memory_wrapper"] + ALLOWANCE_CHARS["skill_listing_wrapper"]
                     + 2 * ALLOWANCE_CHARS["hook_wrapper"]) * pooled, 1),
                "agent_tool_fixed_remainder": round(total - harness_first_turn * pooled, 1),
            },
            "harness_first_turn_chars_with_allowances": harness_first_turn,
            "sets": sets,
        })

    summary = {}
    for key, spec in SETS.items():
        summary[key] = {
            "meaning": spec["meaning"],
            "admissible": spec["admissible"],
            "median_saving_pooled": round(statistics.median(r["sets"][key]["saving_pooled"] for r in rows), 4),
            "median_saving_densest": round(statistics.median(r["sets"][key]["saving_densest"] for r in rows), 4),
            "max_saving_densest": max(r["sets"][key]["saving_densest"] for r in rows),
            "median_break_even_chars_per_token": round(
                statistics.median(r["sets"][key]["break_even_chars_per_token"] for r in rows), 3),
        }
    decisive = summary["best_case"]["median_saving_densest"]
    outcome = "falsified_offline" if decisive < THRESHOLD else "needs_paid_run"
    return {
        "schema": "harness.rsi008.bound/v1",
        "hypothesis": "moving the resident contract/skill text out of the first turn cuts first-call input "
                      "tokens by >= 30% (median over the 6 frozen scenarios)",
        "threshold": THRESHOLD,
        "ratios": ratios,
        "allowances_chars": ALLOWANCE_CHARS,
        "pairs": pairs,
        "scenarios": rows,
        "summary": summary,
        "decision": {
            "rule": "falsified_offline when the best case (every admissible harness-owned byte out of the first "
                    "call) saves < 30% median at the densest recorded tokens-per-character ratio; otherwise a "
                    "paid run is needed",
            "best_case_median_saving_densest": decisive,
            "outcome": outcome,
            "paid_run_needed": outcome != "falsified_offline",
        },
    }


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--out", default=os.path.join(HERE, "results", "bound.json"))
    parser.add_argument("--quiet", action="store_true")
    args = parser.parse_args()
    result = compute(load("probe.json"), load("resident.json"))
    with open(args.out, "w", encoding="utf-8") as fh:
        json.dump(result, fh, indent=2, ensure_ascii=False)
        fh.write("\n")
    if not args.quiet:
        r = result["ratios"]
        print("tokens/char: pooled %.4f (%.2f chars/token), densest %.4f (%.2f chars/token)" % (
            r["pooled_tokens_per_char"], r["pooled_chars_per_token"],
            r["densest_tokens_per_char"], r["densest_chars_per_token"]))
        for key, s in result["summary"].items():
            print("%-34s median saving %5.1f%% (densest %5.1f%%, max %5.1f%%), break-even %.2f chars/token%s" % (
                key, 100 * s["median_saving_pooled"], 100 * s["median_saving_densest"],
                100 * s["max_saving_densest"], s["median_break_even_chars_per_token"],
                "" if s["admissible"] else "  [inadmissible]"))
        print("outcome:", result["decision"]["outcome"])
        print("wrote", args.out)


if __name__ == "__main__":
    main()

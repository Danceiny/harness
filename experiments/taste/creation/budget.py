#!/usr/bin/env python3
"""Taste RSI T11 (#151): equal-budget accounting with simulated usage.

Both arms get the SAME absolute caps declared in `protocol.json` (`budget.absolute_caps_per_task`):
max_model_calls, max_network_calls, max_prompt_tokens, max_output_tokens, max_tokens_total,
max_cost_usd, max_human_minutes. Offline replay makes zero model calls and zero network calls.

Usage is SIMULATED (deterministic estimate from the brief and output sizes) and always labelled
`simulated: true`; no model is called and no money is spent. Offline replay cost (model calls,
network calls, real tokens, real USD, human minutes) is reported separately as zeros.

A task whose simulated usage exceeds any cap is a failure (`over_budget`): it stays in the
denominator and its usage is still counted.

Offline, stdlib only, Python 3.9 compatible.
"""
from __future__ import annotations

import math

import protocol

DEFAULT_CAPS = {
    "max_model_calls": 0,
    "max_network_calls": 0,
    "max_prompt_tokens": 6000,
    "max_output_tokens": 1500,
    "max_tokens_total": 7500,
    "max_cost_usd": 0.045,
    "max_human_minutes": 0.0,
}
DEFAULT_RATE = {"usd_per_1k_tokens": 0.006, "simulated": True}


def estimate_tokens(obj):
    """Simulated token count: ceil(len(canonical_json(obj)) / 4). Deterministic."""
    return int(math.ceil(len(protocol.canonical_json(obj)) / 4.0))


def estimate_usage(brief, output=None):
    """Simulated usage for one task in one arm (no model call, no network, no money)."""
    prompt_tokens = estimate_tokens(brief) if brief is not None else 0
    output_tokens = estimate_tokens(_output_view(output)) if output is not None else 0
    return {
        "simulated": True,
        "model_calls": 0,
        "network_calls": 0,
        "human_minutes": 0.0,
        "prompt_tokens": prompt_tokens,
        "output_tokens": output_tokens,
        "total_tokens": prompt_tokens + output_tokens,
        "cost_usd": 0.0,
        "simulated_cost_usd": round((prompt_tokens + output_tokens) / 1000.0 * DEFAULT_RATE["usd_per_1k_tokens"], 6),
    }


def _output_view(output):
    """The output fields that count as the model's produced tokens (no arm labels)."""
    if not isinstance(output, dict):
        return output
    return {
        "task_id": output.get("task_id"),
        "variant": output.get("variant"),
        "descriptor": output.get("descriptor"),
        "rationale": output.get("rationale"),
    }


def caps_from_protocol(protocol_doc):
    budget = (protocol_doc or {}).get("budget") or {}
    caps = dict(DEFAULT_CAPS)
    caps.update(budget.get("absolute_caps_per_task") or {})
    rate = dict(DEFAULT_RATE)
    rate.update(budget.get("simulated_rate") or {})
    return caps, rate


def check_caps(usage, caps):
    """Return a list of cap names exceeded by this usage (empty = within budget)."""
    exceeded = []
    pairs = [
        ("max_model_calls", usage.get("model_calls", 0)),
        ("max_network_calls", usage.get("network_calls", 0)),
        ("max_prompt_tokens", usage.get("prompt_tokens", 0)),
        ("max_output_tokens", usage.get("output_tokens", 0)),
        ("max_tokens_total", usage.get("total_tokens", 0)),
        ("max_cost_usd", usage.get("simulated_cost_usd", 0.0)),
        ("max_human_minutes", usage.get("human_minutes", 0.0)),
    ]
    for name, value in pairs:
        cap = caps.get(name)
        if cap is not None and value > cap + 1e-12:
            exceeded.append({"cap": name, "value": value, "limit": cap})
    return exceeded


def empty_totals():
    return {
        "simulated": True,
        "tasks": 0,
        "model_calls": 0,
        "network_calls": 0,
        "human_minutes": 0.0,
        "prompt_tokens": 0,
        "output_tokens": 0,
        "total_tokens": 0,
        "simulated_cost_usd": 0.0,
        "real_cost_usd": 0.0,
        "offline_model_calls": 0,
        "offline_network_calls": 0,
    }


def add_usage(totals, usage):
    totals["tasks"] += 1
    totals["model_calls"] += usage.get("model_calls", 0)
    totals["network_calls"] += usage.get("network_calls", 0)
    totals["human_minutes"] = round(totals["human_minutes"] + usage.get("human_minutes", 0.0), 6)
    totals["prompt_tokens"] += usage.get("prompt_tokens", 0)
    totals["output_tokens"] += usage.get("output_tokens", 0)
    totals["total_tokens"] += usage.get("total_tokens", 0)
    totals["simulated_cost_usd"] = round(totals["simulated_cost_usd"] + usage.get("simulated_cost_usd", 0.0), 6)
    return totals

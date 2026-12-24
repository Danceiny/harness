"""Trigger-bias check: compare the CSS-triggered sample with the uniform random control.

The CSS-triggered sample (pages selected because they declare backdrop-filter) over-represents
glass by construction. A uniform random control (seeded, independent of CSS) estimates the
population rate on the small rotating frame. Frozen rule (sampling_plan.json `trigger_bias`):

    bias = glass_rate(triggered_css) - glass_rate(random_control)
    if bias > threshold (0.15): the triggered rate is reported `biased_upward`, never as the
    population rate; the random-control rate is the only (small-sample) population estimate and
    is reported with its bootstrap CI.

Percentile bootstrap over rendered_ok pages of the pooled rotating_new rotating sample, stratified
by sample_origin, seeded. Deterministic: same input, same output.
"""
from __future__ import annotations

import random

from common import SCHEMA_BIAS, canonical_short

GLASS_CLASSES = ("full_page_glass", "partial_glass", "modal_local_glass")


def _rate(records):
    if not records:
        return {"unknown": "empty_sample"}
    hits = sum(1 for r in records if r.get("probe_page_class") in GLASS_CLASSES)
    return round(hits / float(len(records)), 4)


def _pct(sorted_values, q):
    if not sorted_values:
        return None
    if len(sorted_values) == 1:
        return sorted_values[0]
    pos = (len(sorted_values) - 1) * q
    low = int(pos)
    high = min(low + 1, len(sorted_values) - 1)
    frac = pos - low
    return sorted_values[low] * (1 - frac) + sorted_values[high] * frac


def _bootstrap_slope(triggered, control, resamples, seed):
    """Bootstrap 95% CI of (triggered rate - control rate) and of each rate."""
    rng = random.Random(seed)
    diffs, trig_rates, ctrl_rates = [], [], []
    for _ in range(resamples):
        t = [triggered[rng.randrange(len(triggered))] for _ in range(len(triggered))] if triggered else []
        c = [control[rng.randrange(len(control))] for _ in range(len(control))] if control else []
        tr = sum(1 for r in t if r.get("probe_page_class") in GLASS_CLASSES) / float(len(t)) if t else 0.0
        cr = sum(1 for r in c if r.get("probe_page_class") in GLASS_CLASSES) / float(len(c)) if c else 0.0
        trig_rates.append(tr)
        ctrl_rates.append(cr)
        diffs.append(tr - cr)
    trig_rates.sort()
    ctrl_rates.sort()
    diffs.sort()
    return {
        "bias_ci": [round(_pct(diffs, 0.025), 4), round(_pct(diffs, 0.975), 4)],
        "triggered_rate_ci": [round(_pct(trig_rates, 0.025), 4), round(_pct(trig_rates, 0.975), 4)],
        "random_control_rate_ci": [round(_pct(ctrl_rates, 0.025), 4), round(_pct(ctrl_rates, 0.975), 4)],
    }


def trigger_bias(records, plan, period=None):
    """Trigger bias estimate over rotating_new rendered_ok pages (pooled periods or one period)."""
    cfg = plan.get("trigger_bias", {})
    threshold = cfg.get("threshold", 0.15)
    boot = cfg.get("bootstrap", {})
    resamples = boot.get("resamples", 2000)
    seed = boot.get("seed", 20261224)
    rotating = [r for r in records
                if r["sample_kind"] == "rotating_new" and r["render_status"] == "ok"
                and r["sample_origin"] in ("triggered_css", "random_control")
                and (period is None or r["period"] == period)]
    triggered = [r for r in rotating if r["sample_origin"] == "triggered_css"]
    control = [r for r in rotating if r["sample_origin"] == "random_control"]
    t_rate = _rate(triggered)
    c_rate = _rate(control)
    out = {
        "schema": SCHEMA_BIAS,
        "period": period,
        "triggered": {"n": len(triggered), "glass": sum(1 for r in triggered if r.get("probe_page_class") in GLASS_CLASSES), "glass_rate": t_rate},
        "random_control": {"n": len(control), "glass": sum(1 for r in control if r.get("probe_page_class") in GLASS_CLASSES), "glass_rate": c_rate},
        "threshold": threshold,
        "bootstrap": {"resamples": resamples, "seed": seed, "confidence": boot.get("confidence", 0.95), "method": "percentile bootstrap stratified by sample_origin"},
        "population_estimate": "random_control",
        "note": "the CSS-triggered rate is never a population rate",
    }
    if isinstance(t_rate, dict) or isinstance(c_rate, dict):
        out["bias"] = {"unknown": "empty_sample: need both triggered and random_control rendered_ok pages"}
        out["bias_ci"] = {"unknown": "empty_sample"}
        out["flag"] = "unknown"
        out["triggered_rate_reported_as"] = None
        out["random_control_rate_reported_as"] = c_rate
        out["bias_digest"] = canonical_short(out)
        return out
    bias = round(t_rate - c_rate, 4)
    ci = _bootstrap_slope(triggered, control, resamples, seed)
    out["bias"] = bias
    out["bias_ci"] = ci["bias_ci"]
    out["triggered_rate_ci"] = ci["triggered_rate_ci"]
    out["random_control_rate_ci"] = ci["random_control_rate_ci"]
    flagged = bias > threshold
    out["flag"] = "biased_upward" if flagged else "within_threshold"
    out["triggered_rate_reported_as"] = "biased_upward" if flagged else "not_flagged"
    out["random_control_rate_reported_as"] = "small_sample_population_estimate"
    out["conclusion"] = (
        "CSS-triggered glass rate %.4f exceeds random-control %.4f by %.4f > threshold %.2f: the CSS-triggered rate is biased upward and must not be reported as the population rate" % (t_rate, c_rate, bias, threshold)
        if flagged else
        "CSS-triggered glass rate %.4f vs random-control %.4f: difference %.4f within threshold %.2f; not flagged (still not proof of no bias at this sample size)" % (t_rate, c_rate, bias, threshold)
    )
    out["bias_digest"] = canonical_short({k: v for k, v in out.items() if k != "bias_digest"})
    return out

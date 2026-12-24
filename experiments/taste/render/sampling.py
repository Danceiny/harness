"""T06 sampling: stratified rotating/fixed sampling, authorization gating, failure accounting.

Rules frozen in sampling_plan.json (`harness.taste.render.sampling/v1`):
  * strata = (category, region, site_age); fixed_panel and rotating_new are accounted for separately
    and never summed;
  * only authorized pages are rendered; an unauthorized page is recorded `skipped_unauthorized`,
    never fetched or rendered, counted in `selected` and excluded from rendered denominators;
  * failed and timed-out renders are recorded with a failure reason and STAY in the rendered
    denominator (`rendered_attempted` = ok + failed + timeout);
  * every rendered rate has denominator `rendered_ok` (status == ok) and reports the attempt
    denominator and the failures beside it.
"""
from __future__ import annotations

from common import (
    FULL_PAGE_COVERAGE, MODAL_MAX_COVERAGE, RenderError, SCHEMA_PAGE_RECORD, SCHEMA_PLAN_RUN,
    canonical_short, hydrate_page_record, inclusion_weight, sha256_hex,
)


def validate_plan(plan):
    """Structural checks on the frozen plan (the sha256 is verified by common.load_plan)."""
    if plan.get("schema") != "harness.taste.render.sampling/v1":
        raise RenderError("invalid_plan", "unexpected plan schema")
    strata = plan.get("strata", {})
    for key in ("category", "region", "site_age"):
        if not strata.get(key):
            raise RenderError("invalid_plan", "strata missing %r" % (key,))
    kinds = {k for k, v in plan.get("sample_kinds", {}).items() if isinstance(v, dict)}
    if kinds != {"fixed_panel", "rotating_new"}:
        raise RenderError("invalid_plan", "sample_kinds must be exactly fixed_panel and rotating_new, got %r" % (sorted(kinds),))
    if plan.get("device", {}).get("width") != 1280 or plan.get("device", {}).get("height") != 800:
        raise RenderError("invalid_plan", "device must be the fixed 1280x800 desktop profile")
    rules = plan.get("classification", {}).get("rules", {})
    if rules.get("full_page_coverage") != FULL_PAGE_COVERAGE or rules.get("modal_max_coverage") != MODAL_MAX_COVERAGE:
        raise RenderError("invalid_plan", "coverage thresholds in plan differ from the probe defaults")
    if plan.get("budget", {}).get("paid_model_calls_allowed") is not False:
        raise RenderError("invalid_plan", "paid model calls must not be allowed")
    return plan


def strata_cells(plan, pages):
    """(category, region, site_age) -> counts per sample_kind and origin, from a list of fixture entries."""
    cells = {}
    for page in pages:
        key = "%s|%s|%s" % (page["category"], page["region"], page["site_age"])
        cell = cells.setdefault(key, {"category": page["category"], "region": page["region"], "site_age": page["site_age"],
                                      "fixed_panel": 0, "rotating_new": 0, "origins": {"fixed_panel": 0, "triggered_css": 0, "random_control": 0}})
        cell[page["sample_kind"]] += 1
        cell["origins"][page["sample_origin"]] += 1
    return cells


def page_record_from_fixture(entry, period, descriptor=None, manifest_device=None, now=None, thresholds=None):
    """Build one `harness.taste.render.page_record/v1` for a fixture page in a given period.

    The fixture entry carries the synthetic authorization, probability and (for failure cases) a
    synthetic render outcome. An unauthorized page yields `skipped_unauthorized`; a page whose
    period is not in `entry["periods"]` is not selected at all (returns None).
    """
    periods = entry.get("periods") or []
    if period not in periods:
        return None
    device = manifest_device or {}
    if device.get("width") != 1280 or device.get("height") != 800:
        raise RenderError("invalid_device", "a page record must use the fixed 1280x800 desktop device")
    record = {
        "schema": SCHEMA_PAGE_RECORD,
        "page_id": entry["page_id"],
        "site_id": entry["site_id"],
        "strata": {"category": entry["category"], "region": entry["region"], "site_age": entry["site_age"]},
        "period": period,
        "sample_kind": entry["sample_kind"],
        "sample_origin": entry["sample_origin"],
        "authorized": bool(entry["authorized"]),
        "sampling_probability": entry["sampling_probability"],
        "inclusion_weight": inclusion_weight(entry["sampling_probability"]),
        "url_digest": entry.get("url_digest") or sha256_hex("fixture://%s" % entry["site_id"])[:16],
        "page_version": entry.get("page_version"),
        "rendered_at": now or "2026-12-24T13:00:00Z",
        "device": {"name": device.get("name", "desktop-1280x800-dpr1"), "width": 1280, "height": 800, "dpr": 1,
                   "user_agent": device.get("user_agent", "harness-render-probe/1 (synthetic fixture; no network)")},
        "render_status": "ok",
        "failure_reason": None,
        "synthetic": True,
    }
    if entry.get("template_id"):
        record["template_id"] = entry["template_id"]
    if entry.get("brand_placeholder"):
        record["brand_placeholder"] = entry["brand_placeholder"]
    if not entry["authorized"]:
        record["render_status"] = "skipped_unauthorized"
        record["failure_reason"] = "authorization_not_granted"
        record["rendered_at"] = None
        record["render_ms"] = 0
        record["html_bytes"] = 0
        record["screenshot_pixels"] = 0
        record["probe_page_class"] = None
        return hydrate_page_record(record)
    outcome = entry.get("synthetic_outcome")
    if outcome:
        record["render_status"] = outcome["render_status"]
        record["failure_reason"] = outcome["failure_reason"]
        record["render_ms"] = outcome.get("render_ms", 0)
        record["html_bytes"] = outcome.get("html_bytes", 0)
        record["screenshot_pixels"] = outcome.get("screenshot_pixels", 0)
        record["probe_page_class"] = None
        record["descriptor_digest"] = None
        record["captured_with"] = None
        return hydrate_page_record(record)
    if descriptor is None:
        raise RenderError("missing_descriptor", "page %s has no descriptor and no synthetic failure outcome" % entry["page_id"])
    record["render_ms"] = descriptor.get("capture_ms", 0)
    record["html_bytes"] = entry.get("html_bytes") or 0
    record["screenshot_pixels"] = descriptor["viewport"]["width"] * descriptor["viewport"]["height"]
    record["descriptor_digest"] = descriptor.get("descriptor_digest")
    record["captured_with"] = {
        "browser": descriptor.get("captured_with", {}).get("browser"),
        "browser_version": descriptor.get("captured_with", {}).get("browser_version"),
    }
    record["probe_page_class"] = None  # filled by the caller after probing
    return hydrate_page_record(record)


def account(records, period=None):
    """Counts from page records; fixed_panel and rotating_new are kept separate and never summed."""
    records = [hydrate_page_record(r) for r in records]
    if period is not None:
        records = [r for r in records if r["period"] == period]

    def block(items):
        status = {name: 0 for name in ("ok", "failed", "timeout", "skipped_unauthorized")}
        for item in items:
            status[item["render_status"]] += 1
        selected = len(items)
        attempted = status["ok"] + status["failed"] + status["timeout"]
        unauthorized = status["skipped_unauthorized"]
        failures = status["failed"] + status["timeout"]
        return {
            "selected": selected,
            "rendered_attempted": attempted,
            "rendered_ok": status["ok"],
            "status": status,
            "unauthorized_skipped": unauthorized,
            "failures": failures,
            "failure_rate_of_attempted": round(failures / float(attempted), 4) if attempted else {"unknown": "empty_sample"},
            "failures_stay_in_denominator": True,
            "status_breakdown": status,
        }

    fixed = [r for r in records if r["sample_kind"] == "fixed_panel"]
    rotating = [r for r in records if r["sample_kind"] == "rotating_new"]
    origins = {}
    for origin in ("fixed_panel", "triggered_css", "random_control"):
        subset = [r for r in rotating if r["sample_origin"] == origin]
        block_counts = block(subset)
        if subset or origin != "fixed_panel":
            origins[origin] = block_counts
    out = {
        "schema": SCHEMA_PLAN_RUN,
        "period": period,
        "fixed_panel": block(fixed),
        "rotating_new": block(rotating),
        "rotating_by_origin": origins,
        "by_sample_kind": {"fixed_panel": block(fixed), "rotating_new": block(rotating)},
        "separation_rule": "fixed_panel and rotating_new are reported side by side and never summed",
        "denominator_rule": "rendered_ok is the denominator of rendered rates; rendered_attempted includes failed and timeout; skipped_unauthorized is counted in selected and excluded from rendered denominators",
        "unauthorized_counted": True,
        "failures_in_denominator": True,
    }
    out["accounting_digest"] = canonical_short(out)
    return out


def per_site_table(records, period=None):
    """Per page record dump (sorted by page_id): the fields a reader needs to audit the sample."""
    records = [hydrate_page_record(r) for r in records]
    if period is not None:
        records = [r for r in records if r["period"] == period]
    rows = []
    for r in sorted(records, key=lambda x: (x["sample_kind"], x["sample_origin"], x["page_id"])):
        rows.append({
            "page_id": r["page_id"], "site_id": r["site_id"], "period": r["period"],
            "sample_kind": r["sample_kind"], "sample_origin": r["sample_origin"],
            "strata": r["strata"], "authorized": r["authorized"],
            "sampling_probability": r["sampling_probability"], "inclusion_weight": r["inclusion_weight"],
            "url_digest": r["url_digest"], "page_version": r["page_version"],
            "render_status": r["render_status"], "failure_reason": r.get("failure_reason"),
            "probe_page_class": r.get("probe_page_class"),
            "render_ms": r.get("render_ms", 0), "html_bytes": r.get("html_bytes", 0),
            "screenshot_pixels": r.get("screenshot_pixels", 0),
        })
    return rows

"""Visual (render) cost accounting for T06.

The experiment is offline: model_calls = 0, tokens = 0, cost_usd = 0.0 and network_calls = 0 are
recorded explicitly (never omitted). The only cost is local rendering:
  * render_calls: one per headless-browser render attempt of an authorized page (ok, failed or
    timeout); a skipped_unauthorized page is zero render calls;
  * render_ms: wall time reported by the capture for that page (synthetic failure outcomes carry
    their declared render_ms);
  * html_bytes: bytes of the fixture HTML file;
  * screenshot_pixels: width * height of the captured screenshot (0 for failed/timeout).
Cost is reported `per_rendered_page` (denominator rendered_attempted) and `per_deduped_work`
(denominator distinct works after template dedup), both with the exact denominator.
"""
from __future__ import annotations

from common import SCHEMA_COST, canonical_short, write_json, read_json


def page_costs(records):
    """Per page-record cost rows (deterministic order)."""
    rows = []
    for r in sorted(records, key=lambda x: x["page_id"]):
        status = r["render_status"]
        rendered = status in ("ok", "failed", "timeout")
        rows.append({
            "page_id": r["page_id"],
            "period": r["period"],
            "sample_kind": r["sample_kind"],
            "sample_origin": r["sample_origin"],
            "render_status": status,
            "render_calls": 1 if rendered else 0,
            "render_ms": int(r.get("render_ms", 0) or 0) if rendered else 0,
            "html_bytes": int(r.get("html_bytes", 0) or 0) if rendered else 0,
            "screenshot_pixels": int(r.get("screenshot_pixels", 0) or 0) if rendered else 0,
            "model_calls": 0,
            "tokens": 0,
            "cost_usd": 0.0,
        })
    return rows


def summarize(records, dedup_report=None, period=None, captured_with=None):
    """Cost summary document (`harness.taste.render.cost/v1`)."""
    records = [r for r in records if period is None or r["period"] == period]
    rows = page_costs(records)
    render_calls = sum(r["render_calls"] for r in rows)
    render_ms = sum(r["render_ms"] for r in rows)
    html_bytes = sum(r["html_bytes"] for r in rows)
    pixels = sum(r["screenshot_pixels"] for r in rows)
    ok_pages = sum(1 for r in rows if r["render_status"] == "ok")
    works = dedup_report["after"]["total"] if dedup_report else None
    out = {
        "schema": SCHEMA_COST,
        "period": period,
        "synthetic": True,
        "model_calls": 0,
        "tokens": 0,
        "cost_usd": 0.0,
        "network_calls": 0,
        "render_calls": render_calls,
        "render_calls_note": "one local browser render attempt per authorized page (ok, failed or timeout); skipped_unauthorized is zero",
        "totals": {
            "render_ms": render_ms,
            "html_bytes": html_bytes,
            "screenshot_pixels": pixels,
            "rendered_attempted": render_calls,
            "rendered_ok": ok_pages,
            "deduped_works": works,
        },
        "per_rendered_page": {
            "render_ms": round(render_ms / float(render_calls), 2) if render_calls else {"unknown": "empty_sample"},
            "html_bytes": round(html_bytes / float(render_calls), 2) if render_calls else {"unknown": "empty_sample"},
            "screenshot_pixels": round(pixels / float(render_calls), 2) if render_calls else {"unknown": "empty_sample"},
            "model_calls": 0, "tokens": 0, "cost_usd": 0.0,
            "denominator": "rendered_attempted (ok + failed + timeout)",
        },
        "per_deduped_work": {
            "render_ms": round(render_ms / float(works), 2) if works else {"unknown": "no_dedup_report"},
            "html_bytes": round(html_bytes / float(works), 2) if works else {"unknown": "no_dedup_report"},
            "screenshot_pixels": round(pixels / float(works), 2) if works else {"unknown": "no_dedup_report"},
            "model_calls": 0, "tokens": 0, "cost_usd": 0.0,
            "denominator": "distinct works after template dedup",
        },
        "captured_with": captured_with,
        "pages": rows,
        "budget_rule": "offline replay: 0 model calls, 0 tokens, $0, 0 network calls (T01 protocol budget.offline_replay)",
    }
    out["cost_digest"] = canonical_short({k: v for k, v in out.items() if k != "cost_digest"})
    return out


def write_cost(path, doc):
    write_json(path, doc)
    return path


def read_cost(path):
    return read_json(path)

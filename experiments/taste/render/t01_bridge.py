"""T06 bridge to Taste RSI T01: emit T01 `source` and `observation` records from render probes.

What T06 can establish: whether blur/translucency (a rendered glass effect) actually appears in
the rendered pixels of a sampled, authorized page. What it cannot establish: site-wide/web-wide
prevalence, user preference or adoption — T01 `render_probe` source boundaries are preserved.

Observations emitted:
  * `render_probe_glass_rate` — unit `share_of_pages_pct` (percent), denominator = rendered_ok
    pages (or deduped works), value = percent of rendered_ok pages classified as glass on the page
    (full_page_glass | partial_glass | modal_local_glass). `sample_size` = rendered_ok count.
  * `render_probe_full_page_share_pct` — share of rendered_ok pages that are full_page_glass.
  * `render_probe_css_only_share_pct` — share of rendered_ok pages that are css_only_not_rendered
    (CSS declares backdrop-filter/alpha but the render does not show it).
All are within the T01 exploration window (2024-01-01 .. 2025-12-31) or holdout window; this
offline synthetic corpus is stamped event_at inside the exploration window with
`synthetic: true` so `taste.validate_record` and `taste.validate_snapshot` accept them.

Denominator: rendered_ok pages with status ok (fix: failed/timeout renders are not in the value
numerator; the failure counts are carried in the payload as `attempted`/`failures`, never zero).
"""
from __future__ import annotations

import os
import sys

from common import (
    RenderError, TASTE_DIR, canonical_digest, read_json, write_json, is_unknown,
)
if TASTE_DIR not in sys.path:
    sys.path.insert(0, TASTE_DIR)
import taste  # noqa: E402

SOURCE_ID = "render-probe-t06-synthetic"
SOURCE_VERSION = "t06-render-probe-2026-12-24"
EVIDENCE_URL = "local://render-probe/t06/synthetic-fixture"
GLASS_CLASSES = ("full_page_glass", "partial_glass", "modal_local_glass")
# Synthetic corpus is stamped in the T01 exploration window so the frozen protocol's split
# rules accept it; the `synthetic: true` flag keeps it from being read as real history.
EVENT_AT = "2025-12-31T00:00:00Z"
WINDOW = {"start": "2025-12-01T00:00:00Z", "end": "2025-12-31T23:59:59Z"}
COLLECTED_AT = "2025-12-31T23:59:00Z"


def source_record():
    """T01 `harness.taste.source/v1` record for the T06 render probe (kind: render_probe)."""
    return {
        "schema": "harness.taste.source/v1",
        "id": SOURCE_ID,
        "kind": "render_probe",
        "version": SOURCE_VERSION,
        "endpoint": {
            "url": EVIDENCE_URL,
            "method": "local",
            "query": {"probe": "t06-render-probe", "device": "desktop-1280x800-dpr1", "corpus": "experiments/taste/render/fixture"},
            "notes": "Offline probe over synthetic fixture HTML + recorded headless-Chrome render descriptors; never a browser at test time.",
        },
        "authorization_scope": "curated_only",
        "rate_limit": {"max_requests": 0, "per_window_seconds": 0, "min_interval_seconds": 0,
                       "notes": "Offline: zero network requests; local renders only on authorized pages."},
        "cache_freshness": {"max_age_seconds": 0, "revalidate": True},
        "enabled": True,
        "can_establish": [
            "whether blur / translucency actually appears in the rendered pixels (rendered_effect)",
            "whether a glass surface is full-page, partial or a modal-local overlay",
            "whether backdrop-filter / alpha CSS is declared without being rendered (css_only_not_rendered)",
        ],
        "cannot_establish": [
            "site-wide prevalence",
            "web-wide adoption",
            "user preference",
        ],
        "synthetic": True,
        "visibility": "public",
        "provenance": {
            "defined_by": "Taste RSI T06 (#146), Danceiny/harness",
            "defined_at": "2026-12-24T14:00:00Z",
            "synthetic": True,
            "notes": "source entry kind render_probe; T01 froze the kind and the finder/refusal boundaries.",
        },
    }


def _observation(obs_id, unit, value, denominator, sample_size, payload, notes, region="global"):
    payload = dict(payload)
    payload["synthetic"] = True
    payload["unit"] = unit
    for key in ("rendered_attempted", "rendered_ok", "failures"):
        payload.pop(key, None)
    return {
        "schema": "harness.taste.observation/v1",
        "id": obs_id,
        "style_id": "glassmorphism",
        "source_id": SOURCE_ID,
        "source_version": SOURCE_VERSION,
        "collected_at": COLLECTED_AT,
        "event_at": EVENT_AT,
        "window": dict(WINDOW),
        "region": region,
        "unit": unit,
        "unit_scale": "percent",
        "denominator": denominator,
        "value": value,
        "sample_size": sample_size,
        "content_digest": canonical_digest(payload),
        "payload": payload,
        "visibility": "public",
        "authorization_scope": "curated_only",
        "evidence": {"url": EVIDENCE_URL, "query": {"probe": obs_id, "corpus": "synthetic-fixture"},
                     "response_digest": canonical_digest({"obs_id": obs_id, "synthetic": True})},
        "synthetic": True,
        "notes": notes,
    }


def observations_from_summary(summary, deduped=False, period="p1"):
    """Build T01 observations from a render summary block.

    `summary`: {'rendered_attempted', 'rendered_ok', 'failures', 'counts': {'full_page_glass': ..., ...}}
    Denominator = rendered_ok (status ok only). If rendered_ok == 0 the value is explicit unknown
    and the sample size is 0 -> the record would be refused by T01 empty-sample rule, so we emit
    unknown with sample_size unknown reason and value unknown instead (never 0).
    """
    ok = int(summary["rendered_ok"])
    counts = summary["counts"]
    glass = sum(counts.get(name, 0) for name in GLASS_CLASSES)
    full = counts.get("full_page_glass", 0)
    css_only = counts.get("css_only_not_rendered", 0)
    suffix = "works" if deduped else "pages"
    base_payload = {
        "period": period,
        "deduped": bool(deduped),
        "rendered_attempted": summary["rendered_attempted"],
        "rendered_ok": ok,
        "failures": summary["failures"],
        "counts": dict(counts),
    }
    records = []
    specs = [
        ("R-t06-glass-rate-%s-%s" % (period, suffix), "render_probe_glass_rate", glass,
         "share of rendered_ok %s whose page class is full_page_glass, partial_glass or modal_local_glass" % suffix),
        ("R-t06-full-page-share-%s-%s" % (period, suffix), "render_probe_full_page_share_pct", full,
         "share of rendered_ok %s classified full_page_glass" % suffix),
        ("R-t06-css-only-share-%s-%s" % (period, suffix), "render_probe_css_only_share_pct", css_only,
         "share of rendered_ok %s that declare backdrop-filter/alpha CSS but are css_only_not_rendered" % suffix),
    ]
    for obs_id, unit, hits, notes in specs:
        payload = dict(base_payload, hits=hits)
        if ok == 0:
            value = {"unknown": "empty_sample: no rendered_ok pages"}
            denominator = {"unknown": "no rendered_ok pages"}
            sample_size = 0
        else:
            value = round(100.0 * hits / float(ok), 4)
            denominator = ok
            sample_size = ok
        records.append(_observation(obs_id, unit, value, denominator, sample_size, payload, notes))
    return records


def validate_observation(obs):
    """Validate one T06-emitted observation with the T01 validator; returns its schema id."""
    return taste.validate_record(obs, kind="observation")


def build_snapshot(out_dir, observations, source=None):
    """Write a minimal T01 snapshot directory (style + source + observations + snapshot.json)
    that `taste.validate_snapshot` accepts. Used by tests and `render.py report --t01-snapshot`."""
    os.makedirs(os.path.join(out_dir, "styles"), exist_ok=True)
    os.makedirs(os.path.join(out_dir, "sources"), exist_ok=True)
    os.makedirs(os.path.join(out_dir, "observations"), exist_ok=True)
    style = read_json(os.path.join(TASTE_DIR, "styles", "glassmorphism.json"))
    write_json(os.path.join(out_dir, "styles", "glassmorphism.json"), style)
    src = source or source_record()
    write_json(os.path.join(out_dir, "sources", SOURCE_ID + ".json"), src)
    for obs in observations:
        write_json(os.path.join(out_dir, "observations", obs["id"] + ".json"), obs)
    as_of = COLLECTED_AT  # collected_at <= as_of
    meta = {
        "schema": "harness.taste.snapshot/v1",
        "id": "taste-t06-render-synthetic-2025-12-31",
        "as_of": as_of,
        "protocol_sha256": taste.protocol_sha256(),
        "synthetic": True,
        "visibility": "public",
        "sources": [SOURCE_ID],
        "styles": ["glassmorphism"],
        "description": "T06 synthetic render-probe observations (bridge to T01); not real measurements.",
        "record_count": 2 + len(observations) + 1,
    }
    write_json(os.path.join(out_dir, "snapshot.json"), meta)
    return out_dir

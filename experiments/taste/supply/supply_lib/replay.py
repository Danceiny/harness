"""Offline replay: read a committed snapshot directory, verify raw digests, recompute the table
and the change table. Zero network: this module imports no HTTP client."""
from __future__ import annotations

import hashlib
import os

from .common import SupplyError, SNAPSHOT_SCHEMA, TABLE_SCHEMA, canonical_digest, read_json, taste
from .tables import build_table, table_digest, diff_snapshots


def verify_snapshot(snapshot_dir):
    """Read manifest + source sections + raw files; verify every raw sha256/bytes and the
    manifest snapshot_digest. Returns (manifest, sections, table, problems)."""
    manifest = read_json(os.path.join(snapshot_dir, "manifest.json"))
    if not isinstance(manifest, dict) or manifest.get("schema") != SNAPSHOT_SCHEMA:
        raise SupplyError("invalid_snapshot", "no valid manifest.json in %s" % snapshot_dir)
    problems = []
    raw_manifest = manifest.get("raw") or []
    for entry in raw_manifest:
        path = os.path.join(snapshot_dir, entry.get("file", ""))
        if not os.path.isfile(path):
            problems.append({"name": entry.get("name"), "problem": "raw_file_missing"})
            continue
        with open(path, "rb") as handle:
            body = handle.read()
        if hashlib.sha256(body).hexdigest() != entry.get("sha256"):
            problems.append({"name": entry.get("name"), "problem": "raw_sha256_mismatch"})
        if len(body) != entry.get("bytes"):
            problems.append({"name": entry.get("name"), "problem": "raw_bytes_mismatch"})
    sections = {}
    for sid in sorted(manifest.get("sources", {})):
        doc = read_json(os.path.join(snapshot_dir, "sources", sid + ".json"))
        if not isinstance(doc, dict):
            problems.append({"name": sid, "problem": "source_section_missing"})
            continue
        sections[sid] = doc
    table = read_json(os.path.join(snapshot_dir, "table.json"))
    if not isinstance(table, dict) or table.get("schema") != TABLE_SCHEMA:
        problems.append({"name": "table.json", "problem": "table_missing"})
        table = None
    else:
        if table_digest(table) != manifest.get("table_digest"):
            problems.append({"name": "table.json", "problem": "table_digest_mismatch"})
        # recompute the table from the sections and confirm it matches the committed table
        recomputed = build_table(_minimal_registry(manifest), sections, period=manifest.get("period"),
                                 fetched_at=manifest.get("fetched_at"))
        if canonical_digest(recomputed) != canonical_digest(table):
            problems.append({"name": "table.json", "problem": "table_recompute_mismatch"})
        # verify the snapshot digest over manifest/sections/raw manifest
        doc = {
            "manifest": {k: manifest.get(k) for k in ("schema", "period", "fetched_at", "registry_sha256",
                                                        "protocol_sha256", "sources", "not_fetched", "degraded",
                                                        "raw", "table_digest")},
            "sections": {sid: sections[sid] for sid in sorted(sections)},
            "raw": [{"name": r["name"], "sha256": r["sha256"], "bytes": r["bytes"]} for r in raw_manifest],
        }
        if canonical_digest(doc) != manifest.get("snapshot_digest"):
            problems.append({"name": "manifest.json", "problem": "snapshot_digest_mismatch"})
    return manifest, sections, table, problems


def _minimal_registry(manifest):
    """The table builder only needs the track structure; kept minimal so replay does not read
    sources.json (a snapshot is self-contained)."""
    tracks = manifest.get("tracks") or ["supply", "downloads", "new_products"]
    return {"schema": "harness.taste.supply.sources/v1", "tracks": {t: {} for t in tracks}, "sources": []}


def replay_snapshot(snapshot_dir, previous_dir=None):
    """Offline recompute of a committed snapshot. Zero fetcher calls, zero network."""
    manifest, sections, table, problems = verify_snapshot(snapshot_dir)
    # recompute change table when a previous snapshot is given or changes.json is present
    changes = None
    if previous_dir:
        changes = diff_snapshots(previous_dir, snapshot_dir)
        committed = read_json(os.path.join(snapshot_dir, "changes.json"))
        if isinstance(committed, dict) and committed.get("changes_digest") != changes["changes_digest"]:
            problems.append({"name": "changes.json", "problem": "changes_digest_mismatch"})
    report = {
        "schema": "harness.taste.supply.replay/v1", "issue": 144, "offline": True,
        "network_calls": 0, "snapshot_dir": os.path.basename(os.path.normpath(snapshot_dir)),
        "period": manifest.get("period"), "fetched_at": manifest.get("fetched_at"),
        "snapshot_digest": manifest.get("snapshot_digest"),
        "table_digest": manifest.get("table_digest"),
        "sources": manifest.get("sources"),
        "degraded": manifest.get("degraded", []),
        "not_fetched": manifest.get("not_fetched", []),
        "tracks": table["tracks"] if table else None,
        "changes": changes,
        "integrity": problems,
        "invariants": {
            "raw_verified": not any(p["problem"].startswith("raw_") for p in problems),
            "table_verified": not any(p["problem"].startswith("table_") for p in problems),
            "snapshot_verified": not problems,
            "zero_model_calls": True,
        },
        "protocol_sha256": taste.protocol_sha256(),
        "human_minutes": 0,
        "tokens": 0,
        "cost_usd": 0.0,
    }
    report["replay_digest"] = canonical_digest({
        "snapshot_digest": report["snapshot_digest"], "tracks": report["tracks"],
        "changes_digest": (changes or {}).get("changes_digest"), "integrity": problems,
    })
    return report


def summary_counts(snapshot_dir, previous_dir=None):
    """The numbers replay.sh asserts: verified sample, coverage, period-2 changes, digest."""
    rep = replay_snapshot(snapshot_dir, previous_dir=previous_dir)
    supply = (rep["tracks"] or {}).get("supply", {})
    npm = supply.get("npm_search", {})
    wp = supply.get("wordpress_themes", {})
    dl = (rep["tracks"] or {}).get("downloads", {}).get("npm", {})
    ph = (rep["tracks"] or {}).get("new_products", {}).get("producthunt_feed", {})
    changes = rep.get("changes") or {}
    npm_ch = ((changes.get("changes") or {}).get("npm_search") or {}).get("changes") or {}
    wp_ch = ((changes.get("changes") or {}).get("wordpress_themes") or {}).get("changes") or {}
    ph_ch = ((changes.get("changes") or {}).get("producthunt_feed") or {}).get("changes") or {}
    return {
        "sources": len([s for s in rep["sources"].values() if s.get("status") != "not_fetched"]),
        "npm_search_total": npm.get("search_total"),
        "npm_verified": npm.get("verified_sample"),
        "npm_coverage": npm.get("coverage"),
        "wordpress_verified": wp.get("verified_sample"),
        "wordpress_search_total": (wp.get("terms") or [{}])[0].get("search_total") if wp.get("terms") else None,
        "downloads_rows": len(dl.get("rows") or []),
        "ph_entries": ph.get("verified_sample"),
        "ph_candidates": ph.get("candidate_count"),
        "period2_new": {"npm": len(npm_ch.get("new") or []), "wordpress": len(wp_ch.get("new") or []), "ph": len(ph_ch.get("new") or [])},
        "period2_updated": {"npm": len(npm_ch.get("updated") or []), "wordpress": len(wp_ch.get("updated") or []), "ph": len(ph_ch.get("updated") or [])},
        "period2_exited": {"npm": len(npm_ch.get("exited") or []), "wordpress": len(wp_ch.get("exited") or []), "ph": len(ph_ch.get("exited") or [])},
        "snapshot_digest": rep["snapshot_digest"],
        "replay_digest": rep["replay_digest"],
        "integrity": rep["integrity"],
    }

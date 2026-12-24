"""Output tables (harness.taste.supply.table/v1), two-period change table, downloads window rule."""
from __future__ import annotations

from datetime import datetime

from .common import SupplyError, TABLE_SCHEMA, CHANGES_SCHEMA, canonical_digest, read_json, _WS

# --- downloads window rule (overlapping weeks must never be summed) ---------------------------

def _day(value):
    return datetime.strptime(value, "%Y-%m-%d").date()


def _overlaps(a_start, a_end, b_start, b_end):
    return _day(a_start) <= _day(b_end) and _day(b_start) <= _day(a_end)


def sum_downloads(rows):
    """Sum npm download windows for ONE package without ever adding overlapping windows.

    rows: [{"package": name, "downloads": int, "start": "YYYY-MM-DD", "end": "YYYY-MM-DD"}, ...]
    Rules:
      * empty rows -> SupplyError("empty_sample") (never 0);
      * rows for different packages -> SupplyError("mixed_packages") (never sum across packages);
      * two windows overlap (share at least one day, including a shared endpoint day) ->
        SupplyError("overlapping_window"): the default never adds overlapping counts;
      * disjoint windows -> plain sum over the windows.
    Returns {"package", "downloads", "windows", "covered_days", "segments", "rule"}.
    """
    if not rows:
        raise SupplyError("empty_sample", "no download rows")
    packages = {r.get("package") for r in rows}
    if len(packages) != 1:
        raise SupplyError("mixed_packages", "sum_downloads sums one package at a time: %s" % sorted(str(p) for p in packages))
    package = next(iter(packages))
    for r in rows:
        if not isinstance(r.get("downloads"), int) or isinstance(r.get("downloads"), bool) or r["downloads"] < 0:
            raise SupplyError("invalid_downloads", "downloads must be a non-negative integer: %r" % (r.get("downloads"),))
        for field in ("start", "end"):
            if not isinstance(r.get(field), str) or len(r[field]) != 10:
                raise SupplyError("invalid_window", "window needs %s=YYYY-MM-DD: %r" % (field, r))
        if _day(r["start"]) > _day(r["end"]):
            raise SupplyError("invalid_window", "start after end: %r" % (r,))
    ordered = sorted(rows, key=lambda r: (_day(r["start"]), _day(r["end"])))
    segments = []
    for r in ordered:
        for prev in segments:
            if _overlaps(prev["start"], prev["end"], r["start"], r["end"]):
                raise SupplyError(
                    "overlapping_window",
                    "refusing to sum overlapping download windows for %s: %s overlaps %s; overlapping weeks must not be summed"
                    % (package, "%s..%s" % (r["start"], r["end"]), "%s..%s" % (prev["start"], prev["end"])))
        segments.append({"start": r["start"], "end": r["end"], "downloads": r["downloads"]})
    total = sum(s["downloads"] for s in segments)
    covered = sum((_day(s["end"]) - _day(s["start"])).days + 1 for s in segments)
    return {"package": package, "downloads": total, "windows": len(segments),
            "covered_days": covered, "segments": segments,
            "rule": "windows must be disjoint (no shared day); overlapping windows are refused (overlapping_window), never summed"}


def sum_downloads_by_package(rows):
    """Per-package sums: each package's windows are checked independently and never mixed."""
    by_pkg = {}
    for r in rows:
        by_pkg.setdefault(r["package"], []).append(r)
    return {pkg: sum_downloads(items) for pkg, items in sorted(by_pkg.items())}


def wordpress_cumulative_separate(download_rows):
    """WordPress downloaded/active_installs are cumulative/current values reported by WordPress.org,
    not window downloads. This helper exists so that no code path adds them to npm windows:
    it returns them as their own labelled series and refuses to mix with npm rows."""
    for r in download_rows:
        if r.get("window") or r.get("start"):
            raise SupplyError("mixed_windows", "WordPress cumulative values carry no window; they are never added to npm window downloads")
    return {"series": "wordpress_reported_cumulative_or_current", "not_added_to_npm_window_downloads": True,
            "rows": [{"slug": r.get("slug"), "downloaded": r.get("downloaded"),
                      "active_installs": r.get("active_installs")} for r in download_rows]}


# --- output table (harness.taste.supply.table/v1) ---------------------------------------------

def _primary_term(registry, source_id, default="glassmorphism"):
    for s in registry.get("sources", []):
        if s.get("id") == source_id:
            return ((s.get("query") or {}).get("primary_term")) or default
    return default


def build_table(registry, sections, period, fetched_at):
    """One table document with three SEPARATE track blocks (supply / downloads / new_products),
    each with its own columns; there is no add operation across tracks."""
    npm = sections.get("npm-search") or {}
    wp = sections.get("wordpress-themes") or {}
    dl = sections.get("npm-downloads") or {}
    ph = sections.get("producthunt-feed") or {}
    aw = sections.get("awwwards") or {}
    npm_primary = npm.get("primary") or {}
    supply = {
        "track": "supply",
        "label_zh": "供给（模板/包/主题）",
        "unit": "verified_sample_rows",
        "npm_search": {
            "source_id": "npm-search",
            "term": npm_primary.get("term") or _primary_term(registry, "npm-search"),
            "status": npm.get("status"), "stale": bool(npm.get("stale")),
            "search_total": npm_primary.get("search_total"),
            "verified_sample": npm_primary.get("verified_sample_count"),
            "pages_fetched": npm_primary.get("pages_fetched"),
            "pages_available": npm_primary.get("pages_available"),
            "page_size": npm_primary.get("page_size"),
            "coverage": npm_primary.get("coverage"),
            "deduped_out": npm_primary.get("deduped_out", npm_primary.get("deduped_out")),
            "alias_probes": npm.get("alias_probes", []),
            "relevance_summary": npm.get("relevance_summary"),
            "template_copies": npm.get("template_copies"),
            "columns": ["term", "search_total", "verified_sample", "pages_fetched", "pages_available", "coverage", "relevance_summary", "template_copies"],
        },
        "wordpress_themes": {
            "source_id": "wordpress-themes",
            "primary_term": wp.get("primary_term"),
            "status": wp.get("status"), "stale": bool(wp.get("stale")),
            "terms": wp.get("terms", []),
            "search_total": wp.get("search_total"),
            "verified_sample": wp.get("verified_sample_count"),
            "coverage": wp.get("primary_coverage"),
            "relevance_summary": wp.get("relevance_summary"),
            "template_copies": wp.get("template_copies"),
            "wordpress_downloads_note": wp.get("wordpress_downloads_note"),
            "columns": ["term", "search_total", "verified_sample", "coverage", "relevance_summary", "template_copies"],
        },
        "fetched": [s for s in (npm_primary.get("term"), "wordpress-themes")],
        "not_fetched": [{"id": "awwwards", "reason": (aw.get("reason") or "authorization_boundary: curated_only / not_allowed; never fetched")}],
    }
    ok_rows = [r for r in dl.get("rows", []) if isinstance(r.get("downloads"), int) and not r.get("stale")]
    dl_rows = []
    for r in dl.get("rows", []):
        dl_rows.append({
            "package": r.get("package"), "downloads": r.get("downloads"),
            "start": r.get("start"), "end": r.get("end"), "window": r.get("window"),
            "stale": bool(r.get("stale")), "carried_from_previous": bool(r.get("carried_from_previous")),
        })
    downloads = {
        "track": "downloads",
        "label_zh": "下载（npm 窗口）",
        "unit": "npm_window_downloads",
        "npm": {
            "source_id": "npm-downloads",
            "status": dl.get("status"), "stale": bool(dl.get("stale")),
            "window_mode": dl.get("window_mode", "last-week"),
            "cap_packages": dl.get("cap_packages"),
            "requested": dl.get("requested"),
            "ok_count": len(ok_rows),
            "skipped_due_to_cap": dl.get("skipped_due_to_cap"),
            "rows": dl_rows,
            "failed": dl.get("failed", []),
            "per_package_sums": dl.get("per_package_sums", {}),
            "meaning_note": dl.get("meaning_note"),
            "overlap_rule": dl.get("overlap_rule"),
            "columns": ["package", "downloads", "start", "end", "window"],
        },
        "wordpress_reported": {
            "source_id": "wordpress-themes",
            "series": "wordpress_reported_cumulative_or_current",
            "not_added_to_npm_window_downloads": True,
            "rows": [{"slug": r.get("slug"), "downloaded": r.get("downloaded"), "active_installs": r.get("active_installs")}
                     for r in wp.get("verified_sample", [])],
            "note": "WordPress.org reported cumulative downloaded / current active_installs; NOT a window; never added to npm window downloads",
        },
        "columns": ["package", "downloads", "start", "end", "window"],
    }
    new_products = {
        "track": "new_products",
        "label_zh": "新产品样本（Product Hunt feed）",
        "unit": "feed_entries",
        "producthunt_feed": {
            "source_id": "producthunt-feed",
            "status": ph.get("status"), "stale": bool(ph.get("stale")),
            "feed_updated": ph.get("feed_updated"),
            "entries_in_window": ph.get("entries_in_window"),
            "verified_sample": ph.get("verified_sample_count"),
            "pages_fetched": ph.get("pages_fetched"), "pages_available": ph.get("pages_available"),
            "candidates": ph.get("candidates", []),
            "candidate_count": ph.get("candidate_count"),
            "candidate_rule": ph.get("candidate_rule"),
            "confirmed_adoption": "unknown",
            "feed_window_note": ph.get("feed_window_note"),
            "columns": ["feed_id", "title", "slug", "published", "updated", "candidate_style_sample", "confirmed_adoption", "content_digest"],
        },
        "columns": ["feed_id", "title", "slug", "published", "updated", "candidate_style_sample", "confirmed_adoption"],
    }
    return {
        "schema": TABLE_SCHEMA, "issue": 144, "period": period, "fetched_at": fetched_at,
        "tracks": {"supply": supply, "downloads": downloads, "new_products": new_products},
        "separation_rule": ("supply, downloads and new_products are three separate tracks with separate columns and units; "
                            "they are never summed together and no total across tracks exists"),
        "row_counts": {"supply": {"npm_verified_sample": npm_primary.get("verified_sample_count"),
                                  "wordpress_verified_sample": wp.get("verified_sample_count")},
                       "downloads": {"npm_rows": len(dl_rows)},
                       "new_products": {"feed_rows": ph.get("verified_sample_count")}},
    }


def table_digest(table):
    return canonical_digest(table)


# --- two-period change table ------------------------------------------------------------------

def change_classify(old_rows, new_rows, old_key="id", new_key="id", fingerprint=None):
    """Classify each identity as new / updated / unchanged / exited.

    old_rows / new_rows: lists of dicts with an identity field `id`.
    fingerprint(row) -> comparable tuple (e.g. (version, date) or (version, last_updated)).
    exited = present in the previous verified sample, absent now -> reason absent_or_beyond_page_limit
    (not deleted). Returns {"new": [...], "updated": [...], "unchanged": [...], "exited": [...]}.
    """
    fingerprint = fingerprint or (lambda r: (r.get("version"), r.get("date") or r.get("last_updated")))
    old_by = {r[old_key]: r for r in old_rows}
    new_by = {r[new_key]: r for r in new_rows}
    out = {"new": [], "updated": [], "unchanged": [], "exited": []}
    for rid, row in new_by.items():
        if rid not in old_by:
            out["new"].append({"id": rid, "fingerprint": list(fingerprint(row))})
        else:
            before, after = fingerprint(old_by[rid]), fingerprint(row)
            if before != after:
                out["updated"].append({"id": rid, "before": list(before), "after": list(after)})
            else:
                out["unchanged"].append({"id": rid, "fingerprint": list(after)})
    for rid, row in old_by.items():
        if rid not in new_by:
            out["exited"].append({"id": rid, "fingerprint": list(fingerprint(row)),
                                  "reason": "absent_or_beyond_page_limit"})
    for key in out:
        out[key].sort(key=lambda x: x["id"])
    return out


def _npm_fingerprint(row):
    return (row.get("version"), row.get("date"))


def _wp_fingerprint(row):
    return (row.get("version"), row.get("last_updated"))


def _ph_fingerprint(row):
    # Substance fingerprint: title + content digest. The Atom `updated` timestamp moves whenever
    # the post metadata (e.g. vote count) is refreshed, so it is tracked separately as
    # `metadata_touched` and does not by itself count as a content update.
    return (row.get("title"), (row.get("content_digest") or {}).get("sha256"))


def _feed_change(old_rows, new_rows, fingerprint, absent_reason):
    """Change classification for the Product Hunt feed (identity = feed entry id)."""
    out = change_classify(old_rows, new_rows, fingerprint=fingerprint)
    for item in out["exited"]:
        item["reason"] = absent_reason
    old_by = {r["id"]: r for r in old_rows}
    touched = []
    for row in new_rows:
        before = old_by.get(row["id"])
        if before is not None and (before.get("updated") != row.get("updated") or before.get("published") != row.get("published")):
            touched.append({"id": row["id"], "before_updated": before.get("updated"), "after_updated": row.get("updated"),
                            "published": row.get("published"), "substance_changed": False})
    touched.sort(key=lambda x: x["id"])
    out["metadata_touched"] = touched
    return out


def diff_tables(old_table, new_table):
    """Compare two periods' tables (or sections) track by track."""
    old_s = (old_table.get("tracks") or {}).get("supply") or {}
    new_s = (new_table.get("tracks") or {}).get("supply") or {}
    old_d = (old_table.get("tracks") or {}).get("downloads") or {}
    new_d = (new_table.get("tracks") or {}).get("downloads") or {}
    old_p = (old_table.get("tracks") or {}).get("new_products") or {}
    new_p = (new_table.get("tracks") or {}).get("new_products") or {}
    # supply rows are stored in the full snapshot sections; here we read the table's embedded rows.
    npm_old = old_s.get("npm_search_rows") or []
    npm_new = new_s.get("npm_search_rows") or []
    wp_old = old_s.get("wordpress_themes_rows") or []
    wp_new = new_s.get("wordpress_themes_rows") or []
    ph_old = (old_p.get("producthunt_feed") or {}).get("rows") or []
    ph_new = (new_p.get("producthunt_feed") or {}).get("rows") or []
    return {
        "npm_search": {
            "track": "supply",
            "old_search_total": (old_s.get("npm_search") or {}).get("search_total"),
            "new_search_total": (new_s.get("npm_search") or {}).get("search_total"),
            "old_verified_sample": (old_s.get("npm_search") or {}).get("verified_sample"),
            "new_verified_sample": (new_s.get("npm_search") or {}).get("verified_sample"),
            "old_coverage": (old_s.get("npm_search") or {}).get("coverage"),
            "new_coverage": (new_s.get("npm_search") or {}).get("coverage"),
            "changes": change_classify(npm_old, npm_new, fingerprint=_npm_fingerprint),
        },
        "wordpress_themes": {
            "track": "supply",
            "old_search_total": {t["term"]: t.get("search_total") for t in (old_s.get("wordpress_themes") or {}).get("terms", [])},
            "new_search_total": {t["term"]: t.get("search_total") for t in (new_s.get("wordpress_themes") or {}).get("terms", [])},
            "old_verified_sample": (old_s.get("wordpress_themes") or {}).get("verified_sample"),
            "new_verified_sample": (new_s.get("wordpress_themes") or {}).get("verified_sample"),
            "old_coverage": (old_s.get("wordpress_themes") or {}).get("coverage"),
            "new_coverage": (new_s.get("wordpress_themes") or {}).get("coverage"),
            "changes": change_classify(wp_old, wp_new, fingerprint=_wp_fingerprint),
        },
        "producthunt_feed": {
            "track": "new_products",
            "old_entries": (old_p.get("producthunt_feed") or {}).get("verified_sample"),
            "new_entries": (new_p.get("producthunt_feed") or {}).get("verified_sample"),
            "old_feed_updated": (old_p.get("producthunt_feed") or {}).get("feed_updated"),
            "new_feed_updated": (new_p.get("producthunt_feed") or {}).get("feed_updated"),
            "changes": _feed_change(ph_old, ph_new, _ph_fingerprint,
                                    "exited_from_feed: rolled out of the rolling ~50-entry feed window, not deleted"),
            "feed_window_note": (new_p.get("producthunt_feed") or {}).get("feed_window_note") or (old_p.get("producthunt_feed") or {}).get("feed_window_note"),
        },
        "downloads_npm": {
            "track": "downloads",
            "old_rows": len((old_d.get("npm") or {}).get("rows") or []),
            "new_rows": len((new_d.get("npm") or {}).get("rows") or []),
            "note": "download windows of the two periods may overlap; they are reported per period and never summed together (sum_downloads refuses overlapping_window)",
            "old_per_package": (old_d.get("npm") or {}).get("per_package_sums") or {},
            "new_per_package": (new_d.get("npm") or {}).get("per_package_sums") or {},
        },
    }


def _change_rows(items):
    return {"new": len(items["new"]), "updated": len(items["updated"]),
            "unchanged": len(items["unchanged"]), "exited": len(items["exited"])}


def diff_snapshots(dir_a, dir_b, fetched_at=None):
    """Compare two committed snapshot directories (offline: reads table.json and source JSONs)."""
    table_a = read_json(dir_a + "/table.json")
    table_b = read_json(dir_b + "/table.json")
    manifest_a = read_json(dir_a + "/manifest.json") or {}
    manifest_b = read_json(dir_b + "/manifest.json") or {}
    if not isinstance(table_a, dict) or table_a.get("schema") != TABLE_SCHEMA:
        raise SupplyError("invalid_snapshot", "no valid table.json in %s" % dir_a)
    if not isinstance(table_b, dict) or table_b.get("schema") != TABLE_SCHEMA:
        raise SupplyError("invalid_snapshot", "no valid table.json in %s" % dir_b)
    digests = {"a": table_digest(table_a), "b": table_digest(table_b)}
    for table, directory in ((table_a, dir_a), (table_b, dir_b)):
        npm = read_json(directory + "/sources/npm-search.json") or {}
        wp = read_json(directory + "/sources/wordpress-themes.json") or {}
        ph = read_json(directory + "/sources/producthunt-feed.json") or {}
        table["tracks"]["supply"]["npm_search_rows"] = npm.get("verified_sample", [])
        table["tracks"]["supply"]["wordpress_themes_rows"] = wp.get("verified_sample", [])
        table["tracks"]["new_products"]["producthunt_feed"]["rows"] = ph.get("verified_sample", [])
    diffs = diff_tables(table_a, table_b)
    result = {
        "schema": CHANGES_SCHEMA,
        "issue": 144,
        "a": {"period": table_a.get("period"), "fetched_at": table_a.get("fetched_at"),
              "table_digest": digests["a"], "snapshot_digest": manifest_a.get("snapshot_digest")},
        "b": {"period": table_b.get("period"), "fetched_at": table_b.get("fetched_at"),
              "table_digest": digests["b"], "snapshot_digest": manifest_b.get("snapshot_digest")},
        "compared_at": fetched_at,
        "changes": diffs,
        "summary": {
            "npm_search": _change_rows(diffs["npm_search"]["changes"]),
            "wordpress_themes": _change_rows(diffs["wordpress_themes"]["changes"]),
            "producthunt_feed": dict(_change_rows(diffs["producthunt_feed"]["changes"]),
                                     metadata_touched=len(diffs["producthunt_feed"]["changes"].get("metadata_touched") or [])),
        },
        "notes": [
            "exited (npm/WordPress) = absent from the new verified sample: unpublish/rename or beyond the page limit; reason absent_or_beyond_page_limit, not deleted",
            "exited_from_feed (Product Hunt) = rolled out of the rolling ~50-entry feed window, not deleted; the feed is not a census (feed miss)",
            "new = not present in the previous verified sample; it may have existed before and only now entered the sample/page window",
            "downloads of the two periods are never summed when their windows overlap",
        ],
    }
    # changes_digest covers the substantive content only: compared_at is wall-clock metadata and
    # is excluded so replay (which has no wall clock) recomputes the same digest offline.
    result["changes_digest"] = canonical_digest({k: v for k, v in result.items() if k not in ("changes_digest", "compared_at")})
    return result


def render_markdown(changes):
    """Markdown two-period change table + coverage."""
    c = changes["changes"]
    a, b = changes["a"], changes["b"]
    lines = []
    lines.append("# Taste T04 两期变化表（%s → %s）" % (a.get("period"), b.get("period")))
    lines.append("")
    lines.append("- A: `%s` fetched_at=%s snapshot_digest=%s" % (a.get("period"), a.get("fetched_at"), (a.get("snapshot_digest") or "")[:12]))
    lines.append("- B: `%s` fetched_at=%s snapshot_digest=%s" % (b.get("period"), b.get("fetched_at"), (b.get("snapshot_digest") or "")[:12]))
    lines.append("- 三个轨（供给 / 下载 / 新产品样本）分开统计，绝不相加。")
    lines.append("")
    lines.append("## 供给轨 · npm-search")
    lines.append("")
    n = c["npm_search"]
    lines.append("| period | search_total | verified_sample | coverage | new | updated | unchanged | exited |")
    lines.append("|---|---|---|---|---|---|---|---|")
    for label, total, sample, cov, key in (("A", n["old_search_total"], n["old_verified_sample"], n["old_coverage"], "old"),
                                            ("B", n["new_search_total"], n["new_verified_sample"], n["new_coverage"], "new")):
        row = _change_rows(n["changes"]) if key == "new" else None
        lines.append("| %s | %s | %s | %s | %s | %s | %s | %s |" % (
            label, _fmt(total), _fmt(sample), _fmt(cov),
            (row["new"] if row else "-"), (row["updated"] if row else "-"),
            (row["unchanged"] if row else "-"), (row["exited"] if row else "-")))
    lines.append("")
    lines.append("## 供给轨 · wordpress-themes")
    lines.append("")
    w = c["wordpress_themes"]
    lines.append("| period | search_total (primary / all terms) | verified_sample | coverage | new | updated | unchanged | exited |")
    lines.append("|---|---|---|---|---|---|---|---|")
    row = _change_rows(w["changes"])
    lines.append("| A | %s / %s | %s | %s | - | - | - | - |" % (
        _fmt((w["old_search_total"] or {}).get("glassmorphism")), _fmt(w["old_search_total"]), _fmt(w["old_verified_sample"]), _fmt(w["old_coverage"])))
    lines.append("| B | %s / %s | %s | %s | %s | %s | %s | %s |" % (
        _fmt((w["new_search_total"] or {}).get("glassmorphism")), _fmt(w["new_search_total"]), _fmt(w["new_verified_sample"]), _fmt(w["new_coverage"]),
        row["new"], row["updated"], row["unchanged"], row["exited"]))
    lines.append("")
    lines.append("## 新产品样本轨 · producthunt-feed（滚动窗口，feed 漏采）")
    lines.append("")
    p = c["producthunt_feed"]
    prow = _change_rows(p["changes"])
    lines.append("| period | entries in rolling window | feed_updated | new | updated | unchanged | exited_from_feed (not deleted) | metadata_touched (updated timestamp only, content unchanged) |")
    lines.append("|---|---|---|---|---|---|---|---|")
    lines.append("| A | %s | %s | - | - | - | - | - |" % (_fmt(p["old_entries"]), _fmt(p["old_feed_updated"])))
    lines.append("| B | %s | %s | %s | %s | %s | %s | %s |" % (_fmt(p["new_entries"]), _fmt(p["new_feed_updated"]),
                                                       prow["new"], prow["updated"], prow["unchanged"], prow["exited"],
                                                       len(p["changes"].get("metadata_touched") or [])))
    lines.append("")
    lines.append("说明：`updated` 只按实质内容（标题或正文摘要）变化计；Atom `updated` 时间戳变化但内容未变时记 `metadata_touched`，不算内容更新。")
    if p.get("feed_window_note"):
        lines.append("feed_window_note: %s" % p["feed_window_note"])
        lines.append("")
    lines.append("## 下载轨 · npm-downloads（窗口值，重叠不相加）")
    lines.append("")
    d = c["downloads_npm"]
    lines.append("- A 行数：%s；B 行数：%s" % (d["old_rows"], d["new_rows"]))
    lines.append("- 两期窗口若重叠，只逐期报告，绝不相加（`sum_downloads` 对重叠窗口报 `overlapping_window`）。")
    lines.append("")
    lines.append("规则：`exited`（npm/WordPress）= 上一期已核验样本中有、本期已核验样本中无（下架/改名或超出页限），原因 `absent_or_beyond_page_limit`，不是删除；"
                 "`new` = 上一期样本中无、本期样本中有（可能早已存在，只是本期才进入样本/页窗口）。")
    return "\n".join(lines) + "\n"


def _fmt(value):
    if isinstance(value, float):
        return ("%.4f" % value).rstrip("0").rstrip(".")
    return str(value)

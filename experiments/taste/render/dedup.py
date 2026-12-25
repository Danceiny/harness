"""Template dedup: group pages that are copies of one template / work.

Method (frozen in sampling_plan.json `dedup`): two pages share a work when
  * their fixture declares the same explicit `template_id`, or
  * their normalized DOM skeleton is identical: element tags, sorted class names, data-probe
    attributes and the inline `style` geometry, in document order, with ALL text content ignored
    (a brand name swapped into the same placeholder does not make a new work), or
  * their normalized page HTML (whitespace collapsed, text between tags replaced by a token) is
    identical.
`dedup_key` is `work:<first page_id in sorted order of the family>`; a template appearing on five
domains collapses to one work. Before- and after-dedup counts and rates are both reported.
"""
from __future__ import annotations

import re

from common import RenderError, SCHEMA_DEDUP, canonical_short, sha256_hex
import css_subset

_TAGS = re.compile(r"<([a-zA-Z][\w-]*)([^>]*)>")
_ATTR = re.compile(r'([\w:-]+)\s*=\s*"([^"]*)"')
KEEP_ATTRS = ("class", "data-probe", "style")


def dom_skeleton(html):
    """Normalized DOM skeleton string: tags + sorted class names + data-probe + inline style
    geometry, text content removed. Deterministic for the fixture subset."""
    out = []
    for match in _TAGS.finditer(html or ""):
        tag = match.group(1).lower()
        if tag in ("meta", "title"):
            continue
        attrs = dict(_ATTR.findall(match.group(2)))
        classes = " ".join(sorted((attrs.get("class") or "").split()))
        style = " ".join(sorted(part.strip() for part in (attrs.get("style") or "").split(";") if part.strip()))
        probe = attrs.get("data-probe") or ""
        out.append("<%s class=\"%s\" data-probe=\"%s\" style=\"%s\">" % (tag, classes, probe, style))
    return "".join(out)


def template_key(html, explicit_template_id=None):
    """A stable key for the page's template: explicit id when given, else the DOM skeleton hash."""
    if explicit_template_id:
        return "template-id:" + sha256_hex(explicit_template_id)[:16]
    return "skeleton:" + sha256_hex(dom_skeleton(html))


def group_works(records, html_by_page):
    """Group page records into works.

    `records`: page records (dicts with page_id, render_status, probe_page_class, sample_kind,
    period, ...); `html_by_page`: page_id -> HTML text (only needed for status ok pages).
    Returns a dict with dedup_key per page, families and before/after counts.
    """
    order = sorted(records, key=lambda r: r["page_id"])
    parent = {r["page_id"]: r["page_id"] for r in order}

    def find(x):
        while parent[x] != x:
            parent[x] = parent[parent[x]]
            x = parent[x]
        return x

    def union(a, b):
        ra, rb = find(a), find(b)
        if ra != rb:
            parent[rb] = ra

    by_key = {}
    for record in order:
        pid = record["page_id"]
        if record["render_status"] != "ok":
            continue  # failed/timeout/unauthorized pages have no rendered work
        html = html_by_page.get(pid)
        if html is None:
            raise RenderError("missing_html", "no HTML for rendered page %s" % pid, where=pid)
        key = template_key(html, record.get("template_id"))
        if key in by_key:
            union(by_key[key], pid)
        else:
            by_key[key] = pid

    families = {}
    for record in order:
        if record["render_status"] != "ok":
            continue
        families.setdefault(find(record["page_id"]), []).append(record["page_id"])

    dedup_key = {}
    for root, members in families.items():
        members_sorted = sorted(members)
        key = "work:" + members_sorted[0]
        for member in members_sorted:
            dedup_key[member] = key
    for record in order:
        if record["render_status"] != "ok":
            dedup_key[record["page_id"]] = None

    works = []
    for root in sorted(families, key=lambda r: sorted(families[r])[0]):
        members = sorted(families[root])
        # the representative is the lexicographically first page id (a member rendered in the
        # earlier period when the family spans periods)
        works.append({"dedup_key": "work:" + members[0], "members": members, "copy_count": len(members) - 1})
    return {"dedup_key": dedup_key, "families": families, "works": works}


def ratio(numerator, denominator):
    if not denominator:
        return {"unknown": "empty_sample"}
    return round(100.0 * numerator / float(denominator), 4)


def dedup_report(records, html_by_page, classes=("full_page_glass", "partial_glass", "modal_local_glass",
                                                  "css_only_not_rendered", "not_glass")):
    """Before/after dedup counts and rates for a set of page records (rendered ok pages only).

    Before: pages (rendered_ok). After: works (templates collapsed). Each work takes the class of
    its first member (the family is one template; all its copies render the same class).
    """
    grouped = group_works(records, html_by_page)
    ok_records = [r for r in records if r["render_status"] == "ok"]
    ok_records.sort(key=lambda r: r["page_id"])
    before = {name: 0 for name in classes}
    before_total = 0
    for record in ok_records:
        before_total += 1
        cls = record.get("probe_page_class")
        if cls in before:
            before[cls] += 1
    # after: one row per dedup_key
    by_key = {}
    for record in ok_records:
        key = grouped["dedup_key"][record["page_id"]]
        by_key.setdefault(key, []).append(record)
    after = {name: 0 for name in classes}
    after_total = 0
    for key in sorted(by_key):
        after_total += 1
        rep = sorted(by_key[key], key=lambda r: r["page_id"])[0]
        cls = rep.get("probe_page_class")
        if cls in after:
            after[cls] += 1

    glass_names = ("full_page_glass", "partial_glass", "modal_local_glass")

    def block(counts, total):
        out = {"total": total}
        for name in classes:
            out[name] = {"count": counts[name], "pct": ratio(counts[name], total)}
        glass = sum(counts[name] for name in glass_names)
        out["any_glass_count"] = glass
        out["any_glass_pct"] = ratio(glass, total)
        return out

    families = []
    for work in grouped["works"]:
        if work["copy_count"] >= 1:
            members = work["members"]
            families.append({
                "dedup_key": work["dedup_key"],
                "members": members,
                "copy_count": work["copy_count"],
                "pages_in_family": len(members),
                "probe_page_class": sorted(by_key[work["dedup_key"]], key=lambda r: r["page_id"])[0].get("probe_page_class"),
            })
    report = {
        "schema": SCHEMA_DEDUP,
        "before": block(before, before_total),
        "after": block(after, after_total),
        "collapsed_pages": before_total - after_total,
        "template_families": families,
        "template_family_count": len(families),
        "rule": "template_key = explicit template_id or sha256(DOM skeleton); dedup_key = work:<first page_id>; text (brand name) ignored",
        "denominator": "rendered_ok pages before; distinct works after",
    }
    report["dedup_digest"] = canonical_short(report)
    return report

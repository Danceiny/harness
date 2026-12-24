"""Provider response parsing + sanitization. Validated; never fills zero."""
from __future__ import annotations

import json
import re
import urllib.parse
import xml.etree.ElementTree as ET

from .common import SupplyError, digest_text, _WS
from .analysis import relevance_for_text

ATOM_NS = {"a": "http://www.w3.org/2005/Atom"}
_HTML_TAG = re.compile(r"<[^>]+>")


def _has_number(value):
    return isinstance(value, (int, float)) and not isinstance(value, bool)


# --- npm search -------------------------------------------------------------------------------

def sanitize_npm_package(pkg, rank):
    """Keep only name/version/date/description digest/links.

    Stripped on purpose: publisher (contains e-mail), maintainers (contains e-mails), keywords,
    license, score, sanitized_name, and the search response's own `downloads` field (so the
    supply track can never be confused with the downloads track)."""
    name = pkg.get("name")
    if not isinstance(name, str) or not name.strip():
        return None
    links = pkg.get("links") if isinstance(pkg.get("links"), dict) else {}
    description = pkg.get("description") if isinstance(pkg.get("description"), str) else ""
    date = pkg.get("date") if isinstance(pkg.get("date"), str) else None
    row = {
        "id": name.strip(),
        "rank": rank,
        "name": name.strip(),
        "slug": name.strip(),
        "version": pkg.get("version") if isinstance(pkg.get("version"), str) else None,
        "date": date,
        "last_publish_date": (date or "")[:10] or None,
        "description_digest": digest_text(description),
        "links": {
            "homepage": links.get("homepage") if isinstance(links.get("homepage"), str) else None,
            "repository": links.get("repository") if isinstance(links.get("repository"), str) else None,
            "npm": links.get("npm") if isinstance(links.get("npm"), str) else None,
        },
    }
    row["relevant"] = relevance_for_text("%s %s" % (name, description))
    return row, description


def parse_npm_search(body, term, size):
    """Validate {objects:[{package:{name,...}}], total:int}. Returns dict or raises SupplyError."""
    if not body or not body.strip():
        raise SupplyError("empty_202", "empty_body")
    try:
        doc = json.loads(body.decode("utf-8"))
    except Exception as exc:
        raise SupplyError("structure_drift", "invalid_json: %s" % exc)
    if not isinstance(doc, dict):
        raise SupplyError("structure_drift", "npm search response is not a JSON object")
    if "total" not in doc or not isinstance(doc["total"], int) or isinstance(doc["total"], bool) or doc["total"] < 0:
        raise SupplyError("structure_drift", "missing non-negative integer total")
    if "objects" not in doc or not isinstance(doc["objects"], list):
        raise SupplyError("structure_drift", "missing objects array")
    if doc["total"] > 0 and not doc["objects"]:
        raise SupplyError("structure_drift", "total=%d but objects is empty" % doc["total"])
    rows, seen, copy_texts = [], set(), {}
    for index, obj in enumerate(doc["objects"]):
        pkg = obj.get("package") if isinstance(obj, dict) else None
        if not isinstance(pkg, dict):
            raise SupplyError("structure_drift", "objects[%d] has no package object" % index)
        parsed = sanitize_npm_package(pkg, index + 1)
        if parsed is None:
            raise SupplyError("structure_drift", "objects[%d] package has no name" % index)
        row, description = parsed
        if row["name"] in seen:
            continue  # dedupe by package name; first occurrence (API order) wins
        seen.add(row["name"])
        rows.append(row)
        copy_texts[row["name"]] = description
    objects_returned = len(doc["objects"])
    # npm search uses offset pagination (from/size); pages available at this page size:
    pages_available = max(1, int((doc["total"] + size - 1) // size)) if size > 0 else None
    return {"term": term, "search_total": doc["total"], "verified_sample": rows,
            "pages_fetched": 1,
            "pages_available": pages_available,
            "pages_available_rule": "ceil(search_total / size) at this page size (npm search uses from/size offset paging; only page 1 is fetched)",
            "page_size": size,
            "objects_returned": objects_returned, "deduped_out": objects_returned - len(rows),
            "copy_texts": copy_texts}


def sanitized_npm_search_payload(parsed):
    """Sanitized raw payload kept on disk: package names/versions/dates/links only (no e-mails)."""
    return {
        "term": parsed["term"],
        "total": parsed["search_total"],
        "objects": [
            {"package": {"name": r["name"], "version": r["version"], "date": r["date"], "links": r["links"]}}
            for r in parsed["verified_sample"]
        ],
    }


# --- WordPress themes -------------------------------------------------------------------------

def sanitize_wp_theme(theme, rank):
    slug = theme.get("slug")
    if not isinstance(slug, str) or not slug.strip():
        return None
    author = theme.get("author")
    author_name = None
    if isinstance(author, dict):
        author_name = author.get("user_nicename") or author.get("display_name")
    elif isinstance(author, str):
        author_name = author
    desc = theme.get("description") if isinstance(theme.get("description"), str) else ""
    row = {
        "id": slug.strip(),
        "rank": rank,
        "slug": slug.strip(),
        "name": theme.get("name") if isinstance(theme.get("name"), str) else slug.strip(),
        "version": theme.get("version") if isinstance(theme.get("version"), str) else None,
        "last_updated": theme.get("last_updated") if isinstance(theme.get("last_updated"), str) else None,
        "downloaded": theme.get("downloaded") if _has_number(theme.get("downloaded")) else {"unknown": "not_reported"},
        "active_installs": theme.get("active_installs") if _has_number(theme.get("active_installs")) else {"unknown": "not_reported"},
        "description_digest": digest_text(desc),
        "homepage": theme.get("homepage") if isinstance(theme.get("homepage"), str) else None,
        "preview_url": theme.get("preview_url") if isinstance(theme.get("preview_url"), str) else None,
        "author": author_name if isinstance(author_name, str) else None,
        "downloads_note": "WordPress.org reported cumulative downloaded / current active_installs; NOT a window download; never added to npm window downloads",
    }
    row["relevant"] = relevance_for_text("%s %s" % (row["name"], desc))
    return row, desc


def parse_wordpress_themes(body, term, per_page, page):
    if not body or not body.strip():
        raise SupplyError("empty_202", "empty_body")
    try:
        doc = json.loads(body.decode("utf-8"))
    except Exception as exc:
        raise SupplyError("structure_drift", "invalid_json: %s" % exc)
    if not isinstance(doc, dict):
        raise SupplyError("structure_drift", "wordpress response is not a JSON object")
    info = doc.get("info")
    themes = doc.get("themes")
    if not isinstance(info, dict):
        raise SupplyError("structure_drift", "missing info object (info.results)")
    for field in ("results", "page", "pages"):
        if field not in info or not isinstance(info[field], int) or isinstance(info[field], bool) or info[field] < 0:
            raise SupplyError("structure_drift", "missing non-negative integer info.%s" % field)
    if not isinstance(themes, list):
        raise SupplyError("structure_drift", "missing themes array")
    if info["results"] > 0 and not themes:
        # e.g. the search parameter was ignored and the API returned a different shape/zero page
        raise SupplyError("structure_drift", "info.results=%d but themes is empty" % info["results"])
    rows, seen, copy_texts = [], set(), {}
    for index, theme in enumerate(themes):
        if not isinstance(theme, dict):
            raise SupplyError("structure_drift", "themes[%d] is not an object" % index)
        parsed = sanitize_wp_theme(theme, index + 1)
        if parsed is None:
            raise SupplyError("structure_drift", "themes[%d] has no slug" % index)
        row, desc = parsed
        if row["slug"] in seen:
            continue  # dedupe by slug
        seen.add(row["slug"])
        rows.append(row)
        copy_texts[row["slug"]] = desc
    themes_returned = len(themes)
    return {"term": term, "search_total": info["results"], "verified_sample": rows,
            "pages_fetched": 1, "pages_available": info["pages"], "api_page": info["page"],
            "page_size": per_page, "themes_returned": themes_returned,
            "deduped_out": themes_returned - len(rows), "copy_texts": copy_texts}


def sanitized_wordpress_payload(parsed):
    return {
        "term": parsed["term"],
        "info": {"page": parsed["api_page"], "pages": parsed["pages_available"], "results": parsed["search_total"]},
        "themes": [
            {k: r.get(k) for k in ("slug", "name", "version", "last_updated", "downloaded", "active_installs",
                                   "homepage", "preview_url", "author")}
            for r in parsed["verified_sample"]
        ],
    }


# --- Product Hunt Atom feed -------------------------------------------------------------------

def _html_to_text(html):
    text = _HTML_TAG.sub(" ", html or "")
    for src, dst in (("&amp;", "&"), ("&#8217;", "'"), ("&#8211;", "–"), ("&quot;", '"'),
                     ("&#39;", "'"), ("&#x27;", "'"), ("&lt;", "<"), ("&gt;", ">")):
        text = text.replace(src, dst)
    return _WS.sub(" ", text).strip()


def parse_producthunt_feed(body):
    if not body or not body.strip():
        raise SupplyError("empty_202", "empty_body")
    try:
        root = ET.fromstring(body)
    except Exception as exc:
        raise SupplyError("structure_drift", "invalid_xml: %s" % exc)
    if not root.tag.endswith("feed"):
        raise SupplyError("structure_drift", "root is %r not an Atom feed" % root.tag)
    entries = root.findall("a:entry", ATOM_NS)
    feed_updated = root.findtext("a:updated", default=None, namespaces=ATOM_NS)
    if not entries:
        raise SupplyError("empty_202", "empty_feed: 0 entries")
    rows, seen = [], set()
    for index, entry in enumerate(entries):
        feed_id = (entry.findtext("a:id", default="", namespaces=ATOM_NS) or "").strip()
        if not feed_id:
            raise SupplyError("structure_drift", "entry %d has no id" % index)
        if feed_id in seen:
            continue  # dedupe by feed entry id
        seen.add(feed_id)
        link = None
        for child in entry:
            if child.tag.endswith("link") and child.attrib.get("rel") in (None, "alternate"):
                link = child.attrib.get("href")
                break
        title = (entry.findtext("a:title", default="", namespaces=ATOM_NS) or "").strip()
        if not title:
            raise SupplyError("structure_drift", "entry %d has no title" % index)
        # Atom content is XHTML-ish: the real Product Hunt feed has <p>/<a> child elements inside
        # <content>, so findtext() alone would return only whitespace. Join every text node, then
        # unescape entities and collapse whitespace.
        content_el = entry.find("a:content", ATOM_NS)
        if content_el is not None:
            raw_text = "".join(content_el.itertext())
            plain = _html_to_text(_HTML_TAG.sub(" ", raw_text))
        else:
            plain = ""
        slug = None
        if link:
            parts = [p for p in urllib.parse.urlparse(link).path.split("/") if p]
            if parts:
                slug = parts[-1]
        published = (entry.findtext("a:published", default="", namespaces=ATOM_NS) or "").strip() or None
        updated = (entry.findtext("a:updated", default="", namespaces=ATOM_NS) or "").strip() or None
        relevance = relevance_for_text("%s %s" % (title, plain))
        rows.append({
            "id": feed_id,
            "rank": index + 1,
            "title": title,
            "slug": slug,
            "link": link,
            "published": published,
            "updated": updated,
            "content_digest": digest_text(plain),
            "relevant": relevance,
            "candidate_style_sample": bool(relevance.get("candidate_style_sample")),
            # 产品出现不代表采用某风格: appearing in the feed (or matching a keyword) is a candidate
            # only; confirmed adoption needs a human or render check (T06 render probe).
            "confirmed_adoption": {"unknown": "appearance_in_feed_does_not_mean_adoption; human_or_render_check_required"},
        })
    feed_window_note = (
        "Product Hunt Atom feed is a rolling window of ~50 recent entries (best category), not a complete census: "
        "entries in an earlier snapshot but absent now are exited_from_feed (rolled out of the window), not deleted; "
        "older or outside products are a known feed miss and cannot be counted from this feed.")
    return {"feed_updated": feed_updated, "feed_entries_total_in_window": len(entries),
            "verified_sample": rows, "pages_fetched": 1, "pages_available": 1,
            "feed_window_note": feed_window_note, "deduped_out": len(entries) - len(rows)}


def sanitized_producthunt_payload(parsed):
    """PH raw kept sanitized: title/link/id/date only (no content html, no author)."""
    return {"feed_updated": parsed["feed_updated"],
            "entries": [{"id": r["id"], "title": r["title"], "link": r["link"],
                         "published": r["published"], "updated": r["updated"]} for r in parsed["verified_sample"]]}


# --- npm downloads ----------------------------------------------------------------------------

def parse_npm_downloads(body, package):
    if not body or not body.strip():
        raise SupplyError("empty_202", "empty_body")
    try:
        doc = json.loads(body.decode("utf-8"))
    except Exception as exc:
        raise SupplyError("structure_drift", "invalid_json: %s" % exc)
    if not isinstance(doc, dict):
        raise SupplyError("structure_drift", "downloads response is not a JSON object")
    if "downloads" not in doc or not isinstance(doc["downloads"], int) or isinstance(doc["downloads"], bool) or doc["downloads"] < 0:
        raise SupplyError("structure_drift", "missing non-negative integer downloads")
    for field in ("start", "end"):
        if not isinstance(doc.get(field), str) or len(doc[field]) != 10:
            raise SupplyError("structure_drift", "missing %s date (YYYY-MM-DD)" % field)
    if doc["start"] > doc["end"]:
        raise SupplyError("structure_drift", "window start %s after end %s" % (doc["start"], doc["end"]))
    return {"id": package, "package": doc.get("package") if isinstance(doc.get("package"), str) else package,
            "downloads": doc["downloads"], "start": doc["start"], "end": doc["end"],
            "window": "%s..%s" % (doc["start"], doc["end"]),
            "meaning": "a download is a fetch (install/download request reported by npm), not a use, not a style adoption, not demand"}

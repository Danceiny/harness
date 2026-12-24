"""Relevance spot-check and template-copy detection (independent works vs template copies)."""
from __future__ import annotations

import re

from .common import normalize_name, sha256_hex, strip_url, _WS, taste

# Documented heuristic (README: 抽查命中相关性):
#   candidate_style_sample  an alias of glassmorphism from the T01 style record (glassmorphism,
#                           glass morphism, glass-ui, frosted glass effect, ...) appears as a
#                           whole term in name+description (T01 classify_style_text, which also
#                           honours its exclusion terms such as "liquid glass", "glass of water")
#   needs_review            only the bare word "glass"/"glasses"/"glassy" appears and no alias
#                           matches: glass alone is ambiguous (eyeglasses, glassware, stained glass,
#                           interior/glazier themes) -> needs_review, never counted as a hit
#   other_style_candidate   matches another style id in T01 styles (e.g. liquid-glass), never
#                           folded into glassmorphism
#   none                    no style keyword
_AMBIGUOUS_GLASS = re.compile(r"(?<![a-z0-9])glass(?:es|y|ware|work|blowing|panels?|surfaces?|like)?(?![a-z0-9])", re.IGNORECASE)


def relevance_for_text(text, styles=None):
    if styles is None:
        styles = taste.load_styles()
    classified = taste.classify_style_text(text, styles)
    matched = list(classified.get("matched_styles") or [])
    if "glassmorphism" in matched:
        return {"relevance": "candidate_style_sample", "candidate_style_sample": True,
                "matched_styles": matched, "needs_review": False,
                "rule": "glassmorphism_alias_in_name_or_description"}
    if matched:
        return {"relevance": "other_style_candidate", "candidate_style_sample": False,
                "matched_styles": matched, "needs_review": True,
                "rule": "non_glassmorphism_style_alias"}
    if _AMBIGUOUS_GLASS.search(text or ""):
        return {"relevance": "needs_review", "candidate_style_sample": False,
                "matched_styles": [], "needs_review": True,
                "rule": "ambiguous_bare_glass_without_alias"}
    return {"relevance": "none", "candidate_style_sample": False,
            "matched_styles": [], "needs_review": False, "rule": "no_style_keyword"}


def _description_key(row, name_text):
    """Normalized description with the item's own name replaced by <name> (template sellers
    reuse one paragraph across renamed slugs). None when too short to compare."""
    desc = _WS.sub(" ", (row.get("_copy_text") or "")).strip().lower()
    if len(desc) < 24:
        return None
    stem = _WS.sub(" ", name_text.lower()).strip()
    if stem:
        desc = desc.replace(stem, "<name>")
    # also replace the hyphenated form of the name
    hyphen = normalize_name(name_text).replace("-", " ")
    if hyphen and hyphen != stem:
        desc = desc.replace(hyphen, "<name>")
    return desc


def detect_copies(rows, kind):
    """Group rows that are copies of one template/package family.

    Keys (any match puts two rows in one family):
      * same normalized description, with the item's own name replaced by <name> (>= 24 chars);
      * npm: same repository URL (scoped packages sharing one repo, or forks of one repo);
      * wordpress: same author user_nicename + same first-12-word description skeleton
        (sellers renaming one theme) OR same author + same normalized slug prefix family
        (e.g. shopient/shopiva/storezia/storess/shoply/storely by sellerthemes share one
        description skeleton).
    Returns {"independent_works", "template_copies", "groups", "rule"} where
    independent_works + template_copies == len(rows).
    """
    parent = {r["id"]: r["id"] for r in rows}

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
    for row in rows:
        rid = row["id"]
        name_text = row.get("name") or row.get("slug") or ""
        desc = _description_key(row, name_text)
        keys = []
        if desc:
            keys.append("desc:" + sha256_hex(desc.encode("utf-8")))
        if kind == "npm":
            repo = strip_url(row.get("repository") or "")
            if repo:
                # ignore placeholder repos like github.com/yourusername/...
                if not repo.startswith("github.com/yourusername"):
                    keys.append("repo:" + repo)
        elif kind == "wordpress":
            author = (row.get("author") or "").strip().lower()
            if author and desc:
                skeleton = " ".join(desc.split()[:12])
                keys.append("author-desc:%s:%s" % (author, sha256_hex(skeleton.encode("utf-8"))[:12]))
        for key in keys:
            if key in by_key:
                union(by_key[key], rid)
            else:
                by_key[key] = rid
    groups = {}
    for row in rows:
        groups.setdefault(find(row["id"]), []).append(row["id"])
    families = sorted(sorted(members) for members in groups.values() if len(members) > 1)
    copy_ids = {rid for members in families for rid in members}
    for row in rows:
        row["template_copy"] = row["id"] in copy_ids
    return {"independent_works": len(rows) - len(copy_ids), "template_copies": len(copy_ids),
            "groups": families,
            "rule": ("same normalized description with own name replaced by <name>, or same repository URL (npm), "
                     "or same author + description skeleton (WordPress) -> one template family; "
                     "independent_works counts rows outside any family, template_copies counts rows inside one")}

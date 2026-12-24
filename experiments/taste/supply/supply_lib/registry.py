"""Source registry: validation, authorization boundary, fetch planning."""
from __future__ import annotations

import json
import urllib.parse

from .common import SupplyError, canonical_digest, SUPPORTED_KINDS, TRACKS, ALLOWED_SCOPES, SOURCES_SCHEMA


def validate_registry(registry):
    """Refuse a registry that breaks the terms or the budget.

    * `not_allowed_enabled`: a source whose authorization_scope is not `public_no_auth`, or
      whose automated_fetch is `not_allowed`, can never be fetched and can never be enabled.
      (Awwwards is registered as curated_only / not_allowed with enabled=false and is never
      requested.)
    * budgets must be zero-token / zero-cost / zero-human (base supply makes no model calls);
    * read-only GET only.
    """
    if not isinstance(registry, dict) or registry.get("schema") != SOURCES_SCHEMA:
        raise SupplyError("invalid_registry", "unexpected registry schema %r" % (
            registry.get("schema") if isinstance(registry, dict) else None))
    sources = registry.get("sources")
    if not isinstance(sources, list) or not sources:
        raise SupplyError("invalid_registry", "registry has no sources")
    if not isinstance(registry.get("tracks"), dict):
        raise SupplyError("invalid_registry", "registry needs a tracks map")
    seen = set()
    for source in sources:
        if not isinstance(source, dict):
            raise SupplyError("invalid_registry", "a source entry is not an object")
        sid = source.get("id")
        for field in ("id", "kind", "track", "enabled", "authorization_scope", "automated_fetch",
                      "url", "query", "terms", "cache_freshness", "rate_limit", "budget",
                      "can_establish", "cannot_establish"):
            if field not in source:
                raise SupplyError("invalid_registry", "source %r missing %s" % (sid, field))
        if not isinstance(sid, str) or not sid or sid in seen:
            raise SupplyError("invalid_registry", "invalid or duplicate source id %r" % sid)
        seen.add(sid)
        if source["kind"] not in SUPPORTED_KINDS:
            raise SupplyError("invalid_registry", "unsupported source kind %r" % source["kind"])
        if source["track"] not in TRACKS:
            raise SupplyError("invalid_registry", "unsupported track %r" % source["track"])
        if source["authorization_scope"] not in ALLOWED_SCOPES:
            raise SupplyError("invalid_registry", "unsupported authorization_scope %r" % source["authorization_scope"])
        if source["automated_fetch"] not in ("allowed", "not_allowed"):
            raise SupplyError("invalid_registry", "automated_fetch must be allowed|not_allowed, got %r" % source["automated_fetch"])
        method = source["query"].get("method") if isinstance(source["query"], dict) else None
        if method != "GET":
            raise SupplyError("invalid_registry", "source %r must be read-only GET, got %r" % (sid, method))
        if not isinstance(source["enabled"], bool):
            raise SupplyError("invalid_registry", "source %r enabled must be a bool" % sid)
        if not isinstance(source["terms"].get("read_only"), bool) or not source["terms"].get("read_only"):
            raise SupplyError("invalid_registry", "source %r must declare terms.read_only=true" % sid)
        if source["terms"].get("access") != source["authorization_scope"]:
            raise SupplyError("invalid_registry", "source %r terms.access must equal authorization_scope" % sid)
        # Authorization boundary: only public_no_auth + automated_fetch=allowed can be fetched/enabled.
        if not is_fetchable(source) and source["enabled"]:
            raise SupplyError(
                "not_allowed_enabled",
                "source %r has authorization_scope=%s automated_fetch=%s: it cannot be enabled or fetched "
                "(not_allowed_enabled)" % (sid, source["authorization_scope"], source["automated_fetch"]))
        if not is_fetchable(source) and int(source["rate_limit"].get("max_requests", 0) or 0) != 0:
            raise SupplyError("invalid_registry", "non-fetchable source %r must declare max_requests=0" % sid)
        for name in ("min_interval_seconds", "max_retries", "max_requests"):
            value = source["rate_limit"].get(name)
            if value is None or isinstance(value, bool) or not isinstance(value, (int, float)) or value < 0:
                raise SupplyError("invalid_registry", "source %r needs a non-negative rate_limit.%s" % (sid, name))
        for name, want in (("max_tokens", 0), ("max_cost_usd", 0.0), ("max_human_minutes", 0)):
            value = source["budget"].get(name)
            if isinstance(value, bool) or not isinstance(value, (int, float)) or float(value) != float(want):
                raise SupplyError("invalid_registry", "base supply declares %s=%s for %r" % (name, want, sid))
        if not isinstance(source["can_establish"], list) or not isinstance(source["cannot_establish"], list):
            raise SupplyError("invalid_registry", "source %r must list can_establish and cannot_establish" % sid)
    return registry


def is_fetchable(source):
    """True only for a public, no-auth source whose terms allow automated fetching."""
    return source.get("authorization_scope") == "public_no_auth" and source.get("automated_fetch") == "allowed"


def load_registry(path):
    with open(path, encoding="utf-8") as handle:
        registry = json.load(handle)
    validate_registry(registry)
    return registry


def registry_digest(registry):
    return canonical_digest(registry)


def sources_by_id(registry):
    return {s["id"]: s for s in registry.get("sources", [])}


def source_track(registry, source_id):
    return sources_by_id(registry)[source_id]["track"]


# --- fetch plan -------------------------------------------------------------------------------

def plan_requests(registry, state=None, npm_packages=None):
    """Deterministic list of requests: {source_id, kind, role, term, url, ...}.

    Only enabled + fetchable sources appear; a source disabled in state (403) is skipped.
    `npm-downloads` needs the npm verified sample, so its request list is expanded later by
    `downloads_requests` once the npm rows are known.
    """
    state = state or {}
    plan = []
    for source in registry.get("sources", []):
        sid = source["id"]
        if not source.get("enabled", False) or not is_fetchable(source):
            continue
        if state.get(sid, {}).get("enabled") is False:
            continue
        kind = source["kind"]
        query = source.get("query") or {}
        if kind == "npm_search":
            size = int(query.get("size", 25))
            term = query.get("primary_term", "glassmorphism")
            plan.append({"source_id": sid, "kind": kind, "track": source["track"], "role": "primary",
                         "term": term, "size": size, "url": _npm_search_url(source, term, size)})
            for probe in query.get("alias_probes") or []:
                pterm = probe["term"]
                psize = int(probe.get("size", 1))
                plan.append({"source_id": sid, "kind": kind, "track": source["track"], "role": "alias_probe",
                             "term": pterm, "size": psize, "alias_role": probe.get("role"),
                             "url": _npm_search_url(source, pterm, psize)})
        elif kind == "wordpress_themes":
            per_page = int(query.get("per_page", 100))
            page = int(query.get("page", 1))
            for term in query.get("terms") or ["glassmorphism"]:
                plan.append({"source_id": sid, "kind": kind, "track": source["track"], "role": "primary",
                             "term": term, "per_page": per_page, "page": page,
                             "url": wordpress_url(source, term, per_page, page)})
        elif kind == "product_hunt_atom":
            plan.append({"source_id": sid, "kind": kind, "track": source["track"], "role": "primary",
                         "term": None, "url": source["url"]})
        elif kind == "npm_downloads_point":
            # expanded by downloads_requests() once the npm search sample is known
            pass
        elif kind == "other":
            # curated_only / not_allowed documented boundary: never in the plan
            continue
    return plan


def _npm_search_url(source, term, size):
    template = (source.get("query") or {}).get("url_template")
    if not template:
        return "%s?text=%s&size=%d" % (source["url"], urllib.parse.quote(term), size)
    return template.replace("{term_encoded}", urllib.parse.quote(term)).replace("{size}", str(size))


def wordpress_url(source, term, per_page=100, page=1):
    query = source.get("query") or {}
    url = ("%s?action=query_themes&request[search]=%s&request[per_page]=%d&request[page]=%d"
           % (source["url"], urllib.parse.quote(term), per_page, page))
    fields = query.get("fields") or []
    for field in fields:
        url += "&request[fields][%s]=1" % urllib.parse.quote(field)
    return url


def downloads_source(registry):
    for source in registry.get("sources", []):
        if source.get("kind") == "npm_downloads_point":
            return source
    return None


def downloads_requests(source, packages):
    """One point/last-week request per package (bulk refuses scoped packages)."""
    query = source.get("query") or {}
    window_mode = query.get("window_mode", "last-week")
    template = query.get("url_template") or "https://api.npmjs.org/downloads/point/last-week/{package_encoded}"
    out = []
    for package in packages:
        encoded = urllib.parse.quote(package, safe="@/")
        url = template.replace("{package_encoded}", encoded).replace("{window_mode}", window_mode)
        out.append({"source_id": source["id"], "kind": "npm_downloads_point", "track": source["track"],
                    "role": "package", "package": package, "window_mode": window_mode, "url": url})
    return out

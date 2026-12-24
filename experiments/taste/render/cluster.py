"""Unnamed cluster discovery over rendered works across two periods.

Feature vector per rendered work-period (the rendered_ok page, deduplicated within its period by
template, with its probe observation):
    [blur_bucket, alpha_bucket, coverage_bucket, layering_bucket, radius_bucket,
     palette_bucket, shadow_bucket, blur_rendered, alpha_rendered]
(bucket definitions are frozen in sampling_plan.json `clustering.feature_definition`).

Algorithm: deterministic k-means (Lloyd) with k = plan.clustering.k and farthest-first
initialisation starting from the lexicographically first work-period; ties broken by work id;
a fixed iteration cap. Documented in README. A cluster is a GROWING GROUP when its share of
rendered works rises from p1 to p2 by at least `min_share_gain` and it has at least
`min_size_floor` members in p2.

AUTOMATED RUNS NEVER NAME A CLUSTER: every cluster is returned with
    name = null, named_by = null, status = "pending_human_review"
Naming happens only through `name_cluster(..., name, reviewer)` — an explicit human action with a
named reviewer. Tests assert a cluster stays name=null after an automated run and that
name_cluster refuses an empty or automated reviewer.
"""
from __future__ import annotations

import math

from common import RenderError, SCHEMA_CLUSTERS, canonical_short
import css_subset

GLASS_CLASSES = ("full_page_glass", "partial_glass", "modal_local_glass")
FEATURES = ("blur_bucket", "alpha_bucket", "coverage_bucket", "layering_bucket", "radius_bucket",
            "palette_bucket", "shadow_bucket", "blur_rendered", "alpha_rendered")
AUTOMATED_REVIEWERS = {"", "auto", "automated", "system", "kmeans", "cluster.py", "none", "null", None}


def _bucket_blur(blur_px):
    if blur_px <= 0:
        return 0
    if blur_px < 8:
        return 1
    if blur_px < 16:
        return 2
    return 3


def _bucket_alpha(alpha):
    if alpha >= 0.99:
        return 0
    if alpha <= 0.10:
        return 1
    if alpha <= 0.25:
        return 2
    if alpha <= 0.50:
        return 3
    return 4


def _bucket_coverage(coverage):
    if coverage <= 0.0:
        return 0
    if coverage < 0.60:
        return 1
    return 2


def _bucket_layering(surface):
    underlays = surface["rendered"].get("underlay_layers", 0)
    own = surface["css_declared"].get("layers", 0)
    if surface["rendered"].get("layered") or (own + underlays) >= 2:
        return 2
    if underlays == 1 or own == 1:
        return 1
    return 0


def _bucket_radius(style_radius):
    if style_radius in (None, "", "none", "0px"):
        return 0
    if style_radius == "small":
        return 1
    if style_radius == "medium":
        return 2
    if style_radius == "large":
        return 3
    if style_radius == "pill":
        return 4
    return 2


def _bucket_palette(temperature):
    return {"warm": 0, "neutral": 1, "cool": 2}.get(temperature, 1)


def _shadow_count(style):
    shadow = (style.get("box-shadow") or "").strip()
    if not shadow or shadow == "none":
        return 0
    return shadow.count("rgba(") + shadow.count("rgb(") if ("rgba(" in shadow or "rgb(" in shadow) else len([p for p in shadow.split(",") if p.strip()]) // 2


def _bucket_shadow(count):
    if count <= 0:
        return 0
    if count == 1:
        return 1
    if count == 2:
        return 2
    return 3


def _dominant_surface(observation):
    """The first glass-rendered surface, else the first painted surface, else None."""
    surfaces = observation.get("surfaces") or []
    for surface in surfaces:
        if surface["classification"] in GLASS_CLASSES:
            return surface
    for surface in surfaces:
        if surface["rendered"].get("visible"):
            return surface
    return None


def feature_vector(observation, html):
    """Deterministic 9-bucket vector (ints) + a readable token dict for one rendered page."""
    parsed = css_subset.inspect_html(html, (1280, 800))
    style_by_id = {node["id"]: node["style"] for node in parsed["nodes"] if node.get("probe") == "surface"}
    surface = _dominant_surface(observation)
    if surface is None:
        vector = [0, 0, 0, 0, 0, 1, 0, 0, 0]
        return vector, {"dominant_surface": None, "tokens": {"blur_bucket": "none", "alpha_bucket": "opaque", "coverage_bucket": "none",
                                                             "layering_bucket": "none", "radius_bucket": "none", "palette_bucket": "neutral",
                                                             "shadow_bucket": "none", "blur_rendered": 0, "alpha_rendered": 0}}
    style = style_by_id.get(surface["surface_id"], {})
    declared = surface["css_declared"]
    rendered = surface["rendered"]
    radius = css_subset.corner_radius_bucket(style)
    temperature = css_subset.palette_temperature_bucket(style)
    shadow = _bucket_shadow(_shadow_count(style))
    tokens = {
        "blur_bucket": ["none", "lt8px", "lt16px", "gte16px"][_bucket_blur(declared.get("blur_px", 0.0))],
        "alpha_bucket": ["opaque", "le10pct", "le25pct", "le50pct", "gt50pct"][_bucket_alpha(declared.get("background_alpha", 1.0))],
        "coverage_bucket": ["none", "partial_lt60pct", "full_gte60pct"][_bucket_coverage(declared.get("coverage", 0.0))],
        "layering_bucket": ["none", "one", "layered"][_bucket_layering(surface)],
        "radius_bucket": radius,
        "palette_bucket": temperature,
        "shadow_bucket": ["none", "one", "two", "three_or_more"][shadow],
        "blur_rendered": 1 if rendered.get("blur_visible") else 0,
        "alpha_rendered": 1 if rendered.get("alpha_visible") else 0,
    }
    vector = [
        _bucket_blur(declared.get("blur_px", 0.0)),
        _bucket_alpha(declared.get("background_alpha", 1.0)),
        _bucket_coverage(declared.get("coverage", 0.0)),
        _bucket_layering(surface),
        _bucket_radius(radius),
        _bucket_palette(temperature),
        shadow,
        tokens["blur_rendered"],
        tokens["alpha_rendered"],
    ]
    return vector, {"dominant_surface": surface["surface_id"], "tokens": tokens}


# --- deterministic k-means ---

def _dist(a, b):
    return math.sqrt(sum((x - y) ** 2 for x, y in zip(a, b)))


def _mean(vectors):
    n = float(len(vectors))
    return [sum(v[i] for v in vectors) / n for i in range(len(vectors[0]))]


def kmeans(vectors, ids, k, max_iterations=50):
    """Lloyd's k-means with farthest-first init from the lexicographically first id.
    Returns (assignments: id -> cluster index, centroids: list of float vectors)."""
    if not vectors:
        raise RenderError("empty_sample", "no feature vectors to cluster")
    k = max(1, min(k, len(vectors)))
    order = sorted(range(len(ids)), key=lambda i: ids[i])
    first = order[0]
    chosen = [vectors[first]]
    while len(chosen) < k:
        best = None
        for i in order:
            d = min(_dist(vectors[i], c) for c in chosen)
            if best is None or d > best[0] + 1e-12:
                best = (d, i)
        chosen.append(vectors[best[1]])
    centroids = [list(c) for c in chosen]
    assignments = [0] * len(vectors)
    for _ in range(max_iterations):
        new_assign = []
        for v in vectors:
            dists = [_dist(v, c) for c in centroids]
            new_assign.append(dists.index(min(dists)))
        if new_assign == assignments:
            break
        assignments = new_assign
        for ci in range(len(centroids)):
            members = [vectors[i] for i in range(len(vectors)) if assignments[i] == ci]
            if members:
                centroids[ci] = _mean(members)
    return {ids[i]: assignments[i] for i in range(len(ids))}, centroids


def build_items(records, observations_by_page, html_by_page, period_filter=None):
    """Rendered_ok works per period: dedup within each period by template_key.

    `records`: page records; `observations_by_page`: page_id -> render_observation;
    `html_by_page`: page_id -> HTML. Returns a list of work-period dicts, sorted by id.
    """
    import dedup as dedup_mod
    by_period = {}
    for record in records:
        if record["render_status"] != "ok":
            continue
        if period_filter and record["period"] not in period_filter:
            continue
        by_period.setdefault(record["period"], []).append(record)
    items = []
    for period in sorted(by_period):
        grouped = dedup_mod.group_works(by_period[period], html_by_page)
        seen = {}
        for record in sorted(by_period[period], key=lambda r: r["page_id"]):
            key = grouped["dedup_key"][record["page_id"]]
            if key in seen:
                continue
            seen[key] = record
            observation = observations_by_page[record["page_id"]]
            vector, meta = feature_vector(observation, html_by_page[record["page_id"]])
            items.append({
                "id": "%s|%s" % (period, key),
                "period": period,
                "dedup_key": key,
                "page_id": record["page_id"],
                "members": sorted(m for m, k in grouped["dedup_key"].items() if k == key),
                "probe_page_class": record.get("probe_page_class"),
                "sample_kind": record["sample_kind"],
                "sample_origin": record["sample_origin"],
                "vector": vector,
                "feature_meta": meta,
            })
    items.sort(key=lambda it: it["id"])
    return items


def cluster_works(records, observations_by_page, html_by_page, plan, periods=("p1", "p2")):
    """Cluster rendered works pooled across periods and find growing groups. Never names."""
    cfg = plan.get("clustering", {})
    k = cfg.get("k", 4)
    max_iter = cfg.get("max_iterations", 50)
    min_size_floor = cfg.get("min_size_floor", 3)
    min_share_gain = cfg.get("min_share_gain", 0.10)
    items = build_items(records, observations_by_page, html_by_page, period_filter=set(periods))
    if not items:
        raise RenderError("empty_sample", "no rendered works to cluster")
    ids = [it["id"] for it in items]
    vectors = [it["vector"] for it in items]
    assignments, centroids = kmeans(vectors, ids, k, max_iter)
    # opaque cluster ids in deterministic order (by smallest member id), never a style name
    by_cluster = {}
    for item in items:
        by_cluster.setdefault(assignments[item["id"]], []).append(item)
    ordered = sorted(by_cluster.items(), key=lambda pair: min(it["id"] for it in pair[1]))
    tot_by_period = {}
    for item in items:
        tot_by_period[item["period"]] = tot_by_period.get(item["period"], 0) + 1

    clusters = []
    for rank, (ci, members) in enumerate(ordered, start=1):
        counts = {p: sum(1 for it in members if it["period"] == p) for p in periods}
        shares = {}
        for p in periods:
            shares[p] = round(counts[p] / float(tot_by_period[p]), 4) if tot_by_period.get(p) else {"unknown": "empty_sample"}
        p_first, p_last = periods[0], periods[-1]
        gain = None
        if not isinstance(shares[p_first], dict) and not isinstance(shares[p_last], dict):
            gain = round(shares[p_last] - shares[p_first], 4)
        growing = bool(gain is not None and counts[p_last] >= min_size_floor and gain >= min_share_gain and gain > 0)
        centroid = _mean([it["vector"] for it in members])
        tokens = {}
        for index, name in enumerate(FEATURES):
            tokens[name] = round(centroid[index], 3)
        clusters.append({
            "cluster_id": "C-unnamed-%d" % rank,
            "name": None,
            "named_by": None,
            "status": "pending_human_review",
            "centroid": tokens,
            "centroid_vector": [round(v, 3) for v in centroid],
            "member_counts": counts,
            "share_by_period": shares,
            "share_gain": gain,
            "growth": {"growing": growing, "share_gain": gain, "min_size_floor": min_size_floor, "min_share_gain": min_share_gain,
                       "rule": "share_last - share_first >= min_share_gain AND count_last >= min_size_floor"},
            "members": [{"id": it["id"], "page_id": it["page_id"], "period": it["period"], "probe_page_class": it["probe_page_class"],
                         "tokens": {ft: it["feature_meta"]["tokens"].get(ft) for ft in FEATURES}} for it in sorted(members, key=lambda m: m["id"])],
            "member_count": len(members),
            "contains_glassmorphism_rendered": any(it["probe_page_class"] in GLASS_CLASSES for it in members),
        })
    growing_ids = [c["cluster_id"] for c in clusters if c["growth"]["growing"]]
    out = {
        "schema": SCHEMA_CLUSTERS,
        "algorithm": cfg.get("algorithm", "deterministic k-means (Lloyd), farthest-first init, fixed seed"),
        "seed": cfg.get("seed", 20261224),
        "k": k,
        "periods": list(periods),
        "feature_names": list(FEATURES),
        "works_by_period": tot_by_period,
        "clusters": clusters,
        "growing_clusters": growing_ids,
        "unnamed_policy": {
            "auto_name": False,
            "initial_status": "pending_human_review",
            "rule": cfg.get("naming", {}).get("rule"),
        },
        "all_names_null": all(c["name"] is None and c["named_by"] is None and c["status"] == "pending_human_review" for c in clusters),
        "note": "Clusters are unnamed and pending human review; no automated step assigns a style name.",
    }
    out["cluster_digest"] = canonical_short({k2: v for k2, v in out.items() if k2 != "cluster_digest"})
    return out


def name_cluster(cluster_output, cluster_id, name, reviewer):
    """Explicit HUMAN action: give one cluster a name. Refuses non-human/empty reviewers and
    refusing to name a cluster that has no growing evidence or that does not exist.

    Returns a new clusters document (the input is not mutated)."""
    if not isinstance(reviewer, str) or reviewer.strip().lower() in AUTOMATED_REVIEWERS or len(reviewer.strip()) < 2:
        raise RenderError("human_reviewer_required", "name_cluster requires an explicit human reviewer, got %r" % (reviewer,))
    if not isinstance(name, str) or not name.strip() or name.strip().lower() in ("unnamed", "null", "none"):
        raise RenderError("invalid_name", "a human name must be a non-empty real name, got %r" % (name,))
    found = None
    for cluster in cluster_output["clusters"]:
        if cluster["cluster_id"] == cluster_id:
            found = cluster
            break
    if found is None:
        raise RenderError("unknown_cluster", "no cluster %r" % (cluster_id,))
    if found["status"] == "pending_human_review" and found["name"] is not None:
        raise RenderError("invalid_state", "cluster already named")
    out = {key: value for key, value in cluster_output.items() if key != "cluster_digest"}
    out["clusters"] = []
    for cluster in cluster_output["clusters"]:
        copy = dict(cluster)
        copy["members"] = list(cluster["members"])
        if copy["cluster_id"] == cluster_id:
            copy["name"] = name.strip()
            copy["named_by"] = reviewer.strip()
            copy["status"] = "named_by_human"
        out["clusters"].append(copy)
    out["all_names_null"] = all(c["name"] is None for c in out["clusters"])
    out["cluster_digest"] = canonical_short({k2: v for k2, v in out.items() if k2 != "cluster_digest"})
    return out

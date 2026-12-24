"""Render probe: classify glass surfaces from parsed CSS + recorded render descriptors.

Input: a fixture page (HTML + recorded descriptor JSON from `fixture/descriptors/<page_id>.json`).
Output: one `render_observation` (`harness.taste.render.observation/v1`) with, per glass-like
surface, what CSS declares and what the render actually shows, plus a page classification:

    full_page_glass | partial_glass | modal_local_glass | css_only_not_rendered | not_glass

The four rendered signals (thresholds frozen in sampling_plan.json):
  * translucency  alpha_visible: background alpha < 1 AND the rendered pixels really change when
                  that alpha is forced to 1 (`alpha_delta >= 10.0`) over visible content;
  * blur          blur_visible: backdrop-filter blur declared AND removing it changes the rendered
                  pixels (`blur_changed_fraction >= 0.25`) over visible content;
  * layering      layered: the surface's own background plus at least one visible underlay, or two
                  or more own layers;
  * coverage      painted area / viewport: >= 0.60 full-page, < 0.60 partial; a small overlay
                  dialog over a scrim (modal context) is modal_local_glass, never full-page.

A CSS declaration alone never proves the rendered effect: a hidden / zero-size / occluded element,
an opaque background, or a blur over a flat backdrop with no visible content behind it is
`css_only_not_rendered` (not counted as glass).

Standard library only; Python 3.9 compatible; offline; no wall clock; no browser.
"""
from __future__ import annotations

import os

from common import (  # noqa: F401
    FIXTURE_DIR, FULL_PAGE_COVERAGE, MODAL_MAX_COVERAGE, RenderError, SCHEMA_OBSERVATION,
    canonical_digest, canonical_short, read_json,
)
import css_subset

DESCRIPTOR_DIR = os.path.join(FIXTURE_DIR, "descriptors")

# Thresholds, mirrored from sampling_plan.json `classification.rules` (tests assert equality).
THRESHOLDS = {
    "blur_changed_min": 0.25,
    "alpha_delta_min": 10.0,
    "backdrop_stddev_min": 3.0,
    "occluded_fraction": 0.95,
    "full_page_coverage": FULL_PAGE_COVERAGE,
    "modal_max_coverage": MODAL_MAX_COVERAGE,
    "glass_surface_min_visible": 1,
}

PRIORITY = ("full_page_glass", "partial_glass", "modal_local_glass", "css_only_not_rendered", "not_glass")


def thresholds_from_plan(plan):
    rules = (plan or {}).get("classification", {}).get("rules", {})
    if not rules:
        return dict(THRESHOLDS)
    out = dict(THRESHOLDS)
    for key in out:
        if key in rules:
            out[key] = rules[key]
    return out


# --- descriptor helpers ---

def load_fixture_manifest(fixture_dir=None):
    fixture_dir = fixture_dir or FIXTURE_DIR
    path = os.path.join(fixture_dir, "pages.json")
    manifest = read_json(path)
    if manifest.get("schema") != "harness.taste.render.fixture/v1":
        raise RenderError("invalid_fixture", "unexpected fixture schema %r" % (manifest.get("schema"),))
    return manifest


def fixture_entry(page_id, fixture_dir=None):
    manifest = load_fixture_manifest(fixture_dir)
    for item in manifest["pages"]:
        if item["page_id"] == page_id:
            return manifest, item
    raise RenderError("unknown_fixture_page", "no fixture page %r" % (page_id,))


def load_descriptor(page_id, descriptor_dir=None):
    descriptor_dir = descriptor_dir or DESCRIPTOR_DIR
    path = os.path.join(descriptor_dir, page_id + ".json")
    if not os.path.isfile(path):
        return None
    doc = read_json(path)
    if doc.get("schema") != "harness.taste.render.descriptor/v1":
        raise RenderError("invalid_descriptor", "unexpected descriptor schema %r" % (doc.get("schema"),))
    return doc


def _parse_css_value(raw):
    """Extract the numeric facts from a raw backdrop-filter value like 'blur(18px) saturate(1.8)'."""
    return css_subset.backdrop_filter_features(raw or "")


def _computed_blur_px(descriptor_el):
    raw = (descriptor_el or {}).get("computed", {}).get("backdrop-filter") or "none"
    return css_subset.backdrop_filter_features(raw)


def _computed_color(value):
    return css_subset.parse_color(value or "")


def _rect_area(r):
    return max(0.0, float(r["width"])) * max(0.0, float(r["height"]))


def _overlap(rect, other):
    x1 = max(rect["x"], other["x"])
    y1 = max(rect["y"], other["y"])
    x2 = min(rect["x"] + rect["width"], other["x"] + other["width"])
    y2 = min(rect["y"] + rect["height"], other["y"] + other["height"])
    if x2 <= x1 or y2 <= y1:
        return 0.0
    return (x2 - x1) * (y2 - y1)


def _clip_rect(rect, viewport):
    x1 = max(0.0, rect["x"])
    y1 = max(0.0, rect["y"])
    x2 = min(float(viewport[0]), rect["x"] + rect["width"])
    y2 = min(float(viewport[1]), rect["y"] + rect["height"])
    return {"x": x1, "y": y1, "width": max(0.0, x2 - x1), "height": max(0.0, y2 - y1)}


def _is_painted(descriptor_el):
    comp = descriptor_el.get("computed", {})
    rect = descriptor_el["rect"]
    if comp.get("display") == "none":
        return False
    if comp.get("visibility", "visible") in ("hidden", "collapse"):
        return False
    try:
        if float(comp.get("opacity", "1")) <= 0.0:
            return False
    except (TypeError, ValueError):
        pass
    if rect["width"] <= 0 or rect["height"] <= 0:
        return False
    return True


def _paint_order(descriptor_el, index):
    comp = descriptor_el.get("computed", {})
    try:
        z = int(comp.get("z-index", "0") or 0)
    except (TypeError, ValueError):
        z = 0
    return (z, index)


def _is_opaque_cover(descriptor_el):
    """An element painted above that hides what is beneath it: opaque background colour (alpha >= 0.99)
    or an opaque background image, and no backdrop blur of its own."""
    comp = descriptor_el.get("computed", {})
    color = _computed_color(comp.get("background-color") or "")
    image = (comp.get("background-image") or "none").strip().lower()
    has_image = image not in ("none", "")
    if _computed_blur_px(descriptor_el)["blur_px"] > 0:
        return False
    if color is not None and color["a"] >= 0.99:
        return True
    if has_image and (color is None or color["a"] >= 0.99):
        return True
    return False


def _occluders(descriptor, element, thresholds):
    """Elements painted above `element` that cover at least `occluded_fraction` of its clipped rect
    and are opaque."""
    viewport = [descriptor["viewport"]["width"], descriptor["viewport"]["height"]]
    rect = _clip_rect(element["rect"], viewport)
    area = _rect_area(rect)
    if area <= 0:
        return []
    elements = descriptor["elements"]
    own_order = _paint_order(element, elements.index(element))
    found = []
    for index, other in enumerate(elements):
        if other is element or not other.get("id"):
            continue
        if _paint_order(other, index) <= own_order:
            continue
        if not _is_painted(other) or not _is_opaque_cover(other):
            continue
        covered = _overlap(rect, _clip_rect(other["rect"], viewport))
        if covered / area >= thresholds["occluded_fraction"]:
            found.append(other)
    return found


def _underlay_layers(descriptor, element, thresholds):
    """Distinct painted elements below the surface that overlap it and are not themselves covered
    by an opaque layer between them and the surface (simplified: painted, lower paint order,
    overlapping, and not an opaque cover that sits above them)."""
    viewport = [descriptor["viewport"]["width"], descriptor["viewport"]["height"]]
    rect = _clip_rect(element["rect"], viewport)
    if _rect_area(rect) <= 0:
        return 0
    elements = descriptor["elements"]
    own_order = _paint_order(element, elements.index(element))
    layers = 0
    for index, other in enumerate(elements):
        if other is element or not other.get("id"):
            continue
        if _paint_order(other, index) >= own_order:
            continue
        if not _is_painted(other):
            continue
        if _overlap(rect, _clip_rect(other["rect"], viewport)) <= 0:
            continue
        layers += 1
    return layers


def _scrim_behind(descriptor, element, thresholds):
    """A full-viewport dark translucent overlay painted below the surface."""
    viewport = [descriptor["viewport"]["width"], descriptor["viewport"]["height"]]
    vp_area = float(viewport[0] * viewport[1])
    full = {"x": 0.0, "y": 0.0, "width": float(viewport[0]), "height": float(viewport[1])}
    elements = descriptor["elements"]
    own_order = _paint_order(element, elements.index(element))
    for index, other in enumerate(elements):
        if other is element or not other.get("id"):
            continue
        if _paint_order(other, index) >= own_order or not _is_painted(other):
            continue
        color = _computed_color(other.get("computed", {}).get("background-color") or "")
        if color is None:
            continue
        if not (color["r"] <= 40 and color["g"] <= 40 and color["b"] <= 40 and 0.3 <= color["a"] < 0.99):
            continue
        if _overlap(_clip_rect(other["rect"], viewport), full) / vp_area >= thresholds["occluded_fraction"]:
            return True
    return False


def _modal_context(descriptor, descriptor_el, parser_node, thresholds):
    if descriptor_el.get("parent_probe") == "modal":
        return True
    if parser_node is not None and parser_node.get("modal_ancestor"):
        return True
    return _scrim_behind(descriptor, descriptor_el, thresholds)


# --- the probe ---

def probe_page(html, descriptor, page_id="unknown", thresholds=None, viewport=None):
    """Probe one page from its HTML and its recorded render descriptor.

    Returns a `render_observation` dict (`harness.taste.render.observation/v1`).
    """
    thresholds = dict(THRESHOLDS, **(thresholds or {}))
    if not descriptor or not descriptor.get("elements"):
        raise RenderError("missing_descriptor", "page %s has no recorded render descriptor" % page_id)
    vw = descriptor.get("viewport", {}).get("width", 1280)
    vh = descriptor.get("viewport", {}).get("height", 800)
    viewport = list(viewport or (vw, vh))
    parsed = css_subset.inspect_html(html, (viewport[0], viewport[1]))
    parser_by_id = {}
    for node in parsed["nodes"]:
        if node.get("probe") == "surface":
            parser_by_id[node["id"]] = node

    surfaces = []
    agreements = []
    for descriptor_el in descriptor["elements"]:
        if descriptor_el.get("probe") != "surface":
            continue
        surface = _probe_surface(html, descriptor, descriptor_el, parser_by_id.get(descriptor_el["id"]), thresholds, viewport)
        surfaces.append(surface)
        agreements.append(surface["parser_agreement"])

    page_class = page_classification(surfaces)
    glass_pages = page_class in ("full_page_glass", "partial_glass", "modal_local_glass")
    counts = {name: 0 for name in PRIORITY}
    for surface in surfaces:
        counts[surface["classification"]] += 1
    observation = {
        "schema": SCHEMA_OBSERVATION,
        "page_id": page_id,
        "synthetic": True,
        "descriptor_source": descriptor.get("source"),
        "descriptor_digest": descriptor.get("descriptor_digest"),
        "captured_with": {
            "browser": descriptor.get("captured_with", {}).get("browser"),
            "browser_version": descriptor.get("captured_with", {}).get("browser_version"),
        },
        "viewport": {"width": viewport[0], "height": viewport[1], "dpr": descriptor.get("viewport", {}).get("dpr", 1)},
        "page_class": page_class,
        "glassmorphism_rendered": glass_pages,
        "liquid_glass_rendered": False,
        "surface_counts": counts,
        "surfaces": surfaces,
        "parser_agreement": all(agreements) if agreements else True,
        "thresholds": {k: thresholds[k] for k in THRESHOLDS},
    }
    observation["observation_digest"] = canonical_short(observation)
    return observation


def _probe_surface(html, descriptor, el, parser_node, thresholds, viewport):
    comp = el.get("computed", {})
    raw_css_bf = ""
    if parser_node is not None:
        raw_css_bf = parser_node["style"].get("backdrop-filter") or parser_node["style"].get("-webkit-backdrop-filter") or ""
    parser_bf = _parse_css_value(raw_css_bf)
    chrome_bf = _computed_blur_px(el)
    chrome_bg = comp.get("background-color") or ""
    chrome_alpha = _computed_color(chrome_bg)
    parser_bg_alpha = None
    if parser_node is not None:
        parser_style = parser_node["style"]
        parser_color = css_subset.parse_color(parser_style.get("background-color") or parser_style.get("background") or "")
        parser_bg_alpha = parser_color["a"] if parser_color else None
    chrome_bg_alpha = chrome_alpha["a"] if chrome_alpha else None

    # Parser vs browser agreement (a disagreement is reported, never silently averaged).
    disagreements = []
    if abs(parser_bf["blur_px"] - chrome_bf["blur_px"]) > 0.01:
        disagreements.append("blur_px parser=%s chrome=%s" % (parser_bf["blur_px"], chrome_bf["blur_px"]))
    if parser_bg_alpha is not None and chrome_bg_alpha is not None and abs(parser_bg_alpha - chrome_bg_alpha) > 0.01:
        disagreements.append("background_alpha parser=%s chrome=%s" % (parser_bg_alpha, chrome_bg_alpha))
    if parser_node is not None:
        if (parser_node["display"] or "block") != comp.get("display", "block"):
            disagreements.append("display parser=%s chrome=%s" % (parser_node["display"], comp.get("display")))
        if (parser_node["visibility"] or "visible") != comp.get("visibility", "visible"):
            disagreements.append("visibility parser=%s chrome=%s" % (parser_node["visibility"], comp.get("visibility")))

    # CSS-declared facts: parser first, browser computed as cross-check (they must agree).
    blur_px = parser_bf["blur_px"] if parser_node is not None else chrome_bf["blur_px"]
    saturate = parser_bf["saturate"] if parser_node is not None else chrome_bf["saturate"]
    bg_alpha = parser_bg_alpha if parser_bg_alpha is not None else (chrome_bg_alpha if chrome_bg_alpha is not None else 1.0)
    own_layers = 0
    border_highlight = False
    if parser_node is not None:
        own_layers = css_subset.background_layers(parser_node["style"])
        border_highlight = css_subset.has_border_highlight(parser_node["style"])
    else:
        own_layers = 1 if bg_alpha > 0 else 0
        border_highlight = bool(comp.get("box-shadow") and comp.get("box-shadow") != "none")

    rect = el["rect"]
    clipped = _clip_rect(rect, viewport)
    coverage = round(_rect_area(clipped) / float(viewport[0] * viewport[1]), 4)

    pixel = el.get("pixel_evidence", {}) or {}
    blur_changed = float(pixel.get("blur_changed_fraction", 0.0))
    alpha_delta = float(pixel.get("alpha_delta", 0.0))
    backdrop_stddev = float(pixel.get("backdrop_stddev", 0.0))

    paint_status = "painted"
    hidden_reason = None
    if comp.get("display") == "none":
        paint_status, hidden_reason = "display_none", "display_none"
    elif comp.get("visibility", "visible") in ("hidden", "collapse"):
        paint_status, hidden_reason = "visibility_hidden", "visibility_hidden"
    else:
        try:
            if float(comp.get("opacity", "1")) <= 0.0:
                paint_status, hidden_reason = "opacity_zero", "opacity_zero"
        except (TypeError, ValueError):
            pass
    if paint_status == "painted" and (rect["width"] <= 0 or rect["height"] <= 0):
        paint_status, hidden_reason = "zero_size", "zero_size"

    occluders = _occluders(descriptor, el, thresholds) if paint_status == "painted" else []
    occluded = bool(occluders)
    if occluded:
        paint_status = "occluded"

    visible = paint_status == "painted"
    content_behind = visible and backdrop_stddev >= thresholds["backdrop_stddev_min"]
    supports_bf = bool(descriptor.get("document", {}).get("supports_backdrop_filter", True))
    blur_declared = (blur_px > 0 and chrome_bf["blur_px"] > 0)
    alpha_declared = bg_alpha < 1.0

    blur_visible = bool(visible and blur_declared and supports_bf and content_behind and blur_changed >= thresholds["blur_changed_min"])
    alpha_visible = bool(visible and alpha_declared and content_behind and alpha_delta >= thresholds["alpha_delta_min"])
    underlays = _underlay_layers(descriptor, el, thresholds) if visible else 0
    layered = bool(visible and (own_layers + underlays) >= 2)
    modal_context = _modal_context(descriptor, el, parser_node, thresholds)

    glass_rendered = bool(visible and blur_visible and alpha_visible)
    glass_css_declared = bool(blur_declared or alpha_declared or (saturate is not None and saturate > 1.0))
    reasons = []
    if glass_rendered:
        if coverage >= thresholds["full_page_coverage"]:
            classification = "full_page_glass"
        elif modal_context and coverage <= thresholds["modal_max_coverage"]:
            classification = "modal_local_glass"
        else:
            classification = "partial_glass"
        reasons.append("blur_rendered_and_translucent_over_content")
        if coverage >= thresholds["full_page_coverage"]:
            reasons.append("coverage_at_least_60pct")
        elif modal_context:
            reasons.append("modal_dialog_small_coverage")
        else:
            reasons.append("local_surface_below_60pct_coverage")
    elif not visible:
        if glass_css_declared:
            classification = "css_only_not_rendered"
            reasons.append(hidden_reason or ("occluded_by_opaque_overlay" if occluded else "not_painted"))
            if occluded:
                reasons.append("occluded_by:" + ",".join(o["id"] for o in occluders))
        else:
            classification = "not_glass"
            reasons.append(hidden_reason or "not_painted")
    elif glass_css_declared:
        # CSS declares glass but the render does not show it.
        classification = "css_only_not_rendered"
        if blur_declared and not supports_bf:
            reasons.append("backdrop_filter_unsupported")
        elif blur_declared and not content_behind:
            reasons.append("no_visible_content_behind")
        elif blur_declared and blur_changed < thresholds["blur_changed_min"]:
            reasons.append("backdrop_filter_not_visible")
        if alpha_declared and not alpha_visible:
            reasons.append("translucency_not_visible")
        if not alpha_declared and bg_alpha >= 0.99:
            reasons.append("opaque_background_hides_blur")
        if not reasons:
            reasons.append("css_declared_effect_not_rendered")
    else:
        classification = "not_glass"
        if blur_declared and not blur_visible:
            reasons.append("blur_declared_not_rendered")
        elif alpha_declared and not alpha_visible:
            reasons.append("alpha_declared_not_rendered")
        else:
            reasons.append("no_glass_css_declared")

    return {
        "surface_id": el.get("id") or "surface-%s" % el.get("probe"),
        "tag": el.get("tag"),
        "rect": {"x": rect["x"], "y": rect["y"], "width": rect["width"], "height": rect["height"]},
        "coverage": coverage,
        "css_declared": {
            "backdrop_filter": raw_css_bf or "none",
            "blur_px": blur_px,
            "saturate": saturate,
            "background_alpha": round(bg_alpha, 4),
            "layers": own_layers,
            "border_highlight": border_highlight,
            "saturation": bool(saturate is not None and saturate > 1.0),
        },
        "rendered": {
            "visible": visible,
            "paint_status": paint_status,
            "blur_visible": blur_visible,
            "alpha_visible": alpha_visible,
            "layered": layered,
            "coverage": coverage,
            "content_behind": content_behind,
            "occluded": occluded,
            "occluder": occluders[0]["id"] if occluded else None,
            "underlay_layers": underlays,
            "backdrop_stddev": backdrop_stddev,
            "blur_changed_fraction": blur_changed,
            "alpha_delta": alpha_delta,
        },
        "modal_context": modal_context,
        "classification": classification,
        "glassmorphism_rendered": glass_rendered,
        "reason_codes": reasons,
        "parser_agreement": not disagreements,
        "parser_disagreements": disagreements,
    }


def page_classification(surfaces):
    """The page's class: the strongest surface class present, by priority."""
    if not surfaces:
        return "not_glass"
    present = {s["classification"] for s in surfaces}
    for name in PRIORITY:
        if name in present:
            return name
    return "not_glass"


def probe_fixture(page_id, fixture_dir=None, descriptor_dir=None, thresholds=None):
    """Probe a fixture page by id. Returns (observation, fixture_entry)."""
    _, entry = fixture_entry(page_id, fixture_dir)
    html_path = os.path.join(fixture_dir or FIXTURE_DIR, entry["file"])
    with open(html_path, encoding="utf-8") as handle:
        html = handle.read()
    descriptor = load_descriptor(page_id, descriptor_dir)
    observation = probe_page(html, descriptor, page_id=page_id, thresholds=thresholds)
    observation["page_version"] = entry["page_version"]
    observation["strata"] = {"category": entry["category"], "region": entry["region"], "site_age": entry["site_age"]}
    observation["scenario"] = entry["scenario"]
    observation["expected_class"] = entry["expected_class"]
    observation["observation_digest"] = canonical_short(
        {k: v for k, v in observation.items() if k != "observation_digest"})
    return observation, entry

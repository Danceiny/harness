#!/usr/bin/env python3
"""Build the synthetic T06 fixture corpus under experiments/taste/render/fixture/.

A build tool, run once by the author; its output (the HTML pages and `pages.json`) is committed.
The render probe and the tests never execute it.

    python3 -B experiments/taste/render/build_fixture.py

The corpus is synthetic: invented HTML pages with no real brand, domain, person or e-mail.
Each page is described in `fixture/pages.json`: its sampling stratum (category, region, site_age),
sample kind (fixed_panel | rotating_new), period(s), sample origin (fixed_panel | triggered_css |
random_control), authorization, the render scenario it realises, its synthetic sampling
probability and (for synthetic failure cases) the recorded render outcome.
"""
from __future__ import annotations

import os
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
from common import FIXTURE_DIR, write_json, canonical_short, sha256_hex, page_version as page_version_of  # noqa: E402

W, H = 1280, 800

BASE_CSS = """
html, body { margin: 0; padding: 0; }
body { width: %(w)dpx; height: %(h)dpx; overflow: hidden; font-family: sans-serif; }
.backdrop { position: absolute; }
.backdrop-gradient { left: 0px; top: 0px; width: %(w)dpx; height: %(h)dpx; background: linear-gradient(135deg, #ff6b6b 0%%, #ffd93d 35%%, #4ecdc4 70%%, #6c5ce7 100%%); }
.backdrop-blobs { left: 40px; top: 60px; width: 520px; height: 420px; background: radial-gradient(circle at 30%% 30%%, #ffffff 0%%, #1a1a2e 70%%); border-radius: 24px; }
.backdrop-blob-2 { left: 700px; top: 380px; width: 500px; height: 360px; background: radial-gradient(circle at 60%% 40%%, #fd79a8 0%%, #0984e3 70%%); border-radius: 24px; }
.backdrop-mesh { left: 0px; top: 0px; width: %(w)dpx; height: %(h)dpx; opacity: 0.35; background-image: repeating-linear-gradient(45deg, #ffffff 0px, #ffffff 12px, transparent 12px, transparent 36px); }
.glass { position: absolute; background-color: rgba(255, 255, 255, 0.18); backdrop-filter: blur(18px) saturate(180%%); -webkit-backdrop-filter: blur(18px) saturate(180%%); border: 1px solid rgba(255, 255, 255, 0.35); border-radius: 20px; color: #ffffff; }
.glass-flat { position: absolute; background-color: rgba(255, 255, 255, 0.22); backdrop-filter: blur(12px); -webkit-backdrop-filter: blur(12px); border: 1px solid rgba(255, 255, 255, 0.3); border-radius: 16px; color: #ffffff; }
.glass-card { position: absolute; background-color: rgba(255, 255, 255, 0.16); backdrop-filter: blur(20px) saturate(160%%); -webkit-backdrop-filter: blur(20px) saturate(160%%); border: 1px solid rgba(255, 255, 255, 0.4); border-radius: 24px; box-shadow: 0 8px 32px rgba(0, 0, 0, 0.25); color: #ffffff; padding: 24px; }
.scrim { position: absolute; left: 0px; top: 0px; width: %(w)dpx; height: %(h)dpx; background: rgba(0, 0, 0, 0.65); }
.opaque { position: absolute; background: #ffffff; border-radius: 0px; }
.pastel-card { position: absolute; background-color: #ffe3ec; border-radius: 32px; box-shadow: 0 1px 2px rgba(0, 0, 0, 0.06), 0 8px 24px rgba(0, 0, 0, 0.10), 0 24px 48px rgba(0, 0, 0, 0.08); color: #333333; padding: 24px; }
.pastel-mint { position: absolute; background-color: #d8f3e6; border-radius: 32px; box-shadow: 0 1px 2px rgba(0, 0, 0, 0.06), 0 8px 24px rgba(0, 0, 0, 0.10), 0 24px 48px rgba(0, 0, 0, 0.08); color: #333333; padding: 24px; }
.pastel-lilac { position: absolute; background-color: #e8e0ff; border-radius: 32px; box-shadow: 0 1px 2px rgba(0, 0, 0, 0.06), 0 8px 24px rgba(0, 0, 0, 0.10), 0 24px 48px rgba(0, 0, 0, 0.08); color: #333333; padding: 24px; }
.dim { color: #333333; }
.hidden { display: none; }
.invisible { visibility: hidden; }
.zero { width: 0px; height: 0px; padding: 0px; border: 0px; overflow: hidden; }
""" % {"w": W, "h": H}


def page(title, body, extra_css=""):
    return (
        "<!doctype html>\n<html lang=\"en\"><head><meta charset=\"utf-8\">\n"
        "<title>%s</title>\n<style>%s%s</style></head>\n<body>\n%s\n</body></html>\n" % (title, BASE_CSS, extra_css, body)
    )


def text_block(prefix, lines=3):
    return "".join("<p>%s %d: lorem ipsum dolor sit amet, consectetur adipiscing elit.</p>" % (prefix, i + 1) for i in range(lines))


def backdrop_layers():
    return (
        '<div id="bg-a" class="backdrop backdrop-gradient"></div>'
        '<div id="bg-b" class="backdrop backdrop-blobs"></div>'
        '<div id="bg-c" class="backdrop backdrop-blob-2"></div>'
        '<div id="bg-d" class="backdrop backdrop-mesh"></div>'
    )


def full_page_glass(tag, period=""):
    cls = "glass" if tag == "sat" else "glass-flat"
    body = backdrop_layers() + text_block("Backdrop", 2)
    body += '<main id="surface" class="%s" data-probe="surface" style="left: 0px; top: 0px; width: 1280px; height: 800px; border-radius: 0px;">' % cls
    body += '<h1>Full page frosted surface %s</h1>' % period + text_block("Main", 4)
    body += '<section id="feature-1" class="dim" style="margin-top: 24px;">' + text_block("Feature", 3) + "</section></main>"
    return page("Full page glass %s" % tag, body)


def partial_navbar(tag, period=""):
    body = backdrop_layers()
    body += '<header id="nav" class="glass" data-probe="surface" style="left: 0px; top: 0px; width: 1280px; height: 72px; border-radius: 0px;">'
    body += "<strong>%s navigation %s</strong></header>" % (tag, period)
    body += '<article id="content" class="dim" style="position: absolute; left: 40px; top: 120px; width: 1100px;">'
    body += "<h1>%s article %s</h1>" % (tag, period) + text_block(tag, 6) + "</article>"
    return page("Partial navbar glass", body)


def partial_cards(tag, variant=0):
    """Two different partial-glass layouts so the two pages are distinct works."""
    body = backdrop_layers()
    if variant == 0:
        body += '<div id="c1" class="glass-card" data-probe="surface" style="left: 80px; top: 140px; width: 320px; height: 260px;"><h2>%s one</h2>%s</div>' % (tag, text_block(tag, 2))
        body += '<div id="c2" class="glass-card" data-probe="surface" style="left: 480px; top: 140px; width: 320px; height: 260px;"><h2>%s two</h2>%s</div>' % (tag, text_block(tag, 2))
        body += '<div id="c3" class="pastel-mint" data-probe="surface" style="left: 880px; top: 140px; width: 320px; height: 260px;"><h2>%s three</h2>%s</div>' % (tag, text_block(tag, 2))
    elif variant == 1:
        body += '<div id="c1" class="glass-card" data-probe="surface" style="left: 80px; top: 140px; width: 360px; height: 280px;"><h2>%s alpha</h2>%s</div>' % (tag, text_block(tag, 2))
        body += '<aside id="side" class="glass-flat" data-probe="surface" style="left: 900px; top: 120px; width: 300px; height: 520px;"><h2>%s side</h2>%s</aside>' % (tag, text_block(tag, 4))
    elif variant == 2:
        body += '<div id="c1" class="glass-card" data-probe="surface" style="left: 520px; top: 180px; width: 240px; height: 300px;"><h2>%s solo</h2>%s</div>' % (tag, text_block(tag, 2))
    else:
        body += '<section id="c1" class="glass-flat" data-probe="surface" style="left: 160px; top: 420px; width: 960px; height: 200px;"><h2>%s wide panel</h2>%s</section>' % (tag, text_block(tag, 2))
        body += '<div id="c2" class="glass-card" data-probe="surface" style="left: 160px; top: 120px; width: 300px; height: 260px;"><h2>%s tile</h2>%s</div>' % (tag, text_block(tag, 2))
    return page("Partial cards %s" % tag, body)


def modal_local(tag, period="", variant=0):
    body = backdrop_layers() + text_block("Underlying", 4)
    body += '<div id="dialog-root" data-probe="modal">'
    body += '<div id="scrim" class="scrim" data-probe="scrim"></div>'
    if variant == 0:
        box = "left: 390px; top: 240px; width: 500px; height: 320px;"
    else:
        box = "left: 360px; top: 230px; width: 560px; height: 340px; border-radius: 28px;"
    body += '<div id="dialog" class="glass-card" data-probe="surface" style="%s">' % box
    body += "<h2>Sign in %s %s</h2>" % (tag, period) + text_block("Dialog", 2) + "</div></div>"
    return page("Modal local glass %s" % tag, body)


def css_only_hidden(tag):
    body = backdrop_layers() + text_block("Visible", 2)
    body += '<aside id="ghost" class="glass hidden" data-probe="surface" style="left: 100px; top: 100px; width: 500px; height: 300px;">Hidden %s glass</aside>' % tag
    return page("CSS only display none %s" % tag, body)


def css_only_invisible(tag, period=""):
    body = backdrop_layers() + text_block("Visible", 2)
    body += '<aside id="ghost" class="glass invisible" data-probe="surface" style="left: 100px; top: 100px; width: 500px; height: 300px;">Invisible %s glass %s</aside>' % (tag, period)
    return page("CSS only visibility hidden %s" % tag, body)


def css_only_zero_size(tag):
    body = backdrop_layers() + text_block("Visible", 2)
    body += '<aside id="ghost" class="glass zero" data-probe="surface" style="left: 100px; top: 100px;">Zero %s glass</aside>' % tag
    return page("CSS only zero size %s" % tag, body)


def css_only_behind_opaque(tag):
    body = backdrop_layers() + text_block("Visible", 2)
    body += '<aside id="ghost" class="glass" data-probe="surface" style="left: 100px; top: 100px; width: 500px; height: 300px; z-index: 1;">Covered %s glass</aside>' % tag
    body += '<div id="cover" class="opaque" data-probe="cover" style="left: 0px; top: 0px; width: 1280px; height: 800px; z-index: 10;">Opaque cover %s</div>' % tag
    return page("CSS only behind opaque %s" % tag, body)


def css_only_no_content_behind(tag, period=""):
    body = '<div id="flat" class="opaque" data-probe="cover" style="left: 0px; top: 0px; width: 1280px; height: 800px; background: #f5f5f5;"></div>'
    body += '<main id="surface" class="glass" data-probe="surface" style="left: 200px; top: 150px; width: 800px; height: 460px; border-radius: 0px;">'
    body += "<h1>Glass on nothing %s %s</h1>" % (tag, period) + text_block("Flavour", 3) + "</main>"
    return page("CSS only no content behind %s" % tag, body)


def css_only_opaque_background(tag):
    body = backdrop_layers() + text_block("Visible", 2)
    body += '<aside id="ghost" class="glass" data-probe="surface" style="left: 100px; top: 100px; width: 500px; height: 300px; background-color: #ffffff;">Opaque glass %s</aside>' % tag
    return page("CSS only opaque background %s" % tag, body)


def not_glass_plain(tag, period="", variant=0):
    body = backdrop_layers()
    if variant == 2:
        body += '<section class="opaque" style="left: 200px; top: 140px; width: 880px; height: 520px; border-radius: 12px; background: #ffffff; box-shadow: none;">'
        body += '<h1 class="dim">Plain guides %s %s</h1><div class="dim">' % (tag, period) + text_block(tag, 5) + "</div></section>"
        return page("Not glass plain %s" % tag, body)
    if variant == 3:
        body += '<main class="opaque" style="left: 120px; top: 200px; width: 1040px; height: 420px; border-radius: 20px; background: #fffdf7; box-shadow: none;">'
        body += '<h1 class="dim">Plain cabins %s %s</h1><div class="dim">' % (tag, period) + text_block(tag, 3) + "</div></main>"
        return page("Not glass plain %s" % tag, body)
    if variant == 0:
        body += '<main class="opaque" style="left: 140px; top: 120px; width: 1000px; height: 560px; border-radius: 16px; background: #ffffff; box-shadow: none;">'
        body += '<h1 class="dim">Plain page %s %s</h1><div class="dim">' % (tag, period) + text_block(tag, 5) + "</div></main>"
    else:
        body += '<section class="opaque" style="left: 60px; top: 80px; width: 700px; height: 600px; border-radius: 8px; background: #ffffff; box-shadow: none;">'
        body += '<h1 class="dim">Plain notes %s %s</h1><div class="dim">' % (tag, period) + text_block(tag, 4) + "</div></section>"
        body += '<aside class="opaque" style="left: 800px; top: 80px; width: 400px; height: 600px; border-radius: 8px; background: #fafafa; box-shadow: none;">'
        body += '<div class="dim">' + text_block(tag + " aside", 3) + "</div></aside>"
    return page("Not glass plain %s" % tag, body)


def pastel_cards(tag, layout=0, period=""):
    """Solid pastel cards with layered shadows and large radius: NOT glass (alpha 1, no blur)."""
    body = backdrop_layers()
    layouts = {
        0: [("pastel-card", "left: 80px; top: 140px;"), ("pastel-mint", "left: 480px; top: 140px;"), ("pastel-lilac", "left: 880px; top: 140px;")],
        1: [("pastel-card", "left: 80px; top: 160px;"), ("pastel-mint", "left: 480px; top: 160px;"), ("pastel-lilac", "left: 880px; top: 160px;"), ("pastel-mint", "left: 80px; top: 460px;"), ("pastel-lilac", "left: 480px; top: 460px;")],
        2: [("pastel-mint", "left: 120px; top: 180px;"), ("pastel-card", "left: 460px; top: 180px;"), ("pastel-lilac", "left: 800px; top: 180px;"), ("pastel-card", "left: 460px; top: 460px;")],
        3: [("pastel-card", "left: 200px; top: 140px;"), ("pastel-mint", "left: 680px; top: 140px;"), ("pastel-lilac", "left: 200px; top: 440px;"), ("pastel-mint", "left: 680px; top: 440px;")],
        4: [("pastel-lilac", "left: 60px; top: 120px;"), ("pastel-card", "left: 430px; top: 120px;"), ("pastel-mint", "left: 800px; top: 120px;"), ("pastel-card", "left: 800px; top: 430px;")],
    }
    specs = layouts[layout]
    for index, (cls, at) in enumerate(specs):
        body += '<div id="p%d" class="%s" data-probe="surface" style="%s width: 300px; height: 240px;">' % (index + 1, cls, at)
        body += "<h2>%s %d %s</h2>%s</div>" % (tag, index + 1, period, text_block(tag, 1))
    return page("Pastel cards %s" % tag, body)


def modal_pastel(tag):
    body = backdrop_layers() + text_block("Underlying", 4)
    body += '<div id="dialog-root" data-probe="modal"><div id="scrim" class="scrim" data-probe="scrim"></div>'
    body += '<div id="dialog" class="pastel-card" data-probe="surface" style="left: 390px; top: 240px; width: 500px; height: 320px;"><h2>Solid dialog %s</h2>' % tag + text_block(tag, 2) + "</div></div>"
    return page("Modal solid pastel %s" % tag, body)


def template_page(brand):
    """One template served under several domains: identical DOM structure and CSS; only the
    brand text inside the placeholders differs."""
    body = backdrop_layers()
    body += '<header id="nav" class="glass" data-probe="surface" style="left: 0px; top: 0px; width: 1280px; height: 64px; border-radius: 0px;"><strong>%s</strong></header>' % brand
    body += '<main id="hero" class="glass-card" data-probe="surface" style="left: 140px; top: 140px; width: 560px; height: 320px;">'
    body += "<h1>%s plan your trip</h1>" % brand + text_block("Hero", 2) + "</main>"
    body += '<aside id="side" class="glass-card" data-probe="surface" style="left: 760px; top: 140px; width: 380px; height: 320px;">'
    body += "<h2>%s search</h2>" % brand + text_block("Side", 2) + "</aside>"
    return page("%s travel" % brand, body)


TEMPLATE_BRANDS = ("Tideway", "Wavelane", "Driftly", "Coastora", "Surfline")


def build():
    pages = []

    def add(page_id, html, category, region, site_age, site_id, sample_kind, sample_origin,
            authorized, expected_class, scenario, periods, prob, note="", synthetic_outcome=None,
            template_id=None, brand=None):
        item = {
            "page_id": page_id,
            "site_id": site_id,
            "file": page_id + ".html",
            "category": category,
            "region": region,
            "site_age": site_age,
            "sample_kind": sample_kind,
            "sample_origin": sample_origin,
            "periods": periods,
            "authorized": authorized,
            "expected_class": expected_class,
            "scenario": scenario,
            "sampling_probability": prob,
            "note": note,
            "html": html,
        }
        if synthetic_outcome:
            item["synthetic_outcome"] = synthetic_outcome
        if template_id:
            item["template_id"] = template_id
        if brand:
            item["brand_placeholder"] = brand
        pages.append(item)

    # ---- fixed panel: six fixed sites re-rendered in p1 and p2 (paired; only page text ages) ----
    fixed = [
        ("fx-full-001", "portfolio", "us", "old", "site-001", "full_page_glass", "full_page_glass", lambda p: full_page_glass("sat", p)),
        ("fx-partial-001", "booking_travel", "global", "old", "site-003", "partial_glass", "partial_navbar", lambda p: partial_navbar("fixed", p)),
        ("fx-modal-001", "saas_dashboard", "us", "old", "site-006", "modal_local_glass", "modal_local_glass", lambda p: modal_local("fixed", p)),
        ("fx-css-005", "docs", "us", "new", "site-013", "css_only_not_rendered", "css_only_no_content_behind", lambda p: css_only_no_content_behind("handbook", p)),
        ("fx-none-001", "booking_travel", "global", "old", "site-015", "not_glass", "not_glass_plain", lambda p: not_glass_plain("fixed", p)),
        ("fx-rand-001", "docs", "cn", "new", "site-020", "not_glass", "not_glass_plain", lambda p: not_glass_plain("notes", p, 1)),
    ]
    for base_id, category, region, age, site_id, cls, scenario, builder in fixed:
        add(base_id, builder("p1"), category, region, age, site_id, "fixed_panel", "fixed_panel", True, cls, scenario, ["p1"], 1.0,
            note="fixed panel site re-rendered across periods; probability 1.0 is a census of the panel, not a population sample")
        add(base_id + "-p2", builder("p2"), category, region, age, site_id, "fixed_panel", "fixed_panel", True, cls, scenario, ["p2"], 1.0,
            note="fixed panel site, second period render (page text changed, same template)")

    # ---- rotating_new, period p1, CSS-triggered pages (selected because they declare backdrop-filter)
    trig = [
        ("fx-full-002", "saas_dashboard", "eu", "new", "site-002", "full_page_glass", "full_page_glass", lambda: full_page_glass("flat")),
        ("fx-partial-002", "ecommerce", "cn", "new", "site-004", "partial_glass", "partial_cards_two_glass", lambda: partial_cards("shopper", 0)),
        ("fx-partial-003", "docs", "us", "new", "site-005", "partial_glass", "partial_cards_panel", lambda: partial_cards("manual", 1)),
        ("fx-modal-002", "booking_travel", "eu", "new", "site-007", "modal_local_glass", "modal_local_glass", lambda: modal_local("roam", "", 1)),
        ("fx-css-001", "portfolio", "eu", "new", "site-009", "css_only_not_rendered", "css_only_display_none", lambda: css_only_hidden("studio")),
        ("fx-css-004", "saas_dashboard", "cn", "new", "site-012", "css_only_not_rendered", "css_only_behind_opaque", lambda: css_only_behind_opaque("metric")),
        ("fx-css-006", "ecommerce", "eu", "old", "site-014", "css_only_not_rendered", "css_only_opaque_background", lambda: css_only_opaque_background("store")),
        ("fx-css-002", "portfolio", "us", "old", "site-010", "css_only_not_rendered", "css_only_visibility_hidden", lambda: css_only_invisible("studio")),
        ("fx-css-003", "docs", "global", "old", "site-011", "css_only_not_rendered", "css_only_zero_size", lambda: css_only_zero_size("manual")),
    ]
    for page_id, category, region, age, site_id, cls, scenario, builder in trig:
        add(page_id, builder(), category, region, age, site_id, "rotating_new", "triggered_css", True, cls, scenario, ["p1"], 0.10,
            note="rotating sample drawn by the CSS trigger (declares backdrop-filter)")
    # template served under five domains (identical DOM skeleton and CSS; only the brand text differs)
    tpl_cells = [("booking_travel", "global", "old"), ("booking_travel", "global", "old"), ("booking_travel", "us", "old"),
                 ("booking_travel", "eu", "old"), ("booking_travel", "global", "new")]
    for index, brand in enumerate(TEMPLATE_BRANDS):
        category, region, age = tpl_cells[index]
        add("fx-tpl-%03d" % (index + 1), template_page(brand), category, region, age, "tpl-site-%d" % index,
            "rotating_new", "triggered_css", True, "partial_glass", "template_multi_domain", ["p1"], 0.10,
            note="same template as fx-tpl-001 served under another domain (brand text only differs)",
            template_id="tpl-booking-001", brand=brand)
    # synthetic render failure and timeout: recorded, stay in the attempted denominator
    add("fx-fail-001", partial_navbar("broken"), "ecommerce", "eu", "new", "site-018", "rotating_new", "triggered_css", True,
        "not_glass", "render_failed", ["p1"], 0.10, note="synthetic render failure: no descriptor; recorded failed with reason",
        synthetic_outcome={"render_status": "failed", "failure_reason": "synthetic_navigation_error", "render_ms": 840, "html_bytes": 3120, "screenshot_pixels": 0})
    add("fx-timeout-001", modal_local("slow"), "docs", "cn", "old", "site-019", "rotating_new", "triggered_css", True,
        "not_glass", "render_timeout", ["p1"], 0.10, note="synthetic render timeout: no descriptor; recorded timeout with reason",
        synthetic_outcome={"render_status": "timeout", "failure_reason": "synthetic_render_timeout_30000ms", "render_ms": 30000, "html_bytes": 3140, "screenshot_pixels": 0})
    # unauthorized page: never fetched or rendered
    add("fx-unauth-001", full_page_glass("sat", "p1"), "saas_dashboard", "cn", "old", "site-017", "rotating_new", "triggered_css", False,
        "not_glass", "unauthorized", ["p1"], 0.10, note="authorized=false: never fetched or rendered, counted as skipped_unauthorized")

    # ---- rotating_new, period p1: uniform random control draw (not selected by CSS) ----
    random_p1 = [
        ("fx-modal-003", "ecommerce", "us", "old", "site-008", "not_glass", "modal_not_glass", lambda: modal_pastel("shop")),
        ("fx-rand-002", "ecommerce", "us", "new", "site-021", "not_glass", "not_glass_pastel_cards", lambda: pastel_cards("bloom", 0)),
        ("fx-glass-rand-001", "saas_dashboard", "us", "new", "site-022", "partial_glass", "partial_cards_solo", lambda: partial_cards("metrics", 2)),
        ("fx-rand-003", "docs", "eu", "new", "site-028", "not_glass", "not_glass_plain", lambda: not_glass_plain("guides", "", 2)),
        ("fx-rand-004", "booking_travel", "us", "old", "site-029", "not_glass", "not_glass_plain", lambda: not_glass_plain("cabins", "", 3)),
    ]
    for page_id, category, region, age, site_id, cls, scenario, builder in random_p1:
        add(page_id, builder(), category, region, age, site_id, "rotating_new", "random_control", True, cls, scenario, ["p1"], 0.10,
            note="rotating sample drawn uniformly at random (random control)")

    # ---- rotating_new, period p2: four new products with pastel card layouts (the growing trend) + one glass control
    grows = [
        ("fx-grow-001", "ecommerce", "us", "new", "site-023", 1, 0.10),
        ("fx-grow-002", "portfolio", "eu", "new", "site-024", 2, 0.1333),
        ("fx-grow-003", "saas_dashboard", "cn", "new", "site-025", 3, 0.20),
        ("fx-grow-004", "booking_travel", "global", "new", "site-026", 4, 0.10),
    ]
    for page_id, category, region, age, site_id, layout, prob in grows:
        add(page_id, pastel_cards("pastel", layout), category, region, age, site_id, "rotating_new", "random_control", True,
            "not_glass", "not_glass_pastel_cards_grow", ["p2"], prob,
            note="period p2 new product with solid pastel cards: unnamed growing group candidate")
    add("fx-glass-rand-002", partial_cards("ledger", 3), "ecommerce", "eu", "new", "site-027", "rotating_new", "random_control", True,
        "partial_glass", "partial_cards_solo", ["p2"], 0.10, note="period p2 random control glass page")

    os.makedirs(FIXTURE_DIR, exist_ok=True)
    for item in pages:
        html = item.pop("html")
        with open(os.path.join(FIXTURE_DIR, item["file"]), "w", encoding="utf-8", newline="\n") as handle:
            handle.write(html)
        item["file_digest"] = sha256_hex(html)[:16]
        item["page_version"] = page_version_of(html)
    manifest = {
        "schema": "harness.taste.render.fixture/v1",
        "synthetic": True,
        "viewport": {"width": W, "height": H, "dpr": 1},
        "device": {
            "name": "desktop-1280x800-dpr1",
            "width": W,
            "height": H,
            "dpr": 1,
            "user_agent": "harness-render-probe/1 (synthetic fixture; no network)",
        },
        "note": "Synthetic pages only; no real brand, domain, person or e-mail. Every renderable page has a recorded descriptor under fixture/descriptors/.",
        "pages": pages,
    }
    manifest["manifest_digest"] = canonical_short(manifest)
    return manifest


def main():
    manifest = build()
    write_json(os.path.join(FIXTURE_DIR, "pages.json"), manifest)
    print("fixture pages: %d" % len(manifest["pages"]))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())

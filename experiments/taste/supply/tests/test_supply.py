#!/usr/bin/env python3
"""Tests for Taste RSI T04 (#144): supply, downloads and new-product samples tracked separately.

Offline only: every network response comes from an injected fake fetcher; sleeps and clocks are
injected fakes (no real sleeping, no sockets, no wall clock).

Run: python3 -B experiments/taste/supply/tests/test_supply.py
Prints `ok - <name>` lines and a final `taste supply tests: N/N passed` summary.
Standard library only; Python 3.9 compatible.
"""
from __future__ import annotations

import copy
import json
import os
import shutil
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
SUPPLY_DIR = os.path.dirname(HERE)
TASTE_DIR = os.path.dirname(SUPPLY_DIR)
ROOT = os.path.dirname(TASTE_DIR)
sys.path.insert(0, SUPPLY_DIR)
sys.path.insert(0, TASTE_DIR)

import taste  # noqa: E402
from supply_lib import analysis, common, fetch, providers, registry, replay, tables  # noqa: E402

REGISTRY_PATH = os.path.join(SUPPLY_DIR, "sources.json")
SNAP1 = os.path.join(SUPPLY_DIR, "snapshots", "2026-12-24")
SNAP2 = os.path.join(SUPPLY_DIR, "snapshots", "2026-12-24T2")
NOW1 = "2026-12-24T12:00:00Z"
NOW2 = "2026-12-24T18:00:00Z"


# --- synthetic provider payloads --------------------------------------------------------------

def npm_obj(name, version="1.0.0", date="2026-12-01T00:00:00.000Z", description="Glassmorphism UI kit",
            repo=None, publisher_email="someone@example.org"):
    return {"package": {
        "name": name, "version": version, "date": date, "description": description,
        "links": {"homepage": "https://example.org/" + name, "repository": repo if repo is not None else ("git+https://github.com/acme/%s.git" % name), "npm": "https://www.npmjs.com/package/" + name},
        "publisher": {"email": publisher_email, "username": "someone"},
        "maintainers": [{"email": publisher_email, "username": "someone"}],
        "keywords": ["glassmorphism"], "license": "MIT", "sanitized_name": name,
    }, "score": {"final": 0.5, "detail": {"popularity": 0.1, "quality": 0.9, "maintenance": 0.5}},
        "downloads": {"monthly": 999, "weekly": 111}, "flags": {"insecure": 0}}


def npm_body(objects, total=None):
    return json.dumps({"objects": objects, "total": len(objects) if total is None else total,
                       "time": "2026-12-24T12:00:00.000Z"}).encode("utf-8")


def wp_theme(slug, version="1.0.0", last_updated="2026-12-01", description="A glassmorphism WordPress theme",
             author="acme", downloaded=100, active_installs=10, name=None):
    return {"slug": slug, "name": name or slug.replace("-", " ").title(), "version": version,
            "last_updated": last_updated, "last_updated_time": last_updated + " 10:00:00",
            "downloaded": downloaded, "active_installs": active_installs, "description": description,
            "homepage": "https://wordpress.org/themes/%s/" % slug,
            "preview_url": "https://wp-themes.com/%s/" % slug,
            "author": {"user_nicename": author, "display_name": author, "profile": "https://profiles.wordpress.org/%s/" % author,
                       "avatar": "https://secure.gravatar.com/avatar/abc?s=96&r=g"},
            "screenshot_url": "//ts.w.org/wp-content/themes/%s/screenshot.png" % slug,
            "rating": 0, "num_ratings": 0, "tags": {"block-patterns": "Block editor patterns"}}


def wp_body(themes, results=None, pages=1, page=1):
    return json.dumps({"info": {"page": page, "pages": pages, "results": len(themes) if results is None else results},
                       "themes": themes}).encode("utf-8")


def ph_entry(eid, title, content="<p>An app</p>", updated="2026-12-24T00:00:00Z", published="2026-12-20T00:00:00Z", slug=None):
    slug = slug or title.lower().replace(" ", "-")
    return ("<entry><id>%s</id><published>%s</published><updated>%s</updated>"
            "<link rel=\"alternate\" href=\"https://www.producthunt.com/products/%s\"/>"
            "<title>%s</title><content type=\"html\">%s</content>"
            "<author><name>Someone</name></author></entry>" % (eid, published, updated, slug, title, content))


def ph_body(entries, updated="2026-12-24T00:01:00-08:00"):
    return ("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<feed xml:lang=\"en-US\" xmlns=\"http://www.w3.org/2005/Atom\">"
            "<id>tag:www.producthunt.com,2005:/feed</id><updated>%s</updated>"
            "<title>Product Hunt</title>%s</feed>" % (updated, "".join(entries))).encode("utf-8")


def dl_body(package, downloads, start="2026-12-17", end="2026-12-23"):
    return json.dumps({"downloads": downloads, "start": start, "end": end, "package": package}).encode("utf-8")


# --- default healthy fake responses -----------------------------------------------------------

def default_period1():
    npm = npm_body([
        npm_obj("glassmorphism", "0.0.1", "2020-12-23T01:45:20.228Z", "Glassmorphism CSS"),
        npm_obj("glass-ui-kit", "1.2.0", "2026-12-01T00:00:00.000Z", "A glassmorphism component kit"),
        npm_obj("frosted-cards", "0.4.0", "2026-11-01T00:00:00.000Z", "Frosted glass effect cards", repo="git+https://github.com/acme/shared-ui.git"),
        npm_obj("glass-widgets", "0.5.0", "2026-11-02T00:00:00.000Z", "Glassmorphism widgets", repo="git+https://github.com/acme/shared-ui.git"),
        npm_obj("plain-buttons", "2.0.0", "2025-01-01T00:00:00.000Z", "Plain button set"),
    ], total=1444)
    wp_primary = wp_body([
        wp_theme("scp-glassmorphism-restaurant", "1.0.2", "2026-11-21", "A glassmorphism WordPress theme for restaurants."),
        wp_theme("dopee", "1.3.0", "2026-12-22", "Dopee is a lightweight theme with glassmorphism buttons."),
    ], results=6, pages=1)
    wp_glass = wp_body([
        wp_theme("scp-glassmorphism-restaurant", "1.0.2", "2026-11-21", "A glassmorphism WordPress theme for restaurants."),
        wp_theme("seaglass", "0.10.6", "2026-11-18", "Seaglass is a calm ebook shop theme."),
        wp_theme("optical-glasses", "1.9", "2026-12-15", "Optical Glasses Theme for eyewear stores."),
        wp_theme("shopient", "28.5", "2026-12-04", "Shopient is a WooCommerce multipurpose WordPress theme for shopping online stores. Features and much more."),
        wp_theme("shopiva", "28.5", "2026-12-04", "Shopiva is a WooCommerce multipurpose WordPress theme for shopping online stores. Features and much more."),
    ], results=43, pages=1)
    ph = ph_body([
        ph_entry("tag:www.producthunt.com,2005:Post/1", "GlassFlow", "<p>A dashboard with glassmorphism panels and frosted glass cards</p>"),
        ph_entry("tag:www.producthunt.com,2005:Post/2", "PlainNotes", "<p>A notes app</p>"),
        ph_entry("tag:www.producthunt.com,2005:Post/3", "GlassShop", "<p>A store for drinking glasses and eyewear</p>"),
    ])
    return {
        "npm:primary": (200, npm),
        "npm:glass-ui": (200, npm_body([npm_obj("glass-ui-kit")], total=230000)),
        "npm:liquid-glass": (200, npm_body([npm_obj("liquid-glass-react")], total=6000)),
        "wp:glassmorphism": (200, wp_primary),
        "wp:glass": (200, wp_glass),
        "ph": (200, ph),
        "dl:glassmorphism": (200, dl_body("glassmorphism", 12)),
        "dl:glass-ui-kit": (200, dl_body("glass-ui-kit", 30)),
        "dl:frosted-cards": (200, dl_body("frosted-cards", 45)),
        "dl:glass-widgets": (200, dl_body("glass-widgets", 7)),
        "dl:plain-buttons": (200, dl_body("plain-buttons", 2)),
    }


def default_period2():
    """Period 2 with deliberate real-shaped changes:
    - npm: glassmorphism unchanged; glass-ui-kit updated (1.3.0); frosted-cards unchanged;
      glass-widgets exited; a new package 'glass-plus' enters."""
    npm = npm_body([
        npm_obj("glassmorphism", "0.0.1", "2020-12-23T01:45:20.228Z", "Glassmorphism CSS"),
        npm_obj("glass-plus", "0.1.0", "2026-12-24T00:00:00.000Z", "New glassmorphism helpers"),
        npm_obj("glass-ui-kit", "1.3.0", "2026-12-24T00:00:00.000Z", "A glassmorphism component kit"),
        npm_obj("frosted-cards", "0.4.0", "2026-11-01T00:00:00.000Z", "Frosted glass effect cards", repo="git+https://github.com/acme/shared-ui.git"),
        npm_obj("plain-buttons", "2.0.0", "2025-01-01T00:00:00.000Z", "Plain button set"),
    ], total=1500)
    wp_primary = wp_body([
        wp_theme("scp-glassmorphism-restaurant", "1.0.3", "2026-12-24", "A glassmorphism WordPress theme for restaurants."),
        wp_theme("dopee", "1.3.0", "2026-12-22", "Dopee is a lightweight theme with glassmorphism buttons."),
    ], results=7, pages=1)
    wp_glass = wp_body([
        wp_theme("scp-glassmorphism-restaurant", "1.0.3", "2026-12-24", "A glassmorphism WordPress theme for restaurants."),
        wp_theme("seaglass", "0.10.6", "2026-11-18", "Seaglass is a calm ebook shop theme."),
        wp_theme("clear-glass", "0.1.0", "2026-12-24", "A new frosted glass effect theme"),
        wp_theme("shopient", "28.5", "2026-12-04", "Shopient is a WooCommerce multipurpose WordPress theme for shopping online stores. Features and much more."),
        wp_theme("shopiva", "28.5", "2026-12-04", "Shopiva is a WooCommerce multipurpose WordPress theme for shopping online stores. Features and much more."),
    ], results=46, pages=1)
    ph = ph_body([
        # Post/1 updated in content -> updated
        ph_entry("tag:www.producthunt.com,2005:Post/1", "GlassFlow", "<p>A dashboard with glassmorphism panels, frosted glass cards and new charts</p>"),
        # Post/2 unchanged
        ph_entry("tag:www.producthunt.com,2005:Post/2", "PlainNotes", "<p>A notes app</p>"),
        # Post/3 rolled out of the feed window -> exited_from_feed; Post/4 new
        ph_entry("tag:www.producthunt.com,2005:Post/4", "Frost Canvas", "<p>UI with glassmorphism accents and frosted glass buttons</p>"),
    ], updated="2026-12-24T06:00:00-08:00")
    return {
        "npm:primary": (200, npm),
        "npm:glass-ui": (200, npm_body([npm_obj("glass-ui-kit")], total=231000)),
        "npm:liquid-glass": (200, npm_body([npm_obj("liquid-glass-react")], total=6050)),
        "wp:glassmorphism": (200, wp_primary),
        "wp:glass": (200, wp_glass),
        "ph": (200, ph),
        "dl:glassmorphism": (200, dl_body("glassmorphism", 15)),
        "dl:glass-plus": (200, dl_body("glass-plus", 3)),
        "dl:glass-ui-kit": (200, dl_body("glass-ui-kit", 33)),
        "dl:frosted-cards": (200, dl_body("frosted-cards", 50)),
        "dl:plain-buttons": (200, dl_body("plain-buttons", 2)),
    }


def key_for(url):
    if "api.npmjs.org" in url:
        return "dl:" + url.rsplit("/", 1)[-1]
    if "registry.npmjs.org" in url:
        if "text=glass-ui" in url:
            return "npm:glass-ui"
        if "text=liquid-glass" in url:
            return "npm:liquid-glass"
        return "npm:primary"
    if "api.wordpress.org" in url:
        return "wp:glass" if "search]=glass&" in url or "search]=glass&" in url or url.endswith("search]=glass") else "wp:glassmorphism"
    if "producthunt.com" in url:
        return "ph"
    raise AssertionError("unexpected URL %s" % url)


class FakeNet:
    def __init__(self, responses=None, now=NOW1, clock_start=1000.0):
        self.responses = responses if responses is not None else default_period1()
        self.requests = []
        self.sleeps = []
        self.now = now
        self._clock = [float(clock_start)]

    def fetcher(self, url):
        key = key_for(url)
        self.requests.append({"url": url, "key": key})
        spec = self.responses.get(key)
        if spec is None and key.startswith("dl:"):
            spec = (200, dl_body(key[3:], 1))
        if spec is None:
            raise AssertionError("no fake response for %s (%s)" % (key, url))
        if callable(spec):
            spec = spec(url, len([r for r in self.requests if r["key"] == key]))
        status, body = spec[0], spec[1]
        headers = spec[2] if len(spec) > 2 else {}
        if isinstance(body, str):
            body = body.encode("utf-8")
        error = None if status == 200 else "http_%d" % status
        return {"status": status, "headers": dict(headers), "body": body, "error": error}

    def sleep(self, seconds):
        self.sleeps.append(seconds)

    def clock(self):
        self._clock[0] += 0.010
        return self._clock[0]


class Harness:
    def __init__(self, testcase, responses=None, now=NOW1, registry_doc=None):
        self.dir = tempfile.mkdtemp(prefix="taste-t04-")
        testcase.addCleanup(shutil.rmtree, self.dir, True)
        self.out = os.path.join(self.dir, "snap")
        self.state_dir = os.path.join(self.dir, "state")
        self.registry = registry_doc if registry_doc is not None else registry.load_registry(REGISTRY_PATH)
        self.net = FakeNet(responses=responses if responses is not None else default_period1(), now=now)

    def fetch(self, out=None, previous=None, responses=None, now=None, **kwargs):
        net = FakeNet(responses=responses if responses is not None else self.net.responses, now=now or self.net.now)
        report = fetch.run_fetch(registry=self.registry, out_dir=out or self.out, previous_dir=previous,
                                 state_dir=kwargs.pop("state_dir", self.state_dir), now=now or net.now,
                                 fetcher=kwargs.pop("fetcher", net.fetcher), sleep=net.sleep, clock=net.clock, **kwargs)
        self.last_net = net
        return report

    def section(self, name, out=None):
        return common.read_json(os.path.join(out or self.out, "sources", name + ".json"))


# --- tests ------------------------------------------------------------------------------------

class RegistryAndBoundaryTest(unittest.TestCase):
    def test_registry_lists_five_sources_on_three_tracks(self):
        reg = registry.load_registry(REGISTRY_PATH)
        self.assertEqual(reg["schema"], "harness.taste.supply.sources/v1")
        by_id = {s["id"]: s for s in reg["sources"]}
        self.assertEqual(sorted(by_id), ["awwwards", "npm-downloads", "npm-search", "producthunt-feed", "wordpress-themes"])
        self.assertEqual(by_id["npm-search"]["kind"], "npm_search")
        self.assertEqual(by_id["npm-search"]["track"], "supply")
        self.assertEqual(by_id["npm-downloads"]["track"], "downloads")
        self.assertEqual(by_id["wordpress-themes"]["track"], "supply")
        self.assertEqual(by_id["producthunt-feed"]["track"], "new_products")
        self.assertEqual(by_id["awwwards"]["authorization_scope"], "not_allowed")
        self.assertEqual(by_id["awwwards"]["automated_fetch"], "not_allowed")
        self.assertFalse(by_id["awwwards"]["enabled"])
        self.assertEqual(by_id["awwwards"]["rate_limit"]["max_requests"], 0)
        for sid in ("npm-search", "npm-downloads", "wordpress-themes", "producthunt-feed"):
            src = by_id[sid]
            self.assertTrue(src["enabled"])
            self.assertEqual(src["authorization_scope"], "public_no_auth")
            self.assertEqual(src["automated_fetch"], "allowed")
            self.assertEqual(src["query"]["method"], "GET")
            self.assertTrue(src["terms"]["read_only"])
            for field in ("cache_freshness", "rate_limit", "can_establish", "cannot_establish"):
                self.assertIn(field, src)
            self.assertEqual(src["budget"]["max_tokens"], 0)
            self.assertEqual(src["budget"]["max_cost_usd"], 0.0)
            self.assertEqual(src["budget"]["max_human_minutes"], 0)
            self.assertTrue(src["can_establish"] and src["cannot_establish"])
            self.assertGreaterEqual(src["rate_limit"]["min_interval_seconds"], 1.0)

    def test_registry_refuses_a_not_allowed_source_that_is_enabled(self):
        reg = registry.load_registry(REGISTRY_PATH)
        bad = copy.deepcopy(reg)
        for s in bad["sources"]:
            if s["id"] == "awwwards":
                s["enabled"] = True
        with self.assertRaises(common.SupplyError) as caught:
            registry.validate_registry(bad)
        self.assertEqual(caught.exception.code, "not_allowed_enabled")
        # a curated_only source enabled is also refused
        bad2 = copy.deepcopy(reg)
        for s in bad2["sources"]:
            if s["id"] == "awwwards":
                s["authorization_scope"] = "curated_only"
                s["terms"]["access"] = "curated_only"
                s["automated_fetch"] = "allowed"
                s["enabled"] = True
        with self.assertRaises(common.SupplyError) as caught:
            registry.validate_registry(bad2)
        self.assertEqual(caught.exception.code, "not_allowed_enabled")
        load_fetchable = [s for s in reg["sources"] if registry.is_fetchable(s)]
        self.assertNotIn("awwwards", [s["id"] for s in load_fetchable])

    def test_registry_rejects_non_get_and_nonzero_model_budget(self):
        reg = registry.load_registry(REGISTRY_PATH)
        bad = copy.deepcopy(reg)
        bad["sources"][0]["query"]["method"] = "POST"
        with self.assertRaises(common.SupplyError) as caught:
            registry.validate_registry(bad)
        self.assertEqual(caught.exception.code, "invalid_registry")
        bad2 = copy.deepcopy(reg)
        bad2["sources"][0]["budget"]["max_tokens"] = 10
        with self.assertRaises(common.SupplyError) as caught:
            registry.validate_registry(bad2)
        self.assertEqual(caught.exception.code, "invalid_registry")
        bad3 = copy.deepcopy(reg)
        bad3["sources"][1]["budget"]["max_cost_usd"] = 0.01
        with self.assertRaises(common.SupplyError) as caught:
            registry.validate_registry(bad3)
        self.assertEqual(caught.exception.code, "invalid_registry")

    def test_awwwards_is_never_requested_and_guarded_fetcher_refuses_its_url(self):
        h = Harness(self)
        report = h.fetch()
        urls = [r["url"] for r in h.last_net.requests]
        self.assertFalse(any("awwwards" in u for u in urls), urls)
        self.assertEqual([n["id"] for n in report["not_fetched"]], ["awwwards"])
        self.assertIn("never fetched", report["not_fetched"][0]["reason"])
        sec = h.section("awwwards")
        self.assertEqual(sec["status"], "not_fetched")
        self.assertEqual(sec["rows"], [])
        # the guarded fetcher itself refuses any URL outside the fetch plan
        guarded = fetch.GuardedFetcher(lambda u: {"status": 200}, allowed_urls=fetch._UrlMatcher(h.registry))
        with self.assertRaises(common.SupplyError) as caught:
            guarded("https://www.awwwards.com/")
        self.assertEqual(caught.exception.code, "source_not_allowed")
        self.assertEqual(guarded.calls, [])


class SupplyTrackTest(unittest.TestCase):
    def test_search_total_vs_verified_sample_and_coverage(self):
        h = Harness(self)
        report = h.fetch()
        npm = h.section("npm-search")
        self.assertEqual(npm["primary"]["term"], "glassmorphism")
        self.assertEqual(npm["primary"]["search_total"], 1444)
        self.assertEqual(npm["primary"]["verified_sample_count"], 5)
        self.assertEqual(npm["primary"]["pages_fetched"], 1)
        self.assertEqual(npm["primary"]["pages_available"], 58)  # ceil(1444 / 25)
        self.assertAlmostEqual(npm["primary"]["coverage"], round(5 / 1444, 6))
        self.assertNotEqual(npm["primary"]["coverage"], 1.0)
        self.assertIn("never present the sample as the population", npm["rule"])
        # alias probes are separate totals, never added to the primary total
        probes = {p["term"]: p for p in npm["alias_probes"]}
        self.assertEqual(probes["glass-ui"]["search_total"], 230000)
        self.assertEqual(probes["liquid-glass"]["search_total"], 6000)
        self.assertIn("never added", probes["glass-ui"]["note"])
        # WordPress: search_total per term, verified sample is the union deduped by slug
        wp = h.section("wordpress-themes")
        terms = {t["term"]: t for t in wp["terms"]}
        self.assertEqual(terms["glassmorphism"]["search_total"], 6)
        self.assertEqual(terms["glassmorphism"]["verified_sample_count"], 2)
        self.assertEqual(terms["glass"]["search_total"], 43)
        self.assertEqual(terms["glass"]["coverage"], round(5 / 43, 6))
        # scp-glassmorphism-restaurant appears in both terms -> counted once
        self.assertEqual(wp["verified_sample_count"], 6)
        self.assertEqual(sorted(r["slug"] for r in wp["verified_sample"]),
                         ["dopee", "optical-glasses", "scp-glassmorphism-restaurant", "seaglass", "shopient", "shopiva"])
        self.assertEqual(report["counts"]["supply"]["npm_search_total"], 1444)
        self.assertEqual(report["counts"]["supply"]["npm_verified_sample"], 5)

    def test_dedupe_by_package_slug_and_feed_id(self):
        p1 = default_period1()
        # duplicate package name, duplicate slug in both WP terms, duplicate feed entry id
        obj = npm_obj("glass-ui-kit", "1.2.0")
        p1["npm:primary"] = (200, npm_body([obj, copy.deepcopy(obj), npm_obj("other-glass", "1.0.0")], total=10))
        dup_wp = wp_body([wp_theme("dopee"), wp_theme("dopee"), wp_theme("seaglass")], results=3)
        p1["wp:glassmorphism"] = (200, dup_wp)
        p1["wp:glass"] = (200, dup_wp)
        p1["ph"] = (200, ph_body([ph_entry("tag:Post/1", "GlassFlow", "<p>glassmorphism</p>"),
                                  ph_entry("tag:Post/1", "GlassFlow", "<p>glassmorphism</p>"),
                                  ph_entry("tag:Post/2", "Plain", "<p>app</p>")]))
        h = Harness(self, responses=p1)
        h.fetch()
        npm = h.section("npm-search")
        self.assertEqual([r["name"] for r in npm["verified_sample"]], ["glass-ui-kit", "other-glass"])
        self.assertEqual(npm["primary"]["deduped_out"], 1)
        wp = h.section("wordpress-themes")
        self.assertEqual([r["slug"] for r in wp["verified_sample"]], ["dopee", "seaglass"])
        self.assertEqual(wp["verified_sample_count"], 2)
        self.assertEqual(wp["terms"][0]["deduped_out"], 1)
        ph = h.section("producthunt-feed")
        self.assertEqual([r["id"] for r in ph["verified_sample"]], ["tag:Post/1", "tag:Post/2"])
        self.assertEqual(ph["deduped_out"], 1)
        self.assertEqual(ph["entries_in_window"], 3)

    def test_relevance_spot_check_candidate_ambiguous_and_other_style(self):
        styles = taste.load_styles()
        hit = analysis.relevance_for_text("tailwind-glassmorphism Glassmorphism utilities for TailwindCSS", styles)
        self.assertEqual(hit["relevance"], "candidate_style_sample")
        self.assertTrue(hit["candidate_style_sample"])
        # bare "glass" alone is ambiguous -> needs_review, never a candidate
        amb = analysis.relevance_for_text("Optical Glasses Theme for eyewear stores", styles)
        self.assertEqual(amb["relevance"], "needs_review")
        self.assertTrue(amb["needs_review"])
        self.assertFalse(amb["candidate_style_sample"])
        self.assertEqual(amb["rule"], "ambiguous_bare_glass_without_alias")
        amb2 = analysis.relevance_for_text("SKT Glass interior and renovation glaziers", styles)
        self.assertEqual(amb2["relevance"], "needs_review")
        # liquid glass is a separate style id, never folded into glassmorphism
        lg = analysis.relevance_for_text("Liquid Glass for React Native", styles)
        self.assertFalse(lg["candidate_style_sample"])
        self.assertEqual(lg["relevance"], "other_style_candidate")
        self.assertIn("liquid-glass", lg["matched_styles"])
        none = analysis.relevance_for_text("A note taking app", styles)
        self.assertEqual(none["relevance"], "none")
        # wires into the snapshot: summary counts add up to the verified sample
        h = Harness(self)
        h.fetch()
        npm = h.section("npm-search")
        self.assertEqual(sum(npm["relevance_summary"].values()), len(npm["verified_sample"]))
        # glassmorphism, glass-ui-kit, frosted-cards, glass-widgets are candidates; plain-buttons none
        self.assertEqual(npm["relevance_summary"]["candidate_style_sample"], 4)
        self.assertEqual(npm["relevance_summary"]["none"], 1)
        wp = h.section("wordpress-themes")
        self.assertEqual(sum(wp["relevance_summary"].values()), len(wp["verified_sample"]))
        self.assertEqual(wp["relevance_summary"]["candidate_style_sample"], 2)  # scp-..., dopee
        self.assertEqual(wp["relevance_summary"]["needs_review"], 1)  # optical-glasses -> bare "glasses"
        self.assertEqual(wp["relevance_summary"]["none"], 3)  # seaglass, shopient, shopiva

    def test_template_copy_detection_counts_independent_works_vs_copies(self):
        # npm: two packages sharing one repository URL -> one template family; independent count
        rows = [
            {"id": "a", "name": "alpha", "repository": "git+https://github.com/acme/shared-ui.git", "_copy_text": "Widgets"},
            {"id": "b", "name": "beta", "repository": "https://github.com/acme/shared-ui", "_copy_text": "Other widgets"},
            {"id": "c", "name": "gamma", "repository": "git+https://github.com/acme/gamma.git", "_copy_text": "Unique thing"},
            {"id": "d", "name": "delta", "repository": None, "_copy_text": "A very long shared description text reused across renamed packages"},
            {"id": "e", "name": "epsilon", "repository": None, "_copy_text": "A very long shared description text reused across renamed packages"},
        ]
        res = analysis.detect_copies(rows, "npm")
        self.assertEqual(res["independent_works"], 1)  # gamma
        self.assertEqual(res["template_copies"], 4)  # a,b family + d,e family
        self.assertIn(["a", "b"], res["groups"])
        self.assertIn(["d", "e"], res["groups"])
        self.assertEqual(res["independent_works"] + res["template_copies"], len(rows))
        # WordPress: same author + same description skeleton with renamed slug -> copies
        wp_rows = [
            {"id": "shopient", "slug": "shopient", "name": "Shopient", "author": "sellerthemes",
             "_copy_text": "Shopient is a WooCommerce multipurpose WordPress theme designed for shopping online stores with many blocks."},
            {"id": "shopiva", "slug": "shopiva", "name": "Shopiva", "author": "sellerthemes",
             "_copy_text": "Shopiva is a WooCommerce multipurpose WordPress theme designed for shopping online stores with more blocks."},
            {"id": "unique", "slug": "unique", "name": "Unique", "author": "other",
             "_copy_text": "A completely different theme for photographers with galleries and portfolios."},
        ]
        res2 = analysis.detect_copies(wp_rows, "wordpress")
        self.assertEqual(res2["independent_works"], 1)
        self.assertEqual(res2["template_copies"], 2)
        self.assertEqual(res2["groups"], [["shopient", "shopiva"]])
        # wired into the snapshot
        h = Harness(self)
        h.fetch()
        wp = h.section("wordpress-themes")
        self.assertEqual(wp["template_copies"]["template_copies"], 2)
        self.assertEqual(wp["template_copies"]["independent_works"], 4)


class DownloadsTrackTest(unittest.TestCase):
    def test_sum_downloads_refuses_overlapping_windows_and_never_adds_them(self):
        rows = [
            {"package": "glassmorphism", "downloads": 12, "start": "2026-12-17", "end": "2026-12-23"},
            {"package": "glassmorphism", "downloads": 15, "start": "2026-12-22", "end": "2026-12-28"},
        ]
        with self.assertRaises(common.SupplyError) as caught:
            tables.sum_downloads(rows)
        self.assertEqual(caught.exception.code, "overlapping_window")
        # sharing only an endpoint day is still an overlap
        with self.assertRaises(common.SupplyError) as caught:
            tables.sum_downloads([
                {"package": "x", "downloads": 1, "start": "2026-12-17", "end": "2026-12-23"},
                {"package": "x", "downloads": 1, "start": "2026-12-23", "end": "2026-12-29"},
            ])
        self.assertEqual(caught.exception.code, "overlapping_window")
        # identical windows also refused (never 12 + 12)
        with self.assertRaises(common.SupplyError) as caught:
            tables.sum_downloads([rows[0], rows[0]])
        self.assertEqual(caught.exception.code, "overlapping_window")
        # disjoint windows of one package sum normally
        good = tables.sum_downloads([
            {"package": "x", "downloads": 10, "start": "2026-12-03", "end": "2026-12-09"},
            {"package": "x", "downloads": 20, "start": "2026-12-10", "end": "2026-12-16"},
        ])
        self.assertEqual(good["downloads"], 30)
        self.assertEqual(good["windows"], 2)
        self.assertEqual(good["covered_days"], 14)
        # different packages are never summed together
        with self.assertRaises(common.SupplyError) as caught:
            tables.sum_downloads([
                {"package": "a", "downloads": 1, "start": "2026-12-17", "end": "2026-12-23"},
                {"package": "b", "downloads": 1, "start": "2026-12-17", "end": "2026-12-23"},
            ])
        self.assertEqual(caught.exception.code, "mixed_packages")
        # empty sample is unknown, never 0
        with self.assertRaises(common.SupplyError) as caught:
            tables.sum_downloads([])
        self.assertEqual(caught.exception.code, "empty_sample")
        with self.assertRaises(common.SupplyError) as caught:
            tables.sum_downloads([{"package": "a", "downloads": -1, "start": "2026-12-17", "end": "2026-12-23"}])
        self.assertEqual(caught.exception.code, "invalid_downloads")

    def test_downloads_rows_carry_window_and_cap_and_never_mix_wordpress(self):
        h = Harness(self)
        report = h.fetch()
        dl = h.section("npm-downloads")
        self.assertEqual(dl["status"], "ok")
        self.assertEqual(dl["cap_packages"], 20)
        self.assertEqual(dl["requested"], 5)
        self.assertEqual(dl["skipped_due_to_cap"], 0)
        self.assertEqual([r["package"] for r in dl["rows"]],
                         ["glassmorphism", "glass-ui-kit", "frosted-cards", "glass-widgets", "plain-buttons"])
        for r in dl["rows"]:
            self.assertEqual(r["start"], "2026-12-17")
            self.assertEqual(r["end"], "2026-12-23")
            self.assertEqual(r["window"], "2026-12-17..2026-12-23")
            self.assertIn("not a use", r["meaning"])
        self.assertEqual({r["package"]: r["downloads"] for r in dl["rows"]},
                         {"glassmorphism": 12, "glass-ui-kit": 30, "frosted-cards": 45, "glass-widgets": 7, "plain-buttons": 2})
        # no total across packages exists in the section
        self.assertNotIn("total_downloads", dl)
        self.assertEqual(dl["per_package_sums"]["glassmorphism"]["downloads"], 12)
        # table: downloads track is separate from supply, WordPress cumulative kept apart
        table = common.read_json(os.path.join(h.out, "table.json"))
        self.assertEqual(list(table["tracks"]), ["downloads", "new_products", "supply"])
        wp_part = table["tracks"]["downloads"]["wordpress_reported"]
        self.assertTrue(wp_part["not_added_to_npm_window_downloads"])
        self.assertEqual(wp_part["series"], "wordpress_reported_cumulative_or_current")
        self.assertEqual({r["slug"]: r["downloaded"] for r in wp_part["rows"]}["dopee"], 100)
        self.assertNotIn("downloads_npm", table["tracks"]["downloads"])
        # the wordpress cumulative helper refuses rows that look like window rows
        with self.assertRaises(common.SupplyError) as caught:
            tables.wordpress_cumulative_separate([{"slug": "x", "downloaded": 1, "start": "2026-12-17", "end": "2026-12-23"}])
        self.assertEqual(caught.exception.code, "mixed_windows")
        # cap: with 25 npm rows only 20 download requests are made and the skip is recorded
        p1 = default_period1()
        objs = [npm_obj("pkg-%02d" % i, description="glassmorphism kit %d" % i) for i in range(25)]
        p1["npm:primary"] = (200, npm_body(objs, total=500))
        for i in range(25):
            p1["dl:pkg-%02d" % i] = (200, dl_body("pkg-%02d" % i, i))
        h2 = Harness(self, responses=p1)
        h2.fetch()
        dl2 = h2.section("npm-downloads")
        self.assertEqual(dl2["requested"], 20)
        self.assertEqual(dl2["skipped_due_to_cap"], 5)
        self.assertEqual(len(dl2["rows"]), 20)
        self.assertEqual(len([r for r in h2.last_net.requests if r["key"].startswith("dl:")]), 20)
        self.assertEqual(report["counts"]["downloads"]["npm_requested"], 5)


class NewProductsTrackTest(unittest.TestCase):
    def test_feed_candidates_appearance_is_not_adoption_and_feed_window_note(self):
        h = Harness(self)
        h.fetch()
        ph = h.section("producthunt-feed")
        self.assertEqual(ph["status"], "ok")
        self.assertEqual(ph["entries_in_window"], 3)
        self.assertEqual(ph["verified_sample_count"], 3)
        self.assertEqual(ph["candidate_count"], 1)
        self.assertEqual(ph["candidates"], ["tag:www.producthunt.com,2005:Post/1"])
        by_id = {r["id"]: r for r in ph["verified_sample"]}
        cand = by_id["tag:www.producthunt.com,2005:Post/1"]
        self.assertTrue(cand["candidate_style_sample"])
        self.assertEqual(cand["relevant"]["relevance"], "candidate_style_sample")
        self.assertEqual(cand["slug"], "glassflow")
        self.assertEqual(cand["published"], "2026-12-20T00:00:00Z")
        self.assertEqual(cand["updated"], "2026-12-24T00:00:00Z")
        self.assertIn("sha256", cand["content_digest"])
        # 产品出现不代表采用某风格: EVEN a keyword candidate's confirmed_adoption stays unknown
        for row in ph["verified_sample"]:
            self.assertIn("unknown", row["confirmed_adoption"])
            self.assertIn("does_not_mean_adoption", row["confirmed_adoption"]["unknown"])
        self.assertEqual(ph["confirmed_adoption"], "unknown")
        # bare "glass" (drinking glasses / eyewear) is needs_review, not a candidate
        amb = by_id["tag:www.producthunt.com,2005:Post/3"]
        self.assertFalse(amb["candidate_style_sample"])
        self.assertEqual(amb["relevant"]["relevance"], "needs_review")
        # the feed window note records the feed miss
        self.assertIn("rolling window", ph["feed_window_note"])
        self.assertIn("feed miss", ph["feed_window_note"])
        self.assertIn("exited_from_feed", ph["feed_window_note"])
        # raw is sanitized to id/title/link/date only (no content html, no author)
        raw = common.read_json(os.path.join(h.out, "raw", "producthunt-feed.json"))
        for entry in raw["payload"]["entries"]:
            self.assertEqual(sorted(entry), ["id", "link", "published", "title", "updated"])

    def test_period2_exited_from_feed_is_not_deleted_and_metadata_touch_is_not_update(self):
        h = Harness(self)
        a, b, c = SNAP_DIR_A(self), SNAP_DIR_B(self), SNAP_DIR_C(self)
        h.fetch(out=a, responses=default_period1(), now=NOW1)
        h.fetch(out=b, previous=a, responses=default_period2(), now=NOW2)
        ch = common.read_json(os.path.join(b, "changes.json"))
        ph = ch["changes"]["producthunt_feed"]["changes"]
        facts = lambda items: sorted(x["id"].rsplit("/", 1)[-1] for x in items)
        self.assertEqual(facts(ph["new"]), ["4"])
        self.assertEqual(facts(ph["updated"]), ["1"])
        self.assertEqual(facts(ph["unchanged"]), ["2"])
        self.assertEqual(facts(ph["exited"]), ["3"])
        self.assertIn("exited_from_feed", ph["exited"][0]["reason"])
        self.assertIn("not deleted", ph["exited"][0]["reason"])
        self.assertEqual(ph["metadata_touched"], [])
        # period-2 candidates: GlassFlow (updated content) + Liquid Canvas (new)
        ph2 = common.read_json(os.path.join(b, "sources", "producthunt-feed.json"))
        self.assertEqual(sorted(ph2["candidates"]), ["tag:www.producthunt.com,2005:Post/1", "tag:www.producthunt.com,2005:Post/4"])
        # metadata_touched: an entry whose Atom `updated` moved while content stayed identical
        p2 = default_period2()
        p2["ph"] = (200, ph_body([
            ph_entry("tag:www.producthunt.com,2005:Post/1", "GlassFlow", "<p>A dashboard with glassmorphism panels and frosted glass cards</p>", updated="2026-12-24T03:00:00Z"),
            ph_entry("tag:www.producthunt.com,2005:Post/2", "PlainNotes", "<p>A notes app</p>", updated="2026-12-24T03:00:00Z"),
            ph_entry("tag:www.producthunt.com,2005:Post/3", "GlassShop", "<p>A store for drinking glasses and eyewear</p>"),
        ], updated="2026-12-24T06:00:00-08:00"))
        h.fetch(out=c, previous=a, responses=p2, now=NOW2)
        ch2 = common.read_json(os.path.join(c, "changes.json"))
        phc = ch2["changes"]["producthunt_feed"]["changes"]
        self.assertEqual(phc["updated"], [])
        self.assertEqual(len(phc["unchanged"]), 3)
        self.assertEqual(sorted(m["id"].rsplit("/", 1)[-1] for m in phc["metadata_touched"]), ["1", "2"])
        self.assertEqual(ch2["summary"]["producthunt_feed"]["updated"], 0)
        self.assertEqual(ch2["summary"]["producthunt_feed"]["metadata_touched"], 2)


def SNAP_DIR_A(tc):
    path = os.path.join(tempfile.mkdtemp(prefix="taste-t04-a-"), "snap")
    tc.addCleanup(shutil.rmtree, os.path.dirname(path), True)
    return path


def SNAP_DIR_B(tc):
    path = os.path.join(tempfile.mkdtemp(prefix="taste-t04-b-"), "snap")
    tc.addCleanup(shutil.rmtree, os.path.dirname(path), True)
    return path


def SNAP_DIR_C(tc):
    path = os.path.join(tempfile.mkdtemp(prefix="taste-t04-c-"), "snap")
    tc.addCleanup(shutil.rmtree, os.path.dirname(path), True)
    return path


class ChangeTableTest(unittest.TestCase):
    def test_two_period_changes_new_updated_unchanged_exited(self):
        h = Harness(self)
        a, b = SNAP_DIR_A(self), SNAP_DIR_B(self)
        h.fetch(out=a, responses=default_period1(), now=NOW1)
        h.fetch(out=b, previous=a, responses=default_period2(), now=NOW2)
        ch = common.read_json(os.path.join(b, "changes.json"))
        self.assertEqual(ch["schema"], "harness.taste.supply.changes/v1")
        npm = ch["changes"]["npm_search"]["changes"]
        facts = lambda items: sorted(x["id"] for x in items)
        self.assertEqual(facts(npm["new"]), ["glass-plus"])
        self.assertEqual(facts(npm["updated"]), ["glass-ui-kit"])
        self.assertEqual(facts(npm["unchanged"]), ["frosted-cards", "glassmorphism", "plain-buttons"])
        self.assertEqual(facts(npm["exited"]), ["glass-widgets"])
        self.assertEqual(npm["exited"][0]["reason"], "absent_or_beyond_page_limit")
        # updated carries before/after fingerprint (version, date)
        upd = npm["updated"][0]
        self.assertEqual(upd["before"], ["1.2.0", "2026-12-01T00:00:00.000Z"])
        self.assertEqual(upd["after"], ["1.3.0", "2026-12-24T00:00:00.000Z"])
        wp = ch["changes"]["wordpress_themes"]["changes"]
        self.assertEqual(facts(wp["new"]), ["clear-glass"])
        self.assertEqual(facts(wp["updated"]), ["scp-glassmorphism-restaurant"])
        self.assertEqual(facts(wp["unchanged"]), ["dopee", "seaglass", "shopient", "shopiva"])
        self.assertEqual(facts(wp["exited"]), ["optical-glasses"])
        self.assertEqual(ch["summary"]["npm_search"], {"new": 1, "updated": 1, "unchanged": 3, "exited": 1})
        self.assertEqual(ch["summary"]["wordpress_themes"], {"new": 1, "updated": 1, "unchanged": 4, "exited": 1})
        self.assertEqual(ch["summary"]["producthunt_feed"], {"new": 1, "updated": 1, "unchanged": 1, "exited": 1, "metadata_touched": 0})
        # search totals and coverage per period are reported
        self.assertEqual(ch["changes"]["npm_search"]["old_search_total"], 1444)
        self.assertEqual(ch["changes"]["npm_search"]["new_search_total"], 1500)
        self.assertEqual(ch["changes"]["npm_search"]["old_coverage"], round(5 / 1444, 6))
        self.assertEqual(ch["changes"]["wordpress_themes"]["old_search_total"], {"glassmorphism": 6, "glass": 43})
        self.assertEqual(ch["changes"]["wordpress_themes"]["new_search_total"], {"glassmorphism": 7, "glass": 46})
        # markdown two-period table exists and names the sections and rules
        md = open(os.path.join(b, "changes.md"), encoding="utf-8").read()
        for needle in ("两期变化表", "供给轨 · npm-search", "供给轨 · wordpress-themes", "新产品样本轨", "下载轨",
                       "exited_from_feed", "feed_window_note", "重叠不相加"):
            self.assertIn(needle, md)
        # downloads of the two periods are listed but never summed together
        self.assertIn("never summed together", ch["changes"]["downloads_npm"]["note"])
        self.assertNotIn("total", ch["changes"]["downloads_npm"])

    def test_change_classify_is_deterministic(self):
        old = [{"id": "b", "version": "1"}, {"id": "a", "version": "1"}, {"id": "c", "version": "1"}]
        new = [{"id": "c", "version": "2"}, {"id": "a", "version": "1"}, {"id": "d", "version": "1"}]
        res = tables.change_classify(old, new, fingerprint=lambda r: (r.get("version"), None))
        self.assertEqual([x["id"] for x in res["new"]], ["d"])
        self.assertEqual([x["id"] for x in res["updated"]], ["c"])
        self.assertEqual([x["id"] for x in res["unchanged"]], ["a"])
        self.assertEqual([x["id"] for x in res["exited"]], ["b"])
        self.assertEqual(res["exited"][0]["reason"], "absent_or_beyond_page_limit")
        again = tables.change_classify(old, new, fingerprint=lambda r: (r.get("version"), None))
        self.assertEqual(res, again)


class DegradationTest(unittest.TestCase):
    def test_disabled_source_is_skipped_other_sources_continue(self):
        reg = registry.load_registry(REGISTRY_PATH)
        reg2 = copy.deepcopy(reg)
        for s in reg2["sources"]:
            if s["id"] == "wordpress-themes":
                s["enabled"] = False
        h = Harness(self, registry_doc=reg2)
        report = h.fetch()
        keys = sorted(r["key"] for r in h.last_net.requests)
        self.assertNotIn("wp:glassmorphism", keys)
        self.assertNotIn("wp:glass", keys)
        self.assertIn("npm:primary", keys)
        self.assertIn("ph", keys)
        self.assertEqual(h.section("wordpress-themes")["status"], "skipped_disabled")
        self.assertTrue(h.section("wordpress-themes")["stale"])
        self.assertEqual(h.section("npm-search")["status"], "ok")
        self.assertIn({"source": "wordpress-themes", "reason": "registry_disabled"}, report["degraded"])
        self.assertEqual(report["counts"]["supply"]["npm_search_total"], 1444)
        self.assertEqual(report["counts"]["supply"]["wordpress_verified_sample"], {"unknown": "registry_disabled"})

    def test_disable_flag_skips_a_source_for_one_run(self):
        h = Harness(self)
        report = h.fetch(disable={"npm-search"})
        keys = sorted(r["key"] for r in h.last_net.requests)
        self.assertFalse(any(k.startswith("npm:") for k in keys))
        self.assertFalse(any(k.startswith("dl:") for k in keys))  # downloads have no npm sample to follow
        self.assertIn("ph", keys)
        self.assertIn({"source": "npm-search", "reason": "disabled_by_flag"}, report["degraded"])
        self.assertEqual(h.section("npm-downloads")["status"], "skipped_no_sample")

    def _with_override(self, key, spec, when=None):
        p1 = default_period1()
        p1[key] = spec
        return p1

    def test_403_disables_source_reports_it_and_other_sources_continue(self):
        p1 = default_period1()
        p1["wp:glassmorphism"] = (403, b'{"error":"forbidden"}')
        h = Harness(self, responses=p1)
        report = h.fetch()
        wp = h.section("wordpress-themes")
        self.assertEqual(wp["status"], "403")
        self.assertTrue(wp["stale"])
        self.assertIn("forbidden_403", wp["stale_reason"])
        terms = {t["term"]: t for t in wp["terms"]}
        self.assertEqual(terms["glassmorphism"]["outcome"], "403")
        # after a 403 the source is disabled: no further request is sent to it in this run
        self.assertEqual(terms["glass"]["outcome"], "skipped_disabled")
        self.assertIn("wordpress-themes", report["disabled_403"])
        self.assertIn("wordpress-themes", [d["source"] for d in report["degraded"]])
        # no retry of a 403, and no further request to the disabled source in this run
        self.assertEqual(len([r for r in h.last_net.requests if r["key"] in ("wp:glassmorphism", "wp:glass")]), 1)
        # other sources still ok
        self.assertEqual(h.section("npm-search")["status"], "ok")
        self.assertEqual(h.section("producthunt-feed")["status"], "ok")
        # persisted: the next run skips the source with zero requests
        cursor = common.read_json(os.path.join(h.state_dir, "cursor.json"))
        self.assertFalse(cursor["sources"]["wordpress-themes"]["enabled"])
        self.assertEqual(cursor["sources"]["wordpress-themes"]["disabled_reason"], "403")
        b = SNAP_DIR_A(self)
        report2 = h.fetch(out=b, previous=h.out, responses=default_period2(), now=NOW2)
        self.assertEqual(len([r for r in h.last_net.requests if r["key"] in ("wp:glassmorphism", "wp:glass")]), 0)
        self.assertEqual(h.section("wordpress-themes", out=b)["status"], "skipped_disabled")
        # the previous rows were carried over (stale), not zeroed
        expected_old = common.read_json(os.path.join(h.out, "sources", "wordpress-themes.json"))["verified_sample"]
        kept = h.section("wordpress-themes", out=b)["verified_sample"]
        self.assertEqual(len(kept), len(expected_old))
        self.assertTrue(all(r.get("carried_from_previous") for r in kept))
        self.assertIn("wordpress-themes", [d["source"] for d in report2["degraded"]])

    def test_429_backs_off_by_retry_after_and_retries(self):
        p1 = default_period1()
        state = {"n": 0}

        def flaky(url, count):
            state["n"] = count
            if count == 1:
                return (429, b"slow down", {"retry-after": "2"})
            return (200, default_period1()["ph"][1])

        p1["ph"] = flaky
        h = Harness(self, responses=p1)
        h.fetch()
        ph = h.section("producthunt-feed")
        self.assertEqual(ph["status"], "ok")
        self.assertEqual(state["n"], 2)
        self.assertIn(2.0, h.last_net.sleeps)
        ledger = fetch.read_ledger(h.out)
        ph_rows = [r for r in ledger if r["source"] == "producthunt-feed"]
        self.assertEqual([r["outcome"] for r in ph_rows], ["429", "ok"])
        self.assertEqual(ph_rows[0]["retry_after_s"], 2.0)
        self.assertEqual(ph_rows[0]["backoff_sleep_s"], 2.0)

    def test_persistent_429_keeps_old_rows_stale_never_zero(self):
        a, b = SNAP_DIR_A(self), SNAP_DIR_B(self)
        h = Harness(self)
        h.fetch(out=a, responses=default_period1(), now=NOW1)
        p2 = default_period2()
        p2["npm:primary"] = (429, b"slow down", {"retry-after": "1"})
        h.fetch(out=b, previous=a, responses=p2, now=NOW2)
        sec = h.section("npm-search", out=b)
        self.assertEqual(sec["status"], "429")
        self.assertTrue(sec["stale"])
        self.assertTrue(sec["carried_from_previous"])
        self.assertEqual(sec["primary"]["search_total"], 1444)  # old value kept, not zero
        self.assertEqual(len(sec["verified_sample"]), 5)
        self.assertTrue(all(r.get("carried_from_previous") for r in sec["verified_sample"]))
        # budget: 1 + 2 retries = 3 http attempts for the primary request + 2 alias probes not reached? they are
        ledger = fetch.read_ledger(b)
        npm_rows = [r for r in ledger if r["source"] == "npm-search" and r["attempt"] > 0]
        self.assertEqual(len([r for r in npm_rows if r["outcome"] == "429"]), 3)  # 1 + max_retries(2)
        # downloads follow the carried sample; they are fresh requests, ok
        self.assertEqual(h.section("npm-downloads", out=b)["status"], "ok")

    def test_empty_202_keeps_old_rows_stale_never_zero(self):
        a, b = SNAP_DIR_A(self), SNAP_DIR_B(self)
        h = Harness(self)
        h.fetch(out=a, responses=default_period1(), now=NOW1)
        p2 = default_period2()
        p2["ph"] = (202, b"")
        p2["npm:primary"] = (200, b"")
        h.fetch(out=b, previous=a, responses=p2, now=NOW2)
        ph = h.section("producthunt-feed", out=b)
        self.assertEqual(ph["status"], "empty_202")
        self.assertTrue(ph["stale"])
        self.assertEqual(len(ph["verified_sample"]), 3)  # old rows kept
        self.assertTrue(all(r.get("carried_from_previous") for r in ph["verified_sample"]))
        npm = h.section("npm-search", out=b)
        self.assertEqual(npm["status"], "empty_202")
        self.assertEqual(npm["primary"]["search_total"], 1444)
        self.assertFalse(any(r.get("downloads") == 0 or r.get("candidates") == 0 for r in [ph]))

    def test_first_ever_failure_is_explicit_unknown_not_zero(self):
        p1 = default_period1()
        p1["wp:glassmorphism"] = (200, b"")
        p1["ph"] = (503, b"")
        h = Harness(self, responses=p1)
        h.fetch()
        wp = h.section("wordpress-themes")
        terms = {t["term"]: t for t in wp["terms"]}
        self.assertEqual(terms["glassmorphism"]["outcome"], "empty_202")
        self.assertEqual(terms["glass"]["outcome"], "ok")
        self.assertTrue(wp["partial_failure"])
        self.assertTrue(wp["stale"])
        self.assertEqual(wp["verified_sample_count"], 5)  # only the glass term rows, deduped
        ph = h.section("producthunt-feed")
        self.assertEqual(ph["status"], "error")
        self.assertIn("unknown", ph["entries_in_window"])
        self.assertIn("unknown", ph["candidate_count"])
        self.assertEqual(ph["verified_sample"], [])

    def test_structure_drift_keeps_old_rows_stale(self):
        a, b = SNAP_DIR_A(self), SNAP_DIR_B(self)
        h = Harness(self)
        h.fetch(out=a, responses=default_period1(), now=NOW1)
        p2 = default_period2()
        # npm: missing total -> drift; WP glass term: missing info.results -> drift;
        # PH: not xml -> drift. Drifted terms keep the previous rows, others stay fresh.
        p2["npm:primary"] = (200, json.dumps({"objects": []}).encode())
        p2["wp:glass"] = (200, json.dumps({"themes": []}).encode())
        p2["ph"] = (200, b"<html>not a feed</html>")
        h.fetch(out=b, previous=a, responses=p2, now=NOW2)
        npm = h.section("npm-search", out=b)
        self.assertEqual(npm["status"], "structure_drift")
        self.assertIn("total", npm["stale_reason"])
        self.assertEqual(npm["primary"]["search_total"], 1444)
        wp = h.section("wordpress-themes", out=b)
        self.assertTrue(wp["partial_failure"])
        terms = {t["term"]: t for t in wp["terms"]}
        self.assertEqual(terms["glass"]["outcome"], "structure_drift")
        self.assertIn("info", terms["glass"]["reason"])
        self.assertEqual(terms["glassmorphism"]["outcome"], "ok")
        self.assertEqual(wp["verified_sample_count"], 2)  # rows from the ok term
        ph = h.section("producthunt-feed", out=b)
        self.assertEqual(ph["status"], "structure_drift")
        self.assertEqual(ph["verified_sample_count"], 3)
        # drift on a first fetch (primary term) is unknown, never zero
        p_bad = default_period1()
        p_bad["npm:primary"] = (200, json.dumps({"objects": [{"package": {"name": "x"}}], "total": "many"}).encode())
        h2 = Harness(self, responses=p_bad)
        h2.fetch()
        n2 = h2.section("npm-search")
        self.assertEqual(n2["status"], "structure_drift")
        self.assertIn("unknown", n2["primary"]["search_total"])
        self.assertNotEqual(n2["primary"]["search_total"], 0)
        # all WordPress terms failing on a first fetch -> status empty_202, counts unknown
        p_wp = default_period1()
        p_wp["wp:glassmorphism"] = (200, b"")
        p_wp["wp:glass"] = (503, b"")
        h3 = Harness(self, responses=p_wp)
        h3.fetch()
        w3 = h3.section("wordpress-themes")
        self.assertEqual(w3["status"], "empty_202")
        self.assertIn("unknown", w3["search_total"])
        self.assertIn("unknown", w3["verified_sample_count"])
        self.assertEqual(w3["verified_sample"], [])

    def test_structure_drift_wordpress_ignored_search_is_caught_by_empty_themes(self):
        # the API ignores search=... when request[search] is absent and returns unrelated themes;
        # our parser validates info fields and refuses an empty page with results>0
        with self.assertRaises(common.SupplyError) as caught:
            providers.parse_wordpress_themes(wp_body([], results=9082), "glass", 100, 1)
        self.assertEqual(caught.exception.code, "structure_drift")


class LedgerAndPrivacyTest(unittest.TestCase):
    def test_ledger_zeros_for_tokens_cost_human_and_counts_requests(self):
        h = Harness(self)
        report = h.fetch()
        ledger = fetch.read_ledger(h.out)
        self.assertEqual(len(ledger), len(h.last_net.requests))
        self.assertEqual(report["budget"]["requests_used"], len(ledger))
        self.assertEqual(report["budget"]["tokens"], 0)
        self.assertEqual(report["budget"]["cost_usd"], 0.0)
        self.assertEqual(report["budget"]["human_minutes"], 0.0)
        self.assertEqual(report["budget"]["model_calls"], 0)
        for row in ledger:
            self.assertEqual(row["tokens"], 0)
            self.assertEqual(row["cost_usd"], 0.0)
            self.assertEqual(row["human_minutes"], 0.0)
            self.assertIn("schema", row)
            self.assertIn("http_status", row)
            self.assertIn("bytes", row)
        self.assertEqual(report["budget"]["bytes_used"], sum(r["bytes"] for r in ledger))
        self.assertEqual(report["budget"]["model_calls"], 0)
        # the CLI online path is the only one importing urllib
        src = open(os.path.join(SUPPLY_DIR, "supply.py"), encoding="utf-8").read()
        for needle in ("crontab", "launchctl", "LaunchAgents", "LaunchDaemons", "systemctl", "schtasks", "atexit"):
            self.assertNotIn(needle, src)
        replay_src = open(os.path.join(SUPPLY_DIR, "supply_lib", "replay.py"), encoding="utf-8").read()
        self.assertNotIn("urllib", replay_src)
        self.assertNotIn("fetch", [n for n in ("fetch",) if ("import fetch" in replay_src or "import urllib" in replay_src)])

    def test_private_data_scan_passes_and_no_email_in_raw_or_sanitized(self):
        h = Harness(self)
        h.fetch()
        # the fake npm payload carried publisher/maintainers e-mails and the PH entry an author
        hits = []
        for root, dirs, files in os.walk(h.out):
            for name in files:
                path = os.path.join(root, name)
                text = open(path, encoding="utf-8", errors="replace").read()
                self.assertNotIn("someone@example.org", text, path)
                if name.endswith(".json"):
                    hits.extend(taste.private_content_hits(json.loads(text), path="$"))
                elif name.endswith(".jsonl"):
                    for i, line in enumerate(text.splitlines()):
                        hits.extend(taste.private_content_hits(json.loads(line), path="$[%d]" % i))
        self.assertEqual(hits, [])
        npm = h.section("npm-search")
        for row in npm["verified_sample"]:
            self.assertNotIn("publisher", row)
            self.assertNotIn("maintainers", row)
            self.assertNotIn("keywords", row)
            self.assertEqual(sorted(row["links"]), ["homepage", "npm", "repository"])
        raw = common.read_json(os.path.join(h.out, "raw", "npm-search--primary.json"))
        for obj in raw["payload"]["objects"]:
            self.assertEqual(sorted(obj["package"]), ["date", "links", "name", "version"])
        # an e-mail inside a package description is redacted in the digest input and never stored
        p1 = default_period1()
        p1["npm:primary"] = (200, npm_body([npm_obj("mail-glass", description="glassmorphism kit, contact dev@example.org")], total=1))
        h2 = Harness(self, responses=p1)
        h2.fetch()
        for root, dirs, files in os.walk(h2.out):
            for name in files:
                self.assertNotIn("dev@example.org", open(os.path.join(root, name), encoding="utf-8", errors="replace").read())

    def test_fetch_is_deterministic_for_identical_inputs(self):
        h = Harness(self)
        a, b = SNAP_DIR_A(self), SNAP_DIR_B(self)
        r1 = h.fetch(out=a, responses=default_period1(), now=NOW1)
        r2 = h.fetch(out=b, responses=default_period1(), now=NOW1)
        self.assertEqual(r1["snapshot_digest"], r2["snapshot_digest"])
        self.assertEqual(r1["table_digest"], r2["table_digest"])
        self.assertEqual(open(os.path.join(a, "table.json")).read(), open(os.path.join(b, "table.json")).read())


class ReplayTest(unittest.TestCase):
    def test_offline_replay_makes_zero_fetcher_calls(self):
        original_fetch = fetch.urllib_fetcher
        original_history = fetch.urllib_fetcher

        def boom(*args, **kwargs):
            raise AssertionError("offline replay must not touch the network")

        fetch.urllib_fetcher = boom
        try:
            rep = replay.replay_snapshot(SNAP1)
        finally:
            fetch.urllib_fetcher = original_fetch
        self.assertEqual(rep["network_calls"], 0)
        self.assertEqual(rep["integrity"], [])
        self.assertTrue(all(rep["invariants"].values()))
        self.assertEqual(rep["tokens"], 0)
        self.assertEqual(rep["cost_usd"], 0.0)
        self.assertEqual(rep["human_minutes"], 0)
        again = replay.replay_snapshot(SNAP2, previous_dir=SNAP1)
        self.assertEqual(again["integrity"], [])
        self.assertEqual(again["network_calls"], 0)
        rep_twice = replay.replay_snapshot(SNAP2, previous_dir=SNAP1)
        self.assertEqual(again["replay_digest"], rep_twice["replay_digest"])
        # replay of the period-2 snapshot without the previous dir still verifies its own table
        solo = replay.replay_snapshot(SNAP2)
        self.assertEqual(solo["integrity"], [])

    def test_replay_detects_tampered_raw_and_table(self):
        h = Harness(self)
        h.fetch()
        raw_path = os.path.join(h.out, "raw", "npm-search--primary.json")
        doc = common.read_json(raw_path)
        doc["payload"]["total"] = 1
        common.atomic_write_json(raw_path, doc)
        rep = replay.replay_snapshot(h.out)
        problems = [p["problem"] for p in rep["integrity"]]
        self.assertIn("raw_sha256_mismatch", problems)
        rep2 = replay.replay_snapshot(h.out)
        self.assertEqual(rep2["replay_digest"], rep["replay_digest"])  # deterministic even when broken

    def test_committed_snapshots_replay_with_real_numbers(self):
        s1 = replay.summary_counts(SNAP1)
        s2 = replay.summary_counts(SNAP2, previous_dir=SNAP1)
        self.assertEqual(s1["integrity"], [])
        self.assertEqual(s2["integrity"], [])
        self.assertEqual(s1["sources"], 4)
        self.assertEqual(s1["npm_search_total"], 1444)
        self.assertEqual(s1["npm_verified"], 25)
        self.assertEqual(s1["npm_coverage"], round(25 / 1444, 6))
        self.assertEqual(s1["downloads_rows"], 20)
        self.assertGreaterEqual(s1["ph_entries"], 1)
        # real period-2 diff: report whatever it is honestly; the three tracks are present
        for track in ("new", "updated", "exited"):
            self.assertEqual(set(s2["period2_" + track]), {"npm", "wordpress", "ph"})
        # the committed changes.json matches the offline recomputation
        committed = common.read_json(os.path.join(SNAP2, "changes.json"))
        self.assertEqual(committed["schema"], "harness.taste.supply.changes/v1")
        self.assertEqual(committed["b"]["snapshot_digest"], s2["snapshot_digest"])
        md = open(os.path.join(SNAP2, "changes.md"), encoding="utf-8").read()
        self.assertIn("两期变化表", md)

    def test_cli_replay_diff_and_table_offline(self):
        import subprocess
        script = os.path.join(SUPPLY_DIR, "supply.py")
        env = dict(os.environ, PYTHONDONTWRITEBYTECODE="1")
        rep = subprocess.run([sys.executable, "-B", script, "replay", "--snapshot", SNAP2, "--previous", SNAP1],
                             capture_output=True, text=True, env=env)
        self.assertEqual(rep.returncode, 0, rep.stderr)
        doc = json.loads(rep.stdout)
        self.assertEqual(doc["integrity"], [])
        env_fetch = replay.replay_snapshot(SNAP2, previous_dir=SNAP1)
        self.assertEqual(doc["replay_digest"], env_fetch["replay_digest"])
        diff = subprocess.run([sys.executable, "-B", script, "diff", "--a", SNAP1, "--b", SNAP2],
                              capture_output=True, text=True, env=env)
        self.assertEqual(diff.returncode, 0, diff.stderr)
        self.assertEqual(json.loads(diff.stdout)["schema"], "harness.taste.supply.changes/v1")
        table = subprocess.run([sys.executable, "-B", script, "table", "--snapshot", SNAP1],
                               capture_output=True, text=True, env=env)
        self.assertEqual(table.returncode, 0, table.stderr)
        self.assertEqual(json.loads(table.stdout)["schema"], "harness.taste.supply.table/v1")
        bad = subprocess.run([sys.executable, "-B", script, "replay", "--snapshot", os.path.join(SUPPLY_DIR, "nope")],
                             capture_output=True, text=True, env=env)
        self.assertNotEqual(bad.returncode, 0)


def main():
    loader = unittest.defaultTestLoader.loadTestsFromModule(sys.modules[__name__])

    def flatten(suite):
        for item in suite:
            if isinstance(item, unittest.TestSuite):
                yield from flatten(item)
            else:
                yield item

    total = 0
    failed = 0
    for case in flatten(loader):
        result = unittest.TestResult()
        case.run(result)
        total += 1
        name = case.id().split(".")[-1]
        if not name.startswith("test_"):
            continue
        if result.wasSuccessful():
            print("ok - %s" % name)
        else:
            failed += 1
            for _, trace in result.failures + result.errors:
                print("not ok - %s\n%s" % (name, trace))
    print("taste supply tests: %d/%d passed" % (total - failed, total))
    return 0 if failed == 0 else 1


if __name__ == "__main__":
    raise SystemExit(main())

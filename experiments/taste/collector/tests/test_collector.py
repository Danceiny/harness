#!/usr/bin/env python3
"""Tests for Taste RSI T03 (#143): resumable, rate-limited incremental collector.

Offline only: every network response comes from an injected fake fetcher; every sleep and
clock reading comes from injected fakes (no real sleeping, no sockets, no wall clock).

Run: python3 -B experiments/taste/collector/tests/test_collector.py
Prints `ok - <name>` lines and a final `taste collector tests: N/N passed` summary.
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
COLLECTOR_DIR = os.path.dirname(HERE)
TASTE_DIR = os.path.dirname(COLLECTOR_DIR)
ROOT = os.path.dirname(TASTE_DIR)
sys.path.insert(0, COLLECTOR_DIR)
sys.path.insert(0, TASTE_DIR)

import collect  # noqa: E402
import history  # noqa: E402
import taste  # noqa: E402

REGISTRY_PATH = os.path.join(COLLECTOR_DIR, "sources.json")
LOCKED_DIR = os.path.join(TASTE_DIR, "snapshots", "2026-12-23")
NOW_DAILY = "2026-12-24T10:00:00Z"
NOW_DAILY_LATER = "2026-12-25T10:00:00Z"
NOW_WEEKLY = "2026-12-24T10:00:00Z"
NOW_MONTHLY = "2026-12-31T10:00:00Z"

CSS_BODY = json.dumps([
    {"bucket_id": 508, "date": "2026-12-23", "day_percentage": 0.40, "property_name": "backdrop-filter"},
    {"bucket_id": 4, "date": "2026-12-23", "day_percentage": 0.93, "property_name": "display"},
]).encode("utf-8")


def timeline_body(medians=(0.25, 0.30, 0.40), years=(2024, 2025, 2026), rename=None,
                  skip_day_percentage=False, drop_day=None):
    rows = []
    for year, value in zip(years, medians):
        for day in range(1, 31):
            if drop_day and day == drop_day:
                continue
            row = {"bucket_id": 508, "date": "%d-11-%02d" % (year, day), "day_percentage": value,
                   "property_name": rename or "backdrop-filter"}
            if skip_day_percentage and day == 1:
                row.pop("day_percentage")
            rows.append(row)
    return json.dumps(rows).encode("utf-8")


def github_body(total=100, incomplete=False, items=None):
    return json.dumps({"total_count": total, "incomplete_results": incomplete,
                       "items": items if items is not None else [{"full_name": "a/b", "owner": {"login": "x"}}]}).encode("utf-8")


def default_responses():
    """Healthy fake responses keyed by URL substring marker."""
    return {
        "csspopularity": (200, CSS_BODY, {"date": "Thu, 24 Dec 2026 10:00:00 GMT"}),
        "timeline": (200, timeline_body(), {"date": "Thu, 24 Dec 2026 10:00:00 GMT"}),
        "github-2024": (200, github_body(total=371), {"x-ratelimit-remaining": "8"}),
        "github-2025": (200, github_body(total=2010), {"x-ratelimit-remaining": "7"}),
        "github-2026": (200, github_body(total=4709), {"x-ratelimit-remaining": "6"}),
    }


class FakeNet:
    """Injected fetcher + sleep + clock. Records every request and sleep; never real I/O."""

    def __init__(self, responses=None, now=None, clock_start=1000.0):
        self.responses = responses if responses is not None else default_responses()
        self.requests = []
        self.sleeps = []
        self.now = now or NOW_DAILY
        self._clock = [float(clock_start)]

    def key_for(self, url):
        if "csspopularity" in url and "timeline" not in url:
            return "csspopularity"
        if "timeline" in url:
            return "timeline"
        if "github" in url:
            for year in ("2024", "2025", "2026"):
                if "created" in url and str(year) in url:
                    return "github-%s" % year
        raise AssertionError("unexpected URL %s" % url)

    def fetcher(self, url):
        key = self.key_for(url)
        self.requests.append({"url": url, "key": key})
        spec = self.responses.get(key)
        if spec is None:
            raise AssertionError("no fake response for %s (%s)" % (key, url))
        if callable(spec):
            spec = spec(url, len([r for r in self.requests if r["key"] == key]))
        status, body, headers = spec
        if isinstance(body, str):
            body = body.encode("utf-8")
        error = None if status == 200 else "http_%d" % status
        return {"status": status, "headers": dict(headers), "body": body, "error": error}

    def sleep(self, seconds):
        self.sleeps.append(seconds)

    def clock(self):
        # each call advances slightly so latency_ms is non-negative; time does not pass by sleeping
        self._clock[0] += 0.010
        return self._clock[0]


class Harness:
    """A temp state dir + snapshot root + injected fakes."""

    def __init__(self, testcase, registry=None, responses=None, now=None, clock_start=1000.0):
        self.dir = tempfile.mkdtemp(prefix="taste-t03-")
        testcase.addCleanup(shutil.rmtree, self.dir, True)
        self.state_dir = os.path.join(self.dir, "state")
        self.out_dir = os.path.join(self.dir, "state")
        self.registry = registry if registry is not None else collect.load_registry(REGISTRY_PATH)
        self.net = FakeNet(responses=responses or default_responses(), now=now, clock_start=clock_start)

    def run(self, cadence="daily", now=None, **kwargs):
        net = kwargs.pop("net", self.net)
        return collect.run_collector(
            registry=kwargs.pop("registry", self.registry),
            state_dir=kwargs.pop("state_dir", self.state_dir),
            out_dir=kwargs.pop("out_dir", self.out_dir),
            cadence=cadence, now=now or net.now,
            fetcher=kwargs.pop("fetcher", net.fetcher),
            sleep=kwargs.pop("sleep", net.sleep),
            clock=kwargs.pop("clock", net.clock),
            **kwargs)

    def cursor(self):
        return collect.load_cursor(self.state_dir)

    def units(self):
        return collect.load_units(self.state_dir)["units"]

    def ledger(self):
        return collect.read_ledger(self.state_dir)

    def replay(self, **kwargs):
        kwargs.setdefault("registry", self.registry)
        kwargs.setdefault("state_dir", self.state_dir)
        kwargs.setdefault("out_dir", os.path.join(self.dir, "replay-out"))
        kwargs.setdefault("now", self.net.now)
        return collect.replay_state(**kwargs)


def _outcome_map(report):
    return {u["key"]: u["outcome"] for u in report["units"]}


def _unit_by_key(report, key):
    for unit in report["units"]:
        if unit["key"] == key:
            return unit
    raise AssertionError("no unit %s in %r" % (key, [u["key"] for u in report["units"]]))


class RegistryAndEntryTest(unittest.TestCase):
    def test_registry_lists_three_sources_with_terms_limits_and_switches(self):
        registry = collect.load_registry(REGISTRY_PATH)
        self.assertEqual(registry["schema"], "harness.taste.collector.sources/v1")
        ids = [s["id"] for s in registry["sources"]]
        self.assertEqual(ids, ["chrome-csspopularity", "chrome-timeline-508", "github-search"])
        kinds = {s["id"]: s["kind"] for s in registry["sources"]}
        self.assertEqual(kinds["chrome-timeline-508"], "chrome_status_timeline")
        self.assertEqual(kinds["chrome-csspopularity"], "chrome_status_csspopularity")
        self.assertEqual(kinds["github-search"], "github_search")
        for source in registry["sources"]:
            self.assertTrue(source["enabled"])
            self.assertEqual(source["query"]["method"], "GET")
            self.assertEqual(source["on_403"], "disable_and_report")
            self.assertEqual(source["on_429"], "backoff_retry_after")
            self.assertEqual(source["terms"]["access"], "public_no_auth")
            self.assertTrue(source["terms"]["read_only"])
            for field in ("max_age_seconds",):
                self.assertIn(field, source["cache_freshness"])
            for field in ("max_requests", "per_window_seconds", "min_interval_seconds", "max_pages", "max_retries"):
                self.assertIn(field, source["rate_limit"])
            self.assertEqual(source["budget"]["max_tokens"], 0)
            self.assertEqual(source["budget"]["max_cost_usd"], 0.0)
            self.assertEqual(source["budget"]["max_human_minutes"], 0)
            self.assertGreaterEqual(source["budget"]["max_requests_per_run"], 1)
            self.assertIn("stale_after_failures", source)
        github = collect._sources_by_id(registry)["github-search"]
        self.assertEqual(github["rate_limit"]["max_requests"], 10)
        self.assertEqual(github["rate_limit"]["per_window_seconds"], 60)
        self.assertEqual(github["rate_limit"]["requests_per_hour"], 60)
        self.assertGreaterEqual(github["rate_limit"]["min_interval_seconds"], 7)

    def test_registry_rejects_non_get_and_nonzero_model_budget(self):
        registry = collect.load_registry(REGISTRY_PATH)
        bad = copy.deepcopy(registry)
        bad["sources"][0]["query"]["method"] = "POST"
        collect.load_registry(REGISTRY_PATH)  # sanity: the real registry loads
        tmp = tempfile.mkdtemp(prefix="taste-t03-reg-")
        self.addCleanup(shutil.rmtree, tmp, True)
        path = os.path.join(tmp, "bad.json")
        with open(path, "w", encoding="utf-8") as handle:
            json.dump(bad, handle)
        with self.assertRaises(collect.CollectorError) as caught:
            collect.load_registry(path)
        self.assertEqual(caught.exception.code, "invalid_registry")
        bad2 = copy.deepcopy(registry)
        bad2["sources"][0]["budget"]["max_tokens"] = 10
        with open(path, "w", encoding="utf-8") as handle:
            json.dump(bad2, handle)
        with self.assertRaises(collect.CollectorError) as caught:
            collect.load_registry(path)
        self.assertEqual(caught.exception.code, "invalid_registry")

    def test_dry_run_makes_zero_requests_and_writes_no_cursor(self):
        harness = Harness(self)
        report = harness.run(cadence="daily", dry_run=True)
        self.assertTrue(report["dry_run"])
        self.assertEqual(len(harness.net.requests), 0)
        self.assertEqual(harness.ledger(), [])
        self.assertFalse(os.path.exists(os.path.join(harness.state_dir, "cursor.json")))
        reasons = {u["key"]: u["reason"] for u in report["units"]}
        self.assertEqual(set(reasons.values()), {"would_fetch"})


class IdempotencyTest(unittest.TestCase):
    def test_two_runs_in_the_same_window_second_does_zero_requests(self):
        harness = Harness(self)
        first = harness.run(cadence="daily", now=NOW_DAILY)
        self.assertEqual(_outcome_map(first), {
            "chrome-csspopularity--day-2026-12-24": "ok",
            "github-search--created-2026-julnov@day-2026-12-24": "ok",
        })
        self.assertEqual(len(harness.net.requests), 2)
        ledger_after_first = harness.ledger()
        self.assertEqual(len(ledger_after_first), 2)
        units_after_first = harness.units()

        second = harness.run(cadence="daily", now="2026-12-24T16:00:00Z")
        self.assertEqual(_outcome_map(second), {
            "chrome-csspopularity--day-2026-12-24": "skipped_fresh",
            "github-search--created-2026-julnov@day-2026-12-24": "skipped_fresh",
        })
        self.assertEqual(len(harness.net.requests), 2, "second run must not re-fetch fresh units")
        self.assertEqual(len(harness.ledger()), 2, "ledger must not gain rows for skipped_fresh")
        self.assertEqual(second["budget"]["requests_used"], 0)
        self.assertEqual(second["budget"]["bytes_used"], 0)
        # one row per key in the units ledger, unchanged after the skip
        self.assertEqual(sorted(harness.units()), sorted(units_after_first))
        self.assertEqual(harness.units(), units_after_first)
        # the value is counted once, and the snapshot digest is identical
        github = _unit_by_key(second, "github-search--created-2026-julnov@day-2026-12-24")
        self.assertEqual(github["value"]["total_count"], 4709)
        self.assertEqual(github["requests_this_run"], 0)

    def test_new_day_fetches_only_the_new_window_unit(self):
        harness = Harness(self)
        harness.run(cadence="daily", now=NOW_DAILY)
        self.assertEqual(len(harness.net.requests), 2)
        second = harness.run(cadence="daily", now=NOW_DAILY_LATER)
        self.assertEqual(len(harness.net.requests), 4, "a new day is a new window: 2 new units")
        self.assertEqual(_outcome_map(second), {
            "chrome-csspopularity--day-2026-12-25": "ok",
            "github-search--created-2026-julnov@day-2026-12-25": "ok",
        })
        self.assertEqual(len(harness.units()), 4)
        self.assertEqual(len(harness.ledger()), 4)
        # 2026-12-24 snapshot is untouched
        snap = collect.load_committed(harness.out_dir, "chrome-csspopularity", "chrome-csspopularity--day-2026-12-24")
        self.assertIsNotNone(snap)
        self.assertEqual(snap["meta"]["value"]["latest_day_percentage"], 0.40)


class CrashRecoveryTest(unittest.TestCase):
    def _crash_responses(self):
        return default_responses()

    def test_crash_after_snapshot_before_cursor_adopts_without_refetch(self):
        harness = Harness(self)
        with self.assertRaises(collect.SimulatedCrash):
            harness.run(cadence="daily", now=NOW_DAILY, crash_after_snapshot=True)
        # snapshot committed for the first unit, ledger row recorded, cursor NOT advanced
        snap = collect.load_committed(harness.out_dir, "chrome-csspopularity", "chrome-csspopularity--day-2026-12-24")
        self.assertIsNotNone(snap)
        self.assertEqual(snap["meta"]["value"]["latest_day_percentage"], 0.40)
        self.assertEqual(len(harness.net.requests), 1)
        cursor = harness.cursor()
        self.assertIsNone(cursor["sources"].get("chrome-csspopularity", {}).get("last_success_at"))
        self.assertEqual(harness.ledger()[0]["key"], "chrome-csspopularity--day-2026-12-24")

        # restart: the committed snapshot is adopted (no re-fetch), the other unit is fetched
        restarted = harness.run(cadence="daily", now="2026-12-24T10:05:00Z")
        outcomes = _outcome_map(restarted)
        self.assertEqual(outcomes["chrome-csspopularity--day-2026-12-24"], "recovered_adopted")
        self.assertEqual(outcomes["github-search--created-2026-julnov@day-2026-12-24"], "ok")
        self.assertEqual([r["key"] for r in harness.net.requests],
                         ["csspopularity", "github-2026"], "the adopted unit must not be re-fetched")
        self.assertEqual(len(harness.net.requests), 2)
        cursor = harness.cursor()
        self.assertEqual(cursor["sources"]["chrome-csspopularity"]["last_key"], "chrome-csspopularity--day-2026-12-24")
        self.assertTrue(cursor["sources"]["chrome-csspopularity"]["last_success_at"])
        self.assertEqual(harness.units()["chrome-csspopularity--day-2026-12-24"]["requests"], 1)
        # count unchanged: still exactly one ok row in the ledger for the adopted key
        ok_rows = [r for r in harness.ledger() if r["key"] == "chrome-csspopularity--day-2026-12-24" and r["outcome"] == "ok"]
        self.assertEqual(len(ok_rows), 1)
        self.assertEqual(harness.units()["chrome-csspopularity--day-2026-12-24"]["value"]["latest_day_percentage"], 0.40)

        # a third run in the same window skips both fresh units
        third = harness.run(cadence="daily", now="2026-12-24T10:10:00Z")
        self.assertEqual(set(_outcome_map(third).values()), {"skipped_fresh"})
        self.assertEqual(len(harness.net.requests), 2)

    def test_after_snapshot_hook_can_interrupt_on_second_unit(self):
        harness = Harness(self)

        def hook(key):
            if key.startswith("github-search--"):
                raise collect.SimulatedCrash(key)

        with self.assertRaises(collect.SimulatedCrash):
            harness.run(cadence="daily", now=NOW_DAILY, after_snapshot_hook=hook)
        self.assertEqual(len(harness.net.requests), 2)
        self.assertIsNotNone(collect.load_committed(harness.out_dir, "github-search",
                                                    "github-search--created-2026-julnov@day-2026-12-24"))
        restarted = harness.run(cadence="daily", now="2026-12-24T10:06:00Z")
        outcomes = _outcome_map(restarted)
        self.assertEqual(outcomes["chrome-csspopularity--day-2026-12-24"], "skipped_fresh")
        self.assertEqual(outcomes["github-search--created-2026-julnov@day-2026-12-24"], "recovered_adopted")
        self.assertEqual(len(harness.net.requests), 2, "recovery must not fetch anything")
        self.assertEqual(harness.units()["github-search--created-2026-julnov@day-2026-12-24"]["value"]["total_count"], 4709)


class ForbiddenTest(unittest.TestCase):
    def test_403_disables_source_reports_it_and_other_sources_continue(self):
        responses = default_responses()
        responses["github-2026"] = (403, b'{"message":"Forbidden"}', {"x-ratelimit-remaining": "0"})
        harness = Harness(self, responses=responses)
        report = harness.run(cadence="daily", now=NOW_DAILY)
        outcomes = _outcome_map(report)
        self.assertEqual(outcomes["chrome-csspopularity--day-2026-12-24"], "ok")
        gh_key = "github-search--created-2026-julnov@day-2026-12-24"
        self.assertEqual(outcomes[gh_key], "403")
        gh = _unit_by_key(report, gh_key)
        self.assertIn("unknown", gh["value"])
        self.assertTrue(gh["stale"])
        self.assertIn("forbidden_403", gh["reason"])
        self.assertTrue(gh["stale"])
        cursor = harness.cursor()
        self.assertFalse(cursor["sources"]["github-search"]["enabled"])
        self.assertEqual(cursor["sources"]["github-search"]["disabled_reason"], "403")
        self.assertTrue(report["sources"]["github-search"]["disabled_reason"] == "403")
        self.assertEqual(len(harness.net.requests), 2, "403 is not retried")
        # later run skips the disabled source without any request; the other source still fetched
        later = harness.run(cadence="daily", now=NOW_DAILY_LATER)
        outcomes = _outcome_map(later)
        self.assertEqual(outcomes["github-search--created-2026-julnov@day-2026-12-25"], "skipped_disabled")
        self.assertEqual(outcomes["chrome-csspopularity--day-2026-12-25"], "ok")
        self.assertEqual([r["key"] for r in harness.net.requests], ["csspopularity", "github-2026", "csspopularity"])
        self.assertEqual(later["sources"]["github-search"]["disabled_reason"], "403")
        # --reenable: the human re-enables; the next run fetches github again
        reenabled = collect.reenable_source(harness.state_dir, "github-search", "2026-12-26T09:00:00Z")
        self.assertEqual(reenabled["reenabled"], "github-search")
        responses["github-2026"] = (200, github_body(total=4710), {"x-ratelimit-remaining": "9"})
        after = harness.run(cadence="daily", now="2026-12-26T10:00:00Z")
        self.assertEqual(_outcome_map(after)["github-search--created-2026-julnov@day-2026-12-26"], "ok")
        self.assertTrue(harness.cursor()["sources"]["github-search"]["enabled"])
        self.assertEqual(len(harness.net.requests), 5)

    def test_403_after_good_snapshot_keeps_old_value_and_marks_stale(self):
        harness = Harness(self)
        harness.run(cadence="daily", now=NOW_DAILY)
        responses = default_responses()
        responses["github-2026"] = (403, b"{}", {})
        net2 = FakeNet(responses=responses, now=NOW_DAILY_LATER)
        report = harness.run(cadence="daily", now=NOW_DAILY_LATER, net=net2)
        gh = _unit_by_key(report, "github-search--created-2026-julnov@day-2026-12-25")
        self.assertEqual(gh["outcome"], "403")
        self.assertEqual(gh["value"]["total_count"], 4709, "old value is kept, never zero")
        self.assertTrue(gh["stale"])
        self.assertEqual(gh["old_value_from"], "github-search--created-2026-julnov@day-2026-12-24")


class BackoffTest(unittest.TestCase):
    def test_429_retry_after_sleeps_given_seconds_and_retry_succeeds(self):
        responses = default_responses()
        responses["github-2026"] = (429, b'{"message":"secondary rate limit"}', {"retry-after": "12"})
        harness = Harness(self, responses=responses)
        report = harness.run(cadence="daily", now=NOW_DAILY)
        outcomes = _outcome_map(report)
        gh_key = "github-search--created-2026-julnov@day-2026-12-24"
        # retry_after 12 is honored; the same fake still returns 429 -> retries until max_retries
        self.assertEqual(outcomes[gh_key], "429")
        sleeps = [s for s in report["backoffs"] if s["reason"] == "retry_after_header"]
        self.assertEqual(len(sleeps), 2, "max_retries=2 -> two backoff sleeps")
        self.assertTrue(all(s["seconds"] == 12.0 for s in sleeps))
        self.assertTrue(all(s["http_status"] == 429 for s in sleeps))
        self.assertEqual(harness.net.sleeps.count(12.0), 2)
        self.assertEqual(len(harness.net.requests), 4, "1 css + 3 github attempts")
        gh = _unit_by_key(report, gh_key)
        self.assertTrue(gh["stale"])
        self.assertIn("unknown", gh["value"])
        self.assertEqual(gh["outcome"], "429")
        rows = [r for r in harness.ledger() if r["key"] == gh_key]
        self.assertEqual([r["outcome"] for r in rows], ["429", "429", "429"])
        self.assertEqual([r["attempt"] for r in rows], [1, 2, 3])
        self.assertEqual(rows[0]["retry_after_s"], 12.0)
        self.assertEqual(rows[0]["backoff_sleep_s"], 12.0)

    def test_429_then_success_on_attempt_two(self):
        responses = default_responses()
        responses["github-2026"] = lambda url, attempt: (
            (429, b'{"message":"slow down"}', {"retry-after": "7"}) if attempt == 1 else (200, github_body(total=4709), {})
        )
        harness = Harness(self, responses=responses)
        report = harness.run(cadence="daily", now=NOW_DAILY)
        gh = _unit_by_key(report, "github-search--created-2026-julnov@day-2026-12-24")
        self.assertEqual(gh["outcome"], "ok")
        self.assertEqual(gh["value"]["total_count"], 4709)
        self.assertFalse(gh["stale"])
        self.assertEqual(harness.net.sleeps.count(7.0), 1)
        rows = [r for r in harness.ledger() if r["key"].startswith("github-search")]
        self.assertEqual([r["outcome"] for r in rows], ["429", "ok"])
        self.assertEqual(rows[0]["backoff_sleep_s"], 7.0)
        self.assertEqual(rows[1]["http_status"], 200)
        # the old 429 row is kept in the ledger, but the unit has one ok row
        self.assertEqual(harness.units()["github-search--created-2026-julnov@day-2026-12-24"]["status"], "ok")

    def test_persistent_429_after_good_snapshot_keeps_old_value_and_marks_stale(self):
        harness = Harness(self)
        harness.run(cadence="daily", now=NOW_DAILY)
        responses = default_responses()
        responses["github-2026"] = (429, b"{}", {"retry-after": "3"})
        net2 = FakeNet(responses=responses, now=NOW_DAILY_LATER)
        report = harness.run(cadence="daily", now=NOW_DAILY_LATER, net=net2)
        gh = _unit_by_key(report, "github-search--created-2026-julnov@day-2026-12-25")
        self.assertEqual(gh["outcome"], "429")
        self.assertEqual(gh["value"]["total_count"], 4709)
        self.assertTrue(gh["stale"])
        cursor = harness.cursor()["sources"]["github-search"]
        self.assertTrue(cursor["stale"])
        self.assertIn("rate_limited_429", cursor["stale_reason"])
        self.assertTrue(cursor["enabled"], "429 does not disable the source")
        gh_backoffs = [s["seconds"] for s in report["backoffs"] if s["reason"] == "retry_after_header"]
        self.assertEqual(gh_backoffs, [3.0, 3.0])

    def test_429_without_retry_after_uses_default_backoff(self):
        responses = default_responses()
        responses["github-2026"] = (429, b"{}", {})
        harness = Harness(self, responses=responses)
        report = harness.run(cadence="daily", now=NOW_DAILY)
        sleeps = [s for s in report["backoffs"] if s["source"] == "github-search" and s["reason"] == "backoff_default"]
        self.assertEqual(len(sleeps), 2)
        self.assertTrue(all(s["seconds"] == 7.0 for s in sleeps))


class EmptyAndDriftTest(unittest.TestCase):
    def _after_good(self, overrides):
        """Run a good daily first, then a failing weekly refresh in a new window (github weekly on)."""
        registry = collect.load_registry(REGISTRY_PATH)
        registry = copy.deepcopy(registry)
        for source in registry["sources"]:
            if source["kind"] == "github_search":
                source["cadences"]["weekly"]["enabled"] = True
        harness = Harness(self, registry=registry)
        harness.run(cadence="daily", now="2026-12-24T10:00:00Z")
        harness.run(cadence="weekly", now="2026-12-24T11:00:00Z")
        responses = default_responses()
        responses.update(overrides)
        net2 = FakeNet(responses=responses, now="2026-12-31T10:00:00Z")
        report = harness.run(cadence="weekly", now="2026-12-31T10:00:00Z", net=net2)
        return harness, report, net2

    def test_empty_202_is_stale_with_reason_never_zero(self):
        harness, report, _ = self._after_good({"timeline": (202, b"", {})})
        key = "chrome-timeline-508--week-2026-W53"
        unit = _unit_by_key(report, key)
        self.assertEqual(unit["outcome"], "empty_202")
        self.assertTrue(unit["stale"])
        self.assertIn("empty_202", unit["reason"])
        self.assertNotEqual(unit["value"], 0)
        self.assertEqual(unit["value"]["november_median_percent"]["2026"], 40.0, "old value kept")
        self.assertEqual(unit["value"]["rows"], 90)
        cursor = harness.cursor()["sources"]["chrome-timeline-508"]
        self.assertTrue(cursor["stale"])
        self.assertEqual(cursor["consecutive_failures"], 1)
        self.assertTrue(cursor["enabled"])

    def test_empty_body_on_200_is_empty_202_and_never_zero(self):
        harness, report, _ = self._after_good({"timeline": (200, b"", {})})
        unit = _unit_by_key(report, "chrome-timeline-508--week-2026-W53")
        self.assertEqual(unit["outcome"], "empty_202")
        self.assertIn("empty_body", unit["reason"])
        self.assertEqual(unit["value"]["november_median_percent"]["2026"], 40.0)

    def test_empty_202_on_first_ever_fetch_is_unknown_not_zero(self):
        responses = default_responses()
        responses["csspopularity"] = (202, b"", {})
        harness = Harness(self, responses=responses)
        report = harness.run(cadence="daily", now=NOW_DAILY)
        unit = _unit_by_key(report, "chrome-csspopularity--day-2026-12-24")
        self.assertEqual(unit["outcome"], "empty_202")
        self.assertIn("unknown", unit["value"])
        self.assertTrue(unit["stale"])
        self.assertEqual(harness.net.sleeps, [], "202 is not retried")

    def test_structure_drift_missing_day_percentage_is_refused_old_value_kept(self):
        harness, report, _ = self._after_good({"timeline": (200, timeline_body(skip_day_percentage=True), {})})
        unit = _unit_by_key(report, "chrome-timeline-508--week-2026-W53")
        self.assertEqual(unit["outcome"], "structure_drift")
        self.assertIn("missing numeric day_percentage", unit["reason"])
        self.assertTrue(unit["stale"])
        self.assertEqual(unit["value"]["november_median_percent"]["2026"], 40.0)
        # the drifted payload must not be committed over the good snapshot
        snap = collect.load_committed(harness.out_dir, "chrome-timeline-508", "chrome-timeline-508--week-2026-W53")
        self.assertIsNone(snap)

    def test_structure_drift_renamed_property_is_refused(self):
        harness, report, _ = self._after_good({"timeline": (200, timeline_body(rename="backdrop-filter-v2"), {})})
        unit = _unit_by_key(report, "chrome-timeline-508--week-2026-W53")
        self.assertEqual(unit["outcome"], "structure_drift")
        self.assertIn("property_name_mismatch", unit["reason"])
        self.assertIn("核对属性名", unit["reason"])
        self.assertEqual(unit["value"]["november_median_percent"]["2026"], 40.0)
        self.assertTrue(unit["stale"])

    def test_structure_drift_on_github_missing_total_count_is_refused(self):
        harness, report, _ = self._after_good({"github-2026": (200, b'{"incomplete_results":false}', {})})
        unit = _unit_by_key(report, "github-search--created-2026-julnov@week-2026-W53")
        self.assertEqual(unit["outcome"], "structure_drift")
        self.assertIn("total_count", unit["reason"])
        self.assertEqual(unit["value"]["total_count"], 4709)
        self.assertTrue(unit["stale"])

    def test_incomplete_results_keeps_old_value_marks_stale_never_counts_partial(self):
        harness, report, _ = self._after_good({"github-2026": (200, github_body(total=999, incomplete=True), {})})
        unit = _unit_by_key(report, "github-search--created-2026-julnov@week-2026-W53")
        self.assertEqual(unit["outcome"], "incomplete_results")
        self.assertTrue(unit["stale"])
        self.assertEqual(unit["value"]["total_count"], 4709, "old complete count kept, not the partial 999")
        self.assertIn("incomplete_results", unit["reason"])

    def test_failed_fetch_keeps_old_value_and_marks_stale(self):
        harness, report, _ = self._after_good({"github-2026": (503, b"", {})})
        unit = _unit_by_key(report, "github-search--created-2026-julnov@week-2026-W53")
        self.assertEqual(unit["outcome"], "error")
        self.assertIn("http_503", unit["reason"])
        self.assertTrue(unit["stale"])
        self.assertEqual(unit["value"]["total_count"], 4709)
        cursor = harness.cursor()["sources"]["github-search"]
        self.assertTrue(cursor["stale"])
        self.assertEqual(cursor["last_failure_reason"], "http_503")
        self.assertEqual(cursor["consecutive_failures"], 1)
        # units ledger keeps exactly one row for the failed key while preserving the old snapshot ref
        row = harness.units()["github-search--created-2026-julnov@week-2026-W53"]
        self.assertEqual(row["status"], "error")
        self.assertEqual(row["value"]["total_count"], 4709)
        self.assertIsNotNone(row["snapshot"])

    def test_network_exception_is_error_and_keeps_old_value(self):
        harness = Harness(self)
        harness.run(cadence="daily", now=NOW_DAILY)

        def raising_fetcher(url):
            if "github" in url:
                return {"status": 0, "headers": {}, "body": b"", "error": "URLError: timed out"}
            return default_fetcher(url)

        default_fetcher = FakeNet(responses=default_responses()).fetcher
        report = harness.run(cadence="daily", now=NOW_DAILY_LATER, fetcher=raising_fetcher)
        unit = _unit_by_key(report, "github-search--created-2026-julnov@day-2026-12-25")
        self.assertEqual(unit["outcome"], "error")
        self.assertIn("URLError", unit["reason"])
        self.assertEqual(unit["value"]["total_count"], 4709)
        self.assertTrue(unit["stale"])


def _recording_fetcher_net():
    net = FakeNet(responses=default_responses())
    return net


class BudgetTest(unittest.TestCase):
    def test_max_requests_one_stops_after_first_and_reports_budget_exhausted(self):
        harness = Harness(self)
        report = harness.run(cadence="daily", now=NOW_DAILY, max_requests=1)
        outcomes = _outcome_map(report)
        self.assertEqual(outcomes["chrome-csspopularity--day-2026-12-24"], "ok")
        self.assertEqual(outcomes["github-search--created-2026-julnov@day-2026-12-24"], "budget_exhausted")
        self.assertEqual(len(harness.net.requests), 1)
        self.assertTrue(report["budget"]["budget_exhausted"])
        self.assertEqual(report["budget"]["requests_used"], 1)
        gh = _unit_by_key(report, "github-search--created-2026-julnov@day-2026-12-24")
        self.assertIn("unknown", gh["value"])
        self.assertIn("max_requests_per_run=1", gh["reason"])
        self.assertTrue(gh["stale"])

    def test_max_requests_one_with_prior_value_keeps_old_value_stale(self):
        harness = Harness(self)
        harness.run(cadence="daily", now=NOW_DAILY)
        report = harness.run(cadence="daily", now=NOW_DAILY_LATER, max_requests=1)
        outcomes = _outcome_map(report)
        self.assertEqual(outcomes["chrome-csspopularity--day-2026-12-25"], "ok")
        self.assertEqual(outcomes["github-search--created-2026-julnov@day-2026-12-25"], "budget_exhausted")
        gh = _unit_by_key(report, "github-search--created-2026-julnov@day-2026-12-25")
        self.assertEqual(gh["value"]["total_count"], 4709)
        self.assertTrue(gh["stale"])
        self.assertIn("max_requests_per_run=1", gh["reason"])

    def test_budget_exhausted_keeps_old_values_not_zero(self):
        harness = Harness(self)
        harness.run(cadence="daily", now=NOW_DAILY)
        report = harness.run(cadence="daily", now=NOW_DAILY_LATER, max_requests=1)
        outcomes = _outcome_map(report)
        self.assertEqual(outcomes["chrome-csspopularity--day-2026-12-25"], "ok")
        self.assertEqual(outcomes["github-search--created-2026-julnov@day-2026-12-25"], "budget_exhausted")
        gh = _unit_by_key(report, "github-search--created-2026-julnov@day-2026-12-25")
        self.assertEqual(gh["value"]["total_count"], 4709, "old value kept when budget runs out")
        self.assertTrue(gh["stale"])
        # nothing new committed for the exhausted key
        self.assertIsNone(collect.load_committed(harness.out_dir, "github-search", "github-search--created-2026-julnov@day-2026-12-25"))

    def test_source_level_budget_and_byte_cap_recorded(self):
        # monthly github has three units from one source: after the first response exceeds the
        # per-source byte cap, the remaining two years are budget_exhausted (no request happens)
        registry_gh = copy.deepcopy(collect.load_registry(REGISTRY_PATH))
        for source in registry_gh["sources"]:
            if source["kind"] == "github_search":
                source["budget"]["max_bytes_per_run"] = 32
        harness = Harness(self, registry=registry_gh)
        report = harness.run(cadence="monthly", now=NOW_MONTHLY)
        outcomes = _outcome_map(report)
        self.assertEqual(outcomes["github-search--created-2024-julnov@month-2026-12"], "ok")
        self.assertEqual(outcomes["github-search--created-2025-julnov@month-2026-12"], "budget_exhausted")
        self.assertEqual(outcomes["github-search--created-2026-julnov@month-2026-12"], "budget_exhausted")
        gh_requests = [r for r in harness.net.requests if r["key"].startswith("github")]
        self.assertEqual(len(gh_requests), 1)
        self.assertIn("source max_bytes_per_run=32", _unit_by_key(report, "github-search--created-2025-julnov@month-2026-12")["reason"])
        self.assertIn("unknown", _unit_by_key(report, "github-search--created-2025-julnov@month-2026-12")["value"])
        # a global byte cap below the first response: the first request completes, the rest stop
        harness2 = Harness(self, registry=collect.load_registry(REGISTRY_PATH))
        report2 = harness2.run(cadence="daily", now=NOW_DAILY, max_bytes=1)
        self.assertEqual(len(harness2.net.requests), 1)
        self.assertEqual(_outcome_map(report2)["chrome-csspopularity--day-2026-12-24"], "ok")
        self.assertEqual(_outcome_map(report2)["github-search--created-2026-julnov@day-2026-12-24"], "budget_exhausted")
        self.assertIn("max_bytes_per_run=1", _unit_by_key(report2, "github-search--created-2026-julnov@day-2026-12-24")["reason"])
        self.assertTrue(report2["budget"]["budget_exhausted"])

    def test_monthly_source_request_cap_allows_three_github_years(self):
        harness = Harness(self)
        report = harness.run(cadence="monthly", now=NOW_MONTHLY)
        gh_units = [u for u in report["units"] if u["source"] == "github-search"]
        self.assertEqual(len(gh_units), 3)
        self.assertEqual([u["outcome"] for u in gh_units], ["ok", "ok", "ok"])
        self.assertEqual([u["value"]["total_count"] for u in gh_units], [371, 2010, 4709])
        self.assertEqual(report["budget"]["requests_used"], 5)  # 2 chrome + 3 github

    def test_zero_model_calls_zero_tokens_zero_cost_zero_human_minutes(self):
        harness = Harness(self)
        report = harness.run(cadence="monthly", now=NOW_MONTHLY)
        self.assertEqual(report["budget"]["tokens"], 0)
        self.assertEqual(report["budget"]["cost_usd"], 0.0)
        self.assertEqual(report["budget"]["human_minutes"], 0)
        self.assertEqual(report["budget"]["model_calls"], 0)
        for row in harness.ledger():
            self.assertEqual(row["tokens"], 0)
            self.assertEqual(row["cost_usd"], 0.0)
            self.assertEqual(row["human_minutes"], 0)
        for unit in report["units"]:
            self.assertEqual(unit["tokens"], 0)
            self.assertEqual(unit["cost_usd"], 0.0)
            self.assertEqual(unit["human_minutes"], 0)
        # the collector never imports a model client
        source = open(os.path.join(COLLECTOR_DIR, "collect.py"), encoding="utf-8").read()
        for name in collect.NO_MODEL_CLIENT_MODULES:
            self.assertNotIn(name, source)
            self.assertNotIn(name, sys.modules)
        loaded = [m for m in sys.modules if m.split(".")[0] in collect.NO_MODEL_CLIENT_MODULES]
        self.assertEqual(loaded, [])


class CadenceTest(unittest.TestCase):
    def test_daily_skips_fresh_weekly_refreshes_metrics_monthly_rechecks_history(self):
        harness = Harness(self)
        daily = harness.run(cadence="daily", now="2026-12-24T10:00:00Z")
        self.assertEqual(sorted(_outcome_map(daily)), [
            "chrome-csspopularity--day-2026-12-24",
            "github-search--created-2026-julnov@day-2026-12-24",
        ])
        self.assertEqual(len(harness.net.requests), 2)

        # weekly: refreshes chrome csspopularity + timeline technical metrics in the ISO-week window
        net_week = FakeNet(responses=default_responses(), now=NOW_WEEKLY, clock_start=5000.0)
        weekly = harness.run(cadence="weekly", now=NOW_WEEKLY, net=net_week)
        self.assertEqual(_outcome_map(weekly), {
            "chrome-csspopularity--week-2026-W52": "ok",
            "chrome-timeline-508--week-2026-W52": "ok",
        })
        self.assertEqual(sorted(r["key"] for r in net_week.requests), ["csspopularity", "timeline"])
        timeline_unit = _unit_by_key(weekly, "chrome-timeline-508--week-2026-W52")
        self.assertEqual(timeline_unit["value"]["november_median_percent"], {"2024": 25.0, "2025": 30.0, "2026": 40.0})
        # second run same week skips fresh
        net_week2 = FakeNet(responses=default_responses(), now="2026-12-24T18:00:00Z", clock_start=6000.0)
        weekly2 = harness.run(cadence="weekly", now="2026-12-24T18:00:00Z", net=net_week2)
        self.assertEqual(set(_outcome_map(weekly2).values()), {"skipped_fresh"})
        self.assertEqual(len(net_week2.requests), 0)

        # monthly: re-verifies history for github (3 created windows) + chrome metrics
        net_month = FakeNet(responses=default_responses(), now=NOW_MONTHLY, clock_start=7000.0)
        monthly = harness.run(cadence="monthly", now=NOW_MONTHLY, net=net_month,
                              compare_dir=LOCKED_DIR)
        outcomes = _outcome_map(monthly)
        self.assertEqual(outcomes["github-search--created-2024-julnov@month-2026-12"], "ok")
        self.assertEqual(outcomes["github-search--created-2025-julnov@month-2026-12"], "ok")
        self.assertEqual(outcomes["github-search--created-2026-julnov@month-2026-12"], "ok")
        self.assertTrue(all(u["reverify"] for u in monthly["units"]))
        self.assertEqual(len(net_month.requests), 5)
        drift = monthly["drift"]
        self.assertEqual(drift["schema"], "harness.taste.collector.drift/v1")
        # fake values (371/2010/4709 github match the locked snapshot, chrome is synthetic 25/30/40)
        gh_drift = {i["year"]: i for i in drift["items"] if i["metric"] == "github_total_count"}
        self.assertEqual(gh_drift["2024"]["match"], True)
        self.assertEqual(gh_drift["2025"]["match"], True)
        self.assertEqual(gh_drift["2026"]["match"], True)
        chrome_drift = {i["year"]: i for i in drift["items"] if i["metric"] == "chrome_november_median_percent"}
        self.assertEqual(chrome_drift["2024"]["locked"], 22.23)
        self.assertEqual(chrome_drift["2024"]["live"], 25.0)
        self.assertEqual(chrome_drift["2024"]["match"], False)
        self.assertEqual(chrome_drift["2024"]["delta"], 2.77)

    def test_monthly_reverify_against_locked_snapshot_reports_no_drift_and_is_deterministic(self):
        # Serve the real locked T02 raw responses through the fake fetcher: offline, no network.
        locked = history.load_snapshot(LOCKED_DIR)
        raw = locked["raw"]
        responses = {
            "csspopularity": (200, raw["chrome-csspopularity"], {"date": "locked"}),
            "timeline": (200, raw["chrome-timeline-508"], {"date": "locked"}),
            "github-2024": (200, raw["github-search-2024-julnov"], {}),
            "github-2025": (200, raw["github-search-2025-julnov"], {}),
            "github-2026": (200, raw["github-search-2026-julnov"], {}),
        }
        harness = Harness(self, responses=responses)
        report = harness.run(cadence="monthly", now=NOW_MONTHLY, compare_dir=LOCKED_DIR)
        drift = report["drift"]
        self.assertEqual((drift["matched"], drift["changed"], drift["unknown"]), (6, 0, 0), drift["items"])
        chrome = _unit_by_key(report, "chrome-timeline-508--month-2026-12")["value"]["november_median_percent"]
        self.assertEqual(chrome, {"2024": 22.23, "2025": 28.61, "2026": 38.48})
        gh = [u["value"]["total_count"] for u in report["units"] if u["source"] == "github-search"]
        self.assertEqual(gh, [371, 2010, 4709])
        # replay of the monthly state is offline and deterministic
        first = harness.replay(cadence="monthly", now=NOW_MONTHLY, compare_dir=LOCKED_DIR)
        second = harness.replay(cadence="monthly", now=NOW_MONTHLY, compare_dir=LOCKED_DIR)
        self.assertTrue(first["offline"])
        self.assertEqual(first["budget"]["network_calls"], 0)
        self.assertEqual(first["report_digest"], second["report_digest"])
        self.assertEqual((first["drift"]["matched"], first["drift"]["changed"]), (6, 0))
        self.assertTrue(all(first["invariants"].values()), first["invariants"])

    def test_monthly_reverify_reports_changed_live_value_as_drift(self):
        locked = history.load_snapshot(LOCKED_DIR)
        raw = locked["raw"]
        changed_gh = json.dumps({"total_count": 4777, "incomplete_results": False, "items": []}).encode("utf-8")
        responses = {
            "csspopularity": (200, raw["chrome-csspopularity"], {"date": "locked"}),
            "timeline": (200, raw["chrome-timeline-508"], {"date": "locked"}),
            "github-2024": (200, raw["github-search-2024-julnov"], {}),
            "github-2025": (200, raw["github-search-2025-julnov"], {}),
            "github-2026": (200, changed_gh, {}),
        }
        harness = Harness(self, responses=responses)
        report = harness.run(cadence="monthly", now=NOW_MONTHLY, compare_dir=LOCKED_DIR)
        drift = report["drift"]
        self.assertEqual((drift["matched"], drift["changed"], drift["unknown"]), (5, 1, 0))
        item = [i for i in drift["items"] if i["metric"] == "github_total_count" and i["year"] == "2026"][0]
        self.assertEqual(item["locked"], 4709)
        self.assertEqual(item["live"], 4777)
        self.assertEqual(item["delta"], 68)
        self.assertFalse(item["match"])
        # the live value is stored in the new monthly snapshot; the locked snapshot is untouched
        locked_after = history.load_snapshot(LOCKED_DIR)
        self.assertEqual(locked_after["raw"]["github-search-2026-julnov"], raw["github-search-2026-julnov"])

    def test_monthly_drift_unknown_when_a_year_failed(self):
        locked = history.load_snapshot(LOCKED_DIR)
        raw = locked["raw"]
        responses = {
            "csspopularity": (200, raw["chrome-csspopularity"], {"date": "locked"}),
            "timeline": (200, raw["chrome-timeline-508"], {"date": "locked"}),
            "github-2024": (200, raw["github-search-2024-julnov"], {}),
            "github-2025": (429, b"{}", {"retry-after": "1"}),
            "github-2026": (200, raw["github-search-2026-julnov"], {}),
        }
        harness = Harness(self, responses=responses)
        report = harness.run(cadence="monthly", now=NOW_MONTHLY, compare_dir=LOCKED_DIR)
        item = [i for i in report["drift"]["items"] if i["metric"] == "github_total_count" and i["year"] == "2025"][0]
        self.assertIn("unknown", item["live"])
        self.assertIsNone(item["match"])
        self.assertEqual(report["drift"]["unknown"], 1)


class OfflineAndSafetyTest(unittest.TestCase):
    def test_replay_reads_only_state_and_snapshots_with_zero_fetcher_calls(self):
        harness = Harness(self)
        harness.run(cadence="daily", now=NOW_DAILY)
        harness.run(cadence="weekly", now=NOW_WEEKLY)
        requests_after_run = len(harness.net.requests)
        out_dir = os.path.join(harness.dir, "replay-out")
        original = history.urllib_fetcher

        def forbidden(*args, **kwargs):
            raise AssertionError("replay touched the network")

        history.urllib_fetcher = forbidden
        try:
            report = collect.replay_state(registry=harness.registry, state_dir=harness.state_dir,
                                          out_dir=out_dir, cadence="daily", now=NOW_MONTHLY)
            again = collect.replay_state(registry=harness.registry, state_dir=harness.state_dir,
                                         out_dir=out_dir, cadence="daily", now=NOW_MONTHLY)
            # the --offline entry of `run` is the same replay path
            offline_report = collect.replay_state(registry=harness.registry, state_dir=harness.state_dir,
                                                  out_dir=out_dir, cadence="daily", now=NOW_MONTHLY)
        finally:
            history.urllib_fetcher = original
        self.assertEqual(len(harness.net.requests), requests_after_run)
        self.assertTrue(report["offline"])
        self.assertEqual(report["budget"]["network_calls"], 0)
        self.assertEqual(report["budget"]["requests_used"], 0)
        self.assertEqual(report["report_digest"], again["report_digest"])
        self.assertEqual(report["report_digest"], offline_report["report_digest"])
        self.assertTrue(all(report["invariants"].values()), report["invariants"])
        self.assertTrue(report["integrity"] == [])
        self.assertTrue(os.path.isfile(os.path.join(out_dir, "report.json")))
        keys = sorted(report["counts"])
        self.assertEqual(keys, ["ok"])
        self.assertEqual(report["counts"]["ok"], 4)
        # ledger totals: 4 requests, all zero tokens/cost/human
        self.assertEqual(report["budget"]["ledger_requests"], 4)
        self.assertEqual(report["budget"]["ledger_tokens"], 0)
        self.assertEqual(report["budget"]["ledger_cost_usd"], 0.0)
        self.assertEqual(report["budget"]["ledger_human_minutes"], 0.0)
        # every ok key appears once in the ledger
        ok_keys = [r["key"] for r in harness.ledger() if r["outcome"] == "ok"]
        self.assertEqual(len(ok_keys), len(set(ok_keys)))

    def test_replay_flags_tampered_snapshot(self):
        harness = Harness(self)
        harness.run(cadence="daily", now=NOW_DAILY)
        raw_path, _ = collect.snapshot_paths(harness.out_dir, "chrome-csspopularity", "chrome-csspopularity--day-2026-12-24")
        with open(raw_path, "ab") as handle:
            handle.write(b" ")
        report = harness.replay()
        self.assertFalse(report["invariants"]["snapshots_verified"])
        self.assertEqual(report["integrity"][0]["key"], "chrome-csspopularity--day-2026-12-24")

    def test_run_writes_no_background_task_files(self):
        harness = Harness(self)
        harness.run(cadence="daily", now=NOW_DAILY)
        harness.run(cadence="weekly", now=NOW_WEEKLY)
        harness.run(cadence="monthly", now=NOW_MONTHLY)
        created = []
        for base, dirs, files in os.walk(harness.dir):
            for name in dirs + files:
                created.append(os.path.relpath(os.path.join(base, name), harness.dir))
        suspicious = [p for p in created if (
            p.endswith(".plist") or "launchd" in p.lower() or "cron" in p.lower()
            or "systemd" in p.lower() or p.endswith(".service") or p.endswith(".timer"))]
        self.assertEqual(suspicious, [])
        # allowed: state (cursor/units/ledger/report) and snapshots only
        top_level = sorted(set(p.split(os.sep)[0] for p in created if p != "."))
        self.assertEqual(top_level, ["state"])
        # nothing written outside the state dir by the collector
        toolkit_names = set(os.listdir(harness.state_dir))
        self.assertLessEqual({"cursor.json", "units.json", "ledger.jsonl", "report.json", "snapshots"},
                             toolkit_names)
        self.assertFalse(any("launchctl" in p or "crontab" in p for p in created))

    def test_collector_has_no_scheduler_installation_code(self):
        source = open(os.path.join(COLLECTOR_DIR, "collect.py"), encoding="utf-8").read()
        for needle in ("crontab", "launchctl", "LaunchAgents", "LaunchDaemons", "systemctl", "schtasks", "atexit"):
            self.assertNotIn(needle, source)
        # one-shot CLI only
        parser = collect.build_parser()
        sub = [a for a in parser._actions if getattr(a, "choices", None) and "run" in a.choices]
        self.assertEqual(sorted(sub[0].choices), ["reenable", "replay", "run"])
        self.assertIn("run", sub[0].choices)
        self.assertIn("replay", sub[0].choices)
        self.assertIn("reenable", sub[0].choices)

    def test_source_skips_when_registry_disabled(self):
        registry = collect.load_registry(REGISTRY_PATH)
        registry = copy.deepcopy(registry)
        registry["sources"][2]["enabled"] = False
        harness = Harness(self, registry=registry)
        report = harness.run(cadence="daily", now=NOW_DAILY)
        outcomes = _outcome_map(report)
        self.assertEqual(outcomes["github-search--created-2026-julnov@day-2026-12-24"], "skipped_disabled")
        self.assertEqual(outcomes["chrome-csspopularity--day-2026-12-24"], "ok")
        self.assertEqual(len(harness.net.requests), 1)
        gh = _unit_by_key(report, "github-search--created-2026-julnov@day-2026-12-24")
        self.assertEqual(gh["reason"], "registry_disabled")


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
    print("taste collector tests: %d/%d passed" % (total - failed, total))
    return 0 if failed == 0 else 1


if __name__ == "__main__":
    raise SystemExit(main())

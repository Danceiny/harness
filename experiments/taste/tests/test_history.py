#!/usr/bin/env python3
"""Tests for Taste RSI T02 (#142): Chrome Status + GitHub Search dual-source historical replay.

Offline only: the locked snapshot replays with zero network; all failure modes are exercised
with a fake fetcher injected into history.py (no sockets, no wall clock in replay).

Run: python3 -B experiments/taste/tests/test_history.py
Prints `ok - <name>` lines and a final `taste history tests: N/N passed` summary.
Standard library only; Python 3.9 compatible.
"""
from __future__ import annotations

import json
import os
import shutil
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
sys.path.insert(0, ROOT)

import history  # noqa: E402
import taste  # noqa: E402

SNAPSHOT = os.path.join(ROOT, "snapshots", "2026-12-23")
FROZEN_NOW = "2026-12-23T20:00:00Z"


def _chrome_rows(year, value=0.25, days=30, name="backdrop-filter", bucket=508, drop=None, skip_field=False):
    rows = []
    for day in range(1, days + 1):
        if drop and day in drop:
            continue
        row = {"bucket_id": bucket, "date": "%d-11-%02d" % (year, day),
               "day_percentage": value, "property_name": name}
        if skip_field:
            row.pop("day_percentage")
        rows.append(row)
    return rows


def _csspopularity(value=0.30, name="backdrop-filter", bucket=508):
    return [{"bucket_id": bucket, "date": "2026-12-21", "day_percentage": value, "property_name": name},
            {"bucket_id": 4, "date": "2026-12-21", "day_percentage": 0.9, "property_name": "display"}]


def _github_body(total=10, incomplete=False, items=None):
    return json.dumps({"total_count": total, "incomplete_results": incomplete,
                       "items": items if items is not None else [{"full_name": "a/b"}]}).encode("utf-8")


def make_responses(**overrides):
    """Default healthy responses; overrides keyed by source id -> (status, body_or_bytes, headers)."""
    responses = {
        "chrome-csspopularity": (200, json.dumps(_csspopularity()).encode("utf-8"), {"etag": "w/\"css\""}),
        "chrome-timeline-508": (200, json.dumps(_chrome_rows(2024) + _chrome_rows(2025) + _chrome_rows(2026)).encode("utf-8"), {"date": "Wed, 23 Dec 2026 20:00:00 GMT"}),
    }
    for year in history.YEARS:
        responses["github-search-%d-julnov" % year] = (200, _github_body(total=100 + year), {"etag": "w/\"gh%d\"" % year})
    for key, value in overrides.items():
        responses[key] = value
    return responses


def fake_fetcher(responses):
    def fetch(url):
        for item in history.source_plan():
            if item["url"] == url:
                status, body, headers = responses[item["id"]]
                if isinstance(body, str):
                    body = body.encode("utf-8")
                error = None if status == 200 else "http_%d" % status
                return {"status": status, "headers": dict(headers), "body": body, "error": error}
        raise AssertionError("unexpected URL %s" % url)
    return fetch


class SyntheticSnapshot:
    """Fetch a synthetic snapshot into a temp dir with the fake fetcher (no network)."""

    def __init__(self, responses=None, previous=None):
        self.dir = tempfile.mkdtemp(prefix="taste-t02-synth-")
        self.manifest, self.raw, notes = history.fetch_snapshot(
            fetcher=fake_fetcher(responses or make_responses()),
            sleep=lambda seconds: None,
            now=lambda: FROZEN_NOW,
            previous=previous,
        )
        history.write_snapshot(self.dir, self.manifest, self.raw)
        self.report = history.compute_report(self.manifest, self.raw)

    def close(self):
        shutil.rmtree(self.dir, ignore_errors=True)


class LockedSnapshotTest(unittest.TestCase):
    def _replay(self):
        out = tempfile.mkdtemp(prefix="taste-t02-replay-")
        self.addCleanup(shutil.rmtree, out, True)
        return history.replay(SNAPSHOT, out_dir=out)

    def test_locked_snapshot_loads_and_digests_match_manifest(self):
        snap = history.load_snapshot(SNAPSHOT)
        self.assertEqual(len(snap["manifest"]["sources"]), 5)
        for entry in snap["manifest"]["sources"]:
            self.assertEqual(entry["http_status"], 200)
            self.assertEqual(len(entry["sha256"]), 64)

    def test_locked_snapshot_replays_exact_chrome_baseline(self):
        result = self._replay()
        self.assertTrue(result["ok"], result["diffs"])
        self.assertEqual(result["chrome_rounded_2dp"], {"2024": 22.23, "2025": 28.61, "2026": 38.48})
        report = json.load(open(os.path.join(SNAPSHOT, "expected.json"), encoding="utf-8"))
        self.assertEqual(report["chrome"]["2024"]["value_percent"], 22.2311205)
        self.assertEqual(report["chrome"]["2025"]["value_percent"], 28.6105215)
        self.assertEqual(report["chrome"]["2026"]["value_percent"], 38.476767)
        for year in history.YEARS:
            self.assertEqual(report["chrome"][str(year)]["days_present"], 30)

    def test_locked_snapshot_replays_exact_github_counts(self):
        result = self._replay()
        self.assertEqual(result["github_total_count"], {"2024": 371, "2025": 2010, "2026": 4709})
        expected = json.load(open(os.path.join(SNAPSHOT, "expected.json"), encoding="utf-8"))
        for year in history.YEARS:
            item = expected["github"][str(year)]
            self.assertFalse(item["incomplete_results"])
            self.assertEqual(item["created"], "%d-07-01..%d-11-30" % (year, year))
            self.assertEqual(item["q"], history.GITHUB_QUERY_TEXT)
            self.assertEqual(item["unknown"], None)

    def test_acceptance_drift_is_reported_separately_not_hidden(self):
        result = self._replay()
        acc = result["acceptance"]
        for year in ("2024", "2025", "2026"):
            self.assertTrue(acc["chrome"][year]["match"], acc["chrome"][year])
        self.assertTrue(acc["github"]["2024"]["match"])
        # The live endpoints on 2026-12-23 returned 2010 / 4709; the coordinator's reading was
        # 2011 / 4710. The drift is reported, never silently rounded to match.
        self.assertEqual(acc["github"]["2025"]["acceptance"], 2011)
        self.assertEqual(acc["github"]["2025"]["locked"], 2010)
        self.assertEqual(acc["github"]["2025"]["delta"], -1)
        self.assertEqual(acc["github"]["2026"]["locked"], 4709)
        self.assertFalse(acc["github"]["2026"]["match"])
        locked_expected = json.load(open(os.path.join(SNAPSHOT, "expected.json"), encoding="utf-8"))
        self.assertEqual(locked_expected["acceptance_2026_12_23"]["github_total_count"]["2025"], 2011)

    def test_locked_snapshot_replays_to_the_same_digest_twice(self):
        first = self._replay()
        second = self._replay()
        self.assertEqual(first["records_digest"], second["records_digest"])
        self.assertEqual(first["report_digest"], second["report_digest"])
        self.assertEqual(first["t01_records"], {"style": 1, "source": 4, "observation": 6, "comparison": 0})

    def test_replay_makes_no_network_calls(self):
        original = history.urllib.request.urlopen

        def forbidden(*args, **kwargs):
            raise AssertionError("replay touched the network")

        history.urllib.request.urlopen = forbidden
        try:
            result = self._replay()
        finally:
            history.urllib.request.urlopen = original
        self.assertTrue(result["ok"])

    def test_records_validate_with_t01_and_replay_aggregates(self):
        result = self._replay()
        self.assertEqual(result["t01_result"], {"aggregates": 2, "status": "ok"})
        records_dir = os.path.join(SNAPSHOT, "records")
        t01 = taste.validate_snapshot(records_dir)
        self.assertEqual(t01["digest"], result["records_digest"])
        self.assertEqual(t01["protocol_sha256"], taste.protocol_sha256())

    def test_observations_carry_explicit_unknown_denominator_and_sample_size(self):
        manifest = json.load(open(os.path.join(SNAPSHOT, "records/observations/O-taste-chrome-backdrop-filter-2024-nov.json"), encoding="utf-8"))
        self.assertEqual(manifest["denominator"], history.DENOM_CHROME)
        self.assertEqual(manifest["sample_size"], history.SAMPLE_CHROME)
        self.assertEqual(manifest["unit"], "share_of_page_loads")
        self.assertEqual(manifest["unit_scale"], "percent")
        self.assertEqual(manifest["window"]["start"], "2024-11-01T00:00:00Z")
        self.assertEqual(manifest["window"]["end"], "2024-11-30T23:59:59Z")
        self.assertEqual(manifest["source_version"], json.load(open(os.path.join(SNAPSHOT, "manifest.json"), encoding="utf-8"))["sources"][1]["sha256"])
        gh = json.load(open(os.path.join(SNAPSHOT, "records/observations/O-taste-github-glassmorphism-2024-julnov.json"), encoding="utf-8"))
        self.assertEqual(gh["denominator"], history.DENOM_GITHUB)
        self.assertEqual(gh["unit"], "repo_count")
        self.assertEqual(gh["payload"]["q"], history.GITHUB_QUERY_TEXT)
        self.assertIn("today", gh["evidence"]["notes"])

    def test_raw_snapshot_contains_no_repository_items(self):
        raw = os.path.join(SNAPSHOT, "raw")
        for name in os.listdir(raw):
            if name.startswith("github-"):
                doc = json.load(open(os.path.join(raw, name), encoding="utf-8"))
                self.assertEqual(doc["items"], [])
                self.assertIn("incomplete_results", doc)

    def test_tampered_raw_is_refused(self):
        tmp = tempfile.mkdtemp(prefix="taste-t02-tamper-")
        self.addCleanup(shutil.rmtree, tmp, True)
        shutil.copytree(SNAPSHOT, tmp, dirs_exist_ok=True)
        path = os.path.join(tmp, "raw", "github-search-2024-julnov.json.txt")
        with open(path, "ab") as handle:
            handle.write(b" ")
        with self.assertRaises(history.HistoryError) as caught:
            history.load_snapshot(tmp)
        self.assertEqual(caught.exception.code, "snapshot_digest_mismatch")


class FailureModeTest(unittest.TestCase):
    def _snapshot(self, overrides=None):
        synth = SyntheticSnapshot(make_responses(**(overrides or {})))
        self.addCleanup(synth.close)
        return synth

    def test_429_is_rate_limited_unknown_never_zero(self):
        synth = self._snapshot({"github-search-2025-julnov": (429, b'{"message":"API rate limit exceeded"}', {"x-ratelimit-remaining": "0"})})
        item = synth.report["github"]["years"]["2025"]
        self.assertEqual(item["total_count"], None)
        self.assertIn("rate_limited", item["unknown"])
        self.assertIn("unknown", item["value"])
        self.assertEqual(item["value"]["unknown"], item["unknown"])
        self.assertNotEqual(item["value"], 0)
        self.assertEqual(synth.report["github"]["years"]["2024"]["value"], 2124)

    def test_403_is_rate_limited_unknown_and_disables_source(self):
        synth = self._snapshot({"github-search-2026-julnov": (403, b'{"message":"Forbidden"}', {})})
        item = synth.report["github"]["years"]["2026"]
        self.assertIn("rate_limited", item["unknown"])
        self.assertIn("unknown", item["value"])
        # T01 source record for a 403 source is disabled, never claimed enabled
        t01 = history.taste.validate_snapshot
        records = os.path.join(synth.dir, "records")
        history.emit_records(synth.dir, synth.manifest, synth.raw, synth.report)
        src = json.load(open(os.path.join(records, "sources", "github-search-2026-julnov.json"), encoding="utf-8"))
        self.assertFalse(src["enabled"])
        obs = json.load(open(os.path.join(records, "observations", "O-taste-github-glassmorphism-2026-julnov.json"), encoding="utf-8"))
        self.assertIn("unknown", obs["value"])
        self.assertTrue(t01(records)["digest"])

    def test_incomplete_results_is_unknown_never_zero(self):
        synth = self._snapshot({"github-search-2024-julnov": (200, _github_body(total=371, incomplete=True), {})})
        item = synth.report["github"]["years"]["2024"]
        self.assertEqual(item["incomplete_results"], True)
        self.assertEqual(item["total_count"], 371)
        self.assertIn("incomplete_results", item["unknown"])
        self.assertIn("unknown", item["value"])
        self.assertNotEqual(item["value"], 0)

    def test_missing_november_day_is_unknown_never_zero(self):
        timeline = _chrome_rows(2024, drop={15}) + _chrome_rows(2025) + _chrome_rows(2026)
        synth = self._snapshot({"chrome-timeline-508": (200, json.dumps(timeline).encode("utf-8"), {"date": "x"})})
        item = synth.report["chrome"]["years"]["2024"]
        self.assertEqual(item["days_present"], 29)
        self.assertEqual(item["missing_days"], ["2024-11-15"])
        self.assertIn("missing_days", item["unknown"])
        self.assertIsNone(item["value_percent"])
        self.assertIsNone(item["rounded_2dp"])
        self.assertEqual(synth.report["chrome"]["years"]["2025"]["rounded_2dp"], 25.0)
        # emitted observation is unknown, not 0
        history.emit_records(synth.dir, synth.manifest, synth.raw, synth.report)
        obs = json.load(open(os.path.join(synth.dir, "records/observations/O-taste-chrome-backdrop-filter-2024-nov.json"), encoding="utf-8"))
        self.assertIn("unknown", obs["value"])
        self.assertNotEqual(obs["value"], 0)

    def test_empty_response_is_unknown_never_zero(self):
        synth = self._snapshot({"chrome-timeline-508": (200, b"", {}),
                                "github-search-2025-julnov": (200, b"", {})})
        report = synth.report
        for year in ("2024", "2025", "2026"):
            self.assertIn("unknown", report["chrome"]["years"][year])
            self.assertIsNone(report["chrome"]["years"][year]["value_percent"])
        self.assertIn("unknown", report["github"]["years"]["2025"]["value"])
        self.assertIn("empty_response", report["github"]["years"]["2025"]["unknown"])

    def test_renamed_property_is_refused_as_unknown(self):
        renamed = _chrome_rows(2024, name="backdrop-filter-v2") + _chrome_rows(2025, name="backdrop-filter-v2") + _chrome_rows(2026, name="backdrop-filter-v2")
        synth = self._snapshot({"chrome-timeline-508": (200, json.dumps(renamed).encode("utf-8"), {})})
        tl = synth.report["chrome"]["timeline"]
        self.assertEqual(tl["status"], "unknown")
        self.assertIn("property_name_mismatch", tl["reason"])
        self.assertIn("核对属性名", tl["reason"])
        for year in ("2024", "2025", "2026"):
            self.assertIn("unknown", synth.report["chrome"]["years"][year])
            self.assertIsNone(synth.report["chrome"]["years"][year]["value_percent"])

    def test_csspopularity_bucket_change_is_refused(self):
        synth = self._snapshot({"chrome-csspopularity": (200, json.dumps(_csspopularity(bucket=509)).encode("utf-8"), {})})
        self.assertIn("bucket_id_mismatch", synth.report["chrome"]["csspopularity"]["reason"])
        self.assertEqual(synth.report["chrome"]["timeline"]["status"], "unknown")
        self.assertIn("bucket_id_mismatch", synth.report["chrome"]["timeline"]["reason"])

    def test_structure_change_missing_day_percentage_is_unknown(self):
        timeline = _chrome_rows(2024, skip_field=True) + _chrome_rows(2025) + _chrome_rows(2026)
        synth = self._snapshot({"chrome-timeline-508": (200, json.dumps(timeline).encode("utf-8"), {})})
        item = synth.report["chrome"]["years"]["2024"]
        self.assertIn("structure_change", item["unknown"])
        self.assertIsNone(item["value_percent"])
        self.assertEqual(synth.report["chrome"]["years"]["2025"]["rounded_2dp"], 25.0)

    def test_structure_change_missing_total_count_is_unknown(self):
        synth = self._snapshot({"github-search-2024-julnov": (200, b'{"incomplete_results":false}', {})})
        item = synth.report["github"]["years"]["2024"]
        self.assertIn("structure_change", item["unknown"])
        self.assertIn("unknown", item["value"])

    def test_failed_fetch_keeps_previous_value_and_marks_stale(self):
        good = SyntheticSnapshot()
        self.addCleanup(good.close)
        previous = {"manifest": good.manifest, "raw": good.raw}
        responses = make_responses(**{"github-search-2025-julnov": (503, b"", {})})
        synth = SyntheticSnapshot(responses, previous=previous)
        self.addCleanup(synth.close)
        entry = {e["id"]: e for e in synth.manifest["sources"]}["github-search-2025-julnov"]
        self.assertTrue(entry["stale"])
        self.assertEqual(entry["stale_reason"], "http_503")
        self.assertEqual(entry["http_status"], 200)
        self.assertEqual(entry["sha256"], good.manifest["sources"][3]["sha256"])
        self.assertEqual(synth.report["github"]["years"]["2025"]["total_count"], 2125)
        self.assertTrue(synth.report["github"]["years"]["2025"]["stale"])

    def test_drift_reports_changes_without_overwriting_locked_snapshot(self):
        before = {}
        for name in ("manifest.json", "expected.json"):
            before[name] = taste.sha256_hex(open(os.path.join(SNAPSHOT, name), "rb").read())
        raw_before = taste.sha256_hex(open(os.path.join(SNAPSHOT, "raw", "github-search-2024-julnov.json.txt"), "rb").read())
        changes = {
            "github-search-2024-julnov": (200, _github_body(total=999), {}),
            "github-search-2025-julnov": (429, b"{}", {}),
        }
        result = history.drift(SNAPSHOT, fetcher=fake_fetcher(make_responses(**changes)),
                               sleep=lambda s: None, now=lambda: "2026-12-24T00:00:00Z")
        self.assertTrue(result["changed"])
        self.assertEqual(result["changes"]["github"]["2024"]["locked_total_count"], 371)
        self.assertEqual(result["changes"]["github"]["2024"]["live_total_count"], 999)
        self.assertTrue(result["changes"]["github"]["2024"]["changed"])
        self.assertIn("rate_limited", result["changes"]["github"]["2025"]["live_unknown"])
        self.assertTrue(result["changes"]["chrome"]["2024"]["changed"])  # synthetic timeline value 25.0 vs 22.23
        for name, digest in before.items():
            self.assertEqual(taste.sha256_hex(open(os.path.join(SNAPSHOT, name), "rb").read()), digest)
        self.assertEqual(taste.sha256_hex(open(os.path.join(SNAPSHOT, "raw", "github-search-2024-julnov.json.txt"), "rb").read()), raw_before)

    def test_sanitizer_drops_items_and_keeps_aggregates(self):
        body = _github_body(total=42, incomplete=False, items=[{"full_name": "x/y", "owner": {"login": "x"}}])
        stripped = history._sanitize_github_body(body)
        doc = json.loads(stripped[0].decode("utf-8"))
        self.assertEqual(doc["total_count"], 42)
        self.assertEqual(doc["items"], [])
        self.assertEqual(stripped[1], 1)

    def test_chrome_median_is_ratio_times_100_and_not_zero_filled(self):
        result = history.compute_chrome_year(2024, _chrome_rows(2024, value=0.2223), None)
        self.assertEqual(result["rounded_2dp"], 22.23)
        self.assertEqual(result["days_present"], 30)
        empty = history.compute_chrome_year(2024, [], None)
        self.assertIn("missing_days", empty["unknown"])
        self.assertIsNone(empty["value_percent"])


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
        if result.wasSuccessful():
            print("ok - %s" % case.id().split(".")[-1])
        else:
            failed += 1
            for _, trace in result.failures + result.errors:
                print("not ok - %s\n%s" % (case.id().split(".")[-1], trace))
    print("taste history tests: %d/%d passed" % (total - failed, total))
    return 0 if failed == 0 else 1


if __name__ == "__main__":
    raise SystemExit(main())

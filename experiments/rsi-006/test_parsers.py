#!/usr/bin/env python3
"""Tests for what the RSI-006 scripts read from `harness prove` and from the gate.

Run: python3 experiments/rsi-006/test_parsers.py

- The receipt `harness prove` prints, in both forms: `E-... PASS ...` (the recorded logs,
  before aa99375) and `... (E-...) PASS ...` (since). An id the parser misses empties a
  lane's evidence id, and the lane is then never a qualified delivery.
- The gate's output, in both shapes: cargo's `Running` / `test result` lines (the gate
  until 2026-12-23) and scripts/rust-test.sh's `ok|FAILED <part> (Ns)` lines (since).
- `summarize` still computes the committed metrics from the committed records, and by
  default writes beside the records, not onto the committed metrics file.

Fixtures (testdata/):
- gate-cargo.log: the `Finished` line of experiments/sell-05/results/full-attempt-lane-a.log
  and the recorded cargo-gate lines of experiments/sell-03/results/verify-main-summary.txt
  (its grep line numbers taken off).
- gate-rust-test.log: the output of `make verify` in this repository at main ec499cd on
  2026-12-24, as it came (one unit shard failed, so it has a failure log too).

Standard library only; writes only to temporary directories.
"""
import io
import json
import sys
import tempfile
import types
import unittest
from contextlib import redirect_stdout
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))

import verify_matrix as vm  # noqa: E402

RESULTS = HERE / "results"
CARGO_LOG = (HERE / "testdata" / "gate-cargo.log").read_text()
RUST_TEST_LOG = (HERE / "testdata" / "gate-rust-test.log").read_text()


def walk(value):
    if isinstance(value, dict):
        yield value
        for item in value.values():
            yield from walk(item)
    elif isinstance(value, list):
        for item in value:
            yield from walk(item)


class Receipt(unittest.TestCase):
    def test_the_recorded_receipts_still_parse(self):
        """Every `harness prove` output tail recorded on 2026-12-21 yields the id recorded with it."""
        checked = 0
        for line in (RESULTS / "results.jsonl").read_text().splitlines():
            for run in walk(json.loads(line)):
                if "log_tail" in run and "evidence" in run:
                    evidence, verdict, _ = vm.receipt_of(run["log_tail"])
                    self.assertEqual((evidence, verdict), (run["evidence"], run["verdict"]))
                    checked += 1
        self.assertEqual(checked, 3, "the serial control and the two concurrent lanes")

    def test_the_old_form(self):
        self.assertEqual(
            vm.receipt_of("E-20261221-dc5480 FAIL(101) 213.3s @4ab2164857  sh -c 'cd rust'"),
            ("E-20261221-dc5480", "FAIL(101)", 101))

    def test_the_current_form(self):
        cases = {
            "rsi-006-ev-fail — sh -c 'echo rsi-006-ev-fail; exit 3' (E-20261224-a7b994) FAIL(3) 2.0s @d8ab75cda2":
                ("E-20261224-a7b994", "FAIL(3)", 3),
            "rsi-006-con-r1-A — python3 gate_probe.py -- make verify (E-20261224-0f00ba) PASS 697.4s @8eee4dc238":
                ("E-20261224-0f00ba", "PASS", None),
            "make verify (E-20261224-123abc) TIMEOUT 2400.0s @8eee4dc238 +dirty":
                ("E-20261224-123abc", "TIMEOUT", None),
        }
        for text, expected in cases.items():
            self.assertEqual(vm.receipt_of(text), expected, text)

    def test_the_last_receipt_is_the_runs_own(self):
        """What the command printed comes first; the receipt is the last line."""
        out = ("E-20261220-aaaaaa PASS 1.0s @0000000000  an earlier run, echoed by the gate\n"
               "\nlabel — make verify (E-20261224-bbbbbb) FAIL(2) 5.0s @1111111111\n")
        self.assertEqual(vm.receipt_of(out), ("E-20261224-bbbbbb", "FAIL(2)", 2))

    def test_no_receipt(self):
        self.assertEqual(vm.receipt_of("harness: not inside a repository\n"), ("", "", None))
        self.assertEqual(vm.receipt_of(None), ("", "", None))


class CargoGate(unittest.TestCase):
    def test_phases_and_compile_time(self):
        phases = vm.phase_seconds(CARGO_LOG)
        self.assertEqual(phases["gate_format"], "cargo")
        self.assertEqual(phases["gate_phase_seconds"], {
            "bridge_tests": 0.0, "docs_tests": 1.4, "golden_tests": 154.95, "lib_tests": 1267.42})
        self.assertEqual(phases["phase_detail"]["lib_tests"]["passed"], 954)
        self.assertEqual(vm.compile_seconds(CARGO_LOG), 0.37)

    def test_the_golden_window_from_line_times(self):
        timed, t = [], 1000.0
        for line in CARGO_LOG.splitlines(keepends=True):
            timed.append((t, line))
            t += 10.0
        window = vm.phase_seconds(CARGO_LOG, timed)["golden_window"]
        # `Running tests/golden.rs` is the 8th line, the last `test result` the 11th.
        self.assertEqual(window, {"start_t": 1070.0, "end_t": 1100.0})


class RustTestGate(unittest.TestCase):
    def test_parts_and_areas(self):
        phases = vm.phase_seconds(RUST_TEST_LOG)
        self.assertEqual(phases["gate_format"], "rust-test.sh")
        self.assertEqual(len(phases["part_seconds"]), 55)
        self.assertEqual(phases["unit_tests"],
                         {"ran": 1364, "listed": 1364, "parts": 55, "failed_parts": 1})
        self.assertEqual(phases["failed_parts"], ["unit-5"])
        self.assertEqual(phases["part_seconds"]["golden"], 69)
        self.assertEqual(phases["part_seconds"]["rsi012"], 660)
        areas = phases["gate_phase_seconds"]
        # The eight unit shards: 135 + 104 + 107 + 78 + 115 + 59 + 68 + 62.
        self.assertEqual(areas["lib_tests"], 728)
        self.assertEqual(phases["phase_detail"]["lib_tests"],
                         {"seconds": 728, "parts": 8, "failed_parts": 1})
        self.assertEqual(areas["golden_tests"], 69)
        self.assertEqual(areas["docs_tests"], 12)
        self.assertEqual(areas["rest_tests"], 0)
        self.assertEqual(sum(d["parts"] for d in phases["phase_detail"].values()), 55)
        self.assertIn("layerfs::tests::a_name_needs_exactly_one_row_at_the_mount",
                      phases["failures"])

    def test_test_output_is_never_a_part(self):
        log = ("ok      golden (5s)\nFAILED  unit-1 (3s)\n\n==== unit-1 ====\n"
               "ok      printed-by-a-test (1s)\n\nunit tests: 9 of 9; parts: 2, 1 failed\n")
        phases = vm.phase_seconds(log)
        self.assertEqual(phases["part_seconds"], {"golden": 5, "unit-1": 3})

    def test_without_line_times_there_is_no_build_time(self):
        self.assertIsNone(vm.compile_seconds(RUST_TEST_LOG))
        self.assertIsNone(vm.phase_seconds(RUST_TEST_LOG)["golden_window"])

    def timed(self, start=1000.0, binary=12.0, queued=1.0, tests_build=30.0):
        """The log's lines at the moments they would arrive: the binary builds for `binary`
        seconds, the slot is free after `queued`, the test programs build for `tests_build`,
        then every part starts at once and its line comes when it ends."""
        timed, t, parts_from = [], start, None
        for line in RUST_TEST_LOG.splitlines(keepends=True):
            text = line.strip()
            m = vm.RUST_TEST_PART.match(line)
            if text.startswith("target/debug/harness queue run"):
                t = start + binary
            elif text == "sh scripts/rust-test.sh":
                t += queued
                parts_from = t + tests_build
            elif m:
                t = parts_from + int(m.group(3))
            timed.append((t, line))
        return timed

    def test_the_build_time_from_line_times(self):
        self.assertEqual(vm.compile_seconds(RUST_TEST_LOG, self.timed()), 42.0)
        # The wait for a place gate slot is not build time.
        self.assertEqual(vm.compile_seconds(RUST_TEST_LOG, self.timed(queued=300.0)), 42.0)

    def test_the_golden_window_and_overlap_from_line_times(self):
        a = vm.phase_seconds(RUST_TEST_LOG, self.timed())["golden_window"]
        self.assertEqual(a, {"start_t": 1043.0, "end_t": 1112.0})
        b = vm.phase_seconds(RUST_TEST_LOG, self.timed(start=1050.0))["golden_window"]
        self.assertEqual(vm.golden_overlap_seconds([{"golden_window": a}, {"golden_window": b}]),
                         19.0)


class Summarize(unittest.TestCase):
    def test_the_committed_metrics_come_from_the_committed_records(self):
        """summarize on results/full-gate-results.jsonl gives the committed numbers, and
        without --out it writes under --base, never onto results/full-gate-metrics.json."""
        committed_path = RESULTS / "full-gate-metrics.json"
        before = committed_path.read_bytes()
        committed = json.loads(before)
        real_sh = vm.sh

        def sh(*args, **kwargs):
            if args[:1] == ("sysctl",):  # macOS only; the machine block is not compared
                return types.SimpleNamespace(stdout="0", stderr="", returncode=0)
            return real_sh(*args, **kwargs)

        with tempfile.TemporaryDirectory() as base:
            (Path(base) / "verify-matrix.jsonl").write_text(
                (RESULTS / "full-gate-results.jsonl").read_text())
            vm.sh = sh
            try:
                with redirect_stdout(io.StringIO()):
                    [metrics] = vm.mode_summarize(types.SimpleNamespace(out=""), Path(base))
            finally:
                vm.sh = real_sh
            written = json.loads((Path(base) / "full-gate-metrics.json").read_text())
        self.assertEqual(committed_path.read_bytes(), before)
        self.assertEqual(written, metrics)
        for key in ("schema", "gate", "n", "runs", "other_experiments", "summary"):
            self.assertEqual(metrics[key], committed[key], key)
        by_mode = metrics["summary"]["by_mode"]
        self.assertEqual(by_mode["serial"]["qualified_deliveries"], 6)
        self.assertEqual(by_mode["serial"]["wait_minutes"]["mean"], 5.061)
        self.assertEqual(by_mode["concurrent"]["wait_minutes"]["mean"], 0.001)


if __name__ == "__main__":
    result = unittest.main(verbosity=2, exit=False).result
    total = result.testsRun
    bad = len(result.failures) + len(result.errors)
    print(f"rsi-006 parser tests: {total - bad}/{total} passed")
    sys.exit(1 if bad else 0)

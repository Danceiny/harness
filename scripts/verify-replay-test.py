"""Offline tests for the paired replay protocol. Run with python3 scripts/verify-replay-test.py."""
import contextlib
import io
import json
from pathlib import Path
import runpy
import tempfile
import unittest

replay = runpy.run_path(str(Path(__file__).with_name("verify-replay.py")))


def case(i):
    return dict(project="example", head=str(i + 1), base=str(i))


def run(arm, ns, i):
    return dict(start=dict(case(i), host="mac", toolchain="stable", cache_snapshot="snapshot",
                           entry="harness", command=arm),
                elapsed_ns=ns, exit=0,
                result=dict(checks={"unit": "pass", "fmt": "pass"}, evidence=arm,
                            fallback=None, remote_hit=False, stages_ms={"gate": ns / 1e6}))


def pairs():
    return [dict(sample=case(i), scenario="warm", order=replay["ARMS"][::(-1)**i],
                 original=run("original", 10000000, i), candidate=run("candidate", 1000000, i))
            for i in range(30)]


class Replay(unittest.TestCase):
    def test_p95_and_fallback_are_counted(self):
        rows = pairs()
        for row in rows[-2:]:
            row["candidate"]["elapsed_ns"] = 9000000
            row["candidate"]["result"]["fallback"] = "unknown input"
        stats = replay["summarize"](rows)
        self.assertTrue(stats["timing_target_met"])
        self.assertEqual(stats["candidate"]["p95_ms"], 9)
        self.assertEqual(stats["fallback_rate"], 2 / 30)

    def test_fail_closed(self):
        for mutation in ("miss", "red", "cold", "short", "missing_evidence"):
            with self.subTest(mutation=mutation):
                rows = pairs()
                if mutation == "miss":
                    del rows[0]["candidate"]["result"]["checks"]["unit"]
                elif mutation == "red":
                    rows[0]["original"]["exit"] = 1
                elif mutation == "cold":
                    rows[0]["candidate"]["start"]["cache_snapshot"] = "cold"
                elif mutation == "short":
                    rows.pop()
                else:
                    del rows[0]["candidate"]["result"]["evidence"]
                self.assertFalse(replay["summarize"](rows)["timing_target_met"])

    def test_projects_are_scored_independently(self):
        rows = pairs() + pairs()
        for row in rows[30:]:
            row["sample"]["project"] = "slow"
            row["candidate"]["elapsed_ns"] *= 2
        cases = [r["sample"] for r in rows]
        with contextlib.redirect_stdout(io.StringIO()) as out:
            self.assertEqual(replay["report"](cases, rows), 1)
        self.assertEqual([json.loads(line)["ratio"] for line in out.getvalue().splitlines()], [.1, .2])
        with self.assertRaises(ValueError):
            replay["report"](cases, rows[:-1])

    def test_bad_timing_and_wrong_revision(self):
        rows = pairs()
        rows[0]["candidate"]["result"]["stages_ms"]["gate"] = float("nan")
        self.assertFalse(replay["summarize"](rows)["timing_target_met"])
        rows[0]["candidate"]["start"]["base"] = "wrong"
        with self.assertRaisesRegex(ValueError, "another change"):
            replay["report"]([r["sample"] for r in rows], rows)

    def test_real_driver_calls(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            driver = root / "driver"
            driver.write_text("""#!/usr/bin/env python3
import json, os, sys
from pathlib import Path
req = json.load(sys.stdin)
assert Path(os.environ['HARNESS_HOME']).resolve() == Path.cwd()
marker = Path("prepared")
if sys.argv[1] == "prepare":
    marker.touch(exist_ok=False)
    print(json.dumps(dict(req["sample"], host="mac", toolchain="stable",
          cache_snapshot="seed", entry="direct", command="original")))
elif sys.argv[1] == "verify":
    assert marker.exists()
    print(json.dumps(dict(checks={"unit":"pass"}, evidence=req["arm"],
          fallback=None, remote_hit=False, stages_ms={"gate":1})))
else:
    marker.unlink()
""")
            driver.chmod(0o700)
            output = root / "pairs"
            cases = [case(0), case(1)]
            replay["pair"](cases, driver, "cold", output)
            rows = [json.loads(line) for line in output.read_text().splitlines()]
            self.assertEqual([r["order"][0] for r in rows], ["original", "candidate"])
            self.assertEqual(replay["summarize"](rows)["invalid"], 0)
            with self.assertRaises(FileExistsError):
                replay["pair"](cases, driver, "cold", output)


if __name__ == "__main__":
    unittest.main()

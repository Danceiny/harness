"""Offline tests for the paired replay protocol. Run with python3 scripts/verify-replay-test.py."""
import contextlib
import io
import json
import os
import subprocess
import sys
from unittest import mock
from pathlib import Path
import runpy
import re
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


native_checks = runpy.run_path(str(Path(__file__).with_name("verify-replay-driver.py")))["native_checks"]


class NativeInventory(unittest.TestCase):
    def test_backend_only_reuses_cacheable_checks(self):
        sample = dict(project="hotel-be", base="abc")
        plan = dict(base="abc", tier="T2", manual=[], uncovered=False,
                    checks=[dict(name="lint"), dict(name="config", always=True)])
        patterns = native_checks(sample, plan)
        self.assertRegex("CACHED lint tool 0.0s log=x", patterns["lint"])
        self.assertRegex("PASS   config tool 0.7s log=x", patterns["config"])
        self.assertNotRegex("CACHED config tool 0.0s log=x", patterns["config"])
        for change in [dict(base="def"), dict(manual=["operator"]), dict(uncovered=True),
                       dict(checks=[]), dict(checks=[dict(name="lint")]*2)]:
            with self.assertRaises(ValueError):
                native_checks(sample, dict(plan, **change))

    def test_frontend_requires_all_checks_and_current_sha(self):
        patterns = native_checks(dict(project="hotel-fe", head="abc"),
                                 [dict(id="browser"), dict(id="store.build")])
        self.assertEqual(set(patterns), {"browser", "store.build", "@gate"})
        self.assertTrue(re.fullmatch(patterns["@gate"], "Verified-Tier: FE-full PASS@abc"))
        self.assertFalse(re.fullmatch(patterns["@gate"], "Verified-Tier: FE-full PASS@abcd"))
        self.assertFalse(re.fullmatch(patterns["store.build"], "PASS storeXbuild exit=0 log=x"))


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



class DisposableDriver(unittest.TestCase):
    def setUp(self):
        scratch = tempfile.TemporaryDirectory()
        self.addCleanup(scratch.cleanup)
        self.root = Path(scratch.name).resolve()
        self.driver = Path(__file__).with_name("verify-replay-driver.py").resolve()
        patch = mock.patch.dict(os.environ, VERIFY_REPLAY_ROOT=str(self.root))
        patch.start()
        self.addCleanup(patch.stop)
        self.arm = {}
        self.cfg = dict(command=[sys.executable, "-c", "print('ok unit');print('ok fmt')"],
                        toolchain=[sys.executable, "--version"], checks={"unit": "ok unit", "fmt": "ok fmt"},
                        entry="direct", cache_snapshot="empty")
        for name in replay["ARMS"]:
            source = self.root / name
            source.mkdir()

            def git(*args, data=None):
                return subprocess.check_output(["git", *args], cwd=source, text=True, input=data,
                                               env=dict(PATH=os.environ["PATH"], HOME=str(self.root),
                                                        GIT_CONFIG_GLOBAL=os.devnull,
                                                        GIT_CONFIG_NOSYSTEM="1")).strip()

            git("init", "-q", "-b", "main")
            git("fast-import", "--quiet", data="""commit refs/heads/main
committer Test <test@example.invalid> 1000000000 +0000
data 4
base
M 100644 inline item
data 1
A

commit refs/heads/main
committer Test <test@example.invalid> 1000000001 +0000
data 4
edit
M 100644 inline item
data 1
B

done
""")
            git("read-tree", "HEAD")
            (source / "item").write_text("B")
            self.sample = dict(project="example", head=git("rev-parse", "HEAD"), base=git("rev-parse", "HEAD^"))
            arm = self.root / "example" / self.sample["head"] / "warm" / name
            (arm / "home").mkdir(parents=True)
            source.rename(arm / "repo")
            (arm / "fixture.json").write_text(json.dumps(self.cfg))
            self.arm[name] = arm

    def run_pair(self):
        output = self.root / "pairs"
        replay["pair"]([self.sample], self.driver, "warm", output)
        return json.loads(output.read_text())

    def test_real_gate_and_retained_evidence(self):
        row = self.run_pair()
        self.assertEqual(replay["summarize"]([row])["invalid"], 0)
        for name, directory in self.arm.items():
            evidence = directory / "evidence"
            actual = json.loads((evidence / "result.json").read_text())
            self.assertEqual(actual["result"], row[name]["result"])
            self.assertGreater(actual["result"]["stages_ms"]["gate"], 0)
            self.assertEqual(actual["result"]["matches"]["fmt"]["line"], 2)
            self.assertEqual(len(actual["result"]["log_sha256"]["evidence/gate.log"]), 64)
            self.assertEqual((evidence / "gate.log").read_text(), "ok unit\nok fmt\n")

    def test_missing_check_cannot_use_stale_log(self):
        arm = self.arm["candidate"]
        stale = arm / "home" / ".harness" / "output.log"
        stale.parent.mkdir()
        stale.write_text("ok fmt\n")
        self.cfg["command"][-1] = "print('ok unit')"
        (arm / "fixture.json").write_text(json.dumps(self.cfg))
        row = self.run_pair()
        self.assertEqual(row["candidate"]["result"]["checks"]["fmt"], "fail")
        self.assertEqual(replay["summarize"]([row])["discrepancies"], 1)

    def test_dirty_repo_refused_before_execution(self):
        arm = self.arm["original"]
        (arm / "repo" / "item").write_text("changed")
        with self.assertRaises(subprocess.CalledProcessError):
            self.run_pair()
        self.assertFalse((arm / "evidence").exists())


if __name__ == "__main__":
    unittest.main()

#!/usr/bin/env python3
"""Offline provider integration tests. Only use temporary homes and local fixtures."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

HERE = Path(__file__).resolve().parent


class Bridge(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.env = dict(PATH=os.environ["PATH"], HOME=tmp.name, HARNESS_HOME=tmp.name + "/home")
        reader = self.root / "reader"
        reader.write_text('''#!/usr/bin/env python3
import json, os, sys, time
case = os.environ["CASE"]
if case == "catalog":
    print(json.dumps(dict(status="success", probes={"cap-001":"private missing"},
                          data=dict(commands=[dict(path="private"),dict(path="private nested list")]))))
    sys.exit()
req = json.load(sys.stdin)
data = json.load(open(os.environ["SAMPLE"]))["demo-cloud"]
page = req["page"]
data.update(scope=req["scope"], at=int(os.environ["NOW"]), page=page, pages=2)
rows = data["rows"]
rows[0]["extra"] = "private"
if case == "duplicate": rows.append(rows[0])
if case == "missing": rows.pop()
if case == "source": rows[0]["source"] = "gateway"
if case == "raw": rows[0]["value"] = "private"
if case == "scope": data["scope"] = "scope-02"
if case == "stale": data["at"] -= 120
if case == "drift": data["generation"] += page
if case == "repeat": data["page"] = 1
if case == "error": sys.exit("private")
data["rows"] = rows[:5] if page == 1 else rows[5:]
print(json.dumps(data))
''')
        reader.chmod(0o700)
        self.env.update(INFRA_READER=str(reader), CATALOG_READER=str(reader),
                        INFRA_SCOPES="scope-01,scope-02", SAMPLE=str(HERE / "sample.json"))

    def call(self, case, provider="infra", **extra):
        import time
        req = dict(v=1, op="identify", deadline_s=20, instance="scope-01")
        req.update(extra)
        proc = subprocess.run([HERE / (provider + ".py")], input=json.dumps(req), text=True,
                              capture_output=True, check=True, cwd=self.root,
                              env=dict(self.env, CASE=case, NOW=str(int(time.time()))))
        self.assertNotIn("private", proc.stdout + proc.stderr)
        return json.loads(proc.stdout)

    def test_scope_and_snapshot(self):
        self.assertEqual(len(self.call("ok")["facts"]), 15)
        self.assertEqual(self.call("ok", keys=["config.*"])["facts"],
                         {"config.flag": {"value": "on", "version": "42"}})
        for case in ("scope", "stale", "raw", "source", "missing", "duplicate",
                     "error", "drift", "repeat"):
            with self.subTest(case=case):
                reply = self.call(case, keys=["net.*"])
                self.assertEqual(reply["code"], "unavailable")
                self.assertNotIn("facts", reply)
        self.assertEqual(self.call("ok", instance="")["code"], "refused")
        self.assertEqual(self.call("ok", op="prepare")["code"], "unsupported")
        self.assertEqual(self.call("ok", deadline_s=0)["code"], "unavailable")
        del self.env["INFRA_READER"]
        self.assertEqual(self.call("ok")["code"], "invalid")

    def test_profiles(self):
        del self.env["INFRA_READER"], self.env["INFRA_SCOPES"]
        self.env["INFRA_DEMO"] = "1"
        seen = set()
        for profile in ("network", "state", "runtime", "edge"):
            self.env["INFRA_PROFILE"] = profile
            facts = self.call("ok", instance="demo-site")["facts"]
            self.assertTrue(facts)
            self.assertTrue(seen.isdisjoint(facts))
            seen.update(facts)
        del self.env["INFRA_PROFILE"]
        self.assertEqual(seen, set(self.call("ok", instance="demo-site")["facts"]))

    def test_catalog(self):
        facts = self.call("catalog", "cli-catalog", instance="local")["facts"]
        self.assertEqual(facts["client.catalog.cap-001"]["value"], "no")
        self.assertEqual(facts["client.catalog.branches"]["value"], "1")
        self.assertEqual(facts["client.catalog.hint.discover-review"]["value"], "1")

    def test_conform(self):
        env = dict(self.env, INFRA_DEMO="1", CASE="catalog")
        del env["INFRA_READER"], env["INFRA_SCOPES"]
        subprocess.run(["git", "init", "-q"], cwd=self.root, env=env, check=True)
        dest = self.root / ".harness/providers"
        dest.mkdir(parents=True)
        (dest.parent / "project.toml").write_text('[project]\nid="example"\nname="example"\n')
        for name in ("infra", "cli-catalog"):
            for suffix in (".py", ".toml"):
                shutil.copy(HERE / (name + suffix), dest)
            shutil.copy(HERE / "sample.json", dest)
            p = subprocess.run(["harness", "testbed", "conform", name], cwd=self.root,
                               env=env, text=True, capture_output=True)
            self.assertIn("L1 passed", p.stdout, p.stdout + p.stderr)
            self.assertIn("not attempted: the manifest does not list prepare, claim, unclaim", p.stdout)
            self.assertIn(p.returncode, (0, 1))


if __name__ == "__main__":
    unittest.main()

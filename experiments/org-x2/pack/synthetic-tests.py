#!/usr/bin/env python3
"""Run the shared candidate's synthetic cases (version 2) against approval-gap.py in temp directories.

Synthetic only: invented paths (notes/, acks/) and names (alpha, beta, gamma, delta, omega). Standard library
only; never touches a real home or repository.

Usage: python3 synthetic-tests.py [--checker PATH] [--cases PATH] [--json]
Exit 0 when every case matches its expected exit code, 1 otherwise.
"""
import argparse
import json
import pathlib
import subprocess
import sys
import tempfile

HERE = pathlib.Path(__file__).resolve().parent
BASE_POLICY = json.loads((HERE / "policy.example.json").read_text(encoding="utf-8"))


def run_case(checker, case):
    with tempfile.TemporaryDirectory(prefix="syn-gap-") as tmp:
        root = pathlib.Path(tmp)
        for rel, text in case["files"].items():
            path = root / rel
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(text, encoding="utf-8")
        policy = dict(BASE_POLICY)
        policy.update(case.get("policy", {}))
        policy_path = root / "policy.json"
        policy_path.write_text(json.dumps(policy), encoding="utf-8")
        proc = subprocess.run(
            [sys.executable, str(checker), "--policy", str(policy_path), "--repo", str(root)] + list(case.get("args", [])),
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            universal_newlines=True,
        )
        return proc.returncode, (proc.stdout + proc.stderr).strip()


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--checker", default=str(HERE / "approval-gap.py"))
    parser.add_argument("--cases", default=str(HERE / "synthetic-cases.json"))
    parser.add_argument("--json", action="store_true")
    args = parser.parse_args(argv)
    doc = json.loads(pathlib.Path(args.cases).read_text(encoding="utf-8"))
    results = []
    for case in doc["cases"]:
        code, out = run_case(args.checker, case)
        results.append({"id": case["id"], "expected": case["expected_exit"], "actual": code, "ok": code == case["expected_exit"], "output": out[:200]})
    failed = [r["id"] for r in results if not r["ok"]]
    if args.json:
        print(json.dumps({"schema": "harness.rsi012.synthetic-tests/v1", "cases": results, "passed": len(results) - len(failed), "total": len(results)}, indent=2, sort_keys=True))
    else:
        for r in results:
            print("%s - %s (expected exit %d, got %d)" % ("ok" if r["ok"] else "not ok", r["id"], r["expected"], r["actual"]))
        print("synthetic tests: %d/%d passed" % (len(results) - len(failed), len(results)))
    return 0 if not failed else 1


if __name__ == "__main__":
    sys.exit(main())

#!/usr/bin/env python3
"""V06 (#128): run the handoff scenarios between two isolated directories.

For each scenario one fresh Python process exports in its own temporary directory, that
directory is deleted, and a second fresh process replays in another one. The receiver gets
the package, separately held pins and a simulated runtime map; it never gets the holdout.

Two Python processes are two isolated directories. They are NOT two machines or two agent
tools: every record says `cross_tool: unverified`. Runtime, clock and ids are simulated.

Writes verifier/results/handoff.json (deterministic) and prints one assertable last line:
  idv-handoff-ok scenarios=6 matched=6/6 cross_tool=unverified
"""
import argparse
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

VERIFIER_DIR = Path(__file__).resolve().parent
IDV_DIR = VERIFIER_DIR.parent
RESULTS = VERIFIER_DIR / "results" / "handoff.json"
sys.path.insert(0, str(IDV_DIR))

import fixture  # noqa: E402
from pilot import digest  # noqa: E402

EXPORTER_FILES = ("pilot.py", "contract.json", "fixture.py", "handoff.py")
RECEIVER_FILES = EXPORTER_FILES + ("verifier/probe.py",)
# scenario: (expected result, expected reason, expected recheck)
SCENARIOS = {
    "clean-replay": ("pass", "fresh-observations", []),
    "version-changed": ("fail", "fresh-observations", ["api", "quote"]),
    "tampered-package": ("refused", "part-digest", None),
    "swapped-package": ("refused", "package-pin", None),
    "probe-unreachable": ("insufficient", "probe-unreachable", ["web", "api", "quote"]),
    "no-second-executor": ("unverified", "no-second-executor", None),
}


def isolated(files, inputs, args):
    """Run handoff.py in a fresh directory holding only these files.

    Returns (exit code, stdout, {file name: text} left in the directory)."""
    with tempfile.TemporaryDirectory(prefix="idv-handoff-") as tmp:
        root = Path(tmp)
        for name in files:
            (root / name).parent.mkdir(exist_ok=True)
            shutil.copyfile(IDV_DIR / name, root / name)
        for name, value in inputs.items():
            (root / name).write_text(json.dumps(value))
        done = subprocess.run([sys.executable, "-B", "-I", "handoff.py", *args], cwd=tmp,
                              env={"PATH": os.defpath, "HOME": tmp, "HARNESS_HOME": tmp},
                              capture_output=True, text=True)
        if done.stderr:
            raise RuntimeError("handoff.py failed: %s" % done.stderr.strip())
        left = {str(path.relative_to(root)): path.read_text()
                for path in sorted(root.rglob("*")) if path.is_file()}
    return done.returncode, done.stdout, left


def export(claim, manifest):
    _, out, left = isolated(EXPORTER_FILES, {"claim.json": claim, "manifest.json": manifest},
                            ["export", "--claim", "claim.json", "--manifest", "manifest.json",
                             "--now", "1000", "--executor", "end-a", "--out", "package.json"])
    return json.loads(left["package.json"]), out.strip()


def run_scenario(name):
    claim = json.loads((IDV_DIR / "samples" / "claim-v2-pass.json").read_text())
    manifest = json.loads((IDV_DIR / "samples" / "manifest.json").read_text())
    frozen = json.loads((VERIFIER_DIR / "frozen-contract.json").read_text())
    package, package_digest = export(claim, manifest)
    pins = {"contract": frozen["pin"], "manifest": digest(manifest), "package": package_digest}
    runtime = dict(manifest["targets"])
    if name == "version-changed":
        runtime["api"] = fixture.revisions()["api_old"]
    elif name == "tampered-package":
        package["history"]["result"] = "fail"
    elif name == "swapped-package":  # consistent in itself, but not the package that was sent
        package, _ = export(dict(claim, builder="someone-else"), manifest)
    inputs = {"package.json": package, "pins.json": pins}
    if name != "probe-unreachable":
        inputs["runtime.json"] = runtime
    args = ["--package", "package.json", "--pins", "pins.json"]
    if name == "no-second-executor":
        args = ["import"] + args
    else:
        args = ["replay"] + args + ["--runtime", "runtime.json", "--now", "5000",
                                    "--executor", "end-b"]
    code, out, left = isolated(RECEIVER_FILES, inputs, args)
    record = json.loads(out)
    result, reason, recheck = SCENARIOS[name]
    matched = (record["result"] == result and record["reason"] == reason
               and (record["report"] or {}).get("recheck") == recheck
               and code == (0 if result == "pass" else 1)
               and record["cross_tool"]["status"] == "unverified")
    return {"id": name, "expected": {"result": result, "reason": reason, "recheck": recheck},
            "matched": matched, "receiver_files": sorted(left), "record": record}


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--no-write", action="store_true")
    args = parser.parse_args(argv)
    rows = [run_scenario(name) for name in SCENARIOS]
    matched = sum(row["matched"] for row in rows)
    doc = {"schema": "idv.handoff-results/v1", "scenarios": rows,
           "matched": matched, "total": len(rows), "cross_tool": "unverified",
           "scope": "two fresh Python processes in two temporary directories on one machine; "
                    "simulated runtime, clock and ids; not two machines or two agent tools"}
    if not args.no_write:
        RESULTS.write_text(json.dumps(doc, indent=2, sort_keys=True) + "\n")
    for row in rows:
        print("%s - %s result=%s reason=%s" % ("ok" if row["matched"] else "MISMATCH", row["id"],
                                               row["record"]["result"], row["record"]["reason"]))
    ok = matched == len(rows)
    print("idv-handoff-%s scenarios=%d matched=%d/%d cross_tool=unverified"
          % ("ok" if ok else "failed", len(rows), matched, len(rows)))
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())

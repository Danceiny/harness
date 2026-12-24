#!/usr/bin/env python3
"""V05 (#127): two-round offline blind test over the 12 verifier holdout cases.

The verifier owns this file, the holdout cases and the answer key. Each round runs in a
fresh, isolated executor directory that contains only the executor-side files (pilot.py,
contract.json, fixture.py, and a thin stdin/stdout driver): no verifier/, no cases, no
answer key. Round 2 re-evaluates from scratch in a second fresh process, so nothing
carries over. All 24 verdicts must match the answer key and both rounds must agree;
otherwise the pilot stops with a non-zero exit.

This is an offline synthetic blind test: identities, clock and probe are simulated. It is
not a real independent acceptance sign-off.

Writes verifier/results/blind-round1.json, blind-round2.json, blind-summary.json and
repair.json (deterministic, no wall clock), and prints one assertable last line:
  idv-blind-ok cases=12 rounds=2 hits=24/24
"""
from __future__ import annotations

import argparse
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

VERIFIER_DIR = Path(__file__).resolve().parent
IDV_DIR = VERIFIER_DIR.parent
HOLDOUT_DIR = VERIFIER_DIR / "holdout"
RESULTS_DIR = VERIFIER_DIR / "results"
sys.path.insert(0, str(IDV_DIR))

from pilot import digest  # noqa: E402

EXECUTOR_FILES = ("pilot.py", "contract.json", "fixture.py")

DRIVER = '''"""Isolated executor-side driver: evaluate only, no verifier files present."""
import json
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import pilot  # noqa: E402


def main():
    payload = json.load(sys.stdin)
    out = {"reports": [], "rechecks": []}
    for job in payload.get("jobs", []):
        if job.get("mode") == "recheck":
            report = pilot.recheck_only(job["report"], job["claim"], job["contract"],
                                        tuple(job["pins"]), job["now"],
                                        manifest=job.get("manifest"))
            out["rechecks"].append(report)
            continue
        report = pilot.evaluate(job["claim"], job["contract"], tuple(job["pins"]),
                                job["now"], manifest=job.get("manifest"))
        out["reports"].append(report)
    json.dump(out, sys.stdout, sort_keys=True)


if __name__ == "__main__":
    main()
'''


def _sha_of(value):
    return digest(value)


def make_sandbox(parent, extra_files=()):
    """A directory holding only the executor-side files (never verifier/)."""
    sandbox = Path(parent) / "executor"
    sandbox.mkdir(parents=True, exist_ok=True)
    for name in EXECUTOR_FILES:
        shutil.copyfile(IDV_DIR / name, sandbox / name)
    for path in extra_files:
        src = Path(path)
        shutil.copyfile(src, sandbox / src.name)
    (sandbox / "executor_run.py").write_text(DRIVER)
    return sandbox


def run_executor(sandbox, payload, python=None):
    """Run the executor driver in a fresh isolated interpreter. No answers are passed in."""
    proc = subprocess.run(
        [python or sys.executable, "-B", "-I", str(Path(sandbox) / "executor_run.py")],
        input=json.dumps(payload), capture_output=True, text=True,
    )
    if proc.returncode != 0:
        raise RuntimeError("executor sandbox failed: %s" % proc.stderr.strip())
    return json.loads(proc.stdout)


def load_holdout():
    cases = json.loads((HOLDOUT_DIR / "cases.json").read_text())
    key = json.loads((HOLDOUT_DIR / "answer-key.json").read_text())
    contract = json.loads((IDV_DIR / "contract.json").read_text())
    return cases["cases"], key["cases"], contract


def pick(report):
    """The fields the answer key compares."""
    checks = report.get("checks") or {}
    return {
        "result": report.get("result"),
        "recheck": list(report.get("recheck", [])),
        "failing_checks": [k for k in ("web", "api", "quote")
                           if checks.get(k, {}).get("result") == "fail"],
        "checks": {k: checks[k]["result"] for k in checks},
        "reasons": {k: checks[k]["reason"] for k in checks},
        "reason": report.get("reason"),
    }


def matches(expected, got):
    return all(expected.get(field) == got.get(field)
               for field in ("result", "recheck", "failing_checks", "checks", "reasons", "reason"))


def build_jobs(cases, frozen_contract):
    """The executor-visible payload for each case: contract, pins, claim, now, manifest.

    No answer, no case `kind`, no holdout note is passed to the executor side. The pins are
    the frozen contract digest and the manifest digest (never derived from the claim).
    """
    pins = [_sha_of(frozen_contract)]
    jobs = []
    for case in cases:
        manifest = case["manifest"]
        job = {
            "id": case["id"],
            "claim": case["claim"],
            "contract": case.get("contract_override", frozen_contract),
            "pins": pins + [_sha_of(manifest)],
            "now": case["now"],
            "manifest": manifest,
        }
        jobs.append(job)
    return jobs


def one_round(round_number, cases, key, frozen_contract, python=None):
    with tempfile.TemporaryDirectory(prefix="idv-blind-r%d-" % round_number) as tmp:
        sandbox = make_sandbox(tmp)
        # Prove the isolated executor directory has no verifier material.
        listing = sorted(p.name for p in sandbox.iterdir())
        assert "verifier" not in listing and "cases.json" not in listing, listing
        jobs = build_jobs(cases, frozen_contract)
        out = run_executor(sandbox, {"jobs": jobs}, python=python)
    by_key = {row["id"]: row for row in key}
    rows = []
    hits = 0
    for job, report in zip(jobs, out["reports"]):
        got = pick(report)
        want = by_key[job["id"]]["expected"]
        ok = matches(want, got)
        hits += 1 if ok else 0
        rows.append({"id": job["id"], "hit": ok,
                     "expected": {f: want.get(f) for f in ("result", "recheck", "failing_checks", "reason")},
                     "got": got,
                     "report": report})
    doc = {"schema": "idv.blind-round/v1", "round": round_number, "cases": rows,
           "hits": hits, "total": len(rows)}
    return doc, out


def repair_scenario(cases, contract, python=None):
    """After the round-1 wrong-API-revision failure, fix the deployment to the target and
    recheck only the affected checks (api, quote), keeping the first failure record."""
    case = next(c for c in cases if c["id"] == "H04-wrong-api-revision")
    manifest = case["manifest"]
    with tempfile.TemporaryDirectory(prefix="idv-repair-") as tmp:
        sandbox = make_sandbox(tmp, extra_files=[VERIFIER_DIR / "probe.py"])
        first = run_executor(sandbox, {"jobs": [{
            "id": case["id"], "claim": case["claim"], "contract": contract,
            "pins": [_sha_of(contract), _sha_of(manifest)], "now": case["now"],
            "manifest": manifest}]}, python=python)["reports"][0]
        assert first["result"] == "fail", first
        assert first["recheck"] == ["api", "quote"], first["recheck"]
        # The deployment is fixed to the pinned target; the independent probe re-reads it
        # from the fixed runtime map (the simulated deployment). Its rows go in unchanged.
        probed = subprocess.run(
            [python or sys.executable, "-B", str(VERIFIER_DIR / "probe.py"),
             "--runtime", json.dumps(manifest["targets"]), "--at", "2000"],
            capture_output=True, text=True)
        if probed.returncode != 0:
            raise RuntimeError("probe failed: %s" % probed.stderr.strip())
        fresh = dict(case["claim"], observations=json.loads(probed.stdout)["observations"])
        recheck = run_executor(sandbox, {"jobs": [{
            "mode": "recheck", "report": first, "claim": fresh, "contract": contract,
            "pins": [_sha_of(contract), _sha_of(manifest)], "now": 2000,
            "manifest": manifest}]}, python=python)["rechecks"][0]
    ok = (recheck["result"] == "pass"
          and recheck.get("recheck") == []
          and recheck.get("rechecked") == ["api", "quote"]
          and recheck.get("checks", {}).get("web", {}).get("result") == "pass"
          and recheck.get("first_failure", {}).get("result") == "fail"
          and recheck.get("first_failure", {}).get("recheck") == ["api", "quote"]
          and first.get("first_failure") is None
          and first["checks"]["api"]["result"] == "fail")
    return {"schema": "idv.repair/v1", "case": case["id"], "ok": ok,
            "first_failure": recheck.get("first_failure"),
            "rechecked": recheck.get("rechecked"),
            "final": pick(recheck),
            "unchanged_checks": {k: recheck["checks"][k]["result"] == first["checks"][k]["result"]
                                 for k in ("web",)},
            "rechecked_at": recheck["at"],
            "observed": {k: recheck["checks"][k]["observed"] for k in recheck["rechecked"]}}


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--python", default=None, help="interpreter for the executor sandbox")
    parser.add_argument("--out-dir", default=str(RESULTS_DIR))
    parser.add_argument("--no-write", action="store_true")
    args = parser.parse_args(argv)
    cases, key, contract = load_holdout()
    if len(cases) != 12 or len(key) != 12:
        print("idv-blind-failed reason=holdout-size cases=%d key=%d" % (len(cases), len(key)),
              file=sys.stderr)
        return 1
    kinds = {}
    for row in key:
        kinds[row["kind"]] = kinds.get(row["kind"], 0) + 1
    if kinds != {"valid": 3, "error": 3, "insufficient": 6}:
        print("idv-blind-failed reason=holdout-composition %r" % kinds, file=sys.stderr)
        return 1
    round1, _ = one_round(1, cases, key, contract, args.python)
    round2, _ = one_round(2, cases, key, contract, args.python)
    by_id_1 = {row["id"]: row for row in round1["cases"]}
    by_id_2 = {row["id"]: row for row in round2["cases"]}
    disagreements = []
    for case_id in by_id_1:
        if by_id_1[case_id]["got"] != by_id_2[case_id]["got"]:
            disagreements.append(case_id)
    agreement = not disagreements
    repair = repair_scenario(cases, contract, args.python)
    total_hits = round1["hits"] + round2["hits"]
    total = round1["total"] + round2["total"]
    summary = {
        "schema": "idv.blind-summary/v1",
        "cases": len(cases), "rounds": 2,
        "hits": total_hits, "total": total,
        "round1_hits": round1["hits"], "round2_hits": round2["hits"],
        "agreement": agreement, "disagreements": disagreements,
        "repair": {"ok": repair["ok"], "case": repair["case"],
                   "rechecked": repair["rechecked"], "final_result": repair["final"]["result"]},
        "rows": [{"id": case_id, "hit": by_id_1[case_id]["hit"] and by_id_2[case_id]["hit"],
                  "expected": by_id_1[case_id]["expected"],
                  "round1": {f: by_id_1[case_id]["got"][f] for f in ("result", "recheck", "failing_checks", "reason")},
                  "round2": {f: by_id_2[case_id]["got"][f] for f in ("result", "recheck", "failing_checks", "reason")}}
                 for case_id in by_id_1],
        "scope": "offline synthetic holdout; simulated probe, identities and clock; not a real acceptance sign-off",
    }
    ok = (round1["hits"] == 12 and round2["hits"] == 12 and agreement and repair["ok"])
    if not args.no_write:
        out = Path(args.out_dir)
        out.mkdir(parents=True, exist_ok=True)
        for name, doc in (("blind-round1.json", round1), ("blind-round2.json", round2),
                          ("blind-summary.json", summary), ("repair.json", repair)):
            (out / name).write_text(json.dumps(doc, ensure_ascii=False, indent=2, sort_keys=True) + "\n")
    for row in summary["rows"]:
        status = "ok" if row["hit"] else "MISMATCH"
        print("%s - %s expected=%s got=%s" % (status, row["id"], row["expected"]["result"],
                                              row["round1"]["result"]))
    print("repair %s case=%s rechecked=%s final=%s" % (
        "ok" if repair["ok"] else "FAILED", repair["case"],
        ",".join(repair["rechecked"] or []), repair["final"]["result"]))
    if not ok:
        print("idv-blind-failed hits=%d/%d agreement=%s repair=%s"
              % (total_hits, total, agreement, repair["ok"]), file=sys.stderr)
        return 1
    print("idv-blind-ok cases=%d rounds=2 hits=%d/%d" % (len(cases), total_hits, total))
    return 0


if __name__ == "__main__":
    sys.exit(main())

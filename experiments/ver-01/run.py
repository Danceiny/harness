"""VER-01 (#157) offline run: attribute the synthetic feedback stream and the IDV records.

    python3 -B experiments/ver-01/run.py --out results/report.json --repro-out results/repro.json
    python3 -B experiments/ver-01/run.py --idv --out results/idv-report.json

Offline, standard library only, no wall clock, no network, never the real home. The outputs are
deterministic for a given seed; `replay.sh` regenerates them and runs the tests.
"""
from __future__ import annotations

import argparse
from pathlib import Path
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))

from common import read_json, sha256_file, write_json_atomic  # noqa: E402
from attribution import assert_attribution_report, attribute  # noqa: E402
from idv_adapter import build as build_idv  # noqa: E402
from repro_cases import reproduce, repro_problems  # noqa: E402
import stream as synthetic  # noqa: E402

DEFAULT_SEED = 1
RULES = HERE / "rules.json"


def run_synthetic(seed, rules_path=RULES):
    data = synthetic.generate(seed)
    report = attribute(data)
    report["rules"] = {"path": "experiments/ver-01/rules.json", "sha256": sha256_file(rules_path)}
    report["provenance"] = {
        "kind": "synthetic-fixed-seed",
        "seed": seed,
        "note": "every value is invented from a fixed seed; not measured on real deliveries",
    }
    report["checks"] = {
        "report_problems": assert_attribution_report(report),
    }
    repro = {
        "schema": "ver01.repro-set/v1",
        "seed": seed,
        "cases": reproduce(data, report),
    }
    repro["checks"] = {"repro_problems": repro_problems(repro["cases"])}
    return report, repro


def run_idv(rules_path=RULES):
    data, provenance = build_idv()
    report = attribute(data)
    report["rules"] = {"path": "experiments/ver-01/rules.json", "sha256": sha256_file(rules_path)}
    report["provenance"] = dict(provenance, kind="idv-committed-records")
    report["checks"] = {
        "report_problems": assert_attribution_report(report),
    }
    return report


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--seed", type=int, default=DEFAULT_SEED)
    parser.add_argument("--idv", action="store_true", help="attribute the committed IDV records instead")
    parser.add_argument("--out", required=True)
    parser.add_argument("--repro-out", default=None)
    args = parser.parse_args(argv)
    if args.idv:
        report = run_idv()
        write_json_atomic(args.out, report)
        problems = report["checks"]["report_problems"]
    else:
        report, repro = run_synthetic(args.seed)
        write_json_atomic(args.out, report)
        problems = list(report["checks"]["report_problems"])
        if args.repro_out:
            write_json_atomic(args.repro_out, repro)
            problems += repro["checks"]["repro_problems"]
    if problems:
        for problem in problems:
            print("problem: %s" % problem, file=sys.stderr)
        return 1
    overall = report["overall"]
    print("ver01 %s seed=%s versions=%d feedback=%d deduped=%d errors=%d false_accept=%d false_reject=%d "
          "missing_evidence=%d requirement_change=%d unknown=%d" % (
              "idv" if args.idv else "synthetic", report["stream"].get("seed"),
              len(report["versions"]), overall["feedback_raw"], overall["feedback_deduped"],
              overall["verifier_errors"], overall["class_counts"]["false_accept"],
              overall["class_counts"]["false_reject"], overall["class_counts"]["missing_evidence"],
              overall["class_counts"]["requirement_change"], overall["class_counts"]["unknown"]))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())

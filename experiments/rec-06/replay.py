"""REC-06 (#424) offline replay: every sample through the judge, against the expectation written
in the sample, and against the results committed beside it.

    python3 -B replay.py                 # every sample; fails on any difference
    python3 -B replay.py --list          # the samples and what each expects
    python3 -B replay.py --sample NAME   # one sample's decision (or refusal), as JSON
    python3 -B replay.py --write         # rewrite results/replay.json (the only way to write)

Read-only unless `--write` is given: no network, no wall clock, no `harness` call, never the real
home. The last line is
    rec06-replay-ok samples=N accepted=A refused=R unjudged=U counterexamples=C
and the exit code is 0 only when every sample decided as its expectation says and the committed
results are what this run produced.
"""
import argparse
import json
import sys
from pathlib import Path

sys.dont_write_bytecode = True

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))

import decide  # noqa: E402

SAMPLES = HERE / "samples"
RESULTS = HERE / "results" / "replay.json"
SCHEMA_RESULTS = "harness.rec06.results/v1"
LAST_LINE = "rec06-replay-ok"


def judge(case):
    """A sample's decision document, or the refusal document when it is not judged."""
    try:
        return decide.decide(case)
    except decide.Refusal as refusal:
        return refusal.document()


def row_of(case):
    """What a sample decided, as one comparable row."""
    name = case.get("name", "?")
    result = judge(case)
    if result["schema"] == decide.SCHEMA_REFUSAL:
        return {"name": name, "outcome": "unjudged", "reason": result["reason"],
                "digest": decide.digest_of(result)}
    requirements = {item["id"]: item["met"] for item in result["requirements"]}
    return {
        "name": name,
        "outcome": result["verdict"],
        "effective_type": result["effective_type"],
        "classes": result["classes"],
        "reasons": sorted({finding["reason"] for finding in result["findings"]}),
        "requirements": {key: requirements[key] for key in sorted(requirements)},
        "digest": decide.digest_of(result),
    }


def differences(case, row):
    """Every way a row differs from what its sample expects."""
    expect = case["expect"]
    if "refused" in expect:
        if row["outcome"] != "unjudged":
            return ["expected not to be judged (%s), got %s" % (expect["refused"], row["outcome"])]
        return [] if row["reason"] == expect["refused"] else [
            "expected the refusal %s, got %s" % (expect["refused"], row["reason"])]
    problems = []
    if row["outcome"] == "unjudged":
        return ["expected the verdict %s, got no verdict (%s)" % (expect["verdict"], row["reason"])]
    for field in ("verdict", "effective_type", "classes"):
        if row[field if field != "verdict" else "outcome"] != expect[field]:
            problems.append("%s: expected %r, got %r" % (field, expect[field],
                                                         row[field if field != "verdict" else "outcome"]))
    if row["reasons"] != sorted(expect["reasons"]):
        problems.append("reasons: expected %r, got %r" % (sorted(expect["reasons"]), row["reasons"]))
    if row["requirements"] != expect["requirements"]:
        problems.append("requirements: expected %r, got %r" % (expect["requirements"],
                                                               row["requirements"]))
    return problems


def summary_of(row):
    if row["outcome"] == "unjudged":
        return "unjudged reason=%s" % row["reason"]
    text = "%s effective=%s classes=%s" % (row["outcome"], row["effective_type"],
                                           ",".join(row["classes"]) or "-")
    if row["reasons"]:
        text += " reasons=" + ",".join(row["reasons"])
    if row["requirements"]:
        text += " requirements=" + ",".join(
            "%s:%s" % (key, "met" if met else "unmet") for key, met in row["requirements"].items())
    return text


def samples():
    for path in sorted(SAMPLES.glob("*.json")):
        yield json.loads(path.read_text(encoding="utf-8"))


def replay():
    """Every sample's row, the differences from its expectation, and the counts."""
    rows, problems = [], []
    for case in samples():
        row = row_of(case)
        rows.append(row)
        for difference in differences(case, row):
            problems.append("%s: %s" % (row["name"], difference))
    return rows, problems


def results_document(rows):
    return {
        "schema": SCHEMA_RESULTS,
        "policy_digest": decide.digest_of(decide.load_policy()),
        "about": "What every sample decided when this file was written. A fresh replay must "
                 "produce it byte for byte; `--write` rewrites it after a deliberate change.",
        "samples": rows,
    }


def main(argv=None):
    parser = argparse.ArgumentParser(prog="replay.py", description=__doc__.splitlines()[0])
    parser.add_argument("--list", action="store_true", help="the samples and what each expects")
    parser.add_argument("--sample", help="one sample's decision, as JSON")
    parser.add_argument("--write", action="store_true", help="rewrite results/replay.json")
    parser.add_argument("--no-results", action="store_true",
                        help="do not compare against the committed results")
    args = parser.parse_args(argv)

    if args.sample:
        path = SAMPLES / (args.sample + ".json")
        if not path.is_file():
            print("replay.py: no sample named %r" % args.sample, file=sys.stderr)
            return 2
        print(json.dumps(judge(json.loads(path.read_text(encoding="utf-8"))), indent=2,
                         ensure_ascii=False, sort_keys=True))
        return 0
    if args.list:
        for case in samples():
            expect = case["expect"]
            wanted = ("unjudged " + expect["refused"]) if "refused" in expect else expect["verdict"]
            print("%-36s %-9s %s" % (case["name"], wanted, case.get("counterexample") or ""))
        return 0

    rows, problems = replay()
    for case, row in zip(samples(), rows):
        differences_here = differences(case, row)
        print("%s - %s %s" % ("not ok" if differences_here else "ok", row["name"],
                               summary_of(row)))
        for difference in differences_here:
            print("  %s" % difference)

    document = results_document(rows)
    if args.write:
        RESULTS.parent.mkdir(parents=True, exist_ok=True)
        RESULTS.write_text(json.dumps(document, indent=2, ensure_ascii=False) + "\n",
                           encoding="utf-8")
        print("wrote %s" % RESULTS.relative_to(HERE.parent))
    elif not args.no_results:
        committed = None
        if RESULTS.is_file():
            committed = RESULTS.read_text(encoding="utf-8")
        fresh = json.dumps(document, indent=2, ensure_ascii=False) + "\n"
        if committed != fresh:
            problems.append("results/replay.json is not what this run produced")

    counts = {"samples": len(rows), "accepted": 0, "refused": 0, "unjudged": 0}
    for row in rows:
        counts[{"accept": "accepted", "refuse": "refused"}.get(row["outcome"], "unjudged")] += 1
    counterexamples = sum(1 for case in samples() if case.get("counterexample"))
    if problems:
        for problem in problems:
            print("replay.py: %s" % problem, file=sys.stderr)
        print("rec06-replay-failed problems=%d" % len(problems))
        return 1
    print("%s samples=%d accepted=%d refused=%d unjudged=%d counterexamples=%d"
          % (LAST_LINE, counts["samples"], counts["accepted"], counts["refused"],
             counts["unjudged"], counterexamples))
    return 0


if __name__ == "__main__":
    sys.exit(main())

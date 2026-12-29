"""REC-06 (#424): run the recompute commands a delivery declares, and report what they printed.

    python3 -B recompute.py CASE.json [--root DIR] [--timeout SECONDS]

The only part of this experiment that starts anything, and only when it is asked to. For every
report whose recompute passes the screen in decide.py, it runs the command with the working
directory `--root` (the repository by default), the host's environment plus a fixed clock
(`TZ=UTC`, `SOURCE_DATE_EPOCH`, `PYTHONHASHSEED=0`, `LC_ALL=C`, `PYTHONDONTWRITEBYTECODE=1`) and a
timeout, keeps the standard output, and prints an observations document for decide.py. A command
the screen refuses is never started. Nothing is written: the observations go to standard output.

The screen is not a proof that a command is read-only; the host's facts are what show that a tree
changed. Run this, then observe again.
"""
import argparse
import hashlib
import json
import os
import subprocess
import sys
from pathlib import Path

sys.dont_write_bytecode = True

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))

import decide  # noqa: E402

DEFAULT_TIMEOUT = 60


def environment(policy):
    """The environment a recompute runs in: the host's, with the clock and the locale pinned."""
    fixed = {
        "TZ": "UTC",
        "SOURCE_DATE_EPOCH": str(policy["fixed_epoch_seconds"]),
        "PYTHONHASHSEED": "0",
        "LC_ALL": "C",
        "LANG": "C",
        "PYTHONDONTWRITEBYTECODE": "1",
    }
    fixed.update({key: value for key, value in os.environ.items() if key not in fixed})
    return fixed


def run(case, root, timeout=DEFAULT_TIMEOUT, policy=None):
    """The observations document for a case: what each screened recompute printed, and which
    commands were not started and why."""
    policy = decide.load_policy() if policy is None else policy
    delivery = case.get("delivery") if isinstance(case, dict) else None
    delivery = decide.typed(delivery, decide.SCHEMA_DELIVERY, "delivery")
    artifacts = delivery.get("artifacts")
    if not isinstance(artifacts, list):
        raise decide.Refusal("bad-artifacts", "the delivery's artifacts is not a list")
    env = environment(policy)
    recomputed, skipped = [], []
    for index, artifact in enumerate(artifacts):
        if not isinstance(artifact, dict) or artifact.get("kind") != "report" \
                or "recompute" not in artifact:
            continue
        path = artifact.get("path")
        path = path if decide.is_path(path) else None
        findings = []
        decide.check_recompute(artifact["recompute"], index, path, artifact.get("digest"), policy,
                               lambda *args, **kwargs: findings.append((args, kwargs)))
        if findings or path is None:
            reasons = {args[0] for args, _ in findings}
            skipped.append({"path": path,
                            "reasons": sorted(reasons) if reasons else ["bad-artifact"]})
            continue
        command = artifact["recompute"]["command"]
        row = {"path": path, "exit_code": None, "output_digest": None}
        try:
            done = subprocess.run(command, cwd=root, env=env, stdin=subprocess.DEVNULL,
                                  stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=timeout)
            row["exit_code"] = done.returncode
            row["output_digest"] = "sha256:" + hashlib.sha256(done.stdout).hexdigest()[:16]
        except (OSError, subprocess.SubprocessError):
            pass  # it did not run to completion: null says so, and the judge refuses it
        recomputed.append(row)
    return {"schema": decide.SCHEMA_OBSERVATIONS, "recomputed": recomputed, "skipped": skipped}


def main(argv=None):
    parser = argparse.ArgumentParser(
        prog="recompute.py",
        description="REC-06: run the recompute commands a delivery declares that pass the screen, "
                    "and print what they printed. Starts nothing else and writes nothing.")
    parser.add_argument("case", help="a case file: the delivery whose recomputes are run")
    parser.add_argument("--root", default=str(HERE.parent.parent),
                        help="the working directory the commands run in (default: the repository)")
    parser.add_argument("--timeout", type=float, default=DEFAULT_TIMEOUT,
                        help="seconds a command may take (default: %d)" % DEFAULT_TIMEOUT)
    args = parser.parse_args(argv)
    try:
        with open(args.case, "r", encoding="utf-8") as handle:
            case = json.load(handle)
        observations = run(case, args.root, args.timeout)
    except decide.Refusal as refusal:
        print("recompute.py: not run (%s): %s" % (refusal.reason, refusal.detail), file=sys.stderr)
        return 2
    except (OSError, ValueError) as error:
        print("recompute.py: %s" % error, file=sys.stderr)
        return 2
    print(json.dumps(observations, indent=2, ensure_ascii=False, sort_keys=True))
    return 0


if __name__ == "__main__":
    sys.exit(main())

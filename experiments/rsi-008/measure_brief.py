#!/usr/bin/env python3
"""Deterministic measurement of the session brief (no model calls).

For every scenario in the frozen set, builds two scratch worlds with the same binary
(arm = default or trimmed) and measures the brief the session-start hook would inject:

  * first-turn chars (a stated proxy for tokens; 1 token ~ 4 chars is NOT assumed)
  * the must-have veto: `must_have.veto(facts, brief)` -- a brief missing any frozen
    field (authorization, goal, open items, next step) is vetoed outright

Usage: python3 measure_brief.py [--binary PATH] [--out FILE]
Standard library only; never touches the real home.
"""

import argparse
import json
import os
import shutil
import sys
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)

import must_have  # noqa: E402
import world as W  # noqa: E402


def load_scenarios():
    with open(os.path.join(HERE, "scenarios.json"), encoding="utf-8") as fh:
        return json.load(fh)


def brief_of(binary, scenario, root, mode):
    world, env, repo, task_id = W.build_world(scenario, binary, root, mode=mode)
    code, out, err = W.run([binary, "brief", "--source", scenario["source"]], repo, env)
    if code != 0:
        raise SystemExit("%s (%s): brief failed: %s%s" % (scenario["id"], mode, out, err))
    facts = must_have.load_facts(os.path.join(world, "home"), repo, task_id)
    problems = must_have.must_have_problems(facts, out)
    # `chars` is the brief as injected (real scratch path); the stored text replaces the
    # scratch world root with <HOME>/<WORLD> so the record carries no machine path.
    recorded = out.replace(os.path.join(world, "home"), "<HOME>").replace(world, "<WORLD>")
    return {
        "scenario": scenario["id"],
        "split": scenario["split"],
        "source": scenario["source"],
        "chars": len(out),
        "lines": len(out.splitlines()),
        "chars_recorded": len(recorded),
        "vetoed": bool(problems),
        "missing": problems,
        "brief": recorded,
    }


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--binary", default=os.path.join(HERE, "..", "..", "target", "debug", "harness"))
    parser.add_argument("--out", default=os.path.join(HERE, "results", "brief.json"))
    args = parser.parse_args()
    binary = os.path.abspath(args.binary)
    if not os.path.isfile(binary):
        raise SystemExit("no such binary: " + binary)
    data = load_scenarios()
    root = tempfile.mkdtemp(prefix="rsi-008-brief-")
    shown_binary = binary
    repo_root = os.path.dirname(os.path.dirname(HERE))
    if binary.startswith(repo_root + os.sep):
        shown_binary = binary[len(repo_root) + 1 :]
    report = {"schema": "harness.rsi008.brief/v1", "binary": shown_binary, "scenarios": {}}
    try:
        for scenario in data["scenarios"]:
            entry = {}
            for mode in ("default", "trimmed"):
                entry[mode] = brief_of(binary, scenario, root, mode)
                print(
                    "%-22s %-8s %5d chars  %2d lines  vetoed=%s %s"
                    % (
                        scenario["id"], mode,
                        entry[mode]["chars"], entry[mode]["lines"],
                        entry[mode]["vetoed"], entry[mode]["missing"],
                    )
                )
            report["scenarios"][scenario["id"]] = entry
    finally:
        shutil.rmtree(root, ignore_errors=True)
    os.makedirs(os.path.dirname(args.out), exist_ok=True)
    with open(args.out, "w", encoding="utf-8") as fh:
        json.dump(report, fh, indent=2, ensure_ascii=False)
        fh.write("\n")
    print("wrote", args.out)


if __name__ == "__main__":
    main()

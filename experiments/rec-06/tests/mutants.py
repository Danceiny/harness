#!/usr/bin/env python3
"""Do the REC-06 tests bite? Break the implementation in one plausible way at a time.

Each mutant is a copy of `experiments/rec-06/` in a temporary directory with one change in
`decide.py` — the kind of mistake a second implementation of the same issue would make, mostly
one that lets a delivery skip a condition it should have met. The whole suite runs against it,
and the mutant is caught when a test goes red. A mutant nobody notices is a hole in the tests,
so this exits non-zero then.

Run: python3 -B experiments/rec-06/tests/mutants.py
It writes nothing into the repository. It is not part of `make verify`: it checks the tests, not
the product, and its list is tied to the shape of the code it mutates.
"""
import pathlib
import shutil
import subprocess
import sys
import tempfile

HERE = pathlib.Path(__file__).resolve().parent
ROOT = HERE.parent

DECIDE = "decide.py"

MUTANTS = [
    ("the declared type decides: a research delivery with a code change stays read-only", DECIDE,
     "    elif code:\n        effective = \"code_change\"\n",
     "    elif code and declared == \"code_change\":\n        effective = \"code_change\"\n"),
    ("a code change only the host saw is not a code change", DECIDE,
     "    code = bool(changes) or bool(observed)\n",
     "    code = bool(changes)\n"),
    ("a declared type that is not what the content is goes unnoticed", DECIDE,
     "    if type_known and declared != effective:\n",
     "    if False:\n"),
    ("a missing type defaults to the read-only kind", DECIDE,
     "    if declared is _MISSING or declared is None:\n",
     "    if False:\n"),
    ("an unknown type is read as a known one", DECIDE,
     "    elif not isinstance(declared, str) or declared not in TYPES:\n",
     "    elif False:\n"),
    ("any gate run counts as the full gate", DECIDE,
     "    if \"command\" in gate and not (command == full or command == \" \".join(full)):\n",
     "    if False:\n"),
    ("a red gate is still a gate", DECIDE,
     "    elif _is_int(code) and code != 0:\n"
     "        add(\"gate-failed\", \"the gate exited %d\" % code, index, None, R_GATE)\n",
     ""),
    ("a gate need not be bound to the delivered revision", DECIDE,
     "    if \"head\" in gate and head != facts[\"head\"]:\n",
     "    if False and \"head\" in gate and head != facts[\"head\"]:\n"),
    ("a gate that printed nothing proves something", DECIDE,
     "    elif is_digest(output) and is_empty_digest(output):\n"
     "        add(\"gate-empty-output\", \"the gate printed nothing\", index, None, R_GATE)\n",
     ""),
    ("a recompute command may be a shell string", DECIDE,
     "        elif \"command\" in recompute:\n",
     "        elif False:\n"),
    ("a program that proves nothing is a recompute", DECIDE,
     "    if program in rules.get(\"no_op_programs\", ()):\n",
     "    if False:\n"),
    ("any program is a recompute (no allow-list)", DECIDE,
     "    spec = rules.get(\"programs\", {}).get(program)\n",
     "    spec = rules.get(\"programs\", {}).get(program) or {}\n"),
    ("inline code is a recompute", DECIDE,
     "        if _takes_forbidden(own, flag):\n",
     "        if False:\n"),
    ("reading the artifact back is a recompute", DECIDE,
     "    if program in rules.get(\"pass_through_programs\", ()) and path in args:\n",
     "    if False:\n"),
    ("the expected output need not be the artifact", DECIDE,
     "        if is_digest(digest) and output != digest:\n",
     "        if False:\n"),
    ("a written report need not cite a recomputed one", DECIDE,
     "        cited = [item for item in report[\"cites\"] if item in recomputed]\n",
     "        cited = list(report[\"cites\"])\n"),
    ("a read-only delivery needs no recomputed report", DECIDE,
     "    if effective in READ_ONLY_TYPES and not recomputed:\n",
     "    if False:\n"),
    ("a verification may run before the recovery", DECIDE,
     "        if at is not None and at <= artifact[\"at\"]:\n",
     "        if False:\n"),
    ("a verification on another revision is fine", DECIDE,
     "    if \"revision\" in verification and verification[\"revision\"] != artifact[\"to_revision\"]:\n",
     "    if False:\n"),
    ("a failing verification is fine", DECIDE,
     "    elif _is_int(code) and code != 0:\n"
     "        add(\"verification-failed\", \"the verification exited %d\" % code, index, None, R_RECOVERY)\n",
     ""),
    ("a recovery only the host recorded is not a recovery", DECIDE,
     "    recovery = bool(recoveries) or bool(observed_recoveries)\n",
     "    recovery = bool(recoveries)\n"),
    ("a recovery the host did not record is accepted", DECIDE,
     "    if \"recoveries\" in facts and facts[\"recoveries\"] is not None:\n"
     "        for item in recoveries:\n",
     "    if False:\n"
     "        for item in recoveries:\n"),
    ("the host's facts are optional", DECIDE,
     "    if \"facts\" not in case or case[\"facts\"] is None:\n",
     "    if \"facts\" not in case:\n"),
    ("a recompute run again need not print the artifact", DECIDE,
     "                    and row[\"output_digest\"] == recompute.get(\"output_digest\"))\n",
     "                    and row[\"output_digest\"] is not None)\n"),
    ("the wall clock dates the decision", DECIDE,
     "import sys\n",
     "import sys\nimport time\n"),
    ("the decision is dated by the earliest instant, not the latest", DECIDE,
     "        evaluated_at = max(stamps) if stamps else None\n",
     "        evaluated_at = min(stamps) if stamps else None\n"),
]


def main():
    caught, missed, broken = 0, [], []
    for name, filename, old, new in MUTANTS:
        with tempfile.TemporaryDirectory() as scratch:
            # The copy keeps its place in a tree, because the samples' recompute commands run
            # from the repository root.
            tree = pathlib.Path(scratch) / "experiments" / "rec-06"
            shutil.copytree(ROOT, tree)
            target = tree / filename
            text = target.read_text(encoding="utf-8")
            if text.count(old) != 1:
                broken.append("%s: the change applies to %d places, not one" % (name, text.count(old)))
                continue
            target.write_text(text.replace(old, new), encoding="utf-8")
            done = subprocess.run([sys.executable, "-B", str(tree / "tests/test_rec06.py")],
                                  capture_output=True, text=True)
            failed = [line.split(" - ", 1)[1] for line in done.stdout.splitlines()
                      if line.startswith("not ok - ")]
            summary = [line for line in done.stdout.splitlines() if line.startswith("rec06 tests:")]
            summary = summary[-1] if summary else "no summary: " + done.stderr[-200:]
            if failed:
                caught += 1
                print("caught  %s\n         %s: %s" % (name, summary, ", ".join(sorted(set(failed)))))
            else:
                missed.append(name)
                print("MISSED  %s\n         %s" % (name, summary))
    for problem in broken:
        print("BROKEN  %s" % problem)
    print("rec06 mutants: %d of %d caught, %d missed, %d not applied"
          % (caught, len(MUTANTS), len(missed), len(broken)))
    return 1 if missed or broken else 0


if __name__ == "__main__":
    raise SystemExit(main())

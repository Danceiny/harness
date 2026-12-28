#!/usr/bin/env python3
"""Do the REC-02 tests bite? Break the implementation in one plausible way at a time.

Each mutant is a copy of `experiments/rec-02/` in a temporary directory with one change in
`decide.py` or `extract_real.py` — the kind of mistake a second implementation of the same issue
would make. The whole suite runs against it, and the mutant is caught when a test goes red. A
mutant nobody notices is a hole in the tests, so this exits non-zero then.

Run: python3 -B experiments/rec-02/tests/mutants.py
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
EXTRACT = "extract_real.py"

MUTANTS = [
    ("a subset of the earlier set counts as new evidence (equality, not difference)", DECIDE,
     "        added = evidence if previous is None else evidence - previous\n",
     "        added = evidence if previous is None else (frozenset() if evidence == previous else evidence)\n"),
    ("a round delivered again counts as a round", DECIDE,
     "            state[\"duplicates\"] += 1\n            duplicates += 1\n            continue\n",
     "            state[\"duplicates\"] += 1\n            duplicates += 1\n"),
    ("new evidence does not reset the count (the hint latches)", DECIDE,
     "            state[\"without_new\"] = 0\n",
     "            pass\n"),
    ("rounds out of order are accepted", DECIDE,
     "            if number < state[\"last_round\"]:\n",
     "            if False:\n"),
    ("time going backwards is accepted", DECIDE,
     "            if at < state[\"last_at\"]:\n",
     "            if False:\n"),
    ("a round redelivered with other content overwrites the first", DECIDE,
     "            if seen != token:\n",
     "            if False:\n"),
    ("any string is evidence (fresh ids never compare equal)", DECIDE,
     "_DIGEST = re.compile(r\"^(?:[a-z0-9][a-z0-9+.-]{0,15}:)?[0-9a-f]{16,64}$\")\n",
     "_DIGEST = re.compile(r\"^.+\")\n"),
    ("a single round is compared with itself", DECIDE,
     "        previous = state[\"last_set\"]\n",
     "        previous = state[\"last_set\"] if state[\"last_set\"] is not None else evidence\n"),
    ("a round that cites nothing is skipped", DECIDE,
     "        gap, number, at, evidence = _round(record, index)\n",
     "        gap, number, at, evidence = _round(record, index)\n        if not evidence:\n            continue\n"),
    ("evidence seen before is never new (union instead of the adjacent round)", DECIDE,
     "        previous = state[\"last_set\"]\n",
     "        previous = state.get(\"union\") or state[\"last_set\"]\n"
     "        state[\"union\"] = (state.get(\"union\") or frozenset()) | evidence\n"),
    ("round numbers must be consecutive", DECIDE,
     "            if number < state[\"last_round\"]:\n",
     "            if number != state[\"last_round\"] + 1:\n"),
    ("all gaps are compared as one stream", DECIDE,
     "        state = gaps.get(gap)\n        if state is None:\n            state = gaps[gap] = _gap_state(gap)\n",
     "        state = gaps.get(\"only\")\n        if state is None:\n            state = gaps[\"only\"] = _gap_state(\"only\")\n"),
    ("the wall clock dates the decision", DECIDE,
     "import sys\n",
     "import sys\nimport time\n"),
    ("the caller's records are changed in place", DECIDE,
     "        state[\"seen\"][number] = token\n",
     "        state[\"seen\"][number] = token\n        record[\"evidence\"] = sorted(evidence)\n"),
    ("hints are sorted by gap instead of coming in the order the rounds did", DECIDE,
     "        hints.append(hint)\n",
     "        hints.append(hint)\n        hints.sort(key=lambda item: item[\"gap\"])\n"),
    ("the decision is dated by the earliest instant, not the latest", DECIDE,
     "        evaluated_at = max(entry[\"at\"] for entry in accepted)\n",
     "        evaluated_at = min(entry[\"at\"] for entry in accepted)\n"),
    ("three rounds are needed instead of two", DECIDE,
     "        state[\"without_new\"] += 1\n",
     "        state[\"without_new\"] += 1\n        if state[\"without_new\"] < 2:\n            continue\n"),
    ("the hint names one round twice", DECIDE,
     "            \"rounds\": [state[\"trail\"][-2][\"round\"], number],\n",
     "            \"rounds\": [number, number],\n"),
    ("a longer run of the same check is new evidence (duration is content)", EXTRACT,
     "CONTENT_FIELDS = (\"command\", \"exit_code\", \"head\", \"label\")\n",
     "CONTENT_FIELDS = (\"command\", \"duration_s\", \"exit_code\", \"head\", \"label\")\n"),
    ("a round cites only what was recorded at its own instant, not everything by then", EXTRACT,
     "            cited = sorted({record[\"content\"] for record in mine if record[\"ts\"] <= at})\n",
     "            cited = sorted({record[\"content\"] for record in mine if record[\"ts\"] == at})\n"),
    ("the same check event written twice becomes two rounds", EXTRACT,
     "        if token in seen:\n            collapsed += 1\n            continue\n",
     "        if token in seen:\n            collapsed += 1\n"),
    ("the gap id carries the task id", EXTRACT,
     "    return \"gap-\" + hashlib.sha256(raw.encode(\"utf-8\")).hexdigest()[:12]\n",
     "    return \"gap-\" + task[:12]\n"),
    ("the cut given by --until is ignored", EXTRACT,
     "                if decide.instant(row.get(\"ts\") or row.get(\"at\")) > until:\n",
     "                if False:\n"),
]


def main():
    caught, missed, broken = 0, [], []
    for name, filename, old, new in MUTANTS:
        with tempfile.TemporaryDirectory() as scratch:
            tree = pathlib.Path(scratch) / "rec-02"
            shutil.copytree(ROOT, tree)
            target = tree / filename
            text = target.read_text(encoding="utf-8")
            if text.count(old) != 1:
                broken.append("%s: the change applies to %d places, not one" % (name, text.count(old)))
                continue
            target.write_text(text.replace(old, new), encoding="utf-8")
            done = subprocess.run([sys.executable, "-B", str(tree / "tests/test_rec02.py")],
                                  capture_output=True, text=True)
            failed = [line.split(" - ", 1)[1] for line in done.stdout.splitlines()
                      if line.startswith("not ok - ")]
            summary = [line for line in done.stdout.splitlines() if line.startswith("rec02 tests:")]
            summary = summary[-1] if summary else "no summary: " + done.stderr[-200:]
            if failed:
                caught += 1
                print("caught  %s\n         %s: %s" % (name, summary, ", ".join(sorted(set(failed)))))
            else:
                missed.append(name)
                print("MISSED  %s\n         %s" % (name, summary))
    for problem in broken:
        print("BROKEN  %s" % problem)
    print("rec02 mutants: %d of %d caught, %d missed, %d not applied"
          % (caught, len(MUTANTS), len(missed), len(broken)))
    return 1 if missed or broken else 0


if __name__ == "__main__":
    raise SystemExit(main())

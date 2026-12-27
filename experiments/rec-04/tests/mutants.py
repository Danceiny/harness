#!/usr/bin/env python3
"""Do the REC-04 tests bite? Break the implementation in one plausible way at a time.

Each mutant is a copy of `experiments/rec-04/` in a temporary directory with one change in
`blocks.py` — the kind of mistake a second implementation of the same issue would make. The whole
suite runs against it, and the mutant is caught when a test goes red. A mutant nobody notices is a
hole in the tests, so this exits non-zero then.

Run: python3 -B experiments/rec-04/tests/mutants.py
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

BLOCKS = "blocks.py"

MUTANTS = [
    ("a nudge before the deadline is sent (the deadline is never read)", BLOCKS,
     '        if at < record["due"]:\n',
     '        if False:\n'),
    ("a second nudge after the deadline sends a second recheck", BLOCKS,
     '        if base is not None:\n',
     '        if False:\n'),
    ("a deadline that passed owes no recheck", BLOCKS,
     '                if track["recheck"] is None and at is not None and at >= record["due"]:\n',
     '                if False:\n'),
    ("the fixed clock of the report owes no recheck", BLOCKS,
     '            self._recompute(None, as_of, None, [], "clock")\n',
     '            pass\n'),
    ("a task is released as soon as any material arrives, not every one", BLOCKS,
     '            missing = [m for m in record["needs"] if (record["blocker"], m) not in self.arrived]\n',
     '            missing = [m for m in record["needs"] if not self.arrived]\n'),
    ("material from any party unblocks the task", BLOCKS,
     '            missing = [m for m in record["needs"] if (record["blocker"], m) not in self.arrived]\n',
     '            missing = [m for m in record["needs"]\n'
     '                       if not any(name == m for _, name in self.arrived)]\n'),
    ("a blocked task is queued as well", BLOCKS,
     '            elif track["requeue"] is None:\n',
     '            if track["requeue"] is None:\n'),
    ("the report says a blocked task is queued", BLOCKS,
     '            record["state"] = STATE_BLOCKED if missing else STATE_QUEUED\n',
     '            record["state"] = STATE_QUEUED\n'),
    ("a restated block asks again", BLOCKS,
     '        if standing is not None and standing["signature"] == signature:\n',
     '        if False:\n'),
    ("a second block on a blocked task replaces the first", BLOCKS,
     '        if standing is not None and standing["state"] == STATE_BLOCKED:\n',
     '        if False:\n'),
    ("a task blocked again keeps its pending requeue", BLOCKS,
     '                if self.blocks[action["task"]]["state"] == STATE_BLOCKED:\n',
     '                if False:\n'),
    ("the recheck is not satisfied when the material arrives", BLOCKS,
     '                if self.blocks[action["task"]]["state"] != STATE_BLOCKED:\n',
     '                if False:\n'),
    ("a reissued action reuses its first key", BLOCKS,
     '    return base if attempt == 1 else "%s#%d" % (base, attempt)\n',
     '    return base\n'),
    ("a block without an escalation path is refused", BLOCKS,
     '        escalation = self._escalation(event)\n',
     '        escalation = self._escalation(event)\n'
     '        if not escalation:\n'
     '            raise Rejected("malformed", "a block needs an escalation path")\n'),
    ("a block without an escalation path is not named as a defect", BLOCKS,
     '        if not escalation:\n',
     '        if False:\n'),
    ("the recheck goes to the last step of the path, not the first", BLOCKS,
     '                "to": path[0] if path else None,\n',
     '                "to": path[-1] if path else None,\n'),
    ("a material delivered twice is delivered twice", BLOCKS,
     '        if pair in self.arrived:\n',
     '        if False:\n'),
    ("a withheld nudge is recorded as sent", BLOCKS,
     '            entry["reason"] = "not-due"\n',
     '            entry["reason"] = "due"\n'),
    ("a backwards sequence number is accepted", BLOCKS,
     '        if self.last_seq is not None and seq < self.last_seq:\n',
     '        if False:\n'),
    ("a backwards timestamp is accepted", BLOCKS,
     '        if self.last_at is not None and at < self.last_at:\n',
     '        if False:\n'),
    ("a reused event id is accepted", BLOCKS,
     '        if ident in self.events:\n',
     '        if False:\n'),
    ("a repeated sequence number is accepted", BLOCKS,
     '        if seq in self.seqs:\n',
     '        if False:\n'),
    ("a nudge for a task whose block never arrived is applied", BLOCKS,
     '        if record is None:\n',
     '        if False:\n'),
    ("the gaps are computed from the numbers that were applied", BLOCKS,
     '        ordered = sorted(self.seen_seqs)\n',
     '        ordered = sorted(self.seqs)\n'),
    ("the wall clock is imported", BLOCKS,
     'import sys\n',
     'import sys\nimport time\n'),
]


def main():
    caught, missed, broken = 0, [], []
    for name, filename, old, new in MUTANTS:
        with tempfile.TemporaryDirectory() as scratch:
            tree = pathlib.Path(scratch) / "rec-04"
            shutil.copytree(ROOT, tree, ignore=shutil.ignore_patterns("__pycache__"))
            target = tree / filename
            text = target.read_text(encoding="utf-8")
            if text.count(old) != 1:
                broken.append("%s: the change applies to %d places, not one" % (name, text.count(old)))
                continue
            target.write_text(text.replace(old, new), encoding="utf-8")
            done = subprocess.run([sys.executable, "-B", str(tree / "tests/test_rec04.py")],
                                  capture_output=True, text=True)
            failed = [line.split(" - ", 1)[1] for line in done.stdout.splitlines()
                      if line.startswith("not ok - ")]
            summary = [line for line in done.stdout.splitlines() if line.startswith("rec04 tests:")]
            summary = summary[-1] if summary else "no summary: " + done.stderr[-200:]
            if failed:
                caught += 1
                print("caught  %s\n         %s: %s" % (name, summary, ", ".join(sorted(set(failed)))))
            else:
                missed.append(name)
                print("MISSED  %s\n         %s" % (name, summary))
    for problem in broken:
        print("BROKEN  %s" % problem)
    print("rec04 mutants: %d of %d caught, %d missed, %d not applied"
          % (caught, len(MUTANTS), len(missed), len(broken)))
    return 1 if missed or broken else 0


if __name__ == "__main__":
    raise SystemExit(main())

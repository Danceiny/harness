#!/usr/bin/env python3
"""Do the REC-05 tests bite? Break the implementation in one plausible way at a time.

Each mutant is a copy of `experiments/rec-05/` in a temporary directory with one change in
`schedule.py` or `follow.py` — the kind of mistake a second implementation of the same issue would
make. The whole suite runs against it, and the mutant is caught when a test goes red. A mutant
nobody notices is a hole in the tests, so this exits non-zero then.

Run: python3 -B experiments/rec-05/tests/mutants.py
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

SCHEDULE = "schedule.py"
FOLLOW = "follow.py"

# (what is broken, [(file, the text to replace, what replaces it, how often it must occur)])
MUTANTS = [
    ("the key is the kind of work alone, so everything of that kind merges", [
        (SCHEDULE, 'return "%s:%s" % (what, ",".join("%s=%s" % pair for pair in sorted(scope.items())))',
         "return what", 1)]),
    ("the key keeps the fields in the order the request wrote them", [
        (SCHEDULE, '"%s=%s" % pair for pair in sorted(scope.items())', '"%s=%s" % pair for pair in scope.items()', 1)]),
    ("a task that asks twice is counted twice", [
        (SCHEDULE, 'if previous is not None and previous["status"] == "active":', "if False:", 1)]),
    ("a merged unit keeps the first requester's prerequisites", [
        (SCHEDULE, 'requires.update(request["requires"])',
         'requires.update(request["requires"] if not requires else ())', 1)]),
    ("withdrawing one of two requesters withdraws the unit", [
        (SCHEDULE, "        if left:\n            return\n", "        if True:\n            return\n", 1)]),
    ("a request that joins a finished unit is swallowed", [
        (SCHEDULE, 'reopened = unit["state"] == DONE', "reopened = False", 1)]),
    ("a request may be withdrawn after it was served", [
        (SCHEDULE, 'if record["status"] == "served":', "if False:", 1)]),
    ("merges are not recorded", [
        (SCHEDULE, "        if others:\n            self.merges.append({",
         "        if False:\n            self.merges.append({", 1)]),
    ("the first harm observed on a task is the one that counts", [
        (SCHEDULE, 'self.harm[task] = {"severity": severity, "seq": seq, "at": at, "event": ident, "evidence": evidence}',
         'self.harm.setdefault(task, {"severity": severity, "seq": seq, "at": at, "event": ident, "evidence": evidence})', 1)]),
    ("clearing harm does nothing", [
        (SCHEDULE, "previous = self.harm.pop(task, None)", "previous = self.harm.get(task)", 1)]),
    ("damage ignores what a unit blocks", [
        (SCHEDULE, "        return edges\n", "        return {}\n", 1)]),
    ("a task behind a unit is counted again although it asked for the unit", [
        (SCHEDULE, "if task in counted:", "if False:", 1)]),
    ("damage reaches only the units directly blocked", [
        (SCHEDULE, "                if nxt in seen:\n                    continue\n                seen[nxt] = (node, seen[node][1] + 1)",
         "                if nxt in seen or seen[node][1] >= 1:\n                    continue\n                seen[nxt] = (node, seen[node][1] + 1)", 1)]),
    ("a cycle is not reported", [
        (SCHEDULE, "if nxt == key:", "if False:", 1)]),
    ("ready units are ordered by age alone, damage ignored", [
        (SCHEDULE, 'return (1, -total, unit["ready_since"], unit["key"])',
         'return (1, unit["ready_since"], unit["key"])', 1)]),
    ("ties are broken by key before age", [
        (SCHEDULE, 'return (1, -total, unit["ready_since"], unit["key"])',
         'return (1, -total, unit["key"], unit["ready_since"])', 1)]),
    ("nothing is ever promoted", [
        (SCHEDULE, '>= self.policy["promote_after"] \\', ">= 10 ** 9 \\", 1)]),
    ("promotion comes a second late", [
        (SCHEDULE, '>= self.policy["promote_after"] \\', '> self.policy["promote_after"] \\', 1)]),
    ("promoted units are ordered by damage, not by age", [
        (SCHEDULE, 'return (0, unit["ready_since"], unit["key"])', 'return (0, -total, unit["key"])', 1)]),
    ("a blocked unit is ranked with the ready ones", [
        (SCHEDULE, '(unit for unit in self.units.values() if unit["state"] == READY),',
         '(unit for unit in self.units.values() if unit["state"] in (READY, BLOCKED)),', 1)]),
    ("the plan dispatches every ready unit, the limit ignored", [
        (SCHEDULE, "dispatch = [] if withheld else ranked[:free]", "dispatch = [] if withheld else ranked", 1)]),
    ("a start over the limit is refused, and the scheduler never learns the unit runs", [
        (SCHEDULE, 'running = sum(1 for other in self.units.values() if other["state"] == RUNNING)',
         'running = sum(1 for other in self.units.values() if other["state"] == RUNNING)\n'
         '        if running >= self.policy["max_concurrent"]:\n'
         '            raise Rejected("conflict", "the limit is reached")', 1)]),
    ("a running unit is offered again", [
        (SCHEDULE, '(unit for unit in self.units.values() if unit["state"] == RUNNING),',
         '(unit for unit in self.units.values() if unit["state"] == READY),', 1)]),
    ("the explanations are dropped", [
        (SCHEDULE, 'view["reasons"] = reasons', 'view["reasons"] = []', 4)]),
    ("the stated reason is always 'more damage'", [
        (SCHEDULE, 'return "a-promoted"  # only a promoted unit can be ahead of a unit that is not promoted',
         'return "more-damage"', 1)]),
    ("a hole in the sequence does not withhold the plan", [
        (SCHEDULE, "withheld = bool(gaps)", "withheld = False", 1)]),
    ("a refused event counts as a hole", [
        (SCHEDULE, "withheld = bool(gaps)", "withheld = bool(gaps) or bool(self.rejected)", 1)]),
    ("sequence numbers may go backwards", [
        (SCHEDULE, "if self.last_seq is not None and seq < self.last_seq:", "if False:", 1)]),
    ("timestamps may go backwards", [
        (SCHEDULE, "if self.last_at is not None and at < self.last_at:", "if False:", 1)]),
    ("a redelivered event is applied again", [
        (SCHEDULE, "if seq in self.seqs:", "if False:", 1),
        (SCHEDULE, "if ident in self.events:", "if False:", 1)]),
    ("the wall clock dates the plan", [
        (SCHEDULE, 'as_of = parse_moment(now, "now") if now is not None else self.last_at',
         'as_of = parse_moment(now, "now") if now is not None else datetime.now(timezone.utc)', 2)]),
    ("`done` satisfies what the unit produces", [
        (SCHEDULE, '        if result == "done":\n            for request in self._active(unit):',
         '        if result == "done":\n'
         '            self.facts[key] = {"satisfied": True, "seq": seq, "at": at, "event": ident}\n'
         '            for request in self._active(unit):', 1)]),
    ("a failed attempt is finished, not ready again", [
        (SCHEDULE, '        if self._active(unit):\n            unit["state"] = BLOCKED  # settled below: ready again at once if nothing blocks it',
         '        if False:\n            unit["state"] = BLOCKED  # settled below: ready again at once if nothing blocks it', 1)]),
    ("the wait a start ended is not kept", [
        (SCHEDULE, 'waited_since = unit["ready_since"]  # the wait this start ends, kept after the unit leaves `ready`',
         "waited_since = None", 1)]),
    ("the to-do list and the plan disagree", [
        (SCHEDULE, "dispatch = [] if gaps else ranked[:free]", "dispatch = [] if gaps else ranked", 1)]),
    ("the reference host starts every ready unit, not what the plan dispatches", [
        (FOLLOW, 'for entry in todo["dispatch"]:',
         'for entry in [{"key": unit["key"], "damage": 0, "lane": "damage", "waiting": 0}\n'
         '                       for unit in engine.units.values() if unit["state"] == "ready"]:', 1)]),
]


def main():
    caught, missed, broken = 0, [], []
    for name, changes in MUTANTS:
        with tempfile.TemporaryDirectory() as scratch:
            tree = pathlib.Path(scratch) / "rec-05"
            shutil.copytree(ROOT, tree, ignore=shutil.ignore_patterns("__pycache__", "*.pyc"))
            for filename, old, new, count in changes:
                target = tree / filename
                text = target.read_text(encoding="utf-8")
                if text.count(old) != count:
                    broken.append("%s: %r applies to %d places, not %d" % (name, old[:50], text.count(old), count))
                    break
                target.write_text(text.replace(old, new), encoding="utf-8")
            else:
                done = subprocess.run([sys.executable, "-B", str(tree / "tests/test_rec05.py")],
                                      capture_output=True, text=True)
                failed = [line.split(" - ", 1)[1] for line in done.stdout.splitlines()
                          if line.startswith("not ok - ")]
                summary = [line for line in done.stdout.splitlines() if line.startswith("rec05 tests:")]
                summary = summary[-1] if summary else "no summary: " + done.stderr[-200:]
                if failed:
                    caught += 1
                    print("caught  %s\n         %s: %s" % (name, summary, ", ".join(sorted(set(failed)))))
                    continue
                missed.append(name)
                print("MISSED  %s\n         %s" % (name, summary))
    for problem in broken:
        print("BROKEN  %s" % problem)
    print("rec05 mutants: %d of %d caught, %d missed, %d not applied"
          % (caught, len(MUTANTS), len(missed), len(broken)))
    return 1 if missed or broken else 0


if __name__ == "__main__":
    raise SystemExit(main())

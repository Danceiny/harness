#!/usr/bin/env python3
"""Deterministic reproduction of the pre-fix golden seat collision (old `seat()` logic).

The old `rust/tests/support/mod.rs` put every case at `/tmp/harness-golden/<case>` and
`World::from_template` did `remove_dir_all(&root); copy_dir(template, &root)`, with
`Drop for World` removing `root` again. Two replays at once therefore delete and re-copy
each other's seat. This script runs that exact sequence in two processes under a scratch
root (never the shared `/tmp/harness-golden`, so it is safe beside other workers) and
shows: (1) the seat vanishes while the other replay is using it; (2) the survivor reads
the other replay's file; (3) a World's Drop removes a seat the other replay is still
writing. The fixed code (`support::seats::a_world_removes_only_its_own_seat_root_and_never_the_shared_one`)
asserts the opposite.
"""
import json, os, shutil, sys, time
from multiprocessing import Process
from pathlib import Path

base = Path(sys.argv[1] if len(sys.argv) > 1 else "/tmp/rsi-006/old-seat-repro")
seat = base / "harness-golden" / "demo__case"
template = base / "template"
if base.exists():
    shutil.rmtree(base)
template.mkdir(parents=True)
(template / "who").write_text("template")


def old_from_template(owner):
    # old World::from_template: remove_dir_all(&root); copy_dir(template, &root)
    shutil.rmtree(seat, ignore_errors=True)
    shutil.copytree(template, seat)
    (seat / "who").write_text(owner)
    return seat


def old_drop(owner):
    # old Drop for World: remove_dir_all(&self.root)
    shutil.rmtree(seat, ignore_errors=True)


def replay(owner, out):
    old_from_template(owner)
    time.sleep(0.2)  # "running the case"
    seen = (seat / "who").read_text() if seat.exists() else None
    old_drop(owner)
    out[owner] = {"saw_while_running": seen, "seat_exists_after_drop": seat.exists()}


if __name__ == "__main__":
    mgr = __import__("multiprocessing").Manager()
    out = mgr.dict()
    a = Process(target=replay, args=("replay-A", out))
    b = Process(target=replay, args=("replay-B", out))
    a.start(); time.sleep(0.05); b.start()
    a.join(); b.join()
    result = {
        "mode": "old-seat-repro",
        "seat": str(seat),
        "results": dict(out),
        "collision": any(v["saw_while_running"] not in (None, k) for k, v in out.items()),
        "vanished_under_a_replay": any(v["saw_while_running"] is None for v in out.values()),
    }
    print(json.dumps(result, indent=2))
    with open(base.parent / "results.jsonl", "a") as f:
        f.write(json.dumps(result) + "\n")

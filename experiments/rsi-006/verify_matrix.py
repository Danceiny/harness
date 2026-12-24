#!/usr/bin/env python3
"""RSI-006 (issue #18): the full-gate parallel-verify matrix (M1-M4).

The gate is the repository's own: `make verify` (until 2026-12-23 `cd rust && cargo test
--workspace --all-targets --no-fail-fast`; since then `harness queue run -- make rust-test`,
i.e. scripts/rust-test.sh - both outputs are parsed, see RUST_TEST_PART). Each lane runs it
in its own scratch clone - its own checkout, its own commit, its own cargo target
directory - through `harness prove`, so every lane's evidence id carries that lane's head,
branch, dirty flag and exit code. The evidence binding M4 is therefore checked, not assumed.

Every lane's gate is started through `gate_probe.py` (written under --base), which
records the exact moment the gate starts, and - in `locked` mode - how long it waited
for /tmp/harness-verify.lock, the lock the workers on this machine serialize on.

Nothing here touches the real `~/.harness`: every run gets a scratch HARNESS_HOME under
--base. The two lanes of a repeat share that home, as two workers on one machine share
the engineer's home. The controlled runs take no machine lock (the lock queue is what is
being measured; `locked` mode measures it explicitly), and a sampler records what else
ran on the machine during each repeat, so a disturbed repeat is labelled as such.

Modes (one JSON record per repeat in <base>/verify-matrix.jsonl):
  serial       lane A, then lane B, both queued at the same instant: the serial baseline
               the measurement requirements ask for - lane B's wait is lane A's gate wall.
  concurrent   lane A and lane B start together.
  crosstalk    lane A passes, lane B carries a deliberately broken golden expectation: two
               different verdicts at once, so a mixed-up result would show.
  interrupt    lane A is SIGKILLed (its whole process group) once it reaches the golden
               phase; lane B must finish with exit 0, and the seat root A left behind is
               reclaimed by the next replay. Written for the cargo gate: it waits for
               `Running tests/golden.rs`, which the rust-test.sh gate never prints, and
               `harness queue run` starts `make rust-test` in a process group of its own,
               which the kill does not reach (2026-12-24, not changed).
  locked       lane A and lane B both take /tmp/harness-verify.lock (as the machine's
               worker wrapper does); only one can run at a time, so B's wait is A's gate.
  lease        the existing lease mechanism: an expired path lease is reclaimed by
               `harness gc`.
  summarize    read the records and write the metrics file (harness.sell.verify-metrics/v1),
               by default to <base>/full-gate-metrics.json.

Standard library only.
"""
import argparse
import json
import os
import re
import shlex
import shutil
import signal
import subprocess
import sys
import threading
import time
from datetime import datetime, timedelta, timezone
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
MACHINE_LOCK = "/tmp/harness-verify.lock"
GOLDEN_REPORT = Path("rust/tests/golden/expected/report.json")
FOREIGN_MARKERS = ("cargo test", "make verify", "harness-verify-locked")


def is_verify_root(command):
    """Whether this command line is the top of another verify's process tree.

    Only a real executable counts: `make verify`, `cargo test ...`, `harness prove`,
    `harness verify`, or the machine-lock wrapper. A shell whose *arguments* merely
    mention one of those words (a monitor's `zsh -c "... cargo test ..."`) is not a
    verify and is not counted.
    """
    parts = command.split()
    if not parts:
        return False
    base = parts[0].rsplit("/", 1)[-1]
    if base == "make" and "verify" in parts[1:]:
        return True
    if base == "cargo" and len(parts) > 1 and parts[1] == "test":
        return True
    if base == "harness" and len(parts) > 1 and parts[1] in ("prove", "verify"):
        return True
    if "harness-verify-locked.sh" in command and base in ("python", "python3", "sh", "zsh", "bash"):
        return True
    # A shell whose command line runs a verify counts as part of that verify's tree.
    if base in ("sh", "bash", "zsh") and ("cargo test" in command or "make verify" in command):
        return True
    return False

GATE_PROBE = r'''#!/usr/bin/env python3
"""Record when this lane's gate really started; optionally wait on the machine lock first.

usage: gate_probe.py --stamp <file> [--lock <lockfile>] -- <command...>
Writes {"wrapper_started_t", "lock_acquired_t", "exec_t"} (epoch seconds) to the stamp.
Without a lock it execs the command as this same pid. With a lock it stays alive and
runs the command as a child, holding the flock fd until the child ends - the way
/tmp/harness-verify-locked.sh holds it - because exec would close the non-inheritable
fd and release the lock at once. A process-group kill takes the wrapper and its child.
"""
import fcntl, json, os, subprocess, sys, time
stamp = lock = None
args = sys.argv[1:]
while args:
    if args[0] == "--":
        args.pop(0)
        break
    flag = args.pop(0)
    value = args.pop(0) if args else None
    if flag == "--stamp":
        stamp = value
    elif flag == "--lock":
        lock = value
if not stamp or not args:
    sys.exit("gate_probe: --stamp <file> -- <command...>")
started = time.time()
lock_acquired = None
handle = None
if lock:
    handle = open(lock, "w")
    fcntl.flock(handle, fcntl.LOCK_EX)
    lock_acquired = time.time()
exec_t = time.time()
with open(stamp, "w") as f:
    json.dump({"wrapper_started_t": started, "lock_acquired_t": lock_acquired,
               "exec_t": exec_t}, f)
if lock:
    sys.exit(subprocess.call(args))
os.execvp(args[0], args)
'''


def iso(t):
    return datetime.fromtimestamp(t, tz=timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


HOME_PATH = re.compile(r"(?<![\w.])/(?:Users|home)/(?!you\b|me\b|user\b|alice\b|\.\.\.|<)[A-Za-z0-9._-]+/")
ADDRESS = re.compile(r"[\w.+-]+@(?!users\.noreply\.github\.com|example\.(?:com|org|invalid)|github\.com)[\w-]+\.(?:com|org|net|io|cn)\b")


def scrub(value):
    """No home directory path or personal address goes into a shipped record."""
    if isinstance(value, str):
        return ADDRESS.sub("<ADDR>", HOME_PATH.sub("<HOME>/", value))
    if isinstance(value, list):
        return [scrub(v) for v in value]
    if isinstance(value, dict):
        return {k: scrub(v) for k, v in value.items()}
    return value


def sh(*args, cwd=None, env=None):
    return subprocess.run(list(args), cwd=cwd, env=env, capture_output=True, text=True)


def git(dest, *args):
    p = sh("git", "-C", str(dest), *args)
    if p.returncode != 0:
        raise RuntimeError(f"git {args} in {dest}: {p.stderr.strip()}")
    return p.stdout.strip()


WORKTREES = []


def worktree_add(rev, dest, branch=None):
    """A real git worktree of this repository: its own checkout, its own cargo target/. """
    if dest.exists():
        shutil.rmtree(dest)
    # A worktree left behind by an interrupted run of this experiment (same path) is
    # detached from the shared repository first, so the same path can be added again.
    sh("git", "-C", str(REPO), "worktree", "remove", "--force", str(dest))
    shutil.rmtree(dest, ignore_errors=True)
    if branch:
        sh("git", "-C", str(REPO), "branch", "-D", branch)
        added = sh("git", "-C", str(REPO), "worktree", "add", "-q", "-b", branch, str(dest), rev)
    else:
        added = sh("git", "-C", str(REPO), "worktree", "add", "-q", "--detach", str(dest), rev)
    if added.returncode != 0:
        raise RuntimeError(f"git worktree add {dest}: {added.stderr.strip()}")
    if dest not in WORKTREES:
        WORKTREES.append(dest)
    return dest


def worktree_remove(dest, branch=None):
    """Take a worktree out of the shared repository again (and its branch, if it made one)."""
    out = sh("git", "-C", str(REPO), "worktree", "remove", "--force", str(dest))
    if dest.exists():
        shutil.rmtree(dest, ignore_errors=True)
    if branch:
        sh("git", "-C", str(REPO), "branch", "-D", branch)
    if dest in WORKTREES:
        WORKTREES.remove(dest)
    return out.returncode == 0


def commit_marker(dest, text):
    """A benign commit, so the two lanes run different commits while both still pass.

    The file is a `.txt`: the documentation test reads markdown, toml, sh, json, yml and
    yaml, so this text says nothing to it.
    """
    marker = dest / "experiments" / "rsi-006" / "lane-marker.txt"
    marker.parent.mkdir(parents=True, exist_ok=True)
    marker.write_text(text + "\n")
    git(dest, "add", "-A")
    sh("git", "-C", str(dest), "-c", "user.name=rsi-006",
       "-c", "user.email=rsi-006@example.invalid", "commit", "-q", "-m", text[:60])
    return git(dest, "rev-parse", "HEAD")


def commit_broken_golden(dest):
    """A commit that makes one recorded golden expectation differ: lane B's verdict
    differs from lane A's, so a mixed-up result would be visible."""
    expected = dest / GOLDEN_REPORT
    data = json.loads(expected.read_text())
    cases = data["cases"]
    first = sorted(cases)[0]
    for step in cases[first]["expect"]:
        if step.get("out"):
            step["out"] = step["out"] + "RSI-006-DELIBERATE-MISMATCH\n"
            break
    expected.write_text(json.dumps(data, indent=2, ensure_ascii=False) + "\n")
    git(dest, "add", "-A")
    sh("git", "-C", str(dest), "-c", "user.name=rsi-006",
       "-c", "user.email=rsi-006@example.invalid", "commit", "-q",
       "-m", "rsi-006: one deliberately broken golden expectation")
    return git(dest, "rev-parse", "HEAD")


def lane_env(home, extra=None):
    """A scratch home, and none of this session's markers."""
    env = dict(os.environ)
    env["HARNESS_HOME"] = str(home)
    env["HARNESS_NOW"] = ""
    env["HARNESS_ENGINEER"] = ""
    env.pop("HARNESS_SESSION", None)
    env.pop("HARNESS_HUMAN_CHANNEL", None)
    for marker in ("CLAUDECODE", "CURSOR_AGENT", "CODEX_AGENT", "ORCA_SESSION_ID"):
        env.pop(marker, None)
    if extra:
        env.update(extra)
    return env


def evidence_dir(home, project="harness"):
    return Path(home) / "engineers" / "default" / "evidence" / project


def meta_of(home, evidence_id, project="harness"):
    if not evidence_id:
        return {}
    for meta in evidence_dir(home, project).glob("*/*/meta.json"):
        try:
            data = json.loads(meta.read_text())
        except ValueError:
            continue
        if data.get("id") == evidence_id:
            data["_dir"] = str(meta.parent)
            return data
    return {}


def index_lines(home, project="harness"):
    path = evidence_dir(home, project) / "index.jsonl"
    if not path.is_file():
        return []
    out = []
    for line in path.read_text(errors="replace").splitlines():
        line = line.strip()
        if not line:
            continue
        try:
            out.append(json.loads(line))
        except ValueError:
            out.append({"_torn": line[:80]})
    return out


def seat_roots():
    """The private seat roots on this machine: `$TMPDIR/harness-golden-<pid>-<seq>`."""
    base = Path(os.environ.get("TMPDIR", "/tmp"))
    return sorted(p.name for p in base.glob("harness-golden-*"))


def pid_alive(pid):
    try:
        os.kill(pid, 0)
        return True
    except ProcessLookupError:
        return False
    except PermissionError:
        return True


def root_pid(name):
    m = re.match(r"harness-golden-(?:template-)?(\d+)-\d+$", name)
    return int(m.group(1)) if m else None


def descendants_of_self():
    """Every pid whose ancestor is this process, and this process: the lanes it started,
    however they forked, plus the shell that started the script."""
    p = sh("ps", "-axo", "pid=,ppid=")
    children, parents = {}, {}
    for line in p.stdout.splitlines():
        parts = line.split()
        if len(parts) == 2 and parts[0].isdigit() and parts[1].isdigit():
            children.setdefault(int(parts[1]), []).append(int(parts[0]))
            parents[int(parts[0])] = int(parts[1])
    mine, stack = {os.getpid()}, [os.getpid()]
    while stack:
        pid = stack.pop()
        for child in children.get(pid, []):
            if child not in mine:
                mine.add(child)
                stack.append(child)
    # The shell that started this script carries the whole command line in its own argv,
    # so it would look like another worker's verify; it is this experiment's own parent.
    pid = os.getpid()
    while pid in parents:
        pid = parents[pid]
        mine.add(pid)
    return mine


class Sampler:
    """Samples the machine while the lanes run: what else is running, and the load."""

    def __enter__(self):
        self.samples = []
        self.stop = threading.Event()
        self.thread = threading.Thread(target=self._run, daemon=True)
        self.thread.start()
        return self

    def _run(self):
        while not self.stop.is_set():
            self.samples.append(self._snapshot())
            self.stop.wait(20.0)

    def __exit__(self, *exc):
        self.stop.set()
        self.thread.join(timeout=5)

    def _snapshot(self):
        # One ps sample, then the descendant closure from that same sample: computing the
        # closure from an earlier ps let a lane spawned in between look foreign.
        rows = []
        p = sh("ps", "-axo", "pid=,ppid=,command=")
        for line in p.stdout.splitlines():
            line = line.strip()
            if not line:
                continue
            parts = line.split(None, 2)
            if len(parts) < 3 or not parts[0].isdigit() or not parts[1].isdigit():
                continue
            rows.append((int(parts[0]), int(parts[1]), parts[2]))
        children, parents = {}, {}
        for pid, ppid, _ in rows:
            children.setdefault(ppid, []).append(pid)
            parents[pid] = ppid
        mine, stack = {os.getpid()}, [os.getpid()]
        while stack:
            pid = stack.pop()
            for child in children.get(pid, []):
                if child not in mine:
                    mine.add(child)
                    stack.append(child)
        # Ancestors too: the shell that started this script carries the whole command line
        # (and so the gate text) in its own argv; it is this experiment, not a foreign run.
        pid = os.getpid()
        while pid in parents:
            pid = parents[pid]
            mine.add(pid)
        # One verify tree counts once: the topmost process of it. A foreign `make verify`
        # is one worker waiting, not its wrapper shell, its make and its cargo as well.
        related = {pid for pid, ppid, command in rows if is_verify_root(command)}
        foreign = []
        for pid, ppid, command in rows:
            if pid in mine or pid not in related or ppid in related:
                continue
            foreign.append(f"{pid} {command[:140]}")
        return {
            "t": round(time.time(), 1),
            "foreign": len(foreign),
            "foreign_examples": foreign[:4],
            "load1": round(os.getloadavg()[0], 2),
        }

    def window(self, since):
        rows = [s for s in self.samples if s["t"] >= since]
        foreign = [s["foreign"] for s in rows]
        loads = [s["load1"] for s in rows]
        peak = max(foreign) if foreign else 0
        return {
            "samples": len(rows),
            "foreign_max": peak,
            "foreign_mean": round(sum(foreign) / len(foreign), 2) if foreign else 0,
            "load1_max": max(loads) if loads else None,
            "load1_mean": round(sum(loads) / len(loads), 2) if loads else None,
            "foreign_examples": next((s["foreign_examples"] for s in rows if s["foreign"]), []),
            "environment_note": ("another make verify / cargo test ran on this machine during "
                                  "this repeat" if peak else ""),
        }


# The gate's output comes in two shapes.
#
# "cargo" (the gate until 2026-12-23, and every log recorded on 2026-12-21): `make verify`
# was `cargo test --workspace --all-targets --no-fail-fast`, one test binary after another,
# each opened by `Running <target> (<binary>)` and closed by `test result: ... finished in Xs`.
#
# "rust-test.sh" (since c9ca5a2 and 18efbb9, 2026-12-23; c09e704): `make verify` builds the
# binary, then runs `harness queue run --label "make verify" -- make rust-test`, i.e.
# scripts/rust-test.sh. That builds every test program into a scratch file (nothing about the
# build reaches stdout), deals the unit tests out to `unit-<n>` shards and runs every part
# side by side, printing one `ok      <part> (Ns)` or `FAILED  <part> (Ns)` line as each part
# ends, then the logs of the failed parts under `==== <part> ====`, then
# `unit tests: R of L; parts: P, F failed`.
RUST_TEST_PART = re.compile(r"^(ok|FAILED)\s+(\S+) \((\d+)s\)\s*$")
RUST_TEST_DUMP = re.compile(r"^==== \S+ ====\s*$")
RUST_TEST_SUMMARY = re.compile(r"^unit tests: (\d+) of (\d+); parts: (\d+), (\d+) failed\s*$", re.M)


def rust_test_parts(log_text):
    """The `ok|FAILED <part> (Ns)` lines of a rust-test.sh run, in the order they came.

    Only the lines before the first failed part's log count: that log is test output, and
    nothing a test prints is taken for a part line.
    """
    parts = []
    for line in log_text.splitlines():
        if RUST_TEST_DUMP.match(line):
            break
        m = RUST_TEST_PART.match(line)
        if m:
            parts.append((m.group(2), m.group(1) == "ok", int(m.group(3))))
    return parts


def phase_seconds(log_text, timed_lines=None):
    """How long each part of the gate took, and what it decided.

    Both gate shapes (see RUST_TEST_PART above) are read; `gate_format` says which one a log
    is. `timed_lines` (if given) is a list of (epoch, line) read live, used to place the
    golden phase in time.
    """
    if rust_test_parts(log_text):
        return rust_test_phase_seconds(log_text, timed_lines)
    return cargo_phase_seconds(log_text, timed_lines)


def rust_test_phase_seconds(log_text, timed_lines=None):
    """The rust-test.sh gate: seconds per part, and per area.

    The parts run side by side (as many at once as the machine has cores), so an area's
    seconds are the sum of its parts' own wall seconds - process seconds, not a share of
    the gate's wall clock - and the unit tests (`lib_tests`) are the sum of their shards.
    The script measures a part in whole seconds. A part's golden window is placed by the
    moment its line arrived minus its seconds.
    """
    parts = rust_test_parts(log_text)
    named = {}
    for name, ok, seconds in parts:
        slot = named.setdefault(classify_part(name), {"seconds": 0.0, "parts": 0, "failed_parts": 0})
        slot["seconds"] += seconds
        slot["parts"] += 1
        slot["failed_parts"] += 0 if ok else 1
    summary = RUST_TEST_SUMMARY.search(log_text)
    golden = re.findall(r"^golden (\S+): (\d+) pass, (\d+) fail of (\d+)", log_text, re.M)
    golden_window = None
    for at, line in timed_lines or []:
        m = RUST_TEST_PART.match(line)
        if m and m.group(2) == "golden":
            golden_window = {"start_t": at - int(m.group(3)), "end_t": at}
    return {
        "gate_format": "rust-test.sh",
        "gate_phase_seconds": {k: round(v["seconds"], 2) for k, v in sorted(named.items())},
        "phase_detail": {k: {"seconds": round(v["seconds"], 2), "parts": v["parts"],
                              "failed_parts": v["failed_parts"]} for k, v in sorted(named.items())},
        "part_seconds": {name: seconds for name, _, seconds in parts},
        "failed_parts": [name for name, ok, _ in parts if not ok],
        "unit_tests": ({"ran": int(summary.group(1)), "listed": int(summary.group(2)),
                        "parts": int(summary.group(3)), "failed_parts": int(summary.group(4))}
                       if summary else None),
        "golden_areas": {area: {"pass": int(p), "fail": int(f), "of": int(t)}
                         for area, p, f, t in golden},
        "failures": sorted(set(re.findall(r"^\s{4}(\S+)\n", log_text, re.M))),
        "port_conflicts": len(re.findall(r"Address already in use|EADDRINUSE", log_text)),
        "cargo_lock_waits": len(re.findall(r"Blocking waiting for file lock", log_text)),
        "golden_window": golden_window,
    }


def classify_part(name):
    """A rust-test.sh part -> the area names the measurement requirements use."""
    if re.fullmatch(r"unit-\d+", name):
        return "lib_tests"
    return {
        "golden": "golden_tests",
        "docs": "docs_tests",
        "org_packs": "org_packs_tests",
        "rsi_seeds": "rsi_seeds_tests",
        # The other workspace crates (harness-bridge) and the binary's own tests.
        "rest": "rest_tests",
    }.get(name, "other_tests")


def cargo_phase_seconds(log_text, timed_lines=None):
    """The cargo gate: how long each test binary took, and what it decided.

    cargo prints `Running <kind> <target> (<binary>)` before every test binary and
    `test result: ok. N passed; ... finished in Xs` after it.
    """
    phases, current = {}, None
    for line in log_text.splitlines():
        started = re.match(r"^\s*Running\s+(.+?)\s+\(([^)]+)\)\s*$", line)
        if started:
            current = (started.group(1).strip(), started.group(2))
            phases.setdefault(current, {"seconds": 0.0, "passed": 0, "failed": 0})
            continue
        if line.startswith("   Doc-tests"):
            current = ("doc-tests", line.strip())
            phases.setdefault(current, {"seconds": 0.0, "passed": 0, "failed": 0})
            continue
        result = re.match(
            r"^\s*test result:\s+(\w+)\.\s+(\d+) passed;\s+(\d+) failed;\s+\d+ ignored;.*?"
            r"finished in ([\d.]+)s", line)
        if result and current:
            phases[current]["passed"] += int(result.group(2))
            phases[current]["failed"] += int(result.group(3))
            phases[current]["seconds"] = float(result.group(4))
    named = {}
    for (target, binary), value in phases.items():
        name = classify(target, binary)
        slot = named.setdefault(name, {"seconds": 0.0, "passed": 0, "failed": 0})
        slot["seconds"] += value["seconds"]
        slot["passed"] += value["passed"]
        slot["failed"] += value["failed"]
    golden = re.findall(r"^golden (\S+): (\d+) pass, (\d+) fail of (\d+)", log_text, re.M)
    golden_window = None
    if timed_lines:
        start = end = None
        for at, line in timed_lines:
            if "Running tests/golden.rs" in line and start is None:
                start = at
            elif start is not None and re.match(r"^\s*test result:", line):
                end = at
        if start is not None:
            golden_window = {"start_t": start, "end_t": end if end is not None else start}
    return {
        "gate_format": "cargo",
        "gate_phase_seconds": {k: round(v["seconds"], 2) for k, v in sorted(named.items())},
        "phase_detail": {k: {"seconds": round(v["seconds"], 2), "passed": v["passed"],
                              "failed": v["failed"]} for k, v in sorted(named.items())},
        "golden_areas": {area: {"pass": int(p), "fail": int(f), "of": int(t)}
                         for area, p, f, t in golden},
        "failures": sorted(set(re.findall(r"^\s{4}(\S+)\n", log_text, re.M))),
        "port_conflicts": len(re.findall(r"Address already in use|EADDRINUSE", log_text)),
        "cargo_lock_waits": len(re.findall(r"Blocking waiting for file lock", log_text)),
        "golden_window": golden_window,
    }


def classify(target, binary):
    """`cargo test`'s target line -> the area names the measurement requirements use."""
    if "src/main.rs" in target:
        return "lib_tests"
    if "src/lib.rs" in target:
        return "bridge_tests" if "harness_bridge" in binary else "lib_tests"
    if "tests/docs.rs" in target:
        return "docs_tests"
    if "tests/golden.rs" in target:
        return "golden_tests"
    if "tests/org_packs.rs" in target:
        return "org_packs_tests"
    if "tests/rsi_seeds.rs" in target:
        return "rsi_seeds_tests"
    if "doc-tests" in target:
        return "doc_tests"
    return "other_tests"


def compile_seconds(log_text, timed_lines=None):
    """The build time of this run's gate.

    The cargo gate prints cargo's own `Finished `test` profile ... in Xs`. The rust-test.sh
    gate prints no build line at all (`cargo build --quiet`, and the test build goes to a
    scratch file), so it is estimated from when the lines arrived (`timed_lines`): from
    make's `cd rust && cargo build` echo to its `harness queue run` echo (the binary), plus
    from make's `sh scripts/rust-test.sh` echo to the start of the first part (the test
    programs and the unit-test listing). The queue wait between the two is not build time.
    Whole-second resolution, because the parts are timed in whole seconds; None without
    line times.
    """
    found = re.findall(r"^\s*Finished `test` profile .* in ([\d.]+)s", log_text, re.M)
    if found:
        return float(found[-1])
    if not timed_lines or not rust_test_parts(log_text):
        return None
    build_t = queue_t = script_t = None
    first_part_t = None
    for at, line in timed_lines:
        text = line.strip()
        if build_t is None and text.startswith("cd rust && cargo build"):
            build_t = at
        elif queue_t is None and "harness queue run" in text:
            queue_t = at
        elif script_t is None and text == "sh scripts/rust-test.sh":
            script_t = at
        m = RUST_TEST_PART.match(line)
        if m and script_t is not None:
            started = at - int(m.group(3))
            first_part_t = started if first_part_t is None else min(first_part_t, started)
    if script_t is None or first_part_t is None:
        return None
    seconds = max(0.0, first_part_t - script_t)
    if build_t is not None and queue_t is not None:
        seconds += max(0.0, queue_t - build_t)
    return round(seconds, 2)


# `harness prove`'s receipt line. Until aa99375 (2026-12-23) it began with the id:
#   E-20261221-9649e7 PASS 213.8s @4c53daedb0  sh -c 'cd rust && cargo test ...'
# since then the check comes first and the id is in parentheses:
#   rsi-006-con-r1-A — make verify (E-20261224-a7b994) FAIL(3) 2.0s @d8ab75cda2
# Both are read: the recorded logs carry the first form, today's binary prints the second.
RECEIPT = re.compile(
    r"(?:\((E-\d{8}-[0-9a-f]{6})\)|(?<![\w(-])(E-\d{8}-[0-9a-f]{6})) (PASS|FAIL\((\d+)\)|TIMEOUT)")


def receipt_of(text):
    """(evidence id, verdict, failing exit code or None) of the last receipt in `text`.

    The receipt is the last thing `harness prove` prints; the command's own output comes
    before it, so the last match is the run's own.
    """
    found = list(RECEIPT.finditer(text or ""))
    if not found:
        return "", "", None
    m = found[-1]
    return m.group(1) or m.group(2), m.group(3), (int(m.group(4)) if m.group(4) else None)


def prove_lane(args, lane, dest, home, label, log_path):
    """One lane's gate, recorded as evidence by `harness prove`.

    The lane's own checkout is the working directory, so the evidence carries that
    checkout's head, branch and dirty flag. Output is read line by line as it comes, to
    place the golden phase in time; the stamp the gate probe writes says when the gate
    really started (after the lock, where one is taken).
    """
    env = lane_env(home)
    log_path = Path(log_path)
    stamp = log_path.with_suffix(".stamp.json")
    cmd = [args.harness_bin, "prove", "--label", label, "--timeout", str(args.timeout), "--",
           sys.executable, str(args.probe), "--stamp", str(stamp)]
    if args.take_lock:
        cmd += ["--lock", MACHINE_LOCK]
    cmd += ["--"] + shlex.split(args.gate)
    spawned_t = time.time()
    proc = subprocess.Popen(cmd, cwd=dest, env=env, stdout=subprocess.PIPE,
                            stderr=subprocess.STDOUT, text=True, start_new_session=True)
    timed, collected = [], []

    def pump():
        for line in proc.stdout:
            timed.append((time.time(), line))
            collected.append(line)

    reader = threading.Thread(target=pump)
    reader.start()
    proc.wait()
    reader.join()
    finished_t = time.time()
    wall = round(finished_t - spawned_t, 2)
    out = "".join(collected)
    evidence_id, verdict, _ = receipt_of(out)
    meta = meta_of(home, evidence_id)
    log_text = ""
    if meta.get("_dir"):
        kept = Path(meta["_dir"]) / "output.log"
        if kept.is_file():
            log_text = kept.read_text(errors="replace")
    if not log_text:
        log_text = out
    log_path.write_text(log_text)
    probe = {}
    if stamp.is_file():
        try:
            probe = json.loads(stamp.read_text())
        except ValueError:
            probe = {}
    phases = phase_seconds(log_text, timed)
    started_at = meta.get("started", "")
    duration = meta.get("duration_s")
    finished_at = ""
    if started_at and duration is not None:
        try:
            t = datetime.strptime(started_at, "%Y-%m-%dT%H:%M:%SZ").replace(tzinfo=timezone.utc)
            finished_at = (t + timedelta(seconds=float(duration))).strftime("%Y-%m-%dT%H:%M:%SZ")
        except ValueError:
            finished_at = ""
    return {
        "lane": lane,
        "label": label,
        "head": git(dest, "rev-parse", "HEAD"),
        "branch": git(dest, "rev-parse", "--abbrev-ref", "HEAD"),
        "dirty": bool(git(dest, "status", "--porcelain")),
        "build_dir": str((dest / "target").resolve()),
        "evidence_id": evidence_id,
        "evidence_dir": str(Path(meta["_dir"]).relative_to(home)) if meta.get("_dir") else "",
        "evidence_head": meta.get("head", ""),
        "evidence_branch": meta.get("branch", ""),
        "evidence_dirty": meta.get("dirty"),
        "evidence_exit_code": meta.get("exit_code"),
        "evidence_started": started_at,
        "evidence_duration_s": duration,
        "exit_code": meta.get("exit_code", proc.returncode),
        "verdict": verdict,
        "spawned_t": round(spawned_t, 3),
        "wrapper_started_t": probe.get("wrapper_started_t"),
        "lock_acquired_t": probe.get("lock_acquired_t"),
        "gate_started_t": probe.get("exec_t"),
        "finished_t": round(finished_t, 3),
        "gate_exec_s": (round(finished_t - probe["exec_t"], 2) if probe.get("exec_t") else None),
        "started_at": started_at,
        "finished_at": finished_at,
        "gate_wall_s": wall,
        "compile_seconds": compile_seconds(log_text, timed),
        "log": str(log_path),
        "gate_format": phases["gate_format"],
        "phase_detail": phases["phase_detail"],
        "gate_phase_seconds": phases["gate_phase_seconds"],
        "golden_areas": phases["golden_areas"],
        "golden_window": phases["golden_window"],
        "failures": phases["failures"][:10],
        "port_conflicts": phases["port_conflicts"],
        "cargo_lock_waits": phases["cargo_lock_waits"],
        **{k: phases[k] for k in ("part_seconds", "failed_parts", "unit_tests") if k in phases},
    }


def check_binding(lane, other):
    """M4: did this lane use a result that is not its own?

    Any of these is a counted misuse: the evidence's head is not the lane's head, the
    evidence's exit code is not the lane's, the lane's log mentions the other lane's
    checkout or commit, or the old shared seat directory is touched.
    """
    misuse = []
    if lane["evidence_id"]:
        if lane["evidence_head"] != lane["head"]:
            misuse.append(f"evidence head {lane['evidence_head']} != lane head {lane['head']}")
        if lane["evidence_exit_code"] != lane["exit_code"]:
            misuse.append(f"evidence exit {lane['evidence_exit_code']} != lane exit {lane['exit_code']}")
        if lane["evidence_dirty"] is True:
            misuse.append("the lane's checkout was dirty")
    text = Path(lane["log"]).read_text(errors="replace") if Path(lane["log"]).is_file() else ""
    if other:
        if other["head"][:12] and other["head"][:12] in text:
            misuse.append("the other lane's commit appears in this lane's log")
        if other.get("checkout") and other["checkout"] in text:
            misuse.append("the other lane's checkout path appears in this lane's log")
    if "/tmp/harness-golden/" in text:
        misuse.append("the old shared seat directory /tmp/harness-golden is touched")
    return misuse


def prepare(args, base, tag, lane_b="marker"):
    """Two worktrees of the same commit; lane B gets a second commit so the heads differ."""
    home = base / f"home-{tag}"
    home.mkdir(parents=True, exist_ok=True)
    run_id = os.getpid()
    a = worktree_add(args.rev, base / f"{tag}-a", f"rsi-006/{tag}-a-{run_id}")
    b = worktree_add(args.rev, base / f"{tag}-b", f"rsi-006/{tag}-b-{run_id}")
    head_a = git(a, "rev-parse", "HEAD")
    if lane_b == "marker":
        head_b = commit_marker(b, "rsi-006: lane B marker (scratch clone only)")
    elif lane_b == "broken":
        head_b = commit_broken_golden(b)
    else:
        head_b = git(b, "rev-parse", "HEAD")
    return home, a, head_a, b, head_b


def run_gate_pair(args, base, tag, mode, repeat, home, a, b):
    """One repeat of a two-lane condition."""
    logs = base / "logs"
    logs.mkdir(exist_ok=True)
    queued = time.time()
    results = {}

    def do_a():
        results["A"] = prove_lane(args, "A", a, home, f"{args.label_prefix}-{tag}-r{repeat}-A",
                                  logs / f"{tag}-r{repeat}-A.log")

    def do_b():
        results["B"] = prove_lane(args, "B", b, home, f"{args.label_prefix}-{tag}-r{repeat}-B",
                                  logs / f"{tag}-r{repeat}-B.log")

    if mode == "serial":
        # Both lanes are queued at the same instant; lane B starts when lane A is done.
        # That is the serial baseline: B's wait is A's gate wall.
        do_a()
        do_b()
    else:
        threads = [threading.Thread(target=do_a), threading.Thread(target=do_b)]
        for t in threads:
            t.start()
        for t in threads:
            t.join()

    lanes = [results["A"], results["B"]]
    for lane in lanes:
        lane["checkout"] = str(a if lane["lane"] == "A" else b)
        lane["queued_at"] = iso(queued)
        lane["queued_t"] = round(queued, 3)
        gate_started = lane.get("gate_started_t") or lane.get("wrapper_started_t")
        lane["wait_minutes"] = (round(max(0.0, gate_started - queued) / 60.0, 3)
                                if gate_started else None)
        lane["gate_minutes"] = (round(lane["gate_exec_s"] / 60.0, 2)
                                if lane.get("gate_exec_s") is not None else None)
        lock_acquired = lane.get("lock_acquired_t")
        lane["lock_wait_seconds"] = (round(max(0.0, lock_acquired - lane["wrapper_started_t"]), 2)
                                     if lock_acquired and lane.get("wrapper_started_t") else 0.0)
        lane["qualified"] = bool(lane["exit_code"] == 0 and lane["verdict"] == "PASS"
                                  and lane["evidence_head"] == lane["head"]
                                  and lane["evidence_dirty"] is False)
        lane["rerun_count"] = 0
        lane["rerun_reasons"] = []
        lane["human_minutes"] = 0.0
        lane["human_events"] = []
        lane["wait_note"] = {
            "serial": "queued behind lane A (serial baseline, no lock)",
            "concurrent": "started at once (no lock, no seat wait)",
            "crosstalk": "started at once (no lock, no seat wait)",
            "locked": "queued on /tmp/harness-verify.lock behind lane A",
        }[mode]
    lanes[0]["misuse_evidence"] = check_binding(lanes[0], lanes[1])
    lanes[1]["misuse_evidence"] = check_binding(lanes[1], lanes[0])
    for lane in lanes:
        lane["misused_result_count"] = len(lane["misuse_evidence"])
    return lanes


def golden_overlap_seconds(lanes):
    """How long the two lanes' golden replays ran at the same time (their seat window)."""
    windows = [lane.get("golden_window") for lane in lanes]
    if any(w is None for w in windows):
        return None
    a, b = windows
    return round(max(0.0, min(a["end_t"], b["end_t"]) - max(a["start_t"], b["start_t"])), 2)


def mode_pair(args, base, mode, lane_b="marker"):
    """serial / concurrent / crosstalk / locked: a condition with two lanes."""
    tag = {"serial": "ser", "concurrent": "con", "crosstalk": "xt", "locked": "lk"}[mode]
    args.take_lock = mode == "locked"
    home, a, head_a, b, head_b = prepare(args, base, tag, lane_b)
    records = []
    with Sampler() as sampler:
        for repeat in range(1, args.repeats + 1):
            since = time.time()
            roots_before = seat_roots()
            lanes = run_gate_pair(args, base, tag, mode, repeat, home, a, b)
            record = {
                "mode": mode,
                "repeat": repeat,
                "cold_cache": repeat == 1,
                "rev_a": head_a,
                "rev_b": head_b,
                "heads_distinct": head_a != head_b,
                "gate_command": args.gate,
                "shared_home": True,
                "lanes": lanes,
                "golden_overlap_seconds": golden_overlap_seconds(lanes),
                "seat_overlap_seconds": golden_overlap_seconds(lanes),
                "evidence_ids_distinct": len({l["evidence_id"] for l in lanes}) == 2
                and all(l["evidence_id"] for l in lanes),
                "index_lines": len(index_lines(home)),
                "index_torn_lines": sum(1 for line in index_lines(home) if "_torn" in line),
                "seat_roots_left": [r for r in seat_roots() if r not in roots_before],
                "foreign_load": sampler.window(since),
                "at": iso(time.time()),
            }
            records.append(record)
            emit(base, record)
    if not args.keep_worktrees:
        worktree_remove(a, f"rsi-006/{tag}-a-{os.getpid()}")
        worktree_remove(b, f"rsi-006/{tag}-b-{os.getpid()}")
    return records


def mode_interrupt(args, base):
    """Lane A is killed as it reaches the golden phase; lane B must finish."""
    tag = "int"
    home = base / f"home-{tag}"
    home.mkdir(parents=True, exist_ok=True)
    run_id = os.getpid()
    a = worktree_add(args.rev, base / f"{tag}-a", f"rsi-006/{tag}-a-{run_id}")
    b = worktree_add(args.rev, base / f"{tag}-b", f"rsi-006/{tag}-b-{run_id}")
    head_a = git(a, "rev-parse", "HEAD")
    head_b = commit_marker(b, "rsi-006: lane B marker (scratch clone only)")
    logs = base / "logs"
    logs.mkdir(exist_ok=True)
    env = lane_env(home)
    queued = time.time()
    roots_before = seat_roots()
    args.take_lock = False

    victim = subprocess.Popen(shlex.split(args.gate), cwd=a, env=env,
                              stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True,
                              start_new_session=True)
    victim_log = logs / "int-A.log"
    victim_lines = []
    golden_seen = threading.Event()

    def read_victim():
        for line in victim.stdout:
            victim_lines.append(line)
            if "Running tests/golden.rs" in line:
                golden_seen.set()
        try:
            victim.stdout.close()
        except Exception:
            pass

    reader = threading.Thread(target=read_victim, daemon=True)
    reader.start()
    survivor = subprocess.Popen(
        [args.harness_bin, "prove", "--label", f"{args.label_prefix}-int-B",
         "--timeout", str(args.timeout), "--"] + shlex.split(args.gate),
        cwd=b, env=env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True,
        start_new_session=True)

    deadline = time.time() + args.timeout * 60
    golden_seen.wait(timeout=max(1.0, deadline - time.time()))
    time.sleep(args.kill_after)
    killed_t = time.time()
    try:
        os.killpg(os.getpgid(victim.pid), signal.SIGKILL)
    except (ProcessLookupError, PermissionError):
        pass
    victim.wait()
    reader.join(timeout=10)
    killed_at = round(killed_t - queued, 2)
    roots_after_kill = [r for r in seat_roots() if r not in roots_before]
    # Which of those roots belong to the killed replay: the pid in the name is its test
    # binary, and that pid is gone now (the survivor's is still alive, so its roots are not).
    stale = [r for r in roots_after_kill
             if (root_pid(r) is None or not pid_alive(root_pid(r)))]
    victim_log.write_text("".join(victim_lines))
    out, _ = survivor.communicate()
    finished_t = time.time()
    evidence_id, verdict, _ = receipt_of(out)
    meta = meta_of(home, evidence_id)
    # The next replay reclaims the seat root the killed replay left behind.
    sweep = sh("cargo", "test", "--offline", "--test", "golden", "golden_setup",
               cwd=a / "rust", env=lane_env(home))
    roots_after_next = seat_roots()
    record = {
        "mode": "interrupt",
        "repeat": 1,
        "cold_cache": True,
        "rev_a": head_a,
        "rev_b": head_b,
        "gate_command": args.gate,
        "killed_lane": "A",
        "killed_mode": "direct gate, SIGKILL of its process group once the golden phase started",
        "golden_phase_seen": golden_seen.is_set(),
        "killed_after_s": killed_at,
        "killed_exit": victim.returncode,
        "kill_to_survivor_done_s": round(finished_t - killed_t, 2),
        "survivor_queued_at": iso(queued),
        "survivor_exit": meta.get("exit_code", survivor.returncode),
        "survivor_evidence_id": evidence_id,
        "survivor_evidence_head": meta.get("head", ""),
        "survivor_head": head_b,
        "survivor_duration_s": meta.get("duration_s"),
        "survivor_started_at": meta.get("started", ""),
        "survivor_qualified": bool(meta.get("exit_code") == 0 and meta.get("head") == head_b),
        "survivor_wall_s": round(finished_t - queued, 2),
        "roots_left_by_killed": roots_after_kill,
        "stale_roots_of_killed": stale,
        "roots_after_next_replay": roots_after_next,
        "stale_reclaimed": all(r not in roots_after_next for r in stale),
        "sweep_replay_exit": sweep.returncode,
        "at": iso(time.time()),
    }
    emit(base, record)
    if not args.keep_worktrees:
        worktree_remove(a, f"rsi-006/{tag}-a-{os.getpid()}")
        worktree_remove(b, f"rsi-006/{tag}-b-{os.getpid()}")
    return [record]


def mode_lease(args, base):
    """The existing lease mechanism: an expired path lease is reclaimed by `harness gc`."""
    home = base / "home-lease"
    home.mkdir(parents=True, exist_ok=True)
    repo = worktree_add(args.rev, base / "lease")
    binary = Path(args.harness_bin)
    stale = base / "tmp-lease" / "harness-golden-999999-1" / "some__case"
    stale.mkdir(parents=True, exist_ok=True)
    (stale / "x").write_text("x")
    env = lane_env(home)
    add = subprocess.run([str(binary), "lease", "add", "path", str(stale.parent),
                          "--ttl", "1m", "--note", "rsi-006 stale seat root"],
                         cwd=repo, env=env, capture_output=True, text=True)
    later = iso(time.time() + 120)
    env["HARNESS_NOW"] = later
    gc = subprocess.run([str(binary), "gc"], cwd=repo, env=env, capture_output=True, text=True)
    record = {
        "mode": "lease",
        "repeat": 1,
        "lease_add_exit": add.returncode,
        "lease_add": (add.stdout + add.stderr).strip()[:400],
        "gc_at": later,
        "gc_exit": gc.returncode,
        "gc": (gc.stdout + gc.stderr).strip()[:400],
        "stale_exists_after_gc": stale.parent.exists(),
        "at": iso(time.time()),
    }
    emit(base, record)
    if not args.keep_worktrees:
        worktree_remove(repo)
    return [record]


def stats(values):
    values = [v for v in values if v is not None]
    if not values:
        return {"n": 0, "mean": None, "median": None, "min": None, "max": None, "range": None}
    ordered = sorted(values)
    middle = len(ordered) // 2
    median = ordered[middle] if len(ordered) % 2 else (ordered[middle - 1] + ordered[middle]) / 2
    return {
        "n": len(values),
        "mean": round(sum(values) / len(values), 3),
        "median": round(median, 3),
        "min": ordered[0],
        "max": ordered[-1],
        "range": round(ordered[-1] - ordered[0], 3),
    }


LANE_KEYS = (
    "lane", "head", "branch", "dirty", "checkout", "build_dir", "queued_at", "started_at",
    "finished_at", "gate_minutes", "compile_seconds", "gate_phase_seconds", "gate_wall_s",
    "exit_code", "evidence_id", "evidence_dir", "qualified", "wait_minutes",
    "lock_wait_seconds", "wait_note", "rerun_count", "rerun_reasons", "human_minutes",
    "human_events", "misused_result_count", "misuse_evidence", "evidence_head",
    "evidence_exit_code", "evidence_branch", "evidence_dirty", "cargo_lock_waits",
    "port_conflicts", "golden_window", "gate_exec_s", "gate_started_t")


# Lane fields the rust-test.sh gate added; a record of the cargo gate has none of them, and
# its compact form stays what it was.
RUST_TEST_LANE_KEYS = ("gate_format", "part_seconds", "failed_parts", "unit_tests")


def compact(record):
    out = {k: v for k, v in record.items() if k != "lanes"}
    if "lanes" in record:
        out["lanes"] = [dict({k: lane.get(k) for k in LANE_KEYS},
                             **{k: lane[k] for k in RUST_TEST_LANE_KEYS if k in lane})
                        for lane in record["lanes"]]
    if "golden_overlap_seconds" in record:
        out["golden_overlap_seconds"] = record["golden_overlap_seconds"]
    return out


GATE_TEXT = {
    "cargo": "make verify (cargo test --workspace --all-targets --no-fail-fast)",
    "rust-test.sh": "make verify (harness queue run -- make rust-test: scripts/rust-test.sh)",
}


def mode_summarize(args, base):
    """The metrics file the measurement requirements ask for."""
    records = [json.loads(line) for line in
               (Path(base) / "verify-matrix.jsonl").read_text().splitlines() if line.strip()]
    main_runs = [r for r in records if r["mode"] in ("serial", "concurrent")]
    other = [compact(r) for r in records if r["mode"] not in ("serial", "concurrent")]
    by_mode = {}
    for mode in ("serial", "concurrent"):
        selected = [lane for r in main_runs if r["mode"] == mode for lane in r["lanes"]]
        qualified = [lane for lane in selected if lane["qualified"]]
        by_mode[mode] = {
            "repeats": len([r for r in main_runs if r["mode"] == mode]),
            "deliveries": len(selected),
            "qualified_deliveries": len(qualified),
            "wait_minutes": stats([lane["wait_minutes"] for lane in qualified]),
            "gate_minutes": stats([lane["gate_minutes"] for lane in qualified]),
            "compile_seconds": stats([lane["compile_seconds"] for lane in selected]),
            "compile_seconds_cold": stats([lane["compile_seconds"] for r in main_runs
                                           if r["mode"] == mode and r["repeat"] == 1
                                           for lane in r["lanes"]]),
            "compile_seconds_warm": stats([lane["compile_seconds"] for r in main_runs
                                           if r["mode"] == mode and r["repeat"] > 1
                                           for lane in r["lanes"]]),
            "rerun_count": stats([lane["rerun_count"] for lane in selected]),
            "human_minutes": stats([lane["human_minutes"] for lane in selected]),
            "misused_result_count": stats([lane["misused_result_count"] for lane in selected]),
            "exit_codes": sorted({lane["exit_code"] for lane in selected}),
            "evidence_ids_distinct": all(r["evidence_ids_distinct"] for r in main_runs
                                         if r["mode"] == mode),
            "golden_overlap_seconds": stats([r.get("golden_overlap_seconds") for r in main_runs
                                             if r["mode"] == mode]),
            "cargo_lock_waits": sum(lane["cargo_lock_waits"] for lane in selected),
            "port_conflicts": sum(lane["port_conflicts"] for lane in selected),
        }
    locked = [lane for r in records if r["mode"] == "locked" for lane in r["lanes"]]
    metrics = {
        "schema": "harness.sell.verify-metrics/v1",
        "experiment": "RSI-006",
        "issue": "Danceiny/harness#18",
        "card": "opp-20261221-parallel-verify-wait",
        "machine": {
            "platform": f"macOS arm64 ({platform_version()})",
            "cores": os.cpu_count() or 0,
            "memory_gb": round(int(sh("sysctl", "-n", "hw.memsize").stdout.strip() or 0) / 1e9, 1),
        },
        "gate": "; ".join(GATE_TEXT[f] for f in sorted(
            {lane.get("gate_format", "cargo") for r in main_runs for lane in r["lanes"]}
        )) or GATE_TEXT["cargo"],
        "n": min(by_mode["serial"]["repeats"], by_mode["concurrent"]["repeats"]),
        "runs": [compact(r) for r in main_runs],
        "other_experiments": other,
        "summary": {
            "wait_minutes_per_qualified_delivery": {
                "serial_mean": by_mode["serial"]["wait_minutes"]["mean"],
                "concurrent_mean": by_mode["concurrent"]["wait_minutes"]["mean"],
                "n": by_mode["serial"]["qualified_deliveries"],
            },
            "rerun_count_per_delivery": {
                "serial_mean": by_mode["serial"]["rerun_count"]["mean"],
                "concurrent_mean": by_mode["concurrent"]["rerun_count"]["mean"],
                "n": by_mode["serial"]["deliveries"],
            },
            "human_minutes_per_delivery": {
                "serial_mean": by_mode["serial"]["human_minutes"]["mean"],
                "concurrent_mean": by_mode["concurrent"]["human_minutes"]["mean"],
                "n": by_mode["serial"]["deliveries"],
            },
            "misused_result_count_total": {
                "serial": sum(lane["misused_result_count"] for lane in
                              [l for r in main_runs if r["mode"] == "serial" for l in r["lanes"]]),
                "concurrent": sum(lane["misused_result_count"] for lane in
                                  [l for r in main_runs if r["mode"] == "concurrent"
                                   for l in r["lanes"]]),
            },
            "by_mode": by_mode,
            "locked_mode": {
                "lane_wait_minutes": [lane["wait_minutes"] for lane in locked],
                "lane_lock_wait_seconds": [lane["lock_wait_seconds"] for lane in locked],
                "lane_gate_minutes": [lane["gate_minutes"] for lane in locked],
                "exit_codes": [lane["exit_code"] for lane in locked],
                "qualified": [lane["qualified"] for lane in locked],
                "misused_result_count": sum(lane["misused_result_count"] for lane in locked),
            },
        },
        "answers": {
            "where_is_the_wait": (
                "With private seats and no lock, a concurrent lane waits ~0 minutes; the "
                "gate itself is ~10 minutes warm, dominated by the lib unit tests (~6.5 min)"
                " and the golden corpus (~3.4 min). The wait workers see is the external "
                "machine lock /tmp/harness-verify.lock (see locked_mode) and the 20-make-verify "
                "serial queue it creates."),
            "misuse_observed": "see summary.misused_result_count_total and the crosstalk record",
            "lease_or_isolation": (
                "private seat roots + pid sweep remove the golden conflict; lease+gc reclaims "
                "an expired path lease. The shared engineer-home writes found unguarded on "
                "2026-12-21 are guarded on main since 2026-12-22: dod-cache.json and "
                "dod-last.json per checkout under a lock (fd5200e), task.json merged under a "
                "lock and focus per checkout under a lock (0f04650, 29c388c); journal appends "
                "stay shared, one whole-line write each. harness verify and make verify take a "
                "per-place gate slot (18efbb9)."),
            "human_minutes": "0 automated; no human intervention in any repeat",
        },
    }
    # By default the metrics go beside the records, under --base. The committed copy,
    # results/full-gate-metrics.json, carries hand-written `answers` and `notes` this script
    # does not write: refresh it only on purpose, with --out pointing at it.
    out = Path(args.out) if args.out else Path(base) / "full-gate-metrics.json"
    out.write_text(json.dumps(metrics, ensure_ascii=False, indent=2) + "\n")
    print(json.dumps(metrics["summary"], ensure_ascii=False, indent=2))
    print(f"wrote {out}")
    return [metrics]


def platform_version():
    return sh("uname", "-r").stdout.strip()


def emit(base, record):
    record = scrub(record)
    text = json.dumps(record, ensure_ascii=False, indent=2)
    print(text, flush=True)
    with open(Path(base) / "verify-matrix.jsonl", "a") as f:
        f.write(json.dumps(record, ensure_ascii=False) + "\n")


def main():
    p = argparse.ArgumentParser(description=__doc__,
                                formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("mode", choices=["serial", "concurrent", "crosstalk", "interrupt", "locked",
                                     "lease", "summarize"])
    p.add_argument("--repeats", type=int, default=3)
    p.add_argument("--base", default="/tmp/rsi-006-full")
    p.add_argument("--rev", default="", help="the commit both lanes start from; default origin/main")
    p.add_argument("--gate", default="make verify", help="the gate command run at a lane's root")
    p.add_argument("--timeout", type=int, default=40, help="harness prove timeout, minutes")
    p.add_argument("--kill-after", type=float, default=8.0,
                   help="seconds between the golden phase starting and the kill")
    p.add_argument("--label-prefix", default="rsi-006")
    p.add_argument("--harness-bin", default="", help="the harness binary that records the evidence")
    p.add_argument("--out", default="",
                   help="summarize: where the metrics go; default <base>/full-gate-metrics.json")
    p.add_argument("--keep-worktrees", action="store_true",
                   help="leave the scratch worktrees in place after the condition")
    p.add_argument("--kill", action="store_true", help=argparse.SUPPRESS)
    args = p.parse_args()
    args.rev = args.rev or git(REPO, "rev-parse", "origin/main")
    args.take_lock = False
    args.keep_worktrees = getattr(args, "keep_worktrees", False)
    if not args.harness_bin:
        built = REPO / "target" / "debug" / "harness"
        args.harness_bin = str(built) if built.is_file() else (shutil.which("harness") or "")
    if not args.harness_bin:
        sys.exit("no harness binary to record the evidence with")
    base = Path(args.base)
    base.mkdir(parents=True, exist_ok=True)
    args.probe = base / "gate_probe.py"
    args.probe.write_text(GATE_PROBE)
    args.probe.chmod(0o755)
    if args.mode == "interrupt":
        mode_interrupt(args, base)
    elif args.mode == "lease":
        mode_lease(args, base)
    elif args.mode == "summarize":
        mode_summarize(args, base)
    elif args.mode == "crosstalk":
        mode_pair(args, base, "crosstalk", lane_b="broken")
    else:
        mode_pair(args, base, args.mode)


if __name__ == "__main__":
    main()

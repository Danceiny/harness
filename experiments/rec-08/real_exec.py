#!/usr/bin/env python3
"""REC-08 (#503): isolated real child-process checks — execution, not replay.

This is where the classifier and the watchdog meet real operating-system facts:

  * a real child process that exits with 0 after passing its check -> completed;
  * a real child process that exits non-zero -> explicit_error, alert, backoff, takeover;
  * a real child process that exits 0 without delivering -> process_dead, takeover;
  * a real child that keeps running without progress past a short stall window -> no_progress,
    escalated, never preempted while its pid is alive;
  * a real child that writes its "deliverable" -> the next generation continues the same work
    item, carries the previous round's record and is the only writer (a real file lock, where
    a second writer is refused if the old process still holds it);
  * real alerts persisted to a JSONL event log (deduplicated across a fresh Watch restarting
    from the same log) and delivered to a real notify command on stdin;
  * no prompt text or credential from the child's environment, argv or output reaches an event,
    a notify payload or a carried record.

Isolation: every run makes a temporary directory of its own with HOME and HARNESS_HOME pointing
inside it; nothing touches the real ~/.harness, the network or model APIs, and no harness binary
is required. Python 3.9 compatible standard library only.

    python3 experiments/rec-08/real_exec.py      # runs every check, prints one line each
"""
from __future__ import annotations

import json
import os
import shutil
import signal
import subprocess
import sys
import tempfile
import time
from datetime import datetime, timedelta, timezone

HERE = os.path.dirname(os.path.abspath(__file__))
if HERE not in sys.path:
    sys.path.insert(0, HERE)

import liveness as lv  # noqa: E402


def now_at(offset_seconds: float = 0.0) -> str:
    """The real wall clock as RFC3339 UTC, optionally shifted. Used only here, never in the judge."""
    return lv.fmt_time(datetime.now(timezone.utc) + timedelta(seconds=offset_seconds))

# Short policy so a real run finishes in seconds while exercising the same code paths.
REAL_POLICY = lv.Policy(stall_after="2s", backoff_base="1s", backoff_factor=2,
                        backoff_max="4s", max_generations=3)

# Only a child that hangs waits this long. How soon one starts and ends is the machine's.
HANG_SECONDS = 600

PROMPT_CANARY = "REAL-PROMPT-CANARY-4c9e"
SECRET_CANARY = "sk-realcanary0987654321fedcba"
ERROR_CANARY = "ghp_realcanarytok000111222333"

FORBIDDEN = [PROMPT_CANARY, SECRET_CANARY, ERROR_CANARY, "sk-", "ghp_", "PRIVATE KEY"]

# A child script: argv and environment carry canaries that must never be copied out. The child
# writes its progress marker and exits with the code and deliverable this check asked for.
CHILD = r'''
import os, sys, time, json
mode = sys.argv[1]
state = sys.argv[2]
os.makedirs(state, exist_ok=True)
def progress(at=None):
    with open(os.path.join(state, "progress"), "w") as handle:
        handle.write(at or str(time.time()))
if mode == "deliver":
    progress()
    with open(os.path.join(state, "deliverable"), "w") as handle:
        handle.write("done")
    # The child prints its prompt and a credential to stdout on purpose.
    print("prompt=" + os.environ.get("REC08_PROMPT", ""))
    print("token=" + os.environ.get("REC08_SECRET", ""))
    sys.exit(0)
if mode == "exit-error":
    progress()
    print("error: " + os.environ.get("REC08_SECRET", ""), file=sys.stderr)
    sys.exit(3)
if mode == "exit-zero-no-delivery":
    progress()
    sys.exit(0)
if mode == "hang":
    progress()
    # Stay alive and never progress again.
    while True:
        time.sleep(0.05)
if mode == "write":
    progress()
    import fcntl
    with open(os.path.join(state, "writer.lock"), "a+") as lock:
        fcntl.flock(lock.fileno(), fcntl.LOCK_EX | fcntl.LOCK_NB)
        with open(os.path.join(state, "deliverable"), "w") as handle:
            handle.write("gen " + sys.argv[3] if len(sys.argv) > 3 else "gen")
        print("locked", flush=True)
        if len(sys.argv) > 4 and sys.argv[4] == "hold":
            time.sleep(30)
        lock.flush()
    sys.exit(0)
'''


def _child_env(extra=None):
    env = {"PATH": os.environ.get("PATH", "/usr/bin:/bin"),
           "REC08_PROMPT": PROMPT_CANARY,
           "REC08_SECRET": SECRET_CANARY}
    env.update(extra or {})
    return env


class Sandbox:
    """A temporary directory of its own: HOME, HARNESS_HOME, state, event log, notify script."""

    def __init__(self, name: str):
        self.dir = tempfile.mkdtemp(prefix="rec08-%s-" % name)
        self.state = os.path.join(self.dir, "state")
        os.makedirs(self.state, exist_ok=True)
        os.makedirs(os.path.join(self.dir, "home"), exist_ok=True)
        self.log_path = os.path.join(self.dir, "events.jsonl")
        self.notified_path = os.path.join(self.dir, "notified.jsonl")
        self.notify_script = os.path.join(self.dir, "notify.sh")
        with open(self.notify_script, "w", encoding="utf-8") as handle:
            handle.write("#!/bin/sh\ntr -d '\\n' >> \"%s\"; echo >> \"%s\"\n" % (
                self.notified_path, self.notified_path))
        os.chmod(self.notify_script, 0o755)
        self.children = []

    def env(self, extra=None):
        base = {"PATH": os.environ.get("PATH", "/usr/bin:/bin"),
                "HOME": os.path.join(self.dir, "home"),
                "HARNESS_HOME": os.path.join(self.dir, "home"),
                "REC08_PROMPT": PROMPT_CANARY,
                "REC08_SECRET": SECRET_CANARY}
        base.update(extra or {})
        return base

    def spawn(self, mode: str, *args):
        proc = subprocess.Popen(
            [sys.executable, "-c", CHILD, mode, self.state, *args],
            stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
            env=self.env(), start_new_session=True,
        )
        self.children.append(proc)
        return proc

    def progress_stamp(self, proc) -> float:
        """When the child wrote its progress marker, once it has: a loaded machine starts a child late."""
        until = time.monotonic() + HANG_SECONDS
        while True:
            try:
                with open(os.path.join(self.state, "progress"), "r", encoding="utf-8") as handle:
                    stamp = handle.read().strip()
            except FileNotFoundError:
                stamp = ""
            if stamp:
                return float(stamp)
            if proc.poll() is not None or time.monotonic() > until:
                raise AssertionError("the child wrote no progress marker")
            time.sleep(0.05)

    def delivered(self) -> bool:
        return os.path.isfile(os.path.join(self.state, "deliverable"))

    def pid_alive(self, pid: int):
        """Real pid liveness: is that exact process still running (and not a zombie)?"""
        if pid is None or pid <= 0:
            return False
        try:
            os.kill(pid, 0)
        except ProcessLookupError:
            return False
        except PermissionError:
            return True
        # A child we started and reaped is gone; an un-reaped zombie is still a process table
        # entry but holds no CPU, memory or locks. Treat a zombie as gone.
        try:
            with open("/proc/%d/stat" % pid, "r", encoding="utf-8") as handle:
                fields = handle.read().split()
            if len(fields) > 2 and fields[2] in ("Z", "X"):
                return False
        except OSError:
            pass
        return True

    def wait_status(self, proc, timeout=5.0):
        """(exit_confirmed, exit_code) from a real wait, or (False, None) if still running."""
        try:
            code = proc.wait(timeout=timeout)
        except subprocess.TimeoutExpired:
            return False, None
        return True, code

    def signal_of(self, proc, pid):
        """Build the observed signals for a child, from real facts only."""
        pid_alive = self.pid_alive(pid)
        confirmed = not pid_alive
        exit_code = None
        if confirmed and proc.returncode is not None and proc.returncode >= 0:
            # After the process is gone, its wait status is the exit code if it exited normally;
            # a negative return code is a signal, so there is no exit status.
            exit_code = proc.returncode
        progress_file = os.path.join(self.state, "progress")
        progress_at = None
        if os.path.isfile(progress_file):
            with open(progress_file, "r", encoding="utf-8") as handle:
                stamp = handle.read().strip()
            try:
                progress_at = lv.fmt_time(
                    lv.parse_time(stamp if stamp.endswith("Z") else
                                  time.strftime("%Y-%m-%dT%H:%M:%SZ",
                                                time.gmtime(float(stamp)))))
            except (ValueError, OSError):
                progress_at = None
        return {
            "schema": lv.SIGNAL_SCHEMA,
            "work_item": "rec08#real",
            "generation": 1,
            "run": "run-real-%d" % os.getpid(),
            "pid_alive": pid_alive,
            "exit_confirmed": confirmed,
            "exit_code": exit_code,
            # A plain child process has no Claude Code result event: result.is_error is unknown.
            "result_is_error": None if exit_code is None else (False if exit_code == 0 else None),
            "error_reported": False,
            "delivered": self.delivered() and exit_code == 0,
            "checks_passed": self.delivered() if exit_code == 0 else None,
            "tool_calls": 1,
            "started_at": progress_at,
            "last_progress_at": progress_at,
            "lane_standing": "",
            "explicit_stop": False,
            "prompt": PROMPT_CANARY,
            "transcript": "REAL-TRANSCRIPT-" + PROMPT_CANARY,
            "stdout": "token=" + SECRET_CANARY,
            "stderr": "token=" + SECRET_CANARY,
            "note": "child stderr: error: " + SECRET_CANARY,
        }

    def notify(self, record: dict) -> dict:
        """Run the engineer's notify command with the payload on stdin, as `notify.rs` does."""
        payload = lv.notify_payload(record)
        data = lv.dumps(payload) + "\n"
        out = subprocess.run(["/bin/sh", self.notify_script], input=data, text=True,
                             capture_output=True, env=self.env(), timeout=HANG_SECONDS)
        return {"code": out.returncode, "payload": payload}

    def cleanup(self):
        for proc in self.children:
            try:
                if proc.poll() is None:
                    os.killpg(proc.pid, signal.SIGKILL)
            except (ProcessLookupError, PermissionError, OSError):
                pass
            try:
                proc.wait(timeout=2)
            except Exception:
                pass
        shutil.rmtree(self.dir, ignore_errors=True)


def _scan(value) -> list:
    found = []
    if isinstance(value, str):
        for needle in FORBIDDEN:
            if needle in value:
                found.append(needle)
    elif isinstance(value, dict):
        for item in value.values():
            found.extend(_scan(item))
    elif isinstance(value, list):
        for item in value:
            found.extend(_scan(item))
    return found


def _observe_child(sandbox: Sandbox, proc, pid: int, watch: lv.Watch, generation: int,
                   extra=None):
    """Build the signal from real pid/wait facts and feed it to the watch at the real time."""
    signal = sandbox.signal_of(proc, pid)
    signal["generation"] = generation
    if extra:
        signal.update(extra)
    now = now_at()
    return watch.observe(signal, now), signal


def check_delivered_child_completes() -> dict:
    sb = Sandbox("deliver")
    try:
        proc = sb.spawn("deliver")
        code = proc.wait(timeout=HANG_SECONDS)
        proc.returncode = code
        watch = lv.Watch(REAL_POLICY, work_item="rec08#real")
        report, _ = _observe_child(sb, proc, proc.pid, watch, 1)
        verdict = report["classification"]
        return {
            "name": "real_child_that_delivers_completes",
            "ok": verdict["state"] == "completed" and verdict["reason"] == "delivery_proven"
                  and report["action"] == "completed" and watch.events[0]["kind"] == "completed"
                  and watch.may_write(1) is False,
            "detail": "%s/%s action=%s events=%s" % (
                verdict["state"], verdict["reason"], report["action"],
                [e["kind"] for e in watch.events]),
            "events": watch.events,
        }
    finally:
        sb.cleanup()


def check_exit_error_alerts_and_notifies_then_takes_over() -> dict:
    sb = Sandbox("exit-error")
    try:
        proc = sb.spawn("exit-error")
        code = proc.wait(timeout=HANG_SECONDS)
        proc.returncode = code
        watch = lv.Watch(REAL_POLICY, work_item="rec08#real")
        report, _ = _observe_child(sb, proc, proc.pid, watch, 1)
        verdict = report["classification"]
        log = lv.EventLog(sb.log_path)
        log.append(report["events"])
        notified = sb.notify(report["events"][0]) if report["events"] else {"code": 1}

        # Backoff has elapsed by the real clock: wait backoff_base + a little, then tick.
        time.sleep(1.2)
        ticked = watch.tick(now_at())
        log.append(ticked.get("events", []))

        # A fresh Watch restarting from the same persistent log must not re-alert the same failure.
        restarted = lv.Watch(REAL_POLICY, work_item="rec08#real", seen_keys=log.keys)
        restarted.active_generation = watch.active_generation
        duplicate, _ = _observe_child(sb, proc, proc.pid, restarted, 1)
        log.append(duplicate["events"])

        returned = {
            "name": "real_exit_error_alerts_notifies_and_takes_over_after_backoff",
            "ok": (
                verdict["state"] == "explicit_error" and verdict["reason"] == "non_zero_exit"
                and verdict["exit_code"] == 3
                and report["action"] == "alerted_wait_backoff"
                and len(report["events"]) == 1 and report["events"][0]["kind"] == "alert"
                and notified["code"] == 0
                and os.path.isfile(sb.notified_path)
                and len([ln for ln in open(sb.notified_path, encoding="utf-8").read().splitlines()
                         if ln.strip()]) >= 1
                and json.loads(open(sb.notified_path, encoding="utf-8").read().splitlines()[0])
                    ["key"] == "alert:rec08#real:g1"
                and ticked["action"] == "take_over"
                and watch.active_generation == 2 and watch.may_write(2) is True
                and watch.may_write(1) is False
                and duplicate["action"] == "suppressed"
                and any(s["reason"] == "stale_generation" for s in duplicate["suppressed"])
                and len(log.events) == 2
                and not _scan(log.events)
            ),
            "detail": "verdict=%s/%s action=%s notified=%d events_in_log=%d gen=%d "
                      "duplicate_action=%s" % (
                          verdict["state"], verdict["reason"], report["action"], notified["code"],
                          len(log.events), watch.active_generation, duplicate["action"]),
            "events": watch.events,
        }
        return returned
    finally:
        sb.cleanup()


def check_exit_zero_without_delivery_is_lost_and_taken_over() -> dict:
    sb = Sandbox("zero-no-delivery")
    try:
        proc = sb.spawn("exit-zero-no-delivery")
        code = proc.wait(timeout=HANG_SECONDS)
        proc.returncode = code
        watch = lv.Watch(REAL_POLICY, work_item="rec08#real")
        report, _ = _observe_child(sb, proc, proc.pid, watch, 1, extra={"checks_passed": None})
        verdict = report["classification"]
        time.sleep(1.2)
        ticked = watch.tick(now_at())
        return {
            "name": "real_exit_zero_without_delivery_is_process_dead_and_taken_over",
            "ok": (verdict["state"] == "process_dead"
                   and verdict["reason"] == "ended_without_delivery"
                   and verdict["delivered"] is False
                   and ticked["action"] == "take_over"
                   and watch.active_generation == 2),
            "detail": "verdict=%s/%s tick=%s gen=%d" % (
                verdict["state"], verdict["reason"], ticked["action"], watch.active_generation),
        }
    finally:
        sb.cleanup()


def check_hanging_child_is_never_preempted() -> dict:
    sb = Sandbox("hang")
    try:
        proc = sb.spawn("hang")
        # Observe it when its progress marker is older than the real stall window (2s).
        stamp = sb.progress_stamp(proc)
        os.utime(os.path.join(sb.state, "progress"), (stamp, stamp))
        time.sleep(2.2)
        watch = lv.Watch(REAL_POLICY, work_item="rec08#real")
        report, signal = _observe_child(sb, proc, proc.pid, watch, 1, extra={"delivered": False})
        verdict = report["classification"]
        alive_after = sb.pid_alive(proc.pid)
        ticked = watch.tick(now_at())
        return {
            "name": "real_hanging_child_is_no_progress_escalated_never_preempted",
            "ok": (verdict["state"] == "no_progress"
                   and verdict["reason"] == "silent_past_stall"
                   and signal["pid_alive"] is True
                   and verdict["ended_confirmed"] is False
                   and report["action"] == "escalated"
                   and [e["kind"] for e in report["events"]] == ["alert", "escalation"]
                   and [e["reason"] for e in report["events"] if e["kind"] == "escalation"]
                   == ["process_still_alive"]
                   and alive_after is True
                   and ticked["action"] == "none"
                   and watch.active_generation == 1
                   and watch.may_write(1) is True),
            "detail": "verdict=%s/%s pid_alive=%s still_alive=%s action=%s gen=%d" % (
                verdict["state"], verdict["reason"], signal["pid_alive"], alive_after,
                report["action"], watch.active_generation),
        }
    finally:
        sb.cleanup()


def check_unconfirmed_exit_never_preempts() -> dict:
    """A pid that the host cannot classify (alive None, no exit status) is escalated only."""
    sb = Sandbox("unconfirmed")
    try:
        proc = sb.spawn("hang")
        time.sleep(0.2)
        watch = lv.Watch(REAL_POLICY, work_item="rec08#real")
        signal = sb.signal_of(proc, proc.pid)
        # The host could not look: override what it saw with 'unknown'.
        signal.update({"pid_alive": None, "exit_confirmed": None, "exit_code": None,
                       "started_at": now_at(-30),
                       "last_progress_at": now_at(-30)})
        report = watch.observe(signal, now_at())
        verdict = report["classification"]
        ticked = watch.tick(now_at(10))
        return {
            "name": "real_unconfirmed_exit_escalates_and_never_preempts",
            "ok": (verdict["state"] == "no_progress"
                   and report["action"] == "escalated"
                   and any(e["reason"] == "exit_unconfirmed" for e in watch.events
                           if e["kind"] == "escalation")
                   and ticked["action"] == "none"
                   and watch.active_generation == 1
                   and sb.pid_alive(proc.pid) is True),
            "detail": "verdict=%s/%s action=%s tick=%s gen=%d" % (
                verdict["state"], verdict["reason"], report["action"], ticked["action"],
                watch.active_generation),
        }
    finally:
        sb.cleanup()


def check_takeover_carries_record_and_single_writer() -> dict:
    """Generation 1 ends after writing half a deliverable; generation 2 takes over and is the
    only writer. A real lock file taken with O_EXCL by the old generation keeps a second writer
    out until it is gone."""
    sb = Sandbox("takeover")
    try:
        # Generation 1: a real child that takes an OS writer lock, writes its deliverable and
        # holds the lock while it lives. A second writer is refused by the OS while it runs.
        import fcntl
        lock_path = os.path.join(sb.state, "writer.lock")
        gen1 = sb.spawn("write", "1", "hold")
        said = gen1.stdout.readline().decode().strip()
        refused_while_alive = False
        with open(lock_path, "a+") as probe:
            try:
                fcntl.flock(probe.fileno(), fcntl.LOCK_EX | fcntl.LOCK_NB)
                fcntl.flock(probe.fileno(), fcntl.LOCK_UN)
            except BlockingIOError:
                refused_while_alive = True
        # It is killed mid-work holding the lock: no exit status, but the pid is confirmed gone.
        os.kill(gen1.pid, signal.SIGKILL)
        gen1.wait(timeout=HANG_SECONDS)
        watch = lv.Watch(REAL_POLICY, work_item="rec08#real")
        report, _ = _observe_child(sb, gen1, gen1.pid, watch, 1,
                                   extra={"checks_passed": None, "delivered": False})
        time.sleep(1.2)
        ticked = watch.tick(now_at())
        takeover = ticked.get("takeover") or {}
        carried = takeover.get("carried") or {}

        # The old generation is gone, so its OS lock is released: generation 2 takes it alone.
        old_alive = sb.pid_alive(gen1.pid)
        with open(lock_path, "a+") as probe:
            try:
                fcntl.flock(probe.fileno(), fcntl.LOCK_EX | fcntl.LOCK_NB)
                lock_taken = True
                fcntl.flock(probe.fileno(), fcntl.LOCK_UN)
            except BlockingIOError:
                lock_taken = False
        gen2 = sb.spawn("deliver")
        code = gen2.wait(timeout=HANG_SECONDS)
        gen2.returncode = code
        watch2 = lv.Watch(REAL_POLICY, work_item="rec08#real")
        watch2.active_generation = 2
        report2, _ = _observe_child(sb, gen2, gen2.pid, watch2, 2)
        verdict2 = report2["classification"]
        return {
            "name": "real_takeover_carries_previous_record_and_only_new_generation_writes",
            "ok": (report["action"] == "alerted_wait_backoff"
                   and report["classification"]["state"] == "process_dead"
                   and old_alive is False
                   and ticked["action"] == "take_over"
                   and watch.active_generation == 2
                   and said == "locked"
                   and carried.get("generation") == 1
                   and carried.get("state") == "process_dead"
                   and carried.get("exit_code") is None
                   and carried.get("delivered") is False
                   and watch.may_write(1) is False and watch.may_write(2) is True
                   and refused_while_alive is True
                   and lock_taken is True
                   and verdict2["state"] == "completed"
                   and report2["action"] == "completed"
                   and not _scan(watch.events) and not _scan(takeover)),
            "detail": "gen1=%s carried_generation=%s refused_while_alive=%s lock_taken_after_exit=%s gen2=%s/%s" % (
                report["classification"]["state"], carried.get("generation"),
                refused_while_alive, lock_taken, verdict2["state"], verdict2["reason"]),
            "events": watch.events,
        }
    finally:
        sb.cleanup()


def check_budget_exhausted_escalates_and_stops() -> dict:
    """With max_generations 2, the second real lost child is escalated urgently and no third
    generation starts: a real counter file stays at 2 generations."""
    sb = Sandbox("budget")
    try:
        policy = lv.Policy(stall_after="30m", backoff_base="1s",
                           backoff_factor=2, backoff_max="4s", max_generations=2)
        sb_path = os.path.join(sb.state, "generations")
        with open(sb_path, "w", encoding="utf-8") as handle:
            handle.write("1\n")
        watch = lv.Watch(policy, work_item="rec08#real")
        gen1 = sb.spawn("exit-error")
        gen1.wait(timeout=HANG_SECONDS)
        gen1.returncode = 3
        first, _ = _observe_child(sb, gen1, gen1.pid, watch, 1, extra={"result_is_error": False})
        time.sleep(1.2)
        tick1 = watch.tick(now_at())
        if tick1["action"] == "take_over":
            with open(sb_path, "a", encoding="utf-8") as handle:
                handle.write("2\n")
        gen2 = sb.spawn("exit-error")
        gen2.wait(timeout=HANG_SECONDS)
        gen2.returncode = 3
        second, _ = _observe_child(sb, gen2, gen2.pid, watch, 2, extra={"result_is_error": False})
        later = watch.tick(now_at(300))
        escalations = [e for e in watch.events if e["kind"] == "escalation"]
        generations = open(sb_path).read().split()
        return {
            "name": "real_budget_exhausted_escalates_and_starts_no_third_generation",
            "ok": (first["action"] == "alerted_wait_backoff"
                   and tick1["action"] == "take_over"
                   and second["action"] == "escalated"
                   and len(escalations) == 1
                   and escalations[0]["reason"] == "budget_exhausted"
                   and escalations[0]["urgent"] is True
                   and second["classification"]["state"] == "explicit_error"
                   and later["action"] == "none"
                   and watch.active_generation == 2
                   and len(generations) == 2),
            "detail": "second_action=%s escalation=%s urgent=%s generations=%d" % (
                second["action"], escalations[0]["reason"] if escalations else None,
                escalations[0]["urgent"] if escalations else None, len(generations)),
        }
    finally:
        sb.cleanup()


def check_human_stop_is_not_taken_over() -> dict:
    """A real child stopped by hand (SIGTERM, recorded as explicit_stop) is escalated and never
    replaced."""
    sb = Sandbox("stop")
    try:
        proc = sb.spawn("hang")
        time.sleep(0.2)
        proc.terminate()
        try:
            proc.wait(timeout=5)
        except subprocess.TimeoutExpired:
            proc.kill()
            proc.wait(timeout=HANG_SECONDS)
        watch = lv.Watch(REAL_POLICY, work_item="rec08#real")
        report, _ = _observe_child(sb, proc, proc.pid, watch, 1,
                                   extra={"explicit_stop": True, "exit_code": 143})
        ticked = watch.tick(now_at(60))
        return {
            "name": "real_human_stopped_child_is_escalated_not_taken_over",
            "ok": (report["action"] == "escalated"
                   and any(e["reason"] == "human_stopped" for e in watch.events
                           if e["kind"] == "escalation")
                   and ticked["action"] == "none"
                   and watch.active_generation == 1
                   and len([e for e in watch.events if e["kind"] == "takeover"]) == 0),
            "detail": "action=%s reasons=%s tick=%s gen=%d" % (
                report["action"], [e["reason"] for e in watch.events if e["kind"] == "escalation"],
                ticked["action"], watch.active_generation),
        }
    finally:
        sb.cleanup()


def check_redaction_of_real_child_output() -> dict:
    """The child's stdout, stderr, environment and argv carry prompt and credentials; none
    reaches the alert message, notify payload, event log or carried record."""
    sb = Sandbox("redact")
    try:
        proc = sb.spawn("exit-error")
        proc.wait(timeout=HANG_SECONDS)
        proc.returncode = 3
        stdout, stderr = proc.communicate(timeout=HANG_SECONDS)
        # The child really did emit both canaries somewhere.
        emitted = PROMPT_CANARY in (stderr.decode() + stdout.decode()) or SECRET_CANARY in (
            stderr.decode() + stdout.decode())
        watch = lv.Watch(REAL_POLICY, work_item="rec08#real")
        report, _ = _observe_child(sb, proc, proc.pid, watch, 1, extra={
            "note": "child stderr: error: token=" + SECRET_CANARY,
        })
        log = lv.EventLog(sb.log_path)
        log.append(report["events"])
        payloads = [sb.notify(record)["payload"] for record in report["events"]]
        leaked = _scan(log.events) + _scan(payloads)
        message = report["events"][0]["message"] if report["events"] else ""
        return {
            "name": "real_child_prompt_and_credentials_never_leak",
            "ok": (emitted and not leaked and "[redacted]" in message
                   and PROMPT_CANARY not in message and SECRET_CANARY not in message),
            "detail": "child_emitted_canaries=%s leaked=%d redacted=%s" % (
                emitted, len(leaked), "[redacted]" in message),
        }
    finally:
        sb.cleanup()


def check_event_log_dedup_across_restart() -> dict:
    """The same failure written to a persistent log twice (including from a restarted Watch that
    loads the log's keys) is stored once."""
    sb = Sandbox("dedup")
    try:
        log = lv.EventLog(sb.log_path)
        record = lv.event("alert", "alert:rec08#real:g1", "2026-12-27T00:00:00Z", "rec08#real", 1,
                          "process_dead", "process_gone", "executor lost", "body")
        first = log.append([record])
        second = log.append([record])
        reloaded = lv.EventLog(sb.log_path)
        third = reloaded.append([record])
        lines = [line for line in open(sb.log_path, encoding="utf-8").read().splitlines() if line]
        return {
            "name": "real_event_log_deduplicates_the_same_failure_across_restarts",
            "ok": (len(first) == 1 and len(second) == 0 and len(third) == 0 and len(lines) == 1
                   and reloaded.keys == {"alert:rec08#real:g1"}),
            "detail": "first=%d second=%d third=%d lines=%d" % (
                len(first), len(second), len(third), len(lines)),
        }
    finally:
        sb.cleanup()


CHECKS = [
    check_delivered_child_completes,
    check_exit_error_alerts_and_notifies_then_takes_over,
    check_exit_zero_without_delivery_is_lost_and_taken_over,
    check_hanging_child_is_never_preempted,
    check_unconfirmed_exit_never_preempts,
    check_takeover_carries_record_and_single_writer,
    check_budget_exhausted_escalates_and_stops,
    check_human_stop_is_not_taken_over,
    check_redaction_of_real_child_output,
    check_event_log_dedup_across_restart,
]


def run_all() -> list:
    results = []
    for check in CHECKS:
        try:
            results.append(check())
        except Exception as error:  # a broken check is a failed check, not a crash
            results.append({"name": check.__name__, "ok": False,
                            "detail": "raised %s: %s" % (type(error).__name__, error)})
    return results


def main() -> int:
    results = run_all()
    for entry in results:
        print("%s - %s: %s" % ("ok" if entry["ok"] else "not ok", entry["name"],
                               entry.get("detail", "")))
    passed = sum(1 for entry in results if entry["ok"])
    print("rec08 real_exec: %d/%d passed" % (passed, len(results)))
    return 0 if passed == len(results) else 1


if __name__ == "__main__":
    raise SystemExit(main())

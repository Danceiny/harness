"""Verification evidence: every check that counts is run through here and kept.

``run_recorded`` executes a command and persists its full output, exit code,
duration and the git state it ran on under
``$HARNESS_HOME/evidence/<project>/<day>/<id>/``. A claim then cites an id
instead of a memory. Evidence is kept at least 90 days (``[retention]``).
"""
from __future__ import annotations

import datetime as dt
import json
import os
import platform
import shutil
import signal
import subprocess
import sys
import time
from pathlib import Path

from . import config, journal, paths, util

TAIL_LINES_FAIL = 40
TAIL_LINES_PASS = 6


def _store(project) -> Path:
    return paths.evidence_dir(project.id)


def _day_dir(project, moment: dt.datetime) -> Path:
    return _store(project) / moment.strftime("%Y-%m-%d")


def _private_mkdir(path: Path) -> None:
    path.mkdir(parents=True, exist_ok=True)
    try:
        os.chmod(path, 0o700)  # logs may echo secrets; keep them to this user
    except OSError:
        pass


def run_recorded(project, command, label: str = "", task_id: str = "", timeout: float | None = None,
                 artifacts=(), stream: bool = False, cwd=None) -> dict:
    """Run ``command`` (a shell string or an argv list) and persist the trail."""
    started = util.now()
    evidence_id = util.new_id("E")
    directory = _day_dir(project, started) / evidence_id
    _private_mkdir(_store(project))
    _private_mkdir(directory)
    shell = isinstance(command, str)
    shown = command if shell else " ".join(_quote(part) for part in command)
    workdir = Path(cwd) if cwd else project.root
    log_path = directory / "output.log"

    wall = time.monotonic()
    exit_code, timed_out = 127, False
    with open(log_path, "wb") as log:
        try:
            proc = subprocess.Popen(
                command, shell=shell, cwd=str(workdir), stdout=subprocess.PIPE,
                stderr=subprocess.STDOUT, stdin=subprocess.DEVNULL, start_new_session=True,
            )
        except OSError as exc:
            log.write(("harness: cannot start: %s\n" % exc).encode("utf-8"))
            proc = None
        if proc is not None:
            deadline = (wall + timeout) if timeout else None
            exit_code, timed_out = _pump(proc, log, deadline, stream)
    duration = round(time.monotonic() - wall, 2)

    status = util.git_status_lines(project.root)
    meta = {
        "id": evidence_id,
        "label": label,
        "task": task_id,
        "command": shown,
        "cwd": project.relative(workdir) if workdir != project.root else ".",
        "started": util.iso(started),
        "duration_s": duration,
        "exit_code": exit_code,
        "timed_out": timed_out,
        "head": util.git_head(project.root),
        "branch": util.git_branch(project.root),
        "dirty": bool(status) if status is not None else None,
        "engineer": config.load_engineer()["engineer"]["id"],
        "platform": "%s %s / python %s" % (platform.system(), platform.release(), platform.python_version()),
        "artifacts": [],
    }
    for artifact in artifacts or ():
        saved = _keep_artifact(project, directory, artifact)
        if saved:
            meta["artifacts"].append(saved)
    util.write_json(directory / "meta.json", meta, mode=0o600)
    util.append_jsonl(_store(project) / "index.jsonl", {
        "id": evidence_id, "at": meta["started"], "label": label, "task": task_id,
        "exit_code": exit_code, "duration_s": duration, "head": meta["head"][:12],
        "command": util.one_line(shown, 160),
    })
    journal.log("evidence", project=project, id=evidence_id, label=label, task=task_id,
                exit_code=exit_code, duration_s=duration)
    meta["path"] = str(directory)
    meta["tail"] = tail(log_path, TAIL_LINES_PASS if exit_code == 0 else TAIL_LINES_FAIL)
    return meta


def _pump(proc, log, deadline, stream: bool):
    """Copy the child's output to the log (and optionally our stdout) until it ends."""
    timed_out = False
    out = getattr(sys.stdout, "buffer", None)
    try:
        import selectors
        selector = selectors.DefaultSelector()
        selector.register(proc.stdout, selectors.EVENT_READ)
        while True:
            wait = 1.0
            if deadline is not None:
                remaining = deadline - time.monotonic()
                if remaining <= 0:
                    timed_out = True
                    _kill_group(proc)
                    break
                wait = min(wait, remaining)
            if selector.select(wait):
                chunk = os.read(proc.stdout.fileno(), 65536)
                if not chunk:
                    break
                log.write(chunk)
                if stream and out is not None:
                    out.write(chunk)
                    out.flush()
            elif proc.poll() is not None:
                # The command ended; anything a stray grandchild still holds open
                # is not worth waiting for.
                rest = _drain(proc)
                if rest:
                    log.write(rest)
                    if stream and out is not None:
                        out.write(rest)
                        out.flush()
                break
        selector.close()
    finally:
        try:
            code = proc.wait(timeout=10)
        except subprocess.TimeoutExpired:
            _kill_group(proc)
            code = proc.wait()
        try:
            proc.stdout.close()
        except OSError:
            pass
    if timed_out:
        log.write(b"\nharness: timed out; the process group was terminated\n")
        return 124, True
    return code, False


def _drain(proc) -> bytes:
    try:
        os.set_blocking(proc.stdout.fileno(), False)
        return os.read(proc.stdout.fileno(), 1 << 20) or b""
    except (OSError, ValueError):
        return b""


def _kill_group(proc) -> None:
    for sig in (signal.SIGTERM, signal.SIGKILL):
        try:
            os.killpg(proc.pid, sig)
        except (OSError, ProcessLookupError):
            return
        try:
            proc.wait(timeout=5)
            return
        except subprocess.TimeoutExpired:
            continue


def _quote(part: str) -> str:
    import shlex
    return shlex.quote(part)


def _keep_artifact(project, directory: Path, artifact) -> str:
    source = Path(artifact)
    if not source.is_absolute():
        source = project.root / source
    if not source.exists():
        return ""
    target_dir = directory / "artifacts"
    target_dir.mkdir(exist_ok=True)
    target = target_dir / source.name
    try:
        if source.is_dir():
            shutil.copytree(str(source), str(target), symlinks=True)
        else:
            shutil.copy2(str(source), str(target))
    except OSError:
        return ""
    return project.relative(source)


def tail(log_path: Path, lines: int) -> str:
    try:
        with open(log_path, "rb") as handle:
            handle.seek(0, os.SEEK_END)
            size = handle.tell()
            handle.seek(max(0, size - 64 * 1024))
            text = handle.read().decode("utf-8", "replace")
    except OSError:
        return ""
    return "\n".join(text.splitlines()[-lines:])


def receipt(meta: dict) -> str:
    """One line a report can carry: id, verdict, duration, commit, command."""
    verdict = "PASS" if meta["exit_code"] == 0 else ("TIMEOUT" if meta.get("timed_out") else "FAIL(%s)" % meta["exit_code"])
    dirty = "+dirty" if meta.get("dirty") else ""
    return "%s %s %.1fs @%s%s  %s" % (
        meta["id"], verdict, meta["duration_s"], (meta.get("head") or "nogit")[:10], dirty,
        util.one_line(meta["command"], 120))


# --- reading -------------------------------------------------------------------------

def entries(project, limit: int = 20, task_id: str = "") -> list:
    records = util.read_jsonl(_store(project) / "index.jsonl")
    if task_id:
        records = [record for record in records if record.get("task") == task_id]
    return records[-limit:] if limit else records


def locate(project, evidence_id: str) -> Path | None:
    store = _store(project)
    if not store.is_dir():
        return None
    for day in sorted(store.iterdir(), reverse=True):
        candidate = day / evidence_id
        if candidate.is_dir():
            return candidate
    return None


def load(project, evidence_id: str) -> dict:
    directory = locate(project, evidence_id)
    if directory is None:
        raise util.HarnessError("no evidence %s for project %s (expired or from another engineer?)"
                                % (evidence_id, project.id))
    meta = util.read_json(directory / "meta.json", {}) or {}
    meta["path"] = str(directory)
    return meta


def keep_file(project, source, name: str) -> str:
    """Keep a copy of a file (a session transcript, a screenshot) with the evidence."""
    source = Path(source)
    if not source.is_file():
        return ""
    directory = _day_dir(project, util.now()) / "sessions"
    _private_mkdir(_store(project))
    _private_mkdir(directory)
    target = directory / name
    try:
        if target.exists():
            target.unlink()
        try:
            os.link(str(source), str(target))  # instant, and survives the tool pruning its copy
        except OSError:
            if source.stat().st_size > 64 * 1024 * 1024:
                return ""
            shutil.copy2(str(source), str(target))
    except OSError:
        return ""
    return str(target)


# --- retention -------------------------------------------------------------------------

def expired(project_id: str | None = None) -> list:
    """Day directories older than the retention period: (path, bytes)."""
    days = config.load_engineer()["retention"]["evidence_days"]
    cutoff = (util.now() - dt.timedelta(days=days)).strftime("%Y-%m-%d")
    root = paths.home() / "evidence"
    out = []
    if not root.is_dir():
        return out
    for store in sorted(root.iterdir()):
        if not store.is_dir() or (project_id and store.name != project_id):
            continue
        for day in sorted(store.iterdir()):
            if day.is_dir() and len(day.name) == 10 and day.name < cutoff:
                out.append((day, util.dir_size(day)))
    return out


def purge(day_dirs) -> int:
    freed = 0
    for day, size in day_dirs:
        store = day.parent
        shutil.rmtree(str(day), ignore_errors=True)
        freed += size
        index = store / "index.jsonl"
        if index.is_file():
            with util.locked(index):
                kept = [record for record in util.read_jsonl(index)
                        if not str(record.get("at", "")).startswith(day.name)]
                util.atomic_write(index, "".join(
                    json.dumps(record, ensure_ascii=False) + "\n" for record in kept))
    return freed

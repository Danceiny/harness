"""Leases: whatever the engineer starts, it gives back.

A long-running agent leaves things behind — a dev server on a port, a scratch
directory, a container, a worktree. Each one is registered as a lease when it is
created (`harness lease add`), with a time to live and the task it serves.
`harness gc` reclaims what expired or whose task closed, and a task is not done
while it still holds a lease.

The rule that keeps this safe on a shared machine: harness only ever reclaims
what *this engineer* leased. It never goes looking for things to delete.
"""
from __future__ import annotations

import datetime as dt
import os
import shutil
import signal
import subprocess
import tempfile
import time
from pathlib import Path

from . import config, evidence, journal, lineage, paths, util

KINDS = ("process", "path", "container", "worktree", "other")
DEFAULT_TTL = "8h"


def _load() -> dict:
    return util.read_json(paths.leases_file(), {}) or {}


def _process_start(pid: int) -> str:
    """When a live pid started: tells a live lease from a reused pid.

    '' when the process is gone. A zombie is gone too: it holds no CPU, memory or
    port, only a table entry its parent has not collected yet.

    Linux's /proc is read where there is one: a slim container has no `ps`, and
    BusyBox's cannot print a start time. Elsewhere `ps` tells.
    """
    record = lineage.proc_stat(pid)
    if record is not None:
        return "" if record[0] in ("Z", "X") else "tick %s" % record[2]
    try:
        proc = subprocess.run(["ps", "-o", "stat=,lstart=", "-p", str(pid)], stdout=subprocess.PIPE,
                              stderr=subprocess.DEVNULL, timeout=5)
    except (OSError, subprocess.TimeoutExpired):
        return ""
    state, _, started = proc.stdout.decode("utf-8", "replace").strip().partition(" ")
    if not state or state.startswith("Z"):
        return ""
    return started.strip()


def add(project, kind: str, ref: str, ttl: str = "", task: str = "", cleanup: str = "", note: str = "") -> dict:
    if kind not in KINDS:
        raise util.HarnessError("kind must be one of: %s" % ", ".join(KINDS))
    ref = (ref or "").strip()
    if not ref:
        raise util.HarnessError("a lease needs what it holds: a pid, a path, a container name")
    moment = util.now()
    lease = {
        "id": util.new_id("LS"), "kind": kind, "ref": ref, "task": task,
        "project": project.id if project is not None else "", "root": str(project.root) if project is not None else "",
        "created": util.iso(moment), "expires": util.iso(moment + util.parse_duration(ttl or DEFAULT_TTL)),
        "cleanup": (cleanup or "").strip(), "note": util.one_line(note, 200),
        "engineer": config.load_engineer()["engineer"]["id"],
    }
    if kind == "process":
        if not ref.isdigit():
            raise util.HarnessError("a process lease takes a pid, got %r" % ref)
        lease["started"] = _process_start(int(ref))
        if not lease["started"]:
            raise util.HarnessError("no running process with pid %s" % ref)
    elif kind in ("path", "worktree"):
        absolute = Path(ref).expanduser()
        if not absolute.is_absolute():
            absolute = (project.root if project is not None else Path.cwd()) / absolute
        lease["ref"] = str(absolute)
    elif kind == "other" and not lease["cleanup"]:
        raise util.HarnessError("an `other` lease needs --cleanup \"<command that gives it back>\"")
    with util.updating_json(paths.leases_file()) as leases:
        leases[lease["id"]] = lease
    journal.log("lease.add", project=project, lease=lease["id"], lease_kind=kind, ref=lease["ref"], task=task)
    return lease


def all_leases(project=None, task: str = "") -> list:
    out = []
    for lease in _load().values():
        if project is not None and lease.get("project") != project.id:
            continue
        if task and lease.get("task") != task:
            continue
        out.append(lease)
    return sorted(out, key=lambda lease: lease.get("created", ""))


def get(lease_id: str) -> dict:
    lease = _load().get(lease_id)
    if lease is None:
        raise util.HarnessError("no lease %s (see `harness lease list`)" % lease_id)
    return lease


def describe(lease: dict) -> dict:
    """What the lease holds right now: is it still there, how big, is it due."""
    info = {"alive": True, "size": None, "expired": False, "detail": ""}
    try:
        info["expired"] = util.parse_iso(lease["expires"]) <= util.now()
    except (util.HarnessError, KeyError):
        info["expired"] = True
    kind, ref = lease["kind"], lease["ref"]
    if kind == "process":
        started = _process_start(int(ref))
        info["alive"] = bool(started) and started == lease.get("started")
        info["detail"] = "running" if info["alive"] else "gone"
    elif kind in ("path", "worktree"):
        path = Path(ref)
        info["alive"] = path.exists() or path.is_symlink()
        if info["alive"]:
            info["size"] = util.dir_size(path) if path.is_dir() and not path.is_symlink() else _file_size(path)
            info["detail"] = util.human_size(info["size"])
        else:
            info["detail"] = "gone"
    elif kind == "container":
        info["detail"] = "container"
    else:
        info["detail"] = "custom cleanup"
    return info


def _file_size(path: Path) -> int:
    try:
        return os.lstat(str(path)).st_size
    except OSError:
        return 0


def _task_closed(lease: dict) -> bool:
    if not lease.get("task") or not lease.get("root"):
        return False
    from . import tasks  # late import: tasks checks leases for its Definition of Done

    project = paths.Project(Path(lease["root"]))
    if not project.initialized:
        return False
    try:
        return tasks.load(project, lease["task"])["state"] in ("done", "cancelled")
    except util.HarnessError:
        return False


def due(project=None, task: str = "", everything: bool = False) -> list:
    """Leases that may be reclaimed: expired, their task closed, or already gone."""
    out = []
    for lease in all_leases(project, task):
        info = describe(lease)
        reason = ""
        if everything or task:
            reason = "released on request"
        elif not info["alive"]:
            reason = "already gone"
        elif info["expired"]:
            reason = "expired %s ago" % util.human_delta(util.now() - util.parse_iso(lease["expires"]))
        elif _task_closed(lease):
            reason = "task %s is closed" % lease["task"]
        if reason:
            out.append((lease, info, reason))
    return out


# --- giving things back --------------------------------------------------------------------

def _deletable_roots(lease: dict) -> list:
    roots = [Path(tempfile.gettempdir()), Path("/tmp"), Path("/private/tmp"), Path("/var/tmp"), paths.home()]
    if os.environ.get("TMPDIR"):
        roots.append(Path(os.environ["TMPDIR"]))
    if lease.get("root"):
        roots.append(Path(lease["root"]))
    resolved = []
    for root in roots:
        try:
            resolved.append(root.resolve())
        except OSError:
            continue
    return resolved


def _may_delete(lease: dict, path: Path) -> str:
    """'' when the path is one harness may remove, else why not."""
    try:
        target = path.resolve() if not path.is_symlink() else path.parent.resolve() / path.name
    except OSError as exc:
        return "cannot resolve it (%s)" % exc
    roots = _deletable_roots(lease)
    if target in roots or target == Path.home().resolve() or len(target.parts) < 3:
        return "it is a root directory"
    for root in roots:
        try:
            target.relative_to(root)
            return ""
        except ValueError:
            continue
    return "it is outside the workspace, the harness home and the temp directories"


def _stop_process(lease: dict) -> tuple:
    pid = int(lease["ref"])
    started = _process_start(pid)
    if not started:
        return True, "already gone"
    if started != lease.get("started"):
        return True, "pid %d now belongs to another process; left alone" % pid
    for sig, grace in ((signal.SIGTERM, 5.0), (signal.SIGKILL, 2.0)):
        try:
            os.kill(pid, sig)
        except ProcessLookupError:
            return True, "stopped"
        except PermissionError:
            return False, "not allowed to signal pid %d" % pid
        deadline = time.monotonic() + grace
        while time.monotonic() < deadline:
            if not _process_start(pid):
                return True, "stopped"
            time.sleep(0.1)
    return False, "pid %d did not stop" % pid


def release(lease_id: str, project=None) -> tuple:
    """Give one lease back. Returns (released?, what happened, bytes freed)."""
    lease = get(lease_id)
    kind, ref = lease["kind"], lease["ref"]
    freed = 0
    if lease.get("cleanup"):
        owner = project or (paths.Project(Path(lease["root"])) if lease.get("root") else None)
        if owner is not None and owner.root.is_dir():
            meta = evidence.run_recorded(owner, lease["cleanup"], label="lease-cleanup", task_id=lease.get("task", ""),
                                         timeout=600)
            ok, message = meta["exit_code"] == 0, "cleanup `%s` %s (%s)" % (
                util.one_line(lease["cleanup"], 80), "ran" if meta["exit_code"] == 0 else "failed", meta["id"])
        else:
            proc = subprocess.run(lease["cleanup"], shell=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
            ok, message = proc.returncode == 0, "cleanup command %s" % ("ran" if proc.returncode == 0 else "failed")
    elif kind == "process":
        ok, message = _stop_process(lease)
    elif kind == "path":
        path = Path(ref)
        if not (path.exists() or path.is_symlink()):
            ok, message = True, "already gone"
        else:
            refusal = _may_delete(lease, path)
            if refusal:
                ok, message = False, "not deleted: %s — remove it yourself, then release again" % refusal
            else:
                freed = util.dir_size(path) if path.is_dir() and not path.is_symlink() else _file_size(path)
                if path.is_dir() and not path.is_symlink():
                    shutil.rmtree(str(path), ignore_errors=True)
                else:
                    path.unlink()
                ok = not path.exists()
                message = "removed (%s)" % util.human_size(freed) if ok else "could not remove it completely"
    elif kind == "worktree":
        path = Path(ref)
        if not path.exists():
            ok, message = True, "already gone"
        else:
            freed = util.dir_size(path)
            code, _, err = util.git(lease.get("root") or path, "worktree", "remove", str(path), timeout=300)
            ok = code == 0
            message = "worktree removed (%s)" % util.human_size(freed) if ok else (
                "git kept it: %s" % util.one_line(err, 160))
            if not ok:
                freed = 0
    elif kind == "container":
        try:
            proc = subprocess.run(["docker", "rm", "-f", ref], stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                                  timeout=120)
            gone = proc.returncode != 0 and b"No such container" in proc.stderr
            ok = proc.returncode == 0 or gone
            message = "container removed" if proc.returncode == 0 else (
                "already gone" if gone else util.one_line(proc.stderr.decode("utf-8", "replace"), 160))
        except (OSError, subprocess.TimeoutExpired) as exc:
            ok, message = False, "docker: %s" % exc
    else:
        ok, message = False, "nothing to run: an `other` lease needs a cleanup command"
    if ok:
        with util.updating_json(paths.leases_file()) as leases:
            leases.pop(lease_id, None)
    journal.log("lease.release", lease=lease_id, lease_kind=kind, ref=ref, ok=ok, outcome=message, freed=freed)
    return ok, message, freed


def held_for(project, task_id: str) -> list:
    """Leases a task still holds (things that exist, not records of things already gone)."""
    return [lease for lease in all_leases(project, task_id) if describe(lease)["alive"]]


def forget_gone(project, task_id: str) -> None:
    """Drop the records of leases whose thing no longer exists."""
    stale = [lease["id"] for lease in all_leases(project, task_id) if not describe(lease)["alive"]]
    if stale:
        with util.updating_json(paths.leases_file()) as leases:
            for ident in stale:
                leases.pop(ident, None)


def expires_in(lease: dict) -> dt.timedelta:
    return util.parse_iso(lease["expires"]) - util.now()

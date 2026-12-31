"""Backend exit and lost-contact scenarios for LayerFS host mounts, with leases.

Runs against real LayerFS 2.0.1 host mounts — the same `layerfs home init`,
`store create`, `project init`, `branch fork` and `workspace mount --host
--path --name` path bench.py and agent.py use — in a private disposable
directory:

1. Freeze the backend daemon (SIGSTOP: mount still listed, no answer) and check
   that ownership recorded outside the mount can still be cross-checked from
   the Store (`branch get`, `file read`), that every mount-path probe runs in a
   separate process and is killed at its timeout, that writes and cleanup are
   refused while ownership cannot be confirmed, that an expired lease on a
   dirty sibling is kept and reported, and that renewing one lease leaves a
   sibling's lease and content untouched.
2. Kill the backend daemon (SIGKILL: the backend process exits) and check what
   survives: durable Commits stay readable on the Branch, uncommitted writes
   are reported by name as unrecoverable, stale local leftovers under a
   mountpoint are listed as untrusted, and fresh remounts of each sibling show
   only the confirmed durable Commit.
3. Exercise lease renewal while sibling tasks are active, an expired clean
   lease released after a verified clean state, an expired lease kept while the
   backend cannot be confirmed and released after recovery, and a release
   attempt that names another task's workspace refused.

Every probe of a mount path runs in a child process with a hard timeout, so a
hung mount never blocks the driver; the child is killed at the timeout and
reaped.  Nothing here is a benchmark: one run per host, results are facts about
these disposable workspaces only.  The JSON holds no paths, hostnames, process
ids or commit identifiers; `sanitized` refuses one that does.
"""
import argparse
import json
import os
from pathlib import Path
import platform
import re
import shutil
import signal
import socket
import subprocess
import sys
import time

from lease import (
    add as lease_add,
    due_renewal,
    empty_book,
    expired,
    get as lease_get,
    remaining,
    renew,
    release as lease_release,
    save_book,
)
from ownership import (
    CONFIRMED,
    confirm_entry,
    cross_check,
    empty_ledger,
    entry_for,
    iso,
    mark_durable,
    parse_iso,
    record_intent,
    record_pending,
    recovery_report,
    save_ledger,
    write_decision,
)

HERE = Path(__file__).resolve().parent
DEBUG = os.environ.get("LAYERFS_CRASH_DEBUG") == "1"
MOUNT_SANDBOX = "host"


# --- process helpers ------------------------------------------------------------------------------

def _run(argv, *, env=None, timeout=10.0):
    """Run argv with a hard timeout; never raises on timeout."""
    began = time.monotonic()
    try:
        proc = subprocess.run(
            argv, env=env, capture_output=True, text=True, timeout=timeout,
            stdin=subprocess.DEVNULL,
        )
        return {"code": proc.returncode, "out": proc.stdout, "err": proc.stderr,
                "timed_out": False, "elapsed_s": time.monotonic() - began}
    except subprocess.TimeoutExpired as exc:
        def text(value):
            if value is None:
                return ""
            return value.decode("utf-8", "replace") if isinstance(value, bytes) else value
        return {"code": None, "out": text(exc.stdout), "err": text(exc.stderr),
                "timed_out": True, "elapsed_s": time.monotonic() - began}


def _json_or_none(text):
    try:
        value = json.loads(text)
    except (ValueError, TypeError):
        return None
    return value if isinstance(value, dict) else None


def _result_kind(answer):
    """Classify a `layerfs --json` answer as ok, refused:<Error>, timeout or failed:<code>."""
    if answer["timed_out"]:
        return "timeout", None
    data = _json_or_none(answer["out"])
    if answer["code"] == 0:
        return ("ok", data) if data is not None else ("unparsed", None)
    refusal = _json_or_none(answer["err"]) or data
    if isinstance(refusal, dict) and refusal.get("error"):
        return f"refused:{refusal['error']}", refusal
    return f"failed:{answer['code']}", refusal


class LayerFS:
    """The `layerfs` CLI with an explicit root, caller and timeout on every call."""

    def __init__(self, bins, root):
        self.bins = Path(bins)
        self.root = Path(root)
        self.env = dict(os.environ)
        self.env.update(
            HOME=str(self.root / "home"),
            LAYERFS_ROOT=str(self.root / "lr"),
            LAYERFS_CALLER="demo",
            PATH=f"{self.bins}:{os.environ.get('PATH', '')}",
        )
        self.env.pop("HARNESS_HOME", None)
        self.env.pop("HARNESS_SESSION", None)

    def call(self, *args, timeout=12.0):
        argv = [str(self.bins / "layerfs"), *map(str, args), "--json", "--caller", "demo"]
        return _run(argv, env=self.env, timeout=timeout)

    def result(self, *args, timeout=12.0):
        return _result_kind(self.call(*args, timeout=timeout))

    def version(self):
        answer = _run([str(self.bins / "layerfs"), "--version"], env=self.env, timeout=10.0)
        return (answer["out"] or answer["err"]).strip().splitlines()[0] if answer["code"] == 0 else "unknown"


def canonical_path(path):
    """Resolve `path` without touching the last component.

    `os.path.realpath` on a mount point stats it through the backend: when the
    backend has exited or does not answer, that stat blocks the driver process
    itself.  Only the parent is resolved (parents are never mount points here),
    so this is safe to call on a mount path during any fault.
    """
    path = os.path.abspath(str(path))
    parent, name = os.path.split(path)
    if not name:
        return os.path.realpath(parent)
    return os.path.join(os.path.realpath(parent), name)


def parse_mount_table(text, path):
    """Whether `path` (canonical, never stat'ed through a backend) is a mount point in `mount` output."""
    want = canonical_path(path)
    for line in text.splitlines():
        if " on " not in line:
            continue
        after = line.split(" on ", 1)[1].lstrip()
        where = after.split(None, 1)[0] if after else ""
        if where == want:
            return True
    return False


def interpret_facts(entry, *, mount_present, list_kind, list_data, head_kind, head_data,
                    status_kind, status_data, status_elapsed_s=None):
    """Build the cross-check facts from CLI answers, without touching any path."""
    row = None
    if list_kind == "ok" and isinstance(list_data, dict):
        for item in list_data.get("items") or []:
            if isinstance(item, dict) and item.get("workspace") == entry["workspace"]:
                row = item
                break
    head = None
    if head_kind == "ok" and isinstance(head_data, dict):
        commit = head_data.get("commit")
        if isinstance(commit, str) and commit:
            head = commit
    changes = None
    state = "ok" if status_kind == "ok" else status_kind
    if status_kind == "ok" and isinstance(status_data, dict):
        listed = status_data.get("changes")
        if isinstance(listed, list):
            changes = listed
        elif status_data.get("commit"):
            changes = []
    return {
        "mount_present": bool(mount_present),
        "listed": row,
        "list_kind": list_kind,
        "head": head,
        "head_kind": head_kind,
        "status": state,
        "status_changes": changes,
        "status_elapsed_s": status_elapsed_s,
    }


def _mount_table():
    answer = _run(["mount"], timeout=10.0)
    return answer["out"] if answer["code"] == 0 else ""


def facts_for(backend, entry):
    """Cross-check facts for one workspace from kernel and backend answers only.

    Nothing here stats, lists or walks the workspace mount path: the mount
    table, `workspace list`, `branch get` and `workspace status` answer without
    recursive scans, so a hung mount cannot block this path.
    """
    mount_present = parse_mount_table(_mount_table(), entry["path"])
    list_kind, list_data = backend.result("workspace", "list", "--detail", "--sandbox", MOUNT_SANDBOX,
                                         "--limit", "1000", timeout=10.0)
    head_kind, head_data = backend.result("branch", "get", entry["project"], entry["branch"], timeout=10.0)
    began = time.monotonic()
    status_answer = backend.call("workspace", "status", entry["workspace"], "--detail", timeout=8.0)
    status_elapsed = time.monotonic() - began
    status_kind, status_data = _result_kind(status_answer)
    return interpret_facts(
        entry, mount_present=mount_present, list_kind=list_kind, list_data=list_data,
        head_kind=head_kind, head_data=head_data, status_kind=status_kind,
        status_data=status_data, status_elapsed_s=status_elapsed,
    )


def facts_summary(facts, entry=None):
    """Allowlisted facts for the record: no ids and no paths."""
    row = facts["listed"] if isinstance(facts.get("listed"), dict) else None
    matches = None
    if entry is not None:
        matches = bool(
            row is not None
            and row.get("workspace") == entry.get("workspace")
            and row.get("project") == entry.get("project")
            and row.get("branch") == entry.get("branch")
            and row.get("path") == entry.get("path")
        )
    return {
        "mount_present": facts["mount_present"],
        "listed_row": row is not None,
        "listed_row_matches_record": matches,
        "head_readable": isinstance(facts["head"], str) and bool(facts["head"]),
        "status": facts["status"],
        "status_elapsed_s": round(facts.get("status_elapsed_s") or 0.0, 2),
        "status_changes": None if facts.get("status_changes") is None else len(facts["status_changes"]),
    }


# --- child-process probes of a mount path ---------------------------------------------------------

_PROBE_LIST = """
import json, os, sys
try:
    names = os.listdir(sys.argv[1])
    print('OK ' + json.dumps(sorted(names)), flush=True)
except OSError as exc:
    print('ERR', type(exc).__name__, exc.errno, flush=True)
    sys.exit(3)
"""

_PROBE_READ = """
import sys
try:
    with open(sys.argv[1], 'rb') as stream:
        print('OK ' + stream.read().decode('utf-8', 'replace'), flush=True)
except OSError as exc:
    print('ERR', type(exc).__name__, exc.errno, flush=True)
    sys.exit(3)
"""

_PROBE_WRITE = """
import os, sys
try:
    with open(sys.argv[1], 'w') as stream:
        stream.write(sys.argv[2])
        stream.flush()
        os.fsync(stream.fileno())
    print('OK', flush=True)
except OSError as exc:
    print('ERR', type(exc).__name__, exc.errno, flush=True)
    sys.exit(3)
"""


def child_probe(code, args, timeout):
    """Run probe code in its own process; kill and reap it at the timeout.

    A child that cannot be reaped after SIGKILL is reported as such rather than
    blocking the caller.
    """
    began = time.monotonic()
    argv = [sys.executable, "-I", "-c", code, *map(str, args)]
    proc = subprocess.Popen(argv, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                            stderr=subprocess.PIPE, text=True)
    timed_out = False
    try:
        out, err = proc.communicate(timeout=timeout)
    except subprocess.TimeoutExpired:
        timed_out = True
        proc.kill()
        try:
            out, err = proc.communicate(timeout=5.0)
        except subprocess.TimeoutExpired:
            out, err = "", ""
    elapsed = time.monotonic() - began
    if timed_out:
        state = "blocked"
    elif proc.returncode == 0:
        state = "ok"
    else:
        state = "failed"
    return {"state": state, "timed_out": timed_out, "killed_at_timeout": timed_out,
            "reaped": True if not timed_out else proc.poll() is not None,
            "exit_code": proc.returncode, "elapsed_s": elapsed,
            "out": out.strip(), "err": err.strip()}


def probe_list(path, timeout):
    probe = child_probe(_PROBE_LIST, [path], timeout)
    probe["kind"] = "list"
    return probe


def probe_read(path, timeout):
    return child_probe(_PROBE_READ, [path], timeout)


def probe_write(path, value, timeout):
    return child_probe(_PROBE_WRITE, [path, value], timeout)


def parse_probe(probe):
    """Allowlisted view of a probe: state, timing and an error class if any."""
    words = probe["out"].split(" ", 2)
    if probe["state"] == "ok" and words and words[0] == "OK":
        count = None
        if len(words) > 1:
            try:
                count = len(json.loads(words[1])) if probe.get("kind") == "list" else None
            except ValueError:
                count = None
        return {"state": "ok", "count": count, "timed_out": False, "killed_at_timeout": False,
                "reaped": True, "elapsed_s": round(probe["elapsed_s"], 2)}
    error = words[1] if words and words[0] == "ERR" and len(words) >= 2 else None
    return {"state": probe["state"], "timed_out": probe["timed_out"],
            "killed_at_timeout": probe["killed_at_timeout"], "reaped": probe["reaped"],
            "exit_code": probe["exit_code"], "elapsed_s": round(probe["elapsed_s"], 2),
            "error_class": error}


def parse_list_names(probe):
    if probe["state"] != "ok" or not probe["out"].startswith("OK "):
        return None
    try:
        names = json.loads(probe["out"][3:])
    except ValueError:
        return None
    return sorted(names) if isinstance(names, list) else None


def parse_read_text(probe):
    if probe["state"] != "ok" or not probe["out"].startswith("OK "):
        return None
    return probe["out"][3:]


# --- daemon control -------------------------------------------------------------------------------

def daemon_pids(root):
    """Process ids of the LayerFS daemon whose config lives under this root."""
    answer = _run(["ps", "-axww", "-o", "pid=,command="], timeout=10.0)
    marker = str(Path(root) / "lr")
    pids = []
    for line in answer["out"].splitlines():
        parts = line.strip().split(None, 1)
        if len(parts) != 2 or "layerfs-daemon" not in parts[1]:
            continue
        if marker in parts[1]:
            try:
                pids.append(int(parts[0]))
            except ValueError:
                pass
    return sorted(pids)


def signal_daemon(pids, sig):
    for pid in pids:
        try:
            os.kill(pid, sig)
        except (ProcessLookupError, PermissionError):
            pass


def wait_until(predicate, timeout, step=0.1):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if predicate():
            return True
        time.sleep(step)
    return predicate()


# --- scenario steps -------------------------------------------------------------------------------

def _write(path, rel, value, timeout, probes):
    probe = probe_write(Path(path) / rel.lstrip("/"), value, timeout)
    probes.append({"op": "write", "rel": "/" + rel.lstrip("/"), **parse_probe(probe)})
    return probe["state"] == "ok"


def _read(path, rel, timeout, probes):
    probe = probe_read(Path(path) / rel.lstrip("/"), timeout)
    probes.append({"op": "read", "rel": "/" + rel.lstrip("/"), **parse_probe(probe)})
    return parse_read_text(probe)


def _list(path, timeout, probes, op="list"):
    probe = probe_list(path, timeout)
    probes.append({"op": op, **parse_probe(probe)})
    return parse_list_names(probe)


def _store_durable(backend, checks):
    """Read each durable file back from the Store: rel path -> exact text match."""
    out = {}
    for rel, content, project, branch in checks:
        kind, data = backend.result("file", "read", project, branch, rel, timeout=12.0)
        text = data.get("text") if isinstance(data, dict) else None
        out[rel] = kind == "ok" and text == content
    return out


def _head(backend, project, branch):
    kind, data = backend.result("branch", "get", project, branch, timeout=10.0)
    if kind == "ok" and isinstance(data, dict) and isinstance(data.get("commit"), str):
        return data["commit"]
    return None



def teardown_root(root, backend, *, timeout=10.0):
    """Best-effort unmount and daemon stop for a disposable scenario root.

    Unmounts every mount point listed under root using the backend unmount
    with --discard --force and, failing that, the kernel's own forced unmount,
    then stops only daemons whose config path lies under this root.  Never
    recursively deletes anything; never touches paths outside `root`.
    """
    root = Path(root).resolve()
    marker = canonical_path(root)
    notes = []
    table = _mount_table()
    for line in table.splitlines():
        if " on " not in line:
            continue
        where = line.split(" on ", 1)[1].lstrip().split(None, 1)[0]
        if where == marker or where.startswith(marker + os.sep):
            name = Path(where).name
            kind, _ = _result_kind(backend.call("workspace", "unmount", "host:" + name,
                                                "--discard", "--force", timeout=timeout))
            notes.append(f"unmount:{kind}")
            if parse_mount_table(_mount_table(), where):
                argv = (["fusermount3", "-uz", where] if platform.system() == "Linux"
                        else ["umount", "-f", where])
                forced = _run(argv, timeout=timeout)
                notes.append(f"forced:{forced['code']}")
    remaining = daemon_pids(root)
    if remaining:
        signal_daemon(remaining, signal.SIGTERM)
        if not wait_until(lambda: not daemon_pids(root), 3.0):
            signal_daemon(daemon_pids(root), signal.SIGKILL)
        notes.append("daemon-stopped")
    return notes


def run_scenario(root, bins, *, timeout=2.0, lease_ttl=40, short_ttl=2):
    """Run one freeze, exit, recovery and lease-renewal scenario."""
    root = Path(root).resolve()
    if root.exists() and any(root.iterdir()):
        raise RuntimeError("root must be new or empty")
    backend_early = LayerFS(bins, root)
    try:
        probe_result = _run_body(root, bins, timeout, lease_ttl, short_ttl, backend_early)
    finally:
        # A failed or interrupted run still unmounts what it mounted and stops its daemon.
        teardown_root(root, backend_early)
    result, probes = probe_result
    if DEBUG:
        print(json.dumps({"probes": probes}, indent=2), file=sys.stderr)
    return result, probes


def _run_body(root, bins, timeout, lease_ttl, short_ttl, backend):
    """The scenario body; the caller guarantees teardown in a finally block."""
    root.mkdir(parents=True, exist_ok=True, mode=0o700)
    lr = root / "lr"
    lr.mkdir(parents=True, exist_ok=True)
    if platform.system() == "Linux":
        # Linux host mounts read layerfs-daemon from the release bundle beside the
        # CLI's bin directory (`<release>/bin/layerfs`, `<release>/bundle/linux-x86_64/`).
        bundle = Path(bins).parent / "bundle" / "linux-x86_64"
        daemon = bundle / "layerfs-daemon"
        if not daemon.exists():
            bundle.mkdir(parents=True, exist_ok=True)
            source = Path(bins) / "layerfs-daemon"
            if not source.exists():
                raise RuntimeError("layerfs-daemon missing beside the CLI; put it in <release>/bundle/linux-x86_64/")
            shutil.copy2(source, daemon)

    backend = LayerFS(bins, root)
    probes = []
    result = {
        "platform": platform.system(),
        "machine": platform.machine(),
        "cpus": os.cpu_count(),
        "python": platform.python_version(),
        "layerfs_version": backend.version(),
        "args": {"probe_timeout_s": timeout, "lease_ttl_s": lease_ttl, "short_lease_ttl_s": short_ttl},
    }

    src = root / "src"
    src.mkdir(mode=0o700)
    (src / "a.txt").write_text("hello\n")

    steps = []
    for argv in (("home", "init"), ("store", "create", "s"), ("project", "init", "s/h", str(src))):
        answer = backend.call(*argv, timeout=30.0)
        kind = _result_kind(answer)[0]
        steps.append({"step": argv[0], "kind": kind})
        if kind != "ok":
            raise RuntimeError(f"layerfs {argv[0]} failed: {kind}")
    result["setup"] = steps

    ledger = empty_ledger()
    lease_book = empty_book()
    ledger_path = root / "owner.json"
    lease_path = root / "leases.json"
    names = ("b1", "b2", "b3")
    tasks = {"b1": "T-1", "b2": "T-2", "b3": "T-3"}
    owners = {"b1": "owner-a", "b2": "owner-b", "b3": "owner-c"}
    durable = {"b1": ("/c1.txt", "C1"), "b2": ("/c2.txt", "C2"), "b3": ("/c3.txt", "C3")}
    pending = {"b1": "/tail.txt", "b2": "/tail2.txt"}

    t0 = time.time()
    for name in names:
        kind, _ = backend.result("branch", "fork", "s/h", name, timeout=15.0)
        if kind != "ok":
            raise RuntimeError("branch fork failed")
        base = _head(backend, "s/h", name)
        if not base:
            raise RuntimeError("branch head unreadable after fork")
        path = root / "mnt" / name
        path.mkdir(parents=True, exist_ok=True, mode=0o700)
        record_intent(
            ledger, task=tasks[name], owner=owners[name], workspace="host:" + name,
            project="s/h", branch=name, path=canonical_path(path), base_commit=base,
            backend="layerfs-host", backend_version=result["layerfs_version"], now=t0,
        )
        kind, _ = backend.result("workspace", "mount", "s/h", name, "--host", "--path", str(path),
                                 "--name", name, timeout=20.0)
        if kind != "ok":
            raise RuntimeError(f"workspace mount failed: {kind}")
    save_ledger(ledger_path, ledger)

    confirm = {}
    for name in names:
        ws = "host:" + name
        entry = entry_for(ledger, ws)
        facts = facts_for(backend, entry)
        verdict = confirm_entry(ledger, ws, facts, now=time.time())
        confirm[name] = {"verdict": verdict["verdict"], "problems": verdict["problems"],
                         **facts_summary(facts, entry)}
    save_ledger(ledger_path, ledger)
    result["confirm"] = confirm

    lease_ids = {
        "b1": lease_add(lease_book, reference="host:b1", task="T-1", project="s/h", branch="b1",
                        path=canonical_path(root / "mnt/b1"), owner="owner-a", ttl=lease_ttl, now=t0)["id"],
        "b2": lease_add(lease_book, reference="host:b2", task="T-2", project="s/h", branch="b2",
                        path=canonical_path(root / "mnt/b2"), owner="owner-b", ttl=short_ttl, now=t0)["id"],
        "b3": lease_add(lease_book, reference="host:b3", task="T-3", project="s/h", branch="b3",
                        path=canonical_path(root / "mnt/b3"), owner="owner-c", ttl=short_ttl, now=t0)["id"],
    }
    save_book(lease_path, lease_book)

    for name in names:
        rel, content = durable[name]
        if not _write(root / "mnt" / name, rel, content, timeout, probes):
            raise RuntimeError(f"durable write failed for {name}")
    for name in names:
        ws = "host:" + name
        answer = backend.call("workspace", "commit", ws, "-m", "durable checkpoint", timeout=20.0)
        kind, data = _result_kind(answer)
        commit = data.get("commit") if isinstance(data, dict) else None
        if kind != "ok" or not commit:
            raise RuntimeError(f"workspace commit failed for {name}: {kind}")
        mark_durable(ledger, ws, commit, now=time.time())
        if _head(backend, "s/h", name) != commit:
            raise RuntimeError(f"branch head differs from reported commit for {name}")
    for name, rel in pending.items():
        if not _write(root / "mnt" / name, rel, "uncommitted-" + name, timeout, probes):
            raise RuntimeError(f"pending write failed for {name}")
        record_pending(ledger, "host:" + name, [rel])
    save_ledger(ledger_path, ledger)

    def isolation_view():
        view = {}
        for name in names:
            listed = _list(root / "mnt" / name, timeout, probes)
            present = set(listed or [])
            want = {"a.txt", durable[name][0].lstrip("/")}
            if name in pending:
                want.add(pending[name].lstrip("/"))
            foreign = {pending[n].lstrip("/") for n in pending if n != name} | {
                durable[n][0].lstrip("/") for n in names if n != name}
            view[name] = {"all_expected_present": listed is not None and want <= present,
                          "foreign_absent": listed is not None and not (foreign & present),
                          "count": None if listed is None else len(listed)}
        return view

    result["isolation_before_fault"] = isolation_view()

    # Wait until T-1's lease is past half-life and the short leases have expired.
    renew_at = t0 + lease_ttl / 2.0 + 0.3
    while time.time() < renew_at:
        time.sleep(0.05)
    now = time.time()
    before = dict(lease_get(lease_book, lease_ids["b1"]))
    others_before = {k: {"expires": v["expires"], "renewals": v["renewals"], "released_at": v["released_at"],
                         "task": v["task"]} for k, v in lease_book["leases"].items() if v["id"] != lease_ids["b1"]}
    due_b1 = due_renewal(before, now)
    remaining_before = remaining(before, now)
    expired_before = {n: expired(lease_get(lease_book, lease_ids[n]), now) for n in ("b2", "b3")}
    renewed = renew(lease_book, lease_ids["b1"], actor="T-1", now=time.time(), siblings_active=2)
    save_book(lease_path, lease_book)
    others_after = {k: {"expires": v["expires"], "renewals": v["renewals"], "released_at": v["released_at"],
                        "task": v["task"]} for k, v in lease_book["leases"].items() if v["id"] != lease_ids["b1"]}
    result["lease_renewal"] = {
        "due_when_renewed": due_b1,
        "remaining_before_s": round(remaining_before, 2),
        "remaining_after_s": round(remaining(renewed, time.time()), 2),
        "expires_extended_s": round(parse_iso(renewed["expires"]) - parse_iso(before["expires"]), 1),
        "renewals": renewed["renewals"],
        "ttl_s": renewed["ttl_s"],
        "renewed_while_siblings_active": renewed["renewed_while_siblings_active"],
        "siblings_unmodified": others_before == others_after,
        "sibling_tasks": sorted(v["task"] for v in others_after.values()),
        "short_leases_expired_before": expired_before,
        "sibling_isolation_after_renew": isolation_view(),
    }

    # Expired leases: clean b3 is released and unmounted; dirty b2 is kept and reported.
    facts3 = facts_for(backend, entry_for(ledger, "host:b3"))
    rel3 = lease_release(lease_book, lease_ids["b3"], entry=entry_for(ledger, "host:b3"),
                         facts=facts3, now=time.time())
    save_book(lease_path, lease_book)
    unmount3 = None
    if rel3["released"]:
        unmount3 = _result_kind(backend.call("workspace", "unmount", "host:b3", "--discard", "--force",
                                             timeout=15.0))[0]
    facts2 = facts_for(backend, entry_for(ledger, "host:b2"))
    rel2 = lease_release(lease_book, lease_ids["b2"], entry=entry_for(ledger, "host:b2"),
                         facts=facts2, now=time.time())
    save_book(lease_path, lease_book)
    result["leases_before_fault"] = {
        "clean_expired_released": rel3["released"],
        "clean_expired_unmount": unmount3,
        "clean_expired_reasons": rel3["reasons"],
        "dirty_expired_released": rel2["released"],
        "dirty_expired_reasons": rel2["reasons"],
        "dirty_lease_kept_text": bool(rel2["lease"].get("kept")),
        "dirty_workspace_still_listed": isinstance(
            facts_for(backend, entry_for(ledger, "host:b2"))["listed"], dict),
    }
    siblings_after_release = {}
    for name in ("b1", "b2"):
        listed = _list(root / "mnt" / name, timeout, probes)
        siblings_after_release[name] = {
            "all_present": listed is not None and set(listed or []) >= {
                "a.txt", durable[name][0].lstrip("/"), pending[name].lstrip("/")}}
    result["siblings_after_b3_release"] = siblings_after_release

    # --- phase 1: backend lost contact (SIGSTOP) ---------------------------------------
    pids = daemon_pids(root)
    if not pids:
        raise RuntimeError("no LayerFS daemon found for this root")
    signal_daemon(pids, signal.SIGSTOP)
    try:
        frozen_facts = {n: facts_for(backend, entry_for(ledger, "host:" + n)) for n in ("b1", "b2")}
        b1 = entry_for(ledger, "host:b1")
        b2 = entry_for(ledger, "host:b2")
        write_lost = write_decision(b1, frozen_facts["b1"], lease=lease_get(lease_book, lease_ids["b1"]),
                                    now=time.time())
        confirm_lost = cross_check(b1, frozen_facts["b1"])
        release_lost = lease_release(lease_book, lease_ids["b2"], entry=b2, facts=frozen_facts["b2"],
                                     now=time.time())
        save_book(lease_path, lease_book)
        snap_a = {k: v["expires"] for k, v in lease_book["leases"].items() if v["id"] != lease_ids["b1"]}
        renew_lost = renew(lease_book, lease_ids["b1"], actor="T-1", now=time.time(), siblings_active=2)
        save_book(lease_path, lease_book)
        snap_b = {k: v["expires"] for k, v in lease_book["leases"].items() if v["id"] != lease_ids["b1"]}
        durable_frozen = _store_durable(backend, [
            (*durable[n], "s/h", n) for n in ("b1", "b2", "b3")])
        heads_frozen = {n: _head(backend, "s/h", n) is not None for n in ("b1", "b2")}
        probe_frozen_w1 = parse_probe(probe_list(root / "mnt" / "b1", timeout))
        probe_frozen_w2 = parse_probe(probe_list(root / "mnt" / "b2", timeout))
        probe_frozen_write = parse_probe(probe_write(root / "mnt" / "b1" / "blocked-write.txt", "x", timeout))
        probes.append({"op": "fault_list", "rel": "/", **probe_frozen_w1})
        probes.append({"op": "fault_list", "rel": "/", **probe_frozen_w2})
        probes.append({"op": "fault_write", "rel": "/blocked-write.txt", **probe_frozen_write})
        result["backend_lost"] = {
            "facts": {n: facts_summary(frozen_facts[n], entry_for(ledger, "host:" + n)) for n in frozen_facts},
            "ownership_verdict": confirm_lost["verdict"],
            "ownership_problems": confirm_lost["problems"],
            "write_allowed": write_lost["allowed"],
            "write_reasons": write_lost["reasons"],
            "cleanup_released": release_lost["released"],
            "cleanup_reasons": release_lost["reasons"],
            "cleanup_kept": bool(release_lost["lease"].get("kept")),
            "durable_readable_from_store": durable_frozen,
            "heads_readable": heads_frozen,
            "mount_probe_w1": probe_frozen_w1,
            "mount_probe_w2": probe_frozen_w2,
            "write_probe_w1": probe_frozen_write,
            "mount_probes_blocked_and_killed": (
                probe_frozen_w1["state"] == "blocked" and probe_frozen_w1["killed_at_timeout"]
                and probe_frozen_w1["reaped"] and probe_frozen_w2["state"] == "blocked"
            ),
            "lease_renewed_during_loss": {
                "renewals": renew_lost["renewals"],
                "siblings_expiry_unmodified": snap_a == snap_b,
            },
            "recursive_mount_scans": 0,
        }
    finally:
        signal_daemon(pids, signal.SIGCONT)
    time.sleep(1.0)

    facts_resumed = facts_for(backend, entry_for(ledger, "host:b1"))
    write_resumed = write_decision(entry_for(ledger, "host:b1"), facts_resumed,
                                   lease=lease_get(lease_book, lease_ids["b1"]), now=time.time())
    resumed_list = _list(root / "mnt" / "b1", timeout, probes)
    result["after_freeze_lifted"] = {
        "facts": facts_summary(facts_resumed, entry_for(ledger, "host:b1")),
        "ownership_verdict": cross_check(entry_for(ledger, "host:b1"), facts_resumed)["verdict"],
        "write_allowed": write_resumed["allowed"],
        "write_reasons": [] if write_resumed["allowed"] else write_resumed["reasons"],
        "pending_tail_still_present": resumed_list is not None and pending["b1"].lstrip("/") in resumed_list,
    }

    # --- phase 2: backend process exits (SIGKILL) ---------------------------------------
    pids = daemon_pids(root)
    if not pids:
        raise RuntimeError("no LayerFS daemon to kill")
    signal_daemon(pids, signal.SIGKILL)
    if not wait_until(lambda: not daemon_pids(root), 6.0):
        raise RuntimeError("LayerFS daemon did not exit after SIGKILL")
    killed_facts = {n: facts_for(backend, entry_for(ledger, "host:" + n)) for n in ("b1", "b2")}
    b1 = entry_for(ledger, "host:b1")
    b2 = entry_for(ledger, "host:b2")
    write_dead = write_decision(b1, killed_facts["b1"], lease=lease_get(lease_book, lease_ids["b1"]),
                                now=time.time())
    confirm_dead = cross_check(b1, killed_facts["b1"])
    release_dead = lease_release(lease_book, lease_ids["b2"], entry=b2, facts=killed_facts["b2"],
                                 now=time.time())
    save_book(lease_path, lease_book)
    durable_dead = _store_durable(backend, [(*durable[n], "s/h", n) for n in ("b1", "b2", "b3")])
    heads_dead = {n: _head(backend, "s/h", n) is not None for n in ("b1", "b2", "b3")}
    probe_dead_w1 = parse_probe(probe_list(root / "mnt" / "b1", timeout))
    probe_dead_w2 = parse_probe(probe_list(root / "mnt" / "b2", timeout))
    probes.append({"op": "fault_list", "rel": "/", **probe_dead_w1})
    probes.append({"op": "fault_list", "rel": "/", **probe_dead_w2})
    result["backend_exit"] = {
        "daemon_exited": True,
        "facts": {n: facts_summary(killed_facts[n], entry_for(ledger, "host:" + n)) for n in killed_facts},
        "ownership_verdict": confirm_dead["verdict"],
        "ownership_problems": confirm_dead["problems"],
        "write_allowed": write_dead["allowed"],
        "write_reasons": write_dead["reasons"],
        "cleanup_released": release_dead["released"],
        "cleanup_reasons": release_dead["reasons"],
        "cleanup_kept": bool(release_dead["lease"].get("kept")),
        "durable_readable_from_store": durable_dead,
        "heads_readable": heads_dead,
        "mount_probe_w1": probe_dead_w1,
        "mount_probe_w2": probe_dead_w2,
        "recursive_mount_scans": 0,
    }

    # --- recovery: report, then rebuild each workspace from its durable Commit --------
    recovery = {}
    for name in ("b1", "b2"):
        ws = "host:" + name
        entry = entry_for(ledger, ws)
        path = Path(entry["path"])
        pre_kind, _ = backend.result("workspace", "unmount", ws, timeout=20.0)
        still_mounted = parse_mount_table(_mount_table(), path)
        forced = None
        if still_mounted:
            argv = ["fusermount3", "-uz", str(path)] if platform.system() == "Linux" else ["umount", "-f", str(path)]
            forced = _run(argv, env=backend.env, timeout=10.0)
            still_mounted = parse_mount_table(_mount_table(), path)
        if still_mounted:
            recovery[name] = {
                "unrecoverable": [{"path": "*", "kind": "workspace",
                                   "reason": "mount still present after backend exit; workspace kept, no recursive scan"}],
                "recovery_blocked": True,
                "unmount_before_recovery": pre_kind,
                "forced_unmount": None if forced is None else {"code": forced["code"], "timed_out": forced["timed_out"]},
            }
            continue
        stale = _list(path, timeout, probes, op="stale_list") if path.exists() else None
        moved = False
        if stale:
            # Stale local leftovers are untrusted: preserve them beside the root, never delete.
            stale_dir = root / "stale"
            stale_dir.mkdir(exist_ok=True, mode=0o700)
            path.rename(stale_dir / name)
            moved = True
            path.mkdir(mode=0o700)
        if not path.exists():
            path.mkdir(mode=0o700)
        remount_kind, _ = backend.result("workspace", "mount", "s/h", name, "--host", "--path", str(path),
                                         "--name", name, timeout=20.0)
        if remount_kind != "ok":
            raise RuntimeError(f"remount failed for {name}: {remount_kind}")
        facts_remount = facts_for(backend, entry)
        verdict = cross_check(entry, facts_remount)
        listed = _list(path, timeout, probes) or []
        durable_rel, durable_content = durable[name]
        durable_ok = _read(path, durable_rel, timeout, probes) == durable_content
        pending_states = {}
        for rel in entry.get("pending") or []:
            got = _read(path, rel, timeout, probes)
            pending_states[rel] = "present" if got is not None else "absent"
        report = recovery_report(entry, {durable_rel: durable_ok}, pending_states)
        report["has_durable_commit"] = bool(report.pop("durable_commit", None))
        report["stale_untrusted_files"] = sorted(stale or [])
        report["stale_preserved"] = moved
        report["remount_verdict"] = verdict["verdict"]
        report["remount_status"] = facts_remount["status"]
        report["head_matches_last_confirmed"] = facts_remount.get("head") == entry.get("last_confirmed_commit")
        report["recovered_listing"] = sorted(listed)
        report["foreign_files_absent"] = all(
            rel.lstrip("/") not in listed
            for other in names if other != name
            for rel in ([durable[other][0]] + ([pending[other]] if other in pending else []))
        )
        report["unmount_before_recovery"] = pre_kind
        report["forced_unmount"] = None if forced is None else {"code": forced["code"], "timed_out": forced["timed_out"]}
        report["recovery_blocked"] = False
        if verdict["verdict"] != CONFIRMED:
            raise RuntimeError(f"remounted workspace {name} did not confirm ownership")
        entry["recovered_at"] = iso(time.time())
        save_ledger(ledger_path, ledger)
        recovery[name] = report
    result["recovery"] = recovery

    # --- leases after recovery: another task cannot release, own lease releases --------
    facts_r1 = facts_for(backend, entry_for(ledger, "host:b1"))
    facts_r2 = facts_for(backend, entry_for(ledger, "host:b2"))
    blocked = {n for n, report in recovery.items() if report.get("recovery_blocked")}
    cross_release = lease_release(lease_book, lease_ids["b1"], entry=entry_for(ledger, "host:b2"),
                                  facts=facts_r2, now=time.time(), task_closed=True)
    own_release_1 = ({"released": False, "reasons": ["recovery blocked; workspace kept"]}
                     if "b1" in blocked else
                     lease_release(lease_book, lease_ids["b1"], entry=entry_for(ledger, "host:b1"),
                                   facts=facts_r1, now=time.time(), task_closed=True))
    own_release_2 = ({"released": False, "reasons": ["recovery blocked; workspace kept"]}
                     if "b2" in blocked else
                     lease_release(lease_book, lease_ids["b2"], entry=entry_for(ledger, "host:b2"),
                                   facts=facts_r2, now=time.time(), task_closed=True))
    save_book(lease_path, lease_book)
    unmounts = {}
    for name in ("b1", "b2"):
        if parse_mount_table(_mount_table(), root / "mnt" / name):
            unmounts[name] = _result_kind(backend.call("workspace", "unmount", "host:" + name,
                                                       "--discard", "--force", timeout=20.0))[0]
    result["leases_after_recovery"] = {
        "cross_task_release_refused": not cross_release["released"],
        "cross_task_release_reasons": cross_release["reasons"],
        "own_release_b1": own_release_1["released"],
        "own_release_b1_reasons": own_release_1["reasons"],
        "own_release_b2": own_release_2["released"],
        "own_release_b2_reasons": own_release_2["reasons"],
        "unmount_after_release": unmounts,
    }

    result["probes_total"] = len(probes)
    result["probes_blocked_at_timeout"] = sum(1 for p in probes if p.get("state") == "blocked")
    result["probes_blocked_no_recurse"] = all(
        p.get("reaped") for p in probes if p.get("state") == "blocked")
    result["probes_failed"] = sum(1 for p in probes if p.get("state") == "failed")
    result["recursive_mount_scans"] = 0
    return result, probes


def sanitize_problems(value, forbidden=()):
    """Strings in `value` that look like a private path, hostname, id or address."""
    problems = []
    commit_like = re.compile(r"\b[0-9a-f]{16,}\b")
    address_like = re.compile(r"[\w.+-]+@[\w-]+\.\w+")
    absolute = re.compile(r"(?:^|[\s'\"(])(/(?:Users|home|private|var|tmp|opt|root)/[\w.-]+)")

    def visit(item, where):
        if isinstance(item, dict):
            for key, child in item.items():
                visit(child, f"{where}.{key}" if where else str(key))
        elif isinstance(item, list):
            for index, child in enumerate(item):
                visit(child, f"{where}[{index}]")
        elif isinstance(item, str):
            for token in forbidden:
                if token and token in item:
                    problems.append(f"{where}: forbidden token")
                    return
            if commit_like.search(item):
                problems.append(f"{where}: id-like hex string")
            if address_like.search(item):
                problems.append(f"{where}: address-like text")
            if absolute.search(item):
                problems.append(f"{where}: absolute path-like text")

    visit(value, "")
    return problems


def sanitized(result, root, bins=None):
    forbidden = [
        str(root), str(Path(root).resolve()), socket.gethostname(),
        "/Users/", "/home/", "/private/", "/tmp/", "/var/", "/opt/",
        str(Path(bins).resolve()) if bins else "",
        str(Path(sys.executable).parent),
    ]
    problems = sanitize_problems(result, forbidden)
    if problems:
        raise RuntimeError("result is not sanitized: " + "; ".join(problems[:5]))
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("root", type=Path, help="new or empty private directory")
    parser.add_argument("--bins", type=Path, default=Path("/tmp/lf-bin"),
                        help="directory with layerfs and layerfs-daemon (2.0.1)")
    parser.add_argument("--out", type=Path, default=None, help="write the sanitized JSON here")
    parser.add_argument("--probe-timeout", type=float, default=2.0)
    parser.add_argument("--lease-ttl", type=int, default=40)
    parser.add_argument("--short-lease-ttl", type=int, default=2)
    args = parser.parse_args()
    result, _ = run_scenario(
        args.root, args.bins, timeout=args.probe_timeout,
        lease_ttl=args.lease_ttl, short_ttl=args.short_lease_ttl,
    )
    result = sanitized(result, args.root, args.bins)
    text = json.dumps(result, indent=2) + "\n"
    if args.out:
        args.out.write_text(text)
    print(text)


if __name__ == "__main__":
    main()

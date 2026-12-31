"""P0-C ownership records kept outside a LayerFS mount, and the guards built on them.

The ledger is one private JSON file that never lives inside a mounted tree.  It
records the creation intent, task, project, branch, starting commit, path, the
lease and the last confirmed durable Commit of every workspace the experiment
owns.  Before writing or cleaning anything the record is cross-checked against
three facts the backend and kernel give: the mount table entry, the row of
`layerfs workspace list`, and the Branch head from `layerfs branch get`.  When
the identity cannot be confirmed — a mismatch, a missing row or a backend that
does not answer — writes and cleanup stop, and the workspace is kept and
reported.  Unrecoverable writes are listed by name, never silently dropped.
"""
import calendar
import json
import os
from pathlib import Path
import tempfile
import time

SCHEMA = 1
CONFIRMED = "confirmed"
UNKNOWN = "unknown"


def iso(moment):
    return time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime(moment))


def parse_iso(text):
    return calendar.timegm(time.strptime(text, "%Y-%m-%dT%H:%M:%SZ"))


def load_json(path, default):
    """A missing or empty file reads as `default`; malformed content is an error."""
    path = Path(path)
    try:
        raw = path.read_text()
    except FileNotFoundError:
        return json.loads(json.dumps(default))
    if not raw.strip():
        return json.loads(json.dumps(default))
    value = json.loads(raw)
    if not isinstance(value, dict):
        raise ValueError(f"{path.name}: expected a JSON object")
    return value


def save_json(path, value):
    """Write in place atomically with owner-only permissions; the parent is created."""
    path = Path(path)
    path.parent.mkdir(parents=True, exist_ok=True, mode=0o700)
    fd, temp = tempfile.mkstemp(dir=str(path.parent), prefix=".tmp-")
    try:
        with os.fdopen(fd, "w") as stream:
            json.dump(value, stream, indent=2, sort_keys=True)
            stream.write("\n")
            stream.flush()
            os.fsync(stream.fileno())
        os.chmod(temp, 0o600)
        os.replace(temp, path)
    finally:
        if os.path.exists(temp):
            os.unlink(temp)


def empty_ledger():
    return {"schema": SCHEMA, "workspaces": {}}


def load_ledger(path):
    book = load_json(path, empty_ledger())
    if book.get("schema", SCHEMA) != SCHEMA:
        raise ValueError("unsupported ownership ledger schema")
    if not isinstance(book.get("workspaces"), dict):
        book["workspaces"] = {}
    return book


def save_ledger(path, book):
    save_json(path, book)


def record_intent(book, *, task, owner, workspace, project, branch, path,
                  base_commit, backend, backend_version, now=None):
    """Record the creation intent before the workspace is mounted."""
    now = time.time() if now is None else now
    entry = {
        "task": task,
        "owner": owner,
        "workspace": workspace,
        "project": project,
        "branch": branch,
        "path": str(path),
        "backend": backend,
        "backend_version": backend_version,
        "base_commit": base_commit,
        "intent_at": iso(now),
        "mounted_at": None,
        "confirmed_at": None,
        "last_confirmed_commit": None,
        "status": "intent",
        "pending": [],
        "kept": "",
    }
    book["workspaces"][workspace] = entry
    return entry


def entry_for(book, workspace):
    entry = book["workspaces"].get(workspace)
    if entry is None:
        raise KeyError(f"no ownership record for {workspace}")
    return entry


def cross_check(entry, facts):
    """Compare the record with mount table, workspace list and Branch head.

    `facts` holds `mount_present` (bool), `listed` (the workspace row or None),
    `head` (the Branch head Commit or None), `status` (`ok` or the failure the
    backend reported) and, optionally, `status_changes`.  No filesystem path is
    touched here: everything comes from those answers.
    """
    problems = []
    for field in ("task", "owner", "workspace", "project", "branch", "path"):
        if not entry.get(field):
            problems.append(f"ownership record has no {field}")
    if not facts.get("mount_present"):
        problems.append("the mount point is not in the mount table")
    listed = facts.get("listed")
    if not isinstance(listed, dict):
        problems.append("backend workspace list has no row for this workspace")
    else:
        if listed.get("workspace") != entry.get("workspace"):
            problems.append("backend workspace list names another workspace at this path")
        if listed.get("project") != entry.get("project"):
            problems.append("backend workspace list names another project")
        if listed.get("branch") != entry.get("branch"):
            problems.append("backend workspace list names another branch")
        if listed.get("path") != entry.get("path"):
            problems.append("backend workspace list names another path")
    head = facts.get("head")
    if not isinstance(head, str) or not head:
        problems.append("the branch head is unreadable")
    status = facts.get("status")
    if status != "ok":
        problems.append(f"backend did not answer workspace status ({status or 'no answer'})")
    return {"verdict": CONFIRMED if not problems else UNKNOWN, "problems": problems}


def confirm_entry(book, workspace, facts, now=None):
    """Cross-check right after mounting; only a confirmed record becomes owned."""
    now = time.time() if now is None else now
    entry = entry_for(book, workspace)
    verdict = cross_check(entry, facts)
    if verdict["verdict"] != CONFIRMED:
        entry["status"] = "unknown"
        entry["kept"] = "; ".join(verdict["problems"])
        return verdict
    entry["status"] = "owned"
    entry["mounted_at"] = iso(now)
    entry["confirmed_at"] = iso(now)
    entry["last_confirmed_commit"] = facts.get("head")
    entry["kept"] = ""
    return verdict


def mark_durable(book, workspace, commit, now=None):
    """Record a durable Commit after the backend confirmed it on the Branch."""
    now = time.time() if now is None else now
    entry = entry_for(book, workspace)
    if not isinstance(commit, str) or not commit:
        raise ValueError("a durable commit needs the commit id the backend reported")
    entry["last_confirmed_commit"] = commit
    entry["confirmed_at"] = iso(now)
    return entry


def record_pending(book, workspace, paths):
    """Record relative paths written and not yet committed, to reconcile after a fault."""
    entry = entry_for(book, workspace)
    seen = list(entry.get("pending") or [])
    for path in paths:
        if path not in seen:
            seen.append(path)
    entry["pending"] = seen
    return entry


def write_decision(entry, facts, lease=None, now=None):
    """Whether the task may write into this workspace right now, and why not."""
    now = time.time() if now is None else now
    verdict = cross_check(entry, facts)
    reasons = []
    if entry.get("status") != "owned":
        reasons.append("ownership record was never confirmed")
    reasons.extend(verdict["problems"])
    if lease is not None:
        if lease.get("released_at"):
            reasons.append("lease was already released")
        elif parse_iso(lease["expires"]) <= now:
            reasons.append("lease expired")
        if lease.get("task") and entry.get("task") and lease["task"] != entry["task"]:
            reasons.append("lease task differs from the ownership record")
    seen = list(dict.fromkeys(reasons))
    return {"allowed": not seen, "reasons": seen, "verdict": verdict["verdict"]}


def cleanup_decision(entry, facts, lease=None, active_leases=0, now=None,
                     task_closed=False, request=False):
    """Whether cleanup (unmount or release) may proceed, and every reason it may not.

    Ownership is rechecked first: unknown identity, an unanswered backend or a
    mount-table disagreement refuses cleanup before anything else is weighed.
    An active lease (unless the task closed or release was asked for), another
    active lease on the same workspace, a lease bound to another task,
    uncommitted changes, or commits since the last confirmed durable Commit each
    refuse it too.  A refusal always keeps the workspace; nothing is removed on
    no proof.
    """
    now = time.time() if now is None else now
    verdict = cross_check(entry, facts)
    reasons = []
    if verdict["verdict"] != CONFIRMED:
        reasons.append("ownership not confirmed: " + "; ".join(verdict["problems"]))
    else:
        changes = facts.get("status_changes")
        if changes is None:
            reasons.append("uncommitted changes could not be read")
        elif len(changes) > 0:
            reasons.append(f"uncommitted changes present ({len(changes)} paths)")
        head = facts.get("head")
        last = entry.get("last_confirmed_commit")
        if not last:
            reasons.append("no confirmed durable commit is recorded")
        elif isinstance(head, str) and head and head != last:
            reasons.append("commits exist since the last confirmed durable commit")
    if lease is not None:
        if lease.get("released_at"):
            reasons.append("lease was already released")
        elif not (task_closed or request) and parse_iso(lease["expires"]) > now:
            reasons.append("lease has not expired")
        if lease.get("task") and entry.get("task") and lease["task"] != entry["task"]:
            reasons.append("lease task differs from the ownership record")
    if active_leases > 0:
        reasons.append(f"other active leases hold the workspace ({active_leases})")
    seen = list(dict.fromkeys(reasons))
    return {"allowed": not seen, "reasons": seen, "retained": bool(seen)}


def recovery_report(entry, durable_checks, pending_checks):
    """List what survived, what was recovered and what cannot be recovered.

    `durable_checks` maps a relative path to whether it was read back from the
    last confirmed durable Commit with the expected content.  `pending_checks`
    maps each recorded pending (uncommitted) path to `present`, `absent` or
    `unknown`.  Anything not confirmed is named in the result; nothing is
    dropped silently.
    """
    report = {
        "durable_commit": entry.get("last_confirmed_commit"),
        "durable_verified": [],
        "durable_failed": [],
        "pending_recovered": [],
        "unrecoverable": [],
        "unverified": [],
    }
    for path in sorted(durable_checks):
        if durable_checks[path]:
            report["durable_verified"].append(path)
        else:
            report["durable_failed"].append(path)
            report["unrecoverable"].append({
                "path": path,
                "kind": "durable_commit",
                "reason": "not readable with the expected content at the last confirmed durable commit",
            })
    for path in sorted(pending_checks):
        state = pending_checks[path]
        if state == "present":
            report["pending_recovered"].append(path)
        elif state == "absent":
            report["unrecoverable"].append({
                "path": path,
                "kind": "uncommitted_write",
                "reason": "not in the last confirmed durable commit and not present in the workspace after the backend failure",
            })
        else:
            report["unverified"].append(path)
            report["unrecoverable"].append({
                "path": path,
                "kind": "uncommitted_write",
                "reason": "could not be checked; treat as lost until verified",
            })
    return report

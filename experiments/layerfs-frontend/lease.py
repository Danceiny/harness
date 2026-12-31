"""Experiment-side lease book for LayerFS workspaces, mirroring `harness lease`.

The real CLI (`rust/src/leases.rs`) holds a lease with `task`, `project`,
`reference`, `created`, `expires`, `cleanup` and renews an auto lease by
resetting its expiry while the session that made it is still at work.  Here the
same fields and rules are kept in a private JSON book so a workspace's lease can
be renewed while a sibling task is active, and an expired or unrenewed lease is
released only when the ownership guards agree.  Everything a guard needs that
is not arithmetic — the mount table, workspace list, branch head, ownership
record and cleanup decision — is passed in, so the rules stay pure and testable.
"""
import secrets
import time

from ownership import (
    cleanup_decision,
    iso,
    load_json,
    parse_iso,
    save_json,
)

SCHEMA = 1


def empty_book():
    return {"schema": SCHEMA, "leases": {}}


def load_book(path):
    book = load_json(path, empty_book())
    if book.get("schema", SCHEMA) != SCHEMA:
        raise ValueError("unsupported lease book schema")
    if not isinstance(book.get("leases"), dict):
        book["leases"] = {}
    return book


def save_book(path, book):
    save_json(path, book)


def _new_id():
    return "LS-" + secrets.token_hex(8)


def add(book, *, reference, task, project, branch, path, owner, ttl,
        kind="workspace", backend="layerfs", now=None):
    """Register a workspace lease whose expiry is `ttl` seconds from now."""
    if not reference or ":" not in reference:
        raise ValueError("a workspace lease needs a <sandbox>:<name> reference")
    if not task:
        raise ValueError("a lease needs a task")
    ttl = int(ttl)
    if ttl <= 0:
        raise ValueError("a lease needs a positive ttl")
    now = time.time() if now is None else now
    lease = {
        "id": _new_id(),
        "kind": kind,
        "reference": reference,
        "task": task,
        "project": project,
        "branch": branch,
        "path": str(path),
        "owner": owner,
        "backend": backend,
        "created": iso(now),
        "expires": iso(now + ttl),
        "ttl_s": ttl,
        "renewals": 0,
        "last_renewed": None,
        "last_renewed_by": "",
        "renewed_while_siblings_active": 0,
        "released_at": None,
        "status": "held",
        "kept": "",
    }
    book["leases"][lease["id"]] = lease
    return lease


def get(book, lease_id):
    lease = book["leases"].get(lease_id)
    if lease is None:
        raise KeyError(f"no lease {lease_id}")
    return lease


def expired(lease, now=None):
    now = time.time() if now is None else now
    return lease.get("released_at") is None and parse_iso(lease["expires"]) <= now


def remaining(lease, now=None):
    now = time.time() if now is None else now
    return parse_iso(lease["expires"]) - now


def due_renewal(lease, now=None):
    """True once a held lease has passed half its ttl and should be renewed."""
    if lease.get("released_at") is not None:
        return False
    return remaining(lease, now) <= lease["ttl_s"] / 2.0


def renew(book, lease_id, *, ttl=None, actor="", now=None, siblings_active=0):
    """Extend a held lease and count sibling tasks that were active while renewing.

    Renewing resets `expires` to `now + ttl` (the lease's own ttl when omitted),
    records who renewed it and how many sibling tasks were active at that moment,
    and leaves every other lease in the book untouched — siblings keep their own
    identity, expiry and task binding.
    """
    now = time.time() if now is None else now
    lease = get(book, lease_id)
    if lease.get("released_at") is not None:
        raise RuntimeError("cannot renew a released lease")
    seconds = int(ttl) if ttl is not None else lease["ttl_s"]
    if seconds <= 0:
        raise ValueError("ttl must be positive")
    lease["expires"] = iso(now + seconds)
    lease["ttl_s"] = seconds
    lease["renewals"] = lease.get("renewals", 0) + 1
    lease["last_renewed"] = iso(now)
    lease["last_renewed_by"] = actor
    if siblings_active > 0:
        lease["renewed_while_siblings_active"] = lease.get("renewed_while_siblings_active", 0) + 1
    return lease


def renew_all_due(book, *, actor="", now=None, active_tasks=()):
    """Renew every held lease of an active task that has passed its half-life."""
    active = set(active_tasks)
    renewed = []
    for lease in sorted(book["leases"].values(), key=lambda item: item["id"]):
        if lease["task"] in active and due_renewal(lease, now):
            siblings = sum(1 for other in active if other != lease["task"])
            renewed.append(renew(book, lease["id"], actor=actor, now=now, siblings_active=siblings))
    return renewed


def held_for_workspace(book, reference, *, exclude_id=None, now=None):
    """Held, unexpired leases on the same workspace (other users of the mount)."""
    now = time.time() if now is None else now
    return [
        lease
        for lease in book["leases"].values()
        if lease["reference"] == reference
        and lease["id"] != exclude_id
        and lease.get("released_at") is None
        and not expired(lease, now)
    ]


def release(book, lease_id, *, entry, facts, now=None, task_closed=False,
            request=False, active_leases=None, action="unmount"):
    """Release a workspace lease only when ownership and lease guards allow it.

    `entry` is the workspace's ownership record and `facts` its cross-check
    facts (`ownership.cross_check` shape, plus `status_changes`); `active_leases`
    counts other held, unexpired leases on the same workspace when the caller
    already knows them (computed from the book otherwise).  A refusal keeps the
    workspace and records every reason; it never marks the lease released.
    """
    now = time.time() if now is None else now
    lease = get(book, lease_id)
    if lease.get("released_at") is not None:
        return {"released": False, "action": action,
                "reasons": ["lease was already released"], "lease": lease}
    if active_leases is None:
        active_leases = len(held_for_workspace(book, lease["reference"], exclude_id=lease_id, now=now))
    verdict = cleanup_decision(
        entry, facts, lease, active_leases=active_leases, now=now,
        task_closed=task_closed or request,
    )
    reasons = verdict["reasons"]
    if reasons:
        lease["kept"] = "; ".join(reasons)
        return {"released": False, "action": action, "reasons": reasons, "lease": lease}
    lease["released_at"] = iso(now)
    lease["status"] = "released"
    lease["kept"] = ""
    return {"released": True, "action": action, "reasons": [], "lease": lease}

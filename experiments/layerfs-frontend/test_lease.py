import json
import tempfile
from pathlib import Path
import unittest

from lease import (
    add,
    due_renewal,
    empty_book,
    expired,
    get,
    held_for_workspace,
    load_book,
    release,
    remaining,
    renew,
    renew_all_due,
    save_book,
)
from ownership import confirm_entry, empty_ledger, entry_for, mark_durable, record_intent


def setup(now=1000.0):
    ledger = empty_ledger()
    book = empty_book()
    for i in (1, 2, 3):
        name = f"b{i}"
        ws = "host:" + name
        record_intent(
            ledger, task=f"T-{i}", owner=f"owner-{i}", workspace=ws, project="s/h", branch=name,
            path=f"/private/tmp/private/mnt/{name}", base_commit="base", backend="layerfs-host",
            backend_version="layerfs 2.0.1", now=now,
        )
        entry = entry_for(ledger, ws)
        confirm_entry(ledger, ws, {
            "mount_present": True,
            "listed": {"workspace": ws, "project": "s/h", "branch": name, "path": entry["path"]},
            "head": f"commit-{i}", "status": "ok", "status_changes": [],
        }, now=now + 1)
        mark_durable(ledger, ws, f"commit-{i}", now=now + 2)
        add(book, reference=ws, task=f"T-{i}", project="s/h", branch=name, path=entry["path"],
            owner=f"owner-{i}", ttl=40 if i == 1 else 4, now=now)
    return ledger, book


def facts_for(entry, **over):
    return {
        "mount_present": True,
        "listed": {"workspace": entry["workspace"], "project": entry["project"],
                   "branch": entry["branch"], "path": entry["path"]},
        "head": entry["last_confirmed_commit"], "status": "ok", "status_changes": [],
        **over,
    }


def lease_of(book, task):
    return next(item for item in book["leases"].values() if item["task"] == task)


class LeaseTest(unittest.TestCase):
    def test_add_and_roundtrip(self):
        ledger, book = setup()
        self.assertEqual(len(book["leases"]), 3)
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "leases.json"
            save_book(path, book)
            self.assertEqual(load_book(path), book)
        lease = lease_of(book, "T-1")
        self.assertEqual(lease["status"], "held")
        self.assertEqual(lease["renewals"], 0)
        self.assertEqual(lease["expires"], "1970-01-01T00:17:20Z")

    def test_add_validates_reference_task_and_ttl(self):
        book = empty_book()
        with self.assertRaises(ValueError):
            add(book, reference="b1", task="T-1", project="p", branch="b", path="/p", owner="o", ttl=5)
        with self.assertRaises(ValueError):
            add(book, reference="host:b1", task="", project="p", branch="b", path="/p", owner="o", ttl=5)
        with self.assertRaises(ValueError):
            add(book, reference="host:b1", task="T-1", project="p", branch="b", path="/p", owner="o", ttl=0)

    def test_renewal_moves_only_the_targeted_lease_and_records_siblings(self):
        ledger, book = setup(now=1000.0)
        before = {lid: dict(value) for lid, value in book["leases"].items()}
        target = lease_of(book, "T-1")
        self.assertFalse(due_renewal(target, 1005.0))
        self.assertTrue(due_renewal(target, 1025.0))
        self.assertEqual(remaining(target, 1025.0), 15)
        renewed = renew(book, target["id"], actor="T-1", now=1025.0, siblings_active=2)
        self.assertEqual(renewed["renewals"], 1)
        self.assertEqual(renewed["expires"], "1970-01-01T00:17:45Z")
        self.assertEqual(renewed["renewed_while_siblings_active"], 1)
        self.assertEqual(renewed["last_renewed_by"], "T-1")
        for lid, value in book["leases"].items():
            if lid != target["id"]:
                self.assertEqual(value, before[lid], "a sibling lease changed during renewal")
        # Siblings' own tasks are bound and their expiry untouched.
        self.assertEqual(lease_of(book, "T-2")["expires"], before[lease_of(book, "T-2")["id"]]["expires"])
        self.assertEqual(lease_of(book, "T-2")["task"], "T-2")

    def test_renew_refuses_released_lease_and_bad_ttl(self):
        ledger, book = setup()
        target = lease_of(book, "T-3")
        target["released_at"] = "1970-01-01T00:16:41Z"
        with self.assertRaises(RuntimeError):
            renew(book, target["id"], now=1001.0)
        other = lease_of(book, "T-1")
        with self.assertRaises(ValueError):
            renew(book, other["id"], ttl=0, now=1001.0)

    def test_renew_all_due_only_active_tasks_and_half_life(self):
        ledger, book = setup(now=1000.0)
        # At 1003, the short leases (ttl 4) are past half-life but not expired; T-1 is not due.
        renewed = renew_all_due(book, actor="worker", now=1003.0, active_tasks=("T-1", "T-2", "T-3"))
        self.assertEqual(sorted(r["task"] for r in renewed), ["T-2", "T-3"])
        self.assertEqual(lease_of(book, "T-1")["renewals"], 0)
        self.assertFalse(expired(lease_of(book, "T-2"), 1003.0))
        # An inactive task's lease is left alone: not renewed at 1005, expired once its renewed ttl runs out.
        renewed = renew_all_due(book, actor="worker", now=1005.0, active_tasks=("T-1",))
        self.assertEqual(renewed, [])
        self.assertTrue(expired(lease_of(book, "T-2"), 1007.5))

    def test_release_refused_while_lease_live_dirty_or_unknown(self):
        ledger, book = setup(now=1000.0)
        entry = entry_for(ledger, "host:b2")
        target = lease_of(book, "T-2")
        facts = facts_for(entry)
        live = release(book, target["id"], entry=entry, facts=facts, now=1002.0)
        self.assertFalse(live["released"])
        self.assertIn("lease has not expired", live["reasons"])
        self.assertTrue(target["kept"])
        dirty = release(book, target["id"], entry=entry, facts=facts_for(entry, status_changes=["/tail"]), now=1005.0)
        self.assertFalse(dirty["released"])
        self.assertTrue(any("uncommitted changes" in r for r in dirty["reasons"]))
        unknown = release(book, target["id"], entry=entry, facts=facts_for(entry, status="refused:Busy"), now=1005.0)
        self.assertFalse(unknown["released"])
        self.assertTrue(any("ownership not confirmed" in r for r in unknown["reasons"]))
        moved = release(book, target["id"], entry=entry, facts=facts_for(entry, head="commit-x"), now=1005.0)
        self.assertFalse(moved["released"])
        self.assertTrue(any("since the last confirmed" in r for r in moved["reasons"]))
        # None of the refusals released the lease or marked it released.
        self.assertIsNone(get(book, target["id"])["released_at"])
        # Clean and expired now releases.
        clean = release(book, target["id"], entry=entry, facts=facts, now=1005.0)
        self.assertTrue(clean["released"], clean)
        self.assertEqual(get(book, target["id"])["status"], "released")
        again = release(book, target["id"], entry=entry, facts=facts, now=1006.0)
        self.assertFalse(again["released"])
        self.assertIn("already released", again["reasons"][0])

    def test_release_refuses_other_active_leases_and_other_task_ownership(self):
        ledger, book = setup(now=1000.0)
        entry1 = entry_for(ledger, "host:b1")
        entry2 = entry_for(ledger, "host:b2")
        # A second held lease on the same workspace blocks releasing the first.
        second = add(book, reference="host:b1", task="T-9", project="s/h", branch="b1",
                     path=entry1["path"], owner="owner-z", ttl=100, now=1000.0)
        target = lease_of(book, "T-1")
        verdict = release(book, target["id"], entry=entry1, facts=facts_for(entry1), now=1005.0)
        self.assertFalse(verdict["released"])
        self.assertTrue(any("other active leases" in r for r in verdict["reasons"]), verdict)
        self.assertEqual(len(held_for_workspace(book, "host:b1", exclude_id=target["id"], now=1005.0)), 1)
        # Releasing a lease against another task's ownership record is refused.
        cross = release(book, target["id"], entry=entry2, facts=facts_for(entry2), now=1005.0, task_closed=True)
        self.assertFalse(cross["released"])
        self.assertTrue(any("differs" in r for r in cross["reasons"]), cross)
        # The legitimate owner can release once its lease is expired even if another task closed.
        second["released_at"] = "1970-01-01T00:16:40Z"
        own = release(book, target["id"], entry=entry1, facts=facts_for(entry1), now=1041.0, task_closed=True)
        self.assertTrue(own["released"], own)

    def test_released_at_is_not_renewable_and_no_paths_leak(self):
        ledger, book = setup(now=1000.0)
        target = lease_of(book, "T-2")
        release(book, target["id"], entry=entry_for(ledger, "host:b2"), facts=facts_for(entry_for(ledger, "host:b2")),
                now=1005.0)
        with self.assertRaises(RuntimeError):
            renew(book, target["id"], now=1006.0)
        # The private book keeps the mount path like `harness lease` keeps its reference;
        # the shipped record is filtered by crash.sanitized, checked in test_crash.      


if __name__ == "__main__":
    unittest.main()

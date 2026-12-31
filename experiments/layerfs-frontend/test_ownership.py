import json
import os
from pathlib import Path
import tempfile
import unittest

from ownership import (
    CONFIRMED,
    UNKNOWN,
    cleanup_decision,
    confirm_entry,
    cross_check,
    empty_ledger,
    entry_for,
    load_json,
    load_ledger,
    mark_durable,
    record_intent,
    record_pending,
    recovery_report,
    save_json,
    save_ledger,
    write_decision,
)


def intent(book, **over):
    fields = dict(
        task="T-1", owner="owner-a", workspace="host:b1", project="s/h", branch="b1",
        path="/private/tmp/private/mnt/b1", base_commit="base-commit", backend="layerfs-host",
        backend_version="layerfs 2.0.1", now=1000.0,
    )
    fields.update(over)
    return record_intent(book, **fields)


def good_facts(entry, **over):
    return {
        "mount_present": True,
        "listed": {
            "workspace": entry["workspace"], "project": entry["project"],
            "branch": entry["branch"], "path": entry["path"],
        },
        "head": entry.get("last_confirmed_commit") or "commit-1",
        "status": "ok",
        "status_changes": [],
        **over,
    }


def owned_book():
    book = empty_ledger()
    entry = intent(book)
    facts = good_facts(entry, head="commit-1")
    verdict = confirm_entry(book, "host:b1", facts, now=1001.0)
    assert verdict["verdict"] == CONFIRMED
    mark_durable(book, "host:b1", "commit-1", now=1002.0)
    return book


class LedgerTest(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.dir = Path(temp.name)

    def test_load_default_and_roundtrip(self):
        path = self.dir / "owner.json"
        self.assertEqual(load_ledger(path), {"schema": 1, "workspaces": {}})
        book = empty_ledger()
        intent(book)
        save_ledger(path, book)
        self.assertEqual(load_ledger(path), book)
        self.assertEqual(json.loads(path.read_text()), book)

    def test_malformed_or_wrong_schema_refused(self):
        path = self.dir / "owner.json"
        path.write_text("[]")
        with self.assertRaises(ValueError):
            load_ledger(path)
        path.write_text('{"schema": 99, "workspaces": {}}')
        with self.assertRaisesRegex(ValueError, "schema"):
            load_ledger(path)

    def test_intent_recorded_before_mount_and_confirmed_after(self):
        book = owned_book()
        entry = entry_for(book, "host:b1")
        self.assertEqual(entry["status"], "owned")
        self.assertEqual(entry["last_confirmed_commit"], "commit-1")
        self.assertEqual(entry["intent_at"], "1970-01-01T00:16:40Z")
        self.assertEqual(entry["mounted_at"], "1970-01-01T00:16:41Z")
        self.assertEqual(entry["task"], "T-1")
        self.assertEqual(entry["owner"], "owner-a")

    def test_confirmation_refused_when_mount_missing_or_listed_wrong(self):
        book = empty_ledger()
        entry = intent(book)
        for facts, needle in [
            (good_facts(entry, mount_present=False), "mount point"),
            (good_facts(entry, listed=None), "no row"),
            (good_facts(entry, listed={**good_facts(entry)["listed"], "branch": "b2"}), "another branch"),
            (good_facts(entry, listed={**good_facts(entry)["listed"], "project": "s/other"}), "another project"),
            (good_facts(entry, listed={**good_facts(entry)["listed"], "path": "/tmp/other"}), "another path"),
            (good_facts(entry, head=None), "branch head"),
            (good_facts(entry, status="refused:Busy"), "workspace status"),
            (good_facts(entry, status="timeout"), "workspace status"),
        ]:
            verdict = confirm_entry(book, "host:b1", facts, now=1001.0)
            self.assertEqual(verdict["verdict"], UNKNOWN, facts)
            self.assertTrue(any(needle in p for p in verdict["problems"]), verdict)
            self.assertEqual(entry_for(book, "host:b1")["status"], "unknown")
            self.assertTrue(entry_for(book, "host:b1")["kept"])

    def test_cross_check_requires_all_identity_fields(self):
        entry = entry_for(owned_book(), "host:b1")
        broken = dict(entry, task="")
        verdict = cross_check(broken, good_facts(entry))
        self.assertEqual(verdict["verdict"], UNKNOWN)
        self.assertIn("ownership record has no task", verdict["problems"])

    def test_write_decision_refuses_unknown_identity_or_expired_lease(self):
        book = owned_book()
        entry = entry_for(book, "host:b1")
        lease = {"task": "T-1", "expires": "1970-01-01T00:16:45Z"}
        self.assertTrue(write_decision(entry, good_facts(entry, head="commit-1"), lease=lease, now=1000.0)["allowed"])
        self.assertFalse(write_decision(entry, good_facts(entry, head="commit-1"), lease=lease, now=2000.0)["allowed"])
        self.assertIn("lease expired", write_decision(entry, good_facts(entry, head="commit-1"), lease=lease, now=2000.0)["reasons"])
        lost = write_decision(entry, good_facts(entry, head="commit-1", status="refused:Busy"), lease=lease, now=1000.0)
        self.assertFalse(lost["allowed"])
        self.assertEqual(lost["verdict"], UNKNOWN)
        released = write_decision(entry, good_facts(entry, head="commit-1"),
                                  lease={**lease, "released_at": "1970-01-01T00:16:41Z"}, now=1000.0)
        self.assertFalse(released["allowed"])
        self.assertIn("lease was already released", released["reasons"])
        other = write_decision(entry, good_facts(entry, head="commit-1"),
                               lease={**lease, "task": "T-2"}, now=1000.0)
        self.assertIn("lease task differs", other["reasons"][0])
        unowned = dict(entry, status="unknown")
        self.assertFalse(write_decision(unowned, good_facts(entry, head="commit-1"), lease=lease, now=1000.0)["allowed"])

    def test_cleanup_decision_refuses_dirty_unconfirmed_and_other_users(self):
        book = owned_book()
        entry = entry_for(book, "host:b1")
        expired_lease = {"task": "T-1", "expires": "1970-01-01T00:16:45Z"}
        ok = cleanup_decision(entry, good_facts(entry, head="commit-1"), lease=expired_lease, now=1010.0)
        self.assertTrue(ok["allowed"], ok)
        for facts, needle in [
            (good_facts(entry, head="commit-1", status_changes=["/a"]), "uncommitted changes"),
            (good_facts(entry, head="commit-1", status_changes=None), "could not be read"),
            (good_facts(entry, head="commit-2"), "since the last confirmed durable commit"),
            (good_facts(entry, head="commit-1", status="refused:Busy"), "ownership not confirmed"),
            (good_facts(entry, mount_present=False, head="commit-1"), "ownership not confirmed"),
        ]:
            verdict = cleanup_decision(entry, facts, lease=expired_lease, now=1010.0)
            self.assertFalse(verdict["allowed"], facts)
            self.assertTrue(verdict["retained"])
            self.assertTrue(any(needle in r for r in verdict["reasons"]), verdict)
        live = cleanup_decision(entry, good_facts(entry, head="commit-1"),
                                lease={"task": "T-1", "expires": "1970-01-01T00:16:45Z"}, now=1000.0)
        self.assertFalse(live["allowed"])
        self.assertIn("lease has not expired", live["reasons"])
        requested = cleanup_decision(entry, good_facts(entry, head="commit-1"),
                                     lease={"task": "T-1", "expires": "1970-01-01T00:16:45Z"},
                                     now=1000.0, request=True)
        self.assertTrue(requested["allowed"])
        shared = cleanup_decision(entry, good_facts(entry, head="commit-1"), lease=expired_lease,
                                  active_leases=1, now=1010.0)
        self.assertIn("other active leases", shared["reasons"][0])
        wrong = cleanup_decision(entry, good_facts(entry, head="commit-1"),
                                 lease={**expired_lease, "task": "T-2"}, now=1010.0)
        self.assertTrue(any("differs" in r for r in wrong["reasons"]))
        no_durable = dict(entry, last_confirmed_commit=None)
        missing = cleanup_decision(no_durable, good_facts(entry, head="commit-1"), lease=expired_lease, now=1010.0)
        self.assertTrue(any("no confirmed durable commit" in r for r in missing["reasons"]))

    def test_recovery_report_names_everything_not_confirmed(self):
        book = owned_book()
        entry = entry_for(book, "host:b1")
        record_pending(book, "host:b1", ["/tail.txt", "/tail2.txt"])
        report = recovery_report(entry, {"/c1.txt": True, "/lost.txt": False},
                                 {"/tail.txt": "absent", "/tail2.txt": "unknown"})
        self.assertEqual(report["durable_commit"], "commit-1")
        self.assertEqual(report["durable_verified"], ["/c1.txt"])
        self.assertEqual(report["durable_failed"], ["/lost.txt"])
        self.assertEqual(report["pending_recovered"], [])
        self.assertEqual(report["unverified"], ["/tail2.txt"])
        kinds = {(item["path"], item["kind"]) for item in report["unrecoverable"]}
        self.assertEqual(kinds, {("/lost.txt", "durable_commit"),
                                 ("/tail.txt", "uncommitted_write"),
                                 ("/tail2.txt", "uncommitted_write")})
        good = recovery_report(entry, {"/c1.txt": True}, {"/tail.txt": "present"})
        self.assertEqual(good["pending_recovered"], ["/tail.txt"])
        self.assertEqual(good["unrecoverable"], [])
        # No path in the report leaks a directory: only relative names.
        self.assertNotIn("/private/tmp", json.dumps(report))

    def test_durable_commit_must_be_reported_by_backend(self):
        book = owned_book()
        with self.assertRaises(ValueError):
            mark_durable(book, "host:b1", "", now=1003.0)
        with self.assertRaises(KeyError):
            entry_for(book, "host:missing")


if __name__ == "__main__":
    unittest.main()

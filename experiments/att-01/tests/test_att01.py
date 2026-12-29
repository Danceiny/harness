#!/usr/bin/env python3
"""ATT-01 (#155) tests: the read-only human-decision queue.

Public contract (kept from the prototype, unchanged):
  * 20-event replay: duplicates merged, resolved removes, auto_retry never creates a decision,
    urgent (active harm) items never lost and ordered first, authorization scopes stay independent;
  * a `notified` receipt suppresses a reminder only for that exact (task, kind, scope, request, revision);
  * `resolved` at the same revision removes; a newer revision replaces.

Added with the acceptance:
  * persisted state (`harness.att01.state/v1`): a restarted process reloads it, does not re-remind
    what was already notified, and does not lose pending items; replay of the full ordered log
    plus state gives the same queue;
  * newer revision replaces and re-reminds; a `notified` receipt suppresses only that revision;
  * adapter mapping for approval / blocker / verification from fake binary output (pure functions
    and a fake executable), failing open on missing or unreadable output;
  * real-binary read-only proof in a scratch HOME / HARNESS_HOME: HARNESS_HOME is byte-identical
    (paths + sha256 + mtime) before and after the adapter, and the queue shows the pending request
    and the blocked task with owner, deadline, delay_cost, recommendation and evidence; an approved
    request is no longer pending.

Run: python3 experiments/att-01/tests/test_att01.py
Prints `ok - <name>` lines and a final `att01 tests: N/N passed` summary.
Standard library Python only (3.9-compatible); no network, no model calls, never the real home.
"""
from __future__ import annotations

import hashlib
import json
import os
import shutil
import stat
import subprocess
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
REPO = os.path.dirname(os.path.dirname(ROOT))
if ROOT not in sys.path:
    sys.path.insert(0, ROOT)

import decisions  # noqa: E402
import sources  # noqa: E402


def binary():
    candidate = os.environ.get("HARNESS_BIN") or os.path.join(REPO, "target", "debug", "harness")
    if not candidate or not os.path.isfile(candidate) or not os.access(candidate, os.X_OK):
        return None
    return candidate


def base_event(**over):
    event = {
        "task": "release",
        "kind": "approval",
        "scope": "api",
        "request": "R1",
        "revision": 1,
        "action": "needs_human",
        "active_harm": False,
        "deadline": 20,
        "reversible": False,
        "owner": "release lead",
        "delay_cost": "release slips",
        "recommendation": "review deployment",
        "evidence": "E1",
    }
    event.update(over)
    return event


def twenty_events():
    """20 ordered events, identical in substance to the prototype's `replay()`: 15 real events
    (duplicates, notification receipts, resolve, newer revision, urgent items, independent
    scopes) and 5 auto_retry events."""
    base = base_event()
    web = base_event(scope="web", evidence="E2")
    incident = base_event(task="booking", kind="verification", request="V1", active_harm=True,
                          deadline=30, delay_cost="incorrect quotes",
                          recommendation="check running API revision", evidence="E3")
    blocked = base_event(task="test", kind="blocker", request="B1", deadline=10)
    return [
        base,                                                    # 1 needs_human rev1 (api)
        web,                                                     # 2 needs_human rev1 (web)
        dict(base),                                              # 3 duplicate
        dict(base, action="notified"),                           # 4 receipt for api rev1
        dict(web),                                               # 5 duplicate web
        incident,                                                # 6 urgent: active harm
        dict(incident),                                          # 7 duplicate urgent
        blocked,                                                 # 8 blocker
        dict(blocked, action="resolved"),                        # 9 resolved at same revision
        dict(web, action="notified"),                            # 10 receipt for web rev1
        dict(web, revision=2),                                   # 11 newer revision replaces
        dict(web, action="resolved"),                            # 12 stale resolved (rev1) keeps rev2
        dict(web, action="notified"),                            # 13 late receipt for rev1
        base_event(request="R2", reversible=True),               # 14 independent request, same scope
        base_event(request="R3", deadline=5),                    # 15 earliest deadline, same scope
    ] + [base_event(request="retry-%d" % i, action="auto_retry") for i in range(5)]  # 16-20


def run_cli(args, stdin=None, env=None):
    command = [sys.executable, "-B", os.path.join(ROOT, "decisions.py")] + list(args)
    merged = dict(os.environ)
    merged.pop("HARNESS_BIN", None)
    if env:
        merged.update(env)
    return subprocess.run(command, input=stdin, capture_output=True, text=True, env=merged)


def snapshot_tree(root):
    """Relative path -> (sha256, size, mtime_ns) for every file under `root`."""
    out = {}
    for base, dirs, files in os.walk(root):
        dirs.sort()
        for name in sorted(files):
            path = os.path.join(base, name)
            with open(path, "rb") as handle:
                data = handle.read()
            info = os.stat(path)
            out[os.path.relpath(path, root)] = (
                hashlib.sha256(data).hexdigest(),
                len(data),
                info.st_mtime_ns,
            )
    return out


# --- the pure contract -----------------------------------------------------------------------

class ReplayContractTest(unittest.TestCase):
    def test_twenty_event_replay_merges_duplicates_keeps_urgent_and_scopes_independent(self):
        events = twenty_events()
        self.assertEqual(len(events), 20)
        rows = decisions.snapshot(events)
        self.assertEqual([row["request"] for row in rows], ["V1", "R3", "R1", "R1", "R2"])
        self.assertEqual(rows[0]["task"], "booking")
        self.assertTrue(rows[0]["active_harm"])
        self.assertEqual([(row["scope"], row["reminder_due"]) for row in rows[2:4]],
                         [("api", False), ("web", True)])
        # R3 has an earlier deadline than R1's rev1/rev2 on the same scope: the api scope did not merge.
        self.assertEqual(rows[1]["request"], "R3")
        self.assertEqual(rows[1]["reminder_due"], True)
        # R2 is reversible; R1/R3 are not, so R1 and R3 order before R2 at the same deadline class.
        self.assertEqual(rows[4]["reversible"], True)
        # auto_retry never creates a decision and no retry-* request appears.
        self.assertFalse(any(row["request"].startswith("retry-") for row in rows))

    def test_state_apply_matches_snapshot_on_the_twenty_events(self):
        events = twenty_events()
        state = decisions.apply_events(decisions.empty_state(), events)
        rows = decisions.queue_rows(state)
        self.assertEqual(state["applied"], 20)
        self.assertEqual(
            [(r["request"], r["scope"], r["revision"], r["reminder_due"]) for r in rows],
            [(r["request"], r["scope"], r["revision"], r["reminder_due"])
             for r in decisions.snapshot(events)],
        )
        # Applying the same ordered log again to the same state gives the same queue.
        state = decisions.apply_events(state, events)
        again = decisions.queue_rows(state)
        self.assertEqual(rows, again)

    def test_resolved_at_disappears_and_a_newer_revision_reminds_again(self):
        state = decisions.empty_state()
        first = base_event(request="R9")
        decisions.apply_events(state, [first, dict(first, action="notified")])
        self.assertFalse(decisions.queue_rows(state)[0]["reminder_due"])
        decisions.apply_events(state, [dict(first, action="resolved")])
        self.assertEqual(decisions.queue_rows(state), [])
        # Reappearing at the same revision: the receipt for that revision still suppresses it.
        decisions.apply_events(state, [first])
        rows = decisions.queue_rows(state)
        self.assertEqual(len(rows), 1)
        self.assertEqual(rows[0]["reminder_due"], False)
        # A newer revision of the same item replaces it and reminds again.
        decisions.apply_events(state, [dict(first, revision=2, deadline=5)])
        rows = decisions.queue_rows(state)
        self.assertEqual((rows[0]["revision"], rows[0]["deadline"], rows[0]["reminder_due"]), (2, 5, True))

    def test_newer_revision_replaces_and_reminds_again(self):
        state = decisions.empty_state()
        rev1 = base_event(request="R5", revision=1, deadline=30)
        rev2 = base_event(request="R5", revision=2, deadline=10, recommendation="escalate now")
        decisions.apply_events(state, [rev1, dict(rev1, action="notified")])
        rows = decisions.queue_rows(state)
        self.assertEqual((rows[0]["revision"], rows[0]["reminder_due"]), (1, False))
        decisions.apply_events(state, [rev2])
        rows = decisions.queue_rows(state)
        self.assertEqual((rows[0]["revision"], rows[0]["deadline"], rows[0]["reminder_due"]), (2, 10, True))
        # A stale resolved for revision 1 does not remove revision 2.
        decisions.apply_events(state, [dict(rev1, action="resolved")])
        self.assertEqual(decisions.queue_rows(state)[0]["revision"], 2)
        # An old revision arriving after the newer one is ignored.
        decisions.apply_events(state, [dict(rev1, deadline=99)])
        self.assertEqual(decisions.queue_rows(state)[0]["deadline"], 10)

    def test_notified_suppresses_only_that_exact_revision(self):
        events = [
            base_event(request="R1", revision=1),
            base_event(request="R1", revision=1, action="notified"),
            base_event(request="R1", revision=2),
            base_event(request="R1", revision=1, scope="web"),
            base_event(request="R1", revision=1, kind="blocker"),
        ]
        rows = decisions.snapshot(events)
        self.assertEqual(len(rows), 3)
        by_key = {(row["kind"], row["scope"]): row for row in rows}
        self.assertEqual(by_key[("approval", "api")]["revision"], 2)
        self.assertTrue(by_key[("approval", "api")]["reminder_due"])
        self.assertEqual(by_key[("approval", "web")]["revision"], 1)
        self.assertTrue(by_key[("approval", "web")]["reminder_due"])
        # A different kind on the same (task, scope, request, revision) is its own item;
        # the receipt was only for kind=approval, scope=api, revision=1.
        self.assertTrue(by_key[("blocker", "api")]["reminder_due"])
        # And the receipt for (approval, api, 1) does suppress that exact item when present alone.
        only_notified = decisions.snapshot([base_event(request="R1", revision=1),
                                            base_event(request="R1", revision=1, action="notified")])
        self.assertEqual(len(only_notified), 1)
        self.assertFalse(only_notified[0]["reminder_due"])

    def test_unknown_action_is_refused(self):
        with self.assertRaises(ValueError):
            decisions.snapshot([base_event(action="send_notification")])
        with self.assertRaises(ValueError):
            decisions.apply_events(decisions.empty_state(), [base_event(action="send_notification")])


# --- persisted state and restart ---------------------------------------------------------------

class PersistedRestartTest(unittest.TestCase):
    def setUp(self):
        self.scratch = tempfile.mkdtemp(prefix="att01-state-")
        self.state_path = os.path.join(self.scratch, "att-01-state", "state.json")

    def tearDown(self):
        shutil.rmtree(self.scratch, ignore_errors=True)

    def test_ingest_persists_and_a_new_process_show_keeps_pending_and_notified(self):
        events = twenty_events()
        first = run_cli(["ingest", "--state", self.state_path], stdin=json.dumps(events))
        self.assertEqual(first.returncode, 0, first.stderr)
        rows = json.loads(first.stdout)
        self.assertEqual([row["request"] for row in rows], ["V1", "R3", "R1", "R1", "R2"])
        self.assertTrue(os.path.isfile(self.state_path))
        with open(self.state_path, "r", encoding="utf-8") as handle:
            state = json.load(handle)
        self.assertEqual(state["schema"], "harness.att01.state/v1")
        self.assertEqual(state["applied"], 20)

        # A separate interpreter reads the state file: pending items survive the restart.
        shown = run_cli(["show", "--state", self.state_path, "--json"])
        self.assertEqual(shown.returncode, 0, shown.stderr)
        again = json.loads(shown.stdout)
        self.assertEqual(again, rows)

        # Mark every reminder as sent in a new process, then restart again: nothing is re-reminded.
        receipts = [
            {key: row[key] for key in ("task", "kind", "scope", "request", "revision")}
            for row in rows
        ]
        for receipt in receipts:
            receipt["action"] = "notified"
        second = run_cli(["ingest", "--state", self.state_path], stdin=json.dumps(receipts))
        self.assertEqual(second.returncode, 0, second.stderr)
        self.assertFalse(any(row["reminder_due"] for row in json.loads(second.stdout)))

        restarted = run_cli(["show", "--state", self.state_path, "--json"])
        self.assertEqual(restarted.returncode, 0, restarted.stderr)
        rows_after = json.loads(restarted.stdout)
        self.assertEqual(len(rows_after), 5)
        self.assertFalse(any(row["reminder_due"] for row in rows_after))

        # Replaying the full ordered log on top of the state in yet another process stays the same.
        replayed = run_cli(["replay", "--state", self.state_path], stdin=json.dumps(events))
        self.assertEqual(replayed.returncode, 0, replayed.stderr)
        self.assertEqual(json.loads(replayed.stdout), rows_after)

        # A new revision in a new process re-reminds; the old revision was notified.
        bumped = base_event(task="booking", kind="verification", scope="api", request="V1",
                            revision=2, active_harm=True, deadline=25)
        third = run_cli(["ingest", "--state", self.state_path], stdin=json.dumps([bumped]))
        self.assertEqual(third.returncode, 0, third.stderr)
        rows3 = json.loads(third.stdout)
        self.assertEqual(rows3[0]["revision"], 2)
        self.assertTrue(rows3[0]["reminder_due"])
        self.assertEqual(len(rows3), 5)

    def test_old_stdin_pipe_still_prints_the_snapshot(self):
        events = twenty_events()
        piped = subprocess.run(
            [sys.executable, "-B", os.path.join(ROOT, "decisions.py")],
            input=json.dumps(events), capture_output=True, text=True,
        )
        self.assertEqual(piped.returncode, 0, piped.stderr)
        self.assertEqual(json.loads(piped.stdout), decisions.snapshot(events))

    def test_state_file_is_validated_and_a_bad_one_is_refused(self):
        os.makedirs(os.path.dirname(self.state_path), exist_ok=True)
        with open(self.state_path, "w", encoding="utf-8") as handle:
            json.dump({"schema": "other/v9", "pending": [], "notified": []}, handle)
        shown = run_cli(["show", "--state", self.state_path, "--json"])
        self.assertNotEqual(shown.returncode, 0)
        self.assertIn("unknown state schema", shown.stderr)

        with open(self.state_path, "w", encoding="utf-8") as handle:
            handle.write("{not json")
        shown = run_cli(["show", "--state", self.state_path, "--json"])
        self.assertNotEqual(shown.returncode, 0)
        self.assertIn("error:", shown.stderr)

    def test_adapter_fingerprints_bump_revision_only_when_facts_change(self):
        state = decisions.empty_state()
        first = base_event(request="R-20261223-aaaaaa", revision=1, fingerprint="fp-1")
        decisions.apply_events(state, [first])
        decisions.apply_events(state, [dict(first, action="notified")])
        rows = decisions.queue_rows(state)
        self.assertEqual((rows[0]["revision"], rows[0]["reminder_due"]), (1, False))

        # Same fingerprint polled again: no change, still not due.
        decisions.apply_events(state, [dict(first)])
        rows = decisions.queue_rows(state)
        self.assertEqual((len(rows), rows[0]["revision"], rows[0]["reminder_due"]), (1, 1, False))

        # Changed facts: revision becomes 2 and reminds again.
        changed = dict(first, fingerprint="fp-2", recommendation="approve or deny now")
        decisions.apply_events(state, [changed])
        rows = decisions.queue_rows(state)
        self.assertEqual((rows[0]["revision"], rows[0]["reminder_due"]), (2, True))
        self.assertEqual(rows[0]["recommendation"], "approve or deny now")

        # Notified at revision 2, then resolved, then seen again: the next revision is 3 and reminds.
        decisions.apply_events(state, [dict(changed, revision=2, action="notified")])
        decisions.apply_events(state, [dict(changed, revision=2, action="resolved")])
        self.assertEqual(decisions.queue_rows(state), [])
        decisions.apply_events(state, [dict(first)])
        rows = decisions.queue_rows(state)
        self.assertEqual((rows[0]["revision"], rows[0]["reminder_due"]), (3, True))


# --- adapter mapping (pure functions and a fake binary) -----------------------------------------

AUTH_LIST_TEXT = (
    "push the corrected quote (R-20261223-aaaaaa) [pending] publish/api#1111111111\n"
    "publish the new page (R-20261223-bbbbbb) [pending] publish/web#2222222222\n"
    "already answered (R-20261223-cccccc) [approved] publish/api#3333333333\n"
)
AUTH_SHOW_TEXT = (
    "push the corrected quote (R-20261223-aaaaaa) [pending] publish/api#1111111111\n"
    "Project: att01-demo  task: Fix the broken quote (T-att01-demo-20261223-fix-quote)\n"
    "Why it asks: irreversible publish\n"
    "Command: make publish\n"
    "Asked: 2026-12-23T12:00:00Z  (declared)\n"
)
TASKS_DOC = [
    {
        "id": "T-att01-demo-20261223-fix-quote",
        "title": "Fix broken quote",
        "state": "blocked",
        "severity": None,
        "deadline": "2026-12-23T14:00:00Z",
        "root": "/tmp/att01-demo",
        "blocked": {
            "reason": "quote version below minimum",
            "need": "human to choose the quote",
            "recommend": "reply with current quote",
            "tried": ["checked the cache"],
            "why_human": "only a human may rotate the key",
            "since": "2026-12-23T12:05:00Z",
        },
        "dod": [],
        "history": [],
    },
    {
        "id": "T-att01-demo-20261223-outage",
        "title": "Wrong quotes already shown",
        "state": "blocked",
        "severity": "incident",
        "severity_evidence": "customers see wrong quotes",
        "deadline": "2026-12-23T16:00:00Z",
        "root": "/tmp/att01-demo",
        "blocked": {
            "reason": "the old quote is already happening in production",
            "need": "human to rotate the API key",
            "recommend": "rotate now",
            "tried": ["rolled back"],
            "why_human": "credentials are human-only",
            "since": "2026-12-23T12:01:00Z",
        },
        "dod": [],
        "history": [],
    },
    {
        "id": "T-att01-demo-20261223-paused",
        "title": "Paused work",
        "state": "paused",
        "deadline": None,
        "root": "/tmp/att01-demo",
        "blocked": None,
        "history": [{"at": "2026-12-23T12:10:00Z", "by": "x", "what": "active -> paused: waiting for the budget owner"}],
    },
    {
        "id": "T-att01-demo-20261223-stalled",
        "title": "Stalled work",
        "state": "stalled",
        "deadline": "2026-12-23T18:00:00Z",
        "root": "/tmp/att01-demo",
        "blocked": None,
        "history": [{"at": "2026-12-23T12:20:00Z", "by": "x", "what": "active -> stalled: no progress for a day"}],
    },
    {
        "id": "T-att01-demo-20261223-active",
        "title": "Active work",
        "state": "active",
        "deadline": "2026-12-23T19:00:00Z",
        "root": "/tmp/att01-demo",
        "blocked": None,
        "history": [],
    },
    {
        "id": "T-att01-demo-20261223-done",
        "title": "Done work",
        "state": "done",
        "deadline": "2026-12-23T19:00:00Z",
        "root": "/tmp/att01-demo",
        "blocked": None,
        "history": [],
    },
    {
        "id": "T-other-20261223-elsewhere",
        "title": "Another project's blocked task",
        "state": "blocked",
        "deadline": "2026-12-23T13:00:00Z",
        "root": "/tmp/some-other-project",
        "blocked": {"reason": "x", "need": "y", "recommend": "z", "since": "2026-12-23T12:00:00Z"},
        "history": [],
    },
]
DOD_DOC = {
    "task": "T-att01-demo-20261223-fix-quote",
    "done": False,
    "results": [
        {"id": "acceptance", "text": "The task states its own acceptance", "source": "generic",
         "status": "pass", "detail": "", "evidence": ""},
        {"id": "approvals", "text": "No authorization request for this task is still pending",
         "source": "generic", "status": "fail",
         "detail": "waiting for the human: R-20261223-aaaaaa", "evidence": ""},
        {"id": "handoff", "text": "The handoff is current and portable", "source": "generic",
         "status": "fail", "detail": "nothing recorded since creation", "evidence": ""},
        {"id": "verify", "text": "The project's verification passes on this tree", "source": "generic",
         "status": "fail", "detail": "not run on this tree yet", "evidence": ""},
        {"id": "D1", "text": "the quote matches the latest version", "source": "task",
         "status": "fail", "detail": "no check command: harness dod attest D1", "evidence": ""},
        {"id": "D2", "text": "already proven", "source": "task", "status": "pass",
         "detail": "", "evidence": "E1"},
    ],
}


class AdapterMappingTest(unittest.TestCase):
    def map(self, **over):
        params = dict(
            tasks=TASKS_DOC,
            project_root="/tmp/att01-demo",
            auth_list_text=AUTH_LIST_TEXT,
            auth_shows={"R-20261223-aaaaaa": {"exit": 3, "out": AUTH_SHOW_TEXT}},
            dod_docs={"T-att01-demo-20261223-fix-quote": DOD_DOC},
            evidence_lists={"T-att01-demo-20261223-fix-quote":
                            "E-20261223-abcdef 2026-12-23T12:00:00Z exit=0 0.1s @abc123 verify — make test\n"},
            problems=[],
        )
        params.update(over)
        return sources.map_task_events(**params)

    def by_key(self, events):
        return {(e["kind"], e["task"], e["scope"], e["request"]): e for e in events}

    def test_snapshot_preserves_the_task_id_and_full_request(self):
        row = dict(id="R-20261223-abcdef", state="pending", scenario="publish", scope="api",
                   task="T-task", what="please publish " + "a" * 120, created="2026-12-23T12:00:00Z")
        parsed = sources.parse_auth_list(json.dumps({"requests": [row]}))
        event = sources.approval_event(parsed[0], {"task": "a changed display label"})
        self.assertEqual(event["task"], "T-task")
        self.assertIn(row["what"], event["evidence"])
        with self.assertRaises(ValueError):
            sources.parse_auth_list('{"requests":[{}]}')

    def test_auth_list_parses_pending_requests_with_independent_scopes(self):
        parsed = sources.parse_auth_list(AUTH_LIST_TEXT)
        self.assertEqual([(p["id"], p["state"], p["scenario"], p["scope"]) for p in parsed],
                         [("R-20261223-aaaaaa", "pending", "publish", "api#1111111111"),
                          ("R-20261223-bbbbbb", "pending", "publish", "web#2222222222"),
                          ("R-20261223-cccccc", "approved", "publish", "api#3333333333")])
        self.assertEqual(sources.parse_auth_list("No pending requests.\n"), [])
        with self.assertRaises(ValueError):
            sources.parse_auth_list("something unexpected happened\n")

    def test_pending_requests_map_to_independent_approvals(self):
        shows = {
            "R-20261223-aaaaaa": {"exit": 3, "out": AUTH_SHOW_TEXT},
            "R-20261223-bbbbbb": {"exit": 3, "out": "publish the new page (R-20261223-bbbbbb) [pending] publish/web#2222222222\nProject: att01-demo  task: \nAsked: 2026-12-23T12:02:00Z  (declared)\n"},
        }
        events = self.map(auth_shows=shows, problems=[], dod_docs={}, tasks=TASKS_DOC)
        approvals = [e for e in events if e["kind"] == "approval"]
        self.assertEqual(len(approvals), 2)
        self.assertEqual({e["scope"] for e in approvals},
                         {"publish/api#1111111111", "publish/web#2222222222"})
        self.assertEqual({e["request"] for e in approvals},
                         {"R-20261223-aaaaaa", "R-20261223-bbbbbb"})
        first = [e for e in approvals if e["request"] == "R-20261223-aaaaaa"][0]
        self.assertEqual(first["owner"], "human")
        self.assertEqual(first["deadline"], "2026-12-23T14:00:00Z")
        self.assertIn("push the corrected quote", first["delay_cost"])
        self.assertIn("2026-12-23T12:00:00Z", first["delay_cost"])
        self.assertIn("approve or deny R-20261223-aaaaaa", first["recommendation"])
        self.assertIn("R-20261223-aaaaaa", first["evidence"])
        self.assertIn("push the corrected quote", first["evidence"])
        self.assertFalse(first["active_harm"])

    def test_an_answered_request_is_not_pending(self):
        # auth show exits 0 (approved) or 4 (denied/gone): the approval is not mapped.
        shows = {
            "R-20261223-aaaaaa": {"exit": 0, "out": "push the corrected quote (R-20261223-aaaaaa) [approved] publish/api#1111111111\n"},
            "R-20261223-bbbbbb": {"exit": 4, "out": "publish the new page (R-20261223-bbbbbb) [denied] publish/web#2222222222\n"},
        }
        events = self.map(auth_shows=shows, dod_docs={}, tasks=[])
        self.assertEqual([e for e in events if e["kind"] == "approval"], [])

    def test_blocked_paused_stalled_tasks_map_to_blockers_and_active_done_stay_quiet(self):
        events = self.map(dod_docs={}, auth_list_text="")
        keys = self.by_key(events)
        self.assertNotIn(("blocker", "T-att01-demo-20261223-active", "active", "T-att01-demo-20261223-active"), keys)
        self.assertFalse(any("20261223-active" in e["task"] or "20261223-done" in e["task"] for e in events))
        self.assertFalse(any("elsewhere" in e["task"] for e in events), "another project's task is not in this queue")

        blocked = keys[("blocker", "T-att01-demo-20261223-fix-quote", "blocked", "T-att01-demo-20261223-fix-quote")]
        self.assertEqual(blocked["owner"], "human")
        self.assertEqual(blocked["deadline"], "2026-12-23T14:00:00Z")
        self.assertIn("quote version below minimum", blocked["delay_cost"])
        self.assertIn("human to choose the quote", blocked["delay_cost"])
        self.assertEqual(blocked["recommendation"], "reply with current quote")
        self.assertIn("T-att01-demo-20261223-fix-quote", blocked["evidence"])
        self.assertIn("checked the cache", blocked["evidence"])
        self.assertIn("only a human may rotate the key", blocked["evidence"])
        self.assertFalse(blocked["active_harm"])

        outage = keys[("blocker", "T-att01-demo-20261223-outage", "blocked", "T-att01-demo-20261223-outage")]
        self.assertTrue(outage["active_harm"], "severity incident says the harm is already happening")

        paused = keys[("blocker", "T-att01-demo-20261223-paused", "paused", "T-att01-demo-20261223-paused")]
        self.assertIsNone(paused["deadline"])
        self.assertIn("waiting for the budget owner", paused["delay_cost"])
        self.assertEqual(paused["evidence"], "T-att01-demo-20261223-paused")

        stalled = keys[("blocker", "T-att01-demo-20261223-stalled", "stalled", "T-att01-demo-20261223-stalled")]
        self.assertEqual(stalled["deadline"], "2026-12-23T18:00:00Z")
        self.assertIn("no progress for a day", stalled["delay_cost"])

    def test_blocked_reason_saying_already_happening_is_active_harm(self):
        task = {
            "id": "T-1", "title": "x", "state": "blocked", "deadline": None, "root": "/tmp/att01-demo",
            "blocked": {"reason": "the harm is already happening to customers", "need": "n",
                        "recommend": "r", "since": "2026-12-23T12:00:00Z"},
            "history": [],
        }
        self.assertTrue(sources.is_active_harm(task))
        task["blocked"]["reason"] = "a gate is failing"
        self.assertFalse(sources.is_active_harm(task))
        self.assertFalse(sources.is_active_harm({"severity": "hygiene", "state": "blocked"}))

    def test_failing_dod_items_map_to_verifications_and_pass_or_duplicate_ones_do_not(self):
        events = self.map(auth_list_text="")
        keys = self.by_key(events)
        verifications = sorted(k for k in keys if k[0] == "verification")
        self.assertEqual([k[2] for k in verifications], ["D1", "handoff", "verify"])
        self.assertNotIn("approvals", [k[2] for k in verifications],
                         "the approvals item duplicates the pending authorization requests")
        self.assertNotIn("acceptance", [k[2] for k in verifications], "passing items are not decisions")
        d1 = keys[("verification", "T-att01-demo-20261223-fix-quote", "D1",
                   "T-att01-demo-20261223-fix-quote:D1")]
        self.assertEqual(d1["recommendation"], "no check command: harness dod attest D1")
        self.assertEqual(d1["deadline"], "2026-12-23T14:00:00Z")
        self.assertIn("the quote matches the latest version", d1["delay_cost"])
        self.assertIn("T-att01-demo-20261223-fix-quote DoD D1", d1["evidence"])
        self.assertIn("E-20261223-abcdef", d1["evidence"])
        self.assertTrue(d1["reversible"])
        handoff = keys[("verification", "T-att01-demo-20261223-fix-quote", "handoff",
                        "T-att01-demo-20261223-fix-quote:handoff")]
        self.assertIn("nothing recorded since creation", handoff["recommendation"])

    def test_missing_dod_doc_means_no_verification_items(self):
        events = self.map(auth_list_text="", dod_docs={})
        self.assertEqual([e for e in events if e["kind"] == "verification"], [])

    def test_problems_are_reported_without_inventing_items(self):
        events = self.map(auth_list_text="garbage line\n", tasks=None, dod_docs={}, problems=["auth list unreadable: x"])
        self.assertEqual(events, [])


class FakeBinaryTest(unittest.TestCase):
    """The adapter run end to end against a fake executable, so the runner, the fail-open rule
    and the read-only command allow-list are covered without building the real binary."""

    def setUp(self):
        self.scratch = tempfile.mkdtemp(prefix="att01-fake-")
        self.hh = os.path.join(self.scratch, "hh")
        self.proj = os.path.join(self.scratch, "proj")
        self.home = os.path.join(self.scratch, "home")
        os.makedirs(self.hh)
        os.makedirs(self.proj)
        os.makedirs(self.home)

    def tearDown(self):
        shutil.rmtree(self.scratch, ignore_errors=True)

    def fake_binary(self, body):
        path = os.path.join(self.scratch, "fake-harness")
        with open(path, "w", encoding="utf-8") as handle:
            handle.write("#!/bin/sh\n" + body)
        os.chmod(path, os.stat(path).st_mode | stat.S_IXUSR)
        return path

    def test_read_harness_events_maps_fake_outputs_and_calls_only_read_only_commands(self):
        log = os.path.join(self.scratch, "calls.log")
        fixture = os.path.join(self.scratch, "fixture.json")
        tasks = []
        for task in TASKS_DOC:
            copy = dict(task)
            if copy["root"] == "/tmp/att01-demo":
                copy["root"] = os.path.realpath(self.proj)
            tasks.append(copy)
        with open(fixture, "w", encoding="utf-8") as handle:
            json.dump({"tasks": tasks, "dod": DOD_DOC}, handle)
        script = r"""
echo "$@" >> "%s"
case "$1 $2" in
  "auth list") printf 'push the corrected quote (R-20261223-aaaaaa) [pending] publish/api#1111111111\n' ;;
  "auth show") printf 'push the corrected quote (R-20261223-aaaaaa) [pending] publish/api#1111111111\nProject: att01-demo  task: Fix the broken quote (T-att01-demo-20261223-fix-quote)\nAsked: 2026-12-23T12:00:00Z  (declared)\n'; exit 3 ;;
  "task list") python3 -c 'import json,sys; print(json.dumps(json.load(open(sys.argv[1]))["tasks"]))' "%s" ;;
  "dod check") python3 -c 'import json,sys; print(json.dumps(json.load(open(sys.argv[1]))["dod"]))' "%s"; exit 2 ;;
  "evidence list") printf 'E-20261223-abcdef 2026-12-23T12:00:00Z exit=0 0.1s @abc verify — make test\n' ;;
  *) echo "unexpected $@" >&2; exit 1 ;;
esac
""" % (log, fixture, fixture)
        fake = self.fake_binary(script)
        os.makedirs(os.path.join(self.proj, ".harness"))
        with open(os.path.join(self.proj, ".harness", "project.toml"), "w", encoding="utf-8") as h:
            h.write('[project]\nid = "att01-demo"\n')
        before = snapshot_tree(self.scratch + "/hh")
        result = sources.read_harness_events(fake, self.proj, self.hh, "2026-12-23T12:30:00Z", home=self.home)
        self.assertEqual(result["problems"], [])
        self.assertEqual(before, snapshot_tree(self.hh), "the fake binary must not touch HARNESS_HOME either")
        kinds = sorted(e["kind"] for e in result["events"])
        self.assertIn("approval", kinds)
        self.assertIn("blocker", kinds)
        self.assertIn("verification", kinds)
        self.assertTrue(result["streams"]["auth"])
        self.assertTrue(result["streams"]["tasks"])
        self.assertIn("T-att01-demo-20261223-fix-quote", result["streams"]["dod"])
        with open(log, "r", encoding="utf-8") as handle:
            calls = [line.strip() for line in handle if line.strip()]
        self.assertIn("auth list --json", calls)
        self.assertTrue(any(call.startswith("evidence list ") and call.endswith("--json") for call in calls))
        allowed = ("auth list --json", "auth show ", "task list --json", "dod check --json --no-run -t ",
                   "evidence list -t ")
        for call in calls:
            self.assertTrue(call.startswith(allowed), "adapter called a non-read-only command: %s" % call)
        for forbidden in ("task new", "task edit", "task block", "auth approve", "auth deny",
                          "inbox triage", "dod check -t", "dod check --json -t"):
            self.assertFalse(any(call == forbidden or call.startswith(forbidden + " ") for call in calls),
                             "adapter called %s" % forbidden)
        # No subcommand was called without --no-run where a run could execute a command.
        for call in calls:
            if call.startswith("dod check"):
                self.assertIn("--no-run", call)

    def test_unreadable_task_list_fails_open_with_a_reason(self):
        fake = self.fake_binary(r"""
case "$1 $2" in
  "auth list") echo "No pending requests." ;;
  "task list") echo "not json at all"; exit 0 ;;
  *) echo "unexpected $@" >&2; exit 1 ;;
esac
""")
        result = sources.read_harness_events(fake, self.proj, self.hh, "2026-12-23T12:30:00Z", home=self.home)
        self.assertEqual(result["events"], [])
        self.assertTrue(any("task list --json unreadable" in p for p in result["problems"]), result["problems"])

    def test_a_missing_binary_or_home_is_reported_not_invented(self):
        result = sources.read_harness_events(os.path.join(self.scratch, "nope"), self.proj, self.hh,
                                             "2026-12-23T12:30:00Z", home=self.home)
        self.assertEqual(result["events"], [])
        self.assertTrue(any("not found" in p for p in result["problems"]))
        result = sources.read_harness_events(self.fake_binary("exit 0\n"), self.proj,
                                             os.path.join(self.scratch, "missing-home"),
                                             "2026-12-23T12:30:00Z", home=self.home)
        self.assertEqual(result["events"], [])
        self.assertTrue(any("HARNESS_HOME" in p for p in result["problems"]))

    def test_reconcile_resolves_only_when_its_stream_was_read(self):
        state = decisions.empty_state()
        events = self.map_events_from_fake()
        decisions.apply_events(state, events)
        self.assertEqual(len(decisions.queue_rows(state)), 1)
        # auth stream read, request gone: the approval is resolved.
        resolved = decisions.reconcile_harness(state, [], {"auth": True, "tasks": False, "dod": []})
        self.assertEqual([(r["kind"], r["request"]) for r in resolved], [("approval", "R-20261223-aaaaaa")])
        decisions.apply_events(state, resolved)
        self.assertEqual(decisions.queue_rows(state), [])
        # auth stream unread: nothing is resolved.
        state2 = decisions.empty_state()
        decisions.apply_events(state2, events)
        self.assertEqual(decisions.reconcile_harness(state2, [], {"auth": False, "tasks": True, "dod": []}), [])

    def map_events_from_fake(self):
        return sources.map_task_events(
            tasks=[],
            project_root=self.proj,
            auth_list_text="push the corrected quote (R-20261223-aaaaaa) [pending] publish/api#1111111111\n",
            auth_shows={"R-20261223-aaaaaa": {"exit": 3, "out": AUTH_SHOW_TEXT}},
            dod_docs={},
            evidence_lists={},
            problems=[],
        )


# --- real binary: read-only proof -------------------------------------------------------------

class RealBinaryReadOnlyTest(unittest.TestCase):
    """Runs the real harness binary in a scratch HOME and HARNESS_HOME (never ~/.harness)."""

    def setUp(self):
        self.binary = binary()
        if not self.binary:
            self.skipTest("harness binary not built; set HARNESS_BIN or build target/debug/harness")
        self.scratch = tempfile.mkdtemp(prefix="att01-real-")
        self.home = os.path.join(self.scratch, "user-home")
        self.hh = os.path.join(self.scratch, "harness-home")
        self.proj = os.path.join(self.scratch, "proj")
        for path in (self.home, self.hh, self.proj):
            os.makedirs(path)
        self.now = "2026-12-23T16:10:00Z"
        self.state_path = os.path.join(self.scratch, "att01-state", "state.json")

    def tearDown(self):
        if hasattr(self, "scratch"):
            shutil.rmtree(self.scratch, ignore_errors=True)

    def run_harness(self, args, now=None, extra_env=None, cwd=None):
        env = {
            "PATH": "/usr/bin:/bin",
            "HOME": self.home,
            "HARNESS_HOME": self.hh,
            "LANG": "en_US.UTF-8",
            "TZ": "UTC",
            "GIT_CONFIG_NOSYSTEM": "1",
            "GIT_CONFIG_GLOBAL": os.devnull,
            "HARNESS_NOW": now or self.now,
        }
        if extra_env:
            env.update(extra_env)
        return subprocess.run([self.binary] + list(args), cwd=cwd or self.proj, env=env,
                              stdin=subprocess.DEVNULL, capture_output=True, text=True)

    def setup_world(self, now=None):
        now = now or self.now
        proc = self.run_harness(["setup", "--name", "ATT Tester", "--role", "engineer"], now=now)
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        proc = self.run_harness(["init", "--id", "att01-demo", "--verify", "true"], now=now)
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        proc = self.run_harness(["task", "new", "Fix the broken quote version", "--due", "2h",
                                 "--dod", "the quote matches the latest version"], now=now)
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        tasks = json.loads(self.run_harness(["task", "list", "--json"], now=now).stdout)
        self.assertEqual(len(tasks), 1)
        task = tasks[0]["id"]
        # A blocked task names the step whoever takes it up starts with (A5).
        proc = self.run_harness(["checkpoint", "-t", task, "-m", "quote version checked",
                                 "--next", "send the current quote once the human decides"], now=now)
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        proc = self.run_harness(["task", "block", "-t", task,
                                 "--reason", "the quote version is below the minimum supported",
                                 "--need", "a human to decide whether to keep the old quote",
                                 "--recommend", "reply with the current quote and ask for a fresh approval"],
                                now=now)
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        proc = self.run_harness(["auth", "request", "publish",
                                 "--what", "push the corrected quote to the customer API",
                                 "--scope", "api", "-t", task], now=now)
        self.assertEqual(proc.returncode, 3, proc.stdout + proc.stderr)
        requests = sources.parse_auth_list(self.run_harness(["auth", "list", "--json"], now=now).stdout)
        self.assertEqual(len(requests), 1)
        # A red line reaches the human only once its plan is filed.
        self.assertEqual(requests[0]["state"], "needs-plan")
        proc = self.run_harness(["auth", "plan", requests[0]["id"], "--impact", "Customers see the new quote",
                                 "--rollback", "Push the old quote back"], now=now)
        self.assertEqual(proc.returncode, 3, proc.stdout + proc.stderr)
        return task, requests[0]["id"]

    def test_real_harness_read_only_adapter_queue_and_restart(self):
        task, request_id = self.setup_world()
        before_home = snapshot_tree(self.hh)
        before_project = snapshot_tree(self.proj)

        result = sources.read_harness_events(self.binary, self.proj, self.hh, self.now, home=self.home)

        after_home = snapshot_tree(self.hh)
        after_project = snapshot_tree(self.proj)
        self.assertEqual(before_home, after_home,
                         "HARNESS_HOME changed: %s" % sorted(
                             set(before_home) ^ set(after_home) or
                             [k for k in before_home if before_home[k] != after_home.get(k)]))
        self.assertEqual(before_project, after_project, "the project directory changed")
        self.assertEqual(result["problems"], [])
        self.assertTrue(result["sandboxed"], "dod check must run on a private copy of HARNESS_HOME")

        # Events mapped from the real binary.
        approvals = [e for e in result["events"] if e["kind"] == "approval"]
        self.assertEqual(len(approvals), 1)
        self.assertEqual(approvals[0]["request"], request_id)
        self.assertTrue(approvals[0]["scope"].startswith("publish/api#"), approvals[0]["scope"])
        self.assertEqual(approvals[0]["owner"], "human")
        self.assertIn("push the corrected quote", approvals[0]["delay_cost"])
        self.assertIn("approve or deny " + request_id, approvals[0]["recommendation"])
        self.assertIn(request_id, approvals[0]["evidence"])
        self.assertIn(task, approvals[0]["evidence"])

        blockers = [e for e in result["events"] if e["kind"] == "blocker"]
        self.assertEqual(len(blockers), 1)
        blocker = blockers[0]
        self.assertEqual(blocker["task"], task)
        self.assertEqual(blocker["scope"], "blocked")
        self.assertIn("the quote version is below the minimum supported", blocker["delay_cost"])
        self.assertIn("a human to decide whether to keep the old quote", blocker["delay_cost"])
        self.assertEqual(blocker["recommendation"], "reply with the current quote and ask for a fresh approval")
        self.assertIn(task, blocker["evidence"])
        self.assertIsNotNone(blocker["deadline"])
        self.assertFalse(blocker["active_harm"])

        verifications = [e for e in result["events"] if e["kind"] == "verification"]
        self.assertTrue(any(e["scope"] == "D1" for e in verifications), [e["scope"] for e in verifications])
        d1 = [e for e in verifications if e["scope"] == "D1"][0]
        self.assertIn("harness dod attest D1", d1["recommendation"])
        self.assertNotIn("approvals", [e["scope"] for e in verifications])

        # Only read-only commands were called.
        called = [" ".join(argv[:2]) for argv in result["commands"]]
        for pair in called:
            self.assertIn(pair, ("auth list", "auth show", "task list", "dod check", "evidence list"))
        for argv in result["commands"]:
            if argv[:2] == ["dod", "check"]:
                self.assertIn("--no-run", argv)

        # The queue CLI: ingest from the real binary, then show in a new process.
        ingest = run_cli(["ingest", "--from-harness", "--state", self.state_path,
                          "--binary", self.binary, "--cwd", self.proj, "--harness-home", self.hh,
                          "--home", self.home, "--now", self.now])
        self.assertEqual(ingest.returncode, 0, ingest.stderr)
        rows = json.loads(ingest.stdout)
        keys = {(row["kind"], row["scope"]): row for row in rows}
        self.assertIn(("approval", approvals[0]["scope"]), keys)
        self.assertIn(("blocker", "blocked"), keys)
        for row in rows:
            for field in ("owner", "deadline", "delay_cost", "recommendation", "evidence", "reminder_due"):
                self.assertIn(field, row)
                self.assertNotEqual(row.get(field), None, "row %s lacks %s" % (row.get("request"), field))
        self.assertEqual(keys[("blocker", "blocked")]["owner"], "human")
        self.assertEqual(keys[("blocker", "blocked")]["recommendation"],
                         "reply with the current quote and ask for a fresh approval")
        self.assertEqual(keys[("approval", approvals[0]["scope"])]["owner"], "human")
        self.assertIn(request_id, keys[("approval", approvals[0]["scope"])]["evidence"])
        self.assertTrue(all(row["reminder_due"] for row in rows))

        # The tree is still untouched by the read-only CLI ingest (state lives outside HARNESS_HOME).
        self.assertEqual(before_home, snapshot_tree(self.hh))
        self.assertEqual(before_project, snapshot_tree(self.proj))

        # A restarted process shows the same pending items.
        shown = run_cli(["show", "--state", self.state_path, "--json"])
        self.assertEqual(shown.returncode, 0, shown.stderr)
        self.assertEqual(json.loads(shown.stdout), rows)

        # Mark reminders sent in a new process, poll the real binary again in another process:
        # nothing is re-reminded and no pending item is lost.
        receipts = [{key: row[key] for key in ("task", "kind", "scope", "request", "revision")}
                    for row in rows]
        for receipt in receipts:
            receipt["action"] = "notified"
        sent = run_cli(["ingest", "--state", self.state_path], stdin=json.dumps(receipts))
        self.assertEqual(sent.returncode, 0, sent.stderr)
        self.assertFalse(any(row["reminder_due"] for row in json.loads(sent.stdout)))
        polled = run_cli(["ingest", "--from-harness", "--state", self.state_path,
                          "--binary", self.binary, "--cwd", self.proj, "--harness-home", self.hh,
                          "--home", self.home, "--now", "2026-12-23T16:20:00Z"])
        self.assertEqual(polled.returncode, 0, polled.stderr)
        rows2 = json.loads(polled.stdout)
        self.assertEqual(len(rows2), len(rows))
        self.assertFalse(any(row["reminder_due"] for row in rows2),
                         "a restarted poll must not re-remind what was already notified")
        self.assertEqual(before_home, snapshot_tree(self.hh))

        # The human answers the request in a human channel listed in engineer.toml; the adapter
        # must no longer show it as pending, and the queue resolves it on the next poll.
        engineer_toml = os.path.join(self.hh, "engineers", "default", "engineer.toml")
        with open(engineer_toml, "a", encoding="utf-8") as handle:
            handle.write('\n[auth]\nchannels = ["att01-test"]\n')
        approved = self.run_harness(["auth", "approve", request_id, "api"], now="2026-12-23T16:30:00Z",
                                    extra_env={"HARNESS_HUMAN_CHANNEL": "att01-test"})
        self.assertEqual(approved.returncode, 0, approved.stdout + approved.stderr)
        self.assertEqual(self.run_harness(["auth", "list"], now="2026-12-23T16:30:00Z").stdout.strip(),
                         "No pending requests.")
        after_approve = sources.read_harness_events(self.binary, self.proj, self.hh,
                                                    "2026-12-23T16:30:00Z", home=self.home)
        self.assertEqual([e for e in after_approve["events"] if e["kind"] == "approval"], [])
        self.assertEqual(after_approve["problems"], [])
        polled2 = run_cli(["ingest", "--from-harness", "--state", self.state_path,
                           "--binary", self.binary, "--cwd", self.proj, "--harness-home", self.hh,
                           "--home", self.home, "--now", "2026-12-23T16:30:00Z"])
        self.assertEqual(polled2.returncode, 0, polled2.stderr)
        rows3 = json.loads(polled2.stdout)
        self.assertFalse(any(row["kind"] == "approval" for row in rows3),
                         "an approved request must not stay pending: %r" % [r["kind"] for r in rows3])
        self.assertTrue(any(row["kind"] == "blocker" for row in rows3))


def flatten(suite):
    for item in suite:
        if isinstance(item, unittest.TestSuite):
            yield from flatten(item)
        else:
            yield item


def main():
    loader = unittest.defaultTestLoader.loadTestsFromModule(sys.modules[__name__])
    total = 0
    failed = 0
    skipped = 0
    for case in flatten(loader):
        result = unittest.TestResult()
        case.run(result)
        total += 1
        name = case.id().split(".")[-1]
        if result.skipped:
            skipped += 1
            print("skip - %s: %s" % (name, result.skipped[0][1].strip().splitlines()[-1]))
            continue
        if result.wasSuccessful():
            print("ok - %s" % name)
        else:
            failed += 1
            for _, trace in result.failures + result.errors:
                print("not ok - %s\n%s" % (name, trace))
    ran = total - skipped
    print("att01 tests: %d/%d passed%s" % (ran - failed, ran,
                                           (" (%d skipped)" % skipped) if skipped else ""))
    return 0 if failed == 0 else 1


if __name__ == "__main__":
    raise SystemExit(main())

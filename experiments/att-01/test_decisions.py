import json
import unittest
from decisions import snapshot


def replay():
    base = dict(task="release", kind="approval", scope="api", request="R1",
                revision=1, action="needs_human", active_harm=False,
                deadline=20, reversible=False, owner="release lead",
                delay_cost="release slips", recommendation="review deployment",
                evidence="E1")
    web = dict(base, scope="web", evidence="E2")
    incident = dict(base, task="booking", kind="verification", request="V1",
                    active_harm=True, deadline=30, delay_cost="incorrect quotes",
                    recommendation="check running API revision", evidence="E3")
    blocked = dict(base, task="test", kind="blocker", request="B1", deadline=10)
    return [base, web, base, dict(base, action="notified"), web,
            incident, incident, blocked, dict(blocked, action="resolved"),
            dict(web, action="notified"), dict(web, revision=2),
            dict(web, action="resolved"), dict(web, action="notified"),
            dict(base, request="R2", reversible=True), dict(base, request="R3", deadline=5),
            *[dict(base, request=f"retry-{i}", action="auto_retry") for i in range(5)]]


class Replay(unittest.TestCase):
    def test_priority_and_scope(self):
        events = replay()
        self.assertEqual(len(events), 20)
        rows = snapshot(events)
        self.assertEqual([r["request"] for r in rows], ["V1", "R3", "R1", "R1", "R2"])
        self.assertEqual([(r["scope"], r["reminder_due"]) for r in rows[2:4]],
                         [("api", False), ("web", True)])
        self.assertEqual(rows[3]["revision"], 2)

    def test_restart(self):
        events = replay()
        events.extend(dict(r, action="notified") for r in snapshot(events))
        restored = snapshot(json.loads(json.dumps(events)))
        self.assertEqual(len(restored), 5)
        self.assertFalse(any(r["reminder_due"] for r in restored))


if __name__ == "__main__":
    print(json.dumps(replay()))

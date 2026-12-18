"""The shortest path through the whole product: a task from creation to done."""
from __future__ import annotations

from tests import support


class LifecycleTest(support.Sandbox):
    project = True

    def test_a_task_closes_only_when_everything_passes(self):
        task = self.new_task("Add retry", "--due", "3h", "--check", "Retry file exists :: test -f retry.txt",
                             "--dod", "Idempotency reviewed")
        self.assertTrue(task.startswith("T-"), task)

        refused = self.run_cli("done", "--summary", "Retries are in and proven")
        self.assertEqual(refused.code, 2, refused)
        self.assertIn("Not done", refused.out)
        for item in ("handoff", "D1", "D2"):
            self.assertIn(item, refused.out)

        self.ok("checkpoint", "-m", "Plan: three attempts with jitter")
        self.ok("dod", "attest", "D1", "--evidence", "client sends an idempotency key per order")
        self.write("retry.txt", "retry\n")
        self.commit("add retry")

        closed = self.ok("done", "--summary", "Retries are in and proven")
        self.assertIn("DONE " + task, closed.out)
        self.assertIn("pushed", closed.out)
        self.assertEqual(self.git("status", "--porcelain"), "")
        self.assertIn("close " + task, self.git("log", "-1", "--format=%s"))

        listed = self.ok("task", "list", "--all")
        self.assertIn("[done", listed.out)


if __name__ == "__main__":
    import unittest

    unittest.main()

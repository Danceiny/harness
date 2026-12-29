#!/usr/bin/env python3
"""Exercise the real command across isolated clients and a local service process.

Uses no live account, external network, or actual SSH server. Pass HARNESS_BIN
to test a different build. Each identity has an independent temporary home.
"""

import json
import os
from pathlib import Path
import shlex
import subprocess
import tempfile
import time
import unittest

ROOT = Path(__file__).resolve().parents[1]
BINARY = Path(os.environ.get("HARNESS_BIN", ROOT / "target/debug/harness")).resolve()


class TeamService(unittest.TestCase):
    def identity(self, name):
        home = self.root / name
        state = home / "engineers/default/projects/p/followup"
        state.mkdir(parents=True, exist_ok=True)
        env = dict(HOME=str(home), HARNESS_HOME=str(home),
                   PATH="/usr/bin:/bin")
        return state, env

    def setUp(self):
        self.assertTrue(BINARY.is_file(), f"Build the CLI first or set HARNESS_BIN ({BINARY})")
        scratch = tempfile.TemporaryDirectory(prefix="followup-team-")
        self.addCleanup(scratch.cleanup)
        self.root = Path(scratch.name)
        self.project = self.root / "project"
        (self.project / ".harness").mkdir(parents=True)
        (self.project / ".harness/project.toml").write_text('[project]\nid = "p"\nname = "p"\n')
        self.server, self.server_env = self.identity("server")
        self.policy = {
            "project": "p",
            "expires_at": int(time.time()) + 300,
            "members": ["alice", "bob", "carol"],
            "reviewers": ["bob"],
            "sources": {
                "incident": dict(revision="1", summary="recovered", evidence="e1",
                                 readers=["alice", "bob"], promotion="review", observed_at=100),
                "build": dict(revision="1", summary="safe", evidence="e2", readers="project",
                              promotion="verified_low_risk", observed_at=100),
            },
        }
        self.save_policy()
        self.clients = {}
        for user in self.policy["members"]:
            state, self.clients[user] = self.identity(user)
            # Simulate the trusted forced command. Its identity and the server's
            # home are fixed by the fixture, independent of the request body.
            transport = state / "transport"
            command = ["env", "-i", *(f"{k}={v}" for k, v in self.server_env.items()),
                       f"HARNESS_TEAM_PRINCIPAL={user}", str(BINARY), "followup", "serve"]
            transport.write_text(f"#!/bin/sh\ncd {shlex.quote(str(self.project))} || exit 1\n"
                                 f"exec {shlex.join(command)}\n")
            transport.chmod(0o700)
            client = state / "team-client.json"
            client.write_text(json.dumps(dict(transport=str(transport), project="p")))
            client.chmod(0o600)

    def save_policy(self):
        pending = self.server / "policy.new"
        pending.write_text(json.dumps(self.policy))
        pending.replace(self.server / "team-policy.json")

    def ask(self, user, op, source="incident", denied=False, **fields):
        request = {"op": "team." + op, "project": "p"}
        if op != "list":
            request.update(source=source, revision="1")
        request.update(fields)
        # A lost reply is indeterminate. Repeat the same request, never count
        # a timeout or a crash as proof that the access check rejected a read.
        for _ in range(3):
            proc = subprocess.run(
                [str(BINARY), "followup", "request"], env=self.clients[user], cwd=self.project,
                input=json.dumps({"op": "team.client", "request": request}), text=True,
                capture_output=True, timeout=20,
            )
            if "team transport incomplete" not in proc.stderr:
                break
        self.assertNotIn("team transport incomplete", proc.stderr)
        if denied:
            self.assertGreater(proc.returncode, 0, proc.stdout)
            self.assertRegex(proc.stderr, "team fact unavailable|invalid team request")
            self.assertNotIn("recovered", proc.stdout + proc.stderr)
            return None
        self.assertEqual(proc.returncode, 0, proc.stderr)
        return json.loads(proc.stdout)

    def test_promotion_review_replay_and_revocation(self):
        self.assertEqual(self.ask("alice", "submit", "build")["status"], "approved")
        self.assertEqual(self.ask("alice", "submit")["status"], "pending")
        self.ask("bob", "get", denied=True)
        items = self.ask("bob", "list")["items"]
        candidate = next(i["candidate"] for i in items if i["source"] == "incident")
        for _ in range(2):
            reply = self.ask("bob", "review", candidate=candidate, approve=True)
            self.assertEqual(reply["status"], "approved")
        self.assertEqual(self.ask("alice", "get")["summary"], "recovered")
        self.ask("carol", "get", denied=True)
        self.ask("carol", "get", denied=True, principal="alice")
        self.assertEqual([i["source"] for i in self.ask("carol", "list")["items"]], ["build"])
        self.policy["sources"]["incident"]["readers"] = ["bob"]
        self.save_policy()
        self.ask("alice", "get", denied=True)
        self.assertEqual(self.ask("carol", "get", "build")["summary"], "safe")
        self.policy["expires_at"] = 1
        self.save_policy()
        self.ask("carol", "get", "build", denied=True)

    def test_unavailable_service_and_reconnect(self):
        self.ask("alice", "submit", "build")
        policy = self.server / "team-policy.json"
        policy.unlink()
        self.ask("alice", "get", "build", denied=True)
        self.save_policy()
        self.assertEqual(self.ask("alice", "submit", "build")["status"], "approved")
        self.assertEqual(len(self.ask("bob", "list")["items"]), 1)


if __name__ == "__main__":
    unittest.main()

#!/usr/bin/env python3
"""The cases of followup-team.py, carried over the team network instead of a fixture transport.

A server and three members run in temporary homes on this machine, connected directly on 127.0.0.1.
"""

import importlib.util
import json
import os
from pathlib import Path
import pty
import socket
import subprocess
import time
import unittest

HERE = Path(__file__).resolve().parent
spec = importlib.util.spec_from_file_location("followup_team", HERE / "followup-team.py")
base = importlib.util.module_from_spec(spec)
spec.loader.exec_module(base)


def free_port():
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


class OverTheNetwork(base.TeamService):
    def human(self, env, *args):
        master, slave = pty.openpty()
        os.write(master, b"y\n")
        proc = subprocess.run([str(base.BINARY), *args], env=env, cwd=self.project, stdin=slave,
                              capture_output=True, text=True, timeout=120)
        os.close(slave)
        os.close(master)
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        return proc.stdout

    def invitation(self, said):
        return next(word for word in said.split() if word.startswith("harness-team:"))

    def setUp(self):
        super().setUp()
        said = self.human(self.server_env, "team", "server", f"127.0.0.1:{free_port()}", "--direct",
                          "--foreground", "--owner", "alice", "--followup", str(self.project))
        server = subprocess.Popen([str(base.BINARY), "peer", "serve"], env=self.server_env, cwd=self.project,
                                  stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        self.addCleanup(server.wait)
        self.addCleanup(server.kill)
        time.sleep(1)
        alice = self.clients["alice"]
        self.human(alice, "team", "join", self.invitation(said), "--foreground")
        for user in ("bob", "carol"):
            invite = self.invitation(self.human(alice, "team", "invite", user))
            self.human(self.clients[user], "team", "join", invite, "--foreground")
            self.human(alice, "team", "sync")
            self.human(self.clients[user], "team", "sync")
        for user, env in self.clients.items():
            self.human(env, "team", "followup")
            state = Path(env["HARNESS_HOME"]) / "engineers/default/projects/p/followup"
            client = json.loads((state / "team-client.json").read_text())
            self.assertTrue(client["transport"].endswith("followup-transport"))


if __name__ == "__main__":
    unittest.main()

"""A terminal an agent made is not the human's terminal.

`script`, `expect` and a pty opened from Python all give a command a terminal.
So "has a terminal" is not what makes an answer the human's: the hooks note
which process runs the agent, and a human-only command refuses when that
process is among its ancestors.
"""
from __future__ import annotations

import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

from harness import auth, lineage, paths
from tests import support

try:
    import pty
except ImportError:  # pragma: no cover - not a POSIX system
    pty = None

# pid -> (parent pid, start time, name): a human's terminal with an agent tool running in one tab.
TABLE = {
    1: (0, "t0", "launchd"),
    100: (1, "t1", "Terminal"),
    200: (100, "t2", "zsh"),          # the human's shell in tab one
    300: (200, "t3", "claude"),       # the agent tool they started there
    400: (300, "t4", "sh"),           # the shell it runs a hook or a command in
    500: (400, "t5", "python3.12"),   # harness itself
    600: (300, "t6", "zsh"),          # the tool's shell for a command
    700: (600, "t7", "script"),       # a terminal the agent made
    800: (700, "t8", "python3.12"),   # harness, now "at a terminal"
    900: (100, "t9", "zsh"),          # the human's shell in tab two
    950: (900, "t10", "python3.12"),  # harness, typed by the human
}


class LineageTest(unittest.TestCase):
    def test_ancestors_are_listed_nearest_first(self):
        self.assertEqual([pid for pid, _started, _name in lineage.ancestors(800, TABLE.get)], [700, 600, 300, 200, 100, 1])
        self.assertEqual(lineage.ancestors(800, TABLE.get)[2], (300, "t3", "claude"))
        self.assertEqual(lineage.ancestors(1, TABLE.get), [])
        self.assertEqual(lineage.ancestors(4242, TABLE.get), [], "an unknown process has no known ancestors")

    def test_the_agent_tool_is_the_nearest_ancestor_that_is_not_a_shell(self):
        self.assertEqual(lineage.runner(500, TABLE.get), (300, "t3", "claude"))

    def test_a_hook_run_by_hand_names_nobody(self):
        """Taking the terminal itself for an agent would lock the human out of every tab."""
        self.assertIsNone(lineage.runner(950, TABLE.get))
        by_ssh = {1: (0, "a", "systemd"), 10: (1, "b", "sshd-session"), 20: (10, "c", "-bash"), 30: (20, "d", "python3")}
        self.assertIsNone(lineage.runner(30, by_ssh.get))
        in_tmux = {1: (0, "a", "launchd"), 10: (1, "b", "tmux"), 20: (10, "c", "fish"), 30: (20, "d", "python3")}
        self.assertIsNone(lineage.runner(30, in_tmux.get))
        orphan = {30: (1, "d", "python3"), 1: (0, "a", "init")}
        self.assertIsNone(lineage.runner(30, orphan.get))

    def test_a_terminal_whose_name_linux_cut_short_is_still_a_terminal(self):
        """Linux keeps fifteen characters of a process name: `gnome-terminal-server` reads `gnome-terminal-`."""
        gnome = {1: (0, "a", "systemd"), 10: (1, "b", "gnome-terminal-"), 20: (10, "c", "bash"), 30: (20, "d", "python3")}
        self.assertIsNone(lineage.runner(30, gnome.get))
        shim = {1: (0, "a", "systemd"), 10: (1, "b", "containerd-shim"), 20: (10, "c", "sh"), 30: (20, "d", "python3")}
        self.assertIsNone(lineage.runner(30, shim.get))

    def test_an_agent_tool_with_a_fifteen_character_name_is_still_an_agent_tool(self):
        tool = {1: (0, "a", "systemd"), 5: (1, "b", "sshd"), 10: (5, "c", "my-agent-tool-x"), 20: (10, "d", "sh"),
                30: (20, "e", "python3")}
        self.assertEqual(lineage.runner(30, tool.get), (10, "c", "my-agent-tool-x"))
        short = {1: (0, "a", "systemd"), 5: (1, "b", "sshd"), 10: (5, "c", "gnome"), 20: (10, "d", "python3")}
        self.assertEqual(lineage.runner(20, short.get), (10, "c", "gnome"), "only a name of full length was cut")

    def test_a_table_that_loops_or_never_ends_is_walked_once(self):
        loop = {1: (2, "a", "x"), 2: (1, "b", "y")}
        self.assertLessEqual(len(lineage.ancestors(1, loop.get)), 2)
        endless = {pid: (pid + 1, "t", "p%d" % pid) for pid in range(2, 500)}
        self.assertEqual(len(lineage.ancestors(2, endless.get)), lineage.MAX_DEPTH)

    def test_names_are_read_the_way_ps_prints_them(self):
        for written, name in (("-zsh", "zsh"), ("/bin/zsh", "zsh"), ("tmux: server", "tmux"), ("claude", "claude"),
                              ("/Applications/Claude.app/Contents/MacOS/Claude", "Claude")):
            self.assertEqual(lineage._name(written), name)

    def test_this_process_can_be_described(self):
        mine = lineage.describe(os.getpid())
        if mine is None:
            self.skipTest("neither /proc nor ps describes a process here")
        self.assertEqual(mine[0], os.getppid())
        self.assertTrue(mine[1], "a start time tells this process from a later one with the same number")
        self.assertEqual(lineage.describe(os.getpid()), mine, "and it reads the same twice")
        self.assertTrue(lineage.ancestors())
        self.assertIsNone(lineage.describe(0))
        self.assertTrue(lineage.alive(os.getpid()))
        self.assertFalse(lineage.alive(None))


class ProcTest(unittest.TestCase):
    """Linux's /proc, from records laid out as proc(5) says — wherever this suite happens to run."""

    # pid (comm) state ppid pgrp session tty_nr tpgid flags minflt cminflt majflt cmajflt utime stime cutime
    # cstime priority nice num_threads itrealvalue starttime vsize rss ...
    BASH = ("4218 (bash) S 4214 4218 4218 34817 4250 4194304 2578 12187 0 3 6 2 22 14 20 0 1 0 1047923 11517952 "
            "1407 18446744073709551615 1 1 0 0 0 0 65536 3670020 1266777851 0 0 0 17 2 0 0 0 0 0 0 0 0 0 0 0 0 0\n")

    def setUp(self):
        self.root = Path(tempfile.mkdtemp(prefix="harness-proc-")).resolve()
        self.addCleanup(shutil.rmtree, str(self.root), True)
        patcher = mock.patch.object(lineage, "PROC", str(self.root))
        patcher.start()
        self.addCleanup(patcher.stop)

    def record(self, pid: int, text: str) -> None:
        (self.root / str(pid)).mkdir()
        (self.root / str(pid) / "stat").write_text(text, encoding="utf-8")

    def process(self, pid: int, name: str, parent: int, state: str = "S", started: int = 100) -> None:
        self.record(pid, "%d (%s) %s %d %s %d %s\n" % (pid, name, state, parent, " ".join(["0"] * 17), started,
                                                      " ".join(["0"] * 30)))

    def test_a_record_is_read_the_way_proc_lays_it_out(self):
        self.record(4218, self.BASH)
        self.assertEqual(lineage.proc_stat(4218), ("S", 4214, "1047923", "bash"))
        self.assertEqual(lineage.describe(4218), (4214, "1047923", "bash"))

    def test_a_name_with_spaces_and_brackets_is_read_whole(self):
        self.process(11, "tmux: server", 1, started=5)
        self.process(12, "Web Content (x)", 11, state="R", started=6)
        self.assertEqual(lineage.proc_stat(11), ("S", 1, "5", "tmux: server"))
        self.assertEqual(lineage.describe(11), (1, "5", "tmux"))
        self.assertEqual(lineage.proc_stat(12), ("R", 11, "6", "Web Content (x)"))

    def test_a_missing_or_torn_record_is_unknown_not_an_error(self):
        self.assertIsNone(lineage.proc_stat(4242))
        for pid, text in ((21, ""), (22, "garbage"), (23, "23 (x) S 1 2 3\n"), (24, "24 (x) S one " + "0 " * 40)):
            with self.subTest(text=text[:20]):
                self.record(pid, text)
                self.assertIsNone(lineage.proc_stat(pid))
        self.assertIsNone(lineage.proc_stat("not a number"))

    def test_the_agent_tool_is_found_through_proc(self):
        for pid, name, parent in ((1, "systemd", 0), (100, "sshd", 1), (200, "bash", 100), (300, "claude", 200),
                                  (400, "sh", 300), (500, "python3", 400)):
            self.process(pid, name, parent, started=pid * 7)
        self.assertEqual(lineage.runner(500), (300, "2100", "claude"))
        self.assertEqual([pid for pid, _started, _name in lineage.ancestors(500)], [400, 300, 200, 100, 1])
        self.assertIsNone(lineage.runner(200), "typed by the human over ssh")


@unittest.skipIf(pty is None or lineage.describe(os.getpid()) is None, "needs a pty and a readable process table")
class WhoIsAnsweringTest(support.Sandbox):
    project = True
    FORCE_PUSH = {"tool_name": "Bash", "tool_use_id": "f1", "tool_input": {"command": "git push --force origin main"}}

    def request(self) -> str:
        self.hook("pre-tool", self.FORCE_PUSH, agent="codex")
        return auth.pending(self.project_object())[0]["id"]

    def at_a_terminal(self, *args: str, env: dict | None = None) -> support.Result:
        """Run the real launcher with a terminal for its standard input."""
        master, slave = pty.openpty()
        try:
            proc = subprocess.run([sys.executable, str(support.LAUNCHER)] + list(args), stdin=slave, cwd=str(self.repo),
                                  env=dict(os.environ, **(env or {})), stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                                  timeout=120)
        finally:
            os.close(master)
            os.close(slave)
        return support.Result(proc.returncode, proc.stdout.decode("utf-8", "replace"),
                              proc.stderr.decode("utf-8", "replace"))

    def note_this_process_as_the_agent(self) -> None:
        """What the session-start hook writes when this process is the agent tool that ran it."""
        result = self.launch("hook", "session-start", "--agent", "codex",
                             stdin=json.dumps({"session_id": "S1", "cwd": str(self.repo), "source": "startup"}))
        self.assertEqual(result.code, 0, result)

    def test_the_human_at_their_own_terminal_is_taken_at_their_word(self):
        request = self.request()
        approved = self.at_a_terminal("auth", "approve", request)
        self.assertEqual(approved.code, 0, approved)
        self.assertEqual(auth.get_request(request)["state"], "approved")
        self.assertEqual(auth.get_request(request)["via"], "tty")

    def test_without_a_terminal_nobody_is_answering(self):
        request = self.request()
        refused = self.launch("auth", "approve", request)
        self.assertEqual(refused.code, 4)
        self.assertIn("no terminal", refused.err)

    def test_the_session_start_hook_notes_which_process_runs_the_agent(self):
        self.note_this_process_as_the_agent()
        noted = json.loads(paths.auth_state().read_text(encoding="utf-8"))["agents"]
        self.assertEqual([(entry["pid"], entry["agent"], entry["session"]) for entry in noted],
                         [(os.getpid(), "codex", "S1")])
        self.note_this_process_as_the_agent()
        self.assertEqual(len(json.loads(paths.auth_state().read_text(encoding="utf-8"))["agents"]), 1, "noted once")

    def test_a_terminal_the_agent_made_is_not_the_humans(self):
        """`script -q /dev/null harness auth approve R-…` gave the agent a terminal, and with it the human's voice."""
        request = self.request()
        self.note_this_process_as_the_agent()
        refused = self.at_a_terminal("auth", "approve", request)
        self.assertEqual(refused.code, 4, refused)
        self.assertIn("started by an agent session (codex", refused.err)
        self.assertIn("message of its own", refused.err)
        self.assertEqual(auth.get_request(request)["state"], "pending")
        for command in (("auth", "grant", "money", "--all-projects"), ("auth", "deny", request),
                        ("auth", "policy", "--edit"), ("setup", "--force", "--name", "X"), ("init", "--accept"),
                        ("integrate", "--remove")):
            with self.subTest(command=command):
                self.assertEqual(self.at_a_terminal(*command).code, 4, command)
        self.assertEqual(auth.grants(), [])

    def test_a_registered_bridge_started_by_the_agent_is_not_the_human_either(self):
        request = self.request()
        bridge = {"HARNESS_HUMAN_CHANNEL": "test"}
        self.note_this_process_as_the_agent()
        self.assertEqual(self.launch("auth", "approve", request, env=bridge).code, 4)
        self.assertEqual(auth.get_request(request)["state"], "pending")

    def test_a_registered_bridge_of_its_own_speaks_for_the_human(self):
        request = self.request()
        approved = self.launch("auth", "approve", request, env={"HARNESS_HUMAN_CHANNEL": "test"})
        self.assertEqual(approved.code, 0, approved)
        self.assertEqual(auth.get_request(request)["via"], "channel:test")

    def test_the_shell_an_agent_tool_runs_commands_in_says_so_itself(self):
        request = self.request()
        for marker in ("CLAUDECODE", "CODEX_SANDBOX", "GEMINI_CLI", "CURSOR_AGENT"):
            with self.subTest(marker=marker):
                refused = self.at_a_terminal("auth", "approve", request, env={marker: "1"})
                self.assertEqual(refused.code, 4, refused)
                self.assertIn(marker, refused.err)
        self.assertEqual(auth.get_request(request)["state"], "pending")

    def test_an_agent_that_has_gone_is_forgotten(self):
        gone = subprocess.Popen([sys.executable, "-c", "pass"])
        gone.wait()
        state = json.loads(json.dumps(auth._empty_state()))
        state["agents"] = [{"pid": gone.pid, "started": "long ago", "name": "codex", "agent": "codex", "session": "S0"}]
        paths.auth_state().parent.mkdir(parents=True, exist_ok=True)
        paths.auth_state().write_text(json.dumps(state), encoding="utf-8")
        self.note_this_process_as_the_agent()
        noted = json.loads(paths.auth_state().read_text(encoding="utf-8"))["agents"]
        self.assertEqual([entry["pid"] for entry in noted], [os.getpid()])

    def test_reading_and_asking_need_no_human(self):
        self.note_this_process_as_the_agent()
        for command in (("auth", "list"), ("auth", "policy"), ("auth", "grants"), ("board",)):
            with self.subTest(command=command):
                self.assertEqual(self.launch(*command).code, 0)


if __name__ == "__main__":
    unittest.main()

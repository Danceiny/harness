"""Bridges to other systems: LoopX for long-running goals, OpenViking for long-term memory.

LoopX is exercised through a stand-in executable that records how it was called
(the real 2.3.0 contract was checked by hand; see docs/integrations.md).
OpenViking is exercised against a local server that speaks its published HTTP API.
"""
from __future__ import annotations

import http.server
import json
import os
import shlex
import subprocess
import sys
import threading
import time

from harness import config, loopx, openviking, paths, tasks
from tests import support

API_KEY = "ov-key-THIS-MUST-NEVER-BE-PRINTED"


class LoopXTest(support.Sandbox):
    project = True

    def setUp(self):
        super().setUp()
        bin_dir = self.tmp / "bin"
        bin_dir.mkdir()
        self.log = self.tmp / "loopx-calls.jsonl"
        program = bin_dir / "loopx"
        program.write_text(
            "#!%s\n"
            "import json, os, sys\n"
            "with open(%r, 'a') as handle:\n"
            "    handle.write(json.dumps(sys.argv[1:]) + '\\n')\n"
            "if sys.argv[1:] == ['--version']:\n"
            "    print('loopx 9.9.9-standin')\n"
            "    sys.exit(0)\n"
            "print(os.environ.get('STANDIN_REPLY', '{\"ok\": true, \"todo_id\": \"todo_abc123\"}'))\n"
            "sys.exit(int(os.environ.get('STANDIN_EXIT', '0')))\n" % (sys.executable, str(self.log)),
            encoding="utf-8")
        program.chmod(0o755)
        os.environ["PATH"] = "%s%s%s" % (bin_dir, os.pathsep, os.environ["PATH"])

    def calls(self) -> list:
        if not self.log.exists():
            return []
        return [json.loads(line) for line in self.log.read_text(encoding="utf-8").splitlines()
                if json.loads(line) != ["--version"]]

    def option(self, call: list, name: str) -> str:
        return call[call.index(name) + 1]

    def test_a_bound_project_mirrors_each_new_task_as_a_todo(self):
        self.ok("loopx", "bind", "goal-shop", "--registry", "/r/registry.json", "--runtime-root", "/r/runtime")
        out = self.ok("task", "new", "Add retry", "--due", "2h", "--dod", "Retries proven").out
        self.assertIn("todo_abc123", out)
        call = self.calls()[-1]
        self.assertEqual(call[:6], ["--registry", "/r/registry.json", "--runtime-root", "/r/runtime", "--format", "json"])
        self.assertEqual(call[6], "todo")
        self.assertEqual(call[-1], "add")
        self.assertEqual(self.option(call, "--goal-id"), "goal-shop")
        self.assertEqual(self.option(call, "--role"), "agent")
        self.assertEqual(self.option(call, "--priority"), "P0")
        self.assertIn("Add retry", self.option(call, "--text"))
        task = tasks.focused(self.project_object())
        self.assertEqual(task["links"]["loopx"]["todo"], "todo_abc123")

    def test_the_todo_can_only_complete_when_the_definition_of_done_passes(self):
        """LoopX runs the validation command without a shell: it must be a plain argv that answers by exit code."""
        self.ok("loopx", "bind", "goal-shop")
        task = self.new_task("Add retry", "--dod", "Retries proven")
        argv = shlex.split(self.option(self.calls()[-1], "--validation-command"))
        self.assertEqual(argv[1:], ["-C", str(self.repo), "dod", "check", "--task", task])
        elsewhere = dict(os.environ)
        self.assertEqual(subprocess.run(argv, cwd=str(self.tmp), env=elsewhere, stdout=subprocess.DEVNULL).returncode, 2)

        self.ok("checkpoint", "-m", "did it")
        self.ok("dod", "attest", "D1", "--evidence", "integration test")
        self.commit("work")
        self.ok("done", "--summary", "Retries added and proven")
        self.assertEqual(subprocess.run(argv, cwd=str(self.tmp), env=elsewhere, stdout=subprocess.DEVNULL).returncode, 0)

        self.write("unrelated.txt", "work for the next task\n")
        self.assertEqual(subprocess.run(argv, cwd=str(self.tmp), env=elsewhere, stdout=subprocess.DEVNULL).returncode, 0,
                         "a closed task stays done when the tree moves on")

    def test_closing_reminds_the_agent_to_complete_the_todo_in_loopx(self):
        self.ok("loopx", "bind", "goal-shop")
        self.new_task("Add retry", "--dod", "x")
        self.ok("checkpoint", "-m", "did it")
        self.ok("dod", "attest", "D1", "--evidence", "ran it")
        self.commit("work")
        out = self.ok("done", "--summary", "Retries added and proven").out
        self.assertIn("LoopX todo todo_abc123", out)
        self.assertIn("under your lease", out)

    def test_priority_follows_the_task(self):
        self.ok("loopx", "bind", "goal-shop")
        self.new_task("Someday", "--not-important", "--no-focus")
        self.assertEqual(self.option(self.calls()[-1], "--priority"), "P3")

    def test_the_repository_is_identified_without_credentials(self):
        self.git("remote", "set-url", "origin", "https://user:token@github.com/acme/shop.git")
        self.assertEqual(loopx.repository_identity(self.project_object()), "git:github.com/acme/shop")
        self.git("remote", "set-url", "origin", "git@github.com:acme/shop.git")
        self.assertEqual(loopx.repository_identity(self.project_object()), "git:github.com/acme/shop")

    def test_a_task_is_pushed_once(self):
        self.ok("loopx", "bind", "goal-shop")
        self.new_task("Add retry", "--dod", "x")
        before = len(self.calls())
        self.ok("loopx", "push")
        self.assertEqual(len(self.calls()), before)

    def test_mirroring_can_be_switched_off_and_done_by_hand(self):
        config.set_value(paths.engineer_config(), "loopx", "mirror", False)
        self.ok("loopx", "bind", "goal-shop")
        self.new_task("Add retry", "--dod", "x")
        self.assertEqual(self.calls(), [])
        self.ok("loopx", "push")
        self.assertEqual(len(self.calls()), 1)

    def test_a_refusal_from_loopx_never_costs_the_task(self):
        self.ok("loopx", "bind", "goal-shop")
        os.environ["STANDIN_REPLY"] = '{"ok": false, "error": "goal_not_found"}'
        result = self.run_cli("task", "new", "Add retry", "--dod", "x")
        self.assertEqual(result.code, 0)
        self.assertIn("not pushed (loopx refused: goal_not_found)", result.out)
        self.assertEqual(tasks.focused(self.project_object())["title"], "Add retry")
        retry = self.run_cli("loopx", "push")
        self.assertEqual(retry.code, 1)

    def test_an_unbound_project_does_not_call_loopx_at_all(self):
        self.new_task("Add retry", "--dod", "x")
        self.assertEqual(self.calls(), [])
        result = self.run_cli("loopx", "push")
        self.assertEqual(result.code, 1)
        self.assertIn("harness loopx bind", result.err)

    def test_the_binding_belongs_to_the_engineer_not_the_repository(self):
        self.ok("loopx", "bind", "goal-shop")
        self.assertEqual(self.git("status", "--porcelain"), "")
        self.assertIn("goal-shop", self.ok("loopx", "show").out)
        self.ok("loopx", "unbind")
        self.assertIn("none", self.ok("loopx", "show").out)

    def test_without_loopx_installed_binding_says_so(self):
        os.environ["PATH"] = "/usr/bin:/bin"
        result = self.run_cli("loopx", "bind", "goal-shop")
        self.assertEqual(result.code, 1)
        self.assertIn("not on PATH", result.err)


class _Server:
    """A stand-in for an OpenViking server: records requests, answers in the published envelope."""

    def __init__(self):
        self.requests = []
        self.status = {}
        outer = self

        class Handler(http.server.BaseHTTPRequestHandler):
            def log_message(self, *args):  # keep test output clean
                pass

            def _serve(self):
                length = int(self.headers.get("Content-Length") or 0)
                body = json.loads(self.rfile.read(length).decode("utf-8")) if length else None
                outer.requests.append({"method": self.command, "path": self.path, "body": body,
                                       "auth": self.headers.get("Authorization", "")})
                code = outer.status.get(self.path, 200)
                if code != 200:
                    payload = {"status": "error", "error": {"code": "INTERNAL", "message": "boom"}}
                elif self.path == "/health":
                    payload = {"status": "ok"}
                elif self.path == "/api/v1/search/find":
                    payload = {"status": "ok", "result": {
                        "memories": [{"uri": "viking://user/memories/retries", "score": 0.91,
                                      "abstract": "Payment retries must carry an idempotency key"}],
                        "resources": [{"uri": "viking://resources/runbook", "score": 0.52,
                                       "overview": "Runbook for the payment gateway"}],
                        "skills": []}}
                elif self.path == "/api/v1/sessions":
                    payload = {"status": "ok", "result": {"session_id": "sess-1"}}
                elif self.path.endswith("/commit"):
                    payload = {"status": "ok", "result": {"status": "accepted", "task_id": "extract-1"}}
                else:
                    payload = {"status": "ok", "result": {}}
                raw = json.dumps(payload).encode("utf-8")
                self.send_response(code)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", str(len(raw)))
                self.end_headers()
                self.wfile.write(raw)

            do_GET = do_POST = _serve

        self.httpd = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        self.url = "http://127.0.0.1:%d" % self.httpd.server_address[1]
        self.thread = threading.Thread(target=self.httpd.serve_forever, daemon=True)
        self.thread.start()

    def close(self):
        self.httpd.shutdown()
        self.httpd.server_close()
        self.thread.join(timeout=5)

    def paths(self) -> list:
        return [request["path"] for request in self.requests]


class OpenVikingTest(support.Sandbox):
    project = True

    def setUp(self):
        super().setUp()
        self.server = _Server()
        self.addCleanup(self.server.close)
        config.set_value(paths.engineer_config(), "memory.openviking", "url", self.server.url)
        os.environ["OPENVIKING_API_KEY"] = API_KEY

    def test_a_remembered_fact_is_kept_in_a_file_and_committed_to_the_server(self):
        out = self.ok("memory", "add", "--type", "feedback", "Never retry a non-idempotent call").out
        self.assertIn("sent to OpenViking", out)
        self.assertEqual(len(list((self.home / "memory").glob("*.md"))), 1, "the file stays the source of truth")
        self.assertEqual(self.server.paths(), ["/api/v1/sessions", "/api/v1/sessions/sess-1/messages",
                                               "/api/v1/sessions/sess-1/commit"])
        message = self.server.requests[1]["body"]
        self.assertEqual(message["role"], "user")
        self.assertIn("Never retry a non-idempotent call", message["content"])
        self.assertIn("project demo", message["content"])

    def test_every_request_carries_the_key_and_no_output_ever_does(self):
        outputs = [self.ok("memory", "add", "A fact worth keeping for later").out,
                   self.ok("memory", "search", "retry").out, self.run_cli("doctor").out,
                   self.ok("integrate", "openviking").out, self.ok("brief").out]
        self.assertTrue(self.server.requests)
        for request in self.server.requests:
            self.assertEqual(request["auth"], "Bearer " + API_KEY)
        for output in outputs:
            self.assertNotIn(API_KEY, output)
        self.assertIn("key set", outputs[2])

    def test_search_adds_what_the_server_recalls_to_what_the_files_hold(self):
        self.ok("memory", "add", "--name", "retry-rule", "Retries need jitter")
        out = self.ok("memory", "search", "retries").out
        self.assertIn("retry-rule", out)
        self.assertIn("OpenViking memory 0.91 viking://user/memories/retries — Payment retries must carry an idempotency key",
                      out)
        self.assertIn("OpenViking resource 0.52 viking://resources/runbook — Runbook for the payment gateway", out)
        find = [request for request in self.server.requests if request["path"] == "/api/v1/search/find"][-1]
        self.assertEqual(find["body"]["query"], "retries")

    def test_the_session_brief_recalls_what_is_relevant_to_the_task_in_hand(self):
        self.new_task("Add retry to the payment client", "--dod", "x")
        out = self.hook("session-start").out
        self.assertIn("Recalled from OpenViking", out)
        self.assertIn("idempotency key", out)
        find = [request for request in self.server.requests if request["path"] == "/api/v1/search/find"][-1]
        self.assertIn("Add retry to the payment client", find["body"]["query"])

    def test_a_closed_task_leaves_a_case_record(self):
        self.new_task("Add retry", "--goal", "No double charges", "--dod", "Retries proven")
        self.ok("checkpoint", "-m", "three attempts with jitter; idempotency key per order")
        self.ok("dod", "attest", "D1", "--evidence", "integration test")
        self.commit("work")
        self.server.requests.clear()
        out = self.ok("done", "--summary", "Payment client retries safely").out
        self.assertIn("case record sent to OpenViking", out)
        record = self.server.requests[1]["body"]["content"]
        for expected in ("Case record", "Add retry", "No double charges", "Payment client retries safely",
                         "Retries proven"):
            self.assertIn(expected, record)

    def test_a_server_that_is_down_never_stops_the_work(self):
        self.server.close()
        started = time.monotonic()
        out = self.ok("memory", "add", "Still remembered locally").out
        self.assertIn("not sent to OpenViking", out)
        self.assertEqual(len(list((self.home / "memory").glob("*.md"))), 1)
        self.new_task("Add retry", "--dod", "x")
        self.assertEqual(self.hook("session-start").code, 0)
        self.assertIn("Still remembered locally", self.ok("memory", "search", "remembered").out)
        self.assertLess(time.monotonic() - started, 20)

    def test_a_server_error_is_reported_in_one_line(self):
        self.server.status["/api/v1/search/find"] = 500
        out = self.ok("memory", "search", "retries").out
        self.assertIn("(OpenViking: OpenViking answered 500", out)

    def test_files_only_means_the_server_is_never_contacted(self):
        config.set_value(paths.engineer_config(), "memory", "backend", "files")
        self.ok("memory", "add", "Local only")
        self.ok("memory", "search", "local")
        self.new_task("Add retry", "--dod", "x")
        self.hook("session-start")
        self.assertEqual(self.server.requests, [])

    def test_recall_in_the_brief_can_be_switched_off(self):
        config.set_value(paths.engineer_config(), "memory", "recall_in_brief", False)
        self.new_task("Add retry", "--dod", "x")
        self.assertNotIn("Recalled from OpenViking", self.hook("session-start").out)

    def test_the_ov_cli_configuration_is_found_without_any_setup(self):
        config.set_value(paths.engineer_config(), "memory.openviking", "url", "")
        os.environ.pop("OPENVIKING_API_KEY")
        self.assertFalse(openviking.enabled())
        conf = self.tmp / "ovcli.conf"
        conf.write_text(json.dumps({"url": self.server.url, "api_key": API_KEY}), encoding="utf-8")
        os.environ["OPENVIKING_CLI_CONFIG_FILE"] = str(conf)
        support.reset_caches()
        self.assertTrue(openviking.enabled())
        self.ok("memory", "search", "retries")
        self.assertEqual(self.server.requests[-1]["auth"], "Bearer " + API_KEY)

    def test_requiring_the_server_without_an_address_is_an_error_that_says_what_to_set(self):
        config.set_value(paths.engineer_config(), "memory.openviking", "url", "")
        config.set_value(paths.engineer_config(), "memory", "backend", "openviking")
        with self.assertRaises(openviking.OpenVikingError) as caught:
            openviking.settings()
        self.assertIn("[memory.openviking] url", str(caught.exception))


if __name__ == "__main__":
    import unittest

    unittest.main()

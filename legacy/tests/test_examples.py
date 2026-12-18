"""The examples are promises: each one must load, and do what examples/README.md says it does."""
from __future__ import annotations

import json
import os
import re
import shutil
import subprocess
import sys
import threading
import unittest
from http.server import BaseHTTPRequestHandler, HTTPServer

from harness import auth, config, paths, toml_compat
from tests import support

EXAMPLES = support.ROOT / "examples"


class ExampleFilesTest(unittest.TestCase):
    def test_the_readme_lists_exactly_the_examples_that_exist(self):
        listed = set(re.findall(r"\]\(([\w.-]+)\)", (EXAMPLES / "README.md").read_text(encoding="utf-8")))
        present = {path.name for path in EXAMPLES.iterdir() if path.name != "README.md"}
        self.assertEqual(listed, present)

    def test_every_toml_example_reads_the_same_with_both_parsers(self):
        examples = sorted(EXAMPLES.glob("*.toml"))
        self.assertGreaterEqual(len(examples), 4)
        for path in examples:
            text = path.read_text(encoding="utf-8")
            mini = toml_compat._MiniParser(text).parse()
            self.assertTrue(mini, path.name)
            if sys.version_info >= (3, 11):
                import tomllib
                self.assertEqual(mini, tomllib.loads(text), path.name)

    def test_the_shell_examples_are_executable_posix_shell(self):
        scripts = sorted(EXAMPLES.glob("*.sh"))
        self.assertGreaterEqual(len(scripts), 2)
        for path in scripts:
            self.assertTrue(os.access(str(path), os.X_OK), "%s is not executable" % path.name)
            proc = subprocess.run(["sh", "-n", str(path)], stderr=subprocess.PIPE)
            self.assertEqual(proc.returncode, 0, proc.stderr.decode("utf-8", "replace"))


class ProjectExampleTest(support.Sandbox):
    project = True

    def setUp(self) -> None:
        super().setUp()
        shutil.copy(str(EXAMPLES / "project-monorepo.toml"), str(self.repo / ".harness" / "project.toml"))
        self.commit("the monorepo contract")

    def check(self, *command: str) -> dict:
        return json.loads(self.run_cli("auth", "check", "--json", "--", *command).out)

    def verdicts(self) -> dict:
        results = json.loads(self.run_cli("dod", "check", "--json", "--no-run").out)["results"]
        return {item["id"]: item["status"] for item in results}

    def test_the_contract_loads_without_complaint(self):
        report = self.run_cli("doctor").out
        self.assertNotIn("FAIL", report)
        self.assertIn("shop", report)
        self.assertIn("verification gate: `make verify`", report)
        self.assertEqual(auth.load_policy(self.project_object(), refresh=True).problems, [])

    def test_the_operations_are_listed_and_the_irreversible_ones_say_so(self):
        listing = self.ok("tools").out
        for name in ("logs", "deploy-staging", "deploy-prod", "migrate-prod"):
            self.assertIn(name, listing)
        self.assertRegex(listing, r"deploy-prod\s.*needs approval: owner-decision")
        self.assertRegex(listing, r"migrate-prod\s.*needs approval: data-loss")
        self.assertNotRegex(listing, r"deploy-staging\s.*needs approval")

    def test_an_irreversible_operation_waits_for_the_human_and_a_reversible_one_does_not_ask(self):
        self.new_task("Ship the release", "--dod", "x")
        asked = self.run_cli("x", "deploy-prod")
        self.assertEqual(asked.code, auth.EXIT_ASK, asked)
        waiting = auth.pending(self.project_object())
        self.assertEqual([(r["scenario"], r["scope"].split("#")[0]) for r in waiting],
                         [("owner-decision", "prod-deploy")])

    def test_the_project_tripwires_catch_what_is_irreversible_here(self):
        shell = self.check("ssh", "deploy@prod-db-1", "uptime")
        self.assertEqual((shell["action"], shell["scenario"], shell["scope"].split("#")[0], shell["rule"]),
                         ("ask", "data-loss", "prod-hosts", "prod-shell"))
        mail = self.check("make", "send-campaign")
        self.assertEqual((mail["action"], mail["scenario"], mail["scope"].split("#")[0]),
                         ("ask", "external-message", "customers"))
        self.assertEqual(self.check("ssh", "deploy@staging-1", "uptime")["action"], "allow")
        self.assertEqual(self.check("make", "deploy", "ENV=staging")["action"], "allow")

    def test_each_layer_of_the_testing_ladder_applies_to_the_paths_it_covers(self):
        ladder = {"unit-api", "integration-api", "api-contract", "unit-web", "e2e", "api-docs"}
        self.new_task("Touch nothing yet", "--dod", "x")
        self.assertEqual({name for name, status in self.verdicts().items() if name in ladder and status != "skip"}, set())

        self.write("web/src/cart.js", "export const cart = [];\n")
        applies = {name for name, status in self.verdicts().items() if name in ladder and status != "skip"}
        self.assertEqual(applies, {"unit-web", "e2e"})

        self.write("api/handlers/orders.go", "package handlers\n")
        applies = {name for name, status in self.verdicts().items() if name in ladder and status != "skip"}
        self.assertEqual(applies, ladder)

    def test_a_migration_alone_calls_for_the_integration_layer_only(self):
        self.new_task("Add an index", "--dod", "x")
        self.write("migrations/0042_orders_index.sql", "create index orders_by_day on orders (day);\n")
        ladder = {"unit-api", "integration-api", "api-contract", "unit-web", "e2e", "api-docs"}
        applies = {name for name, status in self.verdicts().items() if name in ladder and status != "skip"}
        self.assertEqual(applies, {"integration-api"})


class EngineerExamplesTest(support.Sandbox):
    def adopt(self, name: str) -> dict:
        shutil.copy(str(EXAMPLES / name), str(paths.engineer_config()))
        return config.load_engineer(refresh=True)

    def test_the_backend_example_is_an_engineer_harness_accepts(self):
        engineer = self.adopt("engineer-backend.toml")
        self.assertEqual((engineer["engineer"]["name"], engineer["engineer"]["role"]), ("Ada", "backend engineer"))
        who = self.ok("whoami").out
        self.assertIn("Ada", who)
        self.assertIn("backend engineer", who)
        self.assertNotIn("FAIL", self.run_cli("doctor").out)
        route = self.ok("route").out
        self.assertRegex(route, r"flagship\s.*claude.*opus")
        self.assertRegex(route, r"flash\s.*claude.*haiku")

    def test_the_sre_example_is_a_different_and_stricter_engineer(self):
        engineer = self.adopt("engineer-sre.toml")
        self.assertEqual((engineer["engineer"]["id"], engineer["engineer"]["role"]), ("grace-buildbox", "SRE"))
        self.assertEqual(engineer["auth"]["auto_after"], 5)
        self.assertEqual(engineer["auth"]["approval_ttl_hours"], 1)
        self.assertEqual(engineer["retention"]["evidence_days"], 365)
        self.assertEqual((engineer["run"]["max_iterations"], engineer["run"]["time_limit"]), (4, "1h"))
        self.assertNotIn("FAIL", self.run_cli("doctor").out)
        self.assertRegex(self.ok("route", "debugger").out, r"flagship")
        self.assertRegex(self.ok("route", "coder").out, r"flash")
        self.assertRegex(self.ok("route").out, r"flash\s.*codex")

    def test_the_sre_needs_five_approvals_where_the_default_engineer_needs_three(self):
        self.adopt("engineer-sre.toml")
        self.assertEqual(auth.load_policy(None, refresh=True).threshold("data-loss"), 5)


class PolicyExampleTest(support.Sandbox):
    project = True

    def setUp(self) -> None:
        super().setUp()
        shutil.copy(str(EXAMPLES / "policy-strict.toml"), str(paths.policy_file()))
        self.policy = auth.load_policy(self.project_object(), refresh=True)

    def check(self, *command: str) -> dict:
        return json.loads(self.run_cli("auth", "check", "--json", "--", *command).out)

    def test_the_policy_loads_without_complaint(self):
        self.assertEqual(self.policy.problems, [])
        self.assertNotIn("FAIL", self.run_cli("doctor").out)
        self.assertNotIn("problem:", self.ok("auth", "policy").out)

    def test_publishing_is_refused_outright(self):
        verdict = self.check("npm", "publish")
        self.assertEqual((verdict["action"], verdict["scenario"]), ("deny", "publish"))
        listing = self.ok("auth", "policy").out
        self.assertRegex(listing, r"publish\s+deny\s.*never allowed")
        self.assertRegex(listing, r"publish\.registry\s+publish\s+deny")

    def test_money_never_becomes_a_standing_grant(self):
        self.assertEqual(self.policy.threshold("money"), 0)
        self.assertRegex(self.ok("auth", "policy").out, r"money\s+ask\s.*always asks")
        self.new_task("Pay the invoices", "--dod", "x")
        for number in range(1, 5):
            asked = self.run_cli("auth", "request", "money", "--what", "Pay invoice %d from the company account" % number,
                                 "--scope", "invoices")
            self.assertEqual(asked.code, auth.EXIT_ASK, asked)
            request = auth.pending(self.project_object())[0]["id"]
            self.assertEqual(self.human("auth", "approve", request).code, 0)
            used = self.run_cli("auth", "request", "money", "--what", "Pay invoice %d from the company account" % number,
                                "--scope", "invoices")
            self.assertEqual(used.code, 0, used)
        self.assertEqual(auth.grants(), [], "four approvals in a row, and it still asks every time")

    def test_the_scenario_of_our_own_asks_about_customer_exports(self):
        verdict = self.check("pg_dump", "--table", "customers", "shop")
        self.assertEqual((verdict["action"], verdict["scenario"], verdict["scope"].split("#")[0], verdict["rule"]),
                         ("ask", "customer-data", "export", "customer-export"))
        self.assertEqual(self.check("git", "commit", "-m", "note: pg_dump of customers is restricted")["action"], "allow",
                         "the rule is about running the dump, not about mentioning it")
        self.assertEqual(self.check("pg_dump", "--table", "products", "shop")["action"], "allow")
        self.assertEqual(self.policy.threshold("customer-data"), 0)

    def test_the_exemption_lets_the_sandbox_webhook_through(self):
        verdict = self.check("curl", "-X", "POST", "https://hooks.example.com/services/SANDBOX/abc", "-d", "hi")
        self.assertEqual((verdict["action"], verdict["rule"]), ("allow", "sandbox-webhook-ok"))

    def test_the_disabled_tripwire_is_off_here_and_on_by_default(self):
        webhook = ("curl", "-X", "POST", "https://hooks.slack.com/services/T0/B0/x", "-d", "hi")
        self.assertEqual(self.check(*webhook)["action"], "allow")
        paths.policy_file().unlink()
        auth.load_policy(self.project_object(), refresh=True)
        verdict = self.check(*webhook)
        self.assertEqual((verdict["action"], verdict["scenario"]), ("ask", "external-message"))


class _Catcher(BaseHTTPRequestHandler):
    received: list = []

    def do_POST(self):  # noqa: N802 - the name http.server looks for
        length = int(self.headers.get("Content-Length") or 0)
        type(self).received.append((self.path, self.headers.get("Content-Type"), self.rfile.read(length)))
        self.send_response(200)
        self.end_headers()
        self.wfile.write(b"ok")

    def log_message(self, *args) -> None:
        pass


class NotifyExamplesTest(support.Sandbox):
    project = True
    EVENT = {"kind": "approval", "title": "Approval needed: Data or history is destroyed (protected-branch)",
             "body": "git push --force origin main\nsaid \"now\"", "urgent": True, "engineer": "ada-test",
             "engineer_name": "Ada", "project": "demo", "task": "T-20260301-add-retry", "request": "R-20260301-a1b2c3",
             "at": "2026-03-01T10:00:00+00:00"}

    def environment(self, event: dict, **extra: str) -> dict:
        env = dict(os.environ)
        for key, value in event.items():
            env["HARNESS_EVENT_" + key.upper()] = ("true" if value else "false") if isinstance(value, bool) else str(value)
        env.update(extra)
        return env

    def run_example(self, name: str, event: dict, **extra: str):
        return subprocess.run([str(EXAMPLES / name)], input=json.dumps(event).encode("utf-8"),
                              stdout=subprocess.PIPE, stderr=subprocess.PIPE, env=self.environment(event, **extra))

    def catcher(self) -> str:
        _Catcher.received = []
        server = HTTPServer(("127.0.0.1", 0), _Catcher)
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        self.addCleanup(thread.join, 5)
        self.addCleanup(server.server_close)
        self.addCleanup(server.shutdown)
        return "http://127.0.0.1:%d/hooks/test" % server.server_address[1]

    @unittest.skipUnless(shutil.which("curl"), "the webhook example posts with curl")
    def test_the_webhook_example_posts_the_event_as_json(self):
        url = self.catcher()
        proc = self.run_example("notify-webhook.sh", self.EVENT, HARNESS_WEBHOOK_URL=url)
        self.assertEqual(proc.returncode, 0, proc.stderr.decode("utf-8", "replace"))
        (path, content_type, body), = _Catcher.received
        self.assertEqual((path, content_type), ("/hooks/test", "application/json"))
        text = json.loads(body.decode("utf-8"))["text"]
        self.assertTrue(text.startswith("[needs you] Approval needed: Data or history is destroyed"), text)
        self.assertIn("(Ada, demo)", text)
        self.assertIn("git push --force origin main\nsaid \"now\"", text, "quotes and newlines survive as JSON")

    @unittest.skipUnless(shutil.which("curl"), "the webhook example posts with curl")
    def test_the_webhook_example_marks_only_what_waits_for_the_human(self):
        url = self.catcher()
        calm = dict(self.EVENT, kind="done", title="Done: Add retry", urgent=False)
        self.assertEqual(self.run_example("notify-webhook.sh", calm, HARNESS_WEBHOOK_URL=url).returncode, 0)
        text = json.loads(_Catcher.received[0][2].decode("utf-8"))["text"]
        self.assertTrue(text.startswith("Done: Add retry"), text)

    def test_the_webhook_example_refuses_to_run_without_its_url(self):
        env = self.environment(self.EVENT)
        env.pop("HARNESS_WEBHOOK_URL", None)
        proc = subprocess.run([str(EXAMPLES / "notify-webhook.sh")], input=b"{}", stdout=subprocess.PIPE,
                              stderr=subprocess.PIPE, env=env)
        self.assertNotEqual(proc.returncode, 0)
        self.assertIn("HARNESS_WEBHOOK_URL", proc.stderr.decode("utf-8", "replace"))

    def fake_notifier(self, name: str) -> tuple:
        """A stand-in for the desktop notifier, first on PATH, that writes down what it was asked to show."""
        bin_dir, seen = self.tmp / "fakebin", self.tmp / ("%s.seen" % name)
        bin_dir.mkdir(exist_ok=True)
        script = bin_dir / name
        script.write_text("#!/bin/sh\nprintf '%%s|%%s|%%s\\n' \"${HARNESS_NOTIFY_TITLE:-}\" \"${HARNESS_NOTIFY_BODY:-}\" \"$*\" > %s\n"
                          % seen, encoding="utf-8")
        script.chmod(0o755)
        return "%s:/usr/bin:/bin" % bin_dir, seen

    def test_the_desktop_example_shows_the_title_and_where_it_happened(self):
        path, seen = self.fake_notifier("osascript")
        proc = self.run_example("notify-desktop.sh", self.EVENT, PATH=path)
        self.assertEqual(proc.returncode, 0, proc.stderr.decode("utf-8", "replace"))
        title, body, _arguments = seen.read_text(encoding="utf-8").rstrip("\n").split("|", 2)
        self.assertEqual(title, "harness: Approval needed: Data or history is destroyed (protected-branch)")
        self.assertEqual(body, "demo T-20260301-add-retry")

    @unittest.skipUnless(shutil.which("curl"), "the webhook example posts with curl")
    def test_harness_itself_reaches_the_human_through_the_example(self):
        url = self.catcher()
        config.set_value(paths.engineer_config(), "notify", "command",
                         "HARNESS_WEBHOOK_URL=%s %s" % (url, EXAMPLES / "notify-webhook.sh"))
        self.new_task("Rotate the signing key", "--due", "30m", "--dod", "x")
        self.ok("task", "block", "--reason", "The new key is in the vault only the owner can open",
                "--need", "paste the key id")
        texts = [json.loads(body.decode("utf-8"))["text"] for _path, _type, body in _Catcher.received]
        self.assertEqual(len(texts), 1, texts)
        self.assertTrue(texts[0].startswith("[needs you] "), "a block on a task short of time is urgent: %r" % texts[0])
        self.assertIn("(Ada, demo)", texts[0])
        self.assertIn("paste the key id", texts[0])


if __name__ == "__main__":
    unittest.main()

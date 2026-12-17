"""The command line as a contract: exit codes scripts can branch on, and the everyday commands end to end."""
from __future__ import annotations

import json
import os
import subprocess
import sys
from pathlib import Path

import harness
from harness import auth, config, evidence, leases, paths
from tests import support


class ExitCodeTest(support.Sandbox):
    project = True

    def test_zero_is_done_one_is_an_error_two_is_not_done(self):
        self.assertEqual(self.run_cli("whoami").code, 0)
        error = self.run_cli("task", "show", "T-no-such-task")
        self.assertEqual(error.code, 1)
        self.assertTrue(error.err.startswith("harness: "), error.err)
        self.new_task("Open work", "--dod", "x")
        self.assertEqual(self.run_cli("dod", "check").code, 2)

    def test_three_is_waiting_for_the_human_and_four_is_denied(self):
        asked = self.run_cli("auth", "request", "publish", "--what", "Publish 1.0 to the registry")
        self.assertEqual(asked.code, 3)
        request = auth.pending(self.project_object())[0]["id"]
        self.assertEqual(self.run_cli("auth", "show", request).code, 3)
        self.human("auth", "deny", request)
        self.assertEqual(self.run_cli("auth", "show", request).code, 4)

    def test_a_usage_error_is_64_so_it_is_never_mistaken_for_not_done(self):
        for argv in (["no-such-command"], ["task"], ["task", "new"], ["done"], ["dod", "waive", "D1"],
                     ["auth", "request"], ["task", "new", "x", "--no-such-flag"]):
            with self.subTest(argv=argv):
                result = self.run_cli(*argv)
                self.assertEqual(result.code, 64, result)
                self.assertIn("usage:", result.out + result.err)

    def test_auth_check_answers_by_exit_code_without_filing_anything(self):
        self.assertEqual(self.run_cli("auth", "check", "--", "make", "test").code, 0)
        risky = self.run_cli("auth", "check", "--", "git", "push", "--force", "origin", "main")
        self.assertEqual(risky.code, 3)
        self.assertIn("data-loss", risky.out)
        self.assertEqual(self.run_cli("auth", "check", "--", "harness", "auth", "approve", "R-1").code, 4)
        self.assertEqual(auth.pending(self.project_object()), [])


class EntryPointTest(support.Sandbox):
    project = True

    def test_no_arguments_prints_the_overview(self):
        result = self.run_cli()
        self.assertEqual(result.code, 0)
        self.assertIn("usage: harness [-C <dir>] <command>", result.out)
        self.assertIn(harness.__version__, result.out)

    def test_version(self):
        for argv in (["--version"], ["version"]):
            self.assertEqual(self.ok(*argv).out.strip(), "harness %s" % harness.__version__)

    def test_dash_c_runs_as_if_started_in_that_directory(self):
        task = self.new_task("Add retry", "--dod", "x")
        os.chdir(str(self.tmp))
        self.assertEqual(self.run_cli("task", "list").code, 1, "outside a repository there is no project")
        listed = self.ok("-C", str(self.repo), "task", "list")
        self.assertIn(task, listed.out)

    def test_a_subdirectory_belongs_to_the_repository_around_it(self):
        task = self.new_task("Add retry", "--dod", "x")
        (self.repo / "services" / "api").mkdir(parents=True)
        os.chdir(str(self.repo / "services" / "api"))
        self.assertIn(task, self.ok("brief").out)

    def test_the_module_can_be_run_without_the_launcher(self):
        env = dict(os.environ, PYTHONPATH=str(support.SRC))
        proc = subprocess.run([sys.executable, "-m", "harness", "--version"], env=env, stdout=subprocess.PIPE)
        self.assertEqual(proc.stdout.decode().strip(), "harness %s" % harness.__version__)

    def test_the_launcher_works_from_any_directory_and_through_a_symlink(self):
        link = self.tmp / "bin" / "harness"
        link.parent.mkdir()
        link.symlink_to(support.LAUNCHER)
        proc = subprocess.run([sys.executable, str(link), "self", "path"], cwd=str(self.tmp), stdout=subprocess.PIPE)
        self.assertEqual(proc.stdout.decode().strip(), str(support.ROOT))

    def test_an_interrupted_command_exits_quietly(self):
        result = self.launch("prove", "--", "sh", "-c", "kill -INT $PPID; sleep 5")
        self.assertNotIn("Traceback", result.err)


class SetupAndInitTest(support.Sandbox):
    engineer = False

    def test_setup_creates_an_engineer_and_running_it_again_keeps_everything(self):
        self.ok("setup", "--name", "Grace", "--role", "SRE", "--focus", "linux, observability", "--language", "zh-CN")
        who = self.ok("whoami").out
        for expected in ("Grace", "SRE", "linux, observability", "zh-CN"):
            self.assertIn(expected, who)
        (self.home / "memory" / "note.md").write_text("---\nname: note\ntype: user\n---\nkept\n", encoding="utf-8")
        before = (self.home / "engineer.toml").read_bytes()
        again = self.ok("setup", "--name", "Someone Else")
        self.assertIn("kept ", again.out)
        self.assertIn("--force", again.out)
        self.assertEqual((self.home / "engineer.toml").read_bytes(), before)
        self.assertTrue((self.home / "memory" / "note.md").exists())

    def test_the_engineer_home_is_private(self):
        self.ok("setup", "--name", "Grace")
        self.assertEqual(self.home.stat().st_mode & 0o077, 0)

    def test_two_homes_are_two_engineers(self):
        self.ok("setup", "--name", "Grace", "--role", "SRE")
        second = {"HARNESS_HOME": str(self.tmp / "second")}
        self.ok("setup", "--name", "Linus", "--role", "kernel engineer", env=second)
        self.assertIn("Grace", self.ok("whoami").out)
        other = self.ok("whoami", env=second).out
        self.assertIn("Linus", other)
        self.assertNotIn("Grace", other)
        ids = {[line for line in (home / "engineer.toml").read_text(encoding="utf-8").splitlines()
                 if line.startswith("id = ")][0] for home in (self.home, self.tmp / "second")}
        self.assertEqual(len(ids), 2, "two engineers on one machine must not share an id")

    def test_init_finds_the_projects_own_gate(self):
        self.ok("setup", "--name", "Grace")
        cases = {
            "Makefile": ("verify:\n\t@true\ntest:\n\t@true\n", "make verify"),
            "package.json": (json.dumps({"scripts": {"test": "vitest run"}}), "npm run test"),
            "Cargo.toml": ("[package]\nname = \"x\"\n", "cargo test"),
            "go.mod": ("module example.com/x\n", "go test ./..."),
        }
        for index, (filename, (content, expected)) in enumerate(cases.items()):
            with self.subTest(file=filename):
                self.repo = self.tmp / ("repo%d" % index)
                self._build_repo("", adopt=False, remote=False)
                self.write(filename, content)
                out = self.ok("init").out
                self.assertIn(expected, out)
                config_text = (self.repo / ".harness" / "project.toml").read_text(encoding="utf-8")
                self.assertIn('verify = "%s"' % expected, config_text)

    def test_init_without_a_recognisable_gate_says_so_and_skips_the_item(self):
        self.ok("setup", "--name", "Grace")
        self.repo = self.tmp / "plain"
        self._build_repo("", adopt=False, remote=False)
        out = self.ok("init").out
        self.assertIn("Nothing detected: set `verify` under `[gates]` in `.harness/project.toml`", out)
        self.new_task("Work", "--dod", "x")
        verdicts = {item["id"]: item for item in json.loads(self.run_cli("dod", "check", "--json").out)["results"]}
        self.assertEqual(verdicts["verify"]["status"], "skip")

    def test_init_does_not_overwrite_an_adopted_repository(self):
        self.ok("setup", "--name", "Grace")
        self.make_repo()
        before = (self.repo / ".harness" / "project.toml").read_bytes()
        result = self.run_cli("init", "--verify", "false")
        self.assertNotEqual(result.code, 0)
        self.assertEqual((self.repo / ".harness" / "project.toml").read_bytes(), before)

    def test_a_command_that_needs_an_engineer_says_how_to_create_one(self):
        self.repo = self.tmp / "fresh"
        self._build_repo("", adopt=False, remote=False)
        result = self.run_cli("init")
        self.assertEqual(result.code, 0, "a repository can be adopted before the engineer is set up")
        self.assertEqual(self.run_cli("doctor").code, 1)
        self.assertIn("harness setup", self.run_cli("doctor").out)


class EngineerHomeIsNoProjectTest(support.Sandbox):
    """`cd ~ && harness init` would put a project's files among the engineer's own, in ~/.harness."""

    engineer = False

    def setUp(self):
        super().setUp()
        self.user = Path(os.environ["HOME"])
        os.environ.pop("HARNESS_HOME")  # the default home: ~/.harness
        self.ok("setup", "--name", "Grace")
        self.default = self.user / ".harness"

    def files(self) -> dict:
        return {path.relative_to(self.user).as_posix(): (path.read_bytes() if path.is_file() else None)
                for path in self.user.rglob("*")}

    def refuses_init(self, env: dict | None = None) -> None:
        before = self.files()
        result = self.run_cli("init", env=env)
        self.assertEqual(result.code, 1, result)
        self.assertIn("is the engineer home (identity, policy, memory), not a project: cd into a repository and run "
                      "`harness init` there", result.err)
        self.assertEqual(self.files(), before, "nothing is written")

    def test_init_in_the_home_directory_refuses_and_writes_nothing(self):
        os.chdir(str(self.user))
        self.refuses_init()
        self.assertFalse((self.default / "project.toml").exists())

    def test_a_home_directory_kept_in_git_is_refused_too(self):
        self.git("init", "-q", "-b", "main", ".", cwd=self.user)  # dotfiles
        os.chdir(str(self.user))
        self.refuses_init()
        self.assertIsNone(paths.find_project(self.user))

    def test_an_engineer_home_set_inside_a_repository_is_refused(self):
        self.repo = self.tmp / "repo"
        self._build_repo("", adopt=False, remote=False)
        env = {"HARNESS_HOME": str(self.repo / ".harness")}
        self.ok("setup", "--name", "Linus", env=env)
        before = (self.repo / ".harness" / "engineer.toml").read_bytes()
        result = self.run_cli("init", env=env)
        self.assertEqual(result.code, 1, result)
        self.assertIn("is the engineer home", result.err)
        self.assertFalse((self.repo / ".harness" / "project.toml").exists())
        self.assertEqual((self.repo / ".harness" / "engineer.toml").read_bytes(), before)

    def test_the_engineer_home_is_never_found_as_a_project(self):
        # What an older harness left after `cd ~ && harness init`.
        (self.default / "project.toml").write_text('[project]\nid = "home"\n', encoding="utf-8")
        notes = self.user / "notes"
        notes.mkdir()
        self.assertIsNone(paths.find_project(notes), "walking up from a directory outside any repository")
        self.assertIsNone(paths.find_project(self.user))
        os.chdir(str(notes))
        result = self.run_cli("task", "list")
        self.assertEqual(result.code, 1)
        self.assertIn("not inside a project", result.err)

    def test_the_comparison_is_between_real_paths(self):
        (self.default / "project.toml").write_text('[project]\nid = "home"\n', encoding="utf-8")
        link = self.tmp / "link-to-home"
        link.symlink_to(self.user)
        self.assertIsNone(paths.find_project(link))
        self.assertIsNone(paths.find_project(link / "notes"))
        os.environ["HARNESS_PROJECT"] = str(link)
        self.assertIsNone(paths.find_project())
        os.environ.pop("HARNESS_PROJECT")
        os.environ["HARNESS_HOME"] = str(link / ".harness")  # the same home, spelled through the link
        os.chdir(str(self.user))
        self.refuses_init()

    def test_init_still_works_in_a_directory_below_the_home(self):
        self.repo = self.user / "src" / "shop"
        self._build_repo("", adopt=False, remote=False)
        self.ok("init", "--verify", "true")
        self.assertTrue((self.repo / ".harness" / "project.toml").is_file())
        self.assertEqual(paths.find_project(self.repo).root, self.repo)


class DoctorTest(support.Sandbox):
    project = True

    def test_a_healthy_setup_has_no_failures(self):
        result = self.run_cli("doctor")
        self.assertEqual(result.code, 0, result)
        self.assertIn("0 failure(s)", result.out)

    def test_a_broken_policy_is_a_failure(self):
        paths.policy_file().write_text("not = = toml\n", encoding="utf-8")
        result = self.run_cli("doctor")
        self.assertEqual(result.code, 1)
        self.assertIn("policy.toml", result.out)

    def test_a_broken_project_file_is_a_failure(self):
        (self.repo / ".harness" / "project.toml").write_text("[gates\nverify = \n", encoding="utf-8")
        result = self.run_cli("doctor")
        self.assertEqual(result.code, 1)
        self.assertIn("project.toml", result.out)

    def test_an_unreadable_record_of_approvals_is_a_failure_that_says_what_it_costs(self):
        paths.auth_state().write_text("{not json", encoding="utf-8")
        result = self.run_cli("doctor")
        self.assertEqual(result.code, 1)
        self.assertIn("FAIL the record of approvals cannot be read", result.out)
        self.assertIn("every action that needs one is refused", result.out)
        self.assertIn("auth.json", result.out)

    def test_a_grant_that_holds_in_every_project_is_pointed_out(self):
        self.assertNotIn("hold in every project", self.run_cli("doctor").out)
        self.assertEqual(self.human("auth", "grant", "external-message", "--scope", "email").code, 0)
        self.assertNotIn("hold in every project", self.run_cli("doctor").out, "a grant for this project is ordinary")
        granted = self.human("auth", "grant", "publish", "--scope", "package-registry", "--all-projects")
        self.assertEqual(granted.code, 0, granted)
        out = self.run_cli("doctor").out
        self.assertIn("WARN 1 standing grant(s) hold in every project", out)
        self.assertIn("harness auth revoke", out)

    def test_a_damaged_task_record_is_a_failure_that_names_the_record(self):
        task = self.new_task("Add retry", "--dod", "x")
        record = self.repo / ".harness" / "tasks" / task / "task.json"
        for damage, said in (("{broken", "task.json"), (json.dumps({"id": task}), "is not a task record")):
            with self.subTest(damage=damage):
                record.write_text(damage, encoding="utf-8")
                result = self.run_cli("doctor")
                self.assertEqual(result.code, 1, result)
                (line,) = [text for text in result.out.splitlines() if "FAIL" in text]
                self.assertIn(said, line)
                self.assertIn("from git", line, "the fix is the record, not the project file")
                self.assertNotIn("fix .harness/project.toml", line)

    def test_it_says_where_the_human_answers(self):
        self.assertIn("the human answers at their own terminal, in the chat", self.run_cli("doctor").out)
        config.set_value(paths.engineer_config(), "auth", "chat_approval", False)
        out = self.run_cli("doctor").out
        self.assertIn("chat approval is off", out)
        self.assertIn("or through: test", out, "the bridge the sandbox registers")

    def test_both_the_plugin_and_the_user_hooks_installed_is_called_out(self):
        claude = Path(os.environ["HOME"]) / ".claude"
        (claude / "plugins").mkdir(parents=True)
        self.ok("integrate", "claude")
        (claude / "plugins" / "installed_plugins.json").write_text(
            json.dumps({"version": 2, "plugins": {"harness@harness": [{"scope": "user"}]}}), encoding="utf-8")
        out = self.run_cli("doctor").out
        self.assertIn("twice", out)


class OperationsTest(support.Sandbox):
    """`harness tools` and `harness x`: the organization's operations behind one entry."""

    project = True

    def setUp(self):
        super().setUp()
        with open(str(self.repo / ".harness" / "project.toml"), "a", encoding="utf-8") as handle:
            handle.write('\n[tools.say-hi]\nrun = "echo hello from the tool"\nabout = "Print a greeting"\n\n'
                         '[tools.wipe-cache]\nrun = "echo wiping"\nabout = "Drop the shared cache"\n'
                         'scenario = "data-loss"\nscope = "shared-cache"\n\n'
                         '[tools.fails]\nrun = "sh -c \'exit 5\'"\n')

    def test_operations_are_discoverable(self):
        out = self.ok("tools").out
        self.assertIn("say-hi", out)
        self.assertIn("Print a greeting", out)
        self.assertIn("[needs approval: data-loss]", out)

    def test_an_operation_runs_recorded_and_returns_its_exit_code(self):
        result = self.launch("x", "say-hi")
        self.assertEqual(result.code, 0)
        self.assertIn("hello from the tool", result.out)
        self.assertEqual(evidence.entries(self.project_object())[-1]["label"], "x-say-hi")
        self.assertEqual(self.launch("x", "fails").code, 5)

    def test_extra_arguments_are_passed_through_safely(self):
        result = self.launch("x", "say-hi", "--", "and; echo INJECTED")
        self.assertIn("hello from the tool and; echo INJECTED", result.out)

    def test_an_irreversible_operation_waits_for_the_human(self):
        waiting = self.launch("x", "wipe-cache")
        self.assertEqual(waiting.code, 3)
        self.assertNotIn("wiping", waiting.out)
        request = auth.pending(self.project_object())[0]
        self.assertEqual((request["scenario"], request["scope"].split("#")[0]), ("data-loss", "shared-cache"))
        self.human("auth", "approve", request["id"])
        approved = self.launch("x", "wipe-cache")
        self.assertEqual(approved.code, 0)
        self.assertIn("wiping", approved.out)

    def test_an_unknown_operation_points_at_the_list(self):
        result = self.run_cli("x", "launch-rocket")
        self.assertEqual(result.code, 1)
        self.assertIn("harness tools", result.err)


class EnvironmentTest(support.Sandbox):
    """Leases and gc: what a task started is given back when the task ends."""

    project = True

    def test_a_task_cannot_close_while_it_still_holds_something(self):
        task = self.new_task("Load test", "--dod", "x")
        scratch = self.tmp / "scratch-data"
        scratch.mkdir()
        self.ok("lease", "add", "path", str(scratch), "--note", "generated fixtures")
        verdicts = {item["id"]: item for item in json.loads(self.run_cli("dod", "check", "--json").out)["results"]}
        self.assertEqual(verdicts["leases"]["status"], "fail")
        self.assertIn("harness gc --task %s" % task, verdicts["leases"]["detail"])
        self.ok("gc", "--task", task)
        self.assertFalse(scratch.exists())
        verdicts = {item["id"]: item for item in json.loads(self.run_cli("dod", "check", "--json").out)["results"]}
        self.assertEqual(verdicts["leases"]["status"], "pass")

    def test_gc_dry_run_only_reports(self):
        task = self.new_task("Load test", "--dod", "x")
        scratch = self.tmp / "scratch-data"
        scratch.mkdir()
        self.ok("lease", "add", "path", str(scratch))
        out = self.ok("gc", "--task", task, "--dry-run").out
        self.assertIn(str(scratch), out)
        self.assertTrue(scratch.exists())

    def test_a_started_process_is_stopped_when_the_task_gives_it_back(self):
        task = self.new_task("Run a dev server", "--dod", "x")
        server = subprocess.Popen(["sleep", "300"])
        self.addCleanup(server.kill)
        self.ok("lease", "add", "process", str(server.pid), "--note", "dev server")
        self.ok("gc", "--task", task)
        self.assertIsNotNone(server.wait(timeout=10))
        self.assertEqual(leases.held_for(self.project_object(), task), [])

    def test_gc_keeps_evidence_for_ninety_days_whatever_the_configuration_says(self):
        config.set_value(paths.engineer_config(), "retention", "evidence_days", 7)  # below the floor: not honoured
        with self.at("2026-01-01T00:00:00Z"):
            self.ok("verify")
            evidence_id = evidence.entries(self.project_object())[-1]["id"]
        with self.at("2026-03-25T00:00:00Z"):  # 83 days later
            self.ok("gc")
            self.assertIsNotNone(evidence.locate(self.project_object(), evidence_id))
        with self.at("2026-04-05T00:00:00Z"):  # 94 days later
            out = self.ok("gc").out
            self.assertIsNone(evidence.locate(self.project_object(), evidence_id))
            self.assertIn("evidence", out)

    def test_a_longer_retention_is_honoured(self):
        config.set_value(paths.engineer_config(), "retention", "evidence_days", 365)
        with self.at("2026-01-01T00:00:00Z"):
            self.ok("verify")
            evidence_id = evidence.entries(self.project_object())[-1]["id"]
        with self.at("2026-07-01T00:00:00Z"):
            self.ok("gc")
            self.assertIsNotNone(evidence.locate(self.project_object(), evidence_id))


class JournalViewsTest(support.Sandbox):
    project = True

    def test_retro_reports_what_happened(self):
        self.new_task("Add retry", "--dod", "Retries proven")
        self.hook("stop")
        self.ok("checkpoint", "-m", "did it")
        self.ok("dod", "attest", "D1", "--evidence", "ran it")
        self.commit("work")
        self.ok("done", "--summary", "Retries added and proven")
        out = self.ok("retro").out
        for expected in ("Tasks: 1 opened, 1 done", "Stop gate: 1 refusal(s)", "Verification: 1 recorded run(s), 0 failed"):
            self.assertIn(expected, out)

    def test_evidence_can_be_listed_and_read_back(self):
        self.launch("prove", "--label", "probe", "--", "sh", "-c", "seq 1 500; echo the-last-line")
        listing = self.ok("evidence", "list").out
        evidence_id = evidence.entries(self.project_object())[-1]["id"]
        self.assertIn(evidence_id, listing)
        shown = self.ok("evidence", "show", evidence_id).out
        self.assertIn("%s PASS" % evidence_id, shown)
        self.assertIn("label: probe", shown)
        self.assertIn("\nthe-last-line\n", shown)
        self.assertNotIn("\n17\n", shown, "by default only the end of the output is printed")
        full = self.ok("evidence", "show", evidence_id, "--log").out
        self.assertIn("\n17\n", full)

    def test_a_lesson_that_recurs_becomes_a_check_every_task_must_pass(self):
        self.ok("lesson", "add", "Forgot to regenerate the API docs after changing a handler")
        self.ok("lesson", "add", "--same", "L-1", "Again: docs not regenerated")
        self.ok("lesson", "promote", "L-1", "--check", "test -f docs/api.md")
        self.new_task("Change a handler", "--dod", "x")
        verdicts = json.loads(self.run_cli("dod", "check", "--json").out)["results"]
        promoted = [item for item in verdicts if item["source"] == "project"]
        self.assertEqual(len(promoted), 1)
        self.assertEqual(promoted[0]["status"], "fail")


if __name__ == "__main__":
    import unittest

    unittest.main()

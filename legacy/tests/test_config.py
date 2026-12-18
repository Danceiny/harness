"""Configuration and bootstrap: defaults and overlays, in-place edits, gate detection, adoption."""
from __future__ import annotations

import json
import tempfile
from pathlib import Path

from tests import support
from harness import bootstrap, config, paths, toml_compat, util

try:  # Python >= 3.11
    import tomllib
except ImportError:  # Python 3.9 / 3.10
    tomllib = None


def read_both(test, text: str) -> dict:
    parsed = toml_compat._MiniParser(text).parse()
    if tomllib is not None:
        test.assertEqual(tomllib.loads(text), parsed)
    return parsed


class DeepMergeTest(support.Sandbox):
    engineer = False

    def test_nested_tables_merge_and_the_overlay_wins(self):
        base = {"a": {"x": 1, "y": 2}, "b": 1}
        merged = config.deep_merge(base, {"a": {"y": 20, "z": 30}, "c": 3})
        self.assertEqual(merged, {"a": {"x": 1, "y": 20, "z": 30}, "b": 1, "c": 3})

    def test_lists_and_scalars_are_replaced_not_combined(self):
        merged = config.deep_merge({"focus": ["api"], "t": {"k": 1}}, {"focus": ["ui"], "t": "flat"})
        self.assertEqual(merged, {"focus": ["ui"], "t": "flat"})

    def test_neither_input_is_changed_or_shared_with_the_result(self):
        base, overlay = {"a": {"list": [1]}}, {"b": {"list": [2]}}
        merged = config.deep_merge(base, overlay)
        merged["a"]["list"].append(9)
        merged["b"]["list"].append(9)
        self.assertEqual(base, {"a": {"list": [1]}})
        self.assertEqual(overlay, {"b": {"list": [2]}})

    def test_an_empty_overlay_gives_a_copy_of_the_base(self):
        self.assertEqual(config.deep_merge({"a": 1}, None), {"a": 1})


class EngineerConfigTest(support.Sandbox):
    engineer = False  # no engineer.toml yet

    def write_engineer(self, text: str) -> None:
        paths.engineer_config().parent.mkdir(parents=True, exist_ok=True)
        paths.engineer_config().write_text(text, encoding="utf-8")
        support.reset_caches()

    def test_without_a_file_the_defaults_apply(self):
        loaded = config.load_engineer()
        self.assertTrue(loaded["engineer"]["id"])
        self.assertEqual(loaded["engineer"]["name"], loaded["engineer"]["id"])
        self.assertEqual(loaded["engineer"]["role"], "fullstack")
        self.assertEqual(loaded["retention"]["evidence_days"], 90)
        self.assertEqual(loaded["report"]["lead_max_chars"], 240)
        self.assertEqual(loaded["inbox"]["max_chars"], 4000)
        self.assertEqual(loaded["tiers"]["flagship"], {"agent": "claude", "model": "opus"})

    def test_the_file_overlays_the_defaults(self):
        self.write_engineer('[engineer]\nid = "ada"\nname = "Ada"\n\n[report]\nlead_max_chars = 100\n')
        loaded = config.load_engineer()
        self.assertEqual((loaded["engineer"]["id"], loaded["engineer"]["name"]), ("ada", "Ada"))
        self.assertEqual(loaded["report"]["lead_max_chars"], 100)
        self.assertEqual(loaded["report"]["max_chars"], 6000)

    def test_a_broken_file_is_reported_with_its_path(self):
        self.write_engineer("[engineer\nid = 1\n")
        with self.assertRaises(util.HarnessError) as caught:
            config.load_engineer()
        self.assertIn(str(paths.engineer_config()), str(caught.exception))

    def test_evidence_is_kept_at_least_ninety_days_whatever_the_file_says(self):
        for written, kept in (("30", 90), ("0", 90), ("-5", 90), ("365", 365), ('"ninety"', 90)):
            with self.subTest(written=written):
                self.write_engineer("[retention]\nevidence_days = %s\n" % written)
                self.assertEqual(config.load_engineer()["retention"]["evidence_days"], kept)
        self.assertEqual(config.EVIDENCE_FLOOR_DAYS, 90)


class SetValueTest(support.Sandbox):
    engineer = False
    ORIGINAL = ("# Who this engineer is.\n\n[engineer]\nid = \"ada\"   # keep this comment\nname = \"Ada\"\n\n"
                "[retention]\n# raise it if you need more\nevidence_days = 90\n\n[memory]\nbackend = \"auto\"\n")

    def setUp(self):
        super().setUp()
        self.path = self.tmp / "engineer.toml"
        self.path.write_text(self.ORIGINAL, encoding="utf-8")

    def lines(self) -> list:
        return self.path.read_text(encoding="utf-8").split("\n")

    def test_an_existing_key_is_replaced_in_place(self):
        config.set_value(self.path, "retention", "evidence_days", 120)
        expected = self.ORIGINAL.split("\n")
        expected[expected.index("evidence_days = 90")] = "evidence_days = 120"
        self.assertEqual(self.lines(), expected)
        self.assertEqual(read_both(self, self.path.read_text(encoding="utf-8"))["retention"], {"evidence_days": 120})

    def test_a_new_key_joins_the_end_of_its_table(self):
        config.set_value(self.path, "engineer", "role", "backend")
        expected = self.ORIGINAL.split("\n")
        expected.insert(expected.index('name = "Ada"') + 1, 'role = "backend"')
        self.assertEqual(self.lines(), expected)
        self.assertEqual(read_both(self, self.path.read_text(encoding="utf-8"))["engineer"],
                         {"id": "ada", "name": "Ada", "role": "backend"})

    def test_a_new_table_is_appended_at_the_end(self):
        config.set_value(self.path, "report", "max_highlights", 5)
        text = self.path.read_text(encoding="utf-8")
        self.assertEqual(text, self.ORIGINAL + "\n[report]\nmax_highlights = 5\n")
        self.assertEqual(read_both(self, text)["report"], {"max_highlights": 5})

    def test_values_are_written_as_toml(self):
        config.set_value(self.path, "engineer", "focus", ["api", "中文", "C:\\tmp"])
        config.set_value(self.path, "engineer", "bio", 'Says "hi"\nand leaves')
        config.set_value(self.path, "memory", "recall_in_brief", False)
        parsed = read_both(self, self.path.read_text(encoding="utf-8"))
        self.assertEqual(parsed["engineer"]["focus"], ["api", "中文", "C:\\tmp"])
        self.assertEqual(parsed["engineer"]["bio"], 'Says "hi"\nand leaves')
        self.assertIs(parsed["memory"]["recall_in_brief"], False)

    def test_a_key_that_only_shares_a_prefix_is_not_touched(self):
        self.path.write_text("[report]\nmax_chars_extra = 1\nmax_chars = 2\n", encoding="utf-8")
        config.set_value(self.path, "report", "max_chars", 9)
        self.assertEqual(self.path.read_text(encoding="utf-8"), "[report]\nmax_chars_extra = 1\nmax_chars = 9\n")

    def test_a_commented_out_key_is_left_as_a_comment(self):
        self.path.write_text("[notify]\n# command = \"say done\"\n", encoding="utf-8")
        config.set_value(self.path, "notify", "command", "notify-send")
        self.assertEqual(self.path.read_text(encoding="utf-8"),
                         "[notify]\n# command = \"say done\"\ncommand = \"notify-send\"\n")

    def test_a_table_header_with_a_comment_is_still_that_table(self):
        self.path.write_text("[retention]  # kept for audits\nevidence_days = 90\n", encoding="utf-8")
        config.set_value(self.path, "retention", "evidence_days", 180)
        text = self.path.read_text(encoding="utf-8")
        self.assertEqual(text, "[retention]  # kept for audits\nevidence_days = 180\n")
        self.assertEqual(read_both(self, text), {"retention": {"evidence_days": 180}})

    def test_a_missing_file_is_created(self):
        fresh = self.tmp / "new.toml"
        config.set_value(fresh, "retention", "evidence_days", 120)
        self.assertEqual(fresh.read_text(encoding="utf-8"), "[retention]\nevidence_days = 120\n")

    def test_the_file_is_readable_by_its_owner_only(self):
        self.path.chmod(0o644)
        config.set_value(self.path, "retention", "evidence_days", 120)
        self.assertEqual(self.path.stat().st_mode & 0o777, 0o600)

    def test_the_next_load_sees_the_new_value(self):
        engineer = paths.engineer_config()
        engineer.parent.mkdir(parents=True, exist_ok=True)
        engineer.write_text("[report]\nlead_max_chars = 100\n", encoding="utf-8")
        self.assertEqual(config.load_engineer()["report"]["lead_max_chars"], 100)
        config.set_value(engineer, "report", "lead_max_chars", 50)
        self.assertEqual(config.load_engineer()["report"]["lead_max_chars"], 50)


class ProjectConfigTest(support.Sandbox):
    engineer = False

    def project_with(self, text: str):
        root = Path(tempfile.mkdtemp(dir=str(self.tmp)))
        (root / ".harness").mkdir()
        (root / ".harness" / "project.toml").write_text(text, encoding="utf-8")
        return paths.Project(root)

    def test_a_project_file_overlays_the_project_defaults(self):
        project = self.project_with('[gates]\nverify = "make test"\n')
        loaded = config.load_project(project)
        self.assertEqual(loaded["gates"], {"verify": "make test", "timeout_minutes": 30})
        self.assertEqual(loaded["state"]["dir"], ".harness/tasks")
        self.assertEqual(loaded["dod"], {"disable": [], "item": []})

    def test_the_state_directory_must_stay_inside_the_workspace(self):
        for written in ("/var/state", "../elsewhere", "state/../../x"):
            with self.subTest(dir=written):
                project = self.project_with('[state]\ndir = "%s"\n' % written)
                with self.assertRaises(util.HarnessError):
                    config.load_project(project)

    def test_a_state_directory_inside_the_workspace_is_cleaned_of_slashes(self):
        project = self.project_with('[state]\ndir = "work/state/"\n')
        self.assertEqual(config.load_project(project)["state"]["dir"], "work/state")


class DetectGateTest(support.Sandbox):
    engineer = False

    def tree(self, files: dict) -> Path:
        root = Path(tempfile.mkdtemp(dir=str(self.tmp)))
        for name, text in files.items():
            path = root / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(text, encoding="utf-8")
        return root

    def gate(self, files: dict) -> str:
        return bootstrap.detect_gate(self.tree(files))[0]

    def package(self, **scripts) -> str:
        return json.dumps({"name": "app", "scripts": scripts})

    def test_makefile_targets_are_tried_in_the_order_verify_check_test_ci(self):
        cases = [
            ("build:\n\tcc\ntest:\n\tcc\ncheck: test\nverify: check\n", "make verify"),
            ("test:\n\trun\ncheck:\n\tlint\n", "make check"),
            ("ci:\n\tall\ntest:\n\trun\n", "make test"),
            ("ci:\n\tall\n", "make ci"),
        ]
        for makefile, expected in cases:
            with self.subTest(expected=expected):
                self.assertEqual(self.gate({"Makefile": makefile}), expected)

    def test_the_reason_names_the_makefile_target(self):
        command, why = bootstrap.detect_gate(self.tree({"Makefile": "check:\n\tlint\n"}))
        self.assertEqual(command, "make check")
        self.assertEqual(why, "Detected: the `check` target in the Makefile.")

    def test_a_makefile_variable_is_not_a_target(self):
        self.assertEqual(self.gate({"Makefile": "test := unit\nbuild:\n\tcc\n"}), "")

    def test_a_posix_simple_assignment_is_not_a_target_either(self):
        # `::=` is the POSIX (and GNU make >= 4.0) spelling of `:=`.
        self.assertEqual(self.gate({"Makefile": "verify ::= all\nbuild:\n\tcc\n"}), "")

    def test_a_double_colon_rule_is_a_target(self):
        self.assertEqual(self.gate({"Makefile": "test::\n\trun\n"}), "make test")

    def test_a_makefile_without_a_known_target_lets_other_signals_decide(self):
        self.assertEqual(self.gate({"Makefile": "build:\n\tgo build\n", "go.mod": "module x\n"}), "go test ./...")

    def test_a_makefile_target_wins_over_package_json(self):
        self.assertEqual(self.gate({"Makefile": "test:\n\trun\n", "package.json": self.package(test="jest")}),
                         "make test")

    def test_package_json_scripts_run_with_npm_by_default(self):
        self.assertEqual(self.gate({"package.json": self.package(test="jest")}), "npm run test")

    def test_the_lockfile_picks_the_package_manager(self):
        for lockfile, runner in (("pnpm-lock.yaml", "pnpm"), ("yarn.lock", "yarn"), ("bun.lockb", "bun"),
                                 ("bun.lock", "bun")):
            with self.subTest(lockfile=lockfile):
                files = {"package.json": self.package(test="vitest"), lockfile: ""}
                self.assertEqual(self.gate(files), "%s run test" % runner)

    def test_package_json_prefers_verify_then_check_then_test(self):
        self.assertEqual(self.gate({"package.json": self.package(test="jest", check="tsc", verify="all")}),
                         "npm run verify")
        self.assertEqual(self.gate({"package.json": self.package(test="jest", check="tsc")}), "npm run check")

    def test_the_npm_placeholder_test_script_is_no_gate(self):
        placeholder = 'echo "Error: no test specified" && exit 1'
        self.assertEqual(self.gate({"package.json": self.package(test=placeholder)}), "")

    def test_a_package_json_that_is_not_json_is_ignored(self):
        self.assertEqual(self.gate({"package.json": "{not json", "Cargo.toml": "[package]\n"}), "cargo test")

    def test_a_cargo_project_runs_cargo_test(self):
        self.assertEqual(self.gate({"Cargo.toml": "[package]\nname = \"x\"\n"}), "cargo test")

    def test_a_go_module_runs_go_test(self):
        self.assertEqual(self.gate({"go.mod": "module example.com/x\n"}), "go test ./...")

    def test_pytest_configuration_runs_pytest(self):
        for name, text in (("pytest.ini", "[pytest]\n"), ("tox.ini", "[tox]\n"), ("conftest.py", ""),
                           ("pyproject.toml", "[tool.pytest.ini_options]\n")):
            with self.subTest(name=name):
                self.assertEqual(self.gate({name: text}), "python3 -m pytest -q")

    def test_a_pyproject_with_a_tests_directory_runs_unittest(self):
        files = {"pyproject.toml": "[project]\nname = \"x\"\n", "tests/test_x.py": ""}
        self.assertEqual(self.gate(files), "python3 -m unittest discover -s tests")

    def test_a_maven_project_runs_mvn_test(self):
        self.assertEqual(self.gate({"pom.xml": "<project/>\n"}), "mvn -q test")

    def test_the_gradle_wrapper_is_preferred_over_gradle(self):
        self.assertEqual(self.gate({"gradlew": "#!/bin/sh\n", "build.gradle": ""}), "./gradlew test")

    def test_a_gradle_build_without_a_wrapper_runs_gradle(self):
        for name in ("build.gradle", "build.gradle.kts"):
            with self.subTest(name=name):
                self.assertEqual(self.gate({name: ""}), "gradle test")

    def test_nothing_detected_says_so(self):
        command, why = bootstrap.detect_gate(self.tree({"README.md": "# x\n"}))
        self.assertEqual(command, "")
        self.assertTrue(why.startswith("Nothing detected"), why)


class InitTest(support.Sandbox):
    engineer = False

    def setUp(self):
        super().setUp()
        self.make_repo(adopt=False, remote=False)

    def ignore_lines(self) -> list:
        return (self.repo / ".harness" / ".gitignore").read_text(encoding="utf-8").splitlines()

    def ignored(self, relative: str) -> bool:
        return util.git(self.repo, "check-ignore", "-q", relative)[0] == 0

    def contract(self) -> dict:
        return read_both(self, (self.repo / ".harness" / "project.toml").read_text(encoding="utf-8"))

    def test_init_writes_the_contract_with_the_detected_gate(self):
        self.write("Makefile", "test:\n\tpython3 -m unittest\n")
        done = bootstrap.init(self.repo, project_id="Demo App")
        contract = self.contract()
        self.assertEqual(contract["gates"]["verify"], "make test")
        self.assertEqual(contract["project"], {"id": "demo-app", "name": "repo"})
        self.assertIn("verification gate: `make test` — Detected: the `test` target in the Makefile.", done)

    def test_an_explicit_verify_command_wins_over_detection(self):
        self.write("Makefile", "test:\n\tpython3 -m unittest\n")
        bootstrap.init(self.repo, verify="make lint test", name="Payments")
        contract = self.contract()
        self.assertEqual(contract["gates"]["verify"], "make lint test")
        self.assertEqual(contract["project"]["name"], "Payments")

    def test_init_keeps_per_checkout_state_out_of_git(self):
        bootstrap.init(self.repo)
        self.assertEqual(self.ignore_lines(), ["# Per-checkout runtime state is never committed.", "local/"])
        self.assertTrue(self.ignored(".harness/local/focus"))
        self.assertFalse(self.ignored(".harness/tasks/T-1/task.json"))

    def test_local_state_keeps_tasks_out_of_git_as_well(self):
        done = bootstrap.init(self.repo, local_state=True)
        self.assertEqual(self.ignore_lines(), ["# Per-checkout runtime state is never committed.", "local/", "tasks/"])
        self.assertTrue(self.ignored(".harness/tasks/T-1/task.json"))
        self.assertTrue(any("local to this checkout" in line for line in done), done)

    def test_existing_ignore_lines_are_kept_and_only_missing_ones_added(self):
        (self.repo / ".harness").mkdir()
        (self.repo / ".harness" / ".gitignore").write_text("custom/\nlocal/\n", encoding="utf-8")
        bootstrap.init(self.repo, local_state=True)
        self.assertEqual(self.ignore_lines(), ["custom/", "local/", "tasks/"])

    def test_init_refuses_to_overwrite_the_contract_without_force(self):
        bootstrap.init(self.repo, verify="make one")
        before = (self.repo / ".harness" / "project.toml").read_bytes()
        with self.assertRaises(util.HarnessError) as caught:
            bootstrap.init(self.repo, verify="make two")
        self.assertIn("--force", str(caught.exception))
        self.assertEqual((self.repo / ".harness" / "project.toml").read_bytes(), before)

    def test_init_with_force_rewrites_the_contract(self):
        bootstrap.init(self.repo, verify="make one")
        bootstrap.init(self.repo, verify="make two", force=True)
        self.assertEqual(self.contract()["gates"]["verify"], "make two")
        self.assertEqual(self.ignore_lines().count("local/"), 1)

    def test_without_a_gate_the_contract_says_nothing_was_detected(self):
        done = bootstrap.init(self.repo)
        self.assertEqual(self.contract()["gates"]["verify"], "")
        self.assertTrue(any(line.startswith("verification gate: Nothing detected") for line in done), done)



class SetValueSafetyTest(support.Sandbox):
    """Editing a file a person wrote: every shape they may have used, and never a broken result."""

    engineer = False

    def edit(self, original: str, table: str, key: str, value) -> str:
        path = self.tmp / "edited.toml"
        path.write_text(original, encoding="utf-8")
        config.set_value(path, table, key, value)
        text = path.read_text(encoding="utf-8")
        read_both(self, text)
        return text

    def test_a_value_written_over_several_lines_is_replaced_whole(self):
        text = self.edit('[notify]\ncommand = [\n  "notify-send",\n  ["nested"],\n]\nquiet = true\n',
                         "notify", "command", "say hello")
        self.assertEqual(text, '[notify]\ncommand = "say hello"\nquiet = true\n')

    def test_an_array_line_that_looks_like_a_header_does_not_end_the_table(self):
        original = '[tiers]\norder = [\n  ["flagship"],\n  ["flash"]\n]\n\n[notify]\ncommand = ""\n'
        text = self.edit(original, "tiers", "default", "flash")
        self.assertEqual(toml_compat.loads(text)["tiers"], {"order": [["flagship"], ["flash"]], "default": "flash"})
        self.assertLess(text.index('default = "flash"'), text.index("[notify]"))

    def test_a_bracket_inside_a_string_or_a_comment_is_only_text(self):
        original = '[notify]\nnote = "use [brackets] and # freely"  # [not a table]\ncommand = ""\n\n[memory]\nbackend = "auto"\n'
        text = self.edit(original, "notify", "command", "bell")
        self.assertEqual(toml_compat.loads(text)["notify"], {"note": "use [brackets] and # freely", "command": "bell"})
        self.assertEqual(toml_compat.loads(text)["memory"], {"backend": "auto"})

    def test_a_header_written_with_spaces_or_a_dotted_name_is_found(self):
        self.assertEqual(self.edit("[ notify ]\ncommand = \"\"\n", "notify", "command", "bell").count("notify"), 1)
        text = self.edit("[tiers . flash]  # the cheap one\nmodel = \"old\"\n", "tiers.flash", "model", "new")
        self.assertEqual(text, "[tiers . flash]  # the cheap one\nmodel = \"new\"\n")

    def test_a_file_it_cannot_edit_safely_is_left_exactly_as_it_was(self):
        for original in ('notify.command = "old"\n',                      # the table is spelled with dotted keys
                         '["notify"]\ncommand = "old"\n',                 # a quoted header
                         'notify = { command = "old" }\n',                # an inline table
                         '[notify\ncommand = "old"\n'):                   # already broken
            with self.subTest(original=original):
                path = self.tmp / "kept.toml"
                path.write_text(original, encoding="utf-8")
                with self.assertRaises(util.HarnessError) as caught:
                    config.set_value(path, "notify", "command", "new")
                self.assertEqual(path.read_text(encoding="utf-8"), original)
                self.assertIn('command = "new"', str(caught.exception), "the human is told what to add by hand")

    def test_true_is_not_confused_with_one(self):
        text = self.edit("[inbox]\nenabled = 1\n", "inbox", "enabled", True)
        self.assertEqual(text, "[inbox]\nenabled = true\n")


class DefaultIdentityTest(support.Sandbox):
    engineer = False

    def test_an_engineer_file_without_an_id_gets_one_from_its_name(self):
        paths.engineer_config().parent.mkdir(parents=True, exist_ok=True)
        paths.engineer_config().write_text('[engineer]\nname = "Grace Hopper"\n', encoding="utf-8")
        engineer = config.load_engineer(refresh=True)["engineer"]
        self.assertTrue(engineer["id"].startswith("grace-hopper-"), engineer["id"])

    def test_a_short_name_is_still_a_name(self):
        for name, start in (("Li", "li-"), ("Bo Xu", "bo-xu-"), ("X", "x-"), ("R2", "r2-")):
            with self.subTest(name=name):
                self.assertTrue(config.default_engineer_id(name).startswith(start), config.default_engineer_id(name))

    def test_names_without_latin_letters_get_distinct_ids(self):
        first, second = config.default_engineer_id("工程师"), config.default_engineer_id("架构师")
        self.assertNotEqual(first, second)
        for ident in (first, second):
            self.assertRegex(ident, r"^[0-9a-f]{6}-[a-z0-9-]+$")
        mixed = config.default_engineer_id("李 A")
        self.assertRegex(mixed, r"^[0-9a-f]{6}-", "one Latin letter out of a longer name does not identify anyone")

    def test_no_name_falls_back_to_the_login(self):
        self.assertRegex(config.default_engineer_id(""), r"^[a-z0-9-]+-[a-z0-9-]+$")


class MakefileShapesTest(DetectGateTest):
    def test_a_rule_with_several_targets_names_each_of_them(self):
        self.assertEqual(self.gate({"Makefile": "check test: deps\n\t@true\n"}), "make check")
        self.assertEqual(self.gate({"Makefile": "lint verify:: deps\n\t@true\n"}), "make verify")

    def test_every_assignment_operator_is_a_variable_not_a_target(self):
        for operator in (":=", "::=", ":::=", "=", "?=", "+=", "!="):
            with self.subTest(operator=operator):
                self.assertEqual(self.gate({"Makefile": "verify %s all\nbuild:\n\t@true\n" % operator}), "")

    def test_the_makefile_make_itself_would_read_wins(self):
        files = {"GNUmakefile": "test:\n\t@true\n", "Makefile.in": "verify:\n\t@true\n"}
        self.assertEqual(self.gate(files), "make test")


if __name__ == "__main__":
    import unittest

    unittest.main()

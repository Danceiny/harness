"""Wiring harness into agent tools: add ours, leave everything else exactly as it was."""
from __future__ import annotations

import json
import os
import stat
import subprocess
from pathlib import Path

import harness
from harness import integrations
from tests import support

SECRET = "sk-ant-THIS-MUST-NEVER-BE-PRINTED-0123456789"
ORCA_HOOK = {"hooks": [{"type": "command", "command": "~/.orca/agent-hooks/claude-hook.sh"}]}


class UserScopeTest(support.Sandbox):
    project = True

    def setUp(self):
        super().setUp()
        self.user = Path(os.environ["HOME"])
        self.claude = self.user / ".claude"
        self.codex = self.user / ".codex"
        self.claude.mkdir()
        self.codex.mkdir()
        self.settings = self.claude / "settings.json"
        self.original = {
            "env": {"ANTHROPIC_AUTH_TOKEN": SECRET, "ANTHROPIC_DEFAULT_OPUS_MODEL": "big-model"},
            "permissions": {"allow": ["Bash(git status)"]},
            "hooks": {"Stop": [ORCA_HOOK], "Notification": [ORCA_HOOK]},
        }
        self.settings.write_text(json.dumps(self.original, indent=2), encoding="utf-8")

    def hooks_of(self, path: Path) -> dict:
        return json.loads(path.read_text(encoding="utf-8"))["hooks"]

    def ours(self, path: Path) -> list:
        return [hook["command"] for groups in self.hooks_of(path).values() for group in groups
                for hook in group["hooks"] if " hook " in hook["command"] and "--agent" in hook["command"]]

    def test_integrate_wires_every_tool_it_finds_and_only_those(self):
        out = self.ok("integrate").out
        self.assertEqual(len(self.ours(self.settings)), 7)
        self.assertEqual(len(self.ours(self.codex / "hooks.json")), 6)
        self.assertIn("Claude Code [enforced]", out)
        self.assertIn("Codex CLI (ChatGPT) [documented]", out)
        for absent in (".zcode", ".qoder", ".minimax"):
            self.assertFalse((self.user / absent).exists(), "a tool that is not installed gets no directory")

    def test_everything_that_was_in_the_file_is_still_there(self):
        self.ok("integrate")
        after = json.loads(self.settings.read_text(encoding="utf-8"))
        self.assertEqual(after["env"], self.original["env"])
        self.assertEqual(after["permissions"], self.original["permissions"])
        self.assertEqual(after["hooks"]["Notification"], [ORCA_HOOK])
        self.assertEqual(after["hooks"]["Stop"][0], ORCA_HOOK, "someone else's hook keeps its place")
        self.assertEqual(len(after["hooks"]["Stop"]), 2)

    def test_integrating_twice_changes_nothing(self):
        self.ok("integrate")
        snapshot = {path: path.read_bytes() for path in (self.settings, self.codex / "hooks.json",
                                                         self.claude / "CLAUDE.md", self.codex / "AGENTS.md")}
        again = self.ok("integrate").out
        self.assertIn("up to date", again)
        for path, before in snapshot.items():
            self.assertEqual(path.read_bytes(), before, path)

    def test_remove_restores_the_file_to_what_it_was(self):
        self.ok("integrate")
        self.ok("integrate", "--remove")
        self.assertEqual(json.loads(self.settings.read_text(encoding="utf-8")), self.original)
        self.assertFalse((self.claude / "CLAUDE.md").exists(), "a file that held only our block is removed")
        self.assertFalse((self.claude / "skills" / "harness").exists())
        self.assertFalse((self.codex / "hooks.json").exists(), "a file that held only our hooks is removed")
        self.assertFalse((self.codex / "AGENTS.md").exists())

    def test_a_backup_holds_the_file_as_it_was_before_harness_touched_it(self):
        before = self.settings.read_bytes()
        self.ok("integrate")
        self.ok("integrate", "--remove")
        self.ok("integrate")
        backup = Path(str(self.settings) + ".harness-backup")
        self.assertEqual(backup.read_bytes(), before, "a later run must not overwrite the backup with our own output")

    def test_remove_gives_back_the_exact_bytes_when_nothing_else_changed(self):
        text = '{"env":{"A":"1"},\n    "hooks": {"Stop": [%s]}}' % json.dumps(ORCA_HOOK)
        self.settings.write_text(text, encoding="utf-8")
        self.ok("integrate", "claude")
        self.ok("integrate", "claude", "--remove")
        self.assertEqual(self.settings.read_text(encoding="utf-8"), text)

    def test_a_rewrite_keeps_the_indentation_the_file_already_had(self):
        self.settings.write_text(json.dumps(self.original, indent=4), encoding="utf-8")
        self.ok("integrate", "claude")
        text = self.settings.read_text(encoding="utf-8")
        self.assertIn('\n    "env": {', text)
        self.assertFalse(text.endswith("\n"), "no trailing newline before, none after")

    def test_the_file_mode_survives(self):
        self.settings.chmod(0o600)
        self.ok("integrate")
        self.assertEqual(stat.S_IMODE(self.settings.stat().st_mode), 0o600)

    def test_a_settings_file_reached_through_a_symlink_stays_a_symlink(self):
        real = self.user / "dotfiles" / "claude-settings.json"
        real.parent.mkdir()
        real.write_text(self.settings.read_text(encoding="utf-8"), encoding="utf-8")
        self.settings.unlink()
        self.settings.symlink_to(real)
        self.ok("integrate")
        self.assertTrue(self.settings.is_symlink())
        self.assertEqual(len(self.ours(real)), 7)

    def test_a_broken_settings_file_is_reported_and_left_alone(self):
        self.settings.write_text("{ this is not json", encoding="utf-8")
        result = self.run_cli("integrate", "claude")
        self.assertEqual(result.code, 1)
        self.assertIn("not valid JSON", result.err)
        self.assertEqual(self.settings.read_text(encoding="utf-8"), "{ this is not json")

    def test_dry_run_writes_nothing(self):
        before = self.settings.read_bytes()
        out = self.ok("integrate", "--dry-run").out
        self.assertIn("would be written", out)
        self.assertEqual(self.settings.read_bytes(), before)
        self.assertFalse((self.codex / "hooks.json").exists())

    def test_secrets_in_a_tools_settings_are_never_printed(self):
        outputs = [self.ok("integrate").out, self.run_cli("doctor").out, self.ok("integrate", "--list").out,
                   self.ok("integrate", "--dry-run").out, self.ok("integrate", "--remove").out]
        for output in outputs:
            self.assertNotIn(SECRET, output)
            self.assertNotIn("0123456789", output)
        self.assertIn("big-model", outputs[1], "the model behind an alias is worth showing; a credential is not")

    def test_the_contract_goes_into_a_marked_block_and_the_users_text_stays(self):
        memory_file = self.claude / "CLAUDE.md"
        memory_file.write_text("# My rules\n\nAlways answer in Chinese.\n", encoding="utf-8")
        self.ok("integrate", "claude")
        text = memory_file.read_text(encoding="utf-8")
        self.assertTrue(text.startswith("# My rules\n\nAlways answer in Chinese.\n"))
        self.assertEqual(text.count(integrations.BLOCK_BEGIN), 1)
        self.assertIn("Working as a harness engineer", text)
        self.ok("integrate", "claude")
        self.assertEqual(memory_file.read_text(encoding="utf-8").count(integrations.BLOCK_BEGIN), 1)
        self.ok("integrate", "claude", "--remove")
        self.assertEqual(memory_file.read_text(encoding="utf-8").strip(), "# My rules\n\nAlways answer in Chinese.")

    def test_the_skill_is_a_link_to_this_checkout_so_updates_reach_every_tool(self):
        self.ok("integrate")
        for directory in (self.claude, self.codex, self.user / ".agents"):
            link = directory / "skills" / "harness"
            self.assertTrue(link.is_symlink(), link)
            self.assertTrue((link / "SKILL.md").is_file())
            self.assertEqual(link.resolve(), integrations.skill_source().resolve())

    def test_a_skill_directory_someone_else_put_there_is_not_replaced(self):
        foreign = self.claude / "skills" / "harness"
        foreign.mkdir(parents=True)
        (foreign / "SKILL.md").write_text("someone else's skill\n", encoding="utf-8")
        self.ok("integrate", "claude")
        self.assertFalse(foreign.is_symlink())
        self.assertEqual((foreign / "SKILL.md").read_text(encoding="utf-8"), "someone else's skill\n")

    def test_every_hook_command_written_actually_runs(self):
        self.ok("integrate")
        commands = self.ours(self.settings) + self.ours(self.codex / "hooks.json")
        self.assertEqual(len(commands), 13)
        payload = json.dumps({"session_id": "S1", "cwd": str(self.tmp)}).encode("utf-8")
        for command in commands:
            with self.subTest(command=command):
                proc = subprocess.run(command, shell=True, input=payload, stdout=subprocess.PIPE,
                                      stderr=subprocess.PIPE, timeout=60)
                self.assertEqual((proc.returncode, proc.stdout, proc.stderr), (0, b"", b""))

    def test_default_integration_never_writes_into_the_repository(self):
        self.ok("integrate")
        self.assertEqual(self.git("status", "--porcelain"), "")

    def test_an_outdated_hook_is_replaced_not_duplicated(self):
        self.ok("integrate", "claude")
        data = json.loads(self.settings.read_text(encoding="utf-8"))
        for groups in data["hooks"].values():
            for group in groups:
                for hook in group["hooks"]:
                    if "--agent" in hook["command"]:
                        hook["command"] = "/old/place/bin/harness " + hook["command"].split(" ", 1)[1]
        self.settings.write_text(json.dumps(data), encoding="utf-8")
        self.assertIn("would be updated", self.ok("integrate", "claude", "--dry-run").out)
        self.ok("integrate", "claude")
        commands = self.ours(self.settings)
        self.assertEqual(len(commands), 7)
        self.assertFalse([command for command in commands if "/old/place" in command])

    def test_an_unknown_tool_name_is_an_error_that_lists_the_known_ones(self):
        result = self.run_cli("integrate", "emacs")
        self.assertEqual(result.code, 1)
        self.assertIn("claude", result.err)

    def test_names_people_actually_use_are_understood(self):
        for alias, name in (("chatgpt", "codex"), ("claude-code", "claude"), ("minimax-code", "minimax"),
                            ("keyclaw", "key"), ("ov", "openviking"), ("ccswitch", "cc-switch")):
            with self.subTest(alias=alias):
                self.assertEqual(integrations.tool(alias).name, name)


class ProjectScopeTest(support.Sandbox):
    project = True

    def test_shared_hooks_are_portable_and_silent_where_harness_is_missing(self):
        self.ok("integrate", "claude", "--scope", "project")
        data = json.loads((self.repo / ".claude" / "settings.json").read_text(encoding="utf-8"))
        commands = [hook["command"] for groups in data["hooks"].values() for group in groups for hook in group["hooks"]]
        self.assertEqual(len(commands), 7)
        for command in commands:
            self.assertTrue(command.startswith("if command -v harness >/dev/null 2>&1; then harness hook "), command)
            self.assertNotIn(str(support.ROOT), command, "a shared file must not name a path on one machine")
        empty_path = dict(os.environ, PATH="/usr/bin:/bin")
        proc = subprocess.run(commands[0], shell=True, input=b"{}", env=empty_path, stdout=subprocess.PIPE,
                              stderr=subprocess.PIPE)
        self.assertEqual((proc.returncode, proc.stdout, proc.stderr), (0, b"", b""))

    def test_the_contract_lands_in_agents_md_and_claude_md_imports_it(self):
        self.ok("integrate", "claude", "--scope", "project")
        self.assertIn(integrations.BLOCK_BEGIN, (self.repo / "AGENTS.md").read_text(encoding="utf-8"))
        self.assertIn("@AGENTS.md", (self.repo / "CLAUDE.md").read_text(encoding="utf-8"))

    def test_a_claude_md_that_is_agents_md_gets_no_import_of_itself(self):
        (self.repo / "AGENTS.md").write_text("# Project rules\n", encoding="utf-8")
        (self.repo / "CLAUDE.md").symlink_to("AGENTS.md")
        self.ok("integrate", "claude", "--scope", "project")
        text = (self.repo / "AGENTS.md").read_text(encoding="utf-8")
        self.assertNotIn("@AGENTS.md", text)
        self.assertEqual(text.count(integrations.BLOCK_BEGIN), 1)
        self.assertTrue((self.repo / "CLAUDE.md").is_symlink())

    def test_local_scope_is_this_checkout_only(self):
        self.ok("integrate", "claude", "--scope", "local")
        self.assertTrue((self.repo / ".claude" / "settings.local.json").is_file())
        self.assertFalse((self.repo / ".claude" / "settings.json").exists())
        self.assertFalse((self.repo / "AGENTS.md").exists())

    def test_dsh_and_other_contract_tools_share_one_block(self):
        self.ok("integrate", "dsh", "qoder", "zcode", "minimax", "codex", "--scope", "project")
        text = (self.repo / "AGENTS.md").read_text(encoding="utf-8")
        self.assertEqual(text.count(integrations.BLOCK_BEGIN), 1)
        self.assertTrue((self.repo / ".qoder" / "rules" / "harness.md").is_file())

    def test_project_scope_needs_an_adopted_repository(self):
        self.repo = self.tmp / "bare"
        self._build_repo("true", adopt=False, remote=False)
        result = self.run_cli("integrate", "claude", "--scope", "project")
        self.assertEqual(result.code, 1)
        self.assertIn("harness init", result.err)

    def test_remove_takes_the_project_wiring_out_again(self):
        self.ok("integrate", "claude", "--scope", "project")
        self.ok("integrate", "claude", "--scope", "project", "--remove")
        self.assertEqual(self.git("status", "--porcelain"), "", "nothing of ours is left in the repository")

    def test_remove_leaves_what_the_project_wrote_itself(self):
        self.write("AGENTS.md", "# Project rules\n\nUse tabs.\n")
        self.write("CLAUDE.md", "@AGENTS.md\n")
        self.write(".claude/settings.json", json.dumps({"permissions": {"allow": ["Bash(make test)"]}}))
        self.commit("the project's own agent files")
        self.ok("integrate", "claude", "--scope", "project")
        self.assertEqual(self.git("status", "--porcelain").split(), ["M", ".claude/settings.json", "M", "AGENTS.md"],
                         "no backup file may appear next to a tracked file")
        self.ok("integrate", "claude", "--scope", "project", "--remove")
        self.assertEqual(self.git("status", "--porcelain"), "")
        self.assertEqual((self.repo / "CLAUDE.md").read_text(encoding="utf-8"), "@AGENTS.md\n")


class ChannelTest(support.Sandbox):
    def test_the_key_channel_hands_the_event_to_the_workspace_tool(self):
        bin_dir = self.tmp / "bin"
        bin_dir.mkdir()
        sink = self.tmp / "sent.txt"
        tool = bin_dir / "happyclaw-tool"
        tool.write_text('#!/bin/sh\necho "args: $*" >> "%s"\ncat >> "%s"\n' % (sink, sink), encoding="utf-8")
        tool.chmod(0o755)
        event = {"kind": "approval", "title": "Approval needed: Real money moves (refund)", "urgent": True,
                 "body": "Refund order 12\n\nApprove: harness auth approve R-20260101-abcdef", "engineer_name": "Ada",
                 "project": "shop", "task": "T-1", "request": "R-20260101-abcdef"}
        result = self.launch("channel", "key", stdin=json.dumps(event),
                             env={"PATH": "%s:%s" % (bin_dir, os.environ["PATH"])})
        self.assertEqual(result.code, 0, result)
        sent = sink.read_text(encoding="utf-8")
        self.assertIn("args: send_message --stdin --urgent", sent)
        self.assertIn("[Ada] Approval needed", sent)
        self.assertIn("R-20260101-abcdef", sent)

    def test_integrating_key_outside_a_key_workspace_changes_nothing(self):
        out = self.ok("integrate", "key").out
        self.assertIn("inside a Key workspace", out)
        self.assertNotIn("command", (self.home / "engineer.toml").read_text(encoding="utf-8").split("[notify]")[1][:40]
                         .replace('command = ""', ""))


class PluginLayoutTest(support.Sandbox):
    engineer = False

    def test_the_plugin_ships_the_same_hooks_as_integrate_writes(self):
        data = json.loads((support.ROOT / "hooks" / "hooks.json").read_text(encoding="utf-8"))
        self.assertEqual(set(data["hooks"]), set(integrations.CLAUDE_EVENTS))
        for native, (event, matcher, timeout) in integrations.CLAUDE_EVENTS.items():
            group = data["hooks"][native][0]
            hook = group["hooks"][0]
            self.assertEqual(hook["command"], '"${CLAUDE_PLUGIN_ROOT}/bin/harness" hook %s --agent claude' % event)
            self.assertEqual(hook["timeout"], timeout)
            self.assertEqual(group.get("matcher"), matcher)

    def test_the_plugin_manifest_and_the_package_agree_on_the_version(self):
        manifest = json.loads((support.ROOT / ".claude-plugin" / "plugin.json").read_text(encoding="utf-8"))
        self.assertEqual(manifest["version"], harness.__version__)
        self.assertEqual(manifest["name"], "harness")
        self.assertIn('version = { attr = "harness.__version__" }',
                      (support.ROOT / "pyproject.toml").read_text(encoding="utf-8"), "one place holds the version")
        market = json.loads((support.ROOT / ".claude-plugin" / "marketplace.json").read_text(encoding="utf-8"))
        self.assertEqual([plugin["name"] for plugin in market["plugins"]], ["harness"])

    def test_the_skill_is_where_both_the_plugin_and_the_package_look_for_it(self):
        plugin_view = support.ROOT / "skills" / "harness" / "SKILL.md"
        self.assertTrue(plugin_view.is_file())
        self.assertEqual(plugin_view.resolve(), (integrations.skill_source() / "SKILL.md").resolve())
        front = plugin_view.read_text(encoding="utf-8").split("---")[1]
        self.assertIn("name: harness", front)
        self.assertIn("description:", front)

    def test_the_launcher_is_executable(self):
        for relative in ("bin/harness", "install.sh"):
            self.assertTrue(os.access(str(support.ROOT / relative), os.X_OK), relative)


if __name__ == "__main__":
    import unittest

    unittest.main()

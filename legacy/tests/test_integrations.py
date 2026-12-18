"""Wiring harness into agent tools: add ours, leave everything else exactly as it was."""
from __future__ import annotations

import importlib.machinery
import importlib.util
import io
import json
import os
import shlex
import shutil
import stat
import subprocess
import sys
import types
import unittest
from pathlib import Path
from unittest import mock

import harness
from harness import doctor, integrations
from tests import support

SECRET = "sk-ant-THIS-MUST-NEVER-BE-PRINTED-0123456789"
ORCA_HOOK = {"hooks": [{"type": "command", "command": "~/.orca/agent-hooks/claude-hook.sh"}]}
BEGIN, END = integrations.BLOCK_BEGIN, integrations.BLOCK_END
IMPORT_BLOCK = "%s\n@AGENTS.md\n%s" % (BEGIN, END)
needs_permissions = unittest.skipIf(hasattr(os, "geteuid") and os.geteuid() == 0,
                                    "root reads and writes whatever the permission bits say")


def tree(root: Path, skip: tuple = ()) -> dict:
    """Everything under ``root`` as it is on disk: bytes and mode of files, link targets, directories."""
    found = {}
    for directory, dirs, files in os.walk(str(root)):
        dirs[:] = [name for name in dirs if name not in skip]
        for name in dirs + files:
            path = Path(directory, name)
            key = path.relative_to(root).as_posix()
            mode = stat.S_IMODE(path.lstat().st_mode)
            if path.is_symlink():
                found[key] = ("link", os.readlink(str(path)))
            elif path.is_dir():
                found[key] = ("directory", mode)
            else:
                try:
                    found[key] = (path.read_bytes(), mode)
                except OSError:  # unreadable to us too: size, time and mode still show a change
                    found[key] = ("unreadable", mode, path.stat().st_size, path.stat().st_mtime_ns)
    return found


def hook_commands(path: Path) -> list:
    """Harness's own hook commands in a tool's hooks file."""
    data = json.loads(path.read_text(encoding="utf-8"))
    return [hook["command"] for groups in data.get("hooks", {}).values() for group in groups
            for hook in group["hooks"] if " hook " in hook["command"] and "--agent" in hook["command"]]


def executable(path: Path, text: str) -> Path:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8")
    path.chmod(0o755)
    return path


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
        before = self.settings.read_bytes()
        self.ok("integrate")
        self.ok("integrate", "--remove")
        self.assertEqual(self.settings.read_bytes(), before)
        self.assertFalse((self.claude / "CLAUDE.md").exists(), "a file that held only our block is removed")
        self.assertFalse((self.claude / "skills").exists(), "and so is the directory harness made for the link")
        self.assertFalse((self.codex / "hooks.json").exists(), "a file that held only our hooks is removed")
        self.assertFalse((self.codex / "AGENTS.md").exists())
        self.assertTrue(self.codex.is_dir(), "a tool's own directory stays, empty or not")
        self.assertFalse((self.user / ".agents").exists(), "~/.agents was harness's to make, and to take back")
        self.assertFalse(Path(str(self.settings) + ".harness-backup").exists(), "the backup goes with the wiring")

    def test_a_backup_holds_the_file_as_it_was_before_harness_touched_it(self):
        before = self.settings.read_bytes()
        backup = Path(str(self.settings) + ".harness-backup")
        self.ok("integrate", "claude")
        self.assertEqual(backup.read_bytes(), before)
        data = json.loads(self.settings.read_text(encoding="utf-8"))
        data["hooks"]["Stop"][-1]["hooks"][0]["timeout"] = 1  # out of date: the next run rewrites the file
        self.settings.write_text(json.dumps(data), encoding="utf-8")
        self.ok("integrate", "claude")
        self.assertEqual(backup.read_bytes(), before, "a later run must not overwrite the backup with our own output")
        self.ok("integrate", "claude", "--remove")
        self.assertEqual(self.settings.read_bytes(), before)
        self.assertFalse(backup.exists(), "a copy of a file with credentials in it does not outlive the wiring")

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
        self.assertIn("nothing was written for Claude Code", result.out)
        self.assertFalse((self.claude / "CLAUDE.md").exists(), "a tool is wired whole or not at all")
        self.assertFalse((self.claude / "skills").exists())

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
        self.assertEqual(memory_file.read_text(encoding="utf-8"), "# My rules\n\nAlways answer in Chinese.\n")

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
        self.assertEqual((self.repo / "CLAUDE.md").read_text(encoding="utf-8"), IMPORT_BLOCK + "\n",
                         "the import is harness's own line, between its markers")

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
        self.assertEqual(self.git("status", "--porcelain"), "", "a checkout-only file is not uncommitted work")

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


class _ToolHomes(support.Sandbox):
    """Claude Code and Codex are installed (their directories exist); nothing of harness's is in them yet."""

    def setUp(self):
        super().setUp()
        self.user = Path(os.environ["HOME"])
        self.claude, self.codex = self.user / ".claude", self.user / ".codex"
        self.claude.mkdir()
        self.codex.mkdir()
        self.settings = self.claude / "settings.json"
        self.memory = self.claude / "CLAUDE.md"

    def refused(self, *args: str) -> support.Result:
        """Run ``harness integrate <args>``, which must leave the home exactly as it was and say so."""
        before = tree(self.user)
        result = self.run_cli("integrate", *args)
        self.assertEqual(result.code, 1, result)
        self.assertNotIn("Traceback", result.out + result.err)
        self.assertIn("file(s) were left as they are", result.err)
        self.assertEqual(tree(self.user), before, "nothing may be written, not even the parts that could be")
        return result


class RefusedFileTest(_ToolHomes):
    """A file harness cannot read or rewrite is named and left alone; nothing is written in its place."""

    def test_a_settings_file_that_is_not_utf8_is_left_as_it_was(self):
        self.settings.write_bytes(b'{"env": {"GREETING": "caf\xe9"}}\n')  # Latin-1, as an old editor saves it
        result = self.refused("claude")
        self.assertIn("~/.claude/settings.json is not UTF-8 text; harness will not rewrite it", result.err)
        self.assertIn("nothing was written for Claude Code", result.out)

    def test_a_contract_file_that_is_not_utf8_holds_back_the_hooks_too(self):
        self.memory.write_bytes(b"# R\xe8gles\n")
        result = self.refused("claude")
        self.assertIn("~/.claude/CLAUDE.md is not UTF-8 text", result.err)

    def test_a_codex_hooks_file_that_is_not_utf8_is_left_as_it_was(self):
        (self.codex / "hooks.json").write_bytes(b'{"hooks": {}, "note": "\xff"}')
        result = self.refused("codex")
        self.assertIn("~/.codex/hooks.json is not UTF-8 text", result.err)

    @needs_permissions
    def test_a_file_harness_cannot_read_is_never_taken_for_an_empty_one(self):
        self.settings.write_text(json.dumps({"env": {"TOKEN": "x"}}), encoding="utf-8")
        self.settings.chmod(0)
        self.addCleanup(self.settings.chmod, 0o600)
        result = self.refused("claude")
        self.assertIn("cannot read ~/.claude/settings.json", result.err)
        self.assertIn("harness will not overwrite it", result.err)
        self.settings.chmod(0o600)
        self.assertEqual(json.loads(self.settings.read_text(encoding="utf-8")), {"env": {"TOKEN": "x"}})

    @needs_permissions
    def test_a_read_only_settings_file_is_not_replaced(self):
        # Replacing a file needs only its directory: without this check a read-only file would be swapped out.
        self.settings.write_text("{}\n", encoding="utf-8")
        self.settings.chmod(0o444)
        result = self.refused("claude")
        self.assertIn("~/.claude/settings.json is read-only; harness leaves it as it is", result.err)

    @needs_permissions
    def test_a_read_only_contract_file_is_not_replaced(self):
        self.memory.write_text("# Mine\n", encoding="utf-8")
        self.memory.chmod(0o444)
        result = self.refused("claude")
        self.assertIn("~/.claude/CLAUDE.md is read-only", result.err)

    @needs_permissions
    def test_a_directory_harness_cannot_write_in_is_named_not_a_traceback(self):
        self.codex.chmod(0o555)
        self.addCleanup(self.codex.chmod, 0o755)
        result = self.refused("codex")
        self.assertIn("harness cannot write in ~/.codex (permission denied)", result.err)

    @needs_permissions
    def test_remove_leaves_a_read_only_file_and_takes_out_everything_else(self):
        self.ok("integrate", "claude")
        kept = self.memory.read_bytes()
        self.memory.chmod(0o444)
        result = self.run_cli("integrate", "claude", "--remove")
        self.assertEqual(result.code, 1, result)
        self.assertIn("~/.claude/CLAUDE.md is read-only", result.err)
        self.assertIn("1 file(s) were left as they are", result.err)
        self.assertIn("then run `harness integrate --remove` again", result.err)
        self.assertEqual(self.memory.read_bytes(), kept)
        self.assertFalse(self.settings.exists())
        self.assertFalse((self.claude / "skills").exists())

    # --- one tool's problem is not every tool's ------------------------------------------------

    def test_one_broken_file_leaves_its_tool_alone_and_wires_the_others(self):
        self.settings.write_text("{ not json", encoding="utf-8")
        result = self.run_cli("integrate")
        self.assertEqual(result.code, 1, result)
        self.assertIn("not valid JSON", result.err)
        self.assertIn("harness: 1 file(s) were left as they are. Fix what is named above, then run "
                      "`harness integrate` again.", result.err)
        self.assertEqual(self.settings.read_text(encoding="utf-8"), "{ not json")
        self.assertFalse(self.memory.exists())
        self.assertFalse((self.claude / "skills").exists())
        self.assertEqual(len(hook_commands(self.codex / "hooks.json")), 6)
        self.assertIn(BEGIN, (self.codex / "AGENTS.md").read_text(encoding="utf-8"))
        self.assertTrue((self.codex / "skills" / "harness").is_symlink())
        self.assertTrue((self.user / ".agents" / "skills" / "harness").is_symlink())

    def test_every_file_left_alone_is_counted(self):
        self.settings.write_text("[]", encoding="utf-8")
        (self.codex / "AGENTS.md").write_bytes(b"\xff\xfe")
        result = self.run_cli("integrate")
        self.assertEqual(result.code, 1, result)
        self.assertIn("does not hold a JSON object", result.err)
        self.assertIn("harness: 2 file(s) were left as they are", result.err)
        self.assertTrue((self.user / ".agents" / "skills" / "harness").is_symlink(), "the rest is still wired")

    def test_remove_goes_on_past_a_broken_file(self):
        self.ok("integrate")
        (self.codex / "hooks.json").write_text("{ broken", encoding="utf-8")
        result = self.run_cli("integrate", "--remove")
        self.assertEqual(result.code, 1, result)
        self.assertIn("1 file(s) were left as they are", result.err)
        self.assertEqual((self.codex / "hooks.json").read_text(encoding="utf-8"), "{ broken")
        self.assertFalse(self.settings.exists())
        self.assertFalse(self.memory.exists())
        self.assertFalse((self.codex / "AGENTS.md").exists())
        self.assertFalse((self.user / ".agents").exists())


class SkillOwnershipTest(_ToolHomes):
    """`skills/harness` is harness's only when harness made it: a link to a harness checkout's skill."""

    def link(self, target) -> Path:
        link = self.claude / "skills" / "harness"
        link.parent.mkdir(exist_ok=True)
        link.symlink_to(target)
        return link

    def test_a_link_someone_else_made_is_foreign_and_kept_by_install_and_remove(self):
        mine = self.user / "my-skills" / "harness"
        mine.mkdir(parents=True)
        (mine / "SKILL.md").write_text("my own harness skill\n", encoding="utf-8")
        link = self.link(mine)
        self.assertIn("skill in ~/.claude/skills/harness: left alone (not ours)",
                      self.ok("integrate", "claude", "--dry-run").out)
        self.assertIn("left ~/.claude/skills/harness alone: it exists and harness did not put it there",
                      self.ok("integrate", "claude").out)
        self.assertEqual(os.readlink(str(link)), str(mine))
        self.assertIn("skill in ~/.claude/skills/harness: left alone (not ours)",
                      self.ok("integrate", "claude", "--remove", "--dry-run").out)
        self.ok("integrate", "claude", "--remove")
        self.assertEqual(os.readlink(str(link)), str(mine))
        self.assertEqual((link / "SKILL.md").read_text(encoding="utf-8"), "my own harness skill\n")

    def test_a_path_that_only_ends_like_harnesss_is_not_harnesss(self):
        lookalike = self.user / "myharness" / "data" / "skill"
        lookalike.mkdir(parents=True)
        link = self.link(lookalike)
        self.ok("integrate", "claude")
        self.ok("integrate", "claude", "--remove")
        self.assertEqual(os.readlink(str(link)), str(lookalike))

    def test_a_link_an_earlier_checkout_made_is_moved_here_and_taken_back(self):
        link = self.link("/gone/checkout/harness/src/harness/data/skill")  # that checkout was deleted
        self.assertIn("skill in ~/.claude/skills/harness: would be updated", self.ok("integrate", "claude", "--dry-run").out)
        self.ok("integrate", "claude")
        self.assertEqual(link.resolve(), integrations.skill_source().resolve())
        self.ok("integrate", "claude", "--remove")
        self.assertFalse(os.path.lexists(str(link)))

    def test_remove_alone_takes_back_a_link_an_earlier_checkout_left(self):
        link = self.link("/gone/checkout/harness/src/harness/data/skill")
        self.ok("integrate", "claude", "--remove")
        self.assertFalse(os.path.lexists(str(link)))
        self.assertFalse((self.claude / "skills").exists())
        self.assertTrue(self.claude.is_dir())


class ByteForByteTest(_ToolHomes):
    """`integrate` then `integrate --remove` gives back every file it touched, byte for byte, mode included."""

    def round_trip(self, *args: str) -> dict:
        """The tree as wired; on the way out the whole home must be what it was."""
        before = tree(self.user)
        self.ok("integrate", *args)
        wired = tree(self.user)
        self.ok("integrate", *args, "--remove")
        self.assertEqual(tree(self.user), before)
        return wired

    def test_a_contract_file_with_crlf_line_endings(self):
        self.memory.write_bytes(b"# Mine\r\n\r\nAnswer briefly.\r\n")
        written = self.round_trip("claude")[".claude/CLAUDE.md"][0]
        self.assertTrue(written.startswith(b"# Mine\r\n\r\nAnswer briefly.\r\n\r\n" + BEGIN.encode()))
        self.assertNotIn(b"\n", written.replace(b"\r\n", b""), "the block takes the file's line endings")

    def test_a_contract_file_without_a_final_newline(self):
        self.memory.write_bytes(b"# Mine\nAnswer briefly.")
        written = self.round_trip("claude")[".claude/CLAUDE.md"][0]
        self.assertTrue(written.startswith(b"# Mine\nAnswer briefly.\n\n" + BEGIN.encode()))
        self.assertTrue(written.endswith(END.encode()), "no final newline before, none after")

    def test_an_empty_contract_file_stays_an_empty_file(self):
        self.memory.write_bytes(b"")
        written = self.round_trip("claude")[".claude/CLAUDE.md"][0]
        self.assertTrue(written.startswith(BEGIN.encode()))

    def test_a_settings_file_of_whitespace_only(self):
        self.settings.write_bytes(b"  \n")
        written = self.round_trip("claude")[".claude/settings.json"][0]
        self.assertEqual(len(json.loads(written.decode("utf-8"))["hooks"]), 7)

    def test_an_empty_settings_file(self):
        self.settings.write_bytes(b"")
        self.round_trip("claude")

    def test_crlf_settings_with_other_hooks_and_keys(self):
        original = {"env": {"A": "1"}, "permissions": {"allow": ["Bash(ls)"]}, "hooks": {"Stop": [ORCA_HOOK]}}
        self.settings.write_bytes((json.dumps(original, indent=2) + "\n").replace("\n", "\r\n").encode("utf-8"))
        written = self.round_trip("claude")[".claude/settings.json"][0]
        self.assertNotIn(b"\n", written.replace(b"\r\n", b""))
        data = json.loads(written.decode("utf-8"))
        self.assertEqual((data["env"], data["permissions"], data["hooks"]["Stop"][0]),
                         (original["env"], original["permissions"], ORCA_HOOK))

    def test_file_modes_stay_what_they_were(self):
        self.settings.write_text(json.dumps({"env": {"TOKEN": "x"}}), encoding="utf-8")
        self.settings.chmod(0o600)
        self.memory.write_text("# Mine\n", encoding="utf-8")
        self.memory.chmod(0o600)
        wired = self.round_trip("claude")
        self.assertEqual((wired[".claude/settings.json"][1], wired[".claude/CLAUDE.md"][1]), (0o600, 0o600))
        self.assertEqual(wired[".claude/settings.json.harness-backup"][1], 0o600, "the backup is as private")

    def test_what_harness_made_goes_and_the_tools_own_directories_stay(self):
        self.assertEqual(sorted(tree(self.user)), [".claude", ".codex"])
        wired = self.round_trip()  # every tool found here: Claude Code, Codex and the shared ~/.agents
        for made in (".claude/settings.json", ".claude/CLAUDE.md", ".claude/skills/harness", ".codex/hooks.json",
                     ".codex/AGENTS.md", ".codex/skills/harness", ".agents/skills/harness"):
            self.assertIn(made, wired)

    def test_no_backup_outlives_the_wiring(self):
        self.settings.write_text(json.dumps({"env": {"TOKEN": "x"}}), encoding="utf-8")
        wired = self.round_trip("claude")
        self.assertIn(".claude/settings.json.harness-backup", wired)
        self.assertEqual([path for path in self.user.rglob("*") if path.name.endswith(".harness-backup")], [])


class ProjectByteForByteTest(support.Sandbox):
    project = True

    def files(self) -> dict:
        return tree(self.repo, skip=(".git",))

    def round_trip(self, *args: str) -> None:
        before = self.files()
        self.ok("integrate", *args)
        self.ok("integrate", *(args + ("--remove",)))
        self.assertEqual(self.files(), before)
        self.assertEqual(self.git("status", "--porcelain"), "")

    def test_the_import_harness_writes_is_marked_and_goes_again(self):
        self.ok("integrate", "claude", "--scope", "project")
        self.assertEqual((self.repo / "CLAUDE.md").read_text(encoding="utf-8"), IMPORT_BLOCK + "\n")
        self.ok("integrate", "claude", "--scope", "project", "--remove")
        self.assertFalse((self.repo / "CLAUDE.md").exists())
        self.assertFalse((self.repo / "AGENTS.md").exists())

    def test_a_projects_own_claude_md_gets_the_marked_import_and_back_byte_for_byte(self):
        own = b"# House rules\r\n\r\nTabs, not spaces.\r\n"
        (self.repo / "CLAUDE.md").write_bytes(own)
        self.commit("house rules")
        self.ok("integrate", "claude", "--scope", "project")
        written = (self.repo / "CLAUDE.md").read_bytes()
        self.assertTrue(written.startswith(own))
        self.assertIn(IMPORT_BLOCK.replace("\n", "\r\n").encode("utf-8"), written)
        self.ok("integrate", "claude", "--scope", "project", "--remove")
        self.assertEqual((self.repo / "CLAUDE.md").read_bytes(), own)
        self.assertEqual(self.git("status", "--porcelain"), "")

    def test_an_import_the_project_wrote_itself_means_harness_adds_none_and_takes_none(self):
        for own in (b"@AGENTS.md\n", b"# Rules\n\n@./AGENTS.md  \n", b"# Rules\r\n@AGENTS.md\r\n"):
            with self.subTest(own=own):
                (self.repo / "CLAUDE.md").write_bytes(own)
                self.commit("the project's own import")
                self.ok("integrate", "claude", "--scope", "project")
                self.assertEqual((self.repo / "CLAUDE.md").read_bytes(), own)
                self.ok("integrate", "claude", "--scope", "project", "--remove")
                self.assertEqual((self.repo / "CLAUDE.md").read_bytes(), own)
                self.assertEqual(self.git("status", "--porcelain"), "")

    def test_nothing_harness_made_is_left_in_the_repository(self):
        self.write(".claude/settings.json", json.dumps({"permissions": {"allow": ["Bash(make test)"]}}, indent=2) + "\n")
        self.commit("the project's own settings")
        before = self.files()
        self.ok("integrate", "claude", "codex", "qoder", "--scope", "project")
        self.assertTrue((self.repo / ".harness" / "local" / "backups" / "settings.json.harness-backup").is_file())
        self.assertTrue((self.repo / ".qoder" / "rules" / "harness.md").is_file())
        self.ok("integrate", "claude", "codex", "qoder", "--scope", "project", "--remove")
        self.assertEqual(self.files(), before, "no backup, no .codex, no .qoder/rules, no empty .harness/local")

    def test_local_scope_round_trip(self):
        self.round_trip("claude", "--scope", "local")


class LocalScopeExclusionTest(support.Sandbox):
    """`--scope local` writes .claude/settings.local.json, which must not count as uncommitted work."""

    project = True

    def exclude_file(self, checkout: Path | None = None) -> Path:
        checkout = checkout or self.repo
        return checkout / self.git("rev-parse", "--git-path", "info/exclude", cwd=checkout)

    def test_local_hooks_leave_the_checkout_clean_for_the_definition_of_done(self):
        exclude = self.exclude_file()
        exclude.write_bytes(b"# my own\n*.log\n")
        self.ok("integrate", "claude", "--scope", "local")
        self.assertTrue((self.repo / ".claude" / "settings.local.json").is_file())
        self.assertEqual(exclude.read_bytes(),
                         b"# my own\n*.log\n\n# harness:begin\n/.claude/settings.local.json\n# harness:end\n")
        self.assertEqual(self.git("status", "--porcelain"), "")
        self.new_task("Work", "--dod", "x")
        results = {item["id"]: item for item in json.loads(self.run_cli("dod", "check", "--json").out)["results"]}
        self.assertEqual(results["committed"]["status"], "pass", results["committed"])

    def test_remove_takes_exactly_our_lines_out(self):
        exclude = self.exclude_file()
        for own in (b"# my own\n*.log\n", b"*.log", b"# crlf\r\n*.log\r\n", b""):
            with self.subTest(own=own):
                exclude.write_bytes(own)
                self.ok("integrate", "claude", "--scope", "local")
                self.assertEqual(self.git("status", "--porcelain"), "")
                self.ok("integrate", "claude", "--scope", "local", "--remove")
                self.assertEqual(exclude.read_bytes(), own)
                self.assertFalse((self.repo / ".claude").exists())
                self.assertEqual(self.git("status", "--porcelain"), "")

    def test_an_exclude_file_harness_had_to_create_goes_again(self):
        exclude = self.exclude_file()
        shutil.rmtree(str(exclude.parent))
        self.ok("integrate", "claude", "--scope", "local")
        self.assertEqual(self.git("status", "--porcelain"), "")
        self.ok("integrate", "claude", "--scope", "local", "--remove")
        self.assertFalse(exclude.parent.exists())

    def test_dry_run_shows_the_exclusion_and_writes_nothing(self):
        exclude = self.exclude_file()
        exclude.write_bytes(b"*.log\n")
        out = self.ok("integrate", "claude", "--scope", "local", "--dry-run").out
        self.assertIn("git exclusion of .claude/settings.local.json: would be written", out)
        self.assertEqual(exclude.read_bytes(), b"*.log\n")
        self.ok("integrate", "claude", "--scope", "local")
        out = self.ok("integrate", "claude", "--scope", "local", "--remove", "--dry-run").out
        self.assertIn("git exclusion of .claude/settings.local.json: would be removed", out)

    def test_a_file_git_already_ignores_gets_no_exclusion(self):
        self.write(".gitignore", ".claude/settings.local.json\n")
        self.commit("ignore the local settings")
        exclude = self.exclude_file()
        exclude.write_bytes(b"*.log\n")
        out = self.ok("integrate", "claude", "--scope", "local").out
        self.assertNotIn("exclusion", out)
        self.assertEqual(exclude.read_bytes(), b"*.log\n")
        self.assertEqual(self.git("status", "--porcelain"), "")

    def test_a_tracked_settings_local_json_gets_no_exclusion(self):
        self.write(".claude/settings.local.json", "{}\n")
        self.commit("tracked on purpose")
        exclude = self.exclude_file()
        exclude.write_bytes(b"*.log\n")
        self.ok("integrate", "claude", "--scope", "local")
        self.assertEqual(exclude.read_bytes(), b"*.log\n")
        self.ok("integrate", "claude", "--scope", "local", "--remove")
        self.assertEqual((self.repo / ".claude" / "settings.local.json").read_text(encoding="utf-8"), "{}\n")
        self.assertEqual(self.git("status", "--porcelain"), "")

    def test_linked_worktrees_share_the_exclusion_until_the_last_one_lets_go(self):
        exclude = self.exclude_file()
        exclude.write_bytes(b"*.log\n")
        other = self.tmp / "second-checkout"
        self.git("worktree", "add", "-q", "--detach", str(other))
        self.assertEqual(self.exclude_file(other), exclude, "linked worktrees read one exclude file")
        # -C moves this process for good, so every command here names its checkout.
        self.ok("-C", str(self.repo), "integrate", "claude", "--scope", "local")
        self.ok("-C", str(other), "integrate", "claude", "--scope", "local")
        self.assertEqual(exclude.read_bytes().count(b"# harness:begin"), 1)
        self.assertEqual(self.git("status", "--porcelain", cwd=other), "")
        out = self.ok("-C", str(self.repo), "integrate", "claude", "--scope", "local", "--remove").out
        self.assertIn("%s still holds harness hooks" % (other / ".claude" / "settings.local.json"), out)
        self.assertFalse((self.repo / ".claude").exists())
        self.assertEqual(self.git("status", "--porcelain", cwd=other), "", "the other checkout still needs it")
        self.ok("-C", str(other), "integrate", "claude", "--scope", "local", "--remove")
        self.assertEqual(exclude.read_bytes(), b"*.log\n")
        self.assertEqual(self.git("status", "--porcelain"), "")

    def test_a_project_below_the_top_of_the_repository_excludes_its_own_path(self):
        nested = self.repo / "services" / "api[v2]"  # a glob character in the path is matched as itself
        (nested / ".harness").mkdir(parents=True)
        shutil.copy2(str(self.repo / ".harness" / "project.toml"), str(nested / ".harness" / "project.toml"))
        self.commit("a project inside the repository")
        exclude = self.exclude_file()
        exclude.write_bytes(b"")
        self.ok("-C", str(nested), "integrate", "claude", "--scope", "local")
        self.assertTrue((nested / ".claude" / "settings.local.json").is_file())
        self.assertIn(b"\n/services/api\\[v2]/.claude/settings.local.json\n", exclude.read_bytes())
        self.assertEqual(self.git("status", "--porcelain"), "")
        self.ok("-C", str(nested), "integrate", "claude", "--scope", "local", "--remove")
        self.assertEqual(exclude.read_bytes(), b"")

    def test_outside_git_there_is_nothing_to_exclude_and_nothing_to_say(self):
        plain = self.tmp / "plain"
        plain.mkdir()
        os.chdir(str(plain))
        self.ok("init", "--verify", "true")
        out = self.ok("integrate", "claude", "--scope", "local").out
        self.assertTrue((plain / ".claude" / "settings.local.json").is_file())
        self.assertNotIn("exclusion", out)
        self.ok("integrate", "claude", "--scope", "local", "--remove")
        self.assertFalse((plain / ".claude").exists())


ACTIVE = "HARNESS_PYTHON_ACTIVE"


class _Started(Exception):
    """The launcher's execv went through: the process would now be another interpreter."""


class LauncherTest(support.Sandbox):
    """bin/harness started by a Python older than 3.9.

    No such Python is on this machine, so the launcher is loaded as a module and
    handed a `sys` that says 3.8 and an `os` whose execv records instead of
    replacing the process. Only interpreters under the test's directory count
    as present, so what happens to be installed on the machine does not decide.
    """

    def setUp(self):
        super().setUp()
        self.launcher = self.tmp / "checkout" / "bin" / "harness"
        self.launcher.parent.mkdir(parents=True)
        shutil.copy2(str(support.LAUNCHER), str(self.launcher))
        self.running = self.interpreter("old/python3")
        self.environ = {"PATH": "", "HOME": os.environ["HOME"], "HARNESS_HOME": str(self.home)}
        self.started, self.considered, self.stderr = [], [], ""

    def interpreter(self, relative: str) -> Path:
        return executable(self.tmp / relative, "#!/bin/sh\n")

    def run_launcher(self, *argv: str, version=(3, 8, 18, "final", 0), exec_works: bool = False) -> int:
        name = "harness_launcher_under_test"
        loader = importlib.machinery.SourceFileLoader(name, str(self.launcher))
        module = importlib.util.module_from_spec(importlib.util.spec_from_loader(name, loader))
        saved, sys.dont_write_bytecode = sys.dont_write_bytecode, True
        try:
            loader.exec_module(module)
        finally:
            sys.dont_write_bytecode = saved

        def isfile(path):
            self.considered.append(path)
            return path.startswith(str(self.tmp) + os.sep) and os.path.isfile(path)

        def execv(path, args):
            self.started.append((path, list(args), self.environ.get(ACTIVE)))
            if exec_works:
                raise _Started(path)
            raise OSError(8, "Exec format error")

        fake_path = types.SimpleNamespace(**{key: getattr(os.path, key) for key in dir(os.path) if not key.startswith("__")})
        fake_path.isfile = isfile
        fake_os = types.SimpleNamespace(**{key: getattr(os, key) for key in dir(os) if not key.startswith("__")})
        fake_os.path, fake_os.environ, fake_os.execv = fake_path, self.environ, execv
        stderr = io.StringIO()
        module.os = fake_os
        module.sys = types.SimpleNamespace(version_info=version, executable=str(self.running), stderr=stderr,
                                           argv=[str(self.launcher)] + list(argv), path=[])
        try:
            return module.main()
        finally:
            self.stderr = stderr.getvalue()

    def test_an_old_python_moves_to_the_interpreter_the_installer_recorded(self):
        recorded = self.interpreter("installed/python3")
        (self.launcher.parent.parent / ".install").write_text("python=%s\nbin=%s\n" % (recorded, self.tmp / "bin"),
                                                              encoding="utf-8")
        self.environ["PATH"] = str(self.interpreter("path/python3.12").parent)
        with self.assertRaises(_Started):
            self.run_launcher("hook", "stop", "--agent", "claude", exec_works=True)
        self.assertEqual(self.started, [(str(recorded), [str(recorded), str(self.launcher), "hook", "stop", "--agent",
                                                          "claude"], "1")])

    def test_then_python3_n_by_name_newest_first_on_path_and_in_the_usual_places(self):
        first, second = self.interpreter("a/python3.10"), self.interpreter("b/python3.12")
        local = self.interpreter("home/.local/bin/python3.13")  # ~/.local/bin: HOME is the test's
        self.environ["PATH"] = "%s:%s" % (first.parent, second.parent)
        self.assertEqual(self.run_launcher("hook", "stop"), 0)
        self.assertEqual([path for path, _args, _marker in self.started], [str(local), str(second), str(first)])
        for place in ("/usr/local/bin/python3.20", "/opt/homebrew/bin/python3.9", str(first.parent / "python3.20")):
            self.assertIn(place, self.considered)
        self.assertNotIn(str(first.parent / "python3.8"), self.considered)

    def test_the_interpreter_already_running_is_not_started_again(self):
        same = self.tmp / "path" / "python3.11"
        same.parent.mkdir()
        same.symlink_to(self.running)
        self.environ["PATH"] = str(same.parent)
        self.run_launcher("hook", "stop")
        self.assertEqual(self.started, [])

    def test_with_nothing_newer_a_hook_leaves_a_record_and_lets_the_agent_go_on(self):
        self.assertEqual(self.run_launcher("hook", "pre-tool", "--agent", "claude"), 0)
        self.assertEqual(self.stderr, "", "a hook's stderr reaches the agent")
        records = (self.home / "journal" / "hook-errors.jsonl").read_text(encoding="utf-8").splitlines()
        record = json.loads(records[-1])
        self.assertEqual(record["event"], "pre-tool")
        self.assertTrue(record["error"].startswith("PythonTooOld: the launcher ran under Python 3.8"), record)
        self.assertIn("PythonTooOld", self.run_cli("doctor").out, "failing open is not failing silently")

    def test_with_nothing_newer_and_no_engineer_home_nothing_is_created(self):
        self.environ["HARNESS_HOME"] = str(self.tmp / "nobody")
        self.assertEqual(self.run_launcher("hook", "stop"), 0)
        self.assertFalse((self.tmp / "nobody").exists())

    def test_with_nothing_newer_a_command_says_what_it_needs(self):
        self.assertEqual(self.run_launcher("doctor"), 1)
        self.assertIn("harness needs Python 3.9 or newer; this is 3.8", self.stderr)
        self.assertIn("HARNESS_PYTHON", self.stderr)
        self.assertFalse((self.home / "journal" / "hook-errors.jsonl").exists())

    def test_a_start_that_fails_takes_the_marker_back(self):
        self.environ["PATH"] = str(self.interpreter("path/python3.12").parent)
        self.run_launcher("doctor")
        self.assertEqual(self.started[0][2], "1", "set for the interpreter it starts")
        self.assertNotIn(ACTIVE, self.environ)

    def test_a_relaunched_launcher_drops_the_marker_and_does_not_relaunch(self):
        self.environ[ACTIVE] = "1"
        self.environ["PATH"] = str(self.interpreter("path/python3.12").parent)
        self.assertEqual(self.run_launcher("hook", "stop"), 0)
        self.assertEqual(self.started, [])
        self.assertNotIn(ACTIVE, self.environ, "nothing harness starts may inherit it")

    def test_harness_python_wins_even_over_a_new_enough_python(self):
        chosen = self.interpreter("chosen/python")
        self.environ["HARNESS_PYTHON"] = str(chosen)
        with self.assertRaises(_Started):
            self.run_launcher("version", version=(3, 12, 0, "final", 0), exec_works=True)
        self.assertEqual(self.started[0][0], str(chosen))

    def test_an_old_python3_on_the_agents_path_runs_harness_through_the_recorded_one(self):
        # Real processes this time: the "old" python3 is this interpreter told it is 3.8.
        checkout = self.launcher.parent.parent
        (checkout / "src").symlink_to(support.SRC)
        used = self.tmp / "recorded.used"
        recorded = executable(self.tmp / "installed" / "python",
                              '#!/bin/sh\necho run >> "%s"\nexec "%s" "$@"\n' % (used, sys.executable))
        (checkout / ".install").write_text("python=%s\n" % recorded, encoding="utf-8")
        old = executable(self.tmp / "old-bin" / "python3", (
            "#!/bin/sh\nexec '%s' -c 'import runpy, sys; sys.version_info = (3, 8, 18, \"final\", 0); "
            "sys.argv = sys.argv[1:]; runpy.run_path(sys.argv[0], run_name=\"__main__\")' \"$@\"\n") % sys.executable)
        seen = self.tmp / "seen"
        tool = executable(self.tmp / "tools" / "happyclaw-tool",
                          '#!/bin/sh\nprintf %%s "${%s-absent}" > "%s"\ncat > /dev/null\n' % (ACTIVE, seen))
        environ = dict(os.environ, PATH="%s:%s:/usr/bin:/bin" % (old.parent, tool.parent))
        proc = subprocess.run([str(old), str(self.launcher), "channel", "key"], env=environ, timeout=60,
                              input=json.dumps({"title": "Approval needed"}).encode("utf-8"),
                              stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        self.assertEqual(proc.returncode, 0, proc.stderr.decode("utf-8", "replace"))
        self.assertEqual(used.read_text(encoding="utf-8"), "run\n")
        self.assertEqual(seen.read_text(encoding="utf-8"), "absent", "a program harness starts never inherits it")


class LauncherPathTest(_ToolHomes):
    """Hooks start this checkout's launcher by its absolute path, so PATH neither moves nor dates them."""

    def other_harness_first(self) -> str:
        elsewhere = executable(self.tmp / "elsewhere" / "harness", "#!/bin/sh\necho another harness\n").parent
        return "%s:%s" % (elsewhere, os.environ["PATH"])

    def test_hooks_name_this_checkouts_launcher_whatever_harness_is_on_path(self):
        self.ok("integrate", "claude", env={"PATH": self.other_harness_first()})
        launcher = shlex.quote(str(support.ROOT / "bin" / "harness"))
        commands = hook_commands(self.settings)
        self.assertEqual(len(commands), 7)
        for command in commands:
            self.assertTrue(command.startswith(launcher + " hook "), command)

    def test_doctor_does_not_call_the_wiring_out_of_date_when_path_changes(self):
        self.ok("integrate", "claude")
        for path in (os.environ["PATH"], self.other_harness_first(), "/usr/bin:/bin"):
            with self.subTest(PATH=path):
                out = self.run_cli("doctor", env={"PATH": path}).out
                self.assertIn("OK   Claude Code [enforced]: wired in (user)", out)
                self.assertNotIn("out of date", out)

    def test_doctor_says_whether_the_launcher_starts_with_the_path_a_desktop_app_gives(self):
        bare = executable(self.tmp / "bare" / "python3", '#!/bin/sh\nexec "%s" "$@"\n' % sys.executable).parent
        with mock.patch.object(doctor, "BARE_PATH", str(bare)):
            out = self.run_cli("doctor").out
        self.assertIn("OK   the hook launcher starts outside this shell too (PATH=%s)" % bare, out)
        empty = self.tmp / "empty"
        empty.mkdir()
        with mock.patch.object(doctor, "BARE_PATH", str(empty)):
            out = self.run_cli("doctor").out
        self.assertIn("WARN the hook launcher does not start with PATH=%s" % empty, out)
        self.assertIn("set python= in %s" % (support.ROOT / ".install"), out)


class DoctorWiringTest(_ToolHomes):
    """`harness doctor` says a tool is wired only when it is, and says what is missing when it is not."""

    project = True

    def line(self, out: str, label: str) -> str:
        lines = [line for line in out.splitlines() if (label + ":") in line]
        self.assertTrue(lines, "no line for %s in:\n%s" % (label, out))
        return lines[0]

    def install_plugin(self) -> None:
        (self.claude / "plugins").mkdir()
        (self.claude / "plugins" / "installed_plugins.json").write_text(
            json.dumps({"version": 2, "plugins": {"harness@harness": [{"scope": "user"}]}}), encoding="utf-8")

    def test_the_plugin_counts_as_wired_and_integrate_writes_nothing_beside_it(self):
        self.install_plugin()
        self.assertIn("OK   Claude Code [enforced]: wired in (as a Claude Code plugin)", self.run_cli("doctor").out)
        before = tree(self.user)
        out = self.ok("integrate", "claude").out
        self.assertIn("Claude Code already has harness as a plugin", out)
        self.assertIn("Nothing was written", out)
        self.assertEqual(tree(self.user), before)

    def test_a_plugin_that_is_switched_off_does_not_count(self):
        self.install_plugin()
        self.settings.write_text(json.dumps({"enabledPlugins": {"harness@harness": False}}), encoding="utf-8")
        self.assertNotIn("as a Claude Code plugin", self.run_cli("doctor").out)
        self.ok("integrate", "claude")
        self.assertEqual(len(hook_commands(self.settings)), 7)
        self.assertIn("OK   Claude Code [enforced]: wired in (user)", self.run_cli("doctor").out)

    def test_the_plugin_and_checkout_hooks_together_are_called_out(self):
        self.install_plugin()
        self.ok("integrate", "claude", "--scope", "local")
        out = self.run_cli("doctor").out
        self.assertIn("every hook runs twice", out)
        self.assertIn("`harness integrate claude --scope local --remove`", out)

    def test_a_shared_agents_md_block_alone_wires_neither_codex_nor_claude(self):
        (self.user / ".dsh").mkdir()
        self.ok("integrate", "dsh", "--scope", "project")
        self.assertIn(BEGIN, (self.repo / "AGENTS.md").read_text(encoding="utf-8"))
        out = self.run_cli("doctor").out
        self.assertIn("OK   dsh [contract]: wired in (project)", out)
        for label in ("Codex CLI (ChatGPT) [documented]", "Claude Code [enforced]"):
            self.assertIn(": present, not wired in", self.line(out, label))

    def test_a_contract_block_alone_in_codexs_home_is_not_codex_wired(self):
        (self.codex / "AGENTS.md").write_text(integrations.contract_block() + "\n", encoding="utf-8")
        self.assertIn(": present, not wired in", self.line(self.run_cli("doctor").out, "Codex CLI (ChatGPT) [documented]"))

    def test_partial_wiring_names_what_is_missing(self):
        self.ok("integrate", "claude")
        self.memory.unlink()
        self.assertIn("WARN Claude Code [enforced]: wired in (user), but incomplete: no contract in ~/.claude/CLAUDE.md"
                      " — run `harness integrate claude`", self.run_cli("doctor").out)
        (self.claude / "skills" / "harness").unlink()
        self.assertIn("incomplete: no contract in ~/.claude/CLAUDE.md; no skill in ~/.claude/skills/harness",
                      self.run_cli("doctor").out)
        self.ok("integrate", "claude")
        self.assertIn("OK   Claude Code [enforced]: wired in (user)", self.run_cli("doctor").out)

    def test_an_unreadable_file_is_a_warning_with_its_fix(self):
        self.ok("integrate", "claude")
        self.memory.write_bytes(b"# R\xe8gles\n")
        out = self.run_cli("doctor").out
        self.assertIn("WARN ~/.claude/CLAUDE.md is not UTF-8 text; harness will not rewrite it — fix the file, then "
                      "run `harness integrate claude`", out)
        self.assertIn("but incomplete", self.line(out, "Claude Code [enforced]"))

    def test_out_of_date_hooks_are_named_with_the_fix(self):
        self.ok("integrate", "claude")
        self.settings.write_text(self.settings.read_text(encoding="utf-8").replace(
            shlex.quote(integrations.launcher()), "/old/place/bin/harness"), encoding="utf-8")
        self.assertIn("WARN Claude Code [enforced]: out of date (user) — run `harness integrate claude`",
                      self.run_cli("doctor").out)


class RemoveDryRunTest(_ToolHomes):
    def test_it_says_what_would_be_removed_and_removes_nothing(self):
        self.ok("integrate", "claude")
        before = tree(self.user)
        out = self.ok("integrate", "claude", "--remove", "--dry-run").out
        for title in ("hooks in ~/.claude/settings.json", "contract in ~/.claude/CLAUDE.md",
                      "skill in ~/.claude/skills/harness"):
            self.assertIn("  %s: would be removed" % title, out)
        for wording in ("would be written", "would be updated", "up to date"):
            self.assertNotIn(wording, out)
        self.assertEqual(tree(self.user), before)

    def test_with_nothing_wired_there_is_nothing_to_remove(self):
        out = self.ok("integrate", "claude", "--remove", "--dry-run").out
        self.assertEqual(out.count(": nothing to remove"), 3, out)
        self.assertNotIn("would be", out)

    def test_a_backup_left_behind_is_something_to_remove(self):
        self.settings.write_text(json.dumps({"env": {"A": "1"}}), encoding="utf-8")
        self.ok("integrate", "claude")
        self.settings.write_text(json.dumps({"env": {"A": "1"}}), encoding="utf-8")  # hooks taken out by hand
        self.assertIn("hooks in ~/.claude/settings.json: would be removed",
                      self.ok("integrate", "claude", "--remove", "--dry-run").out)
        self.ok("integrate", "claude", "--remove")
        self.assertFalse((self.claude / "settings.json.harness-backup").exists())


class SecondEngineerTest(_ToolHomes):
    """Hooks name no engineer: the HARNESS_HOME of the agent's environment decides whose session it is."""

    project = True

    def test_hooks_carry_no_engineer_home(self):
        self.ok("integrate", "claude", "codex")
        for command in hook_commands(self.settings) + hook_commands(self.codex / "hooks.json"):
            self.assertNotIn("HARNESS_HOME", command)
            self.assertNotIn(str(self.home), command)

    def test_a_hook_belongs_to_the_engineer_named_where_the_agent_runs(self):
        self.ok("integrate", "claude")
        second = self.tmp / "second"
        self.ok("setup", "--name", "Linus", "--role", "kernel engineer", env={"HARNESS_HOME": str(second)})
        command = [command for command in hook_commands(self.settings) if " session-start " in command][0]
        payload = json.dumps({"session_id": "S1", "cwd": str(self.repo)}).encode("utf-8")
        for home, who in ((self.home, "You are Ada"), (second, "You are Linus")):
            with self.subTest(home=home):
                proc = subprocess.run(command, shell=True, input=payload, env=dict(os.environ, HARNESS_HOME=str(home)),
                                      stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=60)
                self.assertEqual(proc.returncode, 0, proc.stderr)
                self.assertIn(who, proc.stdout.decode("utf-8"))

    def test_an_engineer_outside_the_default_home_is_told_how_agents_find_it(self):
        note = "only when the agent is started with HARNESS_HOME=%s in its environment" % self.home
        self.assertIn(note, self.ok("integrate", "claude").out)
        self.assertIn(note, self.ok("setup").out)

    def test_the_default_home_needs_no_note_however_it_is_spelled(self):
        default = self.user / ".harness"
        os.environ.pop("HARNESS_HOME")
        self.ok("setup", "--name", "Grace")
        link = self.tmp / "link-to-home"
        link.symlink_to(default)
        for env in ({}, {"HARNESS_HOME": str(default)}, {"HARNESS_HOME": str(link)}, {"HARNESS_HOME": "~/.harness/"}):
            with self.subTest(env=env):
                out = self.ok("integrate", "claude", env=env).out + self.ok("setup", env=env).out
                self.assertNotIn("HARNESS_HOME=", out)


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
    unittest.main()

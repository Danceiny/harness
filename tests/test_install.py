"""install.sh: one command from nothing to a working engineer, and one command back out."""
from __future__ import annotations

import json
import os
import shutil
import subprocess
import unittest
from pathlib import Path

import harness
from tests import support

INSTALLER = support.ROOT / "install.sh"
IS_CHECKOUT = (support.ROOT / ".git").exists()


class InstallerTest(support.Sandbox):
    engineer = False
    SHELL = "sh"

    def setUp(self):
        super().setUp()
        self.user = Path(os.environ["HOME"])
        (self.user / ".claude").mkdir()
        os.environ.pop("HARNESS_HOME")  # the installer must find the default home by itself
        self.default_home = self.user / ".harness"

    def install(self, *args: str, env: dict | None = None) -> support.Result:
        environ = dict(os.environ)
        environ.update(env or {})
        proc = subprocess.run([self.SHELL, str(INSTALLER)] + list(args), cwd=str(self.tmp), env=environ,
                              stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=300)
        return support.Result(proc.returncode, proc.stdout.decode("utf-8", "replace"),
                              proc.stderr.decode("utf-8", "replace"))

    def harness(self, *args: str) -> support.Result:
        proc = subprocess.run([str(self.user / ".local" / "bin" / "harness")] + list(args), cwd=str(self.tmp),
                              env=dict(os.environ), stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=120)
        return support.Result(proc.returncode, proc.stdout.decode("utf-8", "replace"),
                              proc.stderr.decode("utf-8", "replace"))

    def our_hooks(self) -> list:
        path = self.user / ".claude" / "settings.json"
        if not path.exists():
            return []
        settings = json.loads(path.read_text(encoding="utf-8"))
        return [hook["command"] for groups in settings.get("hooks", {}).values() for group in groups
                for hook in group["hooks"]]

    def test_the_script_is_plain_posix_shell(self):
        for shell in ("sh", "dash", "bash"):
            if shutil.which(shell):
                with self.subTest(shell=shell):
                    proc = subprocess.run([shell, "-n", str(INSTALLER)], stderr=subprocess.PIPE)
                    self.assertEqual(proc.returncode, 0, proc.stderr.decode())

    def test_help_prints_the_options_and_installs_nothing(self):
        result = self.install("--help")
        self.assertEqual(result.code, 0)
        for option in ("--dir", "--bin", "--in-place", "--name", "--no-integrate", "--uninstall"):
            self.assertIn(option, result.out)
        self.assertFalse((self.user / ".local").exists())

    def test_an_unknown_option_stops_before_anything_is_touched(self):
        result = self.install("--frobnicate")
        self.assertEqual(result.code, 1)
        self.assertIn("unknown option", result.err)
        self.assertFalse((self.user / ".local").exists())

    @unittest.skipUnless(IS_CHECKOUT, "needs a git checkout to copy from")
    def test_one_command_installs_creates_the_engineer_and_wires_the_tools(self):
        result = self.install("--name", "Grace", "--role", "SRE", "--focus", "linux,observability")
        self.assertEqual(result.code, 0, result)
        code = self.user / ".local" / "share" / "harness"
        self.assertTrue((code / "bin" / "harness").is_file())
        self.assertEqual(self.harness("version").out.strip(), "harness %s" % harness.__version__)

        who = self.harness("whoami").out
        self.assertIn("Grace", who)
        self.assertIn("SRE", who)
        self.assertTrue((self.default_home / "policy.toml").is_file())

        hooks = self.our_hooks()
        self.assertEqual(len(hooks), 7)
        for command in hooks:
            self.assertIn(str(code / "bin" / "harness"), command, "hooks must point at the installed copy")
            self.assertNotIn(str(support.ROOT), command)
        self.assertTrue((self.user / ".claude" / "skills" / "harness" / "SKILL.md").is_file())
        self.assertIn("0 failure(s)", result.out)

        again = self.install()
        self.assertEqual(again.code, 0, again)
        self.assertIn("Engineer already exists", again.out)
        self.assertEqual(len(self.our_hooks()), 7, "installing twice must not double the hooks")
        self.assertIn("Grace", self.harness("whoami").out)

        out = self.install("--uninstall")
        self.assertEqual(out.code, 0, out)
        self.assertFalse((self.user / ".local" / "bin" / "harness").exists())
        self.assertEqual(self.our_hooks(), [])
        self.assertFalse((self.user / ".claude" / "settings.json").exists(), "it held only our hooks")
        self.assertFalse((self.user / ".claude" / "CLAUDE.md").exists())
        self.assertFalse((self.user / ".claude" / "skills" / "harness").exists())
        self.assertTrue((self.default_home / "engineer.toml").is_file(), "uninstalling keeps the engineer's memory")
        self.assertTrue(code.is_dir())

    def test_in_place_uses_the_checkout_where_it_is(self):
        result = self.install("--in-place", "--no-integrate", "--name", "Ada")
        self.assertEqual(result.code, 0, result)
        link = self.user / ".local" / "bin" / "harness"
        self.assertEqual(link.resolve(), (support.ROOT / "bin" / "harness").resolve())
        self.assertFalse((self.user / ".local" / "share" / "harness").exists())
        self.assertFalse((self.user / ".claude" / "settings.json").exists(), "--no-integrate wires nothing")

    def test_no_setup_installs_the_command_only(self):
        result = self.install("--in-place", "--no-setup", "--no-integrate")
        self.assertEqual(result.code, 0, result)
        self.assertFalse(self.default_home.exists())

    def test_another_home_is_another_engineer_on_the_same_machine(self):
        self.install("--in-place", "--no-integrate", "--name", "Ada", "--role", "backend engineer")
        second = str(self.tmp / "second-engineer")
        result = self.install("--in-place", "--no-integrate", "--name", "Linus", "--role", "kernel engineer",
                              env={"HARNESS_HOME": second})
        self.assertEqual(result.code, 0, result)
        self.assertIn("Ada", self.harness("whoami").out)
        os.environ["HARNESS_HOME"] = second
        self.assertIn("Linus", self.harness("whoami").out)

    def test_a_directory_that_is_not_harness_is_never_overwritten(self):
        occupied = self.tmp / "occupied"
        occupied.mkdir()
        (occupied / "precious.txt").write_text("mine\n", encoding="utf-8")
        result = self.install("--dir", str(occupied), "--no-setup", "--no-integrate")
        self.assertEqual(result.code, 1)
        self.assertIn("not a harness checkout", result.err)
        self.assertEqual((occupied / "precious.txt").read_text(encoding="utf-8"), "mine\n")

    def test_without_a_usable_python_it_says_what_is_needed(self):
        bin_dir = self.tmp / "onlygit"
        bin_dir.mkdir()
        for tool in ("git", "sh", "sed", "dirname", "ls", "mkdir", "rm", "ln", "printf", "cat"):
            found = shutil.which(tool)
            if found:
                (bin_dir / tool).symlink_to(found)
        result = self.install("--in-place", env={"PATH": str(bin_dir)})
        self.assertEqual(result.code, 1)
        self.assertIn("Python 3.9 or newer is required", result.err)



def _same_program(first: str, second: str) -> bool:
    one, two = shutil.which(first), shutil.which(second)
    return bool(one and two) and os.path.realpath(one) == os.path.realpath(two)


@unittest.skipUnless(shutil.which("dash") and not _same_program("sh", "dash"), "sh is already dash here, or dash is missing")
class InstallerUnderDashTest(InstallerTest):
    """`sh` is dash on Debian and Ubuntu: stricter than the bash or zsh that plays `sh` elsewhere."""

    SHELL = shutil.which("dash") or "dash"  # by path: one test empties PATH


if __name__ == "__main__":
    unittest.main()

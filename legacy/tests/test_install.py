"""install.sh: one command from nothing to a working engineer, and one command back out.

Every test installs from its own copy of the working tree (`support.checkout_copy`):
the installer writes a receipt into the checkout it installs, and a copy keeps that
out of the developer's checkout while testing the code as it is on disk.
"""
from __future__ import annotations

import json
import os
import re
import shutil
import stat
import subprocess
import sys
import unittest
from pathlib import Path

import harness
from tests import support

INSTALLER = support.ROOT / "install.sh"
ROOT_USER = hasattr(os, "geteuid") and os.geteuid() == 0  # permission bits do not stop root

# Stands in for a python3 older than 3.9 (none is needed on the machine): the real interpreter, told it is 3.8.
OLD_PYTHON = """#!/bin/sh
exec '%s' -c 'import runpy, sys; sys.version_info = (3, 8, 18, "final", 0); sys.argv = sys.argv[1:]; \
runpy.run_path(sys.argv[0], run_name="__main__")' "$@"
"""


class InstallerTest(support.Sandbox):
    engineer = False
    SHELL = "sh"

    def setUp(self):
        super().setUp()
        self.user = Path(os.environ["HOME"])
        (self.user / ".claude").mkdir()
        os.environ.pop("HARNESS_HOME")  # the installer must find the default home by itself
        self.default_home = self.user / ".harness"
        self.checkout = support.checkout_copy(self.tmp / "checkout")
        self.installer = self.checkout / "install.sh"
        self.code = self.user / ".local" / "share" / "harness"
        self.command = self.user / ".local" / "bin" / "harness"

    def shell(self, *args: str, cwd=None, env: dict | None = None, stdin: bytes | None = None) -> support.Result:
        """Run the shell under test with these arguments; ``stdin`` is what is piped into it."""
        environ = dict(os.environ)
        environ.update(env or {})
        feed = {"input": stdin} if stdin is not None else {"stdin": subprocess.DEVNULL}
        proc = subprocess.run([self.SHELL] + list(args), cwd=str(cwd or self.tmp), env=environ, stdout=subprocess.PIPE,
                              stderr=subprocess.PIPE, timeout=300, **feed)
        return support.Result(proc.returncode, proc.stdout.decode("utf-8", "replace"),
                              proc.stderr.decode("utf-8", "replace"))

    def install(self, *args: str, env: dict | None = None, installer: Path | None = None) -> support.Result:
        return self.shell(str(installer or self.installer), *args, env=env)

    def harness(self, *args: str, command: Path | None = None, env: dict | None = None) -> support.Result:
        environ = dict(os.environ)
        environ.update(env or {})
        proc = subprocess.run([str(command or self.command)] + list(args), cwd=str(self.tmp), env=environ,
                              stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=120)
        return support.Result(proc.returncode, proc.stdout.decode("utf-8", "replace"),
                              proc.stderr.decode("utf-8", "replace"))

    def our_hooks(self) -> list:
        path = self.user / ".claude" / "settings.json"
        if not path.exists():
            return []
        settings = json.loads(path.read_text(encoding="utf-8"))
        return [hook["command"] for groups in settings.get("hooks", {}).values() for group in groups
                for hook in group["hooks"]]

    def receipt(self, directory: Path) -> dict:
        lines = (directory / ".install").read_text(encoding="utf-8").splitlines()
        return dict(line.split("=", 1) for line in lines if "=" in line)

    def wrapper_python(self, name: str = "python-for-harness") -> tuple:
        """An interpreter that is not the `python3` on PATH, and a file that records each time it runs."""
        used = self.tmp / (name + ".used")
        wrapper = self.tmp / "pythons" / name
        wrapper.parent.mkdir(exist_ok=True)
        wrapper.write_text('#!/bin/sh\necho run >> "%s"\nexec "%s" "$@"\n' % (used, sys.executable), encoding="utf-8")
        wrapper.chmod(0o755)
        return wrapper, used

    # --- the script itself ---------------------------------------------------------------------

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
        self.assertFalse((self.checkout / ".install").exists())

    def test_help_names_exactly_the_options_the_script_accepts(self):
        script = self.installer.read_text(encoding="utf-8")
        loop = script[script.index('while [ "$#" -gt 0 ]'):script.index("done", script.index('while [ "$#" -gt 0 ]'))]
        accepted = set(re.findall(r"(?m)^\s+((?:-[a-z]\|)?--[a-z-]+)\)", loop))
        accepted = {name for label in accepted for name in label.split("|")}
        shown = self.install("--help").out
        listed = set(re.findall(r"(?m)^  (-h, --help|--[a-z-]+)", shown))
        listed = {name.strip() for entry in listed for name in entry.split(",")}
        self.assertEqual(listed, accepted)
        for variable in set(re.findall(r"HARNESS_[A-Z_]+", shown)):
            self.assertGreater(script.count(variable), shown.count(variable),
                               "--help names %s; the script must also read it" % variable)

    def test_help_works_when_the_script_is_piped_into_a_shell(self):
        result = self.shell("-s", "--", "--help", stdin=self.installer.read_bytes())
        self.assertEqual(result.code, 0, result)
        self.assertIn("--uninstall", result.out)
        self.assertIn("HARNESS_HOME", result.out)

    def test_an_unknown_option_stops_before_anything_is_touched(self):
        result = self.install("--frobnicate")
        self.assertEqual(result.code, 1)
        self.assertIn("unknown option", result.err)
        self.assertFalse((self.user / ".local").exists())

    # --- installing ----------------------------------------------------------------------------

    def test_one_command_installs_creates_the_engineer_and_wires_the_tools(self):
        result = self.install("--name", "Grace", "--role", "SRE", "--focus", "linux,observability")
        self.assertEqual(result.code, 0, result)
        self.assertTrue((self.code / "bin" / "harness").is_file())
        self.assertEqual(self.harness("version").out.strip(), "harness %s" % harness.__version__)

        who = self.harness("whoami").out
        self.assertIn("Grace", who)
        self.assertIn("SRE", who)
        self.assertTrue((self.default_home / "policy.toml").is_file())

        hooks = self.our_hooks()
        self.assertEqual(len(hooks), 7)
        for command in hooks:
            self.assertIn(str(self.code / "bin" / "harness"), command, "hooks must point at the installed copy")
            self.assertNotIn(str(self.checkout), command)
        self.assertTrue((self.user / ".claude" / "skills" / "harness" / "SKILL.md").is_file())
        self.assertIn("0 failure(s)", result.out)

        again = self.install()
        self.assertEqual(again.code, 0, again)
        self.assertIn("Engineer already exists", again.out)
        self.assertEqual(len(self.our_hooks()), 7, "installing twice must not double the hooks")
        self.assertIn("Grace", self.harness("whoami").out)

        out = self.install("--uninstall")
        self.assertEqual(out.code, 0, out)
        self.assertFalse(self.command.exists())
        self.assertEqual(self.our_hooks(), [])
        self.assertFalse((self.user / ".claude" / "settings.json").exists(), "it held only our hooks")
        self.assertFalse((self.user / ".claude" / "CLAUDE.md").exists())
        self.assertFalse((self.user / ".claude" / "skills").exists(), "the skills directory was harness's")
        self.assertEqual(os.listdir(str(self.user / ".claude")), [], "nothing harness made is left behind")
        self.assertTrue((self.default_home / "engineer.toml").is_file(), "uninstalling keeps the engineer's memory")
        self.assertTrue(self.code.is_dir())
        self.assertFalse((self.code / ".install").exists(), "the receipt goes with the installation")

    def test_installing_in_place_from_a_copy_never_writes_into_the_developers_checkout(self):
        receipt = support.ROOT / ".install"
        before = receipt.read_bytes() if receipt.exists() else None
        result = self.install("--in-place", "--no-setup", "--no-integrate")
        self.assertEqual(result.code, 0, result)
        self.assertTrue((self.checkout / ".install").is_file())
        self.assertEqual(receipt.read_bytes() if receipt.exists() else None, before)

    def test_the_receipt_records_the_python_that_works_and_where_the_command_went(self):
        bin_dir = self.tmp / "commands"
        result = self.install("--no-setup", "--no-integrate", "--bin", str(bin_dir))
        self.assertEqual(result.code, 0, result)
        receipt = self.receipt(self.code)
        self.assertEqual(receipt["bin"], str(bin_dir))
        python = receipt["python"]
        self.assertTrue(os.path.isabs(python) and os.access(python, os.X_OK), python)
        proc = subprocess.run([python, "-c", "import sys; print(sys.version_info >= (3, 9))"], stdout=subprocess.PIPE)
        self.assertEqual(proc.stdout.strip(), b"True")
        self.assertEqual(self.harness("version", command=bin_dir / "harness").code, 0)
        self.assertEqual(self.git("status", "--porcelain", cwd=self.code), "", "the receipt is not a change to the code")

    def test_in_place_uses_the_checkout_where_it_is(self):
        result = self.install("--in-place", "--no-integrate", "--name", "Ada")
        self.assertEqual(result.code, 0, result)
        self.assertEqual(self.command.resolve(), (self.checkout / "bin" / "harness").resolve())
        self.assertFalse(self.code.exists())
        self.assertFalse((self.user / ".claude" / "settings.json").exists(), "--no-integrate wires nothing")
        self.assertEqual(self.receipt(self.checkout)["bin"], str(self.command.parent))
        self.assertEqual(self.git("status", "--porcelain", cwd=self.checkout), "")

    def test_sh_install_sh_inside_the_checkout_knows_it_runs_from_a_checkout(self):
        # `sh install.sh` gives the script a $0 without a slash.
        result = self.shell("install.sh", "--in-place", "--no-setup", "--no-integrate", cwd=self.checkout)
        self.assertEqual(result.code, 0, result)
        self.assertIn("Using this checkout in place: %s" % self.checkout, result.out)
        self.assertEqual(self.command.resolve(), (self.checkout / "bin" / "harness").resolve())

    def test_piped_into_a_shell_it_does_not_take_the_working_directory_for_a_checkout(self):
        result = self.shell("-s", "--", "--in-place", "--no-setup", "--no-integrate",
                            stdin=self.installer.read_bytes(), cwd=self.checkout)
        self.assertEqual(result.code, 1, result)
        self.assertIn("--in-place only works when install.sh is run from a checkout", result.err)
        self.assertFalse(self.command.exists())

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
        self.assertIn("HARNESS_HOME=%s" % second, result.out, "the second engineer is told how its agents find it")
        self.assertIn("Ada", self.harness("whoami").out)
        self.assertIn("Linus", self.harness("whoami", env={"HARNESS_HOME": second}).out)

    # --- from an unpacked archive: files without history ------------------------------------------

    def archive(self, name: str = "unpacked", mark: str = "") -> Path:
        """This code the way a downloaded archive unpacks: the same files, and no repository."""
        directory = self.tmp / name
        shutil.copytree(str(self.checkout), str(directory), symlinks=True, ignore=shutil.ignore_patterns(".git"))
        if mark:
            (directory / "MARK").write_text(mark, encoding="utf-8")
        return directory

    def test_an_unpacked_archive_installs_by_copying_its_files(self):
        unpacked = self.archive()
        result = self.install("--name", "Ada", installer=unpacked / "install.sh")
        self.assertEqual(result.code, 0, result)
        self.assertIn("Copying these files", result.out)
        self.assertNotIn("fatal:", result.err)
        self.assertFalse((self.code / ".git").exists())
        self.assertFalse((unpacked / ".install").exists(), "the receipt belongs to the installed copy")
        self.assertEqual(self.receipt(self.code)["bin"], str(self.command.parent))
        self.assertTrue(all(str(self.code) in command for command in self.our_hooks()), self.our_hooks())
        shutil.rmtree(str(unpacked))  # what was downloaded can be thrown away
        self.assertEqual(self.harness("version").out.strip(), "harness %s" % harness.__version__)
        self.assertIn("Ada", self.harness("whoami").out)
        refused = self.harness("self", "update")
        self.assertEqual(refused.code, 1)
        self.assertIn("not a git checkout", refused.err)

    def test_a_newer_archive_replaces_the_copy_and_keeps_the_engineer(self):
        self.assertEqual(self.install("--name", "Ada", installer=self.archive("first", "one") / "install.sh").code, 0)
        self.assertEqual((self.code / "MARK").read_text(encoding="utf-8"), "one")
        result = self.install(installer=self.archive("second", "two") / "install.sh")
        self.assertEqual(result.code, 0, result)
        self.assertIn("Replacing the copy", result.out)
        self.assertEqual((self.code / "MARK").read_text(encoding="utf-8"), "two")
        self.assertEqual(self.beside_the_code(), ["harness"], "nothing left aside")
        self.assertIn("Ada", self.harness("whoami").out)
        self.assertTrue(self.our_hooks())
        again = self.install(installer=self.code / "install.sh")
        self.assertEqual(again.code, 0, again)
        self.assertIn("Using the copy", again.out)

    def test_a_checkout_replaces_an_archive_copy_and_brings_its_history(self):
        self.assertEqual(self.install("--no-setup", "--no-integrate", installer=self.archive() / "install.sh").code, 0)
        self.assertFalse((self.code / ".git").exists())
        self.assertEqual(self.install("--no-setup", "--no-integrate").code, 0)
        self.assertTrue((self.code / ".git").is_dir(), "from now on `harness self update` can pull")

    def test_an_archive_does_not_overwrite_a_git_installation(self):
        self.assertEqual(self.install("--no-setup", "--no-integrate").code, 0)
        head = subprocess.run(["git", "-C", str(self.code), "rev-parse", "HEAD"], stdout=subprocess.PIPE).stdout
        result = self.install("--no-setup", "--no-integrate", installer=self.archive(mark="x") / "install.sh")
        self.assertEqual(result.code, 1)
        self.assertIn("is a git checkout and these files are not", result.err)
        self.assertFalse((self.code / "MARK").exists())
        self.assertEqual(subprocess.run(["git", "-C", str(self.code), "rev-parse", "HEAD"],
                                        stdout=subprocess.PIPE).stdout, head)

    def test_uninstall_after_an_archive_install_takes_everything_back_out(self):
        unpacked = self.archive()
        self.assertEqual(self.install("--name", "Ada", installer=unpacked / "install.sh").code, 0)
        result = self.install("--uninstall", installer=unpacked / "install.sh")
        self.assertEqual(result.code, 0, result)
        self.assertEqual(self.our_hooks(), [])
        self.assertFalse(self.command.exists())

    def test_a_copy_is_replaced_only_where_the_installer_left_its_receipt(self):
        """The same files without the receipt may be anything: somebody's work on harness, say."""
        self.assertEqual(self.install("--no-setup", "--no-integrate", installer=self.archive("first", "one") / "install.sh").code, 0)
        (self.code / ".install").unlink()
        result = self.install("--no-setup", "--no-integrate", installer=self.archive("second", "two") / "install.sh")
        self.assertEqual(result.code, 1)
        self.assertIn("not a harness checkout", result.err)
        self.assertEqual((self.code / "MARK").read_text(encoding="utf-8"), "one")
        self.assertEqual(self.beside_the_code(), ["harness"])

    def test_a_worktree_or_submodule_checkout_is_never_replaced(self):
        """Its `.git` is a file: the directory is somebody's checkout, whatever receipt lies in it."""
        self.assertEqual(self.install("--no-setup", "--no-integrate", installer=self.archive("first", "one") / "install.sh").code, 0)
        (self.code / ".git").write_text("gitdir: ../elsewhere\n", encoding="utf-8")
        result = self.install("--no-setup", "--no-integrate", installer=self.archive("second", "two") / "install.sh")
        self.assertEqual(result.code, 1)
        self.assertIn("not a harness checkout", result.err)
        self.assertEqual((self.code / "MARK").read_text(encoding="utf-8"), "one")
        self.assertEqual(self.beside_the_code(), ["harness"])

    def test_a_copy_that_cannot_be_fetched_leaves_the_installed_one_whole(self):
        self.assertEqual(self.install("--name", "Ada", installer=self.archive("first", "one") / "install.sh").code, 0)
        result = self.piped("--no-setup", "--no-integrate", repo=self.tmp / "no-such-repository")
        self.assertEqual(result.code, 1)
        self.assertIn("could not fetch the code", result.err)
        self.assertIn("is as it was", result.err)
        self.assertEqual((self.code / "MARK").read_text(encoding="utf-8"), "one")
        self.assertEqual(self.beside_the_code(), ["harness"], "no half-fetched copy left beside it")
        self.assertIn("Ada", self.harness("whoami").out)

    # --- piped into a shell: the one-line install ----------------------------------------------------

    def piped(self, *args: str, repo: Path | None = None) -> support.Result:
        """`curl ... | sh -s -- ARGS`, cloning a repository on this machine in place of the one on GitHub."""
        return self.shell("-s", "--", "--repo", str(repo or self.checkout), *args, stdin=self.installer.read_bytes())

    def beside_the_code(self) -> list:
        return sorted(path.name for path in self.code.parent.iterdir())

    def test_piped_into_a_shell_it_clones_the_repository_and_makes_a_working_engineer(self):
        result = self.piped("--name", "Ada")
        self.assertEqual(result.code, 0, result)
        self.assertIn("Cloning %s (main)" % self.checkout, result.out)
        self.assertTrue((self.code / ".git").is_dir())
        self.assertEqual(self.beside_the_code(), ["harness"])
        self.assertEqual(self.harness("version").out.strip(), "harness %s" % harness.__version__)
        self.assertIn("Ada", self.harness("whoami").out)
        self.assertTrue(all(str(self.code) in command for command in self.our_hooks()), self.our_hooks())
        self.assertFalse((self.checkout / ".install").exists())

    def test_piped_again_it_brings_the_clone_up_to_date_and_keeps_the_engineer(self):
        self.assertEqual(self.piped("--name", "Ada").code, 0)
        (self.checkout / "NEWER").write_text("x\n", encoding="utf-8")
        self.git("add", "NEWER", cwd=self.checkout)
        self.git("commit", "-q", "-m", "newer", cwd=self.checkout)
        result = self.piped()
        self.assertEqual(result.code, 0, result)
        self.assertIn("Updating %s" % self.code, result.out)
        self.assertTrue((self.code / "NEWER").exists())
        self.assertIn("Ada", self.harness("whoami").out)
        self.assertEqual(self.harness("self", "update").code, 0, "and from now on harness can update itself")

    def test_piped_it_replaces_an_archive_copy_with_a_clone(self):
        self.assertEqual(self.install("--name", "Ada", installer=self.archive(mark="x") / "install.sh").code, 0)
        result = self.piped()
        self.assertEqual(result.code, 0, result)
        self.assertIn("Replacing the copy", result.out)
        self.assertTrue((self.code / ".git").is_dir())
        self.assertFalse((self.code / "MARK").exists())
        self.assertEqual(self.beside_the_code(), ["harness"])
        self.assertIn("Ada", self.harness("whoami").out)

    def test_a_repository_that_cannot_be_cloned_leaves_nothing_behind(self):
        result = self.piped("--no-setup", "--no-integrate", repo=self.tmp / "no-such-repository")
        self.assertEqual(result.code, 1)
        self.assertIn("could not fetch the code", result.err)
        self.assertFalse(self.code.exists())
        self.assertFalse(self.command.exists())
        self.assertEqual(self.beside_the_code(), [])

    def test_a_directory_that_is_not_harness_is_never_overwritten(self):
        occupied = self.tmp / "occupied"
        occupied.mkdir()
        (occupied / "precious.txt").write_text("mine\n", encoding="utf-8")
        result = self.install("--dir", str(occupied), "--no-setup", "--no-integrate")
        self.assertEqual(result.code, 1)
        self.assertIn("not a harness checkout", result.err)
        self.assertEqual(os.listdir(str(occupied)), ["precious.txt"])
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

    def test_a_tool_that_cannot_be_wired_does_not_stop_the_install(self):
        settings = self.user / ".claude" / "settings.json"
        settings.write_text("{ this is not json", encoding="utf-8")
        result = self.install("--in-place", "--name", "Ada")
        self.assertEqual(result.code, 1, result)
        self.assertIn("not valid JSON", result.err)
        self.assertIn("not every agent tool was wired", result.err)
        self.assertIn("==> Checking", result.out, "doctor still ran")
        self.assertIn("Add harness to your PATH", result.out)
        self.assertIn("Next: in a repository, run `harness init`", result.out)
        self.assertEqual(settings.read_text(encoding="utf-8"), "{ this is not json")
        self.assertFalse((self.user / ".claude" / "CLAUDE.md").exists(), "Claude Code is wired whole or not at all")
        self.assertEqual(self.harness("version").code, 0, "the command itself is installed")
        self.assertTrue((self.default_home / "engineer.toml").is_file())

    # --- the hooks' own interpreter --------------------------------------------------------------

    def test_the_launcher_falls_back_on_the_recorded_python_when_python3_is_too_old(self):
        wrapper, used = self.wrapper_python()
        result = self.install("--in-place", "--no-setup", "--no-integrate", env={"HARNESS_PYTHON": str(wrapper)})
        self.assertEqual(result.code, 0, result)
        self.assertEqual(self.receipt(self.checkout)["python"], str(wrapper))
        old = self.tmp / "old-python"
        old.mkdir()
        (old / "python3").write_text(OLD_PYTHON % sys.executable, encoding="utf-8")
        (old / "python3").chmod(0o755)
        used.unlink()
        # What an agent tool does: run the launcher by its path, with a PATH whose python3 is too old.
        bare = {"PATH": "%s:/usr/bin:/bin" % old}
        result = self.harness("version", command=self.checkout / "bin" / "harness", env=bare)
        self.assertEqual((result.code, result.out.strip()), (0, "harness %s" % harness.__version__), result)
        self.assertEqual(used.read_text(encoding="utf-8"), "run\n", "the interpreter in the receipt ran it")

    # --- taking it back out ----------------------------------------------------------------------

    def test_uninstall_finds_the_command_through_the_receipt(self):
        bin_dir = self.tmp / "my-bin"
        result = self.install("--bin", str(bin_dir), "--name", "Ada")
        self.assertEqual(result.code, 0, result)
        self.assertEqual(len(self.our_hooks()), 7)
        out = self.install("--uninstall")  # no --bin: the receipt in the default place says where it went
        self.assertEqual(out.code, 0, out)
        self.assertFalse((bin_dir / "harness").exists())
        self.assertIn("Removed %s" % (bin_dir / "harness"), out.out)
        self.assertEqual(self.our_hooks(), [])
        self.assertFalse((self.code / ".install").exists())

    def test_uninstall_from_the_installed_copy_needs_neither_dir_nor_bin(self):
        code, bin_dir = self.tmp / "tools" / "harness", self.tmp / "tools" / "bin"
        result = self.install("--dir", str(code), "--bin", str(bin_dir), "--name", "Ada")
        self.assertEqual(result.code, 0, result)
        self.assertEqual(len(self.our_hooks()), 7)
        out = self.install("--uninstall", installer=code / "install.sh")
        self.assertEqual(out.code, 0, out)
        self.assertFalse((bin_dir / "harness").exists())
        self.assertEqual(self.our_hooks(), [])
        self.assertFalse((code / ".install").exists())
        self.assertTrue(code.is_dir(), "the code is kept")

    def test_uninstall_of_an_in_place_installation(self):
        bin_dir = self.tmp / "b"
        result = self.install("--in-place", "--bin", str(bin_dir), "--name", "Ada")
        self.assertEqual(result.code, 0, result)
        out = self.install("--uninstall")
        self.assertEqual(out.code, 0, out)
        self.assertFalse((bin_dir / "harness").exists())
        self.assertFalse((self.checkout / ".install").exists())
        self.assertEqual(self.our_hooks(), [])

    def test_uninstall_removes_a_wrapper_command_that_starts_this_copy(self):
        wrapper, used = self.wrapper_python()
        result = self.install("--name", "Ada", env={"HARNESS_PYTHON": str(wrapper)})
        self.assertEqual(result.code, 0, result)
        self.assertFalse(self.command.is_symlink(), "python3 on PATH is not the one found: the command pins it")
        self.assertIn(str(self.code / "bin" / "harness"), self.command.read_text(encoding="utf-8"))
        used.unlink()
        out = self.install("--uninstall")
        self.assertEqual(out.code, 0, out)
        self.assertFalse(self.command.exists())
        self.assertEqual(self.our_hooks(), [])
        self.assertTrue(used.is_file(), "the tools were unwired with the interpreter in the receipt")

    def test_uninstall_leaves_a_command_that_starts_something_else(self):
        result = self.install("--name", "Ada")
        self.assertEqual(result.code, 0, result)
        self.command.unlink()
        mine = "#!/bin/sh\necho my own harness\n"
        self.command.write_text(mine, encoding="utf-8")
        out = self.install("--uninstall")
        self.assertEqual(out.code, 0, out)
        self.assertIn("Left %s alone" % self.command, out.out)
        self.assertEqual(self.command.read_text(encoding="utf-8"), mine)
        self.assertEqual(self.our_hooks(), [])

    @unittest.skipIf(ROOT_USER, "root writes read-only files")
    def test_uninstall_says_so_when_a_file_could_not_be_restored(self):
        result = self.install("--name", "Ada")
        self.assertEqual(result.code, 0, result)
        memory = self.user / ".claude" / "CLAUDE.md"
        before = memory.read_bytes()
        memory.chmod(0o444)
        self.addCleanup(memory.chmod, 0o644)
        out = self.install("--uninstall")
        self.assertEqual(out.code, 1, out)
        self.assertIn("read-only", out.err)
        self.assertIn("not every file could be restored", out.err)
        self.assertEqual(memory.read_bytes(), before, "a read-only file is never rewritten")
        self.assertEqual(stat.S_IMODE(memory.stat().st_mode), 0o444)
        self.assertEqual(self.our_hooks(), [], "what could be restored was")
        self.assertFalse(self.command.exists())

    def test_an_agent_cannot_uninstall_and_nothing_is_half_removed(self):
        """Taking harness out is the human's to do; a refusal must not leave the command gone and the hooks in."""
        self.assertEqual(self.install("--name", "Ada").code, 0)
        wired = self.our_hooks()
        self.assertTrue(wired)
        out = self.install("--uninstall", env={"CLAUDECODE": "1"})
        self.assertEqual(out.code, 1, out)
        self.assertIn("human's to do", out.err)
        self.assertIn("nothing was removed", out.err)
        self.assertEqual(self.our_hooks(), wired)
        self.assertTrue(self.command.exists())
        self.assertTrue((self.code / ".install").exists())
        self.assertEqual(self.install("--uninstall").code, 0, "the human, in their own shell, can")
        self.assertEqual(self.our_hooks(), [])

    def test_an_agent_can_install_and_reinstall_but_not_reset_the_engineer(self):
        agent = {"CLAUDECODE": "1"}
        self.assertEqual(self.install("--name", "Ada", env=agent).code, 0, "installing wires things in: allowed")
        self.assertEqual(self.install(env=agent).code, 0, "and installing again changes nothing that matters")
        refused = self.harness("setup", "--force", "--name", "Mallory", env=agent)
        self.assertEqual(refused.code, 4, refused)
        self.assertIn("human's to do", refused.err)
        self.assertIn("Ada", self.harness("whoami").out)
        self.assertEqual(self.harness("integrate", "--remove", "--dry-run", env=agent).code, 0, "looking is free")

    def test_uninstall_without_an_installation_says_where_it_looked(self):
        elsewhere = self.tmp / "nothing-here"
        out = self.install("--uninstall", "--dir", str(elsewhere))
        self.assertEqual(out.code, 1, out)
        self.assertIn("no harness installation at %s" % elsewhere, out.err)


def _same_program(first: str, second: str) -> bool:
    one, two = shutil.which(first), shutil.which(second)
    return bool(one and two) and os.path.realpath(one) == os.path.realpath(two)


@unittest.skipUnless(shutil.which("dash") and not _same_program("sh", "dash"), "sh is already dash here, or dash is missing")
class InstallerUnderDashTest(InstallerTest):
    """`sh` is dash on Debian and Ubuntu: stricter than the bash or zsh that plays `sh` elsewhere."""

    SHELL = shutil.which("dash") or "dash"  # by path: one test empties PATH


if __name__ == "__main__":
    unittest.main()

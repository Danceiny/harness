"""The shell reader: a command line as the simple commands it would run.

Nothing here runs a command. The reader only has to be good enough to say
"this line would run `npm publish` in that directory, fed that file".
"""
from __future__ import annotations

import os
import random
import tempfile
import time
import unittest
from pathlib import Path

from tests import support  # noqa: F401  (puts src/ on the path)

from harness import shell


class ShellReaderTest(unittest.TestCase):
    def setUp(self) -> None:
        self.dir = Path(tempfile.mkdtemp(prefix="harness-shell-")).resolve()
        self.addCleanup(support.shutil.rmtree, str(self.dir), True)
        (self.dir / "sub").mkdir()

    def read(self, command: str, variables=None) -> list:
        return shell.parse(command, str(self.dir), variables)

    def names(self, command: str) -> list:
        return [segment.name for segment in self.read(command)]

    def texts(self, command: str) -> list:
        return [segment.text for segment in self.read(command)]

    def test_one_command_is_one_segment(self):
        (segment,) = self.read("npm publish --tag next")
        self.assertEqual((segment.name, segment.args), ("npm", ["publish", "--tag", "next"]))
        self.assertEqual(segment.cwd, str(self.dir))
        self.assertEqual(segment.text, "npm publish --tag next")

    def test_every_way_of_joining_commands_is_a_boundary(self):
        self.assertEqual(self.names("a && b || c ; d | e & f"), list("abcdef"))
        self.assertEqual(self.names("a\nb\n\nc"), list("abc"))
        self.assertEqual(self.names("(a; b)"), ["a", "b"])
        self.assertEqual(self.names("{ a; b; }"), ["a", "b"])

    def test_control_words_are_not_commands(self):
        self.assertEqual(self.names("if true; then npm publish; else echo no; fi"), ["true", "npm", "echo"])
        self.assertEqual(self.names("for f in a b; do rm $f; done"), ["rm"])
        self.assertEqual(self.names("while read line; do echo $line; done"), ["read", "echo"])
        self.assertEqual(self.names("! npm publish"), ["npm"])

    def test_quotes_keep_words_together_and_comments_are_dropped(self):
        (segment,) = self.read("git commit -m 'npm publish' # npm publish")
        self.assertEqual(segment.args, ["commit", "-m", "npm publish"])
        (double,) = self.read('echo "a  b" c')
        self.assertEqual(double.args, ["a  b", "c"])
        self.assertEqual(self.read("echo it\\'s")[0].args, ["it's"])
        self.assertEqual(self.read("echo a#b")[0].args, ["a#b"], "a # inside a word starts nothing")

    def test_spacing_and_quoting_do_not_change_what_a_command_is(self):
        self.assertEqual(self.texts("npm   publish"), self.texts("npm publish"))
        self.assertEqual(self.texts("'npm' \"publish\""), self.texts("npm publish"))
        self.assertEqual(self.texts("npm \\\n  publish"), self.texts("npm publish"))

    def test_assignments_in_front_are_the_environment_not_the_command(self):
        (segment,) = self.read("FOO=1 BAR='two words' npm publish")
        self.assertEqual(segment.name, "npm")
        self.assertEqual(segment.env, {"FOO": "1", "BAR": "two words"})
        self.assertEqual(segment.text, "npm publish")
        self.assertEqual(segment.full, "FOO=1 BAR='two words' npm publish")

    def test_redirections_are_kept_apart_from_the_words(self):
        (segment,) = self.read("npm publish > out.log 2>&1")
        self.assertEqual(segment.args, ["publish"])
        self.assertEqual(segment.redirects, [(">", "out.log"), (">&", "1")])
        self.assertIn("> out.log", segment.text)
        (clobber,) = self.read("echo x >| f")
        self.assertEqual(clobber.redirects, [(">|", "f")])
        (append,) = self.read("echo x >>f")
        self.assertEqual(append.redirects, [(">>", "f")])

    def test_cd_moves_the_commands_that_follow(self):
        cd, npm = self.read("cd sub && npm publish")
        self.assertEqual((cd.name, cd.cwd), ("cd", str(self.dir)))
        self.assertEqual(npm.cwd, str(self.dir / "sub"))
        self.assertEqual(self.read("cd sub; cd ..; ls")[-1].cwd, str(self.dir))
        self.assertEqual(self.read("pushd sub && ls")[-1].cwd, str(self.dir / "sub"))

    def test_a_subshell_keeps_its_cd_to_itself(self):
        inside, outside = self.read("(cd sub; ls); pwd")[1:]
        self.assertEqual(inside.cwd, str(self.dir / "sub"))
        self.assertEqual(outside.cwd, str(self.dir))

    def test_variables_set_on_the_line_are_followed(self):
        segments = self.read("export P=%s/sub && cd $P && ls" % self.dir)
        self.assertEqual(segments[-1].cwd, str(self.dir / "sub"))
        (echo,) = self.read("X=%s; echo y > $X/file" % self.dir)
        self.assertEqual(shell.resolve(echo.redirects[0][1], echo), str(self.dir / "file"))
        self.assertEqual(shell.expand("$HOME/x", {"HOME": "/h"}), "/h/x")
        self.assertEqual(shell.expand("${HOME}/x", {"HOME": "/h"}), "/h/x")
        self.assertEqual(shell.expand("$UNSET/x", {}), "$UNSET/x", "an unknown variable is left as written")

    def test_wrappers_are_looked_through(self):
        for command in ("sudo npm publish", "sudo -u root npm publish", "env A=b npm publish", "nohup npm publish",
                        "time npm publish", "timeout 60 npm publish", "command npm publish", "nice -n 5 npm publish",
                        "xargs npm publish", "xargs -n1 npm publish", "exec npm publish", "stdbuf -oL npm publish"):
            with self.subTest(command=command):
                self.assertEqual(self.names(command)[-1], "npm", command)
                self.assertEqual(self.texts(command)[-1], "npm publish", command)
        self.assertEqual(self.read("env A=b npm publish")[-1].env, {"A": "b"})

    def test_a_script_given_to_a_shell_is_read_as_commands(self):
        for command in ("bash -c 'cd sub && npm publish'", "sh -lc \"cd sub && npm publish\"",
                        "bash <<EOF\ncd sub && npm publish\nEOF", "eval 'cd sub && npm publish'",
                        "echo 'cd sub && npm publish' | sh", "zsh -c 'cd sub; npm publish'"):
            with self.subTest(command=command):
                last = self.read(command)[-1]
                self.assertEqual((last.name, last.args, last.cwd), ("npm", ["publish"], str(self.dir / "sub")), command)

    def test_runners_and_module_flags_name_the_real_program(self):
        self.assertEqual(self.texts("python3 -m twine upload dist/*"), ["twine upload dist/*"])
        self.assertEqual(self.names("uv run twine upload x")[-1], "twine")
        self.assertEqual(self.names("npx changeset publish")[-1], "changeset")
        self.assertEqual(self.names("pipx run twine upload x")[-1], "twine")

    def test_command_substitution_is_a_command_too(self):
        self.assertIn("npm", self.names("echo $(npm publish)"))
        self.assertIn("npm", self.names("echo `npm publish`"))
        self.assertIn("npm", self.names('X="$(npm publish)"'))
        self.assertNotIn("npm", self.names("echo '$(npm publish)'"), "single quotes run nothing")

    def test_what_a_command_is_fed(self):
        (heredoc,) = self.read("mysql -h db <<EOF\nDROP TABLE x;\nEOF")
        self.assertEqual(heredoc.stdin, "DROP TABLE x;\n")
        self.assertEqual(self.read("mysql -h db <<< 'drop table x'")[0].stdin.strip(), "drop table x")
        self.assertEqual(self.read("mysql < drop.sql")[0].inputs, ["drop.sql"])
        self.assertEqual(self.read("cat a.sql b.sql | mysql -h db")[-1].inputs, ["a.sql", "b.sql"])
        self.assertEqual(self.read("echo 'drop table x' | mysql -h db")[-1].stdin.strip(), "drop table x")
        self.assertIn("FLUSHALL", self.read("printf 'FLUSHALL\\n' | redis-cli -h c")[-1].stdin)

    def test_a_command_sent_to_another_machine_is_marked(self):
        segments = self.read("ssh -p 22 deploy@prod-1 'systemctl restart app; echo ok'")
        self.assertEqual([(s.name, s.remote) for s in segments],
                         [("ssh", ""), ("systemctl", "prod-1"), ("echo", "prod-1")])
        self.assertEqual(segments[1].cwd, "", "a directory here says nothing about a directory there")
        pod = self.read("kubectl exec -it pg-0 -- psql -c 'select 1'")[-1]
        self.assertEqual((pod.name, pod.remote), ("psql", "k8s"))
        self.assertEqual(self.read("ssh prod-1")[0].name, "ssh")

    def test_find_exec_runs_what_it_names(self):
        self.assertEqual(self.texts("find . -name x -exec rm {} +")[-1], "rm {}")
        self.assertEqual(self.names("find . -name package.json -execdir npm publish ';'")[-1], "npm")

    def test_resolve_gives_the_real_path(self):
        (segment,) = self.read("cat sub/../sub/file")
        self.assertEqual(shell.resolve("sub/../sub/file", segment), str(self.dir / "sub" / "file"))
        self.assertEqual(shell.resolve("/etc/hosts", segment), os.path.realpath("/etc/hosts"))
        remote = self.read("ssh host 'cat file'")[-1]
        self.assertEqual(shell.resolve("file", remote), "", "a path on another machine is not a path here")
        home = self.read("cat ~/x")[0]
        self.assertEqual(shell.resolve("~/x", home), os.path.realpath(os.path.expanduser("~/x")))

    def test_quote_round_trips(self):
        for word in ("abc", "a b", "", "it's", "$HOME", "a;b", "*.txt", "ü"):
            with self.subTest(word=word):
                (segment,) = self.read("echo " + shell.quote(word))
                self.assertEqual(segment.args, [word])

    def test_nothing_makes_the_reader_fail(self):
        for command in ("", "   ", "'unterminated", '"also unterminated', "echo $(", "echo `", "((((", "))))", "a |", "| a",
                        "&&", "echo <<EOF", "echo <<", "if then fi", "cd", "cd ''", "\x00\x01\x02", "echo \\", ";;;",
                        "bash -c", "ssh", "sudo", "env", "xargs", "{", "}", "$(", "${", "a=$(b=$(c=$(d)))"):
            with self.subTest(command=command):
                self.assertIsInstance(self.read(command), list)
        rng = random.Random(20261217)
        alphabet = "ab 'c\"$(){}<>|&;\\\n`#=~/*-"
        for _ in range(2000):
            command = "".join(rng.choice(alphabet) for _ in range(rng.randint(1, 60)))
            try:
                self.read(command)
            except Exception as exc:  # pragma: no cover - the assertion message is the point
                self.fail("the reader failed on %r: %r" % (command, exc))

    def test_nesting_stops_at_a_fixed_depth(self):
        command = "npm publish"
        for _ in range(shell.MAX_DEPTH + 4):
            command = "bash -c " + shell.quote(command)
        segments = self.read(command)
        self.assertLessEqual(len(segments), shell.MAX_DEPTH + 2)
        self.assertEqual(segments[0].name, "bash")

    def test_reading_takes_time_in_proportion_to_the_length(self):
        for command in (" && ".join("echo step%d" % index for index in range(20000)),
                        "git add " + " ".join("f%d.py" % index for index in range(20000)),
                        "echo " + "'x' " * 20000, "echo " + "$(true) " * 3000,
                        "cat <<EOF\n" + "line\n" * 20000 + "EOF", "echo " + "\\\n" * 20000):
            started = time.perf_counter()
            self.read(command)
            self.assertLess(time.perf_counter() - started, 3.0, "%d bytes: %r..." % (len(command), command[:40]))


if __name__ == "__main__":
    unittest.main()

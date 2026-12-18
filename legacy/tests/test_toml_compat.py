"""The built-in TOML reader must give the same answers as ``tomllib``.

On Python 3.9 and 3.10 the small parser is the only one harness has, so every
test here asserts the expected value through it; where ``tomllib`` exists (3.11+)
the same text is also read by ``tomllib`` and must give the same answer.
"""
from __future__ import annotations

import datetime as dt
import os
import re
import sys
import unittest
from unittest import mock

from tests import support
from harness import auth, config, paths, toml_compat

try:  # Python >= 3.11
    import tomllib
except ImportError:  # Python 3.9 / 3.10: only the built-in parser exists
    tomllib = None


def mini(text: str) -> dict:
    """Read with the built-in parser, whatever the interpreter offers."""
    return toml_compat._MiniParser(text).parse()


def tomllib_reads(text: str) -> bool:
    try:
        tomllib.loads(text)
    except tomllib.TOMLDecodeError:
        return False
    return True


_EXAMPLE = re.compile(r"\[\[?[A-Za-z0-9_.\-\"' ]+\]\]?\s*(#.*)?|[A-Za-z0-9_-]+\s*=\s*\S.*")


def uncomment_examples(text: str) -> str:
    """Uncomment the lines of a template that are TOML (tables and assignments), not prose."""
    out = []
    for line in text.split("\n"):
        match = re.match(r"# ?(.*)$", line)
        if match and _EXAMPLE.fullmatch(match.group(1)):
            out.append(match.group(1))
        else:
            out.append(line)
    return "\n".join(out)


class ReadsAs(unittest.TestCase):
    def assertReadsAs(self, text: str, expected: dict) -> None:
        self.assertEqual(mini(text), expected, "the built-in parser")
        if tomllib is not None:
            self.assertEqual(tomllib.loads(text), expected, "tomllib")

    def assertBothAgree(self, text: str) -> dict:
        """The built-in parser's answer, after checking tomllib gives the same one."""
        parsed = mini(text)
        if tomllib is not None:
            self.assertEqual(tomllib.loads(text), parsed)
        return parsed


class ShippedFilesTest(ReadsAs):
    """Every TOML file harness ships or writes."""

    def setUp(self):
        self.policy_text = (paths.DATA / "policy.default.toml").read_text(encoding="utf-8")

    @unittest.skipUnless(tomllib, "needs tomllib (Python 3.11+)")
    def test_the_builtin_policy_reads_the_same_with_both_parsers(self):
        self.assertEqual(mini(self.policy_text), tomllib.loads(self.policy_text))

    def test_the_builtin_policy_has_its_defaults_scenarios_and_every_rule(self):
        policy = self.assertBothAgree(self.policy_text)
        self.assertEqual(policy["defaults"], {"auto_after": 3})
        self.assertEqual(list(policy["scenario"]),
                         ["money", "external-message", "data-loss", "exposure", "publish", "owner-decision"])
        rule_blocks = re.findall(r"(?m)^\[\[rule\]\]$", self.policy_text)
        self.assertEqual(len(policy["rule"]), len(rule_blocks))
        for rule in policy["rule"]:
            self.assertTrue(rule.get("id") and rule.get("scenario") and rule.get("reason"), rule)

    def test_every_regex_in_the_builtin_policy_reads_back_exactly_as_written(self):
        # A literal string is the characters between its quotes, so the file is its own oracle.
        expected, index = [], -1
        for line in self.policy_text.splitlines():
            if line == "[[rule]]":
                expected.append({})
                index += 1
                continue
            match = re.fullmatch(r"(\w+) = '(.*)'", line)
            if match and index >= 0:
                expected[index][match.group(1)] = match.group(2)
        policy = self.assertBothAgree(self.policy_text)
        self.assertGreater(sum(len(fields) for fields in expected), 20)
        for rule, fields in zip(policy["rule"], expected):
            for key, value in fields.items():
                self.assertEqual(rule[key], value, "%s.%s" % (rule["id"], key))

    def test_the_engineer_template_reads_back_the_identity_it_was_given(self):
        identity = {"id": "ada-test", "name": 'Ada "the coder" O\'Neil', "role": "back\\end",
                    "focus": ["api", "中文", "C:\\tmp\\x"], "language": "zh-CN",
                    "bio": "Line one\nLine two\twith a tab — and ✓"}
        parsed = self.assertBothAgree(config.engineer_toml(identity))
        self.assertEqual(parsed["engineer"], identity)
        self.assertEqual(parsed["tiers"], {"flagship": {"agent": "claude", "model": "opus"},
                                           "flash": {"agent": "claude", "model": "haiku"}})
        self.assertEqual(parsed["retention"], {"evidence_days": 90})
        self.assertEqual(parsed["memory"], {"backend": "auto"})
        self.assertEqual(parsed["notify"], {"command": ""})

    def test_the_engineer_template_with_its_examples_uncommented_reads_the_same_with_both_parsers(self):
        text = uncomment_examples(config.engineer_toml({"id": "ada", "name": "Ada"}))
        self.assertIn("\n[runners.claude]\n", text)
        parsed = self.assertBothAgree(text)
        self.assertEqual(parsed["runners"]["claude"]["extra"], ["--permission-mode", "acceptEdits"])

    def test_the_project_template_reads_back_the_gate_it_was_given(self):
        verify = "make test && echo 'ok' \"done\" \\ C:\\x"
        name = 'Acme "API" — 中文'
        parsed = self.assertBothAgree(config.project_toml("acme-api", name, verify, "Detected: a Makefile."))
        self.assertEqual(parsed, {"project": {"id": "acme-api", "name": name},
                                  "gates": {"verify": verify, "timeout_minutes": 30}})

    def test_the_project_template_without_a_gate_has_an_empty_verify(self):
        parsed = self.assertBothAgree(config.project_toml("p", "p", "", "Nothing detected."))
        self.assertEqual(parsed["gates"]["verify"], "")

    def test_the_project_template_with_its_examples_uncommented_reads_the_same_with_both_parsers(self):
        text = uncomment_examples(config.project_toml("p", "p", "make test", "Detected."))
        parsed = self.assertBothAgree(text)
        self.assertEqual(parsed["dod"]["item"], [{"id": "api-tests", "text": "Backend API tests pass",
                                                  "run": "make test-api", "when": ["api/**", "server/**"]}])
        self.assertEqual(sorted(parsed["tools"]), ["deploy-staging", "prod-migrate"])
        self.assertEqual(parsed["auth"]["rule"][0]["command"], r"^ssh\s+(?:\S+@)?prod-")

    def test_the_policy_template_as_shipped_is_empty_for_both_parsers(self):
        self.assertReadsAs(auth.POLICY_TEMPLATE, {})

    def test_the_policy_template_with_its_examples_uncommented_reads_the_same_with_both_parsers(self):
        text = uncomment_examples(auth.POLICY_TEMPLATE)
        parsed = self.assertBothAgree(text)
        self.assertEqual(parsed["defaults"], {"auto_after": 3})
        self.assertEqual(parsed["scenario"]["money"], {"auto_after": 0})
        self.assertEqual(parsed["scenario"]["publish"], {"mode": "deny"})
        self.assertEqual(parsed["rule"][0]["command"], r"^mysqldump\b.*\bcustomers\b")
        self.assertEqual(parsed["rule"][1]["command"], r"hooks\.slack\.com/services/T000/B000/")


class GeneratedFilesTest(support.Sandbox, ReadsAs):
    project = True

    def test_the_files_setup_and_init_wrote_read_the_same_with_both_parsers(self):
        for path in (paths.engineer_config(), paths.policy_file(), self.repo / ".harness" / "project.toml"):
            with self.subTest(path=path.name):
                parsed = self.assertBothAgree(path.read_text(encoding="utf-8"))
                self.assertIsInstance(parsed, dict)
        engineer = mini(paths.engineer_config().read_text(encoding="utf-8"))
        self.assertEqual(engineer["engineer"]["id"], "ada-test")
        project = mini((self.repo / ".harness" / "project.toml").read_text(encoding="utf-8"))
        self.assertEqual(project["gates"]["verify"], "test -f app.txt")


class StringsTest(ReadsAs):
    def test_basic_strings_process_every_escape(self):
        self.assertReadsAs('a = "tab\\there \\"q\\" back\\\\slash \\u00e9 \\U0001F600 nl\\n cr\\r b\\b f\\f"\n',
                           {"a": 'tab\there "q" back\\slash é 😀 nl\n cr\r b\b f\f'})

    def test_literal_strings_keep_backslashes_and_double_quotes(self):
        self.assertReadsAs("a = 'C:\\new\\table \"quoted\" \\d+'\n", {"a": 'C:\\new\\table "quoted" \\d+'})

    def test_a_multi_line_basic_string_trims_the_first_newline_and_joins_continued_lines(self):
        text = 'a = """\nline one\\nline two \\\n      continued\nlast"""\n'
        self.assertReadsAs(text, {"a": "line one\nline two continued\nlast"})

    def test_a_multi_line_literal_string_is_kept_verbatim(self):
        text = "a = '''\nIt's raw: \\n stays, \"quotes\" stay\n  indented'''\n"
        self.assertReadsAs(text, {"a": "It's raw: \\n stays, \"quotes\" stay\n  indented"})

    def test_quotes_right_before_the_closing_delimiter_belong_to_the_string(self):
        # TOML allows one or two quotes right before a closing """ (or ''').
        self.assertReadsAs('a = """He said "hi""""\nb = \'\'\'it\'s\'\'\'\'\n', {"a": 'He said "hi"', "b": "it's'"})

    def test_a_line_ending_backslash_may_be_followed_by_spaces(self):
        # "When the last non-whitespace character on a line is an unescaped \, it is trimmed
        # along with all whitespace" — trailing spaces after the backslash included.
        self.assertReadsAs('a = """one \\   \n    two"""\n', {"a": "one two"})

    def test_a_hash_inside_a_string_is_not_a_comment(self):
        self.assertReadsAs("a = \"x # y\" # comment\nb = 'z # w'#c\n", {"a": "x # y", "b": "z # w"})


class StructureTest(ReadsAs):
    def test_arrays_may_span_lines_with_comments_and_a_trailing_comma(self):
        text = 'a = [\n  "one", # first\n  # a comment line\n  "two",\n]\nb = [ ]\n'
        self.assertReadsAs(text, {"a": ["one", "two"], "b": []})

    def test_arrays_may_nest_and_mix_types(self):
        self.assertReadsAs('a = [[1, 2], ["x"], [], [true, 1.5]]\n', {"a": [[1, 2], ["x"], [], [True, 1.5]]})

    def test_inline_comments_end_values(self):
        self.assertReadsAs("a = 1 # one\nb = true # yes\nc = [1] # list\n[t] # table\nd = 2\n",
                           {"a": 1, "b": True, "c": [1], "t": {"d": 2}})

    def test_dotted_table_headers_and_dotted_keys_nest(self):
        text = '[a.b.c]\nx = 1\n[ p . "q r" ]\ny = 2\n[s]\nu.v = 3\nu.w = 4\n'
        self.assertReadsAs(text, {"a": {"b": {"c": {"x": 1}}}, "p": {"q r": {"y": 2}},
                                  "s": {"u": {"v": 3, "w": 4}}})

    def test_a_super_table_may_follow_its_sub_table(self):
        self.assertReadsAs("[a.b]\nx = 1\n[a]\ny = 2\n", {"a": {"b": {"x": 1}, "y": 2}})

    def test_arrays_of_tables_collect_each_block_with_its_sub_tables(self):
        text = ('[[fruit]]\nname = "apple"\n[fruit.physical]\ncolor = "red"\n[[fruit.variety]]\nname = "fuji"\n'
                '[[fruit.variety]]\nname = "gala"\n\n[[fruit]]\nname = "banana"\n')
        self.assertReadsAs(text, {"fruit": [
            {"name": "apple", "physical": {"color": "red"}, "variety": [{"name": "fuji"}, {"name": "gala"}]},
            {"name": "banana"}]})

    def test_booleans_integers_and_floats(self):
        text = ("t = true\nf = false\nzero = 0\nneg = -17\npos = +5\nbig = 1_000_000\npi = 3.14\n"
                "half = -0.5\nexp = 1e3\navogadro = 6.02E+23\nsmall = -2.5e-3\nmixed = 1_000.5\n")
        self.assertReadsAs(text, {"t": True, "f": False, "zero": 0, "neg": -17, "pos": 5, "big": 1000000,
                                  "pi": 3.14, "half": -0.5, "exp": 1000.0, "avogadro": 6.02e23,
                                  "small": -0.0025, "mixed": 1000.5})

    def test_quoted_keys_may_hold_dots_spaces_and_unicode(self):
        text = '"a.b" = 1\n\'c d\' = 2\n"ключ" = 3\ne."f.g" = 4\n"" = 5\n'
        self.assertReadsAs(text, {"a.b": 1, "c d": 2, "ключ": 3, "e": {"f.g": 4}, "": 5})

    def test_inline_tables_nest(self):
        self.assertReadsAs('a = { b = 1, c = { d = "x" }, e = [1, 2] }\nf = {}\n',
                           {"a": {"b": 1, "c": {"d": "x"}, "e": [1, 2]}, "f": {}})

    def test_crlf_line_endings_read_like_lf(self):
        self.assertReadsAs('a = 1\r\n[t]\r\nb = "x"\r\n', {"a": 1, "t": {"b": "x"}})

    def test_indented_keys_and_headers_are_allowed(self):
        self.assertReadsAs("  [a]\n\tb = 1\n    c = 'x'\n", {"a": {"b": 1, "c": "x"}})

    def test_documents_of_only_whitespace_and_comments_are_empty(self):
        self.assertReadsAs("", {})
        self.assertReadsAs("# only a comment\n\n   # another\n\n", {})


class ErrorsTest(unittest.TestCase):
    def test_dates_are_refused_rather_than_read_as_numbers(self):
        with self.assertRaises(toml_compat.TomlError):
            mini("released = 2026-01-01\n")

    def test_an_error_names_its_line(self):
        with self.assertRaises(toml_compat.TomlError) as caught:
            mini('a = 1\nb = 2\nc = "unterminated\n')
        self.assertIn("line 3", str(caught.exception))

    def test_a_duplicate_key_is_refused_by_either_parser(self):
        for force in ("1", ""):
            with self.subTest(force_builtin=bool(force)):
                with mock.patch.dict(os.environ, {"HARNESS_FORCE_MINITOML": force}):
                    with self.assertRaises(toml_compat.TomlError):
                        toml_compat.loads("a = 1\na = 2\n")

    def test_a_bad_escape_is_refused(self):
        with self.assertRaises(toml_compat.TomlError):
            mini('a = "\\q"\n')

    def test_text_after_a_value_is_refused(self):
        with self.assertRaises(toml_compat.TomlError):
            mini('a = "x" y\n')

    def test_toml_errors_are_value_errors(self):
        self.assertTrue(issubclass(toml_compat.TomlError, ValueError))


class DispatchTest(support.Sandbox):
    engineer = False

    def test_forcing_the_builtin_parser_refuses_what_only_tomllib_reads(self):
        with mock.patch.dict(os.environ, {"HARNESS_FORCE_MINITOML": "1"}):
            with self.assertRaises(toml_compat.TomlError):
                toml_compat.loads("released = 2026-01-01\n")

    @unittest.skipUnless(tomllib, "needs tomllib (Python 3.11+)")
    def test_loads_uses_tomllib_when_the_interpreter_has_it(self):
        with mock.patch.dict(os.environ, {"HARNESS_FORCE_MINITOML": ""}):
            self.assertEqual(toml_compat.loads("released = 2026-01-01\n"), {"released": dt.date(2026, 1, 1)})

    def test_load_reads_a_utf8_file(self):
        path = self.tmp / "x.toml"
        path.write_text('name = "设计 ✓"\n', encoding="utf-8")
        for force in ("1", ""):
            with self.subTest(force_builtin=bool(force)):
                with mock.patch.dict(os.environ, {"HARNESS_FORCE_MINITOML": force}):
                    self.assertEqual(toml_compat.load(path), {"name": "设计 ✓"})


STRINGS = (
    "plain words", "", 'say "hello"', "it's", "both ' and \"", "back\\slash", "C:\\Users\\ada\\new\\table",
    r"^\d+\.\d+$", "ends with a backslash \\", "\\", '"', "'", "line one\nline two", "tab\there",
    "carriage\rreturn", "windows\r\nline", "bell \x07 and escape \x1b", "中文：完成了 — em dash ✓", "emoji 😀",
    "# not a comment", "[not a table]", "key = value", "'''", '"""', "\\n is not a newline", " spaces around ",
    "quote at the end'", "\u00e9 and e\u0301",
)


class FormatTest(ReadsAs):
    def test_every_kind_of_string_round_trips_through_both_parsers(self):
        for value in STRINGS:
            with self.subTest(value=value):
                self.assertReadsAs(toml_compat.format_table("t", {"v": value}), {"t": {"v": value}})

    def test_strings_inside_lists_round_trip(self):
        values = list(STRINGS)
        self.assertReadsAs("v = %s\n" % toml_compat.format_value(values), {"v": values})

    def test_a_delete_character_is_escaped_and_round_trips(self):
        # TOML forbids a raw U+007F in any string, like the other control characters.
        for value in ("rub\x7fout", "back\\slash and \x7f"):
            with self.subTest(value=value):
                written = toml_compat.format_value(value)
                self.assertNotIn("\x7f", written)
                self.assertReadsAs("v = %s\n" % written, {"v": value})

    def test_numbers_and_booleans_round_trip(self):
        for value in (0, -1, 42, 10 ** 15, 0.5, -2.25, 3.0, 1e-05, 1e16, -0.0, True, False):
            with self.subTest(value=value):
                parsed = mini("v = %s\n" % toml_compat.format_value(value))["v"]
                self.assertEqual(parsed, value)
                self.assertIs(type(parsed), type(value))
                self.assertReadsAs("v = %s\n" % toml_compat.format_value(value), {"v": value})

    def test_nested_and_mixed_lists_round_trip(self):
        value = [[1, 2], ["a\\b", "it's"], [], [True, 2.5, "x"]]
        self.assertReadsAs("v = %s\n" % toml_compat.format_value(value), {"v": value})

    def test_a_tuple_is_written_as_a_list(self):
        self.assertReadsAs("v = %s\n" % toml_compat.format_value(("a", 1)), {"v": ["a", 1]})

    def test_a_windows_path_is_written_as_a_readable_literal_string(self):
        self.assertEqual(toml_compat.format_value("C:\\work\\new"), "'C:\\work\\new'")

    def test_values_toml_cannot_hold_are_refused(self):
        for value in (None, {"a": 1}, object()):
            with self.subTest(value=value):
                with self.assertRaises(TypeError):
                    toml_compat.format_value(value)

    def test_a_table_skips_none_values(self):
        text = toml_compat.format_table("t", {"a": 1, "b": None, "c": "x"})
        self.assertReadsAs(text, {"t": {"a": 1, "c": "x"}})

    def test_array_blocks_appended_one_after_another_build_one_array(self):
        text = (toml_compat.format_table("dod.item", {"id": "a", "when": ["src/**"]}, array=True)
                + toml_compat.format_table("dod.item", {"id": "b", "run": "make 'x'"}, array=True))
        self.assertTrue(text.startswith("[[dod.item]]\n"))
        self.assertReadsAs(text, {"dod": {"item": [{"id": "a", "when": ["src/**"]}, {"id": "b", "run": "make 'x'"}]}})

    def test_a_dotted_header_nests(self):
        self.assertReadsAs(toml_compat.format_table("tools.deploy", {"run": "make deploy"}),
                           {"tools": {"deploy": {"run": "make deploy"}}})



class SameAnswerAsTomllibTest(ReadsAs):
    """A file that loads on Python 3.9 must load on 3.13, and the other way round."""

    Q3, S3 = '"' * 3, "'" * 3
    ACCEPTED = (
        "a = 0x1F\nb = 0o17\nc = 0b101\nd = 1_000\ne = -0.5e-3\nf = +1",
        "a = inf\nb = -inf\nc = +inf",
        "a = 1e10\nb = 1E+5\nc = 6.26e-34\nd = 0.0\ne = -0",
        "[a.b]\nx = 1\n[a]\ny = 2",
        "[x]\n[x.y.z]\n[x.y]\nq = 1",
        "[[r]]\nid = 1\n[r.m]\nk = 1\n[[r]]\nid = 2\n[r.m]\nk = 2",
        "a.b = 1\na.c = 2\n[a.d]\ne = 3",
        "[a]\nb.c = 1\n[a.b.d]\ne = 2",
        "a = {b = 1, c.d = 2}",
        "a = {}\nb = { c = {} }",
        "a = [1, [2, 3], {x = 1}]",
        "a = [\n  1, # one\n  2,\n]",
        "\"a b\".c = 1\n'd.e' = 2",
        "[ a . b ]\nc = 1",
        "a = \"tab\there\"",
        "a = \"\\u00e9\\U0001F600\"",
        "a = 'C:\\temp\\new'",
        "a = " + Q3 + "x" + Q3 + '""',
        "a = " + Q3 + "  \\\n\n   x" + Q3,
        "a = \"\"\nb = ''\nc = " + Q3 + Q3 + "\nd = " + S3 + S3,
    )
    REJECTED = (
        "a = 007", "a = 08", "a = 0_1", "a = 1__0", "a = 1_", "a = .5", "a = 5.", "a = 1.e3", "a = 1e", "a = -",
        "a = 0x", "a = +0x1", "a = nan1", "a = truely", "a = 1 2",
        "a = {b = 1, b = 2}", "a = {b.c = 1, b = 2}",
        "[a]\nx = 1\n[a]\ny = 2", "a = {}\n[a]\nb = 1", "a = {b = 1}\na.c = 2", "a = {b = {c = 1}}\na.b.d = 2",
        "a.b = 1\n[a]\nc = 2", "[a.b]\nx = 1\n[a]\nb.y = 2",
        "a = [1]\n[[a]]\nb = 1", "[[a]]\n[a]", "[a]\n[[a]]",
        "a = \"x\x7fy\"", "a = 'x\x01y'", "a = 1 # c\x00", "a = \"x\"\r",
        "a = \"\\ud800\"", "a = " + Q3 + "x\\ y" + Q3, "a = " + Q3 + "x" + Q3 + '""" ',
        "a = 1\na = 2", "[a\nb = 1", "a = [1 2]", "a = \"unterminated", "= 1",
    )

    def test_what_tomllib_reads_the_built_in_parser_reads_the_same(self):
        for text in self.ACCEPTED:
            with self.subTest(text=text):
                self.assertBothAgree(text)

    def test_what_tomllib_refuses_the_built_in_parser_refuses(self):
        for text in self.REJECTED:
            with self.subTest(text=text):
                with self.assertRaises(toml_compat.TomlError):
                    mini(text)
                if tomllib is not None:
                    with self.assertRaises(tomllib.TOMLDecodeError):
                        tomllib.loads(text)

    # What TOML 1.1 added. Python 3.15's tomllib reads it; 3.9 to 3.14 do not, so harness refuses it everywhere.
    TOML_1_1 = (
        "a = {b = 1,}", "a = {\n  b = 1\n}", "a = {b = 1, # one\n}", "a = \"\\x41\"", "a = \"\\e\"",
        "t = 07:32", "d = 1979-05-27T07:32Z", "d = 1979-05-27 07:32",
    )
    # TOML 1.0 dates and times: tomllib reads them on every Python that has it, so the check must let them through.
    DATES = (
        "d = 1979-05-27", "d = 1979-05-27T07:32:00Z", "d = 1979-05-27t07:32:00z", "d = 1979-05-27 07:32:00",
        "d = 1979-05-27T00:32:00.999999-07:00", "d = 1979-05-27T07:32:00+05:30", "t = 07:32:00",
        "t = 00:32:00.5", "a = [1979-05-27, 07:32:00]", "a = {d = 1979-05-27T07:32:00Z, n = 1}",
        "d = 1979-05-27 # a comment",
    )

    def test_what_toml_1_1_added_is_refused_on_every_python(self):
        """A file one engineer's Python reads must read on the next engineer's machine."""
        for text in self.TOML_1_1:
            with self.subTest(text=text):
                with self.assertRaises(toml_compat.TomlError):
                    mini(text)
                with self.assertRaises(toml_compat.TomlError):
                    toml_compat._MiniParser(text, check_only=True).parse()
                with mock.patch.dict(os.environ, {"HARNESS_FORCE_MINITOML": ""}):
                    with self.assertRaises(toml_compat.TomlError) as caught:
                        toml_compat.loads(text)
                if tomllib is not None and tomllib_reads(text):  # refused by the check, not by tomllib itself
                    self.assertIn("TOML 1.1", str(caught.exception))
                    self.assertIn("line ", str(caught.exception), "the message still names the line")

    def test_the_check_lets_every_toml_1_0_date_and_time_through(self):
        for text in self.DATES:
            with self.subTest(text=text):
                toml_compat._MiniParser(text, check_only=True).parse()
                with self.assertRaises(toml_compat.TomlError, msg="the parser that returns values still refuses dates"):
                    mini(text)
                if tomllib is not None:
                    with mock.patch.dict(os.environ, {"HARNESS_FORCE_MINITOML": ""}):
                        self.assertEqual(toml_compat.loads(text), tomllib.loads(text))

    def test_the_check_still_refuses_what_toml_1_0_refuses_around_a_date(self):
        for text in ("d = 1979-05-27T07:32:00Z x", "d = 1979-05-27T25:00:00", "d = 1979-13-01", "t = 07:32:00:00",
                     "a = {d = 1979-05-27,}", "d = 1979-05-27\nd = 1979-05-28"):
            with self.subTest(text=text):
                with self.assertRaises(toml_compat.TomlError):
                    toml_compat._MiniParser(text, check_only=True).parse()

    def test_where_tomllib_reads_toml_1_1_harness_still_refuses_it(self):
        """What Python 3.15 does, on any Python: a tomllib that takes a trailing comma in an inline table."""
        class Lenient:
            class TOMLDecodeError(ValueError):
                pass

            @staticmethod
            def loads(text):
                return {"a": {"b": 1}}

        with mock.patch.object(toml_compat, "_tomllib", Lenient), \
                mock.patch.object(toml_compat, "_TOMLLIB_READS_1_1", True), \
                mock.patch.dict(os.environ, {"HARNESS_FORCE_MINITOML": ""}):
            with self.assertRaises(toml_compat.TomlError) as caught:
                toml_compat.loads("a = {b = 1,}\n")
            self.assertIn("line 1", str(caught.exception))
            self.assertIn("TOML 1.1", str(caught.exception))
            self.assertEqual(toml_compat.loads("a = {b = 1}\n"), {"a": {"b": 1}}, "TOML 1.0 still reads")
            self.assertTrue(toml_compat._reads_toml_1_1())

    def test_whether_tomllib_reads_toml_1_1_is_found_out_not_assumed(self):
        expected = tomllib is not None and sys.version_info >= (3, 15)
        self.assertEqual(toml_compat._TOMLLIB_READS_1_1, expected)

    def test_integers_in_every_base_and_the_special_floats(self):
        parsed = mini("a = 0x1F\nb = 0o17\nc = 0b101\nd = inf\ne = -inf\nf = nan")
        self.assertEqual([parsed[key] for key in "abcde"], [31, 15, 5, float("inf"), float("-inf")])
        self.assertNotEqual(parsed["f"], parsed["f"], "nan")

    def test_what_the_writer_writes_both_parsers_read_back(self):
        for value in ("rub\x7fout", "it's", 'say "hi"', "C:\\temp", "tab\t", "nl\n", "", "\x00", "é😀",
                      float("inf"), 1e100, 1e-7, -3, 0, True, False, ["a", 1], []):
            with self.subTest(value=value):
                self.assertReadsAs("v = " + toml_compat.format_value(value), {"v": value})

    def test_a_key_with_a_dot_or_a_space_is_quoted(self):
        text = toml_compat.format_table(["tools", "db.migrate"], {"run": "make migrate", "needs approval": True})
        self.assertReadsAs(text, {"tools": {"db.migrate": {"run": "make migrate", "needs approval": True}}})
        self.assertEqual(toml_compat.format_table("dod.item", {"id": "x"}, array=True), '[[dod.item]]\nid = "x"\n')

    def test_a_date_is_refused_with_advice_rather_than_read_as_a_number(self):
        with self.assertRaises(toml_compat.TomlError) as caught:
            mini("released = 2026-01-31")
        self.assertIn("as strings", str(caught.exception))


if __name__ == "__main__":
    unittest.main()

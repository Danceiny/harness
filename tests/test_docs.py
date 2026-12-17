"""The words must match the product: every command a document names exists, every link resolves."""
from __future__ import annotations

import re
import unittest
from pathlib import Path

from harness import cli
from tests import support

ROOT = support.ROOT
TEXT_SUFFIXES = (".md", ".py", ".toml", ".sh", ".json", ".yml", ".yaml")
SKIP_DIRS = {".git", "tests", "__pycache__", "build", "dist", ".harness"}

# What the agent reads in every session, in every repository. Growth here is paid for on every
# turn by every user, so it is a deliberate act: raise the number in the same change, and say why.
ALWAYS_LOADED_BUDGET = {
    "src/harness/data/contract.md": 3200,
    "src/harness/data/skill/SKILL.md": 7000,
}
ON_DEMAND_PAGE_BUDGET = 6000  # one playbook, read when the work calls for it


def shipped_files() -> list:
    found = []
    for path in sorted(ROOT.rglob("*")):
        if not path.is_file() or path.suffix not in TEXT_SUFFIXES:
            continue
        if SKIP_DIRS & set(path.relative_to(ROOT).parts):
            continue
        found.append(path)
    return found


def subcommands(parser) -> dict:
    for action in parser._actions:
        if isinstance(getattr(action, "choices", None), dict):
            return action.choices
    return {}


class CommandMentionsTest(unittest.TestCase):
    SPAN = re.compile(r"`(harness(?: [^`\n]*)?)`")

    def problems_in(self, span: str, parser) -> list:
        body = span.split(" -- ")[0]
        body = re.sub(r"\"[^\"]*\"|'[^']*'|\\\"[^\"]*\\\"", "X", body)  # quoted arguments are not commands
        for noise in ("[", "]", "…", "...", "\\"):
            body = body.replace(noise, " ")
        tokens = body.split()[1:]
        if tokens[:1] == ["-C"]:
            tokens = tokens[2:]
        if not tokens:
            return []
        current, choices, depth, index = parser, subcommands(parser), 0, 0
        while choices and index < len(tokens):
            token = tokens[index]
            if token.startswith("-"):
                break
            if token.startswith("<") or token == "X":
                return []
            alternatives = [part for part in re.split(r"[|·,]", token) if part]
            unknown = [part for part in alternatives if part not in choices]
            if unknown:
                return ["unknown %s %r" % ("command" if depth == 0 else "action", unknown[0])]
            if len(alternatives) > 1:
                return []
            current = choices[alternatives[0]]
            choices = subcommands(current)
            depth += 1
            index += 1
        problems = []
        for token in tokens[index:]:
            if token.startswith("--"):
                name = token.split("=")[0].rstrip(".,;:)")
                if name not in current._option_string_actions:
                    problems.append("unknown option %s" % name)
        return problems

    def test_every_command_a_text_names_exists_with_those_options(self):
        parser = cli.build_parser()
        problems, mentions = [], 0
        for path in shipped_files():
            text = path.read_text(encoding="utf-8", errors="replace")
            for match in self.SPAN.finditer(text):
                mentions += 1
                line = text.count("\n", 0, match.start()) + 1
                for problem in self.problems_in(match.group(1), parser):
                    problems.append("%s:%d `%s` — %s" % (path.relative_to(ROOT), line, match.group(1), problem))
        self.assertGreater(mentions, 300, "the scan found suspiciously few mentions; did the pattern break?")
        self.assertEqual(problems, [], "\n" + "\n".join(problems))

    def test_the_checker_itself_catches_a_wrong_command(self):
        parser = cli.build_parser()
        self.assertEqual(self.problems_in("harness task new \"x\" --due 2h", parser), [])
        self.assertEqual(self.problems_in("harness task create \"x\"", parser), ["unknown action 'create'"])
        self.assertEqual(self.problems_in("harness finish", parser), ["unknown command 'finish'"])
        self.assertEqual(self.problems_in("harness done --message x", parser), ["unknown option --message"])
        self.assertEqual(self.problems_in("harness dod add|rm", parser), [])
        self.assertEqual(self.problems_in("harness dod add|drop", parser), ["unknown action 'drop'"])


class HelpTest(support.Sandbox):
    engineer = False

    def walk(self, parser, trail=()):
        for name, sub in subcommands(parser).items():
            yield trail + (name,), sub
            for item in self.walk(sub, trail + (name,)):
                yield item

    def test_every_command_explains_itself(self):
        for trail, parser in self.walk(cli.build_parser()):
            with self.subTest(command=" ".join(trail)):
                self.assertTrue((parser.description or "").strip(), "no description for `harness %s`" % " ".join(trail))

    def test_the_overview_lists_every_top_level_command(self):
        listed = set(re.findall(r"(?m)^  ([a-z][a-z-]*)\s", cli.OVERVIEW))
        self.assertEqual(listed, set(subcommands(cli.build_parser())) - {"version"})

    def test_help_for_every_command_prints_without_error(self):
        for trail, _parser in self.walk(cli.build_parser()):
            with self.subTest(command=" ".join(trail)):
                result = self.run_cli(*(list(trail) + ["--help"]))
                self.assertEqual(result.code, 0, result)
                self.assertIn("usage: harness %s" % " ".join(trail), result.out)


class ShippedTextTest(unittest.TestCase):
    def test_what_is_always_loaded_stays_within_its_budget(self):
        for relative, limit in ALWAYS_LOADED_BUDGET.items():
            size = len((ROOT / relative).read_text(encoding="utf-8"))
            self.assertLessEqual(size, limit, "%s is %d characters; its budget is %d" % (relative, size, limit))

    def test_a_playbook_is_one_page(self):
        for path in sorted((ROOT / "src" / "harness" / "data" / "playbooks").glob("*.md")):
            size = len(path.read_text(encoding="utf-8"))
            self.assertLessEqual(size, ON_DEMAND_PAGE_BUDGET, "%s is %d characters" % (path.name, size))

    def test_the_contract_names_only_what_the_skill_explains(self):
        """The always-on contract is the short form; the skill is where each command it names is spelled out."""
        contract = (ROOT / "src/harness/data/contract.md").read_text(encoding="utf-8")
        skill = (ROOT / "src/harness/data/skill/SKILL.md").read_text(encoding="utf-8")
        named = set(re.findall(r"`harness ([a-z]+)", contract))
        unexplained = sorted(name for name in named if not re.search(r"harness %s\b" % name, skill))
        self.assertEqual(unexplained, [])

    def test_no_machine_specific_paths_or_personal_addresses_are_shipped(self):
        home_path = re.compile(r"(?<![\w.])/(?:Users|home)/(?!you\b|me\b|user\b|alice\b|\.\.\.|<)[A-Za-z0-9._-]+/")
        address = re.compile(r"[\w.+-]+@(?!users\.noreply\.github\.com|example\.(?:com|org|invalid)|github\.com)"
                             r"[\w-]+\.(?:com|org|net|io|cn)\b")
        problems = []
        tests = sorted((ROOT / "tests").glob("*.py"))  # tests may use made-up paths as data; never real addresses
        for path in shipped_files() + tests:
            text = path.read_text(encoding="utf-8", errors="replace")
            patterns = [(address, "an e-mail address")]
            if path not in tests:
                patterns.append((home_path, "a home directory path"))
            for pattern, what in patterns:
                for match in pattern.finditer(text):
                    line = text.count("\n", 0, match.start()) + 1
                    problems.append("%s:%d %s: %s" % (path.relative_to(ROOT), line, what, match.group(0)))
        self.assertEqual(problems, [], "\n" + "\n".join(problems))

    def test_links_between_documents_resolve(self):
        link = re.compile(r"\[[^\]\n]+\]\(([^)\s]+)\)")
        problems = []
        for path in shipped_files():
            if path.suffix != ".md":
                continue
            text = re.sub(r"```.*?```", "", path.read_text(encoding="utf-8"), flags=re.DOTALL)
            for match in link.finditer(text):
                target = match.group(1).split("#", 1)[0]
                if not target or re.match(r"[a-z][a-z0-9+.-]*:", target) or "<" in target:
                    continue
                if not (path.parent / target).exists():
                    problems.append("%s → %s" % (path.relative_to(ROOT), match.group(1)))
        self.assertEqual(problems, [], "\n" + "\n".join(problems))


class PlaybooksAndTemplatesTest(support.Sandbox):
    engineer = False
    DATA = ROOT / "src" / "harness" / "data"

    FRONT = re.compile(r"\A---\n(.*?)\n---\n", re.DOTALL)

    def parts(self, path: Path) -> tuple:
        text = path.read_text(encoding="utf-8")
        match = self.FRONT.match(text)
        self.assertIsNotNone(match, "%s has no front matter" % path.name)
        fields = dict(line.split(":", 1) for line in match.group(1).splitlines() if ":" in line)
        return {key.strip(): value.strip() for key, value in fields.items()}, text[match.end():]

    def test_every_playbook_is_listed_and_prints(self):
        listing = self.ok("playbook").out
        paths_ = sorted((self.DATA / "playbooks").glob("*.md"))
        self.assertGreaterEqual(len(paths_), 15)
        for path in paths_:
            with self.subTest(playbook=path.stem):
                fields, body = self.parts(path)
                self.assertEqual(fields["name"], path.stem)
                self.assertIn(path.stem, listing)
                self.assertIn(fields["title"], listing)
                self.assertEqual(self.ok("playbook", path.stem).out.strip(), body.strip(),
                                 "the page is printed without its front matter")

    def test_a_playbook_can_be_found_by_a_word_from_its_title(self):
        self.assertIn("root cause", self.ok("playbook", "rca").out.lower())

    def test_an_unknown_playbook_lists_the_ones_that_exist(self):
        result = self.run_cli("playbook", "astrology")
        self.assertEqual(result.code, 1)
        self.assertIn("priority", result.err)

    def test_every_template_is_listed_and_prints(self):
        listing = self.ok("template").out
        for path in sorted((self.DATA / "templates").glob("*.md")):
            with self.subTest(template=path.stem):
                self.assertIn(path.stem, listing)
                self.assertEqual(self.ok("template", path.stem).out.strip(), path.read_text(encoding="utf-8").strip())

    def test_every_playbook_says_when_to_load_it_and_how_to_practise_it(self):
        for path in sorted((self.DATA / "playbooks").glob("*.md")):
            with self.subTest(playbook=path.stem):
                fields, body = self.parts(path)
                self.assertGreater(len(fields.get("load_when", "")), 20, "say when this page is worth loading")
                self.assertTrue(body.startswith("# %s" % fields["title"]), "the page opens with its title")
                self.assertIn("`harness ", body, "a playbook names the commands that put it into practice")


if __name__ == "__main__":
    unittest.main()

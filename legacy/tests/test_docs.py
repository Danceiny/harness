"""The words must match the product: every command a document names exists, every link resolves.

The product is the Rust binary. Its command line — every command, with the options it takes — is
`rust/command-line.txt`, which the binary's own tests keep equal to its grammar; a `harness …` a
text names is checked against that. The Python CLI under `src/harness/` is historical: nothing
here is held to it any more but its own help.
"""
from __future__ import annotations

import re
import unittest
from pathlib import Path

from harness import cli
from tests import support

ROOT = support.ROOT
COMMAND_LINE = ROOT / "rust" / "command-line.txt"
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


FENCE = re.compile(r"^```([\w-]*)[ \t]*\n(.*?)^```[ \t]*$", re.DOTALL | re.MULTILINE)
SHELL_BLOCKS = {"sh", "bash", "shell", "zsh", "console"}
ENV_PREFIX = re.compile(r"^(?:[A-Za-z_][A-Za-z0-9_]*=(?:\"[^\"]*\"|'[^']*'|\S*)\s+)+")
TRANSCRIPT = re.compile(r"^(?:agent|you)\s+(harness\s.*)$")


def _mask_quotes(line: str) -> str:
    """The line with everything inside quotes blanked, so operators and `#` inside them are not seen."""
    out, quote = [], ""
    for char in line:
        if quote:
            out.append(char if char == quote else "X")
            quote = "" if char == quote else quote
        else:
            out.append(char)
            quote = char if char in "\"'" else ""
    return "".join(out)


def simple_commands(line: str) -> list:
    """One shell line as its simple commands, without a trailing comment."""
    masked = _mask_quotes(line)
    comment = re.search(r"(?:^|\s)#", masked)
    if comment:
        line, masked = line[:comment.start()], masked[:comment.start()]
    found, start = [], 0
    for match in re.finditer(r"&&|\|\||;|\|", masked):
        found.append(line[start:match.start()])
        start = match.end()
    found.append(line[start:])
    return [part.strip() for part in found if part.strip()]


def harness_call(command: str) -> str:
    """`harness …` when this simple command runs harness (by any path, after any VAR=value), else empty."""
    command = ENV_PREFIX.sub("", re.sub(r"^\$\s+", "", command))
    head, _, rest = command.partition(" ")
    head = head.strip("\"'")
    return ("harness " + rest).strip() if head == "harness" or head.endswith("/harness") else ""


def commands_in_blocks(text: str):
    """(line number, `harness …`) for every harness command inside a fenced block."""
    for match in FENCE.finditer(text):
        language, first = match.group(1), text.count("\n", 0, match.start(2)) + 1
        logical, pending, pending_line = [], "", 0
        for offset, raw in enumerate(match.group(2).splitlines()):
            if not pending:
                pending_line = first + offset
            if raw.rstrip().endswith("\\"):
                pending += raw.rstrip()[:-1] + " "
                continue
            logical.append((pending_line, pending + raw))
            pending = ""
        for number, line in logical:
            if language in SHELL_BLOCKS:
                for command in simple_commands(line.strip()):
                    call = harness_call(command)
                    if call:
                        yield number, " ".join(call.split())
            else:
                said = TRANSCRIPT.match(line)
                if said:
                    yield number, " ".join(simple_commands(said.group(1))[0].split())


def anchors_of(text: str) -> set:
    """The anchors GitHub gives the headings of a Markdown document."""
    seen, found = {}, set()
    for line in FENCE.sub("", text).splitlines():
        heading = re.match(r"#{1,6}\s+(.*?)\s*#*\s*$", line)
        if not heading:
            continue
        title = re.sub(r"\[([^\]]*)\]\([^)]*\)", r"\1", heading.group(1))
        slug = re.sub(r"[^\w\- ]", "", title.lower()).replace(" ", "-")
        count = seen.get(slug, 0)
        seen[slug] = count + 1
        found.add(slug if count == 0 else "%s-%d" % (slug, count))
    return found


def subcommands(parser) -> dict:
    for action in parser._actions:
        if isinstance(getattr(action, "choices", None), dict):
            return action.choices
    return {}


class Command:
    """One node of the product's command line: the options it takes, the actions it hosts."""

    def __init__(self):
        self.options = set()
        self.actions = {}

    def at(self, path) -> "Command":
        node = self
        for word in path.split():
            node = node.actions.setdefault(word, Command())
        return node


def product_command_line() -> Command:
    """The Rust binary's command line, as `rust/command-line.txt` states it: a path, a tab, its options."""
    root = Command()
    for line in COMMAND_LINE.read_text(encoding="utf-8").splitlines():
        if not line or line.startswith("#"):
            continue
        path, _, options = line.partition("\t")
        root.at(path.strip()).options = set(options.split())
    return root


class CommandMentionsTest(unittest.TestCase):
    SPAN = re.compile(r"`(harness(?: [^`\n]*)?)`")

    def problems_in(self, span: str, command: Command) -> list:
        body = span.split(" -- ")[0]
        body = re.sub(r"\"[^\"]*\"|'[^']*'|\\\"[^\"]*\\\"", "X", body)  # quoted arguments are not commands
        for noise in ("[", "]", "…", "...", "\\"):
            body = body.replace(noise, " ")
        tokens = body.split()[1:]
        if tokens[:1] == ["-C"]:
            tokens = tokens[2:]
        if not tokens:
            return []
        current, choices, depth, index = command, command.actions, 0, 0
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
            choices = current.actions
            depth += 1
            index += 1
        problems = []
        for token in tokens[index:]:
            if token.startswith("--") or re.fullmatch(r"-[A-Za-z]", token):
                name = token.split("=")[0].rstrip(".,;:)")
                if name not in current.options:
                    problems.append("unknown option %s" % name)
        return problems

    def test_every_command_a_text_names_exists_with_those_options(self):
        command = product_command_line()
        problems, mentions = [], 0
        for path in shipped_files():
            text = path.read_text(encoding="utf-8", errors="replace")
            for match in self.SPAN.finditer(text):
                mentions += 1
                line = text.count("\n", 0, match.start()) + 1
                for problem in self.problems_in(match.group(1), command):
                    problems.append("%s:%d `%s` — %s" % (path.relative_to(ROOT), line, match.group(1), problem))
        self.assertGreater(mentions, 300, "the scan found suspiciously few mentions; did the pattern break?")
        self.assertEqual(problems, [], "\n" + "\n".join(problems))

    def test_every_command_in_a_code_block_exists_with_those_options(self):
        command = product_command_line()
        problems, mentions = [], 0
        for path in shipped_files():
            if path.suffix != ".md":
                continue
            for line, call in commands_in_blocks(path.read_text(encoding="utf-8")):
                mentions += 1
                for problem in self.problems_in(call, command):
                    problems.append("%s:%d %s — %s" % (path.relative_to(ROOT), line, call, problem))
        self.assertGreater(mentions, 40, "the scan found suspiciously few commands; did the pattern break?")
        self.assertEqual(problems, [], "\n" + "\n".join(problems))

    def test_the_block_reader_finds_commands_the_way_a_shell_would(self):
        text = "\n".join([
            "```sh",
            "cd repo && harness init   # adopt it",
            'HARNESS_HOME=~/.h2 harness setup --name "Grace; SRE" \\',
            '    --role "SRE"',
            'export X="$(mktemp -d)" && ./bin/harness doctor | tail -1',
            "git commit -m 'harness done'",
            "```",
            "```text",
            'agent   harness done --summary "x"',
            "harness Do not stop here.",
            "```",
            "```json",
            '{"harness": "harness verify"}',
            "```",
        ])
        self.assertEqual(list(commands_in_blocks(text)), [
            (2, "harness init"), (3, 'harness setup --name "Grace; SRE" --role "SRE"'), (5, "harness doctor"),
            (9, 'harness done --summary "x"')])

    def test_the_checker_itself_catches_a_wrong_command(self):
        command = product_command_line()
        self.assertEqual(self.problems_in("harness checkpoint -m \"x\"", command), [])
        self.assertEqual(self.problems_in("harness checkpoint -z \"x\"", command), ["unknown option -z"])
        self.assertEqual(self.problems_in("harness task new \"x\" --due 2h", command), [])
        self.assertEqual(self.problems_in("harness task create \"x\"", command), ["unknown action 'create'"])
        self.assertEqual(self.problems_in("harness finish", command), ["unknown command 'finish'"])
        self.assertEqual(self.problems_in("harness done --message x", command), ["unknown option --message"])
        self.assertEqual(self.problems_in("harness dod add|rm", command), [])
        self.assertEqual(self.problems_in("harness dod add|drop", command), ["unknown action 'drop'"])
        # What only the Rust binary has is a command like any other.
        self.assertEqual(self.problems_in("harness economics score --task T-1", command), [])
        self.assertEqual(self.problems_in("harness rsi check|adopt", command), [])
        self.assertEqual(self.problems_in("harness economics score --message x", command), ["unknown option --message"])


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
                target, _, anchor = match.group(1).partition("#")
                if re.match(r"[a-z][a-z0-9+.-]*:", target) or "<" in target:
                    continue
                document = (path.parent / target) if target else path
                if not document.exists():
                    problems.append("%s → %s" % (path.relative_to(ROOT), match.group(1)))
                elif anchor and document.suffix == ".md" and anchor not in anchors_of(document.read_text(encoding="utf-8")):
                    problems.append("%s → %s (no such heading)" % (path.relative_to(ROOT), match.group(1)))
        self.assertEqual(problems, [], "\n" + "\n".join(problems))

    def test_anchors_are_computed_the_way_the_forge_does(self):
        text = "# Title\n## Notify: reaching the human\n## `harness x` — operations\n## Same\n## Same\n```\n# not a heading\n```\n"
        self.assertEqual(anchors_of(text), {"title", "notify-reaching-the-human", "harness-x--operations", "same", "same-1"})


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

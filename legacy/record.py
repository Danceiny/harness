#!/usr/bin/env python3
"""Record what the Python harness does, so the Rust port can be replayed against it.

Run from the repository root:

    python3 rust/tests/golden/record.py [--area X] [--case ID]
    python3 rust/tests/golden/record.py --commands

For every case in ``rust/tests/golden/cases/*.json`` this builds a fresh scratch
world (a scratch engineer home, a scratch git repository at the case's seat,
``/tmp/harness-golden/<case id>``), runs the steps through the real ``bin/harness``
launcher with the clock pinned, normalises what comes back, and writes
``rust/tests/golden/expected/<area>.json``. The normalisation rules live in
``normalize`` below and are mirrored, regular expression for regular expression,
in ``rust/tests/support/mod.rs``; the pairs both sides must agree on are written
to ``normalize_samples.json``. ``--commands`` writes ``commands-v0.1.txt``: every
command the Python's own parser has, which the Rust grammar must have and serve.

Writes only inside ``rust/tests/golden/``, the seat under ``/tmp``, and one
template directory, all of which it removes. See README.md.
"""
from __future__ import annotations

import argparse
import functools
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

GOLDEN = Path(__file__).resolve().parent
REPO = GOLDEN.parents[2]          # the checkout root
LAUNCHER = REPO / "bin" / "harness"
CASES = GOLDEN / "cases"
EXPECTED = GOLDEN / "expected"
COMMANDS = GOLDEN / "commands-v0.1.txt"

BASE_TIME = "2026-12-18T10:00:00Z"   # HARNESS_NOW for the first step of every case
GIT_DATES = "2026-12-18T10:00:00+00:00"
ENGINEER_ARGS = ("setup", "--name", "Ada", "--role", "backend engineer", "--id", "ada-test")
CHANNELS_TOML = '\n[auth]\nchannels = ["test"]\n'   # `harness auth approve` answers through this bridge

# The scratch roots are at a fixed path, not a fresh temp name: harness ties grants to where a
# repository lives (`demo@<digest of the path>` lands in its records), and the commit hashes of its
# own commits cover those records. A fixed seat makes all of that reproducible; the Rust replay
# uses the same seat, so the two runs see the same paths. Never run the recorder and `cargo test
# --test golden` at the same time.
SEAT = Path("/tmp/harness-golden")

# The two roots (and the machine id) the samples are generated with, so the Python and Rust
# normalisers can be compared on identical, machine-independent inputs.
SAMPLE_ROOT = "/h/golden-root"
SAMPLE_REPO = "/h/golden-repo"
SAMPLE_MACHINE = "ada-laptop"


# --- normalisation --------------------------------------------------------------------------

@functools.lru_cache(maxsize=1)
def machine_id() -> str:
    """The engineer id the oracle suggests on this machine (``<login>-<host>``), from its own code."""
    sys.path.insert(0, str(REPO / "src"))
    from harness import config as oracle
    return oracle.default_engineer_id()


def normalize(text: str, root: str = "", repo: str = "", machine: str | None = None) -> str:
    """The rules that make one run of the oracle comparable with another.

    Ordered, exact, and nothing subtle: paths first, then the identifiers whose
    tail is random or whose value is the machine's, then measurements. Anything
    else is compared byte for byte — the point of the corpus is to catch wording
    differences.
    """
    for path, tag in sorted([(root, "<ROOT>"), (os.path.realpath(root) if root else "", "<ROOT>"),
                             (repo, "<REPO>"), (os.path.realpath(repo) if repo else "", "<REPO>")],
                            key=lambda item: len(item[0]), reverse=True):
        if path:
            text = text.replace(path, tag)
    # The id a machine without an engineer answers with is made of the login and the host: it is
    # the same function on both sides and a different value on every machine. A longer id that
    # starts with it is another engineer's and stays.
    machine = machine_id() if machine is None else machine
    if machine:
        text = re.sub(r"(?<![A-Za-z0-9-])" + re.escape(machine) + r"(?![A-Za-z0-9-])", "<ID:MACHINE>", text)  # noqa: E501
    text = re.sub(r"(?<![A-Za-z0-9])([A-Z]{1,2})-[0-9]{8}-[0-9a-f]{6}(?![0-9a-f])", r"<ID:\1>", text)
    text = re.sub(r"@[0-9a-f]{8}(?![0-9a-f])", "@<PLACE>", text)
    text = re.sub(r"#[0-9a-f]{10}(?![0-9a-f])", "#<FP>", text)
    text = re.sub(r"(?<![\d.])\d+\.\d+s(?![\d])", "<DUR>", text)
    text = re.sub(r'("duration_s": )\d+\.\d+', r"\1<DUR>", text)
    # The commit hashes of harness's own record commits cover randomly named evidence ids, so the
    # hash itself cannot be reproducible. Code commits (pinned dates, fixed seat) stay verbatim.
    text = re.sub(r"\([0-9a-f]{10}\)", "(<SHA>)", text)
    text = re.sub(r"(?<![\d.])\d+\.\d+ GB\b", "<GB>", text)
    text = re.sub(r"\bharness \d+\.\d+\.\d+\b", "harness <VER>", text)
    text = re.sub(r"\bPython \d+\.\d+\.\d+\b", "Python <VER>", text)
    return text


def normalize_samples() -> list:
    """One pair per rule branch, including near misses that must stay as they are."""
    root, repo, machine = SAMPLE_ROOT, SAMPLE_REPO, SAMPLE_MACHINE
    pairs = [
        ("%s/proj/app.txt" % root, "<ROOT>/proj/app.txt"),
        ("%s/engineer/auth.json" % root, "<ROOT>/engineer/auth.json"),
        ("%s/repo" % root, "<REPO>/repo"),
        ("%s/bin/harness" % repo, "<REPO>/bin/harness"),
        ("%s/inner%s/keep" % (repo, repo), "<REPO>/inner<REPO>/keep"),
        ("/elsewhere/%s/proj" % root, "/elsewhere/<ROOT>/proj"),
        ("%s — fullstack engineer" % machine, "<ID:MACHINE> — fullstack engineer"),
        ("Ada (%s-test)" % machine, "Ada (%s-test)" % machine),     # a longer id is another engineer
        ("R-20261218-a1b2c3", "<ID:R>"),
        ("E-20261218-000000", "<ID:E>"),
        ("LS-20261218-deadbe", "<ID:LS>"),
        ("request R-20261218-a1b2c3 now", "request <ID:R> now"),
        ("T-20261218-add-retry", "T-20261218-add-retry"),          # task ids are slugs, not random
        ("R-20261218-a1b2c34", "R-20261218-a1b2c34"),              # seven hex digits: no
        ("XR-20261218-a1b2c3", "XR-20261218-a1b2c3"),              # a letter before the prefix: no
        ("R-202601-a1b2c3", "R-202601-a1b2c3"),                    # seven digits in the date: no
        ("demo@b90d2ad5", "demo@<PLACE>"),                         # where a checkout lives, as a digest
        ("data-loss|demo@b90d2ad5|protected-branch:main#<FP>",
         "data-loss|demo@<PLACE>|protected-branch:main#<FP>"),
        ("PASS E-20261218-ab12cd 0.1s @c50771d12dd9  make test",
         "PASS <ID:E> <DUR> @c50771d12dd9  make test"),            # ten hex after @: a commit, not a place
        ("committed .harness/tasks/T-20261218-add-retry (461f81bab7)",
         "committed .harness/tasks/T-20261218-add-retry (<SHA>)"),
        ("done at 461f81bab7", "done at 461f81bab7"),              # not in parentheses: no
        ("disk free: 15.1 GB", "disk free: <GB>"),
        ("evidence store: 0 B", "evidence store: 0 B"),
        ("write me@example.com", "write me@example.com"),
        ("protected-branch:main#0f1e2d3c4b", "protected-branch:main#<FP>"),
        ("chat:hooks.slack.com/0f1e2d3c", "chat:hooks.slack.com/0f1e2d3c"),   # eight hex, no '#': no
        ("#0f1e2d3c4b5", "#0f1e2d3c4b5"),                          # eleven hex: no
        ("took 1.25s", "took <DUR>"),
        ('{"duration_s": 0.04, "exit_code": 0}', '{"duration_s": <DUR>, "exit_code": 0}'),
        ("10.5s", "<DUR>"),
        ("0.5 seconds", "0.5 seconds"),
        ("1.25", "1.25"),
        ("11.25s", "<DUR>"),
        ("harness 0.1.9", "harness <VER>"),
        ("Python 3.12.4", "Python <VER>"),
        ("harness hook pre-tool", "harness hook pre-tool"),
        ("2026-12-18T10:00:00Z", "2026-12-18T10:00:00Z"),
        ("a1b2c3d4e5f6 a1b2c3d4", "a1b2c3d4e5f6 a1b2c3d4"),
        ("due in 3h10m [sprint]", "due in 3h10m [sprint]"),
    ]
    return [{"raw": raw, "normalized": normalize(raw, root, repo, machine)} for raw, _expected in pairs]


# --- the scratch world ----------------------------------------------------------------------

def base_env(root: Path, now: str) -> dict:
    """The environment every step runs in: minimal, pinned, nothing inherited."""
    return {
        "PATH": "/usr/bin:/bin",
        "HOME": str(root / "user-home"),
        "LANG": "en_US.UTF-8",
        "TZ": "UTC",
        "TMPDIR": str(root / "tmp"),
        "HARNESS_HOME": str(root / "engineer"),
        "HARNESS_NOW": now,
        "PYTHONUTF8": "1",
        "PYTHONIOENCODING": "utf-8",
        "GIT_CONFIG_NOSYSTEM": "1",
        "GIT_CONFIG_GLOBAL": os.devnull,
        "GIT_TERMINAL_PROMPT": "0",
        "GIT_AUTHOR_NAME": "Test", "GIT_AUTHOR_EMAIL": "test@example.invalid",
        "GIT_COMMITTER_NAME": "Test", "GIT_COMMITTER_EMAIL": "test@example.invalid",
        "GIT_AUTHOR_DATE": GIT_DATES, "GIT_COMMITTER_DATE": GIT_DATES,
    }


def git(env: dict, cwd: Path, *args: str) -> None:
    proc = subprocess.run(["git"] + list(args), cwd=str(cwd), env=env,
                          stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
    if proc.returncode != 0:
        raise RuntimeError("git %s: %s" % (" ".join(args), proc.stdout.decode("utf-8", "replace")))


def build_template() -> Path:
    """One scratch world, built with the real commands, copied for every case."""
    base = Path(tempfile.mkdtemp(prefix="harness-golden-template-"))
    for name in ("home", "user-home", "tmp"):
        (base / name).mkdir()
    env = base_env(base, BASE_TIME)
    run([sys.executable, str(LAUNCHER)] + list(ENGINEER_ARGS), cwd=base, env=env, input="")
    with open(base / "engineer" / "engineer.toml", "a", encoding="utf-8") as handle:
        handle.write(CHANNELS_TOML)
    repo = base / "proj"
    repo.mkdir()
    git(env, repo, "init", "-q", "-b", "main", ".")
    (repo / "app.txt").write_text("hello\n", encoding="utf-8")
    git(env, repo, "add", "-A")
    git(env, repo, "commit", "-q", "-m", "initial")
    git(env, base, "init", "-q", "--bare", "-b", "main", str(base / "remote.git"))
    git(env, repo, "remote", "add", "origin", str(base / "remote.git"))
    git(env, repo, "push", "-q", "-u", "origin", "main")
    return base


def make_scratch(template: Path, case: dict) -> Path:
    """A fresh copy of the template at this case's seat: same commits, same engineer, same path."""
    root = SEAT / case["id"].replace("/", "__")
    shutil.rmtree(str(root), ignore_errors=True)
    shutil.copytree(str(template / "engineer"), str(root / "engineer"))
    for name in ("home", "user-home", "tmp"):
        (root / name).mkdir()
    shutil.copytree(str(template / "proj"), str(root / "proj"), symlinks=True)
    shutil.copytree(str(template / "remote.git"), str(root / "remote.git"), symlinks=True)
    config = root / "proj" / ".git" / "config"
    config.write_text(config.read_text(encoding="utf-8").replace(str(template), str(root)), encoding="utf-8")
    for path, content in (case.get("files") or {}).items():
        target = resolve_path(path, root)
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text(content.replace("$ROOT", str(root)), encoding="utf-8")
    return root


def resolve_path(path: str, root: Path) -> Path:
    """``$HOME/…`` is the scratch engineer home, ``$ROOT/…`` the scratch root, the rest is in the project."""
    if path.startswith("$HOME/"):
        return root / "engineer" / path[len("$HOME/"):]
    if path.startswith("$ROOT/"):
        return root / path[len("$ROOT/"):]
    return root / "proj" / path


def run(argv, cwd, env, input: str) -> subprocess.CompletedProcess:
    return subprocess.run(argv, cwd=str(cwd), env=env, input=input.encode("utf-8"),
                          stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=120)


def substitute_vars(value, variables: dict, root: Path):
    """``$NAME`` (a captured value) and ``$ROOT`` (the scratch root) in any string of a step."""
    if isinstance(value, str):
        for name, captured in variables.items():
            value = value.replace("$" + name, captured)
        return value.replace("$ROOT", str(root))
    if isinstance(value, list):
        return [substitute_vars(item, variables, root) for item in value]
    if isinstance(value, dict):
        return {key: substitute_vars(item, variables, root) for key, item in value.items()}
    return value


def run_step(step: dict, root: Path, now: str, variables: dict):
    """One step against the launcher. Returns the CompletedProcess, or None for a ``sh`` step."""
    env = base_env(root, now)
    env.update(step.get("env") or {})
    env = {key: substitute_vars(value, variables, root) if isinstance(value, str) else value
           for key, value in env.items()}
    if "sh" in step:
        run(["/bin/sh", "-c", substitute_vars(step["sh"], variables, root)], root / "proj", env, "")
        return None
    if "argv" in step:
        argv = [substitute_vars(word, variables, root) for word in step["argv"]]
        stdin = substitute_vars(str(step.get("stdin") or ""), variables, root)
        return run([sys.executable, str(LAUNCHER)] + argv, root / "proj", env, stdin)
    if "hook" in step:
        stdin = step.get("stdin")
        if isinstance(stdin, str):  # sent verbatim: broken input is part of the behaviour
            raw = substitute_vars(stdin, variables, root)
        else:
            payload = substitute_vars(stdin or {}, variables, root)
            payload.setdefault("session_id", "S1")
            payload.setdefault("cwd", str(root / "proj"))
            raw = json.dumps(payload)
        return run([sys.executable, str(LAUNCHER), "hook", step["hook"], "--agent", step.get("agent", "claude")],
                   root / "proj", env, raw)
    raise ValueError("a step needs one of: argv, hook, sh (got %s)" % sorted(step))


def capture(step: dict, proc: subprocess.CompletedProcess, variables: dict) -> None:
    """Values a later step needs: ``{"R": "err:R-[0-9]{8}-[0-9a-f]{6}"}`` names a captured id."""
    for name, spec in (step.get("capture") or {}).items():
        source, pattern = (spec.split(":", 1) if spec.startswith(("out:", "err:")) else ("out", spec))
        text = (proc.stdout if source == "out" else proc.stderr).decode("utf-8", "replace")
        found = re.search(pattern, text)
        if found:
            variables[name] = found.group(1) if found.groups() else found.group(0)


def read_after(path: str, root: Path) -> str:
    """The content a path (or glob) names once every step has run.

    ``$HOME/…`` is the scratch engineer home, ``$ROOT/…`` the scratch root, anything else is in
    the project — the same reading the case's ``files`` get. A glob may carry one ``*`` per segment.
    """
    if path.startswith("$HOME/"):
        anchor, rest = root, os.path.join("engineer", path[len("$HOME/"):])
    elif path.startswith("$ROOT/"):
        anchor, rest = root, path[len("$ROOT/"):]
    else:
        anchor, rest = root / "proj", path
    if any(char in rest for char in "*?["):
        matches = sorted(anchor.glob(rest))
        if len(matches) != 1:
            raise RuntimeError("after %r matches %d files, want exactly 1" % (path, len(matches)))
        target = matches[0]
    else:
        target = anchor / rest
    if not target.is_file():
        raise RuntimeError("after %r: no such file (%s)" % (path, target))
    return target.read_text(encoding="utf-8", errors="replace")


# --- recording ------------------------------------------------------------------------------

def record_case(case: dict, template: Path) -> dict:
    root = make_scratch(template, case)
    try:
        variables: dict = {}
        for command in case.get("setup") or []:
            run_step({"sh": command}, root, BASE_TIME, variables)
        expect, now = [], case.get("now", BASE_TIME)
        for index, step in enumerate(case["steps"]):
            now = step.get("now", now)
            proc = run_step(step, root, now, variables)
            if proc is not None:
                capture(step, proc, variables)
                expect.append({
                    "step": index,
                    "exit": proc.returncode,
                    "out": normalize(proc.stdout.decode("utf-8", "replace"), str(root), str(REPO)),
                    "err": normalize(proc.stderr.decode("utf-8", "replace"), str(root), str(REPO)),
                })
        after = {path: normalize(read_after(path, root), str(root), str(REPO))
                 for path in (case.get("after") or [])}
        return {"expect": expect, "after": after}
    finally:
        shutil.rmtree(str(root), ignore_errors=True)


def load_cases(area: str | None, case_id: str | None) -> list:
    files = sorted(CASES.glob("*.json")) if area is None else [CASES / ("%s.json" % area)]
    found = []
    for path in files:
        data = json.loads(path.read_text(encoding="utf-8"))
        for case in data.get("cases", []):
            case.setdefault("area", data.get("area", path.stem))
            if case_id is None or case["id"] == case_id:
                found.append((path, case))
    return found


def record(area: str | None, case_id: str | None) -> int:
    if not LAUNCHER.is_file():
        sys.exit("no launcher at %s" % LAUNCHER)
    found = load_cases(area, case_id)
    if not found:
        sys.exit("no cases matched --area %r --case %r" % (area, case_id))
    template = build_template()
    try:
        written: dict = {}
        for path, case in found:
            try:
                written.setdefault(path, {})[case["id"]] = record_case(case, template)
                print("recorded %s" % case["id"])
            except Exception as exc:  # keep going: one broken case must not lose the rest
                print("FAILED %s: %s" % (case["id"], exc), file=sys.stderr)
                written.setdefault(path, {})["__failed__:" + case["id"]] = {"error": str(exc)}
        for path, cases in written.items():
            target = EXPECTED / path.name
            EXPECTED.mkdir(parents=True, exist_ok=True)
            merged = {}
            if target.is_file():  # keep results of cases this run did not touch
                merged = json.loads(target.read_text(encoding="utf-8")).get("cases", {})
            for case_id, result in cases.items():
                merged.pop("__failed__:" + case_id, None)
            merged.update(cases)
            target.write_text(json.dumps({"area": json.loads(path.read_text(encoding="utf-8")).get("area",
                                          path.stem), "cases": merged}, indent=2) + "\n", encoding="utf-8")
        (GOLDEN / "normalize_samples.json").write_text(
            json.dumps(normalize_samples(), indent=2) + "\n", encoding="utf-8")
    finally:
        shutil.rmtree(str(template), ignore_errors=True)
    return 0


def record_commands() -> int:
    """Write every command the Python's parser has, one per line: what the Rust must have and serve."""
    sys.path.insert(0, str(REPO / "src"))
    from harness import cli as oracle

    def leaves(parser, prefix=()):
        subparsers = [action for action in parser._actions if action.__class__.__name__ == "_SubParsersAction"]
        if not subparsers:
            return [" ".join(prefix)]
        return [leaf for name, child in subparsers[0].choices.items()
                for leaf in leaves(child, prefix + (name,))]

    commands = sorted(set(leaves(oracle.build_parser())))
    COMMANDS.write_text("\n".join(commands) + "\n", encoding="utf-8")
    print("recorded %d commands to %s" % (len(commands), COMMANDS.relative_to(REPO)))
    return 0


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--area", default="", help="record one area's file only")
    parser.add_argument("--case", default="", dest="case_id", help="record one case only")
    parser.add_argument("--commands", action="store_true",
                        help="write only commands-v0.1.txt, the list of the Python's commands")
    args = parser.parse_args()
    if args.commands:
        return record_commands()
    return record(args.area or None, args.case_id or None)


if __name__ == "__main__":
    sys.exit(main())

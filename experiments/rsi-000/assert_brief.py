#!/usr/bin/env python3
"""Frozen assertions for RSI-000 (issue #15): the session brief keeps its tail.

Frozen BEFORE any candidate existed (see FREEZE.json). Run against a harness binary:

    python3 experiments/rsi-000/assert_brief.py <path-to-harness-binary> [--out FILE]

Each variant builds a scratch world under --root (default /tmp/rsi-000/w) with the
binary under test, runs `<binary> brief`, and checks the assertions below:

  long     a task with a goal, a DoD, a layer (P6 module) and a handoff next step,
           at the default budget. The tail the truncation dropped must be present
           (Skills, Method, "Done is `harness done`, never a sentence.") and the
           task / layer / next-step content must be kept.
  control  a short-input control: a minimal task (no goal, no deadline, one
           acceptance item) whose brief fits the default budget on both the old
           and the fixed binary, so nothing should be truncated.
  budget   the budget still truncates: `[brief] max_chars = 240` keeps the head
           and the task but drops the tail. A candidate cannot pass by deleting
           the truncation.

Prints one JSON object on stdout (and to --out when given). Exit 0 when every
assertion passes, 1 otherwise. Python 3 standard library only.
"""

import argparse
import glob
import hashlib
import json
import os
import shutil
import subprocess
import sys
import time

NOW = "2026-12-18T10:00:00Z"
GIT_DATE = "2026-12-18T10:00:00+00:00"
TASK_LONG = "T-demo-20261218-add-retry"
TASK_MIN = "T-demo-20261218-tidy"
NEXT_STEP = "Write the failing brief-budget assertion"


def sha256(path):
    h = hashlib.sha256()
    with open(path, "rb") as fh:
        for chunk in iter(lambda: fh.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def run(argv, cwd, env):
    started = time.monotonic()
    proc = subprocess.run(argv, cwd=cwd, env=env, capture_output=True, text=True)
    return proc.returncode, proc.stdout, proc.stderr, round(time.monotonic() - started, 3)


def world_env(world):
    return {
        "PATH": "/usr/bin:/bin:/usr/sbin:/sbin",
        "HOME": os.path.join(world, "user-home"),
        "HARNESS_HOME": os.path.join(world, "home"),
        "HARNESS_NOW": NOW,
        "HARNESS_APPLICATIONS": os.path.join(world, "applications"),
        "LANG": "en_US.UTF-8",
        "TZ": "UTC",
        "TMPDIR": os.path.join(world, "tmp"),
        "GIT_CONFIG_NOSYSTEM": "1",
        "GIT_CONFIG_GLOBAL": "/dev/null",
        "GIT_TERMINAL_PROMPT": "0",
        "GIT_AUTHOR_NAME": "Test",
        "GIT_AUTHOR_EMAIL": "test@example.invalid",
        "GIT_COMMITTER_NAME": "Test",
        "GIT_COMMITTER_EMAIL": "test@example.invalid",
        "GIT_AUTHOR_DATE": GIT_DATE,
        "GIT_COMMITTER_DATE": GIT_DATE,
    }


def build_world(binary, root, variant):
    """Build the scratch world for one variant and return (world, env, repo)."""
    world = os.path.join(root, variant)
    shutil.rmtree(world, ignore_errors=True)
    for name in ("user-home", "home", "repo", "tmp", "applications"):
        os.makedirs(os.path.join(world, name), exist_ok=True)
    repo = os.path.join(world, "repo")
    env = world_env(world)

    def must(argv, what):
        code, out, err, _ = run(argv, repo, env)
        if code != 0:
            raise SystemExit(
                "world %s: %s failed (exit %d): %s%s" % (variant, what, code, out, err)
            )

    must(["git", "init", "-q", "-b", "main", "."], "git init")
    with open(os.path.join(repo, "app.txt"), "w") as fh:
        fh.write("hello\n")
    must(["git", "add", "-A"], "git add")
    must(["git", "commit", "-q", "-m", "init"], "git commit init")
    role, ident = ("backend engineer", "ada-test") if variant == "long" else ("sre", "ada")
    must([binary, "setup", "--name", "Ada", "--role", role, "--id", ident], "setup")
    must([binary, "init", "--verify", "test -f app.txt", "--id", "demo"], "init")
    must(["git", "add", "-A"], "git add")
    must(["git", "commit", "-q", "-m", "adopt"], "git commit adopt")

    if variant == "long":
        must(
            [
                binary,
                "task",
                "new",
                "Add retry",
                "--goal",
                "Stop the double charge",
                "--due",
                "3h",
                "--dod",
                "Retries proven",
                "--check",
                "Retry file :: test -f retry.txt",
            ],
            "task new",
        )
        # cb50517's `task new` has no --layer flag; set the field on the record.
        records = glob.glob(
            os.path.join(world, "home", "engineers", "*", "tasks", TASK_LONG, "task.json")
        )
        if not records:
            raise SystemExit("world long: no task.json for " + TASK_LONG)
        with open(records[0]) as fh:
            record = json.load(fh)
        record["layer"] = "module"
        with open(records[0], "w") as fh:
            json.dump(record, fh, indent=2)
        # Put a next step into the handoff's "## Next steps" section.
        handoffs = glob.glob(
            os.path.join(world, "home", "engineers", "*", "tasks", TASK_LONG, "HANDOFF.md")
        )
        if not handoffs:
            raise SystemExit("world long: no HANDOFF.md for " + TASK_LONG)
        with open(handoffs[0]) as fh:
            text = fh.read()
        placeholder = (
            "## Next steps\n"
            "_Ordered. The first line is what whoever picks this up does next._\n"
        )
        if placeholder not in text:
            raise SystemExit("world long: handoff has no Next steps placeholder")
        text = text.replace(
            placeholder,
            "## Next steps\n1. %s\n2. Raise the default and re-record the golden cases\n"
            % NEXT_STEP,
        )
        with open(handoffs[0], "w") as fh:
            fh.write(text)
    else:
        must([binary, "task", "new", "Tidy", "--dod", "x"], "task new")

    if variant == "budget":
        configs = glob.glob(os.path.join(world, "home", "engineers", "*", "engineer.toml"))
        if not configs:
            raise SystemExit("world budget: no engineer.toml")
        with open(configs[0], "a") as fh:
            fh.write("\n[brief]\nmax_chars = 240\n")
    return world, env, repo


# --- the frozen assertions --------------------------------------------------------------------

REQUIRED = {
    "long": [
        ("task.line", "Task in hand: " + TASK_LONG),
        ("task.title", "— Add retry — due in 3h [sprint]"),
        ("task.goal", "Goal: Stop the double charge"),
        ("task.layer", "Level: P6 (2-1) — P6 [layer=module]"),
        ("task.next", "Next: " + NEXT_STEP),
        ("task.problem", "Problem: classify kind (craft/stack/domain/site) and layer"),
        ("task.handoff", "Read the handoff before you act: "),
        ("tail.skills", "Skills: craft: harness playbooks (`harness playbook`)"),
        ("tail.method", "Method: `harness playbook`"),
        ("tail.done", "Done is `harness done`, never a sentence."),
    ],
    "control": [
        ("task.line", "Task in hand: " + TASK_MIN),
        ("task.dod", "Still to prove: D1 x"),
        ("task.layer", "Level: P5 (1-2) — P5 [layer=task]"),
        ("tail.skills", "Skills: craft: harness playbooks (`harness playbook`)"),
        ("tail.method", "Method: `harness playbook`"),
        ("tail.done", "Done is `harness done`, never a sentence."),
    ],
    "budget": [
        ("head.identity", "You are Ada"),
        ("task.line", "Task in hand: " + TASK_MIN),
    ],
}

FORBIDDEN = {
    "budget": [
        ("tail.cut.method", "Method: `harness playbook`"),
        ("tail.cut.skills", "Skills:"),
    ],
}


def evaluate(variant, code, out, err):
    assertions = []
    assertions.append(
        {
            "id": "brief.exit_zero",
            "ok": code == 0 and out.startswith("[harness] "),
            "detail": "exit=%d stderr=%s" % (code, err.strip()[:200]),
        }
    )
    for ident, needle in REQUIRED[variant]:
        assertions.append(
            {"id": ident, "ok": needle in out, "detail": "contains %r" % needle}
        )
    for ident, needle in FORBIDDEN.get(variant, []):
        assertions.append(
            {"id": ident, "ok": needle not in out, "detail": "does not contain %r" % needle}
        )
    return assertions


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", help="path to the harness binary under test")
    parser.add_argument("--out", help="also write the JSON result to this file")
    parser.add_argument(
        "--root",
        default="/tmp/rsi-000/w",
        help="scratch root for the worlds (default /tmp/rsi-000/w)",
    )
    args = parser.parse_args()
    binary = os.path.abspath(args.binary)
    if not os.path.isfile(binary):
        raise SystemExit("no such binary: " + binary)
    started = time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())
    wall = time.monotonic()
    report = {
        "binary": binary,
        "binary_sha256": sha256(binary),
        "started": started,
        "variants": {},
    }
    total_pass = 0
    total_fail = 0
    for variant in ("long", "control", "budget"):
        world, env, repo = build_world(binary, args.root, variant)
        code, out, err, seconds = run([binary, "brief"], repo, env)
        assertions = evaluate(variant, code, out, err)
        passed = sum(1 for a in assertions if a["ok"])
        failed = len(assertions) - passed
        total_pass += passed
        total_fail += failed
        report["variants"][variant] = {
            "brief_chars": len(out),
            "exit": code,
            "stderr": err,
            "seconds": seconds,
            "passed": passed,
            "failed": failed,
            "assertions": assertions,
            "brief": out,
        }
    report["duration_s"] = round(time.monotonic() - wall, 2)
    report["passed"] = total_pass
    report["failed"] = total_fail
    report["ok"] = total_fail == 0
    text = json.dumps(report, indent=2, ensure_ascii=False)
    if args.out:
        with open(args.out, "w") as fh:
            fh.write(text + "\n")
    print(text)
    return 0 if report["ok"] else 1


if __name__ == "__main__":
    sys.exit(main())

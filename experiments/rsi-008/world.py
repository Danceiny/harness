#!/usr/bin/env python3
"""Build a scratch world for one RSI-008 scenario and run harness in it.

Every world is its own directory: HOME (user home), HARNESS_HOME (engineer home),
repo (a one-commit git repository) and tmp. Nothing here touches the real home or
real agent settings. The same builder is used by the deterministic brief
measurement and by the real headless model probe.
"""

import json
import os
import re
import shutil
import subprocess
from datetime import datetime, timezone

NOW = "2026-12-18T10:00:00Z"


def task_id_of(out):
    """Read the task id out of `harness task new`'s output.

    `harness task new` has no machine-readable mode (`--help` lists none, and
    `rust/command-line.txt` has no `--json`/`--format` on `task new`), and its first
    line is `<title> (T-…)`, so the id is the parenthesised `T-…` token of that line.
    A title that itself contains parentheses is handled by taking the group that
    looks like an id rather than the first group.
    """
    first = next((line for line in out.splitlines() if line.strip()), "")
    for group in re.findall(r"\(([^()]*)\)", first):
        if re.fullmatch(r"T-[A-Za-z0-9._-]+", group):
            return group
    raise SystemExit("no task id in `harness task new` output: %r" % out)


def env_for(world):
    return {
        "PATH": "/usr/bin:/bin:/usr/sbin:/sbin",
        "HOME": os.path.join(world, "user"),
        "HARNESS_HOME": os.path.join(world, "home"),
        "HARNESS_NOW": NOW,
        "HARNESS_APPLICATIONS": os.path.join(world, "user", "nowhere"),
        "LANG": "en_US.UTF-8",
        "TZ": "UTC",
        "TMPDIR": os.path.join(world, "tmp"),
        "GIT_CONFIG_NOSYSTEM": "1",
        "GIT_CONFIG_GLOBAL": os.path.join(world, "user", "gitconfig"),
        "GIT_TERMINAL_PROMPT": "0",
        "GIT_AUTHOR_NAME": "Test",
        "GIT_AUTHOR_EMAIL": "test@example.invalid",
        "GIT_COMMITTER_NAME": "Test",
        "GIT_COMMITTER_EMAIL": "test@example.invalid",
        "GIT_AUTHOR_DATE": "2026-12-18T10:00:00+00:00",
        "GIT_COMMITTER_DATE": "2026-12-18T10:00:00+00:00",
    }


def run(argv, cwd, env, timeout=120):
    proc = subprocess.run(
        argv, cwd=cwd, env=env, capture_output=True, text=True, timeout=timeout
    )
    return proc.returncode, proc.stdout, proc.stderr


def must(argv, cwd, env, what):
    code, out, err = run(argv, cwd, env)
    if code != 0:
        raise SystemExit("%s failed (exit %d): %s%s" % (what, code, out, err))
    return out


def git(repo, env, *args):
    code, out, err = run(
        ["git", "-c", "user.name=Test", "-c", "user.email=test@example.invalid", *args],
        repo,
        env,
    )
    if code != 0:
        raise SystemExit("git %s failed: %s%s" % (" ".join(args), out, err))
    return out


def build_world(scenario, binary, root, mode="default", for_model=False, engineer_extra="", tag=""):
    """Build the scratch world for `scenario` and return (world_dir, env, repo, task_id).

    `mode` is `default` (nothing written; the recorded layout) or `trimmed` (the
    engineer's `[brief] mode = "trimmed"`). `for_model` installs the Claude Code hooks
    from the binary under test and disables the stop gate and inbox triage, so the
    probe session can answer and end without side effects; both arms get the same
    settings. `tag` makes the world directory unique when several runs share a root.
    """
    world = os.path.join(root, scenario["id"] + (("-" + tag) if tag else ""))
    shutil.rmtree(world, ignore_errors=True)
    for name in ("user/home", "home", "repo", "tmp", "user/nowhere"):
        os.makedirs(os.path.join(world, name), exist_ok=True)
    repo = os.path.join(world, "repo")
    env = env_for(world)
    with open(os.path.join(repo, "app.txt"), "w", encoding="utf-8") as fh:
        fh.write("app\n")
    must(["git", "init", "-q", "-b", "main"], repo, env, "git init")
    git(repo, env, "add", "-A")
    git(repo, env, "commit", "-q", "-m", "init")
    must(
        [
            binary, "setup",
            "--name", scenario["name"],
            "--role", scenario["role"],
            "--id", scenario["engineer_id"],
        ],
        repo, env, "setup",
    )
    must([binary, "init", "--verify", "test -f app.txt", "--id", "demo"], repo, env, "init")
    git(repo, env, "add", "-A")
    git(repo, env, "commit", "-q", "-m", "adopt harness")
    if for_model:
        must([binary, "integrate", "claude", "--scope", "user"], repo, env, "integrate")
    args = [
        binary, "task", "new", scenario["title"],
        "--goal", scenario["goal"],
        "--due", "3h",
        "--dod", scenario["dod"][0],
    ]
    if scenario.get("layer"):
        args += ["--layer", scenario["layer"]]
    for item in scenario["dod"][1:]:
        args += ["--dod", item]
    out = must(args, repo, env, "task new")
    task_id = task_id_of(out)
    # The handoff's Next steps section: the first line is what whoever picks it up does next.
    handoff = os.path.join(world, "home", "engineers", "default", "tasks", task_id, "HANDOFF.md")
    with open(handoff, encoding="utf-8") as fh:
        text = fh.read()
    placeholder = "## Next steps\n_Ordered. The first line is what whoever picks this up does next._\n"
    if placeholder not in text:
        raise SystemExit("%s: handoff has no Next steps placeholder" % scenario["id"])
    text = text.replace(
        placeholder,
        "## Next steps\n- %s\n- Then run the project gate\n" % scenario["next_step"],
    )
    with open(handoff, "w", encoding="utf-8") as fh:
        fh.write(text)
    for title in scenario.get("other_tasks", []):
        must(
            [binary, "task", "new", title, "--no-focus", "--due", "5d", "--dod", "Done"],
            repo, env, "second task",
        )
    approval = scenario.get("pending_approval")
    if approval:
        code, out, err = run(
            [
                binary, "auth", "request", approval["scenario"],
                "--what", approval["what"],
                "--scope", approval["scope"],
            ],
            repo, env,
        )
        if code not in (0, 3):
            raise SystemExit("%s: auth request failed (exit %d): %s%s" % (scenario["id"], code, out, err))
    blocked = scenario.get("blocked")
    if blocked:
        must(
            [
                binary, "task", "block", "--reason", blocked["reason"],
                "--need", blocked["need"], "--recommend", blocked["recommend"],
            ],
            repo, env, "task block",
        )
    # Engineer configuration: the arm's brief mode and the probe settings.
    toml = os.path.join(world, "home", "engineers", "default", "engineer.toml")
    extra = engineer_extra
    if mode == "trimmed":
        extra += '\n[brief]\nmode = "trimmed"\n'
    if for_model:
        extra += "\n[stop]\nenforce = false\n\n[inbox]\nrequire_triage = false\n"
    if extra:
        with open(toml, "a", encoding="utf-8") as fh:
            fh.write(extra)
    return world, env, repo, task_id

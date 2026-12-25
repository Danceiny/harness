#!/usr/bin/env python3
"""RSI-008 round 2: capture every harness-owned byte of the probe's first turn (issue #24).

Round 1 recorded the first model call's input tokens and the SessionStart brief, but not
the other text harness puts into that call. This script rebuilds each frozen scenario's
world exactly as probe.py did (world.build_world(..., for_model=True), default arm, the
round-1 baseline binary) and captures, without any model call:

  * contract_block -- what `harness integrate claude --scope user` wrote into ~/.claude/CLAUDE.md
                      (Claude Code loads user memory into the first turn)
  * skill_listing  -- the name and description of ~/.claude/skills/harness/SKILL.md
                      (Claude Code lists a skill by name and description; the body is read
                      only when the Skill tool is invoked -- round 1 recorded 0 tool calls)
  * skill_body     -- the rest of SKILL.md (not in the first turn; kept for the sensitivity row)
  * brief          -- `harness hook session-start` output for source=startup (the brief)
  * prompt_line    -- `harness hook prompt` output for the frozen probe prompt
                      (UserPromptSubmit additionalContext, first call)
  * repo_instruction_files -- CLAUDE.md / AGENTS.md harness wrote into the repository (none
                      at user scope; recorded so the claim is checked, not assumed)

Each machine path is replaced with <SCRATCH> (as sanitize.py did in round 1); random approval ids (R-YYYYMMDD-xxxxxx) keep
their length. The captured brief is compared with round 1's recorded brief, ids masked.

Usage: python3 decompose.py --binary /tmp/rsi-008-build/harness-base [--out results/resident.json]
Standard library only. Never touches the real home: every world has its own HOME/HARNESS_HOME.
"""

import argparse
import difflib
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)

import world as W  # noqa: E402

BASE_COMMIT = "571a0a44f3e15d5838439621385d67086cba9706"


def task_id_any(out):
    """The round-1 baseline prints `T-… — <title>`; today's binary prints `<title> (T-…)`.

    world.py (frozen, amended once) reads today's form; this wrapper also reads the
    baseline's form so the baseline binary can rebuild the worlds. world.py is not edited.
    """
    try:
        return W.amended_task_id_of(out)
    except SystemExit:
        match = re.match(r"\s*(T-[A-Za-z0-9._-]+)", out)
        if not match:
            raise
        return match.group(1)


def mask_ids(text):
    return re.sub(r"R-\d{8}-[0-9a-f]{6}", "R-<id>", text)


def scrub(text, world):
    """Each path under the world becomes `<SCRATCH>`, as sanitize.py recorded round 1."""
    return re.sub(re.escape(world) + r"[^\s\"\\]*", "<SCRATCH>", text)


def split_skill(text):
    """(listing, body): the frontmatter's name and description lines, and everything else."""
    match = re.match(r"---\n(.*?)\n---\n", text, re.S)
    if not match:
        return "", text
    fields = {}
    for line in match.group(1).splitlines():
        key, _, value = line.partition(":")
        fields[key.strip()] = value.strip()
    listing = "%s: %s" % (fields.get("name", ""), fields.get("description", ""))
    return listing, text[match.end():]


def hook(binary, args, payload, repo, env):
    proc = subprocess.run(
        [binary, "hook", *args, "--agent", "claude"],
        input=json.dumps(payload), cwd=repo, env=env, capture_output=True, text=True, timeout=60,
    )
    if proc.returncode != 0:
        raise SystemExit("hook %s failed (exit %d): %s" % (args, proc.returncode, proc.stderr))
    return proc.stdout


def capture(scenario, binary, root, protocol, recorded_brief):
    world, env, repo, _task = W.build_world(scenario, binary, root, for_model=True, tag="default-1")
    user = os.path.join(world, "user", ".claude")
    with open(os.path.join(user, "CLAUDE.md"), encoding="utf-8") as fh:
        contract = fh.read()
    with open(os.path.join(user, "skills", "harness", "SKILL.md"), encoding="utf-8") as fh:
        skill = fh.read()
    listing, body = split_skill(skill)
    common = {"session_id": "rsi008-round2", "transcript_path": os.path.join(world, "t.jsonl"), "cwd": repo}
    brief = hook(binary, ["session-start"], dict(common, hook_event_name="SessionStart", source="startup"), repo, env)
    prompt = hook(
        binary, ["prompt"],
        dict(common, hook_event_name="UserPromptSubmit", prompt=protocol["probe"]["prompt"]), repo, env,
    )
    instruction_files = sorted(
        os.path.relpath(os.path.join(d, f), repo)
        for d, _dirs, files in os.walk(repo)
        if ".git" not in d.split(os.sep)
        for f in files
        if f in ("CLAUDE.md", "AGENTS.md")
    )
    parts = {
        "contract_block": scrub(contract, world),
        "skill_listing": listing,
        "skill_body": scrub(body, world),
        "brief": scrub(brief, world),
        "prompt_line": scrub(prompt, world),
    }
    return {
        "scenario": scenario["id"],
        "split": scenario["split"],
        "parts": {name: {"chars": len(text), "text": text} for name, text in parts.items()},
        "brief_matches_recorded": mask_ids(parts["brief"]) == mask_ids(recorded_brief),
        # Lines that differ from round 1's recorded brief (ids masked). The brief is cut to a
        # character budget that counts the real handoff path, so a shorter scratch path here
        # can keep a line round 1's longer path pushed out (H1-long-compact's `Waiting:`).
        "brief_diff_vs_recorded": [
            line for line in difflib.unified_diff(
                mask_ids(recorded_brief).splitlines(), mask_ids(parts["brief"]).splitlines(),
                lineterm="", n=0,
            )
            if line[:1] in "+-" and not line.startswith(("+++", "---"))
        ],
        "repo_instruction_files": instruction_files,
    }


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--binary", default="/tmp/rsi-008-build/harness-base")
    parser.add_argument("--out", default=os.path.join(HERE, "results", "resident.json"))
    args = parser.parse_args()
    binary = os.path.abspath(args.binary)
    with open(os.path.join(HERE, "protocol.json"), encoding="utf-8") as fh:
        protocol = json.load(fh)
    with open(os.path.join(HERE, "scenarios.json"), encoding="utf-8") as fh:
        scenarios = json.load(fh)["scenarios"]
    with open(os.path.join(HERE, "results", "probe.json"), encoding="utf-8") as fh:
        probe = json.load(fh)
    recorded = {
        run["scenario"]: run["first"]["brief_text"]
        for run in probe["runs"]
        if run["arm"] == "default" and run["run"] == 1
    }
    W.amended_task_id_of = W.task_id_of
    W.task_id_of = task_id_any
    version = subprocess.run([binary, "--version"], capture_output=True, text=True).stdout.strip()
    root = tempfile.mkdtemp(prefix="rsi-008-round2-")
    try:
        rows = [capture(s, binary, root, protocol, recorded[s["id"]]) for s in scenarios]
    finally:
        shutil.rmtree(root, ignore_errors=True)
    report = {
        "schema": "harness.rsi008.resident/v1",
        "binary": "round-1 baseline, built from %s (%s)" % (BASE_COMMIT, version),
        "arm": "default (the arm the falsifier keeps), first phase (SessionStart source=startup)",
        "scenarios": rows,
    }
    os.makedirs(os.path.dirname(args.out), exist_ok=True)
    with open(args.out, "w", encoding="utf-8") as fh:
        json.dump(report, fh, indent=2, ensure_ascii=False)
        fh.write("\n")
    for row in rows:
        print("%-22s %s brief_matches_recorded=%s repo_files=%s" % (
            row["scenario"],
            " ".join("%s=%d" % (k, v["chars"]) for k, v in row["parts"].items()),
            row["brief_matches_recorded"], row["repo_instruction_files"]))
    print("wrote", args.out)


if __name__ == "__main__":
    main()

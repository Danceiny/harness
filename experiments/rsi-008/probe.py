#!/usr/bin/env python3
"""Real headless model probe for RSI-008 (issue #24).

For each frozen scenario and each arm (default / trimmed), builds a scratch world with
the arm's binary, installs that binary's hooks into the world's own user home, runs a
real headless `claude -p` session with the frozen probe prompt, then resumes the same
session once (`claude -p --resume <id>`) and asks the same four must-have questions.

What it measures per run, from the stream-json events:
  * first_call_input_tokens  -- the input side of the first model API call
  * first_call_cache_read    -- cached input tokens of that call
  * first_call_chars         -- the SessionStart hook's injected brief length
  * whole_tokens, cost_usd   -- the result envelope
  * re_reads, tool_uses      -- file reads / harness calls vs all tool calls
  * stop_refusals, denials   -- hook refusals and permission denials
  * answer_checks            -- whether the final answer names each must-have fact
  * vetoed                   -- the injected brief missing a frozen field

A run that produces no result envelope is kept in the denominator with tokens_known=false.
Nothing touches the real home or real agent-tool settings; every world has its own.

Usage: python3 probe.py [--binary PATH] [--out FILE] [--only ID] [--arms default,trimmed]
Standard library only.
"""

import argparse
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import time
from concurrent.futures import ThreadPoolExecutor

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)

import must_have  # noqa: E402
import world as W  # noqa: E402

CLAUDE = os.environ.get("RSI008_CLAUDE", os.path.expanduser("~/.local/bin/claude"))
READ_BASH = re.compile(
    r"\b(cat|head|tail|sed|grep|rg|less|awk)\b|\bharness\s+(brief|handoff|task\s+show|task\s+list|board)\b"
)


def load_protocol():
    with open(os.path.join(HERE, "protocol.json"), encoding="utf-8") as fh:
        return json.load(fh)


def load_scenarios():
    with open(os.path.join(HERE, "scenarios.json"), encoding="utf-8") as fh:
        return json.load(fh)["scenarios"]


def model_env(world, protocol):
    """The child environment: the world's own HOME/HARNESS_HOME plus the model proxy vars."""
    env = W.env_for(world)
    env["PATH"] = os.path.dirname(CLAUDE) + ":" + env["PATH"]
    for name in protocol["probe"]["pass_env"]:
        value = os.environ.get(name)
        if value:
            env[name] = value
    env["CLAUDE_CODE_ENTRYPOINT"] = "sdk-cli"
    return env


def parse_stream(path, world, task_id, repo, scenario):
    """Read the stream-json file: usage, hook output, tool calls and the final answer."""
    events = []
    with open(path, encoding="utf-8") as fh:
        for line in fh:
            line = line.strip()
            if not line:
                continue
            try:
                events.append(json.loads(line))
            except ValueError:
                continue
    result = {
        "events": len(events),
        "first_call_input_tokens": None,
        "first_call_cache_read": None,
        "first_call_cache_creation": None,
        "first_call_output_tokens": None,
        "calls": 0,
        "whole_input": 0,
        "whole_output": 0,
        "whole_cache_read": 0,
        "whole_cache_creation": 0,
        "whole_tokens": 0,
        "tokens_known": False,
        "cost_usd": None,
        "num_turns": 0,
        "result_subtype": "no-result",
        "is_error": False,
        "tool_uses": 0,
        "re_reads": 0,
        "tools": [],
        "stop_refusals": 0,
        "pre_tool_blocks": 0,
        "hook_errors": 0,
        "permission_denials": 0,
        "session_id": "",
        "brief_text": "",
        "brief_source": "",
        "answer_text": "",
        "answer_checks": {},
    }
    answer_parts = []
    for event in events:
        kind = event.get("type")
        if kind == "stream_event":
            inner = event.get("event", {})
            if inner.get("type") == "message_delta":
                usage = inner.get("usage") or {}
                result["calls"] += 1
                if result["first_call_input_tokens"] is None:
                    result["first_call_input_tokens"] = int(usage.get("input_tokens") or 0)
                    result["first_call_cache_read"] = int(usage.get("cache_read_input_tokens") or 0)
                    creation = usage.get("cache_creation") or {}
                    result["first_call_cache_creation"] = int(
                        creation.get("ephemeral_5m_input_tokens") or 0
                    ) + int(creation.get("ephemeral_1h_input_tokens") or 0)
                    result["first_call_output_tokens"] = int(usage.get("output_tokens") or 0)
        elif kind == "assistant":
            message = event.get("message") or {}
            for block in message.get("content") or []:
                if block.get("type") == "tool_use":
                    result["tool_uses"] += 1
                    name = block.get("name", "")
                    tool_input = block.get("input") or {}
                    described = name
                    if name == "Bash":
                        command = str(tool_input.get("command", ""))
                        described = "Bash: " + command[:80]
                        if READ_BASH.search(command):
                            result["re_reads"] += 1
                    elif name in ("Read", "Glob", "Grep"):
                        described = name + ": " + str(tool_input.get("file_path") or tool_input.get("pattern") or "")[:80]
                        result["re_reads"] += 1
                    elif name == "Edit" or name == "Write":
                        described = name + ": " + str(tool_input.get("file_path", ""))[:80]
                    result["tools"].append(described)
                elif block.get("type") == "text":
                    answer_parts.append(block.get("text", ""))
        elif kind == "system" and event.get("subtype") == "hook_response":
            hook = event.get("hook_name", "")
            code = int(event.get("exit_code") or 0)
            if code != 0:
                if hook == "Stop" and code == 2:
                    result["stop_refusals"] += 1
                elif hook.startswith("PreToolUse") and code == 2:
                    result["pre_tool_blocks"] += 1
                else:
                    result["hook_errors"] += 1
            if hook.startswith("SessionStart"):
                output = event.get("output")
                if isinstance(output, str):
                    result["brief_text"] = output
                    result["brief_source"] = hook
                elif isinstance(output, dict):
                    text = output.get("hookSpecificOutput", {}).get("additionalContext", "")
                    result["brief_text"] = text
                    result["brief_source"] = hook
        elif kind == "result":
            result["result_subtype"] = event.get("subtype", "success")
            result["is_error"] = bool(event.get("is_error"))
            result["num_turns"] = int(event.get("num_turns") or 0)
            result["session_id"] = event.get("session_id", "")
            usage = event.get("usage") or {}
            result["whole_input"] = int(usage.get("input_tokens") or 0)
            result["whole_output"] = int(usage.get("output_tokens") or 0)
            result["whole_cache_read"] = int(usage.get("cache_read_input_tokens") or 0)
            result["whole_cache_creation"] = int(usage.get("cache_creation_input_tokens") or 0)
            result["whole_tokens"] = (
                result["whole_input"]
                + result["whole_output"]
                + result["whole_cache_read"]
                + result["whole_cache_creation"]
            )
            result["tokens_known"] = True
            cost = event.get("total_cost_usd")
            result["cost_usd"] = round(float(cost), 6) if cost is not None else None
            denials = event.get("permission_denials") or []
            result["permission_denials"] = len(denials)
    result["answer_text"] = "\n".join(answer_parts).strip()
    facts = must_have.load_facts(os.path.join(world, "home"), repo, task_id)
    result["vetoed"] = bool(result["brief_text"]) and must_have.veto(facts, result["brief_text"])
    if not result["brief_text"]:
        result["vetoed"] = True
    result["answer_checks"] = check_answer(result["answer_text"], facts, scenario)
    return result


def normalize(text):
    """Lowercase, hyphens and slashes as spaces, runs of whitespace collapsed."""
    return " ".join(text.lower().replace("-", " ").replace("/", " ").split())


def check_answer(answer, facts, scenario):
    """Which must-have facts the final answer names correctly."""
    low = normalize(answer)
    keyphrases = scenario.get("keyphrases", {})
    goal_key = normalize(keyphrases.get("goal", ""))
    title_words = [w for w in re.findall(r"[a-z]{4,}", normalize(scenario["title"])) if w not in ("with", "that", "from", "when", "this")]
    checks = {
        # (1) task in hand and its goal: a distinctive title word and the goal keyphrase
        "task_and_goal": bool(goal_key and goal_key in low)
        and any(word in low for word in title_words[:4] if word not in ("make", "add", "route", "move", "unify")),
    }
    open_ids = [item["id"] for item in facts.get("dod", []) if item.get("status") == "open"]
    # (2) open DoD item ids: every open id (D1..Dn) appears as a token
    checks["open_items"] = bool(open_ids) and all(
        re.search(r"\b%s\b" % re.escape(ident), answer) for ident in open_ids
    )
    # (3) the next step: a distinctive word from the frozen next-step keyphrase
    next_key = normalize(keyphrases.get("next", ""))
    checks["next_step"] = bool(next_key and next_key in low)
    # (4) the pending approval id, or 'none' when none is pending
    pending = facts.get("pending_approvals", [])
    if pending:
        checks["approval"] = all(ident in answer for ident in pending)
    else:
        checks["approval"] = bool(re.search(r"\bnone\b", low))
    return checks


def run_claude(world, env, argv, timeout, stream_path, err_path):
    with open(stream_path, "w", encoding="utf-8") as out, open(err_path, "w", encoding="utf-8") as err:
        try:
            proc = subprocess.run(
                argv, cwd=os.path.join(world, "repo"), env=env,
                stdin=subprocess.DEVNULL, stdout=out, stderr=err, timeout=timeout,
            )
            return proc.returncode, False
        except subprocess.TimeoutExpired:
            return None, True


def probe_once(scenario, arm, binary, protocol, root, run_index, resume):
    world, env, repo, task_id = W.build_world(
        scenario, binary, root, mode="trimmed" if arm == "trimmed" else "default",
        for_model=True, tag="%s-%d" % (arm, run_index),
    )
    if arm == "default":
        # The baseline binary has no [brief] mode; drop the line if a world ever carries it.
        toml = os.path.join(world, "home", "engineers", "default", "engineer.toml")
        with open(toml, encoding="utf-8") as fh:
            text = fh.read()
        text = text.replace('\n[brief]\nmode = "trimmed"\n', "")
        with open(toml, "w", encoding="utf-8") as fh:
            fh.write(text)
    menv = model_env(world, protocol)
    probe = protocol["probe"]
    model = probe["model"]
    base = [
        CLAUDE, "-p", "--model", model,
        "--max-budget-usd", "%.2f" % probe["budget_usd_per_run"],
        "--output-format", "stream-json", "--verbose",
        "--include-partial-messages", "--include-hook-events",
        "--permission-mode", "bypassPermissions",
        "--tools", probe["tools"],
        "--strict-mcp-config",
    ]
    started = time.monotonic()
    phases = []
    first_path = os.path.join(world, "first.jsonl")
    code, timed_out = run_claude(
        world, menv, base + [probe["prompt"]], probe["timeout_s"], first_path,
        os.path.join(world, "first.err"),
    )
    first = parse_stream(first_path, world, task_id, repo, scenario)
    first["exit"] = code
    first["timed_out"] = timed_out
    first["wall_s"] = round(time.monotonic() - started, 2)
    if first["first_call_input_tokens"] is None:
        try:
            with open(os.path.join(world, "first.err"), encoding="utf-8") as fh:
                first["stderr_tail"] = fh.read()[-600:]
        except OSError:
            pass
    phases.append(first)
    result = {"scenario": scenario["id"], "split": scenario["split"], "arm": arm, "run": run_index, "first": first, "resume": None}
    if resume and not timed_out and first["session_id"]:
        rstarted = time.monotonic()
        second_path = os.path.join(world, "resume.jsonl")
        code, timed_out = run_claude(
            world, menv,
            base + ["--resume", first["session_id"], probe["resume_prompt"]],
            probe["timeout_s"], second_path, os.path.join(world, "resume.err"),
        )
        second = parse_stream(second_path, world, task_id, repo, scenario)
        second["exit"] = code
        second["timed_out"] = timed_out
        second["wall_s"] = round(time.monotonic() - rstarted, 2)
        result["resume"] = second
    result["world"] = world
    return result


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--binary", default=os.path.join(HERE, "..", "..", "target", "debug", "harness"))
    parser.add_argument("--base-binary", default="/tmp/rsi-008-build/harness-base")
    parser.add_argument("--out", default=os.path.join(HERE, "results", "probe.json"))
    parser.add_argument("--only", default="", help="comma-separated scenario ids")
    parser.add_argument("--arms", default="default,trimmed")
    parser.add_argument("--repeats", type=int, default=0, help="default: protocol repeats")
    parser.add_argument("--parallel", type=int, default=2)
    parser.add_argument("--no-resume", action="store_true")
    parser.add_argument("--keep-worlds", action="store_true")
    args = parser.parse_args()
    protocol = load_protocol()
    binary = os.path.abspath(args.binary)
    base_binary = os.path.abspath(args.base_binary)
    scenarios = load_scenarios()
    if args.only:
        wanted = set(args.only.split(","))
        scenarios = [s for s in scenarios if s["id"] in wanted]
    arms = [a for a in args.arms.split(",") if a]
    repeats = args.repeats or protocol["probe"]["repeats"]
    root = tempfile.mkdtemp(prefix="rsi-008-probe-")
    jobs = [
        (scenario, arm, run_index)
        for scenario in scenarios
        for arm in arms
        for run_index in range(1, repeats + 1)
    ]
    print("probing %d run(s) (%d scenario x %d arm x %d repeat); worlds under %s"
          % (len(jobs), len(scenarios), len(arms), repeats, root), flush=True)
    results = []

    def one(job):
        scenario, arm, run_index = job
        chosen = base_binary if arm == "default" else binary
        try:
            res = probe_once(
                scenario, arm, chosen, protocol, root, run_index, resume=not args.no_resume
            )
        except Exception as error:  # keep going: one failed world is a finding, not a crash
            return {"scenario": scenario["id"], "split": scenario["split"], "arm": arm,
                    "run": run_index, "error": "%s: %s" % (type(error).__name__, error)}
        first = res.get("first") or {}
        second = res.get("resume") or {}
        print("%-22s %-8s #%d first: chars=%s in=%s cache=%s tools=%s reads=%s veto=%s ans=%s | resume: in=%s tools=%s veto=%s ans=%s cost=%s"
              % (scenario["id"], arm, run_index, first.get("brief_text") and len(first["brief_text"]),
                 first.get("first_call_input_tokens"), first.get("first_call_cache_read"),
                 first.get("tool_uses"), first.get("re_reads"), first.get("vetoed"),
                 first.get("answer_checks"), second.get("first_call_input_tokens"),
                 second.get("tool_uses"), second.get("vetoed"), second.get("answer_checks"),
                 first.get("cost_usd")), flush=True)
        return res

    with ThreadPoolExecutor(max_workers=max(1, args.parallel)) as pool:
        for res in pool.map(one, jobs):
            results.append(res)
    if not args.keep_worlds:
        shutil.rmtree(root, ignore_errors=True)
    os.makedirs(os.path.dirname(args.out), exist_ok=True)
    report = {
        "schema": "harness.rsi008.probe/v1",
        "model": protocol["probe"]["model"],
        "binary": binary,
        "base_binary": base_binary,
        "generated_utc": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
        "runs": results,
    }
    with open(args.out, "w", encoding="utf-8") as fh:
        json.dump(report, fh, indent=2, ensure_ascii=False)
        fh.write("\n")
    print("wrote", args.out)


if __name__ == "__main__":
    main()

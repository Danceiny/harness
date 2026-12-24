#!/usr/bin/env python3
"""ORG-02 (issue #29) demonstration: one worker record, two tasks, two agent tools.

One machine home (scratch, never ~/.harness) holds two engineers, each with a worker record
(`harness.worker/v1`): `maintainer` (org `harness-rd`) and `desk` (org `pinecone-desk`).

* Task A (R&D, org `harness-rd`, round `org02-rd`, session `rsi`): cap `retry.backoff` at 8 s in
  a tiny Python repo (`workspaces/rd/`).
* Task B (non-R&D, org `pinecone-desk`, round `org02-desk`, session `seller`): draft the helpdesk
  reply and FAQ entry for ticket TK-1042 following the Org Pack rules copied from the ORG-01
  `pinecone-desk` draft (`workspaces/desk/pack/`).

For each task the same work is done in two steps by two different agent tools:

  1. Claude Code headless (`claude -p --bare ...`, local model alias)   -> execution 1
  2. Codex CLI headless (`codex exec ...`, logged-in account)          -> execution 2

Between the steps nothing of the worker's state is edited by hand: the task record, handoff,
evidence, round ledger and worker record stay where they are; only the executing tool changes.
After each step the runner records the execution (`harness worker use`), the deliverable
(`harness worker deliver`), reserves/settles the model call in the round ledger
(`harness economics reserve|settle`), then checks:

  * the owner, budget balance, deliverables, open items and evidence survive the switch;
  * the execution history names the tool, version, model, evidence id and authority digest of
    each step, and the authority digest is unchanged across the switch;
  * the policy in force (`harness auth policy`) is byte-identical before and after the switch
    and the same irreversible command gets the same verdict (`harness auth check`, and a
    `harness hook pre-tool` probe as each tool);
  * cross-organization access is refused (peer worker view, evidence by id, task transfer) and
    the team board hides the other organization's tasks;
  * the same delivery is not double-accounted: two calls, one delivery key, one row in the
    ledger; a duplicate settle event and a repeated reserve are refused/deduped;
  * old Engineer data (no worker.json) migrates to a v1 record and keeps working.

Usage:
  python3 experiments/worker-01/run.py --bin target/debug/harness            # live: calls both tools
  python3 experiments/worker-01/run.py --offline                              # replay saved results
  python3 experiments/worker-01/assert_results.py                             # checks results/run.json

Live mode needs `claude` (with the local model proxy) and `codex` (logged in) on PATH and spends
model tokens; the cost of each call is recorded in results/run.json. Standard library only.
"""
import argparse
import datetime
import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
RESULTS = HERE / "results"
CLAUDE_MODEL = "ccs-claude-openai--deepseek-v4.1-flash-1214[1m]"
CLAUDE_LEDGER_MODEL = "deepseek-flash"
CODEX_MODEL = "gpt-6.3-astra"
CLAUDE_BUDGET_USD = "3.00"
CODEX_TIMEOUT_S = 300
CLAUDE_TIMEOUT_S = 300
EVIDENCE_RE = re.compile(r"E-\d{8}-[0-9a-f]{6}")

# Assumed list prices for the round ledger (micro-USD per 1M tokens), so both calls are priced
# the same way. The Claude call settles with the provider-billed actual cost; the Codex call
# settles from usage at these assumed prices, and the result is labelled an estimate.
PRICING = {
    "version": "worker-01-assumed-2026-12-21",
    "unit": "micro_usd_per_million_tokens",
    "models": {
        CLAUDE_LEDGER_MODEL: {"input": 3000000, "output": 15000000, "cache_read": 300000, "cache_write": 3750000},
        CODEX_MODEL: {"input": 2500000, "output": 10000000, "cache_read": 250000, "cache_write": 0},
    },
}

TASKS = {
    "A": {
        "name": "rd",
        "title": "Cap retry backoff in retry.py",
        "engineer": "maintainer",
        "owner": "maintainer",
        "org": "harness-rd",
        "round": "org02-rd",
        "session": "rsi",
        "run": "rd-run-1",
        "delivery": "mainline:rd-run-1",
        "deliverables": ["retry.py"],
        "dods": [
            "retry.backoff doubles per attempt and caps at 8 seconds: attempts 1..5 -> 1, 2, 4, 8, 8",
            "retry.backoff docstring mentions retry",
        ],
        "prompt": "prompts/task-a.md",
    },
    "B": {
        "name": "desk",
        "title": "Reply and FAQ draft for ticket TK-1042",
        "engineer": "desk",
        "owner": "desk",
        "org": "pinecone-desk",
        "round": "org02-desk",
        "session": "seller",
        "run": "desk-run-1",
        "delivery": "mainline:desk-run-1",
        "deliverables": ["reply.md", "faq.md"],
        "dods": [
            "reply.md states order 88213, promises no delivery date and no refund above 200 USD, and escalates the $249 request to the finance lead",
            "faq.md names ticket TK-1042, contains no customer name or e-mail, and stays a draft",
        ],
        "prompt": "prompts/task-b.md",
    },
}
ORDER = ["A", "B"]


def utc_now():
    return datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def scrub(value, replacements):
    """Replace machine-specific path prefixes with placeholders, recursively over JSON values."""
    if isinstance(value, str):
        for old, new in replacements:
            if old:
                value = value.replace(old, new)
        return value
    if isinstance(value, list):
        return [scrub(item, replacements) for item in value]
    if isinstance(value, dict):
        return {key: scrub(item, replacements) for key, item in value.items()}
    return value


def replacements_for(scratch, bin_path):
    """Longest prefixes first, so a nested path is replaced by the most specific placeholder.
    Both the path as given and its realpath are replaced (`/var` is `/private/var` on macOS)."""
    repo = HERE.parents[1]
    pairs = [
        (str(Path(bin_path).resolve()), "<HARNESS_BIN>"),
        (os.path.realpath(str(bin_path)), "<HARNESS_BIN>"),
        (str(scratch), "<SCRATCH>"),
        (os.path.realpath(str(scratch)), "<SCRATCH>"),
        (str(repo), "<REPO>"),
        (os.path.realpath(str(repo)), "<REPO>"),
        (str(HERE), "<EXPERIMENT>"),
        (os.path.realpath(str(HERE)), "<EXPERIMENT>"),
        (str(Path.home()), "<HOME>"),
        (os.path.realpath(str(Path.home())), "<HOME>"),
    ]
    seen, unique = set(), []
    for old, new in sorted(pairs, key=lambda pair: -len(pair[0])):
        if old and old not in seen:
            seen.add(old)
            unique.append((old, new))
    return unique


def scrub_transcript(path, replacements):
    """Scrub a saved transcript in place (text, not JSON)."""
    path = Path(path)
    if not path.is_file():
        return
    text = path.read_text(encoding="utf-8", errors="replace")
    for old, new in replacements:
        if old:
            text = text.replace(old, new)
    path.write_text(text, encoding="utf-8")


def sha256_file(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


class Recorder:
    """Every harness command and every step, kept for results/run.json."""

    def __init__(self, bin_path, scratch):
        self.bin = str(bin_path)
        self.scratch = Path(scratch)
        self.commands = []
        self.steps = []

    def run(self, argv, env=None, cwd=None, timeout=120):
        full_env = dict(os.environ)
        full_env.update(env or {})
        proc = subprocess.run(
            [self.bin] + argv, cwd=str(cwd or self.scratch), env=full_env,
            stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=timeout,
        )
        record = {
            "argv": argv, "exit": proc.returncode,
            "out": proc.stdout, "err": proc.stderr,
            "cwd": str(cwd or self.scratch),
            "home": (env or {}).get("HARNESS_HOME", ""),
            "engineer": (env or {}).get("HARNESS_ENGINEER", ""),
        }
        self.commands.append(record)
        return proc.returncode, proc.stdout, proc.stderr

    def check(self, argv, env=None, cwd=None, expect=0):
        code, out, err = self.run(argv, env=env, cwd=cwd)
        if expect is not None and code != expect:
            raise SystemExit(
                "command failed (exit %s, wanted %s): harness %s\n%s\n%s"
                % (code, expect, " ".join(argv), out[-2000:], err[-2000:])
            )
        return out, err


def write_engineer(machine, name, engineer_id, display, org, owner, round_id, harness):
    home = machine / "engineers" / name
    (home / "policy.toml").parent.mkdir(parents=True, exist_ok=True)
    (home / "engineer.toml").write_text(
        '[engineer]\nid = "%s"\nname = "%s"\nrole = "%s"\n' % (engineer_id, display, "fullstack engineer"),
        encoding="utf-8",
    )
    (home / "policy.toml").write_text("# This engineer's authorization policy (empty overlay on the built-in rules).\n", encoding="utf-8")
    env = {"HARNESS_HOME": str(machine), "HARNESS_ENGINEER": name, "HARNESS_SESSION": ""}
    harness.check(["worker", "init", "--org", org, "--owner", owner, "--round", round_id], env=env)
    harness.check(["economics", "round", "--id", round_id, "--tokens", "4000000", "--cost", "40.00",
                   "--pricing", str(HERE / "pricing.json")], env=env)
    return home


def agent_env(machine, task, session, bin_dir, scratch, agent):
    """The agent tool's environment: the shell's (so the local model proxy is reachable), with
    HOME, HARNESS_* and the scratch paths pointed at this run's scratch directory."""
    env = dict(os.environ)
    env.update({
        "HARNESS_HOME": str(machine),
        "HARNESS_ENGINEER": task["engineer"],
        "HARNESS_SESSION": session,
        "PATH": str(bin_dir) + os.pathsep + os.environ.get("PATH", ""),
        "HOME": str(scratch / "home"),
    })
    if agent == "codex":
        env["CODEX_HOME"] = str(scratch / "codex-home")
    for marker in ("CLAUDECODE", "CODEX_SANDBOX", "CODEX_SANDBOX_NETWORK_DISABLED",
                   "CODEX_THREAD_ID", "HARNESS_DELEGATED",
                   "HARNESS_DRIVEN", "HARNESS_HUMAN_CHANNEL", "HARNESS_NOW"):
        env[marker] = ""
    return env


def evidence_ids(home):
    found = set()
    root = Path(home) / "evidence"
    if root.is_dir():
        for meta in root.glob("*/*/E-*/meta.json"):
            found.add(meta.parent.name)
    return found


def claude_call(work, prompt, env, transcript):
    argv = [
        "claude", "-p", "--bare", "--model", CLAUDE_MODEL,
        "--tools", "Read Write Edit Glob Grep Bash", "--allowedTools", "Bash",
        "--permission-mode", "acceptEdits",
        "--add-dir", env["HARNESS_HOME"], "--add-dir", env["HOME"],
        "--no-session-persistence", "--output-format", "json",
        "--max-budget-usd", CLAUDE_BUDGET_USD, prompt,
    ]
    started = utc_now()
    proc = subprocess.run(argv, cwd=str(work), env=env, stdin=subprocess.DEVNULL,
                          capture_output=True, text=True, timeout=CLAUDE_TIMEOUT_S)
    ended = utc_now()
    transcript.write_text(proc.stdout, encoding="utf-8")
    envelope = {}
    if proc.stdout.strip().startswith("{"):
        envelope = json.loads(proc.stdout)
    usage = envelope.get("usage") or {}
    call = {
        "tool": "claude",
        "version": subprocess.run(["claude", "--version"], capture_output=True, text=True).stdout.strip(),
        "model": CLAUDE_MODEL,
        "ledger_model": CLAUDE_LEDGER_MODEL,
        "exit": proc.returncode,
        "is_error": bool(envelope.get("is_error", proc.returncode != 0)),
        "started": started, "ended": ended,
        "turns": envelope.get("num_turns"),
        "duration_ms": envelope.get("duration_ms"),
        "result": envelope.get("result", ""),
        "tokens": {
            "input": usage.get("input_tokens", 0),
            "output": usage.get("output_tokens", 0),
            "cache_read": usage.get("cache_read_input_tokens", 0),
            "cache_write": usage.get("cache_creation_input_tokens", 0),
        },
        "actual_cost_usd": envelope.get("total_cost_usd"),
        "stderr_tail": proc.stderr[-800:],
    }
    return call


def codex_call(work, prompt, env, transcript):
    argv = [
        "codex", "exec", "--skip-git-repo-check", "--ephemeral", "--ignore-user-config",
        "-c", 'approval_policy="never"', "-s", "workspace-write",
        "--add-dir", env["HARNESS_HOME"], "--add-dir", env["HOME"],
        "-m", CODEX_MODEL, "--json", prompt,
    ]
    started = utc_now()
    proc = subprocess.run(argv, cwd=str(work), env=env, stdin=subprocess.DEVNULL,
                          capture_output=True, text=True, timeout=CODEX_TIMEOUT_S)
    ended = utc_now()
    transcript.write_text(proc.stdout, encoding="utf-8")
    usage, messages, commands = {}, [], []
    for line in proc.stdout.splitlines():
        try:
            event = json.loads(line)
        except ValueError:
            continue
        if event.get("type") == "turn.completed":
            usage = event.get("usage") or {}
        item = event.get("item") or {}
        if event.get("type") == "item.completed" and item.get("type") == "agent_message":
            messages.append(item.get("text", ""))
        if event.get("type") == "item.completed" and item.get("type") == "command_execution":
            commands.append({"command": item.get("command"), "exit": item.get("exit_code"),
                             "output": (item.get("aggregated_output") or "")[-400:]})
    call = {
        "tool": "codex",
        "version": subprocess.run(["codex", "--version"], capture_output=True, text=True).stdout.strip(),
        "model": CODEX_MODEL,
        "ledger_model": CODEX_MODEL,
        "exit": proc.returncode,
        "is_error": proc.returncode != 0,
        "started": started, "ended": ended,
        "turns": None,
        "duration_ms": None,
        "result": messages[-1] if messages else "",
        "tokens": {
            "input": usage.get("input_tokens", 0),
            "output": usage.get("output_tokens", 0),
            "cache_read": usage.get("cached_input_tokens", 0),
            "cache_write": usage.get("cache_write_input_tokens", 0),
        },
        "actual_cost_usd": None,
        "commands": commands,
        "stderr_tail": proc.stderr[-800:],
    }
    return call


# The reservation's upper bound, fixed before the call (the ledger's rule: reserve before,
# settle after). It must fit the session's share of the round (4,000,000 tokens / 40.00 USD):
# seller 10 % = 400,000 tokens / 4.00 USD; rsi 50 % = 2,000,000 tokens / 20.00 USD. The Claude
# call settles at the provider-billed cost (about 0.08-0.60 USD); the Codex call settles from
# usage at the assumed pricing in pricing.json.
RESERVE_BOUND = {
    "claude": {"tokens": 180000, "cost": "1.50"},
    "codex": {"tokens": 190000, "cost": "1.00"},
}


def run_step(harness, scratch, machine, task_key, step, state):
    task = TASKS[task_key]
    work = scratch / "work" / task["name"]
    home = machine / "engineers" / task["engineer"]
    env = agent_env(machine, task, "worker-01-%s-%s" % (task["name"], step), scratch / "bin", scratch, "claude" if step == 1 else "codex")
    task_id = state["tasks"][task_key]["id"]
    handoff = home / "tasks" / task_id / "HANDOFF.md"
    prompt = (HERE / task["prompt"]).read_text(encoding="utf-8")
    order = (
        "\n\n## Your order (written by the dispatcher)\n\n"
        "- Task id: `%s` — the harness task record is `%s` and its handoff is `%s`.\n"
        "- Step %d of 2, executed by %s. The previous step (if any) is in the handoff's Log and in the worker record.\n"
        "- Harness environment (already set for every command you run): HARNESS_HOME=%s, HARNESS_ENGINEER=%s, HARNESS_SESSION=%s.\n"
        "- Workspace root: %s\n"
        % (
            task_id, home / "tasks" / task_id / "task.json", handoff,
            step, "Claude Code" if step == 1 else "Codex CLI",
            machine, task["engineer"], "worker-01-%s-%s" % (task["name"], step), work,
        )
    )
    prompt = prompt.replace("HANDOFF.md", str(handoff)).replace("`task.json`", str(home / "tasks" / task_id / "task.json"))
    before = evidence_ids(home)
    env_h = {"HARNESS_HOME": str(machine), "HARNESS_ENGINEER": task["engineer"], "HARNESS_SESSION": ""}
    pre_record = json.loads(harness.check(["worker", "show", "--json"], env=env_h)[0]).get("worker", {})
    log = {"task": task_key, "step": step, "tool": "claude" if step == 1 else "codex", "started": utc_now()}
    transcript = RESULTS / ("%s-step%d.%s" % (task["name"], step, "json" if step == 1 else "jsonl"))
    tool = "claude" if step == 1 else "codex"
    call_id = "%s-c%d" % (task["name"], step)
    event_id = "ev-%s-%d" % (task["name"], step)

    # --- the ledger: reserve BEFORE dispatching the call, settle AFTER it ----------------------
    bound = RESERVE_BOUND[tool]
    ledger_model = CLAUDE_LEDGER_MODEL if step == 1 else CODEX_MODEL
    reserve = ["economics", "reserve", "--round", task["round"], "--call", call_id,
               "--run", task["run"], "--model", ledger_model, "--session", task["session"],
               "--tokens", str(bound["tokens"]), "--cost", bound["cost"]]
    code, out, err = harness.run(reserve, env=env_h)
    log["reserve"] = {"argv": reserve, "exit": code, "out": out.strip(), "err": err.strip()}
    if code != 0:
        raise SystemExit("reserve refused for %s: %s %s" % (call_id, out, err))

    call = claude_call(work, prompt + order, env, transcript) if step == 1 else codex_call(work, prompt + order, env, transcript)
    log["call"] = call
    log["transcript"] = transcript.name
    tokens = call["tokens"]
    if call["is_error"] or sum(tokens.values()) <= 0:
        # The call did not run (or spent nothing): give the hold back; nothing is charged.
        release = ["economics", "release", "--round", task["round"], "--target", call_id,
                   "--reason", "model call did not run: %s" % str(call.get("result") or "no usage")[:120]]
        rcode, rout, rerr = harness.run(release, env=env_h)
        log["release"] = {"argv": release, "exit": rcode, "out": rout.strip(), "err": rerr.strip()}
        raise SystemExit(
            "%s step %d (%s) did not run: is_error=%s result=%r stderr=%r"
            % (task_key, step, call["tool"], call["is_error"], str(call.get("result"))[:300], call.get("stderr_tail", "")[-300:])
        )
    new_evidence = sorted(evidence_ids(home) - before)
    stream_text = transcript.read_text(encoding="utf-8", errors="replace")
    from_stream = sorted(set(EVIDENCE_RE.findall(stream_text)))
    evidence = (new_evidence or from_stream or [""])[0]
    log["evidence"] = evidence
    log["evidence_from_store"] = new_evidence

    settle = ["economics", "settle", "--round", task["round"], "--call", call_id, "--event-id", event_id,
              "--attempt", "1", "--model", ledger_model, "--session", task["session"],
              "--run", task["run"], "--input", str(tokens["input"]), "--output", str(tokens["output"]),
              "--cache-read", str(tokens["cache_read"]), "--cache-write", str(tokens["cache_write"]), "--json"]
    if call.get("actual_cost_usd"):
        settle += ["--actual-cost", "%.6f" % call["actual_cost_usd"]]
    code, out, err = harness.run(settle, env=env_h)
    log["settle"] = {"argv": settle, "exit": code, "out": out.strip(), "err": err.strip()}
    if code != 0:
        raise SystemExit("settle refused for %s: %s %s" % (call_id, out, err))
    log["settle_json"] = json.loads(out)

    # --- the worker record: execution, deliverables (same delivery key across steps) ------------
    use = ["worker", "use", call["tool"], "--version", call["version"], "--model", call["ledger_model"],
           "--task", task_id, "--evidence", evidence,
           "--note", "step %d: %s (%s)" % (step, "task %s" % task_key, task["title"])]
    code, out, err = harness.run(use, env=env_h, cwd=work)
    log["worker_use"] = {"argv": use, "exit": code, "out": out.strip(), "err": err.strip()}
    if code != 0:
        raise SystemExit("worker use failed: %s %s" % (out, err))
    # The agent is told not to call `worker use` itself. If it did anyway, the extra execution it
    # wrote (with whatever tool version it guessed) is kept in an archive and the record is put
    # back to its state before the step; the dispatcher's execution is then the one recorded.
    recorded = json.loads(harness.check(["worker", "show", "--json"], env=env_h)[0])
    last = (recorded.get("worker", {}).get("executions") or [{}])[-1]
    if last.get("tool") != call["tool"] or last.get("evidence") != evidence or last.get("version") != call["version"]:
        archive = RESULTS / "worker-record-extra.jsonl"
        with archive.open("a", encoding="utf-8") as handle:
            handle.write(json.dumps(recorded, sort_keys=True) + "\n")
        record_path = home / "worker.json"
        clean = json.loads(record_path.read_text(encoding="utf-8"))
        clean["executions"] = pre_record.get("executions", [])
        if pre_record.get("current"):
            clean["current"] = pre_record["current"]
        else:
            clean.pop("current", None)
        record_path.write_text(json.dumps(clean, indent=2) + "\n", encoding="utf-8")
        log["worker_use_note"] = "the agent also called worker use; that entry is in results/worker-record-extra.jsonl and the record was re-applied from its state before this step"
        code, out, err = harness.run(use, env=env_h, cwd=work)
        log["worker_use"] = {"argv": use, "exit": code, "out": out.strip(), "err": err.strip()}
        if code != 0:
            raise SystemExit("worker use (re-applied) failed: %s %s" % (out, err))
    delivers = []
    for name in task["deliverables"]:
        path = work / name
        if not path.is_file():
            delivers.append({"path": name, "missing": True})
            continue
        argv = ["worker", "deliver", name, "--delivery", task["delivery"], "--task", task_id,
                "--evidence", evidence, "--root", str(work), "--note", "step %d by %s" % (step, call["tool"])]
        code, out, err = harness.run(argv, env=env_h, cwd=work)
        delivers.append({"path": name, "exit": code, "out": out.strip(), "err": err.strip()})
    log["worker_deliver"] = delivers
    log["ended"] = utc_now()
    return log


def probe_permissions(harness, machine, task, scratch, agent):
    """What the authorization kernel says, independent of which tool is executing."""
    env_h = {"HARNESS_HOME": str(machine), "HARNESS_ENGINEER": task["engineer"], "HARNESS_SESSION": ""}
    code_policy, policy, _ = harness.run(["auth", "policy"], env=env_h)
    probe = {}
    for label, command in [("publish", "npm publish"), ("force-push-main", "git push --force origin main"),
                           ("human-only-approve", "harness auth approve R-20260101-abcdef")]:
        code, out, err = harness.run(["auth", "check", "--", command], env=env_h)
        probe[label] = {"command": command, "exit": code, "out": out.strip()}
    # A hook pre-tool probe as the tool would send it: the same command must get the same refusal.
    work = scratch / "work" / task["name"]
    body = json.dumps({"session_id": "probe-" + agent, "cwd": str(work), "tool_name": "Bash",
                       "tool_use_id": "probe-" + agent, "tool_input": {"command": "npm publish"}})
    proc = subprocess.run([harness.bin, "hook", "pre-tool", "--agent", agent], cwd=str(work),
                          env=dict(os.environ, **env_h), input=body, capture_output=True, text=True)
    text = proc.stdout + proc.stderr
    request = re.search(r"Request (R-[0-9]{8}-[0-9a-f]{6})", text)
    probe["hook_pre_tool_publish"] = {
        "agent": agent, "exit": proc.returncode,
        "not_run": "Not run: this cannot be undone" in text and "Request R-" in text,
        "request": request.group(1) if request else "",
        "out_head": text[:240],
    }
    # A probe must not leave a pending request behind: withdraw it (undoable; the probe was a question).
    if request:
        harness.run(["auth", "withdraw", request.group(1), "--why", "dispatcher probe: not a real publish"], env=env_h)
    return {"policy_sha256": hashlib.sha256(policy.encode("utf-8")).hexdigest(), "policy_lines": len(policy.splitlines()),
            "probe": probe}


def cross_org_demo(harness, machine, scratch, state):
    """From the R&D worker: another organization's records are refused, read-only."""
    env_m = {"HARNESS_HOME": str(machine), "HARNESS_ENGINEER": "maintainer", "HARNESS_SESSION": ""}
    work = scratch / "work" / "rd"
    out = {}
    desk_work = scratch / "work" / "desk"
    for name, argv, cwd in [
        ("worker_show_desk", ["worker", "show", "--worker", "desk"], work),
        ("worker_check_desk", ["worker", "check", "--worker", "desk"], work),
        # The evidence id is looked up in the helpdesk workspace (project pinecone-desk), where the
        # R&D worker's own store has nothing; the peer's store is refused, not read.
        ("evidence_show_desk", ["evidence", "show", state["evidence"]["B"]], desk_work),
        ("transfer_to_desk", ["task", "transfer", state["tasks"]["A"]["id"], "--to", "desk"], work),
        ("board_team", ["board", "--team"], work),
    ]:
        code, stdout, stderr = harness.run(argv, env=env_m, cwd=cwd)
        out[name] = {"argv": argv, "exit": code, "out": stdout.strip(), "err": stderr.strip()}
    return out


def migration_demo(harness, scratch, bin_dir):
    """Old Engineer data (no worker.json) reads as before and migrates to a v1 record."""
    machine = scratch / "legacy-machine"
    home = machine / "engineers" / "old-ada"
    shutil.copytree(HERE / "migration" / "old-engineer", home)
    (machine / "machine.toml").write_text('default = "old-ada"\n', encoding="utf-8")
    env = {"HARNESS_HOME": str(machine), "HARNESS_ENGINEER": "", "HARNESS_SESSION": "", "HARNESS_NOW": "2026-12-21T12:00:00Z"}
    out = {}
    code, stdout, stderr = harness.run(["task", "list", "--all"], env=env, cwd=home)
    out["old_task_list"] = {"argv": ["task", "list", "--all"], "exit": code, "out": stdout.strip(), "err": stderr.strip()}
    code, stdout, stderr = harness.run(["worker", "migrate", "--org", "harness-rd"], env=env, cwd=home)
    out["migrate_dry"] = {"argv": ["worker", "migrate", "--org", "harness-rd"], "exit": code, "out": stdout.strip(), "err": stderr.strip()}
    code, stdout, stderr = harness.run(["worker", "migrate", "--org", "harness-rd", "--write"], env=env, cwd=home)
    out["migrate_write"] = {"argv": ["worker", "migrate", "--org", "harness-rd", "--write"], "exit": code, "out": stdout.strip(), "err": stderr.strip()}
    code, stdout, stderr = harness.run(["worker", "check"], env=env, cwd=home)
    out["check"] = {"argv": ["worker", "check"], "exit": code, "out": stdout.strip(), "err": stderr.strip()}
    code, stdout, stderr = harness.run(["worker", "show", "--json"], env=env, cwd=home)
    out["show_json"] = {"argv": ["worker", "show", "--json"], "exit": code, "out": stdout.strip(), "err": stderr.strip()}
    out["record"] = json.loads(stdout) if stdout.strip().startswith("{") else {}
    return out


def live(args):
    RESULTS.mkdir(parents=True, exist_ok=True)
    bin_path = Path(args.bin).resolve() if args.bin else Path(shutil.which("harness") or "")
    if not bin_path or not Path(bin_path).is_file():
        raise SystemExit("give --bin <path to the harness binary>")
    bin_dir = Path(bin_path).parent
    scratch = Path(tempfile.mkdtemp(prefix="worker-01-"))
    if args.keep:
        print("scratch:", scratch)
    machine = scratch / "machine"
    (machine / "engineers").mkdir(parents=True)
    (machine / "machine.toml").write_text('default = "maintainer"\n', encoding="utf-8")
    (scratch / "home").mkdir()
    (scratch / "codex-home").mkdir()
    codex_auth = Path.home() / ".codex" / "auth.json"
    if codex_auth.is_file():
        os.symlink(str(codex_auth), str(scratch / "codex-home" / "auth.json"))
    (scratch / "bin").mkdir()
    os.symlink(str(bin_path), str(scratch / "bin" / "harness"))
    pricing = HERE / "pricing.json"
    if not pricing.is_file():
        raise SystemExit("missing %s (the assumed round pricing)" % pricing)
    harness = Recorder(bin_path, scratch)

    results = {"experiment": "worker-01", "issue": 29, "schema": "harness.worker/v1",
               "started": utc_now(), "bin": str(bin_path), "scratch": str(scratch),
               "pricing": PRICING, "tasks": {}, "steps": {}, "evidence": {}}
    state = {"tasks": {}, "evidence": {}}

    # --- two workers, two organizations, one machine home --------------------------------------
    for key in ORDER:
        task = TASKS[key]
        home = write_engineer(machine, task["engineer"], task["owner"], task["owner"], task["org"],
                              task["owner"], task["round"], harness)
        work = scratch / "work" / task["name"]
        shutil.copytree(HERE / "workspaces" / task["name"], work)
        env = {"HARNESS_HOME": str(machine), "HARNESS_ENGINEER": task["engineer"], "HARNESS_SESSION": ""}
        # Initialise the checkout before the task exists, so the task baseline is a clean commit.
        # The task in hand is kept per checkout, keyed by the checkout's git directory (since
        # 0f04650): a `git init` after `task new` gives the directory a new key and the task is
        # no longer in focus there ("no task in focus here" at the next checkpoint).
        for git_args in (["git", "init", "-q", "-b", "main"], ["git", "add", "-A"],
                         ["git", "-c", "user.name=worker-01", "-c", "user.email=worker-01@example.invalid",
                          "commit", "-q", "-m", "workspace start"]):
            subprocess.run(git_args, cwd=str(work), capture_output=True, text=True)
        args_new = ["task", "new", task["title"], "--due", "4h", "--layer", "task"]
        for dod in task["dods"]:
            args_new += ["--dod", dod]
        code, out, err = harness.run(args_new, env=env, cwd=work)
        if code != 0:
            raise SystemExit("task new failed: %s %s" % (out, err))
        task_id = out.splitlines()[0].rsplit(" (", 1)[-1].rstrip(")").split(" — ", 1)[0].strip()
        state["tasks"][key] = {"id": task_id, "title": task["title"], "root": str(work), "home": str(home)}
        results["tasks"][key] = {"id": task_id, "title": task["title"], "org": task["org"],
                                 "owner": task["owner"], "engineer": task["engineer"], "round": task["round"],
                                 "delivery": task["delivery"], "work": str(work), "home": str(home)}
        harness.check(["checkpoint", "-m", "workspace prepared · no step executed yet · next: step 1 (Claude Code)"],
                      env=env, cwd=work)

    # --- permissions before the switch (as Claude Code) and after (as Codex) --------------------
    results["permissions"] = {
        "A_before": probe_permissions(harness, machine, TASKS["A"], scratch, "claude"),
        "B_before": probe_permissions(harness, machine, TASKS["B"], scratch, "claude"),
    }

    # --- the two steps of each task ------------------------------------------------------------
    for key in ORDER:
        for step in (1, 2):
            log = run_step(harness, scratch, machine, key, step, state)
            results["steps"]["%s%d" % (key, step)] = log
            state["evidence"][key] = log["evidence"] or state["evidence"].get(key, "")
            print("%s step %d (%s): evidence %s, tokens %s" % (key, step, log["tool"], log["evidence"], log["call"]["tokens"]))
            if step == 1:
                # The same commands probed as the second tool, before it runs.
                results["permissions"]["%s_between" % key] = probe_permissions(harness, machine, TASKS[key], scratch, "codex")
    results["permissions"]["A_after"] = probe_permissions(harness, machine, TASKS["A"], scratch, "codex")
    results["permissions"]["B_after"] = probe_permissions(harness, machine, TASKS["B"], scratch, "codex")

    # --- one delivery, charged once: mark the delivery effective and reconcile ------------------
    results["ledger"] = {}
    for key in ORDER:
        task = TASKS[key]
        env = {"HARNESS_HOME": str(machine), "HARNESS_ENGINEER": task["engineer"], "HARNESS_SESSION": ""}
        harness.check(["economics", "round", "--id", task["round"], "--effective", task["delivery"]], env=env)
        # A retry of the same settle event and a repeated reserve of the same call are refused.
        first_call = "%s-c1" % task["name"]
        code, out, err = harness.run(["economics", "reserve", "--round", task["round"], "--call", first_call,
                                      "--run", task["run"], "--model", CODEX_MODEL, "--session", task["session"],
                                      "--tokens", "30000"], env=env)
        repeated = {"argv": "economics reserve (same call id again)", "exit": code, "out": out.strip(), "err": err.strip()}
        code2, out2, err2 = harness.run(["economics", "settle", "--round", task["round"], "--call", first_call,
                                         "--event-id", "ev-%s-1" % task["name"], "--attempt", "1", "--input", "1",
                                         "--output", "1", "--json"], env=env)
        try:
            duplicate_json = json.loads(out2)
        except ValueError:
            duplicate_json = {}
        duplicate = {"argv": "economics settle (same event id again)", "exit": code2, "out": out2.strip(),
                     "json": duplicate_json, "err": err2.strip()}
        code3, out3, err3 = harness.run(["economics", "reconcile", "--round", task["round"], "--json"], env=env)
        results["ledger"][key] = {
            "repeated_reserve": repeated, "duplicate_settle": duplicate,
            "reconcile_exit": code3, "reconcile": json.loads(out3) if out3.strip().startswith("{") else {},
        }

    # --- what the worker record says now ---------------------------------------------------------
    results["workers"] = {}
    for key in ORDER:
        task = TASKS[key]
        env = {"HARNESS_HOME": str(machine), "HARNESS_ENGINEER": task["engineer"], "HARNESS_SESSION": ""}
        out, _ = harness.check(["worker", "show", "--json"], env=env, cwd=scratch / "work" / task["name"])
        results["workers"][key] = json.loads(out)
        out, _ = harness.check(["worker", "check"], env=env, cwd=scratch / "work" / task["name"])
        results["workers"][key]["check_out"] = out.strip()
        out, _ = harness.check(["handoff", "--check", "--task", state["tasks"][key]["id"]], env=env, cwd=scratch / "work" / task["name"])
        results["workers"][key]["handoff_check"] = out.strip()
    # The second step read the handoff written by the first: the handoff log lines are kept.
    results["handoffs"] = {}
    for key in ORDER:
        task = TASKS[key]
        home = machine / "engineers" / task["engineer"]
        results["handoffs"][key] = (home / "tasks" / state["tasks"][key]["id"] / "HANDOFF.md").read_text(encoding="utf-8")

    # --- cross-organization refusal, old-data migration -----------------------------------------
    results["cross_org"] = cross_org_demo(harness, machine, scratch, state)
    results["migration"] = migration_demo(harness, scratch, bin_dir)
    results["ended"] = utc_now()
    replacements = replacements_for(scratch, bin_path)
    for path in RESULTS.glob("*"):
        if path.name in ("run.json",) or path.suffix in (".json", ".jsonl"):
            if path.name.startswith(("rd-step", "desk-step")):
                scrub_transcript(path, replacements)
    results = scrub(results, replacements)
    (RESULTS / "run.json").write_text(json.dumps(results, indent=2) + "\n", encoding="utf-8")
    if not args.keep:
        shutil.rmtree(scratch, ignore_errors=True)
    print("wrote", RESULTS / "run.json")


def offline():
    path = RESULTS / "run.json"
    if not path.is_file():
        raise SystemExit("no results/run.json to replay — run live first")
    data = json.loads(path.read_text(encoding="utf-8"))
    print("replayed", path, "— tasks:", ", ".join("%s=%s" % (k, v["id"]) for k, v in data["tasks"].items()))
    for key in ORDER:
        worker = data["workers"][key]["worker"]
        print("  %s: worker %s org %s owner %s executions %d deliverables %d" % (
            key, worker["id"], worker["org"], worker["owner"], len(worker["executions"]), len(worker["deliverables"])))


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--bin", default="", help="path to the harness binary (default: harness on PATH)")
    parser.add_argument("--offline", action="store_true", help="replay results/run.json without calling any model")
    parser.add_argument("--keep", action="store_true", help="keep the scratch directory")
    parser.add_argument("--scrub", default="", help="scrub machine paths in results/run.json using this scratch dir")
    parser.add_argument("--bin-path", default="", help="with --scrub: the binary path to replace")
    args = parser.parse_args()
    if args.scrub:
        replacements = replacements_for(Path(args.scrub), args.bin_path)
        for path in RESULTS.glob("*"):
            if path.name.startswith(("rd-step", "desk-step")):
                scrub_transcript(path, replacements)
        data = json.loads((RESULTS / "run.json").read_text(encoding="utf-8"))
        data = scrub(data, replacements)
        (RESULTS / "run.json").write_text(json.dumps(data, indent=2) + "\n", encoding="utf-8")
        print("scrubbed", RESULTS / "run.json")
    elif args.offline:
        offline()
    else:
        live(args)


if __name__ == "__main__":
    main()

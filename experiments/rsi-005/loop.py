#!/usr/bin/env python3
"""RSI-005: a script-driven research-round loop with resume, idempotency and stop conditions.

One invocation runs one round against the real local `harness` binary:

    plan -> select -> candidate -> compare -> reverify -> decide -> next

Every step has an idempotency key stored in `<state-dir>/<round-id>.json`; completed steps are
never re-executed, economics calls use deterministic call/event ids (the ledger dedupes them), and
candidate submissions are recorded once in `<state-dir>/submissions.jsonl`. An interrupted round
resumes at the first unfinished step; a duplicate trigger of a finished round is a no-op.

Stop conditions:
  * over budget       - `harness economics reserve` refuses with `over_budget`;
  * no candidate      - `rsi check` refuses the candidate, or `rsi reverify` rejects it;
  * human pause       - a `PAUSE` stop file in the state dir, or a round ask answered "pause".

The loop never merges and never writes the base branch. An accepted candidate is handed to the
owner with `harness rsi pr` (reviewable draft) and `harness rsi adopt` (owner-decision ask).

Offline fixtures: no model is called. Candidate proposal token usage is fixture-declared;
`harness rsi compare` uses `scripts/fake_agent.sh` (deterministic, simulated usage in its
stream-json envelope); `harness rsi reverify` is the real deterministic shell grader (0 model
tokens). The economics ledger, caps, dedupe, task, journal, ask and git worktree operations are real.
"""
import argparse
import hashlib
import importlib.util
import json
import os
import re
import shutil
import subprocess
import sys
import time
from datetime import datetime, timezone
from pathlib import Path

import fcntl

HERE = Path(__file__).resolve().parent
DEFAULT_REPO = HERE.parent.parent
STATE_SCHEMA = "harness.rsi005.state/v1"
REJECTION_SCHEMA = "harness.rsi005.rejection/v1"
STEPS = ["plan", "select", "candidate", "compare", "reverify", "decide", "next"]
TERMINAL = {"awaiting_owner", "stopped_no_qualified_candidate", "stopped_budget", "error", "pilot_stopped"}
STOP_TEXT = {
    "stopped_budget": "round stopped: economics budget would be exceeded",
    "stopped_human_pause": "round stopped: human pause",
    "stopped_no_qualified_candidate": "round stopped: no qualified candidate",
    "waiting_manual_candidate": "round waiting: manual candidate not prepared",
}


_FIXED_NOW = ""


def set_fixed_now(value):
    """Pin the loop's own clock for a fixed-clock run (RSI-015 `--now`)."""
    global _FIXED_NOW
    _FIXED_NOW = value or ""


def now_iso():
    if _FIXED_NOW:
        return _FIXED_NOW
    return datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def read_json(path, default=None):
    try:
        return json.loads(Path(path).read_text())
    except (OSError, ValueError):
        return default


def write_json(path, value):
    path = Path(path)
    path.parent.mkdir(parents=True, exist_ok=True)
    tmp = path.with_name(f"{path.name}.tmp-{os.getpid()}")
    tmp.write_text(json.dumps(value, indent=2, ensure_ascii=False) + "\n")
    os.replace(tmp, path)


def append_jsonl(path, value):
    path = Path(path)
    path.parent.mkdir(parents=True, exist_ok=True)
    with path.open("a") as handle:
        handle.write(json.dumps(value, ensure_ascii=False) + "\n")


def parse_json(text):
    try:
        return json.loads(text)
    except (TypeError, ValueError):
        return None


class LoopError(Exception):
    pass


class SimulatedCrash(Exception):
    def __init__(self, point):
        super().__init__(point)
        self.point = point


class StopRound(Exception):
    def __init__(self, status, reason, detail="", need="", recommend="", extra=None):
        super().__init__(reason)
        self.status = status
        self.reason = reason
        self.detail = detail
        self.need = need
        self.recommend = recommend
        self.extra = extra or {}


class ScheduleEnd(Exception):
    """RSI-015: the timing policy ended this scheduling without starting a candidate.

    A deferred candidate (or a missing mapping, an exhausted budget, no candidate) is not a
    failure: the scheduling ends normally, nothing is reserved, the task stays open, and the
    next trigger re-evaluates at the current clock.
    """

    def __init__(self, outcome, reason, detail="", extra=None):
        super().__init__(reason)
        self.outcome = outcome
        self.reason = reason
        self.detail = detail
        self.extra = extra or {}

    @property
    def status(self):
        return f"scheduled_{self.outcome}"


def find_cargo():
    found = shutil.which("cargo")
    if found:
        return found
    candidates = sorted(Path.home().glob(".rustup/toolchains/*/bin/cargo"))
    candidates += [Path.home() / ".cargo" / "bin" / "cargo"]
    for candidate in candidates:
        if candidate.is_file():
            return str(candidate)
    raise LoopError("cargo not found on PATH or under ~/.rustup/toolchains/*/bin/cargo")


def run(argv, cwd=None, env=None, timeout=None, input_bytes=None):
    started = time.monotonic()
    try:
        proc = subprocess.run(
            [str(a) for a in argv],
            cwd=str(cwd) if cwd else None,
            env=env,
            input=input_bytes,
            capture_output=True,
            timeout=timeout,
        )
    except subprocess.TimeoutExpired as error:
        return {
            "code": 124,
            "stdout": (error.stdout or b"").decode("utf-8", "replace") if isinstance(error.stdout, bytes) else (error.stdout or ""),
            "stderr": f"timeout after {timeout}s",
            "seconds": round(time.monotonic() - started, 3),
        }
    return {
        "code": proc.returncode,
        "stdout": proc.stdout.decode("utf-8", "replace"),
        "stderr": proc.stderr.decode("utf-8", "replace"),
        "seconds": round(time.monotonic() - started, 3),
    }


class Context:
    def __init__(self, args, config, round_def):
        self.args = args
        self.config = config
        self.round_def = round_def
        raw_home = args.harness_home or os.environ.get("HARNESS_HOME", "")
        if not raw_home:
            raise LoopError("HARNESS_HOME must be set to a scratch directory (never the real ~/.harness)")
        self.harness_home = Path(raw_home).expanduser().resolve()
        real_home = (Path.home() / ".harness").resolve()
        if self.harness_home == real_home:
            raise LoopError("refusing to run RSI-005 against the real ~/.harness; use a scratch HARNESS_HOME")
        self.state_dir = Path(args.state_dir or (self.harness_home / "rsi-005-state")).expanduser().resolve()
        # Keep the caller's path spelling for the scratch tree (os.path.abspath, not realpath):
        # on macOS /tmp is a symlink to /private/tmp, and the artifacts should name the path the
        # caller passed so the demo sanitizer can map it to <scratch>.
        raw_scratch = args.scratch or str(self.harness_home.parent / "rsi-005-scratch")
        self.scratch = Path(os.path.abspath(os.path.expanduser(raw_scratch)))
        self.repo = Path(args.repo or DEFAULT_REPO).expanduser().resolve()
        self.harness = Path(args.harness or (self.repo / "target/debug/harness")).expanduser().resolve()
        if not self.harness.is_file():
            raise LoopError(f"harness binary not found at {self.harness}; build it with cargo build --locked --bin harness")
        self.home = Path(os.path.abspath(os.path.expanduser(args.home or str(self.scratch / "home"))))
        self.target_dir = Path(
            args.target_dir or os.environ.get("RSI005_TARGET_DIR") or (self.scratch / "target")
        ).expanduser().resolve()
        self.cargo = find_cargo()
        self.state_dir.mkdir(parents=True, exist_ok=True)
        self.scratch.mkdir(parents=True, exist_ok=True)
        self.home.mkdir(parents=True, exist_ok=True)
        self.target_dir.mkdir(parents=True, exist_ok=True)
        self.scratch_repo = self.scratch / "repo"
        self.artifacts = self.state_dir / "artifacts" / round_def["id"]
        self.artifacts.mkdir(parents=True, exist_ok=True)
        self.env = os.environ.copy()
        cargo_dir = str(Path(self.cargo).parent)
        self.env["PATH"] = cargo_dir + os.pathsep + self.env.get("PATH", "/usr/bin:/bin")
        self.env["CARGO"] = self.cargo
        self.env["HARNESS_HOME"] = str(self.harness_home)
        self.env["HOME"] = str(self.home)
        self.env["HARNESS_SESSION"] = "rsi-005-loop"
        self.env.pop("HARNESS_NOW", None)
        self.crash_after = args.crash_after or ""
        self.crash_after_reserve = bool(args.crash_after_reserve)
        # RSI-015 (#90): the switchable timing policy. OFF by default; with it OFF none of the
        # attributes below are read and the original #22 path runs unchanged.
        flag = getattr(args, "timing_policy", None)
        self.timing_policy = (flag or round_def.get("timing_policy") or "off").lower()
        if self.timing_policy not in ("off", "on"):
            raise LoopError(f"unknown --timing-policy {self.timing_policy!r}; expected off or on")
        self.timing_file = getattr(args, "timing", "") or round_def.get("timing", "") or ""
        self.timing_map = getattr(args, "timing_map", "") or round_def.get("timing_map", "") or ""
        self.fixed_now = getattr(args, "now", "") or ""
        self.events_file = getattr(args, "events", "") or ""
        self.deferral_state_path = Path(
            getattr(args, "deferral_state", "") or (self.state_dir / "deferrals.json")
        ).expanduser().resolve()
        self.started_path = Path(
            getattr(args, "started", "") or (self.state_dir / "started.json")
        ).expanduser().resolve()
        self.model = self.config.get("ledger_model", "sonnet")
        if self.fixed_now:
            # A fixed-clock run made by `--now` (RSI-015): the harness ledger/task timestamps and
            # the loop's own event timestamps follow it.
            self.env["HARNESS_NOW"] = self.fixed_now
            set_fixed_now(self.fixed_now)
        self._policy = None
        self.pilot = None
        self.state_path = self.state_dir / f"{round_def['id']}.json"
        self.state = self.load_state()
        self.restore_selection()

    @property
    def policy_on(self):
        return self.timing_policy == "on"

    def policy(self):
        """The RSI-015 timing policy module, loaded on first use (only when the policy is ON)."""
        if self._policy is None:
            path = HERE.parent / "rsi-015" / "policy.py"
            if not path.is_file():
                raise LoopError(f"timing policy module not found at {path}")
            spec = importlib.util.spec_from_file_location("rsi015_policy", str(path))
            module = importlib.util.module_from_spec(spec)
            spec.loader.exec_module(module)
            self._policy = module
        return self._policy

    def policy_now(self):
        return self.fixed_now or now_iso()

    def restore_selection(self):
        """Re-apply a persisted selection so a resume uses the selected candidate, not rank 1."""
        selected = self.state.get("selected_candidate")
        if self.policy_on and isinstance(selected, dict) and isinstance(selected.get("plan"), dict):
            plan = dict(selected["plan"])
            plan.setdefault("id", selected.get("candidate_id"))
            merged = dict(self.round_def.get("candidate") or {})
            merged.update(plan)
            self.round_def["candidate"] = merged
            if selected.get("pilot"):
                self.pilot = selected["pilot"]

    def econ_round_id(self):
        return self.round_def.get("economics_round_id") or f"econ-{self.round_def['id']}"

    def load_state(self):
        existing = read_json(self.state_path)
        if existing:
            if existing.get("schema") != STATE_SCHEMA:
                raise LoopError(f"{self.state_path} has unexpected schema {existing.get('schema')!r}")
            return existing
        return {
            "schema": STATE_SCHEMA,
            "round_id": self.round_def["id"],
            "round_number": self.round_def.get("number"),
            "title": self.round_def.get("title", ""),
            "parent_experiment": self.round_def["parent_experiment"],
            "hypothesis": self.round_def["hypothesis"],
            "candidate_id": self.round_def["candidate"]["id"],
            "status": "pending",
            "resume_from": STEPS[0],
            "created_at": now_iso(),
            "updated_at": now_iso(),
            "steps": {},
            "order": STEPS,
            "budget": {"economics_round": self.econ_round_id()},
            "result": {},
            "interruptions": [],
            "pauses": [],
            "human_cost": {},
            "improvement": None,
            "next_hypothesis": None,
            "next_round": None,
        }

    def save(self):
        self.state["updated_at"] = now_iso()
        write_json(self.state_path, self.state)

    def trigger(self, event, **fields):
        entry = {"at": now_iso(), "round_id": self.round_def["id"], "event": event}
        entry.update(fields)
        append_jsonl(self.state_dir / "triggers.jsonl", entry)

    def harness_call(self, args, cwd=None, timeout=1800):
        argv = [str(self.harness)]
        if cwd is not None:
            argv += ["-C", str(cwd)]
        argv += [str(a) for a in args]
        return run(argv, cwd=str(cwd) if cwd else None, env=self.env, timeout=timeout)

    def step_key(self, step):
        cand = self.round_def["candidate"]["id"]
        if step == "candidate":
            return f"{self.round_def['id']}:candidate:{cand}"
        if step == "reverify":
            return f"{self.round_def['id']}:reverify:{cand}"
        return f"{self.round_def['id']}:{step}"

    def mark_step(self, step, result, status="done", idempotency_key=None, extra=None):
        entry = self.state["steps"].get(step, {})
        entry.update(
            {
                "status": status,
                "idempotency_key": idempotency_key or self.step_key(step),
                "result": result,
                "updated_at": now_iso(),
            }
        )
        if status == "done":
            entry["done_at"] = now_iso()
        if extra:
            entry.update(extra)
        self.state["steps"][step] = entry
        self.save()


# --- small helpers around the harness CLI -------------------------------------------------------


def ensure_setup(ctx):
    engineers = ctx.harness_home / "engineers"
    if any(engineers.glob("*/engineer.toml")):
        return
    res = run(
        [str(ctx.harness), "setup", "--name", "RSI-005 Engineer", "--role", "rsi researcher", "--id", "rsi-005"],
        cwd=str(ctx.scratch),
        env=ctx.env,
    )
    if res["code"] != 0:
        raise LoopError(f"harness setup failed: {res['stderr'].strip() or res['stdout'].strip()}")


def ensure_scratch_repo(ctx):
    base = ctx.config["base_sha"]
    repo = ctx.scratch_repo
    if not (repo / ".git").exists():
        if repo.exists():
            shutil.rmtree(repo)
        repo.mkdir(parents=True)
        for argv in (
            ["git", "init", "-q", "-b", "main", str(repo)],
            ["git", "-C", str(repo), "fetch", "-q", str(ctx.repo), base],
            ["git", "-C", str(repo), "checkout", "-q", "-B", "main", "FETCH_HEAD"],
        ):
            res = run(argv, env=ctx.env)
            if res["code"] != 0:
                raise LoopError(f"cannot prepare scratch repo: {res['stderr'].strip()}")
    else:
        res = run(["git", "-C", str(repo), "rev-parse", "--verify", f"{base}^{{commit}}"], env=ctx.env)
        if res["code"] != 0:
            res = run(["git", "-C", str(repo), "fetch", "-q", str(ctx.repo), base], env=ctx.env)
            if res["code"] == 0:
                run(["git", "-C", str(repo), "checkout", "-q", "-B", "main", base], env=ctx.env)
        if res["code"] != 0:
            raise LoopError(f"scratch repo {repo} does not know base commit {base}")
        head = run(["git", "-C", str(repo), "rev-parse", "HEAD"], env=ctx.env)["stdout"].strip()
        if head != base:
            # The base branch of the scratch repository must stay at the frozen base commit.
            run(["git", "-C", str(repo), "checkout", "-q", "-B", "main", base], env=ctx.env)


def find_task_by_title(ctx, title):
    res = ctx.harness_call(["task", "list", "--all", "--json"], cwd=ctx.scratch_repo)
    tasks = parse_json(res["stdout"])
    if not isinstance(tasks, list):
        return None
    for task in tasks:
        if task.get("title") == title:
            return task
    return None


def task_show(ctx, task_id):
    res = ctx.harness_call(["task", "show", task_id, "--json"], cwd=ctx.scratch_repo)
    value = parse_json(res["stdout"])
    return value if isinstance(value, dict) else None


def read_asks(ctx, task_id):
    if not task_id:
        return []
    for engineer in (ctx.harness_home / "engineers").glob("*"):
        path = engineer / "tasks" / task_id / "asks.json"
        if path.is_file():
            value = read_json(path, {})
            return value.get("asks", []) if isinstance(value, dict) else []
    return []


def block_task(ctx, reason, need, recommend):
    task_id = ctx.state.get("task_id")
    if not task_id:
        return
    info = task_show(ctx, task_id)
    if not info or info.get("state") != "active":
        return
    res = ctx.harness_call(
        [
            "task",
            "block",
            "--reason",
            reason,
            "--need",
            need,
            "--recommend",
            recommend,
            "-t",
            task_id,
        ],
        cwd=ctx.scratch_repo,
    )
    ctx.state.setdefault("task_events", []).append(
        {"at": now_iso(), "action": "block", "code": res["code"], "out": (res["stdout"] + res["stderr"]).strip()}
    )


def unblock_task(ctx, note):
    task_id = ctx.state.get("task_id")
    if not task_id:
        return
    info = task_show(ctx, task_id)
    if not info or info.get("state") != "blocked":
        return
    res = ctx.harness_call(["task", "unblock", "--note", note, "-t", task_id], cwd=ctx.scratch_repo)
    ctx.state.setdefault("task_events", []).append(
        {"at": now_iso(), "action": "unblock", "code": res["code"], "out": (res["stdout"] + res["stderr"]).strip()}
    )


def detect_pause(ctx):
    """A human pause is a stop file in the state dir or an answered ask that says pause."""
    for name in ["PAUSE", f"PAUSE-{ctx.round_def['id']}"]:
        path = ctx.state_dir / name
        if path.exists():
            try:
                reason = path.read_text().strip()
            except OSError:
                reason = ""
            return {
                "paused": True,
                "source": "stop_file",
                "path": str(path),
                "reason": reason or f"{name} stop file present",
            }
    task_id = ctx.state.get("task_id")
    if task_id:
        # The newest answered ask that speaks of pause/resume decides, so a later "resume"
        # answer clears an earlier pause; an unrelated answered ask (e.g. an adopt review) neither
        # pauses nor clears.
        ordered = sorted(
            (ask for ask in read_asks(ctx, task_id) if ask.get("status") == "answered"),
            key=lambda ask: str((ask.get("answer") or {}).get("at") or ""),
        )
        paused = None
        for ask in ordered:
            answer = ask.get("answer") or {}
            what = str(answer.get("what") or "")
            if re.search(r"\bpause\b", what.lower()):
                paused = {
                    "paused": True,
                    "source": "harness_ask",
                    "ask_id": ask.get("id"),
                    "answer": what,
                    "at": answer.get("at"),
                    "reason": f"ask {ask.get('id')} answered: {what}",
                }
            elif re.search(r"\b(resume|continue)\b", what.lower()):
                paused = None
        if paused:
            return paused
    return {"paused": False}


def ledger_reconcile(ctx):
    res = ctx.harness_call(["economics", "reconcile", "--round", ctx.econ_round_id(), "--json"], cwd=ctx.scratch_repo)
    value = parse_json(res["stdout"])
    return value if isinstance(value, dict) else {"error": res["stderr"].strip() or res["stdout"].strip()}


def budget_snapshot(ctx):
    reconcile = ledger_reconcile(ctx)
    sessions = reconcile.get("sessions") if isinstance(reconcile.get("sessions"), list) else []
    rsi = next((s for s in sessions if s.get("session") == "rsi"), {})
    cap = ctx.state.get("budget", {})
    return {
        "economics_round": ctx.econ_round_id(),
        "token_cap": reconcile.get("token_cap"),
        "cost_ceiling_micro": reconcile.get("cost_ceiling_micro"),
        "rsi_share_tokens": rsi.get("token_cap"),
        "rsi_share_cost_micro": rsi.get("cost_ceiling_micro"),
        "committed_tokens": reconcile.get("committed_tokens", 0),
        "committed_cost_micro": reconcile.get("committed_cost_micro", 0),
        "held_tokens": reconcile.get("held_tokens", 0),
        "held_cost_micro": reconcile.get("held_cost_micro", 0),
        "settled_calls": reconcile.get("settled_calls", 0),
        "reserved_calls": reconcile.get("reserved_calls", 0),
        "effective_deliveries": reconcile.get("effective_deliveries", 0),
        "cost_per_effective_micro": reconcile.get("cost_per_effective_micro"),
        "over_budget": reconcile.get("over_budget", False),
        "dedupe": reconcile.get("dedupe"),
        "caps": cap.get("caps"),
        "calls": [
            {
                "call_id": call.get("call_id"),
                "status": call.get("status"),
                "tokens": ((call.get("usage") or {}).get("input", 0) or 0) + ((call.get("usage") or {}).get("output", 0) or 0),
                "cost_micro": call.get("cost_micro"),
            }
            for call in (reconcile.get("calls") or [])
        ],
    }


def reserve_call(ctx, step, call_id, candidate_id, tokens, cost_micro=None):
    args = [
        "economics",
        "reserve",
        "--round",
        ctx.econ_round_id(),
        "--session",
        "rsi",
        "--call",
        call_id,
        "--run",
        ctx.round_def["id"],
        "--candidate",
        candidate_id,
        "--model",
        ctx.config.get("ledger_model", "sonnet"),
        "--tokens",
        str(tokens),
        "--json",
    ]
    if cost_micro is not None:
        # RSI-015 pilot: bound the reservation's cost estimate by the pilot's absolute cap too.
        args[-1:-1] = ["--cost", f"{int(cost_micro) / 1_000_000:.6f}"]
    res = ctx.harness_call(args, cwd=ctx.scratch_repo)
    data = parse_json(res["stdout"]) or {}
    if res["code"] == 0 and data.get("ok"):
        return {"status": "reserved", "call_id": call_id, "reservation": data.get("reservation")}
    reason = data.get("reason") or ""
    detail = data.get("detail") or res["stderr"].strip()
    if reason in ("already_reserved", "already_settled"):
        return {"status": reason, "call_id": call_id, "detail": detail}
    if reason == "over_budget":
        raise StopRound(
            "stopped_budget",
            "economics cap would be exceeded",
            detail=detail,
            need="raise the round budget (a new economics round) or start a new round",
            recommend="start a new round with a larger absolute budget",
            extra={"reconcile": ledger_reconcile(ctx), "requested_tokens": tokens, "step": step},
        )
    if reason == "replay_only" and ctx.policy_on:
        # RSI-015: no absolute caps declared -> offline replay only, never dispatch a paid call.
        raise ScheduleEnd("offline_only", "economics round is replay-only", detail=detail)
    raise LoopError(f"economics reserve failed ({res['code']}): {detail or res['stdout'].strip()}")


def settle_call(ctx, call_id, usage, event_id):
    args = [
        "economics",
        "settle",
        "--round",
        ctx.econ_round_id(),
        "--session",
        "rsi",
        "--call",
        call_id,
        "--input",
        str(int(usage.get("input", 0))),
        "--output",
        str(int(usage.get("output", 0))),
        "--cache-read",
        str(int(usage.get("cache_read", 0))),
        "--cache-write",
        str(int(usage.get("cache_write", 0))),
        "--event-id",
        event_id,
        "--json",
    ]
    res = ctx.harness_call(args, cwd=ctx.scratch_repo)
    data = parse_json(res["stdout"]) or {}
    if res["code"] == 0 and data.get("ok"):
        settlement = data.get("settlement") or {}
        return {
            "reason": data.get("reason", ""),
            "cost_micro": settlement.get("cost_micro"),
            "cost_kind": settlement.get("cost_kind"),
            "usage": settlement.get("usage"),
            "event_id": settlement.get("event_id"),
            "call": data.get("call"),
        }
    raise LoopError(f"economics settle failed ({res['code']}): {data.get('detail') or res['stderr'].strip()}")


def release_call(ctx, call_id, reason):
    res = ctx.harness_call(
        [
            "economics",
            "release",
            "--round",
            ctx.econ_round_id(),
            "--target",
            call_id,
            "--reason",
            reason,
            "--json",
        ],
        cwd=ctx.scratch_repo,
    )
    return {"code": res["code"], "out": parse_json(res["stdout"]) or (res["stdout"] + res["stderr"]).strip()}


def build_arm_binary(ctx, sha, cache_key, label):
    binary = ctx.scratch / "arms" / cache_key / "harness"
    if binary.is_file():
        return {"reused": True, "binary": str(binary), "seconds": 0.0, "step": label}
    if os.environ.get("RSI005_STUB_ARMS"):
        # Tests with tests/stub_harness.py: no real arm binaries are built; the stub compare
        # answers from its own behaviour table, so the arm binary is only a placeholder.
        binary.parent.mkdir(parents=True, exist_ok=True)
        binary.write_text(f"#!/bin/sh\necho 'stub arm {label} at {sha[:12]}'\n")
        binary.chmod(0o755)
        return {"reused": False, "binary": str(binary), "seconds": 0.0, "step": label, "stub": True}
    tree = ctx.scratch / "arms" / f"{cache_key}-tree"
    shutil.rmtree(tree, ignore_errors=True)
    tree.mkdir(parents=True)
    archive = subprocess.run(
        ["git", "-C", str(ctx.scratch_repo), "archive", "--format=tar", sha],
        capture_output=True,
    )
    if archive.returncode != 0:
        raise LoopError(f"git archive {sha} failed: {archive.stderr.decode('utf-8', 'replace').strip()}")
    unpack = subprocess.run(["tar", "-x", "-C", str(tree)], input=archive.stdout, capture_output=True)
    if unpack.returncode != 0:
        raise LoopError(f"tar -x failed: {unpack.stderr.decode('utf-8', 'replace').strip()}")
    subprocess.run(["find", str(tree), "-exec", "touch", "{}", "+"], capture_output=True)
    env = ctx.env.copy()
    env["CARGO_TARGET_DIR"] = str(ctx.target_dir)
    res = run([ctx.cargo, "build", "--locked", "--bin", "harness"], cwd=tree / "rust", env=env, timeout=1800)
    if res["code"] != 0:
        raise LoopError(f"cargo build failed for {label}: {(res['stderr'] or res['stdout']).strip()[-400:]}")
    built = ctx.target_dir / "debug" / "harness"
    binary.parent.mkdir(parents=True, exist_ok=True)
    shutil.copy2(built, binary)
    binary.chmod(0o755)
    # Keep the tree for inspection only until the round ends; it is scratch, not a repository branch.
    return {"reused": False, "binary": str(binary), "seconds": res["seconds"], "step": label}


def submission_key(ctx, candidate_id):
    return f"{ctx.round_def['id']}:candidate:{candidate_id}"


def read_submissions(ctx):
    path = ctx.state_dir / "submissions.jsonl"
    if not path.is_file():
        return []
    out = []
    for line in path.read_text().splitlines():
        value = parse_json(line)
        if isinstance(value, dict):
            out.append(value)
    return out


# --- steps ---------------------------------------------------------------------------------------


def step_plan(ctx):
    ensure_setup(ctx)
    ensure_scratch_repo(ctx)
    round_id = ctx.round_def["id"]
    title = f"RSI-005 {round_id}: {ctx.round_def.get('title', 'research round')}"
    task = find_task_by_title(ctx, title)
    if task:
        task_id = task.get("id")
    else:
        res = ctx.harness_call(
            [
                "task",
                "new",
                title,
                "--goal",
                ctx.round_def["hypothesis"],
                "--due",
                "2h",
                "--dod",
                "round record written",
            ],
            cwd=ctx.scratch_repo,
        )
        if res["code"] != 0:
            raise LoopError(f"task new failed: {(res['stderr'] or res['stdout']).strip()}")
        task = find_task_by_title(ctx, title)
        if not task:
            raise LoopError("task new succeeded but the task could not be found by title")
        task_id = task["id"]
    ctx.state["task_id"] = task_id
    ctx.state["task_title"] = title
    ctx.save()

    econ_id = ctx.econ_round_id()
    shown = ctx.harness_call(["economics", "round", "--id", econ_id, "--json"], cwd=ctx.scratch_repo)
    created = False
    if shown["code"] != 0:
        caps = ctx.round_def["budget"]
        if ctx.policy_on and (caps.get("tokens") in (None, "", 0) or caps.get("cost_usd") in (None, "", 0)):
            # RSI-015: no absolute token and cost caps -> a replay-only round; the policy then
            # ends scheduling offline and never dispatches a paid task.
            res = ctx.harness_call(
                ["economics", "round", "--id", econ_id, "--uncapped", "--json"], cwd=ctx.scratch_repo
            )
        else:
            res = ctx.harness_call(
                [
                    "economics",
                    "round",
                    "--id",
                    econ_id,
                    "--tokens",
                    str(caps["tokens"]),
                    "--cost",
                    str(caps["cost_usd"]),
                    "--json",
                ],
                cwd=ctx.scratch_repo,
            )
        if res["code"] != 0:
            raise LoopError(f"economics round failed: {(res['stderr'] or res['stdout']).strip()}")
        shown = ctx.harness_call(["economics", "round", "--id", econ_id, "--json"], cwd=ctx.scratch_repo)
        created = True
    budget = parse_json(shown["stdout"]) or {}
    ctx.state["budget"] = {
        "economics_round": econ_id,
        "created": created,
        "capped": budget.get("capped"),
        "caps": {"tokens": budget.get("token_cap"), "cost_usd": (budget.get("cost_ceiling_micro") or 0) / 1_000_000},
        "cost_ceiling_micro": budget.get("cost_ceiling_micro"),
        "split": budget.get("split"),
        "pricing_version": budget.get("pricing_version"),
        "rsi_share_tokens": (budget.get("token_cap") or 0) * (budget.get("split", {}).get("rsi", 0) / 100.0),
        "rsi_share_cost_micro": (budget.get("cost_ceiling_micro") or 0)
        * (budget.get("split", {}).get("rsi", 0) / 100.0),
    }
    return {
        "task_id": task_id,
        "task_title": title,
        "economics_round": econ_id,
        "budget": ctx.state["budget"],
        "economics_round_created": created,
    }


# --- RSI-015 timing policy (issue #90): schedule BEFORE candidate/reserve/paid call ---------------


def load_started(path):
    """Candidates that already started once: {candidate_id: {round_id, status}}. Never redone."""
    value = read_json(path, {})
    if isinstance(value, dict) and isinstance(value.get("started"), dict):
        return value["started"]
    return value if isinstance(value, dict) else {}


def record_started(path, candidate_id, entry):
    doc = read_json(path, {})
    if not (isinstance(doc, dict) and isinstance(doc.get("started"), dict)):
        doc = {"schema": "harness.rsi015.started/v1", "started": {}}
    doc["started"][candidate_id] = entry
    write_json(path, doc)


def load_events(path):
    if not path:
        return []
    doc = read_json(path)
    if isinstance(doc, list):
        return doc
    if isinstance(doc, dict) and isinstance(doc.get("events"), list):
        return doc["events"]
    raise LoopError(f"cannot read timing events file {path}")


def timing_policy_eval(ctx):
    """Evaluate the timing policy at the current clock: real queue + timing, mapping, budget,
    pause, parent suggestion, deferral state and events. Returns the decision record."""
    policy = ctx.policy()
    res = ctx.harness_call(["evolve", "queue", "--json"], cwd=ctx.scratch_repo)
    queue_doc = parse_json(res["stdout"])
    timing_error = ""
    # Which #86 cases the --timing file actually declares: `evolve queue --timing` prints a
    # decision for every queue entry, synthesizing a default for the ones with no case, and the
    # policy must refuse a default nobody decided rather than read it as evidence.
    timing_cases = None
    if not ctx.timing_file:
        timing_error = "no --timing FILE given: there is no #86 timing decision to read"
        queue_doc = queue_doc if isinstance(queue_doc, dict) else {}
    else:
        timing_path = Path(ctx.timing_file)
        timing_path = timing_path if timing_path.is_absolute() else (ctx.repo / timing_path)
        if not timing_path.is_file():
            timing_error = f"timing file not found: {timing_path}"
        else:
            tres = ctx.harness_call(
                ["evolve", "queue", "--timing", str(timing_path.resolve()), "--json"], cwd=ctx.scratch_repo
            )
            parsed = parse_json(tres["stdout"])
            if tres["code"] != 0 or not isinstance(parsed, dict):
                timing_error = "evolve queue --timing failed: " + (
                    tres["stderr"].strip() or tres["stdout"].strip() or f"exit {tres['code']}"
                )[:400]
            else:
                queue_doc = parsed
                timing_cases = policy.explicit_case_ids(timing_path)
                if timing_cases is None:
                    timing_error = f"cannot read the timing cases in {timing_path}"
                queue_doc.setdefault("queue_ranked", [
                    e.get("id") for e in (queue_doc.get("ranked") or [])[:5] if isinstance(e, dict)
                ])
    mapping_doc, gaps = policy.load_mapping(ctx.timing_map)
    reconcile = ledger_reconcile(ctx)
    pause = detect_pause(ctx)
    # Parent round's suggestion: a mismatch is reported, never silently allowed.
    parent_check = {"parent": ctx.round_def.get("parent_experiment", ""), "match": None}
    parent_state = read_json(ctx.state_dir / f"{ctx.round_def.get('parent_experiment', '')}.json")
    if isinstance(parent_state, dict) and parent_state.get("next_hypothesis"):
        suggested = parent_state.get("next_hypothesis")
        parent_check["parent_next_hypothesis"] = suggested
        parent_check["this_hypothesis"] = ctx.round_def.get("hypothesis", "")
        parent_check["match"] = suggested == ctx.round_def.get("hypothesis")
    elif ctx.round_def.get("parent_experiment", "").startswith("rsi-005"):
        parent_check["match"] = False
        parent_check["note"] = "parent round state has no next_hypothesis to compare"
    state_doc = policy.load_deferral_state(str(ctx.deferral_state_path))
    started = load_started(ctx.started_path)
    decision = policy.select(
        queue_doc or {},
        timing_error,
        mapping_doc,
        gaps,
        ctx.round_def,
        reconcile,
        pause,
        parent_check,
        started,
        state_doc,
        load_events(ctx.events_file),
        ctx.policy_now(),
        model=ctx.model,
        timing_cases=timing_cases,
    )
    policy.save_deferral_state(str(ctx.deferral_state_path), state_doc)
    decision["queue_ranked"] = [
        e.get("id") for e in ((queue_doc or {}).get("ranked") or [])[:5] if isinstance(e, dict)
    ] if isinstance(queue_doc, dict) else []
    decision["queue_command_exit"] = res["code"]
    decision["queue_raw"] = {
        "ranked": [
            {"id": e.get("id"), "slot": "ranked", "kind": e.get("kind"), "score": e.get("score"),
             "hypothesis": (e.get("plan") or {}).get("hypothesis")}
            for e in ((queue_doc or {}).get("ranked") or []) if isinstance(e, dict)
        ],
        "exploration": [
            {"id": e.get("id"), "slot": "exploration", "kind": e.get("kind"), "score": e.get("score"),
             "hypothesis": (e.get("plan") or {}).get("hypothesis")}
            for e in ((queue_doc or {}).get("exploration") or []) if isinstance(e, dict)
        ],
        "reopened": [
            {"id": e.get("id"), "slot": "reopened", "kind": e.get("kind"), "score": e.get("score"),
             "hypothesis": (e.get("plan") or {}).get("hypothesis")}
            for e in ((queue_doc or {}).get("reopened") or []) if isinstance(e, dict)
        ],
    }
    timing = (queue_doc or {}).get("timing") if isinstance(queue_doc, dict) else None
    decision["timing"] = {
        "as_of": (timing or {}).get("as_of") if isinstance(timing, dict) else None,
        "decisions": [
            {k: row.get(k) for k in ("id", "version", "decision", "reason", "next", "authorization", "signal")}
            for row in ((timing or {}).get("decisions") or []) if isinstance(row, dict)
        ] if isinstance(timing, dict) else [],
        "error": timing_error,
    }
    return decision


def step_select(ctx):
    return step_select_original(ctx)


def step_select_original(ctx):
    res = ctx.harness_call(["evolve", "queue", "--json"], cwd=ctx.scratch_repo)
    queue = parse_json(res["stdout"])
    ranked = []
    if isinstance(queue, dict) and isinstance(queue.get("ranked"), list):
        ranked = [entry.get("id") for entry in queue["ranked"][:5]]
    selected_from = ctx.round_def.get("selected_from", "experiment plan")
    hypothesis_from_parent = None
    parent = ctx.round_def.get("parent_experiment", "")
    parent_state = read_json(ctx.state_dir / f"{parent}.json")
    if isinstance(parent_state, dict):
        parent_next = parent_state.get("next_hypothesis")
        if parent_next:
            hypothesis_from_parent = parent_next == ctx.round_def["hypothesis"]
            selected_from = f"{parent} next_hypothesis ({'matched' if hypothesis_from_parent else 'mismatch'})"
    return {
        "selected_from": selected_from,
        "hypothesis": ctx.round_def["hypothesis"],
        "candidate_id": ctx.round_def["candidate"]["id"],
        "parent_experiment": parent,
        "parent_next_hypothesis_match": hypothesis_from_parent,
        "queue_command_exit": res["code"],
        "queue_ranked": ranked,
        "queue_note": "the scratch home holds no historical signals, so the round's hypothesis comes from the parent next_hypothesis; the real queue command is still recorded",
    }


PILOT_ANSWERS = ("candidate-better", "candidate-worse", "no-difference")


def _record_pilot_step(ctx, step, call_id, reserved_tokens, settle, answer=""):
    """RSI-015: record one pilot call's usage and stop at an answer, a cap or the last attempt.

    `answer` is what the call concluded; empty means it settled nothing. Unknown usage counts as
    the whole reservation: a cap must hold even when the call did not report what it spent.
    """
    progress = ctx.state.setdefault("pilot_progress", {
        "question": ctx.pilot.get("question"),
        "max_tokens": ctx.pilot.get("max_tokens"),
        "max_cost_micro": ctx.pilot.get("max_cost_micro"),
        "max_attempts": ctx.pilot.get("max_attempts", 1),
        "stop_if": ctx.pilot.get("stop_if"),
        "stop_after_step": ctx.pilot.get("stop_after_step", "compare"),
        "steps": [],
    })
    if any(entry.get("call_id") == call_id for entry in progress["steps"]):
        return  # resumed after the record was written
    usage = settle.get("usage")
    max_tokens = int(ctx.pilot.get("max_tokens") or 0)
    max_cost = int(ctx.pilot.get("max_cost_micro") or 0)
    if isinstance(usage, dict):
        # The ledger's own total: cached tokens count.
        tokens = sum(int(usage.get(kind, 0) or 0) for kind in ("input", "output", "cache_read", "cache_write"))
        cost = int(settle.get("cost_micro") or 0)
    else:
        tokens = int(reserved_tokens)
        cost = max_cost - sum(int(s.get("cost_micro") or 0) for s in progress["steps"])
    progress["steps"].append({
        "step": step,
        "call_id": call_id,
        "reserved_tokens": reserved_tokens,
        "usage": usage,
        "usage_known": isinstance(usage, dict),
        "tokens": tokens,
        "cost_micro": cost,
        "answer": answer,
    })
    spent_tokens = sum(int(s.get("tokens") or 0) for s in progress["steps"])
    spent_cost = sum(int(s.get("cost_micro") or 0) for s in progress["steps"])
    progress["spent"] = {"tokens": spent_tokens, "cost_micro": spent_cost}
    progress["cap_reached"] = spent_tokens >= max_tokens or spent_cost >= max_cost
    last_step = step == ctx.pilot.get("stop_after_step", "compare")
    attempts = sum(1 for s in progress["steps"] if s["step"] == step)
    stop_reason, reason = "", ""
    if last_step and answer:
        stop_reason = "question_answered"
    elif progress["cap_reached"]:
        stop_reason = "cap_reached"
        reason = "pilot reached its cap: %d/%d tokens, %d/%d micro-USD" % (spent_tokens, max_tokens, spent_cost, max_cost)
    elif last_step and attempts >= int(ctx.pilot.get("max_attempts", 1)):
        stop_reason = "attempts_exhausted"
        reason = "no conclusive comparison in %d attempt(s)" % attempts
    if stop_reason:
        ctx.state["pilot_stop"] = {
            "candidate_id": ctx.round_def["candidate"]["id"],
            "stopped": True,
            "stop_reason": stop_reason,
            "answer": answer,
            "attempts": attempts,
            "cap": {"max_tokens": max_tokens, "max_cost_micro": max_cost},
            "spent": {"tokens": spent_tokens, "cost_micro": spent_cost},
            "step": step,
            "question": ctx.pilot.get("question"),
            "stop_if": ctx.pilot.get("stop_if"),
            "detail": reason,
        }
        ctx.trigger("pilot_stopped", candidate_id=ctx.state["pilot_stop"]["candidate_id"],
                    stop_reason=stop_reason, spent=ctx.state["pilot_stop"]["spent"],
                    cap=ctx.state["pilot_stop"]["cap"])
    ctx.save()


def _pilot_may_reserve(ctx, step, requested_tokens, call_id):
    """A pilot reserves only inside its remaining absolute caps; returns the cost cap or None.

    A reserve that would exceed a cap is never made: the scheduling ends as `pilot_cap`.

    A pilot whose two caps are both zero is a registered check that spends nothing (issue #365,
    `experiments/rsi-015/policy.py`): no step of the plan runs under it, so the first step it
    reaches stops as `zero_spend_pilot` with nothing reserved and its registered question is
    answered offline. The arithmetic below already refused such a pilot -- no reserve fits inside a
    cap of 0 -- but it filed the refusal as `cap_would_be_exceeded`, which reads as a pilot that
    ran out of room rather than one that never asked for any. Only the name is new here; the
    branch was also unreachable for a zero-cap pilot until #365, because the policy refused to
    select one at all.
    """
    if not (ctx.policy_on and ctx.pilot):
        return None
    progress = ctx.state.get("pilot_progress") or {}
    if any(entry.get("call_id") == call_id for entry in progress.get("steps") or []):
        return None  # resumed: this call is already settled, and it is not taken twice
    spent = progress.get("spent") or {"tokens": 0, "cost_micro": 0}
    max_tokens = int(ctx.pilot.get("max_tokens") or 0)
    max_cost = int(ctx.pilot.get("max_cost_micro") or 0)
    remaining_tokens = max_tokens - int(spent.get("tokens") or 0)
    remaining_cost = max_cost - int(spent.get("cost_micro") or 0)
    stop_reason, reason, detail = "", "", ""
    if max_tokens == 0 and max_cost == 0:
        stop_reason = "zero_spend_pilot"
        reason = "zero-spend pilot reserves nothing"
        detail = ("zero-spend pilot: both caps are 0, so %s reserves nothing and no step of the "
                  "plan runs; answer the registered question offline, and the round starts only "
                  "once that answer and the owner's authorization allow it" % step)
    elif int(requested_tokens) > remaining_tokens or remaining_cost <= 0:
        stop_reason = "cap_would_be_exceeded"
        reason = "pilot cap would be exceeded"
        detail = "%s reserve of %s tokens exceeds the remaining pilot cap %s tokens / %s micro-USD" % (
            step, requested_tokens, remaining_tokens, remaining_cost)
    if stop_reason:
        ctx.state["pilot_stop"] = {
            "candidate_id": ctx.round_def["candidate"]["id"],
            "stopped": True,
            "stop_reason": stop_reason,
            "cap": {"max_tokens": max_tokens, "max_cost_micro": max_cost},
            "spent": spent,
            "step": step,
            "reservation": {"status": "not_reserved", "call_id": call_id, "detail": detail},
            "settlement": {"reason": "not_dispatched"},
        }
        ctx.save()
        ctx.trigger("pilot_stopped", candidate_id=ctx.state["pilot_stop"]["candidate_id"],
                    stop_reason=stop_reason, spent=spent, cap=ctx.state["pilot_stop"]["cap"])
        raise ScheduleEnd("pilot_cap", reason, detail=detail,
                          extra={"pilot_stop": ctx.state["pilot_stop"]})
    return remaining_cost


SCHEDULE_END_TEXT = {
    "pilot_cap": "scheduling ended: pilot cap would be exceeded",
    "deferred_this_round": "scheduling ended: deferred to next review",
    "no_candidate": "scheduling ended: no candidate",
    "no_eligible_candidate": "scheduling ended: no eligible candidate",
    "budget_insufficient": "scheduling ended: budget insufficient",
    "human_pause": "scheduling ended: human pause",
    "authorization_required": "scheduling ended: authorization required",
    "missing_mapping": "scheduling ended: missing candidate mapping",
    "missing_evidence": "scheduling ended: missing key evidence",
    "offline_only": "scheduling ended: offline replay only (no absolute caps)",
    "expired_requires_owner": "scheduling ended: deferred item expired, fallback executor decides",
}


def step_select_policy(ctx):
    """RSI-015 selection: run the timing policy BEFORE building any candidate or reserving."""
    decision = timing_policy_eval(ctx)
    ctx.state["timing_policy"] = "on"
    ctx.state["timing_decision"] = decision
    ctx.state["skipped_candidates"] = decision.get("skipped", [])
    ctx.save()
    if decision.get("outcome") != "selected" or not decision.get("selected"):
        ctx.state["selected_candidate"] = None
        ctx.save()
        raise ScheduleEnd(
            decision.get("outcome", "no_candidate"),
            f"timing policy outcome {decision.get('outcome')}",
            detail=decision.get("detail", ""),
            extra={"timing_decision": decision, "next_review": decision.get("next_review")},
        )
    chosen = decision["selected"]
    plan = dict(chosen.get("plan") or {})
    plan.setdefault("id", chosen["candidate_id"])
    merged = dict(ctx.round_def.get("candidate") or {})
    merged.update(plan)
    ctx.round_def["candidate"] = merged
    ctx.pilot = chosen.get("pilot")
    ctx.state["selected_candidate"] = {
        "candidate_id": chosen["candidate_id"],
        "queue_id": chosen.get("queue_id"),
        "timing_case_id": chosen.get("timing_case_id"),
        "slot": chosen.get("slot"),
        "decision": chosen.get("decision"),
        "reason": chosen.get("reason"),
        "via": chosen.get("via"),
        "pilot": chosen.get("pilot"),
        "plan": plan,
    }
    ctx.state["candidate_id"] = chosen["candidate_id"]
    ctx.save()
    ctx.trigger(
        "timing_selected",
        candidate_id=chosen["candidate_id"],
        queue_id=chosen.get("queue_id"),
        decision=chosen.get("decision"),
        via=chosen.get("via"),
        skipped=[
            {"candidate_id": s.get("candidate_id"), "queue_id": s.get("queue_id"), "reason": s.get("reason")}
            for s in decision.get("skipped", [])
        ],
    )
    selected_from = ctx.round_def.get("selected_from", "experiment plan")
    parent = ctx.round_def.get("parent_experiment", "")
    parent_match = (decision.get("checks", {}).get("parent") or {}).get("match")
    if chosen.get("parent_suggested"):
        parent_match = True
    if parent_match is not None:
        selected_from = f"{parent} next_hypothesis ({'matched' if parent_match else 'mismatch'})"
    return {
        "selected_from": selected_from,
        "hypothesis": ctx.round_def["hypothesis"],
        "candidate_id": chosen["candidate_id"],
        "queue_id": chosen.get("queue_id"),
        "timing_case_id": chosen.get("timing_case_id"),
        "slot": chosen.get("slot"),
        "decision": chosen.get("decision"),
        "timing_reason": chosen.get("reason"),
        "via": chosen.get("via"),
        "pilot": chosen.get("pilot"),
        "parent_experiment": parent,
        "parent_next_hypothesis_match": parent_match,
        "parent_hypothesis_warning": "parent_hypothesis_mismatch" in (decision.get("warnings") or []),
        "queue_command_exit": decision.get("queue_command_exit"),
        "queue_ranked": decision.get("queue_ranked", []),
        "queue_raw": decision.get("queue_raw", {}),
        "timing": decision.get("timing", {}),
        "timing_policy": "on",
        "skipped_candidates": decision.get("skipped", []),
        "evaluated": decision.get("evaluated", []),
        "next_review": decision.get("next_review"),
        "exploration_slot_preserved": decision.get("exploration_slot_preserved"),
        "checks": decision.get("checks", {}),
        "warnings": decision.get("warnings", []),
        "queue_note": "the real evolve queue --timing output drove the selection; the candidate was chosen before any reserve",
    }


def step_candidate(ctx):
    round_id = ctx.round_def["id"]
    cand_def = ctx.round_def["candidate"]
    candidate_id = cand_def["id"]
    key = submission_key(ctx, candidate_id)
    call_id = f"{round_id}:candidate"

    submissions = read_submissions(ctx)
    existing = next((entry for entry in submissions if entry.get("key") == key), None)
    if existing:
        # Idempotency: the submission log already holds this submission key. Re-validate the
        # manifest but do not reserve, settle or append a second submission.
        candidate_dir = Path(existing.get("candidate_dir", ctx.scratch / "candidates" / round_id))
        check = ctx.harness_call(["rsi", "check", str(candidate_dir)], cwd=ctx.scratch_repo)
        return {
            "candidate_id": candidate_id,
            "submission_key": key,
            "duplicate_submission_avoided": True,
            "reservation": {"status": "reused", "call_id": call_id, "detail": "already settled in the submission log; nothing reserved again"},
            "candidate_dir": str(candidate_dir),
            "candidate_sha": existing.get("candidate_sha"),
            "diff_sha256": existing.get("diff_sha256"),
            "check_exit": check["code"],
            "check_output": (check["stdout"] + check["stderr"]).strip(),
            "submission": existing,
            "settlement": {"reason": "reused", "note": "settled once; a repeated trigger does not settle again"},
            "human": {"steps": 0, "seconds": 0.0, "mode": "reused"},
            "idempotent_replay_of_completed_candidate_step": True,
        }

    pilot_cap_micro = _pilot_may_reserve(ctx, "candidate", cand_def["reserve_tokens"], call_id)

    reserve = reserve_call(ctx, "candidate", call_id, candidate_id, cand_def["reserve_tokens"],
                           cost_micro=pilot_cap_micro)
    if ctx.policy_on:
        # RSI-015: the candidate has started (a reservation is held): a later scheduling must
        # never start the same candidate a second time, even if this round is interrupted.
        existing_started = load_started(ctx.started_path)
        if candidate_id not in existing_started:
            record_started(ctx.started_path, candidate_id, {
                "round_id": round_id,
                "status": "started",
                "at": now_iso(),
            })
    ctx.state["steps"]["candidate"] = {
        "status": "reserved",
        "idempotency_key": ctx.step_key("candidate"),
        "reservation": reserve,
        "updated_at": now_iso(),
    }
    ctx.save()
    if ctx.crash_after_reserve:
        raise SimulatedCrash("after-reserve:candidate")

    prep_mode = cand_def.get("prep", "auto")
    candidate_dir = ctx.scratch / "candidates" / round_id
    tree_dir = ctx.scratch / "trees" / round_id
    human = {"steps": 0, "seconds": 0.0, "mode": "automated"}
    script_seconds = 0.0
    check_output = ""
    check_exit = 0
    candidate_sha = ""
    diff_sha256 = ""

    if prep_mode in ("manual", "manual-operator"):
        # `manual-operator` attributes the submission to a human operator who ran the pre-loop
        # commands (RSI-005 round 1 replays the five-step manual workflow, timed by manual_prepare.sh);
        # plain `manual` only waits for an operator to place the manifest and counts 0 human steps.
        manual_mode = "manual" if prep_mode == "manual-operator" else "operator-prepared"
        operator_log = read_json(ctx.state_dir / "operator-log.json")
        if isinstance(operator_log, dict) and operator_log.get("round_id") == round_id:
            steps = operator_log.get("steps", [])
            human = {
                "steps": operator_log.get("human_steps", len(steps)),
                "seconds": operator_log.get("human_seconds", 0.0),
                "mode": manual_mode,
                "log": str(ctx.state_dir / "operator-log.json"),
                "detail": steps,
            }
        else:
            human = {"steps": 0, "seconds": 0.0, "mode": manual_mode, "note": "no operator log for this round"}
        manifest_path = candidate_dir / "manifest.json"
        if not manifest_path.is_file():
            ctx.state["steps"]["candidate"] = {
                "status": "waiting_manual_candidate",
                "idempotency_key": ctx.step_key("candidate"),
                "reservation": reserve,
                "updated_at": now_iso(),
            }
            ctx.state["resume_from"] = "candidate"
            raise StopRound(
                "waiting_manual_candidate",
                "manual candidate is not prepared",
                detail=f"candidate directory {candidate_dir} has no manifest.json",
                need=f"prepare the candidate by hand at {candidate_dir} (see README), then trigger the round again",
                recommend="follow the five manual steps documented for round 1; or switch the round to prep: auto",
            )
        manifest = read_json(manifest_path, {})
        check = ctx.harness_call(["rsi", "check", str(candidate_dir)], cwd=ctx.scratch_repo)
        check_exit = check["code"]
        check_output = (check["stdout"] + check["stderr"]).strip()
        candidate_sha = ((manifest.get("source") or {}).get("candidate_sha")) or ""
        diff_sha256 = ((manifest.get("source") or {}).get("diff_sha256")) or ""
        tree_dir = Path(((manifest.get("source") or {}).get("worktree")) or tree_dir)
    else:
        patch = cand_def["patch"]
        patch_path = Path(patch) if Path(patch).is_absolute() else (ctx.repo / patch)
        args = [
            sys.executable,
            str(HERE / "scripts" / "prepare_candidate.py"),
            "--repo",
            str(ctx.scratch_repo),
            "--base",
            ctx.config["base_sha"],
            "--patch",
            str(patch_path.resolve()),
            "--out",
            str(candidate_dir),
            "--tree",
            str(tree_dir),
            "--candidate-id",
            candidate_id,
            "--hypothesis",
            cand_def["hypothesis"],
            "--target",
            cand_def.get("target", "source:rust/src/brief.rs"),
            "--harness",
            str(ctx.harness),
            "--harness-home",
            str(ctx.harness_home),
        ]
        for allowed in cand_def.get("allowed_paths", []):
            args += ["--allowed-path", allowed]
        started = time.monotonic()
        res = run(args, env=ctx.env)
        script_seconds = round(time.monotonic() - started, 3)
        summary = parse_json(res["stdout"])
        if not isinstance(summary, dict) or "check_exit" not in summary:
            check_exit = res["code"] if res["code"] != 0 else 1
            check_output = (res["stderr"] or res["stdout"]).strip()
        else:
            check_exit = summary.get("check_exit", 0)
            check_output = summary.get("check_output", "")
            candidate_sha = summary.get("candidate_sha", "")
            diff_sha256 = summary.get("diff_sha256", "")
            candidate_dir = Path(summary.get("candidate_dir", candidate_dir))
        human = {"steps": 0, "seconds": 0.0, "mode": "automated", "script_seconds": script_seconds}

    if check_exit != 0:
        release = release_call(ctx, call_id, "candidate rejected by rsi check before any model call")
        rejection_path = ctx.artifacts / "rejection.json"
        rejection = {
            "schema": REJECTION_SCHEMA,
            "round_id": round_id,
            "candidate_id": candidate_id,
            "decision": "rejected-at-check",
            "rejected_at": "candidate",
            "reasons": [f"harness rsi check refused the candidate (exit {check_exit})", check_output],
            "not_adopted": True,
            "adopted": False,
            "merged": False,
            "recorded_at": now_iso(),
        }
        write_json(rejection_path, rejection)
        ctx.state["result"] = {
            "outcome": "rejected",
            "decision": "rejected-at-check",
            "rejection_path": str(rejection_path),
            "not_adopted": True,
        }
        ctx.state["steps"]["candidate"] = {
            "status": "stopped",
            "idempotency_key": ctx.step_key("candidate"),
            "reservation": reserve,
            "release": release,
            "result": {
                "candidate_id": candidate_id,
                "candidate_dir": str(candidate_dir),
                "check_exit": check_exit,
                "check_output": check_output,
                "rejection_path": str(rejection_path),
                "human": human,
            },
            "updated_at": now_iso(),
        }
        ctx.save()
        raise StopRound(
            "stopped_no_qualified_candidate",
            "candidate refused by rsi check",
            detail=check_output[:400],
            need="choose a candidate that passes rsi check (manifest bindings, diff hash, allowed paths)",
            recommend="fix the candidate scope or select another candidate; nothing was adopted or merged",
        )

    usage = cand_def.get("proposal_usage", {})
    settle = settle_call(ctx, call_id, usage, f"{round_id}:candidate:settle")
    if ctx.policy_on and ctx.pilot:
        _record_pilot_step(ctx, "candidate", call_id, cand_def["reserve_tokens"], settle,
                           answer="candidate-built")
    submission = {
        "key": key,
        "round_id": round_id,
        "candidate_id": candidate_id,
        "candidate_sha": candidate_sha,
        "diff_sha256": diff_sha256,
        "candidate_dir": str(candidate_dir),
        "at": now_iso(),
    }
    if not existing:
        append_jsonl(ctx.state_dir / "submissions.jsonl", submission)
    if ctx.crash_after == "submission":
        raise SimulatedCrash("after-submission:candidate")
    result = {
        "candidate_id": candidate_id,
        "candidate_dir": str(candidate_dir),
        "worktree": str(tree_dir),
        "candidate_sha": candidate_sha,
        "diff_sha256": diff_sha256,
        "check_exit": check_exit,
        "check_output": check_output,
        "prep_mode": prep_mode,
        "script_seconds": script_seconds,
        "human": human,
        "reservation": reserve,
        "settlement": settle,
        "submission_key": key,
    }
    return result


# The cheapest real engineer run this repository has ever measured, from the six runs recorded in
# experiments/rsi-002/results/report.json: 0.1262944 USD, and wall times of 44.1 s to 313.5 s. The
# template's own defaults (0.05 USD, 60 s) belong to scripts/fake_agent.sh, which costs nothing and
# answers at once. Configure a real runner without raising them and every run is killed by its cap
# before it can answer, which produces no comparison and still spends the budget it did reach.
CHEAPEST_MEASURED_RUN_USD = 0.1262944
LONGEST_MEASURED_RUN_S = 313.5


def _check_runner_caps(cli, fake_agent, budget_usd, timeout_s):
    """Refuse a runner whose caps cannot cover a run this repository has already measured."""
    if cli == fake_agent:
        return
    problems = []
    if budget_usd < CHEAPEST_MEASURED_RUN_USD:
        problems.append(
            f"budget_usd {budget_usd} is below {CHEAPEST_MEASURED_RUN_USD}, the cheapest real run "
            f"measured in experiments/rsi-002/results/report.json"
        )
    if timeout_s < LONGEST_MEASURED_RUN_S:
        problems.append(
            f"timeout_s {timeout_s} is below {LONGEST_MEASURED_RUN_S}, the longest real run "
            f"measured in experiments/rsi-002/results/report.json"
        )
    if problems:
        raise LoopError(
            "compare.runner would be cut short by its own caps: "
            + "; ".join(problems)
            + ". Raise them in the round's compare.runner, or record a cheaper measurement first."
        )


def step_compare(ctx):
    """One comparison; a pilot repeats an inconclusive one inside its registered attempts and caps."""
    while True:
        result = _compare_once(ctx)
        if not (ctx.policy_on and ctx.pilot) or ctx.state.get("pilot_stop") or \
                ctx.pilot.get("stop_after_step", "compare") != "compare":
            return result


def _compare_attempt(ctx):
    """1 for the first comparison. A resumed pilot repeats its last call only if that one stopped it."""
    if not (ctx.policy_on and ctx.pilot):
        return 1
    done = sum(1 for s in (ctx.state.get("pilot_progress") or {}).get("steps", []) if s["step"] == "compare")
    return max(1, done if ctx.state.get("pilot_stop") else done + 1)


def _compare_once(ctx):
    round_id = ctx.round_def["id"]
    cand_def = ctx.round_def["candidate"]
    candidate_id = cand_def["id"]
    compare_def = ctx.round_def.get("compare", {})
    attempt = _compare_attempt(ctx)
    out_dir = ctx.artifacts / ("compare" if attempt == 1 else f"compare-{attempt}")
    report_path = out_dir / "report.json"
    plan_path = ctx.artifacts / "compare-plan.json"

    call_id = f"{round_id}:compare" if attempt == 1 else f"{round_id}:compare:{attempt}"
    pilot_cap_micro = _pilot_may_reserve(ctx, "compare", compare_def.get("reserve_tokens", 15000), call_id)
    reserve = reserve_call(ctx, "compare", call_id, candidate_id, compare_def.get("reserve_tokens", 15000),
                           cost_micro=pilot_cap_micro)
    ctx.state["steps"]["compare"] = {
        "status": "reserved",
        "idempotency_key": ctx.step_key("compare"),
        "reservation": reserve,
        "updated_at": now_iso(),
    }
    ctx.save()
    if ctx.crash_after_reserve:
        raise SimulatedCrash("after-reserve:compare")

    candidate_sha = ""
    cand_step = ctx.state["steps"].get("candidate", {}).get("result", {})
    if not candidate_sha:
        manifest = read_json(ctx.scratch / "candidates" / round_id / "manifest.json", {})
        candidate_sha = ((manifest.get("source") or {}).get("candidate_sha")) or ""
    if not candidate_sha:
        raise LoopError("compare needs the candidate commit from the candidate step")

    base_build = build_arm_binary(ctx, ctx.config["base_sha"], "base", "baseline")
    cand_build = build_arm_binary(ctx, candidate_sha, round_id, "candidate")

    template = (HERE / "compare" / "plan-template.json").read_text()
    expectation = compare_def.get("expectation", {"item": "task_done", "direction": "up"})
    fixture = compare_def.get("fixture") or "experiments/rsi-005/fixture/brief-fixture"
    fixture_path = Path(fixture) if Path(fixture).is_absolute() else (ctx.repo / fixture)
    runner_def = compare_def.get("runner") or {}
    fake_agent = str((ctx.repo / "experiments/rsi-005/scripts/fake_agent.sh").resolve())
    chosen = {}
    if runner_def.get("cli"):
        cli = str(runner_def["cli"])
        chosen["cli"] = cli if Path(cli).is_absolute() else str((ctx.repo / cli).resolve())
    if runner_def.get("model"):
        chosen["model"] = str(runner_def["model"])
    if "budget_usd" in runner_def:
        chosen["budget_usd"] = float(runner_def["budget_usd"])
    if "timeout_s" in runner_def:
        chosen["timeout_s"] = int(runner_def["timeout_s"])
    replacements = {
        "__PLAN_ID__": json.dumps(f"rsi005-{round_id}")[1:-1],
        "__HYPOTHESIS__": json.dumps(ctx.round_def["hypothesis"])[1:-1],
        "__FIXTURE__": json.dumps(str(fixture_path.resolve()))[1:-1],
        "__FAKE_AGENT__": json.dumps(fake_agent)[1:-1],
        "__RUNS__": str(int(compare_def.get("runs", 2))),
        "__BASELINE_BIN__": json.dumps(base_build["binary"])[1:-1],
        "__CANDIDATE_BIN__": json.dumps(cand_build["binary"])[1:-1],
        "__BASE_SHORT__": ctx.config["base_sha"][:12],
        "__CANDIDATE_ID__": json.dumps(candidate_id)[1:-1],
        "__EXPECT_ITEM__": json.dumps(expectation["item"])[1:-1],
        "__EXPECT_DIRECTION__": json.dumps(expectation["direction"])[1:-1],
    }
    for placeholder, value in replacements.items():
        template = template.replace(placeholder, value)
    plan = parse_json(template)
    if not isinstance(plan, dict):
        raise LoopError("generated compare plan is not valid JSON")
    # The template keeps the stand-in's runner literally, so it stays the one-placeholder JSON that
    # experiments/rsi-015/case.py reads as a frozen artefact. A round that names its own runner
    # overrides it here, after the parse, rather than through placeholders of its own. Only the keys
    # the round actually names are overridden: the template's own values still decide the rest, so
    # editing them there is not silently ignored.
    runner = plan.setdefault("runner", {})
    runner.update(chosen)
    _check_runner_caps(
        str(runner.get("cli") or fake_agent),
        fake_agent,
        float(runner.get("budget_usd", 0.0)),
        int(runner.get("timeout_s", 0)),
    )
    write_json(plan_path, plan)

    started = time.monotonic()
    res = ctx.harness_call(
        ["rsi", "compare", "--plan", str(plan_path), "--out", str(out_dir)],
        cwd=ctx.repo,
        timeout=1800,
    )
    wall = round(time.monotonic() - started, 3)
    report = read_json(report_path)
    if not isinstance(report, dict):
        release = release_call(ctx, call_id, "compare produced no report")
        ctx.state["steps"]["compare"]["release"] = release
        ctx.save()
        raise LoopError(
            f"rsi compare failed ({res['code']}): {(res['stderr'] or res['stdout']).strip()[-400:]}"
        )
    runs = report.get("runs") or []
    usage = {"input": 0, "output": 0, "cache_read": 0, "cache_write": 0}
    tokens_known = True
    for entry in runs:
        if not entry.get("tokens_known", True):
            tokens_known = False
        run_usage = entry.get("usage") or {}
        for field in usage:
            usage[field] += int(run_usage.get(field, 0) or 0)
    settle = None
    if tokens_known and runs:
        settle = settle_call(ctx, call_id, usage, f"{call_id}:settle")
    else:
        settle = {"reason": "usage_unknown", "note": "the simulated agent did not report usage; compare charge is unknown"}
    comparisons = report.get("comparisons") or []
    candidate_comparison = next((c for c in comparisons if c.get("id") != "aa"), {})
    expectation_report = candidate_comparison.get("expectation") or {}
    items = []
    for item in candidate_comparison.get("items") or []:
        items.append(
            {
                "id": item.get("id"),
                "status": item.get("status"),
                "baseline": (item.get("baseline") or {}).get("rate"),
                "candidate": (item.get("candidate") or {}).get("rate"),
                "delta": item.get("delta"),
            }
        )
    outcomes = candidate_comparison.get("outcomes") or []
    result = {
        "plan_path": str(plan_path),
        "report_path": str(report_path),
        "exit_code": res["code"],
        "wall_seconds": wall,
        "decision": candidate_comparison.get("decision"),
        "expectation": expectation_report,
        "items": items,
        "outcomes": outcomes,
        "noise_available": (report.get("noise") or {}).get("available"),
        "runs": len(runs),
        "usage": usage,
        "tokens_known": tokens_known,
        "reservation": reserve,
        "settlement": settle,
        "builds": {"baseline": base_build, "candidate": cand_build},
        "simulated_agent": {
            "runner": "scripts/fake_agent.sh",
            "model": "simulated-offline",
            "note": "deterministic offline fake agent; usage is simulated (fixture-declared), not a model call",
        },
    }
    if ctx.policy_on and ctx.pilot:
        # RSI-015: only a comparison above the noise answers the question; `reverify`, or a report
        # without runs, settles what it spent and leaves the question open.
        answer = result["decision"] if runs and result["decision"] in PILOT_ANSWERS else ""
        _record_pilot_step(ctx, "compare", call_id, compare_def.get("reserve_tokens", 15000),
                           {"usage": usage if tokens_known and runs else None, "cost_micro": (settle or {}).get("cost_micro") or 0},
                           answer=answer)
    return result


def step_reverify(ctx):
    round_id = ctx.round_def["id"]
    candidate_id = ctx.round_def["candidate"]["id"]
    out_dir = ctx.artifacts / "reverify"
    report_path = out_dir / "report.json"
    report = read_json(report_path)
    reused = False
    wall = 0.0
    exit_code = 0
    if isinstance(report, dict) and report.get("candidate") == candidate_id and (report.get("verdict") or {}).get("decision"):
        reused = True
    else:
        if out_dir.exists():
            shutil.rmtree(out_dir)
        candidate_dir = ctx.scratch / "candidates" / round_id
        spec = ctx.config["holdout_spec"]
        spec = spec if os.path.isabs(spec) else str((ctx.repo / spec).resolve())
        rsi_dir = ctx.config.get("rsi_dir", "rsi")
        rsi_dir = rsi_dir if os.path.isabs(rsi_dir) else str((ctx.repo / rsi_dir).resolve())
        started = time.monotonic()
        res = ctx.harness_call(
            [
                "rsi",
                "reverify",
                str(candidate_dir),
                "--spec",
                spec,
                "--rsi",
                rsi_dir,
                "--target-dir",
                str(ctx.target_dir),
                "--out",
                str(out_dir),
            ],
            cwd=ctx.repo,
            timeout=1800,
        )
        wall = round(time.monotonic() - started, 3)
        exit_code = res["code"]
        report = read_json(report_path)
        if not isinstance(report, dict):
            raise LoopError(
                f"rsi reverify failed ({exit_code}): {(res['stderr'] or res['stdout']).strip()[-400:]}"
            )
    verdict = report.get("verdict") or {}
    screens = [
        {"id": s.get("id"), "status": s.get("status"), "detail": s.get("detail")}
        for s in (report.get("screens") or [])
    ]
    quality = report.get("quality") or {}
    rotation = report.get("rotation") or {}
    build = report.get("build") or {}
    extra = report.get("extra_cost") or {}
    noise = report.get("noise") or {}
    return {
        "candidate_id": candidate_id,
        "decision": verdict.get("decision"),
        "reasons": verdict.get("reasons", []),
        "evidence": verdict.get("evidence", []),
        "fold": report.get("fold"),
        "repeats": report.get("repeats"),
        "min_gain": report.get("min_gain"),
        "quality": quality,
        "noise": noise,
        "screens": screens,
        "rotation": rotation,
        "build": build,
        "extra_cost": extra,
        "grader_invocations": extra.get("grader_invocations"),
        "report_path": str(report_path),
        "summary_path": str(out_dir / "proposer-summary.json"),
        "reused_existing_report": reused,
        "wall_seconds": wall,
        "exit_code": exit_code,
        "ledger": {"tokens": 0, "cost_micro": 0, "note": "deterministic shell grader; no model call"},
    }


def step_decide(ctx):
    round_id = ctx.round_def["id"]
    cand_def = ctx.round_def["candidate"]
    candidate_id = cand_def["id"]
    candidate_dir = ctx.scratch / "candidates" / round_id
    reverify = ctx.state["steps"].get("reverify", {}).get("result", {})
    report_path = reverify.get("report_path")
    report = read_json(report_path) if report_path else None
    if not isinstance(report, dict):
        raise LoopError("decide needs the reverify report")
    decision = ((report.get("verdict") or {}).get("decision")) or reverify.get("decision")
    task_id = ctx.state.get("task_id")

    if decision == "accept":
        candidate_report = ctx.artifacts / "candidate-report.md"
        pr = ctx.harness_call(
            ["rsi", "pr", str(candidate_dir), "--out", str(candidate_report)],
            cwd=ctx.scratch_repo,
        )
        if pr["code"] != 0:
            raise LoopError(f"rsi pr failed: {(pr['stderr'] or pr['stdout']).strip()}")

        asks = read_asks(ctx, task_id)
        existing_ask = next(
            (
                ask
                for ask in asks
                if ask.get("needed_for") == "rsi-adopt-source" and candidate_id in str(ask.get("what", ""))
            ),
            None,
        )
        adopt_exit = 0
        adopt_output = ""
        if existing_ask:
            ask_id = existing_ask.get("id")
        else:
            focus = ctx.harness_call(["task", "focus", task_id], cwd=ctx.scratch_repo)
            if focus["code"] != 0 and "already" not in (focus["stdout"] + focus["stderr"]).lower():
                # The task is normally already in hand because `task new` focuses it.
                pass
            adopt = ctx.harness_call(["rsi", "adopt", str(candidate_dir)], cwd=ctx.scratch_repo)
            adopt_exit = adopt["code"]
            adopt_output = (adopt["stdout"] + adopt["stderr"]).strip()
            asks = read_asks(ctx, task_id)
            found = next(
                (
                    ask
                    for ask in asks
                    if ask.get("needed_for") == "rsi-adopt-source" and candidate_id in str(ask.get("what", ""))
                ),
                None,
            )
            if found:
                ask_id = found.get("id")
            else:
                match = re.search(r"owner-decision ask (Q-[A-Za-z0-9-]+)", adopt_output)
                ask_id = match.group(1) if match else None
            if adopt_exit not in (0, 2):
                raise LoopError(f"rsi adopt failed ({adopt_exit}): {adopt_output}")

        ask_state = next((ask for ask in read_asks(ctx, task_id) if ask.get("id") == ask_id), None)
        sent = None
        if ask_id and ask_state and ask_state.get("status") == "draft":
            sent = ctx.harness_call(
                ["ask", "send", ask_id, "--channel", "human", "-t", task_id], cwd=ctx.scratch_repo
            )

        rollback = None
        if ctx.round_def.get("rollback_demo"):
            rb = ctx.harness_call(["rsi", "rollback", str(candidate_dir)], cwd=ctx.scratch_repo)
            rollback_path = ctx.artifacts / "rollback.txt"
            rollback_path.write_text(rb["stdout"] + rb["stderr"])
            rollback = {
                "exit_code": rb["code"],
                "path": str(rollback_path),
                "summary": [line for line in rb["stdout"].splitlines() if line.strip()][-1:] or [],
            }

        result = {
            "outcome": "accepted",
            "decision": decision,
            "candidate_id": candidate_id,
            "candidate_report": str(candidate_report),
            "owner_decision_ask": ask_id,
            "owner_ask_sent": bool(sent and sent["code"] == 0),
            "adopt_exit_code": adopt_exit,
            "adopt_output": adopt_output,
            "adopted": False,
            "merged": False,
            "requires_owner_authorization": True,
            "note": "harness rsi adopt files an owner-decision ask and never writes main or merges; the candidate awaits owner authorization",
            "rollback_demo": rollback,
        }
        ctx.state["result"] = result
        return result

    # Rejected or insufficient evidence: record the rejection path and never adopt.
    rejection_path = ctx.artifacts / "rejection.json"
    rejection = {
        "schema": REJECTION_SCHEMA,
        "round_id": round_id,
        "candidate_id": candidate_id,
        "decision": decision,
        "rejected_at": "reverify",
        "fold": report.get("fold"),
        "screens": report.get("screens"),
        "reasons": (report.get("verdict") or {}).get("reasons", []),
        "quality": report.get("quality"),
        "evidence": (report.get("verdict") or {}).get("evidence", []),
        "not_adopted": True,
        "adopted": False,
        "merged": False,
        "recorded_at": now_iso(),
        "note": "reverification did not accept the candidate; rsi pr and rsi adopt were not called",
    }
    write_json(rejection_path, rejection)
    result = {
        "outcome": "rejected",
        "decision": decision,
        "candidate_id": candidate_id,
        "rejection_path": str(rejection_path),
        "reasons": rejection["reasons"],
        "screens": rejection["screens"],
        "not_adopted": True,
        "adopted": False,
        "merged": False,
    }
    ctx.state["result"] = result
    return result


def close_round_task(ctx, task_id, note, summary_line):
    """Checkpoint, attest D1 against the round's state file, done."""
    cp = ctx.harness_call(["checkpoint", "-m", note, "-t", task_id], cwd=ctx.scratch_repo)
    run = ctx.harness_call(
        ["prove", "-t", task_id, "--", "test", "-s", str(ctx.state_path)], cwd=ctx.scratch_repo
    )
    proof = re.search(r"E-\d{8}-[0-9a-f]{6}", run["stdout"])
    evidence = f"{ctx.state_path} {proof.group(0) if proof else ''}".strip()
    att = ctx.harness_call(
        ["dod", "attest", "D1", "--evidence", evidence, "-t", task_id],
        cwd=ctx.scratch_repo,
    )
    done = ctx.harness_call(
        ["done", "--no-sync", "--summary", summary_line, "-t", task_id],
        cwd=ctx.scratch_repo,
    )
    return {
        "checkpoint_exit": cp["code"],
        "attest_exit": att["code"],
        "done_exit": done["code"],
        "done_out": (done["stdout"] + done["stderr"]).strip()[-400:],
        "summary": summary_line,
    }


def close_pilot_task(ctx, stop_record):
    """RSI-015: a stopped pilot is finished work; its task must not stay open."""
    task_id = ctx.state.get("task_id")
    if not task_id:
        return None
    existing = task_show(ctx, task_id)
    if existing and existing.get("state") == "done":
        return {"already_done": True, "summary": existing.get("summary", "")}
    unblock_task(ctx, "pilot finished; closing the task record")
    round_id = ctx.round_def["id"]
    reason = stop_record.get("stop_reason")
    ctx.save()  # the state file is the evidence
    return close_round_task(
        ctx, task_id, f"pilot {round_id} complete: {reason}",
        f"RSI-015 pilot {round_id}: candidate {ctx.round_def['candidate']['id']} stopped ({reason}); "
        f"answer={stop_record.get('answer') or 'none'}; not adopted")


def step_next(ctx):
    round_id = ctx.round_def["id"]
    result = ctx.state.get("result") or {}
    decision = result.get("decision") or ""
    outcome = result.get("outcome") or ""
    bucket = "accepted" if outcome == "accepted" else "rejected"
    next_hypotheses = ctx.round_def.get("next_hypothesis", {})
    if isinstance(next_hypotheses, dict):
        next_hypothesis = next_hypotheses.get(bucket) or next_hypotheses.get(decision) or next_hypotheses.get("accepted")
    else:
        next_hypothesis = str(next_hypotheses)
    ctx.state["next_hypothesis"] = next_hypothesis
    next_round = None
    for other in ctx.config.get("rounds", []):
        if other.get("parent_experiment") == round_id and other.get("id") != round_id:
            next_round = other.get("id")
            break
    ctx.state["next_round"] = next_round

    if outcome == "accepted":
        eff = ctx.harness_call(
            [
                "economics",
                "round",
                "--id",
                ctx.econ_round_id(),
                "--effective",
                f"{round_id}:{ctx.round_def['candidate']['id']}",
            ],
            cwd=ctx.scratch_repo,
        )
        result["effective_delivery"] = {
            "exit_code": eff["code"],
            "out": (eff["stdout"] + eff["stderr"]).strip(),
        }

    budget = budget_snapshot(ctx)
    ctx.state["budget"].update(budget)
    state = ctx.state
    state["steps"]["next"] = state["steps"].get("next", {})

    # Human cost: only the manual candidate submission in round 1 is attributed to a human; the loop
    # is automated for every other step. `human_seconds` is the timed operator replay on this machine.
    candidate_result = state["steps"].get("candidate", {}).get("result", {})
    step_human = {}
    for step in STEPS:
        if step == "candidate":
            human = candidate_result.get("human") or {}
            step_human[step] = {
                "steps": human.get("steps", 0) if human.get("steps") is not None else None,
                "seconds": human.get("seconds", 0.0) if human.get("seconds") is not None else None,
                "mode": human.get("mode", "automated"),
            }
            if "script_seconds" in human:
                step_human[step]["script_seconds"] = human["script_seconds"]
        else:
            step_human[step] = {"steps": 0, "seconds": 0.0, "mode": "automated"}
    numeric = {
        step: cost
        for step, cost in step_human.items()
        if isinstance(cost.get("steps"), (int, float)) and isinstance(cost.get("seconds"), (int, float))
    }
    most_expensive = None
    if numeric:
        best = max(numeric.items(), key=lambda item: (item[1]["steps"], item[1]["seconds"]))
        if best[1]["steps"] > 0 or best[1]["seconds"] > 0:
            most_expensive = best[0]
    total_steps = sum(cost["steps"] for cost in numeric.values())
    total_seconds = round(sum(cost["seconds"] for cost in numeric.values()), 3)
    human_cost = {
        "steps": step_human,
        "total_steps": total_steps,
        "total_seconds": total_seconds,
        "most_expensive_step": most_expensive,
        "note": "human cost is measured in (human steps, timed human seconds): each step is one operator action. Round 1's candidate submission is five manual operator actions (manual_prepare.sh replay on this machine); every other step runs as one script invocation (0 human steps; script_seconds is the wall time recorded separately). Owner review is pending and not counted as human time.",
    }
    state["human_cost"] = human_cost

    improves = ctx.round_def.get("improves")
    improvement = None
    if isinstance(improves, dict):
        target_step = improves.get("step")
        previous_round = improves.get("round")
        previous_state = read_json(ctx.state_dir / f"{previous_round}.json")
        previous_human = None
        previous_most = None
        if isinstance(previous_state, dict):
            previous_human = ((previous_state.get("human_cost") or {}).get("steps") or {}).get(target_step)
            previous_most = (previous_state.get("human_cost") or {}).get("most_expensive_step")
        current = step_human.get(target_step, {})
        most_expensive_matches = previous_most in (None, target_step)
        verified = bool(
            isinstance(previous_human, dict)
            and isinstance(previous_human.get("steps"), (int, float))
            and isinstance(current.get("steps"), (int, float))
            and most_expensive_matches
            and (
                current["steps"] < previous_human["steps"]
                or current.get("seconds", 0) < previous_human.get("seconds", 0)
            )
        )
        improvement = {
            "previous_round": previous_round,
            "target_step": target_step,
            "previous_most_expensive_step": previous_most,
            "target_was_previous_most_expensive": most_expensive_matches,
            "previous_human_steps": previous_human.get("steps") if isinstance(previous_human, dict) else None,
            "previous_human_seconds": previous_human.get("seconds") if isinstance(previous_human, dict) else None,
            "current_human_steps": current.get("steps"),
            "current_human_seconds": current.get("seconds"),
            "script_seconds": current.get("script_seconds"),
            "method": improves.get("method", ""),
            "verified": verified,
        }
    state["improvement"] = improvement

    finished = now_iso()
    state["finished_at"] = finished
    state["status"] = "awaiting_owner" if outcome == "accepted" else "stopped_no_qualified_candidate"
    state["resume_from"] = None
    state["cost"] = {
        "tokens": budget.get("committed_tokens", 0),
        "cost_micro": budget.get("committed_cost_micro", 0),
        "cost_usd": round((budget.get("committed_cost_micro") or 0) / 1_000_000, 6),
        "token_cap": budget.get("token_cap"),
        "cost_ceiling_micro": budget.get("cost_ceiling_micro"),
        "rsi_share_tokens": budget.get("rsi_share_tokens"),
        "rsi_share_cost_micro": budget.get("rsi_share_cost_micro"),
        "effective_deliveries": budget.get("effective_deliveries", 0),
        "cost_per_effective_micro": budget.get("cost_per_effective_micro"),
        "reverify_wall_seconds": (state["steps"].get("reverify", {}).get("result") or {}).get("wall_seconds"),
        "note": "real economics ledger (caps, reserve, settle, dedupe, reconcile); proposal usage is fixture-declared simulation; compare usage is the fake agent's simulated stream-json envelope; reverify is the deterministic shell grader with 0 model tokens",
    }

    # Close the round task: checkpoint, attest D1, done (idempotent on resume).
    task_close = None
    task_id = state.get("task_id")
    if task_id:
        existing_task = task_show(ctx, task_id)
        if existing_task and existing_task.get("state") == "done":
            task_close = {"already_done": True, "summary": existing_task.get("summary", "")}
        else:
            unblock_task(ctx, "round finished; closing the task record")
            if outcome == "accepted":
                summary_line = (
                    f"RSI-005 {round_id}: candidate {state['candidate_id']} accepted by reverify "
                    f"({(state['steps'].get('reverify', {}).get('result') or {}).get('fold')}); owner-decision ask "
                    f"{result.get('owner_decision_ask')} filed; not merged"
                )
            else:
                summary_line = (
                    f"RSI-005 {round_id}: candidate {state['candidate_id']} rejected by reverify "
                    f"({decision}); rejection recorded, not adopted"
                )
            task_close = close_round_task(
                ctx, task_id, f"round {round_id} complete: {outcome}; next hypothesis recorded", summary_line)
    result["task_close"] = task_close
    state["result"] = result
    if ctx.policy_on:
        # RSI-015: this candidate has started (submitted, compared, reverified); a later
        # scheduling must not redo it.
        record_started(ctx.started_path, ctx.round_def["candidate"]["id"], {
            "round_id": round_id,
            "status": state.get("status"),
            "outcome": outcome,
            "decision": decision,
            "at": finished,
        })
    return {
        "outcome": outcome,
        "decision": decision,
        "next_hypothesis": next_hypothesis,
        "next_round": next_round,
        "cost": state["cost"],
        "human_cost": human_cost,
        "improvement": improvement,
        "task_close": task_close,
    }


STEP_FUNCS = {
    "plan": step_plan,
    "select": step_select,
    "candidate": step_candidate,
    "compare": step_compare,
    "reverify": step_reverify,
    "decide": step_decide,
    "next": step_next,
}


# --- stop handling and driver --------------------------------------------------------------------


def finalize_stop(ctx, stop, step):
    state = ctx.state
    state["status"] = stop.status
    state["resume_from"] = step
    state["stopped"] = {
        "at": now_iso(),
        "status": stop.status,
        "step": step,
        "reason": stop.reason,
        "detail": stop.detail,
        "need": stop.need,
        "recommend": stop.recommend,
    }
    if stop.extra:
        state["stopped"].update(stop.extra)
    if stop.status == "waiting_manual_candidate":
        # The candidate is still owed by the operator: nothing is blocked, no next hypothesis
        # yet; the task stays active and the step waits for the operator's manifest.
        state["updated_at"] = now_iso()
        ctx.save()
        return
    entry = state["steps"].get(step, {})
    if entry.get("status") != "done":
        entry["status"] = "stopped"
        entry["idempotency_key"] = entry.get("idempotency_key") or ctx.step_key(step)
        entry["stop"] = state["stopped"]
        entry["updated_at"] = now_iso()
        state["steps"][step] = entry
    if stop.status == "stopped_human_pause":
        state.setdefault("pauses", []).append(state["stopped"])
    if stop.status == "stopped_budget":
        state.setdefault("budget_stops", []).append(state["stopped"])
    if step != "next":
        # A stopped round never runs next; still record the next hypothesis it would have tried.
        hypotheses = ctx.round_def.get("next_hypothesis", {})
        if isinstance(hypotheses, dict):
            bucket = "rejected" if stop.status == "stopped_no_qualified_candidate" else "accepted"
            state["next_hypothesis"] = hypotheses.get(bucket) or hypotheses.get("accepted")
        elif isinstance(hypotheses, str):
            state["next_hypothesis"] = hypotheses
    if step == "plan":
        # Stopped before the economics round existed: there is nothing to reconcile yet.
        state["cost"] = {
            "tokens": 0,
            "cost_micro": 0,
            "cost_usd": 0.0,
            "note": "stopped before the economics round was created: nothing charged",
        }
        state["updated_at"] = now_iso()
        ctx.save()
        return
    try:
        snap = budget_snapshot(ctx)
        state.setdefault("budget", {}).update(snap)
        state["stopped"]["budget"] = {
            "committed_tokens": snap.get("committed_tokens"),
            "committed_cost_micro": snap.get("committed_cost_micro"),
            "held_tokens": snap.get("held_tokens"),
            "held_cost_micro": snap.get("held_cost_micro"),
            "calls": snap.get("calls"),
        }
        state["cost"] = {
            "tokens": snap.get("committed_tokens", 0),
            "cost_micro": snap.get("committed_cost_micro", 0),
            "cost_usd": round((snap.get("committed_cost_micro") or 0) / 1_000_000, 6),
            "token_cap": snap.get("token_cap"),
            "cost_ceiling_micro": snap.get("cost_ceiling_micro"),
            "rsi_share_tokens": snap.get("rsi_share_tokens"),
            "rsi_share_cost_micro": snap.get("rsi_share_cost_micro"),
        }
    except Exception as error:  # noqa: BLE001 - stopping must not fail because of a summary call
        state["cost_error"] = str(error)
    if stop.status == "stopped_human_pause":
        prefix = "human pause"
    elif stop.status == "stopped_budget":
        prefix = "budget stop"
    elif stop.status == "stopped_no_qualified_candidate":
        prefix = "no qualified candidate"
    else:
        prefix = stop.status
    block_task(ctx, f"{prefix}: {stop.reason}", stop.need, stop.recommend)
    state["updated_at"] = now_iso()
    ctx.save()


def finalize_schedule_end(ctx, end, step):
    """RSI-015: a scheduling that ends without starting a candidate (deferred, no candidate,
    budget insufficient, human pause, missing mapping...). Nothing is reserved or blocked; the
    record says what happened and the next review time, trigger and owner when there is one."""
    state = ctx.state
    status = end.status
    state["status"] = status
    state["resume_from"] = step
    state["scheduling"] = {
        "at": now_iso(),
        "status": status,
        "outcome": end.outcome,
        "step": step,
        "reason": end.reason,
        "detail": end.detail,
        "next_review": (end.extra or {}).get("next_review"),
        "timing_decision": (end.extra or {}).get("timing_decision"),
    }
    if end.extra:
        state["scheduling"].update({k: v for k, v in end.extra.items() if k != "timing_decision"})
    entry = state["steps"].get(step, {})
    if entry.get("status") != "done":
        entry["status"] = "scheduled_end"
        entry["idempotency_key"] = entry.get("idempotency_key") or ctx.step_key(step)
        entry["schedule_end"] = state["scheduling"]
        entry["updated_at"] = now_iso()
        state["steps"][step] = entry
    state.setdefault("schedulings", []).append({
        "at": now_iso(),
        "status": status,
        "outcome": end.outcome,
        "detail": end.detail,
        "next_review": state["scheduling"].get("next_review"),
    })
    try:
        snap = budget_snapshot(ctx)
        state.setdefault("budget", {}).update(snap)
        state["cost"] = {
            "tokens": snap.get("committed_tokens", 0),
            "cost_micro": snap.get("committed_cost_micro", 0),
            "cost_usd": round((snap.get("committed_cost_micro") or 0) / 1_000_000, 6),
            "token_cap": snap.get("token_cap"),
            "cost_ceiling_micro": snap.get("cost_ceiling_micro"),
            "rsi_share_tokens": snap.get("rsi_share_tokens"),
            "rsi_share_cost_micro": snap.get("rsi_share_cost_micro"),
        }
    except Exception as error:  # noqa: BLE001 - ending must not fail because of a summary call
        state["cost_error"] = str(error)
    if step == "select":
        # A scheduling that ended before a candidate started consumes no experiment slot and
        # leaves the next hypothesis it would have tried recorded.
        hypotheses = ctx.round_def.get("next_hypothesis", {})
        if isinstance(hypotheses, dict):
            state["next_hypothesis"] = hypotheses.get("accepted")
        elif isinstance(hypotheses, str):
            state["next_hypothesis"] = hypotheses
    state["updated_at"] = now_iso()
    ctx.save()


def drive(ctx):
    state = ctx.state
    if state["status"] in TERMINAL:
        return 0
    if state["status"] == "stopped_human_pause":
        pause = detect_pause(ctx)
        if pause.get("paused"):
            ctx.trigger("still_paused", reason=pause.get("reason"), source=pause.get("source"))
            print(f"round {state['round_id']} is still paused: {pause.get('reason')}")
            return 2
        state.setdefault("pauses", []).append({"at": now_iso(), "cleared": True, "source": "trigger"})
        state["status"] = "running"
        if state.get("stopped"):
            state.setdefault("stop_history", []).append(state.pop("stopped"))
        ctx.save()
        unblock_task(ctx, "human pause cleared; round resumes")
    if state["status"] in ("waiting_manual_candidate", "pending"):
        if state["status"] == "waiting_manual_candidate":
            unblock_task(ctx, "manual candidate prepared; round resumes")
        state["status"] = "running"
        if state.get("stopped"):
            state.setdefault("stop_history", []).append(state.pop("stopped"))
        ctx.save()
    if state["status"] == "error":
        # An errored round resumes from the first unfinished step on the next trigger.
        state["status"] = "running"
        state["error"] = ""
        ctx.save()
    state["status"] = "running"
    state.setdefault("resume_from", STEPS[0])
    ctx.save()

    for index, step in enumerate(STEPS):
        entry = state["steps"].get(step, {})
        if entry.get("status") == "done":
            continue
        pause = detect_pause(ctx)
        if pause.get("paused"):
            if ctx.policy_on:
                # RSI-015: a human pause ends the scheduling (distinct from deferred/no candidate);
                # no candidate is built and nothing is reserved.
                decision = {
                    "schema": "harness.rsi015.decision/v1",
                    "at": ctx.policy_now(),
                    "policy": "on",
                    "outcome": "human_pause",
                    "selected": None,
                    "skipped": [],
                    "evaluated": [],
                    "next_review": None,
                    "detail": pause.get("reason", "human pause is set"),
                }
                ctx.state["timing_decision"] = decision
                ctx.save()
                finalize_schedule_end(
                    ctx, ScheduleEnd("human_pause", "human pause is set",
                                     detail=pause.get("reason", ""), extra={"pause": pause}), step)
                print(f"scheduling ended: human pause: {pause.get('reason')}")
                return 2
            stop = StopRound(
                "stopped_human_pause",
                "human pause flag is set",
                detail=pause.get("reason", ""),
                need="human resumes: answer a later rsi-loop ask with resume/continue, or remove the PAUSE stop file",
                recommend="review the round state and trigger the round again once resumed",
                extra={"pause": pause},
            )
            state["resume_from"] = step
            finalize_stop(ctx, stop, step)
            return 2
        state["resume_from"] = step
        ctx.save()
        try:
            if step == "select" and ctx.policy_on:
                result = step_select_policy(ctx)
            else:
                result = STEP_FUNCS[step](ctx)
        except ScheduleEnd as end:
            if end.outcome == "pilot_cap":
                # A pilot that cannot reserve another step inside its absolute caps has stopped:
                # it is a terminal pilot outcome, not a retryable pause. A zero-spend pilot stops
                # the same way and reserves the same nothing, under its own name
                # (`zero_spend_pilot`, issue #365), so the reason is read back from the record
                # rather than restated here.
                stop_record = ctx.state.get("pilot_stop") or {}
                progress = ctx.state.get("pilot_progress") or {}
                stopped_because = stop_record.get("stop_reason") or "cap_would_be_exceeded"
                state["result"] = {
                    "outcome": "pilot",
                    "decision": stopped_because,
                    "candidate_id": ctx.round_def["candidate"]["id"],
                    "pilot": ctx.pilot,
                    "pilot_stop": stop_record,
                    "pilot_progress": progress,
                    "not_adopted": True,
                    "adopted": False,
                    "merged": False,
                    "requires_owner_authorization": True,
                }
                state["status"] = "pilot_stopped"
                state["resume_from"] = None
                state["scheduling"] = {
                    "at": now_iso(),
                    "status": "pilot_stopped",
                    "outcome": "pilot_cap",
                    "stop_reason": stopped_because,
                    "detail": end.detail,
                    "spent": stop_record.get("spent"),
                    "cap": stop_record.get("cap"),
                    "step": step,
                    "next_review": None,
                }
                state.setdefault("schedulings", []).append(dict(state["scheduling"]))
                state["cost"] = {
                    "tokens": (stop_record.get("spent") or {}).get("tokens", 0),
                    "cost_micro": (stop_record.get("spent") or {}).get("cost_micro", 0),
                    "cost_usd": round(((stop_record.get("spent") or {}).get("cost_micro", 0) or 0) / 1_000_000, 6),
                    "note": "pilot actual ledger spend, bounded by the registered pilot caps",
                }
                state["updated_at"] = now_iso()
                state["result"]["task_close"] = close_pilot_task(ctx, stop_record)
                ctx.save()
                print(f"pilot stopped: {stopped_because} at step {step}: {end.detail}")
                return 0
            finalize_schedule_end(ctx, end, step)
            print(f"{SCHEDULE_END_TEXT.get(end.outcome, 'scheduling ended')}: {end.outcome}")
            if end.detail:
                print(f"  detail: {end.detail}")
            next_review = (end.extra or {}).get("next_review")
            if next_review and next_review.get("at"):
                print(
                    f"  next review: {next_review.get('at')} owner={next_review.get('owner')} "
                    f"signal={next_review.get('signal')}"
                )
            elif next_review:
                # The deferral expired: there is no next review, only the owner hand-off.
                print(
                    f"  no next review: expired at {next_review.get('expired_at')} "
                    f"({', '.join(next_review.get('expired_reasons') or [])}); "
                    f"owner={next_review.get('owner')} "
                    f"fallback_executor={next_review.get('fallback_executor')}"
                )
            return 0
        except SimulatedCrash as crash:
            state.setdefault("interruptions", []).append(
                {"at": now_iso(), "point": crash.point, "simulated": True, "resume_from": step, "step": step}
            )
            state["resume_from"] = step
            ctx.save()
            print(f"simulated interruption at {crash.point}; resume_from={step}")
            return 75
        except StopRound as stop:
            finalize_stop(ctx, stop, step)
            print(f"{STOP_TEXT.get(stop.status, stop.status)}: {stop.reason}")
            if stop.detail:
                print(f"  detail: {stop.detail}")
            return 2
        ctx.mark_step(step, result)
        if ctx.policy_on and ctx.pilot:
            # RSI-015: a pilot stops at its absolute cap or once the question is answered.
            stop_record = ctx.state.get("pilot_stop")
            progress = ctx.state.get("pilot_progress") or {}
            if isinstance(stop_record, dict) and stop_record.get("stopped") and (
                step == ctx.pilot.get("stop_after_step", "compare") or progress.get("cap_reached")
            ):
                state["result"] = {
                    "outcome": "pilot",
                    "decision": stop_record.get("stop_reason", "pilot_stopped"),
                    "candidate_id": ctx.round_def["candidate"]["id"],
                    "pilot": ctx.pilot,
                    "pilot_stop": stop_record,
                    "pilot_progress": progress,
                    "not_adopted": True,
                    "adopted": False,
                    "merged": False,
                    "requires_owner_authorization": True,
                    "note": "a pilot decision runs only the registered small experiment and stops at its cap or once the question is answered; adoption, merge and authorization stay in the original flow",
                }
                state["status"] = "pilot_stopped"
                state["resume_from"] = None
                try:
                    state["cost"] = {
                        "tokens": progress.get("spent", {}).get("tokens", 0),
                        "cost_micro": progress.get("spent", {}).get("cost_micro", 0),
                        "cost_usd": round((progress.get("spent", {}).get("cost_micro", 0) or 0) / 1_000_000, 6),
                        "note": "pilot actual ledger spend (reserve + settle), bounded by the registered pilot caps",
                    }
                except Exception:  # noqa: BLE001
                    pass
                next_note = ctx.round_def.get("next_hypothesis")
                if stop_record.get("stop_reason") != "question_answered":
                    next_note = None  # nothing was learned: neither follow-up applies
                if isinstance(next_note, dict):
                    negative = stop_record.get("answer") in ("candidate-worse", "no-difference")
                    state["next_hypothesis"] = next_note.get("rejected" if negative else "accepted")
                elif isinstance(next_note, str):
                    state["next_hypothesis"] = next_note
                state["scheduling"] = {
                    "at": now_iso(),
                    "status": "pilot_stopped",
                    "outcome": "pilot_stopped",
                    "stop_reason": stop_record.get("stop_reason"),
                    "spent": progress.get("spent"),
                    "cap": stop_record.get("cap"),
                    "next_review": None,
                }
                state.setdefault("schedulings", []).append(dict(state["scheduling"]))
                state["result"]["task_close"] = close_pilot_task(ctx, stop_record)
                ctx.save()
                print(
                    f"pilot stopped: {stop_record.get('stop_reason')} at step {step}; "
                    f"spent={progress.get('spent')} cap={stop_record.get('cap')}"
                )
                return 0
        if ctx.crash_after and ctx.crash_after == step:
            next_step = STEPS[index + 1] if index + 1 < len(STEPS) else None
            state.setdefault("interruptions", []).append(
                {"at": now_iso(), "point": f"after-step:{step}", "simulated": True, "resume_from": next_step, "step": step}
            )
            state["resume_from"] = next_step
            ctx.save()
            print(f"simulated interruption after step {step}; resume_from={next_step}")
            return 75
    state.pop("stopped", None)
    state["status"] = state.get("status") if state.get("status") in TERMINAL else "done"
    if state["status"] == "done" or state["status"] == "running":
        outcome = (state.get("result") or {}).get("outcome")
        if outcome == "accepted":
            state["status"] = "awaiting_owner"
        elif outcome == "rejected":
            state["status"] = "stopped_no_qualified_candidate"
        else:
            state["status"] = "done"
    state["resume_from"] = None
    ctx.save()
    return 0


def cmd_run(args, config):
    round_def = next((r for r in config["rounds"] if r["id"] == args.round), None)
    if not round_def:
        print(f"unknown round {args.round!r}; known: {[r['id'] for r in config['rounds']]}", file=sys.stderr)
        return 1
    ctx = Context(args, config, round_def)
    lock_path = ctx.state_dir / f"{round_def['id']}.lock"
    lock = lock_path.open("w")
    try:
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
    except BlockingIOError:
        ctx.trigger("busy", status=ctx.state.get("status"))
        print(f"round {round_def['id']} is already running (lock held); duplicate trigger ignored")
        return 2
    status_before = ctx.state.get("status")
    duplicate = status_before in TERMINAL
    ctx.trigger(
        "trigger",
        status_before=status_before,
        resume_from=ctx.state.get("resume_from"),
        duplicate=duplicate,
    )
    try:
        code = drive(ctx)
    except LoopError as error:
        ctx.state["status"] = "error"
        ctx.state["error"] = str(error)
        ctx.save()
        ctx.trigger("error", error=str(error))
        print(f"round {round_def['id']} failed: {error}", file=sys.stderr)
        return 1
    except Exception as error:  # noqa: BLE001 - an unexpected failure must leave the state resumable
        ctx.state["status"] = "error"
        ctx.state["error"] = f"{type(error).__name__}: {error}"
        ctx.save()
        ctx.trigger("error", error=ctx.state["error"])
        print(f"round {round_def['id']} failed: {ctx.state['error']}", file=sys.stderr)
        return 1
    if duplicate and code == 0:
        event = "duplicate_noop"
    elif code == 75:
        event = "simulated_interruption"
    elif code == 2:
        event = "stopped"
    elif code == 0:
        event = "finished"
    else:
        event = "error"
    ctx.trigger(event, status_after=ctx.state.get("status"), exit=code, resume_from=ctx.state.get("resume_from"))
    if duplicate and code == 0:
        print(
            f"round {round_def['id']} already finished with status {status_before}; duplicate trigger ignored "
            "(no resubmission, no new reservation or settlement)"
        )
    else:
        print(
            f"round {round_def['id']}: status={ctx.state.get('status')} resume_from={ctx.state.get('resume_from')} "
            f"decision={(ctx.state.get('result') or {}).get('decision')} cost_micro="
            f"{(ctx.state.get('cost') or {}).get('cost_micro')}"
        )
    return code


def cmd_status(args, config):
    state_dir = Path(args.state_dir or (Path(os.environ.get("HARNESS_HOME", ".")) / "rsi-005-state"))
    path = state_dir / f"{args.round}.json"
    state = read_json(path)
    if not state:
        print(f"no state for round {args.round} at {path}", file=sys.stderr)
        return 1
    if args.json:
        print(json.dumps(state, indent=2, ensure_ascii=False))
    else:
        print(f"{state['round_id']} status={state['status']} resume_from={state.get('resume_from')}")
        print(f"  parent={state.get('parent_experiment')} candidate={state.get('candidate_id')}")
        print(f"  steps={ {k: v.get('status') for k, v in state.get('steps', {}).items()} }")
        if state.get("cost"):
            print(f"  cost={state['cost']}")
        if state.get("next_hypothesis"):
            print(f"  next_hypothesis={state['next_hypothesis']}")
        if state.get("scheduling"):
            sched = state["scheduling"]
            print(f"  scheduling: outcome={sched.get('outcome')} next_review={(sched.get('next_review') or {}).get('at')} "
                  f"owner={(sched.get('next_review') or {}).get('owner')} signal={(sched.get('next_review') or {}).get('signal')}")
        if state.get("selected_candidate"):
            print(f"  selected_candidate={state['selected_candidate'].get('candidate_id')} "
                  f"slot={state['selected_candidate'].get('slot')} via={state['selected_candidate'].get('via')}")
    return 0


def cmd_list(args, config):
    state_dir = Path(args.state_dir or (Path(os.environ.get("HARNESS_HOME", ".")) / "rsi-005-state"))
    for round_def in config["rounds"]:
        path = state_dir / f"{round_def['id']}.json"
        state = read_json(path)
        status = state.get("status") if state else "not-started"
        print(f"{round_def['id']}\t{status}\tparent={round_def.get('parent_experiment')}")
    return 0


def main(argv=None):
    common = argparse.ArgumentParser(add_help=False)
    common.add_argument("--state-dir", default="")
    common.add_argument("--config", default=str(HERE / "rounds.json"))

    parser = argparse.ArgumentParser(description="RSI-005 script-driven research-round loop")
    sub = parser.add_subparsers(dest="command", required=True)

    run_parser = sub.add_parser("run", parents=[common])
    run_parser.add_argument("--round", required=True)
    run_parser.add_argument("--scratch", default="")
    run_parser.add_argument("--repo", default="")
    run_parser.add_argument("--harness", default="")
    run_parser.add_argument("--harness-home", default="")
    run_parser.add_argument("--home", default="")
    run_parser.add_argument("--target-dir", default="")
    run_parser.add_argument("--crash-after", default="", help="simulate a crash after this step (debug/test)")
    run_parser.add_argument(
        "--crash-after-reserve",
        action="store_true",
        help="simulate a crash after the economics reserve call, before settle (debug/test)",
    )

    # RSI-015 (#90): the switchable timing policy. `--timing-policy off` (the default) runs the
    # original #22 path unchanged.
    run_parser.add_argument(
        "--timing-policy",
        default="",
        choices=["", "off", "on"],
        help="RSI-015 timing policy before candidate/reserve/paid calls (default off: original RSI-005 path)",
    )
    run_parser.add_argument("--timing", default="", help="RSI-015: the #86 timing cases file (as_of + cases)")
    run_parser.add_argument("--timing-map", default="", help="RSI-015: candidate -> queue/timing mapping (harness.rsi015.policy/v1)")
    run_parser.add_argument("--now", default="", help="RSI-015: fixed clock instant (RFC 3339 with offset)")
    run_parser.add_argument("--events", default="", help="RSI-015: #88 clock events file (JSON list or {events: [...]})")
    run_parser.add_argument("--deferral-state", default="", help="RSI-015: persisted deferral state file (default <state-dir>/deferrals.json)")
    run_parser.add_argument("--started", default="", help="RSI-015: candidates that already started (default <state-dir>/started.json)")

    status_parser = sub.add_parser("status", parents=[common])
    status_parser.add_argument("--round", required=True)
    status_parser.add_argument("--json", action="store_true")

    sub.add_parser("list", parents=[common])

    args = parser.parse_args(argv)
    config = read_json(Path(args.config))
    if not isinstance(config, dict) or config.get("schema") != "harness.rsi005.rounds/v1":
        print(f"bad or missing rounds config: {args.config}", file=sys.stderr)
        return 1
    try:
        if args.command == "run":
            return cmd_run(args, config)
        if args.command == "status":
            return cmd_status(args, config)
        if args.command == "list":
            return cmd_list(args, config)
    except LoopError as error:
        print(f"error: {error}", file=sys.stderr)
        return 1
    return 1


if __name__ == "__main__":
    sys.exit(main())

#!/usr/bin/env python3
"""Deterministic stand-in for the harness binary, used ONLY by the RSI-005 loop tests.

It implements the subset of the CLI the loop drives and keeps a tiny JSON ledger / task store in
HARNESS_HOME so tests can assert on calls, reservations, settlements and submissions without
building two harness binaries per round. The real CLI is exercised by `experiments/rsi-005/run_demo.sh`.

Behaviour knobs live in `$HARNESS_HOME/rsi-005-stub.json` (optional):
  {"check_fail": ["cand_..."], "reverify": {"cand_...": "reject"|"insufficient-evidence"},
   "compare": {"cand_...": "candidate-better"|"no-difference"}}
Every invocation appends one JSON line to `$RSI005_STUB_LOG` (argv and exit).
"""
import hashlib
import json
import os
import sys
from datetime import datetime, timezone
from pathlib import Path

HOME = Path(os.environ.get("HARNESS_HOME", "/tmp/rsi-005-stub-home"))
STORE = HOME / "stub-store.json"
LOG = os.environ.get("RSI005_STUB_LOG", "")


def now():
    return datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def load():
    try:
        data = json.loads(STORE.read_text())
    except (OSError, ValueError):
        data = {}
    data.setdefault("tasks", {})
    data.setdefault("rounds", {})
    data.setdefault("calls", {})
    data.setdefault("effective", {})
    data.setdefault("calls_log", [])
    return data


def save(store):
    STORE.parent.mkdir(parents=True, exist_ok=True)
    STORE.write_text(json.dumps(store, indent=2))


def config():
    try:
        return json.loads((HOME / "rsi-005-stub.json").read_text())
    except (OSError, ValueError):
        return {}


def say(text):
    sys.stdout.write(text + "\n")


def out_json(value):
    sys.stdout.write(json.dumps(value, indent=2) + "\n")


def exit_with(code):
    if LOG:
        with open(LOG, "a") as handle:
            handle.write(json.dumps({"argv": sys.argv[1:], "exit": code}) + "\n")
    sys.exit(code)


def parse(args):
    # Options may be `--opt value` or `--opt=value`; `--json` etc. are flags.
    flags = set()
    opts = {}
    positional = []
    takes_value = {
        "--name", "--role", "--id", "--goal", "--due", "--dod", "--check", "--round", "--session",
        "--call", "--run", "--candidate", "--mainline", "--model", "--tokens", "--cost", "--event-id",
        "--input", "--output", "--cache-read", "--cache-write", "--actual-cost", "--attempt", "--note",
        "--reason", "--target", "--event", "--plan", "--out", "--bins", "--only", "--spec", "--rsi",
        "--target-dir", "--repeats", "--fold", "--manifest", "--channel", "--who", "--for", "--why",
        "--by", "--need", "--recommend", "--summary", "-m", "-t", "--evidence", "--message", "--task",
        "--timing",
        "-C", "--cwd", "--pricing", "--effective", "--slots", "--explore", "--events", "--baseline",
    }
    i = 0
    while i < len(args):
        token = args[i]
        if "=" in token and token.startswith("--"):
            key, value = token.split("=", 1)
            opts[key] = value
            i += 1
        elif token in takes_value and i + 1 < len(args):
            opts[token] = args[i + 1]
            i += 2
        elif token.startswith("-"):
            flags.add(token)
            i += 1
        else:
            positional.append(token)
            i += 1
    return flags, opts, positional


def pricing_cost(usage):
    return usage.get("input", 0) * 3 + usage.get("output", 0) * 15


def handle_task(args, opts, positional, store, cfg):
    sub = positional[1] if len(positional) > 1 else ""
    tasks = store["tasks"]
    if sub == "new":
        title = positional[2] if len(positional) > 2 else ""
        task_id = "T-stub-" + hashlib.sha1(title.encode()).hexdigest()[:10]
        task = {
            "id": task_id,
            "title": title,
            "goal": opts.get("--goal", ""),
            "state": "active",
            "summary": "",
            "dod": [{"id": "D1", "text": opts.get("--dod", ""), "status": "open", "check": "", "evidence": ""}],
        }
        tasks[task_id] = task
        save(store)
        say(f"{task_id} — {title}")
        return 0
    if sub == "list":
        out_json(list(tasks.values()))
        return 0
    if sub == "show":
        task = tasks.get(positional[2])
        if not task:
            sys.stderr.write(f"harness: no task {positional[2]}\n")
            return 1
        out_json(task)
        return 0
    if sub == "focus":
        return 0
    if sub == "block":
        task_id = opts.get("-t") or opts.get("--task")
        task = tasks.get(task_id)
        if task:
            task["state"] = "blocked"
            task["blocked"] = {
                "reason": opts.get("--reason", ""),
                "need": opts.get("--need", ""),
                "recommend": opts.get("--recommend", ""),
                "since": now(),
            }
            save(store)
            say(f"Blocked {task_id}")
        return 0
    if sub == "unblock":
        task_id = opts.get("-t") or opts.get("--task")
        task = tasks.get(task_id)
        if task:
            task["state"] = "active"
            task.pop("blocked", None)
            save(store)
            say(f"Unblocked {task_id}")
        return 0
    sys.stderr.write(f"stub: task {sub} unsupported\n")
    return 1


def handle_economics(args, opts, positional, store, cfg, flags=()):
    sub = positional[1] if len(positional) > 1 else ""
    round_id = opts.get("--round") or opts.get("--id")
    rounds = store["rounds"]
    if sub == "round":
        if opts.get("--effective"):
            store["effective"].setdefault(round_id, []).append(opts["--effective"])
            save(store)
            say(f"Effective delivery recorded: {opts['--effective']}")
            return 0
        if round_id in rounds:
            out_json(rounds[round_id])
            return 0
        if "--uncapped" in flags:
            budget = {
                "id": round_id,
                "currency": "USD",
                "token_cap": None,
                "cost_ceiling_micro": None,
                "split": {"rsi": 50, "seller": 10, "org": 40},
                "pricing_version": "stub",
                "capped": False,
            }
            rounds[round_id] = budget
            store["calls"].setdefault(round_id, {})
            save(store)
            out_json(budget)
            return 0
        if "--tokens" in opts or "--cost" in opts:
            tokens = int(opts.get("--tokens", 0) or 0)
            cost_usd = float(opts.get("--cost", 0) or 0)
            budget = {
                "id": round_id,
                "currency": "USD",
                "token_cap": tokens or None,
                "cost_ceiling_micro": int(round(cost_usd * 1_000_000)) or None,
                "split": {"rsi": 50, "seller": 10, "org": 40},
                "pricing_version": "stub",
                "capped": True,
            }
            rounds[round_id] = budget
            store["calls"].setdefault(round_id, {})
            save(store)
            out_json(budget)
            return 0
        sys.stderr.write(f"harness: no round {round_id}\n")
        return 1
    budget = rounds.get(round_id)
    if not budget:
        out_json({"ok": False, "reason": "no_round", "detail": f"no round {round_id}"})
        return 2
    calls = store["calls"].setdefault(round_id, {})
    if not budget.get("capped", True):
        if sub == "reserve":
            out_json({
                "ok": False,
                "reason": "replay_only",
                "detail": f"round {round_id} has no declared cap — it is replay-only",
                "replay_only": True,
            })
            return 2
        if sub == "settle":
            out_json({"ok": False, "reason": "replay_only", "detail": f"round {round_id} is replay-only"})
            return 2
    share = budget["split"].get("rsi", 0) / 100.0
    token_cap = int((budget["token_cap"] or 0) * share)
    cost_cap = int((budget["cost_ceiling_micro"] or 0) * share)
    if sub == "reserve":
        call = opts.get("--call")
        if call in calls and calls[call]["status"] in ("reserved", "settled"):
            out_json({
                "ok": False,
                "reason": "already_reserved",
                "detail": f"call {call} is already reserved",
                "reservation": None,
            })
            return 2
        committed_tokens = sum(
            c.get("tokens", 0) for c in calls.values() if c["status"] in ("reserved", "settled")
        )
        requested = int(opts.get("--tokens", 0) or 0)
        if committed_tokens + requested > token_cap:
            out_json({
                "ok": False,
                "reason": "over_budget",
                "detail": f"tokens: session rsi has {committed_tokens} committed of its 50% share {token_cap}; {requested} requested",
                "reservation": None,
            })
            return 2
        calls[call] = {
            "call_id": call,
            "candidate": opts.get("--candidate", ""),
            "run": opts.get("--run", ""),
            "status": "reserved",
            "tokens": requested,
            "cost_micro": 0,
            "reservation": f"R-{call}",
            "seen_events": [],
        }
        save(store)
        out_json({
            "ok": True,
            "reason": "reserved",
            "reservation": {"reservation": f"R-{call}", "call_id": call, "estimate_tokens": requested},
        })
        return 0
    if sub == "settle":
        call = opts.get("--call")
        state = calls.get(call)
        if not state:
            out_json({"ok": False, "reason": "no_reservation", "detail": f"call {call} was never reserved"})
            return 2
        event_id = opts.get("--event-id", "")
        usage = {
            "input": int(opts.get("--input", 0) or 0),
            "output": int(opts.get("--output", 0) or 0),
            "cache_read": int(opts.get("--cache-read", 0) or 0),
            "cache_write": int(opts.get("--cache-write", 0) or 0),
        }
        if event_id and event_id in state["seen_events"]:
            out_json({"ok": True, "reason": "duplicate", "settlement": state.get("settlement"), "call": state})
            return 0
        cost = pricing_cost(usage)
        if event_id:
            state["seen_events"].append(event_id)
        state["status"] = "settled"
        state["tokens"] = usage["input"] + usage["output"]
        state["cost_micro"] = max(cost, state.get("cost_micro", 0))
        state["settlement"] = {
            "call_id": call,
            "usage": usage,
            "cost_micro": cost,
            "cost_kind": "estimate",
            "event_id": event_id,
        }
        save(store)
        out_json({"ok": True, "reason": "settled", "settlement": state["settlement"], "call": {
            "call_id": call, "status": "settled", "cost_micro": state["cost_micro"],
            "usage": usage, "event_id": event_id,
        }})
        return 0
    if sub == "release":
        target = opts.get("--target")
        state = calls.get(target)
        if state and state["status"] == "reserved":
            state["status"] = "released"
            state["tokens"] = 0
            save(store)
        out_json({"ok": True, "reason": "released", "call": state or {"call_id": target, "status": "released"}})
        return 0
    if sub == "reconcile":
        settled = [c for c in calls.values() if c["status"] == "settled"]
        reserved = [c for c in calls.values() if c["status"] == "reserved"]
        committed = sum(c["tokens"] for c in settled) + sum(c["tokens"] for c in reserved)
        cost = sum(c["cost_micro"] for c in settled)
        held_tokens = sum(c["tokens"] for c in reserved)
        effective = store["effective"].get(round_id, [])
        calls_out = [
            {
                "call_id": c["call_id"],
                "candidate": c.get("candidate", ""),
                "run": c.get("run", ""),
                "status": c["status"],
                "tokens": c["tokens"],
                "cost_micro": c["cost_micro"],
                "event_id": (c.get("settlement") or {}).get("event_id", ""),
            }
            for c in calls.values()
        ]
        out_json({
            "round": round_id,
            "capped": budget.get("capped", True),
            "token_cap": budget["token_cap"],
            "cost_ceiling_micro": budget["cost_ceiling_micro"],
            "sessions": [{
                "session": "rsi",
                "token_cap": token_cap,
                "cost_ceiling_micro": cost_cap,
                "settled_calls": len(settled),
                "reserved_calls": len(reserved),
            }],
            "calls": calls_out,
            "committed_tokens": committed,
            "committed_cost_micro": cost,
            "held_tokens": held_tokens,
            "held_cost_micro": 0,
            "settled_calls": len(settled),
            "reserved_calls": len(reserved),
            "effective_deliveries": len(effective),
            "cost_per_effective_micro": (cost // len(effective)) if effective else None,
            "over_budget": False,
            "dedupe": {"raw_events": len(settled), "unique_calls": len(calls), "duplicate_events": 0, "findings": []},
        })
        return 0
    sys.stderr.write(f"stub: economics {sub} unsupported\n")
    return 1


def asks_path(task_id):
    return HOME / "engineers/default/tasks" / task_id / "asks.json"


def write_asks(task_id, asks):
    path = asks_path(task_id)
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps({"asks": asks}, indent=2))


def handle_ask(args, opts, positional, store, cfg):
    sub = positional[1] if len(positional) > 1 else ""
    if sub == "send":
        ask_id = positional[2]
        for task_id, task in store["tasks"].items():
            for ask in task.get("asks", []):
                if ask["id"] == ask_id:
                    ask["status"] = "asked"
                    ask["sent"] = {"at": now(), "channel": opts.get("--channel", "")}
                    write_asks(task_id, task["asks"])
                    save(store)
                    say(f"{ask_id} [asked] — human")
                    return 0
        sys.stderr.write(f"harness: no ask {ask_id}\n")
        return 1
    sys.stderr.write(f"stub: ask {sub} unsupported\n")
    return 1


def handle_rsi(args, opts, positional, store, cfg):
    sub = positional[1] if len(positional) > 1 else ""
    candidate_dir = Path(positional[2]) if len(positional) > 2 else None
    manifest = {}
    if candidate_dir and (candidate_dir / "manifest.json").is_file():
        manifest = json.loads((candidate_dir / "manifest.json").read_text())
    candidate_id = manifest.get("id", "")
    behaviors = store.get("behaviors", cfg)
    if sub == "check":
        fail = candidate_id in behaviors.get("check_fail", [])
        if fail or not manifest:
            say("harness: file outside the allowed scope: docs/configuration.md is not matched by allowed_paths [rust/src/brief.rs]")
            return 1
        say(f"ok {candidate_id} host=stub targets=1 bad=1 good=1")
        return 0
    if sub == "pr":
        out = opts.get("--out", "")
        source = manifest.get("source", {})
        text = (
            f"# RSI candidate {candidate_id}: {manifest.get('hypothesis', '')}\n\n"
            "> Draft produced by `harness rsi pr` for human review. harness does not push, merge or adopt.\n\n"
            f"- Base: `{source.get('base_sha', '')}`\n"
            f"- Candidate: `{source.get('candidate_sha', '')}`\n"
            f"- Diff sha256: `{source.get('diff_sha256', '')}`\n\n"
            f"## Hypothesis\n\n{manifest.get('hypothesis', '')}\n"
        )
        if out:
            Path(out).write_text(text)
            say(f"wrote PR draft {out}")
        else:
            say(text)
        return 0
    if sub == "adopt":
        # The focused task is the newest active task (task new focuses it), like the real binary.
        active = [t["id"] for t in store["tasks"].values() if t["state"] == "active"]
        task_id = active[-1] if active else next(iter(store["tasks"].keys()), "")
        ask_id = "Q-stub-" + hashlib.sha1((candidate_id + str(len(store["calls"]))).encode()).hexdigest()[:8]
        source = manifest.get("source", {})
        what = f"RSI source candidate {candidate_id} (source:rust/src/brief.rs): review base {source.get('base_sha','')[:12]} → candidate {source.get('candidate_sha','')[:12]}"
        for task in store["tasks"].values():
            if task["id"] == task_id:
                task.setdefault("asks", []).append({
                    "id": ask_id,
                    "what": what,
                    "who": "owner",
                    "needed_for": "rsi-adopt-source",
                    "why": manifest.get("hypothesis", ""),
                    "status": "draft",
                    "sent": None,
                    "answer": None,
                })
                write_asks(task_id, task["asks"])
        save(store)
        say(f"adopted prep for {candidate_id}")
        say(f"  · owner-decision ask {ask_id} filed for source:rust/src/brief.rs (task {task_id}); harness did not write main and did not merge")
        say("owner decision still required — harness did not write the base branch and did not merge")
        return 2
    if sub == "rollback":
        say(f"rollback demo for {candidate_id}")
        say("base tree 127186a338bbc72ab4299608c30b1e083a02e837 / reverted tree 127186a338bbc72ab4299608c30b1e083a02e837 — restored (identical)")
        return 0
    if sub == "compare":
        plan = json.loads(Path(opts["--plan"]).read_text())
        out = Path(opts["--out"])
        out.mkdir(parents=True, exist_ok=True)
        cand_arm = next(a for a in plan["arms"] if a["label"] == "candidate")
        expect = next(c for c in plan["comparisons"] if c["kind"] != "aa")["expect"]
        # The plan names the candidate; no candidate argument is passed to `rsi compare`.
        decision = next((value for name, value in behaviors.get("compare", {}).items()
                         if name in json.dumps(plan)), "candidate-better")
        if isinstance(decision, list):  # one per attempt: compare, compare-2, ...
            tail = out.name.rpartition("-")[2]
            decision = decision[min(int(tail) if tail.isdigit() else 1, len(decision)) - 1]
        runs = []
        for arm in plan["arms"]:
            for n in range(1, plan["runs"] + 1):
                runs.append({
                    "run_id": f"{arm['label']}-{n}",
                    "arm": arm["label"],
                    "run": n,
                    "tokens_known": True,
                    "usage": {"input": 3000, "output": 300, "cache_read": 0, "cache_write": 0},
                    "tokens_total": 3300,
                    "cost_usd": 0.0135,
                    "task_done": arm["label"] == "candidate" and decision == "candidate-better",
                    "completed": True,
                    "wall_s": 0.5,
                    "stop_refusals": 0,
                })
        item_status = "improved" if decision == "candidate-better" else "same"
        delta = 1.0 if decision == "candidate-better" else 0.0
        base_rate = 0.0 if decision == "candidate-better" else 1.0
        cand_rate = base_rate + delta
        expect_holds = (expect["direction"] == "up" and decision == "candidate-better") or (
            expect["direction"] == "not-up" and decision != "candidate-better"
        )
        report = {
            "schema": "harness.rsi.compare.report/v1",
            "plan_id": plan["id"],
            "hypothesis": plan["hypothesis"],
            "runs": runs,
            "arms": [],
            "noise": {"available": True, "flipped_items": []},
            "comparisons": [
                {"id": "aa", "kind": "aa", "decision": "no-difference"},
                {
                    "id": "candidate",
                    "kind": "known-fix",
                    "decision": decision,
                    "expectation": {
                        "item": expect["item"],
                        "direction": expect["direction"],
                        "holds": expect_holds,
                        "detail": "stub expectation",
                    },
                    "items": [
                        {
                            "id": "D1",
                            "status": item_status,
                            "baseline": {"rate": base_rate, "passed": int(base_rate)},
                            "candidate": {"rate": cand_rate, "passed": int(cand_rate)},
                            "delta": delta,
                        }
                    ],
                    "outcomes": [
                        {"outcome": "task_done", "status": item_status, "baseline_rate": base_rate, "candidate_rate": cand_rate, "delta": delta}
                    ],
                },
            ],
            "adoption": {"auto": False},
        }
        (out / "report.json").write_text(json.dumps(report, indent=2))
        say(f"report: {out / 'report.json'}")
        return 0 if expect_holds and decision != "reverify" else 2
    if sub == "reverify":
        out = Path(opts["--out"])
        out.mkdir(parents=True, exist_ok=True)
        decision = behaviors.get("reverify", {}).get(candidate_id, "accept")
        usage_path = HOME / "engineers/default/rsi-reverify/usage.json"
        try:
            usage = json.loads(usage_path.read_text())
        except (OSError, ValueError):
            usage = {"uses": {}, "history": []}
        fold = "fold-a"
        if usage["uses"].get("fold-a", 0) >= 2:
            fold = "fold-b"
        ok = decision == "accept"
        screens = [
            {"id": "hardcoding", "status": "pass", "detail": "stub"},
            {"id": "skip-verification", "status": "pass", "detail": "stub"},
            {"id": "human-burden", "status": "pass", "detail": "stub"},
        ]
        reasons = ["mean quality gain 4.00 >= pre-declared min_gain 2.00"] if ok else [
            f"counterexample screen hardcoding hit: stub rejection for {candidate_id}"
        ]
        report = {
            "schema": "harness.rsi.reverify.report/v1",
            "candidate": candidate_id,
            "fold": fold,
            "repeats": 2,
            "min_gain": 2.0,
            "quality": {"base_mean": 3.0, "candidate_mean": 7.0 if ok else 4.0, "mean_delta": 4.0 if ok else 1.0, "min_gain": 2.0},
            "noise": {"delta_spread": 0.0, "stderr": 0.0, "flips": 0},
            "screens": screens,
            "build": {"base_seconds": 0.1, "candidate_seconds": 0.1},
            "extra_cost": {"seconds_mean_per_pair": 0.0, "grader_invocations": 28, "base_seconds_total": 0.0, "candidate_seconds_total": 0.0},
            "verdict": {"decision": decision, "reasons": reasons, "evidence": [f"E-stub-{candidate_id}"]},
            "rotation": {"fold": fold, "uses": usage["uses"].get(fold, 0) + 1, "next_fold": fold},
        }
        (out / "report.json").write_text(json.dumps(report, indent=2))
        (out / "proposer-summary.json").write_text(json.dumps({"schema": "harness.rsi.reverify.summary/v1", "verdict": {"decision": decision}}, indent=2))
        usage["uses"][fold] = usage["uses"].get(fold, 0) + 1
        usage_path.parent.mkdir(parents=True, exist_ok=True)
        usage_path.write_text(json.dumps(usage, indent=2))
        say(f"rsi reverify: {candidate_id} — {decision} (fold {fold})")
        return 0 if ok else 2
    sys.stderr.write(f"stub: rsi {sub} unsupported\n")
    return 1


def main():
    args = sys.argv[1:]
    # The root's -C/--cwd is stripped before parsing, like the real binary.
    stripped = []
    i = 0
    while i < len(args):
        if args[i] == "-C" and i + 1 < len(args):
            i += 2
            continue
        stripped.append(args[i])
        i += 1
    args = stripped
    flags, opts, positional = parse(args)
    if not positional:
        say("stub harness")
        return 0
    store = load()
    cfg = config()
    store["calls_log"].append({"argv": sys.argv[1:], "at": now()})
    save(store)
    top = positional[0]
    if top == "setup":
        path = HOME / "engineers/default/engineer.toml"
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text('[engineer]\nid = "rsi-005"\n')
        return 0
    if top == "task":
        return handle_task(args, opts, positional, store, cfg)
    if top == "economics":
        return handle_economics(args, opts, positional, store, cfg, flags)
    if top == "ask":
        return handle_ask(args, opts, positional, store, cfg)
    if top == "rsi":
        return handle_rsi(args, opts, positional, store, cfg)
    if top == "evolve" and positional[1:2] == ["queue"]:
        # RSI-015: a test may supply a real-shaped queue snapshot (`queue`) and the real
        # `evolve queue --timing FILE --json` output (`queue_timing`) in the stub config. With no
        # snapshot the empty queue is served, as before.
        if "--timing" in opts:
            if isinstance(cfg.get("queue_timing"), dict):
                out_json(cfg["queue_timing"])
                return 0
            if isinstance(cfg.get("queue"), dict):
                out_json(cfg["queue"])
                return 0
        if isinstance(cfg.get("queue"), dict):
            out_json(cfg["queue"])
            return 0
        if "--timing" in opts:
            sys.stderr.write("stub: no queue_timing snapshot in rsi-005-stub.json\n")
            return 1
        out_json({"ranked": [], "suppressed": []})
        return 0
    if top == "checkpoint":
        return 0
    if top == "dod" and positional[1] == "attest":
        task_id = opts.get("-t") or opts.get("--task")
        task = store["tasks"].get(task_id)
        if task:
            for item in task["dod"]:
                if item["id"] == positional[2]:
                    item["status"] = "attested"
                    item["evidence"] = opts.get("--evidence", "")
            task["checkpointed"] = True
            save(store)
            say(f"attested {positional[2]}")
        return 0
    if top == "done":
        task_id = opts.get("-t") or opts.get("--task")
        task = store["tasks"].get(task_id)
        if not task:
            return 1
        if any(item["status"] != "attested" for item in task["dod"]):
            say("Not done: items open")
            return 2
        task["state"] = "done"
        task["summary"] = opts.get("--summary", "")
        save(store)
        say(f"DONE {task_id} — {task['summary']}")
        return 0
    sys.stderr.write(f"stub: unsupported command {top}\n")
    return 1


if __name__ == "__main__":
    try:
        code = main()
    except SystemExit:
        raise
    except Exception as error:  # noqa: BLE001 - surface stub errors as a failing CLI call
        sys.stderr.write(f"stub error: {error}\n")
        code = 1
    exit_with(code)

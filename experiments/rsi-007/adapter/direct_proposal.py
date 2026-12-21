#!/usr/bin/env python3
"""Direct proposal arm (RSI-007): one model playbook edit from the baseline evidence.

The direct-proposal baseline of the comparison is a single proposal step — the same reflection
prompt and output schema Gear's ACE uses (`ACE.proposer`, a `gear.core.Meta`), the same baseline
evidence (task cards + pass/fail + the last words of failed attempts), the same model and the
same budget — applied once with Gear's `MergePlaybook`, then evaluated once on the same batch.
There is no search loop: one meta call, one candidate evaluation.

  direct_proposal.py --out DIR --batch BATCH.json --baseline-report REPORT.json ...
"""
from __future__ import annotations

import argparse
import json
import os
import subprocess
import sys
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))

from common import atomic_json, rsi_check, sha256_text, unified_diff, write_candidate  # noqa: E402
from evals import copy_evidence_meta, evaluate_playbook, gear_evidence_set  # noqa: E402
from gear_ace_adapter import (  # noqa: E402
    ENGINE_BUILTIN,
    ENGINE_GEAR,
    GEAR_PIN,
    batch_tasks,
    builtin_apply_delta,
    emit_candidate,
    fixture_eval,
    playbook_body,
    with_front_matter,
)


def apply_delta(base_body: str, delta: dict, merger) -> str:
    """Apply a Gear ACE playbook delta with Gear's own MergePlaybook (stable entry IDs)."""
    from gear.core._json import json_value
    from gear.memory.playbook import PlaybookDelta, PlaybookEntry, PlaybookInput

    existing = ()
    additions = tuple(PlaybookEntry.create(text) for text in delta.get("add") or [])
    replaces = tuple(PlaybookEntry(**item) for item in delta.get("replace") or [])
    removes = tuple(delta.get("remove") or [])
    entries = merger(PlaybookInput(existing, PlaybookDelta(additions, replaces, removes)))
    instructions = "\n".join("- " + entry.text for entry in entries)
    text = base_body.rstrip() + "\n\n## Learned playbook\n" + instructions + "\n"
    return text, json_value([{"id": e.id, "text": e.text, "helpful": e.helpful, "harmful": e.harmful} for e in entries])


def reflect_once(args, prompt: str, schema: dict, meta_input: dict, call_dir: Path) -> tuple[dict, dict]:
    """One headless reflection call (the direct proposal)."""
    full_prompt = (
        "You are the playbook curator of an ACE loop (Gear). Read the JSON input and return only JSON.\n"
        f"{prompt}\n\nInput:\n{json.dumps(meta_input, ensure_ascii=False)}\n"
    )
    call_dir.mkdir(parents=True, exist_ok=True)
    (call_dir / "prompt.txt").write_text(full_prompt, encoding="utf-8")
    (call_dir / "home").mkdir(exist_ok=True)
    import shutil
    claude = args.claude if os.path.sep in args.claude else (shutil.which(args.claude) or args.claude)
    env = {
        "PATH": f"{Path(claude).resolve().parent}:/usr/bin:/bin:/usr/sbin:/sbin",
        "HOME": str(call_dir / "home"), "HARNESS_HOME": str(call_dir / "home/.harness"),
        "LANG": "en_US.UTF-8", "TZ": "UTC",
    }
    for name in ("ANTHROPIC_BASE_URL", "ANTHROPIC_AUTH_TOKEN"):
        if os.environ.get(name):
            env[name] = os.environ[name]
    started = time.time()
    proc = subprocess.run(
        [claude, "-p", full_prompt, "--bare", "--model", args.model, "--tools", "",
         "--no-session-persistence", "--max-turns", "2", "--output-format", "json",
         "--max-budget-usd", f"{args.meta_budget:.2f}", "--json-schema", json.dumps(schema)],
        cwd=str(call_dir), env=env, stdin=subprocess.DEVNULL, capture_output=True, text=True,
        timeout=args.meta_timeout_s,
    )
    wall = round(time.time() - started, 1)
    envelope = {}
    for line in proc.stdout.splitlines():
        line = line.strip()
        if line.startswith("{"):
            try:
                envelope = json.loads(line)
            except ValueError:
                continue
    record = {
        "index": 1, "wall_s": wall, "exit": proc.returncode,
        "cost_usd": envelope.get("total_cost_usd"), "num_turns": envelope.get("num_turns"),
        "is_error": envelope.get("is_error"), "subtype": envelope.get("subtype"),
        "usage": envelope.get("usage"),
    }
    (call_dir / "response.json").write_text(json.dumps({"meta": record, "envelope": envelope}, indent=1), encoding="utf-8")
    if envelope.get("is_error"):
        raise RuntimeError(f"direct proposal call failed: {envelope.get('subtype')}")
    value = envelope.get("structured_output")
    if value is None and isinstance(envelope.get("result"), str):
        value = json.loads(envelope["result"])
    if not isinstance(value, dict) or not {"add", "replace", "remove"}.issubset(value):
        raise RuntimeError(f"direct proposal returned no playbook delta: {str(value)[:200]}")
    return {"add": list(value.get("add") or []), "replace": list(value.get("replace") or []),
            "remove": list(value.get("remove") or [])}, record


def baseline_evidence_for_prompt(batch: dict, baseline: dict) -> dict:
    """The evidence a curator sees: task cards and pass/fail + the last words of failed attempts.

    No hidden assertion, no start SHA, no reference fix: only what a task agent's run shows.
    """
    attempts = {a.get("task_id"): a for a in baseline.get("attempts") or []}
    tasks = []
    for task in batch["tasks"]:
        grade = next((g for g in baseline.get("grades") or [] if g["task_id"] == task["id"]), {})
        attempt = attempts.get(task["id"], {})
        tasks.append({
            "task_id": task["id"],
            "title": task["title"],
            "description": task["description"],
            "passed": bool(grade.get("passed")),
            "exit": attempt.get("exit"),
            "subtype": attempt.get("subtype"),
            "diff_stat": attempt.get("diff_stat", ""),
            "last_words": (attempt.get("last_text") or "")[-600:],
        })
    return {
        "prompt_path": "playbook.md",
        "current_prompt": "",
        "history": [],
        "playbook": [],
        "task_results": tasks,
    }


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", required=True)
    parser.add_argument("--batch", default=str(HERE.parent / "batch.json"))
    parser.add_argument("--playbook", default="")
    parser.add_argument("--baseline-report", required=True, help="report.json of the shared baseline evaluation")
    parser.add_argument("--repo", default="")
    parser.add_argument("--harness", required=True)
    parser.add_argument("--harness-home", default="")
    parser.add_argument("--user-home", default="")
    parser.add_argument("--claude", default="claude")
    parser.add_argument("--model", default="ccs-claude-openai--deepseek-v4.1-flash-1214[1m]")
    parser.add_argument("--budget", type=float, default=0.80)
    parser.add_argument("--meta-budget", type=float, default=0.10)
    parser.add_argument("--meta-timeout-s", type=int, default=120)
    parser.add_argument("--max-turns", type=int, default=40)
    parser.add_argument("--timeout-s", type=int, default=480)
    parser.add_argument("--parallel", type=int, default=3)
    parser.add_argument("--warm-target", default="")
    parser.add_argument("--cargo-home", default="")
    parser.add_argument("--run-id", default="rsi007")
    parser.add_argument("--label", default="rsi007-direct")
    parser.add_argument("--suite", default="rsi-007-exploration-3")
    parser.add_argument("--eval-mode", choices=["fixture", "real"], default="real")
    parser.add_argument("--fixture-delta", default="", help="offline fixture: JSON delta to use instead of a model call")
    args = parser.parse_args()

    args.out = Path(args.out).resolve()
    args.out.mkdir(parents=True, exist_ok=True)
    args.harness_home = Path(args.harness_home or (args.out / "harness-home")).resolve()
    args.user_home = Path(args.user_home or (args.out / "user-home")).resolve()
    args.harness_home.mkdir(parents=True, exist_ok=True)
    args.user_home.mkdir(parents=True, exist_ok=True)
    repo = Path(args.repo or Path(__file__).resolve().parents[3])
    playbook_path = Path(args.playbook) if args.playbook else repo / "rust/data/playbooks/testing.md"
    base_full = playbook_path.read_text(encoding="utf-8")
    base_body = playbook_body(base_full)
    batch = json.loads(Path(args.batch).read_text(encoding="utf-8"))
    baseline_report = json.loads(Path(args.baseline_report).read_text(encoding="utf-8"))
    baseline = baseline_report["baseline"]

    meta_input = baseline_evidence_for_prompt(batch, baseline)
    meta_input["current_prompt"] = base_body
    started = time.time()
    engine = ENGINE_GEAR
    if args.eval_mode == "fixture":
        # Offline fixture: a scripted delta, no model call and no Gear import required.
        if not args.fixture_delta:
            raise SystemExit("--eval-mode fixture needs --fixture-delta (a scripted delta JSON file)")
        delta = json.loads(Path(args.fixture_delta).read_text(encoding="utf-8"))
        meta_record = {"index": 1, "wall_s": 0.0, "exit": 0, "cost_usd": 0.0, "num_turns": 0,
                       "is_error": False, "subtype": "fixture", "usage": {}}
        (args.out / "meta").mkdir(parents=True, exist_ok=True)
        (args.out / "meta" / "call-1").mkdir(exist_ok=True)
        (args.out / "meta" / "call-1" / "prompt.txt").write_text(json.dumps(meta_input, indent=1), encoding="utf-8")
        try:
            from gear.memory.playbook import MergePlaybook
            new_body, entries = apply_delta(base_body, delta, MergePlaybook())
        except Exception:  # noqa: BLE001 — Gear not installed: builtin merge, same semantics
            engine = ENGINE_BUILTIN
            new_body, entries = builtin_apply_delta(base_body, delta)
    else:
        from gear.algorithms.ace import ACE
        from gear.memory.playbook import MergePlaybook

        algorithm = ACE(prompt_path="playbook.md")
        prompt, schema = algorithm.proposer.prompt, algorithm.proposer.schema
        delta, meta_record = reflect_once(args, prompt, schema, meta_input, args.out / "meta" / "call-1")
        new_body, entries = apply_delta(base_body, delta, MergePlaybook())
    after_full = with_front_matter(base_full, new_body)
    (args.out / "proposed-playbook.md").write_text(new_body, encoding="utf-8")

    if args.eval_mode == "fixture":
        from gear_ace_adapter import fixture_eval
        evaluation = fixture_eval(args, new_body, f"{args.label}-cand_1", args.out / "evals" / "cand_1")
    else:
        evaluation = evaluate_playbook(
            label=f"{args.label}-cand_1", playbook_text=new_body, work_root=args.out / "evals" / "cand_1",
            repo=repo, harness=args.harness, home=args.harness_home, user_home=args.user_home,
            batch_path=Path(args.batch), claude=args.claude, model=args.model, budget=args.budget,
            max_turns=args.max_turns, timeout_s=args.timeout_s, parallel=args.parallel,
            warm_target=args.warm_target, cargo_home=args.cargo_home, run_id=args.run_id,
        )
    wall_s = round(time.time() - started, 1)

    search_overhead = {
        "meta_calls": 1,
        "meta_cost_usd": round(meta_record.get("cost_usd") or 0.0, 4),
        "meta_wall_s": meta_record.get("wall_s") or 0.0,
        "meta_turns": meta_record.get("num_turns") or 0,
        "task_evaluations": 1,
        "candidates_proposed": 1,
    }
    added = list(delta.get("add") or [])
    hypothesis = "Direct proposal (one reflection call over the baseline evidence) edited the testing playbook" + (
        ": " + "; ".join(added)[:200] if added else ""
    )
    manifest = emit_candidate(
        args, candidate_id=f"cand_{args.run_id}_direct", hypothesis=hypothesis,
        playbook_after=after_full, base_full=base_full, baseline_eval=baseline["grades"],
        candidate_eval=evaluation["grades"], suite=args.suite,
        experiment={
            "mode": args.eval_mode, "simulated": args.eval_mode == "fixture", "arm": "direct-proposal",
            "engine": engine, "run_id": args.run_id, "gear_pin": GEAR_PIN, "delta": delta, "merged_entries": entries,
            "search_overhead": search_overhead,
            "baseline": {k: baseline.get(k) for k in ("passed", "total", "cost_usd", "tokens", "wall_s")},
            "candidate": {"passed": evaluation["passed"], "total": evaluation["total"],
                          "cost_usd": evaluation["cost_usd"], "tokens": evaluation["tokens"],
                          "wall_s": evaluation["wall_s"]},
        },
    )
    check = rsi_check(args.harness, args.harness_home, args.user_home, args.out / "candidate")
    all_ids = [g["evidence_id"] for g in baseline["grades"] + evaluation["grades"] if g.get("evidence_id")]
    copied = copy_evidence_meta(args.harness_home, all_ids, args.out / "evidence")
    report = {
        "schema": "harness.rsi007.report/v0", "mode": args.eval_mode, "simulated": args.eval_mode == "fixture",
        "arm": "direct-proposal", "engine": engine, "run_id": args.run_id, "manifest": manifest, "rsi_check": check,
        "baseline": baseline, "direct": evaluation, "meta_calls": [meta_record],
        "search_overhead": search_overhead, "delta": delta, "wall_s": wall_s,
        "evidence_copied": copied, "playbook_after_sha256": sha256_text(after_full),
    }
    atomic_json(args.out / "report.json", report)
    print(json.dumps({
        "arm": "direct-proposal", "simulated": args.eval_mode == "fixture",
        "baseline": f"{baseline['passed']}/{baseline['total']}",
        "candidate": f"{evaluation['passed']}/{evaluation['total']}",
        "search_overhead": search_overhead, "rsi_check": check,
    }, indent=1))
    return 0 if check["ok"] else 1


if __name__ == "__main__":
    raise SystemExit(main())

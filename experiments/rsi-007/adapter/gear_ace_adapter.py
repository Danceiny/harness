#!/usr/bin/env python3
"""Gear ACE adapter (RSI-007): drive the real `gear.algorithms.ace.ACE` state machine in an
external process and let harness validate the candidate it nominates.

Two modes, same Gear code path (`ACE.step` from rsi-gear v0.2.5, pinned by tag and file hashes):

  --mode real      Real task runs on the replay seeds (headless `claude -p`, hidden acceptance
                   graded through `harness prove`). Costs real model money.
  --mode fixture   Offline fixture: three toy checks over the playbook text (fixture_grade.py),
                   no network, no model call, no cargo build. SIMULATED — labelled so in every
                   output; never presented as a measured result.
  --mode fallback  What the adapter does when Gear cannot be imported or the ACE loop fails:
                   keep the baseline playbook as the candidate, record the failure as
                   external:rsi-007/..., and still emit a manifest `harness rsi check` accepts.

The core harness CLI is untouched: Gear is a Python package imported here, outside the Rust
binary, and the only thing this script hands to harness is a candidate directory
(manifest.json + playbook.md + candidate.diff).

Standard library only (plus the pinned Gear package when available).
"""
from __future__ import annotations

import argparse
import hashlib
import json
import os
import shutil
import subprocess
import sys
import time
from dataclasses import replace
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))

from common import (  # noqa: E402
    HANG_SECONDS,
    atomic_json,
    pick_evidence,
    rsi_check,
    run_prove,
    sha256_file,
    sha256_text,
    unified_diff,
    write_candidate,
)
from evals import (  # noqa: E402
    copy_evidence_meta,
    evaluate_playbook,
    gear_evidence_set,
    read_effect_page,
)

GEAR_PIN = {
    "package": "rsi-gear",
    "version": "0.2.5",
    "tag": "v0.2.5",
    "commit": "cb89ebaf8602b613682d41e501d3e549246b8e1c",
    "npm_tarball_sha256": "62d61461d55fb6ce88fddf78856f087d6e7b27092dbc0deaa6a956c7fef63efc",
    "ace_py_sha256": "fd788dc2af7119de20cc23ab4a0b338ba6e612644c1ae5b2a4ba843a090dbae6",
    "playbook_py_sha256": "ef3e543008b4dc03346ab8bc7f79fe2622240d9d9dafb03eb05e65f1f2a68d0f",
}

FIXTURE_DELTAS = [
    ["Make the minimal edit before reading further."],
    ["Run one narrow test."],
    ["Close with a two-sentence summary."],
]

# Which engine produced an ACE-shaped run: the pinned Gear ACE state machine, or the builtin
# pure-stdlib stand-in used by the offline fixture when Gear is not installed.
ENGINE_GEAR = "gear-0.2.5"
ENGINE_BUILTIN = "builtin-fixture"


def builtin_entry_id(text: str) -> str:
    payload = json.dumps({"text": text, "metadata": None}, sort_keys=True, separators=(",", ":"))
    return "entry_" + hashlib.sha256(payload.encode("utf-8")).hexdigest()


def builtin_apply_delta(base_body: str, delta: dict, existing: list[dict] | None = None) -> tuple[str, list[dict]]:
    """Offline stand-in for Gear's MergePlaybook + ACE rendering (no Gear import).

    Same semantics the fixture touches: stable entry ids, add/replace/remove, entries sorted by
    id, playbook = base body + a `## Learned playbook` list. Used ONLY by --mode fixture when
    Gear is not importable; the run is labelled simulated / builtin-fixture.
    """
    entries = {item["id"]: item["text"] for item in (existing or [])}
    for text in delta.get("add") or []:
        entries.setdefault(builtin_entry_id(text), text)
    for item in delta.get("replace") or []:
        entries[item["id"]] = item["text"]
    for name in delta.get("remove") or []:
        entries.pop(name, None)
    ordered = [{"id": eid, "text": entries[eid], "helpful": 0, "harmful": 0} for eid in sorted(entries)]
    instructions = "\n".join("- " + item["text"] for item in ordered)
    text = base_body.rstrip() + "\n\n## Learned playbook\n" + instructions + "\n"
    return text, ordered


def builtin_fixture_ace(args, base_full: str, base_body: str, baseline: dict) -> dict:
    """Pure-stdlib stand-in for the Gear ACE loop, used by --mode fixture when Gear is absent.

    Same shape as the real loop (baseline -> per round: propose a scripted delta -> merge entries
    -> evaluate -> keep only if strictly better -> nominate) with no Gear import and no model
    call. Every output is marked simulated / builtin-fixture; it is never presented as a
    measured Gear run.
    """
    entries: list[dict] = []
    evaluations: dict[str, dict] = {"anchor": baseline}
    rounds: list[dict] = []
    current_id, current_eval = "anchor", baseline
    started = time.time()
    for index in range(max(1, args.rounds)):
        delta = {"add": list(FIXTURE_DELTAS[min(index, len(FIXTURE_DELTAS) - 1)]), "replace": [], "remove": []}
        text, entries_next = builtin_apply_delta(base_body, delta, entries)
        cid = f"cand_{index + 1}"
        work = args.out / "evals" / cid
        evaluation = fixture_eval(args, text, f"{args.label}-{cid}", work)
        (work / "playbook.txt").write_text(text, encoding="utf-8")
        evaluations[cid] = evaluation
        rounds.append({
            "round": index, "candidate": cid, "playbook_sha256": sha256_text(text),
            "diff": unified_diff(base_body, text, "rust/data/playbooks/testing.md"),
            "delta": delta,
        })
        if evaluation["passed"] > current_eval["passed"]:
            current_id, current_eval, entries = cid, evaluation, entries_next
    nominee = current_id if current_id != "anchor" else "anchor"
    return {
        "engine": ENGINE_BUILTIN,
        "terminal": "nominate" if nominee != "anchor" else "stop",
        "nominee": nominee,
        "outcome": None,
        "rounds": rounds,
        "evaluations": evaluations,
        "meta_calls": 0,
        "wall_s": round(time.time() - started, 1),
    }


def gear_import_ok() -> tuple[bool, str]:
    try:
        import gear  # noqa: F401
        from gear.algorithms.ace import ACE  # noqa: F401
        from gear.memory.playbook import MergePlaybook  # noqa: F401
        return True, ""
    except Exception as exc:  # noqa: BLE001 — any import failure is the fallback path
        return False, f"{type(exc).__name__}: {exc}"


def pinned_gear_problems(gear_python_root: Path | None) -> list[str]:
    if gear_python_root is None:
        return []
    problems = []
    for rel, key in (("gear/algorithms/ace.py", "ace_py_sha256"), ("gear/memory/playbook.py", "playbook_py_sha256")):
        path = gear_python_root / rel
        if not path.is_file():
            problems.append(f"missing {rel}")
        elif sha256_file(path) != GEAR_PIN[key]:
            problems.append(f"{rel} sha256 differs from the pinned {GEAR_PIN['tag']}")
    return problems


def playbook_body(full_text: str) -> str:
    """The playbook text without front matter: what a task agent is given."""
    if full_text.startswith("---\n"):
        end = full_text.find("\n---\n", 4)
        if end != -1:
            return full_text[end + len("\n---\n"):]
    return full_text


def with_front_matter(base_full: str, body: str) -> str:
    """Reattach the playbook's front matter to an ACE-edited body (ACE edits the body only)."""
    if base_full.startswith("---\n"):
        end = base_full.find("\n---\n", 4)
        if end != -1:
            return base_full[: end + len("\n---\n")] + body
    return body


def batch_tasks(args) -> list[dict]:
    return json.loads(Path(args.batch).read_text(encoding="utf-8"))["tasks"]


# --- evidence evaluation (fixture or real) -----------------------------------------------------


def fixture_eval(args, playbook_text: str, label: str, work_root: Path) -> dict:
    """Three toy checks recorded through `harness prove` — SIMULATED, no model, no cargo."""
    work_root.mkdir(parents=True, exist_ok=True)
    text_path = work_root / "playbook.txt"
    text_path.write_text(playbook_text, encoding="utf-8")
    grades = []
    for index, task in enumerate(batch_tasks(args)):
        prove = run_prove(
            args.harness, args.harness_home, args.user_home, f"{label}-{index + 1}-{task['id']}",
            [sys.executable, str(HERE / "fixture_grade.py"), "--playbook", str(text_path), "--task", task["id"]],
            out=work_root, timeout_s=HANG_SECONDS,
        )
        grades.append({
            "task_id": task["id"], "seed": "fixture", "evidence_id": prove["evidence_id"],
            "passed": prove["passed"], "exit_code": prove["exit_code"], "wall_s": prove["wall_s"],
        })
    passed = sum(1 for g in grades if g["passed"])
    return {
        "label": label,
        "playbook_sha256": sha256_text(playbook_text),
        "attempts": [],
        "grades": grades,
        "passed": passed,
        "total": len(grades),
        "score": passed / len(grades),
        "cost_usd": 0.0,
        "tokens": {"input": 0, "cache_read": 0, "output": 0},
        "wall_s": round(sum(g["wall_s"] for g in grades), 2),
        "simulated": True,
    }


def build_evaluator(args, playbook_text: str, label: str, work_root: Path) -> dict:
    if args.eval_mode == "fixture":
        return fixture_eval(args, playbook_text, label, work_root)
    if args.eval_mode == "real":
        return evaluate_playbook(
            label=label, playbook_text=playbook_text, work_root=work_root, repo=Path(args.repo),
            harness=args.harness, home=args.harness_home, user_home=args.user_home,
            batch_path=Path(args.batch), claude=args.claude, model=args.model, budget=args.budget,
            max_turns=args.max_turns, timeout_s=args.timeout_s, parallel=args.parallel,
            warm_target=args.warm_target, cargo_home=args.cargo_home, run_id=args.run_id,
        )
    raise SystemExit(f"unknown mode {args.mode}")


# --- the Gear ACE loop -------------------------------------------------------------------------


def reflect_meta(args, meta_input: dict, index: int) -> dict:
    """One reflection call: Gear's ACE prompt + schema, answered by a headless model call."""
    if args.mode == "fixture":
        # Offline fixture reflection: a scripted curator that adds one entry per round.
        entries = FIXTURE_DELTAS[min(index, len(FIXTURE_DELTAS) - 1)]
        return {"add": list(entries), "replace": [], "remove": []}
    prompt = (
        "You are the playbook curator of an ACE loop (Gear). Read the JSON input and return only JSON.\n"
        f"{meta_input['prompt']}\n\nInput:\n{json.dumps(meta_input['data'], ensure_ascii=False)}\n"
    )
    call_dir = args.out / "meta" / f"call-{index + 1}"
    call_dir.mkdir(parents=True, exist_ok=True)
    (call_dir / "prompt.txt").write_text(prompt, encoding="utf-8")
    (call_dir / "home").mkdir(exist_ok=True)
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
        [claude, "-p", prompt, "--bare", "--model", args.model, "--tools", "",
         "--no-session-persistence", "--max-turns", "2", "--output-format", "json",
         "--max-budget-usd", f"{args.meta_budget:.2f}", "--json-schema", json.dumps(meta_input["schema"])],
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
        "index": index + 1, "wall_s": wall, "exit": proc.returncode,
        "cost_usd": envelope.get("total_cost_usd"), "num_turns": envelope.get("num_turns"),
        "is_error": envelope.get("is_error"), "subtype": envelope.get("subtype"),
        "usage": envelope.get("usage"),
    }
    (call_dir / "response.json").write_text(json.dumps({"meta": record, "envelope": envelope}, indent=1), encoding="utf-8")
    args.meta_records.append(record)
    if envelope.get("is_error"):
        raise RuntimeError(f"meta call {index + 1} failed: {envelope.get('subtype')}")
    value = envelope.get("structured_output")
    if value is None and isinstance(envelope.get("result"), str):
        value = json.loads(envelope["result"])
    if not isinstance(value, dict) or not {"add", "replace", "remove"}.issubset(value):
        raise RuntimeError(f"meta call {index + 1} returned no playbook delta: {str(value)[:200]}")
    return {"add": list(value.get("add") or []), "replace": list(value.get("replace") or []),
            "remove": list(value.get("remove") or [])}


def run_ace_loop(args, base_full: str, base_body: str, shared_baseline: dict | None = None) -> dict:
    """Drive the real Gear ACE algorithm; every effect is executed by this adapter.

    Effects Gear's ACE asks for and how the adapter answers them:
      execute    baseline / candidate evaluation -> real task runs or fixture checks
      read       the current playbook text -> ReadArtifact page
      meta       reflect + curate -> one headless model call with Gear's own prompt and schema
      candidate  apply the playbook edit -> materialize the new playbook text
    """
    from gear.algorithms.ace import ACE
    from gear.canonical import digest
    from gear.core import CallResult, CandidateRef, Results, StateTree
    from gear.evaluation.tasks import Task
    from gear.search.api import SearchView

    tasks = [t["id"] for t in batch_tasks(args)]
    run_id = args.run_id
    anchor_digest = digest({"files": {"playbook.md": base_body}})
    anchor = CandidateRef(run_id, "anchor", anchor_digest)
    budget = {"repetitions": 1, "rounds": args.rounds, "candidates_remaining": args.rounds}
    view = SearchView(
        run_id, 0, args.seed, tuple(Task(t, "harness") for t in tasks), (anchor,), Results(()),
        budget, anchor, None, None, None, (), (),
    )
    algorithm = ACE(prompt_path="playbook.md")
    state = StateTree()
    playbooks: dict[str, str] = {"anchor": base_body}
    evaluations: dict[str, dict] = {}
    if shared_baseline is not None:
        # Gear's ACE asks for an anchor evaluation first; reuse the shared baseline instead of
        # running the same baseline task attempts a second time.
        evaluations["anchor"] = shared_baseline
    rounds: list[dict] = []
    current_candidate = "anchor"
    meta_calls = 0
    last_delta: dict = {"add": [], "replace": [], "remove": []}
    started = time.time()
    events_path = args.out / "ace-events.jsonl"
    events_path.parent.mkdir(parents=True, exist_ok=True)
    events_fh = open(events_path, "w", encoding="utf-8")

    def log_event(event: dict) -> None:
        events_fh.write(json.dumps(event, ensure_ascii=False) + "\n")
        events_fh.flush()

    try:
        for step in range(4 * args.rounds + 8):
            decision = algorithm.step(view, state)
            log_event({"step": step, "reason": decision.reason,
                       "calls": [[c.key, c.effect["kind"]] for c in decision.calls],
                       "terminal": None if decision.terminal is None else decision.terminal.kind})
            if decision.terminal is not None:
                nominee = decision.terminal.candidate.candidate_id if decision.terminal.candidate else None
                return {
                    "engine": ENGINE_GEAR,
                    "terminal": decision.terminal.kind,
                    "nominee": nominee,
                    "outcome": decision.terminal.outcome,
                    "rounds": rounds,
                    "evaluations": evaluations,
                    "meta_calls": meta_calls,
                    "wall_s": round(time.time() - started, 1),
                }
            new_candidates = list(view.candidates)
            new_results = list(CallResult.from_dict(x) for x in view.results.to_dict())
            for call in decision.calls:
                effect = call.effect
                kind = effect["kind"]
                if kind == "execute":
                    cand = effect["input"]["candidate"]
                    cid = cand["candidate_id"]
                    if cid not in evaluations:
                        label = f"{args.label}-{cid}"
                        evaluations[cid] = build_evaluator(
                            args, playbooks[cid], label, args.out / "evals" / cid,
                        )
                        log_event({"step": step, "effect": "execute", "candidate": cid,
                                   "score": evaluations[cid]["score"], "cost_usd": evaluations[cid]["cost_usd"]})
                    scores = {g["task_id"]: (1.0 if g["passed"] else 0.0) for g in evaluations[cid]["grades"]}
                    value = gear_evidence_set(run_id, cand, scores, tasks)
                elif kind == "read":
                    ref = effect["input"]["ref"]
                    cid = ref.get("candidate_id") or current_candidate
                    value = read_effect_page(effect, playbooks[cid])
                elif kind == "meta":
                    value = reflect_meta(args, effect["input"], meta_calls)
                    last_delta = value
                    meta_calls += 1
                    log_event({"step": step, "effect": "meta", "value": value})
                elif kind == "candidate":
                    edit = effect["input"]["plan"]["edits"][0]
                    text = edit["content"]["content"]
                    cid = f"cand_{len([k for k in playbooks if k.startswith('cand_')]) + 1}"
                    playbooks[cid] = text
                    current_candidate = cid
                    ref = CandidateRef(run_id, cid, digest({"files": {"playbook.md": text}}))
                    new_candidates.append(ref)
                    change = unified_diff(playbooks["anchor"], text, "rust/data/playbooks/testing.md")
                    rounds.append({"round": len(rounds), "candidate": cid,
                                   "playbook_sha256": sha256_text(text), "diff": change,
                                   "delta": last_delta})
                    value = {
                        "candidate": {"run_id": run_id, "candidate_id": cid, "digest": ref.digest},
                        "change": {"files": ["rust/data/playbooks/testing.md"]},
                    }
                    log_event({"step": step, "effect": "candidate", "candidate": cid,
                               "playbook_sha256": sha256_text(text)})
                else:
                    raise RuntimeError(f"ACE asked for an effect the adapter does not implement: {kind}")
                new_results.append(CallResult(call.ref, "succeeded", value))
            state = decision.state
            view = replace(view, step_id=view.step_id + 1, results=Results(tuple(new_results)),
                           candidates=tuple(new_candidates))
        raise RuntimeError("ACE did not reach a terminal decision within the step limit")
    finally:
        events_fh.close()


# --- candidate emission ------------------------------------------------------------------------


def emit_candidate(
    args, *, candidate_id: str, hypothesis: str, playbook_after: str, base_full: str,
    baseline_eval: list[dict], candidate_eval: list[dict], experiment: dict, suite: str,
) -> dict:
    bad, good, source = pick_evidence(candidate_eval, baseline_eval)
    manifest = write_candidate(
        args.out / "candidate", candidate_id=candidate_id, host="gear", hypothesis=hypothesis,
        target="playbook:testing", bad_evidence=bad, good_evidence=good, suite=suite,
        playbook_name="testing", playbook_before=base_full, playbook_after=playbook_after,
        experiment={**experiment, "evidence_source": source},
    )
    return manifest


def run_fallback(args, base_full: str, base_body: str, reason: str, baseline_eval: list[dict] | None = None) -> dict:
    """Failure-degradation path: no Gear loop (or a failed one) still yields a valid candidate."""
    print(f"[rsi-007] fallback: {reason}", file=sys.stderr)
    if baseline_eval is None:
        baseline_eval = build_evaluator(args, base_body, f"{args.label}-anchor", args.out / "evals" / "anchor")["grades"]
    external_bad = f"external:rsi-007/gear-failed/{args.run_id}"
    candidate_eval = [{
        "task_id": "gear-loop", "evidence_id": external_bad, "passed": False, "exit_code": None, "wall_s": 0.0,
    }]
    try:
        manifest = emit_candidate(
            args, candidate_id=f"cand_{args.run_id}_fallback",
            hypothesis="Gear ACE could not run; the baseline playbook is kept unchanged as the candidate so the manifest stays checkable",
            playbook_after=base_full, base_full=base_full, baseline_eval=baseline_eval,
            candidate_eval=candidate_eval, suite=args.suite,
            experiment={"mode": args.mode, "fallback": True, "fallback_reason": reason, "simulated": args.mode == "fixture"},
        )
    except RuntimeError as exc:
        # Baseline produced neither a failure nor a pass (for example all tasks passed already):
        # keep the manifest checkable with explicit external markers and say so.
        external_good = f"external:rsi-007/fallback/{args.run_id}/no-baseline-good-evidence"
        manifest = write_candidate(
            args.out / "candidate", candidate_id=f"cand_{args.run_id}_fallback", host="gear",
            hypothesis="Gear ACE could not run; the baseline playbook is kept unchanged as the candidate so the manifest stays checkable",
            target="playbook:testing", bad_evidence=[external_bad], good_evidence=[external_good],
            suite=args.suite, playbook_name="testing", playbook_before=base_full, playbook_after=base_full,
            experiment={"mode": args.mode, "fallback": True, "fallback_reason": reason,
                        "evidence_note": str(exc), "simulated": args.mode == "fixture"},
        )
    check = rsi_check(args.harness, args.harness_home, args.user_home, args.out / "candidate")
    report = {
        "schema": "harness.rsi007.report/v0", "mode": args.mode, "run_id": args.run_id,
        "fallback": True, "fallback_reason": reason, "manifest": manifest, "rsi_check": check,
        "baseline": {"grades": baseline_eval}, "ace": None,
    }
    atomic_json(args.out / "report.json", report)
    print(json.dumps({"fallback": True, "reason": reason, "rsi_check": check}, indent=1))
    return report



def finish_ace_outcome(args, base_full: str, base_body: str, baseline: dict, ace: dict) -> dict:
    """Write the candidate manifest, report.json and `harness rsi check` for a finished ACE run.

    Two outcomes, both honest and both checkable:
      improved       ACE nominated a candidate whose score improved on the baseline
      no-improvement ACE ran but nominated the anchor (no proposed edit scored higher than the
                     baseline); the shipped playbook is kept unchanged as the candidate
    """
    nominee = ace.get("nominee")
    improved = bool(nominee and nominee != "anchor")
    if improved:
        nominee_eval = ace["evaluations"].get(nominee)
        text_path = args.out / "evals" / nominee / "playbook.txt"
        if nominee_eval is None or not text_path.is_file():
            report = run_fallback(args, base_full, base_body, f"nominated playbook text missing for {nominee}", baseline["grades"])
            return report
        after_body = with_front_matter(base_full, text_path.read_text(encoding="utf-8"))
        candidate_eval = nominee_eval["grades"]
        candidate_id = f"cand_{args.run_id}_{nominee}"
        added = [entry for r in ace["rounds"] for entry in (r.get("delta") or {}).get("add", [])]
        hypothesis = (
            f"Gear ACE over the {args.suite} batch edited the testing playbook"
            + (": " + "; ".join(added)[:200] if added else "")
        )
        outcome = "improved"
    else:
        nominee = "anchor"
        nominee_eval = ace["evaluations"].get("anchor") or baseline
        after_body = base_full
        candidate_eval = nominee_eval["grades"]
        candidate_id = f"cand_{args.run_id}_anchor"
        outcome = "no-improvement"
        hypothesis = (
            f"Gear ACE ran {len(ace.get('rounds') or [])} round(s) on the {args.suite} batch: no proposed "
            f"playbook edit scored higher than the baseline ({baseline['passed']}/{baseline['total']}); "
            "ACE nominated the anchor, so the shipped testing playbook is kept unchanged"
        )
    meta_cost = sum((m.get("cost_usd") or 0.0) for m in args.meta_records)
    search_overhead = {
        "meta_calls": len(args.meta_records),
        "meta_cost_usd": round(meta_cost, 4),
        "meta_wall_s": round(sum(m.get("wall_s") or 0.0 for m in args.meta_records), 1),
        "meta_turns": sum(m.get("num_turns") or 0 for m in args.meta_records),
        "task_evaluations": len(ace["evaluations"]),
        "candidates_proposed": len([c for c in ace["evaluations"] if c != "anchor"]),
        "task_attempts": sum(len(e.get("attempts") or []) for c, e in ace["evaluations"].items() if c != "anchor"),
    }
    manifest = emit_candidate(
        args, candidate_id=candidate_id, hypothesis=hypothesis,
        playbook_after=after_body, base_full=base_full, baseline_eval=baseline["grades"],
        candidate_eval=candidate_eval, suite=args.suite,
        experiment={
            "mode": args.mode, "simulated": args.mode == "fixture", "run_id": args.run_id,
            "arm": "ace", "engine": ace.get("engine", ENGINE_GEAR), "outcome": outcome, "nominee": nominee,
            "gear_pin": GEAR_PIN, "rounds": ace["rounds"], "search_overhead": search_overhead,
            "baseline": {"passed": baseline["passed"], "total": baseline["total"], "cost_usd": baseline["cost_usd"],
                         "tokens": baseline["tokens"], "wall_s": baseline["wall_s"]},
            "candidate": {"passed": nominee_eval["passed"], "total": nominee_eval["total"],
                          "cost_usd": nominee_eval["cost_usd"], "tokens": nominee_eval["tokens"],
                          "wall_s": nominee_eval["wall_s"], "candidate": nominee},
        },
    )
    check = rsi_check(args.harness, args.harness_home, args.user_home, args.out / "candidate")
    all_ids = [g["evidence_id"] for g in baseline["grades"] + candidate_eval if g.get("evidence_id")]
    for ev in (ace.get("evaluations") or {}).values():
        all_ids += [g["evidence_id"] for g in ev.get("grades") or [] if g.get("evidence_id")]
    copied = copy_evidence_meta(args.harness_home, sorted(set(all_ids)), args.out / "evidence")
    report = {
        "schema": "harness.rsi007.report/v0", "mode": args.mode, "simulated": args.mode == "fixture",
        "run_id": args.run_id, "fallback": False, "outcome": outcome,
        "engine": ace.get("engine", ENGINE_GEAR), "manifest": manifest, "rsi_check": check,
        "baseline": baseline, "ace": ace, "search_overhead": search_overhead, "meta_calls": args.meta_records,
        "evidence_copied": copied, "playbook_after_sha256": sha256_text(after_body),
    }
    atomic_json(args.out / "report.json", report)
    print(json.dumps({
        "fallback": False, "mode": args.mode, "simulated": args.mode == "fixture", "outcome": outcome,
        "nominee": nominee, "baseline": f"{baseline['passed']}/{baseline['total']}",
        "candidate": f"{nominee_eval['passed']}/{nominee_eval['total']}",
        "search_overhead": search_overhead, "rsi_check": check,
    }, indent=1))
    return report


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--mode", choices=["fixture", "real", "fallback"], default="fixture")
    parser.add_argument("--out", required=True, help="output directory for this run")
    parser.add_argument("--run-id", default="rsi007")
    parser.add_argument("--label", default="rsi007")
    parser.add_argument("--repo", default="")
    parser.add_argument("--batch", default=str(HERE.parent / "batch.json"))
    parser.add_argument("--playbook", default="", help="playbook file (default: <repo>/rust/data/playbooks/testing.md)")
    parser.add_argument("--harness", default="")
    parser.add_argument("--harness-home", default="")
    parser.add_argument("--user-home", default="")
    parser.add_argument("--rounds", type=int, default=2)
    parser.add_argument("--seed", default="rsi-007")
    parser.add_argument("--suite", default="rsi-007-exploration-3")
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
    parser.add_argument("--gear-python-root", default="", help="directory that holds the gear/ package (for the pin check)")
    parser.add_argument("--fallback-reason", default="forced fallback (--mode fallback)")
    parser.add_argument("--baseline-report", default="", help="report.json whose baseline evaluation is reused")
    parser.add_argument("--baseline-only", action="store_true", help="evaluate the baseline playbook and write report.json only")
    parser.add_argument("--eval-mode", choices=["fixture", "real"], default="",
                        help="how the baseline is evaluated in fallback mode (default: fixture, or real for --mode real)")
    args = parser.parse_args()
    if not args.eval_mode:
        args.eval_mode = "real" if args.mode == "real" else "fixture"

    args.out = Path(args.out).resolve()
    args.out.mkdir(parents=True, exist_ok=True)
    args.harness = args.harness or shutil.which("harness") or ""
    if not args.harness or not Path(args.harness).is_file():
        raise SystemExit("--harness must point at a built harness binary (cd rust && cargo build --locked --bin harness)")
    if not args.harness_home:
        args.harness_home = str(args.out / "harness-home")
    if not args.user_home:
        args.user_home = str(args.out / "user-home")
    args.harness_home = Path(args.harness_home).resolve()
    args.user_home = Path(args.user_home).resolve()
    args.harness_home.mkdir(parents=True, exist_ok=True)
    args.user_home.mkdir(parents=True, exist_ok=True)
    args.meta_records: list[dict] = []

    repo = Path(args.repo or Path(__file__).resolve().parents[3])
    # The baseline evaluation is shared between the arms when --baseline-report is given (the
    # same baseline task runs, same model, same budget: one baseline, not one per arm).
    shared_baseline = None
    if args.baseline_report:
        shared_baseline = json.loads(Path(args.baseline_report).read_text(encoding="utf-8"))["baseline"]
    playbook_path = Path(args.playbook) if args.playbook else repo / "rust/data/playbooks/testing.md"
    base_full = playbook_path.read_text(encoding="utf-8")
    base_body = playbook_body(base_full)

    gear_ok, gear_error = gear_import_ok()
    pin_problems = pinned_gear_problems(Path(args.gear_python_root) if args.gear_python_root else None)
    if pin_problems:
        gear_ok, gear_error = False, "pinned Gear files differ: " + "; ".join(pin_problems)

    if args.baseline_only:
        baseline = build_evaluator(args, base_body, f"{args.label}-anchor", args.out / "evals" / "anchor")
        report = {"schema": "harness.rsi007.report/v0", "mode": args.eval_mode,
                  "simulated": args.eval_mode == "fixture", "run_id": args.run_id,
                  "baseline": baseline, "ace": None, "direct": None}
        atomic_json(args.out / "report.json", report)
        print(json.dumps({"baseline": f"{baseline['passed']}/{baseline['total']}",
                          "cost_usd": baseline["cost_usd"], "wall_s": baseline["wall_s"]}, indent=1))
        return 0

    if args.mode == "fallback" or (args.mode == "real" and not gear_ok):
        reason = args.fallback_reason if args.mode == "fallback" else f"Gear unavailable: {gear_error}"
        report = run_fallback(args, base_full, base_body, reason)
        return 0 if report["rsi_check"]["ok"] else 1

    if args.mode == "fixture" and not gear_ok:
        # Offline fixture without Gear installed: run the builtin ACE-shaped loop (stdlib only),
        # clearly labelled simulated / builtin-fixture; the offline fixture must not need Gear.
        if shared_baseline is not None:
            baseline = shared_baseline
            (args.out / "evals" / "anchor").mkdir(parents=True, exist_ok=True)
            (args.out / "evals" / "anchor" / "playbook.txt").write_text(base_body, encoding="utf-8")
        else:
            baseline = build_evaluator(args, base_body, f"{args.label}-anchor", args.out / "evals" / "anchor")
        ace = builtin_fixture_ace(args, base_full, base_body, baseline)
        report = finish_ace_outcome(args, base_full, base_body, baseline, ace)
        return 0 if report["rsi_check"]["ok"] else 1

    if shared_baseline is not None:
        baseline = shared_baseline
        (args.out / "evals" / "anchor").mkdir(parents=True, exist_ok=True)
        (args.out / "evals" / "anchor" / "playbook.txt").write_text(base_body, encoding="utf-8")
    else:
        baseline = build_evaluator(args, base_body, f"{args.label}-anchor", args.out / "evals" / "anchor")
    try:
        ace = run_ace_loop(args, base_full, base_body, shared_baseline)
    except Exception as exc:  # noqa: BLE001 — any ACE failure takes the fallback path
        report = run_fallback(args, base_full, base_body, f"ACE loop failed: {type(exc).__name__}: {exc}", baseline["grades"])
        return 0 if report["rsi_check"]["ok"] else 1

    report = finish_ace_outcome(args, base_full, base_body, baseline, ace)
    return 0 if report["rsi_check"]["ok"] else 1


if __name__ == "__main__":
    raise SystemExit(main())

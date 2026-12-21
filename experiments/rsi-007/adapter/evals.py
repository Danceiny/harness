#!/usr/bin/env python3
"""Real task evaluation for the RSI-007 adapter: run a task attempt, grade it, record evidence.

One *evaluation* of a playbook text is the batch of task attempts (one per task in the batch),
each graded by the seed's hidden acceptance script through `harness prove`, so every grade is an
evidence id in a scratch HARNESS_HOME (never the real ~/.harness). An evaluation returns the
Gear-shaped evidence set value plus a plain record with cost, tokens, turns and wall time.

Standard library only.
"""
from __future__ import annotations

import base64
import hashlib
import json
import subprocess
import sys
import time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

from common import run_prove, sha256_text

HERE = Path(__file__).resolve().parent


def _page(text: str, path: str) -> dict:
    raw = text.encode("utf-8")
    return {
        "ref": {},
        "path": path,
        "encoding": "base64",
        "content": base64.b64encode(raw).decode("ascii"),
        "content_digest": "sha256:" + hashlib.sha256(raw).hexdigest(),
        "offset": 0,
        "total_bytes": len(raw),
        "complete": True,
        "cursor": None,
    }


def read_effect_page(call_effect: dict, playbook_text: str) -> dict:
    """The page Gear's ReadArtifact returns for a candidate's playbook file."""
    inp = call_effect["input"]
    page = _page(playbook_text, inp.get("path") or "rust/data/playbooks/testing.md")
    page["ref"] = inp["ref"]
    return page


def run_one_task(
    *,
    repo: Path,
    batch_path: Path,
    task_id: str,
    playbook_text_path: Path,
    run_dir: Path,
    claude: str,
    model: str,
    budget: float,
    max_turns: int,
    timeout_s: int,
    warm_target: str,
    cargo_home: str,
) -> dict:
    """Run `task_runner.py run` for one task (outside harness prove; it only builds the tree)."""
    run_dir.mkdir(parents=True, exist_ok=True)
    cmd = [
        sys.executable, str(HERE / "task_runner.py"), "run",
        "--batch", str(batch_path), "--task", task_id, "--repo", str(repo),
        "--playbook-text", str(playbook_text_path), "--run-dir", str(run_dir),
        "--claude", claude, "--model", model, "--budget", f"{budget:.2f}",
        "--max-turns", str(max_turns), "--timeout", str(timeout_s),
    ]
    if warm_target:
        cmd += ["--warm-target", warm_target]
    if cargo_home:
        cmd += ["--cargo-home", cargo_home]
    proc = subprocess.run(cmd, capture_output=True, text=True, timeout=timeout_s + 600)
    run_json = run_dir / "run.json"
    record = json.loads(run_json.read_text(encoding="utf-8")) if run_json.is_file() else {}
    if not record:
        record = {"task_id": task_id, "error": "task_runner produced no run.json", "stderr": proc.stderr[-400:]}
    return record


def grade_one_task(
    *,
    harness: str,
    home: Path,
    user_home: Path,
    batch_path: Path,
    task_id: str,
    run_dir: Path,
    out: Path,
    label: str,
) -> dict:
    """Grade the attempt's binary with the hidden acceptance inside `harness prove`."""
    batch = json.loads(batch_path.read_text(encoding="utf-8"))
    task = next(t for t in batch["tasks"] if t["id"] == task_id)
    accept = Path(task["accept"])
    if not accept.is_absolute():
        accept = batch_path.resolve().parents[2] / task["accept"]
    prove = run_prove(
        harness, home, user_home, label,
        [sys.executable, str(HERE / "task_runner.py"), "grade", "--run-dir", str(run_dir), "--accept", str(accept)],
        out=out,
        timeout_s=240,
    )
    return {
        "task_id": task_id,
        "seed": task.get("seed", ""),
        "evidence_id": prove["evidence_id"],
        "passed": prove["passed"],
        "exit_code": prove["exit_code"],
        "wall_s": prove["wall_s"],
    }


def evaluate_playbook(
    *,
    label: str,
    playbook_text: str,
    work_root: Path,
    repo: Path,
    harness: str,
    home: Path,
    user_home: Path,
    batch_path: Path,
    claude: str,
    model: str,
    budget: float,
    max_turns: int,
    timeout_s: int,
    parallel: int,
    warm_target: str,
    cargo_home: str,
    run_id: str,
) -> dict:
    """Run and grade one task attempt per batch task for one playbook text."""
    batch = json.loads(batch_path.read_text(encoding="utf-8"))
    work_root.mkdir(parents=True, exist_ok=True)
    text_path = work_root / "playbook.txt"
    text_path.write_text(playbook_text, encoding="utf-8")
    started = time.time()
    attempts: dict[str, dict] = {}

    def attempt(task: dict) -> tuple[str, dict]:
        return task["id"], run_one_task(
            repo=repo, batch_path=batch_path, task_id=task["id"],
            playbook_text_path=text_path, run_dir=work_root / "attempts" / task["id"],
            claude=claude, model=model, budget=budget, max_turns=max_turns, timeout_s=timeout_s,
            warm_target=warm_target, cargo_home=cargo_home,
        )

    with ThreadPoolExecutor(max_workers=max(1, parallel)) as pool:
        for task_id, record in pool.map(attempt, batch["tasks"]):
            attempts[task_id] = record

    grades = []
    for index, task in enumerate(batch["tasks"]):
        task_id = task["id"]
        run_dir = work_root / "attempts" / task_id
        grade_label = f"{label}-{index + 1}-{task_id}"
        if not (run_dir / "harness-bin").is_file():
            grades.append({
                "task_id": task_id, "seed": task.get("seed", ""), "evidence_id": "",
                "passed": False, "exit_code": None, "wall_s": 0.0,
                "note": "no binary was built from the attempt tree; not graded",
            })
            continue
        grades.append(grade_one_task(
            harness=harness, home=home, user_home=user_home, batch_path=batch_path,
            task_id=task_id, run_dir=run_dir, out=work_root, label=grade_label,
        ))

    wall_s = round(time.time() - started, 1)
    cost = sum((a.get("cost_usd") or 0.0) for a in attempts.values())
    # A timed-out attempt is killed before the CLI prints its result envelope, so its cost is
    # unreported: record how many attempts were like that instead of pretending the sum is whole.
    cost_unknown = sum(1 for a in attempts.values() if a.get("cost_usd") is None)
    tokens = {"input": 0, "cache_read": 0, "output": 0}
    for a in attempts.values():
        for key in tokens:
            tokens[key] += (a.get("tokens") or {}).get(key) or 0
    passed = sum(1 for g in grades if g["passed"])
    return {
        "label": label,
        "playbook_sha256": sha256_text(playbook_text),
        "attempts": [attempts[t["id"]] for t in batch["tasks"]],
        "grades": grades,
        "passed": passed,
        "total": len(grades),
        "score": passed / len(grades) if grades else 0.0,
        "cost_usd": round(cost, 4),
        "cost_unknown_attempts": cost_unknown,
        "tokens": tokens,
        "wall_s": wall_s,
        "run_id": run_id,
    }


def gear_evidence_set(run_id: str, candidate_ref: dict, scores: dict[str, float], tasks: list[str]) -> dict:
    """The EvidenceSet value Gear's CompareCandidates reads for one candidate evaluation.

    Failed tasks stay in the denominator: status `task_failed`, score 0.0.
    """
    from gear.canonical import digest
    from gear.core import ArtifactRef, CandidateRef
    from gear.evaluation.operators import EvidenceSetSpec, TaskSamples

    cand = {"run_id": run_id, "candidate_id": candidate_ref["candidate_id"], "digest": candidate_ref["digest"]}
    assessments = [ArtifactRef(run_id, "assessment", digest([cand["candidate_id"], task])) for task in tasks]
    spec = EvidenceSetSpec(
        CandidateRef(**cand),
        tuple(assessments),
        tuple(TaskSamples(task, (0,)) for task in tasks),
        tuple((task, 1.0) for task in tasks),
        digest(None),
    )
    records = []
    for task, assessment in zip(tasks, assessments):
        score = float(scores[task])
        records.append({
            "sample_id": f"{cand['candidate_id']}/{task}/0",
            "attempt_id": f"{cand['candidate_id']}/{task}/0",
            "assessment": {"run_id": run_id, "kind": "assessment", "digest": assessment.digest, "visibility": "optimization"},
            "task_id": task, "slot": 0, "score": score,
            "status": "valid" if score >= 1.0 else "task_failed",
            "raw_metrics": None,
        })
    ref = {
        "run_id": run_id, "kind": "evidence_set",
        "digest": digest({"candidate": cand, "scores": scores}),
        "visibility": "optimization",
    }
    return {
        "ref": ref,
        "spec": {
            "candidate": cand,
            "assessments": [r["assessment"] for r in records],
            "tasks": [{"task_id": task, "slots": [0]} for task in tasks],
            "task_weights": [[task, 1.0] for task in tasks],
            "objective_ref": digest(None),
            "reducer_ref": "mean-v1",
            "missing_policy": "incomplete",
        },
        "records": records,
        "loaded": True,
        "offset": 0,
        "total_records": len(records),
        "cursor": None,
    }


def copy_evidence_meta(home: Path, evidence_ids: list[str], out_dir: Path) -> list[str]:
    """Copy the meta.json of each evidence id into out_dir (like experiments/rsi-000 does)."""
    out_dir.mkdir(parents=True, exist_ok=True)
    copied = []
    for evidence_id in evidence_ids:
        if not evidence_id:
            continue
        found = list(home.glob(f"engineers/*/evidence/*/*/{evidence_id}/meta.json"))
        if found:
            target = out_dir / f"{evidence_id}.meta.json"
            target.write_text(found[0].read_text(encoding="utf-8"), encoding="utf-8")
            copied.append(evidence_id)
    return copied

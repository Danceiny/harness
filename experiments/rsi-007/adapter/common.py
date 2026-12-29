#!/usr/bin/env python3
"""Shared helpers for the RSI-007 Gear adapter: scratch homes, `harness prove`, manifests.

Every evidence id the adapter cites is recorded by the repository's own `harness prove`
against a scratch HARNESS_HOME (never the real ~/.harness): a grade is a command whose exit
code is the verdict, and its evidence id is what the candidate manifest references.
Standard library only.
"""
from __future__ import annotations

import difflib
import hashlib
import json
import os
import re
import subprocess
import time
from pathlib import Path

EVIDENCE_ID = re.compile(r"\bE-\d{8}-[0-9a-f]{6}\b")


def sha256_text(text: str) -> str:
    return hashlib.sha256(text.encode("utf-8")).hexdigest()


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with open(path, "rb") as fh:
        for block in iter(lambda: fh.read(1 << 20), b""):
            h.update(block)
    return h.hexdigest()


def ensure_prove_repo(out: Path) -> Path:
    """A scratch git repository (no project.toml) to run `harness prove` from.

    `harness prove` records the commit it ran at, so it needs to be inside a git repository;
    a throwaway one keeps the adapter independent of where the binary lives and leaves the
    repository under test untouched.
    """
    repo = out / "prove-repo"
    if (repo / ".git").is_dir():
        return repo
    repo.mkdir(parents=True, exist_ok=True)
    (repo / "README.md").write_text(
        "# rsi-007 prove scratch\n\nEvidence for the RSI-007 adapter is recorded from here.\n",
        encoding="utf-8",
    )
    env = {
        "PATH": "/usr/bin:/bin",
        "HOME": str(out / "prove-user-home"),
        "GIT_CONFIG_NOSYSTEM": "1",
        "GIT_CONFIG_GLOBAL": str(out / "prove-gitconfig"),
    }
    (out / "prove-user-home").mkdir(exist_ok=True)
    Path(env["GIT_CONFIG_GLOBAL"]).write_text(
        "[user]\n\tname = ada-test\n\temail = ada-test@example.invalid\n[init]\n\tdefaultBranch = main\n",
        encoding="utf-8",
    )
    for cmd in (["git", "init", "-q", "-b", "main"], ["git", "add", "-A"],
                ["git", "commit", "-q", "-m", "rsi-007 prove scratch"]):
        subprocess.run(cmd, cwd=repo, env=env, check=True, capture_output=True)
    return repo


def scratch_env(home: Path, user_home: Path, extra: dict | None = None) -> dict:
    """The environment a harness call gets: nothing of the caller's shell but PATH and TZ."""
    (user_home / ".gitconfig").write_text(
        "[user]\n\tname = ada-test\n\temail = ada-test@example.invalid\n[init]\n\tdefaultBranch = main\n",
        encoding="utf-8",
    )
    env = {
        "PATH": "/usr/bin:/bin:/usr/sbin:/sbin",
        "HOME": str(user_home),
        "HARNESS_HOME": str(home),
        "HARNESS_PATIENCE": "600",  # no limit on git or a lock is a claim about this machine
        "LANG": "en_US.UTF-8",
        "TZ": "UTC",
        "GIT_CONFIG_NOSYSTEM": "1",
        "GIT_CONFIG_GLOBAL": str(user_home / ".gitconfig"),
    }
    if extra:
        env.update(extra)
    return env


# Ends what hangs, and says nothing else: how long a harness command takes is the machine's business.
HANG_SECONDS = 1800


def run_prove(
    harness: str,
    home: Path,
    user_home: Path,
    label: str,
    argv: list[str],
    out: Path,
    timeout_s: int = 420,
) -> dict:
    """Run `harness prove --label LABEL -- ARGV...` in the scratch home; parse the evidence id."""
    repo = ensure_prove_repo(out)
    started = time.time()
    proc = subprocess.run(
        [harness, "prove", "--label", label, "--"] + argv,
        cwd=str(repo),
        env=scratch_env(home, user_home),
        capture_output=True,
        text=True,
        timeout=timeout_s,
    )
    wall = round(time.time() - started, 2)
    match = EVIDENCE_ID.search(proc.stdout + proc.stderr)
    if not match:
        raise RuntimeError(
            f"harness prove recorded no evidence id for {label}: exit {proc.returncode}\n"
            f"{proc.stdout[-500:]}\n{proc.stderr[-500:]}"
        )
    return {
        "evidence_id": match.group(0),
        "exit_code": proc.returncode,
        "passed": proc.returncode == 0,
        "wall_s": wall,
        "stdout": proc.stdout,
        "stderr": proc.stderr,
    }


def rsi_check(harness: str, home: Path, user_home: Path, candidate_dir: Path) -> dict:
    proc = subprocess.run(
        [harness, "rsi", "check", str(candidate_dir)],
        env=scratch_env(home, user_home),
        capture_output=True,
        text=True,
        timeout=HANG_SECONDS,
    )
    return {
        "exit_code": proc.returncode,
        "stdout": proc.stdout.strip(),
        "stderr": proc.stderr.strip(),
        "ok": proc.returncode == 0,
    }


def unified_diff(before: str, after: str, name: str) -> str:
    return "".join(
        difflib.unified_diff(
            before.splitlines(keepends=True),
            after.splitlines(keepends=True),
            fromfile=f"a/{name}",
            tofile=f"b/{name}",
        )
    )


def write_candidate(
    candidate_dir: Path,
    *,
    candidate_id: str,
    host: str,
    hypothesis: str,
    target: str,
    bad_evidence: list[str],
    good_evidence: list[str],
    suite: str,
    playbook_name: str,
    playbook_before: str,
    playbook_after: str,
    experiment: dict,
) -> dict:
    """Write <candidate_dir>/{manifest.json,playbook.md,candidate.diff} and return the manifest."""
    candidate_dir.mkdir(parents=True, exist_ok=True)
    diff = unified_diff(playbook_before, playbook_after, f"rust/data/playbooks/{playbook_name}.md")
    (candidate_dir / "playbook.md").write_text(playbook_after, encoding="utf-8")
    (candidate_dir / "candidate.diff").write_text(diff, encoding="utf-8")
    manifest = {
        "schema": "harness.rsi.candidate/v0",
        "id": candidate_id,
        "host": host,
        "hypothesis": hypothesis,
        "targets": [target],
        "bad_evidence": bad_evidence,
        "good_evidence": good_evidence,
        "suite": suite,
        "diff_ref": "candidate.diff",
        "experiment": experiment,
    }
    (candidate_dir / "manifest.json").write_text(
        json.dumps(manifest, indent=2, ensure_ascii=False) + "\n", encoding="utf-8"
    )
    return manifest


def pick_evidence(candidate_eval: list[dict], baseline_eval: list[dict]) -> tuple[list[str], list[str], dict]:
    """bad = evidence the problem exists (baseline failures); good = candidate passes.

    Falls back to candidate failures for bad, and baseline passes for good, when the preferred
    side has none; `source` records which side each list came from.
    """
    base_bad = [r["evidence_id"] for r in baseline_eval if not r["passed"] and r.get("evidence_id")]
    base_good = [r["evidence_id"] for r in baseline_eval if r["passed"] and r.get("evidence_id")]
    cand_bad = [r["evidence_id"] for r in candidate_eval if not r["passed"] and r.get("evidence_id")]
    cand_good = [r["evidence_id"] for r in candidate_eval if r["passed"] and r.get("evidence_id")]
    source = {"bad": "baseline", "good": "candidate"}
    bad = base_bad
    if not bad:
        bad, source["bad"] = cand_bad, "candidate"
    good = cand_good
    if not good:
        good, source["good"] = base_good, "baseline"
    if not bad or not good:
        raise RuntimeError(
            "no bad/good evidence pair could be formed: "
            f"candidate bad={len(cand_bad)} good={len(cand_good)}, "
            f"baseline bad={len(base_bad)} good={len(base_good)}"
        )
    return bad, good, source


def atomic_json(path: Path, value) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    tmp = path.with_suffix(path.suffix + ".tmp")
    tmp.write_text(json.dumps(value, indent=1, ensure_ascii=False) + "\n", encoding="utf-8")
    os.replace(tmp, path)

#!/usr/bin/env python3
"""Prepare a source candidate directory for an RSI-005 round (automated method, round 2+).

This is the automated replacement for the five-step manual candidate submission measured in
round 1: linked worktree at the base commit, apply the candidate patch, commit, compute the diff
SHA-256 and write the v1 manifest, then validate with `harness rsi check`.

It is idempotent: if the candidate directory already carries a manifest for the same candidate id
and repository, it validates and reuses it instead of creating a second worktree or commit.
"""
import argparse
import hashlib
import json
import os
import subprocess
import sys
from pathlib import Path


def run(argv, cwd=None, env=None, check=True):
    proc = subprocess.run(argv, cwd=cwd, env=env, text=True, capture_output=True)
    if check and proc.returncode != 0:
        detail = (proc.stderr or proc.stdout).strip()
        raise SystemExit(f"command failed ({proc.returncode}): {' '.join(argv)}\n{detail}")
    return proc


def git(repo, *args, check=True):
    return run(["git", "-C", str(repo), *args], check=check)


def main():
    parser = argparse.ArgumentParser(description="Prepare an RSI-005 source candidate directory.")
    parser.add_argument("--repo", required=True, help="scratch repository at the base commit")
    parser.add_argument("--base", required=True, help="base commit SHA")
    parser.add_argument("--patch", required=True, help="candidate patch file")
    parser.add_argument("--out", required=True, help="candidate directory to write")
    parser.add_argument("--tree", required=True, help="linked worktree directory for the candidate")
    parser.add_argument("--candidate-id", required=True)
    parser.add_argument("--hypothesis", required=True)
    parser.add_argument("--allowed-path", action="append", default=[])
    parser.add_argument("--target", default="source:rust/src/brief.rs")
    parser.add_argument("--host", default="rsi-005-experiment")
    parser.add_argument("--harness", default="", help="harness binary for rsi check")
    parser.add_argument("--harness-home", default="", help="HARNESS_HOME for rsi check")
    args = parser.parse_args()

    repo = Path(args.repo).resolve()
    out = Path(args.out).resolve()
    tree = Path(args.tree).resolve()
    env = os.environ.copy()
    if args.harness_home:
        env["HARNESS_HOME"] = args.harness_home
    harness = args.harness or env.get("HARNESS_BIN") or "harness"

    manifest_path = out / "manifest.json"
    reused = False
    if manifest_path.is_file():
        try:
            existing = json.loads(manifest_path.read_text())
        except ValueError:
            existing = {}
        if existing.get("id") == args.candidate_id:
            cand = existing.get("source", {}).get("candidate_sha", "")
            known = git(repo, "rev-parse", "--verify", f"{cand}^{{commit}}", check=False)
            if cand and known.returncode == 0:
                reused = True

    candidate_sha = ""
    if reused:
        candidate_sha = json.loads(manifest_path.read_text())["source"]["candidate_sha"]
    else:
        if not (repo / ".git").exists():
            raise SystemExit(f"scratch repository missing at {repo}")
        # The base commit must exist in the scratch repository.
        if git(repo, "rev-parse", "--verify", f"{args.base}^{{commit}}", check=False).returncode != 0:
            raise SystemExit(f"base commit {args.base} is not in {repo}")
        if tree.exists():
            # A partial previous run may have left the worktree; remove it and retry once.
            git(repo, "worktree", "remove", "--force", str(tree), check=False)
            if tree.exists():
                import shutil

                shutil.rmtree(tree, ignore_errors=True)
            git(repo, "worktree", "prune", check=False)
        git(repo, "worktree", "add", "--detach", str(tree), args.base)
        apply = git(tree, "apply", str(Path(args.patch).resolve()), check=False)
        if apply.returncode != 0:
            detail = (apply.stderr or apply.stdout).strip()
            raise SystemExit(f"candidate patch does not apply: {detail}")
        git(
            tree,
            "-c",
            "user.name=rsi-005",
            "-c",
            "user.email=rsi-005@example.invalid",
            "commit",
            "-q",
            "-am",
            f"candidate ({args.candidate_id}): {args.hypothesis}",
        )
        candidate_sha = git(tree, "rev-parse", "HEAD").stdout.strip()
        diff = subprocess.run(
            [
                "git",
                "-C",
                str(repo),
                "diff",
                "--binary",
                "--no-color",
                "--no-ext-diff",
                "--no-textconv",
                args.base,
                candidate_sha,
            ],
            capture_output=True,
            check=True,
        ).stdout
        diff_sha = hashlib.sha256(diff).hexdigest()
        manifest = {
            "schema": "harness.rsi.candidate/v1",
            "id": args.candidate_id,
            "host": args.host,
            "hypothesis": args.hypothesis,
            "targets": [args.target],
            "bad_evidence": ["external:rsi-005/bad"],
            "good_evidence": ["external:rsi-005/good"],
            "source": {
                "base_sha": args.base,
                "candidate_sha": candidate_sha,
                "diff_sha256": diff_sha,
                "allowed_paths": args.allowed_path,
                "rollback": "git revert --no-edit <candidate_sha>",
                "worktree": str(tree),
            },
        }
        out.mkdir(parents=True, exist_ok=True)
        manifest_path.write_text(json.dumps(manifest, indent=2) + "\n")

    check = subprocess.run(
        [harness, "-C", str(repo), "rsi", "check", str(out)],
        env=env,
        text=True,
        capture_output=True,
    )
    manifest = json.loads(manifest_path.read_text())
    summary = {
        "schema": "harness.rsi005.candidate-prep/v1",
        "candidate_id": args.candidate_id,
        "candidate_dir": str(out),
        "worktree": str(tree),
        "candidate_sha": manifest["source"]["candidate_sha"],
        "diff_sha256": manifest["source"]["diff_sha256"],
        "reused": reused,
        "check_exit": check.returncode,
        "check_output": (check.stdout or check.stderr).strip(),
    }
    print(json.dumps(summary, indent=2))
    if check.returncode != 0:
        return 2
    return 0


if __name__ == "__main__":
    sys.exit(main())

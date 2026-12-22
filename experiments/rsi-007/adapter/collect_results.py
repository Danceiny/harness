#!/usr/bin/env python3
"""Collect the committed RSI-007 results from a run directory and sanitize machine paths.

Copies only the evidence-bearing files (reports, candidate directories, evidence metadata,
meta-call responses) from a run directory into experiments/rsi-007/results/<name>/, and
rewrites machine-specific paths to placeholders (<repo>, <home>, <scratch>) so the committed
files carry no absolute home directory.

  collect_results.py --run DIR --dest DIR --repo REPO [--scratch PREFIX ...]
"""
from __future__ import annotations

import argparse
import re
import shutil
from pathlib import Path

HOME_RE = re.compile(r"/Users/[A-Za-z0-9._-]+")


def sanitize(text: str, repo: Path, scratch_prefixes: list[str]) -> str:
    text = text.replace(str(repo), "<repo>")
    for prefix in scratch_prefixes:
        text = text.replace(prefix, "<scratch>")
    text = HOME_RE.sub("<home>", text)
    text = re.sub(r'"engineer": "[^"]*"', '"engineer": "<scratch-engineer>"', text)
    return text


def copy_sanitized(src: Path, dst: Path, repo: Path, scratch_prefixes: list[str]) -> None:
    dst.parent.mkdir(parents=True, exist_ok=True)
    raw = src.read_text(encoding="utf-8", errors="replace")
    dst.write_text(sanitize(raw, repo, scratch_prefixes), encoding="utf-8")


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--run", required=True)
    parser.add_argument("--dest", required=True)
    parser.add_argument("--repo", required=True)
    parser.add_argument("--scratch", action="append", default=[])
    args = parser.parse_args()
    run, dest, repo = Path(args.run).resolve(), Path(args.dest).resolve(), Path(args.repo).resolve()
    prefixes = sorted(set(args.scratch + ["/tmp", "/private/tmp"]), key=len, reverse=True)

    if dest.exists():
        shutil.rmtree(dest)
    dest.mkdir(parents=True)

    for name in ("comparison.json", "comparison.md"):
        if (run / name).is_file():
            copy_sanitized(run / name, dest / name, repo, prefixes)
    for arm in ("baseline", "direct", "ace"):
        src = run / arm
        if not src.is_dir():
            continue
        if (src / "report.json").is_file():
            copy_sanitized(src / "report.json", dest / arm / "report.json", repo, prefixes)
        cand = src / "candidate"
        if cand.is_dir():
            for name in ("manifest.json", "playbook.md", "candidate.diff"):
                if (cand / name).is_file():
                    copy_sanitized(cand / name, dest / arm / "candidate" / name, repo, prefixes)
        for meta in sorted(src.glob("evidence/*.meta.json")):
            copy_sanitized(meta, dest / "evidence" / meta.name, repo, prefixes)
        for resp in sorted(src.glob("meta/call-*/response.json")):
            copy_sanitized(resp, dest / arm / "meta" / resp.parent.name / "response.json", repo, prefixes)
            prompt = resp.parent / "prompt.txt"
            if prompt.is_file():
                copy_sanitized(prompt, dest / arm / "meta" / resp.parent.name / "prompt.txt", repo, prefixes)
    # In the real run the baseline evidence lives in the shared scratch home, and comparison
    # copies of it may sit at run/evidence.
    for meta in sorted(run.glob("evidence/*.meta.json")):
        copy_sanitized(meta, dest / "evidence" / meta.name, repo, prefixes)
    print(f"collected {dest}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())

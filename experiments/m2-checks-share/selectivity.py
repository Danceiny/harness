#!/usr/bin/env python3
"""How selective the gate's parts are on this repository's own history.

Reads `[[gates.part]]` from a project contract and replays every change in a
window through the same rule the product uses, so the answer is the product's,
not an invented probe:

  * `util::glob_match` (rust/src/util.rs) decides whether a glob matches a path.
  * `config::covers` (rust/src/config.rs) applies `!` globs on top.
  * `tasks::part_keys` (rust/src/tasks.rs) adds a file no part reads to *every*
    part's key, so an unread file makes all parts stale.
  * `tasks` runs the whole gate when every part is stale, else each stale part.

Offline: git and the standard library only. No model is called.

    python3 selectivity.py --unit pr
    python3 selectivity.py --unit commit --since 03637275 --json out.json
"""

import argparse
import json
import re
import subprocess
import sys
import tomllib
from pathlib import Path

# --- the product's glob, ported ----------------------------------------------------------------

def glob_to_regex(pattern: str) -> re.Pattern:
    """Port of `compile` inside util::glob_match. `**/` spans directories, `**`
    spans anything, `*` and `?` stop at `/`."""
    out, i, chars = ["^"], 0, list(pattern)
    while i < len(chars):
        rest = "".join(chars[i:])
        if rest.startswith("**/"):
            out.append("(?:.*/)?")
            i += 3
        elif rest.startswith("**"):
            out.append(".*")
            i += 2
        elif chars[i] == "*":
            out.append("[^/]*")
            i += 1
        elif chars[i] == "?":
            out.append("[^/]")
            i += 1
        else:
            out.append(re.escape(chars[i]))
            i += 1
    out.append("$")
    return re.compile("".join(out))


_CACHE: dict[str, re.Pattern] = {}


def glob_match(path: str, pattern: str) -> bool:
    if pattern not in _CACHE:
        _CACHE[pattern] = glob_to_regex(pattern)
    return _CACHE[pattern].match(path) is not None


def covers(reads: list[str], path: str) -> bool:
    """Port of config::covers: one glob matches and none with `!` in front does."""
    return any(not g.startswith("!") and glob_match(path, g) for g in reads) and not any(
        glob_match(path, g[1:]) for g in reads if g.startswith("!")
    )


# --- the contract -------------------------------------------------------------------------------

def parts_of(contract: Path) -> list[dict]:
    data = tomllib.loads(contract.read_text())
    parts = data.get("gates", {}).get("part", [])
    if not parts:
        sys.exit(f"{contract}: no [[gates.part]] to measure")
    return [{"id": p["id"], "run": p["run"], "reads": p["reads"]} for p in parts]


def stale_parts(paths: list[str], parts: list[dict]) -> tuple[list[str], bool]:
    """Which parts a change makes stale, and whether any file no part reads
    forced them all (tasks::part_keys)."""
    stale: set[str] = set()
    unread = False
    for path in paths:
        by = [covers(p["reads"], path) for p in parts]
        if not any(by):
            unread = True
            stale.update(p["id"] for p in parts)
        else:
            stale.update(p["id"] for p, hit in zip(parts, by) if hit)
    order = [p["id"] for p in parts if p["id"] in stale]
    return order, unread


# --- the history --------------------------------------------------------------------------------

# The part that is not the documentation part, where a project has both. Its `reads` is what
# decides whether a change costs the whole gate.
def heavy_part(parts: list[dict]) -> dict | None:
    light = {"docs", "doc", "documentation"}
    heavy = [p for p in parts if p["id"] not in light]
    return heavy[0] if len(heavy) == 1 else None


def stray_markdown(paths: list[str], parts: list[dict]) -> str | None:
    """Whether this change pulled in the heavy part only through Markdown that the
    documentation part's globs do not claim. `rust/data/**` is called out apart: those
    playbooks are `include_str!`-ed into the binary (rust/src/data.rs), so the heavy part
    reading them is right, not waste. Anything else is a candidate for over-verification --
    a candidate, because whether a test truly reads the file is not decided here."""
    heavy = heavy_part(parts)
    if heavy is None:
        return None
    pulled = [p for p in paths if covers(heavy["reads"], p)]
    if not pulled or not all(p.endswith(".md") for p in pulled):
        return None
    return "embedded" if all(p.startswith("rust/data/") for p in pulled) else "candidate"


def git(repo: Path, *args: str) -> str:
    return subprocess.run(
        ["git", "-C", str(repo), *args], check=True, capture_output=True, text=True
    ).stdout


def units(repo: Path, unit: str, since: str | None) -> list[tuple[str, str]]:
    """(sha, subject) for every change in the window, newest first. No filtering
    beyond the window and the unit: the sample is 'all of them'."""
    span = [f"{since}..HEAD"] if since else ["HEAD"]
    if unit == "commit":
        out = git(repo, "log", "--no-merges", "--format=%H%x09%s", *span)
    elif unit == "pr":
        out = git(repo, "log", "--merges", "--format=%H%x09%s", *span)
    else:
        sys.exit(f"unknown unit {unit}")
    rows = [line.split("\t", 1) for line in out.splitlines() if line.strip()]
    if unit == "pr":
        rows = [r for r in rows if r[1].startswith("Merge pull request")]
    return [(sha, subject) for sha, subject in rows]


def changed(repo: Path, sha: str, unit: str) -> list[str]:
    """The paths a change touched. For a PR, what the merge brought to main
    (`M^1..M`) — the tree the gate would face on integration. Both names of a
    rename count, which is what the page's 'a dangerous file is moved' says."""
    if unit == "pr":
        out = git(repo, "diff", "--name-only", f"{sha}^1", sha)
    else:
        out = git(repo, "diff-tree", "--no-commit-id", "--name-only", "-r", sha)
    return [p for p in out.splitlines() if p.strip()]


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--repo", type=Path, default=Path(__file__).resolve().parents[2])
    ap.add_argument("--contract", type=Path, default=None)
    ap.add_argument("--unit", choices=["commit", "pr"], default="pr")
    ap.add_argument("--since", default=None, help="measure only <since>..HEAD")
    ap.add_argument("--json", type=Path, default=None)
    ap.add_argument("--rows", action="store_true", help="put every change in the JSON too")
    args = ap.parse_args()

    contract = args.contract or args.repo / ".harness" / "project.toml"
    parts = parts_of(contract)
    whole_ids = {p["id"] for p in parts}

    rows = []
    for sha, subject in units(args.repo, args.unit, args.since):
        paths = changed(args.repo, sha, args.unit)
        if not paths:
            continue  # an empty merge verifies nothing
        stale, unread = stale_parts(paths, parts)
        rows.append(
            {
                "sha": sha[:8],
                "subject": subject,
                "files": len(paths),
                "stale": stale,
                "unread": unread,
                "whole": set(stale) == whole_ids,
                "stray_markdown": stray_markdown(paths, parts),
            }
        )

    total = len(rows)
    if not total:
        sys.exit("no changes in the window")
    whole = sum(1 for r in rows if r["whole"])
    by_set: dict[str, int] = {}
    for r in rows:
        key = "+".join(r["stale"]) or "(none)"
        by_set[key] = by_set.get(key, 0) + 1

    stray = {
        kind: sum(1 for r in rows if r["stray_markdown"] == kind)
        for kind in ("candidate", "embedded")
    }
    report = {
        "contract": str(contract.relative_to(args.repo)),
        "head": git(args.repo, "rev-parse", "HEAD").strip()[:8],
        "unit": args.unit,
        "since": args.since,
        "parts": parts,
        "changes": total,
        "whole_gate": whole,
        "whole_gate_share": round(whole / total, 4),
        "part_only": total - whole,
        "part_only_share": round((total - whole) / total, 4),
        "by_stale_set": dict(sorted(by_set.items(), key=lambda kv: -kv[1])),
        "unread_files": sum(1 for r in rows if r["unread"]),
        "whole_gate_for_markdown_only": stray,
    }

    print(f"contract {contract}")
    print(f"head {report['head']}  unit {args.unit}  window {args.since or 'all history'}")
    print(f"parts: {', '.join(p['id'] for p in parts)}")
    print(f"\nchanges measured: {total}  (no sampling: every change in the window)")
    print(f"  ran the whole gate: {whole} ({whole / total:.1%})")
    print(f"  ran a part only:    {total - whole} ({(total - whole) / total:.1%})")
    print("\nby the set of parts a change made stale:")
    for key, count in report["by_stale_set"].items():
        print(f"  {key:<20} {count:>5}  {count / total:>6.1%}")
    if stray["candidate"] or stray["embedded"]:
        print("\nof the changes that ran the whole gate, those whose only heavy-part files were .md:")
        print(f"  {stray['candidate']:>5}  {stray['candidate'] / total:>6.1%}  outside rust/data/: a candidate for over-verification")
        print(f"  {stray['embedded']:>5}  {stray['embedded'] / total:>6.1%}  under rust/data/: include_str!-ed, so the gate is right to run")
    if args.json:
        # The summary alone by default: every row is reproducible from this repository and
        # the four dumps together outweigh the rest of the experiment.
        body = {**report, "rows": rows} if args.rows else report
        args.json.write_text(json.dumps(body, indent=2, default=list) + "\n")
        print(f"\nwrote {args.json}")


if __name__ == "__main__":
    main()

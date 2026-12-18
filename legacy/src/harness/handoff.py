"""The per-task handoff document.

A handoff is what lets a different model, a different agent tool or a cloud
runner continue the task without the conversation that produced it. It lives
next to the task (``<state dir>/<task>/HANDOFF.md``), is committed and pushed
with the code, and refers to files by workspace-relative path so it reads the
same on every machine.

The block between the ``harness:meta`` markers is rewritten by harness from the
task record; everything below it belongs to whoever is doing the work.
"""
from __future__ import annotations

import os
import re
from pathlib import Path

from . import util

FILE = "HANDOFF.md"
META_BEGIN = "<!-- harness:meta:begin — rewritten by `harness`; write below this block -->"
META_END = "<!-- harness:meta:end -->"
_META_BLOCK = re.compile(r"<!-- harness:meta:begin.*?<!-- harness:meta:end -->", re.DOTALL)
LOG_HEADING = "## Log"

SECTIONS = (
    ("## Current state", "_What works, what does not, what was tried. Facts with evidence ids, not narration._"),
    ("## Decisions", "_Decision — why — alternatives rejected._"),
    ("## Next steps", "_Ordered. The first line is what whoever picks this up does next._"),
    ("## References", "_Workspace-relative paths, URLs, evidence ids. No absolute paths._"),
)


def path_for(project, task) -> Path:
    return project.tasks_dir / task["id"] / FILE


def render_meta(task: dict) -> str:
    from . import tasks  # late import: tasks imports this module

    lines = [META_BEGIN]
    lines.append("| | |")
    lines.append("|---|---|")
    lines.append("| Task | `%s` |" % task["id"])
    lines.append("| State | %s · %s |" % (task["state"], tasks.priority(task)))
    lines.append("| Due | %s |" % (task.get("deadline") or "none"))
    lines.append("| Owner | %s |" % (task.get("owner") or "unassigned"))
    if task.get("branch"):
        lines.append("| Branch | `%s` |" % task["branch"])
    lines.append("| Updated | %s |" % task.get("updated", ""))
    lines.append("")
    if task.get("goal"):
        lines.append("**Goal** — %s" % task["goal"])
        lines.append("")
    if task.get("summary"):
        lines.append("**Conclusion** — %s" % task["summary"])
        lines.append("")
    if task.get("blocked"):
        blocked = task["blocked"]
        lines.append("**Blocked** — %s · needs: %s" % (blocked.get("reason", ""), blocked.get("need", "")))
        lines.append("")
    closing = task.get("result") or {}
    final = {entry["id"]: entry for entry in closing.get("items") or []}
    if closing:
        proven = ["%s%s" % (entry["id"], (" [%s]" % entry["evidence"]) if entry.get("evidence") else "")
                  for entry in closing.get("items") or [] if entry.get("status") == "pass"]
        lines.append("**Closed** — at `%s`, %s; passed: %s" % (
            (closing.get("head") or "")[:12] or "no commit", closing.get("at", ""), ", ".join(proven) or "nothing"))
        lines.append("")
    lines.append("**Definition of Done** (plus the project's generic items; `harness dod check`)")
    if task.get("dod"):
        for item in task["dod"]:
            verdict = final.get(item["id"]) or {}
            mark = "x" if item["status"] in ("attested", "waived") or verdict.get("status") == "pass" else " "
            suffix = ""
            if item.get("check"):
                suffix = " — check: `%s`" % item["check"]
                if verdict.get("status") == "pass":
                    suffix += " — passed%s" % ((" [%s]" % verdict["evidence"]) if verdict.get("evidence") else "")
            if item["status"] == "waived":
                suffix += " — waived: %s" % item.get("why", "")
            elif item["status"] == "attested":
                suffix += " — attested: %s" % util.one_line(item.get("evidence", ""), 160)
            lines.append("- [%s] `%s` %s%s" % (mark, item["id"], item["text"], suffix))
    else:
        lines.append("- _no task-specific item yet: add acceptance with `harness dod add`_")
    lines.append(META_END)
    return "\n".join(lines)


def render_new(task: dict) -> str:
    parts = ["# Handoff — %s" % task["title"], "", render_meta(task), ""]
    for heading, placeholder in SECTIONS:
        parts += [heading, placeholder, ""]
    parts += [LOG_HEADING, "- %s created" % task["created"], ""]
    return "\n".join(parts)


def refresh(project, task: dict) -> Path:
    """Create the handoff if missing, else rewrite only the managed block."""
    path = path_for(project, task)
    if not path.is_file():
        util.atomic_write(path, render_new(task))
        return path
    text, eol = _read(path)
    block = render_meta(task).replace("\n", eol)
    if _META_BLOCK.search(text):
        updated = _META_BLOCK.sub(lambda _match: block, text, count=1)
    else:  # someone deleted the block: put it back under the title
        lines = text.split(eol)
        insert_at = 1 if lines and lines[0].startswith("# ") else 0
        updated = eol.join(lines[:insert_at] + ["", block, ""] + lines[insert_at:])
    if updated != text:
        util.atomic_write(path, updated)
    return path


def _read(path: Path) -> tuple:
    """(text exactly as saved, its line ending): what a person wrote is kept byte for byte."""
    with open(path, "r", encoding="utf-8", newline="") as handle:
        text = handle.read()
    return text, "\r\n" if "\r\n" in text else "\n"


def checkpoint(project, task: dict, message: str) -> Path:
    """Append one dated line to the log: the cheapest way to keep a handoff current."""
    path = refresh(project, task)
    text, eol = _read(path)
    text = text.rstrip("\r\n")
    if LOG_HEADING not in text:
        text += eol * 2 + LOG_HEADING
    entry = "- %s %s" % (util.iso(util.now()), " ".join(message.split()))
    util.atomic_write(path, text + eol + entry + eol)
    return path


def log_entries(text: str) -> list:
    if LOG_HEADING not in text:
        return []
    tail = text.split(LOG_HEADING, 1)[1]
    return [line for line in tail.splitlines() if line.startswith("- ")]


# --- portability check ---------------------------------------------------------------

_LINK = re.compile(r"(?<!\!)\[[^\]\n]*\]\(([^)\s]+)(?:\s+\"[^\"]*\")?\)")
_ABSOLUTE = re.compile(
    r"(?<![\w./:-])(?:/(?:Users|home|root|private|var/folders|tmp|opt|mnt|Volumes)/[^\s`)\"']*"
    r"|~/[^\s`)\"']*|[A-Za-z]:\\[^\s`)\"']*|file://[^\s`)\"']*)")


def check(project, task: dict) -> list:
    """Problems that would stop another agent, on another machine, from resuming."""
    path = path_for(project, task)
    if not path.is_file():
        return ["%s is missing (run `harness checkpoint -m ...`)" % project.relative(path)]
    text = path.read_text(encoding="utf-8")
    # The managed block is blanked, not removed: line numbers stay those of the file.
    body = _META_BLOCK.sub(lambda match: "\n" * match.group(0).count("\n"), text)
    problems = []
    root = str(project.root.resolve())
    home = str(Path.home())
    in_fence = False
    for number, line in enumerate(body.splitlines(), 1):
        if line.lstrip().startswith(("```", "~~~")):
            in_fence = not in_fence
        # Output pasted in a code fence is evidence, not a reference.
        if in_fence:
            continue
        hits = [match.group(0) for match in _ABSOLUTE.finditer(line)]
        for prefix in (root, home):
            if prefix and prefix in line and not any(hit.startswith(prefix) for hit in hits):
                hits.append(prefix)
        for hit in hits:
            problems.append("line %d: absolute path %s — use a workspace-relative path"
                            % (number, util.truncate(hit, 60)))
        for match in _LINK.finditer(line):
            target = match.group(1)
            if re.match(r"[A-Za-z][A-Za-z0-9+.-]*:", target) or target.startswith("#"):
                continue  # URL, mailto:, or an in-page anchor
            clean = re.sub(r"(#.*|:\d+(?::\d+)?)$", "", target)
            if not clean or os.path.isabs(clean):
                continue  # absolute targets were reported above
            if not ((project.root / clean).exists() or (path.parent / clean).exists()):
                problems.append("line %d: link target %s does not exist in the workspace" % (number, clean))
    if len(log_entries(body)) < 2 and _untouched(body):
        problems.append("nothing recorded since creation: run `harness checkpoint -m \"<state, decisions, next>\"`")
    return problems


def _untouched(body: str) -> bool:
    return all(placeholder in body for _heading, placeholder in SECTIONS)

#!/usr/bin/env python3
"""M3 route-checkpoint replay over Claude Code session transcripts (read-only, offline).

Reads JSONL transcripts from a directory (default: $HOME/.claude/projects), replays the
repeated-command trigger of the route note on a fixed sequence (no wall clock), and prints
counts. Only the repeated-command trigger is replayed: transcripts carry no task deadline or
checkpoint, so the time trigger cannot be computed from them.

Rules mirrored from rust/src/hooks.rs:
  * tool calls are deduplicated by tool_use_id (the same call can be echoed several times);
  * a failure is a tool_result with is_error true;
  * the command is whitespace-normalized and digested (sha256, 16 hex); equal commands share it;
  * an edit tool (Edit/Write/MultiEdit/NotebookEdit/write_file/edit_file/apply_patch) between
    two failures starts a new run;
  * a pass (non-error result) of the same command clears its run;
  * the note fires once per run at 3 consecutive failures (same_command_failures = 3).

Usage: python3 experiments/m3-route-replay/replay.py [--dir DIR] [--json OUT]
"""
import argparse
import collections
import glob
import hashlib
import json
import os
import re
import sys

EDIT_TOOLS = {"Edit", "Write", "MultiEdit", "NotebookEdit", "write_file", "edit_file", "apply_patch"}
LIMIT = 3


def normalize(command):
    return re.sub(r"\s+", " ", command or "").strip()


def digest(normalized):
    return hashlib.sha256(normalized.encode("utf-8", "replace")).hexdigest()[:16]


def replay_file(path):
    uses = {}
    seen_results = set()
    seq = []
    try:
        with open(path, errors="replace") as handle:
            for line in handle:
                try:
                    record = json.loads(line)
                except Exception:
                    continue
                message = record.get("message")
                if not isinstance(message, dict):
                    continue
                content = message.get("content")
                if not isinstance(content, list):
                    continue
                for block in content:
                    if not isinstance(block, dict):
                        continue
                    if block.get("type") == "tool_use":
                        ident = block.get("id")
                        if ident in uses:
                            continue
                        uses[ident] = (block.get("name"), block.get("input"))
                    elif block.get("type") == "tool_result":
                        ident = block.get("tool_use_id")
                        if ident in seen_results:
                            continue
                        seen_results.add(ident)
                        name, tool_input = uses.get(ident, (None, None))
                        seq.append((name, tool_input, block))
    except OSError:
        return None
    current = ""
    count = 0
    noted = False
    dirty = False
    hints = []
    stats = collections.Counter()
    for name, tool_input, block in seq:
        if name in EDIT_TOOLS:
            dirty = True
            stats["edits"] += 1
            continue
        if name != "Bash":
            continue
        command = tool_input.get("command", "") if isinstance(tool_input, dict) else (tool_input or "")
        text = normalize(command)
        if not text:
            continue
        key = digest("Bash\0" + text)
        if block.get("is_error"):
            stats["failures"] += 1
            if current == key:
                if dirty:
                    count, noted, dirty = 1, False, False
                else:
                    count += 1
            else:
                current, count, noted, dirty = key, 1, False, False
            if count >= LIMIT and not noted:
                noted = True
                hints.append({"digest": key, "count": count, "command": text[:160]})
        else:
            stats["successes"] += 1
            if current == key:
                current, count, noted, dirty = "", 0, False, False
    return stats, hints


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--dir", default=os.path.join(os.path.expanduser("~"), ".claude", "projects"))
    parser.add_argument("--json", default="")
    args = parser.parse_args()
    files = sorted(glob.glob(os.path.join(args.dir, "*", "*.jsonl")))
    totals = collections.Counter()
    hints = []
    sessions_with_hints = 0
    for path in files:
        result = replay_file(path)
        if result is None:
            continue
        stats, found = result
        totals.update(stats)
        totals["sessions"] += 1
        if found:
            sessions_with_hints += 1
            for hint in found:
                hints.append({"session": os.path.basename(path), **hint})
    report = {
        "sessions": totals["sessions"],
        "bash_successes": totals["successes"],
        "bash_failures": totals["failures"],
        "edits": totals["edits"],
        "notes": len(hints),
        "sessions_with_notes": sessions_with_hints,
        "hints": hints,
    }
    print(json.dumps(report, indent=1))
    if args.json:
        with open(args.json, "w") as handle:
            json.dump(report, handle, indent=1)
            handle.write("\n")
    return 0


if __name__ == "__main__":
    sys.exit(main())

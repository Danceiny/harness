#!/usr/bin/env python3
"""ECO-02 stand-in for the OpenCode in-process plugin bridge (the "staged plugin bridge").

OpenCode 2.6.5 plugins are in-process (@opencode-ai/plugin 1.2.27): the plugin object exposes
`chat.message`, `tool.execute.before`, `tool.execute.after` and `event`. Throwing inside
`tool.execute.before` blocks the tool call. This Python bridge implements the same hook names
for the offline replay and shells out to the borrowed-adapter stand-in
(`agent-hooks hook --harness opencode`); it is NOT the real agent-hooks plugin bridge.
"""
from __future__ import annotations

import json
import os
import subprocess
import sys
from pathlib import Path

MANIFEST = Path("~/.config/opencode/plugins/eco02-agent-hooks.json")


def manifest_path() -> Path:
    home = Path(os.environ.get("HOME") or str(Path.home()))
    return home / ".config" / "opencode" / "plugins" / "eco02-agent-hooks.json"


def dispatch(payload: dict) -> dict:
    path = manifest_path()
    if not path.is_file():
        return {"event": payload.get("type", ""), "decision": "allow", "action": "pass", "exit": 0,
                "reason": "no plugin manifest", "context": ""}
    manifest = json.loads(path.read_text(encoding="utf-8"))
    adapter = manifest["adapter"]
    proc = subprocess.run(
        [sys.executable, adapter, "hook", "--harness", "opencode"],
        input=json.dumps(payload),
        capture_output=True,
        text=True,
    )
    try:
        result = json.loads(proc.stdout) if proc.stdout.strip() else {}
    except json.JSONDecodeError:
        result = {}
    decision = result.get("decision") or ("block" if proc.returncode == 2 else "allow")
    event = payload.get("type", "")
    out = {
        "event": event,
        "decision": decision,
        "reason": result.get("reason", ""),
        "context": result.get("context", ""),
        "exit": proc.returncode,
    }
    if event == "tool.execute.before" and decision == "block":
        out["action"] = "throw"
    elif event == "session.idle" and decision == "block":
        out["action"] = "continue"
    else:
        out["action"] = "pass"
    return out


def main() -> int:
    raw = sys.stdin.read()
    payload = json.loads(raw) if raw.strip() else {}
    print(json.dumps(dispatch(payload)))
    return 0


if __name__ == "__main__":
    sys.exit(main())

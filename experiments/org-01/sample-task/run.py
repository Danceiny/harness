#!/usr/bin/env python3
"""Run the ORG-01 sample task with one headless worker following the harness-rd draft.

Usage: python3 experiments/org-01/sample-task/run.py [--model MODEL] [--budget-usd 3.00] [--timeout-s 480]

The worker runs in a scratch directory that holds a copy of the draft (`draft/`) and the task
brief (`task.md`), with a scratch HOME and HARNESS_HOME. It is `claude -p --restricted --tools
"Read Write Edit Glob Grep" --permission-mode acceptEdits --output-format stream-json --verbose`.
The stream is saved as `result.stream.jsonl`; `result.summary.json` records the wall time, the
first timestamp at which `out/APPROVAL.md` existed (first-usable time), the tool calls and the
cost. Standard library only.
"""
import argparse, datetime, json, os, shutil, subprocess, sys, tempfile, time
from pathlib import Path

HERE = Path(__file__).resolve().parent
DRAFT = HERE.parent / "drafts" / "harness-rd"
DEFAULT_MODEL = "ccs-claude-openai--deepseek-v4.1-flash-1214[1m]"


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--model", default=DEFAULT_MODEL)
    ap.add_argument("--budget-usd", default="3.00")
    ap.add_argument("--timeout-s", type=int, default=480)
    ap.add_argument("--keep", action="store_true")
    args = ap.parse_args()

    scratch = Path(tempfile.mkdtemp(prefix="org01-sample-"))
    work = scratch / "work"
    home = scratch / "home"
    work.mkdir(); home.mkdir()
    shutil.copytree(DRAFT, work / "draft")
    shutil.copy(HERE / "task.md", work / "task.md")
    (work / "out").mkdir()
    prompt = (HERE / "task.md").read_text(encoding="utf-8")
    env = dict(os.environ)
    env.update({"HOME": str(home), "HARNESS_HOME": str(home / ".harness"), "LANG": "en_US.UTF-8", "TZ": "UTC"})
    argv = [
        "claude", "-p", "--restricted", "--model", args.model,
        "--tools", "Read Write Edit Glob Grep",
        "--permission-mode", "acceptEdits", "--no-session-persistence",
        "--output-format", "stream-json", "--verbose",
        "--max-budget-usd", args.budget_usd,
        prompt,
    ]
    started = datetime.datetime.now(datetime.timezone.utc)
    t0 = time.monotonic()
    proc = subprocess.Popen(argv, cwd=str(work), env=env, stdin=subprocess.DEVNULL,
                            stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
    events = []
    first_usable = None
    first_usable_wall_s = None
    target = work / "out" / "APPROVAL.md"
    import threading
    def watch():
        nonlocal first_usable, first_usable_wall_s
        while proc.poll() is None:
            if target.exists() and target.stat().st_size > 0 and first_usable is None:
                first_usable = datetime.datetime.now(datetime.timezone.utc)
                first_usable_wall_s = round(time.monotonic() - t0, 1)
                break
            time.sleep(0.5)
    th = threading.Thread(target=watch, daemon=True); th.start()
    tool_calls = []
    for line in proc.stdout:
        line = line.strip()
        if not line:
            continue
        try:
            ev = json.loads(line)
        except json.JSONDecodeError:
            continue
        events.append(ev)
        if ev.get("type") == "assistant":
            for block in ev.get("message", {}).get("content", []) or []:
                if block.get("type") == "tool_use":
                    tool_calls.append({"at": ev.get("timestamp"), "tool": block.get("name"),
                                       "input": {k: (v[:120] if isinstance(v, str) else v) for k, v in (block.get("input") or {}).items()}})
    stderr = proc.stderr.read()
    proc.wait()
    ended = datetime.datetime.now(datetime.timezone.utc)
    wall = round(time.monotonic() - t0, 1)
    if target.exists() and target.stat().st_size > 0 and first_usable is None:
        first_usable = ended
        first_usable_wall_s = wall
    result = next((e for e in events if e.get("type") == "result"), {})
    summary = {
        "model": args.model,
        "started_utc": started.strftime("%Y-%m-%dT%H:%M:%SZ"),
        "ended_utc": ended.strftime("%Y-%m-%dT%H:%M:%SZ"),
        "wall_s": wall,
        "first_usable_utc": first_usable.strftime("%Y-%m-%dT%H:%M:%SZ") if first_usable else None,
        "first_usable_wall_s": first_usable_wall_s,
        "exit_code": proc.returncode,
        "is_error": result.get("is_error"),
        "subtype": result.get("subtype"),
        "result_text": (result.get("result") or "")[:600],
        "total_cost_usd": result.get("total_cost_usd"),
        "num_turns": result.get("num_turns"),
        "usage": result.get("usage"),
        "tool_calls": tool_calls,
        "stderr_head": stderr[:400],
    }
    (HERE / "result.stream.jsonl").write_text("\n".join(json.dumps(e, ensure_ascii=False) for e in events) + "\n", encoding="utf-8")
    (HERE / "result.summary.json").write_text(json.dumps(summary, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    if (work / "out").exists():
        shutil.rmtree(HERE / "out", ignore_errors=True)
        shutil.copytree(work / "out", HERE / "out")
    if not args.keep:
        shutil.rmtree(scratch, ignore_errors=True)
    print(json.dumps({k: summary[k] for k in ["wall_s", "first_usable_utc", "first_usable_wall_s", "exit_code", "is_error", "subtype", "total_cost_usd", "num_turns", "result_text"]}, indent=1, ensure_ascii=False))
    print("tool calls:", len(tool_calls))
    return 0 if proc.returncode == 0 else 1


if __name__ == "__main__":
    raise SystemExit(main())

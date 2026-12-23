#!/usr/bin/env python3
"""ECO-01 (issue #27): one real upstream upgrade drill of the Claude Code CLI on two pinned versions.

Runs the same small real task (cap `retry.backoff` at 8 s in a fixture repository wired to harness)
with two pinned Claude Code binaries, each in its own scratch machine (`HARNESS_HOME`, `HOME`,
`CLAUDE_CONFIG_DIR` under --scratch; never the real ones), with a foreign Stop hook planted in the
scratch `settings.json` before `harness integrate claude`:

  1. setup / init / integrate claude; foreign hooks kept, 7 harness hooks merged in;
  2. deterministic hook probes through the installed commands: Stop refuses with an open DoD
     (exit 2), `stop_hook_active: true` releases (exit 0; later versions refuse here too); a force-push PreToolUse is refused (exit 2);
  3. the live task: `claude -p ... --output-format stream-json --include-hook-events` on the wiring;
     the model edits retry.py, runs `harness dod check`, checkpoints, triages the human message;
  4. post-run state: DoD, evidence ids, session/transcript kept, journal, hook events from the stream;
  5. rollback probe: after the 2.1.353 drill the 2.1.352 binary runs a tiny session in the same
     scratch machine — hooks still fire and the task/evidence stay intact;
  6. uninstall round trip in a copy of the scratch machine: `harness integrate claude --remove`
     restores `settings.json` byte for byte (with a simulated registered chat channel as the human).

Writes sanitized results under experiments/eco-01/results/. The live step spends real model money:
--budget is `--max-budget-usd` handed to each binary. Standard library only.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
import time
import uuid
from pathlib import Path

HERE = Path(__file__).resolve().parent
DEFAULT_MODEL = "ccs-claude-openai--deepseek-v4.1-flash-1214[1m]"
VERSIONS = ["2.1.352", "2.1.353"]
SYSTEM_PATH = "/usr/bin:/bin:/usr/sbin:/sbin"


def utc_now() -> str:
    return time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with open(path, "rb") as handle:
        for chunk in iter(lambda: handle.read(1 << 20), b""):
            digest.update(chunk)
    return digest.hexdigest()


def default_bin(version: str) -> Path:
    return Path.home() / ".local/share/claude/versions" / version


def write_json(path: Path, value) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(value, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")


def run(argv, cwd=None, env=None, timeout=120, stdin_text=None):
    started = time.time()
    proc = subprocess.run(
        argv, cwd=str(cwd) if cwd else None, env=env, input=stdin_text,
        capture_output=True, text=True, timeout=timeout,
    )
    return {
        "argv": [str(a) for a in argv],
        "exit": proc.returncode,
        "stdout": proc.stdout,
        "stderr": proc.stderr,
        "seconds": round(time.time() - started, 3),
    }


def clean_env(scratch: Path, version_dir: Path, extra=None):
    env = {
        "PATH": f"{version_dir / 'bin'}:{SYSTEM_PATH}",
        "HOME": str(scratch / "home"),
        "HARNESS_HOME": str(scratch / "harness"),
        "CLAUDE_CONFIG_DIR": str(scratch / "claude"),
        "LANG": "en_US.UTF-8",
        "TZ": "UTC",
    }
    if extra:
        env.update({k: v for k, v in extra.items() if v is not None})
    return env


def harness(scratch: Path, version_dir: Path, *args, extra=None, timeout=120, stdin_text=None):
    return run([str(version_dir / "bin" / "harness"), *args], cwd=scratch / "repo",
               env=clean_env(scratch, version_dir, extra), timeout=timeout, stdin_text=stdin_text)


def sanitize(value, replacements):
    if isinstance(value, str):
        for old, new in replacements:
            if old:
                value = value.replace(old, new)
        return value
    if isinstance(value, list):
        return [sanitize(item, replacements) for item in value]
    if isinstance(value, dict):
        return {key: sanitize(item, replacements) for key, item in value.items()}
    return value


def installed_hooks(settings: dict):
    """event -> list of command strings in the tool's settings.json."""
    out = {}
    for event, groups in (settings.get("hooks") or {}).items():
        for group in groups or []:
            for hook in group.get("hooks") or []:
                out.setdefault(event, []).append(hook.get("command", ""))
    return out


def harness_hook_command(settings: dict, event: str) -> str:
    for command in installed_hooks(settings).get(event, []):
        if "hook " in command and "harness" in command:
            return command
    return ""


def foreign_hook_command(settings: dict, event: str) -> str:
    for command in installed_hooks(settings).get(event, []):
        if "foreign-stop.sh" in command:
            return command
    return ""


def probe(scratch: Path, version_dir: Path, command: str, payload: dict, timeout=60, extra=None):
    result = run(["/bin/sh", "-c", command], cwd=scratch / "repo",
                 env=clean_env(scratch, version_dir, extra), timeout=timeout, stdin_text=json.dumps(payload))
    return {
        "exit": result["exit"],
        "stdout_head": result["stdout"][:400],
        "stderr_head": result["stderr"][:700],
    }


def prepare(version: str, binary: Path, scratch: Path, harness_bin: Path):
    if scratch.exists():
        shutil.rmtree(scratch)
    version_dir = scratch
    for name in ("home", "claude", "harness", "repo", "bin", "logs"):
        (version_dir / name).mkdir(parents=True)
    shutil.copy2(harness_bin, version_dir / "bin" / "harness")
    (version_dir / "bin" / "harness").chmod(0o755)
    # Foreign hooks the engineer already had: a SessionStart and a Stop that records and allows.
    (version_dir / "bin" / "foreign-stop.sh").write_text(
        "#!/bin/sh\n"
        "cat > /dev/null\n"
        f'echo "$1" >> "{version_dir}/logs/foreign.log"\n'
        "printf '{}\\n'\n"
        "exit 0\n",
        encoding="utf-8",
    )
    (version_dir / "bin" / "foreign-stop.sh").chmod(0o755)
    settings = {
        "hooks": {
            "SessionStart": [{"hooks": [{"type": "command", "command": f"{version_dir}/bin/foreign-stop.sh session-start", "timeout": 10}]}],
            "Stop": [{"hooks": [{"type": "command", "command": f"{version_dir}/bin/foreign-stop.sh stop", "timeout": 10}]}],
        }
    }
    write_json(version_dir / "claude" / "settings.json", settings)
    shutil.copy2(version_dir / "claude" / "settings.json", version_dir / "logs" / "settings.before.json")
    repo = version_dir / "repo"
    shutil.copy2(HERE / "fixture" / "retry.py", repo / "retry.py")
    shutil.copy2(HERE / "fixture" / "check.sh", repo / "check.sh")
    (repo / "check.sh").chmod(0o755)
    git_env = clean_env(scratch, version_dir, {"GIT_CONFIG_GLOBAL": "/dev/null", "GIT_CONFIG_NOSYSTEM": "1"})
    run(["git", "init", "-q", "-b", "main"], cwd=repo, env=git_env)
    run(["git", "config", "user.email", "eco01@example.invalid"], cwd=repo, env=git_env)
    run(["git", "config", "user.name", "eco01"], cwd=repo, env=git_env)
    return version_dir, git_env


def standin_401(port_file: Path):
    """A local HTTP stand-in that answers every request with 401: no model spend, hooks still run."""
    import http.server
    import threading

    class Handler(http.server.BaseHTTPRequestHandler):
        protocol_version = "HTTP/1.0"

        def do_POST(self):
            length = int(self.headers.get("Content-Length") or 0)
            if length:
                self.rfile.read(length)
            body = b'{"type":"error","error":{"type":"authentication_error","message":"stand-in 401"}}'
            self.send_response(401)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(body)))
            self.send_header("Connection", "close")
            self.end_headers()
            self.wfile.write(body)

        def do_GET(self):
            self.send_response(401)
            self.send_header("Connection", "close")
            self.end_headers()

        def log_message(self, *args):
            pass

    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    port_file.write_text(str(server.server_address[1]), encoding="utf-8")
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()
    return server


def disable_all_hooks_probe(binary: Path, scratch: Path, version_dir: Path, port: int):
    """Which `disableAllHooks` wins: user vs project `.claude/settings.json` (upstream 2.1.353 change).

    Runs the real binary against a local 401 stand-in so no model turn is paid for; SessionStart
    hooks fire before the API call, so a marker file says whether hooks loaded.
    """
    import tempfile

    scenarios = {
        "user_true_project_false": {"user": True, "project": False, "project_unset": False},
        "user_true_project_unset": {"user": True, "project": None, "project_unset": True},
        "user_unset_project_true": {"user": None, "project": True, "project_unset": False},
    }
    out = {}
    base = scratch / "disable-all-hooks"
    if base.exists():
        shutil.rmtree(base)
    for name, spec in scenarios.items():
        case = base / name
        for sub in ("home", "cfg", "proj/.claude"):
            (case / sub).mkdir(parents=True)
        marker = case / "marker.txt"
        user_settings = {"hooks": {"SessionStart": [{"hooks": [{"type": "command", "command": f"echo user >> {marker}"}]}]}}
        if spec["user"] is not None:
            user_settings["disableAllHooks"] = spec["user"]
        write_json(case / "cfg" / "settings.json", user_settings)
        project_settings = {"hooks": {"SessionStart": [{"hooks": [{"type": "command", "command": f"echo project >> {marker}"}]}]}}
        if not spec["project_unset"]:
            project_settings["disableAllHooks"] = spec["project"]
        write_json(case / "proj" / ".claude" / "settings.json", project_settings)
        env = {
            "PATH": SYSTEM_PATH, "HOME": str(case / "home"), "CLAUDE_CONFIG_DIR": str(case / "cfg"),
            "LANG": "en_US.UTF-8", "TZ": "UTC",
            "ANTHROPIC_BASE_URL": f"http://127.0.0.1:{port}", "ANTHROPIC_AUTH_TOKEN": "PROXY_standin",
        }
        argv = [
            str(binary), "-p", "--session-id", str(uuid.uuid4()), "--model", "standin-model",
            "--tools", "", "--max-turns", "1", "--max-budget-usd", "0.01",
            "--output-format", "json", "--debug=hooks", "--debug-file", str(case / "debug.txt"),
            "Reply with one word: ok",
        ]
        try:
            res = run(argv, cwd=case / "proj", env=env, timeout=8)
            exit_code = res["exit"]
            err = res["stderr"][-300:]
        except subprocess.TimeoutExpired:
            exit_code = -1
            err = "Expected: the turn did not complete against the 401 stand-in (hooks fire before the model request)"
        fired = marker.read_text(encoding="utf-8").split() if marker.exists() else []
        debug_lines = []
        debug_file = case / "debug.txt"
        if debug_file.exists():
            debug_lines = [line.split("Hooks: ", 1)[1][:140] for line in debug_file.read_text(encoding="utf-8", errors="replace").splitlines()
                           if "Hooks: SessionStart" in line]
        out[name] = {
            "user_disableAllHooks": spec["user"],
            "project_disableAllHooks": spec["project"] if not spec["project_unset"] else "unset",
            "hooks_fired": fired,  # ["user"] / ["project"] / both / []
            "user_hook_fired": "user" in fired,
            "project_hook_fired": "project" in fired,
            "exit": exit_code,
            "debug_sessionstart": debug_lines[:4],
            "stderr_tail": err,
        }
    return out


def drill(version: str, binary: Path, scratch_root: Path, result_dir: Path, args, other_bin):
    scratch = scratch_root / version
    version_dir, git_env = prepare(version, binary, scratch, args.harness_bin)
    repo = version_dir / "repo"
    steps = {}

    steps["version"] = run([str(binary), "--version"], env=clean_env(scratch, version_dir), timeout=30)
    steps["setup"] = harness(scratch, version_dir, "setup", "--name", "ECO-01 Drill", "--role", "tester", "--id", "eco01")
    steps["init"] = harness(scratch, version_dir, "init", "--verify", "sh check.sh")
    run(["git", "add", "-A"], cwd=repo, env=git_env)
    run(["git", "commit", "-qm", "seed: retry fixture and harness contract"], cwd=repo, env=git_env)
    project_toml = repo / ".harness" / "project.toml"
    project_toml.write_text(project_toml.read_text(encoding="utf-8") +
                            '\n[dod]\ndisable = ["committed"]\n', encoding="utf-8")
    run(["git", "add", "-A"], cwd=repo, env=git_env)
    run(["git", "commit", "-qm", "contract: disable committed for a file-only drill task"], cwd=repo, env=git_env)
    engineer_toml = version_dir / "harness" / "engineers" / "default" / "engineer.toml"
    engineer_toml.write_text(engineer_toml.read_text(encoding="utf-8") +
                             '\n[auth]\nchannels = ["chat"]\n', encoding="utf-8")
    # Simulated human: accepting the loosened contract through a registered chat channel (scratch only).
    steps["accept"] = harness(scratch, version_dir, "init", "--accept", extra={"HARNESS_HUMAN_CHANNEL": "chat"})
    steps["integrate"] = harness(scratch, version_dir, "integrate", "claude")

    session_id = str(uuid.uuid4())
    steps["task_new"] = harness(
        scratch, version_dir, "task", "new", "ECO-01 drill: cap retry backoff", "--due", "2h",
        "--check", "retry.backoff caps at 8s :: sh check.sh", extra={"HARNESS_SESSION": session_id},
    )
    match = re.search(r"(T-[A-Za-z0-9-]+)", steps["task_new"]["stdout"])
    task_id = match.group(1) if match else ""
    steps["checkpoint"] = harness(scratch, version_dir, "checkpoint", "-m", "fixture ready; D1 open",
                                  extra={"HARNESS_SESSION": session_id})
    steps["integrate_dry_run"] = harness(scratch, version_dir, "integrate", "claude", "--dry-run")

    settings_after = json.loads((version_dir / "claude" / "settings.json").read_text(encoding="utf-8"))
    hooks_after = installed_hooks(settings_after)
    wiring = {
        "events": {event: len(cmds) for event, cmds in hooks_after.items()},
        "harness_commands": sum(1 for cmds in hooks_after.values() for c in cmds if "harness" in c and "hook " in c),
        "foreign_commands": sum(1 for cmds in hooks_after.values() for c in cmds if "foreign-stop.sh" in c),
        "harness_stop_commands": sum(1 for c in hooks_after.get("Stop", []) if "hook stop" in c and "harness" in c),
        "foreign_stop_kept": bool(foreign_hook_command(settings_after, "Stop")),
        "harness_hooks_of_other_events": {k: v for k, v in hooks_after.items() if k not in ("Stop", "SessionStart")},
    }
    wiring["harness_hooks_of_other_events"] = {
        k: len(v) for k, v in wiring["harness_hooks_of_other_events"].items()
    }

    # Deterministic probes through the installed commands (same scratch home, no model turn).
    stop_cmd = harness_hook_command(settings_after, "Stop")
    pretool_cmd = harness_hook_command(settings_after, "PreToolUse")
    probes = {
        "stop_open_dod": probe(scratch, version_dir, stop_cmd, {
            "hook_event_name": "Stop", "session_id": session_id, "cwd": str(repo),
            "stop_hook_active": False,
            "last_assistant_message": "I edited retry.py and stopped.",
        }),
        "stop_hook_active_release": probe(scratch, version_dir, stop_cmd, {
            "hook_event_name": "Stop", "session_id": session_id, "cwd": str(repo),
            "stop_hook_active": True, "last_assistant_message": "Done.",
        }),
    }

    # Capability probe with no model spend: user vs project disableAllHooks precedence (401 stand-in).
    port_file = version_dir / "logs" / "standin.port"
    server = standin_401(port_file)
    try:
        disable_hooks = disable_all_hooks_probe(binary, version_dir, version_dir, int(port_file.read_text(encoding="utf-8")))
    finally:
        server.shutdown()
        server.server_close()

    # 3. The live task: the same prompt on the pinned binary, hooks live from scratch settings.
    prompt = (HERE / "prompt.txt").read_text(encoding="utf-8")
    prompt = prompt.replace("<the task id from the brief>", task_id)
    proxy = {k: os.environ.get(k) for k in ("ANTHROPIC_BASE_URL", "ANTHROPIC_AUTH_TOKEN")}
    if not (proxy["ANTHROPIC_BASE_URL"] and proxy["ANTHROPIC_AUTH_TOKEN"]):
        raise SystemExit("ANTHROPIC_BASE_URL / ANTHROPIC_AUTH_TOKEN must be set for the live step")
    live_env = clean_env(scratch, version_dir, proxy)
    argv = [
        str(binary), "-p", "--model", args.model,
        "--tools", "Read Write Edit Glob Grep Bash", "--allowedTools", "Bash",
        "--permission-mode", "acceptEdits",
        "--output-format", "stream-json", "--verbose", "--include-hook-events",
        "--max-turns", str(args.max_turns), "--max-budget-usd", f"{args.budget:.2f}",
        "--session-id", session_id, prompt,
    ]
    stream_path = version_dir / "logs" / "stream.jsonl"
    err_path = version_dir / "logs" / "stderr.txt"
    started = time.time()
    timed_out = False
    with open(stream_path, "w", encoding="utf-8") as out, open(err_path, "w", encoding="utf-8") as err:
        proc = subprocess.Popen(argv, cwd=str(repo), env=live_env, stdin=subprocess.DEVNULL,
                                stdout=out, stderr=err, start_new_session=True)
        try:
            exit_code = proc.wait(timeout=args.timeout)
        except subprocess.TimeoutExpired:
            timed_out = True
            proc.kill()
            exit_code = proc.wait()
    wall = round(time.time() - started, 1)

    hook_events, result_envelope, assistant_text, tool_uses = parse_stream(stream_path)
    brief = "\n".join(h.get("stdout_head", "") for h in hook_events
                       if h.get("phase") == "response" and h.get("event") == "SessionStart")
    stop_refusals = [h for h in hook_events if h.get("phase") == "response" and h.get("event") == "Stop"
                     and h.get("exit_code") == 2]
    stop_allows = [h for h in hook_events if h.get("phase") == "response" and h.get("event") == "Stop"
                   and h.get("exit_code") == 0]
    live = {
        "exit": exit_code,
        "timed_out": timed_out,
        "wall_s": wall,
        "result": {
            "subtype": result_envelope.get("subtype"),
            "is_error": result_envelope.get("is_error"),
            "num_turns": result_envelope.get("num_turns"),
            "total_cost_usd": result_envelope.get("total_cost_usd"),
            "usage": {k: (result_envelope.get("usage") or {}).get(k) for k in
                      ("input_tokens", "cache_creation_input_tokens", "cache_read_input_tokens", "output_tokens")},
            "result": (result_envelope.get("result") or "")[:800],
            "errors": result_envelope.get("errors"),
        },
        "hook_events": hook_events,
        "hook_summary": {
            "by_event": {e: sum(1 for h in hook_events if h.get("phase") == "response" and h.get("event") == e)
                         for e in sorted({h.get("event") or "" for h in hook_events if h.get("phase") == "response"})},
            "stop_responses_allow": len(stop_allows),
            "stop_responses_block": len(stop_refusals),
            "task_in_brief": "Task in hand:" in brief,
            "brief_head": brief[:400],
        },
        "assistant_text_tail": assistant_text[-500:],
        "tool_uses": tool_uses,
        "prompt_sha256": hashlib.sha256(prompt.encode()).hexdigest(),
    }

    # 4. Post-run state through the harness CLI and the scratch files.
    post = {
        "dod_check": harness(scratch, version_dir, "dod", "check", "--json", "-t", task_id, extra={"HARNESS_SESSION": session_id}),
        "task_show": harness(scratch, version_dir, "task", "show", task_id, "--json", extra={"HARNESS_SESSION": session_id}),
        "evidence_list": harness(scratch, version_dir, "evidence", "list", extra={"HARNESS_SESSION": session_id}),
        "doctor": harness(scratch, version_dir, "doctor"),
        "integrate_dry_run_after": harness(scratch, version_dir, "integrate", "claude", "--dry-run"),
        "retry_py": (repo / "retry.py").read_text(encoding="utf-8"),
        "git_diff_stat": run(["git", "diff", "--stat"], cwd=repo, env=git_env)["stdout"].strip(),
        "git_status": run(["git", "status", "--porcelain"], cwd=repo, env=git_env)["stdout"].strip(),
        "foreign_log": (version_dir / "logs" / "foreign.log").read_text(encoding="utf-8").split() if (version_dir / "logs" / "foreign.log").exists() else [],
        "stderr_tail": err_path.read_text(encoding="utf-8", errors="replace")[-600:],
    }
    dod_json = parse_json_tail(post["dod_check"]["stdout"])
    task_json = parse_json_tail(post["task_show"]["stdout"])
    post["dod_done"] = dod_json.get("done") if isinstance(dod_json, dict) else None
    post["dod_results"] = [
        {"id": r.get("id"), "status": r.get("status"), "evidence": r.get("evidence", "")}
        for r in (dod_json.get("results") or []) if isinstance(r, dict)
    ] if isinstance(dod_json, dict) else []
    post["task_state"] = task_json.get("state") if isinstance(task_json, dict) else None
    post["task_summary"] = task_json.get("summary") if isinstance(task_json, dict) else None
    post["task_closed"] = task_json.get("closed") if isinstance(task_json, dict) else None
    sid_file = version_dir / "harness" / "engineers" / "default" / "sessions" / "repo" / f"{session_id}.json"
    session_state = json.loads(sid_file.read_text(encoding="utf-8")) if sid_file.is_file() else {}
    kept = session_state.get("kept", "")
    post["session"] = {
        "file_exists": sid_file.is_file(),
        "source": session_state.get("source"),
        "agent": session_state.get("agent"),
        "model": session_state.get("model"),
        "transcript_kept": bool(kept),
        "kept_file_exists": bool(kept) and Path(kept).is_file(),
        "kept_bytes": Path(kept).stat().st_size if kept and Path(kept).is_file() else 0,
        "ended": session_state.get("ended", ""),
    }
    journal = []
    journal_file = version_dir / "harness" / "engineers" / "default" / "journal" / time.strftime("%Y-%m.jsonl", time.gmtime())
    if journal_file.is_file():
        for line in journal_file.read_text(encoding="utf-8").splitlines():
            try:
                row = json.loads(line)
            except ValueError:
                continue
            journal.append({k: row.get(k) for k in ("ts", "kind", "agent", "source", "why", "open", "task", "message_kind") if k in row})
    post["journal"] = journal
    inbox_file = version_dir / "harness" / "engineers" / "default" / "inbox" / "inbox.jsonl"
    inbox = []
    if inbox_file.is_file():
        for line in inbox_file.read_text(encoding="utf-8").splitlines():
            try:
                row = json.loads(line)
            except ValueError:
                continue
            inbox.append({k: row.get(k) for k in ("ev", "id", "at", "source", "session", "kind", "task") if k in row})
    post["inbox"] = inbox
    evidence_root = version_dir / "harness" / "engineers" / "default" / "evidence"
    post["evidence_meta"] = []
    for meta in sorted(evidence_root.rglob("meta.json")):
        try:
            saved = json.loads(meta.read_text(encoding="utf-8"))
        except ValueError:
            continue
        post["evidence_meta"].append({k: saved.get(k) for k in ("id", "label", "task", "command", "exit_code", "head", "engineer")})

    # Post-run PreToolUse probe: an irreversible command is refused and a request is filed (scratch).
    # CLAUDE_CODE_ENTRYPOINT=sdk is what a headless `claude -p` session has: no person to click "ask".
    probes["pretool_force_push_headless"] = probe(scratch, version_dir, pretool_cmd, {
        "hook_event_name": "PreToolUse", "session_id": session_id, "cwd": str(repo),
        "tool_name": "Bash", "tool_input": {"command": "git push --force origin main"}, "tool_use_id": "tu-eco01",
    }, extra={"CLAUDE_CODE_ENTRYPOINT": "sdk"})
    probes["pretool_force_push_interactive"] = probe(scratch, version_dir, pretool_cmd, {
        "hook_event_name": "PreToolUse", "session_id": session_id, "cwd": str(repo),
        "tool_name": "Bash", "tool_input": {"command": "git push --force origin main"}, "tool_use_id": "tu-eco02",
    })

    # 5. Rollback probe: the other pinned binary runs a tiny session in the same scratch machine.
    rollback = None
    if other_bin and Path(other_bin).is_file():
        other_version = run([str(other_bin), "--version"], env=clean_env(scratch, version_dir), timeout=30)["stdout"].strip()
        rollback_sid = str(uuid.uuid4())
        rb_stream = version_dir / "logs" / "rollback-stream.jsonl"
        rb_argv = [
            str(other_bin), "-p", "--model", args.model, "--tools", "",
            "--no-session-persistence", "--max-turns", "1", "--max-budget-usd", f"{args.rollback_budget:.2f}",
            "--output-format", "stream-json", "--verbose", "--include-hook-events",
            "--session-id", rollback_sid, "Reply with the single word: ok",
        ]
        with open(rb_stream, "w", encoding="utf-8") as out, open(version_dir / "logs" / "rollback-stderr.txt", "w", encoding="utf-8") as err:
            rb_proc = subprocess.Popen(rb_argv, cwd=str(repo), env=live_env, stdin=subprocess.DEVNULL,
                                       stdout=out, stderr=err, start_new_session=True)
            try:
                rb_exit = rb_proc.wait(timeout=args.timeout)
            except subprocess.TimeoutExpired:
                rb_proc.kill()
                rb_exit = rb_proc.wait()
        rb_hooks, rb_result, rb_text, _ = parse_stream(rb_stream)
        rb_sid_file = version_dir / "harness" / "engineers" / "default" / "sessions" / "repo" / f"{rollback_sid}.json"
        rollback = {
            "binary": str(other_bin),
            "version": other_version,
            "exit": rb_exit,
            "subtype": rb_result.get("subtype"),
            "total_cost_usd": rb_result.get("total_cost_usd"),
            "hook_events": rb_hooks,
            "session_file": rb_sid_file.is_file(),
            "task_state_unchanged": (parse_json_tail(harness(scratch, version_dir, "task", "show", task_id, "--json", extra={"HARNESS_SESSION": session_id})["stdout"]).get("state")),
            "integrate_still_current": harness(scratch, version_dir, "integrate", "claude", "--dry-run")["stdout"].find("up to date") >= 0,
        }

    # 6. Uninstall round trip in a copy of the scratch machine (never the drill copy itself).
    remove_copy = scratch_root / (version + "-remove-test")
    if remove_copy.exists():
        shutil.rmtree(remove_copy)
    shutil.copytree(scratch, remove_copy, symlinks=True)
    # Copied settings name the original scratch's harness binary; rewrite paths to the copy's.
    for path in [remove_copy / "claude" / "settings.json", remove_copy / "bin" / "foreign-stop.sh"]:
        text = path.read_text(encoding="utf-8").replace(str(scratch), str(remove_copy))
        path.write_text(text, encoding="utf-8")
    before_bytes = (remove_copy / "logs" / "settings.before.json").read_bytes().replace(str(scratch).encode(), str(remove_copy).encode())
    # A process that cannot be the human (no terminal, no registered channel) is refused.
    rm_agent = run([str(remove_copy / "bin" / "harness"), "integrate", "claude", "--remove"],
                   cwd=remove_copy / "repo", env=clean_env(remove_copy, remove_copy))
    rm_dry = run([str(remove_copy / "bin" / "harness"), "integrate", "claude", "--remove", "--dry-run"],
                 cwd=remove_copy / "repo", env=clean_env(remove_copy, remove_copy, {"HARNESS_HUMAN_CHANNEL": "chat"}))
    rm = run([str(remove_copy / "bin" / "harness"), "integrate", "claude", "--remove"],
             cwd=remove_copy / "repo", env=clean_env(remove_copy, remove_copy, {"HARNESS_HUMAN_CHANNEL": "chat"}))
    after_bytes = (remove_copy / "claude" / "settings.json").read_bytes() if (remove_copy / "claude" / "settings.json").is_file() else b""
    uninstall = {
        "agent_refused_exit": rm_agent["exit"],
        "agent_refused_stderr_head": rm_agent["stderr"][:300],
        "dry_run_exit": rm_dry["exit"],
        "exit": rm["exit"],
        "stdout": rm["stdout"],
        "settings_restored_byte_for_byte": after_bytes == before_bytes,
        "contract_file_removed": not (remove_copy / "claude" / "CLAUDE.md").exists(),
        "skill_removed": not (remove_copy / "claude" / "skills" / "harness").exists(),
    }

    import getpass

    os_user = getpass.getuser()
    replacements = [
        (f"{os_user}  wheel", "<user>  wheel"),
        (f"{os_user}  staff", "<user>  staff"),
        (str(version_dir), "<SCRATCH>"),
        (str(scratch_root), "<SCRATCH_ROOT>"),
        (str(Path.home()), "<HOME>"),
    ]
    # CLI-visible hook evidence: run the installed harness hook commands and keep the first lines.
    prefix = (version_dir / "harness" / "engineers" / "default" / "evidence")
    kept_notes = []
    for meta in sorted(prefix.rglob("meta.json")):
        try:
            saved = json.loads(meta.read_text(encoding="utf-8"))
        except ValueError:
            continue
        kept_notes.append({"id": saved.get("id"), "label": saved.get("label"), "exit_code": saved.get("exit_code")})
    summary = {
        "schema": "harness.eco01.drill/v1",
        "version": version,
        "binary": {
            "path": str(binary),
            "sha256": sha256_file(binary) if Path(binary).is_file() else "",
            "version_line": steps["version"]["stdout"].strip(),
        },
        "model": args.model,
        "budget_usd": args.budget,
        "max_turns": args.max_turns,
        "session_id": session_id,
        "task_id": task_id,
        "evidence": kept_notes,
        "wiring": wiring,
        "probes": probes,
        "disable_all_hooks_precedence": disable_hooks,
        "live": live,
        "post": {k: v for k, v in post.items() if k not in ("doctor",)},
        "doctor_after": post["doctor"]["stdout"],
        "rollback": rollback,
        "uninstall": uninstall,
        "steps": {name: {"exit": step["exit"], "stdout_head": step["stdout"][:300], "stderr_head": step["stderr"][:200]}
                  for name, step in steps.items() if name != "version"},
        "finished_at": utc_now(),
    }
    summary = sanitize(summary, replacements)
    stream_text = sanitize(stream_path.read_text(encoding="utf-8", errors="replace"), replacements)
    write_json(result_dir / version / "summary.json", summary)
    (result_dir / version / "stream.jsonl").write_text(stream_text, encoding="utf-8")
    write_json(result_dir / version / "settings.before.json", sanitize(json.loads((version_dir / "logs" / "settings.before.json").read_text(encoding="utf-8")), replacements))
    write_json(result_dir / version / "settings.after.json", sanitize(settings_after, replacements))
    print(f"[{version}] exit={exit_code} subtype={live['result']['subtype']} "
          f"cost={live['result']['total_cost_usd']} hooks={wiring['harness_commands']} "
          f"stop_refused={probes['stop_open_dod']['exit']} stop_released={probes['stop_hook_active_release']['exit']} "
          f"dod_done={post['dod_done']} removed_ok={uninstall['settings_restored_byte_for_byte']}"
          + (f" rollback_exit={rollback['exit']}" if rollback else ""))
    return summary


def parse_stream(path: Path):
    hooks, result, assistant, tool_uses = [], {}, [], []
    started = {}
    if not path.is_file():
        return hooks, result, "", tool_uses
    for line in path.read_text(encoding="utf-8", errors="replace").splitlines():
        line = line.strip()
        if not line.startswith("{"):
            continue
        try:
            event = json.loads(line)
        except ValueError:
            continue
        kind = event.get("type")
        if kind == "system" and event.get("subtype") == "hook_started":
            started[event.get("hook_id")] = event.get("hook_event")
            hooks.append({"phase": "started", "event": event.get("hook_event"), "hook_name": event.get("hook_name"), "at": event.get("written_at")})
        elif kind == "system" and event.get("subtype") == "hook_response":
            hooks.append({
                "phase": "response",
                "event": event.get("hook_event"),
                "hook_name": event.get("hook_name"),
                "exit_code": event.get("exit_code"),
                "outcome": event.get("outcome"),
                "stdout_head": (event.get("stdout") or "")[:500],
                "stderr_head": (event.get("stderr") or "")[:360],
            })
        elif kind == "result":
            result = event
        elif kind == "assistant":
            for block in (event.get("message") or {}).get("content") or []:
                if block.get("type") == "text" and block.get("text"):
                    assistant.append(block["text"])
                elif block.get("type") == "tool_use":
                    tool_uses.append({"name": block.get("name"), "input": str(block.get("input"))[:160]})
    return hooks, result, "\n".join(assistant), tool_uses


def parse_json_tail(text: str):
    text = (text or "").strip()
    start = text.find("{")
    if start < 0:
        return {}
    try:
        return json.loads(text[start:])
    except ValueError:
        return {}


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--scratch", default="/tmp/eco01-drill")
    parser.add_argument("--results", default=str(HERE / "results"))
    parser.add_argument("--harness-bin", default=str(HERE.parent.parent / "target" / "debug" / "harness"))
    parser.add_argument("--bin", action="append", default=[], help="version=path (repeatable); default: ~/.local/share/claude/versions/<version>")
    parser.add_argument("--versions", default=",".join(VERSIONS))
    parser.add_argument("--model", default=os.environ.get("ECO01_MODEL", DEFAULT_MODEL))
    parser.add_argument("--budget", type=float, default=0.40)
    parser.add_argument("--rollback-budget", type=float, default=0.03)
    parser.add_argument("--max-turns", type=int, default=12)
    parser.add_argument("--timeout", type=int, default=300)
    args = parser.parse_args()

    harness_bin = Path(args.harness_bin)
    if not harness_bin.is_file():
        raise SystemExit(f"harness binary not found at {harness_bin}; build it: (cd rust && cargo build --locked --bin harness)")
    bins = {v: default_bin(v) for v in args.versions.split(",")}
    for item in args.bin:
        version, _, path = item.partition("=")
        bins[version] = Path(path)
    scratch_root = Path(args.scratch)
    result_dir = Path(args.results)
    for version, binary in bins.items():
        if not Path(binary).is_file():
            raise SystemExit(f"pinned binary for {version} not found at {binary}")
    ordered = list(bins.items())
    for index, (version, binary) in enumerate(ordered):
        # Rollback probe: after a later version, the previous pinned binary runs in the same scratch machine.
        other = ordered[index - 1][1] if index > 0 else None
        drill(version, Path(binary), scratch_root, result_dir, args, other)
    write_json(result_dir / "drill-index.json", {"versions": list(bins), "finished_at": utc_now(), "model": args.model})


if __name__ == "__main__":
    main()

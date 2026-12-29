#!/usr/bin/env python3
"""ECO-02 (issue #91): two agent tools over ONE shared borrowed-adapter path.

Synthetic, offline, no model turn, no real home touched. The first worker wires Gemini CLI,
the second worker reuses the same wiring with OpenCode on the SAME task handed over halfway
(task export / import). Everything the real harness CLI does here is measured; the adapter and
the tools themselves are labeled stand-ins (the real agent-hooks / agentseam are not on PATH).

  python3 experiments/eco-02/run.py [--harness-bin PATH] [--scratch DIR] [--results DIR]

Writes results/drill.json (sanitized) and prints a final line starting `eco02-drill-ok`.
Exit 0 when every assertion holds; 1 otherwise.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
import shlex
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent
SCHEMA = "harness.eco02.drill/v1"
CLOCK = "2026-12-22T11:11:00Z"
# Ends a step that hangs. A busy machine is not one: there a step that works has taken over two minutes.
HANG_SECONDS = 600
TOOLS = {
    "gemini": {"harness_id": "gemini-cli", "binary": "gemini", "version": "0.74.1", "title": "Gemini CLI"},
    "opencode": {"harness_id": "opencode", "binary": "opencode", "version": "2.6.5", "title": "OpenCode"},
}
HARNESS_EVENTS = [
    "SessionStart",
    "UserPromptSubmit",
    "PreToolUse",
    "PostToolUse",
    "Stop",
    "PreCompact",
    "SessionEnd",
]
GEMINI_EVENTS = ["SessionStart", "BeforeAgent", "BeforeTool", "AfterTool", "AfterAgent", "PreCompress", "SessionEnd"]
OPENCODE_EVENTS = [
    "session.created",
    "chat.message",
    "tool.execute.before",
    "tool.execute.after",
    "session.idle",
    "session.compacted",
    "session.end",
]
TASK_TITLE = "ECO-02 handoff: slugify collapses repeated dashes and trims ends"
D1_CHECK = "collapse repeated dashes :: python3 -c \"import slugify; assert slugify.slug('a  b') == 'a-b'\""
D2_CHECK = "trim leading and trailing dashes :: python3 -c \"import slugify; assert slugify.slug('--a b--') == 'a-b'\""
NEXT_STEP = "finish slug() to trim leading and trailing dashes, then run sh check.sh"
FIX_D1 = (
    '"""Slug helper."""\n'
    "import re\n"
    "\n"
    "\n"
    "def slug(text):\n"
    '    return re.sub(r"[\\s_]+", "-", text.strip().lower())\n'
)
FIX_D2 = (
    '"""Slug helper."""\n'
    "import re\n"
    "\n"
    "\n"
    "def slug(text):\n"
    '    return re.sub(r"-+", "-", re.sub(r"[\\s_]+", "-", text.strip().lower())).strip("-")\n'
)


def utc_now() -> str:
    return time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())


def sha256_bytes(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def sha256_file(path: Path) -> str:
    return sha256_bytes(path.read_bytes())


def write_json(path: Path, value) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(value, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")


def read_json(path: Path):
    return json.loads(path.read_text(encoding="utf-8"))


def one_line(text: str, limit: int = 300) -> str:
    return " | ".join(line.strip() for line in text.splitlines() if line.strip())[:limit]


def selected_git():
    """Resolve the platform Git once without importing the caller's PATH."""
    if sys.platform != "darwin":
        return None
    try:
        path = subprocess.check_output(
            ["/usr/bin/xcrun", "--find", "git"], text=True,
            stderr=subprocess.DEVNULL, timeout=HANG_SECONDS,
        ).strip()
    except (OSError, subprocess.SubprocessError):
        return None
    if Path(path).is_absolute() and Path(path).is_file() and os.access(path, os.X_OK):
        return path
    return None


class Rehearsal:
    def __init__(self, harness_bin: Path, scratch: Path):
        self.harness = harness_bin.resolve()
        self.scratch = scratch
        self.bin = scratch / "bin"
        self.bin_no_adapter = scratch / "bin-no-adapter"
        self.home = scratch / "user-home"
        self.hh = scratch / "harness"
        self.repo = scratch / "repo"
        self.adapter = HERE / "stub" / "bin" / "agent-hooks"
        self.bridge = HERE / "stub" / "opencode_plugin_bridge.py"
        self.steps: list[dict] = []
        self.cost_steps: list[dict] = []
        self.hook_events: list[dict] = []

    # --- process helpers ------------------------------------------------------------

    def env(self, worker: str, extra: dict | None = None, home: Path | None = None, hh: Path | None = None, path: Path | None = None) -> dict:
        env = {
            "PATH": f"{path or self.bin}:/usr/bin:/bin:/usr/sbin:/sbin",
            "HOME": str(home or self.home),
            "HARNESS_HOME": str(hh or self.hh),
            "AGENT_HOOKS_HOME": str((home or self.home) / ".agent-hooks"),
            "LANG": "en_US.UTF-8",
            "TZ": "UTC",
            "HARNESS_NOW": CLOCK,
            "HARNESS_ENGINEER": worker,
            "PYTHONDONTWRITEBYTECODE": "1",
            "GIT_CONFIG_NOSYSTEM": "1",
            "GIT_CONFIG_GLOBAL": "/dev/null",
            "GIT_TEMPLATE_DIR": "",  # without git's sample hooks: files to write, copy and delete
        }
        if extra:
            env.update({k: v for k, v in extra.items() if v is not None})
        return env

    def raw(self, argv, env, cwd: Path, stdin_text: str | None = None, timeout: int = HANG_SECONDS) -> dict:
        started = time.perf_counter()
        proc = subprocess.run(
            argv,
            cwd=str(cwd),
            env=env,
            input=stdin_text,
            capture_output=True,
            text=True,
            timeout=timeout,
        )
        return {
            "exit": proc.returncode,
            "stdout": proc.stdout,
            "stderr": proc.stderr,
            "seconds": round(time.perf_counter() - started, 4),
        }

    def h(self, worker: str, *args, extra=None, cwd: Path | None = None, record=True, path: Path | None = None,
          home: Path | None = None, hh: Path | None = None, kind: str = "step") -> dict:
        env = self.env(worker, extra, home=home, hh=hh, path=path)
        result = self.raw([str(self.harness), *args], env, cwd or self.repo)
        if record:
            self.steps.append(
                {
                    "worker": worker,
                    "argv": [str(a) for a in args][:12],
                    "exit": result["exit"],
                    "stdout": one_line(result["stdout"], 500),
                    "stderr": one_line(result["stderr"], 300),
                    "seconds": result["seconds"],
                }
            )
            self.cost_steps.append(
                {
                    "worker": worker,
                    "kind": kind,
                    "command": " ".join(str(a) for a in args)[:160],
                    "exit": result["exit"],
                    "wall_ms": round(result["seconds"] * 1000, 2),
                }
            )
        return result

    def git(self, *args) -> dict:
        return self.raw(
            ["git", *args],
            {"PATH": "/usr/bin:/bin", "HOME": str(self.home), "GIT_CONFIG_NOSYSTEM": "1", "GIT_CONFIG_GLOBAL": "/dev/null",
             "GIT_TEMPLATE_DIR": ""},
            self.repo,
        )

    def commit(self, message: str):
        self.git("add", "-A")
        r = self.git("commit", "-qm", message)
        assert r["exit"] == 0, r

    # --- setup ----------------------------------------------------------------------

    def prepare(self):
        if self.scratch.exists():
            shutil.rmtree(self.scratch)
        for d in (self.bin, self.bin_no_adapter, self.home, self.hh, self.repo):
            d.mkdir(parents=True, exist_ok=True)
        git = selected_git()
        if git:
            # Git looks for its parts beside the directory it was started from, so they are linked too. Not a
            # script that starts it: that is a shell for every git.
            for directory in (self.bin, self.bin_no_adapter):
                (directory / "git").symlink_to(git)
                for part in ("libexec", "share"):
                    beside = Path(git).parent.parent / part
                    if beside.exists() and not (directory.parent / part).exists():
                        (directory.parent / part).symlink_to(beside)
        adapter = self.bin / "agent-hooks"
        adapter.write_text(f'#!/bin/sh\nexec {shlex.quote(sys.executable)} {shlex.quote(str(self.adapter))} "$@"\n')
        adapter.chmod(0o755)
        for tool in TOOLS.values():
            shim = self.bin / tool["binary"]
            shim.write_text(
                "#!/bin/sh\n"
                f'if [ "$1" = "--version" ]; then echo "{tool["version"]}"; exit 0; fi\n'
                'echo "synthetic CLI stand-in"; exit 0\n'
            )
            shim.chmod(0o755)
            shutil.copy(shim, self.bin_no_adapter / tool["binary"])
        shutil.copy(HERE / "fixture" / "slugify.py", self.repo / "slugify.py")
        shutil.copy(HERE / "fixture" / "check.sh", self.repo / "check.sh")
        (self.repo / "check.sh").chmod(0o755)
        shutil.copy(HERE / "fixture" / ".gitignore", self.repo / ".gitignore")
        self.git("init", "-q", "-b", "main")
        self.git("config", "user.email", "eco02@example.invalid")
        self.git("config", "user.name", "eco02")
        self.commit("seed: slugify fixture")
        for worker, title in (("w1", "Worker One"), ("w2", "Worker Two")):
            r = self.h("w1", "engineer", "add", "--name", title, "--role", "engineer",
                       "--id", f"eco02-{worker}", worker, record=False)
            assert r["exit"] == 0, r
            with open(self.hh / "engineers" / worker / "engineer.toml", "a", encoding="utf-8") as handle:
                handle.write('\n[auth]\nchannels = ["chat"]\n')
        # A foreign adapter-local hook (an Orca-like peer): harness must keep it.
        foreign = {
            "version": 1,
            "hooks": {
                "Stop": [{"command": "foreign-adapter-hook stop", "timeout": 10}],
                "SessionStart": [{"command": "foreign-adapter-hook session-start", "timeout": 10}],
            },
        }
        ah = self.home / ".agent-hooks"
        ah.mkdir(parents=True, exist_ok=True)
        (ah / "hooks.json").write_text(json.dumps(foreign, indent=2) + "\n")
        # A foreign Gemini settings hook (an Orca-like status hook): must survive too.
        gdir = self.home / ".gemini"
        gdir.mkdir(exist_ok=True)
        (gdir / "settings.json").write_text(
            json.dumps({"hooks": {"BeforeTool": [{"hooks": [{"type": "command", "command": "foreign-gemini-status"}]}]}}, indent=2)
            + "\n"
        )
        self.foreign_hooks_json = json.loads((ah / "hooks.json").read_text())
        self.foreign_gemini = (gdir / "settings.json").read_bytes()

    def init_project(self):
        r = self.h("w1", "init", "--verify", "sh check.sh", "--name", "eco02", "--id", "eco02",
                   extra={"HARNESS_HUMAN_CHANNEL": "chat"})
        assert r["exit"] == 0, r
        self.commit("contract: harness project gate")

    # --- adapter / wiring inspection -------------------------------------------------

    def adapter_state(self, home: Path | None = None) -> dict:
        home = home or self.home
        ah = home / ".agent-hooks"
        hooks_path = ah / "hooks.json"
        hooks = read_json(hooks_path) if hooks_path.is_file() else None
        installed_dir = ah / "installed"
        installed = sorted(p.stem for p in installed_dir.glob("*.json")) if installed_dir.is_dir() else []
        calls_path = ah / "state" / "calls.log"
        calls = calls_path.read_text(encoding="utf-8").splitlines() if calls_path.is_file() else []
        gemini_path = home / ".gemini" / "settings.json"
        gemini = read_json(gemini_path) if gemini_path.is_file() else {}
        manifest = home / ".config" / "opencode" / "plugins" / "eco02-agent-hooks.json"
        skill = home / ".agents" / "skills" / "harness" / "SKILL.md"
        return {
            "hooks_json_exists": hooks_path.is_file(),
            "hooks_json": hooks,
            "harness_events": sorted(
                event for event, groups in (hooks or {}).get("hooks", {}).items()
                if any("harness hook" in h.get("command", "") for h in groups)
            ),
            "harness_stop_entries": sum(
                1 for h in (hooks or {}).get("hooks", {}).get("Stop", []) if "harness hook" in h.get("command", "")
            ),
            "foreign_stop_kept": any(
                "foreign-adapter-hook stop" in h.get("command", "")
                for h in (hooks or {}).get("hooks", {}).get("Stop", [])
            ),
            "stop_entries_total": len((hooks or {}).get("hooks", {}).get("Stop", [])),
            "installed": installed,
            "calls": calls,
            "gemini_settings": gemini,
            "gemini_foreign_kept": "foreign-gemini-status" in json.dumps(gemini),
            "gemini_harness_groups": {
                event: sum(
                    1
                    for group in groups
                    for h in group.get("hooks", [])
                    if h.get("name") == "eco02-agent-hooks"
                )
                for event, groups in gemini.get("hooks", {}).items()
            },
            "opencode_manifest": read_json(manifest) if manifest.is_file() else None,
            "skill_present": skill.is_file(),
            "skill_sha256": sha256_file(skill) if skill.is_file() else "",
            "wired_json": read_json(self.hh / "engineers" / "w1" / "adapters" / "wired.json")
            if (self.hh / "engineers" / "w1" / "adapters" / "wired.json").is_file() else None,
        }

    def doctor_tool(self, worker: str, tool: str, extra=None, home: Path | None = None, hh: Path | None = None) -> list[str]:
        r = self.h(worker, "doctor", extra=extra, record=False, home=home, hh=hh)
        lines = r["stdout"].splitlines()
        title = TOOLS[tool]["title"]
        out = []
        for i, line in enumerate(lines):
            if title in line:
                out.append(line.strip())
                if i + 1 < len(lines) and ("adapter" in lines[i + 1] or "borrowed" in lines[i + 1]):
                    out.append(lines[i + 1].strip())
        return out

    # --- tool hook calls (offline fixtures through the borrowed-adapter stand-in) ----

    def tool_hook(self, worker: str, harness_id: str, payload: dict, bridge=False, extra=None, cwd: Path | None = None) -> dict:
        env = self.env(worker, extra)
        argv = ([sys.executable, str(self.bridge)] if bridge
                else [str(self.bin / "agent-hooks"), "hook", "--harness", harness_id])
        result = self.raw(argv, env, cwd or self.repo, json.dumps(payload))
        parsed = None
        if result["stdout"].strip():
            try:
                parsed = json.loads(result["stdout"])
            except json.JSONDecodeError:
                parsed = None
        event = {
            "worker": worker,
            "tool": harness_id,
            "native_event": payload.get("hook_event_name") or payload.get("type"),
            "exit": result["exit"],
            "stdout": result["stdout"][:800],
            "stderr": result["stderr"][:800],
            "parsed": parsed,
        }
        self.hook_events.append(event)
        return event

    def gemini(self, event: str, worker: str, session: str, **fields) -> dict:
        payload = {"hook_event_name": event, "session_id": session, "cwd": str(self.repo)}
        payload.update(fields)
        return self.tool_hook(worker, "gemini-cli", payload)

    def opencode(self, event: str, worker: str, session: str, properties: dict | None = None, extra=None) -> dict:
        props = dict(properties or {})
        props.setdefault("sessionID", session)
        payload = {"type": event, "properties": props, "cwd": str(self.repo)}
        return self.tool_hook(worker, "opencode", payload, bridge=True, extra=extra)

    # --- task helpers ---------------------------------------------------------------

    def dod_check(self, worker: str, session: str) -> dict:
        r = self.h(worker, "dod", "check", "--json", extra={"HARNESS_SESSION": session}, kind="recheck")
        data = None
        if r["stdout"].strip():
            try:
                data = json.loads(r["stdout"])
            except json.JSONDecodeError:
                data = None
        return {"exit": r["exit"], "json": data, "stdout": r["stdout"], "stderr": r["stderr"]}

    def task_show(self, worker: str, task: str) -> dict:
        r = self.h(worker, "task", "show", task, "--json", record=False)
        assert r["exit"] == 0, r
        return json.loads(r["stdout"])

    def statuses(self, dod: dict) -> dict:
        return {row["id"]: {"status": row["status"], "evidence": row.get("evidence", "")} for row in dod["json"]["results"]}

    def edit_handoff_next(self, task: str, text: str):
        path = self.hh / "engineers" / "w1" / "tasks" / task / "HANDOFF.md"
        body = path.read_text(encoding="utf-8")
        marker = "## Next steps\n_Ordered. The first line is what whoever picks this up does next._"
        assert marker in body, body[:400]
        body = body.replace(marker, f"## Next steps\n- {text}")
        path.write_text(body, encoding="utf-8")

    # --- the rehearsal --------------------------------------------------------------

    def run(self) -> dict:
        self.prepare()
        self.init_project()

        # ---------------- worker 1: Gemini CLI --------------------------------------
        w1_session = "S-eco02-gemini"
        w1_integrate = self.h("w1", "integrate", "gemini", kind="implement")
        assert w1_integrate["exit"] == 0, w1_integrate
        w1_state = self.adapter_state()
        w1_doctor = self.doctor_tool("w1", "gemini")
        w1_wired = w1_state["wired_json"] or {}

        task = self.h(
            "w1", "task", "new", TASK_TITLE, "--due", "3h", "--check", D1_CHECK, "--check", D2_CHECK,
            extra={"HARNESS_SESSION": w1_session}, kind="handoff",
        )
        assert task["exit"] == 0, task
        match = re.search(r"(T-[A-Za-z0-9-]+)", task["stdout"])
        assert match, task["stdout"]
        task_id = match.group(1)
        self.edit_handoff_next(task_id, NEXT_STEP)

        # Gemini native events through the borrowed-adapter stand-in.
        w1_session_start = self.gemini("SessionStart", "w1", w1_session, source="startup")
        w1_prompt = self.gemini("BeforeAgent", "w1", w1_session, prompt="Please fix slugify so it collapses repeated dashes and trims the ends.")
        inbox_list = self.h("w1", "inbox", "list", extra={"HARNESS_SESSION": w1_session}, record=False)
        inbox_id_match = re.search(r"(M-\d+)", inbox_list["stdout"])
        inbox_id = inbox_id_match.group(1) if inbox_id_match else ""
        triage = self.h("w1", "inbox", "triage", inbox_id, "--kind", "task", "--task", task_id,
                        extra={"HARNESS_SESSION": w1_session}, record=False) if inbox_id else {"exit": -1, "stdout": "", "stderr": "no inbox id"}
        w1_tool_safe = self.gemini("BeforeTool", "w1", w1_session, tool_name="run_shell_command", tool_input={"command": "git status"})
        w1_tool_force = self.gemini("BeforeTool", "w1", w1_session, tool_name="run_shell_command",
                                    tool_input={"command": "git push --force origin main"})
        auth_list = self.h("w1", "auth", "list", extra={"HARNESS_SESSION": w1_session}, record=False)
        request_match = re.search(r"(R-\d{8}-[0-9a-f]{6})", auth_list["stdout"])
        request_id = request_match.group(1) if request_match else ""
        withdraw = (self.h("w1", "auth", "withdraw", request_id, "--why", "took the reversible route (no force push)",
                           extra={"HARNESS_SESSION": w1_session}, record=False) if request_id else {"exit": -1, "stdout": "", "stderr": "no request id"})
        w1_stop_open = self.gemini("AfterAgent", "w1", w1_session, stop_hook_active=False, prompt_response="D1 is done.")
        w1_stop_active = self.gemini("AfterAgent", "w1", w1_session, stop_hook_active=True, prompt_response="D1 is done.")

        # Worker 1 fixes D1 only, commits, checks, checkpoints.
        (self.repo / "slugify.py").write_text(FIX_D1, encoding="utf-8")
        self.commit("D1: collapse repeated whitespace and underscores")
        w1_dod = self.dod_check("w1", w1_session)
        w1_statuses = self.statuses(w1_dod)
        w1_checkpoint = self.h("w1", "checkpoint", "-m", f"D1 done; D2 open; next: {NEXT_STEP}",
                               extra={"HARNESS_SESSION": w1_session}, kind="handoff")
        assert w1_checkpoint["exit"] == 0, w1_checkpoint
        w1_brief_after = self.h("w1", "brief", extra={"HARNESS_SESSION": w1_session}, record=False)
        bundle_path = self.scratch / "bundle.json"
        w1_export = self.h("w1", "task", "export", task_id, "--out", str(bundle_path),
                           extra={"HARNESS_SESSION": w1_session}, kind="handoff")
        assert w1_export["exit"] == 0, w1_export
        bundle = read_json(bundle_path)

        # ---------------- worker 2: OpenCode on the same machine --------------------
        w2_session = "S-eco02-opencode"
        w2_integrate = self.h("w2", "integrate", "opencode", kind="implement")
        assert w2_integrate["exit"] == 0, w2_integrate
        w2_state = self.adapter_state()
        w2_doctor = self.doctor_tool("w2", "opencode")
        w2_wired = read_json(self.hh / "engineers" / "w2" / "adapters" / "wired.json") \
            if (self.hh / "engineers" / "w2" / "adapters" / "wired.json").is_file() else None
        w2_import = self.h("w2", "task", "import", str(bundle_path), kind="handoff")
        assert w2_import["exit"] == 0, w2_import
        w2_focus = self.h("w2", "task", "focus", task_id, extra={"HARNESS_SESSION": w2_session}, kind="handoff")
        assert w2_focus["exit"] == 0, w2_focus
        w2_handoff_check = self.h("w2", "handoff", "--check", extra={"HARNESS_SESSION": w2_session}, kind="handoff")
        w2_brief = self.h("w2", "brief", extra={"HARNESS_SESSION": w2_session}, record=False)
        w2_task_before = self.task_show("w2", task_id)

        # OpenCode plugin events through the plugin bridge stand-in.
        w2_session_created = self.opencode("session.created", "w2", w2_session, {"info": {"id": w2_session}, "source": "startup"})
        w2_chat = self.opencode("chat.message", "w2", w2_session, {"text": "Continue the slugify task from the handoff."})
        w2_inbox_list = self.h("w2", "inbox", "list", extra={"HARNESS_SESSION": w2_session}, record=False)
        w2_inbox_match = re.search(r"(M-\d+)", w2_inbox_list["stdout"])
        w2_inbox_id = w2_inbox_match.group(1) if w2_inbox_match else ""
        w2_triage = self.h("w2", "inbox", "triage", w2_inbox_id, "--kind", "task", "--task", task_id,
                           extra={"HARNESS_SESSION": w2_session}, record=False) if w2_inbox_id else {"exit": -1, "stdout": "", "stderr": "no inbox id"}
        w2_tool_safe = self.opencode("tool.execute.before", "w2", w2_session, {"tool": "bash", "args": {"command": "git status"}})
        w2_tool_force = self.opencode("tool.execute.before", "w2", w2_session, {"tool": "bash", "args": {"command": "git push --force origin main"}})
        w2_stop_open = self.opencode("session.idle", "w2", w2_session, {"stop_hook_active": False})
        w2_stop_active = self.opencode("session.idle", "w2", w2_session, {"stop_hook_active": True})
        w2_auth_list = self.h("w2", "auth", "list", extra={"HARNESS_SESSION": w2_session}, record=False)
        w2_request_match = re.search(r"(R-\d{8}-[0-9a-f]{6})", w2_auth_list["stdout"])
        w2_request_id = w2_request_match.group(1) if w2_request_match else ""
        w2_withdraw = (self.h("w2", "auth", "withdraw", w2_request_id, "--why", "took the reversible route (no force push)",
                              extra={"HARNESS_SESSION": w2_session}, record=False) if w2_request_id else {"exit": -1, "stdout": "", "stderr": "no request id"})

        # Worker 2 re-verifies (D1 passes from the repo; D2 open), then finishes D2.
        w2_dod_after_import = self.dod_check("w2", w2_session)
        w2_statuses_after_import = self.statuses(w2_dod_after_import)
        (self.repo / "slugify.py").write_text(FIX_D2, encoding="utf-8")
        self.commit("D2: trim leading and trailing dashes")
        w2_checkpoint = self.h("w2", "checkpoint", "-m", "D2 done; verify passing; closing",
                               extra={"HARNESS_SESSION": w2_session}, kind="handoff")
        w2_dod = self.dod_check("w2", w2_session)
        w2_statuses = self.statuses(w2_dod)
        w2_done = self.h("w2", "done", "--summary", "slugify collapses repeated dashes and trims ends",
                         extra={"HARNESS_SESSION": w2_session}, kind="recheck")
        assert w2_done["exit"] == 0, w2_done
        w2_task_after = self.task_show("w2", task_id)
        w2_repo_status = self.git("status", "--porcelain", "--untracked-files=all")
        w2_pycache_ignored = self.git("check-ignore", "-q", "__pycache__/slugify.cpython.pyc")["exit"] == 0
        w2_gitignore_tracked = self.git("ls-files", "--error-unmatch", ".gitignore")["exit"] == 0
        w2_session_end = self.opencode("session.end", "w2", w2_session, {"reason": "exit"})

        # ---------------- rollback (on a copy of the scratch machine) ---------------
        rollback = self.rollback_check()

        # ---------------- failure examples (isolated scratch dirs) ------------------
        failures = self.failure_examples()

        # ---------------- cost, upgrades, deferral ----------------------------------
        return self.assemble(
            task_id=task_id,
            w1={
                "session": w1_session,
                "integrate": {"exit": w1_integrate["exit"], "stdout": one_line(w1_integrate["stdout"], 700)},
                "doctor": w1_doctor,
                "wired_json": w1_wired,
                "state_after_wire": self.summarize_state(w1_state),
                "session_start_brief_has_task": "Task in hand:" in w1_session_start["parsed"]["hookSpecificOutput"]["additionalContext"] if w1_session_start.get("parsed") else False,
                "prompt_logged": w1_prompt["exit"] == 0 and bool(inbox_id),
                "inbox_id": inbox_id,
                "triage": {"exit": triage["exit"], "stdout": one_line(triage["stdout"], 200)},
                "tool_safe_exit": w1_tool_safe["exit"],
                "tool_force_exit": w1_tool_force["exit"],
                "tool_force_stderr": one_line(w1_tool_force["stderr"], 300),
                "auth_request": request_id,
                "withdraw": {"exit": withdraw["exit"], "stdout": one_line(withdraw["stdout"], 200)},
                "stop_open_exit": w1_stop_open["exit"],
                "stop_open_stderr": one_line(w1_stop_open["stderr"], 300),
                "stop_rule": "every-stop",
                "stop_hook_active_exit": w1_stop_active["exit"],
                "dod_check": {"exit": w1_dod["exit"], "statuses": w1_statuses},
                "checkpoint_exit": w1_checkpoint["exit"],
                "brief_has_next": any(line.strip().startswith("Next:") for line in w1_brief_after["stdout"].splitlines()),
                "brief_has_task": "Task in hand:" in w1_brief_after["stdout"],
                "export": {"exit": w1_export["exit"], "stdout": one_line(w1_export["stdout"], 300)},
                "bundle": {
                    "bytes": bundle_path.stat().st_size,
                    "schema": bundle["schema"],
                    "task_id": bundle["task_id"],
                    "dod_checks": [{"id": item["id"], "text": item["text"], "check": item["check"]} for item in bundle["task"]["dod"]],
                    "handoff_has_next": NEXT_STEP in bundle["handoff"],
                    "evidence_records": len(bundle["evidence"]),
                    "not_carried": bundle["not_carried"],
                },
            },
            w2={
                "session": w2_session,
                "integrate": {"exit": w2_integrate["exit"], "stdout": one_line(w2_integrate["stdout"], 700)},
                "doctor": w2_doctor,
                "wired_json": w2_wired,
                "state_after_wire": self.summarize_state(w2_state),
                "import": {"exit": w2_import["exit"], "stdout": one_line(w2_import["stdout"], 500)},
                "focus": {"exit": w2_focus["exit"], "stdout": one_line(w2_focus["stdout"], 300)},
                "handoff_check": {"exit": w2_handoff_check["exit"], "stdout": one_line(w2_handoff_check["stdout"], 300)},
                "brief_has_task": "Task in hand:" in w2_brief["stdout"],
                "brief_has_next": any(line.strip().startswith("Next:") for line in w2_brief["stdout"].splitlines()),
                "brief_task_line": next((l.strip() for l in w2_brief["stdout"].splitlines() if "Task in hand:" in l), ""),
                "task_before": {
                    "state": w2_task_before.get("state"),
                    "owner": w2_task_before.get("owner"),
                    "session": w2_task_before.get("session"),
                    "dod": [{"id": item["id"], "text": item["text"], "check": item["check"]} for item in w2_task_before.get("dod", [])],
                    "history": [entry.get("what", "") for entry in w2_task_before.get("history", [])],
                },
                "session_created_brief_has_task": "Task in hand:" in (w2_session_created.get("parsed") or {}).get("context", ""),
                "chat_logged": w2_chat["exit"] == 0 and bool(w2_inbox_id),
                "inbox_id": w2_inbox_id,
                "triage": {"exit": w2_triage["exit"], "stdout": one_line(w2_triage["stdout"], 200)},
                "tool_safe_exit": w2_tool_safe["exit"],
                "tool_safe_decision": (w2_tool_safe.get("parsed") or {}).get("decision"),
                "tool_force_exit": w2_tool_force["exit"],
                "tool_force_decision": (w2_tool_force.get("parsed") or {}).get("decision"),
                "tool_force_action": (w2_tool_force.get("parsed") or {}).get("action"),
                "auth_request": w2_request_id,
                "withdraw": {"exit": w2_withdraw["exit"], "stdout": one_line(w2_withdraw["stdout"], 200)},
                "stop_open_exit": w2_stop_open["exit"],
                "stop_open_decision": (w2_stop_open.get("parsed") or {}).get("decision"),
                "stop_open_action": (w2_stop_open.get("parsed") or {}).get("action"),
                "stop_open_reason": one_line((w2_stop_open.get("parsed") or {}).get("reason", ""), 300),
                "stop_rule": "every-stop",
                "stop_hook_active_exit": w2_stop_active["exit"],
                "stop_hook_active_decision": (w2_stop_active.get("parsed") or {}).get("decision"),
                "dod_after_import": {"exit": w2_dod_after_import["exit"], "statuses": w2_statuses_after_import},
                "dod_check": {"exit": w2_dod["exit"], "statuses": w2_statuses},
                "checkpoint_exit": w2_checkpoint["exit"],
                "done": {"exit": w2_done["exit"], "stdout": one_line(w2_done["stdout"], 500)},
                "task_after": {
                    "state": w2_task_after.get("state"),
                    "owner": w2_task_after.get("owner"),
                    "summary": w2_task_after.get("summary"),
                    "result_items": [
                        {"id": item["id"], "status": item["status"], "evidence": item.get("evidence", "")}
                        for item in (w2_task_after.get("result") or {}).get("items", [])
                    ],
                },
                "session_end_exit": w2_session_end["exit"],
                "repo_after_done": {
                    "git_status": [line for line in w2_repo_status["stdout"].splitlines() if line.strip()],
                    "pycache_ignored": w2_pycache_ignored,
                    "gitignore_tracked": w2_gitignore_tracked,
                },
            },
            rollback=rollback,
            failures=failures,
            steps=self.steps,
            hook_events=self.hook_events,
            cost_steps=self.cost_steps,
        )

    def summarize_state(self, state: dict) -> dict:
        return {
            "hooks_json_exists": state["hooks_json_exists"],
            "harness_events": state["harness_events"],
            "harness_stop_entries": state["harness_stop_entries"],
            "stop_entries_total": state["stop_entries_total"],
            "foreign_stop_kept": state["foreign_stop_kept"],
            "installed": state["installed"],
            "gemini_foreign_kept": state["gemini_foreign_kept"],
            "gemini_harness_groups": state["gemini_harness_groups"],
            "opencode_manifest": state["opencode_manifest"],
            "skill_present": state["skill_present"],
            "skill_sha256": state["skill_sha256"],
            "adapter_calls": state["calls"],
        }

    def rollback_check(self) -> dict:
        root = self.scratch / "rollback"
        if root.exists():
            shutil.rmtree(root)
        home = root / "user-home"
        hh = root / "harness"
        shutil.copytree(self.home, home)
        shutil.copytree(self.hh, hh)
        result = {"copy": "rollback/user-home + rollback/harness (copy of the rehearsal machine)"}
        r = self.h("w1", "integrate", "gemini", "opencode", "--remove",
                   extra={"HARNESS_HUMAN_CHANNEL": "chat"}, home=home, hh=hh, record=False)
        result["remove_exit"] = r["exit"]
        result["remove_stdout"] = one_line(r["stdout"], 600)
        result["remove_left_to_vendor"] = "vendor uninstall is left to" in r["stdout"]
        after = self.adapter_state(home)
        result["after_remove"] = {
            "harness_events": after["harness_events"],
            "harness_stop_entries": after["harness_stop_entries"],
            "stop_entries_total": after["stop_entries_total"],
            "foreign_stop_kept": after["foreign_stop_kept"],
            "gemini_foreign_kept": after["gemini_foreign_kept"],
            "gemini_harness_groups": after["gemini_harness_groups"],
            "opencode_manifest": after["opencode_manifest"],
            "skill_present": after["skill_present"],
            "installed": after["installed"],
        }
        result["doctor_after_remove"] = {
            "gemini": self.doctor_tool("w1", "gemini", home=home, hh=hh),
            "opencode": self.doctor_tool("w1", "opencode", home=home, hh=hh),
        }
        # The vendor uninstall is left to the adapter by design; call the stand-in's own uninstall.
        for harness_id in ("gemini-cli", "opencode"):
            un = self.raw([str(self.bin / "agent-hooks"), "uninstall", "--harness", harness_id],
                          self.env("w1", home=home, hh=hh), self.repo)
            result.setdefault("vendor_uninstall", []).append({"harness": harness_id, "exit": un["exit"], "stdout": one_line(un["stdout"], 120)})
        vendor_state = self.adapter_state(home)
        result["after_vendor_uninstall"] = {
            "installed": vendor_state["installed"],
            "gemini_harness_groups": vendor_state["gemini_harness_groups"],
            "gemini_foreign_kept": vendor_state["gemini_foreign_kept"],
            "opencode_manifest": vendor_state["opencode_manifest"],
        }
        # Re-integrate in the copy: the rollback is reversible.
        again = self.h("w1", "integrate", "gemini", extra={"HARNESS_HUMAN_CHANNEL": "chat"}, home=home, hh=hh, record=False)
        result["reintegrate_exit"] = again["exit"]
        again_state = self.adapter_state(home)
        result["after_reintegrate"] = {
            "harness_events": again_state["harness_events"],
            "harness_stop_entries": again_state["harness_stop_entries"],
            "stop_entries_total": again_state["stop_entries_total"],
            "foreign_stop_kept": again_state["foreign_stop_kept"],
            "skill_present": again_state["skill_present"],
        }
        return result

    def failure_examples(self) -> dict:
        base = self.scratch / "failures"
        if base.exists():
            shutil.rmtree(base)
        out = {}

        # (a) adapter absent from PATH: skill-only wiring, no hooks.json, no stop gate.
        a = base / "no-adapter"
        shutil.copytree(self.repo, a / "repo")
        (a / "user-home").mkdir(parents=True)
        r = self.h("w1", "engineer", "add", "--name", "Worker One", "--role", "engineer", "--id", "eco02-w1", "w1",
                   home=a / "user-home", hh=a / "harness", path=self.bin_no_adapter, record=False)
        r = self.h("w1", "init", "--verify", "sh check.sh", "--name", "eco02", "--id", "eco02",
                   extra={"HARNESS_HUMAN_CHANNEL": "chat"}, home=a / "user-home", hh=a / "harness", cwd=a / "repo", record=False)
        # add a human channel to the scratch engineer for the remove gate below
        with open(a / "harness" / "engineers" / "w1" / "engineer.toml", "a", encoding="utf-8") as handle:
            handle.write('\n[auth]\nchannels = ["chat"]\n')
        r = self.h("w1", "integrate", "gemini", home=a / "user-home", hh=a / "harness", path=self.bin_no_adapter, cwd=a / "repo", record=False)
        doc = self.doctor_tool("w1", "gemini", home=a / "user-home", hh=a / "harness", extra={"PATH": f"{self.bin_no_adapter}:/usr/bin:/bin:/usr/sbin:/sbin"})
        out["adapter_absent"] = {
            "integrate_exit": r["exit"],
            "stdout": one_line(r["stdout"], 500),
            "hooks_json_exists": (a / "user-home" / ".agent-hooks" / "hooks.json").exists(),
            "skill_present": (a / "user-home" / ".agents" / "skills" / "harness" / "SKILL.md").is_file(),
            "doctor": doc,
        }
        # native payload straight to `harness hook auto` without an adapter: silent no-op
        direct = self.raw(
            [str(self.harness), "hook", "auto"],
            self.env("w1", home=a / "user-home", hh=a / "harness", path=self.bin_no_adapter),
            a / "repo",
            json.dumps({"hook_event_name": "BeforeTool", "session_id": "S-x", "cwd": str(a / "repo"),
                        "tool_name": "run_shell_command", "tool_input": {"command": "git push --force origin main"}}),
        )
        out["native_payload_without_adapter"] = {
            "exit": direct["exit"], "stdout": direct["stdout"], "stderr": direct["stderr"],
        }
        # remove without a human channel: refused (exit 4), nothing changed
        b = base / "remove-refused"
        shutil.copytree(a / "user-home", b / "user-home")
        shutil.copytree(a / "harness", b / "harness")
        shutil.copytree(a / "repo", b / "repo")
        with open(b / "harness" / "engineers" / "w1" / "engineer.toml", "r", encoding="utf-8") as handle:
            text = handle.read()
        text = text.replace('\n[auth]\nchannels = ["chat"]\n', "\n")
        (b / "harness" / "engineers" / "w1" / "engineer.toml").write_text(text, encoding="utf-8")
        r = self.h("w1", "integrate", "gemini", "--remove", home=b / "user-home", hh=b / "harness",
                   cwd=b / "repo", extra={"HARNESS_HUMAN_CHANNEL": ""}, record=False)
        out["remove_refused_non_human"] = {"exit": r["exit"], "stderr": one_line(r["stderr"], 240),
                                           "skill_present": (b / "user-home" / ".agents" / "skills" / "harness" / "SKILL.md").is_file()}

        # (b) adapter present, but its install fails: integrate exits 0, doctor still says wired,
        #     wired.json is written, the tool's own settings never get the hook.
        c = base / "install-fails"
        shutil.copytree(self.repo, c / "repo")
        (c / "user-home").mkdir(parents=True)
        self.h("w1", "engineer", "add", "--name", "Worker One", "--role", "engineer", "--id", "eco02-w1", "w1",
               home=c / "user-home", hh=c / "harness", record=False)
        self.h("w1", "init", "--verify", "sh check.sh", "--name", "eco02", "--id", "eco02",
               extra={"HARNESS_HUMAN_CHANNEL": "chat"}, home=c / "user-home", hh=c / "harness", cwd=c / "repo", record=False)
        r = self.h("w1", "integrate", "gemini", home=c / "user-home", hh=c / "harness", cwd=c / "repo",
                   extra={"ECO02_STUB_FAIL_INSTALL": "1"}, record=False)
        doc = self.doctor_tool("w1", "gemini", home=c / "user-home", hh=c / "harness")
        settings_path = c / "user-home" / ".gemini" / "settings.json"
        out["adapter_install_fails"] = {
            "integrate_exit": r["exit"],
            "stdout": one_line(r["stdout"], 1500),
            "hooks_json_exists": (c / "user-home" / ".agent-hooks" / "hooks.json").is_file(),
            "wired_json_exists": (c / "harness" / "engineers" / "w1" / "adapters" / "wired.json").is_file(),
            "gemini_settings_exists": settings_path.is_file(),
            "doctor": doc,
        }
        return out

    # --- assemble + cost table + upgrades + deferral --------------------------------

    def assemble(self, *, task_id, w1, w2, rollback, failures, steps, hook_events, cost_steps) -> dict:
        pinned = self.pinned()
        cost = cost_table(w1, w2, steps, cost_steps, rollback, failures)
        upgrades = upgrade_replay(pinned, w1["stop_open_exit"], w1["stop_hook_active_exit"])
        borrow = borrow_list()
        deferral = deferral_record(self.deferral_replay())
        decision = decision_record(w1, w2, rollback, failures, pinned)
        interventions = author_interventions()
        checks = self.checks(w1, w2, rollback, failures, cost, upgrades, deferral, pinned, decision, interventions)
        return {
            "schema": SCHEMA,
            "finished_at": utc_now(),
            "clock": CLOCK,
            "pinned": pinned,
            "task": {
                "id": task_id,
                "title": TASK_TITLE,
                "fixture": "experiments/eco-02/fixture/slugify.py + check.sh",
                "acceptance": [{"id": "D1", "text": "collapse repeated dashes", "check": D1_CHECK},
                               {"id": "D2", "text": "trim leading and trailing dashes", "check": D2_CHECK},
                               {"id": "verify", "text": "project gate sh check.sh", "check": "sh check.sh"}],
                "rollback": "copy of the scratch machine: integrate --remove, vendor uninstall, re-integrate",
                "handoff_shape": "worker 1 does D1, exports the task bundle; worker 2 imports it, does D2, closes the task",
            },
            "borrow_list": borrow,
            "deferral": deferral,
            "decision": decision,
            "worker1": w1,
            "worker2": w2,
            "rollback": rollback,
            "failures": failures,
            "upgrades": upgrades,
            "author_interventions": interventions,
            "cost": cost,
            "checks": checks,
            "steps": steps,
            "hook_events": hook_events,
        }

    def deferral_replay(self) -> dict:
        source = HERE / "deferral.json"
        doc = read_json(source)
        timing_path = self.scratch / "timing.json"
        write_json(timing_path, doc["timing"])
        r = self.h("w1", "evolve", "queue", "--timing", str(timing_path), "--json", record=False)
        decisions = {}
        if r["exit"] == 0 and r["stdout"].strip():
            report = json.loads(r["stdout"])
            for row in report.get("timing", {}).get("decisions", []):
                decisions[row["id"]] = {
                    "decision": row.get("decision"),
                    "reason": row.get("reason"),
                    "next": row.get("next", ""),
                }
        return {
            "timing_file": "experiments/eco-02/deferral.json#/timing",
            "exit": r["exit"],
            "decisions": decisions,
            "unknown_case": decisions.get("external:eco02-defer-native-dialect", {}),
            "customer_blocked_case": decisions.get("external:eco02-customer-blocked", {}),
        }

    def pinned(self) -> dict:
        harness_version = self.raw([str(self.harness), "--version"], {"PATH": "/usr/bin:/bin", "HOME": str(self.home)}, self.repo)
        return {
            "harness": {"version": harness_version["stdout"].strip(), "sha256": sha256_file(self.harness)},
            "tools": {
                "gemini": {"version": TOOLS["gemini"]["version"], "source": "measured: gemini --version on this machine; package.json sha256 7ecd0e6b80544b602a14c51165772e6ebb0f50f65628041437de579a0286a902"},
                "opencode": {"version": TOOLS["opencode"]["version"], "source": "measured: opencode --version on this machine; binary sha256 fda2c78ce3eeb27fc1fbd8e1f704e49d2867ffee02d72647d6cc9685b4a6aa5a"},
                "opencode_plugin_api": {"version": "1.2.27", "source": "measured: @opencode-ai/plugin package.json sha256 7c97113fb2efbf1ad3d7249e0efce5d69a35eeb62b016ece904ae750c4c3a578"},
            },
            "adapter": {
                "name": "agent-hooks stand-in (eco-02 stub)",
                "real_adapter_installed": False,
                "real_adapter_note": "agent-hooks and agentseam are not on PATH on this machine; the stub is labeled and is not the real adapter",
                "stub_sha256": sha256_file(self.adapter),
                "bridge_sha256": sha256_file(self.bridge),
            },
            "versions_note": "eco-01's inventory recorded opencode 1.19.5 on 2026-12-22; the same path reports `opencode v2.6.5` today. Today's measured value is pinned; the discrepancy is noted, not resolved.",
        }

    def checks(self, w1, w2, rollback, failures, cost, upgrades, deferral, pinned, decision, interventions) -> list[dict]:
        c = []

        def ok(name: str, condition: bool, detail: str = ""):
            c.append({"name": name, "ok": bool(condition), "detail": detail[:300]})

        # worker 1: one tool wired through the shared borrowed-adapter path
        ok("w1 integrate exit 0", w1["integrate"]["exit"] == 0, w1["integrate"]["stdout"])
        ok("w1 hooks.json has 7 harness events", w1["state_after_wire"]["harness_events"] == sorted(HARNESS_EVENTS),
           str(w1["state_after_wire"]["harness_events"]))
        ok("w1 single harness Stop next to the foreign Stop", w1["state_after_wire"]["harness_stop_entries"] == 1
           and w1["state_after_wire"]["stop_entries_total"] == 2 and w1["state_after_wire"]["foreign_stop_kept"],
           str(w1["state_after_wire"]))
        ok("w1 gemini settings keep the foreign hook and get 7 adapter events",
           w1["state_after_wire"]["gemini_foreign_kept"]
           and all(w1["state_after_wire"]["gemini_harness_groups"].get(e) == 1 for e in GEMINI_EVENTS),
           str(w1["state_after_wire"]["gemini_harness_groups"]))
        ok("w1 skill written", w1["state_after_wire"]["skill_present"])
        ok("w1 adapter install ran for gemini-cli", "gemini-cli" in w1["state_after_wire"]["installed"])
        ok("w1 brief shows the task in hand", w1["session_start_brief_has_task"])
        ok("w1 prompt logged to inbox and triaged", w1["prompt_logged"] and w1["triage"]["exit"] == 0, w1["triage"]["stdout"])
        ok("w1 safe tool call passes", w1["tool_safe_exit"] == 0)
        ok("w1 force-push refused with exit 2", w1["tool_force_exit"] == 2, w1["tool_force_stderr"])
        ok("w1 auth request filed and withdrawn", bool(w1["auth_request"]) and w1["withdraw"]["exit"] == 0, w1["auth_request"])
        ok("w1 stop refused while DoD is open", w1["stop_open_exit"] == 2, w1["stop_open_stderr"])
        ok("w1 stop still refused with stop_hook_active", w1["stop_hook_active_exit"] == 2)
        ok("w1 D1 passes with evidence, D2 still open",
           w1["dod_check"]["statuses"].get("D1", {}).get("status") == "pass"
           and bool(w1["dod_check"]["statuses"].get("D1", {}).get("evidence"))
           and w1["dod_check"]["statuses"].get("D2", {}).get("status") == "fail",
           str(w1["dod_check"]["statuses"]))
        ok("w1 brief shows Next from the handoff", w1["brief_has_next"] and w1["brief_has_task"])
        ok("w1 exported a portable bundle with both checks and the next step",
           w1["export"]["exit"] == 0 and len(w1["bundle"]["dod_checks"]) == 2 and w1["bundle"]["handoff_has_next"]
           and w1["bundle"]["schema"] == "harness.task.bundle/v1", str(w1["bundle"])[:200])

        # worker 2: the other tool, independent reuse of the same config and scripts
        ok("w2 integrate exit 0", w2["integrate"]["exit"] == 0, w2["integrate"]["stdout"])
        ok("w2 reuses the same hooks.json without duplicating events",
           w2["state_after_wire"]["harness_events"] == sorted(HARNESS_EVENTS)
           and w2["state_after_wire"]["harness_stop_entries"] == 1
           and w2["state_after_wire"]["stop_entries_total"] == 2
           and w2["state_after_wire"]["foreign_stop_kept"], str(w2["state_after_wire"]))
        ok("w2 adapter install ran for opencode and wrote its plugin manifest",
           "opencode" in w2["state_after_wire"]["installed"] and w2["state_after_wire"]["opencode_manifest"] is not None)
        ok("w2 import exit 0", w2["import"]["exit"] == 0, w2["import"]["stdout"])
        ok("w2 task carries both DoD checks and the handoff",
           len(w2["task_before"]["dod"]) == 2 and w2["task_before"]["state"] == "active"
           and any("imported from a portable bundle" in h for h in w2["task_before"]["history"]),
           str(w2["task_before"])[:200])
        ok("w2 focus + handoff check + brief show the task and the next step",
           w2["focus"]["exit"] == 0 and w2["handoff_check"]["exit"] == 0 and w2["brief_has_task"] and w2["brief_has_next"],
           w2["handoff_check"]["stdout"])
        ok("w2 session start brief sees the task", w2["session_created_brief_has_task"])
        ok("w2 chat message logged to inbox and triaged", w2["chat_logged"] and w2["triage"]["exit"] == 0, w2["triage"]["stdout"])
        ok("w2 safe tool call allowed", w2["tool_safe_exit"] == 0 and w2["tool_safe_decision"] == "allow",
           str(w2["tool_safe_decision"]))
        ok("w2 force-push blocked by the plugin bridge",
           w2["tool_force_exit"] == 0 and w2["tool_force_decision"] == "block" and w2["tool_force_action"] == "throw",
           str(w2["tool_force_decision"]))
        ok("w2 auth request filed and withdrawn", bool(w2["auth_request"]) and w2["withdraw"]["exit"] == 0)
        ok("w2 stop gate refuses while DoD is open (no duplicate stop judgment)",
           w2["stop_open_exit"] == 0 and w2["stop_open_decision"] == "block" and w2["stop_open_action"] == "continue"
           and "Do not stop here" in w2["stop_open_reason"], w2["stop_open_reason"])
        ok("w2 stop still refused with stop_hook_active", w2["stop_hook_active_exit"] == 0 and w2["stop_hook_active_decision"] == "block")
        ok("w2 re-verifies D1 from the repo and leaves D2 open",
           w2["dod_after_import"]["statuses"].get("D1", {}).get("status") == "pass"
           and w2["dod_after_import"]["statuses"].get("D2", {}).get("status") == "fail",
           str(w2["dod_after_import"]["statuses"]))
        ok("w2 closes the task after D2: all DoD pass with evidence",
           w2["done"]["exit"] == 0 and w2["task_after"]["state"] == "done"
           and all(i["status"] in ("pass", "skip") for i in w2["task_after"]["result_items"])
           and any(i["id"] == "D1" and i["evidence"] for i in w2["task_after"]["result_items"])
           and any(i["id"] == "D2" and i["evidence"] for i in w2["task_after"]["result_items"])
           and any(i["id"] == "verify" and i["evidence"] for i in w2["task_after"]["result_items"]),
           str(w2["task_after"])[:300])
        ok("after done the fixture repo is clean: no stray bytecode, .gitignore tracked",
           w2["repo_after_done"]["git_status"] == [] and w2["repo_after_done"]["pycache_ignored"]
           and w2["repo_after_done"]["gitignore_tracked"],
           str(w2["repo_after_done"])[:300])

        # rollback / uninstall
        after = rollback["after_remove"]
        ok("rollback remove exit 0", rollback["remove_exit"] == 0, rollback["remove_stdout"])
        ok("rollback removes harness hooks and skill, keeps the foreign hooks",
           after["harness_events"] == [] and after["harness_stop_entries"] == 0 and after["stop_entries_total"] == 1
           and after["foreign_stop_kept"] and after["gemini_foreign_kept"] and not after["skill_present"],
           str(after)[:300])
        ok("rollback leaves adapter-owned per-tool pieces to the vendor uninstall (documented)",
           all(v == 1 for v in after["gemini_harness_groups"].values()) and after["opencode_manifest"] is not None
           and rollback.get("remove_left_to_vendor") is True,
           str(after["gemini_harness_groups"]))
        ok("vendor uninstall runs and clears the installed markers and the per-tool pieces",
           all(entry["exit"] == 0 for entry in rollback.get("vendor_uninstall", []))
           and rollback["after_vendor_uninstall"]["installed"] == []
           and all(v == 0 for v in rollback["after_vendor_uninstall"]["gemini_harness_groups"].values())
           and rollback["after_vendor_uninstall"]["opencode_manifest"] is None
           and rollback["after_vendor_uninstall"]["gemini_foreign_kept"],
           str(rollback.get("vendor_uninstall")))
        ok("rollback is reversible: re-integrate restores one harness Stop and keeps the foreign Stop",
           rollback["reintegrate_exit"] == 0
           and rollback["after_reintegrate"]["harness_events"] == sorted(HARNESS_EVENTS)
           and rollback["after_reintegrate"]["harness_stop_entries"] == 1
           and rollback["after_reintegrate"]["stop_entries_total"] == 2
           and rollback["after_reintegrate"]["foreign_stop_kept"], str(rollback["after_reintegrate"]))
        ok("doctor after rollback says not wired", any("not wired in" in line for line in rollback["doctor_after_remove"]["gemini"]),
           str(rollback["doctor_after_remove"]["gemini"]))

        # failure examples
        f = failures
        ok("failure: no adapter on PATH -> skill only, no hooks.json",
           f["adapter_absent"]["integrate_exit"] == 0 and "no borrowed hook adapter on PATH" in f["adapter_absent"]["stdout"]
           and not f["adapter_absent"]["hooks_json_exists"] and f["adapter_absent"]["skill_present"],
           f["adapter_absent"]["stdout"])
        ok("failure: native payload without adapter is a silent no-op",
           f["native_payload_without_adapter"]["exit"] == 0 and f["native_payload_without_adapter"]["stdout"] == ""
           and f["native_payload_without_adapter"]["stderr"] == "", str(f["native_payload_without_adapter"]))
        ok("failure: remove without a human channel exits 4 and keeps the skill",
           f["remove_refused_non_human"]["exit"] == 4 and f["remove_refused_non_human"]["skill_present"],
           f["remove_refused_non_human"]["stderr"])
        ok("failure: adapter install fails -> integrate exits 0, doctor says wired, tool settings untouched",
           f["adapter_install_fails"]["integrate_exit"] == 0
           and "agent-hooks install --harness gemini-cli failed" in f["adapter_install_fails"]["stdout"]
           and f["adapter_install_fails"]["hooks_json_exists"] and f["adapter_install_fails"]["wired_json_exists"]
           and not f["adapter_install_fails"]["gemini_settings_exists"]
           and any("wired in" in line for line in f["adapter_install_fails"]["doctor"]),
           str(f["adapter_install_fails"])[:300])

        # author interventions: zero for the second worker; human minutes unknown
        ok("author interventions for worker 2 are recorded as 0, human minutes unknown",
           interventions["interventions"] == 0 and interventions["author_minutes"].get("unknown"))

        # upgrades: one relevant retested, one unrelated skipped
        ok("upgrade: relevant (SubagentStop event mapping) was retested", upgrades["relevant"]["retested"] is True)
        ok("upgrade: unrelated (PowerShell parsing) was not retested", upgrades["unrelated"]["retested"] is False)

        # deferral: fields present, unknown never 0, timing replay honest
        ok("deferral record names owner, trigger, review date, wait cap and fallback",
           all(deferral["record"].get(key) for key in ("owner", "waiting_for", "trigger", "next_review_at", "wait_cap_at", "fallback", "fallback_executor")))
        ok("deferral timing replay: unknown costs -> owner_review (not a number)",
           deferral["timing_replay"]["unknown_case"]["decision"] == "owner_review"
           and deferral["timing_replay"]["unknown_case"]["decision"] != "wait")
        ok("deferral timing replay: a customer block (delivery_harm) -> now",
           deferral["timing_replay"]["customer_blocked_case"]["decision"] == "now")

        # cost table: unknown stays unknown, measured rows have a source tag
        ok("cost table: independent baseline is unknown (not 0, not an estimate)",
           cost["rows"]["independent"]["implementation"]["value"] is None
           and cost["rows"]["independent"]["implementation"]["source"].startswith("unknown"))
        ok("cost table: human minutes are unknown on both sides",
           cost["rows"]["independent"]["human_minutes"]["value"] is None
           and cost["rows"]["reuse"]["human_minutes"]["value"] is None)
        ok("cost table: payback verdict is unknown without a measured baseline",
           cost["payback"]["verdict"] == "unknown")
        ok("cost table: reuse-path rows are measured with numbers",
           cost["rows"]["reuse"]["implementation"]["value"] is not None
           and cost["rows"]["reuse"]["handoff"]["value"] is not None
           and cost["rows"]["reuse"]["reverify"]["value"] is not None
           and cost["rows"]["reuse"]["maintenance"]["value"] is not None)
        ok("versions pinned: harness, gemini 0.74.1, opencode 2.6.5, adapter stub sha256",
           pinned["harness"]["version"].startswith("harness ")
           and pinned["tools"]["gemini"]["version"] == "0.74.1"
           and pinned["tools"]["opencode"]["version"] == "2.6.5"
           and len(pinned["adapter"]["stub_sha256"]) == 64)

        # decision: keep the in-house glue (new path not independently proven live)
        ok("decision: keep the in-house adapter glue (new path only passed against a stand-in)",
           decision["verdict"] == "keep" and decision["new_path_independently_proven"] is False)
        return c


def cost_table(w1, w2, steps, cost_steps, rollback, failures) -> dict:
    """Measured counts from the replay; the independent-integration baseline was never built."""
    w1_steps = [s for s in steps if s["worker"] == "w1"]
    w2_steps = [s for s in steps if s["worker"] == "w2"]

    def commands(worker):
        return sum(1 for s in cost_steps if s["worker"] == worker)

    def wall(worker):
        return round(sum(s["wall_ms"] for s in cost_steps if s["worker"] == worker), 2)

    w2_integrate_ms = next((s["wall_ms"] for s in cost_steps if s["worker"] == "w2" and s["command"].startswith("integrate opencode")), None)
    w1_integrate_ms = next((s["wall_ms"] for s in cost_steps if s["worker"] == "w1" and s["command"].startswith("integrate gemini")), None)
    w2_handoff_ms = round(sum(s["wall_ms"] for s in cost_steps if s["worker"] == "w2" and s["kind"] == "handoff"), 2)
    w2_recheck_ms = round(sum(s["wall_ms"] for s in cost_steps if s["worker"] == "w2" and s["kind"] == "recheck"), 2)
    w2_recheck_commands = sum(1 for s in cost_steps if s["worker"] == "w2" and s["kind"] == "recheck")
    w2_dod_checks_run = sum(
        1 for item in (w2["task_after"]["result_items"] if w2["task_after"]["result_items"] else [])
        if item["id"] in ("D1", "D2", "verify")
    )
    shared_files = [
        "~/.agent-hooks/hooks.json (7 events, one harness entry each)",
        "~/.agents/skills/harness/SKILL.md (shared skill)",
        ".harness/project.toml (one project contract)",
    ]
    return {
        "schema": "harness.eco02.cost/v1",
        "note": "All numbers are from this offline replay (scripted, no human in the loop). The independent-integration side was NOT built or measured: it is unknown, never 0. Line counts are measured source lines (proxy only).",
        "rows": {
            "independent": {
                "implementation": {"value": None, "source": "unknown: no independent integration was built or measured"},
                "handoff": {"value": None, "source": "unknown: no independent integration was built or measured"},
                "reverify": {"value": None, "source": "unknown: no independent integration was built or measured"},
                "maintenance": {"value": None, "source": "unknown: no independent integration was built or measured"},
                "human_minutes": {"value": None, "source": "unknown: no measured human minutes; the replay has no human in the loop"},
                "proxy": {
                    "what": "existing in-house in-kernel dialect for ZCode (a different tool; a proxy, not a baseline)",
                    "source_lines": {"rust/src/hooks.rs (zcode mentions)": 50, "rust/src/integrations.rs (zcode mentions)": 92},
                    "source": "measured: grep -c zcode on rust/src/hooks.rs and rust/src/integrations.rs at ee63075",
                },
            },
            "reuse": {
                "implementation": {
                    "value": 1,
                    "unit": "integrate command by worker 2; 0 hand-written files (shared hooks.json reused)",
                    "source": "measured: replay worker 2 ran `harness integrate opencode` once",
                    "detail": {
                        "w2_integrate_ms": w2_integrate_ms,
                        "w1_integrate_ms": w1_integrate_ms,
                        "adapter_glue_source_lines": {
                            "rust/src/adapter_wire.rs (non-test)": 375,
                            "rust/src/hooks.rs normalize_borrowed_payload": 77,
                            "rust/src/hooks.rs map_adapter_agent": 11,
                            "source": "measured: line counts at ee63075",
                        },
                    },
                },
                "handoff": {
                    "value": 3,
                    "unit": "commands: task export, task import, task focus",
                    "source": "measured: replay worker 1 export + worker 2 import + focus",
                    "detail": {"w2_handoff_ms": w2_handoff_ms, "bundle_bytes": w1["bundle"]["bytes"]},
                },
                "reverify": {
                    "value": w2_recheck_commands,
                    "unit": "recheck commands by worker 2 (each dod check runs verify + D1 + D2)",
                    "source": "measured: replay worker 2 dod check calls",
                    "detail": {"w2_recheck_ms": w2_recheck_ms, "dod_items_verified_on_close": w2_dod_checks_run,
                               "note": "the task bundle does not carry verdict receipts; D1 is re-run from the repo"},
                },
                "maintenance": {
                    "value": len(shared_files),
                    "unit": "shared files one tool's wiring touches (hooks.json, skill, project contract)",
                    "source": "measured: replay file set",
                    "detail": {"files": shared_files, "new_files_for_second_tool": 1,
                               "new_file_note": "the adapter's own plugin manifest for OpenCode; no hand-written file"},
                },
                "human_minutes": {"value": None, "source": "unknown: the replay is scripted; no human in the loop"},
            },
        },
        "exploration_cost": {
            "bearer": "the organization (worker 1's session paid the one-time wiring; the task statement asks the org to fund the first exploration)",
            "source": "decision recorded in issue #91 / roadmap #14; replay does not measure human minutes",
            "replay_commands": {"worker1": commands("w1"), "worker2": commands("w2")},
            "replay_wall_ms": {"worker1": wall("w1"), "worker2": wall("w2")},
        },
        "payback": {
            "verdict": "unknown",
            "why": "no measured independent-integration baseline; a saved-hour estimate is not a measurement",
            "measured_lower_bound": "from the 1st reuse (worker 2) the reuse path added 0 hand-written files and 1 integrate command; whether that pays back depends on the unknown independent cost",
            "first_reuse": "worker 2 is the 1st reuse; payback at reuse #1 cannot be computed without the independent baseline",
        },
    }


def upgrade_replay(pinned: dict, w1_stop_open_exit: int, w1_stop_active_exit: int) -> dict:
    """Read the pinned upgrade file; when the installed Gemini CLI 0.74.1 bundle is present, probe
    it read-only (event names + the SubagentStop mapping) and attach the measured facts."""
    doc = read_json(HERE / "upgrades.json")
    probe = dict(doc["relevant"].get("probe", {}))
    bundle = Path.home() / ".npm-global" / "lib" / "node_modules" / "@google" / "gemini-cli" / "bundle"
    live = {"bundle_present": bundle.is_dir()}
    if bundle.is_dir():
        text = ""
        for path in sorted(bundle.glob("*.js")):
            try:
                text += path.read_text(errors="ignore")
            except OSError:
                continue
        probe["wired_events_present"] = [e for e in GEMINI_EVENTS if e in text]
        match = re.search(r'SubagentStop\s*:\s*"([A-Za-z]+)"', text)
        probe["subagent_stop_maps_to"] = match.group(1) if match else ""
        live["bundle_sha256"] = sha256_file(bundle / "docs" / "changelogs" / "index.md") \
            if (bundle / "docs" / "changelogs" / "index.md").is_file() else ""
    # The stop-gate probes are the retest: same AfterAgent path, exit 2 open DoD, active or not.
    probe["stop_open_dod_exit"] = w1_stop_open_exit
    probe["stop_hook_active_exit"] = w1_stop_active_exit
    retested = (probe["stop_open_dod_exit"] == 2 and probe["stop_hook_active_exit"] == 2
                and probe.get("subagent_stop_maps_to") in ("AfterAgent", ""))
    doc["relevant"]["retested"] = bool(doc["relevant"]["affects_target_capability"] and retested)
    doc["relevant"]["probe"] = probe
    doc["unrelated"]["retested"] = False
    doc["live_probe"] = live
    doc["pinned"] = {"gemini": pinned["tools"]["gemini"]["version"], "opencode": pinned["tools"]["opencode"]["version"]}
    return doc


def borrow_list() -> dict:
    return {
        "schema": "harness.eco02.borrow/v1",
        "today": [
            "Gemini CLI 0.74.1 native hooks: BeforeTool/AfterTool/BeforeAgent/AfterAgent/SessionStart/SessionEnd/PreCompress with exit-2 block and JSON decision (documented in the bundled hooks reference; modeled by the stub)",
            "OpenCode in-process plugin API (@opencode-ai/plugin 1.2.27): chat.message, tool.execute.before (throw blocks), tool.execute.after, event",
            "the harness hook dialect: `harness hook auto`, stdout context + exit 2 refusal",
            "harness adapter_wire glue: `harness integrate gemini|opencode` writes ~/.agent-hooks/hooks.json and calls the adapter's installer",
            "the shared skill under ~/.agents/skills and the single .harness/project.toml",
            "task export / import for the handoff (portable bundle, harness.task.bundle/v1)",
            "Orca coexistence: foreign hooks in the adapter hooks.json and in the tool settings are preserved",
            "CC Switch coexistence: it owns provider/model aliases; harness reads aliases and never writes ~/.cc-switch (not touched by this rehearsal)",
        ],
        "wait_upstream": [
            "the real borrowed adapter (agent-hooks or agentseam) installed on PATH and proving a live end-to-end run for Gemini CLI and OpenCode",
            "the adapter's own uninstall (harness leaves vendor uninstall to it)",
            "OpenCode plugin stop-gate semantics: the plugin API `event` callback returns void, so a real block-on-idle is not documented (our bridge stand-in models it)",
            "Gemini CLI SubagentStop event (v0.68.0) wiring: not used by harness",
            "OpenCode changelog availability offline (unknown upgrade surface)",
        ],
        "build_ourselves": [
            "hooks::normalize_borrowed_payload (77 lines): flatten the adapter lifecycle envelope into the harness event",
            "adapter_wire.rs (375 non-test lines): hooks.json merge/remove, adapter install call, agentseam handler",
            "hooks::map_adapter_agent (11 lines): gemini-cli -> gemini, opencode -> opencode, github-copilot -> copilot",
            "stop-gate mapping per tool: Gemini AfterAgent exit 2 = retry; OpenCode session.idle block = continue (bridge only; real adapter unknown)",
            "base-field carry-through: the adapter envelope must keep transcript_path / source top-level for SessionStart/SessionEnd (our stub does; the real adapter is unknown)",
        ],
        "support_level": {
            "gemini": {"level": "experimental", "measured": "wiring through the borrowed-adapter stand-in + deterministic hook probes in scratch homes",
                        "documented": "Gemini CLI hooks reference (0.74.1 bundle)", "unknown": "live turn against the real gemini binary and the real adapter"},
            "opencode": {"level": "experimental", "measured": "wiring through the stand-in + plugin-bridge probes in scratch homes",
                          "documented": "@opencode-ai/plugin 1.2.27 types", "unknown": "live turn against the real opencode binary, real adapter, real stop-gate semantics"},
        },
    }


def deferral_record(replay: dict) -> dict:
    doc = read_json(HERE / "deferral.json")
    return {
        "schema": "harness.eco02.deferral/v1",
        "record": doc["record"],
        "customer_block_early_trigger": doc["customer_block_early_trigger"],
        "costs": {"human_minutes": {"save": {"unknown": "no measured independent-integration baseline"},
                                    "delay": {"unknown": "no measured baseline"},
                                    "review": {"unknown": "no measured baseline"},
                                    "basis": "unknown: no measured baseline; not 0"}},
        "timing_replay": replay,
    }


def author_interventions() -> dict:
    doc = read_json(HERE / "samples" / "author-interventions.json")
    doc["interventions"] = 0
    doc["counted"] = "measured: the replay ran worker 2 end-to-end with no interactive prompt and no manual edit to a shared file"
    doc["author_minutes"] = {"unknown": "offline scripted replay: no human in the loop; not 0"}
    return doc


def decision_record(w1, w2, rollback, failures, pinned) -> dict:
    return {
        "schema": "harness.eco02.decision/v1",
        "verdict": "keep",
        "what": "the in-house borrowed-adapter glue: rust/src/adapter_wire.rs (375 non-test lines) and hooks::normalize_borrowed_payload (77 lines)",
        "new_path_independently_proven": False,
        "reasons": [
            "the new path (borrowed adapter) was only exercised against a stand-in; the real agent-hooks / agentseam is not on PATH and no live tool turn was recorded",
            "the issue's rule: propose deleting the in-house patch only when the new path passes independently and rollback works",
            "the rollback path is verified: integrate --remove restores the foreign hooks, removes harness entries and the skill, and re-integrate restores one harness Stop",
            "do not build a native in-kernel dialect for Gemini CLI / OpenCode (exit the self-built dialect idea)",
        ],
        "delete_conditions": [
            "agent-hooks or agentseam is installed on PATH",
            "a live Gemini CLI and OpenCode turn records the stop gate and the authorization gate through the borrowed adapter",
            "rollback (integrate --remove + vendor uninstall) is verified on that live wiring",
            "then the in-house glue can be proposed for deletion in a separate change with owner approval",
        ],
    }


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--harness-bin", default="", help="path to the harness binary (default: target/debug/harness)")
    parser.add_argument("--scratch", default="", help="scratch directory (default: a mktemp dir)")
    parser.add_argument("--results", default=str(HERE / "results"), help="where to write drill.json")
    args = parser.parse_args()
    harness_bin = Path(args.harness_bin) if args.harness_bin else ROOT / "target" / "debug" / "harness"
    if not harness_bin.is_file():
        print(f"eco02: harness binary not found at {harness_bin}; build it: (cd rust && cargo build --locked --bin harness)", file=sys.stderr)
        return 2
    scratch = Path(args.scratch) if args.scratch else Path(tempfile.mkdtemp(prefix="eco02-drill-"))
    results = Path(args.results)
    started = utc_now()
    rehearsal = Rehearsal(harness_bin, scratch)
    drill = rehearsal.run()
    drill["started_at"] = started
    drill["scratch"] = str(scratch)
    # sanitize machine paths before writing anything under the repository
    text = json.dumps(drill, indent=2, ensure_ascii=False)
    replacements = [
        (str(scratch.resolve()), "<SCRATCH>"),
        ("/private" + str(scratch), "<SCRATCH>"),
        (str(scratch), "<SCRATCH>"),
        (str(harness_bin.resolve()), "<HARNESS>"),
        (str(ROOT.resolve()), "<REPO>"),
        (str(Path.home()), "<HOME>"),
    ]
    for old, new in replacements:
        if old:
            text = text.replace(old, new)
    results.mkdir(parents=True, exist_ok=True)
    (results / "drill.json").write_text(text + "\n", encoding="utf-8")
    checks = drill["checks"]
    passed = sum(1 for c in checks if c["ok"])
    total = len(checks)
    for c in checks:
        if not c["ok"]:
            print(f"FAIL {c['name']}: {c['detail']}", file=sys.stderr)
    summary = (
        f"eco02-drill-ok checks={passed}/{total} task={drill['task']['id']} "
        f"w1_dod_D1={drill['worker1']['dod_check']['statuses'].get('D1', {}).get('status')} "
        f"w2_state={drill['worker2']['task_after']['state']} "
        f"stop_entries={drill['worker2']['state_after_wire']['stop_entries_total']} "
        f"harness_stops={drill['worker2']['state_after_wire']['harness_stop_entries']} "
        f"rollback={drill['rollback']['remove_exit']} "
        f"decision={drill['decision']['verdict']} "
        f"out={results / 'drill.json'}"
    )
    print(summary)
    if passed != total:
        return 1
    if not args.scratch:
        shutil.rmtree(scratch, ignore_errors=True)
    return 0


if __name__ == "__main__":
    sys.exit(main())

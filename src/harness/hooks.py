"""Agent-tool hooks: where the contract stops being advice.

One entry point, ``harness hook <event> [--agent NAME]``, reads the tool's JSON
event on stdin. The events:

==============  ==============================================================
session-start   put the brief in front of the agent
prompt          log the human's message, apply decisions typed in chat, inject
                the clock line
pre-tool        the authorization gate for actions that cannot be undone
post-tool       learn that a natively-prompted action was approved
stop            refuse to stop while the task's Definition of Done is unmet or
                a human message is untriaged; lint the final report's shape
pre-compact     tell the compaction what must survive
session-end     keep the transcript as evidence
==============  ==============================================================

Portable dialect: context is plain text on stdout, a refusal is exit code 2 with
the reason on stderr. The only tool-specific output is Claude Code's native
permission prompt.

Hooks never run a project-defined command, and they fail open: an error in the
harness must not take the agent down. Failures are journaled (`harness doctor`).
"""
from __future__ import annotations

import json
import os
import re
import sys

from . import auth, brief, clock, config, evidence, inbox, journal, notify, paths, report, tasks, util

EVENTS = ("session-start", "prompt", "pre-tool", "post-tool", "stop", "pre-compact", "session-end")
BLOCK = 2

# Tool-native event names, so `harness hook auto` can serve tools that pass only the payload.
_NATIVE_EVENTS = {
    "sessionstart": "session-start", "userpromptsubmit": "prompt", "pretooluse": "pre-tool",
    "posttooluse": "post-tool", "stop": "stop", "precompact": "pre-compact", "sessionend": "session-end",
}


class _Run:
    """One hook invocation: its input, and what it will print."""

    def __init__(self, event: str, agent: str, payload: dict):
        self.event, self.agent, self.payload = event, agent, payload
        self.cwd = str(payload.get("cwd") or os.getcwd())
        self.session = str(payload.get("session_id") or os.environ.get("HARNESS_SESSION") or "")
        self.project = None
        self.stdout: list = []
        self.stderr: list = []
        self.code = 0

    def say(self, text: str) -> None:
        if text:
            self.stdout.append(text)

    def refuse(self, text: str) -> None:
        self.stderr.append(text)
        self.code = BLOCK

    @property
    def delegated(self) -> bool:
        return os.environ.get("HARNESS_DELEGATED") == "1"

    @property
    def driven(self) -> bool:
        return os.environ.get("HARNESS_DRIVEN") == "1"


def detect_agent(payload: dict) -> str:
    if os.environ.get("CLAUDECODE") or os.environ.get("CLAUDE_PROJECT_DIR") or os.environ.get("CLAUDE_CODE_ENTRYPOINT"):
        return "claude"
    if any(name.startswith("CODEX_") for name in os.environ):
        return "codex"
    return "generic"


def main(event: str, agent: str = "auto", stream=None) -> int:
    """Run one hook. Never raises; returns the process exit code."""
    if os.environ.get("HARNESS_HOOKS", "").lower() in ("off", "0", "false"):
        return 0
    try:
        raw = (stream or sys.stdin).read() if not (stream is None and sys.stdin.isatty()) else ""
        payload = json.loads(raw) if raw.strip() else {}
        if not isinstance(payload, dict):
            payload = {}
        if event == "auto":
            event = _NATIVE_EVENTS.get(str(payload.get("hook_event_name", "")).lower(), "")
        if event not in EVENTS:
            return 0
        run = _Run(event, detect_agent(payload) if agent in ("", "auto") else agent, payload)
        run.project = paths.find_project(run.cwd)
        if run.project is None or not run.project.initialized:
            return 0  # this repository has not adopted harness: stay out of the way
        if run.session:
            os.environ["HARNESS_SESSION"] = run.session
        _HANDLERS[event](run)
    except BaseException as exc:  # fail open, always
        if isinstance(exc, KeyboardInterrupt):
            return 0
        journal.hook_error(event, exc)
        return 0
    if run.stdout:
        sys.stdout.write("\n".join(run.stdout) + "\n")
    if run.stderr:
        sys.stderr.write("\n".join(run.stderr) + "\n")
    return run.code


# --- per-session state ---------------------------------------------------------------------

def _session_file(run: _Run):
    name = re.sub(r"[^A-Za-z0-9._-]", "_", run.session or "no-session")[:80]
    return run.project.local_dir / "sessions" / (name + ".json")


def _load_session(run: _Run) -> dict:
    state = util.read_json(_session_file(run), {}) or {}
    state.setdefault("id", run.session)
    state.setdefault("tools", 0)
    state.setdefault("stop", {})
    return state


def _save_session(run: _Run, state: dict) -> None:
    state["seen"] = util.iso(util.now())
    util.write_json(_session_file(run), state)


# --- events ----------------------------------------------------------------------------------

def _session_start(run: _Run) -> None:
    state = _load_session(run)
    state.update({
        "agent": run.agent, "started": state.get("started") or util.iso(util.now()),
        "transcript": str(run.payload.get("transcript_path") or ""),
        "model": str(run.payload.get("model") or ""), "source": str(run.payload.get("source") or ""),
        "pane": os.environ.get("ORCA_PANE_KEY", ""), "delegated": run.delegated,
    })
    _save_session(run, state)
    env_file = os.environ.get("CLAUDE_ENV_FILE")
    if env_file and run.session:  # later `harness` calls in this session know who they are
        try:
            with open(env_file, "a", encoding="utf-8") as handle:
                handle.write("export HARNESS_SESSION=%s\n" % re.sub(r"[^A-Za-z0-9._-]", "_", run.session))
        except OSError:
            pass
    journal.log("session.start", project=run.project, agent=run.agent, source=state["source"])
    if run.delegated:
        return  # a delegated worker gets its orders from the work order, not from a brief
    run.say(brief.session_brief(run.project, source=state["source"]))


def _prompt(run: _Run) -> None:
    if run.delegated:
        return
    text = str(run.payload.get("prompt") or "")
    own = text.lstrip().startswith(brief.MARK)
    notes, record = [], None
    if not own and text.strip():
        decisions = auth.chat_decisions(text)
        for request_id, approve, once in decisions:
            try:
                outcome = auth.decide(request_id, approve, "chat", once=once)
            except util.HarnessError as exc:
                notes.append("%s — nothing changed." % exc)
                continue
            if approve:
                note = "The human approved %s: you may now do it (once)." % request_id
                if outcome["grant"]:
                    note += " It is now a standing grant (%s): this scenario and scope no longer ask." % outcome["grant"]["id"]
                notes.append(note)
            else:
                notes.append("The human denied %s: do not do it; take another route." % request_id)
        record = inbox.add(run.project, text, session=run.session, source=run.agent)
        only_decisions = decisions and not auth._CHAT_DECISION.sub("", text).strip()
        if record is not None and only_decisions:
            inbox.triage(run.project, record["id"], "decision", note="authorization answer")
    # Native prompts that never ran by the time the human speaks again were not approved.
    auth.settle_native(run.session)
    state = _load_session(run)
    task = tasks.focused(run.project)
    mode = clock.status(task)["mode"] if task is not None else "open"
    announce = state.get("mode") != mode
    state["mode"] = mode
    state["stop"] = {}  # the human spoke: a new stretch of work begins
    _save_session(run, state)
    run.say(brief.prompt_line(run.project, record, notes, announce_mode=announce))


def _native_prompt_ok(run: _Run) -> bool:
    """Use the tool's own permission prompt only when a person is there to answer it."""
    choice = str(config.load_engineer()["auth"].get("native_prompt", "auto")).lower()
    if run.agent != "claude" or choice == "never" or run.delegated or run.driven:
        return False
    if choice == "always":
        return True
    if os.environ.get("CLAUDE_CODE_ENTRYPOINT", "").startswith("sdk"):
        return False  # headless: nobody to click
    return clock.presence(run.project)[0] == "here"


def _pre_tool(run: _Run) -> None:
    tool = str(run.payload.get("tool_name") or "")
    command, path = auth.tool_fields(tool, run.payload.get("tool_input"))
    if not (command or path or tool):
        return
    preview = auth.inspect(run.project, tool, command, path)
    if preview.action == auth.ALLOW and preview.grant is None:
        return  # the ordinary case: nothing irreversible, nothing to record
    task = tasks.focused(run.project)
    native = preview.action == auth.ASK and _native_prompt_ok(run)
    decision = auth.gate(run.project, tool, command, path, session=run.session,
                         task=task["id"] if task else "",
                         tool_use_id=str(run.payload.get("tool_use_id") or ""), native=native)
    if decision.action == auth.ALLOW:
        return
    if decision.action == auth.DENY:
        run.refuse("%s Not run: %s" % (brief.MARK, decision.reason))
        return
    request = decision.request or {}
    if native:
        run.say(json.dumps({"hookSpecificOutput": {
            "hookEventName": "PreToolUse", "permissionDecision": "ask",
            "permissionDecisionReason": "harness: this cannot be undone — %s (scenario %s, scope %s). "
                                        "Allowing it counts as an approval; three in a row make it standing."
                                        % (decision.reason, decision.scenario, decision.scope)}}))
        return
    wait = clock.WAIT_BUDGET[clock.status(task)["mode"] if task else "open"]
    run.refuse("\n".join([
        "%s Not run: this cannot be undone — %s." % (brief.MARK, decision.reason.rstrip(". ")),
        "Request %s (scenario %s, scope %s) is waiting for the human; they have been notified."
        % (request.get("id", "?"), decision.scenario, decision.scope),
        "They approve by typing `approve %s` in this chat or `harness auth approve %s` in a terminal. "
        "Once approved, run the same command again." % (request.get("id", "?"), request.get("id", "?")),
        "Meanwhile continue with work that does not need it. "
        + ("Do not wait for the answer." if not wait else
           "`harness auth wait %s --timeout %s` blocks until they answer." % (request.get("id", "?"), util.human_delta(wait))),
        "If a route that can be undone gets the task done, take it and take the request back: "
        "`harness auth withdraw %s --why \"<what you did instead>\"`." % request.get("id", "?"),
        "Do not rephrase the command to get around this.",
    ]))


def _post_tool(run: _Run) -> None:
    outcome = auth.confirm_native(str(run.payload.get("tool_use_id") or ""))
    state = _load_session(run)
    state["tools"] = int(state.get("tools") or 0) + 1
    _save_session(run, state)
    if outcome and outcome.get("grant"):
        run.say("%s That approval was the %s in a row: %s / %s is now a standing grant (%s)." % (
            brief.MARK, _ordinal(outcome["grant"]["after"]), outcome["grant"]["scenario"],
            outcome["grant"]["scope"], outcome["grant"]["id"]))


def _ordinal(number: int) -> str:
    return {1: "first", 2: "second", 3: "third"}.get(number, "%dth" % number)


def _stop(run: _Run) -> None:
    if run.delegated:
        return
    cfg = config.load_engineer()
    if not cfg["stop"].get("enforce", True):
        return
    auth.settle_native(run.session)
    state = _load_session(run)
    stop_state = state.get("stop") or {}
    task = tasks.focused(run.project)
    reasons, marks = [], []

    if cfg["inbox"].get("require_triage", True):
        waiting = inbox.untriaged(run.project)
        if waiting:
            marks += [message["id"] for message in waiting]
            shown = "; ".join("%s \"%s\"" % (message["id"], util.one_line(message["text"], 60))
                              for message in waiting[:4])
            reasons.append(
                "The human's message is not triaged: %s.\nSay what each is: `harness inbox triage %s --kind "
                "task|change|question|decision|feedback|stop|other [--task <id>] [--note \"<their intent in one "
                "line>\"]`. New work becomes a task: `harness task new \"<title>\" --from %s --due <when> "
                "--dod \"<acceptance>\"`." % (shown, " ".join(message["id"] for message in waiting[:6]),
                                              waiting[-1]["id"]))

    if task is not None and task["state"] == "active":
        results = tasks.evaluate(run.project, task, run=False)
        open_items = tasks.gaps(results)
        if open_items:
            marks += [item["id"] for item in open_items]
            lines = ["Task %s \"%s\" is not done — %s. Open Definition-of-Done items:"
                     % (task["id"], util.truncate(task["title"], 60), clock.line(task))]
            for item in open_items[:8]:
                lines.append("- %s %s — %s" % (item["id"], item["text"], util.one_line(item["detail"], 220)))
            lines += [
                "Keep going: fix the first one. `harness dod check` runs the checks; when everything passes, "
                "`harness done --summary \"<one line: the outcome>\"`.",
                "Only a human can unblock it? `harness task block --reason \"<fact>\" --need \"<what only they "
                "can give>\"`, then you may stop. The human told you to stop or switch? Triage that message with "
                "`--kind stop`.",
            ]
            reasons.append("\n".join(lines))

    if not reasons:
        problems = _report_problems(run, cfg, stop_state)
        if problems:
            stop_state["lint_blocks"] = int(stop_state.get("lint_blocks") or 0) + 1
            state["stop"] = stop_state
            _save_session(run, state)
            journal.log("stop.block", project=run.project, why="report-shape")
            run.refuse("%s Rewrite your last message before you stop — it is not a pyramid:\n%s\n"
                       "Conclusion first, the key points in bold, the evidence after." % (
                           brief.MARK, "\n".join("- " + problem for problem in problems)))
            return
        state["stop"] = {}
        _save_session(run, state)
        return

    signature = util.digest("|".join(sorted(marks)))
    same = stop_state.get("signature") == signature
    idle = same and int(stop_state.get("tools", -1)) == int(state.get("tools") or 0)
    stop_state = {
        "signature": signature,
        "same": (int(stop_state.get("same") or 0) + 1) if same else 1,
        "idle": (int(stop_state.get("idle") or 0) + 1) if idle else 1,
        "tools": int(state.get("tools") or 0),
        "lint_blocks": int(stop_state.get("lint_blocks") or 0),
    }
    state["stop"] = stop_state
    _save_session(run, state)
    idle_limit = int(cfg["stop"].get("max_blocks_without_progress") or 3)
    same_limit = int(cfg["stop"].get("max_blocks_same_gaps") or 10)
    if stop_state["idle"] > idle_limit or stop_state["same"] > same_limit:
        _stall(run, task, marks)
        return
    journal.log("stop.block", project=run.project, task=task["id"] if task else "", open=sorted(marks))
    run.refuse("%s Do not stop here.\n%s" % (brief.MARK, "\n\n".join(reasons)))


def _stall(run: _Run, task, marks: list) -> None:
    """The same wall, again and again: stop pushing, tell the human."""
    why = "stopped %d times against the same open items: %s" % (
        int(_load_session(run)["stop"].get("same") or 0), ", ".join(sorted(marks)[:8]))
    if task is not None and task["state"] == "active":
        tasks.set_state(run.project, task, "stalled", why)
    journal.log("stop.stall", project=run.project, task=task["id"] if task else "", open=sorted(marks))
    notify.send("stalled", "Stalled: %s" % (task["title"] if task else "session"),
                "The agent %s.\nLook: harness board" % why,
                project=run.project, task=task["id"] if task else "", urgent=True)


def _report_problems(run: _Run, cfg: dict, stop_state: dict) -> list:
    rules = cfg["report"]
    if not rules.get("enforce_on_stop", True) or int(stop_state.get("lint_blocks") or 0) >= 1:
        return []
    message = run.payload.get("last_assistant_message")
    if not isinstance(message, str) or report.width(message) <= int(rules.get("lint_over_chars") or 800):
        return []
    return report.lint(message, rules)


def _pre_compact(run: _Run) -> None:
    if run.agent != "claude":
        return  # only Claude Code documents what a PreCompact hook's output does
    task = tasks.focused(run.project)
    keep = ["%s When you summarize this conversation, keep these verbatim:" % brief.MARK]
    if task is not None:
        from . import handoff
        keep.append("- the task id %s and its handoff path %s" % (
            task["id"], run.project.relative(handoff.path_for(run.project, task))))
        open_items = [item["id"] + " " + item["text"] for item in task["dod"] if item["status"] == "open"]
        if open_items:
            keep.append("- open acceptance items: " + "; ".join(open_items[:8]))
    waiting = [message["id"] for message in inbox.untriaged(run.project)]
    if waiting:
        keep.append("- untriaged human messages: " + ", ".join(waiting))
    asked = [request["id"] for request in auth.pending(run.project)]
    if asked:
        keep.append("- pending approval requests: " + ", ".join(asked))
    keep.append("- decisions the human made and corrections they gave, in their words")
    keep.append("After compaction: run `harness brief` and read the handoff before acting.")
    run.say("\n".join(keep))


def _session_end(run: _Run) -> None:
    auth.settle_native(run.session)
    state = _load_session(run)
    transcript = str(run.payload.get("transcript_path") or state.get("transcript") or "")
    kept = ""
    if transcript:
        name = re.sub(r"[^A-Za-z0-9._-]", "_", run.session or "session")[:80] + os.path.splitext(transcript)[1]
        kept = evidence.keep_file(run.project, transcript, name)
    state["ended"] = util.iso(util.now())
    state["kept"] = kept
    _save_session(run, state)
    journal.log("session.end", project=run.project, agent=run.agent, reason=str(run.payload.get("reason") or ""),
                transcript_kept=bool(kept))


_HANDLERS = {
    "session-start": _session_start, "prompt": _prompt, "pre-tool": _pre_tool, "post-tool": _post_tool,
    "stop": _stop, "pre-compact": _pre_compact, "session-end": _session_end,
}

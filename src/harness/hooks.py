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
Two events do not simply wave things on when harness itself breaks: the tool
gate still refuses whatever trips a built-in wire, and the stop gate says that
it could not check (a few times, then it tells the human and lets go).
"""
from __future__ import annotations

import json
import os
import re
import sys

from . import (auth, brief, clock, config, contract, evidence, inbox, journal, notify, paths, report, tasks,
               tripwires, util)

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


def _clean(value):
    """A payload as text that can be stored: JSON may carry lone surrogates, files may not."""
    if isinstance(value, str):
        try:
            value.encode("utf-8")
            return value
        except UnicodeEncodeError:
            return value.encode("utf-8", "replace").decode("utf-8")
    if isinstance(value, dict):
        return {_clean(key): _clean(item) for key, item in value.items()}
    if isinstance(value, list):
        return [_clean(item) for item in value]
    return value


def _adopted(directory):
    """The project at ``directory`` if it has adopted harness, read leniently; else None."""
    project = paths.find_project(directory)
    if project is None or not project.initialized:
        return None
    project.lenient = True  # a project file that does not parse means the accepted contract, not no contract
    return project


def main(event: str, agent: str = "auto", stream=None) -> int:
    """Run one hook. Never raises; returns the process exit code."""
    if os.environ.get("HARNESS_HOOKS", "").lower() in ("off", "0", "false"):
        return 0
    run = None
    previous = config.lenient(True)  # settings that do not parse mean the defaults, not hooks switched off
    try:
        try:
            raw = (stream or sys.stdin).read() if not (stream is None and sys.stdin.isatty()) else ""
            payload = _clean(json.loads(raw)) if raw.strip() else {}
            if not isinstance(payload, dict):
                payload = {}
            if event == "auto":
                event = _NATIVE_EVENTS.get(str(payload.get("hook_event_name", "")).lower(), "")
            if event not in EVENTS:
                return 0
            run = _Run(event, detect_agent(payload) if agent in ("", "auto") else agent, payload)
            if run.session:
                os.environ["HARNESS_SESSION"] = run.session
            if stream is None and event == "session-start" and not run.delegated:
                _quiet(auth.note_agent, run.session, run.agent)  # whatever directory the session is in
            if event == "pre-tool":
                _pre_tool(run)  # finds for itself where the action lands
            else:
                run.project = _adopted(run.cwd)
                if run.project is None:
                    return 0  # this repository has not adopted harness: stay out of the way
                _HANDLERS[event](run)
        except BaseException as exc:  # fail open — except where that would wave an irreversible action on
            if isinstance(exc, KeyboardInterrupt):
                return 0
            journal.hook_error(event, exc)
            try:
                if run is None or not _when_broken(run, exc):
                    return 0
            except BaseException as again:
                journal.hook_error(event, again)
                return 0
    finally:
        config.lenient(previous)
    if run.stdout:
        sys.stdout.write("\n".join(run.stdout) + "\n")
    if run.stderr:
        sys.stderr.write("\n".join(run.stderr) + "\n")
    return run.code


def _when_broken(run: _Run, error: BaseException) -> bool:
    """A hook failed. True when it still has something to say (a refusal); False to stay out of the way."""
    run.stdout, run.code = [], 0
    if run.event == "pre-tool":
        tool = str(run.payload.get("tool_name") or "")
        tool_input = run.payload.get("tool_input")
        command, path = auth.tool_fields(tool, tool_input)
        decision = auth.failsafe(tool, command, path, tool_input, run.cwd, error)
        if decision.action != auth.DENY:
            return False
        run.stderr = []
        run.refuse("%s Not run: %s" % (brief.MARK, decision.reason))
        return True
    if run.event == "stop" and run.project is not None and not run.delegated:
        run.stderr = []
        state = _load_session(run)
        _refuse_stop(run, state, None, [
            "harness could not check whether you may stop here (%s: %s). If you changed a file under .harness/, "
            "restore it (`git diff -- .harness`). Otherwise say plainly in your reply that the check itself failed; "
            "`harness doctor` shows the error." % (type(error).__name__, util.one_line(str(error), 200))],
            ["broken:" + type(error).__name__])
        return bool(run.stderr)
    return False


# --- per-session state ---------------------------------------------------------------------

def _session_file(run: _Run):
    name = re.sub(r"[^A-Za-z0-9._-]", "_", run.session or "no-session")[:80]
    return run.project.local_dir / "sessions" / (name + ".json")


def _load_session(run: _Run) -> dict:
    try:
        state = util.read_json(_session_file(run), {}) or {}
    except util.HarnessError:
        state = {}  # a damaged scratch file is not worth a failed hook
    if not isinstance(state, dict):
        state = {}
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
    for trouble in _troubles(run):
        run.say("%s Cannot read %s — until it is repaired, the last accepted settings (or the defaults) apply and "
                "nothing that needs an approval can run. Tell the human if it is not yours to fix." % (
                    brief.MARK, trouble))
    task = tasks.focused(run.project)
    verdict = contract.review(run.project, task["id"] if task else "", run.session)
    if verdict["state"] != "ok":
        run.say("%s Project contract: %s." % (brief.MARK, contract.describe(verdict)))


def _quiet(function, *args):
    """Housekeeping that must not fail the hook it rides on."""
    try:
        return function(*args)
    except Exception as exc:
        journal.hook_error("housekeeping", exc)
        return None


def _troubles(run: _Run, repairable_only: bool = False) -> list:
    """What harness cannot read, in words. The first two are files in the repository, which an agent can restore."""
    def of_project() -> str:
        run.project.config  # noqa: B018 - reading it is what finds the problem
        return run.project.problem

    probes = [of_project, lambda: tasks.focus_problem(run.project)]
    if not repairable_only:
        probes += [config.problem, auth.problem, lambda: "; ".join(auth.load_policy(run.project).problems[:2])
                   if any("policy.toml:" in text for text in auth.load_policy(run.project).problems) else ""]
    found = []
    for probe in probes:
        try:
            text = probe()
        except Exception as exc:
            text = "%s: %s" % (type(exc).__name__, exc)
        if text and text not in found:
            found.append(util.one_line(text, 240))
    return found


def _chat_refusal(run: _Run, alone: bool) -> str:
    """Why a line that looks like the human's decision is not taken as one, or ''."""
    setting = config.load_engineer()["auth"].get("chat_approval", True)
    if setting is False or str(setting).lower() in ("false", "off", "never", "no"):
        return ("Chat approval is switched off for this engineer: the human answers with `harness auth approve "
                "<id>` in their own terminal.")
    if run.driven:
        return "This session is driven by a program, so its prompts are not taken as the human's decisions."
    headless = os.environ.get("CLAUDE_CODE_ENTRYPOINT", "").startswith("sdk")
    if headless and not auth.relay_channel():
        return ("This is a headless session: a prompt here may come from a program, so it is not taken as the "
                "human's decision. They answer with `harness auth approve <id>` in a terminal.")
    if not alone:
        return ("A line in that message looks like an authorization answer, but an answer counts only as a message "
                "of its own. Nothing changed: ask the human to send `approve <request id>` (or `deny ...`) alone.")
    return ""


def _prompt(run: _Run) -> None:
    if run.delegated:
        return
    text = str(run.payload.get("prompt") or "")
    own = text.lstrip().startswith(brief.MARK)
    notes, record = [], None
    if not own and text.strip():
        decisions, alone = auth.chat_decisions(text)
        applied = False
        if decisions:
            refusal = _chat_refusal(run, alone)
            if refusal:
                notes.append(refusal)
            else:
                applied = True
                here = auth.project_key(run.project)
                for request_id, approve, mode in decisions:
                    try:
                        outcome = auth.decide(request_id, approve, "chat", once=mode == "once",
                                              always=mode == "always", within=here)
                    except util.HarnessError as exc:
                        notes.append("%s — nothing changed." % exc)
                        continue
                    if approve:
                        note = "The human approved %s: you may now do it (once) — run the same thing again." % request_id
                        if outcome["grant"]:
                            note += (" It is now a standing grant (%s): exactly this no longer asks."
                                     % outcome["grant"]["id"])
                        notes.append(note)
                    else:
                        notes.append("The human denied %s: do not do it; take another route." % request_id)
        record = inbox.add(run.project, text, session=run.session, source=run.agent)
        if record is not None and applied:
            inbox.triage(run.project, record["id"], "decision", note="authorization answer")
    # Native prompts that never ran by the time the human speaks again were not approved.
    _quiet(auth.settle_native, run.session)
    for trouble in _troubles(run):
        notes.append("Cannot read %s. Tell the human unless it is a file you changed and can restore." % trouble)
    state = _load_session(run)
    task = tasks.focused(run.project)
    mode = clock.status(task)["mode"] if task is not None else "open"
    announce = state.get("mode") != mode
    state["mode"] = mode
    state["stop"] = {}  # the human spoke: a new stretch of work begins
    _save_session(run, state)
    run.say(brief.prompt_line(run.project, record, notes, announce_mode=announce, session=run.session))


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


def _acting_in(run: _Run, segments, path: str):
    """The adopted project an action lands in: the session's own, or one a command steps into."""
    places = [run.cwd]
    for segment in segments:
        if segment.remote:
            continue
        directory = tripwires.git_command(segment)[2] or segment.cwd
        if directory and directory not in places:
            places.append(directory)
    if path:
        target = os.path.expanduser(path)
        if os.path.isabs(target):
            places.append(os.path.dirname(target))
    for place in places[:6]:
        project = _adopted(place)
        if project is not None:
            return project
    return None


def _pre_tool(run: _Run) -> None:
    tool = str(run.payload.get("tool_name") or "")
    tool_input = run.payload.get("tool_input")
    command, path = auth.tool_fields(tool, tool_input)
    if not (command or path or tool):
        return
    segments = auth.read(command, run.cwd)
    # The authority belongs to the engineer, not to a project: it is guarded in every directory.
    reason = auth.tamper_reason(tool, segments, path, tool_input)
    if reason:
        journal.log("auth.deny", rule="self-approval", what=util.one_line(command or path or tool, 200))
        run.refuse("%s Not run: %s" % (brief.MARK, reason))
        return
    run.project = _acting_in(run, segments, path)
    if run.project is None:
        return  # nothing this touches has adopted harness: stay out of the way
    preview = auth.inspect(run.project, tool, command, path, tool_input, run.cwd, segments)
    if preview.action == auth.ALLOW and not preview.grants:
        return  # the ordinary case: nothing irreversible, nothing to record
    task = tasks.focused(run.project)
    native = preview.action == auth.ASK and _native_prompt_ok(run)
    decision = auth.gate(run.project, tool, command, path, session=run.session,
                         task=task["id"] if task else "",
                         tool_use_id=str(run.payload.get("tool_use_id") or ""), native=native,
                         tool_input=tool_input, cwd=run.cwd, segments=segments, preview=preview)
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
                                        "Allowing it counts as an approval; three in a row of exactly this make "
                                        "it standing." % (decision.reason, decision.scenario, decision.scope)}}))
        return
    wait = clock.WAIT_BUDGET[clock.status(task)["mode"] if task else "open"]
    told = ("they have been notified" if request.get("notified") else
            "nobody has been notified (no notification channel is set up), so say in your reply that it is waiting")
    run.refuse("\n".join([
        "%s Not run: this cannot be undone — %s." % (brief.MARK, decision.reason.rstrip(". ")),
        "Request %s (scenario %s, scope %s) is waiting for the human; %s."
        % (request.get("id", "?"), decision.scenario, decision.scope, told),
        "They approve by sending `approve %s` as a message of its own in this chat, or `harness auth approve %s` "
        "in a terminal. Once approved, run exactly the same thing again." % (request.get("id", "?"),
                                                                           request.get("id", "?")),
        "Meanwhile continue with work that does not need it. "
        + ("Do not wait for the answer." if not wait else
           "`harness auth wait %s --timeout %s` blocks until they answer." % (request.get("id", "?"), util.human_delta(wait))),
        "If a route that can be undone gets the task done, take it and take the request back: "
        "`harness auth withdraw %s --why \"<what you did instead>\"`." % request.get("id", "?"),
        "Do not rephrase the command to get around this.",
    ]))


def _post_tool(run: _Run) -> None:
    outcome = _quiet(auth.confirm_native, str(run.payload.get("tool_use_id") or ""))
    state = _load_session(run)
    state["tools"] = int(state.get("tools") or 0) + 1
    _save_session(run, state)
    if outcome and outcome.get("grant"):
        run.say("%s That approval was the %s in a row: %s / %s is now a standing grant (%s)." % (
            brief.MARK, _ordinal(outcome["grant"]["after"]), outcome["grant"]["scenario"],
            outcome["grant"]["scope"], outcome["grant"]["id"]))


def _ordinal(number: int) -> str:
    return {1: "first", 2: "second", 3: "third"}.get(number, "%dth" % number)


def _in_hand(run: _Run):
    """The task this checkout is working on: the one in focus, else the only active one.

    A focus pointer that went missing must not make an unfinished task look like no task.
    """
    task = tasks.focused(run.project)
    if task is not None or tasks.get_focus(run.project):
        return task
    active = [other for other in tasks.all_tasks(run.project) if other.get("state") == "active"]
    return active[0] if len(active) == 1 else None


def _next_in_queue(run: _Run, task):
    """(runnable tasks, the first of them) when work is waiting and nothing is being worked on."""
    if task is not None and task["state"] == "active":
        return [], None
    spoken = [message for message in inbox.messages(run.project)
              if not run.session or message.get("session") in ("", run.session)]
    if spoken and spoken[-1].get("kind") == "stop":
        return [], None  # the last thing the human said here was to stop
    runnable = [other for other in tasks.all_tasks(run.project)
                if other.get("state") == "queued" or (other.get("state") == "paused" and not other.get("hold"))]
    runnable.sort(key=tasks.sort_key)
    return runnable, (runnable[0] if runnable else None)


def _stop(run: _Run) -> None:
    if run.delegated:
        return
    cfg = config.load_engineer()
    if not cfg["stop"].get("enforce", True):
        return
    _quiet(auth.settle_native, run.session)
    state = _load_session(run)
    stop_state = state.get("stop") or {}
    reasons, marks = [], []

    # What cannot be read is a reason in itself: a gate that cannot see says so, it does not open.
    for trouble in _troubles(run, repairable_only=True):
        marks.append("unreadable:" + util.digest(trouble, 8))
        reasons.append("harness cannot read %s\nRestore the file (`git diff -- .harness` shows what changed): until "
                       "then nothing here can be checked." % trouble)
    task = _in_hand(run)

    if cfg["inbox"].get("require_triage", True):
        waiting = inbox.untriaged(run.project, session=run.session or None)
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
    else:
        _quiet(contract.review, run.project, "", run.session)  # no task to hang it on: still ask the human

    if not reasons and cfg["stop"].get("advance_queue", True) and not stop_state.get("nudged"):
        runnable, first = _next_in_queue(run, task)
        if first is not None:
            stop_state["nudged"] = True
            state["stop"] = stop_state
            _save_session(run, state)
            journal.log("stop.block", project=run.project, why="queue", next=first["id"])
            waiting_on = ""
            if task is not None and task["state"] == "blocked":
                waiting_on = " %s waits for the human; that is no reason to idle." % task["id"]
            run.refuse(
                "%s %d task(s) are waiting in the queue and nothing is in hand.%s Next by priority: %s \"%s\" (%s, "
                "%s). Take it: `harness task focus %s`. Stop instead only if the human asked for no more than what "
                "you just did — then say so in your reply." % (
                    brief.MARK, len(runnable), waiting_on, first["id"], util.truncate(first["title"], 60),
                    tasks.priority(first), clock.line(first), first["id"]))
            return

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
        state["stop"] = {"nudged": True} if stop_state.get("nudged") else {}
        _save_session(run, state)
        return
    _refuse_stop(run, state, task, reasons, marks)


def _refuse_stop(run: _Run, state: dict, task, reasons: list, marks: list) -> None:
    """Refuse — unless this is the same wall again and again, which is where pushing ends and telling begins.

    The limits ([stop] max_blocks_without_progress, max_blocks_same_gaps) are the
    way out on purpose: an agent that cannot close its task must end up in front
    of the human as "stalled", not in a loop.
    """
    cfg = config.load_engineer()
    stop_state = state.get("stop") or {}
    signature = util.digest("|".join(sorted(marks)))
    same = stop_state.get("signature") == signature
    idle = same and int(stop_state.get("tools", -1)) == int(state.get("tools") or 0)
    stop_state = {
        "signature": signature,
        "same": (int(stop_state.get("same") or 0) + 1) if same else 1,
        "idle": (int(stop_state.get("idle") or 0) + 1) if idle else 1,
        "tools": int(state.get("tools") or 0),
        "lint_blocks": int(stop_state.get("lint_blocks") or 0),
        "nudged": bool(stop_state.get("nudged")),
    }
    state["stop"] = stop_state
    _save_session(run, state)
    idle_limit = int(cfg["stop"].get("max_blocks_without_progress") or 3)
    same_limit = int(cfg["stop"].get("max_blocks_same_gaps") or 10)
    if stop_state["idle"] > idle_limit or stop_state["same"] > same_limit:
        _stall(run, task, marks, stop_state["same"])
        return
    journal.log("stop.block", project=run.project, task=task["id"] if task else "", open=sorted(marks))
    run.refuse("%s Do not stop here.\n%s" % (brief.MARK, "\n\n".join(reasons)))


def _stall(run: _Run, task, marks: list, times: int) -> None:
    """The same wall, again and again: stop pushing, tell the human."""
    why = "stopped %d times against the same open items: %s" % (times, ", ".join(sorted(marks)[:8]))
    if task is not None and task["state"] == "active":
        _quiet(tasks.set_state, run.project, task, "stalled", why)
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

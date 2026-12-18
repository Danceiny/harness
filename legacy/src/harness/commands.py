"""The commands behind the CLI. Each takes the parsed arguments and returns an exit code."""
from __future__ import annotations

import json
import os
import re
import shlex
import subprocess
import sys
from pathlib import Path

from . import (__version__, auth, bootstrap, brief, clock, config, contract, doctor, evidence, handoff, hooks, inbox,
               integrations, journal, leases, loopx, memory, notify, openviking, paths, report, retro, route, shell,
               tasks, util)

EXIT_OK, EXIT_ERROR, EXIT_NOT_DONE = 0, 1, 2


def say(text: str = "") -> None:
    sys.stdout.write(text + "\n")


def _project(initialized: bool = True):
    return paths.require_project(initialized=initialized)


def _maybe_project():
    project = paths.find_project()
    return project if project is not None and project.initialized else None


def _task(project, args):
    return tasks.resolve(project, getattr(args, "task", "") or "")


def _human(action: str) -> str:
    """Who is answering. Raises when this process cannot be the human."""
    if os.environ.get("HARNESS_DELEGATED") == "1" or os.environ.get("HARNESS_DRIVEN") == "1":
        raise util.Refused("%s is the human's decision; an agent session cannot make it" % action)
    channel = auth.human_channel()
    if not channel:
        origin = auth.agent_origin()
        raise util.Refused(
            "%s is the human's decision: run it in your own terminal (%s). "
            "In a chat, send `approve <request id>` or `deny <request id>` as a message of its own instead."
            % (action, origin or "this process has no terminal"))
    return channel


def _is_agent() -> bool:
    return os.environ.get("HARNESS_DELEGATED") == "1" or os.environ.get("HARNESS_DRIVEN") == "1"


def _not_an_agent(action: str) -> None:
    """What an agent session may not do to harness itself. An installer without a terminal may: it is not an agent."""
    origin = "this is a delegated or driven session" if _is_agent() else auth.agent_origin()
    if origin:
        raise util.Refused("%s is the human's to do, in a terminal of their own (%s)." % (action, origin))


def _release(project, task: dict, args, action: str, own: bool = True) -> dict:
    """On whose word a task leaves the engineer's hands (or, cancelled, comes back into them).

    The stop gate holds an agent to the task in hand; a way to put the task down
    that needed nobody's word would be a way around the gate. So an agent names
    the human message that said so — a claim on the record, and the human is told.
    ``own`` lets an agent decide alone about a task that was its own idea and is not in hand.
    """
    cited = getattr(args, "said", "") or ""
    if cited:
        message = inbox.get(project, cited)
        if util.parse_iso(message["at"]) < util.parse_iso(task["created"]):
            raise util.HarnessError("%s was said before %s existed: it cannot be the reason the task stops now"
                                    % (cited, task["id"]))
        return {"by": "human", "from": cited, "text": util.one_line(message["text"], 120)}
    channel = "" if _is_agent() else auth.human_channel()
    if channel:
        return {"by": "human", "via": channel}
    if own and task["state"] != "active" and not task.get("origin"):
        return {"by": "agent"}  # its own idea, not in hand: its own to drop
    raise util.HarnessError(
        "%s is the human's call. If they said so, name their message: add `--from <message id>` (`harness inbox "
        "list --all`). Stuck on something only they can give? `harness task block --reason \"...\" --need "
        "\"...\"`. Finished? `harness done`. Other work meanwhile needs no switch: do it and close it with "
        "`harness done --task <id>`." % action)


def _tell_parked(project, task: dict, word: dict, verb: str, why: str) -> None:
    """A task was put down on the agent's reading of a message: show the human that reading."""
    journal.log("task.parked", project=project, task=task["id"], action=verb, by=word.get("by", ""),
                message=word.get("from", ""), why=why)
    if word.get("from"):
        notify.send("parked", "%s: %s" % (verb, task["title"]),
                    "The agent read your message %s (\"%s\") as the word to do this: %s\n"
                    "Not what you meant? `harness task focus %s` takes it up again."
                    % (word["from"], word.get("text", ""), why, task["id"]), project=project, task=task["id"])


# --- engineer and project -------------------------------------------------------------------

def cmd_setup(args) -> int:
    if args.force:
        _not_an_agent("Rewriting this engineer's settings")
    identity = {"id": args.id, "name": args.name, "role": args.role, "language": args.language, "bio": args.bio,
                "focus": [part.strip() for part in (args.focus or "").split(",") if part.strip()]}
    for line in bootstrap.setup(identity, force=args.force):
        say(line)
    engineer = config.load_engineer(refresh=True)["engineer"]
    say("")
    say("Engineer: %s" % brief.identity_line())
    say("Next: `harness integrate` wires it into the agent tools on this machine; "
        "`harness init` adopts a repository; `harness doctor` checks everything.")
    if _in_another_home():
        say(_OTHER_HOME_NOTE % {"home": paths.home()})
    journal.log("setup", engineer_id=engineer["id"])
    return EXIT_OK


def cmd_init(args) -> int:
    project = paths.find_project()
    if args.accept:
        return _accept_contract(project)
    root = project.root if project is not None else Path.cwd()
    for line in bootstrap.init(root, verify=args.verify or "", name=args.name or "", project_id=args.id or "",
                               local_state=args.local_state, force=args.force):
        say(line)
    # The engineer takes the contract as written now; from here on, loosening it is the human's call.
    verdict = contract.review(paths.require_project(root))
    if verdict["state"] in ("pending", "refused"):
        say("")
        say("Project contract: %s." % contract.describe(verdict))
    say("")
    say("Next: review .harness/project.toml, commit it, and start work with "
        "`harness task new \"<title>\" --due <when> --dod \"<acceptance>\"`.")
    return EXIT_OK


def _accept_contract(project) -> int:
    """`harness init --accept`: the human takes .harness/project.toml as it stands."""
    if project is None or not project.initialized:
        raise util.HarnessError("this directory is not an adopted repository: there is no contract to accept")
    channel = _human("Accepting a change to the project contract")
    changes = contract.accept(project, channel)
    contract.review(project)  # the question that was open, if any, is taken back
    if changes:
        say("Accepted. What this loosens:")
        for change in changes:
            say("  - %s" % change)
    else:
        say("Accepted: .harness/project.toml as it stands is the contract. Nothing was loosened.")
    return EXIT_OK


def cmd_integrate(args) -> int:
    project = paths.find_project()
    if project is not None and not project.initialized and args.scope in ("project", "local"):
        raise util.HarnessError("run `harness init` in this repository before a --scope %s integration" % args.scope)
    if args.list:
        for item in integrations.TOOLS:
            say("%-11s %-12s %s" % (item.name, "[" + item.level + "]", item.title))
            say("%-11s %-12s %s%s" % ("", "", item.summary, "" if item.present() else " (not found here)"))
        say("")
        for level, meaning in integrations.LEVELS.items():
            say("  %-12s %s" % (level, meaning))
        return EXIT_OK
    if args.remove and not args.dry_run:
        _not_an_agent("Unwiring harness from the agent tools")
    plans = integrations.plan(args.tools, args.scope or "", project)
    if not plans:
        say("No known agent tool was found on this machine. `harness integrate --list` shows what harness can wire in.")
        return EXIT_OK
    problems = 0
    for item, scope, actions in plans:
        say("%s [%s]%s" % (item.title, item.level, (" — scope: " + scope) if item.scopes else ""))
        if item.scopes and scope not in item.scopes:
            say("  nothing at --scope %s. %s is wired with: %s" % (scope, item.title, " or ".join(
                "`harness integrate %s --scope %s`" % (item.name, known) for known in item.scopes)))
        provided = "" if args.remove else item.provided(scope)
        if provided:
            say("  %s" % provided)
            actions = []
        states = [_state_for(action, args.remove) for action in actions]
        blocked = [action for action, state in zip(actions, states) if state == "blocked"]
        if args.dry_run:
            for action, state in zip(actions, states):
                if state == "blocked":
                    say("  %s: would be left alone — %s" % (action.title, action.problem))
                elif args.remove and state not in ("foreign", "n/a"):
                    say("  %s: %s" % (action.title, "would be removed" if action.removable() else "nothing to remove"))
                else:
                    say("  %s: %s" % (action.title, (_DRY_REMOVE if args.remove else _DRY_APPLY).get(state, state)))
        elif blocked and not args.remove:
            # Whole or not at all: a tool with its hooks in and its contract out looks wired and is not.
            for action in blocked:
                _problem(action.problem)
            say("  nothing was written for %s" % item.title)
            problems += len(blocked)
            continue
        else:
            for action, state in zip(actions, states):
                if state == "n/a":
                    continue  # e.g. no git exclusion outside git: "up to date" would claim one is there
                try:
                    if state == "blocked":
                        raise util.HarnessError(action.problem)
                    result = action.remove() if args.remove else action.apply()
                except (util.HarnessError, OSError) as exc:
                    _problem(str(exc))
                    problems += 1
                    continue
                say("  %s" % (result or ("%s: %s" % (action.title, "nothing to remove" if args.remove else "up to date"))))
        if not actions and not item.scopes:
            say("  %s" % item.summary)
        for fact in item.facts():
            say("  · %s" % fact)
        if not args.remove and not provided:
            for note in item.notes(scope):
                say("  note: %s" % note)
    if not args.remove and _in_another_home():
        say("")
        say(_OTHER_HOME_NOTE % {"home": paths.home()})
    if not args.dry_run:
        journal.log("integrate", tools=[item.name for item, _scope, _actions in plans], scope=args.scope or "default",
                    removed=bool(args.remove), problems=problems)
    if problems:
        sys.stderr.write("harness: %d file(s) were left as they are. Fix what is named above, then run `%s` again.\n"
                         % (problems, "harness integrate --remove" if args.remove else "harness integrate"))
        return EXIT_ERROR
    return EXIT_OK


_DRY_APPLY = {"ok": "up to date", "missing": "would be written", "outdated": "would be updated",
              "foreign": "left alone (not ours)", "n/a": "not applicable"}
_DRY_REMOVE = {"foreign": "left alone (not ours)", "n/a": "not applicable"}


def _state_for(action, removing: bool) -> str:
    """The action's state, or ``blocked`` (the reason in ``action.problem``) when its file cannot be read or written."""
    try:
        state = action.state()
        writes = action.removable() if removing else state in ("missing", "outdated")
        problem = action.obstacle() if writes else ""
    except util.HarnessError as exc:
        problem = str(exc)
    if problem:
        action.problem = problem
        return "blocked"
    return state


# Hooks name no engineer: the home in the agent's environment decides who a session is.
_OTHER_HOME_NOTE = ("This engineer lives at %(home)s, not in the default home. An agent session works as this "
                    "engineer only when the agent is started with HARNESS_HOME=%(home)s in its environment; "
                    "without it, sessions belong to the engineer in ~/.harness.")


def _in_another_home() -> bool:
    return paths.home().resolve() != (Path.home() / ".harness").resolve()


def _problem(text: str) -> None:
    sys.stderr.write("harness: %s\n" % text)


def cmd_doctor(args) -> int:
    result = doctor.run(paths.find_project())
    say("harness %s" % __version__)
    for line in result.lines:
        say(line)
    say("")
    say("%d failure(s), %d warning(s)." % (result.failures, result.warnings))
    return EXIT_ERROR if result.failures else EXIT_OK


def cmd_whoami(args) -> int:
    engineer = config.load_engineer()
    say(brief.identity_line())
    say("Home: %s%s" % (paths.home(), "" if config.engineer_exists() else " (not set up: `harness setup`)"))
    for tier, spec in sorted(engineer["tiers"].items()):
        say("Tier %s: %s / %s" % (tier, spec.get("agent"), spec.get("model") or "default"))
    policy = auth.load_policy(None)
    say("Authorization: %d standing grant(s); a grant after %s approvals in a row" % (
        len(auth.grants()), policy.auto_after or "no number of"))
    say("Memory: %d note(s), %d lesson(s)%s" % (
        len(memory.memories()), len(memory.lessons()),
        "; OpenViking: " + openviking.describe() if openviking.enabled() else ""))
    return EXIT_OK


def cmd_version(args) -> int:
    say("harness %s" % __version__)
    return EXIT_OK


# --- orientation ----------------------------------------------------------------------------

def cmd_brief(args) -> int:
    project = _maybe_project()
    if project is None:
        say("%s You are %s." % (brief.MARK, brief.identity_line()))
        say("This directory has not adopted harness: `harness init` in the repository.")
        return EXIT_OK
    say(brief.session_brief(project, source=args.source or ""))
    return EXIT_OK


def cmd_clock(args) -> int:
    project = _maybe_project()
    task = None
    if project is not None:
        task = tasks.resolve(project, args.task) if args.task else tasks.focused(project)
    say(clock.render(task, project))
    return EXIT_OK


def cmd_board(args) -> int:
    say(brief.board(_project()))
    return EXIT_OK


# --- tasks -----------------------------------------------------------------------------------

def _urgency(args):
    if getattr(args, "urgent", False):
        return True
    if getattr(args, "not_urgent", False):
        return False
    return None


def cmd_task_new(args) -> int:
    project = _project()
    origin = list(args.origin or [])
    for ident in origin:
        inbox.get(project, ident)  # fail before creating anything if the message does not exist
    task = tasks.create(project, args.title, goal=args.goal or "", due=args.due or "", urgent=_urgency(args),
                        important=not args.not_important, dod=args.dod or (), checks=args.check or (),
                        origin=origin, focus=False if args.no_focus else None)
    for ident in origin:
        inbox.triage(project, ident, "task", task=task["id"])
    state = clock.status(task)
    say("%s — %s" % (task["id"], task["title"]))
    say("  %s %s · %s" % (task["state"], tasks.priority(task), clock.line(task)))
    say("  handoff: %s" % project.relative(handoff.path_for(project, task)))
    if not task["dod"]:
        say("  acceptance: none yet — `harness dod add \"<what must be true>\" [--check \"<command>\"]`")
    else:
        for item in task["dod"]:
            say("  %s %s%s" % (item["id"], item["text"], (" — check: `%s`" % item["check"]) if item["check"] else ""))
    say("  %s mode: %s" % (state["mode"], clock.GUIDANCE[state["mode"]][0]))
    bound = loopx.binding(project)
    if bound.get("goal_id") and config.load_engineer()["loopx"].get("mirror", True) and loopx.executable():
        try:
            link = loopx.push(project, task)
            say("  LoopX: todo %s in goal %s" % (link["todo"], link["goal"]))
        except util.HarnessError as exc:
            say("  LoopX: not pushed (%s) — `harness loopx push` retries" % exc)
    return EXIT_OK


def cmd_task_list(args) -> int:
    project = _project()
    moment = util.now()
    listed = [task for task in tasks.all_tasks(project) if args.all or task["state"] in tasks.OPEN_STATES]
    listed.sort(key=lambda task: tasks.sort_key(task, moment))
    if args.json:
        say(json.dumps(listed, indent=2, ensure_ascii=False))
        return EXIT_OK
    focus = tasks.get_focus(project)
    if not listed:
        say("No %stasks. `harness task new \"<title>\"` starts one." % ("" if args.all else "open "))
    for task in listed:
        if task["state"] in tasks.OPEN_STATES:
            when = clock.due_phrase(clock.status(task, moment))
        else:
            when = "closed %s" % util.local_stamp(util.parse_iso(task["updated"]))[:10]
        say("%s %s [%s %s] %s — %s" % ("*" if task["id"] == focus else " ", task["id"], task["state"],
                                       tasks.priority(task, moment), when, task["title"]))
    return EXIT_OK


def cmd_task_show(args) -> int:
    project = _project()
    task = _task(project, args)
    if args.json:
        say(json.dumps(task, indent=2, ensure_ascii=False))
        return EXIT_OK
    say("%s — %s" % (task["id"], task["title"]))
    say("State: %s %s · %s" % (task["state"], tasks.priority(task), clock.line(task)))
    if task.get("goal"):
        say("Goal: %s" % task["goal"])
    if task.get("summary"):
        say("Conclusion: %s" % task["summary"])
    if task.get("blocked"):
        say("Blocked: %s — needs: %s" % (task["blocked"]["reason"], task["blocked"]["need"]))
    if task.get("origin"):
        say("From: %s" % ", ".join(task["origin"]))
    say("Handoff: %s" % project.relative(handoff.path_for(project, task)))
    say("Acceptance:")
    for item in task["dod"] or []:
        say("  %s [%s] %s%s" % (item["id"], item["status"], item["text"],
                                (" — check: `%s`" % item["check"]) if item["check"] else ""))
    if not task["dod"]:
        say("  none yet")
    link = loopx.link_of(task)
    if link:
        say("LoopX: todo %s in goal %s" % (link["todo"], link["goal"]))
    say("History:")
    for entry in (task.get("history") or [])[-8:]:
        say("  %s %s" % (entry["at"], entry["what"]))
    return EXIT_OK


def cmd_task_focus(args) -> int:
    project = _project()
    target = tasks.resolve(project, args.task)
    current = tasks.focused(project)
    reopen = ""
    if target["state"] == "cancelled":
        # Whoever cancelled it, bringing it back is the human's word: what they cancelled stays cancelled
        # unless they say otherwise, and what was cancelled on a misreading of them they can take back.
        word = _release(project, target, args, "Taking up %s again after it was cancelled" % target["id"], own=False)
        reopen = "the human said so in %s" % word["from"] if word.get("from") else "the human, at %s" % word["via"]
    if current is not None and current["id"] != target["id"] and current["state"] == "active":
        word = _release(project, current, args, "Putting %s down to take up another task" % current["id"])
        _tell_parked(project, current, word, "Set aside", "focus moved to %s" % target["id"])
    task = tasks.focus(project, target, reopen=reopen)
    say("In hand: %s — %s (%s)" % (task["id"], task["title"], clock.line(task)))
    say("Read the handoff first: %s" % project.relative(handoff.path_for(project, task)))
    return EXIT_OK


def cmd_task_pause(args) -> int:
    project = _project()
    task = _task(project, args)
    if task["state"] in ("done", "cancelled"):
        raise util.HarnessError("%s is already %s" % (task["id"], task["state"]))
    word = _release(project, task, args, "Pausing a task")
    tasks.set_state(project, task, "paused", args.why, hold={"by": word["by"], "from": word.get("from", "")})
    _tell_parked(project, task, word, "Paused", args.why)
    say("Paused %s: %s" % (task["id"], args.why))
    return EXIT_OK


def cmd_task_block(args) -> int:
    project = _project()
    task = _task(project, args)
    tasks.block(project, task, args.reason, args.need)
    told = notify.send("blocked", "Blocked: %s" % task["title"], "%s\nNeeds: %s" % (args.reason, args.need),
                       project=project, task=task["id"],
                       urgent=clock.status(task)["mode"] in ("blitz", "overdue", "sprint"))
    for line in tasks.commit_state(project, task, "block"):
        say(line)
    if told:
        say("Blocked %s. The human has been told what is needed: %s" % (task["id"], args.need))
    else:
        say("Blocked %s. Nobody was notified (no notification channel is set up): say in your reply what is "
            "needed — %s" % (task["id"], args.need))
    say("Take up other open work (`harness board`), or stop.")
    return EXIT_OK


def cmd_task_unblock(args) -> int:
    project = _project()
    task = _task(project, args)
    if task["state"] != "blocked":
        raise util.HarnessError("%s is %s, not blocked" % (task["id"], task["state"]))
    current = tasks.focused(project)
    if current is not None and current["id"] != task["id"] and current["state"] == "active":
        tasks.set_state(project, task, "queued", args.note or "unblocked")
        say("Unblocked %s — queued behind %s, which is in hand." % (task["id"], current["id"]))
        return EXIT_OK
    tasks.set_state(project, task, "active", args.note or "unblocked")
    tasks.set_focus(project, task["id"])
    say("Unblocked %s — in hand again (%s)." % (task["id"], clock.line(task)))
    return EXIT_OK


def cmd_task_cancel(args) -> int:
    project = _project()
    task = tasks.resolve(project, args.task)
    if task["state"] in ("done", "cancelled"):
        raise util.HarnessError("%s is already %s" % (task["id"], task["state"]))
    word = _release(project, task, args, "Cancelling a task")
    tasks.set_state(project, task, "cancelled", args.why)
    _tell_parked(project, task, word, "Cancelled", args.why)
    for line in tasks.commit_state(project, task, "cancel"):
        say(line)
    say("Cancelled %s: %s" % (task["id"], args.why))
    return EXIT_OK


def cmd_task_due(args) -> int:
    project = _project()
    task = _task(project, args)
    if args.when.lower() in ("none", "never", "-"):
        tasks.amend(project, task, "deadline removed", deadline=None)
    else:
        deadline = util.iso(util.parse_when(args.when))
        tasks.amend(project, task, "deadline set to %s" % deadline, deadline=deadline)
    say("%s — %s" % (task["id"], clock.line(task)))
    return EXIT_OK


def cmd_task_edit(args) -> int:
    project = _project()
    task = _task(project, args)
    fields, what = {}, []
    if args.title:
        fields["title"] = util.one_line(args.title, 160)
        what.append("title")
    if args.goal is not None:
        fields["goal"] = args.goal.strip()
        what.append("goal")
    urgency = _urgency(args)
    if urgency is not None:
        fields["urgent"] = urgency
        what.append("urgent=%s" % urgency)
    if args.important or args.not_important:
        fields["important"] = bool(args.important)
        what.append("important=%s" % bool(args.important))
    if not fields:
        raise util.HarnessError("nothing to change: pass --title, --goal, --urgent/--not-urgent or --important/--not-important")
    tasks.amend(project, task, "edited: " + ", ".join(what), **fields)
    say("%s — %s [%s]" % (task["id"], task["title"], tasks.priority(task)))
    return EXIT_OK


# --- Definition of Done ------------------------------------------------------------------------

_MARKS = {"pass": "PASS ", "fail": "FAIL ", "skip": "SKIP ", "waived": "WAIVE"}


def _print_dod(task: dict, results: list) -> None:
    say("Definition of Done — %s (%s)" % (task["id"], tasks.summarize(results)))
    width = max([len(result["id"]) for result in results] or [4])
    for result in results:
        line = "  %s %-*s  %s" % (_MARKS[result["status"]], width, result["id"], result["text"])
        if result["evidence"]:
            line += " [%s]" % result["evidence"]
        say(line)
        if result["detail"] and result["status"] != "pass":
            for index, part in enumerate(result["detail"].strip("\n").split("\n")):
                say("        %s%s" % ("" if index else "→ ", part))
        elif result["detail"] and result["status"] == "pass" and result["detail"].startswith(("cached", "attested")):
            say("        %s" % result["detail"])


def cmd_dod_list(args) -> int:
    project = _project()
    task = _task(project, args)
    terms = contract.in_force(project)
    say("Generic (every task): %s" % ", ".join(
        item_id for item_id, _text in tasks.BUILTIN_ITEMS if item_id not in terms["disable"]))
    extra = [item_id for item_id in terms["items"] if item_id not in terms["disable"]]
    if extra:
        say("Project: %s" % ", ".join(extra))
    say("Task %s:" % task["id"])
    for item in task["dod"]:
        say("  %s [%s] %s%s" % (item["id"], item["status"], item["text"],
                                (" — check: `%s`" % item["check"]) if item["check"] else " — attested by hand"))
    if not task["dod"]:
        say("  none yet — `harness dod add \"<what must be true>\" [--check \"<command>\"]`")
    return EXIT_OK


def cmd_dod_add(args) -> int:
    project = _project()
    task = _task(project, args)
    item = tasks.dod_add(project, task, args.text, args.check or "", args.when or ())
    say("%s %s%s" % (item["id"], item["text"], (" — check: `%s`" % item["check"]) if item["check"] else
                     " — no check command: it will need `harness dod attest %s --evidence ...`" % item["id"]))
    return EXIT_OK


def cmd_dod_rm(args) -> int:
    project = _project()
    task = _task(project, args)
    gone = tasks.dod_remove(project, task, args.item, args.why)
    say("Removed %s \"%s\" from %s: %s. The removal is on record and belongs in your final report."
        % (gone["id"], gone["text"], task["id"], gone["why"]))
    return EXIT_OK


def cmd_dod_waive(args) -> int:
    project = _project()
    task = _task(project, args)
    item = tasks.dod_waive(project, task, args.item, args.why)
    say("Waived %s: %s. The waiver is on record and belongs in your final report." % (item["id"], item["why"]))
    return EXIT_OK


def cmd_dod_attest(args) -> int:
    project = _project()
    task = _task(project, args)
    item = tasks.dod_attest(project, task, args.item, args.evidence)
    say("Attested %s at %s." % (item["id"], item.get("head") or "this tree"))
    return EXIT_OK


def _closed_verdict(args, task: dict) -> int:
    """A closed task is answered from its record: the tree has moved on since, the verdict has not."""
    done = task["state"] == "done"
    result = task.get("result") or {}
    if args.json:
        say(json.dumps({"task": task["id"], "done": done, "state": task["state"], "closed": task.get("closed"),
                        "head": result.get("head", ""), "results": result.get("items", [])},
                       indent=2, ensure_ascii=False))
    elif done:
        say("%s was closed at %s (%s): %s" % (task["id"], (result.get("head") or "?")[:12], task.get("closed") or "?",
                                             task.get("summary") or ""))
        for item in result.get("items", []):
            say("  %-6s %s%s" % (item["status"].upper(), item["id"],
                                 (" [%s]" % item["evidence"]) if item.get("evidence") else ""))
    else:
        say("%s was cancelled, not done." % task["id"])
    return EXIT_OK if done else EXIT_NOT_DONE


def cmd_dod_check(args) -> int:
    project = _project()
    task = _task(project, args)
    if task["state"] in ("done", "cancelled"):
        return _closed_verdict(args, task)
    results = tasks.evaluate(project, task, run=not args.no_run)
    open_items = tasks.gaps(results)
    journal.log("dod.check", project=project, task=task["id"], failing=[item["id"] for item in open_items])
    if args.json:
        say(json.dumps({"task": task["id"], "done": not open_items, "results": results}, indent=2, ensure_ascii=False))
    else:
        _print_dod(task, results)
        if open_items:
            say("")
            say("%d item(s) open. Fix the first, then check again." % len(open_items))
        else:
            say("")
            say("Everything passes. Close it: `harness done --summary \"<one line: the outcome>\"`.")
    return EXIT_NOT_DONE if open_items else EXIT_OK


def cmd_done(args) -> int:
    project = _project()
    task = _task(project, args)
    if task["state"] in ("done", "cancelled"):
        raise util.HarnessError("%s is already %s" % (task["id"], task["state"]))
    summary = util.one_line(args.summary, 200)
    if len(summary) < 8:
        raise util.HarnessError("--summary is the conclusion in one line: say what is now true")
    results = tasks.evaluate(project, task, run=True)
    open_items = tasks.gaps(results)
    journal.log("dod.check", project=project, task=task["id"], failing=[item["id"] for item in open_items])
    if open_items:
        _print_dod(task, results)
        say("")
        say("Not done: %d item(s) open. Nothing was closed." % len(open_items))
        return EXIT_NOT_DONE
    notes = ""
    try:
        notes = handoff.path_for(project, task).read_text(encoding="utf-8")
    except OSError:
        pass
    tasks.close(project, task, summary, results)
    synced = [] if args.no_sync or not project.config["sync"].get("auto_commit", True) else \
        tasks.commit_state(project, task, "close")
    # The commit the checks ran on: the same one the task record and the handoff name.
    head = (task.get("result") or {}).get("head") or ""
    say("DONE %s%s — %s" % (task["id"], (" @" + head[:12]) if head else "", summary))
    proof = [result["evidence"] for result in results if result["evidence"]]
    if proof:
        say("  evidence: %s" % ", ".join(dict.fromkeys(proof)))
    for result in results:
        if result["status"] == "waived":
            say("  waived: %s %s — %s" % (result["id"], result["text"], result["detail"]))
        elif result["status"] == "skip":
            say("  skipped: %s — %s" % (result["id"], result["detail"]))
    removed = ["%s %s — %s" % (gone["id"], gone["text"], gone["why"]) for gone in task.get("removed") or []]
    for line in removed:
        say("  removed: %s" % line)
    for line in synced:
        say("  %s" % line)
    if not synced and tasks.state_is_tracked(project):
        say("  the task record in %s is not committed yet: commit and push it with your change"
            % project.config["state"]["dir"])
    try:
        if openviking.enabled():
            openviking.capture_task(project, task, results, notes=_handoff_notes(notes))
            say("  case record sent to OpenViking")
    except util.HarnessError as exc:
        say("  OpenViking: case record not sent (%s)" % exc)
    reminder = loopx.reminder(task)
    if reminder:
        say("  %s" % reminder)
    waived = ["%s %s" % (result["id"], result["text"]) for result in results if result["status"] == "waived"]
    notify.send("done", "Done: %s" % task["title"], "\n".join(
        [summary, "Verified at %s; evidence: %s" % (head[:12] or "no commit", ", ".join(dict.fromkeys(proof)) or "none")]
        + (["Waived: %s" % "; ".join(waived)] if waived else [])
        + (["Removed from the acceptance: %s" % "; ".join(removed)] if removed else [])),
        project=project, task=task["id"])
    following = [other for other in tasks.all_tasks(project) if other["state"] in ("queued", "paused")]
    following.sort(key=tasks.sort_key)
    if following:
        say("Next by priority: %s — %s (`harness task focus %s`)" % (
            following[0]["id"], following[0]["title"], following[0]["id"]))
    say("Report it conclusion-first: `harness report --for lead` (or programmer, architect, quality, business ...).")
    return EXIT_OK


def _handoff_notes(text: str) -> str:
    """The human-written part of a handoff, without the managed block and the log."""
    body = handoff._META_BLOCK.sub("", text)
    body = body.split(handoff.LOG_HEADING, 1)[0]
    kept = [line for line in body.splitlines() if not (line.strip().startswith("_") and line.strip().endswith("_"))]
    return "\n".join(kept).strip()


def cmd_checkpoint(args) -> int:
    project = _project()
    task = _task(project, args)
    path = handoff.checkpoint(project, task, args.message)
    say("Noted in %s" % project.relative(path))
    if args.sync:
        for line in tasks.commit_state(project, task, "checkpoint"):
            say(line)
    return EXIT_OK


def cmd_handoff(args) -> int:
    project = _project()
    task = _task(project, args)
    path = handoff.refresh(project, task)
    if args.path:
        say(project.relative(path))
        return EXIT_OK
    if args.check:
        problems = handoff.check(project, task)
        if problems:
            for problem in problems:
                say("- " + problem)
            return EXIT_NOT_DONE
        say("The handoff is current and portable: %s" % project.relative(path))
        return EXIT_OK
    say(path.read_text(encoding="utf-8").rstrip("\n"))
    return EXIT_OK


def cmd_sync(args) -> int:
    project = _project()
    task = _task(project, args)
    if not tasks.state_is_tracked(project):
        say("Task state in %s is local to this checkout (ignored by git): nothing to sync." % project.config["state"]["dir"])
        return EXIT_OK
    handoff.refresh(project, task)
    lines = tasks.commit_state(project, task, "sync", push=not args.no_push)
    for line in lines or ["Nothing to commit: the task record and handoff are already in git."]:
        say(line)
    return EXIT_OK


# --- the human's messages ----------------------------------------------------------------------

def cmd_inbox_list(args) -> int:
    project = _project()
    listed = inbox.messages(project) if args.all else inbox.untriaged(project)
    if not listed:
        say("No %smessages." % ("" if args.all else "untriaged "))
    for message in listed[-(args.limit or 30):]:
        tag = "%s%s" % (message["kind"] or "NEW", (" → " + message["task"]) if message["task"] else "")
        say("%s %s [%s] %s" % (message["id"], message["at"], tag, util.one_line(message["text"], 100)))
        if message["note"]:
            say("      intent: %s" % message["note"])
    return EXIT_OK


def cmd_inbox_show(args) -> int:
    project = _project()
    message = inbox.get(project, args.id)
    say("%s — %s — %s%s" % (message["id"], message["at"], message["kind"] or "not triaged",
                            (" → " + message["task"]) if message["task"] else ""))
    if message["note"]:
        say("Intent: %s" % message["note"])
    say("")
    say(message["text"])
    return EXIT_OK


def cmd_inbox_triage(args) -> int:
    project = _project()
    linked = ""
    if args.task:
        linked = tasks.resolve(project, args.task)["id"]
    elif args.kind in ("change", "decision", "stop"):
        focus = tasks.focused(project)
        linked = focus["id"] if focus else ""
    for ident in args.ids:
        inbox.triage(project, ident, args.kind, task=linked, note=args.note or "")
        say("%s is %s%s" % (ident, args.kind, (" → " + linked) if linked else ""))
    if args.kind == "stop":
        focus = tasks.focused(project)
        if focus is not None and focus["state"] == "active":
            cited = args.ids[-1]
            why = "the human said to stop (%s)" % ", ".join(args.ids)
            tasks.set_state(project, focus, "paused", why, hold={"by": "human", "from": cited})
            _tell_parked(project, focus, {"by": "human", "from": cited,
                                          "text": util.one_line(inbox.get(project, cited)["text"], 120)}, "Paused", why)
            say("Paused %s. It stays on the board; `harness task focus %s` takes it up again." % (focus["id"], focus["id"]))
    elif args.kind == "task" and not args.task:
        say("A task needs a record: `harness task new \"<title>\" --from %s --due <when> --dod \"<acceptance>\"`"
            % args.ids[-1])
    elif args.kind == "change" and linked:
        say("Update the task to match: `harness dod add` / `harness task due` / `harness checkpoint -m \"scope changed: ...\"`")
    elif args.kind == "feedback":
        say("Feedback is worth keeping: `harness memory add --type feedback --from %s \"<the rule, in your words; "
            "why; when it applies>\"`" % args.ids[-1])
    return EXIT_OK


# --- authorization -------------------------------------------------------------------------------

def _request_line(request: dict) -> str:
    return "%s [%s] %s/%s — %s" % (request["id"], request["state"], request["scenario"], request["scope"],
                                   util.one_line(request["what"], 90))


def cmd_auth_list(args) -> int:
    project = _maybe_project()
    states = () if args.all else ("pending",)
    listed = auth.requests(None if args.everywhere else project, states)
    if not listed:
        say("No %srequests." % ("" if args.all else "pending "))
    for request in listed:
        say(_request_line(request))
    return EXIT_OK


def cmd_auth_show(args) -> int:
    request = auth.get_request(args.id)
    say(_request_line(request))
    say("Project: %s%s" % (auth.project_name(request["project"]),
                           ("  task: " + request["task"]) if request.get("task") else ""))
    if request.get("reason"):
        say("Why it asks: %s" % request["reason"])
    if request.get("command"):
        say("Command: %s" % request["command"])
    say("Asked: %s  (%s)" % (request["created"], request.get("origin", "")))
    if request.get("decided"):
        say("Answered: %s via %s%s" % (request["decided"], request.get("via") or "?", " (once)" if request.get("once") else ""))
    if request.get("note"):
        say("Note: %s" % request["note"])
    if request["state"] == "expired":
        say("Nobody answered in time. Still needed? Ask again; otherwise take the route that can be undone.")
    return auth.exit_code(request["state"])


def _approval_help(request: dict) -> None:
    say("Waiting for the human: %s" % _request_line(request))
    if not request.get("notified") and request.get("origin") != "native":
        say("  nobody was notified (no notification channel is set up): say in your reply that it is waiting")
    say("  approve: they send `approve %s` as a message of its own in the chat, or run `harness auth approve %s` "
        "in a terminal" % (request["id"], request["id"]))
    say("  then do exactly what was asked about; until then continue with work that does not need it")
    say("  `harness auth wait %s --timeout 15m` blocks until they answer" % request["id"])


def cmd_auth_request(args) -> int:
    project = _maybe_project()
    focus = tasks.focused(project) if project is not None else None
    label = (args.scope or "").strip()
    if label and (set(label) & set("*#") or len(label) > 80 or not re.search(r"\w", label)):
        raise util.HarnessError("--scope is a short name for what is targeted (a host, a recipient, a package), "
                                "without `*` or `#`. How wide an approval reaches is the human's to say.")
    request, status = auth.file_request(
        project, args.scenario, re.sub(r"\s+", "-", label), util.one_line(args.what, 300),
        command=args.command or "",
        origin="declared", task=args.task or (focus["id"] if focus else ""),
        session=os.environ.get("HARNESS_SESSION", ""))
    if status == "granted":
        say("Go: a standing grant (%s) covers %s/%s." % (request["grant"], request["scenario"], request["scope"]))
        return auth.EXIT_ALLOW
    if status == "approved":
        say("Go: the human approved this (%s). The approval is now used." % request["id"])
        return auth.EXIT_ALLOW
    if args.wait:
        request = auth.wait(request["id"], util.parse_duration(args.wait))
        return _report_wait(request)
    _approval_help(request)
    return auth.EXIT_ASK


def _report_wait(request: dict) -> int:
    if request["state"] == "approved":
        say("Approved: %s. Do it now." % request["id"])
    elif request["state"] in ("denied", "unconfirmed"):
        say("Denied: %s. Do not do it; take another route." % request["id"])
    elif request["state"] != "pending":
        say("%s is %s: there is no approval to act on. Ask again if it is still needed." % (request["id"], request["state"]))
    else:
        say("Still waiting: %s. Continue with other work or take the route that can be undone." % request["id"])
    return auth.exit_code(request["state"])


def cmd_auth_wait(args) -> int:
    return _report_wait(auth.wait(args.id, util.parse_duration(args.timeout)))


def _announce(outcome: dict) -> None:
    request, grant = outcome["request"], outcome["grant"]
    if grant:
        say("Standing grant %s: %s / %s in project %s no longer asks (%s). It covers exactly this, nothing wider:"
            % (grant["id"], grant["scenario"], grant["scope"], auth.project_name(grant["project"]), grant["note"]))
        say("  %s" % util.one_line(grant.get("what", ""), 160))
        say("Revoke: `harness auth revoke %s`." % grant["id"])
    elif outcome["threshold"] and not request.get("once"):
        say("%d of %d approvals in a row of exactly this (%s / %s); at %d it becomes a standing grant (approve "
            "with --once to keep it out of the count)." % (outcome["streak"], outcome["threshold"],
                                                         request["scenario"], request["scope"], outcome["threshold"]))


def cmd_auth_approve(args) -> int:
    via = _human("Approving")
    if args.once and args.always:
        raise util.HarnessError("--once and --always contradict each other")
    outcome = auth.decide(args.id, True, via, once=args.once, note=args.note or "", always=args.always)
    say("Approved %s — %s" % (args.id, util.one_line(outcome["request"]["what"], 100)))
    _announce(outcome)
    return EXIT_OK


def cmd_auth_deny(args) -> int:
    via = _human("Denying")
    outcome = auth.decide(args.id, False, via, note=args.note or "")
    say("Denied %s — %s" % (args.id, util.one_line(outcome["request"]["what"], 100)))
    return EXIT_OK


def cmd_auth_withdraw(args) -> int:
    request = auth.withdraw(args.id, args.why)
    say("Withdrawn %s — %s" % (args.id, util.one_line(request["what"], 100)))
    say("Record the route you took in the handoff: `harness checkpoint -m \"...\"`.")
    return EXIT_OK


def cmd_auth_grants(args) -> int:
    listed = auth.grants()
    if not listed:
        say("No standing grants. They appear after %s approvals in a row of exactly the same thing, or with "
            "`harness auth grant`." % (auth.load_policy(None).auto_after or "no number of"))
    for grant in listed:
        reach = {"manual": "everything under this scope", "auto": "exactly this", "human": "exactly this"}.get(
            grant.get("source"), "exactly this")
        say("%s %s/%s project=%s [%s: %s] used %s time(s)%s%s" % (
            grant["id"], grant["scenario"], grant.get("scope", "*"), auth.project_name(grant.get("project", "*")),
            grant.get("source"), reach, grant.get("uses") or 0, (" — " + grant["note"]) if grant.get("note") else "",
            (" — expires " + grant["expires"]) if grant.get("expires") else ""))
        if grant.get("what"):
            say("      %s" % util.one_line(grant["what"], 160))
    pending = auth.streaks()
    for key, count in sorted(pending.items()):
        scenario, project_id, scope = key.split("|", 2)
        say("   in progress: %s/%s project=%s — %d approval(s) in a row" % (
            scenario, scope, auth.project_name(project_id), count))
    return EXIT_OK


def cmd_auth_grant(args) -> int:
    _human("Granting")
    project = _maybe_project()
    expires = util.iso(util.parse_when(args.expires)) if args.expires else ""
    if args.like:
        if args.scenario or args.scope or args.project or args.all_projects:
            raise util.HarnessError("--like copies what one request asked for; it takes no scenario, --scope or "
                                    "--project")
        grant = auth.add_grant("", "", "", note=args.note or "", expires=expires, like=args.like)
    else:
        if not args.scenario:
            raise util.HarnessError("name the scenario (`harness auth policy` lists them), or copy a request "
                                    "with --like <request id>")
        if args.all_projects:
            where = auth.WILDCARD
        elif args.project:
            where = args.project  # a project by name: every checkout that calls itself that
        elif project is not None:
            where = auth.project_key(project)
        else:
            raise util.HarnessError("this directory is not an adopted repository: say where the grant holds with "
                                    "--project <id> or --all-projects")
        grant = auth.add_grant(args.scenario, args.scope or auth.WILDCARD, where, note=args.note or "",
                               expires=expires)
    say("Standing grant %s: %s/%s project=%s%s" % (grant["id"], grant["scenario"], grant["scope"],
                                                   auth.project_name(grant["project"]),
                                                   (" until " + expires) if expires else ""))
    if grant.get("source") == "manual":
        say("It covers everything filed under that scope — `harness auth grants` shows what has used it.")
    return EXIT_OK


def cmd_auth_revoke(args) -> int:
    _human("Revoking")
    grant = auth.revoke(args.id)
    say("Revoked %s (%s/%s): it asks again from now on." % (grant["id"], grant["scenario"], grant["scope"]))
    return EXIT_OK


def cmd_auth_policy(args) -> int:
    if args.edit:
        _human("Editing the policy")
        path = paths.policy_file()
        if not path.is_file():
            util.atomic_write(path, auth.POLICY_TEMPLATE, mode=0o600)
        editor = os.environ.get("VISUAL") or os.environ.get("EDITOR") or "vi"
        code = subprocess.call(shlex.split(editor) + [str(path)])
        policy = auth.load_policy(_maybe_project(), refresh=True)
        for problem in policy.problems:
            say("problem: %s" % problem)
        return code
    policy = auth.load_policy(_maybe_project(), refresh=True)
    say("What can be undone is never asked about. Scenarios that are:")
    for name in sorted(policy.scenarios):
        scenario = policy.scenarios[name]
        threshold, mode = policy.threshold(name), policy.mode(name)
        outcome = {auth.DENY: "never allowed", auth.ALLOW: "never asked"}.get(
            mode, ("standing after %d approvals" % threshold) if threshold else "always asks")
        say("  %-17s %-5s %s — %s" % (name, mode, scenario.get("title", ""), outcome))
    say("Tripwires (a command must be covered for every one it trips; a standing grant made by counting covers "
        "the same command, the same target or the whole rule, as marked):")
    for rule in policy.rules:
        effect = auth.effect_of(policy, rule)
        scope = "" if rule.decision == auth.ALLOW else "scope=%s per %s" % (rule.scope, rule.standing)
        say("  %-38s %-17s %-6s %s  [%s]" % (rule.id, rule.scenario or "-", effect, scope, rule.source))
    for problem in policy.problems:
        say("problem: %s" % problem)
    say("Tune it: `harness auth policy --edit` (%s)." % paths.policy_file())
    return EXIT_OK


def cmd_auth_check(args) -> int:
    words = list(args.command or [])
    if words[:1] == ["--"]:
        words = words[1:]
    # One argument is a command line as it would be typed; several are the words of one command.
    command = words[0] if len(words) == 1 else " ".join(shell.quote(word) for word in words)
    if not command and not args.path and not args.tool:
        raise util.HarnessError("give a command after `--`, or --tool / --path")
    project = _maybe_project()
    config.lenient(True)  # a settings file that does not parse must not turn "would this ask?" into an error
    if project is not None:
        project.lenient = True
    decision = auth.inspect(project, args.tool or "", command, args.path or "", cwd=os.getcwd())
    for trouble in ([project.problem] if project is not None and project.problem else []) + [config.problem()]:
        if trouble:
            sys.stderr.write("harness: cannot read %s — the accepted contract or the defaults were used\n" % trouble)
    if args.json:
        say(json.dumps(decision.as_dict(), indent=2))
    elif decision.action == auth.ALLOW:
        say("allow — %s" % (decision.reason or "nothing irreversible detected: no approval needed"))
    elif decision.action == auth.ASK:
        say("ask — %s (scenario %s, scope %s, rule %s)" % (decision.reason, decision.scenario, decision.scope, decision.rule))
    else:
        say("deny — %s" % decision.reason)
    return {auth.ALLOW: auth.EXIT_ALLOW, auth.ASK: auth.EXIT_ASK, auth.DENY: auth.EXIT_DENY}[decision.action]


# --- verification and evidence ---------------------------------------------------------------------

def cmd_verify(args) -> int:
    project = _project()
    task = None
    if args.task or tasks.get_focus(project):
        try:
            task = _task(project, args)
        except util.HarnessError:
            task = None
    result = tasks.run_verify(project, task)
    say("%s verify [%s] %s" % (_MARKS[result["status"]].strip(), result["evidence"], result["detail"].split("\n")[0]))
    if result["status"] != "pass":
        rest = result["detail"].split("\n", 1)[1:]  # the first line is already on the line above
        if rest and rest[0].strip():
            say(rest[0])
        return EXIT_NOT_DONE
    return EXIT_OK


def cmd_prove(args) -> int:
    project = _project()
    command = list(args.command or [])
    if command and command[0] == "--":
        command = command[1:]
    if not command:
        raise util.HarnessError("give the command after `--`: harness prove -- <command> [args]")
    focus = tasks.get_focus(project)
    meta = evidence.run_recorded(
        project, command[0] if len(command) == 1 else command, label=args.label or "", task_id=args.task or focus,
        timeout=(args.timeout * 60) if args.timeout else None, artifacts=args.artifact or (), stream=True)
    say("")
    say(evidence.receipt(meta))
    return meta["exit_code"] if 0 <= meta["exit_code"] <= 255 else EXIT_ERROR


def cmd_evidence_list(args) -> int:
    project = _project()
    listed = evidence.entries(project, limit=args.limit or 20, task_id=args.task or "")
    if not listed:
        say("No evidence recorded yet. `harness verify` and `harness prove -- <command>` record it.")
    for entry in listed:
        say("%s %s exit=%s %ss @%s %s — %s" % (entry["id"], entry.get("at"), entry.get("exit_code"),
                                              entry.get("duration_s"), entry.get("head") or "-",
                                              entry.get("label") or "", entry.get("command")))
    return EXIT_OK


def cmd_evidence_show(args) -> int:
    project = _project()
    meta = evidence.load(project, args.id)
    say(evidence.receipt(meta))
    for key in ("label", "task", "cwd", "started", "branch", "engineer", "platform"):
        if meta.get(key):
            say("%s: %s" % (key, meta[key]))
    if meta.get("artifacts"):
        say("artifacts: %s" % ", ".join(meta["artifacts"]))
    say("kept in: %s" % meta["path"])
    log = Path(meta["path"], "output.log")
    say("")
    if args.log:
        try:
            say(log.read_text(encoding="utf-8", errors="replace").rstrip("\n"))
        except OSError as exc:
            say("(no log: %s)" % exc)
    else:
        shown = evidence.tail(log, evidence.TAIL_LINES_FAIL)
        say(shown if shown else "(the command printed nothing)")
        say("(the end of the output; `harness evidence show %s --log` prints all of it)" % meta["id"])
    return EXIT_OK


# --- the organization's operations -------------------------------------------------------------------

def _tools(project) -> dict:
    found = {}
    for name, spec in (config.load_engineer().get("tools") or {}).items():
        if isinstance(spec, dict) and spec.get("run"):
            found[name] = dict(spec, source="engineer")
    if project is not None:
        for name, spec in (project.config.get("tools") or {}).items():
            if isinstance(spec, dict) and spec.get("run"):
                found[name] = dict(spec, source="project")
    return found


def cmd_tools(args) -> int:
    project = _maybe_project()
    found = _tools(project)
    if not found:
        say("No operations registered. Add them to .harness/project.toml (or engineer.toml):")
        say("  [tools.deploy-staging]")
        say("  run = \"make deploy-staging\"")
        say("  about = \"Deploy the current commit to staging\"")
        return EXIT_OK
    width = max(len(name) for name in found)
    for name in sorted(found):
        spec = found[name]
        gate = (" [needs approval: %s]" % spec["scenario"]) if spec.get("scenario") else ""
        say("%-*s  %s%s" % (width, name, spec.get("about") or spec["run"], gate))
        say("%-*s  $ %s" % (width, "", spec["run"]))
    say("")
    say("Run one with `harness x <name> [args]`: it is authorized, recorded as evidence, and returns its exit code.")
    return EXIT_OK


def cmd_x(args) -> int:
    project = _project()
    found = _tools(project)
    if args.name not in found:
        raise util.HarnessError("no operation named %r (see `harness tools`)" % args.name)
    spec = found[args.name]
    extra = list(args.args or [])
    if extra and extra[0] == "--":
        extra = extra[1:]
    command = str(spec["run"]) + ("".join(" " + shlex.quote(part) for part in extra))
    focus = tasks.get_focus(project)
    if spec.get("scenario"):
        request, status = auth.file_request(
            project, str(spec["scenario"]), str(spec.get("scope") or args.name),
            util.one_line(spec.get("about") or command, 200), command=command, rule="tool:" + args.name,
            origin="declared", task=focus, session=os.environ.get("HARNESS_SESSION", ""))
        if status == "pending":
            if auth.human_channel() == "tty" and not os.environ.get("HARNESS_DELEGATED"):
                answer = input("This cannot be undone (%s / %s): %s\nApprove? [y/N/once] " % (
                    request["scenario"], request["scope"], command)).strip().lower()
                if answer in ("y", "yes", "once"):
                    _announce(auth.decide(request["id"], True, "tty", once=answer == "once"))
                    auth.file_request(project, request["scenario"], request["scope"], request["what"], command=command)
                else:
                    auth.decide(request["id"], False, "tty")
                    say("Not run.")
                    return auth.EXIT_DENY
            else:
                _approval_help(request)
                return auth.EXIT_ASK
    else:
        decision = auth.gate(project, tool="x:" + args.name, command=command, task=focus,
                             session=os.environ.get("HARNESS_SESSION", ""))
        if decision.action == auth.DENY:
            say("Not run: %s" % decision.reason)
            return auth.EXIT_DENY
        if decision.action == auth.ASK:
            _approval_help(decision.request)
            return auth.EXIT_ASK
    timeout = spec.get("timeout_minutes")
    meta = evidence.run_recorded(project, command, label="x-" + args.name, task_id=focus,
                                 timeout=(float(timeout) * 60) if timeout else None, stream=True)
    say("")
    say(evidence.receipt(meta))
    return meta["exit_code"] if 0 <= meta["exit_code"] <= 255 else EXIT_ERROR


# --- models ------------------------------------------------------------------------------------------

def cmd_route(args) -> int:
    if args.role:
        target = route.resolve(args.role)
        say("%s → %s tier → %s / %s%s" % (args.role, target["tier"], target["agent"], target["model"] or "default",
                                          "" if route.runner_available(target["agent"]) else "  (runner not on PATH)"))
        if target["role"] in route.ROLE_BRIEFS:
            say(route.ROLE_BRIEFS[target["role"]])
        return EXIT_OK
    say("Think with the flagship, do with the flash tier.")
    for tier, spec in sorted(route.tiers().items()):
        agent = str(spec.get("agent") or "claude")
        say("  tier %-9s %s / %s%s" % (tier, agent, spec.get("model") or "default",
                                       "" if route.runner_available(agent) else "  (runner not on PATH)"))
    for role, tier in sorted(route.roles().items(), key=lambda pair: (pair[1], pair[0])):
        say("  role %-9s → %-9s %s" % (role, tier, route.ROLE_BRIEFS.get(role, "")))
    for item in integrations.TOOLS:
        if item.name == "claude":
            for fact in item.facts():
                say("  %s" % fact)
    say("Hand work down: `harness delegate --role coder \"<instruction>\"`. Hold a loop: `harness drive`.")
    return EXIT_OK


def cmd_delegate(args) -> int:
    project = _project()
    task = _task(project, args)
    instruction = " ".join(args.instruction).strip()
    if not instruction:
        raise util.HarnessError("say what to do: harness delegate --role coder \"<one bounded instruction>\"")
    outcome = route.delegate(project, task, args.role, instruction, dry_run=args.dry_run,
                             timeout_minutes=args.timeout, echo=not args.quiet)
    if args.dry_run:
        say("Would run on the %s tier (%s / %s):" % (outcome["target"]["tier"], outcome["target"]["agent"],
                                                    outcome["target"]["model"] or "default"))
        say("  $ %s" % " ".join(shlex.quote(part) if part != outcome["prompt"] else "<work order>"
                                for part in outcome["argv"]))
        say("")
        say(outcome["prompt"])
        return EXIT_OK
    say("")
    say(evidence.receipt(outcome))
    if args.quiet:
        say(outcome["tail"])
    say("Review what came back before you rely on it: the worker's RESULT is a claim, not a proof.")
    return outcome["exit_code"] if 0 <= outcome["exit_code"] <= 255 else EXIT_ERROR


def cmd_drive(args) -> int:
    project = _project()
    task = _task(project, args)
    outcome = route.drive(project, task, role=args.role, max_iterations=args.max_iterations,
                          time_limit=args.time_limit or "", echo=not args.quiet, say=say)
    say("")
    say("%s is %s after %d pass(es)%s." % (task["id"], outcome["state"], outcome["iterations"],
                                         (" — " + outcome["reason"]) if outcome["reason"] else ""))
    if outcome["evidence"]:
        say("Transcripts: %s" % ", ".join(outcome["evidence"]))
    return EXIT_OK if outcome["state"] == "done" else EXIT_NOT_DONE


# --- reports, playbooks, templates ------------------------------------------------------------------

def cmd_report(args) -> int:
    if args.action not in ("", "lint"):
        raise util.HarnessError("`harness report --for <audience>` prints a skeleton; `harness report lint <file>` "
                                "checks a draft (got %r)" % args.action)
    if args.action == "lint":
        text = sys.stdin.read() if not args.file or args.file == "-" else Path(args.file).read_text(encoding="utf-8")
        budget = None
        if args.audience:
            budget = report.AUDIENCES[report.audience(args.audience)][2]
        problems = report.lint(text, budget=budget)
        if problems:
            for problem in problems:
                say("- " + problem)
            return EXIT_NOT_DONE
        say("A pyramid: conclusion first, key points marked, inside the budget.")
        return EXIT_OK
    if not args.audience:
        say("Who reads it decides what goes in. `harness report --for <audience>`:")
        for name, (who, need, budget, _sections) in report.AUDIENCES.items():
            say("  %-15s %s — %s (≤ %d characters)" % (name, who, need, budget))
        say("Check any text with `harness report lint <file>`.")
        return EXIT_OK
    project = _maybe_project()
    task, results = None, None
    if project is not None:
        try:
            task = _task(project, args)
            results = tasks.evaluate(project, task, run=False)
        except util.HarnessError:
            task = None
    say(report.skeleton(args.audience, project, task, results))
    return EXIT_OK


def _front_matter(text: str) -> tuple:
    meta = {}
    if text.startswith("---\n"):
        head, separator, rest = text[4:].partition("\n---")
        if separator:
            for line in head.splitlines():
                key, colon, value = line.partition(":")
                if colon:
                    meta[key.strip()] = value.strip().strip("\"'")
            return meta, rest.lstrip("\n")
    return meta, text


def _documents(kind: str) -> dict:
    directory = paths.DATA / kind
    return {path.stem: path for path in sorted(directory.glob("*.md"))} if directory.is_dir() else {}


def cmd_playbook(args) -> int:
    found = _documents("playbooks")
    if not args.name:
        say("Engineering playbooks — load the one that fits before you start (`harness playbook <name>`):")
        for name, path in found.items():
            meta, _body = _front_matter(path.read_text(encoding="utf-8"))
            say("  %-24s %s" % (name, meta.get("title", "")))
            if meta.get("load_when"):
                say("  %-24s when: %s" % ("", util.truncate(meta["load_when"], 110)))
        return EXIT_OK
    matches = [name for name in found if name == args.name] or [name for name in found if args.name in name]
    if len(matches) != 1:
        raise util.HarnessError("no playbook %r (have: %s)" % (args.name, ", ".join(found)))
    _meta, body = _front_matter(found[matches[0]].read_text(encoding="utf-8"))
    say(body.rstrip("\n"))
    return EXIT_OK


def cmd_template(args) -> int:
    found = _documents("templates")
    if not args.name:
        say("Templates (`harness template <name>`):")
        for name, path in found.items():
            first = path.read_text(encoding="utf-8").splitlines()[0].lstrip("# ").strip()
            say("  %-14s %s" % (name, first))
        return EXIT_OK
    if args.name not in found:
        raise util.HarnessError("no template %r (have: %s)" % (args.name, ", ".join(found)))
    say(found[args.name].read_text(encoding="utf-8").rstrip("\n"))
    return EXIT_OK


# --- memory and lessons --------------------------------------------------------------------------------

def cmd_memory_add(args) -> int:
    project = _maybe_project()
    text = " ".join(args.text).strip()
    source = ""
    if args.origin:
        if project is None:
            raise util.HarnessError("--from needs a project (the message log is per project)")
        message = inbox.get(project, args.origin)
        source = message["id"]
        if not text:
            text = message["text"]
    project_id = memory.EVERYWHERE if args.everywhere or project is None else project.id
    meta = memory.remember(text, kind=args.type, name=args.name or "", project_id=project_id, source=source)
    say("Remembered as %s (%s, %s)%s" % (meta["name"], meta["type"],
                                         "everywhere" if meta["project"] == memory.EVERYWHERE else meta["project"],
                                         (" — " + meta["mirror"]) if meta.get("mirror") else ""))
    return EXIT_OK


def cmd_memory_list(args) -> int:
    project = _maybe_project()
    listed = memory.memories(None if args.all or project is None else project.id, kind=args.type or "")
    if not listed:
        say("Nothing remembered yet. `harness memory add --type feedback \"<rule; why; when>\"`")
    for meta in listed:
        say("%-28s %-9s %-10s %s" % (meta["name"], meta["type"],
                                     "*" if meta["project"] == memory.EVERYWHERE else util.truncate(meta["project"], 10),
                                     util.one_line(meta["text"], 90)))
    return EXIT_OK


def cmd_memory_show(args) -> int:
    meta = memory.recall(args.name)
    say("%s — %s — %s — updated %s%s" % (meta["name"], meta["type"], meta["project"], meta["updated"],
                                        (" — from " + meta["source"]) if meta.get("source") else ""))
    say("")
    say(meta["text"])
    return EXIT_OK


def cmd_memory_rm(args) -> int:
    memory.forget(args.name)
    say("Forgot %s." % args.name)
    return EXIT_OK


def cmd_memory_search(args) -> int:
    project = _maybe_project()
    query = " ".join(args.query).strip()
    found = memory.search(query, None if project is None else project.id)
    for meta in found[:args.limit]:
        say("%s [%s] %s" % (meta["name"], meta["type"], util.one_line(meta["text"], 160)))
    remote = []
    if openviking.enabled():
        try:
            remote = openviking.find(query, limit=args.limit)
        except util.HarnessError as exc:
            say("(OpenViking: %s)" % exc)
        for hit in remote:
            score = (" %.2f" % hit["score"]) if isinstance(hit["score"], (int, float)) else ""
            say("OpenViking %s%s %s — %s" % (hit["kind"], score, hit["uri"], hit["abstract"]))
    if not found and not remote:
        say("Nothing matches %r." % query)
    return EXIT_OK


def cmd_lesson_add(args) -> int:
    project = _maybe_project()
    project_id = memory.EVERYWHERE if args.everywhere or project is None else project.id
    focus = tasks.get_focus(project) if project is not None else ""
    lesson, recurred = memory.learn(" ".join(args.text or []), project_id=project_id, same=args.same or "", task=focus)
    if recurred:
        say("%s came back (seen %d times): a lesson that returns becomes a check." % (lesson["id"], lesson["count"]))
        say("  `harness lesson promote %s --check \"<command that fails when it happens>\"`" % lesson["id"])
    else:
        say("%s noted. If it happens again: `harness lesson add --same %s`." % (lesson["id"], lesson["id"]))
    return EXIT_OK


def cmd_lesson_list(args) -> int:
    project = _maybe_project()
    listed = memory.lessons(None if args.all or project is None else project.id)
    if not listed:
        say("No lessons yet. `harness lesson add \"<what went wrong; the rule that prevents it>\"`")
    for lesson in listed:
        state = ("check: " + lesson["promoted"]) if lesson["promoted"] else ("seen %d×" % lesson["count"])
        say("%-5s %-16s %s" % (lesson["id"], state, lesson["text"]))
    return EXIT_OK


def cmd_lesson_promote(args) -> int:
    project = _project()
    item = memory.promote(project, args.id, args.check, item_id=args.item or "", text=args.text or "",
                          when=args.when or ())
    say("%s is now the Definition-of-Done item `%s` in %s: `%s`" % (
        args.id, item["id"], project.relative(project.config_path), item["run"]))
    say("Commit the project contract so every engineer here runs the check.")
    return EXIT_OK


def cmd_lesson_rm(args) -> int:
    memory.unlearn(args.id)
    say("Removed %s." % args.id)
    return EXIT_OK


def cmd_retro(args) -> int:
    for line in retro.summarize(args.days, None if args.all else _maybe_project()):
        say(line)
    return EXIT_OK


# --- leases and reclamation --------------------------------------------------------------------------

def cmd_lease_add(args) -> int:
    project = _maybe_project()
    focus = tasks.get_focus(project) if project is not None else ""
    lease = leases.add(project, args.kind, args.ref, ttl=args.ttl or "", task=args.task or focus,
                       cleanup=args.cleanup or "", note=args.note or "")
    say("%s holds %s %s until %s%s" % (lease["id"], lease["kind"], lease["ref"], lease["expires"],
                                      (" for " + lease["task"]) if lease["task"] else ""))
    return EXIT_OK


def cmd_lease_list(args) -> int:
    project = None if args.all else _maybe_project()
    listed = leases.all_leases(project)
    if not listed:
        say("Nothing is held. Register what you start: `harness lease add process <pid>`, "
            "`harness lease add path <dir>`.")
    for lease in listed:
        info = leases.describe(lease)
        when = "expired" if info["expired"] else "expires in %s" % util.human_delta(leases.expires_in(lease))
        say("%s %-9s %s — %s, %s%s" % (lease["id"], lease["kind"], lease["ref"], info["detail"], when,
                                      (" — " + lease["task"]) if lease.get("task") else ""))
    return EXIT_OK


def cmd_lease_release(args) -> int:
    ok, message, _freed = leases.release(args.id, _maybe_project())
    say("%s: %s" % (args.id, message))
    return EXIT_OK if ok else EXIT_ERROR


def cmd_gc(args) -> int:
    project = None if args.all else _maybe_project()
    task = ""
    if args.task:
        task = tasks.resolve(_project(), args.task)["id"]
    due = leases.due(project, task=task, everything=args.release_all)
    expired = [] if task else evidence.expired(project.id if project is not None else None)
    stale_sessions = _stale_sessions(project) if project is not None and not task else []
    if not due and not expired and not stale_sessions:
        say("Nothing to reclaim.")
        return EXIT_OK
    freed, failures = 0, 0
    for lease, info, reason in due:
        if args.dry_run:
            say("would release %s %s %s (%s; %s)" % (lease["id"], lease["kind"], lease["ref"], reason, info["detail"]))
            continue
        ok, message, size = leases.release(lease["id"], project)
        freed += size
        failures += 0 if ok else 1
        say("%s %s %s: %s" % ("released" if ok else "KEPT", lease["kind"], lease["ref"], message))
    if expired:
        size = sum(item[1] for item in expired)
        days = config.load_engineer()["retention"]["evidence_days"]
        if args.dry_run:
            say("would delete %d day(s) of evidence older than %d days (%s)" % (len(expired), days, util.human_size(size)))
        else:
            freed += evidence.purge(expired)
            say("deleted %d day(s) of evidence older than %d days" % (len(expired), days))
    if stale_sessions:
        if args.dry_run:
            say("would delete %d session record(s) older than 30 days" % len(stale_sessions))
        else:
            for path in stale_sessions:
                try:
                    path.unlink()
                except OSError:
                    pass
            say("deleted %d old session record(s)" % len(stale_sessions))
    if not args.dry_run:
        say("Reclaimed %s." % util.human_size(freed))
        journal.log("gc", project=project, freed=freed, leases=len(due), failures=failures)
    return EXIT_ERROR if failures else EXIT_OK


def _stale_sessions(project) -> list:
    directory = project.local_dir / "sessions"
    if not directory.is_dir():
        return []
    cutoff = util.now().timestamp() - 30 * 86400
    return [path for path in directory.glob("*.json") if path.stat().st_mtime < cutoff]


# --- bridges ------------------------------------------------------------------------------------------

def cmd_loopx_bind(args) -> int:
    project = _project()
    if not loopx.executable():
        raise util.HarnessError("loopx is not on PATH (https://github.com/loopx-project/loopx)")
    bound = loopx.bind(project, args.goal, registry=args.registry or "", runtime_root=args.runtime_root or "")
    say("Project %s uses LoopX goal %s." % (project.id, bound["goal_id"]))
    say("New tasks are pushed to it as todos%s; `harness loopx push` pushes the task in hand." % (
        "" if config.load_engineer()["loopx"].get("mirror", True) else " when [loopx] mirror is on"))
    return EXIT_OK


def cmd_loopx_unbind(args) -> int:
    project = _project()
    loopx.unbind(project)
    say("Project %s is no longer bound to a LoopX goal." % project.id)
    return EXIT_OK


def cmd_loopx_push(args) -> int:
    project = _project()
    task = _task(project, args)
    link = loopx.push(project, task)
    say("LoopX todo %s in goal %s mirrors %s." % (link["todo"], link["goal"], task["id"]))
    say("LoopX validates its completion with: %s" % loopx.validation_command(project, task))
    return EXIT_OK


def cmd_loopx_show(args) -> int:
    project = _project()
    found = loopx.version()
    say("LoopX: %s" % (found or "not on PATH"))
    bound = loopx.binding(project)
    say("Goal bound to %s: %s" % (project.id, bound.get("goal_id") or "none (`harness loopx bind <goal-id>`)"))
    for task in tasks.all_tasks(project):
        link = loopx.link_of(task)
        if link:
            say("  %s [%s] → todo %s (goal %s)" % (task["id"], task["state"], link["todo"], link["goal"]))
    return EXIT_OK


# --- plumbing -----------------------------------------------------------------------------------------

def cmd_hook(args) -> int:
    return hooks.main(args.event, args.agent or "auto")


def cmd_channel(args) -> int:
    if args.name not in integrations.CHANNELS:
        raise util.HarnessError("no channel adapter %r (have: %s)" % (args.name, ", ".join(integrations.CHANNELS)))
    raw = sys.stdin.read()
    try:
        event = json.loads(raw) if raw.strip() else {}
    except ValueError:
        raise util.HarnessError("the channel adapter expects one JSON event on stdin") from None
    return integrations.CHANNELS[args.name](event if isinstance(event, dict) else {})


def cmd_self(args) -> int:
    root = paths.source_root()
    if args.action == "path":
        say(str(root))
        return EXIT_OK
    if args.action == "update":
        if not (root / ".git").exists():
            raise util.HarnessError("%s is not a git checkout: update it the way you installed it" % root)
        code, out, err = util.git(root, "pull", "--ff-only", timeout=300)
        say(out or err)
        if code == 0:
            say("Now at %s. Run `harness integrate` if `harness doctor` reports anything out of date." % util.git_head(root)[:10])
        return EXIT_OK if code == 0 else EXIT_ERROR
    raise util.HarnessError("unknown action %r" % args.action)

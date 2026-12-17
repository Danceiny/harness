"""The ``harness`` command line.

Exit codes: 0 done · 1 error · 2 not done yet (an open item, a failed check) ·
3 waiting for the human's approval · 4 denied · 64 usage.

``harness hook`` is the one path that must never fail or be slow: it is parsed
by hand, before argparse and before most of the package is imported.
"""
from __future__ import annotations

import argparse
import os
import sys

from . import __version__

EXIT_USAGE = 64

OVERVIEW = """\
harness %(version)s — an engineer that finishes the job: any repository, any coding agent.

usage: harness [-C <dir>] <command> [<args>]

Start
  setup        create this machine's engineer: identity, policy, memory
  init         adopt the repository you are in
  integrate    wire harness into the agent tools on this machine
  doctor       check that everything is set up and healthy
  whoami       who this engineer is

Work
  brief        where things stand: task, clock, open items, what waits for the human
  task         new · list · show · focus · pause · block · unblock · cancel · due · edit
  dod          the Definition of Done: list · add · rm · waive · attest · check
  checkpoint   note progress in the task's handoff
  handoff      print or check the handoff
  sync         commit and push the task record and handoff
  done         close the task once everything passes
  board        every open task, by priority
  clock        how much time is left, and what that changes
  inbox        the human's messages: list · show · triage

Prove
  verify       run the project's verification gate, recorded
  prove        run any command, recorded as evidence
  evidence     list · show
  tools        the organization's operations
  x            run one of them: authorized, recorded

Authorize
  auth         for what cannot be undone: request · wait · withdraw · list · show · check · policy
               the human's: approve · deny · grant · revoke · grants

Think and delegate
  playbook     engineering method, one page each
  route        which model tier does what
  delegate     hand one bounded piece of work to a tier
  drive        hold a headless agent on the task until it is done
  report       a conclusion-first report for an audience; lint one
  template     task brief, design note, incident review, ...

Remember
  memory       add · list · show · rm · search
  lesson       add · list · promote · rm — a lesson that recurs becomes a check
  retro        what the journal says about how work has gone

Keep the machine clean
  lease        add · list · release — register what you start
  gc           give back what is no longer needed

Bridges
  loopx        long-running goals: bind · unbind · push · show
  channel      deliver a notify event to a chat (used by [notify] command)
  hook         entry point for agent-tool hooks
  self         path · update

`harness <command> --help` explains a command. Docs: %(docs)s
"""

HOMEPAGE = "https://github.com/Danceiny/harness"


class _Parser(argparse.ArgumentParser):
    def error(self, message):
        self.print_usage(sys.stderr)
        self.exit(EXIT_USAGE, "%s: %s\n" % (self.prog, message))


def _task_option(parser) -> None:
    parser.add_argument("--task", "-t", default="", metavar="ID",
                        help="task id or a unique part of it (default: the task in hand)")


def build_parser():
    from . import commands as c
    from . import auth, hooks, inbox, leases, memory

    parser = _Parser(prog="harness", add_help=True, description="An engineer that finishes the job.",
                     epilog="Run `harness` with no arguments for the list of commands.")
    parser.add_argument("--version", "-V", action="version", version="harness %s" % __version__)
    sub = parser.add_subparsers(dest="command", metavar="<command>")

    def add(parent, name, func, help_text, **kwargs):
        child = parent.add_parser(name, help=help_text, description=help_text, **kwargs)
        child.set_defaults(func=func)
        return child

    def group(name, help_text):
        child = sub.add_parser(name, help=help_text, description=help_text)
        child.set_defaults(func=lambda args, _child=child: (_child.print_help(), EXIT_USAGE)[1])
        return child.add_subparsers(dest="action", metavar="<action>")

    # --- start ---
    p = add(sub, "setup", c.cmd_setup, "Create this machine's engineer: identity, policy, memory.")
    p.add_argument("--id", default="", help="short id, unique per engineer (default: user-host)")
    p.add_argument("--name", default="", help="display name")
    p.add_argument("--role", default="", help="e.g. \"backend engineer\", \"SRE\", \"data engineer\"")
    p.add_argument("--focus", default="", help="comma-separated strengths, e.g. \"go,payments,postgres\"")
    p.add_argument("--language", default="", help="language for reports to the human, e.g. en, zh-CN")
    p.add_argument("--bio", default="", help="one line on how this engineer works")
    p.add_argument("--force", action="store_true", help="rewrite engineer.toml")

    p = add(sub, "init", c.cmd_init, "Adopt the repository you are in.")
    p.add_argument("--verify", default="", metavar="COMMAND", help="the command that says this tree is good "
                                                                    "(default: detected)")
    p.add_argument("--name", default="", help="project display name")
    p.add_argument("--id", default="", help="project id (default: derived from the remote or directory)")
    p.add_argument("--local-state", action="store_true", help="keep task records out of git")
    p.add_argument("--force", action="store_true", help="rewrite .harness/project.toml")
    p.add_argument("--accept", action="store_true",
                   help="take .harness/project.toml as it stands as the project contract (human only)")

    p = add(sub, "integrate", c.cmd_integrate, "Wire harness into the agent tools on this machine.")
    p.add_argument("tools", nargs="*", metavar="tool", help="default: every tool found here")
    p.add_argument("--scope", choices=("user", "project", "local"), default="",
                   help="user: this engineer everywhere (default); project: files shared in the repository; "
                        "local: this checkout only")
    p.add_argument("--remove", action="store_true", help="take harness back out")
    p.add_argument("--dry-run", action="store_true", help="show what would change")
    p.add_argument("--list", action="store_true", help="list the tools harness knows and how deep each goes")

    add(sub, "doctor", c.cmd_doctor, "Check that everything is set up and healthy.")
    add(sub, "whoami", c.cmd_whoami, "Who this engineer is.")
    add(sub, "version", c.cmd_version, "Print the version.")

    # --- orientation ---
    p = add(sub, "brief", c.cmd_brief, "Where things stand: task, clock, open items, what waits for the human.")
    p.add_argument("--source", default="", help=argparse.SUPPRESS)
    p = add(sub, "clock", c.cmd_clock, "How much time is left, and what that changes.")
    _task_option(p)
    add(sub, "board", c.cmd_board, "Every open task, by priority.")

    # --- tasks ---
    task = group("task", "Tasks: the unit of work, with a deadline and a Definition of Done.")
    p = add(task, "new", c.cmd_task_new, "Start a task. Define its acceptance now; change it when the scope changes.")
    p.add_argument("title")
    p.add_argument("--goal", default="", help="why it matters, in a sentence")
    p.add_argument("--due", default="", metavar="WHEN", help="2h, 3d, 18:00, tomorrow, 2026-01-31T18:00 ...")
    p.add_argument("--dod", action="append", metavar="TEXT", help="an acceptance item (repeatable)")
    p.add_argument("--check", action="append", metavar="\"TEXT :: COMMAND\"",
                   help="an acceptance item proven by a command (repeatable)")
    p.add_argument("--urgent", action="store_true", help="urgent (default: deadline within 24 hours)")
    p.add_argument("--not-urgent", action="store_true")
    p.add_argument("--important", action="store_true", help="important (the default)")
    p.add_argument("--not-important", action="store_true")
    p.add_argument("--from", dest="origin", action="append", metavar="M-n", help="the human message it came from")
    p.add_argument("--no-focus", action="store_true", help="queue it; keep the task in hand")
    p = add(task, "list", c.cmd_task_list, "List tasks by priority.")
    p.add_argument("--all", "-a", action="store_true", help="include closed tasks")
    p.add_argument("--json", action="store_true")
    p = add(task, "show", c.cmd_task_show, "Show a task.")
    p.add_argument("task", nargs="?", default="")
    p.add_argument("--json", action="store_true")
    said = "the human message that said so (an agent needs one to put down a task that is in hand)"
    p = add(task, "focus", c.cmd_task_focus, "Take a task in hand.")
    p.add_argument("task")
    p.add_argument("--from", dest="said", default="", metavar="M-n", help=said)
    p = add(task, "pause", c.cmd_task_pause, "Put the task down on the human's word; it stays on the board.")
    p.add_argument("--why", required=True)
    p.add_argument("--from", dest="said", default="", metavar="M-n", help=said)
    _task_option(p)
    p = add(task, "block", c.cmd_task_block, "Say the task cannot move, and what exactly is needed from the human.")
    p.add_argument("--reason", required=True, help="what stops it")
    p.add_argument("--need", required=True, help="the one thing the human must do or decide")
    _task_option(p)
    p = add(task, "unblock", c.cmd_task_unblock, "Take a blocked task up again.")
    p.add_argument("--note", default="")
    _task_option(p)
    p = add(task, "cancel", c.cmd_task_cancel, "Cancel a task on the human's word.")
    p.add_argument("task")
    p.add_argument("--why", required=True)
    p.add_argument("--from", dest="said", default="", metavar="M-n", help=said)
    p = add(task, "due", c.cmd_task_due, "Set or remove the deadline.")
    p.add_argument("when", help="2h, 3d, 18:00, an ISO time — or `none`")
    _task_option(p)
    p = add(task, "edit", c.cmd_task_edit, "Change title, goal, urgency or importance.")
    p.add_argument("--title", default="")
    p.add_argument("--goal", default=None)
    p.add_argument("--urgent", action="store_true")
    p.add_argument("--not-urgent", action="store_true")
    p.add_argument("--important", action="store_true")
    p.add_argument("--not-important", action="store_true")
    _task_option(p)

    # --- definition of done ---
    dod = group("dod", "The Definition of Done: generic items, the project's, and the task's own.")
    p = add(dod, "list", c.cmd_dod_list, "Show what done means for the task.")
    _task_option(p)
    p = add(dod, "add", c.cmd_dod_add, "Add an acceptance item to the task.")
    p.add_argument("text")
    p.add_argument("--check", default="", metavar="COMMAND", help="the command that proves it (exit 0)")
    p.add_argument("--when", action="append", metavar="GLOB", help="only when a changed file matches (repeatable)")
    _task_option(p)
    p = add(dod, "rm", c.cmd_dod_rm, "Remove one of the task's own items: the scope changed. On the record.")
    p.add_argument("item", help="D1, D2 ...")
    p.add_argument("--why", required=True)
    _task_option(p)
    p = add(dod, "waive", c.cmd_dod_waive, "Waive one of the task's own items, on the record.")
    p.add_argument("item", help="D1, D2 ... (generic items such as verify or pushed cannot be waived per task)")
    p.add_argument("--why", required=True)
    _task_option(p)
    p = add(dod, "attest", c.cmd_dod_attest, "Attest an item that no command can prove, with the evidence.")
    p.add_argument("item")
    p.add_argument("--evidence", required=True, help="what you observed, and where (an evidence id, a URL, a file)")
    _task_option(p)
    p = add(dod, "check", c.cmd_dod_check, "Evaluate every item. Exit 0 only when all pass.")
    p.add_argument("--no-run", action="store_true", help="do not run commands; use what is already known")
    p.add_argument("--json", action="store_true")
    _task_option(p)

    p = add(sub, "done", c.cmd_done, "Close the task. Runs the whole Definition of Done; closes only if it passes.")
    p.add_argument("--summary", "-m", required=True, help="the outcome in one line: what is now true")
    p.add_argument("--no-sync", action="store_true", help="do not commit the task record")
    _task_option(p)

    p = add(sub, "checkpoint", c.cmd_checkpoint, "Note progress in the task's handoff.")
    p.add_argument("--message", "-m", required=True, help="state, decision or next step — what a successor needs")
    p.add_argument("--sync", action="store_true", help="commit and push the handoff now")
    _task_option(p)

    p = add(sub, "handoff", c.cmd_handoff, "Print the handoff: everything another agent or machine needs to continue.")
    p.add_argument("--path", action="store_true", help="print its path only")
    p.add_argument("--check", action="store_true", help="check that it is current and portable")
    _task_option(p)

    p = add(sub, "sync", c.cmd_sync, "Commit and push the task record and handoff.")
    p.add_argument("--no-push", action="store_true")
    _task_option(p)

    # --- inbox ---
    box = group("inbox", "The human's messages, logged as they arrive.")
    p = add(box, "list", c.cmd_inbox_list, "List messages that are not triaged yet.")
    p.add_argument("--all", "-a", action="store_true")
    p.add_argument("--limit", type=int, default=30)
    p = add(box, "show", c.cmd_inbox_show, "Show a message in full.")
    p.add_argument("id")
    p = add(box, "triage", c.cmd_inbox_triage, "Say what a message is, so nothing the human said is lost.")
    p.add_argument("ids", nargs="+", metavar="M-n")
    p.add_argument("--kind", "-k", required=True, choices=inbox.KINDS)
    p.add_argument("--task", "-t", default="", metavar="ID", help="the task it belongs to")
    p.add_argument("--note", default="", help="the intent, in your words")

    # --- authorization ---
    au = group("auth", "Authorization for what cannot be undone. Everything else needs none.")
    p = add(au, "request", c.cmd_auth_request, "Ask before an irreversible action no tripwire would catch.")
    p.add_argument("scenario", help="money, external-message, data-loss, exposure, publish, owner-decision ...")
    p.add_argument("--what", required=True, help="what will happen, to what, and that it cannot be undone")
    p.add_argument("--scope", default="", help="a short name for the target: a host, a recipient, a package")
    p.add_argument("--command", default="", help="the exact command, when there is one (the approval is for it)")
    p.add_argument("--wait", default="", metavar="DURATION", help="block until answered, e.g. 15m")
    _task_option(p)
    p = add(au, "wait", c.cmd_auth_wait, "Block until a request is answered.")
    p.add_argument("id")
    p.add_argument("--timeout", default="15m")
    p = add(au, "list", c.cmd_auth_list, "Requests waiting for the human.")
    p.add_argument("--all", "-a", action="store_true", help="include answered requests")
    p.add_argument("--everywhere", action="store_true", help="every project")
    p = add(au, "show", c.cmd_auth_show, "Show a request. Exit 0 approved, 3 waiting, 4 denied or gone.")
    p.add_argument("id")
    p = add(au, "withdraw", c.cmd_auth_withdraw, "Take a request back: you took a route that can be undone.")
    p.add_argument("id")
    p.add_argument("--why", required=True, help="what you did instead, in a sentence")
    p = add(au, "check", c.cmd_auth_check, "Would this action need approval? Changes nothing.")
    p.add_argument("--tool", default="")
    p.add_argument("--path", default="")
    p.add_argument("--json", action="store_true")
    p.add_argument("command", nargs=argparse.REMAINDER, help="-- <command>")
    p = add(au, "policy", c.cmd_auth_policy, "Show the scenarios and tripwires; --edit to tune them (human).")
    p.add_argument("--edit", action="store_true")
    p = add(au, "approve", c.cmd_auth_approve, "Approve a request (human only).")
    p.add_argument("id")
    p.add_argument("--once", action="store_true", help="this time only: keep it out of the count towards a standing grant")
    p.add_argument("--always", action="store_true", help="and from now on: a standing grant for exactly this")
    p.add_argument("--note", default="")
    p = add(au, "deny", c.cmd_auth_deny, "Deny a request (human only).")
    p.add_argument("id")
    p.add_argument("--note", default="")
    add(au, "grants", c.cmd_auth_grants, "Standing grants, and the counts towards new ones.")
    p = add(au, "grant", c.cmd_auth_grant, "Create a standing grant directly (human only).")
    p.add_argument("scenario", nargs="?", default="")
    p.add_argument("--like", default="", metavar="R-id", help="exactly what this request asked for, nothing wider")
    p.add_argument("--scope", default="", help="a rule's scope (`harness auth policy`), optionally `scope:target`; "
                                               "everything filed under it is covered. Default: the whole scenario")
    p.add_argument("--project", default="", help="a project id: every checkout of that name (default: this checkout's "
                                                 "repository)")
    p.add_argument("--all-projects", action="store_true")
    p.add_argument("--expires", default="", metavar="WHEN")
    p.add_argument("--note", default="")
    p = add(au, "revoke", c.cmd_auth_revoke, "Revoke a standing grant (human only).")
    p.add_argument("id")

    # --- evidence ---
    p = add(sub, "verify", c.cmd_verify, "Run the project's verification gate, recorded as evidence.")
    _task_option(p)
    p = add(sub, "prove", c.cmd_prove, "Run a command and keep its output as evidence: harness prove -- <command>.")
    p.add_argument("--label", default="")
    p.add_argument("--timeout", type=float, default=0, metavar="MINUTES")
    p.add_argument("--artifact", action="append", metavar="PATH", help="a file to keep with the run (repeatable)")
    _task_option(p)
    p.add_argument("command", nargs=argparse.REMAINDER, help="-- <command> [args]")
    ev = group("evidence", "Recorded runs: command, exit code, commit, full output.")
    p = add(ev, "list", c.cmd_evidence_list, "Recent runs.")
    p.add_argument("--limit", type=int, default=20)
    _task_option(p)
    p = add(ev, "show", c.cmd_evidence_show, "One run.")
    p.add_argument("id")
    p.add_argument("--log", action="store_true", help="print the full output")

    add(sub, "tools", c.cmd_tools, "The organization's operations, registered in project.toml or engineer.toml.")
    p = add(sub, "x", c.cmd_x, "Run a registered operation: authorized, recorded.")
    p.add_argument("name")
    p.add_argument("args", nargs=argparse.REMAINDER)

    # --- models ---
    p = add(sub, "route", c.cmd_route, "Which model tier does what.")
    p.add_argument("role", nargs="?", default="")
    p = add(sub, "delegate", c.cmd_delegate, "Hand one bounded piece of work to a tier, as a work order.")
    p.add_argument("instruction", nargs="+")
    p.add_argument("--role", "-r", default="coder", help="coder, tester, runner, scribe, reviewer, architect ... or a tier")
    p.add_argument("--dry-run", action="store_true", help="print the work order and the command")
    p.add_argument("--timeout", type=float, default=0, metavar="MINUTES")
    p.add_argument("--quiet", "-q", action="store_true", help="do not stream the worker's output")
    _task_option(p)
    p = add(sub, "drive", c.cmd_drive, "Hold a headless agent on the task until it is done, blocked or out of budget.")
    p.add_argument("--role", "-r", default="coder")
    p.add_argument("--max-iterations", type=int, default=0)
    p.add_argument("--time-limit", default="", metavar="DURATION")
    p.add_argument("--quiet", "-q", action="store_true")
    _task_option(p)

    # --- expression ---
    p = add(sub, "report", c.cmd_report, "A conclusion-first report skeleton for an audience; `report lint` checks one.")
    p.add_argument("action", nargs="?", default="", metavar="lint", help="check a draft instead of printing a skeleton")
    p.add_argument("file", nargs="?", default="", help="for lint: a file, or - for stdin")
    p.add_argument("--for", dest="audience", default="", metavar="AUDIENCE")
    _task_option(p)
    p = add(sub, "playbook", c.cmd_playbook, "Engineering method, one page each.")
    p.add_argument("name", nargs="?", default="")
    p = add(sub, "template", c.cmd_template, "Templates: task brief, design note, incident review ...")
    p.add_argument("name", nargs="?", default="")

    # --- memory ---
    mem = group("memory", "What this engineer knows across sessions.")
    p = add(mem, "add", c.cmd_memory_add, "Remember a fact, a preference, a piece of feedback or a pointer.")
    p.add_argument("text", nargs="*")
    p.add_argument("--type", choices=memory.TYPES, default="project")
    p.add_argument("--name", default="")
    p.add_argument("--everywhere", action="store_true", help="applies to every project")
    p.add_argument("--from", dest="origin", default="", metavar="M-n", help="the human message it came from")
    p = add(mem, "list", c.cmd_memory_list, "List memories.")
    p.add_argument("--all", "-a", action="store_true", help="every project")
    p.add_argument("--type", choices=memory.TYPES, default="")
    p = add(mem, "show", c.cmd_memory_show, "Show one.")
    p.add_argument("name")
    p = add(mem, "rm", c.cmd_memory_rm, "Forget one that turned out wrong.")
    p.add_argument("name")
    p = add(mem, "search", c.cmd_memory_search, "Search memory (and OpenViking, when configured).")
    p.add_argument("query", nargs="+")
    p.add_argument("--limit", type=int, default=8)

    les = group("lesson", "Lessons: a correction that recurs becomes a check.")
    p = add(les, "add", c.cmd_lesson_add, "Note what went wrong and the rule that prevents it.")
    p.add_argument("text", nargs="*")
    p.add_argument("--same", default="", metavar="L-n", help="it happened again")
    p.add_argument("--everywhere", action="store_true")
    p = add(les, "list", c.cmd_lesson_list, "List lessons.")
    p.add_argument("--all", "-a", action="store_true")
    p = add(les, "promote", c.cmd_lesson_promote, "Turn a lesson into a Definition-of-Done check for the project.")
    p.add_argument("id")
    p.add_argument("--check", required=True, metavar="COMMAND", help="fails when the mistake is present")
    p.add_argument("--item", default="", help="id for the new item")
    p.add_argument("--text", default="")
    p.add_argument("--when", action="append", metavar="GLOB")
    p = add(les, "rm", c.cmd_lesson_rm, "Remove a lesson.")
    p.add_argument("id")

    p = add(sub, "retro", c.cmd_retro, "What the journal says about how work has gone.")
    p.add_argument("--days", type=int, default=7)
    p.add_argument("--all", "-a", action="store_true", help="every project")

    # --- environment ---
    ls = group("lease", "Register what you start, so it is given back.")
    p = add(ls, "add", c.cmd_lease_add, "Register a process, a path, a container or a worktree.")
    p.add_argument("kind", choices=leases.KINDS)
    p.add_argument("ref", help="a pid, a path, a container name ...")
    p.add_argument("--ttl", default="", metavar="DURATION", help="default: 24h")
    p.add_argument("--cleanup", default="", metavar="COMMAND", help="how to give it back, when it is not obvious")
    p.add_argument("--note", default="")
    _task_option(p)
    p = add(ls, "list", c.cmd_lease_list, "What is held.")
    p.add_argument("--all", "-a", action="store_true", help="every project")
    p = add(ls, "release", c.cmd_lease_release, "Give one back now.")
    p.add_argument("id")
    p = add(sub, "gc", c.cmd_gc, "Give back expired leases, leases of closed tasks, and evidence past retention.")
    p.add_argument("--all", "-a", action="store_true", help="every project")
    p.add_argument("--release-all", action="store_true", help="release every lease, expired or not")
    p.add_argument("--dry-run", action="store_true")
    _task_option(p)

    # --- bridges ---
    lx = group("loopx", "LoopX bridge: long-running goals.")
    p = add(lx, "bind", c.cmd_loopx_bind, "Use a LoopX goal for this project.")
    p.add_argument("goal", metavar="goal-id")
    p.add_argument("--registry", default="", help="a non-default LoopX registry")
    p.add_argument("--runtime-root", default="")
    add(lx, "unbind", c.cmd_loopx_unbind, "Stop using a LoopX goal for this project.")
    p = add(lx, "push", c.cmd_loopx_push, "Add the task to the bound goal as a todo validated by its Definition of Done.")
    _task_option(p)
    add(lx, "show", c.cmd_loopx_show, "The binding and the tasks pushed.")

    # --- plumbing ---
    p = add(sub, "hook", c.cmd_hook, "Entry point for agent-tool hooks (reads the tool's JSON event on stdin).")
    p.add_argument("event", choices=hooks.EVENTS + ("auto",))
    p.add_argument("--agent", default="auto")
    p = add(sub, "channel", c.cmd_channel, "Deliver one notify event (JSON on stdin) to a chat.")
    p.add_argument("name")
    p = add(sub, "self", c.cmd_self, "Where harness is installed; update it.")
    p.add_argument("action", choices=("path", "update"))

    del auth  # imported so a broken policy module fails here, not mid-command
    return parser


def _overview(paths) -> str:
    local = paths.source_root() / "docs"
    return OVERVIEW % {"version": __version__, "docs": str(local) if (local / "README.md").is_file() else HOMEPAGE}


def _leading_options(argv: list) -> list:
    """Handle ``-C <dir>`` (like git) before anything else."""
    while argv and argv[0] in ("-C", "--cwd") or (argv and argv[0].startswith("--cwd=")):
        if argv[0].startswith("--cwd="):
            target, argv = argv[0][6:], argv[1:]
        else:
            if len(argv) < 2:
                raise ValueError("%s needs a directory" % argv[0])
            target, argv = argv[1], argv[2:]
        os.chdir(os.path.expanduser(target))
    return argv


def _hook(rest: list) -> int:
    """`harness hook <event> [--agent NAME]`: never a usage error, never an exception."""
    try:
        event, agent, index = "", "auto", 0
        while index < len(rest):
            word = rest[index]
            if word == "--agent" and index + 1 < len(rest):
                agent, index = rest[index + 1], index + 2
                continue
            if word.startswith("--agent="):
                agent = word[8:]
            elif not word.startswith("-") and not event:
                event = word
            index += 1
        from . import hooks

        return hooks.main(event or "auto", agent)
    except BaseException:  # an agent tool must never be taken down by its harness
        return 0


def main(argv=None) -> int:
    argv = list(sys.argv[1:] if argv is None else argv)
    try:
        argv = _leading_options(argv)
    except (ValueError, OSError) as exc:
        if argv[2:3] == ["hook"] or argv[1:2] == ["hook"]:
            return 0
        sys.stderr.write("harness: %s\n" % exc)
        return EXIT_USAGE
    if argv and argv[0] == "hook" and not any(word in ("-h", "--help") for word in argv):
        return _hook(argv[1:])

    from . import paths, util

    if not argv or argv[0] in ("help", "-h", "--help"):
        if len(argv) > 1 and argv[0] == "help":
            argv = argv[1:] + ["--help"]
        else:
            sys.stdout.write(_overview(paths))
            return 0
    try:
        args = build_parser().parse_args(argv)
        if not getattr(args, "func", None):
            sys.stdout.write(_overview(paths))
            return 0
        return int(args.func(args) or 0)
    except util.HarnessError as exc:
        sys.stderr.write("harness: %s\n" % exc)
        return exc.exit_code
    except BrokenPipeError:
        try:
            sys.stdout.close()
        except OSError:
            pass
        return 0
    except KeyboardInterrupt:
        sys.stderr.write("\n")
        return 130


if __name__ == "__main__":  # pragma: no cover
    sys.exit(main())

"""`harness doctor`: is this engineer set up, wired in, and healthy?

Every line is OK, WARN or FAIL with the fix next to it. Only FAIL makes the
command exit non-zero: a warning is something a person should know, not a
reason to stop.
"""
from __future__ import annotations

import datetime as dt
import os
import shutil
import stat
import subprocess
import sys

from . import auth, config, contract, evidence, integrations, leases, paths, route, tasks, util

OK, WARN, FAIL = "OK  ", "WARN", "FAIL"


class Report:
    def __init__(self):
        self.lines: list = []
        self.failures = 0
        self.warnings = 0

    def section(self, title: str) -> None:
        self.lines.append("")
        self.lines.append(title)

    def add(self, level: str, text: str, fix: str = "") -> None:
        if level == FAIL:
            self.failures += 1
        elif level == WARN:
            self.warnings += 1
        self.lines.append("  %s %s%s" % (level, text, (" — " + fix) if fix else ""))

    def note(self, text: str) -> None:
        self.lines.append("       %s" % text)


def _mode(path) -> int:
    try:
        return stat.S_IMODE(os.stat(str(path)).st_mode)
    except OSError:
        return -1


BARE_PATH = "/usr/bin:/bin"


def _starts_outside_the_shell(launcher: str) -> bool:
    """Does the hook launcher start with the PATH a desktop app or a service gives its children?

    Hooks are run by the agent tool, not by this shell. Where `python3` on that
    PATH is missing or too old, the launcher needs the interpreter the installer
    recorded; without one the hooks do nothing, and nothing says so.
    """
    environ = {"PATH": BARE_PATH, "HOME": os.environ.get("HOME", ""), "HARNESS_HOME": str(paths.home())}
    try:
        proc = subprocess.run([launcher, "version"], env=environ, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
                              stdin=subprocess.DEVNULL, timeout=30)
    except (OSError, subprocess.TimeoutExpired):
        return False
    return proc.returncode == 0 and proc.stdout.decode("utf-8", "replace").startswith("harness ")


def _fix_for(item, scopes) -> str:
    return " and ".join("`harness integrate %s%s`" % (item.name, "" if scope == "user" else " --scope " + scope)
                        for scope in sorted(scopes))


def run(project=None) -> Report:
    report = Report()

    report.section("Runtime")
    version = sys.version_info
    report.add(OK if version >= (3, 9) else FAIL, "Python %d.%d.%d" % version[:3],
               "" if version >= (3, 9) else "harness needs Python 3.9 or newer")
    report.add(OK if shutil.which("git") else FAIL, "git %s" % ("found" if shutil.which("git") else "missing"),
               "" if shutil.which("git") else "install git")
    launcher = integrations.launcher()
    on_path = shutil.which("harness")
    if on_path:
        report.add(OK, "`harness` on PATH: %s" % on_path)
    else:
        report.add(WARN, "`harness` is not on PATH",
                   "run install.sh, or link %s into a directory on PATH" % (launcher or "bin/harness"))
    if launcher and os.path.isfile(launcher):
        if _starts_outside_the_shell(launcher):
            report.add(OK, "the hook launcher starts outside this shell too (PATH=%s)" % BARE_PATH)
        else:
            report.add(WARN, "the hook launcher does not start with PATH=%s: an agent tool started from a desktop "
                             "app or a service would run without harness" % BARE_PATH,
                       "run install.sh again (it records a Python that works), or set python= in %s"
                       % os.path.join(str(paths.source_root()), ".install"))

    report.section("Engineer")
    home = paths.home()
    if not home.is_dir() or not config.engineer_exists():
        report.add(FAIL, "no engineer at %s" % home, "run `harness setup`")
    else:
        try:
            engineer = config.load_engineer(refresh=True)
            report.add(OK, "%s (%s), %s — %s" % (engineer["engineer"]["name"], engineer["engineer"]["id"],
                                                 engineer["engineer"]["role"], home))
        except util.HarnessError as exc:
            report.add(FAIL, str(exc), "fix engineer.toml")
            engineer = None
        mode = _mode(home)
        if mode not in (-1,) and mode & 0o077:
            report.add(WARN, "%s is readable by other users (mode %o)" % (home, mode), "chmod 700 %s" % home)
        if engineer is not None:
            notify_command = str(engineer["notify"].get("command") or "")
            if notify_command:
                report.add(OK, "notify channel configured")
            else:
                report.add(WARN, "no notify channel",
                           "approval requests and stalls reach you only in the chat; set [notify] command")
            report.add(OK, "evidence kept %d days" % engineer["retention"]["evidence_days"])

    report.section("Authorization")
    try:
        policy = auth.load_policy(project if project is not None and project.initialized else None, refresh=True)
        report.add(OK, "%d scenarios, %d rules; standing grant after %s approvals in a row" % (
            len(policy.scenarios), len(policy.rules), policy.auto_after or "no number of"))
        for problem in policy.problems:
            # The human's own policy not applying is a failure: a scenario they forbade may be open.
            # A project rule that was ignored is only worth knowing: ignoring it is the safe side.
            mine = not problem.startswith("project.toml")
            report.add(FAIL if mine else WARN, problem,
                       "fix %s (`harness auth policy` shows what is in force)" % paths.policy_file() if mine
                       else "fix [[auth.rule]] in .harness/project.toml")
    except (util.HarnessError, OSError, ValueError) as exc:
        report.add(FAIL, "cannot load the policy: %s" % exc, "fix %s" % paths.policy_file())
    unreadable = auth.problem()
    if unreadable:
        # Nothing that needs an approval runs until this is repaired: say so where the human looks.
        report.add(FAIL, "the record of approvals cannot be read — every action that needs one is refused: %s"
                   % unreadable, "restore %s, or move it away to start an empty one" % paths.auth_state())
    else:
        grants = auth.grants()
        report.add(OK, "%d standing grant(s), %d request(s) waiting" % (len(grants), len(auth.pending())))
        everywhere = [grant["id"] for grant in grants if grant.get("project") == auth.WILDCARD]
        if everywhere:
            report.add(WARN, "%d standing grant(s) hold in every project: %s" % (len(everywhere), ", ".join(everywhere)),
                       "`harness auth grants` shows what each covers; `harness auth revoke <id>` takes one back")
        mode = _mode(paths.auth_state())
        if mode not in (-1,) and mode & 0o077:
            report.add(WARN, "auth.json is readable by other users", "chmod 600 %s" % paths.auth_state())
    try:
        settings = config.load_engineer()["auth"]
    except util.HarnessError:
        settings = None  # reported under Engineer
    if settings is not None:
        listed = settings.get("channels")
        channels = [str(name) for name in listed] if isinstance(listed, list) else []
        chat = settings.get("chat_approval", True) is not False
        report.add(OK, "the human answers at their own terminal%s%s" % (
            ", in the chat (`approve <id>` as a message of its own)" if chat else "; chat approval is off",
            (", or through: " + ", ".join(channels)) if channels else ""))

    report.section("Project")
    if project is None:
        report.lines.append("  --   not inside a repository (cd into one and run `harness init`)")
    elif not project.initialized:
        report.add(WARN, "%s has not adopted harness" % project.root, "run `harness init` there")
    else:
        try:
            cfg = project.config
            report.add(OK, "%s at %s" % (project.id, project.root))
            gate = cfg["gates"].get("verify") or ""
            if gate:
                report.add(OK, "verification gate: `%s`" % gate)
            else:
                report.add(WARN, "no verification gate", "set [gates] verify in .harness/project.toml")
            tracked = tasks.state_is_tracked(project)
            report.add(OK, "task state in %s is %s" % (
                cfg["state"]["dir"], "committed with the code" if tracked else "local to this checkout"))
            code, _, _ = util.git(project.root, "check-ignore", "-q", ".harness/local/x")
            if util.git_toplevel(project.root) is not None and code != 0:
                report.add(WARN, ".harness/local is not ignored by git", "add `local/` to .harness/.gitignore")
            try:
                records = tasks.all_tasks(project)
            except util.HarnessError as exc:  # one damaged record takes the board down with it: name the file
                records = None
                report.add(FAIL, str(exc), "restore the task record from git (`git checkout -- <file>`)")
            if records is not None:
                report.add(OK, "%d open task(s)" % len([t for t in records if t.get("state") in tasks.OPEN_STATES]))
                broken = tasks.focus_problem(project)
                if broken:
                    report.add(FAIL, broken, "restore it from git (`git checkout -- <file>`)")
            loosened = contract.dispute(project)
            if loosened:
                report.add(WARN, "project.toml weakens the contract this engineer accepted, and the accepted terms "
                                 "stay in force: %s" % "; ".join(loosened[:3]),
                           "revert the change, or accept it: `harness init --accept` (or approve the request)")
        except util.HarnessError as exc:
            report.add(FAIL, str(exc), "fix .harness/project.toml")

    report.section("Agent tools")
    scoped_project = project if project is not None and project.initialized else None
    for item, present, states in integrations.status_rows(scoped_project):
        if not present and not states:
            continue
        label = "%s [%s]" % (item.title, item.level)
        if not present:
            report.lines.append("  --   %s: not found on this machine" % label)
            continue
        wired = integrations.wiring(item, states)
        stale = [scope for scope, found in wired.items() if found == "stale"]
        partial = [scope for scope, found in wired.items() if found == "partial"]
        plugin = item.name == "claude" and integrations.claude_plugin_installed()
        if not item.scopes:
            report.add(OK, "%s: %s" % (label, present))
        elif stale:
            report.add(WARN, "%s: out of date (%s)" % (label, ", ".join(sorted(stale))), "run " + _fix_for(item, stale))
        elif partial:
            missing = sorted({action.title for scope, action, state in states
                              if scope in partial and state in ("missing", "unreadable")})
            report.add(WARN, "%s: wired in (%s), but incomplete: no %s" % (
                label, ", ".join(sorted(partial)), "; no ".join(missing)), "run " + _fix_for(item, partial))
        elif wired:
            report.add(OK, "%s: wired in (%s)" % (label, ", ".join(sorted(wired))))
        elif plugin:
            report.add(OK, "%s: wired in (as a Claude Code plugin)" % label)
        elif "user" in item.scopes:
            report.add(WARN, "%s: present, not wired in" % label, "run `harness integrate %s`" % item.name)
        elif states:
            report.add(WARN, "%s: present, not wired into this repository" % label,
                       "run `harness integrate %s --scope %s` here" % (item.name, item.scopes[0]))
        else:
            report.lines.append("  --   %s: wired in per repository (`harness integrate %s --scope %s`)"
                                % (label, item.name, item.scopes[0]))
        for scope, action, state in states:
            if state == "unreadable":
                report.add(WARN, action.problem, "fix the file, then run " + _fix_for(item, [scope]))
            elif state in ("ok", "outdated") and isinstance(action, integrations.HooksFile):
                others = action.others()
                if others:
                    report.note("%d hook(s) of other tools in %s are left untouched" % (others, action.title[9:]))
        if plugin and wired:
            report.add(WARN, "Claude Code has harness both as a plugin and as hooks in its settings (%s): every hook "
                             "runs twice" % ", ".join(sorted(wired)),
                       "keep one — %s, or uninstall the plugin" % " and ".join(
                           "`harness integrate claude%s --remove`" % ("" if scope == "user" else " --scope " + scope)
                           for scope in sorted(wired)))
        for fact in item.facts():
            report.note(fact)

    report.section("Model tiers")
    try:
        for tier, spec in sorted(route.tiers().items()):
            agent = str(spec.get("agent") or "claude")
            available = route.runner_available(agent)
            report.add(OK if available else WARN, "%s → %s / %s" % (tier, agent, spec.get("model") or "default"),
                       "" if available else "the `%s` runner is not on PATH (needed by `harness delegate` and `drive`)" % agent)
    except util.HarnessError as exc:
        report.add(FAIL, str(exc))

    report.section("Health")
    errors = util.read_jsonl(paths.journal_dir() / "hook-errors.jsonl")
    cutoff = util.iso(util.now() - dt.timedelta(days=7))
    recent = [error for error in errors if str(error.get("ts", "")) >= cutoff]
    if recent:
        report.add(WARN, "%d hook error(s) in the last 7 days; last: %s (%s)" % (
            len(recent), recent[-1].get("error"), recent[-1].get("event")),
            "hooks fail open, so work went on; fix the cause")
    else:
        report.add(OK, "no hook errors in the last 7 days")
    store = paths.home() / "evidence"
    if store.is_dir():
        expired = evidence.expired()
        report.add(OK, "evidence store: %s%s" % (
            util.human_size(util.dir_size(store)),
            (", %s past retention (`harness gc`)" % util.human_size(sum(size for _day, size in expired))) if expired else ""))
    due = leases.due()
    if due:
        report.add(WARN, "%d lease(s) to give back" % len(due), "run `harness gc`")
    try:
        free = shutil.disk_usage(str(home if home.is_dir() else paths.home().parent)).free
        report.add(OK if free > 2 * 1024 ** 3 else WARN, "disk free: %s" % util.human_size(free),
                   "" if free > 2 * 1024 ** 3 else "low: `harness gc`, then clean build caches")
    except OSError:
        pass
    return report

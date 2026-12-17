"""Tasks and their Definition of Done.

A task is a small JSON record plus a handoff document, stored together under
the project's state directory. "Done" is not a feeling: every task carries
Definition-of-Done items (the project's generic ones plus the task's own
acceptance), and only ``close`` — after every item passes — moves it to done.
"""
from __future__ import annotations

import datetime as dt
import os
from pathlib import Path

from . import config, contract, evidence, handoff, journal, paths, util

STATES = ("queued", "active", "paused", "blocked", "stalled", "done", "cancelled")
OPEN_STATES = ("queued", "active", "paused", "blocked", "stalled")
TASK_FILE = "task.json"

# Generic items every task owes, in the order they are checked (cheap first).
BUILTIN_ITEMS = (
    ("acceptance", "The task states its own acceptance"),
    ("inbox", "Every human message is triaged"),
    ("approvals", "No authorization request for this task is still pending"),
    ("handoff", "The handoff is current and portable"),
    ("verify", "The project's verification passes on this tree"),
    ("committed", "The work is committed (no stray changes)"),
    ("pushed", "HEAD is on a remote branch"),
    ("leases", "Nothing started for this task is still held"),
)


# --- storage ---------------------------------------------------------------------------

def task_dir(project, task_id: str) -> Path:
    return project.tasks_dir / task_id


def load(project, task_id: str) -> dict:
    data = util.read_json(task_dir(project, task_id) / TASK_FILE)
    if data is None:
        raise util.HarnessError("no task %s in %s" % (task_id, project.relative(project.tasks_dir)))
    return data


def save(project, task: dict, touch: bool = True) -> None:
    if touch:
        task["updated"] = util.iso(util.now())
    util.write_json(task_dir(project, task["id"]) / TASK_FILE, task)
    handoff.refresh(project, task)
    _index(project, task)


def all_tasks(project) -> list:
    directory = project.tasks_dir
    found = []
    if directory.is_dir():
        for child in sorted(directory.iterdir()):
            data = util.read_json(child / TASK_FILE) if child.is_dir() else None
            if isinstance(data, dict) and data.get("id"):
                found.append(data)
    return found


def _index(project, task: dict) -> None:
    """Remember the task engineer-side, so the board spans this engineer's checkouts."""
    path = paths.project_state_dir(project.id) / "tasks.json"
    try:
        with util.updating_json(path) as index:
            index[task["id"]] = {
                "title": task["title"], "state": task["state"], "deadline": task.get("deadline"),
                "urgent": task.get("urgent"), "important": task.get("important", True),
                "root": str(project.root), "branch": task.get("branch", ""),
                "updated": task.get("updated", ""),
            }
    except (OSError, util.HarnessError):
        pass


def elsewhere(project) -> list:
    """Open tasks of this project that live in the engineer's other checkouts."""
    index = util.read_json(paths.project_state_dir(project.id) / "tasks.json", {}) or {}
    here = str(project.root)
    out = []
    for task_id, entry in index.items():
        if entry.get("root") == here or entry.get("state") not in OPEN_STATES:
            continue
        if not Path(entry.get("root", "")).is_dir():
            continue
        out.append(dict(entry, id=task_id))
    return out


# --- focus (one task per checkout is in hand at a time) ---------------------------------------

def _focus_file(project) -> Path:
    return project.local_dir / "focus"


def get_focus(project) -> str:
    try:
        return _focus_file(project).read_text(encoding="utf-8").strip()
    except OSError:
        return ""


def set_focus(project, task_id: str) -> None:
    if task_id:
        util.atomic_write(_focus_file(project), task_id + "\n")
    else:
        try:
            _focus_file(project).unlink()
        except OSError:
            pass


_TASK_FIELDS = ("id", "title", "state", "dod")


def focused(project) -> dict | None:
    """The task in hand, or None: no task, or a record that cannot be used (see ``focus_problem``)."""
    task_id = get_focus(project)
    if not task_id:
        return None
    try:
        task = load(project, task_id)
    except util.HarnessError:
        return None
    return task if isinstance(task, dict) and all(name in task for name in _TASK_FIELDS) else None


def focus_problem(project) -> str:
    """Why the task in hand cannot be read, or ''. A damaged record is not the same as no task."""
    task_id = get_focus(project)
    if not task_id:
        return ""
    path = task_dir(project, task_id) / TASK_FILE
    try:
        data = util.read_json(path)
    except util.HarnessError as exc:
        return str(exc)
    if data is None:
        return ""  # the record is not on this branch: nothing is in hand here
    if not isinstance(data, dict) or any(name not in data for name in _TASK_FIELDS) \
            or data["state"] not in STATES or not isinstance(data["dod"], list):
        return "%s is not a task record (restore it from git)" % project.relative(path)
    return ""


def resolve(project, ref: str = "") -> dict:
    """A task by id, by a unique fragment of its id or title, or the focus task."""
    if not ref:
        task = focused(project)
        if task is None:
            raise util.HarnessError(
                "no task in focus here: `harness task new \"...\"` or `harness task focus <id>`")
        return task
    everything = all_tasks(project)
    for task in everything:
        if task["id"] == ref:
            return task
    needle = ref.lower()
    matches = [task for task in everything
               if needle in task["id"].lower() or needle in task["title"].lower()]
    if len(matches) == 1:
        return matches[0]
    if not matches:
        raise util.HarnessError("no task matches %r (see `harness task list`)" % ref)
    raise util.HarnessError("%r matches %d tasks: %s" % (
        ref, len(matches), ", ".join(task["id"] for task in matches[:6])))


# --- priority and time -----------------------------------------------------------------------

def deadline_of(task: dict) -> dt.datetime | None:
    return util.parse_iso(task["deadline"]) if task.get("deadline") else None


def is_urgent(task: dict, moment: dt.datetime | None = None) -> bool:
    """Explicit when the human said so; otherwise a deadline within a day makes it urgent."""
    if task.get("urgent") is not None:
        return bool(task["urgent"])
    deadline = deadline_of(task)
    if deadline is None:
        return False
    return deadline - (moment or util.now()) <= dt.timedelta(hours=24)


def priority(task: dict, moment: dt.datetime | None = None) -> str:
    """Eisenhower quadrant as P0..P3."""
    urgent, important = is_urgent(task, moment), bool(task.get("important", True))
    if urgent and important:
        return "P0"
    if important:
        return "P1"
    if urgent:
        return "P2"
    return "P3"


def sort_key(task: dict, moment: dt.datetime | None = None):
    deadline = deadline_of(task)
    return (priority(task, moment), deadline or dt.datetime.max.replace(tzinfo=util.UTC), task.get("created", ""))


# --- lifecycle ------------------------------------------------------------------------------

def _me() -> str:
    return config.load_engineer()["engineer"]["id"]


def _note(task: dict, what: str) -> None:
    task.setdefault("history", []).append({"at": util.iso(util.now()), "by": _me(), "what": what})


def create(project, title: str, goal: str = "", due: str = "", urgent=None, important: bool = True,
           dod=(), checks=(), origin=(), focus: bool | None = None) -> dict:
    title = util.one_line(title, 160)
    if not title:
        raise util.HarnessError("a task needs a title")
    moment = util.now()
    base = "T-%s-%s" % (moment.strftime("%Y%m%d"), util.slugify(title))
    task_id, suffix = base, 2
    while task_dir(project, task_id).exists():
        task_id = "%s-%d" % (base, suffix)
        suffix += 1
    current = focused(project)
    take_focus = focus if focus is not None else (current is None or current["state"] not in ("active",))
    task = {
        "id": task_id,
        "title": title,
        "goal": goal.strip(),
        "state": "active" if take_focus else "queued",
        "urgent": urgent,
        "important": bool(important),
        "created": util.iso(moment),
        "started": util.iso(moment) if take_focus else None,
        "updated": util.iso(moment),
        "closed": None,
        "deadline": util.iso(util.parse_when(due, moment)) if due else None,
        "owner": _me(),
        "branch": util.git_branch(project.root),
        "base": util.git_head(project.root),  # where the work started: what "changed" is measured from
        "origin": list(origin),
        "dod": [],
        "blocked": None,
        "summary": "",
        "result": None,
        "history": [],
    }
    for text in dod:
        if " :: " in text:
            raise util.HarnessError("--dod states what must be true; an item proven by a command is --check "
                                    "\"<item> :: <command>\" (got %r)" % text)
        _add_item(task, text, "")
    for spec in checks:
        text, _, command = spec.partition("::")
        if not command.strip():
            raise util.HarnessError("--check wants '<acceptance item> :: <command>', got %r" % spec)
        _add_item(task, text, command)
    _note(task, "created")
    if take_focus and current is not None and current["state"] == "active":
        current["state"] = "paused"
        _note(current, "paused: focus moved to %s" % task_id)
        save(project, current)
    save(project, task, touch=False)
    if take_focus:
        set_focus(project, task_id)
    journal.log("task.new", project=project, task=task_id, title=title,
                deadline=task["deadline"], priority=priority(task))
    return task


def _add_item(task: dict, text: str, command: str, when=()) -> dict:
    text = util.one_line(text, 240)
    if not text:
        raise util.HarnessError("a Definition-of-Done item needs text")
    used = {item["id"] for item in task["dod"]}
    number = 1
    while "D%d" % number in used:
        number += 1
    item = {"id": "D%d" % number, "text": text, "check": command.strip(), "when": list(when),
            "status": "open", "evidence": "", "why": "", "at": ""}
    task["dod"].append(item)
    return item


def dod_add(project, task: dict, text: str, command: str = "", when=()) -> dict:
    item = _add_item(task, text, command, when)
    _note(task, "dod.add %s: %s" % (item["id"], item["text"]))
    save(project, task)
    return item


def _item(task: dict, item_id: str) -> dict:
    for item in task["dod"]:
        if item["id"].lower() == item_id.lower():
            return item
    raise util.HarnessError("task %s has no item %s of its own (its items are %s). The generic items — verify, "
                            "committed, pushed and the rest — cannot be waived or removed for one task: the human "
                            "switches them off for the project under [dod] disable." % (
                                task["id"], item_id, ", ".join(i["id"] for i in task["dod"]) or "none"))


def _how_to_push(project) -> str:
    """Why HEAD is on no remote branch, and the command that puts it there."""
    code, branch, _ = util.git(project.root, "symbolic-ref", "--quiet", "--short", "HEAD")
    if code != 0 or not branch:
        return "HEAD is not on any remote branch, and not on a branch: check one out, then push it"
    if util.git(project.root, "rev-parse", "--abbrev-ref", "--symbolic-full-name", "@{upstream}")[0] == 0:
        return "HEAD is not on any remote branch: `git push`"
    code, remotes, _ = util.git(project.root, "remote")
    remote = "origin" if "origin" in remotes.split() else (remotes.split() or ["<remote>"])[0]
    return "HEAD is not on any remote branch, and %s has no upstream: `git push -u %s %s`" % (branch, remote, branch)


def dod_remove(project, task: dict, item_id: str, why: str) -> dict:
    """Take an acceptance item away. Like a waiver it changes what done means, so it is kept and reported."""
    if not why.strip():
        raise util.HarnessError("removing an acceptance item needs --why: it is shown in the final report")
    item = _item(task, item_id)
    task["dod"].remove(item)
    gone = {"id": item["id"], "text": item["text"], "why": util.one_line(why, 240), "at": util.iso(util.now())}
    task.setdefault("removed", []).append(gone)
    _note(task, "dod.rm %s (%s): %s" % (item["id"], item["text"], gone["why"]))
    save(project, task)
    journal.log("dod.rm", project=project, task=task["id"], item=item["id"], text=item["text"], why=gone["why"])
    return gone


def dod_waive(project, task: dict, item_id: str, why: str) -> dict:
    if not why.strip():
        raise util.HarnessError("a waiver needs --why: it is shown in the handoff and the final report")
    item = _item(task, item_id)
    item.update({"status": "waived", "why": util.one_line(why, 240), "at": util.iso(util.now())})
    _note(task, "dod.waive %s: %s" % (item["id"], item["why"]))
    save(project, task)
    journal.log("dod.waive", project=project, task=task["id"], item=item["id"], why=item["why"])
    return item


def dod_attest(project, task: dict, item_id: str, evidence_text: str) -> dict:
    if not evidence_text.strip():
        raise util.HarnessError("an attestation needs --evidence: what you did and where the proof is")
    item = _item(task, item_id)
    if item.get("check"):
        raise util.HarnessError("%s has a check command; it passes by running, not by attestation" % item["id"])
    item.update({"status": "attested", "evidence": evidence_text.strip(), "at": util.iso(util.now()),
                 "head": util.git_head(project.root)[:12]})
    _note(task, "dod.attest %s" % item["id"])
    save(project, task)
    return item


def amend(project, task: dict, what: str, **fields) -> dict:
    """Change fields of a task and say so in its history."""
    for key, value in fields.items():
        task[key] = value
    _note(task, what)
    save(project, task)
    journal.log("task.amend", project=project, task=task["id"], what=what)
    return task


def set_state(project, task: dict, state: str, why: str = "", hold: dict | None = None) -> dict:
    """Move a task to ``state``. ``hold`` marks a pause as somebody's word: the queue does not offer it again."""
    if state not in STATES:
        raise util.HarnessError("unknown state %s" % state)
    previous = task["state"]
    task["state"] = state
    if state == "active" and not task.get("started"):
        task["started"] = util.iso(util.now())
    if state != "blocked":
        task["blocked"] = None
    if state != "paused":
        task.pop("hold", None)  # "the human said to leave it" lasts as long as the pause
    elif hold:
        task["hold"] = dict(hold, at=util.iso(util.now()))
    if state in ("done", "cancelled"):
        task["closed"] = util.iso(util.now())
        if get_focus(project) == task["id"]:
            set_focus(project, "")
    _note(task, "%s -> %s%s" % (previous, state, (": " + why) if why else ""))
    save(project, task)
    journal.log("task.state", project=project, task=task["id"], state=state, previous=previous, why=why)
    return task


def focus(project, task: dict, reopen: str = "") -> dict:
    """Put ``task`` in hand; whatever was in hand is paused, not forgotten.

    A cancelled task comes back only with ``reopen`` — on whose word, in a few
    words: a cancellation must be something its owner can take back. A task that
    was closed as done stays closed; its close was verified.
    """
    if task["state"] == "done" or (task["state"] == "cancelled" and not reopen):
        raise util.HarnessError("%s is %s: it cannot be taken in hand again. Follow-up work is a new task "
                                "(`harness task new \"...\"`)." % (task["id"], task["state"]))
    if task["state"] == "cancelled":
        task.pop("closed", None)
        set_state(project, task, "paused", "taken up again — %s" % reopen)
    current = focused(project)
    if current is not None and current["id"] != task["id"] and current["state"] == "active":
        set_state(project, current, "paused", "focus moved to %s" % task["id"])
    set_focus(project, task["id"])
    if task["state"] in ("queued", "paused", "stalled"):
        set_state(project, task, "active")
    return task


def block(project, task: dict, reason: str, need: str) -> dict:
    if not reason.strip() or not need.strip():
        raise util.HarnessError("blocking needs --reason (the fact) and --need (what only the human can provide)")
    task["blocked"] = {"reason": util.one_line(reason, 300), "need": util.one_line(need, 300),
                       "since": util.iso(util.now())}
    blocked = task["blocked"]
    previous = task["state"]
    task["state"] = "blocked"
    _note(task, "%s -> blocked: %s" % (previous, blocked["reason"]))
    save(project, task)
    journal.log("task.state", project=project, task=task["id"], state="blocked", previous=previous,
                why=blocked["reason"], need=blocked["need"])
    return task


# --- Definition of Done -----------------------------------------------------------------------

def _result(item_id: str, text: str, source: str, status: str, detail: str = "", evidence_id: str = "") -> dict:
    return {"id": item_id, "text": text, "source": source, "status": status,
            "detail": detail, "evidence": evidence_id}


def change_base(project, task: dict) -> str:
    """The commit a task's change is measured from: where the branch left the default branch, or where
    the task began — whichever reaches further back.

    Either alone goes blind. On a feature branch the task may have begun after the first commits.
    On the default branch, pushed work has no distance left to the remote, and only the task's own
    starting point still shows it.
    """
    branch_point = util.git_base(project.root, project.config["project"].get("base", ""))
    start = task.get("base") or ""
    if not (start and branch_point):
        return start or branch_point
    older, _, _ = util.git(project.root, "merge-base", "--is-ancestor", start, branch_point)
    return start if older == 0 else branch_point  # diverged or unknown start: the branch point still holds


def _cache_path(project) -> Path:
    return project.local_dir / "dod-cache.json"


class _Evaluation:
    """One pass over every item, sharing the tree identity and the change set."""

    def __init__(self, project, task: dict, run: bool):
        self.project, self.task, self.run = project, task, run
        self.is_git = util.git_toplevel(project.root) is not None
        self.content = util.git_content_id(project.root, exclude=project.config["state"]["dir"]) if self.is_git else ""
        self._changed = None
        self._changed_known = False
        self.cache = util.read_json(_cache_path(project), {}) or {}
        self.cache_dirty = False

    def changed(self):
        if not self._changed_known:
            self._changed_known = True
            if self.is_git:
                self._changed = util.git_changed_files(self.project.root, change_base(self.project, self.task))
        return self._changed

    def applies(self, when) -> bool:
        if not when:
            return True
        changed = self.changed()
        if changed is None:
            return True  # cannot tell what changed: the item applies
        return any(util.glob_match(path, pattern) for path in changed for pattern in when)

    def command(self, item_id: str, text: str, source: str, command: str, timeout_minutes) -> dict:
        key = util.digest(command + "\0" + self.content, 24) if self.content else ""
        hit = self.cache.get(key) if key else None
        if hit:
            return _result(item_id, text, source, "pass", "cached: unchanged since %s" % hit.get("at", ""),
                           hit.get("evidence", ""))
        if not self.run:
            return _result(item_id, text, source, "fail", "not run on this tree yet")
        try:
            timeout = float(timeout_minutes) * 60 if timeout_minutes else None
        except (TypeError, ValueError):
            timeout = None
        meta = evidence.run_recorded(self.project, command, label=item_id, task_id=self.task["id"],
                                     timeout=timeout)
        if meta["exit_code"] == 0:
            if key:
                self.cache[key] = {"at": meta["started"], "evidence": meta["id"], "item": item_id}
                self.cache_dirty = True
            return _result(item_id, text, source, "pass", "%.1fs" % meta["duration_s"], meta["id"])
        reason = "timed out" if meta.get("timed_out") else "exit %s" % meta["exit_code"]
        detail = "%s — `%s`\n%s" % (reason, util.one_line(command, 120), meta["tail"])
        return _result(item_id, text, source, "fail", detail, meta["id"])

    def finish(self) -> None:
        if self.cache_dirty:
            # Keep the newest receipts only; the file is a cache, not a record.
            ordered = sorted(self.cache.items(), key=lambda pair: pair[1].get("at", ""))[-200:]
            util.write_json(_cache_path(self.project), dict(ordered))


def evaluate(project, task: dict, run: bool = True) -> list:
    """Every DoD item with a verdict: pass, fail, skip or waived.

    With ``run=False`` nothing is executed: command items pass only from a
    receipt for exactly this tree, which is what the stop hook needs.
    """
    from . import auth, inbox, leases  # late imports keep module load light for hooks

    cfg = project.config
    # What is checked is the contract the human accepted, not whatever the file says this minute.
    dispute = contract.review(project, task["id"], os.environ.get("HARNESS_SESSION", ""))
    terms = contract.in_force(project)
    disabled = set(terms["disable"])
    ev = _Evaluation(project, task, run)
    results = []
    if dispute["state"] != "ok":
        results.append(_result("contract", "The project contract is the one the human accepted", "generic", "fail",
                               contract.describe(dispute)))

    for item_id, text in BUILTIN_ITEMS:
        if item_id in disabled:
            continue
        if item_id == "acceptance":
            results.append(_result(item_id, text, "generic", "pass") if task["dod"] else _result(
                item_id, text, "generic", "fail",
                "no task-specific item: `harness dod add \"<what must be true>\" [--check \"<command>\"]`"))
        elif item_id == "leases":
            leases.forget_gone(project, task["id"])
            held = leases.held_for(project, task["id"])
            results.append(_result(item_id, text, "generic", "pass") if not held else _result(
                item_id, text, "generic", "fail",
                "still held: %s — `harness gc --task %s`" % (
                    ", ".join("%s %s" % (lease["kind"], util.truncate(lease["ref"], 40)) for lease in held[:4]),
                    task["id"])))
        elif item_id == "inbox":
            # A session answers for the messages it was sent; what another session left shows in the brief.
            waiting = inbox.untriaged(project, session=os.environ.get("HARNESS_SESSION") or None)
            results.append(_result(item_id, text, "generic", "pass") if not waiting else _result(
                item_id, text, "generic", "fail",
                "untriaged: %s — `harness inbox triage <id> --kind ...`" % ", ".join(m["id"] for m in waiting[:8])))
        elif item_id == "approvals":
            try:
                pending = [r for r in auth.pending(project) if r.get("task") in ("", task["id"])]
            except util.HarnessError as exc:
                results.append(_result(
                    item_id, text, "generic", "fail",
                    "%s — only the human can repair it: `harness task block --reason \"the record of approvals "
                    "cannot be read\" --need \"repair or reset it\"`" % util.one_line(str(exc), 200)))
                continue
            results.append(_result(item_id, text, "generic", "pass") if not pending else _result(
                item_id, text, "generic", "fail",
                "waiting for the human: %s — took a route that does not need it? `harness auth withdraw <id> "
                "--why \"<what you did instead>\"`; cannot finish without it? `harness task block --reason "
                "\"<fact>\" --need \"approve <id>\"`" % ", ".join(r["id"] for r in pending[:8])))
        elif item_id == "handoff":
            problems = handoff.check(project, task)
            results.append(_result(item_id, text, "generic", "pass") if not problems else _result(
                item_id, text, "generic", "fail", "; ".join(problems[:4])))
        elif item_id == "verify":
            command = terms["verify"]
            if not command:
                results.append(_result(item_id, text, "generic", "skip",
                                       "no [gates] verify command in .harness/project.toml"))
            else:
                results.append(ev.command(item_id, text, "generic", command, cfg["gates"].get("timeout_minutes")))
        elif item_id == "committed":
            results.append(_committed(project, text, ev.is_git))
        elif item_id == "pushed":
            if not ev.is_git or not util.git_has_remote(project.root):
                results.append(_result(item_id, text, "generic", "skip", "no git remote"))
            elif util.git_is_pushed(project.root):
                results.append(_result(item_id, text, "generic", "pass"))
            else:
                results.append(_result(item_id, text, "generic", "fail", _how_to_push(project)))

    for item_id, extra in terms["items"].items():
        command = str(extra.get("run") or "").strip()
        text = str(extra.get("text") or item_id)
        if not command or item_id in disabled:
            continue
        if not ev.applies(extra.get("when")):
            results.append(_result(item_id, text, "project", "skip", "no matching change"))
            continue
        results.append(ev.command(item_id, text, "project", command,
                                  extra.get("timeout_minutes") or cfg["gates"].get("timeout_minutes")))

    for item in task["dod"]:
        if item["status"] == "waived":
            results.append(_result(item["id"], item["text"], "task", "waived", item.get("why", "")))
        elif item.get("check"):
            if not ev.applies(item.get("when")):
                results.append(_result(item["id"], item["text"], "task", "skip", "no matching change"))
            else:
                results.append(ev.command(item["id"], item["text"], "task", item["check"],
                                          cfg["gates"].get("timeout_minutes")))
        elif item["status"] == "attested":
            results.append(_result(item["id"], item["text"], "task", "pass",
                                   "attested: %s" % util.one_line(item.get("evidence", ""), 140)))
        else:
            results.append(_result(
                item["id"], item["text"], "task", "fail",
                "no check command: `harness dod attest %s --evidence \"<what you did, where the proof is>\"`"
                % item["id"]))
    ev.finish()
    _remember(project, task, results, ev.content)
    return results


def run_verify(project, task: dict | None = None) -> dict:
    """Run the project's verification gate, recorded as evidence and remembered for this tree."""
    cfg = project.config
    command = contract.in_force(project)["verify"]
    if not command:
        raise util.HarnessError("no verification command: set [gates] verify in %s"
                                % project.relative(project.config_path))
    ev = _Evaluation(project, task or {"id": ""}, run=True)
    result = ev.command("verify", "The project's verification passes on this tree", "generic", command,
                        cfg["gates"].get("timeout_minutes"))
    ev.finish()
    return result


def _committed(project, text: str, is_git: bool) -> dict:
    if not is_git:
        return _result("committed", text, "generic", "skip", "not a git repository")
    entries = util.git_status(project.root)
    if entries is None:
        return _result("committed", text, "generic", "fail", "cannot read git status (run `git status`)")
    state_dir = project.config["state"]["dir"].rstrip("/") + "/"
    stray = []
    for _code, path in entries:
        # harness commits its own bookkeeping when the task closes
        if path.startswith(state_dir) or path.startswith(".harness/local/"):
            continue
        stray.append(path)
    if not stray:
        return _result("committed", text, "generic", "pass")
    shown = ", ".join(stray[:5]) + (" (+%d more)" % (len(stray) - 5) if len(stray) > 5 else "")
    return _result("committed", text, "generic", "fail", "uncommitted: %s" % shown)


def _remember(project, task: dict, results: list, content: str) -> None:
    """Keep the last verdicts per checkout so the stop hook can answer without running anything."""
    util.write_json(project.local_dir / "dod-last.json", {
        "task": task["id"], "at": util.iso(util.now()), "content": content,
        "results": [{"id": r["id"], "status": r["status"]} for r in results],
    })


def last_verdicts(project, task: dict) -> dict | None:
    """The verdicts of the last check of this task in this checkout, without running anything."""
    data = util.read_json(project.local_dir / "dod-last.json")
    if not isinstance(data, dict) or data.get("task") != task["id"]:
        return None
    return data


def gaps(results: list) -> list:
    return [result for result in results if result["status"] == "fail"]


def summarize(results: list) -> str:
    done = sum(1 for result in results if result["status"] in ("pass", "waived", "skip"))
    return "%d/%d" % (done, len(results))


def close(project, task: dict, summary: str, results: list) -> dict:
    """Mark a task done. The caller has already seen every item pass."""
    task["summary"] = util.one_line(summary, 200)
    task["result"] = {
        "head": util.git_head(project.root),
        "at": util.iso(util.now()),
        "items": [{"id": r["id"], "status": r["status"], "evidence": r["evidence"]} for r in results],
    }
    set_state(project, task, "done", task["summary"])
    return task


# --- keeping state in git --------------------------------------------------------------------------

def state_is_tracked(project) -> bool:
    """False when the project keeps task state out of git (the state dir is ignored)."""
    if util.git_toplevel(project.root) is None:
        return False
    code, _, _ = util.git(project.root, "check-ignore", "-q", project.config["state"]["dir"] + "/x")
    return code != 0


def commit_state(project, task: dict, action: str, push: bool | None = None) -> list:
    """Commit (and push) the task's record and handoff. Returns human-readable outcome lines."""
    sync = project.config["sync"]
    if not state_is_tracked(project):
        return []
    directory = project.relative(task_dir(project, task["id"]))
    util.git(project.root, "add", "--", directory)
    code, staged, _ = util.git(project.root, "diff", "--cached", "--name-only", "--", directory)
    if code != 0 or not staged.strip():
        return []
    message = str(sync.get("message") or "chore(harness): {action} {task} — {summary}").format(
        action=action, task=task["id"], summary=task.get("summary") or task["title"])
    code, _, err = util.git(project.root, "commit", "-q", "-m", message, "--", directory, timeout=300)
    if code != 0:
        return ["warning: could not commit %s (%s) — commit it yourself" % (directory, util.one_line(err, 160))]
    lines = ["committed %s (%s)" % (directory, util.git_head(project.root)[:10])]
    want_push = sync.get("auto_push", True) if push is None else push
    if want_push:
        code, _, _ = util.git(project.root, "rev-parse", "--abbrev-ref", "--symbolic-full-name", "@{u}")
        if code != 0 and not util.git_has_remote(project.root):
            lines.append("not pushed: this repository has no remote")
        elif code != 0:
            lines.append("not pushed: the branch has no upstream (`git push -u <remote> %s`)"
                         % (util.git_branch(project.root) or "<branch>"))
        else:
            code, _, err = util.git(project.root, "push", "-q", timeout=300)
            lines.append("pushed" if code == 0 else
                         "warning: push failed (%s) — push it yourself" % util.one_line(err, 160))
    return lines

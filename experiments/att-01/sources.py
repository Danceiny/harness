"""ATT-01 read-only source adapter: map what needs a human from the real `harness` binary.

Reads only these commands (never a write command):
  harness auth list --json
  harness auth show <id>
  harness task list --json
  harness dod check --json --no-run -t <task>   (run against a private copy of HARNESS_HOME, see below)
  harness evidence list -t <task> --json

Why `dod check` runs against a copy: on current main, `harness dod check --no-run` records the
last verdicts in `<HARNESS_HOME>/engineers/<name>/projects/<project>/checkouts/<checkout>/dod-last.json`
and appends a `dod.check` line to the journal. The adapter must leave HARNESS_HOME byte-identical,
so it copies HARNESS_HOME to a temporary directory and runs `dod check` there; the copy is removed
afterwards. `harness brief` (default mode) also writes `dod-last.json` (through economics score) and
is not called.

Missing or unreadable output is reported in `problems`; the adapter fails open and never invents
an item. No network, no notification, no approval, no gate.
"""
from __future__ import annotations

import hashlib
import json
import os
import re
import shutil
import subprocess
import tempfile
from datetime import datetime, timezone

OWNER = "human"
OPEN_STATES = ("queued", "active", "paused", "blocked", "stalled")
HUMAN_STATES = ("blocked", "paused", "stalled")
# Failing DoD items that are decisions for the human. The generic `approvals` item duplicates
# the pending authorization requests mapped from `auth list`, so it is skipped here.
SKIPPED_DOD_ITEMS = ("approvals",)

AUTH_LINE = re.compile(r"^(.*) ?\((R-\d{8}-[0-9a-f]+)\) \[([a-z-]+)\] ([^/\s]+)/(.*)$")
AUTH_ASKED = re.compile(r"^Asked: (\S+)\s+\(([^)]*)\)\s*$")
AUTH_PROJECT = re.compile(r"^Project: (.*?)(?:\s\s+task: (?:.* \()?([^\s()]+)\)?)?\s*$")
AUTH_WHY = re.compile(r"^Why it asks: (.*)$")
AUTH_COMMAND = re.compile(r"^Command: (.*)$")
EVIDENCE_ID = re.compile(r"^(E-\d{8}-[0-9a-f]+)\b")


def now_iso():
    return datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def _fingerprint(event):
    material = {key: value for key, value in event.items() if key not in ("revision", "fingerprint")}
    raw = json.dumps(material, sort_keys=True, ensure_ascii=False, separators=(",", ":"))
    return hashlib.sha256(raw.encode("utf-8")).hexdigest()[:16]


def _make_event(task, kind, scope, request, owner, deadline, delay_cost, recommendation,
                evidence, active_harm, reversible, stream):
    event = {
        "task": task,
        "kind": kind,
        "scope": scope,
        "request": request,
        "revision": 1,
        "action": "needs_human",
        "active_harm": bool(active_harm),
        "deadline": deadline,
        "reversible": bool(reversible),
        "owner": owner,
        "delay_cost": delay_cost,
        "recommendation": recommendation,
        "evidence": evidence,
        "source": "harness",
        "stream": stream,
    }
    event["fingerprint"] = _fingerprint(event)
    return event


# --- pure parsers -----------------------------------------------------------------------------

def parse_auth_list(text):
    """Use the snapshot fields. Retain legacy transcript support for offline replays."""
    if text.lstrip().startswith("{"):
        rows = json.loads(text).get("requests")
        keys = ("id", "state", "scenario", "scope", "what", "task", "created")
        if not isinstance(rows, list) or any(
            not isinstance(row, dict) or any(not isinstance(row.get(k), str) for k in keys)
            or not re.fullmatch(r"R-\d{8}-[0-9a-f]+", row["id"]) for row in rows
        ):
            raise ValueError("invalid authorization snapshot")
        return rows
    requests = []
    for line in text.splitlines():
        line = line.strip()
        if not line:
            continue
        match = AUTH_LINE.match(line)
        if not match:
            if line.startswith("No "):
                continue
            raise ValueError("unrecognized auth list line: %r" % line)
        what, ident, state, scenario, scope = match.groups()
        requests.append({
            "id": ident,
            "state": state,
            "scenario": scenario,
            "scope": scope,
            "what": what.strip(),
        })
    return requests


def parse_auth_show(text):
    info = {"task": "", "asked": "", "where": "", "why": "", "command": ""}
    for line in text.splitlines():
        match = AUTH_PROJECT.match(line)
        if match and line.startswith("Project: "):
            info["where"] = match.group(1).strip()
            info["task"] = (match.group(2) or "").strip()
            continue
        match = AUTH_ASKED.match(line)
        if match:
            info["asked"] = match.group(1)
            continue
        match = AUTH_WHY.match(line)
        if match:
            info["why"] = match.group(1).strip()
            continue
        match = AUTH_COMMAND.match(line)
        if match:
            info["command"] = match.group(1).strip()
            continue
    return info


def parse_evidence_ids(text):
    ids = []
    for line in text.splitlines():
        match = EVIDENCE_ID.match(line.strip())
        if match:
            ids.append(match.group(1))
    return ids


def is_active_harm(task, blocked=None):
    """Documented rule: active harm is true only when the data says it is already happening:
    the task's severity class is `incident`, or the blocked reason says `already happening`."""
    if (task.get("severity") or "") == "incident":
        return True
    reason = (blocked or task.get("blocked") or {}).get("reason") or ""
    return "already happening" in reason.lower()


def _real(path):
    return os.path.realpath(path) if path else ""


def select_tasks(tasks, project_root):
    """Open tasks of this project (all open tasks when the directory is not an adopted project)."""
    root = _real(project_root)
    selected = []
    for task in tasks:
        if not isinstance(task, dict) or not task.get("id"):
            continue
        if task.get("state") not in OPEN_STATES:
            continue
        if root and _real(task.get("root") or "") != root:
            continue
        selected.append(task)
    selected.sort(key=lambda task: task["id"])
    return selected


def blocker_event(task):
    state = task.get("state", "")
    blocked = task.get("blocked") if isinstance(task.get("blocked"), dict) else None
    hold = task.get("hold") if isinstance(task.get("hold"), dict) else None
    history = task.get("history") if isinstance(task.get("history"), list) else []
    task_id = task["id"]

    if state == "blocked" and blocked is not None:
        reason = (blocked.get("reason") or "").strip()
        need = (blocked.get("need") or "").strip()
        delay_cost = "blocked: %s — needs: %s" % (reason or "(reason not recorded)", need or "(need not recorded)")
        recommendation = (blocked.get("recommend") or "").strip()
        parts = [task_id]
        tried = [entry for entry in (blocked.get("tried") or []) if isinstance(entry, str) and entry.strip()]
        if tried:
            parts.append("tried: " + "; ".join(tried))
        why_human = (blocked.get("why_human") or "").strip()
        if why_human:
            parts.append("why human: " + why_human)
        if blocked.get("since"):
            parts.append("since " + str(blocked["since"]))
        evidence = " — ".join(parts)
    elif state == "paused":
        why = ""
        for entry in reversed(history):
            what = (entry.get("what") or "") if isinstance(entry, dict) else ""
            if "-> paused" in what:
                _, _, why = what.partition("-> paused")
                why = why.lstrip(": ").strip()
                if why:
                    break
        asked = ""
        if hold:
            asked = " (paused by %s at %s)" % (hold.get("by", "?"), hold.get("at", "?")) if hold.get("at") else ""
        delay_cost = "paused: %s%s" % (why or (task.get("title") or "task is paused"), asked)
        recommendation = ""
        evidence = task_id
    else:
        last = ""
        for entry in reversed(history):
            if isinstance(entry, dict) and entry.get("what"):
                last = entry["what"]
                break
        delay_cost = "stalled: %s%s" % (task.get("title") or "task is stalled",
                                        (" (last: %s)" % last) if last else "")
        recommendation = ""
        evidence = task_id

    return _make_event(
        task=task_id,
        kind="blocker",
        scope=state or "blocked",
        request=task_id,
        owner=OWNER,
        deadline=task.get("deadline") or None,
        delay_cost=delay_cost,
        recommendation=recommendation,
        evidence=evidence,
        active_harm=is_active_harm(task, blocked),
        reversible=False,
        stream="tasks",
    )


def approval_event(request, show=None, tasks_by_id=None):
    ident = request["id"]
    scenario = request.get("scenario", "")
    scope = request.get("scope", "")
    what = request.get("what", "")
    info = show or {}
    task_id = request.get("task", info.get("task", ""))
    task = (tasks_by_id or {}).get(task_id) if task_id else None
    asked = request.get("created", info.get("asked", ""))
    deadline = task.get("deadline") if isinstance(task, dict) else None
    delay_cost = "approval pending since %s: %s" % (asked, what) if asked else "approval pending: %s" % what
    recommendation = (
        "approve or deny %s as the human (harness auth show %s shows the request; "
        "harness auth approve %s / harness auth deny %s)" % (ident, ident, ident, ident)
    )
    evidence = "%s — %s" % (ident, what) if what else ident
    if task_id:
        evidence += " (task %s)" % task_id
    return _make_event(
        task=task_id or "",
        kind="approval",
        scope="%s/%s" % (scenario, scope),
        request=ident,
        owner=OWNER,
        deadline=deadline,
        delay_cost=delay_cost,
        recommendation=recommendation,
        evidence=evidence,
        active_harm=is_active_harm(task) if isinstance(task, dict) else False,
        reversible=False,
        stream="auth",
    )


def verification_events(task, report, evidence_ids=None):
    task_id = task["id"]
    events = []
    results = report.get("results") if isinstance(report, dict) else None
    if not isinstance(results, list):
        return events
    for item in results:
        if not isinstance(item, dict):
            continue
        if item.get("status") != "fail":
            continue
        item_id = item.get("id") or ""
        if not item_id or item_id in SKIPPED_DOD_ITEMS:
            continue
        text = item.get("text") or ""
        detail = (item.get("detail") or "").strip()
        evidence = "%s DoD %s: %s" % (task_id, item_id, text)
        if item.get("evidence"):
            evidence += " — evidence: %s" % item["evidence"]
        if evidence_ids:
            evidence += " — recent evidence: %s" % ", ".join(evidence_ids[:3])
        events.append(_make_event(
            task=task_id,
            kind="verification",
            scope=item_id,
            request="%s:%s" % (task_id, item_id),
            owner=OWNER,
            deadline=task.get("deadline") or None,
            delay_cost="DoD %s failing: %s" % (item_id, text),
            recommendation=detail,
            evidence=evidence,
            active_harm=is_active_harm(task),
            reversible=True,
            stream="dod",
        ))
    return events


def map_task_events(tasks, project_root, auth_list_text, auth_shows, dod_docs, evidence_lists, problems):
    """Pure mapping for one poll: approvals + blockers + failing DoD items of the open tasks."""
    problems = list(problems or [])
    events = []
    if auth_list_text is not None and auth_list_text != "":
        try:
            requests = parse_auth_list(auth_list_text)
        except ValueError as error:
            problems.append("auth list unreadable: %s" % error)
            requests = []
        tasks_by_id = {task["id"]: task for task in (tasks or []) if isinstance(task, dict) and task.get("id")}
        for request in requests:
            if request["state"] != "pending":
                continue
            ident = request["id"]
            show = (auth_shows or {}).get(ident) or {}
            out = show.get("out", "")
            code = show.get("exit")
            if code in (0, 4):
                # Answered (approved -> 0) or denied/gone (4): no longer pending.
                continue
            if code not in (None, 3):
                problems.append("auth show %s exited %s; keeping the pending line from auth list" % (ident, code))
            info = parse_auth_show(out) if out else {}
            events.append(approval_event(request, info, tasks_by_id))

    selected = select_tasks(tasks or [], project_root)
    for task in selected:
        if task.get("state") in HUMAN_STATES:
            events.append(blocker_event(task))
        report = (dod_docs or {}).get(task["id"])
        if isinstance(report, dict):
            evidence_ids = parse_evidence_ids((evidence_lists or {}).get(task["id"], ""))
            events.extend(verification_events(task, report, evidence_ids))
    events.sort(key=lambda event: (event["task"], event["kind"], event["scope"], event["request"]))
    return events


# --- real binary runner -----------------------------------------------------------------------

def resolve_binary(binary=None):
    here = os.path.dirname(os.path.abspath(__file__))
    repo = os.path.dirname(os.path.dirname(here))
    return binary or os.environ.get("HARNESS_BIN") or os.path.join(repo, "target", "debug", "harness")


class Runner(object):
    def __init__(self, binary, cwd, harness_home, now, home):
        self.binary = binary
        self.cwd = cwd
        self.harness_home = harness_home
        self.now = now
        self.home = home
        self.commands = []

    def env(self, harness_home=None):
        env = {
            "PATH": os.environ.get("PATH", "/usr/bin:/bin"),
            "HOME": self.home,
            "HARNESS_HOME": harness_home or self.harness_home,
            "LANG": "en_US.UTF-8",
            "TZ": "UTC",
            "GIT_CONFIG_NOSYSTEM": "1",
            "GIT_CONFIG_GLOBAL": os.devnull,
        }
        if self.now:
            env["HARNESS_NOW"] = self.now
        return env

    def run(self, args, harness_home=None):
        self.commands.append(list(args))
        try:
            proc = subprocess.run(
                [self.binary] + list(args),
                cwd=self.cwd,
                env=self.env(harness_home),
                stdin=subprocess.DEVNULL,
                stdout=subprocess.PIPE,
                stderr=subprocess.PIPE,
                text=True,
            )
        except OSError as error:
            return None, "", str(error)
        return proc.returncode, proc.stdout, proc.stderr


def read_harness_events(binary, cwd, harness_home, now, home=None):
    """Read the harness binary's read-only commands and map what needs a human into events.

    Returns {"events": [...], "problems": [...], "streams": {"auth": bool, "tasks": bool,
    "dod": [task ids read]}, "commands": [[argv...], ...], "sandboxed": bool}. Never writes to
    `harness_home`; writes nothing at all. Missing or unreadable output is reported in `problems`.
    """
    binary = resolve_binary(binary)
    cwd = os.path.abspath(cwd or ".")
    related = {"events": [], "problems": [], "streams": {"auth": False, "tasks": False, "dod": []},
               "commands": [], "sandboxed": False}
    if not binary or not os.path.isfile(binary) or not os.access(binary, os.X_OK):
        related["problems"].append("harness binary not found or not executable: %s" % binary)
        return related
    if not harness_home or not os.path.isdir(harness_home):
        related["problems"].append("HARNESS_HOME directory not found: %s" % harness_home)
        return related
    if not os.path.isdir(cwd):
        related["problems"].append("cwd directory not found: %s" % cwd)
        return related

    own_home = None
    if not home:
        home = own_home = tempfile.mkdtemp(prefix="att01-user-home-")
    else:
        os.makedirs(home, exist_ok=True)
    runner = Runner(binary, cwd, harness_home, now, home)
    problems = []
    try:
        # 1. Pending authorization requests (project-scoped, like the human's `harness auth list`).
        auth_text = None
        code, out, err = runner.run(["auth", "list", "--json"])
        if code is None:
            problems.append("auth list could not run: %s" % err.strip())
        elif code != 0:
            problems.append("auth list exited %s: %s" % (code, _one_line(err or out)))
        else:
            auth_text = out
            related["streams"]["auth"] = True
        auth_shows = {}
        if auth_text:
            try:
                pending = [request for request in parse_auth_list(auth_text) if request["state"] == "pending"]
            except ValueError as error:
                problems.append("auth list unreadable: %s" % error)
                pending = []
            for request in pending:
                ident = request["id"]
                code, out, err = runner.run(["auth", "show", ident])
                if code is None:
                    problems.append("auth show %s could not run: %s" % (ident, err.strip()))
                    continue
                auth_shows[ident] = {"exit": code, "out": out}
                if code not in (0, 3, 4):
                    problems.append("auth show %s exited %s: %s" % (ident, code, _one_line(err or out)))

        # 2. Open tasks of this project.
        tasks = None
        code, out, err = runner.run(["task", "list", "--json"])
        if code is None:
            problems.append("task list --json could not run: %s" % err.strip())
        elif code != 0:
            problems.append("task list --json exited %s: %s" % (code, _one_line(err or out)))
        else:
            try:
                tasks = json.loads(out)
                if not isinstance(tasks, list):
                    raise ValueError("not a JSON array")
                related["streams"]["tasks"] = True
            except ValueError as error:
                problems.append("task list --json unreadable: %s" % error)
                tasks = None

        # 3. Failing DoD items and recent evidence, on a private copy of HARNESS_HOME so the
        #    real home stays byte-identical (`dod check --no-run` writes dod-last.json + journal).
        project_root = os.path.realpath(cwd) if os.path.isfile(
            os.path.join(cwd, ".harness", "project.toml")) else None
        selected = select_tasks(tasks or [], project_root) if tasks is not None else []
        dod_docs = {}
        evidence_lists = {}
        if selected:
            copy_root = None
            copy_home = None
            try:
                copy_root = tempfile.mkdtemp(prefix="att01-home-")
                copy_home = os.path.join(copy_root, "harness-home")
                shutil.copytree(harness_home, copy_home, symlinks=True)
                related["sandboxed"] = True
            except OSError as error:
                problems.append("could not copy HARNESS_HOME for dod check (dod items skipped): %s" % error)
                copy_home = None
            try:
                for task in selected:
                    task_id = task["id"]
                    if copy_home is not None:
                        code, out, err = runner.run(
                            ["dod", "check", "--json", "--no-run", "-t", task_id], harness_home=copy_home)
                        if code is None:
                            problems.append("dod check %s could not run: %s" % (task_id, err.strip()))
                        elif code not in (0, 2):
                            problems.append("dod check %s exited %s: %s" % (task_id, code, _one_line(err or out)))
                        else:
                            try:
                                doc = json.loads(out)
                                if not isinstance(doc, dict) or not isinstance(doc.get("results"), list):
                                    raise ValueError("no results array")
                                dod_docs[task_id] = doc
                                related["streams"]["dod"].append(task_id)
                            except ValueError as error:
                                problems.append("dod check %s unreadable: %s" % (task_id, error))
                    code, out, err = runner.run(["evidence", "list", "-t", task_id, "--json"])
                    if code == 0:
                        if out.lstrip().startswith("{"):
                            try:
                                rows = json.loads(out).get("evidence")
                                if not isinstance(rows, list) or any(
                                    not isinstance(row, dict) or not isinstance(row.get("id"), str)
                                    or not EVIDENCE_ID.fullmatch(row["id"]) for row in rows
                                ):
                                    raise ValueError("invalid evidence snapshot")
                                evidence_lists[task_id] = "\n".join(row["id"] for row in rows)
                            except ValueError as error:
                                problems.append("evidence list %s unreadable: %s" % (task_id, error))
                        else:
                            evidence_lists[task_id] = out
                    else:
                        problems.append("evidence list %s exited %s: %s" % (
                            task_id, code, _one_line(err or out)))
            finally:
                if copy_root:
                    shutil.rmtree(copy_root, ignore_errors=True)

        events = map_task_events(tasks, project_root, auth_text, auth_shows, dod_docs, evidence_lists, problems)
        related["events"] = events
        related["problems"] = problems
        related["commands"] = runner.commands
        return related
    finally:
        if own_home:
            shutil.rmtree(own_home, ignore_errors=True)


def _one_line(text):
    return " ".join((text or "").split())[:300]

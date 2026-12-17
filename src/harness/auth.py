"""Authorization: what can be undone is done; what cannot needs the human's yes.

* Actions are *reversible by default*: nothing here slows ordinary work.
* An irreversible action belongs to a **scenario** (money, external-message,
  data-loss, exposure, publish, owner-decision). Tripwire rules catch the cases
  a regular expression can see; the rest the agent declares with
  ``harness auth request``.
* The human's answers are remembered for good. Three approvals in a row for the
  same (scenario, scope, project) turn into a **standing grant**; a denial
  resets the count. Thresholds, scenarios and rules are the human's to tune in
  ``$HARNESS_HOME/policy.toml``.
* Only the human approves. The CLI refuses those commands without a terminal,
  and the tool hook refuses them inside an agent session.

The threat model is an over-eager agent, not an adversary with a shell: these
are tripwires and a memory, not a sandbox.
"""
from __future__ import annotations

import datetime as dt
import os
import re
import time
from pathlib import Path

from . import config, journal, notify, paths, toml_compat, util

ALLOW, ASK, DENY = "allow", "ask", "deny"
EXIT_ALLOW, EXIT_ASK, EXIT_DENY = 0, 3, 4
WILDCARD = "*"

_REQUEST_KEEP_DAYS = 30  # decided requests stay this long; the journal keeps them for good


# --- policy ----------------------------------------------------------------------------

class Rule:
    __slots__ = ("id", "scenario", "decision", "command", "tool", "path", "unless",
                 "scope", "scope_from", "reason", "source")

    def __init__(self, raw: dict, source: str):
        self.id = str(raw.get("id") or "").strip()
        self.scenario = str(raw.get("scenario") or "").strip()
        self.decision = str(raw.get("decision") or ASK).strip().lower()
        self.command = _compile(raw.get("command"))
        self.tool = _compile(raw.get("tool"))
        self.unless = _compile(raw.get("unless"))
        self.scope_from = _compile(raw.get("scope_from"))
        globs = raw.get("path") or []
        self.path = [globs] if isinstance(globs, str) else [str(item) for item in globs]
        self.scope = str(raw.get("scope") or self.id or self.scenario)
        self.reason = str(raw.get("reason") or "")
        self.source = source

    def matches(self, tool: str, command: str, path: str) -> bool:
        hit = False
        if self.command is not None and command and self.command.search(command):
            hit = True
        if not hit and self.tool is not None and tool and self.tool.search(tool):
            hit = True
        if not hit and self.path and path:
            hit = any(util.glob_match(path, pattern) for pattern in self.path)
        if not hit:
            return False
        if self.unless is not None and self.unless.search(command or tool or path or ""):
            return False
        return True

    def scope_for(self, command: str) -> str:
        if "{0}" not in self.scope:
            return self.scope
        value = "local"
        if self.scope_from is not None and command:
            match = self.scope_from.search(command)
            if match and match.groups() and match.group(1):
                value = match.group(1).lower()
        return self.scope.replace("{0}", value)


def _compile(pattern):
    if not pattern:
        return None
    return re.compile(str(pattern))


class Policy:
    def __init__(self):
        self.scenarios: dict = {}
        self.rules: list = []
        self.auto_after = 3
        self.problems: list = []

    def scenario(self, name: str) -> dict:
        return self.scenarios.get(name) or {}

    def mode(self, name: str) -> str:
        mode = str(self.scenario(name).get("mode") or ASK).lower()
        return mode if mode in (ALLOW, ASK, DENY) else ASK

    def threshold(self, name: str) -> int:
        value = self.scenario(name).get("auto_after", self.auto_after)
        try:
            return max(0, int(value))
        except (TypeError, ValueError):
            return self.auto_after


def _read_policy_file(path: Path, policy: Policy) -> dict:
    try:
        return toml_compat.load(path)
    except FileNotFoundError:
        return {}
    except (toml_compat.TomlError, OSError) as exc:
        policy.problems.append("%s: %s" % (path, exc))
        return {}


def _add_rules(policy: Policy, raw_rules, source: str, front: list, tighten_only: bool = False) -> None:
    for raw in raw_rules or []:
        if not isinstance(raw, dict):
            continue
        try:
            rule = Rule(raw, source)
        except re.error as exc:
            policy.problems.append("%s rule %r: bad regular expression (%s)" % (source, raw.get("id"), exc))
            continue
        if not rule.id:
            policy.problems.append("%s: a rule has no id" % source)
            continue
        if rule.command is None and rule.tool is None and not rule.path:
            policy.problems.append("%s rule %s: needs `command`, `tool` or `path`" % (source, rule.id))
            continue
        if rule.decision not in (ALLOW, ASK, DENY):
            policy.problems.append("%s rule %s: decision must be ask, allow or deny" % (source, rule.id))
            continue
        if tighten_only and rule.decision == ALLOW:
            # A repository must not be able to grant itself authority.
            policy.problems.append("%s rule %s: a project rule cannot allow; ignored" % (source, rule.id))
            continue
        if rule.decision != ALLOW and rule.scenario not in policy.scenarios:
            policy.problems.append("%s rule %s: unknown scenario %r, treated as owner-decision"
                                   % (source, rule.id, rule.scenario))
            rule.scenario = "owner-decision"
        front.append(rule)


_policy_cache: dict = {}


def load_policy(project=None, refresh: bool = False) -> Policy:
    """Built-in policy, overlaid by the engineer's, tightened by the project's."""
    key = (str(paths.home()), str(project.root) if project is not None else "")
    if not refresh and key in _policy_cache:
        return _policy_cache[key]
    policy = Policy()
    builtin = toml_compat.load(paths.DATA / "policy.default.toml")
    user = _read_policy_file(paths.policy_file(), policy)

    policy.scenarios = config.deep_merge(builtin.get("scenario") or {}, user.get("scenario") or {})
    try:
        policy.auto_after = int(config.load_engineer()["auth"].get("auto_after", 3))
    except (TypeError, ValueError):
        policy.auto_after = 3
    # The threshold: engineer.toml [auth] auto_after, overridden by policy.toml [defaults].
    override = (user.get("defaults") or {}).get("auto_after")
    if override is not None:
        try:
            policy.auto_after = max(0, int(override))
        except (TypeError, ValueError):
            policy.problems.append("policy.toml: [defaults] auto_after must be a number")

    disabled = set(str(item) for item in (user.get("disable") or []))
    for misplaced in [raw for raw in list(user.get("rule") or []) + list((user.get("scenario") or {}).values())
                      + [user.get("defaults") or {}] if isinstance(raw, dict) and "disable" in raw]:
        # The easy mistake: `disable = [...]` written under a [table], where TOML gives it to that table.
        policy.problems.append("policy.toml: `disable` is written inside %s and is ignored there; move the line "
                               "above the first [table]" % ("rule %s" % misplaced["id"] if misplaced.get("id")
                                                             else "a table"))
    user_rules, project_rules, builtin_rules = [], [], []
    _add_rules(policy, user.get("rule"), "policy.toml", user_rules)
    if project is not None and project.initialized:
        try:
            raw_project_rules = project.config["auth"].get("rule")
        except util.HarnessError as exc:
            policy.problems.append(str(exc))
            raw_project_rules = []
        _add_rules(policy, raw_project_rules, "project.toml", project_rules, tighten_only=True)
    _add_rules(policy, [rule for rule in builtin.get("rule") or [] if rule.get("id") not in disabled],
               "built-in", builtin_rules)
    # First match wins: the human's own rules, then the project's, then the built-ins.
    policy.rules = user_rules + project_rules + builtin_rules
    _policy_cache[key] = policy
    return policy


def classify(policy: Policy, tool: str = "", command: str = "", path: str = ""):
    for rule in policy.rules:
        if rule.matches(tool, command, path):
            return rule
    return None


# --- self-protection (not configurable) --------------------------------------------------

_HUMAN_ONLY = re.compile(
    r"\bharness(?:\.py)?\b[^\n;&|]*\bauth\s+(?:approve|deny|grant|revoke)\b"
    r"|\bharness(?:\.py)?\b[^\n;&|]*\bauth\s+policy\b[^\n;&|]*--edit\b")
_PROTECTED_FILES = ("auth.json", "policy.toml", "engineer.toml")


def protected_paths() -> list:
    home = paths.home()
    return [str(home / name) for name in _PROTECTED_FILES]


def tamper_reason(tool: str, command: str, path: str) -> str:
    """Why an agent must not do this, or '' when it is not about the authority itself."""
    if command and _HUMAN_ONLY.search(command):
        return ("Only the human decides an authorization: they type `approve <request id>` in the chat, "
                "or run `harness auth approve <request id>` in their own terminal.")
    home = str(paths.home())
    if path:
        resolved = os.path.abspath(os.path.expanduser(path))
        if resolved in protected_paths():
            return "%s holds this engineer's authority; only the human edits it." % resolved
    if command:
        for name in _PROTECTED_FILES:
            for prefix in (home, "~/.harness", "$HARNESS_HOME", "${HARNESS_HOME}"):
                target = "%s/%s" % (prefix, name)
                if target in command and re.search(
                        r"(?:>|\btee\b|\bsed\s+-i|\bcp\b|\bmv\b|\brm\b|\bdd\b|\btruncate\b|\bpython3?\b|\bperl\b|\bchmod\b)",
                        command):
                    return "%s holds this engineer's authority; only the human edits it." % target
    return ""


# --- state -------------------------------------------------------------------------------

def _empty_state() -> dict:
    return {"requests": {}, "streaks": {}, "grants": []}


def _state():
    return util.updating_json(paths.auth_state(), _empty_state, mode=0o600)


def _read_state() -> dict:
    state = util.read_json(paths.auth_state()) or _empty_state()
    for key, default in _empty_state().items():
        state.setdefault(key, default)
    return state


def _normalise(state: dict) -> None:
    for key, default in _empty_state().items():
        state.setdefault(key, default)
    moment = util.now()
    cfg = config.load_engineer()["auth"]
    request_ttl = dt.timedelta(hours=float(cfg.get("request_ttl_hours") or 24))
    approval_ttl = dt.timedelta(hours=float(cfg.get("approval_ttl_hours") or 4))
    keep = dt.timedelta(days=_REQUEST_KEEP_DAYS)
    for ident in list(state["requests"]):
        request = state["requests"][ident]
        created = _when(request.get("created")) or moment
        if request["state"] == "pending" and moment - created > request_ttl:
            request["state"] = "expired"
            request["decided"] = util.iso(moment)
        elif request["state"] == "approved":
            decided = _when(request.get("decided")) or created
            if moment - decided > approval_ttl:
                request["state"] = "expired"
        if request["state"] != "pending" and moment - created > keep:
            del state["requests"][ident]
    state["grants"] = [grant for grant in state["grants"]
                       if not grant.get("expires") or (_when(grant["expires"]) or moment) > moment]


def _when(text):
    if not text:
        return None
    try:
        return util.parse_iso(text)
    except util.HarnessError:
        return None


def _key(scenario: str, project_id: str, scope: str) -> str:
    return "%s|%s|%s" % (scenario, project_id, scope)


def fingerprint(command: str) -> str:
    return util.digest(" ".join((command or "").split()), 16) if command else ""


def _find_grant(state: dict, scenario: str, scope: str, project_id: str):
    for grant in state["grants"]:
        if grant["scenario"] != scenario:
            continue
        if grant.get("scope", WILDCARD) not in (WILDCARD, scope):
            continue
        if grant.get("project", WILDCARD) not in (WILDCARD, project_id):
            continue
        return grant
    return None


# --- the gate ----------------------------------------------------------------------------

class Decision:
    def __init__(self, action: str, reason: str = "", scenario: str = "", scope: str = "",
                 rule: str = "", request: dict | None = None, grant: dict | None = None):
        self.action, self.reason = action, reason
        self.scenario, self.scope, self.rule = scenario, scope, rule
        self.request, self.grant = request, grant

    def as_dict(self) -> dict:
        return {"action": self.action, "reason": self.reason, "scenario": self.scenario,
                "scope": self.scope, "rule": self.rule,
                "request": (self.request or {}).get("id", ""), "grant": (self.grant or {}).get("id", "")}


def tool_fields(tool: str, tool_input) -> tuple:
    """(command, path) from a tool call's input, across agent tools' shapes."""
    command, path = "", ""
    if isinstance(tool_input, dict):
        for key in ("command", "cmd", "script"):
            value = tool_input.get(key)
            if isinstance(value, list):
                value = " ".join(str(part) for part in value)
            if isinstance(value, str) and value.strip():
                command = value
                break
        for key in ("file_path", "path", "notebook_path", "filename"):
            value = tool_input.get(key)
            if isinstance(value, str) and value.strip():
                path = value
                break
    elif isinstance(tool_input, str):
        command = tool_input
    return command, path


def effect_of(policy: Policy, rule) -> str:
    """What a match on this tripwire leads to, before grants: the rule and its scenario's mode together."""
    if rule.decision == ALLOW:
        return ALLOW
    mode = policy.mode(rule.scenario)
    if rule.decision == DENY or mode == DENY:
        return DENY
    return ALLOW if mode == ALLOW else ASK


def inspect(project, tool: str = "", command: str = "", path: str = "") -> Decision:
    """Classify without side effects: what would happen, and why."""
    reason = tamper_reason(tool, command, path)
    if reason:
        return Decision(DENY, reason, rule="self-approval")
    policy = load_policy(project)
    rule = classify(policy, tool, command, path)
    if rule is None or rule.decision == ALLOW:
        return Decision(ALLOW, rule=rule.id if rule else "")
    scenario, scope = rule.scenario, rule.scope_for(command)
    title = policy.scenario(scenario).get("title") or scenario
    why = "%s — %s" % (title, rule.reason or rule.id)
    effect = effect_of(policy, rule)
    if effect == DENY:
        return Decision(DENY, "%s. This engineer's policy forbids it." % why.rstrip(". "), scenario, scope, rule.id)
    if effect == ALLOW:
        return Decision(ALLOW, scenario=scenario, scope=scope, rule=rule.id)
    project_id = project.id if project is not None else WILDCARD
    state = _read_state()
    _normalise(state)
    grant = _find_grant(state, scenario, scope, project_id)
    if grant is not None:
        return Decision(ALLOW, "standing grant %s" % grant["id"], scenario, scope, rule.id, grant=grant)
    return Decision(ASK, why, scenario, scope, rule.id)


def gate(project, tool: str = "", command: str = "", path: str = "", session: str = "", task: str = "",
         tool_use_id: str = "", native: bool = False) -> Decision:
    """Decide a tool call, with memory: uses grants and approvals, files a request when it must ask."""
    decision = inspect(project, tool, command, path)
    if decision.action == DENY:
        journal.log("auth.deny", project=project, rule=decision.rule, scenario=decision.scenario,
                    what=util.one_line(command or path or tool, 200))
        return decision
    if decision.action == ALLOW:
        if decision.grant is not None:
            _use_grant(decision.grant["id"])
            journal.log("auth.auto", project=project, grant=decision.grant["id"], scenario=decision.scenario,
                        scope=decision.scope, what=util.one_line(command or path or tool, 200))
        return decision
    what = util.one_line(command or path or tool, 300)
    request, status = file_request(
        project, decision.scenario, decision.scope, what, command=command, rule=decision.rule,
        origin="native" if native else "tripwire", task=task, session=session, tool_use_id=tool_use_id,
        reason=decision.reason)
    decision.request = request
    if status == "approved":
        decision.action = ALLOW
        decision.reason = "approved by the human (%s)" % request["id"]
    return decision


def _use_grant(grant_id: str) -> None:
    with _state() as state:
        for grant in state["grants"]:
            if grant["id"] == grant_id:
                _count_use(state, grant)


def _count_use(state: dict, grant: dict) -> None:
    """A standing grant let an action through: count it, and spend the approvals it replaces.

    The approval that completed the streak is still waiting to be used; left alone
    it would outlive the grant and let one more action through after a revoke.
    """
    grant["uses"] = int(grant.get("uses") or 0) + 1
    grant["last_used"] = util.iso(util.now())
    _spend_covered(state, grant, "used")


def _spend_covered(state: dict, grant: dict, to_state: str) -> None:
    for request in state["requests"].values():
        if request["state"] != "approved" or request["scenario"] != grant["scenario"]:
            continue
        if grant.get("scope", WILDCARD) not in (WILDCARD, request["scope"]):
            continue
        if grant.get("project", WILDCARD) not in (WILDCARD, request["project"]):
            continue
        request["state"] = to_state
        request["used"] = util.iso(util.now())


def file_request(project, scenario: str, scope: str, what: str, command: str = "", rule: str = "",
                 origin: str = "declared", task: str = "", session: str = "", tool_use_id: str = "",
                 reason: str = "") -> tuple:
    """Ask the human. Returns (request, status): ``granted`` | ``approved`` | ``pending``.

    ``granted`` means a standing grant covers it (no request is filed);
    ``approved`` means the human already said yes to exactly this and the yes is
    now spent.
    """
    policy = load_policy(project)
    if scenario not in policy.scenarios:
        raise util.HarnessError("unknown scenario %r (known: %s)" % (scenario, ", ".join(sorted(policy.scenarios))))
    scope = (scope or scenario).strip()
    project_id = project.id if project is not None else WILDCARD
    mark = fingerprint(command)
    fresh, spent, grant = None, None, None
    with _state() as state:
        _normalise(state)
        grant = _find_grant(state, scenario, scope, project_id)
        if grant is not None:
            _count_use(state, grant)
        else:
            for request in state["requests"].values():
                same = (request["scenario"], request["scope"], request["project"]) == (scenario, scope, project_id)
                if not same or request.get("fingerprint", "") not in ("", mark):
                    continue
                if request["state"] == "approved":
                    request["state"] = "used"
                    request["used"] = util.iso(util.now())
                    spent = dict(request)
                    break
                if request["state"] == "pending" and request.get("fingerprint", "") == mark:
                    if tool_use_id:
                        request["tool_use_id"] = tool_use_id
                    if origin == "native":
                        request["origin"] = "native"
                    fresh = dict(request)
                    fresh["_existing"] = True
                    break
            if spent is None and fresh is None:
                ident = util.new_id("R")
                while ident in state["requests"]:
                    ident = util.new_id("R")
                fresh = {
                    "id": ident, "scenario": scenario, "scope": scope, "project": project_id,
                    "task": task, "what": what, "command": util.truncate(command, 2000), "fingerprint": mark,
                    "rule": rule, "reason": reason, "origin": origin, "state": "pending",
                    "created": util.iso(util.now()), "decided": "", "via": "", "once": False,
                    "session": session, "tool_use_id": tool_use_id,
                }
                state["requests"][ident] = dict(fresh)
    if grant is not None:
        journal.log("auth.auto", project=project, grant=grant["id"], scenario=scenario, scope=scope, what=what)
        return {"id": "", "scenario": scenario, "scope": scope, "grant": grant["id"]}, "granted"
    if spent is not None:
        journal.log("auth.use", project=project, request=spent["id"], scenario=scenario, scope=scope)
        return spent, "approved"
    if not fresh.pop("_existing", False):
        journal.log("auth.request", project=project, request=fresh["id"], scenario=scenario, scope=scope,
                    origin=origin, task=task, what=what)
        if origin != "native":  # a native prompt is already in front of the human
            title = policy.scenario(scenario).get("title") or scenario
            notify.send(
                "approval", "Approval needed: %s (%s)" % (title, scope),
                "%s\n\nApprove: harness auth approve %s   (or type `approve %s` in the chat)\n"
                "Deny:    harness auth deny %s" % (what, fresh["id"], fresh["id"], fresh["id"]),
                project=project, task=task, request=fresh["id"], urgent=True)
    return fresh, "pending"


# --- the human's answer -----------------------------------------------------------------------

def decide(request_id: str, approve: bool, via: str, once: bool = False, note: str = "") -> dict:
    """Record the human's answer; may promote a streak into a standing grant."""
    outcome = {"request": None, "grant": None, "streak": 0, "threshold": 0}
    with _state() as state:
        _normalise(state)
        request = state["requests"].get(request_id)
        if request is None:
            raise util.HarnessError("no request %s (see `harness auth list --all`)" % request_id)
        if request["state"] != "pending":
            raise util.HarnessError("request %s is already %s" % (request_id, request["state"]))
        key = _key(request["scenario"], request["project"], request["scope"])
        request["decided"] = util.iso(util.now())
        request["via"] = via
        request["once"] = bool(once)
        if note:
            request["note"] = util.one_line(note, 300)
        if not approve:
            request["state"] = "denied"
            state["streaks"][key] = 0
        else:
            # A native prompt is answered and spent in one step; anything else is
            # approved now and spent when the action is retried.
            request["state"] = "used" if via == "native" else "approved"
            if not once:
                policy = load_policy(None)
                threshold = policy.threshold(request["scenario"])
                streak = int(state["streaks"].get(key) or 0) + 1
                state["streaks"][key] = streak
                outcome["streak"], outcome["threshold"] = streak, threshold
                if threshold and streak >= threshold:
                    grant = {
                        "id": util.new_id("G"), "scenario": request["scenario"], "scope": request["scope"],
                        "project": request["project"], "created": util.iso(util.now()), "source": "auto",
                        "after": streak, "note": "after %d approvals in a row" % streak,
                        "expires": "", "uses": 0, "last_used": "",
                    }
                    state["grants"].append(grant)
                    state["streaks"][key] = 0
                    outcome["grant"] = dict(grant)
        outcome["request"] = dict(request)
    request = outcome["request"]
    journal.log("auth.approve" if approve else "auth.denied", request=request_id, scenario=request["scenario"],
                scope=request["scope"], project_id=request["project"], via=via, once=bool(once))
    if outcome["grant"]:
        grant = outcome["grant"]
        journal.log("auth.promote", grant=grant["id"], scenario=grant["scenario"], scope=grant["scope"],
                    project_id=grant["project"], after=grant["after"])
        notify.send(
            "grant", "Standing grant created: %s (%s)" % (grant["scenario"], grant["scope"]),
            "After %d approvals in a row, %s / %s in project %s no longer asks.\nRevoke: harness auth revoke %s"
            % (grant["after"], grant["scenario"], grant["scope"], grant["project"], grant["id"]))
    return outcome


def withdraw(request_id: str, why: str) -> dict:
    """The asker no longer needs the answer: it took a route that can be undone.

    Anyone may withdraw: it gives authority up, it never takes any. Counts
    towards a standing grant are left as they were.
    """
    why = util.one_line(why or "", 300)
    if len(why) < 8:
        raise util.HarnessError("say what you did instead: --why \"<the route taken, in a sentence>\"")
    with _state() as state:
        _normalise(state)
        request = state["requests"].get(request_id)
        if request is None:
            raise util.HarnessError("no request %s (see `harness auth list --all`)" % request_id)
        if request["state"] not in ("pending", "approved"):
            raise util.HarnessError("request %s is %s: there is nothing to withdraw" % (request_id, request["state"]))
        asked = request["state"] == "pending" and request.get("origin") != "native"
        request["state"] = "withdrawn"
        request["decided"] = util.iso(util.now())
        request["via"] = "asker"
        request["note"] = why
        request = dict(request)
    journal.log("auth.withdraw", request=request_id, scenario=request["scenario"], scope=request["scope"],
                project_id=request["project"], task=request.get("task", ""), why=why)
    if asked:  # the human was asked: tell them the question is gone, so nobody approves a stale one
        notify.send("approval", "No longer needed: %s" % request_id,
                    "%s\n\nWithdrawn — %s" % (request["what"], why), task=request.get("task", ""), request=request_id)
    return request


def confirm_native(tool_use_id: str) -> dict | None:
    """The tool ran after a native prompt: the human said yes there."""
    if not tool_use_id:
        return None
    target = ""
    for request in _read_state()["requests"].values():
        if request.get("tool_use_id") == tool_use_id and request["state"] == "pending":
            target = request["id"]
            break
    if not target:
        return None
    try:
        return decide(target, True, "native")
    except util.HarnessError:
        return None


def settle_native(session: str) -> list:
    """Native prompts of this session that never ran were not approved: reset their streaks."""
    if not session:
        return []
    settled = []
    with _state() as state:
        _normalise(state)
        for request in state["requests"].values():
            if (request.get("origin") == "native" and request.get("session") == session
                    and request["state"] == "pending"):
                request["state"] = "unconfirmed"
                request["decided"] = util.iso(util.now())
                state["streaks"][_key(request["scenario"], request["project"], request["scope"])] = 0
                settled.append(request["id"])
    for ident in settled:
        journal.log("auth.unconfirmed", request=ident)
    return settled


# --- reading ---------------------------------------------------------------------------------

def requests(project=None, states=("pending",)) -> list:
    state = _read_state()
    _normalise(state)
    out = []
    for request in state["requests"].values():
        if states and request["state"] not in states:
            continue
        if project is not None and request["project"] not in (project.id, WILDCARD):
            continue
        out.append(request)
    return sorted(out, key=lambda item: item.get("created", ""))


def pending(project=None) -> list:
    return requests(project, ("pending",))


def get_request(request_id: str) -> dict:
    state = _read_state()
    _normalise(state)
    request = state["requests"].get(request_id)
    if request is None:
        raise util.HarnessError("no request %s (see `harness auth list --all`)" % request_id)
    return request


def wait(request_id: str, timeout: dt.timedelta, poll: float = 2.0) -> dict:
    """Block until the human answers or the time is up."""
    deadline = time.monotonic() + max(0.0, timeout.total_seconds())
    while True:
        request = get_request(request_id)
        if request["state"] != "pending" or time.monotonic() >= deadline:
            return request
        time.sleep(min(poll, max(0.1, deadline - time.monotonic())))


def exit_code(request_state: str) -> int:
    if request_state in ("approved", "used", "granted"):
        return EXIT_ALLOW
    if request_state == "pending":
        return EXIT_ASK
    return EXIT_DENY  # denied, unconfirmed, withdrawn, expired: there is no yes to act on


# --- standing grants ------------------------------------------------------------------------------

def grants(project=None) -> list:
    state = _read_state()
    _normalise(state)
    if project is None:
        return list(state["grants"])
    return [grant for grant in state["grants"] if grant.get("project", WILDCARD) in (WILDCARD, project.id)]


def streaks() -> dict:
    return {key: count for key, count in _read_state()["streaks"].items() if count}


def add_grant(scenario: str, scope: str, project_id: str, note: str = "", expires: str = "") -> dict:
    policy = load_policy(None)
    if scenario not in policy.scenarios:
        raise util.HarnessError("unknown scenario %r (known: %s)" % (scenario, ", ".join(sorted(policy.scenarios))))
    grant = {
        "id": util.new_id("G"), "scenario": scenario, "scope": scope or WILDCARD,
        "project": project_id or WILDCARD, "created": util.iso(util.now()), "source": "manual",
        "after": 0, "note": util.one_line(note, 300), "expires": expires, "uses": 0, "last_used": "",
    }
    with _state() as state:
        _normalise(state)
        state["grants"].append(grant)
    journal.log("auth.grant", grant=grant["id"], scenario=scenario, scope=grant["scope"],
                project_id=grant["project"], note=grant["note"])
    return grant


def revoke(grant_id: str) -> dict:
    removed = None
    with _state() as state:
        _normalise(state)
        for grant in state["grants"]:
            if grant["id"] == grant_id:
                removed = grant
        if removed is None:
            raise util.HarnessError("no grant %s (see `harness auth grants`)" % grant_id)
        state["grants"].remove(removed)
        state["streaks"][_key(removed["scenario"], removed["project"], removed["scope"])] = 0
        # "Ask me again" covers an approval that was given under the grant and never used.
        _spend_covered(state, removed, "expired")
    journal.log("auth.revoke", grant=grant_id, scenario=removed["scenario"], scope=removed["scope"])
    return removed


# --- who is answering ---------------------------------------------------------------------------

def human_channel() -> str:
    """How the human is speaking, or '' when this process cannot be the human.

    A terminal is the human. A chat channel that relays their decisions sets
    ``HARNESS_HUMAN_CHANNEL`` to its own name.
    """
    channel = os.environ.get("HARNESS_HUMAN_CHANNEL", "").strip()
    if channel:
        return "channel:" + channel
    try:
        if os.isatty(0):
            return "tty"
    except OSError:
        pass
    return ""


# Lines a human types in the chat to answer a request, e.g. ``approve R-20261217-ab12cd once``.
_CHAT_DECISION = re.compile(
    r"^\s*(approve|approved|yes|ok|deny|denied|no|reject|批准|同意|可以|拒绝|不行|不同意)\s+"
    r"(R-\d{8}-[0-9a-f]{6})(\s+(?:once|仅此一次|只这一次))?\s*[.。!！]?\s*$",
    re.IGNORECASE | re.MULTILINE)
_YES = {"approve", "approved", "yes", "ok", "批准", "同意", "可以"}


def chat_decisions(text: str) -> list:
    """Decisions the human typed: [(request id, approve?, once?)]."""
    found = []
    for match in _CHAT_DECISION.finditer(text or ""):
        found.append((match.group(2), match.group(1).lower() in _YES, bool(match.group(3))))
    return found


# --- the engineer's own policy file ------------------------------------------------------------

POLICY_TEMPLATE = """\
# This engineer's authorization policy: an overlay on the built-in one
# (`harness auth policy` prints the result, `harness auth check -- <command>`
# shows how a command is classified).
#
# What can be undone is never asked about. Everything below tunes what cannot.

# Switch a built-in rule off. Keep this line above every [table]: in TOML a key
# belongs to the table written before it.
# disable = ["external-message.chat-webhook"]

# [defaults]
# auto_after = 3            # approvals in a row before a standing grant; 0 = always ask

# Change a scenario: its threshold, or its mode ("ask" | "deny" | "allow").
# [scenario.money]
# auto_after = 0            # money is never automatic here
#
# [scenario.publish]
# mode = "deny"             # this engineer never publishes

# Add a scenario of your own.
# [scenario.customer-data]
# title = "Customer data leaves the database"
# about = "Exports, dumps or queries that copy customer records off the server."

# Add a tripwire. First match wins: your rules, then the project's, then the built-ins.
# [[rule]]
# id = "customer-export"
# scenario = "customer-data"
# command = '\\bmysqldump\\b.*\\bcustomers\\b'
# scope = "export"

# Exempt a case that is safe here.
# [[rule]]
# id = "staging-webhook-ok"
# decision = "allow"
# command = 'hooks\\.slack\\.com/services/T000/B000/'
"""

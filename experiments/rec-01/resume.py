"""REC-01 (#419): resume acceptance once cross-repository dependencies are ready.

Read-only, offline, replayable. An ordered event stream goes in, scheduling decisions come out:

  * the host binds a task to an owner, a target environment and the pull requests it needs;
  * when the last required pull request is merged, the report asks the host to check the
    deployment of every repository the task needs (`deploy:<env>:<repo>@<sha>`);
  * when the environment runs every required revision, the report asks the host to dispatch
    acceptance (`accept:<task>:<rev>`);
  * an event that arrives out of order, repeats a sequence number or an id, or refers to
    something the stream never carried is rejected and reported — it changes nothing;
  * a revert or a rollback takes the pending acceptance back and keeps the audit history.

The core is `decide(events, now=None)`: a pure fold over the stream. It reads no clock, opens
no file for writing, starts no process and never calls `harness`: applying a decision is the
host's job. The same events always give the same report, byte for byte.

  python3 -B resume.py replay [FILE] [--now RFC3339] [--text]

Standard library only, Python 3.9 or later.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import re
import sys
from datetime import datetime, timezone

REPORT_SCHEMA = "harness.rec01.report/v1"
KINDS = ("task", "merge", "deploy", "revert", "rollback")
ORIGINS = ("real", "annotated", "synthetic")
# What a key may be built from: no colon, no `@`, no `#`, no blank — so a key can be read back.
NAME = re.compile(r"[A-Za-z0-9][A-Za-z0-9._/-]*\Z")
REVISION = re.compile(r"[A-Za-z0-9][A-Za-z0-9._-]*\Z")
REF = re.compile(r"([^#\s]+)#([1-9][0-9]*)\Z")
MOMENT = re.compile(
    r"(\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2})(?:\.(\d{1,6}))?(Z|[+-]\d{2}:\d{2})\Z"
)

PHASE_MERGES = "waiting-merges"
PHASE_DEPLOYS = "waiting-deploys"
PHASE_ACCEPT = "awaiting-acceptance"
# Why a pending acceptance was taken back, by the kind of the event that took it back.
UNDOES = {"revert": "revert", "rollback": "rollback", "deploy": "drift"}


class Rejected(ValueError):
    """An event the stream must not apply: `reason` is the code, `detail` says it in words."""

    def __init__(self, reason, detail):
        super().__init__(detail)
        self.reason = reason
        self.detail = detail


# --- fields ------------------------------------------------------------------------------------


def parse_moment(value, field="at"):
    """An RFC3339 timestamp with a timezone, as a UTC `datetime`."""
    found = MOMENT.match(value) if isinstance(value, str) else None
    if not found:
        raise Rejected(
            "malformed",
            "%s is not an RFC3339 timestamp with a timezone (2026-01-05T09:00:00Z): %r"
            % (field, value),
        )
    text = found.group(1)
    if found.group(2):
        text += "." + found.group(2).ljust(6, "0")  # six digits: what every Python 3 reads
    text += "+00:00" if found.group(3) == "Z" else found.group(3)
    try:
        return datetime.fromisoformat(text).astimezone(timezone.utc)
    except ValueError as error:
        raise Rejected("malformed", "%s is not a real date and time: %r (%s)" % (field, value, error))


def format_moment(moment):
    text = moment.strftime("%Y-%m-%dT%H:%M:%S")
    if moment.microsecond:
        text += ("." + "%06d" % moment.microsecond).rstrip("0")
    return text + "Z"


def deploy_base(env, repo, sha):
    return "deploy:%s:%s@%s" % (env, repo, sha)


def accept_base(task, rev):
    return "accept:%s:%s" % (task, rev)


def key_for(base, attempt):
    """The key the host deduplicates on: the base the first time, `#n` on every later one."""
    return base if attempt == 1 else "%s#%d" % (base, attempt)


def revision_digest(head):
    """Twelve hex digits of SHA-256 over the required revisions, `repo@sha` lines sorted by repo."""
    text = "\n".join("%s@%s" % (repo, head[repo]) for repo in sorted(head))
    return hashlib.sha256(text.encode("utf-8")).hexdigest()[:12]


# --- the fold ----------------------------------------------------------------------------------


class Engine:
    """The state one ordered stream folds into, and the decisions it makes on the way."""

    def __init__(self):
        self.merges = {}        # (repo, pr) -> the merge that stands now
        self.merge_log = set()  # (repo, pr, sha) every merge the stream carried
        self.deploys = {}       # (env, repo) -> the revision the environment runs now
        self.deploy_log = set()  # (env, repo, sha) every deployment the stream carried
        self.events = {}        # id -> what was accepted under it
        self.seqs = {}          # accepted seq -> id
        self.seen_seqs = set()  # every seq that arrived as an integer, applied or not
        self.last_seq = None
        self.last_at = None
        self.bindings = {}      # task -> (owner, env, requires)
        self.tasks = {}         # task -> the record the report shows
        self.open = {}          # base key -> the action that is open or pending under it
        self.attempts = {}      # base key -> how often it was emitted
        self.actions = []       # every action, in the order it was emitted
        self.revoked = []
        self.rejected = []
        self.audit = []
        self.origins = {}

    # -- one event --------------------------------------------------------------------------------

    def feed(self, event):
        known = {"seq": None, "id": None, "kind": None, "at": None, "origin": None}
        effects = []
        try:
            seq, at, ident, kind, origin = self._fields(event, known)
            self._order(seq, at, ident)
            getattr(self, "_apply_" + kind)(event, seq, at, ident, effects)
            self.last_seq, self.last_at = seq, at
            self.events[ident] = {"kind": kind, "seq": seq, "at": at}
            self.seqs[seq] = ident
            self.origins[origin] = self.origins.get(origin, 0) + 1
            self._settle(kind, seq, at, ident, effects)
            outcome, reason, detail = "accepted", None, None
        except Rejected as rejection:
            outcome, reason, detail = "rejected", rejection.reason, rejection.detail
            self.rejected.append({
                "seq": known["seq"],
                "id": known["id"],
                "kind": known["kind"],
                "at": format_moment(known["at"]) if known["at"] else None,
                "reason": reason,
                "detail": detail,
            })
        entry = {
            "seq": known["seq"],
            "id": known["id"],
            "kind": known["kind"],
            "at": format_moment(known["at"]) if known["at"] else None,
            "origin": known["origin"],
            "outcome": outcome,
        }
        if reason is not None:
            entry["reason"] = reason
            entry["detail"] = detail
        else:
            entry["effects"] = effects
        self.audit.append(entry)

    def _fields(self, event, known):
        if not isinstance(event, dict):
            raise Rejected(
                "malformed", "an event must be a JSON object, not %s" % type(event).__name__
            )
        seq = event.get("seq")
        if isinstance(seq, bool) or not isinstance(seq, int):
            raise Rejected("malformed", "seq must be an integer: %r" % (seq,))
        known["seq"] = seq
        self.seen_seqs.add(seq)
        ident = event.get("id")
        if not isinstance(ident, str) or not ident or ident.strip() != ident:
            raise Rejected(
                "malformed", "id must be a non-empty string without blanks around it: %r" % (ident,)
            )
        known["id"] = ident
        kind = event.get("kind")
        if not isinstance(kind, str) or kind not in KINDS:
            raise Rejected("malformed", "kind must be one of %s: %r" % (", ".join(KINDS), kind))
        known["kind"] = kind
        known["at"] = parse_moment(event.get("at"))
        origin = event.get("origin", "unspecified")
        if not isinstance(origin, str) or origin not in ORIGINS + ("unspecified",):
            raise Rejected(
                "malformed", "origin must be one of %s: %r" % (", ".join(ORIGINS), origin)
            )
        known["origin"] = origin
        return seq, known["at"], ident, kind, origin

    def _order(self, seq, at, ident):
        if seq in self.seqs:
            earlier = self.seqs[seq]
            raise Rejected(
                "duplicate-seq",
                "seq %d was already accepted as event %s (%s)"
                % (seq, earlier, "the same event again" if earlier == ident else "a different event"),
            )
        if ident in self.events:
            raise Rejected(
                "duplicate-id",
                "id %s was already accepted at seq %d" % (ident, self.events[ident]["seq"]),
            )
        if self.last_seq is not None and seq < self.last_seq:
            raise Rejected(
                "seq-regression",
                "seq %d is before the last accepted seq %d" % (seq, self.last_seq),
            )
        if self.last_at is not None and at < self.last_at:
            raise Rejected(
                "time-regression",
                "at %s is before the last accepted event at %s"
                % (format_moment(at), format_moment(self.last_at)),
            )

    # -- applying an event ------------------------------------------------------------------------

    def _name(self, event, field):
        value = event.get(field)
        if not isinstance(value, str) or not NAME.match(value):
            raise Rejected(
                "malformed",
                "%s must be a name of letters, digits, dot, slash, dash or underscore: %r"
                % (field, value),
            )
        return value

    def _revision(self, event):
        value = event.get("sha")
        if not isinstance(value, str) or not REVISION.match(value):
            raise Rejected(
                "malformed",
                "sha must be a revision of letters, digits, dot, dash or underscore: %r" % (value,),
            )
        return value

    def _number(self, event, field):
        value = event.get(field)
        if isinstance(value, bool) or not isinstance(value, int) or value <= 0:
            raise Rejected("malformed", "%s must be a positive integer: %r" % (field, value))
        return value

    def _apply_task(self, event, seq, at, ident, effects):
        task = self._name(event, "task")
        env = self._name(event, "env")
        owner = event.get("owner")
        if not isinstance(owner, str) or not owner.strip():
            raise Rejected("malformed", "owner must be a non-empty string: %r" % (owner,))
        requires = event.get("requires")
        if not isinstance(requires, list) or not requires:
            raise Rejected(
                "malformed", "requires must be a non-empty list of repo#number: %r" % (requires,)
            )
        parsed = []
        for ref in requires:
            found = REF.match(ref) if isinstance(ref, str) else None
            if not found or not NAME.match(found.group(1)):
                raise Rejected("malformed", "a required pull request is not repo#number: %r" % (ref,))
            pair = (found.group(1), int(found.group(2)))
            if pair in parsed:
                raise Rejected("malformed", "requires lists %s twice" % ref)
            parsed.append(pair)
        signature = (owner, env, tuple(parsed))
        if task in self.bindings:
            if self.bindings[task] != signature:
                raise Rejected(
                    "conflict",
                    "%s is already bound to another owner, environment or set of pull requests"
                    % task,
                )
            effects.append({"effect": "bound-again", "task": task})
            return
        self.bindings[task] = signature
        self.tasks[task] = {
            "task": task,
            "owner": owner,
            "env": env,
            "requires": parsed,
            "phase": PHASE_MERGES,
            "head": {},
        }
        effects.append({
            "effect": "bound",
            "task": task,
            "owner": owner,
            "env": env,
            "requires": ["%s#%d" % pair for pair in parsed],
        })

    def _apply_merge(self, event, seq, at, ident, effects):
        repo = self._name(event, "repo")
        pr = self._number(event, "pr")
        sha = self._revision(event)
        current = self.merges.get((repo, pr))
        if current is not None:
            if current["sha"] != sha:
                raise Rejected(
                    "conflict",
                    "%s#%d is already merged at %s; a new merge needs a revert first"
                    % (repo, pr, current["sha"]),
                )
            effects.append({"effect": "unchanged", "what": "merge", "repo": repo, "pr": pr, "sha": sha})
            return
        self.merges[(repo, pr)] = {"sha": sha, "event": ident, "at": at, "seq": seq}
        self.merge_log.add((repo, pr, sha))
        effects.append({"effect": "merged", "repo": repo, "pr": pr, "sha": sha})

    def _apply_deploy(self, event, seq, at, ident, effects):
        env = self._name(event, "env")
        repo = self._name(event, "repo")
        sha = self._revision(event)
        current = self.deploys.get((env, repo))
        if current is not None and current["sha"] == sha:
            effects.append({
                "effect": "unchanged", "what": "deploy", "env": env, "repo": repo, "sha": sha,
            })
            return
        self.deploys[(env, repo)] = {"sha": sha, "event": ident, "at": at, "seq": seq}
        self.deploy_log.add((env, repo, sha))
        effects.append({
            "effect": "deployed",
            "env": env,
            "repo": repo,
            "sha": sha,
            "was": current["sha"] if current else None,
        })

    def _apply_revert(self, event, seq, at, ident, effects):
        repo = self._name(event, "repo")
        pr = self._number(event, "pr")
        sha = self._revision(event)
        if (repo, pr, sha) not in self.merge_log:
            raise Rejected(
                "missing-reference",
                "no merge event for %s#%d at %s is in the stream" % (repo, pr, sha),
            )
        current = self.merges.get((repo, pr))
        if current is None:
            raise Rejected(
                "conflict",
                "the merge of %s#%d at %s was already reverted" % (repo, pr, sha),
            )
        if current["sha"] != sha:
            raise Rejected(
                "conflict", "%s#%d is merged at %s, not at %s" % (repo, pr, current["sha"], sha)
            )
        del self.merges[(repo, pr)]
        effects.append({
            "effect": "reverted", "repo": repo, "pr": pr, "sha": sha, "of": current["event"],
        })

    def _apply_rollback(self, event, seq, at, ident, effects):
        env = self._name(event, "env")
        repo = self._name(event, "repo")
        sha = self._revision(event)
        if (env, repo, sha) not in self.deploy_log:
            raise Rejected(
                "missing-reference",
                "no deploy event for %s to %s at %s is in the stream" % (repo, env, sha),
            )
        current = self.deploys.get((env, repo))
        if current is None:
            raise Rejected(
                "conflict",
                "the deployment of %s to %s at %s was already rolled back" % (repo, env, sha),
            )
        if current["sha"] != sha:
            raise Rejected(
                "conflict",
                "%s runs %s at %s now; that deployment was superseded" % (env, repo, current["sha"]),
            )
        del self.deploys[(env, repo)]
        effects.append({
            "effect": "rolled-back", "env": env, "repo": repo, "sha": sha, "of": current["event"],
        })

    # -- deciding ---------------------------------------------------------------------------------

    def _running(self, env, repo):
        current = self.deploys.get((env, repo))
        return current["sha"] if current else None

    def _readiness(self, task):
        record = self.tasks[task]
        missing = [pair for pair in record["requires"] if pair not in self.merges]
        if missing:
            return {"phase": PHASE_MERGES, "head": {}, "missing": missing, "unsatisfied": []}
        head = {}
        for repo, pr in record["requires"]:
            merge = self.merges[(repo, pr)]
            # Several required pull requests of one repository: the last merged one is the
            # revision the environment has to run (see README, 集成边界).
            if repo not in head or merge["seq"] > head[repo]["seq"]:
                head[repo] = merge
        unsatisfied = [
            repo for repo in sorted(head) if self._running(record["env"], repo) != head[repo]["sha"]
        ]
        return {
            "phase": PHASE_DEPLOYS if unsatisfied else PHASE_ACCEPT,
            "head": head,
            "missing": [],
            "unsatisfied": unsatisfied,
        }

    def _settle(self, kind, seq, at, ident, effects):
        """Take back what this event undid, then emit what is due that was not emitted."""
        for base in sorted(self.open):
            action = self.open[base]
            if action["kind"] != "accept":
                continue
            state = self._readiness(action["task"])
            if state["phase"] == PHASE_ACCEPT and accept_base(
                action["task"], revision_digest({r: m["sha"] for r, m in state["head"].items()})
            ) == base:
                continue
            self._close(action, "revoked", seq, at, ident)
            action["reason"] = UNDOES.get(kind, kind)
            self.revoked.append({
                "key": action["key"],
                "task": action["task"],
                "reason": UNDOES.get(kind, kind),
                "by": ident,
                "seq": seq,
                "at": format_moment(at),
            })
            effects.append({"effect": "revoked", "key": action["key"], "reason": UNDOES.get(kind, kind)})
        self._recompute(seq, at, ident, effects)

    def _recompute(self, seq, at, ident, effects):
        needs = {}
        for task in sorted(self.tasks):
            record = self.tasks[task]
            state = self._readiness(task)
            record["phase"] = state["phase"]
            record["head"] = {repo: merge["sha"] for repo, merge in state["head"].items()}
            for repo in state["unsatisfied"]:
                base = deploy_base(record["env"], repo, record["head"][repo])
                need = needs.setdefault(
                    base, {"env": record["env"], "repo": repo, "sha": record["head"][repo], "tasks": []}
                )
                need["tasks"].append(task)
        for base in sorted(self.open):
            action = self.open[base]
            if action["kind"] != "deploy":
                continue
            if self._running(action["env"], action["repo"]) == action["sha"]:
                self._close(action, "satisfied", seq, at, ident)
                effects.append({"effect": "satisfied", "key": action["key"]})
            elif base not in needs:
                self._close(action, "superseded", seq, at, ident)
                effects.append({"effect": "superseded", "key": action["key"]})
            else:
                action["tasks"] = needs[base]["tasks"]
        for base in sorted(needs):
            if base in self.open:
                continue
            need = needs[base]
            self._emit(base, {
                "kind": "deploy",
                "env": need["env"],
                "repo": need["repo"],
                "sha": need["sha"],
                "tasks": need["tasks"],
                "why": "%s does not run %s@%s" % (need["env"], need["repo"], need["sha"]),
            }, seq, at, ident, effects)
        for task in sorted(self.tasks):
            record = self.tasks[task]
            if record["phase"] != PHASE_ACCEPT:
                continue
            rev = revision_digest(record["head"])
            base = accept_base(task, rev)
            if base in self.open:
                continue
            self._emit(base, {
                "kind": "accept",
                "task": task,
                "owner": record["owner"],
                "env": record["env"],
                "rev": rev,
                "revisions": dict(sorted(record["head"].items())),
                "requires": ["%s#%d" % pair for pair in record["requires"]],
                "why": "%s runs every required revision" % record["env"],
            }, seq, at, ident, effects)

    def _emit(self, base, action, seq, at, ident, effects):
        attempt = self.attempts.get(base, 0) + 1
        self.attempts[base] = attempt
        action["base"] = base
        action["attempt"] = attempt
        action["key"] = key_for(base, attempt)
        action["status"] = "open" if action["kind"] == "deploy" else "pending"
        action["emitted_seq"] = seq
        action["emitted_at"] = format_moment(at)
        action["emitted_by"] = ident
        action["_emitted"] = at  # the moment itself, for open_for; never shown
        self.open[base] = action
        self.actions.append(action)
        effects.append({"effect": "emitted", "key": action["key"], "kind": action["kind"]})

    def _close(self, action, status, seq, at, ident):
        action["status"] = status
        action["closed_seq"] = seq
        action["closed_at"] = format_moment(at)
        action["closed_by"] = ident
        del self.open[action["base"]]

    # -- the report -------------------------------------------------------------------------------

    def report(self, now=None):
        as_of = parse_moment(now, "now") if now is not None else self.last_at
        actions = [self._action_view(action, as_of) for action in self.actions]
        accepted = sum(1 for entry in self.audit if entry["outcome"] == "accepted")
        ordered = sorted(self.seen_seqs)
        return {
            "schema": REPORT_SCHEMA,
            "as_of": format_moment(as_of) if as_of else None,
            "counts": {
                "events": len(self.audit),
                "accepted": accepted,
                "rejected": len(self.rejected),
            },
            "origins": dict(sorted(self.origins.items())),
            "gaps": [
                {"after": before, "before": after}
                for before, after in zip(ordered, ordered[1:])
                if after - before > 1
            ],
            "actions": actions,
            "open": [action["key"] for action in actions if action["status"] in ("open", "pending")],
            "rejected": list(self.rejected),
            "revoked": list(self.revoked),
            "tasks": [self._task_view(task) for task in sorted(self.tasks)],
            "audit": list(self.audit),
        }

    def _action_view(self, action, as_of):
        view = {}
        for field, value in action.items():
            if isinstance(value, datetime):
                continue  # `_emitted`, kept only to measure open_for
            if isinstance(value, list):
                value = list(value)
            elif isinstance(value, dict):
                value = dict(value)
            view[field] = value
        if action["status"] in ("open", "pending") and as_of is not None:
            # A fixed clock only: `as_of` is `--now` or the last accepted event, never the wall.
            view["open_for"] = max(0, int((as_of - action["_emitted"]).total_seconds()))
        return view

    def _task_view(self, task):
        record = self.tasks[task]
        state = self._readiness(task)
        waiting = []
        for repo, pr in state["missing"]:
            waiting.append({
                "what": "merge",
                "ref": "%s#%d" % (repo, pr),
                "repo": repo,
                "pr": pr,
                "running": self._running(record["env"], repo),
            })
        for repo in state["unsatisfied"]:
            sha = state["head"][repo]["sha"]
            waiting.append({
                "what": "deploy",
                "repo": repo,
                "sha": sha,
                "running": self._running(record["env"], repo),
                "action": self.open[deploy_base(record["env"], repo, sha)]["key"],
            })
        by_repo = {}
        for repo, pr in record["requires"]:
            by_repo.setdefault(repo, []).append(pr)
        assumptions = [
            "%s: required pull requests %s; only the last merged one's revision is checked, "
            "and it is assumed to contain the others"
            % (repo, ", ".join("%s#%d" % (repo, pr) for pr in by_repo[repo]))
            for repo in sorted(by_repo)
            if len(by_repo[repo]) > 1
        ]
        pending = None
        if state["phase"] == PHASE_ACCEPT:
            pending = self.open[accept_base(task, revision_digest(record["head"]))]["key"]
        return {
            "task": task,
            "owner": record["owner"],
            "env": record["env"],
            "phase": state["phase"],
            "requires": ["%s#%d" % pair for pair in record["requires"]],
            "head": {repo: merge["sha"] for repo, merge in sorted(state["head"].items())},
            "running": {repo: self._running(record["env"], repo) for repo in sorted(by_repo)},
            "waiting_for": waiting,
            "pending_accept": pending,
            "assumptions": assumptions,
        }


def decide(events, now=None):
    """Fold an ordered stream into a report. Reads no clock; `now` is the fixed one, if given."""
    engine = Engine()
    for event in events:
        engine.feed(event)
    return engine.report(now)


# --- input and output ---------------------------------------------------------------------------


def load_events(text):
    """Events from a JSON array, an object with an `events` list, one event object, or JSON Lines."""
    text = text.strip()
    if not text:
        return []
    try:
        parsed = json.loads(text)
    except ValueError:
        events = []
        for number, line in enumerate(text.splitlines(), 1):
            line = line.strip()
            if not line:
                continue
            try:
                events.append(json.loads(line))
            except ValueError as error:
                raise ValueError("line %d is not JSON: %s" % (number, error))
        return events
    if isinstance(parsed, dict):
        if "events" in parsed:
            if not isinstance(parsed["events"], list):
                raise ValueError("events must be a list")
            return parsed["events"]
        return [parsed]
    if isinstance(parsed, list):
        return parsed
    raise ValueError("events must be a JSON array, an object with events, or JSON Lines")


def dump(report):
    return json.dumps(report, indent=2, ensure_ascii=False)


def _span(seconds):
    if seconds < 60:
        return "%ds" % seconds
    if seconds < 3600:
        return "%dm%02ds" % (seconds // 60, seconds % 60)
    if seconds < 86400:
        return "%dh%02dm" % (seconds // 3600, (seconds % 3600) // 60)
    return "%dd%02dh" % (seconds // 86400, (seconds % 86400) // 3600)


def render(report):
    """The report as a page a person can read."""
    lines = [
        "REC-01 %s · as of %s" % (report["schema"], report["as_of"] or "no accepted event"),
        "events %d · accepted %d · rejected %d%s"
        % (
            report["counts"]["events"],
            report["counts"]["accepted"],
            report["counts"]["rejected"],
            "".join(" · %s=%d" % pair for pair in report["origins"].items()),
        ),
    ]
    open_actions = [a for a in report["actions"] if a["status"] in ("open", "pending")]
    lines.append("open actions: %d" % len(open_actions))
    for action in open_actions:
        who = action.get("task") or ", ".join(action.get("tasks", []))
        lines.append(
            "  %s  [%s] %s · %s for %s"
            % (
                action["key"],
                action["kind"],
                who,
                "open" if action["kind"] == "deploy" else "pending",
                _span(action.get("open_for", 0)),
            )
        )
    for action in report["actions"]:
        if action["status"] in ("open", "pending"):
            continue
        lines.append(
            "  %s  [%s] %s at %s by %s%s"
            % (
                action["key"],
                action["kind"],
                action["status"],
                action["closed_at"],
                action["closed_by"],
                (" (%s)" % action["reason"]) if action.get("reason") else "",
            )
        )
    lines.append("rejected events: %d" % len(report["rejected"]))
    for rejection in report["rejected"]:
        lines.append(
            "  seq %s id %s %s: %s — %s"
            % (
                rejection["seq"],
                rejection["id"],
                rejection["kind"],
                rejection["reason"],
                rejection["detail"],
            )
        )
    if report["gaps"]:
        lines.append(
            "sequence gaps (informational): "
            + ", ".join("%d→%d" % (gap["after"], gap["before"]) for gap in report["gaps"])
        )
    lines.append("tasks: %d" % len(report["tasks"]))
    for task in report["tasks"]:
        lines.append(
            "  %s  %s · owner %s · env %s · needs %s"
            % (
                task["task"],
                task["phase"],
                task["owner"],
                task["env"],
                ", ".join(task["requires"]),
            )
        )
        for wait in task["waiting_for"]:
            if wait["what"] == "merge":
                lines.append(
                    "    waiting for the merge of %s (the environment runs %s)"
                    % (wait["ref"], wait["running"] or "nothing yet")
                )
            else:
                lines.append(
                    "    waiting for %s to run %s@%s (it runs %s) → %s"
                    % (
                        task["env"],
                        wait["repo"],
                        wait["sha"],
                        wait["running"] or "nothing yet",
                        wait["action"],
                    )
                )
        for assumption in task["assumptions"]:
            lines.append("    assumption: %s" % assumption)
    return "\n".join(lines)


def _read_input(path):
    if path in (None, "-"):
        return sys.stdin.read()
    with open(path, "r", encoding="utf-8") as handle:
        return handle.read()


def main(argv=None):
    parser = argparse.ArgumentParser(
        prog="resume.py",
        description="REC-01: read-only scheduling decisions for resuming acceptance. "
        "Writes nothing; applying a decision is the host's job.",
    )
    sub = parser.add_subparsers(dest="command")
    replay = sub.add_parser("replay", help="replay an ordered event stream into a report")
    replay.add_argument("file", nargs="?", default="-", help="events file (default: stdin)")
    replay.add_argument("--now", help="fixed clock (RFC3339) for open_for; default: the last event")
    replay.add_argument("--text", action="store_true", help="print a page for a person, not JSON")
    args = parser.parse_args(sys.argv[1:] if argv is None else list(argv))
    if args.command != "replay":
        parser.print_help()
        return 0
    try:
        report = decide(load_events(_read_input(args.file)), now=args.now)
    except (ValueError, OSError) as error:
        print("error: %s" % error, file=sys.stderr)
        return 2
    print(render(report) if args.text else dump(report))
    return 0


if __name__ == "__main__":
    sys.exit(main())

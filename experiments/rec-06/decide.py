"""REC-06 (#424): acceptance conditions follow what a delivery contains, not what it calls itself.

Read-only, offline, fixed clock. A case in (a delivery, the host's facts, and optionally the
observations of a recompute that was run again), one decision document out. Nothing is started,
no wall clock is read, nothing is written.

The rule (`acceptance-by-content`):

* Four delivery types: `research`, `review`, `code_change`, `production_recovery`. There is no
  default: a delivery that names none, or names something else, is refused and the four are listed.
* The content classes (`report`, `code`, `recovery`) come from the artifacts and from the host's
  facts, never from the declared type. A declared type that is not what the content amounts to is
  refused, and the decision still lists every condition the content asks for.
* Read-only content (research, review) is accepted on recomputable artifacts: a report whose bytes
  are the output of a command that can be run again, with the expected exit code and output digest;
  a written report is accepted when it cites one.
* A code change, declared or seen by the host and not declared, requires the full engineering
  gate: the gate command the policy names, bound to the delivered revision, passing, with output.
* A production recovery requires its own evidence: the rollback or restore, and a verification that
  ran after it, on the same environment and on the restored revision, and passed.

CLI:
  python3 -B decide.py CASE.json [--now RFC3339] [--text]
  python3 -B decide.py --delivery D.json --facts F.json [--observations O.json] [--text]
"""
from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
import sys

SCHEMA_CASE = "harness.rec06.case/v1"
SCHEMA_DELIVERY = "harness.rec06.delivery/v1"
SCHEMA_FACTS = "harness.rec06.facts/v1"
SCHEMA_OBSERVATIONS = "harness.rec06.observations/v1"
SCHEMA_DECISION = "harness.rec06.decision/v1"
SCHEMA_REFUSAL = "harness.rec06.refusal/v1"
SCHEMA_POLICY = "harness.rec06.policy/v1"
RULE = "acceptance-by-content"

TYPES = ("research", "review", "code_change", "production_recovery")
READ_ONLY_TYPES = ("research", "review")
KINDS = ("report", "change", "recovery")
CLASSES = ("code", "recovery", "report")
REQUIREMENTS = ("recomputable-report", "engineering-gate", "recovery-evidence")
ACCEPT = "accept"
REFUSE = "refuse"

R_REPORT = "recomputable-report"
R_GATE = "engineering-gate"
R_RECOVERY = "recovery-evidence"

# Why a case is not judged at all: its shape cannot be trusted. `schema.json` lists the same set.
REFUSAL_REASONS = (
    "not-json",
    "not-an-object",
    "schema",
    "facts-missing",
    "missing-field",
    "bad-field",
    "bad-artifacts",
)

# What a decision can find wrong with a delivery. `schema.json` lists the same set.
FINDING_REASONS = (
    # the declared type
    "type-missing",
    "type-unknown",
    "type-mismatch",
    "reviewed-missing",
    # the artifacts themselves
    "bad-artifact",
    # a read-only report and its recompute
    "no-recomputable-report",
    "report-cites-nothing",
    "recompute-incomplete",
    "recompute-not-argv",
    "recompute-no-op",
    "recompute-program-not-allowed",
    "recompute-flag-not-allowed",
    "recompute-is-a-copy",
    "recompute-failed",
    "recompute-empty-output",
    "recompute-digest-mismatch",
    "recompute-not-reproduced",
    "unknown-observation",
    # a code change and its gate
    "undeclared-change",
    "change-not-observed",
    "change-not-bound",
    "gate-missing",
    "gate-incomplete",
    "gate-not-full",
    "gate-stale",
    "gate-failed",
    "gate-empty-output",
    # a production recovery and its verification
    "undeclared-recovery",
    "recovery-not-observed",
    "verification-missing",
    "verification-incomplete",
    "verification-no-op",
    "verification-not-bound",
    "verification-too-early",
    "verification-failed",
    "verification-empty-output",
)

_DIGEST = re.compile(r"^sha256:[0-9a-f]{16,64}$")
_EMPTY_SHA256 = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
_INSTANT = re.compile(
    r"^(?P<year>\d{4})-(?P<month>\d{2})-(?P<day>\d{2})T(?P<hour>\d{2}):(?P<minute>\d{2}):"
    r"(?P<second>\d{2})(?:\.(?P<fraction>\d{1,9}))?Z$")
_DAYS = (31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31)
_NAME = re.compile(r"^[A-Za-z0-9][A-Za-z0-9._/-]*$")
_PATH = re.compile(r"^[A-Za-z0-9._][A-Za-z0-9._/-]*$")
_CONTROL = re.compile(r"[\x00-\x1f\x7f]")
_MAX_NAME = 200
_MAX_PATHS = 10000
_MAX_LISTED = 5

_MISSING = object()
_POLICY_PATH = os.path.join(os.path.dirname(os.path.abspath(__file__)), "policy.json")


class Refusal(ValueError):
    """The case is not judged: its shape cannot be trusted, so there is no verdict to give."""

    def __init__(self, reason, detail):
        super().__init__("%s: %s" % (reason, detail))
        if reason not in REFUSAL_REASONS:
            raise AssertionError("unknown refusal reason %r" % (reason,))
        self.reason = reason
        self.detail = detail

    def document(self):
        return {
            "schema": SCHEMA_REFUSAL,
            "rule": RULE,
            "reason": self.reason,
            "detail": self.detail,
            "read_only": True,
        }


class PolicyError(ValueError):
    """The policy file is not one this judge can read."""


def canonical(value):
    """The one byte string a JSON value is hashed and compared as."""
    return json.dumps(value, sort_keys=True, separators=(",", ":"), ensure_ascii=False)


def digest_of(value):
    """A value's digest: sha256 and its first 16 hex digits, as every digest here is written."""
    return "sha256:" + hashlib.sha256(canonical(value).encode("utf-8")).hexdigest()[:16]


def _leap(year):
    return year % 4 == 0 and (year % 100 != 0 or year % 400 == 0)


def instant(text):
    """An RFC3339 instant in UTC, normalized so that two of them compare as strings.

    `2026-12-20T10:55:35Z` and `2026-12-20T10:55:35.000Z` are the same instant and normalize to the
    same string; anything that is not `YYYY-MM-DDTHH:MM:SS[.fraction]Z` is refused.
    """
    if not isinstance(text, str):
        raise ValueError("not a string")
    found = _INSTANT.match(text)
    if not found:
        raise ValueError("not RFC3339 UTC (YYYY-MM-DDTHH:MM:SS[.fraction]Z)")
    year, month, day, hour, minute, second = (
        int(found.group(name))
        for name in ("year", "month", "day", "hour", "minute", "second"))
    fraction = found.group("fraction") or ""
    days = _DAYS[month - 1] + (1 if month == 2 and _leap(year) else 0) if 1 <= month <= 12 else 0
    if not 1 <= day <= days or hour > 23 or minute > 59 or second > 60:
        raise ValueError("no such moment")
    return "%04d-%02d-%02dT%02d:%02d:%02d.%sZ" % (
        year, month, day, hour, minute, second, fraction.ljust(9, "0"))


def is_digest(value):
    return isinstance(value, str) and _DIGEST.match(value) is not None


def is_empty_digest(value):
    """Whether a digest is the digest of no bytes, at whatever length it was pinned."""
    if not is_digest(value):
        return False
    return _EMPTY_SHA256.startswith(value.split(":", 1)[1])


def is_name(value):
    return (isinstance(value, str) and 0 < len(value) <= _MAX_NAME and _NAME.match(value) is not None)


def is_path(value):
    if not isinstance(value, str) or not 0 < len(value) <= _MAX_NAME or not _PATH.match(value):
        return False
    return all(part and part not in (".", "..") for part in value.split("/"))


def _shown(value):
    """A host-supplied value as short text for a message, never as more than a short plain string."""
    if isinstance(value, str):
        if len(value) <= 40 and not _CONTROL.search(value):
            return '"%s"' % value
        return "a string of %d characters" % len(value)
    if value is None:
        return "null"
    if isinstance(value, bool):
        return "a boolean"
    if isinstance(value, (int, float)):
        return "a number"
    if isinstance(value, list):
        return "a list"
    return "an object"


def _listed(paths):
    """Up to five paths and how many there are in all."""
    shown = ", ".join(paths[:_MAX_LISTED])
    if len(paths) > _MAX_LISTED:
        shown += " and %d more" % (len(paths) - _MAX_LISTED)
    return shown


def _is_argv(value):
    return (isinstance(value, list) and value
            and all(isinstance(token, str) and token and not _CONTROL.search(token)
                    for token in value))


def _is_int(value):
    return type(value) is int


def load_policy(path=None):
    """The policy beside this file, or the one at `path`. Reading it is the only I/O here."""
    with open(path or _POLICY_PATH, "r", encoding="utf-8") as handle:
        policy = json.load(handle)
    if not isinstance(policy, dict) or policy.get("schema") != SCHEMA_POLICY:
        raise PolicyError("the policy is not %s" % SCHEMA_POLICY)
    for section in ("gate", "digest", "recompute", "recovery"):
        if not isinstance(policy.get(section), dict):
            raise PolicyError("the policy has no %r section" % section)
    if not _is_argv(policy["gate"].get("command")):
        raise PolicyError("the policy's gate command is not a list of arguments")
    return policy


# --- reading the case ---------------------------------------------------------------------------

def typed(document, schema, what):
    """A versioned document: an object that says which version it is."""
    if not isinstance(document, dict):
        raise Refusal("not-an-object", "the %s is not an object" % what)
    if "schema" not in document:
        raise Refusal("missing-field", "the %s names no schema (it must be %s)" % (what, schema))
    if document["schema"] != schema:
        raise Refusal("schema", "the %s is %s (this judge reads %s)"
                      % (what, _shown(document["schema"]), schema))
    return document


def _facts_of(case):
    if "facts" not in case or case["facts"] is None:
        raise Refusal(
            "facts-missing",
            "the case carries no host facts; without what the host observed the judge cannot tell "
            "whether the tree changed")
    facts = typed(case["facts"], SCHEMA_FACTS, "facts")
    for field in ("base", "head", "changed_paths"):
        if field not in facts:
            raise Refusal("missing-field", "the facts have no %r" % field)
    if not is_name(facts["base"]) or not is_name(facts["head"]):
        raise Refusal("bad-field", "the facts' base and head are not revision names")
    paths = facts["changed_paths"]
    if not isinstance(paths, list) or len(paths) > _MAX_PATHS:
        raise Refusal("bad-field", "the facts' changed_paths is not a list of paths")
    for path in paths:
        if not is_path(path):
            raise Refusal("bad-field", "the facts' changed_paths holds something that is not a "
                                       "relative path")
    seen = set()
    stamps = []
    if "recoveries" in facts and facts["recoveries"] is not None:
        recoveries = facts["recoveries"]
        if not isinstance(recoveries, list):
            raise Refusal("bad-field", "the facts' recoveries is not a list")
        for entry in recoveries:
            if not isinstance(entry, dict):
                raise Refusal("bad-field", "a fact recovery is not an object")
            for field in ("environment", "action", "from_revision", "to_revision", "at"):
                if field not in entry:
                    raise Refusal("missing-field", "a fact recovery has no %r" % field)
            if not (is_name(entry["environment"]) and is_name(entry["from_revision"])
                    and is_name(entry["to_revision"])):
                raise Refusal("bad-field", "a fact recovery names no plain environment and "
                                           "revisions")
            try:
                stamps.append(instant(entry["at"]))
            except ValueError as error:
                raise Refusal("bad-field", "a fact recovery's time is %s" % error)
            key = (entry["environment"], entry["action"], entry["from_revision"],
                   entry["to_revision"])
            seen.add(key)
    return facts, frozenset(paths), frozenset(seen), stamps


def _observations_of(case):
    if "observations" not in case or case["observations"] is None:
        return None
    observations = typed(case["observations"], SCHEMA_OBSERVATIONS, "observations")
    if "recomputed" not in observations:
        raise Refusal("missing-field", "the observations have no 'recomputed'")
    rows = observations["recomputed"]
    if not isinstance(rows, list):
        raise Refusal("bad-field", "the observations' recomputed is not a list")
    for row in rows:
        if not isinstance(row, dict):
            raise Refusal("bad-field", "an observation is not an object")
        for field in ("path", "exit_code", "output_digest"):
            if field not in row:
                raise Refusal("missing-field", "an observation has no %r" % field)
        if not isinstance(row["path"], str) or not row["path"]:
            raise Refusal("bad-field", "an observation names no path")
        if row["exit_code"] is not None and not _is_int(row["exit_code"]):
            raise Refusal("bad-field", "an observation's exit_code is neither an integer nor null")
        if row["output_digest"] is not None and not is_digest(row["output_digest"]):
            raise Refusal("bad-field", "an observation's output_digest is neither a digest nor null")
    return rows


def load_case(text):
    """A case document from JSON text. A single object; anything else is refused."""
    try:
        parsed = json.loads(text)
    except ValueError as error:
        raise Refusal("not-json", "the input is not JSON: %s" % error)
    if not isinstance(parsed, dict):
        raise Refusal("not-an-object", "the input is not a case object")
    return parsed


# --- screening a recompute command --------------------------------------------------------------

def _options(args):
    """The option tokens among `args`, up to a `--` separator."""
    found = []
    for token in args:
        if token == "--":
            break
        if token.startswith("-") and token != "-":
            found.append(token)
    return found


def _interpreter_options(args):
    """The options of an interpreter: those before its script, or before a `--`."""
    found = []
    for token in args:
        if token == "--" or not token.startswith("-"):
            break
        found.append(token)
    return found


def _takes_forbidden(args, flag):
    for token in _options(args):
        if token == flag or token.startswith(flag + "="):
            return True
        # A cluster of short options: -Bc is -B -c.
        if (len(flag) == 2 and flag[0] == "-" and token[0] == "-" and token[1] != "-"
                and token[1:].isalpha() and flag[1] in token[1:]):
            return True
    return False


def screen_command(command, path, policy):
    """What is wrong with a recompute command, as (reason, detail) pairs, before it is ever run.

    A screen, not a proof: an allowed interpreter running a script of its own can still write. The
    host's facts are what shows that a tree changed.
    """
    rules = policy["recompute"]
    problems = []
    program, args = command[0], command[1:]
    if program in rules.get("no_op_programs", ()):
        return [("recompute-no-op",
                 "%s proves nothing whatever the arguments are" % _shown(program))]
    spec = rules.get("programs", {}).get(program)
    if "/" in program or "\\" in program:
        return [("recompute-program-not-allowed",
                 "the program is a path; a recompute names %s so that it runs anywhere"
                 % _shown(program))]
    if spec is None:
        return [("recompute-program-not-allowed",
                 "%s is not one of the programs a recompute may start (%s)"
                 % (_shown(program), ", ".join(sorted(rules.get("programs", {})))))]

    own = _interpreter_options(args) if "required_flags" in spec else _options(args)
    for flag in spec.get("required_flags", ()):
        if flag not in own:
            problems.append(("recompute-flag-not-allowed",
                             "%s needs %s: a recompute writes nothing" % (_shown(program), flag)))
    for flag in spec.get("forbidden_flags", ()):
        if _takes_forbidden(own, flag):
            problems.append(("recompute-flag-not-allowed",
                             "%s %s is not a read-only way to run it" % (_shown(program), flag)))
    if "subcommands" in spec:
        rest = list(args)
        while rest and rest[0] in spec.get("global_flags", ()):
            rest.pop(0)
        if not rest or rest[0].startswith("-"):
            problems.append(("recompute-program-not-allowed",
                             "git is given no subcommand"))
        elif rest[0] not in spec["subcommands"]:
            problems.append(("recompute-program-not-allowed",
                             "git %s is not one of the read-only subcommands (%s)"
                             % (_shown(rest[0]), ", ".join(spec["subcommands"]))))
    if program in rules.get("pass_through_programs", ()) and path in args:
        problems.append(("recompute-is-a-copy",
                         "%s given the artifact's own path only reads it back; that is not a "
                         "recompute" % _shown(program)))
    return problems


# --- the decision -------------------------------------------------------------------------------

def _finding(reason, detail, artifact=None, path=None, requirement=None):
    if reason not in FINDING_REASONS:
        raise AssertionError("unknown finding reason %r" % (reason,))
    return {"reason": reason, "requirement": requirement, "artifact": artifact, "path": path,
            "detail": detail}


def check_recompute(recompute, index, path, digest, policy, add):
    """Everything wrong with one report's recompute, added through `add`. Returns True when it is
    well formed enough to be a recomputed report at all. `recompute.py` calls this before it starts
    a command, so the screen a reader gets and the screen the runner applies are one function."""
    if not isinstance(recompute, dict):
        add("recompute-incomplete", "recompute is not an object", index, path, R_REPORT)
        return False
    missing = [field for field in ("command", "exit_code", "output_digest") if field not in recompute]
    if missing:
        add("recompute-incomplete", "recompute has no %s" % ", ".join(missing), index, path, R_REPORT)
    command = recompute.get("command")
    if not _is_argv(command):
        if isinstance(command, list) and not command:
            add("recompute-incomplete", "the recompute command is empty", index, path, R_REPORT)
        elif "command" in recompute:
            add("recompute-not-argv",
                "the recompute command is not a list of arguments (%s); a shell string cannot be "
                "screened" % _shown(command), index, path, R_REPORT)
    elif path is not None:
        for reason, detail in screen_command(command, path, policy):
            add(reason, detail, index, path, R_REPORT)
    code = recompute.get("exit_code")
    if "exit_code" in recompute and not _is_int(code):
        add("recompute-incomplete", "the recompute exit_code is not an integer", index, path,
            R_REPORT)
    elif _is_int(code) and code != 0:
        add("recompute-failed", "the recompute is expected to exit %d" % code, index, path, R_REPORT)
    output = recompute.get("output_digest")
    if "output_digest" in recompute and not is_digest(output):
        add("recompute-incomplete", "the recompute output_digest is not a digest", index, path,
            R_REPORT)
    elif is_digest(output):
        if is_empty_digest(output):
            add("recompute-empty-output", "the recompute is expected to print nothing", index,
                path, R_REPORT)
        if is_digest(digest) and output != digest:
            add("recompute-digest-mismatch",
                "the recompute is expected to print something other than the artifact", index, path,
                R_REPORT)
    return True


def _check_gate(artifact, index, policy, facts, add):
    gate = artifact.get("gate", _MISSING)
    if gate is _MISSING:
        add("gate-missing", "the code change carries no gate run", index, None, R_GATE)
        return
    if not isinstance(gate, dict):
        add("gate-incomplete", "the gate is not an object", index, None, R_GATE)
        return
    missing = [field for field in ("command", "head", "exit_code", "output_digest")
               if field not in gate]
    if missing:
        add("gate-incomplete", "the gate has no %s" % ", ".join(missing), index, None, R_GATE)
    full = policy["gate"]["command"]
    command = gate.get("command")
    if "command" in gate and not (command == full or command == " ".join(full)):
        add("gate-not-full",
            "the gate run is %s; the full gate is `%s`" % (_shown(command), " ".join(full)),
            index, None, R_GATE)
    head = gate.get("head")
    if "head" in gate and head != facts["head"]:
        add("gate-stale", "the gate ran on %s; the delivered revision is %s"
            % (_shown(head), facts["head"]), index, None, R_GATE)
    code = gate.get("exit_code")
    if "exit_code" in gate and not _is_int(code):
        add("gate-incomplete", "the gate exit_code is not an integer", index, None, R_GATE)
    elif _is_int(code) and code != 0:
        add("gate-failed", "the gate exited %d" % code, index, None, R_GATE)
    output = gate.get("output_digest")
    if "output_digest" in gate and not is_digest(output):
        add("gate-incomplete", "the gate output_digest is not a digest", index, None, R_GATE)
    elif is_digest(output) and is_empty_digest(output):
        add("gate-empty-output", "the gate printed nothing", index, None, R_GATE)


def _check_verification(artifact, index, policy, add):
    verification = artifact.get("verification", _MISSING)
    if verification is _MISSING:
        add("verification-missing", "the recovery carries no verification", index, None, R_RECOVERY)
        return
    if not isinstance(verification, dict):
        add("verification-incomplete", "the verification is not an object", index, None, R_RECOVERY)
        return
    missing = [field for field in ("command", "environment", "revision", "at", "exit_code",
                                   "output_digest") if field not in verification]
    if missing:
        add("verification-incomplete", "the verification has no %s" % ", ".join(missing), index,
            None, R_RECOVERY)
    command = verification.get("command")
    if "command" in verification:
        if not _is_argv(command):
            add("verification-incomplete",
                "the verification command is not a list of arguments (%s)" % _shown(command),
                index, None, R_RECOVERY)
        elif command[0] in policy["recovery"].get("no_op_programs", ()):
            add("verification-no-op",
                "%s proves nothing whatever the arguments are" % _shown(command[0]),
                index, None, R_RECOVERY)
    if "environment" in verification and verification["environment"] != artifact["environment"]:
        add("verification-not-bound", "the verification ran on %s; the recovery is on %s"
            % (_shown(verification["environment"]), artifact["environment"]), index, None,
            R_RECOVERY)
    if "revision" in verification and verification["revision"] != artifact["to_revision"]:
        add("verification-not-bound", "the verification ran on %s; the restored revision is %s"
            % (_shown(verification["revision"]), artifact["to_revision"]), index, None, R_RECOVERY)
    at = verification.get("at")
    if "at" in verification:
        try:
            at = instant(at)
        except ValueError as error:
            add("verification-incomplete", "the verification time is %s" % error, index, None,
                R_RECOVERY)
            at = None
        if at is not None and at <= artifact["at"]:
            add("verification-too-early",
                "the verification ran at or before the recovery, so it cannot show the recovery",
                index, None, R_RECOVERY)
    code = verification.get("exit_code")
    if "exit_code" in verification and not _is_int(code):
        add("verification-incomplete", "the verification exit_code is not an integer", index, None,
            R_RECOVERY)
    elif _is_int(code) and code != 0:
        add("verification-failed", "the verification exited %d" % code, index, None, R_RECOVERY)
    output = verification.get("output_digest")
    if "output_digest" in verification and not is_digest(output):
        add("verification-incomplete", "the verification output_digest is not a digest", index,
            None, R_RECOVERY)
    elif is_digest(output) and is_empty_digest(output):
        add("verification-empty-output", "the verification printed nothing", index, None, R_RECOVERY)


def _read_artifacts(delivery, policy, facts, observed, add):
    """Every artifact, checked on its own. Returns the three lists of those that are what they
    say they are, each entry carrying its index in the delivery, and every instant in them."""
    reports, changes, recoveries, stamps = [], [], [], []
    paths_seen = {}
    for index, artifact in enumerate(delivery["artifacts"]):
        if not isinstance(artifact, dict):
            add("bad-artifact", "artifact %d is not an object" % index, index)
            continue
        kind = artifact.get("kind")
        if kind not in KINDS:
            add("bad-artifact", "artifact %d has the kind %s; it is one of %s"
                % (index, _shown(kind), ", ".join(KINDS)), index)
            continue
        if kind == "report":
            path = artifact.get("path")
            digest = artifact.get("digest")
            if not is_path(path):
                add("bad-artifact", "artifact %d (report) names no relative path" % index, index)
                path = None
            if not is_digest(digest):
                add("bad-artifact", "artifact %d (report) has no digest" % index, index, path)
            has_recompute, has_cites = "recompute" in artifact, "cites" in artifact
            if has_recompute == has_cites:
                add("bad-artifact",
                    "artifact %d (report) needs exactly one of `recompute` (its bytes are the "
                    "output of a command) and `cites` (it is a written report citing recomputed "
                    "ones)" % index, index, path)
                continue
            if path is not None:
                if path in paths_seen:
                    add("bad-artifact", "artifact %d shares the path %s with artifact %d"
                        % (index, path, paths_seen[path]), index, path)
                    continue
                paths_seen[path] = index
            if has_recompute:
                recomputed = check_recompute(artifact["recompute"], index, path, digest, policy, add)
                if recomputed and path is not None:
                    reports.append({"index": index, "path": path, "recomputed": True,
                                    "recompute": artifact["recompute"]})
            else:
                cites = artifact["cites"]
                if not isinstance(cites, list) or not all(isinstance(item, str) for item in cites):
                    add("bad-artifact", "artifact %d (report) has no list of cited paths" % index,
                        index, path)
                    continue
                reports.append({"index": index, "path": path, "recomputed": False, "cites": cites})
        elif kind == "change":
            base, head = artifact.get("base"), artifact.get("head")
            paths = artifact.get("paths")
            diff_digest = artifact.get("diff_digest")
            sound = True
            if not is_name(base) or not is_name(head):
                add("bad-artifact", "artifact %d (change) names no base and head revisions" % index,
                    index)
                sound = False
            if not isinstance(paths, list) or not paths or len(paths) > _MAX_PATHS \
                    or not all(is_path(item) for item in paths):
                add("bad-artifact", "artifact %d (change) lists no changed paths" % index, index)
                sound = False
            if not is_digest(diff_digest):
                add("bad-artifact", "artifact %d (change) has no diff digest" % index, index)
                sound = False
            if not sound:
                continue
            if base != facts["base"] or head != facts["head"]:
                add("change-not-bound",
                    "the change is %s..%s; the host observed %s..%s"
                    % (base, head, facts["base"], facts["head"]), index, None, R_GATE)
            unseen = sorted(set(paths) - observed)
            if unseen:
                add("change-not-observed",
                    "the change lists %d path(s) the host did not see changed: %s"
                    % (len(unseen), _listed(unseen)), index, None, R_GATE)
            _check_gate(artifact, index, policy, facts, add)
            changes.append({"index": index, "base": base, "head": head,
                            "paths": frozenset(paths), "has_gate": "gate" in artifact})
        else:
            environment, action = artifact.get("environment"), artifact.get("action")
            source, target = artifact.get("from_revision"), artifact.get("to_revision")
            at = artifact.get("at")
            sound = True
            if not is_name(environment):
                add("bad-artifact", "artifact %d (recovery) names no environment" % index, index)
                sound = False
            if action not in policy["recovery"].get("actions", ()):
                add("bad-artifact", "artifact %d (recovery) has the action %s; it is one of %s"
                    % (index, _shown(action), ", ".join(policy["recovery"].get("actions", ()))),
                    index)
                sound = False
            if not is_name(source) or not is_name(target) or source == target:
                add("bad-artifact",
                    "artifact %d (recovery) names no two different revisions" % index, index)
                sound = False
            try:
                at = instant(at)
            except ValueError as error:
                add("bad-artifact", "artifact %d (recovery) has a time that is %s" % (index, error),
                    index)
                sound = False
            if not sound:
                continue
            artifact = dict(artifact, at=at)
            _check_verification(artifact, index, policy, add)
            verification = artifact.get("verification")
            if isinstance(verification, dict):
                try:
                    stamps.append(instant(verification.get("at")))
                except ValueError:
                    pass  # already a finding: a verification whose time cannot be read
            recoveries.append({"index": index, "environment": environment, "action": action,
                               "from_revision": source, "to_revision": target, "at": at,
                               "key": (environment, action, source, target)})
    return reports, changes, recoveries, stamps


def _reasons_of(findings):
    return sorted({finding["reason"] for finding in findings})


def decide(case, policy=None, now=None):
    """The decision document for a case. Pure: the input is never changed and nothing is started.

    `policy` defaults to the policy file beside this module. `now` is the fixed clock the decision
    is dated by; without it the latest instant in the case is used.
    """
    policy = load_policy() if policy is None else policy
    if not isinstance(case, dict):
        raise Refusal("not-an-object", "the case is not an object")
    if "schema" in case and case["schema"] != SCHEMA_CASE:
        raise Refusal("schema", "the case is %s (this judge reads %s)"
                      % (_shown(case["schema"]), SCHEMA_CASE))
    if "delivery" not in case:
        raise Refusal("missing-field", "the case has no `delivery`")
    delivery = typed(case["delivery"], SCHEMA_DELIVERY, "delivery")
    for field in ("task", "artifacts"):
        if field not in delivery:
            raise Refusal("missing-field", "the delivery has no %r" % field)
    if not is_name(delivery["task"]):
        raise Refusal("bad-field", "the delivery's task is not a plain name")
    if not isinstance(delivery["artifacts"], list):
        raise Refusal("bad-artifacts", "the delivery's artifacts is not a list")
    facts, observed, observed_recoveries, fact_stamps = _facts_of(case)
    observation_rows = _observations_of(case)

    findings = []

    def add(reason, detail, artifact=None, path=None, requirement=None):
        findings.append(_finding(reason, detail, artifact, path, requirement))

    # The declared type. There is no default.
    declared = delivery.get("type", _MISSING)
    type_known = True
    if declared is _MISSING or declared is None:
        type_known = False
        add("type-missing", "the delivery declares no type; it is one of: %s" % ", ".join(TYPES))
    elif not isinstance(declared, str) or declared not in TYPES:
        type_known = False
        add("type-unknown", "the delivery declares the type %s; it is one of: %s"
            % (_shown(declared), ", ".join(TYPES)))

    reports, changes, recoveries, artifact_stamps = _read_artifacts(delivery, policy, facts,
                                                                   observed, add)

    # What the host saw that the delivery does not account for.
    declared_paths = frozenset().union(*[change["paths"] for change in changes]) if changes \
        else frozenset()
    uncovered = sorted(observed - declared_paths)
    code = bool(changes) or bool(observed)
    recovery = bool(recoveries) or bool(observed_recoveries)
    if uncovered:
        add("undeclared-change",
            "the host saw %d changed path(s) no artifact accounts for: %s"
            % (len(uncovered), _listed(uncovered)), None, None, R_GATE)
    if code and not any(change["has_gate"] for change in changes):
        if not changes:
            add("gate-missing", "a code change exists and nothing in the delivery carries a gate run",
                None, None, R_GATE)

    classes = []
    if reports:
        classes.append("report")
    if code:
        classes.append("code")
    if recovery:
        classes.append("recovery")

    if recovery:
        effective = "production_recovery"
    elif code:
        effective = "code_change"
    elif declared in READ_ONLY_TYPES:
        effective = declared
    else:
        effective = None

    # A review is about a revision; a research answer is about a question and needs nothing pinned.
    if effective == "review":
        reviewed = delivery.get("reviewed")
        if not isinstance(reviewed, dict) or not is_name(reviewed.get("repo")) \
                or not is_name(reviewed.get("revision")):
            add("reviewed-missing",
                "a review names the repository and the revision it reviewed (`reviewed`); findings "
                "about a moving target cannot be recomputed")

    if type_known and declared != effective:
        add("type-mismatch", _mismatch(declared, effective, code, recovery))

    # The read-only condition: at least one recomputed report, and every written report cites one.
    recomputed = {report["path"]: report for report in reports if report["recomputed"]}
    if effective in READ_ONLY_TYPES and not recomputed:
        add("no-recomputable-report",
            "a read-only delivery is accepted on a recomputable artifact, and it has none",
            None, None, R_REPORT)
    for report in reports:
        if report["recomputed"]:
            continue
        cited = [item for item in report["cites"] if item in recomputed]
        if not cited:
            add("report-cites-nothing",
                "the written report cites no recomputed report of this delivery (%s)"
                % ("it cites nothing" if not report["cites"]
                   else "not %s" % _listed(sorted(set(report["cites"])))),
                report["index"], report["path"], R_REPORT)

    # The production side, when the host could look.
    declared_keys = {item["key"] for item in recoveries}
    for key in sorted(observed_recoveries - declared_keys):
        add("undeclared-recovery",
            "the host recorded a %s on %s (%s to %s) that no artifact declares"
            % (key[1], key[0], key[2], key[3]), None, None, R_RECOVERY)
    if "recoveries" in facts and facts["recoveries"] is not None:
        for item in recoveries:
            if item["key"] not in observed_recoveries:
                add("recovery-not-observed",
                    "the %s on %s (%s to %s) is not in what the host recorded"
                    % (item["action"], item["environment"], item["from_revision"],
                       item["to_revision"]), item["index"], None, R_RECOVERY)

    # What a recompute that was run again printed.
    reproduced = {}
    if observation_rows is not None:
        for row in observation_rows:
            report = recomputed.get(row["path"])
            if report is None:
                add("unknown-observation",
                    "an observation names %s, which is no recomputed report of this delivery"
                    % _shown(row["path"]))
                continue
            recompute = report["recompute"]
            same = (row["exit_code"] is not None and row["output_digest"] is not None
                    and _is_int(recompute.get("exit_code"))
                    and row["exit_code"] == recompute.get("exit_code")
                    and row["output_digest"] == recompute.get("output_digest"))
            reproduced[report["path"]] = reproduced.get(report["path"], True) and same
            if not same:
                add("recompute-not-reproduced",
                    "running the recompute again did not print the artifact", report["index"],
                    report["path"], R_REPORT)

    required = []
    if effective in READ_ONLY_TYPES:
        required.append((R_REPORT, ["the delivery is read-only (%s)" % effective]))
    if code:
        why = []
        if changes:
            why.append("artifact %s is a code change"
                       % ", ".join(str(change["index"]) for change in changes))
        if observed:
            why.append("the host observed %d changed path(s)" % len(observed))
        required.append((R_GATE, why))
    if recovery:
        why = []
        if recoveries:
            why.append("artifact %s is a production recovery"
                       % ", ".join(str(item["index"]) for item in recoveries))
        if observed_recoveries:
            why.append("the host recorded %d recovery action(s)" % len(observed_recoveries))
        required.append((R_RECOVERY, why))
    requirements = []
    for name, because in required:
        unmet = _reasons_of([item for item in findings if item["requirement"] == name])
        requirements.append({"id": name, "met": not unmet, "because": because,
                            "unmet": unmet})

    evaluated_at = instant(now) if now is not None else None
    if evaluated_at is None:
        stamps = [item["at"] for item in recoveries] + artifact_stamps + fact_stamps
        evaluated_at = max(stamps) if stamps else None

    return {
        "schema": SCHEMA_DECISION,
        "rule": RULE,
        "task": delivery["task"],
        "declared_type": declared if type_known else None,
        "effective_type": effective,
        "classes": sorted(classes),
        "verdict": ACCEPT if not findings else REFUSE,
        "requirements": requirements,
        "findings": findings,
        "recomputed": {"declared": len(recomputed),
                       "observed": len(reproduced),
                       "reproduced": sum(1 for same in reproduced.values() if same)},
        "evaluated_at": evaluated_at,
        "policy_digest": digest_of(policy),
        "delivery_digest": digest_of(delivery),
        "facts_digest": digest_of(facts),
        "read_only": True,
    }


def _mismatch(declared, effective, code, recovery):
    if effective is None:
        return ("the delivery declares %s, but neither its artifacts nor the host's facts hold "
                "one: a report is not a %s" % (declared, declared))
    if declared in READ_ONLY_TYPES and effective == "code_change":
        return ("the delivery declares %s, but a code change is part of it; the engineering gate "
                "applies and it is a code_change" % declared)
    if declared in READ_ONLY_TYPES:
        return ("the delivery declares %s, but a production recovery is part of it; recovery "
                "evidence applies and it is a production_recovery" % declared)
    if declared == "code_change" and effective == "production_recovery":
        return ("the delivery declares code_change, but a production recovery is part of it; "
                "recovery evidence applies and it is a production_recovery")
    if declared == "production_recovery" and effective == "code_change":
        return ("the delivery declares production_recovery, but no recovery is declared or "
                "recorded; what is here is a code_change")
    return "the delivery declares %s, but its content is %s" % (declared, effective)


# --- the command line ---------------------------------------------------------------------------

def render(decision):
    """The decision as lines a person reads: the verdict, then every finding."""
    classes = ", ".join(decision["classes"]) or "nothing"
    head = "交付 %s：声明为 %s，内容是 %s（%s）→ %s" % (
        decision["task"], decision["declared_type"] or "（未声明）",
        decision["effective_type"] or "只读报告，无法区分研究还是审查", classes,
        "可验收" if decision["verdict"] == ACCEPT else "拒绝")
    lines = [head]
    for requirement in decision["requirements"]:
        lines.append("  要求 %s：%s（%s）" % (
            requirement["id"], "满足" if requirement["met"] else "不满足",
            "；".join(requirement["because"])))
    for finding in decision["findings"]:
        where = ""
        if finding["artifact"] is not None:
            where = " [产物 %d%s]" % (finding["artifact"],
                                     " " + finding["path"] if finding["path"] else "")
        lines.append("  - %s%s：%s" % (finding["reason"], where, finding["detail"]))
    return "\n".join(lines)


def _read(path):
    with open(path, "r", encoding="utf-8") as handle:
        return handle.read()


def _document(path, what):
    return json.loads(_read(path))


def main(argv=None):
    argv = sys.argv[1:] if argv is None else list(argv)
    parser = argparse.ArgumentParser(
        prog="decide.py",
        description="REC-06: a delivery, the host's facts and optional observations in, a "
                    "read-only decision out. Starts nothing and writes nothing.",
    )
    parser.add_argument("case", nargs="?", help="a case file: delivery, facts, observations")
    parser.add_argument("--delivery", help="a delivery file (with --facts)")
    parser.add_argument("--facts", help="the host's facts file")
    parser.add_argument("--observations", help="what re-running the recomputes printed")
    parser.add_argument("--now", help="fixed clock the decision is dated by (RFC3339 UTC)")
    parser.add_argument("--text", action="store_true", help="print lines for a person, not JSON")
    args = parser.parse_args(argv)
    try:
        if args.case and (args.delivery or args.facts):
            parser.error("give either a case file or --delivery with --facts")
        if args.case:
            case = load_case(_read(args.case))
        elif args.delivery and args.facts:
            case = {"schema": SCHEMA_CASE, "delivery": _document(args.delivery, "delivery"),
                    "facts": _document(args.facts, "facts")}
            if args.observations:
                case["observations"] = _document(args.observations, "observations")
        else:
            parser.error("give a case file, or --delivery with --facts")
        decision = decide(case, now=args.now)
    except Refusal as refusal:
        print(json.dumps(refusal.document(), indent=2, ensure_ascii=False, sort_keys=True))
        print("rec06: not judged (%s): %s" % (refusal.reason, refusal.detail), file=sys.stderr)
        return 2
    except (PolicyError, OSError, ValueError) as error:
        print("rec06: %s" % error, file=sys.stderr)
        return 2

    if args.text:
        print(render(decision))
    else:
        print(json.dumps(decision, indent=2, ensure_ascii=False, sort_keys=True))
    return 0


if __name__ == "__main__":
    sys.exit(main())

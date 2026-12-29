#!/usr/bin/env python3
"""SELL-08 trial-window engine (issue #89): bring a customer's trial window and the cost of
missing it into the RSI schedule, with the SELL-07 opportunity record and the #25/#86 queue.

Offline, stdlib-only, synthetic data only. No network, no publishing, no customer contact, no
telemetry, no money spent. Every unknown amount stays `{"unknown": "<why>"}` (or null), never 0.

Commands:
  validate   check one replayable request (schema, reused SELL-07 fields, window/timezone rules,
             unknown-money rule, interaction-is-not-revenue rule, upstream change shape)
  decide     evaluate one request at its `as_of` (or --as-of) and print/write the decision record:
             understanding gap -> change the explanation first
             no demand evidence -> stop expanding
             reproducible blocker on real delivery -> hand to Builder
             window closing before the next review (or no room left) -> re-evaluate now: schedule
               the reversible small trial, or hand to the owner when it no longer fits; the heavy
               full build keeps waiting
             room on the calendar + an upstream change verifiable on main -> defer the full build
             room, but the upstream change is not verifiable -> ask the owner
  enqueue    idempotent dedupe: the same opportunity (SELL-07 `opportunity_id`) is one queue entry
             shaped like `harness::evolve::queue::Entry` (Q-<8 hex> of `source_kind|key`, merged by
             id like the queue's fold: observations add, evidence tokens union, one entry only)
  close      after a window closes: save missed / on_time / unknown, compute the expected waiting
             loss, check it with the same trial action next round, and record the schedule before
             and after (whether the outcome changed the next schedule)
  batch      run validate + decide + enqueue + close over a samples directory (and the committed
             `samples/timing.json` through the real `harness evolve queue --timing` when --bin is
             given); write deterministic results, the deferring decision's RSI-014 (#88) deferral
             record and an overview. `--upstream real` (default) checks the declared upstream commit
             against this checkout's history; `--upstream fixture` checks the same rule against a
             fixture repository built offline in a temporary directory

Exit codes: 0 ok, 1 refused (a check failed), 2 unreadable file or bad usage.
Python 3 standard library only.
"""

import argparse
import hashlib
import json
import os
import subprocess
import sys
import tempfile
from datetime import datetime, timezone

HERE = os.path.dirname(os.path.abspath(__file__))
REPO_ROOT = os.path.abspath(os.path.join(HERE, "..", ".."))
SELL07_FREEZE = os.path.abspath(os.path.join(HERE, "..", "sell-07", "FREEZE.json"))

SCHEMA_REQUEST = "harness.sell.trial-window.request/v1"
SCHEMA_OUTCOME = "harness.sell.trial-window.outcome/v1"
SCHEMA_OUTCOME_RECORD = "harness.sell.trial-window.outcome-record/v1"
SCHEMA_DECISION = "harness.sell.trial-window.decision/v1"
SCHEMA_QUEUE = "harness.sell.trial-window.queue/v1"
SCHEMA_TIMING = "harness.sell.trial-window.timing/v1"
SCHEMA_OVERVIEW = "harness.sell.trial-window.overview/v1"

EXPERIMENT = "SELL-08"
ISSUE = "Danceiny/harness#89"

# Ends what hangs, and says nothing else: how long git takes is the machine's business.
HANG_SECONDS = 600

# Decision names (first match wins; see decide()).
DEFER_FULL_BUILD = "defer_full_build"
SCHEDULE_SMALL_TRIAL = "schedule_small_trial"
HAND_TO_OWNER = "hand_to_owner"
CHANGE_THE_EXPLANATION_FIRST = "change_the_explanation_first"
STOP_EXPANSION = "stop_expansion"
HAND_TO_BUILDER = "hand_to_builder"
OWNER_REVIEW = "owner_review"

TRIAL_DECISIONS = {DEFER_FULL_BUILD, SCHEDULE_SMALL_TRIAL, HAND_TO_OWNER, OWNER_REVIEW}
VALID_RESULTS = ("missed", "on_time", "unknown")
INTERACTION_FORBIDDEN_KEYS = ("revenue", "income", "amount", "usd", "price", "paid")


class Refused(Exception):
    """A check or rule was violated: exit 1."""


class InputError(Exception):
    """A file could not be read or is malformed: exit 2."""


def _require(condition, message):
    if not condition:
        raise Refused(message)


# --- reading / writing --------------------------------------------------------------------------

def read_json(path):
    try:
        with open(path, "r", encoding="utf-8") as handle:
            return json.load(handle)
    except OSError as error:
        raise InputError("cannot read %s: %s" % (path, error.strerror or error))
    except ValueError as error:
        raise InputError("%s is not valid JSON: %s" % (path, error))


def write_text(path, text):
    if not path:
        return
    directory = os.path.dirname(os.path.abspath(path)) or "."
    os.makedirs(directory, exist_ok=True)
    with open(path, "w", encoding="utf-8") as handle:
        handle.write(text)


def write_json(path, doc):
    write_text(path, json.dumps(doc, indent=2, ensure_ascii=False) + "\n")


def read_jsonl(path):
    try:
        with open(path, "r", encoding="utf-8") as handle:
            lines = [line.strip() for line in handle if line.strip()]
    except OSError as error:
        raise InputError("cannot read %s: %s" % (path, error.strerror or error))
    records = []
    for index, line in enumerate(lines, 1):
        try:
            records.append(json.loads(line))
        except ValueError as error:
            raise InputError("%s:%d is not valid JSON: %s" % (path, index, error))
    return records


def write_jsonl(path, records):
    directory = os.path.dirname(os.path.abspath(path)) or "."
    os.makedirs(directory, exist_ok=True)
    with open(path, "w", encoding="utf-8") as handle:
        for record in records:
            handle.write(json.dumps(record, ensure_ascii=False, sort_keys=True) + "\n")


# --- time ---------------------------------------------------------------------------------------

def parse_ts(value, label):
    """An RFC 3339 instant WITH an offset (or Z). A naive timestamp is refused, never guessed."""
    _require(isinstance(value, str) and value.strip() != "", "%s: timestamp required" % label)
    text = value.strip()
    if text.endswith("Z"):
        text = text[:-1] + "+00:00"
    try:
        moment = datetime.fromisoformat(text)
    except ValueError:
        raise Refused("%s: %r is not an RFC 3339 timestamp" % (label, value))
    _require(moment.tzinfo is not None, "%s: %r has no offset; a timestamp without a timezone is refused" % (label, value))
    return moment


def format_ts(moment):
    return moment.astimezone(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def minutes_between(later, earlier):
    return int((later - earlier).total_seconds() // 60)


def zone_for(name, label):
    try:
        from zoneinfo import ZoneInfo
    except ImportError:  # pragma: no cover - Python 3.9+ always has it
        return None
    try:
        return ZoneInfo(name)
    except Exception:
        raise Refused("%s: unknown timezone %r" % (label, name))


def offset_matches_zone(moment, zone):
    if zone is None:
        return True
    return moment.utcoffset() == moment.astimezone(zone).utcoffset()


# --- reused contract from SELL-07 ---------------------------------------------------------------

def sell07_contract(freeze_path=None):
    """The fixed design and thresholds SELL-07 froze; reusing them keeps one funnel and one set of
    rules. Returns (fixed_design, thresholds, opportunity_id, freeze_path)."""
    path = freeze_path or SELL07_FREEZE
    freeze = read_json(path)
    _require(freeze.get("schema") == "harness.sell.feedback.freeze/v1", "SELL-07 FREEZE.json schema mismatch at %s" % path)
    return freeze.get("fixed_design") or {}, freeze.get("thresholds") or {}, freeze.get("opportunity_id", ""), path


# --- validation ---------------------------------------------------------------------------------

def _unknown_amount_ok(amount, label):
    """Unknown money is null or {"unknown": "<why>"}; a number (especially 0) is never unknown."""
    if amount is None:
        return "null"
    if isinstance(amount, dict):
        _require(set(amount.keys()) == {"unknown"} and isinstance(amount["unknown"], str) and amount["unknown"].strip(),
                 "%s: unknown amount needs {\"unknown\": \"<why>\"} with a reason" % label)
        return "unknown"
    _require(isinstance(amount, (int, float)) and not isinstance(amount, bool) and amount > 0,
             "%s: unknown money must be null or {\"unknown\": ...}, never 0 or a negative number, got %r" % (label, amount))
    return "known"


def _count_block(block, label, allow_amount=False):
    _require(isinstance(block, dict), "%s: block required" % label)
    status = block.get("status")
    _require(status in ("not_yet", "observed"), "%s: status must be not_yet or observed, got %r" % (label, status))
    _require("note" in block and isinstance(block["note"], str) and block["note"].strip(), "%s: note required" % label)
    if "count" in block:
        count = block["count"]
        _require(count is None or (isinstance(count, int) and not isinstance(count, bool) and count >= 0),
                 "%s: count is null or a non-negative integer, got %r" % (label, count))
        if status == "observed":
            _require(isinstance(count, int), "%s: observed status needs an integer count" % label)
        else:
            _require(count is None, "%s: not_yet status keeps count null (never 0)" % label)
    if allow_amount:
        _require("amount" in block, "%s: amount required (null or {\"unknown\": ...} when unknown)" % label)
        kind = _unknown_amount_ok(block["amount"], label + ".amount")
        if status == "not_yet":
            _require(kind != "known", "%s: no payment happened yet, amount cannot be a number" % label)


def _validate_timezone_window(window, need):
    _require(isinstance(window, dict), "observation_window: object required")
    tz_name = window.get("timezone")
    _require(isinstance(tz_name, str) and tz_name.strip(), "observation_window.timezone required")
    zone = zone_for(tz_name, "observation_window.timezone")
    start = parse_ts(window.get("start"), "observation_window.start")
    end = parse_ts(window.get("end"), "observation_window.end")
    next_start = parse_ts(window.get("next_window_start"), "observation_window.next_window_start")
    _require(start < end, "observation_window: start %s must be before end %s" % (window["start"], window["end"]))
    _require(end < next_start, "observation_window: next_window_start must be after end")
    if zone is not None:
        # The declared zone is the window's timezone; the offsets written on the timestamps must
        # agree with it at those instants (a +08:00 window is not labelled America/New_York).
        _require(offset_matches_zone(start, zone),
                 "observation_window.start: offset %s does not match timezone %s" % (window["start"], tz_name))
        _require(offset_matches_zone(end, zone),
                 "observation_window.end: offset %s does not match timezone %s" % (window["end"], tz_name))
    parse_ts(need.get("next_review_at"), "need.next_review_at")
    return start, end, next_start, zone


def validate_request(doc, freeze_path=None, check_contract=True):
    """Validate one request. Returns the SELL-07 contract it was checked against."""
    _require(isinstance(doc, dict), "request must be a JSON object")
    _require(doc.get("schema") == SCHEMA_REQUEST, "request schema is %r, want %r" % (doc.get("schema"), SCHEMA_REQUEST))
    _require(doc.get("experiment") == EXPERIMENT, "request experiment is %r, want %r" % (doc.get("experiment"), EXPERIMENT))
    _require(doc.get("issue") == ISSUE, "request issue is %r, want %r" % (doc.get("issue"), ISSUE))
    provenance = doc.get("provenance")
    _require(isinstance(provenance, str) and provenance.strip(), "request provenance required")
    if provenance.startswith("synthetic"):
        _require("authorized" not in provenance.lower(), "a synthetic sample must not name an authorized source")
    else:
        _require("authorized" in provenance.lower(), "provenance must be synthetic: ... or name an authorized import source")
    _require(isinstance(doc.get("sample_id"), str) and doc["sample_id"].strip(), "request sample_id required")
    parse_ts(doc.get("as_of"), "request.as_of")

    fixed, thresholds, sell07_opportunity, _ = sell07_contract(freeze_path)
    need = doc.get("need")
    _require(isinstance(need, dict), "request.need required")
    _require(isinstance(need.get("opportunity_id"), str) and need["opportunity_id"].strip(), "need.opportunity_id required")
    if check_contract:
        _require(need["opportunity_id"] == sell07_opportunity,
                 "need.opportunity_id %r must reuse SELL-07's %r" % (need["opportunity_id"], sell07_opportunity))
        for key in ("audience", "channel", "harness_version", "trial_action", "expected_output"):
            _require(need.get(key) == fixed.get(key),
                     "need.%s %r must equal SELL-07 frozen %r" % (key, need.get(key), fixed.get(key)))

    evidence = need.get("problem_evidence")
    _require(isinstance(evidence, list) and len(evidence) >= 1, "need.problem_evidence must list at least one item")
    for index, item in enumerate(evidence):
        _require(isinstance(item, dict) and isinstance(item.get("ref"), str) and item["ref"].strip(),
                 "need.problem_evidence[%d].ref required" % index)
        _require(isinstance(item.get("kind"), str) and item["kind"].strip(),
                 "need.problem_evidence[%d].kind required" % index)

    for key in ("prep_minutes", "verify_minutes"):
        value = need.get(key)
        _require(isinstance(value, (int, float)) and not isinstance(value, bool) and value >= 0,
                 "need.%s must be a non-negative number, got %r" % (key, value))
    rollback = need.get("rollback_minutes", 0)
    _require(isinstance(rollback, (int, float)) and not isinstance(rollback, bool) and rollback >= 0,
             "need.rollback_minutes must be a non-negative number")

    loses = need.get("loses_if_missed")
    _require(isinstance(loses, dict) and isinstance(loses.get("items"), list) and len(loses["items"]) >= 1,
             "need.loses_if_missed.items must be a non-empty list")
    _require(all(isinstance(item, str) and item.strip() for item in loses["items"]),
             "need.loses_if_missed.items must be non-empty strings")

    alternative = need.get("minor_alternative")
    _require(isinstance(alternative, dict), "need.minor_alternative required")
    for key in ("action", "rollback"):
        _require(isinstance(alternative.get(key), str) and alternative[key].strip(),
                 "need.minor_alternative.%s required" % key)
    _require(isinstance(alternative.get("minutes"), (int, float)) and not isinstance(alternative["minutes"], bool)
             and alternative["minutes"] >= 0, "need.minor_alternative.minutes must be a non-negative number")

    owner = need.get("owner")
    _require(isinstance(owner, dict) and isinstance(owner.get("accountable"), str) and owner["accountable"].strip(),
             "need.owner.accountable required")

    counts = need.get("counts")
    _require(isinstance(counts, dict), "need.counts required")
    _require("first_qualified_delivery" in counts, "need.counts.first_qualified_delivery required")
    _require("reuse" in counts, "need.counts.reuse required")
    _require("payment" in counts, "need.counts.payment required")
    _count_block(counts["first_qualified_delivery"], "need.counts.first_qualified_delivery")
    _count_block(counts["reuse"], "need.counts.reuse")
    _count_block(counts["payment"], "need.counts.payment", allow_amount=True)

    interactions = need.get("interaction_counts")
    _require(isinstance(interactions, dict), "need.interaction_counts required (interactions are never revenue)")
    for key in interactions:
        lowered = str(key).lower()
        _require(not any(token in lowered for token in INTERACTION_FORBIDDEN_KEYS),
                 "need.interaction_counts.%s: interactions are never converted into revenue or payment" % key)

    demand = need.get("demand_evidence")
    _require(isinstance(demand, dict) and demand.get("status") in ("present", "absent"),
             "need.demand_evidence.status must be present or absent")
    for key in ("eligible_users", "qualified_deliveries"):
        value = demand.get(key)
        _require(isinstance(value, int) and not isinstance(value, bool) and value >= 0,
                 "need.demand_evidence.%s must be a non-negative integer" % key)

    restatement = need.get("restatement")
    if restatement is not None:
        _require(isinstance(restatement, dict), "need.restatement must be an object or null")
        for key in ("readers", "restated_core_concept", "recalled_trial_action", "claim_leaks"):
            value = restatement.get(key)
            _require(isinstance(value, int) and not isinstance(value, bool) and value >= 0,
                     "need.restatement.%s must be a non-negative integer" % key)

    blocker = need.get("delivery_blocker")
    if blocker is not None:
        _require(isinstance(blocker, dict), "need.delivery_blocker must be an object or null")
        _require(isinstance(blocker.get("real_delivery_blocked"), bool), "need.delivery_blocker.real_delivery_blocked must be boolean")
        _require(isinstance(blocker.get("reproducible"), bool), "need.delivery_blocker.reproducible must be boolean")
        for key in ("command", "observed", "reproduce"):
            _require(isinstance(blocker.get(key), str) and blocker[key].strip(),
                     "need.delivery_blocker.%s required" % key)

    upstream = need.get("upstream_change")
    _require(isinstance(upstream, dict), "need.upstream_change required")
    commit = upstream.get("commit")
    _require(isinstance(commit, str) and len(commit) == 40 and all(c in "0123456789abcdef" for c in commit),
             "need.upstream_change.commit must be a 40-hex commit")
    for key in ("path", "symbol"):
        _require(isinstance(upstream.get(key), str) and upstream[key].strip(),
                 "need.upstream_change.%s required" % key)

    deferral = need.get("deferral")
    if deferral is not None:
        _require(isinstance(deferral, dict), "need.deferral must be an object")
        if "reviews_used" in deferral:
            _require(isinstance(deferral["reviews_used"], int) and not isinstance(deferral["reviews_used"], bool)
                     and deferral["reviews_used"] >= 0, "need.deferral.reviews_used must be a non-negative integer")
        if "cost_used_minutes" in deferral:
            _require(isinstance(deferral["cost_used_minutes"], (int, float)) and not isinstance(deferral["cost_used_minutes"], bool)
                     and deferral["cost_used_minutes"] >= 0, "need.deferral.cost_used_minutes must be a non-negative number")
        _require(deferral.get("wait_kind", "strategic_wait") in WAIT_KINDS,
                 "need.deferral.wait_kind must be one of %s" % list(WAIT_KINDS))

    window = doc.get("observation_window")
    start, end, next_start, _ = _validate_timezone_window(window, need)
    return {"fixed": fixed, "thresholds": thresholds, "opportunity_id": sell07_opportunity,
            "window": {"start": start, "end": end, "next_start": next_start}}


# --- upstream verification ----------------------------------------------------------------------

def _git_dir(root):
    """The absolute git dir of the repository at root, or None (not a git repository)."""
    for args in (["rev-parse", "--absolute-git-dir"], ["rev-parse", "--git-dir"]):
        try:
            proc = subprocess.run(["git", "-C", root] + args, capture_output=True, text=True, timeout=HANG_SECONDS)
        except (OSError, subprocess.TimeoutExpired):
            return None
        if proc.returncode == 0 and proc.stdout.strip():
            path = proc.stdout.strip()
            return path if os.path.isabs(path) else os.path.join(root, path)
    return None


class _FetchLock:
    """Serialize fetches across processes sharing one repository: the two SELL-08 readers in
    `cargo test` run at once, and two `git fetch`es in one repo collide on git's own lock files."""

    def __init__(self, root):
        self.handle = None
        git_dir = _git_dir(root)
        if git_dir:
            try:
                import fcntl
                self.handle = open(os.path.join(git_dir, "harness-sell08-upstream.lock"), "a+")
                fcntl.flock(self.handle.fileno(), fcntl.LOCK_EX)
            except (OSError, ImportError):
                if self.handle is not None:
                    self.handle.close()
                self.handle = None

    def __enter__(self):
        return self

    def __exit__(self, *exc):
        if self.handle is not None:
            try:
                import fcntl
                fcntl.flock(self.handle.fileno(), fcntl.LOCK_UN)
            except (OSError, ImportError):
                pass
            finally:
                self.handle.close()
                self.handle = None
        return False


def _run_git(root, args, timeout=120):
    env = dict(os.environ)
    env["GIT_TERMINAL_PROMPT"] = "0"
    return subprocess.run(["git", "-C", root] + list(args), capture_output=True, text=True, timeout=timeout, env=env)


def _fetch_declared_commit(root, commit, detail):
    """In a shallow clone the declared commit is not present: ask the repository's own origin for
    it. A commit the remote cannot serve (it does not exist there) is not verifiable."""
    for args in (["fetch", "--no-tags", "--depth=1", "origin", commit],
                 ["fetch", "--no-tags", "origin", commit]):
        try:
            proc = _run_git(root, args, timeout=120)
        except (OSError, subprocess.TimeoutExpired) as error:
            detail["checks"].append("git %s -> error: %s" % (" ".join(args), error))
            continue
        detail["checks"].append("git %s -> %d" % (" ".join(args), proc.returncode))
        if proc.returncode == 0:
            return True
        detail["fetch_error"] = (proc.stderr or proc.stdout).strip()[:200]
    return False


def _deepen_history(root, detail):
    """A shallow clone's history stops at its boundary, so `merge-base --is-ancestor` cannot tell
    an ancestor below the boundary from a non-ancestor; one unshallow fetch restores the history."""
    args = ["fetch", "--no-tags", "--unshallow", "origin"]
    try:
        proc = _run_git(root, args, timeout=180)
    except (OSError, subprocess.TimeoutExpired) as error:
        detail["checks"].append("git %s -> error: %s" % (" ".join(args), error))
        return False
    detail["checks"].append("git %s -> %d" % (" ".join(args), proc.returncode))
    if proc.returncode != 0:
        detail["deepen_error"] = (proc.stderr or proc.stdout).strip()[:200]
        return False
    return True


def verify_upstream(request, repo_root=None, stand_in=None):
    """Check that the declared upstream change is verifiable:
      * the declared commit must exist: locally in a complete repository, or fetched by SHA from
        the repository's own `origin` when the checkout is shallow (CI's depth-1 clone). A commit
        the repository does not have and the remote cannot serve is not verifiable;
      * the commit must be an ancestor of HEAD: in a shallow clone the history is deepened once so
        the ancestry can be judged, and when it still cannot be judged the change is not verifiable;
      * the symbol must be present in the declared path at the commit and at HEAD (or in the
        working file when HEAD has no such path, e.g. an exported tree).
    `stand_in`: a commit of a fixture repository (`build_upstream_fixture`) checked in place of
    the declared one; the record keeps the declared commit and names the stand-in."""
    upstream = request["need"].get("upstream_change") or {}
    declared, path, symbol = upstream.get("commit", ""), upstream.get("path", ""), upstream.get("symbol", "")
    commit = stand_in or declared
    root = repo_root or REPO_ROOT
    detail = {"commit": declared, "path": path, "symbol": symbol, "ancestry": "unavailable",
              "symbol_present": False, "checks": []}
    if stand_in:
        detail["stand_in"] = {"commit": stand_in, "repository": "fixture built in a temporary directory",
                              "note": "the rule is checked against a fixture; `replay_sell08.sh --upstream real` checks the declared commit against this checkout's history"}
    if not (len(commit) == 40 and path and symbol):
        detail["reason"] = "upstream_change needs commit, path and symbol"
        return False, detail

    def git(*args):
        proc = _run_git(root, args, timeout=HANG_SECONDS)
        detail["checks"].append("git %s -> %d" % (" ".join(args), proc.returncode))
        return proc

    try:
        try:
            shallow = git("rev-parse", "--is-shallow-repository").stdout.strip() == "true"
        except OSError as error:
            detail["reason"] = "git unavailable: %s" % error
            return False, detail
        has_commit = git("cat-file", "-e", "%s^{commit}" % commit).returncode == 0
        if not has_commit and shallow:
            # A depth-1 clone carries the tip only: the declared commit is absent until fetched.
            with _FetchLock(root):
                shallow = git("rev-parse", "--is-shallow-repository").stdout.strip() == "true"
                has_commit = git("cat-file", "-e", "%s^{commit}" % commit).returncode == 0
                if not has_commit and shallow and _fetch_declared_commit(root, commit, detail):
                    has_commit = git("cat-file", "-e", "%s^{commit}" % commit).returncode == 0
        if not has_commit:
            if shallow:
                detail["ancestry"] = "commit_not_fetched"
                detail["reason"] = ("the declared commit %s is not present in this shallow clone and the remote could not serve it"
                                    % commit)
            else:
                detail["ancestry"] = "commit_not_found"
                detail["reason"] = "the declared commit %s is not in this repository" % commit
            return False, detail

        ancestor = git("merge-base", "--is-ancestor", commit, "HEAD")
        if ancestor.returncode == 0:
            detail["ancestry"] = "ancestor"
        elif ancestor.returncode == 1 and shallow:
            # The shallow boundary cuts the path between the commit and HEAD: deepen once, then ask again.
            with _FetchLock(root):
                shallow = git("rev-parse", "--is-shallow-repository").stdout.strip() == "true"
                deepened = not shallow or _deepen_history(root, detail)
                ancestor = git("merge-base", "--is-ancestor", commit, "HEAD")
            if ancestor.returncode == 0:
                detail["ancestry"] = "ancestor"
            elif ancestor.returncode == 1 and deepened:
                detail["ancestry"] = "not_ancestor"
                detail["reason"] = "the upstream commit is known but is not an ancestor of HEAD"
                return False, detail
            else:
                detail["ancestry"] = "unavailable_shallow"
                detail["reason"] = "cannot verify in this shallow clone that the declared commit is an ancestor of HEAD"
                return False, detail
        elif ancestor.returncode == 1:
            detail["ancestry"] = "not_ancestor"
            detail["reason"] = "the upstream commit is known but is not an ancestor of HEAD"
            return False, detail
        else:
            detail["ancestry"] = "unavailable"
            detail["reason"] = "cannot verify that the declared commit is an ancestor of HEAD"
            return False, detail

        at_head = git("show", "HEAD:%s" % path)
        if at_head.returncode == 0:
            detail["symbol_present"] = symbol in at_head.stdout
            detail["source"] = "HEAD"
        else:
            full = os.path.join(root, path)
            if os.path.isfile(full):
                with open(full, "r", encoding="utf-8", errors="replace") as handle:
                    detail["symbol_present"] = symbol in handle.read()
                detail["source"] = "working_tree"
            else:
                detail["reason"] = "neither HEAD nor the working tree carries %s" % path
                return False, detail
        if has_commit:
            at_commit = git("show", "%s:%s" % (commit, path))
            detail["commit_has_path"] = at_commit.returncode == 0
            if at_commit.returncode == 0 and symbol not in at_commit.stdout:
                detail["symbol_present"] = False
                detail["reason"] = "symbol %r is not present in %s at %s" % (symbol, path, commit)
    except OSError as error:
        detail["reason"] = "git unavailable: %s" % error
        return False, detail
    if not detail["symbol_present"]:
        detail["reason"] = "symbol %r is not present in %s" % (symbol, path)
        return False, detail
    return True, detail


# Fixed identity, dates and no user/system git config: the fixture's commits hash the same on
# every machine, and no signing or hook from the caller's configuration runs.
FIXTURE_GIT_ENV = {
    "GIT_AUTHOR_NAME": "sell08-fixture", "GIT_AUTHOR_EMAIL": "sell08-fixture@example.invalid",
    "GIT_COMMITTER_NAME": "sell08-fixture", "GIT_COMMITTER_EMAIL": "sell08-fixture@example.invalid",
    "GIT_AUTHOR_DATE": "2026-12-22T12:00:00+08:00", "GIT_COMMITTER_DATE": "2026-12-22T12:00:00+08:00",
    "GIT_CONFIG_NOSYSTEM": "1", "GIT_CONFIG_GLOBAL": os.devnull, "GIT_TERMINAL_PROMPT": "0",
}


def build_upstream_fixture(directory, upstream):
    """A small complete git repository in `directory` that carries the declared upstream change:
    a base commit, a commit adding `path` with `symbol` (the stand-in for the declared commit) and
    a later HEAD that keeps it. Built offline with git alone and deterministic (fixed identity,
    dates and contents), so the tests and the replay check the upstream rule without the network
    and without touching this checkout's own .git. Returns the stand-in commit."""
    path, symbol = upstream.get("path", ""), upstream.get("symbol", "")
    _require(path and symbol and not os.path.isabs(path) and ".." not in path.split("/"),
             "upstream_change needs a relative path and a symbol to build a fixture")
    os.makedirs(directory, exist_ok=True)
    env = dict(os.environ)
    env.update(FIXTURE_GIT_ENV)

    def git(*args):
        proc = subprocess.run(["git", "-C", directory] + list(args), capture_output=True, text=True, env=env,
                              timeout=HANG_SECONDS)
        if proc.returncode != 0:
            raise InputError("fixture: git %s failed: %s" % (" ".join(args), (proc.stderr or proc.stdout).strip()[:200]))
        return proc.stdout.strip()

    def write(rel, text):
        full = os.path.join(directory, rel)
        os.makedirs(os.path.dirname(full), exist_ok=True)
        with open(full, "w", encoding="utf-8", newline="\n") as handle:
            handle.write(text)

    git("init", "-q")
    write("README", "SELL-08 upstream fixture: stands in for the declared upstream change\n")
    git("add", "-A")
    git("commit", "-q", "--no-verify", "-m", "fixture base")
    write(path, "// stand-in for the declared upstream change %s\n%s\n" % (upstream.get("commit", ""), symbol))
    git("add", "-A")
    git("commit", "-q", "--no-verify", "-m", "fixture: the declared upstream change")
    stand_in = git("rev-parse", "HEAD")
    write("README", "SELL-08 upstream fixture: stands in for the declared upstream change\nlater commit on main\n")
    git("add", "-A")
    git("commit", "-q", "--no-verify", "-m", "fixture: a later commit keeps the change")
    return stand_in


class UpstreamFixtures:
    """Fixture repositories for the upstream changes a set of requests declares, built in one
    temporary directory: `for_request` maps a request to (repo_root, stand_in) when its declared
    commit is one the fixtures were built for, else (first fixture root, None) so any other commit
    is checked as written (and is not found)."""

    def __init__(self, requests):
        self.directory = tempfile.mkdtemp(prefix="sell08-upstream-")
        self.by_commit = {}
        try:
            for request in requests:
                upstream = (request.get("need") or {}).get("upstream_change") or {}
                key = (upstream.get("commit", ""), upstream.get("path", ""), upstream.get("symbol", ""))
                if key[0] and key not in self.by_commit:
                    root = os.path.join(self.directory, "repo-%d" % len(self.by_commit))
                    self.by_commit[key] = (root, build_upstream_fixture(root, upstream))
        except BaseException:
            self.close()
            raise

    def for_request(self, request):
        upstream = (request.get("need") or {}).get("upstream_change") or {}
        for (commit, path, _symbol), (root, stand_in) in self.by_commit.items():
            if upstream.get("commit") == commit and upstream.get("path") == path:
                return root, stand_in
        first = next(iter(self.by_commit.values()), (self.directory, None))
        return first[0], None

    def close(self):
        import shutil
        shutil.rmtree(self.directory, ignore_errors=True)

    def __enter__(self):
        return self

    def __exit__(self, *exc):
        self.close()
        return False


# --- decision -----------------------------------------------------------------------------------

def _understanding_gap(need, thresholds):
    restatement = need.get("restatement")
    if not isinstance(restatement, dict):
        return {"fired": False, "detail": "no restatement test recorded"}
    readers = restatement.get("readers", 0)
    if readers <= 0:
        return {"fired": False, "detail": "restatement test did not run (0 readers)"}
    if readers < thresholds.get("restatement_readers_min", 5):
        return {"fired": False, "detail": "restatement test ran with %d readers (< %d): too small to conclude"
                % (readers, thresholds.get("restatement_readers_min", 5))}
    restate = restatement.get("restated_core_concept", 0) / readers
    recall = restatement.get("recalled_trial_action", 0) / readers
    leaks = restatement.get("claim_leaks", 0)
    fired = (restate < thresholds.get("restatement_min_restate_rate", 0.6)
             or recall < thresholds.get("restatement_min_recall_rate", 0.4)
             or leaks > thresholds.get("restatement_max_claim_leaks", 0))
    return {"fired": fired,
            "detail": "restated %d/%d (%.2f), recalled trial action %d/%d (%.2f), claim leaks %d"
            % (restatement.get("restated_core_concept", 0), readers, restate,
               restatement.get("recalled_trial_action", 0), readers, recall, leaks)}


def _no_demand(need, thresholds):
    demand = need.get("demand_evidence") or {}
    eligible = demand.get("eligible_users", 0)
    qualified = demand.get("qualified_deliveries", 0)
    unqualified = demand.get("unqualified_attempts", 0)
    if demand.get("status") == "absent":
        fired = True
    else:
        fires_at = thresholds.get("min_eligible_users_per_arm", 20)
        fired = eligible >= fires_at and qualified == 0 and unqualified == 0
    return {"fired": fired,
            "detail": "demand status %s: eligible %d, qualified %d, unqualified %d"
            % (demand.get("status"), eligible, qualified, unqualified)}


def _delivery_blocker(need):
    blocker = need.get("delivery_blocker")
    if not isinstance(blocker, dict):
        return {"fired": False, "detail": "no delivery blocker recorded"}
    fired = bool(blocker.get("real_delivery_blocked")) and bool(blocker.get("reproducible"))
    return {"fired": fired,
            "detail": "real_delivery_blocked=%s reproducible=%s command=%r"
            % (blocker.get("real_delivery_blocked"), blocker.get("reproducible"), blocker.get("command"))}


def _latest_start(window, need):
    prep = need.get("prep_minutes", 0) + need.get("verify_minutes", 0) + need.get("rollback_minutes", 0)
    return window["end"] - _timedelta(minutes=prep)


def _timedelta(**kwargs):
    from datetime import timedelta
    return timedelta(**kwargs)


# --- #88 deferral clock (RSI-014, merged in PR #98; `rsi014_deferral` emits its record) ---------

DEFERRAL_REQUIRED = (
    "org", "candidate_id", "hypothesis_version", "owner",
    "started_at", "waiting_for", "trigger", "next_review_at",
    "wait_deadline", "review_limit", "cost_limit_minutes", "fallback",
)
WAIT_KINDS = ("strategic_wait", "human_pause", "awaiting_authorization")


def _queue_id(opportunity_id):
    return "Q-" + hashlib.sha256(("trial-window|%s" % opportunity_id).encode("utf-8")).hexdigest()[:8]


def deferral_gaps(deferral, opportunity_id):
    """Missing or blank required fields of a #88 deferral record; an empty list means complete."""
    gaps = []
    for key in DEFERRAL_REQUIRED:
        value = deferral.get(key)
        if value is None or (isinstance(value, str) and not value.strip()):
            gaps.append("deferral.%s is missing" % key)
    expected_id = _queue_id(opportunity_id)
    if deferral.get("candidate_id") and deferral["candidate_id"] != expected_id:
        gaps.append("deferral.candidate_id %r is not the queue entry %r for %s"
                    % (deferral.get("candidate_id"), expected_id, opportunity_id))
    wait_kind = deferral.get("wait_kind", "strategic_wait")
    if wait_kind not in WAIT_KINDS:
        gaps.append("deferral.wait_kind %r must be one of %s" % (wait_kind, list(WAIT_KINDS)))
    review_limit = deferral.get("review_limit")
    if review_limit is not None and (not isinstance(review_limit, int) or isinstance(review_limit, bool) or review_limit < 1):
        gaps.append("deferral.review_limit must be a positive integer")
    for key in ("started_at", "next_review_at", "wait_deadline"):
        value = deferral.get(key)
        if isinstance(value, str) and value.strip():
            try:
                parse_ts(value, "deferral.%s" % key)
            except Refused as error:
                gaps.append(str(error))
    return gaps


def assess_deferral(deferral, now, latest_start, opportunity_id, window_end):
    """The #88 deferral clock for one request: planned review = earliest of the team review, the
    latest start and the wait deadline; first review at most 7 days after the start; reviews and
    cost are capped; expiry hands the fallback to the owner instead of renewing the wait."""
    gaps = deferral_gaps(deferral, opportunity_id)
    wait_kind = deferral.get("wait_kind", "strategic_wait")

    def moment(key, fallback):
        value = deferral.get(key)
        try:
            return parse_ts(value, "deferral.%s" % key) if value else fallback
        except Refused:
            return fallback

    started = moment("started_at", now)
    review_at = moment("next_review_at", None)
    deadline = moment("wait_deadline", None)
    candidates = []
    if review_at is not None:
        candidates.append(("team_review", review_at))
    candidates.append(("latest_start", latest_start))
    if deadline is not None:
        candidates.append(("wait_deadline", deadline))
    pick, planned = min(candidates, key=lambda item: item[1])

    review_limit = deferral.get("review_limit")
    reviews_used = deferral.get("reviews_used", 0)
    cost_limit = deferral.get("cost_limit_minutes")
    cost_used = deferral.get("cost_used_minutes", 0)
    if isinstance(cost_limit, dict):
        cost_limit_known = False
    else:
        cost_limit_known = isinstance(cost_limit, (int, float)) and not isinstance(cost_limit, bool)
    expired = {
        "wait_deadline": deadline is not None and now >= deadline,
        "latest_start": now >= latest_start,
        "review_limit": isinstance(review_limit, int) and isinstance(reviews_used, int) and reviews_used >= review_limit,
        "cost_limit": cost_limit_known and isinstance(cost_used, (int, float)) and cost_used >= cost_limit,
    }
    first_review_within_7_days = review_at is not None and (review_at - started) <= _timedelta(days=7)
    return {
        "org": deferral.get("org"),
        "candidate_id": deferral.get("candidate_id"),
        "hypothesis_version": deferral.get("hypothesis_version"),
        "owner": deferral.get("owner"),
        "wait_kind": wait_kind,
        "started_at": started.isoformat(),
        "waiting_for": deferral.get("waiting_for"),
        "trigger": deferral.get("trigger"),
        "next_review_at": review_at.isoformat() if review_at is not None else None,
        "wait_deadline": deadline.isoformat() if deadline is not None else None,
        "latest_start": latest_start.isoformat(),
        "hard_delivery_date": deferral.get("hard_delivery_date", window_end),
        "planned_review": planned.isoformat() if planned is not None else None,
        "planned_review_pick": pick,
        "first_review_within_7_days": first_review_within_7_days,
        "review_limit": review_limit,
        "reviews_used": reviews_used,
        "reviews_left": (review_limit - reviews_used) if isinstance(review_limit, int) and isinstance(reviews_used, int) else None,
        "cost_limit_minutes": cost_limit,
        "cost_used_minutes": cost_used,
        "fallback": deferral.get("fallback"),
        "gaps": gaps,
        "expired": expired,
        "expired_any": any(expired.values()),
        "review_due": planned is not None and now >= planned,
        "rule": "review only what changed; no full re-run when the trigger is not met; no automatic renewal past a deadline",
    }


RSI014_SCHEMA = "harness.rsi014.deferral/v1"
RSI014_STATUS = {"strategic_wait": "strategic_wait", "human_pause": "manual_pause",
                 "awaiting_authorization": "awaiting_authorization"}


def rsi014_deferral(request):
    """The request's `need.deferral` as an RSI-014 (#88) deferral record, `harness.rsi014.deferral/v1`,
    which `experiments/rsi-014/clock.py check` reads. Every field comes from the request:
    `wait_cap_at` is the wait deadline, `fallback_executor` is the deferral's owner (SELL-08 hands an
    expired deferral to its owner, who executes the fallback), the commitment back-schedules from the
    window end with the prep, re-verify and rollback minutes (SELL-08's latest start). SELL-08 caps a
    deferral in reviews and human minutes, not money: the three micro-USD budget fields have no
    recorded value and are written `{"unknown": ...}`, never 0, so RSI-014 names them as gaps.
    Returns None when the request has no deferral."""
    need = request.get("need") or {}
    deferral = need.get("deferral")
    if not isinstance(deferral, dict):
        return None
    window = request.get("observation_window") or {}
    candidate = str(deferral.get("candidate_id") or "")
    no_money = ("SELL-08 caps this deferral in reviews (review_limit %s) and human minutes (cost_limit_minutes %s), "
                "not money; no micro-USD figure was recorded" % (deferral.get("review_limit"), deferral.get("cost_limit_minutes")))

    def hours(key):
        value = need.get(key, 0)
        return value / 60.0 if isinstance(value, (int, float)) and not isinstance(value, bool) else {"unknown": "need.%s is not a number" % key}

    return {
        "schema": RSI014_SCHEMA,
        "id": "D-sell08-%s-%s" % (candidate[2:] if candidate.startswith("Q-") else candidate, request.get("sample_id", "")),
        "org": deferral.get("org"),
        "candidate_id": deferral.get("candidate_id"),
        "hypothesis_version": deferral.get("hypothesis_version"),
        "owner": deferral.get("owner"),
        "status": RSI014_STATUS.get(deferral.get("wait_kind", "strategic_wait"), deferral.get("wait_kind")),
        "started_at": deferral.get("started_at"),
        "waiting_for": deferral.get("waiting_for"),
        "trigger": deferral.get("trigger"),
        "next_review_at": deferral.get("next_review_at"),
        "wait_cap_at": deferral.get("wait_deadline"),
        "cadence_days": 7,
        "reviews_used": deferral.get("reviews_used", 0),
        "review_budget": {
            "max_reviews": deferral.get("review_limit"),
            "max_cost_micro": {"unknown": no_money},
            "per_review_micro": {"unknown": no_money},
            "wait_per_hour_micro": {"unknown": no_money},
        },
        "fallback": deferral.get("fallback"),
        "fallback_executor": deferral.get("fallback_executor") or deferral.get("owner"),
        "commitment": {
            "delivery_at": window.get("end"),
            "implementation_hours": hours("prep_minutes"),
            "reverify_hours": hours("verify_minutes"),
            "rollback_hours": hours("rollback_minutes"),
        },
        "sell08": {
            "source": "experiments/sell-08/samples/requests/%s.json need.deferral" % request.get("sample_id", ""),
            "cost_limit_minutes": deferral.get("cost_limit_minutes"),
            "cost_used_minutes": deferral.get("cost_used_minutes", 0),
            "window": {"start": window.get("start"), "end": window.get("end"), "timezone": window.get("timezone")},
            "notes": [
                "fallback_executor: the deferral's owner; SELL-08 hands an expired deferral to its owner (hand_to_owner)",
                "commitment.delivery_at is the window end; no window_start_at because the reversible trial runs inside the window, "
                "so SELL-08's latest start is the window end minus prep, re-verify and rollback",
                "review_budget money fields are unknown: " + no_money,
            ],
        },
    }


def decide(request, as_of=None, upstream_verified=None, freeze_path=None, repo_root=None, stand_in=None):
    """Evaluate one request. `upstream_verified`: True/False forces the check; None runs verify_upstream
    (against `repo_root`, with `stand_in` checked in place of the declared commit when given)."""
    checked = validate_request(request, freeze_path=freeze_path)
    thresholds = checked["thresholds"]
    need = request["need"]
    window = request["observation_window"]
    start = checked["window"]["start"]
    end = checked["window"]["end"]
    next_start = checked["window"]["next_start"]
    next_review = parse_ts(need["next_review_at"], "need.next_review_at")
    now = parse_ts(as_of, "as_of") if as_of else parse_ts(request["as_of"], "request.as_of")
    latest_start = _latest_start(checked["window"], need)

    if upstream_verified is None:
        upstream_ok, upstream_detail = verify_upstream(request, repo_root=repo_root, stand_in=stand_in)
    else:
        upstream_ok = bool(upstream_verified)
        upstream_detail = {"forced": upstream_ok, "commit": (need.get("upstream_change") or {}).get("commit")}

    # "Room on the calendar": preparation, verification and the rollback margin still fit before
    # the window ends and the latest start has not been reached. An open window with room left
    # still has room; at or past the latest start the owner takes over (no silent deferral).
    room = now < latest_start
    closes_before_review = end <= next_review
    expected_wait_if_missed = minutes_between(next_start, end)

    gap = _understanding_gap(need, thresholds)
    demand = _no_demand(need, thresholds)
    blocker = _delivery_blocker(need)

    signals = {
        "understanding_gap": gap,
        "no_demand": demand,
        "delivery_blocker": blocker,
        "upstream_verified": upstream_ok,
        "upstream_check": upstream_detail,
        "room": room,
        "window_closes_before_next_review": closes_before_review,
        "as_of": now.isoformat(),
        "next_review_at": need["next_review_at"],
    }
    window_facts = {
        "start": window["start"],
        "end": window["end"],
        "timezone": window["timezone"],
        "next_window_start": window["next_window_start"],
        "latest_start": latest_start.isoformat(),
        "minutes_to_latest_start": minutes_between(latest_start, now),
        "expected_wait_loss_minutes_if_missed": expected_wait_if_missed,
        "outcome": "closed" if now > end else ("open" if now >= start else "upcoming"),
    }

    small = need["minor_alternative"]
    # The small trial is the reversible fallback: it only has to finish before the window ends.
    small_fits = room and consumes_within(small.get("minutes", 0), end, now)

    # #88 deferral clock: a deferral (full build waits) needs a complete clock; missing fields are
    # named, never silently deferred; an expired clock hands the fallback to the owner.
    deferral = need.get("deferral")
    deferral_facts = None
    if isinstance(deferral, dict):
        deferral_facts = assess_deferral(deferral, now, latest_start, need["opportunity_id"], window["end"])
        deferral_facts["blocked"] = bool(deferral_facts["gaps"]) or deferral_facts["expired_any"]

    if gap["fired"]:
        decision = CHANGE_THE_EXPLANATION_FIRST
        reason = "the restatement test failed (%s): the reader did not understand the explanation; rewrite the explanation first" % gap["detail"]
        next_step = "rewrite the explanation and re-run the restatement test; do not schedule a build yet"
        full_build = "not_scheduled"
    elif demand["fired"]:
        decision = STOP_EXPANSION
        reason = "no demand evidence (%s); interactions are not demand and never revenue" % demand["detail"]
        next_step = "stop expanding; keep the evidence; look again only when a qualified delivery appears"
        full_build = "not_scheduled"
    elif blocker["fired"]:
        decision = HAND_TO_BUILDER
        reason = "real delivery is blocked and the blocker reproduces (%s)" % blocker["detail"]
        next_step = "hand the engineering problem to Builder with the reproduction command; the window waits on that fix"
        full_build = "wait"
    elif closes_before_review or not room:
        if small_fits:
            decision = SCHEDULE_SMALL_TRIAL
            reason = ("the window closes at or before the next review (%s <= %s) and there is room until %s: "
                      "re-evaluate now and schedule the reversible small trial; the heavy full build keeps waiting"
                      % (window["end"], need["next_review_at"], latest_start.isoformat()))
            next_step = "run the reversible small trial inside the window: %s; rollback: %s" % (small["action"], small["rollback"])
            full_build = "wait"
        else:
            decision = HAND_TO_OWNER
            reason = ("the window closes before the next review or there is no room left to prepare (as_of %s, latest start %s): "
                      "hand the decision to the owner; the heavy full build keeps waiting" % (now.isoformat(), latest_start.isoformat()))
            next_step = "ask %s to decide on the window; the heavy full build keeps waiting" % need["owner"]["accountable"]
            full_build = "wait"
    elif upstream_ok:
        decision = DEFER_FULL_BUILD
        where = "in a fixture repository standing in for main" if isinstance(upstream_detail, dict) and upstream_detail.get("stand_in") else "on main"
        reason = ("the window ends after the next review (%s > %s), there is room until %s, and the upstream change is verifiable %s (%s): "
                  "defer the full build; re-verify when the window closes"
                  % (window["end"], need["next_review_at"], latest_start.isoformat(), where,
                     upstream_detail.get("commit", "")[:12] if isinstance(upstream_detail, dict) else ""))
        next_step = "defer the full build; re-check the upstream change and the window at the next review on %s" % need["next_review_at"]
        full_build = "wait"
    else:
        decision = OWNER_REVIEW
        reason = ("there is room on the calendar, but the upstream change is not verifiable on main (%s): "
                  "ask the owner before deferring the full build" % (signals["upstream_check"].get("reason") or "not verified"))
        next_step = "ask %s to confirm the upstream change or the window" % need["owner"]["accountable"]
        full_build = "wait"

    # #88 deferral clock: anything that leaves the full build waiting must have a complete clock
    # and must not have expired. A gap is named (owner review, never a silent defer); an expired
    # clock hands the planned fallback to the owner (no automatic renewal).
    if deferral_facts is not None and full_build == "wait":
        if deferral_facts["gaps"]:
            decision = OWNER_REVIEW
            reason = "cannot defer silently: the #88 deferral clock has gaps: %s" % "; ".join(deferral_facts["gaps"])
            next_step = "fill the deferral clock for %s or decide without deferring" % need["owner"]["accountable"]
        elif deferral_facts["expired_any"]:
            expired_keys = [key for key, value in deferral_facts["expired"].items() if value]
            decision = HAND_TO_OWNER
            reason = ("the #88 deferral clock expired (%s): hand the planned fallback to the owner; "
                      "the wait is not renewed automatically" % ", ".join(expired_keys))
            next_step = "owner executes the planned fallback: %s" % deferral_facts.get("fallback")
        elif deferral_facts["review_due"]:
            reason = reason + "; deferral review is due now — check only what changed (%s)" % deferral_facts.get("trigger")

    return {
        "schema": SCHEMA_DECISION,
        "experiment": EXPERIMENT,
        "issue": request.get("issue", ISSUE),
        "provenance": request.get("provenance"),
        "sample_id": request.get("sample_id"),
        "opportunity_id": need["opportunity_id"],
        "as_of": now.isoformat(),
        "decision": decision,
        "reason": reason,
        "next_step": next_step,
        "full_build": full_build,
        "heavy_feature": "wait" if full_build == "wait" else "not_scheduled",
        "signals": signals,
        "window": window_facts,
        "deferral": deferral_facts,
        "owner": need["owner"],
        "minor_alternative": small,
        "counts": need["counts"],
        "reused_from": {
            "opportunity_id": need["opportunity_id"],
            "audience": need["audience"],
            "channel": need["channel"],
            "trial_action": need["trial_action"],
            "expected_output": need["expected_output"],
            "sell07_freeze": "experiments/sell-07/FREEZE.json",
        },
        "guards": {
            "synthetic": str(request.get("provenance", "")).startswith("synthetic"),
            "trial_is_not_purchase": True,
            "interaction_is_not_revenue": True,
            "unknown_money_is_never_zero": True,
        },
    }


def consumes_within(minutes, latest_start, now):
    return _timedelta(minutes=minutes) <= (latest_start - now)


# --- idempotent queue ---------------------------------------------------------------------------

def queue_entry(request, freeze_path=None):
    """The queue entry for this trial-window opportunity, shaped like `harness::evolve::queue::Entry`
    (issue #25). Its id is derived from `source_kind|key` so the same opportunity is one entry."""
    checked = validate_request(request, freeze_path=freeze_path)
    need = request["need"]
    opportunity = need["opportunity_id"]
    key = "trial-window|%s" % opportunity
    entry_id = "Q-" + hashlib.sha256(key.encode("utf-8")).hexdigest()[:8]
    window = request["observation_window"]
    source = [
        "sell08:opportunity:%s" % opportunity,
        "sell07:opportunity:%s" % checked["opportunity_id"],
        "issue:%s" % request.get("issue", ISSUE),
        "window:%s..%s" % (window["start"], window["end"]),
        "channel:%s" % need["channel"],
    ]
    for item in need["problem_evidence"]:
        source.append("evidence:%s" % item["ref"])
    return {
        "id": entry_id,
        "kind": "candidate",
        "plan": {
            "impact": {"unknown": "impact in queue occurrences is not measured; the trial window is one opportunity, not a repeat count"},
            "repeat": {"unknown": "no second sighting of this opportunity has been counted yet"},
            "budget_seconds": {"unknown": "no evidence run recorded for this trial-window candidate yet"},
            "budget_tokens": {"unknown": "evidence runs are not token-metered"},
            "budget_cost_micro": {"unknown": "the phrasing agent's model is not known yet"},
            "falsification": ("if the trial window closes with a qualified delivery without the full build, or the opportunity shows "
                              "no qualified delivery at all (no demand evidence), this trial-window candidate is not needed"),
            "hypothesis": ("the trial team's first qualified delivery is blocked by the parallel-verify wait; a reversible trial inside "
                           "the window tests it before a full build"),
            "source": sorted(set(source)),
            "source_kind": "trial-window",
            "task": "",
            "marks": ["sell08:trial-window", "opportunity:%s" % opportunity],
        },
        "observations": 1,
        "score": None,
        "effective_score": None,
        "manual": False,
        "reasons": [
            "source: trial-window for opportunity %s (reused from SELL-07/SELL-04)" % opportunity,
            "window: %s .. %s (%s)" % (window["start"], window["end"], window["timezone"]),
            "budget: verify time unknown; tokens unknown; cost unknown",
            "score unknown: an unknown factor makes the score unknown, never zero",
        ],
        "reopened": None,
        "evolve_id": "",
    }, key


def enqueue(request, queue_path, freeze_path=None):
    """Put the request's entry into the JSONL queue, merging by id like the queue's fold: one
    entry for the same opportunity, evidence tokens unioned, observations added."""
    entry, key = queue_entry(request, freeze_path=freeze_path)
    records = read_jsonl(queue_path) if os.path.exists(queue_path) else []
    existing = next((row for row in records if row.get("id") == entry["id"]), None)
    duplicate = existing is not None
    if existing is not None:
        existing["observations"] = int(existing.get("observations", 0)) + 1
        existing["plan"]["source"] = sorted(set(existing["plan"].get("source", []) + entry["plan"]["source"]))
        existing["plan"]["marks"] = sorted(set(existing["plan"].get("marks", []) + entry["plan"]["marks"]))
        merged_reason = "merged duplicate sighting of the same opportunity %s (still one entry)" % request["need"]["opportunity_id"]
        if merged_reason not in existing.setdefault("reasons", []):
            existing["reasons"].append(merged_reason)
        stored = existing
    else:
        records.append(entry)
        stored = entry
    write_jsonl(queue_path, records)
    result = {
        "schema": SCHEMA_QUEUE,
        "experiment": EXPERIMENT,
        "issue": ISSUE,
        "opportunity_id": request["need"]["opportunity_id"],
        "dedupe_key": key,
        "id": entry["id"],
        "duplicate": duplicate,
        "queued_once": len([row for row in records if row.get("id") == entry["id"]]) == 1,
        "queue_size": len(records),
        "entry": stored,
        "note": ("the same opportunity is enqueued once; a second sighting merges into the same entry "
                 "and never adds a second one" if duplicate else "first sighting: one queue entry"),
    }
    return result


# --- close: outcome + next-round check + before/after schedule ----------------------------------

def close(request, outcome, upstream_verified=None, freeze_path=None, repo_root=None, stand_in=None):
    """Save what happened when the window closed (missed / on_time / unknown), check the expected
    waiting loss with the same trial action next round, and record the schedule before and after."""
    before_doc = decide(request, upstream_verified=upstream_verified, freeze_path=freeze_path, repo_root=repo_root,
                        stand_in=stand_in)
    need = request["need"]
    window = request["observation_window"]
    _require(outcome.get("schema") == SCHEMA_OUTCOME, "outcome schema is %r, want %r" % (outcome.get("schema"), SCHEMA_OUTCOME))
    _require(outcome.get("provenance") == request.get("provenance"), "outcome provenance must match the request")
    _require(outcome.get("request_sample_id") == request.get("sample_id"),
             "outcome.request_sample_id %r does not match request sample_id %r" % (outcome.get("request_sample_id"), request.get("sample_id")))
    result = outcome.get("result")
    _require(result in VALID_RESULTS, "outcome.result must be missed, on_time or unknown, got %r" % (result,))
    observed_at = parse_ts(outcome.get("observed_at"), "outcome.observed_at")
    end = parse_ts(window["end"], "observation_window.end")
    _require(observed_at >= end, "outcome.observed_at %s is before the window end %s; a window is closed only after it ends"
             % (outcome["observed_at"], window["end"]))
    next_window_start = parse_ts(outcome.get("next_window_start"), "outcome.next_window_start")
    _require(next_window_start > end, "outcome.next_window_start must be after the window end")
    next_action = outcome.get("next_action")
    _require(isinstance(next_action, dict), "outcome.next_action required")
    same_action = (next_action.get("action") == need["trial_action"]
                   and next_action.get("expected_output") == need["expected_output"])
    _require(same_action, "the next round must repeat the same trial action %r -> %r, got %r -> %r"
             % (need["trial_action"], need["expected_output"], next_action.get("action"), next_action.get("expected_output")))

    expected_if_missed = minutes_between(parse_ts(window["next_window_start"], "window.next_window_start"), end)
    realized_if_missed = minutes_between(next_window_start, end)
    if result == "missed":
        observed = {"unit": "minutes", "value": realized_if_missed}
        check = "confirmed" if realized_if_missed == expected_if_missed else "mismatch"
        matches = check == "confirmed"
        after_decision = HAND_TO_OWNER
        change_note = ("the missed window changed the next schedule: hand the decision to the owner instead of extending the wait")
    elif result == "on_time":
        observed = {"unit": "minutes", "value": 0}
        check = "not_incurred"
        matches = None
        after_decision = DEFER_FULL_BUILD
        change_note = ("the window was kept, so the predicted missed-window loss did not occur; "
                       "the full build returns to waiting unless it was already waiting")
    else:
        observed = {"unit": "minutes", "value": {"unknown": "no outcome was recorded; the expected waiting loss cannot be checked and is not 0"}}
        check = "unknown"
        matches = None
        after_decision = before_doc["decision"]
        change_note = ("an unknown outcome does not change the schedule by itself; the next round repeats the same trial action "
                       "to resolve the unknown instead of assuming it")

    if before_doc["decision"] not in TRIAL_DECISIONS:
        after_decision = before_doc["decision"]
        change_note = "the outcome does not override a non-window decision (%s)" % before_doc["decision"]
    changed = after_decision != before_doc["decision"]

    record = {
        "schema": SCHEMA_OUTCOME_RECORD,
        "experiment": EXPERIMENT,
        "issue": request.get("issue", ISSUE),
        "provenance": request.get("provenance"),
        "sample_id": outcome.get("sample_id"),
        "request_sample_id": request.get("sample_id"),
        "opportunity_id": need["opportunity_id"],
        "result": result,
        "observed_at": outcome["observed_at"],
        "window": {
            "start": window["start"],
            "end": window["end"],
            "timezone": window["timezone"],
            "next_window_start": outcome["next_window_start"],
        },
        "evidence": outcome.get("evidence", ""),
        "expected_wait_loss": {
            "unit": "minutes",
            "value": expected_if_missed,
            "basis": "window end %s to the next window start %s (from the request)" % (window["end"], window["next_window_start"]),
        },
        "observed_wait_loss": observed,
        "next_round_check": {
            "same_action": True,
            "action": need["trial_action"],
            "expected_output": need["expected_output"],
            "expected_wait_loss_minutes_if_missed": expected_if_missed,
            "observed_wait_loss": observed,
            "verdict": check,
            "matches_prediction": matches,
            "note": ("missed: the expected loss is checked against the loss implied by the next window start; "
                     "on_time: the predicted loss was not incurred; unknown: it stays unknown and is never 0"),
        },
        "schedule_before": {"decision": before_doc["decision"], "full_build": before_doc["full_build"], "at": before_doc["as_of"],
                            "deferral": before_doc.get("deferral")},
        "schedule_after": {"decision": after_decision,
                           "full_build": "wait" if before_doc["full_build"] == "wait" else before_doc["full_build"],
                           "at": outcome["observed_at"]},
        "changed_next_schedule": changed,
        "change_note": change_note,
    }
    return record


# --- batch / timing -----------------------------------------------------------------------------

def run_timing(binary, timing_path, repo_root=None):
    """Run `harness evolve queue --timing <file> --json` in a scratch HOME/HARNESS_HOME of its own."""
    scratch = tempfile.mkdtemp(prefix="sell08-timing-")
    try:
        env = {"PATH": os.environ.get("PATH", "/usr/bin:/bin"), "HOME": scratch,
               "HARNESS_HOME": os.path.join(scratch, "state"), "LANG": "en_US.UTF-8", "TZ": "UTC"}
        proc = subprocess.run([os.path.abspath(binary), "evolve", "queue", "--timing", os.path.abspath(timing_path), "--json"],
                              cwd=scratch, env=env, capture_output=True, text=True)
        _require(proc.returncode == 0, "harness evolve queue --timing failed (%d): %s" % (proc.returncode, proc.stderr.strip()))
        report = json.loads(proc.stdout)
        _require("timing" in report, "no timing section in the queue report")
        return report["timing"]
    finally:
        import shutil
        shutil.rmtree(scratch, ignore_errors=True)


UPSTREAM_MODES = ("real", "fixture")


def batch(samples_dir, results_dir, binary=None, freeze_path=None, repo_root=None, upstream="real"):
    """`upstream`: "real" checks each declared upstream commit against this checkout's history (in a
    shallow clone it fetches from origin, see verify_upstream); "fixture" checks it against a fixture
    repository built in a temporary directory (git only, offline, the checkout's .git untouched)."""
    _require(upstream in UPSTREAM_MODES, "upstream must be one of %s, got %r" % (list(UPSTREAM_MODES), upstream))
    requests_dir = os.path.join(samples_dir, "requests")
    names = sorted(name[:-5] for name in os.listdir(requests_dir) if name.endswith(".json"))
    if upstream == "real":
        return _batch(samples_dir, results_dir, names, binary, freeze_path, lambda request: (repo_root, None))
    requests = [read_json(os.path.join(requests_dir, name + ".json")) for name in names]
    with UpstreamFixtures(requests) as fixtures:
        return _batch(samples_dir, results_dir, names, binary, freeze_path, fixtures.for_request)


def _batch(samples_dir, results_dir, names, binary, freeze_path, upstream_for):
    requests_dir = os.path.join(samples_dir, "requests")
    outcomes_dir = os.path.join(samples_dir, "outcomes")
    schedule = read_json(os.path.join(samples_dir, "schedule.json"))
    decisions = {}
    for name in names:
        request = read_json(os.path.join(requests_dir, name + ".json"))
        root, stand_in = upstream_for(request)
        decisions[name] = decide(request, freeze_path=freeze_path, repo_root=root, stand_in=stand_in)
        write_json(os.path.join(results_dir, "decision-%s.json" % name), decisions[name])
        # The deferral as an RSI-014 (#88) record, for the decision that defers the full build.
        record = rsi014_deferral(request)
        if record is not None and decisions[name]["decision"] == DEFER_FULL_BUILD:
            write_json(os.path.join(results_dir, "rsi014-deferral-%s.json" % name), record)

    # Queue all requests: the same opportunity must stay one entry.
    queue_path = os.path.join(results_dir, "queue.jsonl")
    if os.path.exists(queue_path):
        os.remove(queue_path)
    enqueues = []
    for name in names:
        request = read_json(os.path.join(requests_dir, name + ".json"))
        enqueues.append((name, enqueue(request, queue_path, freeze_path=freeze_path)))
    queue_entries = read_jsonl(queue_path)
    queue_summary = {
        "schema": "harness.sell.trial-window.queue-summary/v1",
        "experiment": EXPERIMENT,
        "issue": ISSUE,
        "enqueues": [{"sample_id": name, "duplicate": res["duplicate"], "queued_once": res["queued_once"],
                      "queue_size": res["queue_size"], "id": res["id"]} for name, res in enqueues],
        "entries": queue_entries,
        "entry_count": len(queue_entries),
        "queued_once": len(queue_entries) == 1,
        "note": "every sample reuses the same SELL-07 opportunity id, so the queue holds one entry",
    }
    write_json(os.path.join(results_dir, "queue.json"), queue_summary)

    outcomes = {}
    outcome_names = sorted(name[:-5] for name in os.listdir(outcomes_dir) if name.endswith(".json"))
    for name in outcome_names:
        outcome = read_json(os.path.join(outcomes_dir, name + ".json"))
        request = read_json(os.path.join(requests_dir, outcome["request_sample_id"] + ".json"))
        root, stand_in = upstream_for(request)
        outcomes[name] = close(request, outcome, freeze_path=freeze_path, repo_root=root, stand_in=stand_in)
        write_json(os.path.join(results_dir, "outcome-%s.json" % name), outcomes[name])

    timing_result = None
    timing_path = os.path.join(samples_dir, "timing.json")
    if binary and os.path.exists(timing_path):
        timing = run_timing(binary, timing_path)
        timing_result = {"schema": SCHEMA_TIMING, "experiment": EXPERIMENT, "issue": ISSUE,
                         "input": "experiments/sell-08/samples/timing.json", "as_of": timing.get("as_of"),
                         "decisions": [{"id": row["id"], "decision": row["decision"], "reason": row["reason"]}
                                       for row in timing.get("decisions", [])]}
        write_json(os.path.join(results_dir, "timing.json"), timing_result)

    # Assertions over the replay against schedule.json's expectations.
    problems = []
    for name, expected in schedule.get("expected_decisions", {}).items():
        got = decisions.get(name, {}).get("decision")
        if got != expected:
            problems.append("decision %s: got %r, expected %r" % (name, got, expected))
    for name, record in outcomes.items():
        expected = schedule.get("expected_outcomes", {}).get(name, {})
        if expected.get("result") != record["result"]:
            problems.append("outcome %s result: got %r expected %r" % (name, record["result"], expected.get("result")))
        if expected.get("changed_next_schedule") != record["changed_next_schedule"]:
            problems.append("outcome %s changed_next_schedule: got %r expected %r"
                            % (name, record["changed_next_schedule"], expected.get("changed_next_schedule")))
        if expected.get("decision_after") != record["schedule_after"]["decision"]:
            problems.append("outcome %s decision_after: got %r expected %r"
                            % (name, record["schedule_after"]["decision"], expected.get("decision_after")))
    for window_name, expected in schedule.get("expected_windows", {}).items():
        got = decisions.get(window_name, {}).get("window", {}).get("expected_wait_loss_minutes_if_missed")
        if got != expected.get("expected_wait_minutes_if_missed"):
            problems.append("window %s expected wait: got %r expected %r"
                            % (window_name, got, expected.get("expected_wait_minutes_if_missed")))
    if timing_result is not None:
        got = {row["id"]: row["decision"] for row in timing_result["decisions"]}
        for case_id, expected in schedule.get("expected_timing_decisions", {}).items():
            if got.get(case_id) != expected:
                problems.append("timing %s: got %r expected %r" % (case_id, got.get(case_id), expected))
    expected_queue = schedule.get("expected_queue", {})
    if expected_queue.get("queued_once") and not queue_summary["queued_once"]:
        problems.append("queue: expected exactly one entry, got %d" % len(queue_entries))
    if queue_entries and queue_entries[0].get("id") != expected_queue.get("id"):
        problems.append("queue entry id: got %r expected %r" % (queue_entries[0].get("id"), expected_queue.get("id")))

    overview = {
        "schema": SCHEMA_OVERVIEW,
        "experiment": EXPERIMENT,
        "issue": ISSUE,
        "provenance": schedule.get("provenance"),
        "as_of": schedule.get("as_of"),
        "opportunity_id": schedule.get("opportunity_id"),
        "decisions": {name: doc["decision"] for name, doc in decisions.items()},
        "windows": {name: {"latest_start": doc["window"]["latest_start"],
                           "expected_wait_loss_minutes_if_missed": doc["window"]["expected_wait_loss_minutes_if_missed"],
                           "room": doc["signals"]["room"],
                           "window_closes_before_next_review": doc["signals"]["window_closes_before_next_review"],
                           "upstream_verified": doc["signals"]["upstream_verified"]}
                    for name, doc in decisions.items() if name.startswith("same-need-")},
        "outcomes": {name: {"result": rec["result"], "changed_next_schedule": rec["changed_next_schedule"],
                            "decision_before": rec["schedule_before"]["decision"], "decision_after": rec["schedule_after"]["decision"],
                            "expected_wait_loss_minutes_if_missed": rec["expected_wait_loss"]["value"],
                            "observed_wait_loss": rec["observed_wait_loss"]["value"],
                            "matches_prediction": rec["next_round_check"]["matches_prediction"]}
                     for name, rec in outcomes.items()},
        "queue": {"entry_count": len(queue_entries), "queued_once": queue_summary["queued_once"],
                  "id": queue_entries[0]["id"] if queue_entries else None},
        "timing_decisions": {row["id"]: row["decision"] for row in timing_result["decisions"]} if timing_result else None,
        "ok": not problems,
        "problems": problems,
        "note": "synthetic data only; no publishing, no customer contact, no telemetry, no money spent",
    }
    write_json(os.path.join(results_dir, "overview.json"), overview)
    if problems:
        raise Refused("replay expectations failed: %s" % "; ".join(problems))
    return overview


# --- CLI ----------------------------------------------------------------------------------------

def cmd_validate(args):
    request = read_json(args.request)
    validate_request(request)
    print(json.dumps({"ok": True, "sample_id": request.get("sample_id"), "opportunity_id": request["need"]["opportunity_id"]},
                     ensure_ascii=False))
    return 0


def cmd_decide(args):
    request = read_json(args.request)
    upstream = None
    if args.upstream_verified in ("yes", "no"):
        upstream = args.upstream_verified == "yes"
    doc = decide(request, as_of=args.as_of or None, upstream_verified=upstream)
    if args.out:
        write_json(args.out, doc)
    else:
        print(json.dumps(doc, indent=2, ensure_ascii=False))
    return 0


def cmd_enqueue(args):
    request = read_json(args.request)
    doc = enqueue(request, args.queue)
    if args.out:
        write_json(args.out, doc)
    else:
        print(json.dumps(doc, indent=2, ensure_ascii=False))
    return 0


def cmd_close(args):
    request = read_json(args.request)
    outcome = read_json(args.outcome)
    upstream = None
    if args.upstream_verified in ("yes", "no"):
        upstream = args.upstream_verified == "yes"
    doc = close(request, outcome, upstream_verified=upstream)
    if args.out:
        write_json(args.out, doc)
    else:
        print(json.dumps(doc, indent=2, ensure_ascii=False))
    return 0


def cmd_batch(args):
    overview = batch(args.samples, args.results, binary=args.bin or None, upstream=args.upstream)
    print(json.dumps({"ok": overview["ok"], "entry_count": overview["queue"]["entry_count"],
                      "decisions": overview["decisions"]}, ensure_ascii=False))
    return 0


def build_parser():
    parser = argparse.ArgumentParser(prog="trial_window.py", description="SELL-08 trial-window engine: decide, enqueue once, close and check outcomes.")
    sub = parser.add_subparsers(dest="command", required=True)

    p = sub.add_parser("validate", help="validate one replayable request")
    p.add_argument("--request", required=True)
    p.set_defaults(handler=cmd_validate)

    p = sub.add_parser("decide", help="evaluate one request and print the decision record")
    p.add_argument("--request", required=True)
    p.add_argument("--as-of", default="", help="override the evaluation instant (RFC 3339 with offset)")
    p.add_argument("--upstream-verified", choices=["auto", "yes", "no"], default="auto")
    p.add_argument("--out", default="")
    p.set_defaults(handler=cmd_decide)

    p = sub.add_parser("enqueue", help="idempotently enqueue the opportunity (one entry per opportunity)")
    p.add_argument("--request", required=True)
    p.add_argument("--queue", required=True, help="JSONL file of queue entries")
    p.add_argument("--out", default="")
    p.set_defaults(handler=cmd_enqueue)

    p = sub.add_parser("close", help="close a window with missed / on_time / unknown and record the schedule change")
    p.add_argument("--request", required=True)
    p.add_argument("--outcome", required=True)
    p.add_argument("--upstream-verified", choices=["auto", "yes", "no"], default="auto")
    p.add_argument("--out", default="")
    p.set_defaults(handler=cmd_close)

    p = sub.add_parser("batch", help="run validate/decide/enqueue/close over a samples directory")
    p.add_argument("--samples", required=True)
    p.add_argument("--results", required=True)
    p.add_argument("--bin", default="", help="harness binary for the RSI-013 timing replay (optional)")
    p.add_argument("--upstream", choices=UPSTREAM_MODES, default="real",
                   help="real: check the declared upstream commit against this checkout's history (a shallow clone fetches "
                        "from origin); fixture: check it against a fixture repository built offline in a temporary directory")
    p.set_defaults(handler=cmd_batch)
    return parser


def main(argv=None):
    args = build_parser().parse_args(argv)
    try:
        return args.handler(args)
    except Refused as error:
        sys.stderr.write("trial_window.py: refused: %s\n" % error)
        return 1
    except InputError as error:
        sys.stderr.write("trial_window.py: %s\n" % error)
        return 2


if __name__ == "__main__":
    sys.exit(main())

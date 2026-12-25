#!/usr/bin/env python3
"""RSI-015 (#90): a switchable timing policy for the RSI-005 three-round loop.

Before the `candidate` step builds a candidate, reserves budget or makes any paid call, the
policy evaluates every queue candidate against:

  * the real `harness evolve queue --timing FILE --json` decisions (#86, `rust/src/evolve/timing.rs`),
    but only for a case the `--timing` file actually declares: the binary synthesizes a default
    decision for a queue entry nobody decided about, and a synthesized default is refused, not read
    as evidence;
  * an explicit candidate -> queue/timing-case mapping (`harness.rsi015.policy/v1`, `schema.json`),
    whose `timing_case_id` must be about that very candidate: a mapping may not borrow another
    candidate's decision;
  * the #88 deferral clock (`experiments/rsi-014/clock.py` and `engine.py`): trigger state, latest
    start, wait cap, review cap/cost, expiry fallback, persisted state and idempotent events;
  * authorization (`granted` / `required` / `unknown`), remaining budget (absolute token and cost
    caps required; without them only offline replay is allowed), human pause, and the parent
    round's `next_hypothesis` suggestion (a mismatch is reported).

Missing mapping or missing key evidence is reported as a reason and never defaults to allow: an
unreadable economics ledger is reported as missing key evidence naming the reconcile failure, not
as a budget or replay-only condition. An expired deferral reports the owner hand-off (no next
review) instead of the review time that has gone by.
When the first candidate is deferred, the next eligible candidate with a mapped plan is selected
(an exploration pick still gets its slot). When every candidate is deferred, scheduling ends
normally and reports the next review time, trigger signal and owner; nothing is reserved.

Standard library only, Python 3.9 compatible, no model calls, no network.
"""
from __future__ import annotations

import copy
import importlib.util
import json
import os
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO = HERE.parent.parent
RSI014 = HERE.parent / "rsi-014"

# Reasons that mean "a candidate was refused for want of evidence", never a budget or wait state.
MISSING_EVIDENCE_REASONS = (
    "missing_mapping",
    "missing_timing_case",
    "missing_key_evidence",
    "borrowed_timing_case",
    "deferral_refused",
    "pilot_invalid",
)

POLICY_SCHEMA = "harness.rsi015.policy/v1"
DECISION_SCHEMA = "harness.rsi015.decision/v1"
DEFERRALS_SCHEMA = "harness.rsi015.deferrals/v1"

# Price per million tokens (micro-USD), same built-in table as `rust/src/economics/ledger.rs`
# `DEFAULT_PRICING` (`builtin-2026-12-20`). Used only to pre-check the cost ceiling before a
# reserve; the real ledger prices every call itself.
BUILTIN_PRICES = {
    "opus": {"input": 15_000_000, "output": 75_000_000, "cache_read": 1_500_000, "cache_write": 18_750_000},
    "sonnet": {"input": 3_000_000, "output": 15_000_000, "cache_read": 300_000, "cache_write": 3_750_000},
    "haiku": {"input": 800_000, "output": 4_000_000, "cache_read": 80_000, "cache_write": 1_000_000},
}


def _load_module(name, path):
    spec = importlib.util.spec_from_file_location(name, str(path))
    if spec is None or spec.loader is None:
        raise ImportError("cannot load %s" % path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def _load_clock():
    if str(RSI014) not in sys.path:
        sys.path.insert(0, str(RSI014))
    return _load_module("rsi015_rsi014_clock", RSI014 / "clock.py")


def _load_engine(clock_module):
    # engine.py does `import clock`; make sure it binds the same module we use, then restore.
    previous = sys.modules.get("clock")
    sys.modules["clock"] = clock_module
    try:
        return _load_module("rsi015_rsi014_engine", RSI014 / "engine.py")
    finally:
        if previous is None:
            sys.modules.pop("clock", None)
        else:
            sys.modules["clock"] = previous


CLOCK = _load_clock()
ENGINE = _load_engine(CLOCK)


def load_json(path, default=None):
    try:
        return json.loads(Path(path).read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return default


def write_json(path, value):
    path = Path(path)
    path.parent.mkdir(parents=True, exist_ok=True)
    tmp = path.with_name("%s.tmp-%s" % (path.name, os.getpid()))
    tmp.write_text(json.dumps(value, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    os.replace(tmp, path)


def is_unknown(value):
    return isinstance(value, dict) and isinstance(value.get("unknown"), str) and bool(value["unknown"].strip())


def instant(value):
    return CLOCK.parse_instant(value)


def fmt(moment):
    return CLOCK.format_instant(moment)


# --- the candidate mapping (`harness.rsi015.policy/v1`) ----------------------------------------


def timing_case_gaps(cand, where, mapped_queue_ids):
    """Gaps in one candidate's `timing_case_id`: it must be about this very candidate.

    A mapping may not borrow another candidate's #86 decision: the timing case id has to be the
    candidate's own `queue_id`, the one the binary decided about. Only a standalone `external:*`
    case (a historical study, `rust/src/evolve/timing.rs`) may differ, and never one that is
    another mapped candidate's queue id.
    """
    if "timing_case_id" not in cand:
        return []
    tcase = cand.get("timing_case_id")
    qid = cand.get("queue_id")
    if not isinstance(tcase, str) or not tcase.strip():
        return ["%s.timing_case_id: must be a non-empty string when present" % where]
    if not isinstance(qid, str) or tcase == qid:
        return []
    if not tcase.startswith("external:"):
        return ["%s.timing_case_id: %r is not this candidate's queue id %r; only an external:* case "
                "may differ (a mapping may not borrow another candidate's timing decision)"
                % (where, tcase, qid)]
    if tcase in (mapped_queue_ids or set()):
        return ["%s.timing_case_id: %r is another mapped candidate's queue id" % (where, tcase)]
    return []


def validate_mapping(doc):
    """Every gap in a mapping document; empty list means it can drive selection."""
    gaps = []
    if not isinstance(doc, dict):
        return ["mapping: expected a JSON object"]
    if doc.get("schema") != POLICY_SCHEMA:
        gaps.append("schema: expected %r, got %r" % (POLICY_SCHEMA, doc.get("schema")))
    candidates = doc.get("candidates")
    if not isinstance(candidates, list) or not candidates:
        gaps.append("candidates: required non-empty list")
        return gaps
    seen_ids, seen_queue = set(), set()
    mapped_queue_ids = {
        cand.get("queue_id") for cand in candidates
        if isinstance(cand, dict) and isinstance(cand.get("queue_id"), str)
    }
    for index, cand in enumerate(candidates):
        where = "candidates[%d]" % index
        if not isinstance(cand, dict):
            gaps.append("%s: expected an object" % where)
            continue
        cid = cand.get("candidate_id")
        qid = cand.get("queue_id")
        if not isinstance(cid, str) or not cid.strip():
            gaps.append("%s.candidate_id: required non-empty string" % where)
        elif cid in seen_ids:
            gaps.append("%s.candidate_id: duplicate %r" % (where, cid))
        else:
            seen_ids.add(cid)
        if not isinstance(qid, str) or not qid.strip():
            gaps.append("%s.queue_id: required non-empty string (a real queue id or external:*)" % where)
        elif qid in seen_queue:
            gaps.append("%s.queue_id: duplicate %r" % (where, qid))
        else:
            seen_queue.add(qid)
        gaps.extend(timing_case_gaps(cand, where, mapped_queue_ids))
        plan = cand.get("plan")
        if not isinstance(plan, dict):
            gaps.append("%s.plan: required object with the round candidate definition" % where)
        else:
            for field in ("patch", "hypothesis"):
                if not isinstance(plan.get(field), str) or not plan.get(field, "").strip():
                    gaps.append("%s.plan.%s: required non-empty string" % (where, field))
            tokens = plan.get("reserve_tokens")
            if isinstance(tokens, bool) or not isinstance(tokens, int) or tokens <= 0:
                gaps.append("%s.plan.reserve_tokens: required positive integer" % where)
    return gaps


def load_mapping(path):
    """Return (mapping_doc, gaps). A missing file is a gap, never a default allow."""
    if not path:
        return None, ["mapping: no mapping file given (--timing-map)"]
    doc = load_json(path)
    if doc is None:
        return None, ["mapping: cannot read %s" % path]
    gaps = validate_mapping(doc)
    return doc, gaps


def mapping_by_queue(doc):
    out = {}
    if not isinstance(doc, dict):
        return out
    for cand in doc.get("candidates") or []:
        if isinstance(cand, dict) and cand.get("queue_id"):
            out[cand["queue_id"]] = cand
    return out


# --- queue and timing decisions from the real binary output -------------------------------------


def queue_entries(queue_doc):
    """Queue entries in selection order: ranked, then exploration, then reopened."""
    out = []
    if not isinstance(queue_doc, dict):
        return out
    for slot in ("ranked", "exploration", "reopened"):
        for entry in queue_doc.get(slot) or []:
            if isinstance(entry, dict) and entry.get("id"):
                out.append({"id": entry["id"], "slot": slot, "entry": entry})
    return out


def explicit_case_ids(timing_input):
    """The case ids the `--timing` file itself declares, or None when the caller cannot say.

    `harness evolve queue --timing FILE --json` prints a decision for every queue entry, and for
    an entry with no case in the file the binary synthesizes a `Case::default()`
    (`rust/src/evolve/timing.rs`): the synthesized row is indistinguishable from an explicit one
    in the JSON. Knowing which ids the file declares is what lets the policy refuse a decision
    nobody made. Accepts a path or an already parsed `--timing` document.
    """
    doc = timing_input
    if isinstance(doc, (str, Path, os.PathLike)):
        doc = load_json(doc)
    if not isinstance(doc, dict) or not isinstance(doc.get("cases"), list):
        return None
    return {
        case["id"] for case in doc["cases"]
        if isinstance(case, dict) and isinstance(case.get("id"), str) and case["id"].strip()
    }


def timing_decisions(queue_doc):
    """(decisions_by_id, error) from the real `harness evolve queue --timing FILE --json`."""
    timing = queue_doc.get("timing") if isinstance(queue_doc, dict) else None
    if not isinstance(timing, dict):
        return {}, "the queue output carries no timing report"
    rows = {}
    for row in timing.get("decisions") or []:
        if isinstance(row, dict) and row.get("id"):
            rows[row["id"]] = row
    return rows, ""


# --- deferral state on the frozen RSI-014 clock/engine -------------------------------------------


def empty_deferral_state():
    return {
        "schema": DEFERRALS_SCHEMA,
        "engine": ENGINE.initial_state({"org": "rsi-015", "deferrals": []}),
        "by_candidate": {},
        "records": {},
    }


def load_deferral_state(path):
    doc = load_json(path) if path else None
    if not isinstance(doc, dict) or doc.get("schema") != DEFERRALS_SCHEMA:
        return empty_deferral_state()
    engine_state = doc.get("engine")
    if not isinstance(engine_state, dict) or not isinstance(engine_state.get("deferrals"), dict):
        doc["engine"] = empty_deferral_state()["engine"]
    doc.setdefault("by_candidate", {})
    doc.setdefault("records", {})
    return doc


def save_deferral_state(path, doc):
    if path:
        write_json(path, doc)


def build_deferral_record(candidate, case, at):
    """Build and validate an RSI-014 deferral record for a waiting candidate.

    Returns (record, gaps). Missing template items become explicit gaps, never a silent wait.
    """
    plan = candidate.get("plan") or {}
    template = plan.get("deferral") or {}
    wait = (case or {}).get("wait") or {}
    cid = candidate.get("candidate_id") or plan.get("id") or ""
    started = fmt(instant(at) if isinstance(at, str) else at)
    review_budget = template.get("review_budget") or {
        "max_reviews": template.get("max_reviews", 3),
        "max_cost_micro": template.get(
            "max_cost_micro", template.get("max_review_cost_micro", 0)),
        "per_review_micro": template.get("per_review_micro", 0),
        "wait_per_hour_micro": template.get("wait_per_hour_micro", 0),
    }
    record = {
        "schema": "harness.rsi014.deferral/v1",
        "id": template.get("id") or "D-rsi015-%s" % cid,
        "org": template.get("org") or "rsi-015",
        "candidate_id": cid,
        "hypothesis_version": template.get("hypothesis_version") or (case or {}).get("version") or "v1",
        "owner": template.get("owner") or wait.get("owner") or "",
        "started_at": started,
        "waiting_for": template.get("waiting_for")
        or ("trigger: %s" % (wait.get("trigger") or (case or {}).get("reconsider_if") or "")).strip(),
        "trigger": template.get("trigger") or wait.get("trigger") or "",
        "next_review_at": template.get("next_review_at") or wait.get("review_at") or started,
        "wait_cap_at": template.get("wait_cap_at") or "",
        "cadence_days": template.get("cadence_days", 7),
        "review_budget": review_budget,
        "fallback": template.get("fallback") or wait.get("fallback") or "",
        "fallback_executor": template.get("fallback_executor") or "",
    }
    if template.get("commitment"):
        record["commitment"] = copy.deepcopy(template["commitment"])
    gaps = CLOCK.validate(record)
    if not gaps:
        # A planned review later than the earliest of cadence, latest start and wait cap is
        # clamped to that bound (the clock's rule), keeping the record valid.
        bound = CLOCK.schedule(record)["review_bound_at"]
        if instant(record["next_review_at"]) > instant(bound):
            record["next_review_at"] = bound
            gaps = CLOCK.validate(record)
    return record, gaps


def ensure_deferral(state_doc, candidate, case, at):
    """Give a waiting candidate a valid RSI-014 deferral entry. Returns (deferral_id, record, gaps)."""
    cid = candidate["candidate_id"]
    existing = state_doc["by_candidate"].get(cid)
    if existing and existing in state_doc["engine"]["deferrals"]:
        entry = state_doc["engine"]["deferrals"][existing]
        return existing, entry.get("record", {}), list(entry.get("gaps") or [])
    record, gaps = build_deferral_record(candidate, case, at)
    deferral_id = record.get("id") or "D-rsi015-%s" % cid
    if gaps:
        return deferral_id, record, gaps
    state_doc["engine"]["deferrals"][deferral_id] = ENGINE.new_deferral(record)
    state_doc["by_candidate"][cid] = deferral_id
    state_doc["records"][deferral_id] = record
    return deferral_id, record, []


def sync_events(state_doc, events, now, candidates):
    """Apply #88 clock events with `at <= now` to the persisted deferral state, idempotently.

    Events name a `candidate_id` (mapped to its deferral) or a `deferral_id` directly.
    Duplicate `event_id`s are deduplicated by the RSI-014 engine. Events for a candidate not
    yet deferred are recorded as `unmatched_not_deferred` and left for a later scheduling.
    """
    applied = []
    engine_state = state_doc["engine"]
    known = {c.get("candidate_id") for c in (candidates or [])}
    ordered = sorted(
        [e for e in (events or []) if isinstance(e, dict) and e.get("at")],
        key=lambda e: str(e.get("at")),
    )
    for raw in ordered:
        event = copy.deepcopy(raw)
        at = instant(event["at"])
        if at > instant(now):
            break
        if event.get("candidate_id") and not event.get("deferral_id"):
            cid = event["candidate_id"]
            did = state_doc["by_candidate"].get(cid)
            if not did:
                applied.append({"at": event["at"], "event_id": event.get("event_id", ""), "kind": event.get("kind", ""),
                                "candidate_id": cid, "outcome": "unmatched_not_deferred"})
                continue
            event["deferral_id"] = did
        if not event.get("deferral_id") or event["deferral_id"] not in engine_state["deferrals"]:
            if event.get("candidate_id") in known or event.get("candidate_id"):
                applied.append({"at": event["at"], "event_id": event.get("event_id", ""), "kind": event.get("kind", ""),
                                "candidate_id": event.get("candidate_id", ""), "outcome": "unmatched_not_deferred"})
            continue
        if not event.get("event_id"):
            event["event_id"] = "rsi015:%s:%s:%s" % (event.get("deferral_id"), event.get("kind"), event["at"])
        try:
            entry = ENGINE.apply_event(engine_state, event)
        except ValueError as error:
            applied.append({"at": event["at"], "event_id": event["event_id"], "kind": event.get("kind", ""),
                            "deferral_id": event["deferral_id"], "outcome": "invalid", "detail": str(error)})
            continue
        applied.append(entry)
        if entry.get("outcome") != "duplicate" and event["event_id"] not in engine_state["seen_event_ids"]:
            engine_state["seen_event_ids"].append(event["event_id"])
            engine_state["journal"].append(entry)
    return applied


def auto_review(state_doc, candidate_id, now, deferral_id, status):
    """A scheduled review that compares changes and finds none: records one review, no rerun."""
    record = state_doc["engine"]["deferrals"][deferral_id]["record"]
    event = {
        "at": fmt(instant(now) if isinstance(now, str) else now),
        "event_id": "rsi015:auto-review:%s:%d" % (deferral_id, int(record.get("reviews_used", 0))),
        "kind": "review",
        "deferral_id": deferral_id,
        "trigger_met": False,
        "observed": "scheduled review at %s: no relevant change observed" % status.get("next_review_at"),
        "changes": [],
        "rerun_experiment": False,
    }
    if event["event_id"] in state_doc["engine"]["seen_event_ids"]:
        return None
    entry = ENGINE.apply_event(state_doc["engine"], event)
    state_doc["engine"]["seen_event_ids"].append(event["event_id"])
    state_doc["engine"]["journal"].append(entry)
    return entry


# --- budget and authorization --------------------------------------------------------------------


def model_price(model):
    model = (model or "").strip()
    if not model:
        return None
    if model in BUILTIN_PRICES:
        return BUILTIN_PRICES[model]
    for name, price in BUILTIN_PRICES.items():
        if model.startswith(name + "-"):
            return price
    return None


def estimate_reserve_cost_micro(tokens, model):
    price = model_price(model)
    if price is None:
        return None
    return int((int(tokens) * int(price["input"]) + 999_999) // 1_000_000)


def reconcile_error(reconcile):
    """The failure text when the ledger could not be read at all, else "".

    `experiments/rsi-005/loop.py` returns `{"error": ...}` when `harness economics reconcile`
    fails. An unreadable ledger is missing key evidence, not a declared absence of caps: the two
    are reported apart so a broken ledger is never filed as a budget or replay-only condition.
    """
    if not isinstance(reconcile, dict):
        return "the economics reconcile output is not a JSON object"
    error = reconcile.get("error")
    if error is None and "error" not in reconcile:
        return ""
    text = str(error).strip() if error is not None else ""
    return text or "harness economics reconcile reported an error"


def caps_absent(reconcile):
    """True when the round declares no absolute token and/or cost cap (replay-only)."""
    if not isinstance(reconcile, dict) or "error" in reconcile:
        return True
    if reconcile.get("capped") is False:
        return True
    if reconcile.get("token_cap") is None or reconcile.get("cost_ceiling_micro") is None:
        return True
    return False


def pilot_caps_gap(pilot):
    """Why a pilot's two absolute caps are not a legal shape, or "" when they are.

    Both caps are non-negative integers. Zero is legal and is how a check that spends nothing is
    registered (issue #365): the policy's cheapest decision-changing action is a free one, and
    before this it had no shape a caller could satisfy. Zero means the same thing on both axes, so
    one cap may not be zero while the other is not: 0 tokens with 500 micro-USD is neither a paid
    pilot nor a free one, and a caller could read a spending allowance out of it.
    """
    if not isinstance(pilot, dict):
        return "pilot must be an object with question, max_tokens, max_cost_micro and stop_if"
    max_tokens = pilot.get("max_tokens")
    max_cost = pilot.get("max_cost_micro")
    if isinstance(max_tokens, bool) or not isinstance(max_tokens, int) or max_tokens < 0:
        return "pilot needs a non-negative integer max_tokens"
    if isinstance(max_cost, bool) or not isinstance(max_cost, int) or max_cost < 0:
        return "pilot needs a non-negative integer max_cost_micro"
    if (max_tokens == 0) != (max_cost == 0):
        return ("a pilot that spends nothing caps both axes at zero: max_tokens %d with "
                "max_cost_micro %d is neither a paid pilot nor a free one" % (max_tokens, max_cost))
    return ""


def is_zero_spend_pilot(pilot):
    """True when the pilot is registered as spending nothing: both absolute caps are exactly zero.

    Booleans are excluded on purpose: `False == 0` in Python, and `max_tokens: false` is a
    malformed cap, not a registered free check. `pilot_caps_gap` refuses it.
    """
    if not isinstance(pilot, dict):
        return False
    caps = (pilot.get("max_tokens"), pilot.get("max_cost_micro"))
    return all(isinstance(c, int) and not isinstance(c, bool) and c == 0 for c in caps)


def budget_check(reconcile, model, need_tokens, pilot=None):
    """Check remaining rsi-share budget for a paid step. Returns (ok, reason, detail).

    The pilot's caps are checked for shape first, before the ledger is read. A pilot registered
    with both caps at zero spends nothing, and every gate below this one is a gate on spending: an
    unreadable ledger, an absent cap and an exhausted share all describe money that a free check
    never touches. It is allowed with `zero_spend_pilot`, nothing is reserved, and no step of the
    plan runs under it. The plan's own `reserve_tokens` is not compared against a zero cap and is
    not required to be zero: it is what the round costs once the pilot's answer leads to a start,
    and that reserve is checked then (issue #365).
    """
    if pilot is not None:
        gap = pilot_caps_gap(pilot)
        if gap:
            return False, "pilot_invalid", gap
        if is_zero_spend_pilot(pilot):
            return True, "zero_spend_pilot", (
                "zero-spend pilot: both caps are 0, so no step of the plan runs under it and "
                "nothing is reserved or dispatched; the plan's reserve of %s tokens stays "
                "uncommitted until the pilot's answer leads to a start" % need_tokens)
    broken = reconcile_error(reconcile)
    if broken:
        return False, "missing_evidence", (
            "the economics ledger could not be read (harness economics reconcile): %s; "
            "caps and balance are unknown, so nothing is reserved or dispatched" % broken)
    if caps_absent(reconcile):
        return False, "offline_only", "round has no absolute token and cost cap: replay-only, never dispatch a paid task"
    need_tokens = int(need_tokens)
    if need_tokens <= 0:
        return False, "budget_insufficient", "the plan reserves no tokens"
    if pilot is not None:
        # Shape was checked above; a zero-spend pilot returned there, so both caps are positive.
        max_tokens = pilot["max_tokens"]
        if need_tokens > max_tokens:
            return False, "budget_insufficient", "plan reserve %d exceeds the pilot cap %d tokens" % (need_tokens, max_tokens)
    sessions = reconcile.get("sessions") if isinstance(reconcile.get("sessions"), list) else []
    rsi = next((s for s in sessions if s.get("session") == "rsi"), {})
    token_cap = rsi.get("token_cap")
    cost_cap = rsi.get("cost_ceiling_micro")
    if token_cap is None or cost_cap is None:
        return False, "offline_only", "round has no rsi-share token and cost cap: replay-only"
    balance = reconcile.get("balance") if isinstance(reconcile.get("balance"), dict) else {}
    session_tokens = rsi.get("committed_tokens")
    session_cost = rsi.get("committed_cost_micro")
    committed_tokens = int(
        balance.get("committed_tokens",
                    session_tokens if session_tokens is not None else reconcile.get("committed_tokens", 0)) or 0)
    committed_cost = int(
        balance.get("committed_cost_micro",
                    session_cost if session_cost is not None else reconcile.get("committed_cost_micro", 0)) or 0)
    remaining_tokens = int(token_cap) - committed_tokens
    remaining_cost = int(cost_cap) - committed_cost
    if need_tokens > remaining_tokens:
        return False, "budget_insufficient", "need %d tokens, %d remain of the rsi share %d" % (
            need_tokens, remaining_tokens, int(token_cap))
    est_cost = estimate_reserve_cost_micro(need_tokens, model)
    if est_cost is None:
        return False, "missing_evidence", "no price for model %r in the built-in table" % model
    if pilot is not None and est_cost > int(pilot["max_cost_micro"]):
        return False, "budget_insufficient", "estimated reserve cost %d exceeds the pilot cap %d micro-USD" % (
            est_cost, int(pilot["max_cost_micro"]))
    if est_cost > remaining_cost:
        return False, "budget_insufficient", "estimated cost %d micro-USD, %d remain of the rsi share %d" % (
            est_cost, remaining_cost, int(cost_cap))
    return True, "ok", "need %d tokens / est %d micro-USD; remaining %d / %d" % (
        need_tokens, est_cost, remaining_tokens, remaining_cost)


# --- the deferral view (never a review time in the past) -----------------------------------------


def expired_at_of(d_record, status):
    """When an expired deferral passed its bound, or None when no dated bound caused it."""
    reasons = status.get("expired_reasons") or []
    schedule = (status.get("schedule") or {})
    bounds = []
    if "latest_start_reached" in reasons and schedule.get("latest_start_at"):
        bounds.append(schedule["latest_start_at"])
    if "wait_cap_reached" in reasons and schedule.get("wait_cap_at"):
        bounds.append(schedule["wait_cap_at"])
    if (d_record or {}).get("expired_at"):
        bounds.append(d_record["expired_at"])
    return min(bounds) if bounds else None


def deferral_view(deferral_id, d_record, status):
    """What a scheduling reports about one deferral.

    An expired deferral has no next review: the review time on the record is in the past, so it is
    reported as the hand-off instead (`next_review_at: null` plus `expired_at` and
    `overdue_by_seconds`). No reported review time is ever before `now`.
    """
    d_record = d_record or {}
    expired = bool(status.get("expired"))
    view = {
        "deferral_id": deferral_id,
        "state": status["state"],
        "expired": expired,
        "expired_reasons": status["expired_reasons"],
        "next_review_at": None if expired else status["next_review_at"],
        "latest_start_at": status["schedule"].get("latest_start_at"),
        "wait_cap_at": status["schedule"].get("wait_cap_at"),
        "reviews_used": d_record.get("reviews_used", 0),
        "review_cap": (d_record.get("review_budget") or {}).get("max_reviews"),
        "owner": d_record.get("owner"),
        "trigger": d_record.get("trigger"),
        "fallback": d_record.get("fallback"),
        "fallback_executor": d_record.get("fallback_executor"),
    }
    if expired:
        view["expired_at"] = expired_at_of(d_record, status)
        view["overdue_by_seconds"] = status.get("overdue_by_seconds", 0)
        view["stale_review_at"] = status["next_review_at"]
    return view


# --- the selection -------------------------------------------------------------------------------


def evaluate_candidate(candidate, queue_doc, reconcile, model, now, state_doc, started, mapping_gaps,
                       timing_cases=None, mapped_queue_ids=None):
    """Evaluate one mapped candidate: what the timing policy decides at `now`."""
    cid = candidate.get("candidate_id")
    plan = candidate.get("plan") or {}
    qid = candidate.get("queue_id")
    timing_id = candidate.get("timing_case_id") or qid
    record = {
        "candidate_id": cid,
        "queue_id": qid,
        "timing_case_id": timing_id,
        "slot": candidate.get("_slot", ""),
        "eligibility": None,
        "decision": None,
        "reason": "",
        "detail": "",
    }
    if cid in started:
        record.update({"eligibility": "skipped", "decision": "skip", "reason": "already_started",
                       "detail": "already started in %s (%s); a second scheduling does not redo it" % (
                           started[cid].get("round_id", "?"), started[cid].get("status", "?"))})
        return record
    if mapping_gaps:
        record.update({"eligibility": "skipped", "decision": "refuse", "reason": "missing_mapping",
                       "detail": "mapping is invalid: " + "; ".join(mapping_gaps[:3])})
        return record
    plan_missing = []
    for field in ("patch", "hypothesis"):
        if not isinstance(plan.get(field), str) or not plan.get(field, "").strip():
            plan_missing.append(field)
    tokens = plan.get("reserve_tokens")
    if isinstance(tokens, bool) or not isinstance(tokens, int) or tokens <= 0:
        plan_missing.append("reserve_tokens")
    if plan_missing:
        record.update({"eligibility": "skipped", "decision": "refuse", "reason": "missing_mapping",
                       "detail": "plan is incomplete: missing " + ", ".join(plan_missing)})
        return record
    borrowed = timing_case_gaps(candidate, "candidates[%s]" % cid, mapped_queue_ids or set())
    if borrowed:
        record.update({"eligibility": "skipped", "decision": "refuse", "reason": "borrowed_timing_case",
                       "detail": "a mapping may not borrow another candidate's #86 decision: "
                                 + "; ".join(borrowed)})
        return record
    decisions, timing_error = timing_decisions(queue_doc)
    trow = decisions.get(timing_id)
    if trow is None:
        detail = timing_error or "timing case %r is missing from the real `evolve queue --timing` decisions" % timing_id
        record.update({"eligibility": "skipped", "decision": "refuse", "reason": "missing_timing_case",
                       "detail": detail})
        return record
    if timing_cases is not None and timing_id not in timing_cases:
        record.update({
            "eligibility": "skipped", "decision": "refuse", "reason": "missing_timing_case",
            "detail": "no explicit #86 case for %s in the --timing file: the binary synthesizes a "
                      "default decision for a queue entry nobody decided about, and a synthesized "
                      "default is not evidence" % timing_id,
            "timing_case_source": "synthesized_default",
        })
        return record
    decision = trow.get("decision")
    record["decision"] = decision
    record["timing_reason"] = trow.get("reason", "")
    record["timing_next"] = trow.get("next", "")
    record["timing_authorization"] = trow.get("authorization", "unknown")
    record["timing_signal"] = trow.get("signal", "none")

    # The stricter of the two wins: a mapping cannot grant what the timing decision still requires.
    mapped_auth = (candidate.get("authorization") or {}).get("status")
    stated = [value for value in (mapped_auth, trow.get("authorization") or "unknown") if value]
    if "required" in stated:
        auth = "required"
    elif all(value == "granted" for value in stated):
        auth = "granted"
    else:
        auth = "unknown"
    record["authorization"] = auth

    now_iso = fmt(instant(now) if isinstance(now, str) else now)

    # Deferral clock state for this candidate (if it was ever deferred).
    deferral_id = state_doc["by_candidate"].get(cid)
    dstatus = None
    d_record = None
    if deferral_id and deferral_id in state_doc["engine"]["deferrals"]:
        d_record = state_doc["engine"]["deferrals"][deferral_id]["record"]
        dstatus = CLOCK.status_at(d_record, now_iso)
        record["deferral"] = deferral_view(deferral_id, d_record, dstatus)

    # A scheduled review is due at `now`: compare changes; no change means no rerun.
    if dstatus and dstatus["state"] == "recheck_due":
        review_entry = auto_review(state_doc, cid, now_iso, deferral_id, dstatus)
        d_record = state_doc["engine"]["deferrals"][deferral_id]["record"]
        dstatus = CLOCK.status_at(d_record, now_iso)
        record["deferral"] = deferral_view(deferral_id, d_record, dstatus)
        if review_entry:
            record["review"] = {
                "outcome": review_entry.get("outcome"),
                "trigger_met": review_entry.get("trigger_met"),
                "reviews_used": review_entry.get("reviews_used"),
                "rerun_experiment": review_entry.get("rerun_experiment", False),
                "next_review_at": review_entry.get("next_review_at"),
            }

    d_state = dstatus["state"] if dstatus else None
    if d_state == "expired_stop":
        record.update({"eligibility": "skipped", "decision": "stop", "reason": "expired_stop",
                       "detail": "a person stopped this item at the fallback decision"})
        return record

    trigger_met = d_state == "trigger_met"
    fallback_start = d_state == "expired_fallback"

    if decision == "stop":
        record.update({"eligibility": "skipped", "decision": "stop", "reason": "stopped_by_timing",
                       "detail": trow.get("reason", "hypothesis falsified or demand disappeared")})
        return record
    if decision == "owner_review":
        record.update({"eligibility": "skipped", "decision": "owner_review", "reason": "owner_review",
                       "detail": trow.get("reason", "owner review required")})
        return record

    if decision == "wait" and not trigger_met and not fallback_start:
        if d_state == "manual_pause":
            record.update({"eligibility": "skipped", "decision": "wait", "reason": "deferral_manual_pause",
                           "detail": "deferral is in manual_pause"})
            return record
        if d_state == "awaiting_authorization":
            record.update({"eligibility": "skipped", "decision": "wait", "reason": "deferral_awaiting_authorization",
                           "detail": "deferral is awaiting authorization"})
            return record
        if d_state == "expired_overdue":
            expired_at = expired_at_of(d_record, dstatus)
            fallback = {
                "fallback": (d_record or {}).get("fallback", ""),
                "executor": (d_record or {}).get("fallback_executor", ""),
                "expired_reasons": dstatus["expired_reasons"],
                "handoff_task": (d_record or {}).get("handoff_task"),
                "wait_cap_at": dstatus["schedule"].get("wait_cap_at"),
                "latest_start_at": dstatus["schedule"].get("latest_start_at"),
                "expired_at": expired_at,
                "overdue_by_seconds": dstatus.get("overdue_by_seconds", 0),
            }
            record.update({
                "eligibility": "skipped", "decision": "wait", "reason": "expired_overdue",
                "detail": "expired (%s) at %s, overdue by %ds; no next review: fallback executor %s decides: %s" % (
                    ", ".join(dstatus["expired_reasons"]), expired_at or "an undated bound",
                    int(dstatus.get("overdue_by_seconds", 0)), fallback["executor"], fallback["fallback"]),
                "fallback": fallback,
                # The deferral is over: its planned review time is in the past, so the hand-off is
                # reported instead of a review time nobody will keep.
                "next_review": {
                    "at": None,
                    "owner": (d_record or {}).get("owner", ""),
                    "signal": (d_record or {}).get("trigger", ""),
                    "fallback": fallback["fallback"],
                    "fallback_executor": fallback["executor"],
                    "expired_reasons": dstatus["expired_reasons"],
                    "expired_at": expired_at,
                    "overdue_by_seconds": dstatus.get("overdue_by_seconds", 0),
                    "stale_review_at": dstatus["next_review_at"],
                    "candidate_id": cid,
                },
            })
            return record
        # Still (or newly) waiting: make sure a valid RSI-014 deferral record exists.
        did, d_record, gaps = ensure_deferral(state_doc, candidate, trow, now_iso)
        if gaps:
            record.update({"eligibility": "skipped", "decision": "wait", "reason": "deferral_refused",
                           "detail": "deferral record refused: " + "; ".join(gaps[:4])})
            return record
        status = CLOCK.status_at(d_record, now_iso)
        wait = trow.get("wait") or {}
        next_review = {
            "at": None if status["expired"] else status["next_review_at"],
            "owner": d_record.get("owner") or wait.get("owner", ""),
            "signal": d_record.get("trigger") or wait.get("trigger", ""),
            "fallback": d_record.get("fallback") or wait.get("fallback", ""),
            "fallback_executor": d_record.get("fallback_executor", ""),
            "candidate_id": cid,
        }
        view = deferral_view(did, d_record, status)
        view["owner"] = next_review["owner"]
        view["trigger"] = next_review["signal"]
        view["fallback"] = next_review["fallback"]
        view["fallback_executor"] = next_review["fallback_executor"]
        record.update({
            "eligibility": "skipped",
            "decision": "wait",
            "reason": "wait",
            "detail": trow.get("reason", "savings exceed delay and review"),
            "deferral": view,
            "next_review": next_review,
        })
        return record

    # From here the candidate would be eligible to start: authorization, pilot registration,
    # absolute caps and remaining budget are checked before any reserve.
    if d_state == "manual_pause":
        record.update({"eligibility": "skipped", "decision": "wait", "reason": "deferral_manual_pause",
                       "detail": "deferral is in manual_pause"})
        return record
    if d_state == "awaiting_authorization":
        record.update({"eligibility": "skipped", "decision": "wait", "reason": "deferral_awaiting_authorization",
                       "detail": "deferral is awaiting authorization"})
        return record
    if auth == "required":
        record.update({"eligibility": "skipped", "decision": decision, "reason": "authorization_required",
                       "detail": "authorization is required; ask the owner before reserving or dispatching"})
        return record
    if auth != "granted":
        record.update({"eligibility": "skipped", "decision": decision, "reason": "authorization_unknown",
                       "detail": "authorization is unknown; never default to allow"})
        return record
    if decision == "pilot":
        pilot = candidate.get("pilot") or trow.get("pilot")
        if not isinstance(pilot, dict) or not str(pilot.get("question", "")).strip() \
                or not str(pilot.get("stop_if", "")).strip():
            record.update({"eligibility": "skipped", "decision": "pilot", "reason": "pilot_invalid",
                           "detail": "pilot is not registered: needs question, max_tokens, max_cost_micro, stop_if"})
            return record
        max_attempts = pilot.get("max_attempts", 1)
        if isinstance(max_attempts, bool) or not isinstance(max_attempts, int) or max_attempts < 1:
            record.update({"eligibility": "skipped", "decision": "pilot", "reason": "pilot_invalid",
                           "detail": "pilot max_attempts must be a positive integer"})
            return record
        ok, why, detail = budget_check(reconcile, model, plan.get("reserve_tokens", 0), pilot=pilot)
        if not ok:
            reason = "missing_key_evidence" if why == "missing_evidence" else why
            record.update({"eligibility": "skipped", "decision": "pilot", "reason": reason, "detail": detail})
            return record
        record.update({
            "eligibility": "eligible",
            "decision": "pilot",
            "reason": "pilot",
            "detail": trow.get("next", ""),
            "via": "pilot",
            "pilot": {
                "question": pilot["question"],
                "max_tokens": int(pilot["max_tokens"]),
                "max_cost_micro": int(pilot["max_cost_micro"]),
                "stop_if": pilot["stop_if"],
                "max_attempts": max_attempts,
                "stop_after_step": candidate.get("pilot_stop_after_step")
                or (candidate.get("plan") or {}).get("pilot_stop_after_step")
                or "compare",
            },
            "budget": detail,
        })
        return record

    ok, why, detail = budget_check(reconcile, model, plan.get("reserve_tokens", 0))
    if not ok:
        reason = "missing_key_evidence" if why == "missing_evidence" else why
        record.update({"eligibility": "skipped", "decision": decision, "reason": reason, "detail": detail})
        return record
    via = "re_review" if trigger_met else ("fallback" if fallback_start else decision)
    reason = "re_review_passed" if trigger_met else ("fallback_started" if fallback_start else decision)
    record.update({
        "eligibility": "eligible",
        "decision": decision,
        "reason": reason,
        "detail": trow.get("next", ""),
        "via": via,
        "budget": detail,
    })
    return record


def select(queue_doc, timing_error, mapping_doc, mapping_gaps, round_def, reconcile, pause,
           parent_check, started, state_doc, events, now, model="sonnet", timing_cases=None):
    """Decide what to do at `now` for the whole mapped queue. Returns the decision record.

    `timing_cases` are the case ids the `--timing` file declares (`explicit_case_ids`). A timing
    row for an id that is not among them is a default the binary synthesized, which the policy
    refuses as `missing_timing_case` rather than reading it as a decision. A caller that cannot
    say which ids are explicit passes None; the decision then carries the
    `timing_cases_not_declared` warning, so nothing is silently taken for evidence.
    """
    now_norm = fmt(instant(now) if isinstance(now, str) else now)
    applied = sync_events(
        state_doc, events, now_norm, mapping_doc.get("candidates") if isinstance(mapping_doc, dict) else [])
    declared = None if timing_cases is None else set(timing_cases)
    mapped_queue_ids = {
        cand.get("queue_id") for cand in (
            mapping_doc.get("candidates") if isinstance(mapping_doc, dict) else []) or []
        if isinstance(cand, dict) and isinstance(cand.get("queue_id"), str)
    }
    decision = {
        "schema": DECISION_SCHEMA,
        "at": now_norm,
        "policy": "on",
        "outcome": "no_candidate",
        "selected": None,
        "skipped": [],
        "evaluated": [],
        "next_review": None,
        "events_applied": applied,
        "checks": {
            "pause": pause or {"paused": False},
            "parent": parent_check or {},
            "budget": {
                "caps_absent": caps_absent(reconcile),
                "reconcile_error": reconcile_error(reconcile),
                "token_cap": (reconcile or {}).get("token_cap") if isinstance(reconcile, dict) else None,
                "cost_ceiling_micro": (reconcile or {}).get("cost_ceiling_micro") if isinstance(reconcile, dict) else None,
                "capped": (reconcile or {}).get("capped") if isinstance(reconcile, dict) else None,
                "committed_tokens": (reconcile or {}).get("committed_tokens") if isinstance(reconcile, dict) else None,
                "committed_cost_micro": (reconcile or {}).get("committed_cost_micro") if isinstance(reconcile, dict) else None,
            },
            "mapping_gaps": list(mapping_gaps or []),
            "timing_error": timing_error or "",
            "timing_cases_declared": None if declared is None else sorted(declared),
        },
        "warnings": [],
    }
    if declared is None:
        decision["warnings"].append("timing_cases_not_declared")
    def warn_parent_mismatch():
        if parent_check and parent_check.get("match") is False:
            decision["warnings"].append("parent_hypothesis_mismatch")

    if isinstance(pause, dict) and pause.get("paused"):
        warn_parent_mismatch()
        decision["outcome"] = "human_pause"
        decision["detail"] = pause.get("reason", "human pause is set")
        return decision

    entries = queue_entries(queue_doc)
    by_queue = mapping_by_queue(mapping_doc)
    ordered = []
    seen_candidates = set()
    for item in entries:
        cand = by_queue.get(item["id"])
        if cand is not None:
            cand = copy.deepcopy(cand)
            cand["_slot"] = item["slot"]
            ordered.append(cand)
            seen_candidates.add(cand.get("candidate_id"))
    if isinstance(mapping_doc, dict):
        for cand in mapping_doc.get("candidates") or []:
            qid = cand.get("queue_id", "")
            if cand.get("candidate_id") in seen_candidates:
                continue
            if qid.startswith("external:"):
                item = copy.deepcopy(cand)
                item["_slot"] = "external"
                ordered.append(item)
                seen_candidates.add(cand.get("candidate_id"))

    eligible, skipped_rows = [], []
    for item in ordered:
        row = evaluate_candidate(item, queue_doc, reconcile, model, now_norm,
                                 state_doc, started, mapping_gaps or [],
                                 timing_cases=declared, mapped_queue_ids=mapped_queue_ids)
        decision["evaluated"].append(row)
        if row["eligibility"] == "eligible":
            eligible.append((item, row))
        else:
            skipped_rows.append(row)

    # Unmapped queue entries and mapped ids that are not in the live queue are named, never
    # defaulted to allow.
    queue_ids = {e["id"] for e in entries}
    for item in entries:
        if item["id"] not in by_queue:
            row = {
                "candidate_id": None,
                "queue_id": item["id"],
                "timing_case_id": item["id"],
                "slot": item["slot"],
                "eligibility": "skipped",
                "decision": "refuse",
                "reason": "missing_mapping",
                "detail": "no candidate mapping for queue entry %s in the mapping file" % item["id"],
            }
            skipped_rows.append(row)
            decision["evaluated"].append(row)
    if isinstance(mapping_doc, dict):
        for cand in mapping_doc.get("candidates") or []:
            qid = cand.get("queue_id", "")
            if qid.startswith("external:"):
                continue
            if qid not in queue_ids:
                row = {
                    "candidate_id": cand.get("candidate_id"),
                    "queue_id": qid,
                    "timing_case_id": cand.get("timing_case_id") or qid,
                    "slot": "missing_from_queue",
                    "eligibility": "skipped",
                    "decision": "refuse",
                    "reason": "missing_key_evidence",
                    "detail": "mapped queue id %s is not an active candidate in the real queue view" % qid,
                }
                skipped_rows.append(row)
                decision["evaluated"].append(row)

    decision["skipped"] = skipped_rows

    # The parent round's suggestion comes first among the eligible; it never makes one eligible.
    suggestion = str((parent_check or {}).get("parent_next_hypothesis") or "").strip()
    suggested = next((pair for pair in eligible if suggestion
                      and str((pair[0].get("plan") or {}).get("hypothesis", "")).strip() == suggestion), None)
    if suggested is None:
        warn_parent_mismatch()

    if eligible:
        item, row = suggested or eligible[0]
        plan = copy.deepcopy(item.get("plan") or {})
        plan["id"] = item["candidate_id"]
        if item.get("pilot_stop_after_step"):
            plan["pilot_stop_after_step"] = item["pilot_stop_after_step"]
        decision["outcome"] = "selected"
        decision["selected"] = {
            "candidate_id": item["candidate_id"],
            "queue_id": item.get("queue_id"),
            "timing_case_id": item.get("timing_case_id") or item.get("queue_id"),
            "slot": item.get("_slot", ""),
            "decision": row.get("decision"),
            "reason": row.get("reason"),
            "detail": row.get("detail", ""),
            "via": row.get("via") or row.get("decision"),
            "pilot": row.get("pilot"),
            "parent_suggested": suggested is not None,
            "plan": plan,
        }
        decision["exploration_slot_preserved"] = bool(
            item.get("_slot") == "exploration"
            or any(e.get("slot") == "exploration" and e.get("id") != item.get("queue_id") for e in entries)
            or not any(e.get("slot") == "exploration" for e in entries)
        )
        return decision

    # Nobody can start: distinguish why, and report the next review for deferred items.
    reasons = [row.get("reason") for row in skipped_rows]
    deferred = [row for row in skipped_rows if row.get("reason") == "wait"]
    expired = [row for row in skipped_rows if row.get("reason") == "expired_overdue"]
    reviews = [row.get("next_review") for row in deferred + expired if row.get("next_review")]
    if reviews:
        # A hand-off (`at` null, the deferral expired) sorts after every real review time.
        reviews.sort(key=lambda r: (r.get("at") is None, str(r.get("at") or "")))
        decision["next_review"] = dict(reviews[0])
        decision["next_review"]["waiting_candidates"] = [
            r.get("candidate_id") for r in deferred + expired if r.get("next_review")]

    has_external = any(
        isinstance(c, dict) and str(c.get("queue_id", "")).startswith("external:")
        for c in (mapping_doc.get("candidates") if isinstance(mapping_doc, dict) else []))
    if not entries and not has_external:
        decision["outcome"] = "no_candidate"
        decision["detail"] = "the real queue holds no active candidate"
    elif deferred:
        decision["outcome"] = "deferred_this_round"
        decision["detail"] = "%d candidate(s) deferred to next review" % len(deferred)
    elif expired:
        decision["outcome"] = "expired_requires_owner"
        decision["detail"] = "deferred item(s) expired; the fallback executor decides: " + "; ".join(
            str(row.get("detail", "")) for row in expired)
    elif mapping_gaps and all(row["reason"] == "missing_mapping" for row in skipped_rows):
        decision["outcome"] = "missing_mapping"
        decision["detail"] = "; ".join(mapping_gaps[:4])
    elif "offline_only" in reasons:
        decision["outcome"] = "offline_only"
        decision["detail"] = "no absolute token and cost caps: offline replay only, never dispatch a paid task"
    elif "budget_insufficient" in reasons:
        decision["outcome"] = "budget_insufficient"
        decision["detail"] = "; ".join(row.get("detail", "") for row in skipped_rows
                                        if row.get("reason") == "budget_insufficient")
    elif "authorization_required" in reasons or "deferral_awaiting_authorization" in reasons:
        decision["outcome"] = "authorization_required"
        decision["detail"] = "authorization required before reserving or dispatching"
    elif any(r in reasons for r in MISSING_EVIDENCE_REASONS):
        decision["outcome"] = "missing_evidence"
        decision["detail"] = "; ".join(
            "%s: %s" % (row.get("queue_id") or row.get("candidate_id"), row.get("detail", ""))
            for row in skipped_rows
            if row.get("reason") in MISSING_EVIDENCE_REASONS)
    else:
        decision["outcome"] = "no_eligible_candidate"
        decision["detail"] = ", ".join(
            "%s=%s" % (row.get("candidate_id") or row.get("queue_id"), row.get("reason"))
            for row in skipped_rows)
    return decision


def selftest(inputs):
    """Pure selection from a JSON input file (used by tests and offline replay)."""
    now = inputs.get("now")
    if not now:
        raise ValueError("inputs.now is required (RFC 3339 with offset)")
    reconcile = inputs.get("reconcile") or {}
    mapping_doc, gaps = (None, [])
    if inputs.get("mapping") is not None:
        mapping_doc = inputs["mapping"] if isinstance(inputs["mapping"], dict) else load_json(inputs["mapping"])
        gaps = validate_mapping(mapping_doc) if mapping_doc is not None else ["mapping: cannot read"]
    state_path = inputs.get("state_path")
    state_doc = load_deferral_state(state_path) if state_path else empty_deferral_state()
    decision = select(
        inputs.get("queue") or {},
        inputs.get("timing_error", ""),
        mapping_doc,
        gaps,
        inputs.get("round") or {},
        reconcile,
        inputs.get("pause") or {"paused": False},
        inputs.get("parent") or {},
        inputs.get("started") or {},
        state_doc,
        inputs.get("events") or [],
        now,
        model=inputs.get("model", "sonnet"),
        timing_cases=(
            inputs["timing_cases"] if inputs.get("timing_cases") is not None
            else explicit_case_ids(inputs["timing"]) if inputs.get("timing") is not None
            else None),
    )
    if state_path:
        save_deferral_state(state_path, state_doc)
    return decision


def main(argv=None):
    import argparse

    parser = argparse.ArgumentParser(description="RSI-015 timing policy: validate a mapping or run a selection")
    sub = parser.add_subparsers(dest="command", required=True)
    p_check = sub.add_parser("check-mapping", help="Validate a harness.rsi015.policy/v1 mapping")
    p_check.add_argument("--mapping", required=True)
    p_select = sub.add_parser("select", help="Run one selection from a JSON input (offline)")
    p_select.add_argument("--input", required=True)
    p_select.add_argument("--out", default="")
    args = parser.parse_args(argv)
    if args.command == "check-mapping":
        doc = load_json(args.mapping)
        gaps = validate_mapping(doc) if doc is not None else ["mapping: cannot read %s" % args.mapping]
        print(json.dumps({"ok": not gaps, "gaps": gaps}, indent=2, ensure_ascii=False))
        return 0 if not gaps else 1
    inputs = load_json(args.input)
    if not isinstance(inputs, dict):
        print("cannot read selection input %s" % args.input, file=sys.stderr)
        return 1
    decision = selftest(inputs)
    if args.out:
        write_json(args.out, decision)
    print(json.dumps(decision, indent=2, ensure_ascii=False))
    return 0


if __name__ == "__main__":
    sys.exit(main())

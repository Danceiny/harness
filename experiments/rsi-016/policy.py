#!/usr/bin/env python3
"""RSI-016 (#92): blind equal-budget comparison of the original selection policy and a policy
that may defer a candidate at selection time.

What is frozen here (written before the first run; the sha256 of protocol.json is recorded in
every result):

  * `timing_decide` mirrors `rust/src/evolve/timing.rs` (#86): compare save against delay +
    review in every declared unit, then apply the signal / latest-start / pilot / wait-plan
    order. It is cross-checked against the real binary on `experiments/rsi-013/timing.json`.
  * A deferred candidate gets a real RSI-014 deferral record (`experiments/rsi-014/clock.py`
    validate, schedule, can_afford_review, spend_micro): latest start = delivery/window minus
    implementation, reverify and rollback; review schedule = min(cadence, latest start, wait
    cap); expiry hands the item to the fallback executor, who starts with the current layout.
  * The local policy layer exists because issue #90 (RSI-015, the timing-policy switch in
    loop.py) is not merged into main at freeze time; `original-policy` is the switch-off path
    and `deferral-allowed` is the switch-on path. No product CLI is changed.
  * Every original candidate stays in the denominator and is metered: tokens, model cost,
    human minutes, wait minutes, reviews, failures, rework, maintenance. Unspent budget is
    listed separately and is never a gain. Unknown is recorded as {"unknown": reason}, never
    as 0. With no spend, gain per million tokens is not computable (never 0 or infinity).

Standard library Python only; no wall clock, no network, no model calls, no money.
"""
from __future__ import annotations

import hashlib
import heapq
import importlib.util
import json
import os
import tempfile
from datetime import timedelta
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO = HERE.parent.parent
PROTOCOL_PATH = HERE / "protocol.json"
CANDIDATES_PATH = HERE / "holdout" / "candidates.json"
ANSWERS_PATH = HERE / "holdout" / "answers.json"

STATUSES = ("on_time_qualified", "incomplete", "missed_window", "missed_deadline", "quality_drop")
UNITS = ("human_minutes", "tokens", "cost_usd")


def _load_rsi014_clock():
    path = HERE.parent / "rsi-014" / "clock.py"
    spec = importlib.util.spec_from_file_location("rsi016_rsi014_clock", path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


CLOCK = _load_rsi014_clock()


def load_json(path):
    return json.loads(Path(path).read_text(encoding="utf-8"))


def write_json(path, doc):
    path = Path(path)
    path.parent.mkdir(parents=True, exist_ok=True)
    payload = json.dumps(doc, indent=2, ensure_ascii=False) + "\n"
    # Write a sibling temp file and rename over the destination. Path.write_text
    # truncates in place, so a concurrent reader can see an empty or partial file
    # (cargo test runs rsi_016's suite and replay.sh together, and the replay
    # rewrites results/measurements.json).
    handle = tempfile.NamedTemporaryFile(
        "w", encoding="utf-8", dir=path.parent, prefix=f".{path.name}.", suffix=".tmp", delete=False
    )
    try:
        handle.write(payload)
        handle.close()
        os.replace(handle.name, path)
    except BaseException:
        try:
            handle.close()
        except OSError:
            pass
        try:
            os.unlink(handle.name)
        except OSError:
            pass
        raise


def load_protocol(path=None):
    return load_json(path or PROTOCOL_PATH)


def protocol_sha256(path=None):
    return hashlib.sha256(Path(path or PROTOCOL_PATH).read_bytes()).hexdigest()


def load_candidates(path=None):
    return load_json(path or CANDIDATES_PATH)


def load_answers(path=None):
    return load_json(path or ANSWERS_PATH)


def instant(value):
    return CLOCK.parse_instant(value)


def fmt(moment):
    return CLOCK.format_instant(moment)


def unknown(reason):
    return {"unknown": reason}


def is_unknown(value):
    return isinstance(value, dict) and isinstance(value.get("unknown"), str) and bool(value["unknown"].strip())


# --- the timing decision (mirrors rust/src/evolve/timing.rs) ---------------------------------


def timing_balance(costs):
    """save vs delay + review in every declared unit. Same rule as timing.rs `balance`."""
    result = "tie"
    for unit, cost in (costs or {}).items():
        if unit not in UNITS:
            raise ValueError(f"invalid unit {unit!r}")
        values = []
        for key in ("save", "delay", "review"):
            value = cost.get(key)
            if value is None or is_unknown(value):
                values = None
                break
            if isinstance(value, bool) or not isinstance(value, (int, float)) or value < 0:
                raise ValueError(f"{unit}.{key} must be a non-negative number or unknown")
            values.append(float(value))
        if values is None:
            result = "uncertain"
            continue
        save, delay, review = values
        paid = delay + review
        if abs(save - paid) <= 1e-12 * max(save, paid, 1.0):
            continue
        if result == "tie":
            result = "wait" if save > paid else "act"
        elif result == "wait" and save < paid:
            result = "uncertain"
        elif result == "act" and save > paid:
            result = "uncertain"
    return result


def timing_decide(case, now):
    """Return (decision, reason, next) for one timing case at instant `now`.

    Mirrors `Case::decide` in rust/src/evolve/timing.rs: risk signals first, then latest start,
    shared work, balance, pilot, wait plan, else owner review.
    """
    now = instant(now) if isinstance(now, str) else now
    signal = case.get("signal") or "none"
    if signal == "approval_gap":
        return "now", "approval information missing", "Recover the authoritative request before proceeding."
    if signal == "delivery_harm":
        return "now", "delivery is already impaired", "Contain the damage with a reversible step."
    if signal == "falsified":
        return "stop", "hypothesis falsified", "Keep the counterexample and stop promoting this claim."
    if signal == "no_demand":
        return "stop", "demand has disappeared", "Stop expanding and retain the evidence."
    latest = instant(case["latest_start"]) if case.get("latest_start") else None
    if latest is not None and now >= latest:
        fallback = (case.get("wait") or {}).get("fallback") or "Use the current delivery path."
        return "now", "latest start reached", fallback
    if signal == "unblocks_others":
        return "now", "one attempt unblocks others", "Fund one attempt and have a second worker check reuse."
    balance = timing_balance(case.get("costs") or {})
    if balance == "act":
        return "now", "delay and review outweigh savings", "Start with the smallest reversible step."
    pilot = case.get("pilot")
    if pilot:
        return (
            "pilot",
            "a bounded check could change the decision",
            f"{pilot['question']} Limit: {pilot['max_tokens']} tokens, {pilot['max_cost_micro']} micro-USD. "
            f"Stop if: {pilot['stop_if']}",
        )
    wait = case.get("wait")
    if balance == "wait" and wait and wait.get("review_at"):
        review_at = instant(wait["review_at"])
        if review_at > now and (latest is None or review_at <= latest):
            return (
                "wait",
                "savings exceed delay and review",
                f"{wait['owner']}: review on {wait['review_at']} or by {wait['trigger']}. Fallback: {wait['fallback']}",
            )
        return "owner_review", "review is overdue or after the latest start", f"Ask the owner to reassess. Proposed fallback: {wait['fallback']}"
    reason = {
        "uncertain": "unknown costs or conflicting units",
        "wait": "missing review plan",
    }.get(balance, "no demonstrated advantage")
    return "owner_review", reason, "Ask the owner for the missing evidence or tradeoff."


# --- deferral records built on the frozen RSI-014 clock ----------------------------------------


def effort_minutes(cand):
    effort = cand["effort_minutes"]
    return float(effort["implementation"] + effort["reverify"] + effort["rollback"])


def latest_start_for(cand):
    work = timedelta(minutes=effort_minutes(cand))
    latest = instant(cand["delivery_at"]) - work
    if cand.get("window_start_at"):
        latest = min(latest, instant(cand["window_start_at"]) - work)
    return latest


def build_deferral_record(cand, started_at, protocol):
    """A valid RSI-014 deferral record for one candidate; validate() must return no gaps."""
    wait = cand["wait_estimate"]
    effort = cand["effort_minutes"]
    commitment = {
        "delivery_at": cand["delivery_at"],
        "implementation_hours": effort["implementation"] / 60.0,
        "reverify_hours": effort["reverify"] / 60.0,
        "rollback_hours": effort["rollback"] / 60.0,
    }
    if cand.get("window_start_at"):
        commitment["window_start_at"] = cand["window_start_at"]
    review = wait["review"]
    per_review = int(round(float(review["cost_usd"]) * 1_000_000))
    max_reviews = int(review["max_reviews"])
    record = {
        "schema": "harness.rsi014.deferral/v1",
        "id": f"D-rsi016-{cand['id']}",
        "org": "rsi-016",
        "candidate_id": cand["id"],
        "hypothesis_version": "v1",
        "owner": cand["owner"],
        "started_at": fmt(started_at),
        "waiting_for": cand.get("waiting_for") or "no external signal",
        "trigger": cand.get("trigger") or "no trigger",
        "next_review_at": fmt(started_at),
        "wait_cap_at": protocol["observation_deadline"]["ends_at"],
        "cadence_days": float(review["interval_minutes"]) / 1440.0,
        "review_budget": {
            "max_reviews": max_reviews,
            "max_cost_micro": max_reviews * per_review,
            "per_review_micro": per_review,
            "wait_per_hour_micro": 0,
        },
        "fallback": cand["fallback"],
        "fallback_executor": cand["fallback_executor"],
        "commitment": commitment,
    }
    raw = CLOCK._schedule(record)
    first = min(started_at + timedelta(minutes=float(review["interval_minutes"])), raw["review_bound_at"])
    record["next_review_at"] = fmt(first)
    gaps = CLOCK.validate(record)
    if gaps:
        raise ValueError(f"{cand['id']}: invalid deferral record: {gaps}")
    return record


def candidate_timing_case(cand, record, now):
    """The rsi-013 timing case shape for a holdout candidate (for timing_decide)."""
    wait = cand.get("wait_estimate")
    costs = {}
    if wait:
        save, delay, review = wait["save"], wait["delay"], wait["review"]
        costs = {
            "human_minutes": {
                "save": save["human_minutes"], "delay": delay["human_minutes"], "review": review["human_minutes"],
                "basis": "frozen wait estimate",
            },
            "tokens": {"save": save["tokens"], "delay": 0, "review": review["tokens"], "basis": "frozen wait estimate"},
            "cost_usd": {"save": save["cost_usd"], "delay": 0, "review": review["cost_usd"], "basis": "frozen wait estimate"},
        }
    auth = cand.get("authorization") or {}
    case = {
        "id": cand["id"],
        "version": "v1",
        "hypothesis": cand["hypothesis"],
        "evidence": [f"holdout:{cand['id']}"],
        "reconsider_if": "the wait estimate changes or the trigger is falsified",
        "authorization": auth.get("status", "unknown"),
        "signal": "none",
        "latest_start": CLOCK.schedule(record)["latest_start_at"] if record else fmt(latest_start_for(cand)),
        "costs": costs,
    }
    if wait:
        case["wait"] = {
            "owner": cand["owner"],
            "trigger": cand["trigger"],
            "review_at": record["next_review_at"],
            "fallback": cand["fallback"],
        }
    return case


def decide_for_candidate(cand, at, protocol):
    """What the deferral-allowed policy does with a candidate at instant `at`."""
    if not cand.get("wait_estimate") or (cand.get("wait_signal") in (None, "", "none")):
        return {"decision": "owner_review", "reason": "no demonstrated advantage (no wait plan or no external signal)"}
    record = build_deferral_record(cand, at, protocol)
    case = candidate_timing_case(cand, record, at)
    decision, reason, action = timing_decide(case, at)
    return {"decision": decision, "reason": reason, "action": action, "record": record}


# --- metering -----------------------------------------------------------------------------------


def gain_per_million_tokens(deliveries, tokens):
    """On-time qualified deliveries per million tokens; never 0 or infinity when there is no spend."""
    if tokens is None or is_unknown(tokens):
        return {"status": "not_computable", "reason": "token count is unknown (not zero)"}
    if tokens == 0:
        return {"status": "not_computable", "reason": "no tokens spent; gain per million tokens is undefined (not zero, not infinity)"}
    if deliveries is None or is_unknown(deliveries):
        return {"status": "not_computable", "reason": "delivery count is unknown (not zero)"}
    return {"status": "computed", "value": round(deliveries / (tokens / 1_000_000), 6), "unit": "on-time qualified deliveries per million tokens"}


def _sum_field(rows, field):
    total = 0
    for row in rows:
        value = row.get(field)
        if value is None or is_unknown(value):
            reason = value.get("unknown") if is_unknown(value) else "missing"
            return unknown(f"at least one candidate has an unknown {field}: {reason}")
        total += value
    return total


def summarize_arm(rows, candidates_total, protocol, *, arm_id, provenance="synthetic", counterfactual_verifiable=True):
    budget = protocol["budget"]
    rate = protocol["minimum_meaningful_improvement"]["total_cost"]["human_minute_rate_usd"]
    counts = {status: 0 for status in STATUSES}
    for row in rows:
        counts[row["status"]] = counts.get(row["status"], 0) + 1
    fields = ("tokens", "cost_usd", "human_minutes", "wait_minutes", "reviews", "failures", "rework_minutes", "maintenance_minutes")
    totals = {field: _sum_field(rows, field) for field in fields}
    if all(not is_unknown(totals[f]) for f in ("cost_usd", "human_minutes")):
        total_cost = round(totals["cost_usd"] + totals["human_minutes"] * rate, 6)
    else:
        total_cost = unknown("model cost or human minutes is unknown")
    totals["total_cost_usd"] = total_cost
    unspent = {}
    for key, spent_key, cap in (
        ("tokens", "tokens", budget["per_arm_tokens"]),
        ("model_cost_usd", "cost_usd", budget["per_arm_model_usd"]),
        ("human_minutes", "human_minutes", budget["per_arm_human_minutes"]),
    ):
        spent = totals[spent_key]
        unspent[key] = unknown(f"{spent_key} is unknown") if is_unknown(spent) else round(cap - spent, 6)
    finishes = [row.get("finished_at") for row in rows if row.get("finished_at")]
    if finishes:
        last = max(instant(f) for f in finishes)
        elapsed = (last - instant(protocol["observation_deadline"]["starts_at"])).total_seconds() / 60.0
        unspent["calendar_minutes"] = round(budget["calendar_days"] * 1440.0 - elapsed, 2)
    else:
        unspent["calendar_minutes"] = round(budget["calendar_days"] * 1440.0, 2)
    deliveries = counts["on_time_qualified"]
    return {
        "arm": arm_id,
        "candidates_total": candidates_total,
        "on_time_qualified": deliveries,
        "status_counts": counts,
        "status_lists": {status: [row["candidate_id"] for row in rows if row["status"] == status] for status in STATUSES},
        "tokens": totals["tokens"],
        "cost_usd": totals["cost_usd"],
        "human_minutes": totals["human_minutes"],
        "total_cost_usd": totals["total_cost_usd"],
        "wait_minutes": totals["wait_minutes"],
        "reviews": totals["reviews"],
        "failures": totals["failures"],
        "rework_minutes": totals["rework_minutes"],
        "maintenance_minutes": totals["maintenance_minutes"],
        "unspent_budget": unspent,
        "unspent_budget_note": "listed separately; never counted as realized gain",
        "gain_per_million_tokens": gain_per_million_tokens(deliveries, totals["tokens"]),
        "authorization_lost": sum(1 for row in rows if row.get("authorization_preserved") is False),
        "quality_passed": _sum_field(rows, "quality_passed"),
        "quality_total": _sum_field(rows, "quality_total"),
        "data_provenance": provenance,
        "counterfactual_verifiable": bool(counterfactual_verifiable),
        "per_candidate": rows,
    }


def _finalize_unstarted(cid, cand, at, protocol, status, decision, reason, wait_started_at=None):
    return {
        "candidate_id": cid,
        "rank": cand["rank"],
        "status": status,
        "decision": decision,
        "reason": reason,
        "started_at": None,
        "finished_at": None,
        "tokens": 0,
        "cost_usd": 0.0,
        "human_minutes": 0.0,
        "total_cost_usd": 0.0,
        "wait_minutes": round((at - wait_started_at).total_seconds() / 60.0, 2) if wait_started_at else 0.0,
        "wait_tokens": 0,
        "wait_cost_usd": 0.0,
        "wait_human_minutes": 0.0,
        "reviews": 0,
        "failures": 0,
        "rework_minutes": 0,
        "maintenance_minutes": 0,
        "base_human_minutes": 0,
        "delay_human_minutes": 0,
        "review_human_minutes": 0,
        "predicted_wait": None,
        "authorization_preserved": True,
        "pending_approval_id": (cand.get("authorization") or {}).get("pending_approval_id"),
        "quality_passed": 0,
        "quality_total": len(cand.get("quality_checks") or []) or 1,
    }


def simulate_arm(arm, candidates_doc, answers_doc, protocol, *, arm_id=None, wait_all=False, missing_answers=()):
    """Run one arm over the frozen batch, disclosing answers only at or before the decision time."""
    candidates = sorted(candidates_doc["candidates"], key=lambda c: c["rank"])
    by_id = {c["id"]: c for c in candidates}
    answers = answers_doc["candidates"]
    missing = set(missing_answers)
    start = instant(protocol["observation_deadline"]["starts_at"])
    deadline = instant(protocol["observation_deadline"]["ends_at"])
    rate = protocol["minimum_meaningful_improvement"]["total_cost"]["human_minute_rate_usd"]
    name = arm_id or arm
    is_original = arm == "original-policy"
    budget = protocol["budget"]

    worker_free = start
    pending = [c["id"] for c in candidates]
    ready = []
    deferred = {}
    started = {}
    timeline = []
    heap = []
    seq = 0
    known_trigger = {}

    def push(at, kind, cid=None, payload=None):
        nonlocal seq
        seq += 1
        heapq.heappush(heap, (at, seq, kind, cid, payload or {}))

    def log(at, kind, **fields):
        row = {"at": fmt(at), "kind": kind}
        row.update(fields)
        timeline.append(row)

    push(start, "select")
    for cid, ans in answers.items():
        for ev in ans.get("events") or []:
            push(instant(ev["at"]), "answer", cid, ev)

    def schedule_next(st, at):
        rec = st["record"]
        review = by_id[st["candidate"]]["wait_estimate"]["review"]
        interval = timedelta(minutes=float(review["interval_minutes"]))
        raw = CLOCK._schedule(rec)
        latest = raw["latest_start_at"]
        cap = instant(rec["wait_cap_at"])
        nxt = at + interval
        if latest is not None:
            nxt = min(nxt, latest)
        nxt = min(nxt, cap)
        rec["next_review_at"] = fmt(nxt)
        return nxt

    def expire(st, at, reasons):
        st["state"] = "expired_overdue"
        st["expired_reasons"] = list(reasons)
        ready.append((st["rank"], st["candidate"], "start", "expired: " + ", ".join(reasons)))
        log(at, "expired", candidate=st["candidate"], reasons=list(reasons))

    def apply_review(st, at, trigger_met):
        rec = st["record"]
        rec["reviews_used"] = st["reviews_used"]
        if not CLOCK.can_afford_review(rec, fmt(at)):
            reasons = ["review_allowance_exhausted"]
            if st["reviews_used"] < int(rec["review_budget"]["max_reviews"]):
                reasons = ["review_budget_exhausted"]
            expire(st, at, reasons)
            return
        review = by_id[st["candidate"]]["wait_estimate"]["review"]
        st["reviews_used"] += 1
        st["review_human"] += review["human_minutes"]
        st["review_tokens"] += review["tokens"]
        st["review_cost"] += review["cost_usd"]
        rec["reviews_used"] = st["reviews_used"]
        log(at, "review", candidate=st["candidate"], trigger_met=bool(trigger_met), reviews_used=st["reviews_used"])
        if trigger_met:
            st["state"] = "trigger_met"
            ready.append((st["rank"], st["candidate"], "triggered", "trigger met"))
            return
        raw = CLOCK._schedule(rec)
        latest = raw["latest_start_at"]
        cap = instant(rec["wait_cap_at"])
        if (latest is not None and at >= latest) or at >= cap:
            expire(st, at, ["latest_start_reached"] if latest is not None and at >= latest else ["wait_cap_reached"])
            return
        nxt = schedule_next(st, at)
        push(nxt, "review", st["candidate"])

    def defer_candidate(cid, at):
        cand = by_id[cid]
        if wait_all:
            deferred[cid] = {
                "candidate": cid, "rank": cand["rank"], "state": "waiting_all", "reviews_used": 0,
                "trigger_met": False, "wait_started_at": at, "review_human": 0.0, "review_tokens": 0,
                "review_cost": 0.0, "delay_human": 0.0, "record": None,
            }
            log(at, "deferred_wait_all", candidate=cid)
            return
        record = build_deferral_record(cand, at, protocol)
        deferred[cid] = {
            "candidate": cid, "rank": cand["rank"], "state": "strategic_wait", "reviews_used": 0,
            "trigger_met": False, "wait_started_at": at, "review_human": 0.0, "review_tokens": 0,
            "review_cost": 0.0, "delay_human": float(cand["wait_estimate"]["delay"]["human_minutes"]),
            "record": record,
        }
        push(instant(record["next_review_at"]), "review", cid)
        log(
            at, "deferred", candidate=cid, next_review_at=record["next_review_at"],
            latest_start=CLOCK.schedule(record)["latest_start_at"], wait_signal=cand.get("wait_signal"),
        )

    def start_candidate(cid, at, outcome_kind, reason):
        nonlocal worker_free
        cand = by_id[cid]
        at = max(at, worker_free)
        st = deferred.pop(cid, None)
        if at > deadline:
            started[cid] = _finalize_unstarted(cid, cand, at, protocol, "incomplete", "not_started", "observation deadline reached", st["wait_started_at"] if st else None)
            return
        if cid in missing:
            started[cid] = _finalize_unstarted(cid, cand, at, protocol, "incomplete", "unknown", "no answer disclosed for this candidate", st["wait_started_at"] if st else None)
            for field in ("tokens", "cost_usd", "human_minutes", "total_cost_usd"):
                started[cid][field] = unknown("no answer disclosed before the observation deadline")
            started[cid]["quality_passed"] = unknown("no answer disclosed")
            started[cid]["quality_total"] = len(cand.get("quality_checks") or []) or 1
            worker_free = at + timedelta(minutes=effort_minutes(cand))
            log(at, "started_unknown", candidate=cid)
            push(worker_free, "worker_free")
            return
        ans = answers[cid][outcome_kind]
        duration = timedelta(minutes=effort_minutes(cand))
        finish = at + duration
        window_start = cand.get("window_start_at")
        if st and st.get("record"):
            window_start = st["record"]["commitment"].get("window_start_at") or window_start
        delivery = instant(cand["delivery_at"])
        if ans.get("quality_passed", 0) < ans.get("quality_total", 1):
            status = "quality_drop"
        elif finish > delivery:
            status = "missed_deadline"
        elif window_start and finish > instant(window_start):
            status = "missed_window"
        else:
            status = "on_time_qualified"
        reviews = st["reviews_used"] if st else 0
        wait_minutes = (at - st["wait_started_at"]).total_seconds() / 60.0 if st else 0.0
        delay_human = st["delay_human"] if st else 0.0
        review_human = st["review_human"] if st else 0.0
        review_tokens = st["review_tokens"] if st else 0
        review_cost = st["review_cost"] if st else 0.0
        base_human = ans["human_minutes"] + ans["rework_minutes"] + ans["maintenance_minutes"]
        human = base_human + delay_human + review_human
        tokens = ans["tokens"] + review_tokens
        model_cost = ans["cost_usd"] + review_cost
        wait_est = cand.get("wait_estimate")
        predicted_wait = None
        if wait_est:
            predicted_wait = {
                "human_minutes": float(wait_est["delay"]["human_minutes"]) + float(wait_est["review"]["human_minutes"]),
                "tokens": int(wait_est["review"]["tokens"]),
                "cost_usd": float(wait_est["review"]["cost_usd"]),
                "max_reviews": int(wait_est["review"]["max_reviews"]),
                "interval_minutes": float(wait_est["review"]["interval_minutes"]),
            }
        row = {
            "candidate_id": cid,
            "rank": cand["rank"],
            "status": status,
            "decision": outcome_kind if not st else ("deferred_triggered" if outcome_kind == "triggered" else "deferred_fallback"),
            "reason": reason,
            "started_at": fmt(at),
            "finished_at": fmt(finish),
            "tokens": int(tokens),
            "cost_usd": round(model_cost, 6),
            "human_minutes": round(human, 2),
            "total_cost_usd": round(model_cost + human * rate, 6),
            "wait_minutes": round(wait_minutes, 2),
            "wait_tokens": int(review_tokens),
            "wait_cost_usd": round(review_cost, 6),
            "wait_human_minutes": round(delay_human + review_human, 2),
            "reviews": reviews,
            "failures": int(ans.get("failures", 0)),
            "rework_minutes": ans["rework_minutes"],
            "maintenance_minutes": ans["maintenance_minutes"],
            "base_human_minutes": ans["human_minutes"],
            "delay_human_minutes": delay_human,
            "review_human_minutes": review_human,
            "predicted_wait": predicted_wait,
            "authorization_preserved": bool(ans.get("authorization_preserved", True)),
            "pending_approval_id": (cand.get("authorization") or {}).get("pending_approval_id"),
            "quality_passed": ans.get("quality_passed"),
            "quality_total": ans.get("quality_total"),
        }
        started[cid] = row
        worker_free = finish
        log(at, "started", candidate=cid, outcome=outcome_kind, status=status, finish=fmt(finish), reason=reason)
        for dep in candidates:
            if dep.get("predecessor_id") == cid and dep["id"] in deferred and deferred[dep["id"]]["state"] == "strategic_wait":
                push(finish, "answer", dep["id"], {
                    "at": fmt(finish), "kind": "predecessor_delivered", "trigger_met": True,
                    "detail": f"predecessor {cid} delivered",
                })
        push(finish, "worker_free")

    def drain(at):
        nonlocal worker_free
        while at >= worker_free:
            if ready:
                ready.sort(key=lambda item: (item[0], item[1]))
                _, cid, outcome_kind, reason = ready.pop(0)
                start_candidate(cid, at, outcome_kind, reason)
                return
            while pending:
                cid = pending[0]
                cand = by_id[cid]
                ev = known_trigger.get(cid)
                if ev and ev.get("trigger_met"):
                    pending.pop(0)
                    start_candidate(cid, at, "triggered", "trigger already met before selection")
                    return
                if is_original:
                    pending.pop(0)
                    start_candidate(cid, at, "start", "original policy: start immediately")
                    return
                if wait_all:
                    pending.pop(0)
                    defer_candidate(cid, at)
                    continue
                decision = decide_for_candidate(cand, at, protocol)
                if decision["decision"] == "wait":
                    pending.pop(0)
                    defer_candidate(cid, at)
                    continue
                pending.pop(0)
                start_candidate(cid, at, "start", f"{decision['decision']}: {decision['reason']}")
                return
            return

    while heap:
        at, _, kind, cid, payload = heapq.heappop(heap)
        if at > deadline:
            break
        if kind == "select":
            drain(at)
        elif kind == "worker_free":
            drain(at)
        elif kind == "answer":
            if cid in started:
                log(at, "answer_ignored", candidate=cid, reason="already started")
            elif cid not in deferred:
                known_trigger[cid] = payload
                log(at, "answer_before_selection", candidate=cid, trigger_met=bool(payload.get("trigger_met")))
            else:
                st = deferred[cid]
                if st["state"] != "strategic_wait":
                    log(at, "answer_ignored", candidate=cid, reason="not waiting")
                else:
                    if not payload.get("trigger_met") and payload.get("new_window_start_at"):
                        st["record"]["commitment"]["window_start_at"] = payload["new_window_start_at"]
                        log(at, "window_moved_earlier", candidate=cid, new_window_start_at=payload["new_window_start_at"])
                    apply_review(st, at, trigger_met=bool(payload.get("trigger_met")))
                    drain(at)
        elif kind == "review":
            st = deferred.get(cid)
            if not st or st["state"] != "strategic_wait":
                continue
            if instant(st["record"]["next_review_at"]) != at:
                continue
            apply_review(st, at, trigger_met=False)
            drain(at)

    # Finalize everything that never started.
    for cid in pending + list(deferred):
        cand = by_id[cid]
        st = deferred.get(cid)
        if st and st["state"] == "waiting_all":
            status = "missed_window" if cand.get("window_start_at") and instant(cand["window_start_at"]) <= deadline else "missed_deadline"
            started[cid] = _finalize_unstarted(cid, cand, deadline, protocol, status, "wait_all_expired", "waited to expiry without starting", st["wait_started_at"])
        elif st:
            status = "missed_window" if cand.get("window_start_at") and instant(cand["window_start_at"]) <= deadline else "missed_deadline"
            started[cid] = _finalize_unstarted(cid, cand, deadline, protocol, status, "deferred_unstarted", "still deferred at the observation deadline", st["wait_started_at"])
        else:
            started[cid] = _finalize_unstarted(cid, cand, deadline, protocol, "incomplete", "not_selected", "not selected before the observation deadline")

    rows = [started[c["id"]] for c in candidates]
    summary = summarize_arm(rows, len(candidates), protocol, arm_id=name, provenance="synthetic", counterfactual_verifiable=True)
    summary["timeline"] = timeline
    return summary


def run_control(candidates_doc, answers_doc, protocol):
    """Same-policy control: run original-policy twice; any difference is metering bias."""
    a = simulate_arm("original-policy", candidates_doc, answers_doc, protocol, arm_id="control-original-a")
    b = simulate_arm("original-policy", candidates_doc, answers_doc, protocol, arm_id="control-original-b")
    fields = ("tokens", "cost_usd", "human_minutes", "total_cost_usd", "wait_minutes", "reviews", "failures", "on_time_qualified")
    bias = {field: round((a[field] if not is_unknown(a[field]) else 0) - (b[field] if not is_unknown(b[field]) else 0), 6) for field in fields}
    per_candidate_bias = []
    for ra, rb in zip(a["per_candidate"], b["per_candidate"]):
        if ra != rb:
            per_candidate_bias.append(ra["candidate_id"])
    ok = all(value == 0 for value in bias.values()) and not per_candidate_bias
    return {
        "schema": "harness.rsi016.control/v1",
        "arm": "original-policy",
        "a": {k: a[k] for k in ("on_time_qualified", "tokens", "cost_usd", "human_minutes", "total_cost_usd", "wait_minutes", "reviews", "failures")},
        "b": {k: b[k] for k in ("on_time_qualified", "tokens", "cost_usd", "human_minutes", "total_cost_usd", "wait_minutes", "reviews", "failures")},
        "bias": bias,
        "per_candidate_bias": per_candidate_bias,
        "ok": ok,
    }

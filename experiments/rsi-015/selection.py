#!/usr/bin/env python3
"""RSI-015 (#90): skip deferred candidates before any token is reserved.

The timing policy sits between `step_select` and `step_candidate` in the RSI-005 loop:
before a candidate is built, reserved or sent to a paid call, the policy checks the #86
decision (`evolve queue --timing`), the #88 deferral state (`engine.py` / `clock.py`),
authorization, budget and human pause, and the parent round's next hypothesis. A missing
mapping or missing key evidence refuses the dispatch with the reason named; it is never
let through by default. When the first-ranked candidate is deferred, the next eligible
mapped candidate is chosen; an exploration pick stays in the running and can be chosen.

Stop reasons stay distinct: `deferred`, `no_candidate`, `budget`, `manual_pause`
(and `refused` for missing mapping / missing key evidence).
Waiting never holds a worker, never reserves balance and never spends an experiment
opportunity.

Standard library Python only. No wall clock, no network, no model calls; every instant is
supplied by the caller (`--now`) or by a sampled file.
"""
from __future__ import annotations

import json
import os
import subprocess
import sys
from datetime import datetime, timezone
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO = HERE.parent.parent
sys.path.insert(0, str(REPO / "experiments" / "rsi-014"))

import clock as deferral_clock  # noqa: E402
import engine as deferral_engine  # noqa: E402

SELECTION_SCHEMA = "harness.rsi015.selection/v1"
MAPPING_SCHEMA = "harness.rsi015.mapping/v1"
PILOT_LEDGER_SCHEMA = "harness.rsi015.pilot-ledger/v1"

STOP_DEFERRED = "deferred"
STOP_NO_CANDIDATE = "no_candidate"
STOP_BUDGET = "budget"
STOP_MANUAL_PAUSE = "manual_pause"
STOP_REFUSED = "refused"

# Skip reasons that mean "key evidence or a registration is missing": a dispatch with no other
# eligible candidate is refused, never let through by default.
REFUSING_SKIPS = ("missing_evidence", "pilot_unregistered", "pilot_invalid")

# #88 deferral states in which a candidate waits for a later review.
DEFERRED_STATES = ("strategic_wait", "manual_pause", "awaiting_authorization", "recheck_due")
EXPIRED_STATES = ("expired_overdue", "expired_fallback", "expired_stop")

DEFAULT_MAX_PILOT_ATTEMPTS = 2  # first try + one retry; the answer or the limit stops it


def now_iso(moment=None):
    if moment is None:
        return datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
    if isinstance(moment, str):
        return deferral_clock.format_instant(deferral_clock.parse_instant(moment))
    return deferral_clock.format_instant(moment)


def read_json(path, default=None):
    try:
        return json.loads(Path(path).read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return default


def write_json(path, value):
    path = Path(path)
    path.parent.mkdir(parents=True, exist_ok=True)
    tmp = path.with_name(f"{path.name}.tmp-{os.getpid()}")
    tmp.write_text(json.dumps(value, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    os.replace(tmp, path)


def append_jsonl(path, value):
    path = Path(path)
    path.parent.mkdir(parents=True, exist_ok=True)
    with path.open("a", encoding="utf-8") as handle:
        handle.write(json.dumps(value, ensure_ascii=False) + "\n")


def harness_env(home, now, fake_home=None):
    env = dict(os.environ)
    env["HARNESS_HOME"] = str(home)
    env["HOME"] = str(fake_home) if fake_home else str(Path(home).parent / "fakehome")
    env["HARNESS_NOW"] = now_iso(now)
    return env


def run_harness_json(binary, home, repo, args, now, fake_home=None, timeout=120):
    """Run a read-only harness command and parse its JSON output: (doc, problem)."""
    if not binary or not Path(binary).is_file():
        return None, f"harness binary not found at {binary!r}"
    proc = subprocess.run(
        [str(binary), *[str(a) for a in args]],
        cwd=str(repo), env=harness_env(home, now, fake_home), text=True, capture_output=True, timeout=timeout,
    )
    if proc.returncode != 0:
        detail = (proc.stderr or proc.stdout).strip()
        return None, f"harness {' '.join(str(a) for a in args[:2])} failed (exit {proc.returncode}): {detail[:300]}"
    try:
        return json.loads(proc.stdout) if proc.stdout.strip() else {}, ""
    except ValueError as error:
        return None, f"harness {' '.join(str(a) for a in args[:2])} printed no JSON: {error}"


# --- mapping ------------------------------------------------------------------------------------


def load_mapping(path):
    doc = read_json(path)
    if not isinstance(doc, dict) or doc.get("schema") != MAPPING_SCHEMA:
        return {"ok": False, "error": f"mapping {path} is missing or has an unexpected schema",
                "by_queue_id": {}, "rows": []}
    by_queue_id = {}
    rows = []
    problems = []
    seen_candidates = set()
    for role, key in (("candidate", "candidates"), ("pilot", "pilots")):
        for raw in doc.get(key) or []:
            if not isinstance(raw, dict):
                problems.append(f"mapping {key} row is not an object")
                continue
            row = dict(raw)
            row["role"] = role
            qid = row.get("queue_id")
            cid = row.get("candidate_id")
            if not qid or not cid:
                problems.append(f"mapping {key} row lacks queue_id or candidate_id")
                continue
            if qid in by_queue_id:
                problems.append(f"duplicate mapping for queue id {qid}")
                continue
            if cid in seen_candidates:
                problems.append(f"duplicate mapping for candidate id {cid}")
                continue
            seen_candidates.add(cid)
            by_queue_id[qid] = row
            rows.append(row)
    return {"ok": not problems, "error": "; ".join(problems), "by_queue_id": by_queue_id,
            "rows": rows, "doc": doc}


# --- the real queue and #86 timing decisions -----------------------------------------------------


def queue_order(binary, home, repo, now, fake_home=None):
    """The real queue view: ranked first, then exploration picks (the exploration slot stays in)."""
    doc, problem = run_harness_json(binary, home, repo, ["evolve", "queue", "--json"], now, fake_home)
    if problem:
        return [], problem
    ordered = []
    for bucket in ("ranked", "exploration"):
        for entry in doc.get(bucket) or []:
            if isinstance(entry, dict) and entry.get("id"):
                ordered.append({
                    "queue_id": entry["id"], "queue_kind": bucket,
                    "queue_kind_field": entry.get("kind"),
                    "hypothesis": (entry.get("plan") or {}).get("hypothesis"),
                    "score": entry.get("score"),
                    "repeat": (entry.get("plan") or {}).get("repeat"),
                })
    return ordered, ""


def load_timing_cases(timing_file):
    """The #86 timing file's own case ids: an entry the file does not name was never advised."""
    doc = read_json(timing_file)
    if not isinstance(doc, dict) or not isinstance(doc.get("cases"), list):
        return None, f"timing file {timing_file} is missing or not a readable #86 timing input"
    ids = set()
    for case in doc.get("cases") or []:
        if isinstance(case, dict) and case.get("id"):
            ids.add(case["id"])
    return ids, ""


def run_timing(binary, home, repo, timing_file, now, fake_home=None):
    """Ask the real `harness evolve queue --timing FILE --json` for its #86 decisions at `now`."""
    doc, problem = run_harness_json(
        binary, home, repo, ["evolve", "queue", "--timing", str(timing_file), "--json"], now, fake_home)
    if problem:
        return {}, problem
    decisions = {}
    for entry in ((doc.get("timing") or {}).get("decisions") or []):
        if isinstance(entry, dict) and entry.get("id"):
            decisions[entry["id"]] = entry
    return decisions, ""


# --- #88 deferral state -------------------------------------------------------------------------


def world_state(world, now=None):
    """Replay the world's events up to `now` against its deferrals (#88 engine, read-only).

    An event after `now` has not happened yet and is not applied: the trigger state is the
    state at the schedule's instant, not at the file's last event.
    """
    if not isinstance(world, dict):
        return None
    events = sorted((e for e in (world.get("events") or []) if isinstance(e, dict)),
                    key=lambda e: str(e.get("at", "")))
    cutoff = deferral_clock.parse_instant(now_iso(now)) if now is not None else None
    state = deferral_engine.initial_state({"deferrals": world.get("deferrals") or [], "org": world.get("org", "")})
    for event in events:
        if cutoff is not None:
            try:
                if deferral_clock.parse_instant(event.get("at", "")) > cutoff:
                    continue
            except ValueError as error:
                return {"error": f"deferral world event {event.get('event_id', '?')}: {error}"}
        try:
            state["journal"].append(deferral_engine.apply_event(state, event))
        except ValueError as error:
            return {"error": f"deferral world event {event.get('event_id', '?')}: {error}"}
    return state


def deferral_status(state, deferral_id, queue_id, now):
    """The #88 state of one deferral at `now`: (row, problem). Every gap is a problem, not a pass."""
    if state is None:
        return None, "deferral world is missing or unreadable"
    if state.get("error"):
        return None, state["error"]
    live = state.get("deferrals", {}).get(deferral_id)
    if live is None:
        return None, f"no deferral record {deferral_id!r} in the world"
    if live.get("refused"):
        return None, f"deferral {deferral_id!r} is refused: {'; '.join(live.get('gaps', []))}"
    record = live["record"]
    if record.get("candidate_id") != queue_id:
        return None, (f"deferral {deferral_id!r} binds candidate {record.get('candidate_id')!r}, "
                      f"not queue id {queue_id!r} (missing evidence)")
    status = deferral_clock.status_at(record, now_iso(now))
    schedule = status["schedule"]
    return {
        "deferral_id": deferral_id,
        "state": status["state"],
        "expired": status["expired"],
        "expired_reasons": status["expired_reasons"],
        "cost_spent_micro": status.get("cost_spent_micro", 0),
        "next_review_at": schedule.get("planned_review_at"),
        "wait_cap_at": schedule.get("wait_cap_at"),
        "latest_start_at": schedule.get("latest_start_at"),
        "owner": record.get("owner"),
        "trigger": record.get("trigger"),
        "fallback": record.get("fallback"),
        "fallback_executor": record.get("fallback_executor"),
        "waiting_for": record.get("waiting_for"),
        "reviews_used": record.get("reviews_used", 0),
    }, ""


# --- budget: the real ledger, read-only ---------------------------------------------------------


def ensure_economics_round(binary, home, repo, econ_round_id, round_budget, now, fake_home=None):
    """Make sure the candidate's economics round exists; returns (ok, problem).

    A round with absolute token AND cost caps is created capped; a round without them is
    created uncapped (replay-only) — the real binary then refuses to reserve against it.
    """
    doc, problem = run_harness_json(
        binary, home, repo, ["economics", "round", "--id", econ_round_id, "--json"], now, fake_home)
    if problem == "" and isinstance(doc, dict) and doc.get("id") == econ_round_id:
        return True, ""
    caps = round_budget if isinstance(round_budget, dict) else {}
    tokens = caps.get("tokens")
    cost_usd = caps.get("cost_usd")
    uncapped = bool(caps.get("uncapped")) or not tokens or not cost_usd
    args = ["economics", "round", "--id", econ_round_id]
    if uncapped:
        args.append("--uncapped")
    else:
        args += ["--tokens", str(tokens), "--cost", str(cost_usd)]
    args.append("--json")
    doc, problem = run_harness_json(binary, home, repo, args, now, fake_home)
    if problem:
        return False, f"cannot create economics round {econ_round_id!r}: {problem}"
    return True, ""


def probe_budget(binary, home, repo, econ_round_id, round_budget, reserve_tokens, call_id, run_id,
                 candidate_id, model, now, fake_home=None, create_round=False):
    """Ask the real ledger whether the next reservation fits (`reserve --no-write`).

    Returns {"ok": bool, "kind": "ok"|"over_budget"|"replay_only"|"error", "detail": str}.
    A call that is already held is fine to resume: the reservation is reused, never taken twice.
    Read-only by default: a round that does not exist is not created (no absolute cap -> replay-only).
    """
    if not Path(binary).is_file():
        return {"ok": False, "kind": "error", "detail": f"harness binary not found at {binary!r}"}
    if create_round:
        ok, problem = ensure_economics_round(binary, home, repo, econ_round_id, round_budget, now, fake_home)
        if not ok:
            return {"ok": False, "kind": "error", "detail": problem}
    else:
        doc, problem = run_harness_json(
            binary, home, repo, ["economics", "round", "--id", econ_round_id, "--json"], now, fake_home)
        if problem:
            return {"ok": False, "kind": "replay_only",
                    "detail": f"economics round {econ_round_id!r} does not exist: no absolute token and cost cap, replay-only"}
        if not doc.get("capped", False) or (doc.get("token_cap") is None and doc.get("cost_ceiling_micro") is None):
            return {"ok": False, "kind": "replay_only",
                    "detail": f"round {econ_round_id!r} has no absolute token and cost cap: replay-only, nothing is dispatched"}
    proc = subprocess.run(
        [str(binary), "economics", "reserve", "--round", econ_round_id, "--session", "rsi",
         "--call", str(call_id), "--run", str(run_id), "--candidate", str(candidate_id),
         "--model", str(model or "sonnet"), "--tokens", str(int(reserve_tokens)), "--no-write", "--json"],
        cwd=str(repo), env=harness_env(home, now, fake_home), text=True, capture_output=True, timeout=120,
    )
    try:
        doc = json.loads(proc.stdout) if proc.stdout.strip() else {}
    except ValueError:
        doc = {}
    if doc.get("ok") or doc.get("reason") in ("would_reserve", "already_reserved", "already_settled"):
        return {"ok": True, "kind": "ok", "detail": doc.get("reason", "would_reserve")}
    if doc.get("reason") == "over_budget":
        return {"ok": False, "kind": "over_budget", "detail": doc.get("detail", "over budget")}
    if doc.get("reason") == "replay_only":
        return {"ok": False, "kind": "replay_only",
                "detail": doc.get("detail", "no absolute token and cost cap: replay-only, nothing is dispatched")}
    return {"ok": False, "kind": "over_budget",
            "detail": doc.get("detail") or (proc.stderr or proc.stdout).strip()[:300] or f"reserve probe exit {proc.returncode}"}


def round_budget_check(binary, home, repo, round_def, now, fake_home=None):
    """A `budget_check(row)` callback backed by the real ledger for a mapped round candidate."""
    econ_id = round_def.get("economics_round_id") or f"econ-{round_def['id']}"
    tokens = int((round_def.get("candidate") or {}).get("reserve_tokens", 0) or 0)
    model = round_def.get("ledger_model") or "sonnet"
    cid = (round_def.get("candidate") or {}).get("id", "")

    def check(row):
        return probe_budget(binary, home, repo, econ_id, round_def.get("budget"), tokens,
                            f"{round_def['id']}:candidate", round_def["id"], cid, model, now, fake_home,
                            create_round=True)

    return check


# --- the selection policy -----------------------------------------------------------------------


def _entry_list(order, mapping, timing_decisions):
    """Queue entries first, then external #86 cases registered in the mapping (e.g. a pilot)."""
    entries = [{"queue_id": e["queue_id"], "queue_kind": e["queue_kind"], "position": i}
               for i, e in enumerate(order)]
    seen = {e["queue_id"] for e in entries}
    for row in mapping["rows"]:
        qid = row["queue_id"]
        if qid in seen or not qid.startswith("external:"):
            continue
        if (row.get("timing_id") or qid) not in timing_decisions:
            continue
        entries.append({"queue_id": qid, "queue_kind": "external", "position": len(entries)})
        seen.add(qid)
    return entries


def evaluate_policy(
    *,
    binary,
    home,
    repo,
    mapping_path,
    timing_file,
    deferral_world_path,
    now,
    parent_expectation=None,
    budget_check=None,
    human_pause=None,
    excluded=None,
    state_dir=None,
    pilot_ledger_path=None,
    fake_home=None,
    queue_order_override=None,
):
    """Decide, before reserving any token, which candidate starts and which are skipped.

    `parent_expectation` is the parent round's state (round_id, next_hypothesis, next_round);
    it is required: a missing or unmappable parent suggestion refuses the dispatch.
    `budget_check(row)` is called only when a candidate would start; its result
    {"ok", "kind", "detail"} gates the budget stop.
    `excluded` maps candidate_id -> reason for candidates already completed/in flight.
    """
    moment = now_iso(now)
    mapping = load_mapping(mapping_path)
    if not mapping["ok"]:
        return _refused(moment, f"mapping: {mapping['error']}")
    timing_file = Path(timing_file)
    if not timing_file.is_file():
        return _refused(moment, f"timing file {timing_file} is missing")
    world = read_json(deferral_world_path)
    if not isinstance(world, dict):
        return _refused(moment, f"deferral world {deferral_world_path} is missing or unreadable")
    state = world_state(world, now)
    if state is None or state.get("error"):
        return _refused(moment, (state or {}).get("error", "deferral world is unreadable"))
    if queue_order_override is None:
        order, problem = queue_order(binary, home, repo, now, fake_home)
        if problem:
            return _refused(moment, problem)
    else:
        order = queue_order_override
    timing_decisions, problem = run_timing(binary, home, repo, timing_file, now, fake_home)
    if problem:
        return _refused(moment, problem)
    timing_case_ids, problem = load_timing_cases(timing_file)
    if problem:
        return _refused(moment, f"timing file: {problem}")

    if human_pause and human_pause.get("paused"):
        return _stopped(
            STOP_MANUAL_PAUSE, moment,
            detail=human_pause.get("reason", "human pause flag is set"),
            pause=human_pause,
            skipped=[_skip(e["queue_id"], "manual_pause", "human pause is active; nothing is dispatched")
                     for e in order],
        )

    # Parent advice: require the parent round's state and a suggestion that maps to a candidate.
    parent_problem = ""
    suggestion = ""
    suggested_queue_id = None
    parent_round = ""
    if not isinstance(parent_expectation, dict):
        parent_problem = "parent round state is missing: the parent's next_hypothesis could not be checked"
    else:
        suggestion = str(parent_expectation.get("next_hypothesis") or "").strip()
        parent_round = parent_expectation.get("round_id") or parent_expectation.get("parent_experiment") or ""
        if not suggestion:
            parent_problem = f"parent round {parent_round!r} has no next_hypothesis to check"
        else:
            matches = []
            for row in mapping["rows"]:
                hypothesis = row.get("hypothesis") or ""
                if hypothesis == suggestion:
                    matches.append(row)
            next_round = parent_expectation.get("next_round")
            if not matches and next_round:
                matches = [row for row in mapping["rows"] if row.get("round_id") == next_round]
            if len(matches) == 1:
                suggested_queue_id = matches[0]["queue_id"]
            elif not matches:
                parent_problem = ("parent suggestion cannot be mapped to a mapped candidate: "
                                  "missing mapping or missing hypothesis evidence")
            else:
                parent_problem = "parent suggestion maps to more than one candidate (ambiguous mapping)"
    if parent_problem:
        return _refused(moment, parent_problem)

    rows_by_queue = mapping["by_queue_id"]
    if excluded is None:
        excluded = excluded_from_state(state_dir, mapping)
    parent_row = rows_by_queue.get(suggested_queue_id)
    parent_cid = parent_row["candidate_id"] if parent_row else None

    candidates = []
    for entry in _entry_list(order, mapping, timing_decisions):
        qid = entry["queue_id"]
        row = rows_by_queue.get(qid)
        if row is None:
            candidates.append({
                "queue_id": qid, "queue_kind": entry["queue_kind"], "position": entry["position"],
                "mapped": False, "candidate_id": None, "decision": "refused",
                "refused_reason": f"missing mapping: queue id {qid} has no entry in {mapping_path}",
                "checks": {}, "skip_reason": "missing_mapping",
            })
            continue
        checks = _checks_for(
            row=row, timing_decisions=timing_decisions, timing_case_ids=timing_case_ids, world_state=state,
            now=now, suggestion=suggestion, parent_round=parent_round,
            mapping_path=mapping_path, pilot_ledger_path=pilot_ledger_path)
        skip = _policy_skip(checks, row, excluded or {})
        candidates.append({
            "queue_id": qid, "queue_kind": entry["queue_kind"], "position": entry["position"],
            "mapped": True, "candidate_id": row["candidate_id"], "round_id": row.get("round_id"),
            "role": row["role"], "title": row.get("title", ""),
            "decision": "skip" if skip else "eligible", "skip_reason": skip, "checks": checks,
        })

    if any(c.get("decision") == "refused" for c in candidates):
        bad = [c for c in candidates if c.get("decision") == "refused"]
        return _refused(moment, "; ".join(c["refused_reason"] for c in bad), candidates=candidates,
                        skipped=[_skip(c["queue_id"], "missing_mapping", c["refused_reason"]) for c in bad])
    # Missing key evidence on ANY queue candidate refuses the dispatch: its real priority is unknown,
    # so picking another candidate on a default would silently let a gap through.
    missing = [c for c in candidates if c.get("skip_reason") in REFUSING_SKIPS]
    if missing:
        reasons = [_detail_for(c) for c in missing]
        return _refused(moment, "; ".join(r for r in reasons if r) or "missing key evidence",
                        candidates=candidates,
                        skipped=[_skip(c["queue_id"], c.get("skip_reason"), _detail_for(c)) for c in candidates])

    chosen = None
    if parent_cid:
        for candidate in candidates:
            if candidate["candidate_id"] == parent_cid and candidate["decision"] == "eligible":
                chosen = candidate
                break
    if chosen is None:
        chosen = next((c for c in candidates if c["decision"] == "eligible"), None)

    if chosen is None:
        return _classify_stopped(moment, candidates, order)

    budget_result = {"ok": True, "kind": "ok", "detail": ""}
    if callable(budget_check):
        budget_result = budget_check(rows_by_queue[chosen["queue_id"]])
    if not budget_result.get("ok", False):
        if budget_result.get("kind") == "error":
            return _refused(moment, f"budget check: {budget_result.get('detail', '')}",
                            candidates=candidates,
                            skipped=[_skip(c["queue_id"], c.get("skip_reason") or "budget_error", _detail_for(c))
                                     for c in candidates])
        return _stopped(
            STOP_BUDGET, moment,
            detail=budget_result.get("detail", "the round budget cannot cover the next reservation"),
            budget_kind=budget_result.get("kind", "over_budget"),
            candidates=candidates,
            skipped=[_skip(c["queue_id"], c.get("skip_reason") or "budget", budget_result.get("detail", ""))
                     for c in candidates],
            next_review_at=_earliest_review(candidates),
        )

    chosen["decision"] = "selected"
    parent_relation = "matches_parent" if chosen["candidate_id"] == parent_cid else "parent_suggestion_skipped"
    skipped = []
    for candidate in candidates:
        if candidate is chosen:
            continue
        if candidate.get("skip_reason"):
            detail = _detail_for(candidate)
            reason = candidate["skip_reason"]
        else:
            reason = "not_selected"
            detail = f"higher-priority candidate {chosen['candidate_id']} was selected first"
        skipped.append(_skip(candidate["queue_id"], reason, detail))
    selected = {
        "queue_id": chosen["queue_id"],
        "candidate_id": chosen["candidate_id"],
        "round_id": chosen.get("round_id"),
        "queue_kind": chosen["queue_kind"],
        "kind": "pilot" if chosen.get("role") == "pilot" else "candidate",
        "title": chosen.get("title", ""),
        "exploration_slot_retained": chosen["queue_kind"] == "exploration",
        "parent_relation": parent_relation,
    }
    if chosen.get("role") == "pilot":
        selected["pilot"] = chosen["checks"].get("pilot", {}).get("pilot")
    return {
        "schema": SELECTION_SCHEMA,
        "at": moment,
        "stop_reason": None,
        "stopped": False,
        "detail": "",
        "selected": selected,
        "parent": {
            "round_id": parent_round,
            "suggestion": suggestion,
            "suggested_candidate_id": parent_cid,
            "relation": parent_relation,
        },
        "skipped": skipped,
        "candidates": candidates,
        "next_review_at": None,
        "signals": [],
        "owners": [],
        "reservation": {"made": False,
                        "note": "the selection policy reserves nothing; the chosen candidate reserves in step_candidate"},
        "waiting": {"occupies_worker": False, "reserves_balance": False,
                    "spends_experiment_opportunity": False},
    }


def _checks_for(*, row, timing_decisions, timing_case_ids, world_state, now, suggestion, parent_round,
                mapping_path, pilot_ledger_path):
    checks = {"role": row.get("role", "candidate")}
    qid = row["queue_id"]
    timing_id = row.get("timing_id") or qid
    timing = timing_decisions.get(timing_id)
    # `evolve queue --timing` synthesizes a default case for a queue entry the timing file does not
    # name (authorization unknown, version a digest). That is not a #86 decision: only a case the
    # file states explicitly counts, so a missing decision is named and refused, never defaulted.
    if timing is not None and timing_id not in (timing_case_ids or set()):
        checks["timing"] = {
            "present": False, "decision": None, "synthesized": True,
            "problem": (f"no explicit #86 timing case for id {timing_id!r} in the timing file "
                        "(the binary synthesized a default advice; missing key evidence)"),
        }
    elif timing is None:
        checks["timing"] = {"present": False, "decision": None,
                            "problem": f"no #86 timing decision for id {timing_id!r} (missing key evidence)"}
    else:
        checks["timing"] = {
            "present": True, "decision": timing.get("decision"),
            "reason": timing.get("reason", ""), "next": timing.get("next", ""),
            "authorization": timing.get("authorization"),
            "hypothesis_version": timing.get("version"),
            "reconsider_if": timing.get("reconsider_if"),
            "pilot": timing.get("pilot"),
            "wait": timing.get("wait"),
        }
    did = row.get("deferral_id")
    if not did:
        checks["deferral"] = {"present": False, "problem": "no deferral_id in the mapping (missing key evidence)"}
    else:
        status, problem = deferral_status(world_state, did, timing_id, now)
        checks["deferral"] = {"present": True, **status} if status else {"present": False, "problem": problem}
    permission = (timing or {}).get("authorization")
    if permission == "granted":
        auth_problem = None
    elif permission == "required":
        auth_problem = None
    elif permission in (None, "", "unknown"):
        auth_problem = "no authorization status in the timing decision (missing key evidence)"
    else:
        auth_problem = f"unrecognized authorization status {permission!r} (missing key evidence)"
    checks["authorization"] = {
        "value": permission,
        "granted": permission == "granted",
        "problem": auth_problem,
    }
    hypothesis = row.get("hypothesis") or ""
    checks["parent"] = {
        "present": True,
        "parent_round": parent_round,
        "suggestion": suggestion,
        "matches": bool(hypothesis and suggestion == hypothesis),
    }
    if row.get("role") == "pilot":
        gate = pilot_gate(mapping_path, row["candidate_id"], pilot_ledger_path) if pilot_ledger_path else {
            "allowed": False, "reason": "no pilot ledger path supplied"}
        checks["pilot"] = {
            "registered": "pilot" in row and isinstance(row.get("pilot"), dict),
            "allowed": gate.get("allowed", False),
            "reason": gate.get("reason", ""),
            "attempts": gate.get("attempts", 0),
            "pilot": row.get("pilot"),
            "limits": gate.get("limits"),
        }
    return checks


def _policy_skip(checks, row, excluded):
    cid = row["candidate_id"]
    if cid in excluded:
        return excluded[cid]
    timing = checks.get("timing", {})
    if not timing.get("present"):
        return "missing_evidence"
    deferral = checks.get("deferral", {})
    if not deferral.get("present"):
        return "missing_evidence"
    decision = timing.get("decision")
    role = row.get("role", "candidate")
    if role == "pilot":
        if decision == "wait":
            return "deferred"
        if decision == "stop":
            return "timing_stop"
        if decision == "owner_review":
            return "owner_review"
        if decision != "pilot":
            return "pilot_not_advised"
        state = deferral.get("state")
        if state in DEFERRED_STATES:
            return "deferred" if deferral.get("next_review_at") else "missing_evidence"
        if state in EXPIRED_STATES or deferral.get("expired"):
            return "deferral_expired"
        if state != "trigger_met":
            return "missing_evidence"
        auth = checks.get("authorization", {})
        if auth.get("problem"):
            return "missing_evidence"
        if not auth.get("granted"):
            return "authorization_required"
        pilot = checks.get("pilot") or {}
        if not pilot.get("registered"):
            return "pilot_unregistered"
        if not pilot.get("allowed"):
            return "pilot_exhausted" if pilot.get("attempts") else "pilot_invalid"
        return None
    if decision == "stop":
        return "timing_stop"
    if decision == "owner_review":
        return "owner_review"
    if decision == "pilot":
        return "pilot_only"
    if decision not in ("now", "wait"):
        return "missing_evidence"
    state = deferral.get("state")
    if state in EXPIRED_STATES or deferral.get("expired"):
        return "deferral_expired"
    if decision == "wait":
        return "deferred" if deferral.get("next_review_at") else "missing_evidence"
    if state in DEFERRED_STATES:
        return "deferred" if deferral.get("next_review_at") else "missing_evidence"
    if state != "trigger_met":
        return "missing_evidence"
    auth = checks.get("authorization", {})
    if auth.get("problem"):
        return "missing_evidence"
    if not auth.get("granted"):
        return "authorization_required"
    return None


COMPLETED_ROUND_STATUSES = ("awaiting_owner", "stopped_no_qualified_candidate", "stopped_budget", "done",
                            "pilot_complete")


def excluded_from_state(state_dir, mapping):
    """Candidates whose round already completed (or is in flight) cannot be started again."""
    excluded = {}
    if not state_dir:
        return excluded
    for row in mapping.get("rows", []):
        round_id = row.get("round_id")
        if not round_id:
            continue
        state = read_json(Path(state_dir) / f"{round_id}.json")
        if not isinstance(state, dict):
            continue
        status = state.get("status")
        if status in COMPLETED_ROUND_STATUSES or (state.get("result") or {}).get("outcome"):
            excluded[row["candidate_id"]] = "already_completed"
        elif status in ("running", "waiting_manual_candidate", "pending"):
            # Not excluded: the round resumes from its own state, it is not started a second time.
            continue
    return excluded


def _classify_stopped(moment, candidates, order):
    if not candidates:
        return _stopped(STOP_NO_CANDIDATE, moment, detail="the research queue holds no candidate", candidates=[])
    if any(c.get("decision") == "refused" for c in candidates):
        bad = [c for c in candidates if c.get("decision") == "refused"]
        return _refused(moment, "; ".join(c["refused_reason"] for c in bad), candidates=candidates,
                        skipped=[_skip(c["queue_id"], "missing_mapping", c["refused_reason"]) for c in bad])
    remaining = [c for c in candidates if c.get("skip_reason") != "already_completed"]
    completed = [c for c in candidates if c.get("skip_reason") == "already_completed"]
    if not remaining:
        return _stopped(
            STOP_NO_CANDIDATE, moment,
            detail="every mapped candidate already completed; nothing left to start",
            candidates=candidates, already_completed=[c["candidate_id"] for c in completed],
            skipped=[_skip(c["queue_id"], c.get("skip_reason"), _detail_for(c)) for c in candidates],
        )
    missing = [c for c in remaining if c.get("skip_reason") in REFUSING_SKIPS]
    if missing:
        reasons = [_detail_for(c) for c in missing]
        return _refused(moment, "; ".join(r for r in reasons if r) or "missing key evidence",
                        candidates=candidates,
                        skipped=[_skip(c["queue_id"], c.get("skip_reason"), _detail_for(c)) for c in candidates])
    deferred = [c for c in remaining if c.get("skip_reason") in ("deferred", "deferral_expired")]
    if deferred and len(deferred) == len(remaining):
        expired = [c for c in deferred if c.get("skip_reason") == "deferral_expired"]
        live = [c for c in deferred if c.get("skip_reason") != "deferral_expired"]
        # An expired deferral has no next review: it was handed to its fallback executor.
        reviews = sorted(
            r for r in (c["checks"].get("deferral", {}).get("next_review_at") for c in live) if r)
        owners = sorted(
            {c["checks"].get("deferral", {}).get("owner") for c in live
             if c["checks"].get("deferral", {}).get("owner")}
            | {c["checks"].get("deferral", {}).get("fallback_executor") for c in expired
               if c["checks"].get("deferral", {}).get("fallback_executor")})
        signals = [c["checks"].get("deferral", {}).get("trigger") for c in live
                   if c["checks"].get("deferral", {}).get("trigger")]
        fallbacks = [
            {"candidate_id": c["candidate_id"],
             "fallback": c["checks"].get("deferral", {}).get("fallback"),
             "fallback_executor": c["checks"].get("deferral", {}).get("fallback_executor"),
             "expired_reasons": c["checks"].get("deferral", {}).get("expired_reasons", [])}
            for c in expired
        ]
        if expired:
            detail = ("deferred candidates reached their expiry: handed to the fallback executor for a human "
                      "decision; nothing starts automatically")
            if live:
                detail += "; other candidates are still deferred awaiting their next review"
        else:
            detail = ("every remaining candidate is deferred; "
                      "no worker held, no balance reserved, no experiment opportunity spent")
        return _stopped(
            STOP_DEFERRED, moment, detail=detail, expired=bool(expired),
            expired_candidates=[c["candidate_id"] for c in expired],
            next_review_at=reviews[0] if reviews else None,
            signals=signals, owners=owners, fallbacks=fallbacks,
            candidates=candidates,
            skipped=[_skip(c["queue_id"], c.get("skip_reason"), _detail_for(c)) for c in candidates],
        )
    reasons = sorted({c.get("skip_reason") or "ineligible" for c in remaining})
    return _stopped(
        STOP_NO_CANDIDATE, moment,
        detail="no eligible candidate: every mapped candidate was skipped (" + ", ".join(reasons) + ")",
        candidates=candidates,
        skipped=[_skip(c["queue_id"], c.get("skip_reason") or "ineligible", _detail_for(c)) for c in candidates],
    )


def _earliest_review(candidates):
    reviews = [c["checks"].get("deferral", {}).get("next_review_at") for c in candidates
               if c.get("checks", {}).get("deferral", {}).get("next_review_at")]
    return sorted(reviews)[0] if reviews else None


def _detail_for(candidate):
    checks = candidate.get("checks") or {}
    reason = candidate.get("skip_reason")
    timing = checks.get("timing") or {}
    deferral = checks.get("deferral") or {}
    if reason == "already_completed":
        return "this candidate's round already finished; it is not started twice"
    if timing.get("problem"):
        return timing["problem"]
    if deferral.get("problem"):
        return deferral["problem"]
    if reason == "deferred":
        return (f"#86 timing says {timing.get('decision')}: {timing.get('reason', '')}; "
                f"#88 state {deferral.get('state')} until {deferral.get('next_review_at')}")
    if reason == "deferral_expired":
        return (f"#88 deferral reached expiry ({', '.join(deferral.get('expired_reasons') or []) or 'expired'}); "
                f"fallback {deferral.get('fallback')!r} awaits {deferral.get('fallback_executor')!r}")
    if reason == "authorization_required":
        return "timing says start now but authorization is not granted"
    if reason == "timing_stop":
        return f"#86 timing says stop: {timing.get('reason', '')}"
    if reason == "owner_review":
        return f"#86 timing says owner_review: {timing.get('reason', '')}"
    if reason == "pilot_only":
        return "#86 timing says pilot: only a registered small experiment may run"
    if reason in ("pilot_exhausted", "pilot_unregistered", "pilot_invalid", "pilot_not_advised"):
        pilot = checks.get("pilot") or {}
        return pilot.get("reason") or reason
    if reason == "missing_evidence":
        return (timing.get("problem") or deferral.get("problem")
                or (checks.get("authorization") or {}).get("problem") or "key evidence is missing")
    return reason or ""


def _skip(queue_id, reason, detail):
    return {"queue_id": queue_id, "reason": reason, "detail": detail}


def _refused(moment, problem, candidates=None, skipped=None):
    return {
        "schema": SELECTION_SCHEMA, "at": moment, "stop_reason": STOP_REFUSED, "stopped": True,
        "detail": problem, "refused_reason": problem, "selected": None,
        "skipped": skipped or [], "candidates": candidates or [],
        "next_review_at": None, "signals": [], "owners": [],
        "reservation": {"made": False, "note": "refused before any reservation; nothing is dispatched"},
        "waiting": {"occupies_worker": False, "reserves_balance": False,
                    "spends_experiment_opportunity": False},
    }


def _stopped(reason, moment, *, detail, candidates=None, skipped=None, **extra):
    out = {
        "schema": SELECTION_SCHEMA, "at": moment, "stop_reason": reason, "stopped": True,
        "detail": detail, "selected": None, "skipped": skipped or [],
        "candidates": candidates or [], "next_review_at": extra.pop("next_review_at", None),
        "signals": extra.pop("signals", []), "owners": extra.pop("owners", []),
        "reservation": {"made": False,
                        "note": "stopped before any reservation; no token held, no experiment opportunity spent"},
        "waiting": {"occupies_worker": False, "reserves_balance": False,
                    "spends_experiment_opportunity": False},
    }
    out.update(extra)
    return out


# --- "pilot first": only the registered small experiment, once --------------------------------


def pilot_gate(mapping_path, candidate_id, pilot_ledger_path):
    """Whether the registered small experiment for `candidate_id` may run now.

    A pilot must be registered in the mapping (question, max_tokens, max_cost_micro, stop_if),
    runs once, and stops at the allowance or when the answer is in.
    """
    mapping = load_mapping(mapping_path)
    if not mapping["ok"]:
        return {"allowed": False, "reason": f"mapping: {mapping['error']}"}
    row = next((r for r in mapping["rows"] if r.get("candidate_id") == candidate_id), None)
    if row is None:
        return {"allowed": False, "reason": f"candidate {candidate_id!r} is not in the mapping"}
    pilot = row.get("pilot")
    if not isinstance(pilot, dict):
        return {"allowed": False, "reason": f"candidate {candidate_id!r} has no registered pilot"}
    missing = [field for field in ("question", "max_tokens", "max_cost_micro", "stop_if")
               if field not in pilot or pilot.get(field) in (None, "")]
    if missing:
        return {"allowed": False, "reason": f"registered pilot lacks {', '.join(missing)}"}
    if int(pilot["max_tokens"]) <= 0 or int(pilot["max_cost_micro"]) <= 0:
        return {"allowed": False, "reason": "registered pilot needs positive max_tokens and max_cost_micro"}
    ledger = read_json(pilot_ledger_path, {"attempts": []}) if pilot_ledger_path else {"attempts": []}
    if not isinstance(ledger, dict):
        ledger = {"attempts": []}
    used = [a for a in ledger.get("attempts", []) if a.get("candidate_id") == candidate_id]
    answered = [a for a in used if a.get("outcome") == "answer"]
    max_attempts = int(pilot.get("max_attempts", DEFAULT_MAX_PILOT_ATTEMPTS))
    spent_tokens = sum(int(a.get("tokens", 0)) for a in used)
    spent_micro = sum(int(a.get("cost_micro", 0)) for a in used)
    max_tokens = int(pilot["max_tokens"])
    max_cost_micro = int(pilot["max_cost_micro"])
    limits = {"max_tokens": max_tokens, "max_cost_micro": max_cost_micro,
              "remaining_tokens": max(0, max_tokens - spent_tokens),
              "remaining_cost_micro": max(0, max_cost_micro - spent_micro),
              "max_attempts": max_attempts, "spent_tokens": spent_tokens, "spent_cost_micro": spent_micro}
    if answered:
        return {"allowed": False, "reason": f"pilot for {candidate_id!r} already has its answer; it stops",
                "attempts": len(used), "ledger": ledger, "limits": limits}
    if len(used) >= max_attempts:
        return {"allowed": False, "reason": f"pilot attempt limit reached for {candidate_id!r} ({max_attempts})",
                "attempts": len(used), "ledger": ledger, "limits": limits}
    if spent_tokens >= max_tokens or spent_micro >= max_cost_micro:
        return {"allowed": False, "reason": f"pilot token or cost limit reached for {candidate_id!r}",
                "attempts": len(used), "ledger": ledger, "limits": limits}
    return {"allowed": True, "pilot": pilot, "attempts": len(used), "limits": limits, "ledger": ledger}


def pilot_attempt(mapping_path, candidate_id, attempt_no):
    """The declared outcome of pilot attempt `attempt_no` (1-based) for `candidate_id`.

    Returns (attempt, problem). A missing declaration is a problem: the pilot never runs
    on an undeclared outcome.
    """
    mapping = load_mapping(mapping_path)
    if not mapping["ok"]:
        return None, f"mapping: {mapping['error']}"
    row = next((r for r in mapping["rows"] if r.get("candidate_id") == candidate_id), None)
    if row is None:
        return None, f"candidate {candidate_id!r} is not in the mapping"
    pilot = row.get("pilot")
    if not isinstance(pilot, dict):
        return None, f"candidate {candidate_id!r} has no registered pilot"
    declared = pilot.get("simulated_attempts")
    if not isinstance(declared, list) or len(declared) < attempt_no:
        return None, (f"registered pilot for {candidate_id!r} declares no outcome for attempt {attempt_no} "
                      "(missing pilot declaration)")
    attempt = declared[attempt_no - 1]
    if not isinstance(attempt, dict) or not attempt.get("outcome"):
        return None, f"registered pilot attempt {attempt_no} for {candidate_id!r} has no outcome"
    return attempt, ""


def candidate_detail(candidate):
    """The human-readable reason a mapped candidate was skipped."""
    return _detail_for(candidate)


def record_pilot(pilot_ledger_path, *, candidate_id, outcome, tokens, cost_micro, event_id, answer=""):
    """Record one pilot attempt, idempotent on event_id: a repeated trigger never adds a second."""
    ledger = read_json(pilot_ledger_path, {"schema": PILOT_LEDGER_SCHEMA, "attempts": []})
    if not isinstance(ledger, dict):
        ledger = {"schema": PILOT_LEDGER_SCHEMA, "attempts": []}
    ledger.setdefault("schema", PILOT_LEDGER_SCHEMA)
    attempts = ledger.setdefault("attempts", [])
    if any(a.get("event_id") == event_id for a in attempts):
        return {"recorded": False, "duplicate": True, "attempts": len(attempts)}
    attempts.append({
        "event_id": event_id, "candidate_id": candidate_id, "outcome": outcome,
        "tokens": int(tokens), "cost_micro": int(cost_micro), "answer": answer,
    })
    write_json(pilot_ledger_path, ledger)
    return {"recorded": True, "duplicate": False, "attempts": len(attempts)}


def main(argv=None):
    import argparse

    parser = argparse.ArgumentParser(description="RSI-015 candidate selection policy (offline, read-only)")
    sub = parser.add_subparsers(dest="command", required=True)

    p_select = sub.add_parser("select", help="choose the next candidate before any reservation")
    p_select.add_argument("--harness", required=True)
    p_select.add_argument("--harness-home", required=True)
    p_select.add_argument("--repo", required=True)
    p_select.add_argument("--mapping", required=True)
    p_select.add_argument("--timing", required=True)
    p_select.add_argument("--world", required=True)
    p_select.add_argument("--now", required=True)
    p_select.add_argument("--parent", default="")
    p_select.add_argument("--pause-file", default="")
    p_select.add_argument("--pilot-ledger", default="")
    p_select.add_argument("--out", default="")

    args = parser.parse_args(argv)
    if args.command == "select":
        doc = evaluate_policy(
            binary=args.harness, home=Path(args.harness_home), repo=Path(args.repo),
            mapping_path=Path(args.mapping), timing_file=Path(args.timing),
            deferral_world_path=Path(args.world), now=args.now,
            parent_expectation=read_json(args.parent) if args.parent else None,
            human_pause=read_json(args.pause_file) if args.pause_file else None,
            pilot_ledger_path=args.pilot_ledger or None,
        )
        if args.out:
            write_json(args.out, doc)
        print(json.dumps(doc, indent=2, ensure_ascii=False))
        if doc.get("selected"):
            return 0
        return 2 if doc.get("stopped") else 1
    return 2


if __name__ == "__main__":
    sys.exit(main())

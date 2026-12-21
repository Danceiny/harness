#!/usr/bin/env python3
"""SELL-06 local funnel replay: X / GitHub / unknown attribution -> first qualified delivery.

Offline, stdlib-only. Reads versioned local files and computes the funnel and the
main metric (issue #37, roadmap #14):

  * individual events   schema harness.sell.funnel.event/v1        (JSON Lines)
  * aggregated records  schema harness.sell.funnel.impressions/v1  (JSON Lines)
  * deletion tombstones schema harness.sell.funnel.tombstone/v1    (JSON Lines, optional)

Aggregated impressions and follower counts come only from the aggregated records and
are kept apart from individual events. Unknown attribution (channel = "unknown") is
its own row and is never merged into x or github.

Main metric: among deduplicated users who started a trial in the same ISO week (UTC)
and whose cohort has completed the 7-day observation window by `as_of`, the share
who completed a first qualified real task within 7 days of trial start. Numerator,
denominator, sample size, human minutes, reuse and paid evidence are reported
separately; a zero denominator gives rate = null, never 0.

Commands:
  report    validate and compute the funnel report (JSON on stdout, optional --out/--md)
  validate  validate the input files only
  optout    append an opt_out event for one anonymous trial id (stops counting later events)
  delete    remove every local event of one anonymous trial id and write a tombstone

Exit codes: 0 ok (including a zero denominator), 1 invalid input, 2 unreadable file or
bad usage. Python 3 standard library only.
"""

import argparse
import calendar
import hashlib
import json
import os
import re
import sys
import tempfile
from collections import defaultdict
from datetime import date, datetime, timedelta, timezone

SCHEMA_EVENT = "harness.sell.funnel.event/v1"
SCHEMA_IMPRESSIONS = "harness.sell.funnel.impressions/v1"
SCHEMA_TOMBSTONE = "harness.sell.funnel.tombstone/v1"
SCHEMA_VALIDATION = "harness.sell.funnel.validation/v1"
SCHEMA_REPORT = "harness.sell.funnel.report/v1"

CHANNELS = ("x", "github", "unknown")
EVENT_TYPES = ("trial_started", "task_accepted", "reused", "paid", "opt_out")
REQUIRED_EVENT_FIELDS = ("event_id", "campaign_version", "channel", "anonymous_trial_id", "occurred_at", "event_type")
REQUIRED_IMPRESSION_FIELDS = ("record_id", "campaign_version", "channel", "period_start", "period_end", "impressions", "source")

WINDOW_DAYS = 7
EVENT_ID = re.compile(r"^ev-[a-z0-9][a-z0-9-]{2,63}$")
IMPRESSION_ID = re.compile(r"^imp-[a-z0-9][a-z0-9-]{2,63}$")
CAMPAIGN_VERSION = re.compile(r"^[a-z0-9][a-z0-9._-]{2,63}$")
ANONYMOUS_ID = re.compile(r"^at-[a-z0-9][a-z0-9-]{2,39}$")
DATE_ONLY = re.compile(r"^\d{4}-\d{2}-\d{2}$")
TIMESTAMP = re.compile(r"^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(?:\.\d{1,6})?(?:Z|\+00:00)$")
SHA256_HEX = re.compile(r"^[0-9a-f]{16}$")

TOLERANCE = timedelta(seconds=0)

DEFINITION = (
    "among deduplicated users who started a trial in the same ISO week (UTC) and whose "
    "cohort has completed the 7-day observation window by as_of, the share who completed "
    "a first qualified real task within 7 days of trial start"
)


class InputError(Exception):
    """A file could not be read or a choice is ambiguous: exit 2."""


def _is_number(value):
    return isinstance(value, (int, float)) and not isinstance(value, bool)


def _is_int(value):
    return isinstance(value, int) and not isinstance(value, bool)


def _nonempty(value):
    return isinstance(value, str) and value.strip() != ""


def parse_ts(value):
    """A strict UTC timestamp (Z or +00:00) -> aware datetime, else None."""
    if not isinstance(value, str) or not TIMESTAMP.match(value):
        return None
    try:
        parsed = datetime.fromisoformat(value.replace("Z", "+00:00"))
    except ValueError:
        return None
    if parsed.tzinfo is None:
        return None
    return parsed.astimezone(timezone.utc)


def parse_date(value):
    if not isinstance(value, str) or not DATE_ONLY.match(value):
        return None
    try:
        return date.fromisoformat(value)
    except ValueError:
        return None


def fmt_ts(value):
    return value.astimezone(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def id_hash(anonymous_trial_id):
    """Local one-way hash used in deletion tombstones instead of the raw trial id."""
    return hashlib.sha256(("sell06:" + anonymous_trial_id).encode("utf-8")).hexdigest()[:16]


def _round(value, digits=4):
    return None if value is None else round(value, digits)


# --- validation ------------------------------------------------------------------------------

def validate_event(record, where):
    """Return a list of (rule, detail) problems for one event record; empty when valid."""
    if not isinstance(record, dict):
        return [("invalid.record", "%s: not a JSON object" % where)]
    problems = []

    def add(rule, detail):
        problems.append((rule, "%s: %s" % (where, detail)))

    schema = record.get("schema")
    if schema != SCHEMA_EVENT:
        add("missing.schema" if schema in (None, "") else "schema", "schema is %r, want %r" % (schema, SCHEMA_EVENT))

    for field in REQUIRED_EVENT_FIELDS:
        value = record.get(field)
        if field not in record or value is None or (isinstance(value, str) and value.strip() == ""):
            add("missing." + field, "%s is required" % field)
        elif not isinstance(value, str):
            add("invalid." + field, "%s must be a string" % field)

    eid = record.get("event_id")
    if isinstance(eid, str) and eid and not EVENT_ID.match(eid):
        add("invalid.event_id", "event_id must match %s" % EVENT_ID.pattern)
    cv = record.get("campaign_version")
    if isinstance(cv, str) and cv and not CAMPAIGN_VERSION.match(cv):
        add("invalid.campaign_version", "campaign_version must match %s" % CAMPAIGN_VERSION.pattern)
    channel = record.get("channel")
    if isinstance(channel, str) and channel and channel not in CHANNELS:
        add("invalid.channel", "channel %r must be one of %s" % (channel, ", ".join(CHANNELS)))
    anon = record.get("anonymous_trial_id")
    if isinstance(anon, str) and anon and not ANONYMOUS_ID.match(anon):
        add("invalid.anonymous_trial_id", "anonymous_trial_id must be an anonymous id matching %s" % ANONYMOUS_ID.pattern)
    occurred = record.get("occurred_at")
    if isinstance(occurred, str) and occurred and parse_ts(occurred) is None:
        add("invalid.occurred_at", "occurred_at must be an ISO 8601 UTC timestamp (Z or +00:00)")
    event_type = record.get("event_type")
    if isinstance(event_type, str) and event_type and event_type not in EVENT_TYPES:
        add("invalid.event_type", "event_type %r must be one of %s" % (event_type, ", ".join(EVENT_TYPES)))

    if event_type == "task_accepted":
        if "qualified" not in record or record.get("qualified") is None:
            add("missing.qualified", "task_accepted needs qualified: true|false")
        elif not isinstance(record.get("qualified"), bool):
            add("invalid.qualified", "qualified must be a boolean")
        human = record.get("human_minutes")
        if human is not None and not (_is_number(human) and human >= 0):
            add("invalid.human_minutes", "human_minutes must be a number >= 0 when present (absent = unknown)")
    if event_type == "paid":
        if not _nonempty(record.get("evidence_ref")):
            add("missing.evidence_ref", "paid needs a non-empty evidence_ref")
        amount = record.get("amount_usd")
        if amount is not None and not (_is_number(amount) and amount >= 0):
            add("invalid.amount_usd", "amount_usd must be a number >= 0 when present")
    source = record.get("source")
    if source is not None and not _nonempty(source):
        add("invalid.source", "source must be a non-empty string when present")
    return problems


def validate_impression(record, where):
    if not isinstance(record, dict):
        return [("invalid.record", "%s: not a JSON object" % where)]
    problems = []

    def add(rule, detail):
        problems.append((rule, "%s: %s" % (where, detail)))

    schema = record.get("schema")
    if schema != SCHEMA_IMPRESSIONS:
        add("missing.schema" if schema in (None, "") else "schema", "schema is %r, want %r" % (schema, SCHEMA_IMPRESSIONS))
    for field in REQUIRED_IMPRESSION_FIELDS:
        value = record.get(field)
        if field not in record or value is None or (isinstance(value, str) and value.strip() == ""):
            add("missing." + field, "%s is required" % field)
    rid = record.get("record_id")
    if isinstance(rid, str) and rid and not IMPRESSION_ID.match(rid):
        add("invalid.record_id", "record_id must match %s" % IMPRESSION_ID.pattern)
    cv = record.get("campaign_version")
    if isinstance(cv, str) and cv and not CAMPAIGN_VERSION.match(cv):
        add("invalid.campaign_version", "campaign_version must match %s" % CAMPAIGN_VERSION.pattern)
    channel = record.get("channel")
    if channel is not None and channel != "" and channel not in CHANNELS:
        add("invalid.channel", "channel %r must be one of %s" % (channel, ", ".join(CHANNELS)))
    start = parse_date(record.get("period_start")) if "period_start" in record else None
    end = parse_date(record.get("period_end")) if "period_end" in record else None
    if record.get("period_start") not in (None, "") and start is None:
        add("invalid.period_start", "period_start must be YYYY-MM-DD")
    if record.get("period_end") not in (None, "") and end is None:
        add("invalid.period_end", "period_end must be YYYY-MM-DD")
    if start is not None and end is not None and start > end:
        add("invalid.period_range", "period_start must not be after period_end")
    impressions = record.get("impressions")
    if "impressions" in record and impressions is not None and not (_is_int(impressions) and impressions >= 0):
        add("invalid.impressions", "impressions must be an integer >= 0")
    followers = record.get("followers")
    if followers is not None and not (_is_int(followers) and followers >= 0):
        add("invalid.followers", "followers must be an integer >= 0 when present (absent = unknown)")
    if "source" in record and not _nonempty(record.get("source")):
        add("invalid.source", "source must be a non-empty string (where this aggregated record came from)")
    return problems


def validate_tombstone(record, where):
    if not isinstance(record, dict):
        return [("invalid.record", "%s: not a JSON object" % where)]
    problems = []
    if record.get("schema") != SCHEMA_TOMBSTONE:
        problems.append(("schema", "%s: schema is %r, want %r" % (where, record.get("schema"), SCHEMA_TOMBSTONE)))
    value = record.get("id_hash")
    if not isinstance(value, str) or not SHA256_HEX.match(value):
        problems.append(("invalid.id_hash", "%s: id_hash must be 16 lowercase hex characters" % where))
    return problems


# --- file loading ----------------------------------------------------------------------------

def _read_text(path):
    try:
        with open(path, "r", encoding="utf-8") as handle:
            return handle.read()
    except OSError as error:
        raise InputError("cannot read %s: %s" % (path, error.strerror or error))


def _load_lines(path, validate, noun):
    """Parse one JSONL file. Returns (records, problems, lines_with_content)."""
    text = _read_text(path)
    records, problems, count = [], [], 0
    for lineno, line in enumerate(text.splitlines(), 1):
        if not line.strip():
            continue
        count += 1
        where = "%s:%d" % (path, lineno)
        try:
            obj = json.loads(line)
        except ValueError as error:
            problems.append(("invalid.json", "%s: invalid JSON (%s)" % (where, error)))
            continue
        found = validate(obj, where)
        if found:
            problems.extend(found)
        else:
            records.append(obj)
    return records, problems, count


def load_events(paths):
    events, problems, total = [], [], 0
    for path in paths:
        found, probs, count = _load_lines(path, validate_event, "events")
        events.extend(found)
        problems.extend(probs)
        total += count
    return events, problems, total


def load_impressions(paths):
    records, problems, total = [], [], 0
    for path in paths or []:
        found, probs, count = _load_lines(path, validate_impression, "impressions")
        records.extend(found)
        problems.extend(probs)
        total += count
    return records, problems, total


def load_tombstones(path):
    """Returns (set of id_hash, problems, count). A missing optional file is an error."""
    if not path:
        return set(), [], 0
    records, problems, total = _load_lines(path, validate_tombstone, "tombstones")
    return {r["id_hash"] for r in records}, problems, total


def _failed_rules(problems):
    seen = []
    for rule, _detail in problems:
        if rule not in seen:
            seen.append(rule)
    return seen


def _write_atomic(path, text):
    directory = os.path.dirname(os.path.abspath(path)) or "."
    os.makedirs(directory, exist_ok=True)
    handle = tempfile.NamedTemporaryFile("w", encoding="utf-8", dir=directory, prefix=".funnel-", delete=False)
    try:
        handle.write(text)
        handle.close()
        if os.path.exists(path):
            os.chmod(handle.name, os.stat(path).st_mode & 0o7777)
        os.replace(handle.name, path)
    except BaseException:
        try:
            os.unlink(handle.name)
        except OSError:
            pass
        raise


# --- the report ------------------------------------------------------------------------------

def _iso_week(moment):
    iso = moment.isocalendar()
    return "%04d-W%02d" % (iso[0], iso[1]), date.fromisocalendar(iso[0], iso[1], 1)


def _empty_summary(all_users):
    return {
        "status": "no_eligible_sample",
        "reason": "zero_denominator",
        "numerator": 0,
        "denominator": 0,
        "rate": None,
        "rate_percent": None,
        "sample_size": len(all_users),
        "eligible_sample_size": 0,
        "immature_users": len(all_users),
        "human_minutes": {"known": 0, "unknown": 0, "total": None, "mean": None, "median": None, "unit": "minutes per first qualified real task"},
        "reuse": {"users": 0, "events": 0},
        "paid_evidence": {"users": 0, "records": 0, "amount_usd": None, "unknown_amount_records": 0},
    }


def summarize(eligible_users, all_users):
    """Main-metric summary for one population (all channels, or one channel)."""
    if not eligible_users:
        return _empty_summary(all_users)
    qualified = [user for user in eligible_users if user["qualified"]]
    numerator, denominator = len(qualified), len(eligible_users)
    known_minutes = [u["human_minutes"] for u in qualified if u["human_minutes"] is not None]
    unknown_minutes = len(qualified) - len(known_minutes)
    reuse_users = [u for u in eligible_users if u["reuse_events"] > 0]
    reuse_events = sum(u["reuse_events"] for u in eligible_users)
    paid_users = [u for u in eligible_users if u["paid_records"] > 0]
    paid_records = sum(u["paid_records"] for u in eligible_users)
    known_amounts = [amount for u in eligible_users for amount in u["paid_amounts"] if amount is not None]
    unknown_amounts = sum(1 for u in eligible_users for amount in u["paid_amounts"] if amount is None)
    if paid_records == 0:
        amount_usd = 0.0
    elif known_amounts:
        amount_usd = round(sum(known_amounts), 2)
    else:
        amount_usd = None
    total_minutes = round(sum(known_minutes), 2) if known_minutes else None
    mean_minutes = round(sum(known_minutes) / len(known_minutes), 2) if known_minutes else None
    median_minutes = None
    if known_minutes:
        ordered = sorted(known_minutes)
        middle = len(ordered) // 2
        median_minutes = round(ordered[middle] if len(ordered) % 2 else (ordered[middle - 1] + ordered[middle]) / 2.0, 2)
    return {
        "status": "ok",
        "reason": None,
        "numerator": numerator,
        "denominator": denominator,
        "rate": _round(numerator / denominator),
        "rate_percent": round(100.0 * numerator / denominator, 2),
        "sample_size": len(all_users),
        "eligible_sample_size": denominator,
        "immature_users": len(all_users) - denominator,
        "human_minutes": {
            "known": len(known_minutes),
            "unknown": unknown_minutes,
            "total": total_minutes,
            "mean": mean_minutes,
            "median": median_minutes,
            "unit": "minutes per first qualified real task",
        },
        "reuse": {"users": len(reuse_users), "events": reuse_events},
        "paid_evidence": {
            "users": len(paid_users),
            "records": paid_records,
            "amount_usd": amount_usd,
            "unknown_amount_records": unknown_amounts,
        },
    }


def build_report(events, impressions, tombstones, as_of, campaign_version=None, inputs=None):
    """Compute the funnel report from validated records. Raises InputError when the
    campaign version cannot be chosen unambiguously."""
    # Campaign filter, tombstones (deleted ids), and as_of (events after as_of are not known yet).
    # An opt_out event is user-level: it is never filtered out by campaign version.
    versions = sorted({r["campaign_version"] for r in events if r["event_type"] != "opt_out"}
                      | {r["campaign_version"] for r in impressions})
    if campaign_version is None:
        if len(versions) > 1:
            raise InputError(
                "inputs span %d campaign versions (%s); choose one with --campaign-version"
                % (len(versions), ", ".join(versions))
            )
        campaign_version = versions[0] if versions else None

    # 1. Duplicate event ids (same event_id seen more than once): first one wins.
    seen, unique, duplicate_ids = {}, [], set()
    duplicate_dropped = 0
    conflicting = 0
    for event in events:
        eid = event["event_id"]
        if eid in seen:
            duplicate_dropped += 1
            duplicate_ids.add(eid)
            if seen[eid] != event:
                conflicting += 1
            continue
        seen[eid] = event
        unique.append(event)

    # 2. Campaign filter, tombstones (deleted ids), and as_of (events after as_of are not known yet).
    other_campaign_events = 0
    tombstoned_ignored = 0
    events_after_as_of = 0
    kept = []
    for event in unique:
        if event["event_type"] != "opt_out" and event["campaign_version"] != campaign_version:
            other_campaign_events += 1
            continue
        if id_hash(event["anonymous_trial_id"]) in tombstones:
            tombstoned_ignored += 1
            continue
        if parse_ts(event["occurred_at"]) > as_of:
            events_after_as_of += 1
            continue
        kept.append(event)

    chronological = all(parse_ts(kept[i]["occurred_at"]) <= parse_ts(kept[i + 1]["occurred_at"]) for i in range(len(kept) - 1))
    input_order = "chronological" if chronological else "out_of_order"

    # 3. Collection opt-out: the earliest opt_out event per user stops counting any later event of that user.
    opt_out_at = {}
    for event in kept:
        if event["event_type"] == "opt_out":
            anon = event["anonymous_trial_id"]
            moment = parse_ts(event["occurred_at"])
            if anon not in opt_out_at or moment < opt_out_at[anon]:
                opt_out_at[anon] = moment
    after_opt_out_ignored = 0
    active = []
    for event in kept:
        if event["event_type"] == "opt_out":
            continue
        anon = event["anonymous_trial_id"]
        if anon in opt_out_at and parse_ts(event["occurred_at"]) > opt_out_at[anon]:
            after_opt_out_ignored += 1
            continue
        active.append(event)

    # 4. Per-user aggregation (deduplicated by anonymous_trial_id, events sorted by occurred_at).
    by_user = defaultdict(list)
    event_order = {event["event_id"]: index for index, event in enumerate(active)}
    for event in active:
        by_user[event["anonymous_trial_id"]].append(event)

    users = []
    events_without_trial_start = 0
    users_without_trial_start = 0
    duplicate_trial_starts_merged = 0
    duplicate_acceptances_merged = 0
    unqualified_task_accepted = 0
    qualified_after_window = 0
    causal_anomalies = []
    window = timedelta(days=WINDOW_DAYS)

    for anon in sorted(by_user):
        evs = sorted(by_user[anon], key=lambda e: (parse_ts(e["occurred_at"]), event_order[e["event_id"]]))
        starts = [e for e in evs if e["event_type"] == "trial_started"]
        if not starts:
            users_without_trial_start += 1
            events_without_trial_start += len(evs)
            continue
        first_start = starts[0]
        start_at = parse_ts(first_start["occurred_at"])
        duplicate_trial_starts_merged += len(starts) - 1
        channel = first_start["channel"]
        week, week_start = _iso_week(start_at)

        def anomaly(event, rule):
            causal_anomalies.append({"event_id": event["event_id"], "rule": rule, "anonymous_trial_id": anon})

        accepted = []
        for event in evs:
            if event["event_type"] != "task_accepted":
                continue
            moment = parse_ts(event["occurred_at"])
            if moment < start_at:
                anomaly(event, "acceptance_before_trial_start")
                continue
            if not event["qualified"]:
                unqualified_task_accepted += 1
                continue
            if moment > start_at + window:
                qualified_after_window += 1
                continue
            accepted.append(event)
        accepted.sort(key=lambda e: (parse_ts(e["occurred_at"]), event_order[e["event_id"]]))
        duplicate_acceptances_merged += max(0, len(accepted) - 1)
        first_accept = accepted[0] if accepted else None
        human_minutes = first_accept.get("human_minutes") if first_accept else None
        if not _is_number(human_minutes):
            human_minutes = None

        reuse_events = 0
        paid_records = 0
        paid_amounts = []
        for event in evs:
            if event["event_type"] not in ("reused", "paid"):
                continue
            moment = parse_ts(event["occurred_at"])
            if moment < start_at:
                anomaly(event, "%s_before_trial_start" % ("reuse" if event["event_type"] == "reused" else "payment"))
                continue
            if event["event_type"] == "reused":
                reuse_events += 1
            else:
                paid_records += 1
                paid_amounts.append(event.get("amount_usd") if _is_number(event.get("amount_usd")) else None)

        eligible_at = datetime.combine(week_start, datetime.min.time(), tzinfo=timezone.utc) + timedelta(days=2 * WINDOW_DAYS)
        users.append({
            "anonymous_trial_id": anon,
            "channel": channel,
            "trial_started_at": start_at,
            "week": week,
            "week_start": week_start,
            "eligible_at": eligible_at,
            "mature": moment_ok(as_of, eligible_at),
            "qualified": first_accept is not None,
            "human_minutes": human_minutes,
            "reuse_events": reuse_events,
            "paid_records": paid_records,
            "paid_amounts": paid_amounts,
        })

    # 5. Cohorts: one row per ISO week of trial start; only mature cohorts enter the main metric.
    cohort_users = defaultdict(list)
    for user in users:
        cohort_users[user["week"]].append(user)
    cohorts = []
    for week in sorted(cohort_users):
        members = cohort_users[week]
        week_start = members[0]["week_start"]
        eligible_at = members[0]["eligible_at"]
        mature = members[0]["mature"]
        eligible = members if mature else []
        qualified = [u for u in eligible if u["qualified"]]
        row = {
            "week": week,
            "week_start": week_start.isoformat(),
            "week_end": (week_start + timedelta(days=6)).isoformat(),
            "mature": mature,
            "eligible_at": fmt_ts(eligible_at),
            "trial_started_users": len(members),
            "eligible_users": len(eligible),
            "immature_users": len(members) - len(eligible),
            "qualified_users": len(qualified),
            "rate": _round(len(qualified) / len(eligible)) if eligible else None,
            "by_channel": {},
        }
        for ch in CHANNELS:
            ch_members = [u for u in members if u["channel"] == ch]
            ch_eligible = ch_members if mature else []
            ch_qualified = [u for u in ch_eligible if u["qualified"]]
            row["by_channel"][ch] = {
                "trial_started_users": len(ch_members),
                "eligible_users": len(ch_eligible),
                "qualified_users": len(ch_qualified),
                "rate": _round(len(ch_qualified) / len(ch_eligible)) if ch_eligible else None,
            }
        cohorts.append(row)

    # 6. Aggregated impressions: duplicate record ids dropped, other campaign versions excluded.
    imp_seen, imp_unique, imp_duplicate_ids = {}, [], set()
    imp_dropped = 0
    imp_conflicting = 0
    for record in impressions:
        rid = record["record_id"]
        if rid in imp_seen:
            imp_dropped += 1
            imp_duplicate_ids.add(rid)
            if imp_seen[rid] != record:
                imp_conflicting += 1
            continue
        imp_seen[rid] = record
        imp_unique.append(record)
    other_campaign_impressions = 0
    imp_kept = []
    for record in imp_unique:
        if record["campaign_version"] != campaign_version:
            other_campaign_impressions += 1
            continue
        imp_kept.append(record)

    def campaign_impressions(channel):
        return [r for r in imp_kept if r["channel"] == channel]

    channels = {}
    for ch in CHANNELS:
        all_ch = [u for u in users if u["channel"] == ch]
        eligible_ch = [u for u in all_ch if u["mature"]]
        records = campaign_impressions(ch)
        channels[ch] = {
            "impressions": {
                "value": sum(r["impressions"] for r in records) if records else None,
                "records": len(records),
                "source": "aggregated" if records else "unavailable",
            },
            "trial_started_users": len(all_ch),
            "eligible_users": len(eligible_ch),
            "first_qualified_task_accepted_users": sum(1 for u in eligible_ch if u["qualified"]),
            "reused_users": sum(1 for u in eligible_ch if u["reuse_events"] > 0),
            "paid_evidence_users": sum(1 for u in eligible_ch if u["paid_records"] > 0),
        }

    eligible_all = [u for u in users if u["mature"]]
    metric = {
        "name": "first_qualified_delivery_rate_within_7d",
        "definition": DEFINITION,
        "window_days": WINDOW_DAYS,
        "cohort": "ISO week (UTC, Monday-Sunday) of the first trial_started event",
        "eligibility": "a cohort enters the metric once as_of >= the Monday after its week + 7 days (all of its users have had 7 full days)",
        "includes_unknown": True,
        "unknown_listed_separately": True,
    }
    metric.update(summarize(eligible_all, users))
    metric["by_channel"] = {
        ch: summarize([u for u in eligible_all if u["channel"] == ch], [u for u in users if u["channel"] == ch])
        for ch in CHANNELS
    }

    followers_by_channel = {}
    for ch in CHANNELS:
        with_followers = [r for r in campaign_impressions(ch) if r.get("followers") is not None]
        if with_followers:
            latest = max(with_followers, key=lambda r: (r["period_end"], r["record_id"]))
            followers_by_channel[ch] = latest["followers"]
        else:
            followers_by_channel[ch] = None

    unknown_events = sum(1 for e in active if e["channel"] == "unknown")
    report = {
        "schema": SCHEMA_REPORT,
        "generated_by": "experiments/sell-06/funnel.py",
        "ok": True,
        "as_of": fmt_ts(as_of),
        "campaign_version": campaign_version,
        "inputs": inputs or {},
        "metric": metric,
        "channels": channels,
        "unknown_attribution": {
            "listed_separately": True,
            "channel": "unknown",
            "events": unknown_events,
            "impressions": channels["unknown"]["impressions"]["value"],
            "trial_started_users": channels["unknown"]["trial_started_users"],
            "eligible_users": channels["unknown"]["eligible_users"],
            "first_qualified_task_accepted_users": channels["unknown"]["first_qualified_task_accepted_users"],
            "note": "events with explicit channel=unknown are reported here and in the unknown row only; they are never merged into x or github",
        },
        "follower_count": {
            "listed_separately": True,
            "unit": "followers",
            "by_channel": followers_by_channel,
            "note": "audience size from aggregated records (latest period_end per channel); not a funnel stage and not part of the main metric",
        },
        "cohorts": cohorts,
        "data_quality": {
            "events_read": len(events),
            "unique_events": len(unique),
            "duplicate_event_ids": len(duplicate_ids),
            "duplicate_events_dropped": duplicate_dropped,
            "conflicting_duplicate_event_ids": conflicting,
            "events_after_as_of": events_after_as_of,
            "other_campaign_events": other_campaign_events,
            "tombstoned_ignored": tombstoned_ignored,
            "after_opt_out_ignored": after_opt_out_ignored,
            "opt_out_users": len(opt_out_at),
            "events_without_trial_start": events_without_trial_start,
            "users_without_trial_start": users_without_trial_start,
            "duplicate_trial_starts_merged": duplicate_trial_starts_merged,
            "duplicate_acceptances_merged": duplicate_acceptances_merged,
            "unqualified_task_accepted": unqualified_task_accepted,
            "qualified_after_window": qualified_after_window,
            "causal_anomalies": causal_anomalies,
            "input_order": input_order,
            "impressions_records_read": len(impressions),
            "duplicate_impression_record_ids": len(imp_duplicate_ids),
            "duplicate_impression_records_dropped": imp_dropped,
            "conflicting_duplicate_impression_records": imp_conflicting,
            "other_campaign_impressions": other_campaign_impressions,
            "tombstones_read": len(tombstones),
            "event_sources": sorted({e["source"] for e in active if _nonempty(e.get("source"))}),
            "impression_sources": sorted({r["source"] for r in imp_kept}),
        },
    }
    return report


def moment_ok(as_of, eligible_at):
    """True when the 7-day observation window of the cohort has completed by as_of (inclusive)."""
    return as_of >= eligible_at


# --- markdown --------------------------------------------------------------------------------

def _percent(numerator, denominator):
    if not denominator:
        return "n/a (denominator 0)"
    return "%.2f%%" % (100.0 * numerator / denominator)


def _minutes_cell(summary):
    hm = summary["human_minutes"]
    if hm["known"] == 0:
        return "known 0 / unknown %d (no values)" % hm["unknown"]
    return "known %d / unknown %d, total %s, mean %s, median %s" % (
        hm["known"], hm["unknown"], hm["total"], hm["mean"], hm["median"],
    )


def _paid_cell(summary):
    paid = summary["paid_evidence"]
    amount = "n/a" if paid["amount_usd"] is None else "%s" % paid["amount_usd"]
    cell = "%d users / %d records / %s USD" % (paid["users"], paid["records"], amount)
    if paid["unknown_amount_records"]:
        cell += " (%d records without amount)" % paid["unknown_amount_records"]
    return cell


def render_markdown(report):
    metric = report["metric"]
    lines = []
    lines.append("# SELL-06 funnel report")
    lines.append("")
    lines.append("- as_of: %s" % report["as_of"])
    lines.append("- campaign_version: %s" % report["campaign_version"])
    lines.append("- status: %s%s" % (
        metric["status"],
        "" if metric["reason"] is None else " (%s)" % metric["reason"],
    ))
    lines.append("- inputs: individual events %s; aggregated impressions %s; tombstones %s" % (
        ", ".join(report["inputs"].get("events", [])) or "none",
        ", ".join(report["inputs"].get("impressions", [])) or "none",
        report["inputs"].get("tombstones") or "none",
    ))
    lines.append("")
    lines.append("## Main metric")
    lines.append("")
    lines.append("> %s." % metric["definition"])
    lines.append("")
    lines.append("| Population | Numerator | Denominator | Rate | Sample size | Eligible | Immature | Human minutes | Reuse | Paid evidence |")
    lines.append("|---|---|---|---|---|---|---|---|---|---|")
    rows = [("all channels", metric)]
    for ch in CHANNELS:
        label = ch + (" (listed separately)" if ch == "unknown" else "")
        rows.append((label, metric["by_channel"][ch]))
    for label, summary in rows:
        rate = "n/a (denominator 0)" if summary["rate"] is None else "%.2f%% (%s)" % (summary["rate_percent"], summary["rate"])
        lines.append("| %s | %d | %d | %s | %d | %d | %d | %s | %d users / %d events | %s |" % (
            label, summary["numerator"], summary["denominator"], rate, summary["sample_size"],
            summary["eligible_sample_size"], summary["immature_users"], _minutes_cell(summary),
            summary["reuse"]["users"], summary["reuse"]["events"], _paid_cell(summary),
        ))
    lines.append("")
    lines.append("## Funnel by channel")
    lines.append("")
    lines.append("Impressions are aggregated records (kept apart from individual events); trial_started, eligible, accepted, reused and paid are deduplicated individual events.")
    lines.append("")
    lines.append("| Channel | Impressions (aggregated) | Trial started (dedup users) | Eligible (mature cohorts) | First qualified task <=7d | Reused | Paid evidence | Impressions->trial | Eligible->qualified |")
    lines.append("|---|---|---|---|---|---|---|---|---|")
    for ch in CHANNELS:
        ch_row = report["channels"][ch]
        impressions = ch_row["impressions"]
        imp_text = "unknown (no records)" if impressions["value"] is None else "%d (%d records)" % (impressions["value"], impressions["records"])
        lines.append("| %s | %s | %d | %d | %d | %d | %d | %s | %s |" % (
            ch, imp_text, ch_row["trial_started_users"], ch_row["eligible_users"],
            ch_row["first_qualified_task_accepted_users"], ch_row["reused_users"], ch_row["paid_evidence_users"],
            _percent(ch_row["trial_started_users"], impressions["value"]) if impressions["value"] else "n/a",
            _percent(ch_row["first_qualified_task_accepted_users"], ch_row["eligible_users"]),
        ))
    lines.append("")
    lines.append("## Cohorts (ISO week of first trial start, UTC)")
    lines.append("")
    lines.append("| Cohort | Week | Mature | Eligible at | Trial started | Eligible | Qualified | Rate | x | github | unknown |")
    lines.append("|---|---|---|---|---|---|---|---|---|---|---|")
    for cohort in report["cohorts"]:
        cells = []
        for ch in CHANNELS:
            ch_row = cohort["by_channel"][ch]
            if ch_row["eligible_users"]:
                cells.append("%d/%d" % (ch_row["qualified_users"], ch_row["eligible_users"]))
            else:
                cells.append("%d started (immature)" % ch_row["trial_started_users"] if not cohort["mature"] else "0/0")
        rate = "n/a" if cohort["rate"] is None else "%.2f%%" % (100.0 * cohort["rate"])
        lines.append("| %s | %s..%s | %s | %s | %d | %d | %d | %s | %s |" % (
            cohort["week"], cohort["week_start"], cohort["week_end"], "yes" if cohort["mature"] else "no",
            cohort["eligible_at"], cohort["trial_started_users"], cohort["eligible_users"],
            cohort["qualified_users"], rate, " | ".join(cells),
        ))
    lines.append("")
    lines.append("## Follower count (listed separately)")
    lines.append("")
    lines.append("| Channel | Followers |")
    lines.append("|---|---|")
    for ch in CHANNELS:
        value = report["follower_count"]["by_channel"][ch]
        lines.append("| %s | %s |" % (ch, "unknown" if value is None else value))
    lines.append("")
    lines.append(report["follower_count"]["note"] + ".")
    lines.append("")
    lines.append("## Unknown attribution (listed separately)")
    lines.append("")
    unknown = report["unknown_attribution"]
    lines.append("- trial started users: %d, eligible users: %d, first qualified task accepted users: %d, events: %d, impressions: %s" % (
        unknown["trial_started_users"], unknown["eligible_users"], unknown["first_qualified_task_accepted_users"],
        unknown["events"], "unknown" if unknown["impressions"] is None else unknown["impressions"],
    ))
    lines.append("- %s." % unknown["note"])
    lines.append("")
    lines.append("## Data quality")
    lines.append("")
    quality = report["data_quality"]
    for key in (
        "events_read", "unique_events", "duplicate_event_ids", "duplicate_events_dropped",
        "conflicting_duplicate_event_ids", "events_after_as_of", "other_campaign_events",
        "tombstoned_ignored", "after_opt_out_ignored", "opt_out_users",
        "events_without_trial_start", "users_without_trial_start", "duplicate_trial_starts_merged",
        "duplicate_acceptances_merged", "unqualified_task_accepted", "qualified_after_window",
        "input_order", "impressions_records_read", "duplicate_impression_record_ids",
        "duplicate_impression_records_dropped", "conflicting_duplicate_impression_records",
        "other_campaign_impressions", "tombstones_read",
    ):
        lines.append("- %s: %s" % (key, quality[key]))
    lines.append("- causal_anomalies: %d%s" % (
        len(quality["causal_anomalies"]),
        "" if not quality["causal_anomalies"] else " (" + ", ".join(sorted({a["rule"] for a in quality["causal_anomalies"]})) + ")",
    ))
    lines.append("- event_sources: %s" % (", ".join(quality["event_sources"]) or "unspecified"))
    lines.append("- impression_sources: %s" % (", ".join(quality["impression_sources"]) or "none"))
    lines.append("")
    lines.append("## Data provenance")
    lines.append("")
    lines.append("Sources are listed so synthetic fixtures and authorized imports are never mixed. All committed files under `experiments/sell-06/samples/` are synthetic; no real user, impression or follower count is included.")
    lines.append("")
    return "\n".join(lines) + "\n"


# --- commands --------------------------------------------------------------------------------

def _validation_doc(problems, extra=None):
    doc = {"schema": SCHEMA_VALIDATION, "ok": not problems, "failed_rules": _failed_rules(problems), "problems": [d for _, d in problems]}
    if extra:
        doc.update(extra)
    return doc


def cmd_validate(args, paths):
    events, ev_problems, ev_count = load_events(args.events)
    impressions, imp_problems, imp_count = load_impressions(args.impressions)
    tombstones, tomb_problems, tomb_count = load_tombstones(args.tombstones)
    problems = ev_problems + imp_problems + tomb_problems
    versions = sorted({r["campaign_version"] for r in events} | {r["campaign_version"] for r in impressions})
    doc = _validation_doc(problems, {
        "events_read": ev_count, "impressions_read": imp_count, "tombstones_read": tomb_count,
        "campaign_versions": versions,
    })
    print(json.dumps(doc, indent=2, ensure_ascii=False))
    return 0 if doc["ok"] else 1


def cmd_report(args, paths):
    events, ev_problems, ev_count = load_events(args.events)
    impressions, imp_problems, imp_count = load_impressions(args.impressions)
    tombstones, tomb_problems, tomb_count = load_tombstones(args.tombstones)
    problems = ev_problems + imp_problems + tomb_problems
    if problems:
        doc = _validation_doc(problems, {"events_read": ev_count, "impressions_read": imp_count, "tombstones_read": tomb_count})
        print(json.dumps(doc, indent=2, ensure_ascii=False))
        return 1
    if args.as_of:
        as_of = parse_ts(args.as_of)
        if as_of is None:
            raise InputError("--as-of must be an ISO 8601 UTC timestamp (Z or +00:00), got %r" % args.as_of)
    else:
        as_of = datetime.now(timezone.utc).replace(microsecond=0)
    inputs = {"events": list(args.events), "impressions": list(args.impressions or []), "tombstones": args.tombstones}
    report = build_report(events, impressions, tombstones, as_of, args.campaign_version, inputs)
    text = json.dumps(report, indent=2, ensure_ascii=False) + "\n"
    if args.out:
        _write_atomic(args.out, text)
    if args.md:
        _write_atomic(args.md, render_markdown(report))
    sys.stdout.write(text)
    return 0


def _parse_required_ts(value, flag):
    moment = parse_ts(value)
    if moment is None:
        raise InputError("%s must be an ISO 8601 UTC timestamp (Z or +00:00), got %r" % (flag, value))
    return moment


def _require_id(value):
    if not isinstance(value, str) or not ANONYMOUS_ID.match(value):
        raise InputError("--id must be an anonymous trial id matching %s, got %r" % (ANONYMOUS_ID.pattern, value))
    return value


def cmd_optout(args, paths):
    target = _require_id(args.id)
    at = _parse_required_ts(args.at, "--at")
    raw = _read_text(args.events)
    records = []
    bad = []
    for lineno, line in enumerate(raw.splitlines(), 1):
        if not line.strip():
            continue
        try:
            obj = json.loads(line)
        except ValueError as error:
            bad.append("%s:%d: invalid JSON (%s)" % (args.events, lineno, error))
            continue
        found = validate_event(obj, "%s:%d" % (args.events, lineno))
        if found:
            bad.extend(detail for _, detail in found)
        else:
            records.append(obj)
    if bad:
        doc = _validation_doc([("invalid.events_file", "the events file must validate before an opt-out is appended")] + [("invalid.events_file", b) for b in bad])
        print(json.dumps(doc, indent=2, ensure_ascii=False))
        return 1
    existing = [e for e in records if e["anonymous_trial_id"] == target and e["event_type"] == "opt_out"]
    if existing:
        earliest = min(existing, key=lambda e: (parse_ts(e["occurred_at"]), e["event_id"]))
        print(json.dumps({
            "schema": SCHEMA_VALIDATION, "ok": True, "appended": False, "reason": "already_opted_out",
            "event_id": earliest["event_id"], "occurred_at": earliest["occurred_at"], "anonymous_trial_id": target,
        }, indent=2))
        return 0
    mine = sorted(
        (e for e in records if e["anonymous_trial_id"] == target),
        key=lambda e: (parse_ts(e["occurred_at"]), e["event_id"]),
    )
    starts = [e for e in mine if e["event_type"] == "trial_started"]
    source = starts[0] if starts else None
    event = {
        "schema": SCHEMA_EVENT,
        "event_id": "ev-optout-" + hashlib.sha256(target.encode("utf-8")).hexdigest()[:12],
        "campaign_version": source["campaign_version"] if source else "unknown",
        "channel": source["channel"] if source else "unknown",
        "anonymous_trial_id": target,
        "occurred_at": fmt_ts(at),
        "event_type": "opt_out",
        "reason": args.reason or "opt-out requested; stop collecting and ignore later events",
    }
    found = validate_event(event, "optout")
    if found:
        raise InputError("internal error: generated opt_out event is invalid: %s" % found)
    suffix = "" if not raw or raw.endswith("\n") else "\n"
    _write_atomic(args.events, raw + suffix + json.dumps(event, ensure_ascii=False) + "\n")
    print(json.dumps({
        "schema": SCHEMA_VALIDATION, "ok": True, "appended": True,
        "event_id": event["event_id"], "occurred_at": event["occurred_at"],
        "anonymous_trial_id": target, "events_before": len(mine),
        "events_file": args.events,
    }, indent=2))
    return 0


def cmd_delete(args, paths):
    target = _require_id(args.id)
    at = _parse_required_ts(args.at, "--at") if args.at else datetime.now(timezone.utc).replace(microsecond=0)
    digest = id_hash(target)
    results = []
    total_removed = 0
    unparsed_total = 0
    for path in args.events:
        raw = _read_text(path)
        kept, removed, unparsed = [], 0, 0
        for line in raw.splitlines():
            if not line.strip():
                kept.append(line)
                continue
            try:
                obj = json.loads(line)
            except ValueError:
                unparsed += 1
                kept.append(line)
                continue
            if isinstance(obj, dict) and obj.get("anonymous_trial_id") == target:
                removed += 1
            else:
                kept.append(line)
        if removed and not args.dry_run:
            _write_atomic(path, ("\n".join(kept) + "\n") if kept else "")
        results.append({"file": path, "removed": removed, "kept": len(kept), "unparsed_lines_kept": unparsed})
        total_removed += removed
        unparsed_total += unparsed

    tombstone_written = False
    if args.tombstone and not args.dry_run:
        known = set()
        if os.path.exists(args.tombstone):
            records, problems, _ = _load_lines(args.tombstone, validate_tombstone, "tombstones")
            if problems:
                doc = _validation_doc(problems, {"ok": False})
                print(json.dumps(doc, indent=2, ensure_ascii=False))
                return 1
            known = {r["id_hash"] for r in records}
        if digest not in known:
            entry = {
                "schema": SCHEMA_TOMBSTONE,
                "id_hash": digest,
                "deleted_at": fmt_ts(at),
                "events_removed": total_removed,
                "files": [os.path.basename(p) for p in args.events],
            }
            existing = ""
            if os.path.exists(args.tombstone):
                with open(args.tombstone, "r", encoding="utf-8") as handle:
                    existing = handle.read()
            suffix = "" if not existing or existing.endswith("\n") else "\n"
            _write_atomic(args.tombstone, existing + suffix + json.dumps(entry, ensure_ascii=False) + "\n")
            tombstone_written = True

    print(json.dumps({
        "schema": "harness.sell.funnel.delete/v1",
        "ok": True,
        "anonymous_trial_id": target,
        "id_hash": digest,
        "dry_run": bool(args.dry_run),
        "events_removed": total_removed,
        "unparsed_lines_kept": unparsed_total,
        "tombstone_written": tombstone_written,
        "files": results,
    }, indent=2, ensure_ascii=False))
    return 0


def build_parser():
    parser = argparse.ArgumentParser(prog="funnel.py", description="SELL-06 local funnel replay (events + aggregated impressions).")
    sub = parser.add_subparsers(dest="command", required=True)

    def common(p):
        p.add_argument("--events", action="append", required=True, help="individual events JSONL file (repeatable)")
        p.add_argument("--impressions", action="append", default=[], help="aggregated impressions JSONL file (repeatable)")
        p.add_argument("--tombstones", default="", help="deletion tombstone JSONL file (optional)")

    p_validate = sub.add_parser("validate", help="validate the input files only")
    common(p_validate)
    p_validate.add_argument("--campaign-version", default=None, help="campaign version to report (optional)")

    p_report = sub.add_parser("report", help="validate and compute the funnel report (JSON on stdout)")
    common(p_report)
    p_report.add_argument("--as-of", default="", help="observation time (ISO 8601 UTC); default: now")
    p_report.add_argument("--campaign-version", default=None, help="campaign version to report; required when inputs span several")
    p_report.add_argument("--out", default="", help="also write the JSON report to this file")
    p_report.add_argument("--md", default="", help="also write the Markdown report to this file")

    p_optout = sub.add_parser("optout", help="append an opt_out event for one anonymous trial id")
    p_optout.add_argument("--events", required=True, help="events JSONL file to append the opt_out event to")
    p_optout.add_argument("--id", required=True, help="anonymous trial id (at-...)")
    p_optout.add_argument("--at", required=True, help="opt-out time (ISO 8601 UTC); later events of this id are ignored")
    p_optout.add_argument("--reason", default="", help="free-text reason kept on the opt_out event")

    p_delete = sub.add_parser("delete", help="remove every local event of one anonymous trial id and write a tombstone")
    p_delete.add_argument("--events", action="append", required=True, help="events JSONL file to delete from (repeatable)")
    p_delete.add_argument("--id", required=True, help="anonymous trial id (at-...)")
    p_delete.add_argument("--tombstone", default="", help="append a tombstone (id hash, no raw id) to this JSONL file")
    p_delete.add_argument("--at", default="", help="deletion time (ISO 8601 UTC); default: now")
    p_delete.add_argument("--dry-run", action="store_true", help="report what would be removed without changing files")
    return parser


def main(argv=None):
    parser = build_parser()
    args = parser.parse_args(argv)
    handlers = {"validate": cmd_validate, "report": cmd_report, "optout": cmd_optout, "delete": cmd_delete}
    try:
        return handlers[args.command](args, None)
    except InputError as error:
        sys.stderr.write("funnel.py: %s\n" % error)
        return 2


if __name__ == "__main__":
    sys.exit(main())

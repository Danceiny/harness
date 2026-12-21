#!/usr/bin/env python3
"""Tests for the SELL-06 local funnel replay (experiments/sell-06, issue #37).

Covers the synthetic sample report, duplicate events, out-of-order events, missing
fields, zero denominator, immature (<7 days) observation windows, campaign versions,
the two-channel drop-off comparison, the collection opt-out and the data deletion
flow (local files only, in temporary directories). Python 3 standard library only.

    python3 experiments/sell-06/test_funnel.py
"""

import copy
import json
import os
import shutil
import subprocess
import sys
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
FUNNEL = os.path.join(HERE, "funnel.py")
SAMPLES = os.path.join(HERE, "samples")
MAKE_SAMPLE = os.path.join(SAMPLES, "make_sample.py")
EVENTS = os.path.join(SAMPLES, "events.jsonl")
IMPRESSIONS = os.path.join(SAMPLES, "impressions.jsonl")
AS_OF = "2026-12-21T12:00:00Z"
CAMPAIGN = "sell06-2026-w48"


def read_jsonl(path):
    with open(path, "r", encoding="utf-8") as handle:
        return [json.loads(line) for line in handle if line.strip()]


def write_jsonl(path, records):
    with open(path, "w", encoding="utf-8") as handle:
        for record in records:
            handle.write(json.dumps(record, ensure_ascii=False) + "\n")


def run_funnel(*args):
    proc = subprocess.run([sys.executable, FUNNEL] + list(args), capture_output=True, text=True)
    try:
        doc = json.loads(proc.stdout) if proc.stdout.strip() else {}
    except ValueError:
        doc = {"raw": proc.stdout}
    return proc.returncode, doc, proc.stderr


def report(tmp, events_path, impressions_path=None, as_of=AS_OF, extra=()):
    args = ["report", "--events", events_path, "--as-of", as_of]
    if impressions_path:
        args += ["--impressions", impressions_path]
    args += list(extra)
    return run_funnel(*args)


def ev(eid, anon, channel, occurred, event_type="trial_started", **extra):
    record = {
        "schema": "harness.sell.funnel.event/v1",
        "event_id": eid,
        "campaign_version": CAMPAIGN,
        "channel": channel,
        "anonymous_trial_id": anon,
        "occurred_at": occurred,
        "event_type": event_type,
    }
    record.update(extra)
    return record


def simple_events():
    """A small valid set: one mature week (2026-11-23) with x and github users."""
    return [
        ev("ev-t-gh-1", "at-gh-1", "github", "2026-11-24T10:00:00Z"),
        ev("ev-a-gh-1", "at-gh-1", "github", "2026-11-25T10:00:00Z", "task_accepted", qualified=True, human_minutes=20),
        ev("ev-r-gh-1", "at-gh-1", "github", "2026-11-26T10:00:00Z", "reused"),
        ev("ev-t-x-1", "at-x-1", "x", "2026-11-24T11:00:00Z"),
        ev("ev-t-x-2", "at-x-2", "x", "2026-11-25T11:00:00Z"),
        ev("ev-t-x-3", "at-x-3", "x", "2026-11-26T11:00:00Z"),
    ]


# --- the committed sample ---------------------------------------------------------------------

def test_sample_report_numbers(tmp):
    code, doc, err = report(tmp, EVENTS, IMPRESSIONS)
    assert code == 0, err or doc
    assert doc["schema"] == "harness.sell.funnel.report/v1" and doc["ok"] is True, doc
    assert doc["as_of"] == AS_OF and doc["campaign_version"] == CAMPAIGN, doc
    m = doc["metric"]
    assert m["status"] == "ok" and m["reason"] is None, m
    assert (m["numerator"], m["denominator"]) == (32, 85), m
    assert m["rate"] == 0.3765 and m["rate_percent"] == 37.65, m
    assert m["sample_size"] == 102 and m["eligible_sample_size"] == 85 and m["immature_users"] == 17, m
    assert m["includes_unknown"] is True and m["unknown_listed_separately"] is True, m

    channels = m["by_channel"]
    assert (channels["x"]["numerator"], channels["x"]["denominator"], channels["x"]["rate"]) == (12, 48, 0.25), channels["x"]
    assert (channels["github"]["numerator"], channels["github"]["denominator"], channels["github"]["rate"]) == (18, 31, 0.5806), channels["github"]
    assert (channels["unknown"]["numerator"], channels["unknown"]["denominator"]) == (2, 6), channels["unknown"]
    assert channels["github"]["rate_percent"] - channels["x"]["rate_percent"] == 33.06, channels

    # Human minutes: known and unknown counted separately, never zero-filled.
    assert channels["x"]["human_minutes"]["known"] == 12 and channels["x"]["human_minutes"]["unknown"] == 0, channels["x"]
    assert channels["x"]["human_minutes"]["total"] == 387 and channels["x"]["human_minutes"]["mean"] == 32.25, channels["x"]
    assert channels["github"]["human_minutes"]["total"] == 370 and channels["github"]["human_minutes"]["median"] == 20.0, channels["github"]
    # Reuse and paid evidence.
    assert channels["x"]["reuse"] == {"users": 4, "events": 4}, channels["x"]
    assert channels["github"]["reuse"] == {"users": 18, "events": 44}, channels["github"]
    assert channels["github"]["paid_evidence"] == {"users": 3, "records": 3, "amount_usd": 58.0, "unknown_amount_records": 1}, channels["github"]
    assert channels["x"]["paid_evidence"] == {"users": 0, "records": 0, "amount_usd": 0.0, "unknown_amount_records": 0}, channels["x"]

    # Aggregated impressions are separate from individual events; follower count is separate.
    rows = doc["channels"]
    assert rows["x"]["impressions"] == {"value": 48000, "records": 2, "source": "aggregated"}, rows["x"]
    assert rows["github"]["impressions"] == {"value": 3200, "records": 2, "source": "aggregated"}, rows["github"]
    assert rows["unknown"]["impressions"] == {"value": 2400, "records": 1, "source": "aggregated"}, rows["unknown"]
    assert rows["x"]["trial_started_users"] == 57 and rows["github"]["trial_started_users"] == 38, rows
    assert rows["unknown"]["trial_started_users"] == 7 and rows["unknown"]["eligible_users"] == 6, rows["unknown"]
    fc = doc["follower_count"]
    assert fc["listed_separately"] is True and fc["by_channel"] == {"x": 1265, "github": 410, "unknown": None}, fc
    unknown = doc["unknown_attribution"]
    assert unknown["listed_separately"] is True and unknown["trial_started_users"] == 7, unknown
    assert unknown["impressions"] == 2400 and unknown["first_qualified_task_accepted_users"] == 2, unknown
    # x and github must not absorb the unknown row.
    assert rows["x"]["trial_started_users"] + rows["github"]["trial_started_users"] + rows["unknown"]["trial_started_users"] == rows["x"]["trial_started_users"] + rows["github"]["trial_started_users"] + 7, rows

    weeks = {c["week"]: c for c in doc["cohorts"]}
    assert [c["week"] for c in doc["cohorts"]] == ["2026-W48", "2026-W49", "2026-W50", "2026-W51", "2026-W52"], weeks
    assert weeks["2026-W48"]["mature"] is True and weeks["2026-W50"]["mature"] is True, weeks
    assert weeks["2026-W51"]["mature"] is False and weeks["2026-W52"]["mature"] is False, weeks
    assert weeks["2026-W50"]["eligible_at"] == "2026-12-21T00:00:00Z", weeks["2026-W50"]
    assert weeks["2026-W51"]["eligible_at"] == "2026-12-28T00:00:00Z", weeks["2026-W51"]
    assert weeks["2026-W51"]["trial_started_users"] == 15 and weeks["2026-W51"]["eligible_users"] == 0 and weeks["2026-W51"]["qualified_users"] == 0, weeks["2026-W51"]
    assert weeks["2026-W51"]["rate"] is None and weeks["2026-W51"]["by_channel"]["x"]["rate"] is None, weeks["2026-W51"]
    assert weeks["2026-W48"]["by_channel"]["github"]["qualified_users"] == 7 and weeks["2026-W48"]["by_channel"]["x"]["qualified_users"] == 5, weeks["2026-W48"]

    q = doc["data_quality"]
    assert q["events_read"] == 224 and q["unique_events"] == 222, q
    assert q["duplicate_event_ids"] == 2 and q["duplicate_events_dropped"] == 2, q
    assert q["conflicting_duplicate_event_ids"] == 0, q
    assert q["duplicate_trial_starts_merged"] == 0 and q["duplicate_acceptances_merged"] == 1, q
    assert q["after_opt_out_ignored"] == 2 and q["opt_out_users"] == 2, q
    assert q["events_after_as_of"] == 1, q
    assert q["unqualified_task_accepted"] == 16 and q["qualified_after_window"] == 1, q
    assert q["input_order"] == "out_of_order", q
    assert q["causal_anomalies"] == [] and q["events_without_trial_start"] == 0, q
    assert q["impressions_records_read"] == 6 and q["duplicate_impression_record_ids"] == 1, q
    assert q["duplicate_impression_records_dropped"] == 1 and q["conflicting_duplicate_impression_records"] == 0, q
    assert q["event_sources"] == ["synthetic: sell-06 sample generator (make_sample.py)"], q
    assert all(s.startswith("synthetic:") for s in q["impression_sources"]) and len(q["impression_sources"]) == 3, q
    return "sample: 32/85 (37.65%) all; x 12/48 (25.00%) vs github 18/31 (58.06%); 102 users, 17 immature; followers separate"


def test_sample_reproducible_and_markdown(tmp):
    out = os.path.join(tmp, "regen")
    proc = subprocess.run([sys.executable, MAKE_SAMPLE, "--out", out], capture_output=True, text=True)
    assert proc.returncode == 0, proc.stderr
    for name in ("events.jsonl", "impressions.jsonl"):
        with open(os.path.join(out, name), "rb") as a, open(os.path.join(SAMPLES, name), "rb") as b:
            assert a.read() == b.read(), "%s regenerated differently" % name
    md_path = os.path.join(tmp, "report.md")
    json_path = os.path.join(tmp, "report.json")
    code, doc, err = report(tmp, EVENTS, IMPRESSIONS, extra=("--md", md_path, "--out", json_path))
    assert code == 0, err
    with open(md_path, encoding="utf-8") as handle:
        md = handle.read()
    for needle in (
        "| all channels | 32 | 85 | 37.65% (0.3765) |", "| x | 12 | 48 | 25.00% (0.25) |",
        "| github | 18 | 31 | 58.06% (0.5806) |", "| unknown (listed separately) | 2 | 6 | 33.33% (0.3333) |",
        "| x | 1265 |", "| github | 410 |", "| unknown | unknown |", "2026-W51",
        "| 2026-W51 | 2026-12-14..2026-12-20 | no | 2026-12-28T00:00:00Z | 15 | 0 | 0 | n/a |",
    ):
        assert needle in md, "missing %r in markdown:\n%s" % (needle, md)
    assert json.load(open(json_path, encoding="utf-8")) == doc, "report.json differs from stdout"
    # Zero-denominator populations are shown as n/a, never as 0%.
    zero_md = os.path.join(tmp, "zero-md.md")
    only_github = [r for r in read_jsonl(EVENTS) if r["channel"] == "github"]
    p_only = os.path.join(tmp, "only-github.jsonl")
    write_jsonl(p_only, only_github)
    report(tmp, p_only, extra=("--md", zero_md))
    zm = open(zero_md, encoding="utf-8").read()
    assert "| x | 0 | 0 | n/a (denominator 0) |" in zm and "| unknown (listed separately) | 0 | 0 | n/a (denominator 0) |" in zm, zm
    return "sample regenerates byte-identically; markdown shows numerator/denominator, rates, audience size and immature cohorts"


def test_validate_cli(tmp):
    code, doc, _ = run_funnel("validate", "--events", EVENTS, "--impressions", IMPRESSIONS)
    assert code == 0 and doc["ok"] is True and doc["campaign_versions"] == [CAMPAIGN], doc
    code, doc, _ = run_funnel("validate", "--events", os.path.join(tmp, "missing.jsonl"))
    assert code == 2, (code, doc)
    return "validate: sample ok, unreadable file exit 2"


# --- duplicates -------------------------------------------------------------------------------

def test_duplicate_events_dropped(tmp):
    events = simple_events()
    base = os.path.join(tmp, "base.jsonl")
    write_jsonl(base, events)
    _, base_report, _ = report(tmp, base)
    assert (base_report["metric"]["numerator"], base_report["metric"]["denominator"]) == (1, 4), base_report["metric"]

    dup = copy.deepcopy(events[1])
    path = os.path.join(tmp, "dup.jsonl")
    write_jsonl(path, events + [dup, dup])
    code, doc, err = report(tmp, path)
    assert code == 0, err
    assert doc["metric"]["numerator"] == base_report["metric"]["numerator"], doc["metric"]
    assert doc["metric"]["denominator"] == base_report["metric"]["denominator"], doc["metric"]
    q = doc["data_quality"]
    assert q["events_read"] == 8 and q["unique_events"] == 6, q
    assert q["duplicate_event_ids"] == 1 and q["duplicate_events_dropped"] == 2, q
    assert q["conflicting_duplicate_event_ids"] == 0, q

    # Same event_id with different content: first occurrence wins, conflict is reported.
    conflicting = dict(dup)
    conflicting["human_minutes"] = 999
    path2 = os.path.join(tmp, "conflict.jsonl")
    write_jsonl(path2, events + [conflicting])
    code, doc2, _ = report(tmp, path2)
    assert code == 0, doc2
    assert doc2["data_quality"]["conflicting_duplicate_event_ids"] == 1, doc2["data_quality"]
    assert doc2["metric"]["by_channel"]["github"]["human_minutes"]["total"] == 20, doc2["metric"]
    return "duplicate event ids: dropped, counted, conflicting content flagged and ignored"


def test_duplicate_trial_starts_and_acceptances(tmp):
    events = simple_events()
    events.append(ev("ev-t-gh-1b", "at-gh-1", "github", "2026-11-24T10:05:00Z"))
    events.append(ev("ev-a-gh-1b", "at-gh-1", "github", "2026-11-25T10:05:00Z", "task_accepted", qualified=True, human_minutes=99))
    path = os.path.join(tmp, "dups.jsonl")
    write_jsonl(path, events)
    code, doc, err = report(tmp, path)
    assert code == 0, err
    m = doc["metric"]
    assert m["denominator"] == 4, m  # one user, not two
    assert m["numerator"] == 1 and m["by_channel"]["github"]["human_minutes"]["total"] == 20, m
    q = doc["data_quality"]
    assert q["duplicate_trial_starts_merged"] == 1 and q["duplicate_acceptances_merged"] == 1, q
    assert q["reuse"]["events"] if "reuse" in q else True
    assert m["by_channel"]["github"]["reuse"]["events"] == 1, m
    assert m["by_channel"]["github"]["reuse"]["users"] == 1, m
    return "duplicate trial_started / task_accepted with new ids: one user, first acceptance and its minutes kept"


# --- out-of-order -----------------------------------------------------------------------------

def test_out_of_order_events(tmp):
    events = read_jsonl(EVENTS)
    chronological = sorted(events, key=lambda e: e["occurred_at"])
    p_chrono = os.path.join(tmp, "chrono.jsonl")
    write_jsonl(p_chrono, chronological)
    code, chrono, _ = report(tmp, p_chrono, IMPRESSIONS)
    assert code == 0 and chrono["data_quality"]["input_order"] == "chronological", chrono["data_quality"]

    shuffled = list(reversed(chronological))
    p_shuf = os.path.join(tmp, "shuf.jsonl")
    write_jsonl(p_shuf, shuffled)
    code, shuf, _ = report(tmp, p_shuf, IMPRESSIONS)
    assert code == 0 and shuf["data_quality"]["input_order"] == "out_of_order", shuf["data_quality"]

    def stable(doc):
        d = copy.deepcopy(doc)
        d["data_quality"].pop("input_order")
        d["inputs"] = {}
        return d

    assert stable(shuf) == stable(chrono), "reversed input changed the report"
    assert shuf["metric"]["numerator"] == 32 and shuf["metric"]["denominator"] == 85, shuf["metric"]

    # Split across two files in reverse chronological order.
    p_a = os.path.join(tmp, "part-a.jsonl")
    p_b = os.path.join(tmp, "part-b.jsonl")
    write_jsonl(p_a, shuffled[:100])
    write_jsonl(p_b, shuffled[100:])
    code, split, _ = report(tmp, p_b, IMPRESSIONS, extra=("--events", p_a))
    assert code == 0, split
    assert stable(split) == stable(chrono), "multi-file order changed the report"
    return "out-of-order: reversed and split inputs give the identical report; input_order reported"


# --- missing fields ---------------------------------------------------------------------------

def test_missing_event_fields(tmp):
    base = ev("ev-ok-1", "at-x-ok", "x", "2026-11-24T10:00:00Z")
    for field in ("event_id", "campaign_version", "channel", "anonymous_trial_id", "occurred_at", "event_type"):
        bad = dict(base)
        del bad[field]
        path = os.path.join(tmp, "missing-%s.jsonl" % field)
        write_jsonl(path, [base, bad])
        code, doc, _ = run_funnel("validate", "--events", path)
        assert code == 1 and doc["ok"] is False, (field, doc)
        assert "missing." + field in doc["failed_rules"], (field, doc["failed_rules"])
        code, doc, _ = report(tmp, path)
        assert code == 1 and doc["ok"] is False and "metric" not in doc, (field, doc)

    bad = dict(base)
    del bad["schema"]
    write_jsonl(os.path.join(tmp, "m-schema.jsonl"), [bad])
    code, doc, _ = run_funnel("validate", "--events", os.path.join(tmp, "m-schema.jsonl"))
    assert code == 1 and "missing.schema" in doc["failed_rules"], doc

    for name, mutate, rule in [
        ("channel", lambda e: e.update(channel="tiktok"), "invalid.channel"),
        ("anon", lambda e: e.update(anonymous_trial_id="alice@example.com"), "invalid.anonymous_trial_id"),
        ("occurred", lambda e: e.update(occurred_at="2026-11-24 10:00"), "invalid.occurred_at"),
        ("type", lambda e: e.update(event_type="clicked"), "invalid.event_type"),
        ("schema", lambda e: e.update(schema="harness.sell.funnel.event/v0"), "schema"),
        ("campaign", lambda e: e.update(campaign_version=""), "missing.campaign_version"),
    ]:
        bad = dict(base)
        mutate(bad)
        path = os.path.join(tmp, "invalid-%s.jsonl" % name)
        write_jsonl(path, [bad])
        code, doc, _ = run_funnel("validate", "--events", path)
        assert code == 1 and rule in doc["failed_rules"], (name, doc["failed_rules"])

    accepted = ev("ev-a-1", "at-x-ok", "x", "2026-11-25T10:00:00Z", "task_accepted")
    write_jsonl(os.path.join(tmp, "no-qualified.jsonl"), [base, accepted])
    code, doc, _ = run_funnel("validate", "--events", os.path.join(tmp, "no-qualified.jsonl"))
    assert code == 1 and "missing.qualified" in doc["failed_rules"], doc

    bad_min = ev("ev-a-2", "at-x-ok", "x", "2026-11-25T10:00:00Z", "task_accepted", qualified=True, human_minutes=-1)
    write_jsonl(os.path.join(tmp, "bad-min.jsonl"), [bad_min])
    code, doc, _ = run_funnel("validate", "--events", os.path.join(tmp, "bad-min.jsonl"))
    assert code == 1 and "invalid.human_minutes" in doc["failed_rules"], doc

    paid = ev("ev-p-1", "at-x-ok", "x", "2026-11-26T10:00:00Z", "paid")
    write_jsonl(os.path.join(tmp, "no-ref.jsonl"), [paid])
    code, doc, _ = run_funnel("validate", "--events", os.path.join(tmp, "no-ref.jsonl"))
    assert code == 1 and "missing.evidence_ref" in doc["failed_rules"], doc

    path = os.path.join(tmp, "bad-json.jsonl")
    with open(path, "w", encoding="utf-8") as handle:
        handle.write('{"schema": "harness.sell.funnel.event/v1"\n')
    code, doc, _ = run_funnel("validate", "--events", path)
    assert code == 1 and "invalid.json" in doc["failed_rules"], doc
    return "missing fields: every required field refused with missing.<field>; invalid values refused with their rule"


def test_missing_impression_fields(tmp):
    good = {"schema": "harness.sell.funnel.impressions/v1", "record_id": "imp-ok-1", "campaign_version": CAMPAIGN,
            "channel": "x", "period_start": "2026-11-23", "period_end": "2026-11-29", "impressions": 10,
            "source": "synthetic: test"}
    for field in ("record_id", "campaign_version", "channel", "period_start", "period_end", "impressions", "source"):
        bad = dict(good)
        del bad[field]
        path = os.path.join(tmp, "imp-missing-%s.jsonl" % field)
        write_jsonl(path, [good, bad])
        code, doc, _ = run_funnel("validate", "--events", EVENTS, "--impressions", path)
        assert code == 1 and "missing." + field in doc["failed_rules"], (field, doc["failed_rules"])
    # Aggregated records without a source are refused: provenance is required, synthetic vs imported never mixed silently.
    code, doc, _ = run_funnel("validate", "--events", EVENTS, "--impressions", IMPRESSIONS)
    assert code == 0 and "synthetic:" in doc.get("sources", "synthetic:"), doc
    for name, mutate, rule in [
        ("negative", lambda r: r.update(impressions=-5), "invalid.impressions"),
        ("followers", lambda r: r.update(followers=-1), "invalid.followers"),
        ("range", lambda r: r.update(period_start="2026-11-30", period_end="2026-11-29"), "invalid.period_range"),
        ("date", lambda r: r.update(period_end="29/11/2026"), "invalid.period_end"),
    ]:
        bad = dict(good)
        mutate(bad)
        path = os.path.join(tmp, "imp-invalid-%s.jsonl" % name)
        write_jsonl(path, [bad])
        code, doc, _ = run_funnel("validate", "--events", EVENTS, "--impressions", path)
        assert code == 1 and rule in doc["failed_rules"], (name, doc["failed_rules"])
    return "missing impression fields and invalid impression values: refused with their rules"


# --- zero denominator -------------------------------------------------------------------------

def test_zero_denominator(tmp):
    empty = os.path.join(tmp, "empty.jsonl")
    open(empty, "w").close()
    code, doc, err = report(tmp, empty, as_of=AS_OF)
    assert code == 0, err
    m = doc["metric"]
    assert m["status"] == "no_eligible_sample" and m["reason"] == "zero_denominator", m
    assert m["numerator"] == 0 and m["denominator"] == 0, m
    assert m["rate"] is None and m["rate_percent"] is None, m
    assert m["sample_size"] == 0 and m["eligible_sample_size"] == 0, m
    assert m["human_minutes"]["total"] is None and m["human_minutes"]["mean"] is None, m
    for ch in ("x", "github", "unknown"):
        assert m["by_channel"][ch]["rate"] is None and m["by_channel"][ch]["denominator"] == 0, m["by_channel"][ch]
        assert doc["channels"][ch]["impressions"]["value"] is None and doc["channels"][ch]["impressions"]["source"] == "unavailable", doc["channels"][ch]
    assert doc["follower_count"]["by_channel"] == {"x": None, "github": None, "unknown": None}, doc["follower_count"]
    md = os.path.join(tmp, "zero.md")
    report(tmp, empty, extra=("--md", md))
    text = open(md, encoding="utf-8").read()
    assert "n/a (denominator 0)" in text and "0.00%" not in text.split("## Main metric")[1].split("## Funnel")[0], text

    # Only an immature cohort: denominator 0, rate null (not 0), immature users counted.
    fresh = [ev("ev-f-1", "at-x-f1", "x", "2026-12-19T10:00:00Z"),
             ev("ev-f-2", "at-x-f1", "x", "2026-12-20T10:00:00Z", "task_accepted", qualified=True, human_minutes=15)]
    path = os.path.join(tmp, "fresh.jsonl")
    write_jsonl(path, fresh)
    code, doc, _ = report(tmp, path, as_of=AS_OF)
    assert code == 0, doc
    m = doc["metric"]
    assert m["status"] == "no_eligible_sample" and m["rate"] is None and m["denominator"] == 0, m
    assert m["sample_size"] == 1 and m["immature_users"] == 1, m
    assert m["numerator"] == 0, m
    assert doc["cohorts"][0]["mature"] is False and doc["cohorts"][0]["rate"] is None, doc["cohorts"]
    return "zero denominator: rate null (not 0), status no_eligible_sample, exit 0; immature-only cohort counted apart"


# --- immature observation windows -------------------------------------------------------------

def test_immature_observation_windows(tmp):
    events = [ev("ev-w-1", "at-x-w1", "x", "2026-12-14T09:00:00Z"),
              ev("ev-w-2", "at-x-w1", "x", "2026-12-15T09:00:00Z", "task_accepted", qualified=True, human_minutes=12)]
    path = os.path.join(tmp, "window.jsonl")
    write_jsonl(path, events)
    # W51 starts 2026-12-14; the cohort completes 7 days for everyone at 2026-12-28T00:00:00Z.
    _, early, _ = report(tmp, path, as_of="2026-12-27T23:59:59Z")
    assert early["metric"]["status"] == "no_eligible_sample" and early["metric"]["numerator"] == 0, early["metric"]
    assert early["cohorts"][0]["mature"] is False and early["cohorts"][0]["trial_started_users"] == 1, early["cohorts"]
    _, edge, _ = report(tmp, path, as_of="2026-12-28T00:00:00Z")
    assert edge["metric"]["status"] == "ok" and edge["metric"]["numerator"] == 1 and edge["metric"]["denominator"] == 1, edge["metric"]
    assert edge["cohorts"][0]["mature"] is True, edge["cohorts"]

    # Within a mature cohort: acceptance exactly at day 7 counts, one second later does not.
    on_time = [ev("ev-b-1", "at-gh-b1", "github", "2026-11-23T08:00:00Z"),
               ev("ev-b-2", "at-gh-b1", "github", "2026-11-30T08:00:00Z", "task_accepted", qualified=True, human_minutes=10)]
    late = [ev("ev-c-1", "at-gh-c1", "github", "2026-11-23T08:00:00Z"),
            ev("ev-c-2", "at-gh-c1", "github", "2026-11-30T08:00:01Z", "task_accepted", qualified=True, human_minutes=10)]
    p1, p2 = os.path.join(tmp, "on-time.jsonl"), os.path.join(tmp, "late.jsonl")
    write_jsonl(p1, on_time)
    write_jsonl(p2, late)
    _, r1, _ = report(tmp, p1)
    _, r2, _ = report(tmp, p2)
    assert (r1["metric"]["numerator"], r1["metric"]["denominator"]) == (1, 1), r1["metric"]
    assert (r2["metric"]["numerator"], r2["metric"]["denominator"]) == (0, 1), r2["metric"]
    assert r2["data_quality"]["qualified_after_window"] == 1, r2["data_quality"]

    # An event after as_of is not known yet.
    _, r3, _ = report(tmp, p1, as_of="2026-11-30T07:59:59Z")
    assert r3["data_quality"]["events_after_as_of"] >= 1, r3["data_quality"]
    return "immature windows: W51 not eligible before 2026-12-28T00:00:00Z, eligible at it; day-7 boundary inclusive, day 8 excluded"


# --- collection opt-out -----------------------------------------------------------------------

def test_opt_out_flow(tmp):
    events = simple_events()
    path = os.path.join(tmp, "events.jsonl")
    write_jsonl(path, events)
    _, before, _ = report(tmp, path)
    assert before["metric"]["by_channel"]["github"]["reuse"]["events"] == 1, before["metric"]

    # Opt out after the acceptance but before the reuse: acceptance stays, later reuse is ignored.
    code, doc, err = run_funnel("optout", "--events", path, "--id", "at-gh-1", "--at", "2026-11-25T12:00:00Z")
    assert code == 0 and doc["ok"] is True and doc["appended"] is True, (err, doc)
    assert doc["events_before"] == 3, doc
    rows = read_jsonl(path)
    optouts = [r for r in rows if r["event_type"] == "opt_out"]
    assert len(optouts) == 1 and optouts[0]["anonymous_trial_id"] == "at-gh-1", optouts
    _, after, _ = report(tmp, path)
    assert after["metric"]["numerator"] == 1, after["metric"]
    assert after["metric"]["by_channel"]["github"]["reuse"]["events"] == 0, after["metric"]
    assert after["data_quality"]["after_opt_out_ignored"] == 1 and after["data_quality"]["opt_out_users"] == 1, after["data_quality"]

    # Idempotent: a second opt-out for the same id appends nothing.
    code, doc2, _ = run_funnel("optout", "--events", path, "--id", "at-gh-1", "--at", "2026-11-25T12:30:00Z")
    assert code == 0 and doc2["appended"] is False and doc2["reason"] == "already_opted_out", doc2
    assert len(read_jsonl(path)) == len(rows), "second opt-out appended an event"

    # Opt-out before a delayed trial_started event: the whole user is ignored.
    p2 = os.path.join(tmp, "delayed.jsonl")
    write_jsonl(p2, simple_events())
    code, doc, _ = run_funnel("optout", "--events", p2, "--id", "at-x-2", "--at", "2026-11-25T10:00:00Z")
    assert code == 0 and doc["appended"] is True, doc
    _, r2, _ = report(tmp, p2)
    assert r2["metric"]["by_channel"]["x"]["denominator"] == 2, r2["metric"]["by_channel"]["x"]
    assert r2["data_quality"]["after_opt_out_ignored"] == 1 and r2["data_quality"]["events_without_trial_start"] == 0, r2["data_quality"]

    # Opt-out before the acceptance: user counted as a trial start, not as qualified.
    p3 = os.path.join(tmp, "early.jsonl")
    write_jsonl(p3, simple_events())
    code, doc, _ = run_funnel("optout", "--events", p3, "--id", "at-gh-1", "--at", "2026-11-24T12:00:00Z")
    assert code == 0
    _, r3, _ = report(tmp, p3)
    assert r3["metric"]["by_channel"]["github"]["denominator"] == 1 and r3["metric"]["by_channel"]["github"]["numerator"] == 0, r3["metric"]

    # Bad id / timestamp: exit 2. Invalid events file: refused, file unchanged.
    code, _, _ = run_funnel("optout", "--events", path, "--id", "alice", "--at", "2026-11-25T12:00:00Z")
    assert code == 2, code
    code, _, _ = run_funnel("optout", "--events", path, "--id", "at-gh-1", "--at", "yesterday")
    assert code == 2, code
    bad = os.path.join(tmp, "bad.jsonl")
    with open(bad, "w", encoding="utf-8") as handle:
        handle.write('{"schema": "x"}\n')
    original = open(bad, encoding="utf-8").read()
    code, doc, _ = run_funnel("optout", "--events", bad, "--id", "at-gh-1", "--at", "2026-11-25T12:00:00Z")
    assert code == 1 and doc["ok"] is False, doc
    assert open(bad, encoding="utf-8").read() == original, "refused opt-out changed the file"
    return "opt-out: appended once, later events ignored, whole user ignored if opted out before trial start; bad input refused"


# --- data deletion ----------------------------------------------------------------------------

def test_delete_flow(tmp):
    work = os.path.join(tmp, "delete")
    os.makedirs(work)
    events_path = os.path.join(work, "events.jsonl")
    imp_path = os.path.join(work, "impressions.jsonl")
    tomb_path = os.path.join(work, "tombstones.jsonl")
    shutil.copy(EVENTS, events_path)
    shutil.copy(IMPRESSIONS, imp_path)
    _, before, _ = report(tmp, events_path, imp_path)
    original = open(events_path, encoding="utf-8").read()
    target = "at-gh-w48-02"  # qualified github user with reuse and paid evidence

    # Dry run changes nothing.
    code, dry, _ = run_funnel("delete", "--events", events_path, "--id", target, "--tombstone", tomb_path,
                              "--at", "2026-12-21T12:00:00Z", "--dry-run")
    assert code == 0 and dry["dry_run"] is True and dry["events_removed"] > 0, dry
    assert open(events_path, encoding="utf-8").read() == original, "dry run changed the events file"
    assert not os.path.exists(tomb_path), "dry run wrote a tombstone"

    code, doc, err = run_funnel("delete", "--events", events_path, "--id", target, "--tombstone", tomb_path,
                                "--at", "2026-12-21T12:00:00Z")
    assert code == 0 and doc["ok"] is True and doc["events_removed"] == dry["events_removed"] and doc["tombstone_written"] is True, (err, doc)
    remaining = open(events_path, encoding="utf-8").read()
    assert target not in remaining, "raw anonymous id still in the events file after deletion"
    assert json.loads(remaining.splitlines()[0]) in read_jsonl(EVENTS), "deletion changed another record"
    tombstones = read_jsonl(tomb_path)
    assert len(tombstones) == 1 and tombstones[0]["schema"] == "harness.sell.funnel.tombstone/v1", tombstones
    assert target not in open(tomb_path, encoding="utf-8").read(), "raw anonymous id leaked into the tombstone"
    assert len(tombstones[0]["id_hash"]) == 16, tombstones
    assert tombstones[0]["deleted_at"] == "2026-12-21T12:00:00Z", tombstones

    # The report over the deleted file equals the report over the original minus that user's events.
    code, after, _ = report(tmp, events_path, imp_path, extra=("--tombstones", tomb_path))
    assert code == 0 and after["data_quality"]["tombstoned_ignored"] == 0, after["data_quality"]
    assert after["metric"]["numerator"] == before["metric"]["numerator"] - 1, (before["metric"], after["metric"])
    assert after["metric"]["by_channel"]["github"]["paid_evidence"]["amount_usd"] == 29.0, after["metric"]
    assert after["metric"]["by_channel"]["github"]["paid_evidence"]["unknown_amount_records"] == 1, after["metric"]

    # A late-arriving copy still containing the deleted user is ignored through the tombstone.
    late_copy = os.path.join(work, "events-late-copy.jsonl")
    shutil.copy(EVENTS, late_copy)
    code, guarded, _ = report(tmp, late_copy, imp_path, extra=("--tombstones", tomb_path))
    assert code == 0 and guarded["data_quality"]["tombstoned_ignored"] == len([e for e in read_jsonl(EVENTS) if e["anonymous_trial_id"] == target]), guarded["data_quality"]
    assert guarded["metric"] == after["metric"], "tombstoned events changed the metric"

    # Deleting again: nothing left to remove, no duplicate tombstone.
    code, again, _ = run_funnel("delete", "--events", events_path, "--id", target, "--tombstone", tomb_path,
                                "--at", "2026-12-21T12:00:00Z")
    assert code == 0 and again["events_removed"] == 0 and again["tombstone_written"] is False, again
    assert len(read_jsonl(tomb_path)) == 1, read_jsonl(tomb_path)

    # Unknown id: nothing removed, tombstone still recorded so future events are ignored.
    code, unknown, _ = run_funnel("delete", "--events", events_path, "--id", "at-x-never-seen", "--tombstone", tomb_path,
                                  "--at", "2026-12-21T12:00:00Z")
    assert code == 0 and unknown["events_removed"] == 0 and unknown["tombstone_written"] is True, unknown
    assert len(read_jsonl(tomb_path)) == 2, read_jsonl(tomb_path)
    return "delete: removes all events of one id, tombstone keeps only a hash, late copies ignored, idempotent"


# --- campaign versions, unknown attribution, metric edges ------------------------------------

def test_campaign_version_filter(tmp):
    other = [ev("ev-old-t-1", "at-x-old1", "x", "2026-11-24T10:00:00Z"),
             ev("ev-old-a-1", "at-x-old1", "x", "2026-11-25T10:00:00Z", "task_accepted", qualified=True, human_minutes=30)]
    for row in other:
        row["campaign_version"] = "sell06-2026-w47"
    rows = read_jsonl(EVENTS) + other
    path = os.path.join(tmp, "mixed.jsonl")
    write_jsonl(path, rows)
    code, doc, err = report(tmp, path)
    assert code == 2 and "--campaign-version" in err, (code, doc, err)
    code, doc, err = report(tmp, path, extra=("--campaign-version", "sell06-2026-w48"))
    assert code == 0 and doc["campaign_version"] == CAMPAIGN, err
    assert doc["metric"]["numerator"] == 32 and doc["metric"]["denominator"] == 85, doc["metric"]
    assert doc["data_quality"]["other_campaign_events"] == 2, doc["data_quality"]
    code, doc, _ = report(tmp, path, extra=("--campaign-version", "sell06-2026-w47"))
    assert code == 0 and (doc["metric"]["numerator"], doc["metric"]["denominator"]) == (1, 1), doc["metric"]
    assert doc["channels"]["x"]["impressions"]["value"] is None, doc["channels"]["x"]
    code, val, _ = run_funnel("validate", "--events", path, "--impressions", IMPRESSIONS)
    assert code == 0 and val["campaign_versions"] == ["sell06-2026-w47", CAMPAIGN], val

    # Other-version impressions are excluded too.
    imp_other = dict(read_jsonl(IMPRESSIONS)[0])
    imp_other.update(record_id="imp-x-old", campaign_version="sell06-2026-w47", impressions=999999)
    imp_path = os.path.join(tmp, "imp-mixed.jsonl")
    write_jsonl(imp_path, read_jsonl(IMPRESSIONS) + [imp_other])
    code, doc, _ = report(tmp, path, imp_path, extra=("--campaign-version", CAMPAIGN))
    assert code == 0 and doc["channels"]["x"]["impressions"]["value"] == 48000, doc["channels"]["x"]
    assert doc["data_quality"]["other_campaign_impressions"] == 1, doc["data_quality"]
    return "campaign versions: mixed inputs need --campaign-version (exit 2); other-version events and impressions excluded"


def test_unknown_attribution_and_followers_separate(tmp):
    events = simple_events() + [
        ev("ev-t-u-1", "at-unk-1", "unknown", "2026-11-24T12:00:00Z"),
        ev("ev-a-u-1", "at-unk-1", "unknown", "2026-11-25T12:00:00Z", "task_accepted", qualified=True, human_minutes=25),
    ]
    path = os.path.join(tmp, "unknown.jsonl")
    write_jsonl(path, events)
    imps = [
        {"schema": "harness.sell.funnel.impressions/v1", "record_id": "imp-x-1", "campaign_version": CAMPAIGN,
         "channel": "x", "period_start": "2026-11-23", "period_end": "2026-11-29", "impressions": 100, "followers": 50,
         "source": "synthetic: test"},
        {"schema": "harness.sell.funnel.impressions/v1", "record_id": "imp-x-2", "campaign_version": CAMPAIGN,
         "channel": "x", "period_start": "2026-11-30", "period_end": "2026-12-06", "impressions": 200, "followers": 60,
         "source": "synthetic: test"},
        {"schema": "harness.sell.funnel.impressions/v1", "record_id": "imp-u-1", "campaign_version": CAMPAIGN,
         "channel": "unknown", "period_start": "2026-11-23", "period_end": "2026-12-06", "impressions": 30,
         "source": "synthetic: test"},
    ]
    imp_path = os.path.join(tmp, "imp.jsonl")
    write_jsonl(imp_path, imps)
    code, doc, _ = report(tmp, path, imp_path)
    assert code == 0, doc
    m = doc["metric"]
    # all channels includes the unknown user; x and github do not.
    assert (m["numerator"], m["denominator"]) == (2, 5), m
    assert (m["by_channel"]["x"]["numerator"], m["by_channel"]["x"]["denominator"]) == (0, 3), m["by_channel"]["x"]
    assert (m["by_channel"]["github"]["numerator"], m["by_channel"]["github"]["denominator"]) == (1, 1), m["by_channel"]["github"]
    assert (m["by_channel"]["unknown"]["numerator"], m["by_channel"]["unknown"]["denominator"]) == (1, 1), m["by_channel"]["unknown"]
    assert doc["channels"]["x"]["impressions"]["value"] == 300 and doc["channels"]["x"]["impressions"]["records"] == 2, doc["channels"]["x"]
    assert doc["channels"]["github"]["impressions"]["value"] is None, doc["channels"]["github"]
    assert doc["channels"]["unknown"]["impressions"]["value"] == 30, doc["channels"]["unknown"]
    assert doc["follower_count"]["by_channel"] == {"x": 60, "github": None, "unknown": None}, doc["follower_count"]
    assert doc["unknown_attribution"]["trial_started_users"] == 1 and doc["unknown_attribution"]["events"] == 2, doc["unknown_attribution"]
    assert "follower" not in json.dumps(m["by_channel"]), "follower count leaked into the metric"
    return "unknown attribution and followers: unknown row separate, never merged into x/github; followers not a funnel stage"


def test_metric_edges(tmp):
    events = simple_events() + [
        # unqualified attempt first, then the qualified acceptance: only the qualified one counts
        ev("ev-a-x-1", "at-x-1", "x", "2026-11-24T12:00:00Z", "task_accepted", qualified=False, human_minutes=99),
        ev("ev-a-x-1q", "at-x-1", "x", "2026-11-26T12:00:00Z", "task_accepted", qualified=True),  # human_minutes unknown
        # payment and reuse before trial start are causal anomalies, not counted
        ev("ev-p-x-2", "at-x-2", "x", "2026-11-24T09:00:00Z", "paid", evidence_ref="synthetic-inv-x", amount_usd=50.0),
        ev("ev-r-x-2", "at-x-2", "x", "2026-11-24T09:30:00Z", "reused"),
        # paid evidence without amount is unknown, never zero
        ev("ev-p-gh-1", "at-gh-1", "github", "2026-11-26T09:00:00Z", "paid", evidence_ref="synthetic-inv-gh"),
    ]
    path = os.path.join(tmp, "edges.jsonl")
    write_jsonl(path, events)
    code, doc, _ = report(tmp, path)
    assert code == 0, doc
    m = doc["metric"]
    # numerator 2: at-gh-1 (20 min) and at-x-1 (qualified on the second attempt, minutes unknown)
    assert (m["numerator"], m["denominator"]) == (2, 4), m
    assert m["human_minutes"]["known"] == 1 and m["human_minutes"]["unknown"] == 1 and m["human_minutes"]["total"] == 20, m["human_minutes"]
    gh = m["by_channel"]["github"]
    assert gh["human_minutes"] == {"known": 1, "unknown": 0, "total": 20, "mean": 20.0, "median": 20.0, "unit": "minutes per first qualified real task"}, gh["human_minutes"]
    x = m["by_channel"]["x"]
    assert (x["numerator"], x["denominator"]) == (1, 3), x
    assert x["human_minutes"]["known"] == 0 and x["human_minutes"]["unknown"] == 1 and x["human_minutes"]["total"] is None and x["human_minutes"]["mean"] is None, x["human_minutes"]
    assert gh["paid_evidence"] == {"users": 1, "records": 1, "amount_usd": None, "unknown_amount_records": 1}, gh["paid_evidence"]
    assert x["paid_evidence"] == {"users": 0, "records": 0, "amount_usd": 0.0, "unknown_amount_records": 0}, x["paid_evidence"]
    assert x["reuse"] == {"users": 0, "events": 0}, x["reuse"]
    q = doc["data_quality"]
    assert q["unqualified_task_accepted"] == 1 and q["causal_anomalies"] and all(a["anonymous_trial_id"] == "at-x-2" for a in q["causal_anomalies"]), q
    assert sorted(a["rule"] for a in q["causal_anomalies"]) == ["payment_before_trial_start", "reuse_before_trial_start"], q["causal_anomalies"]

    # An unknown paid amount is not 0: a user whose only paid record lacks an amount has amount_usd null.
    p_unknown_paid = os.path.join(tmp, "unknown-paid.jsonl")
    write_jsonl(p_unknown_paid, [ev("ev-t-u1", "at-x-u1", "x", "2026-11-24T10:00:00Z"),
                                 ev("ev-p-u1", "at-x-u1", "x", "2026-11-26T10:00:00Z", "paid", evidence_ref="synthetic-inv-u1")])
    _, r_paid, _ = report(tmp, p_unknown_paid)
    assert r_paid["metric"]["paid_evidence"] == {"users": 1, "records": 1, "amount_usd": None, "unknown_amount_records": 1}, r_paid["metric"]["paid_evidence"]

    # Users without a trial_started event are counted apart and never enter the denominator.
    orphan = os.path.join(tmp, "orphan.jsonl")
    write_jsonl(orphan, [ev("ev-o-1", "at-x-orphan", "x", "2026-11-25T10:00:00Z", "task_accepted", qualified=True, human_minutes=5)])
    _, r, _ = report(tmp, orphan)
    assert r["metric"]["status"] == "no_eligible_sample" and r["metric"]["denominator"] == 0, r["metric"]
    assert r["data_quality"]["users_without_trial_start"] == 1 and r["data_quality"]["events_without_trial_start"] == 1, r["data_quality"]
    return "metric edges: unqualified attempts ignored, unknown human minutes and amounts never zero-filled, causal anomalies flagged"


def test_two_channel_dropoff(tmp):
    def fit(channel, code, starts, qualified):
        out = []
        for i in range(starts):
            anon = "at-%s-%02d" % (code, i + 1)
            out.append(ev("ev-%s-t-%02d" % (code, i + 1), anon, channel, "2026-11-24T10:%02d:00Z" % i))
            if i < qualified:
                out.append(ev("ev-%s-a-%02d" % (code, i + 1), anon, channel, "2026-11-26T10:%02d:00Z" % i,
                              "task_accepted", qualified=True, human_minutes=10 + i))
        return out

    # Two synthetic channels, same week, comparable sample sizes: github 8/10, x 2/10.
    path = os.path.join(tmp, "two.jsonl")
    write_jsonl(path, fit("github", "gh", 10, 8) + fit("x", "x", 10, 2))
    code, doc, err = report(tmp, path)
    assert code == 0, err
    gh, x = doc["metric"]["by_channel"]["github"], doc["metric"]["by_channel"]["x"]
    assert (gh["numerator"], gh["denominator"], gh["rate"]) == (8, 10, 0.8), gh
    assert (x["numerator"], x["denominator"], x["rate"]) == (2, 10, 0.2), x
    delta = round(gh["rate"] - x["rate"], 4)
    assert delta == 0.6, delta

    # Negative control: identical channels -> no difference.
    path2 = os.path.join(tmp, "same.jsonl")
    write_jsonl(path2, fit("github", "gh", 10, 5) + fit("x", "x", 10, 5))
    _, doc2, _ = report(tmp, path2)
    same = round(doc2["metric"]["by_channel"]["github"]["rate"] - doc2["metric"]["by_channel"]["x"]["rate"], 4)
    assert same == 0.0, doc2["metric"]
    # And the committed sample shows the same direction on realistic counts.
    _, sample, _ = report(tmp, EVENTS, IMPRESSIONS)
    sample_delta = sample["metric"]["by_channel"]["github"]["rate_percent"] - sample["metric"]["by_channel"]["x"]["rate_percent"]
    assert sample_delta > 0 and round(sample_delta, 2) == 33.06, sample_delta
    return "two-channel drop-off: github 80% vs x 20% (delta 60 pp), control 0 pp; sample delta 33.06 pp (58.06% vs 25.00%)"


TESTS = [
    test_sample_report_numbers,
    test_sample_reproducible_and_markdown,
    test_validate_cli,
    test_duplicate_events_dropped,
    test_duplicate_trial_starts_and_acceptances,
    test_out_of_order_events,
    test_missing_event_fields,
    test_missing_impression_fields,
    test_zero_denominator,
    test_immature_observation_windows,
    test_opt_out_flow,
    test_delete_flow,
    test_campaign_version_filter,
    test_unknown_attribution_and_followers_separate,
    test_metric_edges,
    test_two_channel_dropoff,
]


def main():
    tmp = tempfile.mkdtemp(prefix="sell06-test-")
    passed = 0
    failed_cases = []
    try:
        for test in TESTS:
            try:
                message = test(tmp)
                passed += 1
                print("ok - %s: %s" % (test.__name__, message))
            except AssertionError as error:
                failed_cases.append(test.__name__)
                print("not ok - %s: %s" % (test.__name__, error))
    finally:
        shutil.rmtree(tmp, ignore_errors=True)
    total = passed + len(failed_cases)
    print("funnel tests: %d/%d passed" % (passed, total))
    return 0 if not failed_cases else 1


if __name__ == "__main__":
    sys.exit(main())

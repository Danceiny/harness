"""ATT-02 replay: the same event stream under both policies, against a MODELLED human.

Nobody was timed. The human here is a single server with the invented minutes in protocol.json;
"handling minutes" below are an output of that model, never a measurement.

  python3 -B replay.py            # run everything and print the summary
  python3 -B replay.py --write    # also write results/replay.json
"""
from __future__ import annotations

import argparse
import heapq
import json
from pathlib import Path
import sys

import scheduler
import streams
from scheduler import BATCH, PER_ITEM, decisions

HERE = Path(__file__).resolve().parent
RESULTS = HERE / "results" / "replay.json"


def protocol():
    return json.loads((HERE / "protocol.json").read_text(encoding="utf-8"))


def simulate(events, policy, config, human):
    """Replay one stream. The source is silent about an item the human has already answered."""
    state = decisions.empty_state()
    clock = sorted({event["at"] for event in events})
    heapq.heapify(clock)
    waiting = list(events)
    spans = {}          # (key, revision) -> {start, end, notified, how}
    answered, served, harmed, arrived = set(), {}, {}, {}
    count = {"interruptions": 0, "digests": 0, "sessions": 0, "decision_minutes": 0,
             "digest_minutes": 0, "decisions": 0}
    session, ready, reading, current = False, 0, 0, None

    def apply(event, now, how):
        before = {decisions._key(r): r["revision"] for r in state["pending"]}
        decisions.apply_events(state, [event])
        after = {decisions._key(r): r["revision"] for r in state["pending"]}
        for key, revision in before.items():
            if after.get(key) != revision:
                spans[key, revision].update(end=now, how="superseded" if key in after else how)
        for row in state["pending"]:
            key = decisions._key(row)
            if before.get(key) != row["revision"]:
                spans[key, row["revision"]] = dict(start=now, end=None, notified=None, how="open",
                                                   deadline=row["deadline"])
                arrived.setdefault(key, now)
                if row["active_harm"]:
                    harmed.setdefault(key, now)

    while clock:
        now = heapq.heappop(clock)
        while clock and clock[0] == now:
            heapq.heappop(clock)
        if current and now >= ready:
            row, current = current, None
            try:
                apply(scheduler.answer(state, row), now, "decided")
                answered.add(decisions._key(row))
            except ValueError:
                pass    # the item changed or went away while the human was on it: time is spent
        while waiting and waiting[0]["at"] <= now:
            event = waiting.pop(0)
            if decisions._key(event) not in answered:
                apply(event, now, "withdrawn")
                if event["action"] == "needs_human":
                    heapq.heappush(clock, scheduler.next_window(now, config))
        notices = scheduler.plan(decisions.queue_rows(state), now, policy, config)
        for receipt in scheduler.receipts(notices):
            decisions.apply_events(state, [receipt])
            spans[decisions._key(receipt), receipt["revision"]]["notified"] = now
        for notice in notices:
            count["interruptions"] += 1
            if notice["type"] == "digest":
                count["digests"] += 1
                reading += human["digest_minutes"]
            if not session:
                session, ready = True, now + human["reaction_minutes"]
                count["sessions"] += 1
        if session and current is None and now >= ready:
            told = [row for row in decisions.queue_rows(state) if not row["reminder_due"]]
            if reading:
                ready, reading = now + reading, 0
                count["digest_minutes"] += ready - now
            elif told:
                current = told[0]
                cost = max(1, round(human["decision_minutes"][current["kind"]]
                                    * human["decision_percent"] / 100))
                ready = now + cost
                count["decision_minutes"] += cost
                count["decisions"] += 1
                served.setdefault(decisions._key(current), now)
            else:
                session = False
        if session and ready > now:
            heapq.heappush(clock, ready)

    late = {key[3] for (key, _), s in spans.items() if s["deadline"] is not None
            and (s["end"] is None or s["end"] > s["deadline"])}
    omitted = {key[3] for (key, _), s in spans.items() if s["notified"] is None
               and (s["end"] is None or (s["deadline"] is not None and s["end"] > s["deadline"]))}
    unseen = sum(s["notified"] is None and s["how"] in ("withdrawn", "superseded")
                 for s in spans.values())
    latency = sorted(served[key] - at for key, at in harmed.items() if key in served)
    charged = count["sessions" if human["switch_charged_per"] == "session" else "interruptions"]
    count["switch_minutes"] = charged * human["switch_minutes"]
    count["handling_minutes"] = (count["switch_minutes"] + count["digest_minutes"]
                                 + count["decision_minutes"])
    return dict(count, missed_deadlines=sorted(late), omitted=sorted(omitted),
                gone_before_notified=unseen, urgent_items=len(harmed),
                urgent_unserved=len(harmed) - len(latency), urgent_latency=latency,
                other_wait=[served[key] - arrived[key] for key in served if key not in harmed])


def compare(events, config, human):
    before = simulate(events, PER_ITEM, config, human)
    after = simulate(events, BATCH, config, human)
    return {PER_ITEM: before, BATCH: after,
            "newly_missed": sorted(set(after["missed_deadlines"]) - set(before["missed_deadlines"])),
            "newly_omitted": sorted(set(after["omitted"]) - set(before["omitted"]))}


def reduction(before, after):
    return round(100 * (before - after) / before, 1) if before else 0.0


def totals(pairs):
    """Sum a list of comparisons into one row per policy."""
    out = {}
    for policy in (PER_ITEM, BATCH):
        runs = [pair[policy] for pair in pairs]
        latency = sorted(x for run in runs for x in run["urgent_latency"])
        waits = [x for run in runs for x in run["other_wait"]]
        out[policy] = {name: sum(run[name] for run in runs) for name in (
            "interruptions", "digests", "sessions", "decisions", "decision_minutes",
            "digest_minutes", "switch_minutes", "handling_minutes", "gone_before_notified",
            "urgent_items", "urgent_unserved")}
        out[policy].update(
            missed_deadlines=sum(len(run["missed_deadlines"]) for run in runs),
            omitted=sum(len(run["omitted"]) for run in runs),
            urgent_latency_mean=round(sum(latency) / len(latency), 1) if latency else None,
            urgent_latency_max=latency[-1] if latency else None,
            # Added after the first run, to show what batching costs; not part of the verdict.
            post_hoc_other_wait_mean=round(sum(waits) / len(waits), 1) if waits else None)
    for name in ("interruptions", "sessions", "handling_minutes"):
        out[name + "_reduction_percent"] = reduction(out[PER_ITEM][name], out[BATCH][name])
    out["newly_missed"] = sum(len(pair["newly_missed"]) for pair in pairs)
    out["newly_omitted"] = sum(len(pair["newly_omitted"]) for pair in pairs)
    return out


def evaluate(config, human, workload):
    primary, table = [], {}
    for name, events in workload.items():
        pair = compare(events, config, human)
        if name.startswith("mixed_day/"):
            primary.append(pair)
        else:
            table[name] = dict(totals([pair]), newly_missed_items=pair["newly_missed"],
                               newly_omitted_items=pair["newly_omitted"])
    each = [reduction(p[PER_ITEM]["interruptions"], p[BATCH]["interruptions"]) for p in primary]
    mixed = dict(totals(primary), per_seed_reduction_percent=each)
    return dict(mixed_day=mixed, **table)


def gate(table, target):
    """The pre-registered verdict. A recommendation only: nothing here switches a policy."""
    failures = []
    if table["mixed_day"]["interruptions_reduction_percent"] < target["interruption_reduction_percent"]:
        failures.append("mixed_day: interruptions fell by less than the target")
    for name, row in table.items():
        for what, limit in (("newly_missed", target["newly_missed_max"]),
                            ("newly_omitted", target["newly_omitted_max"])):
            if row[what] > limit:
                failures.append("%s: %s = %d" % (name, what, row[what]))
    return {"met": not failures, "failures": failures,
            "recommended_policy": PER_ITEM if failures else BATCH}


def brief(table, target):
    keep = ("interruptions_reduction_percent", "sessions_reduction_percent",
            "handling_minutes_reduction_percent", "newly_missed", "newly_omitted")
    rows = {name: dict({key: row[key] for key in keep},
                       handling_minutes=[row[PER_ITEM]["handling_minutes"],
                                         row[BATCH]["handling_minutes"]],
                       missed_deadlines=[row[PER_ITEM]["missed_deadlines"],
                                         row[BATCH]["missed_deadlines"]],
                       urgent_latency_max=[row[PER_ITEM]["urgent_latency_max"],
                                           row[BATCH]["urgent_latency_max"]])
            for name, row in table.items()}
    return dict(gate(table, target), streams=rows)


def run():
    rules = protocol()
    if streams.digest() != rules["workload_sha256"]:
        raise SystemExit("the workload is not the one pinned in protocol.json")
    workload = streams.all_streams()
    config, human, target = rules["scheduler"], rules["human_model"], rules["target"]
    table = evaluate(config, human, workload)
    sensitivity = []
    for side, base in (("human_model", human), ("scheduler", config)):
        for name, values in rules["sensitivity"][side].items():
            for value in values:
                changed = {"human_model": human, "scheduler": config}
                changed[side] = dict(base, **{name: value})
                row = brief(evaluate(changed["scheduler"], changed["human_model"], workload), target)
                sensitivity.append(dict(row, setting=name, value=value, base=base[name] == value))
    return {"schema": "harness.att02.replay/v1", "modelled_not_measured": True,
            "workload_sha256": rules["workload_sha256"], "verdict": gate(table, target),
            "streams": table, "sensitivity": sensitivity}


def show(result):
    line = "%-26s %13s %7s %11s %9s %9s %11s"
    print(line % ("stream (per_item>batch)", "interruptions", "cut", "minutes*", "missed",
                  "omitted", "urgent max"))
    for name, row in result["streams"].items():
        both = lambda key: "%s>%s" % (row[PER_ITEM][key], row[BATCH][key])  # noqa: E731
        print(line % (name, both("interruptions"), "%s%%" % row["interruptions_reduction_percent"],
                      both("handling_minutes"), both("missed_deadlines"), both("omitted"),
                      both("urgent_latency_max")))
    print("* modelled minutes, not measured")
    print("verdict: %s" % json.dumps(result["verdict"], ensure_ascii=False))


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--write", action="store_true")
    args = parser.parse_args(argv)
    result = run()
    show(result)
    if args.write:
        RESULTS.write_text(json.dumps(result, indent=1, sort_keys=True) + "\n", encoding="utf-8")
    return 0


if __name__ == "__main__":
    sys.exit(main())

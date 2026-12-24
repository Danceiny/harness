#!/usr/bin/env python3
"""Taste RSI T11 (#151) CLI: brief / compare / decide / replay / protocol.

  python3 -B experiments/taste/creation/create.py brief --task t11-hero-campaign --mode trend [--json]
  python3 -B experiments/taste/creation/create.py compare [--seed 20261224] [--critic helpful] [--json]
  python3 -B experiments/taste/creation/create.py decide [--json]
  python3 -B experiments/taste/creation/create.py replay [--seed 20261224] [--write] [--json]
  python3 -B experiments/taste/creation/create.py protocol [--check]

Offline, stdlib only, Python 3.9 compatible. No network, no model calls, no wall clock.
"""
from __future__ import annotations

import argparse
import json
import os
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
if HERE not in sys.path:
    sys.path.insert(0, HERE)

import brief as brief_mod  # noqa: E402
import compare as compare_mod  # noqa: E402
import decide as decide_mod  # noqa: E402
import judge as judge_mod  # noqa: E402
import playbook as playbook_mod  # noqa: E402
import preferences as preferences_mod  # noqa: E402
import protocol  # noqa: E402
import run as run_mod  # noqa: E402


def _emit(obj, as_json):
    if as_json:
        print(json.dumps(obj, indent=2, sort_keys=True, ensure_ascii=False))
    else:
        print(json.dumps(obj, sort_keys=True, ensure_ascii=False))


def cmd_protocol(args):
    try:
        doc = protocol.load_protocol(check=True)
    except protocol.CreationError as exc:
        print("not ok - %s: %s" % (exc.code, exc.message))
        return 1
    actual = protocol.protocol_sha256()
    if args.check:
        print("ok - creation protocol sha256=%s" % actual)
        return 0 if doc.get("protocol_sha256") == actual else 1
    _emit({"id": doc.get("id"), "protocol_sha256": doc.get("protocol_sha256"), "computed_sha256": actual,
           "ok": doc.get("protocol_sha256") == actual}, args.json)
    return 0


def cmd_brief(args):
    protocol_doc = protocol.load_protocol()
    task_doc = run_mod.load_tasks()
    task = next((t for t in task_doc["tasks"] if t["id"] == args.task), None)
    if task is None:
        print("not ok - unknown_task: %s" % args.task)
        return 1
    judgments = run_mod.load_judgments()
    judgment = run_mod._judgment_for(task, judgments, args.now)
    authorized = task.get("profile_authorized", True) is not False
    if authorized:
        report = preferences_mod.shared_reader().brief(args.now, authorized=True, task_id=task["id"])
        pref_view = preferences_mod.select_preferences(report, authorized=True)
    else:
        pref_view = preferences_mod.select_preferences(None, authorized=False)
    info = playbook_mod.select_playbook(task, strict=args.strict)
    built = brief_mod.build_brief(task, judgment if args.mode == "trend" else None, pref_view, None,
                                  args.mode, now=args.now, protocol_doc=protocol_doc, playbook_info=info)
    check = brief_mod.constraint_adherence(built, task)
    if args.json:
        print(json.dumps({"brief": built, "constraint_adherence": check}, indent=2, sort_keys=True, ensure_ascii=False))
    else:
        tc = built["trend_context"]
        print("ok - brief task=%s mode=%s important=%s variants=%s dropped=%s playbook=%s fallback=%s trend_injected=%s fatigue=%s stage=%s adherence=%s" % (
            built["task_id"], built["mode"], built["important"],
            ",".join(v["name"] for v in built["variants"]) or "-",
            ",".join(d["name"] for d in built["dropped_variants"]) or "-",
            built["playbook"]["name"], built["playbook"]["fallback"],
            tc["injected"], tc["fatigue_risk"], tc["stage"], check["ok"]))
    return 0


def cmd_compare(args):
    run = run_mod.run_creation(now=args.now, seed=args.seed, critic_name=args.critic, noise=args.noise)
    comparison = run["comparison"]
    if args.json:
        print(json.dumps({"comparison": comparison, "decision": run["decision"]}, indent=2, sort_keys=True, ensure_ascii=False))
        return 0
    for arm in ("plain", "trend"):
        a = comparison["arms"][arm]
        print("ok - arm %s wins=%d losses=%d ties=%d abstentions=%d both_failed=%d win_rate=%.4f adherence=%s improvement_rate=%s failures=%d tokens=%d cost=%.4f" % (
            arm, a["outcomes"]["wins"], a["outcomes"]["losses"], a["outcomes"]["ties"],
            a["outcomes"]["abstentions"], a["outcomes"]["both_failed"], a["blind_win_rate"]["value"],
            a["constraint_adherence"]["value"], a["improvement"]["improvement_rate"]["value"],
            len(a["failures"]), a["cost"]["totals"]["total_tokens"], a["cost"]["totals"]["simulated_cost_usd"]))
    mmi = comparison["mmi"]
    print("ok - mmi outcome=%s plain=%s trend=%s absolute_margin=%s relative_change_pct=%s" % (
        mmi["outcome"], mmi["plain_win_rate"], mmi["trend_win_rate"], mmi["absolute_margin"], mmi["relative_change_pct"]))
    print("ok - decision=%s reasons=%s" % (run["decision"]["decision"], ",".join(r["rule"] for r in run["decision"]["reasons"])))
    print(run_mod.summary_line(run))
    return 0


def cmd_decide(args):
    protocol_doc = protocol.load_protocol()
    run = run_mod.run_creation(now=args.now, seed=args.seed, critic_name=args.critic)
    decision = run["decision"]
    if args.json:
        print(json.dumps(decision, indent=2, sort_keys=True, ensure_ascii=False))
    else:
        print("ok - decision=%s owner_decision_required=%s auto_adopt=%s" % (
            decision["decision"], decision["owner_decision_required"], decision["auto_adopt"]))
        for reason in decision["reasons"]:
            print("ok - reason %s: %s" % (reason["rule"], reason["detail"]))
    return 0


def cmd_replay(args):
    run = run_mod.run_creation(now=args.now, seed=args.seed, critic_name=args.critic)
    if args.write:
        run_mod.write_results(run)
    if args.json:
        print(json.dumps({"comparison": run["comparison"], "decision": run["decision"], "summary": run_mod.summary_line(run)},
                         indent=2, sort_keys=True, ensure_ascii=False))
        return 0
    for arm in ("plain", "trend"):
        a = run["comparison"]["arms"][arm]
        print("ok - arm %s wins=%d losses=%d ties=%d abstentions=%d both_failed=%d win_rate=%.4f adherence=%s improvement_rate=%s diversity_surfaces=%s tokens=%d cost=%.4f failures=%d" % (
            arm, a["outcomes"]["wins"], a["outcomes"]["losses"], a["outcomes"]["ties"],
            a["outcomes"]["abstentions"], a["outcomes"]["both_failed"], a["blind_win_rate"]["value"],
            a["constraint_adherence"]["value"], a["improvement"]["improvement_rate"]["value"],
            ",".join(a["diversity"]["distinct_surfaces"]), a["cost"]["totals"]["total_tokens"],
            a["cost"]["totals"]["simulated_cost_usd"], len(a["failures"])))
    mmi = run["comparison"]["mmi"]
    print("ok - mmi outcome=%s plain_win_rate=%.4f trend_win_rate=%.4f absolute_margin=%+.4f relative_change_pct=%s meaningful_gain=%s" % (
        mmi["outcome"], mmi["plain_win_rate"], mmi["trend_win_rate"], mmi["absolute_margin"],
        mmi["relative_change_pct"], mmi["meaningful_gain"]))
    print("ok - decision=%s reasons=%s" % (run["decision"]["decision"], ",".join(r["rule"] for r in run["decision"]["reasons"])))
    print("ok - judge_blind=%s protocol_sha256=%s result_digest=%s" % (
        str(run["comparison"]["blind_check"]["blind"]).lower(), run["protocol_sha256"][:12], run["comparison"]["result_digest"][:12]))
    print(run_mod.summary_line(run))
    return 0


def build_parser():
    parser = argparse.ArgumentParser(prog="create.py", description="Taste RSI T11 trend-informed creation CLI")
    sub = parser.add_subparsers(dest="command")

    brief_p = sub.add_parser("brief", help="build one brief for a task")
    brief_p.add_argument("--task", required=True)
    brief_p.add_argument("--mode", choices=list(brief_mod.MODES), default="plain")
    brief_p.add_argument("--now", default=run_mod.DEFAULT_NOW)
    brief_p.add_argument("--strict", action="store_true", help="refuse a missing domain playbook instead of falling back")
    brief_p.add_argument("--json", action="store_true")

    compare_p = sub.add_parser("compare", help="run the equal-budget blind comparison")
    compare_p.add_argument("--seed", type=int, default=run_mod.DEFAULT_SEED)
    compare_p.add_argument("--critic", choices=["helpful", "harmful"], default="helpful")
    compare_p.add_argument("--noise", type=float, default=None)
    compare_p.add_argument("--now", default=run_mod.DEFAULT_NOW)
    compare_p.add_argument("--json", action="store_true")

    decide_p = sub.add_parser("decide", help="apply the decision rules to the comparison")
    decide_p.add_argument("--seed", type=int, default=run_mod.DEFAULT_SEED)
    decide_p.add_argument("--critic", choices=["helpful", "harmful"], default="helpful")
    decide_p.add_argument("--now", default=run_mod.DEFAULT_NOW)
    decide_p.add_argument("--json", action="store_true")

    replay_p = sub.add_parser("replay", help="run the whole pipeline and print one assertable last line")
    replay_p.add_argument("--seed", type=int, default=run_mod.DEFAULT_SEED)
    replay_p.add_argument("--critic", choices=["helpful", "harmful"], default="helpful")
    replay_p.add_argument("--now", default=run_mod.DEFAULT_NOW)
    replay_p.add_argument("--write", action="store_true", help="write results/ under experiments/taste/creation/")
    replay_p.add_argument("--json", action="store_true")

    proto_p = sub.add_parser("protocol", help="print or check the frozen protocol sha256")
    proto_p.add_argument("--check", action="store_true")
    proto_p.add_argument("--json", action="store_true")
    return parser


def main(argv=None):
    parser = build_parser()
    args = parser.parse_args(argv)
    try:
        if args.command == "brief":
            return cmd_brief(args)
        if args.command == "compare":
            return cmd_compare(args)
        if args.command == "decide":
            return cmd_decide(args)
        if args.command == "replay":
            return cmd_replay(args)
        if args.command == "protocol":
            return cmd_protocol(args)
    except protocol.CreationError as exc:
        print("not ok - %s: %s" % (exc.code, exc.message))
        if getattr(args, "json", False):
            print(json.dumps({"ok": False, "error": exc.as_dict()}, sort_keys=True, ensure_ascii=False))
        return 1
    parser.print_help()
    return 2


if __name__ == "__main__":
    raise SystemExit(main())

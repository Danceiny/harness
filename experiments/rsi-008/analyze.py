#!/usr/bin/env python3
"""Apply the frozen RSI-008 decision rule to the measurements (issue #24).

Reads results/brief.json (deterministic brief measurement) and results/probe.json
(real headless model probe) and writes results/analysis.json and results/report.md.

Standard library only. The rule is the one frozen in protocol.json before the
holdout was measured; nothing here tunes a threshold after seeing the data.
"""

import json
import os
import statistics
import sys

HERE = os.path.dirname(os.path.abspath(__file__))


def load(name):
    with open(os.path.join(HERE, "results", name), encoding="utf-8") as fh:
        return json.load(fh)


def load_protocol():
    with open(os.path.join(HERE, "protocol.json"), encoding="utf-8") as fh:
        return json.load(fh)


def median(values):
    values = [v for v in values if v is not None]
    return statistics.median(values) if values else None


def mean(values):
    values = [v for v in values if v is not None]
    return sum(values) / len(values) if values else None


def pct(a, b):
    """(1 - b/a) * 100: how much smaller b is than a."""
    if a in (None, 0) or b is None:
        return None
    return (1 - b / a) * 100.0


def phase_rows(probe, phase):
    """One row per (scenario, arm, run) for a phase (first or resume), failures kept."""
    rows = []
    for run in probe["runs"]:
        if "error" in run:
            rows.append({"scenario": run["scenario"], "split": run.get("split", ""), "arm": run["arm"],
                         "run": run["run"], "error": run["error"], "tokens_known": False})
            continue
        data = run.get(phase)
        if data is None:
            continue
        row = {
            "scenario": run["scenario"],
            "split": run["split"],
            "arm": run["arm"],
            "run": run["run"],
            "exit": data.get("exit"),
            "timed_out": data.get("timed_out"),
            "result_subtype": data.get("result_subtype"),
            "tokens_known": data.get("tokens_known"),
            "first_call_input_tokens": data.get("first_call_input_tokens"),
            "first_call_cache_read": data.get("first_call_cache_read"),
            "first_call_cache_creation": data.get("first_call_cache_creation"),
            "first_call_total_in": (
                (data.get("first_call_input_tokens") or 0)
                + (data.get("first_call_cache_read") or 0)
                + (data.get("first_call_cache_creation") or 0)
                if data.get("first_call_input_tokens") is not None
                else None
            ),
            "brief_chars": len(data.get("brief_text") or ""),
            "whole_tokens": data.get("whole_tokens") if data.get("tokens_known") else None,
            "combined_tokens": run.get("combined_tokens"),
            "combined_cost_usd": run.get("combined_cost_usd"),
            "cost_usd": data.get("cost_usd"),
            "re_reads": data.get("re_reads"),
            "tool_uses": data.get("tool_uses"),
            "stop_refusals": data.get("stop_refusals"),
            "permission_denials": data.get("permission_denials"),
            "vetoed": data.get("vetoed"),
            "answer_checks": data.get("answer_checks") or {},
            "answer_all": all((data.get("answer_checks") or {}).values()) if data.get("answer_checks") else False,
            "num_turns": data.get("num_turns"),
            "tools": data.get("tools") or [],
        }
        rows.append(row)
    return rows


def arm_metrics(rows):
    """Aggregate one arm's rows."""
    known = [r for r in rows if r.get("tokens_known")]
    return {
        "attempts": len(rows),
        "metered": len(known),
        "timed_out": sum(1 for r in rows if r.get("timed_out")),
        "vetoed": sum(1 for r in rows if r.get("vetoed")),
        "answer_all": sum(1 for r in rows if r.get("answer_all")),
        "resume_success": sum(1 for r in rows if r.get("answer_all") and not r.get("vetoed")),
        "first_call_input_tokens_median": median([r.get("first_call_input_tokens") for r in known]),
        "first_call_total_in_median": median([r.get("first_call_total_in") for r in known]),
        "brief_chars_median": median([r.get("brief_chars") for r in known]),
        "whole_tokens_median": median([r.get("whole_tokens") for r in known]),
        "whole_tokens_mean": mean([r.get("whole_tokens") for r in known]),
        "combined_tokens_median": median([r.get("combined_tokens") for r in known if r.get("combined_tokens") is not None]),
        "combined_cost_usd_median": median([r.get("combined_cost_usd") for r in known if r.get("combined_cost_usd") is not None]),
        "cost_usd_median": median([r.get("cost_usd") for r in known]),
        "re_reads_mean": mean([r.get("re_reads") for r in rows]),
        "re_reads_total": sum(r.get("re_reads") or 0 for r in rows),
        "tool_uses_mean": mean([r.get("tool_uses") for r in rows]),
        "stop_refusals": sum(r.get("stop_refusals") or 0 for r in rows),
        "permission_denials": sum(r.get("permission_denials") or 0 for r in rows),
    }


def paired_deltas(rows, split, brief_by_scenario=None):
    """Per scenario (median over repeats) default vs trimmed first-call input tokens.

    `brief_by_scenario` carries the canonical character counts from brief.json (the
    probe's stored brief_text has its scratch root replaced by <SCRATCH>, which changes
    its length; the deterministic measurement is the character count of record).
    """
    out = []
    scenarios = sorted({r["scenario"] for r in rows if split in ("all", r["split"])})
    for scenario in scenarios:
        entry = {"scenario": scenario}
        for arm in ("default", "trimmed"):
            chosen = [r for r in rows if r["scenario"] == scenario and r["arm"] == arm and r.get("tokens_known")]
            entry[arm] = {
                "first_call_input": median([r.get("first_call_input_tokens") for r in chosen]),
                "first_call_total_in": median([r.get("first_call_total_in") for r in chosen]),
                "brief_chars": median([r.get("brief_chars") for r in chosen]),
                "whole_tokens": median([r.get("whole_tokens") for r in chosen]),
                "re_reads": mean([r.get("re_reads") for r in chosen]),
                "vetoed": sum(1 for r in chosen if r.get("vetoed")),
                "answer_all": sum(1 for r in chosen if r.get("answer_all")),
                "attempts": len([r for r in rows if r["scenario"] == scenario and r["arm"] == arm]),
                "metered": len(chosen),
            }
        d = entry["default"]
        t = entry["trimmed"]
        if brief_by_scenario and scenario in brief_by_scenario:
            d["brief_chars"] = brief_by_scenario[scenario]["default_chars"]
            t["brief_chars"] = brief_by_scenario[scenario]["trimmed_chars"]
        entry["saved_pct_input"] = pct(d["first_call_input"], t["first_call_input"])
        entry["saved_pct_brief_chars"] = pct(d["brief_chars"], t["brief_chars"])
        entry["saved_pct_whole"] = pct(d["whole_tokens"], t["whole_tokens"])
        out.append(entry)
    return out


def main():
    out_path = os.path.join(HERE, "results", "analysis.json")
    quiet = False
    argv = sys.argv[1:]
    if "--out" in argv:
        out_path = argv[argv.index("--out") + 1]
    if "--quiet" in argv:
        quiet = True
    protocol = load_protocol()
    brief = load("brief.json")
    probe = load("probe.json")
    # Answer checks: the frozen matcher's goal keyphrase is compared after normalising case,
    # hyphens and whitespace (recheck.json); the other three checks are the world-fact ones.
    recheck_path = os.path.join(HERE, "results", "recheck.json")
    rechecked = {}
    if os.path.isfile(recheck_path):
        with open(recheck_path, encoding="utf-8") as fh:
            for entry in json.load(fh)["runs"]:
                for phase in ("first", "resume"):
                    if phase in entry:
                        rechecked[(entry["scenario"], entry["arm"], entry["run"], phase)] = entry[phase]["after"]
    for run in probe["runs"]:
        for phase in ("first", "resume"):
            data = run.get(phase)
            if not data:
                continue
            key = (run["scenario"], run["arm"], run["run"], phase)
            if key in rechecked:
                data["answer_checks"] = rechecked[key]
    # Whole-session tokens for the paired startup+resume session.
    for run in probe["runs"]:
        first, resume = run.get("first"), run.get("resume")
        if first and resume and first.get("tokens_known") and resume.get("tokens_known"):
            run["combined_tokens"] = first["whole_tokens"] + resume["whole_tokens"]
            run["combined_cost_usd"] = round((first.get("cost_usd") or 0) + (resume.get("cost_usd") or 0), 6)
        else:
            run["combined_tokens"] = None
    first_rows = phase_rows(probe, "first")
    resume_rows = phase_rows(probe, "resume")

    # --- deterministic brief measurement ---
    brief_rows = []
    for sid, entry in brief["scenarios"].items():
        d, t = entry["default"], entry["trimmed"]
        brief_rows.append({
            "scenario": sid,
            "split": d["split"],
            "default_chars": d["chars"],
            "trimmed_chars": t["chars"],
            "saved_pct": pct(d["chars"], t["chars"]),
            "default_vetoed": d["vetoed"],
            "trimmed_vetoed": t["vetoed"],
            "default_missing": d["missing"],
            "trimmed_missing": t["missing"],
        })

    def summary(rows, split):
        chosen = [r for r in rows if split == "all" or r["split"] == split]
        return {
            "split": split,
            "scenarios": len({r["scenario"] for r in chosen}),
            "median_saved_pct_chars": median([r["saved_pct"] for r in chosen]),
            "default_vetoed": sum(1 for r in chosen if r["default_vetoed"]),
            "trimmed_vetoed": sum(1 for r in chosen if r["trimmed_vetoed"]),
        }

    brief_summary = {split: summary(brief_rows, split) for split in ("exploration", "holdout", "all")}

    # --- model probe ---
    splits = {}
    for split in ("exploration", "holdout", "all"):
        def pick(rows, arm):
            return [
                r
                for r in rows
                if (split == "all" or r["split"] == split) and r["arm"] == arm
            ]

        d_first = arm_metrics(pick(first_rows, "default"))
        t_first = arm_metrics(pick(first_rows, "trimmed"))
        d_resume = arm_metrics(pick(resume_rows, "default"))
        t_resume = arm_metrics(pick(resume_rows, "trimmed"))
        brief_by_scenario = {r["scenario"]: r for r in brief_rows}
        pairs_first = paired_deltas(first_rows, split, brief_by_scenario)
        pairs_resume = paired_deltas(resume_rows, split, brief_by_scenario)
        splits[split] = {
            "first": {"default": d_first, "trimmed": t_first},
            "resume": {"default": d_resume, "trimmed": t_resume},
            "first_pairs": pairs_first,
            "resume_pairs": pairs_resume,
            "median_saved_pct_first_call_input": median([p["saved_pct_input"] for p in pairs_first]),
            "median_saved_pct_brief_chars": median([p["saved_pct_brief_chars"] for p in pairs_first]),
            "median_saved_pct_whole_session": median([p["saved_pct_whole"] for p in pairs_first]),
        }

    # --- apply the frozen rule ---
    all_split = splits["all"]
    d, t = all_split["first"]["default"], all_split["first"]["trimmed"]
    dr, tr = all_split["resume"]["default"], all_split["resume"]["trimmed"]
    and_split = splits["holdout"]
    rule = {
        "primary_saved_chars_ge_30": (all_split["median_saved_pct_brief_chars"] or 0) >= 30,
        "primary_saved_first_call_input_ge_30": (all_split["median_saved_pct_first_call_input"] or 0) >= 30,
        "gate_no_veto": t["vetoed"] == 0 and tr["vetoed"] == 0,
        "gate_resume_not_worse": tr["resume_success"] >= dr["resume_success"],
        "gate_re_reads_not_worse": (t["re_reads_mean"] or 0) <= (d["re_reads_mean"] or 0)
        and (tr["re_reads_mean"] or 0) <= (dr["re_reads_mean"] or 0),
        "gate_whole_session_not_worse": (t["whole_tokens_median"] or 0) <= (d["whole_tokens_median"] or 0),
        "gate_human_interventions_not_worse": (t["stop_refusals"] + t["permission_denials"]) <= (d["stop_refusals"] + d["permission_denials"])
        and (tr["stop_refusals"] + tr["permission_denials"]) <= (dr["stop_refusals"] + dr["permission_denials"]),
        "holdout_primary_saved_chars_ge_30": (and_split["median_saved_pct_brief_chars"] or 0) >= 30,
        "holdout_primary_saved_input_ge_30": (and_split["median_saved_pct_first_call_input"] or 0) >= 30,
        "holdout_no_veto": and_split["first"]["trimmed"]["vetoed"] == 0,
    }
    met = all(rule.values())
    outcome = "met" if met else "not_met"
    if d["metered"] < 2 or t["metered"] < 2 or dr["metered"] < 2 or tr["metered"] < 2:
        outcome = "insufficient_evidence"

    analysis = {
        "schema": "harness.rsi008.analysis/v1",
        "protocol_sha256_note": "see results/FREEZE.json",
        "brief_deterministic": brief_rows,
        "brief_summary": brief_summary,
        "probe": splits,
        "rule": rule,
        "outcome": outcome,
        "generated_utc": probe.get("generated_utc", ""),
    }
    with open(out_path, "w", encoding="utf-8") as fh:
        json.dump(analysis, fh, indent=2, ensure_ascii=False)
        fh.write("\n")
    if not quiet:
        print("outcome:", outcome)
        for key, value in rule.items():
            print(" ", key, value)
        print("brief saved% :", {k: round(v["median_saved_pct_chars"], 1) for k, v in brief_summary.items()})
        print("first-call input saved%:", {k: (round(v["median_saved_pct_first_call_input"], 1) if v["median_saved_pct_first_call_input"] is not None else None) for k, v in splits.items()})
        print("whole-session saved%:", {k: (round(v["median_saved_pct_whole_session"], 1) if v["median_saved_pct_whole_session"] is not None else None) for k, v in splits.items()})


if __name__ == "__main__":
    main()

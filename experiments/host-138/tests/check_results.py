#!/usr/bin/env python3
"""Check the committed HOST-138 result files (issue #138) offline.

  * every results/<host>.json carries a 12-round bench and a 6-round control;
  * all six mode orders are present in every period of six rounds, with the second reversed;
  * medians, launch-to-script and admission medians, Node CPU, peak RSS and builds/s recompute
    from the raw rows (within 1e-6 relative), and the summary's throughput_ratio matches;
  * every agent row and the summary carry the same output sha256 per host;
  * wins vs fixed and vs direct are recounted from the rows;
  * no machine-specific home paths or e-mail addresses are committed.

Standard library only. Exit 0 when every check passes.
"""
from __future__ import annotations

import json
import re
import statistics
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent
RESULTS = ROOT / "results"
MODES = ("baseline", "fixed", "adaptive")


def close(a, b, tol=1e-6):
    return abs(a - b) <= tol * max(1.0, abs(a), abs(b))


def main() -> int:
    passed = 0
    failed = []

    def ok(name, condition, detail=""):
        nonlocal passed
        if condition:
            passed += 1
        else:
            failed.append(f"{name}: {detail}")

    files = sorted(RESULTS.glob("*.json"))
    ok("result files present", len(files) >= 2, f"found {[f.name for f in files]}")

    for path in files:
        doc = json.loads(path.read_text(encoding="utf-8"))
        tag = path.name
        ok(f"{tag} schema", doc.get("schema") == "harness.host138.results/v1", str(doc.get("schema")))
        ok(f"{tag} binary sha256", isinstance(doc.get("binary", {}).get("sha256"), str)
           and len(doc["binary"]["sha256"]) == 64, str(doc.get("binary")))
        ok(f"{tag} host facts", all(doc.get("host", {}).get(k) for k in ("os", "arch", "node", "logical_cpus")),
           str(doc.get("host")))
        for section, rounds in (("bench", 12), ("control", 6)):
            block = doc.get(section)
            if not block:
                ok(f"{tag} {section} present", False, "missing")
                continue
            rows, summary = block["rows"], block["summary"]
            ok(f"{tag} {section} rounds", summary["rounds"] == rounds and len(rows) == rounds * 3,
               f"{summary.get('rounds')} rounds, {len(rows)} rows")
            ok(f"{tag} {section} agents/packages", summary["agents"] == 4 and summary["packages"] == 2,
               f"agents={summary['agents']} packages={summary['packages']}")
            # Every mode once per round, and the six position orders per period of six rounds.
            by_round = {}
            for row in rows:
                by_round.setdefault(row["round"], []).append(row)
            ok(f"{tag} {section} modes per round",
               all(sorted(r["mode"] for r in group) == sorted(MODES) for group in by_round.values()),
               "a round is missing a mode")
            orders = []
            for start in range(0, rounds, 6):
                period = [
                    tuple(r["mode"] for r in sorted(by_round[i + 1], key=lambda x: x["position"]))
                    for i in range(start, start + 6)
                ]
                # The script rotates the three orders, then reverses them for the next three
                # rounds (i // 3 odd), so each six-round period is three orders and their reverses.
                expected = [MODES[k:] + MODES[:k] for k in range(3)]
                expected += [order[::-1] for order in expected]
                ok(f"{tag} {section} orders {start + 1}..{start + 6}",
                   period == expected, str(period))
                orders.extend(period)
            ok(f"{tag} {section} hashes equal",
               len({r["sha256"] for r in rows}) == 1 and rows[0]["sha256"] == summary["sha256"],
               "output sha256 differs across modes/agents")
            ok(f"{tag} {section} baselines",
               summary["baseline_workers"] in (1, 8) and summary["slots"] >= 1 and summary["workers"] >= 1,
               "baseline/fixed settings missing")
            if section == "bench":
                ok(f"{tag} direct uses 8 workers", summary["baseline_workers"] == 8, str(summary["baseline_workers"]))
                ok(f"{tag} fixed uses 2x2", summary["slots"] == 2 and summary["workers"] == 2,
                   f"{summary['slots']}x{summary['workers']}")
            else:
                ok(f"{tag} control uses 1 worker everywhere",
                   summary["baseline_workers"] == 1 and summary["workers"] == 1 and summary["slots"] == 4,
                   str((summary["baseline_workers"], summary["workers"], summary["slots"])))
            modes = summary["modes"]
            for mode in MODES:
                group = [r for r in rows if r["mode"] == mode]
                med = statistics.median(r["seconds"] for r in group)
                expect = {
                    "median_s": med,
                    "builds_per_s": summary["agents"] / med,
                    "median_launch_to_script_ms": statistics.median(
                        d for r in group for d in r["launch_to_script_ms"]),
                    "median_admission_ms": statistics.median(
                        d for r in group for d in r["admission_ms"]),
                    "median_node_cpu_s": statistics.median(r["node_cpu_s"] for r in group),
                    "median_node_peak_kib": statistics.median(r["median_node_peak_kib"] for r in group),
                }
                for key, value in expect.items():
                    ok(f"{tag} {section} {mode} {key}",
                       close(modes[mode][key], value), f"summary={modes[mode][key]} recomputed={value}")
                ratio = statistics.median(r["seconds"] for r in rows if r["mode"] == "baseline") / med
                ok(f"{tag} {section} {mode} throughput_ratio",
                   close(modes[mode]["throughput_ratio"], ratio),
                   f"summary={modes[mode]['throughput_ratio']} recomputed={ratio}")
                if mode in ("baseline", "fixed"):
                    per_build = {r["workers_per_build"] for r in group}
                    ok(f"{tag} {section} {mode} worker budget",
                       per_build == {summary["baseline_workers"] if mode == "baseline" else summary["workers"]},
                       str(per_build))
                else:
                    for row in group:
                        limits = row["slot_limits"]
                        ok(f"{tag} {section} adaptive slot_limit",
                           len(limits) == summary["agents"] and len(set(limits)) == 1 and 1 <= limits[0] <= 8,
                           str(limits))
                    ok(f"{tag} {section} adaptive one worker per build",
                       all(r["workers_per_build"] == 1 for r in group),
                       str({str(r["workers_per_build"]) for r in group}))
                if mode == "fixed":
                    ok(f"{tag} {section} fixed slot cap",
                       all(r["peak_builds"] <= summary["slots"] for r in group),
                       "fixed peak exceeded its slot ceiling")
            # Wins recomputed from the paired rounds.
            for winner, loser, label in (
                ("adaptive", "fixed", "adaptive wins vs fixed"),
                ("adaptive", "baseline", "adaptive wins vs direct"),
                ("fixed", "baseline", "fixed wins vs direct"),
            ):
                wins = sum(
                    1 for i in range(rounds)
                    if next(r for r in by_round[i + 1] if r["mode"] == winner)["seconds"]
                    < next(r for r in by_round[i + 1] if r["mode"] == loser)["seconds"]
                )
                recorded = block.get("wins") or {}
                if recorded:
                    ok(f"{tag} {section} {label}", recorded.get(label) == wins,
                       f"recorded={recorded.get(label)} recomputed={wins}")
                block.setdefault("recomputed_wins", {})[label] = wins

    # The README's headline table values must agree with the result files.
    readme = (ROOT / "README.md").read_text(encoding="utf-8")
    for path in files:
        doc = json.loads(path.read_text(encoding="utf-8"))
        tag = path.name
        medians = doc["bench"]["summary"]["modes"]
        for mode in MODES:
            value = f"{medians[mode]['median_s']:.3f}"
            ok(f"README quotes {tag} {mode} median", value in readme, f"{value} not in README.md")
        for section in ("bench", "control"):
            result = doc[section].get("wins") or doc[section].get("recomputed_wins")
            if result:
                fmt = "%s %s wins: adaptive>fixed %d/%d, adaptive>direct %d/%d, fixed>direct %d/%d" % (
                    doc["id"], section,
                    result["adaptive wins vs fixed"], doc[section]["summary"]["rounds"],
                    result["adaptive wins vs direct"], doc[section]["summary"]["rounds"],
                    result["fixed wins vs direct"], doc[section]["summary"]["rounds"],
                )
                ok(f"README quotes {tag} {section} wins", fmt in readme, f"missing `{fmt}`")

    home = re.compile(r"(?<![\w.])/(?:Users|home)/(?!you\b|me\b|user\b|alice\b|\.\.\.|<)[A-Za-z0-9._-]+/")
    address = re.compile(r"[\w.+-]+@(?!users\.noreply\.github\.com|example\.(?:com|org|invalid)|github\.com)[\w-]+\.(?:com|org|net|io|cn)\b")
    for path in sorted(ROOT.rglob("*")):
        if not path.is_file() or path.suffix not in (".json", ".md", ".py", ".sh"):
            continue
        text = path.read_text(encoding="utf-8")
        for label, regex in (("home path", home), ("e-mail", address)):
            found = regex.search(text)
            ok(f"no {label} in {path.relative_to(ROOT)}", found is None, found.group(0) if found else "")

    print(f"host138 results: {passed}/{passed + len(failed)} checks passed")
    for item in failed:
        print(f"not ok - {item}")
    return 0 if not failed else 1


if __name__ == "__main__":
    sys.exit(main())

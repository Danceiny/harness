#!/usr/bin/env python3
"""T06 (#146) CLI: render-verified style probe, template dedup, trigger bias, unnamed clusters.

Offline only (zero network, zero model calls, no wall clock, never the real ~/.harness):

    python3 -B experiments/taste/render/render.py plan
    python3 -B experiments/taste/render/render.py probe --fixture fx-modal-001 [--json]
    python3 -B experiments/taste/render/render.py run --period p1|p2 [--out DIR]
    python3 -B experiments/taste/render/render.py dedup [--period p1|p2|pooled] [--json]
    python3 -B experiments/taste/render/render.py bias [--period p1|p2] [--json]
    python3 -B experiments/taste/render/render.py cluster [--json]
    python3 -B experiments/taste/render/render.py report [--out DIR] [--markdown]

`report` recomputes everything deterministically and writes `results/`:
    p1.json, p2.json (per-period bundles with pages, observations, accounting, dedup, bias),
    p1-cost.json, p2-cost.json, cost.json (pooled), report.json (everything), cases.json,
    and (with --markdown) cases.md.

Standard library only; Python 3.9 compatible.
"""
from __future__ import annotations

import argparse
import json
import os
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
if HERE not in sys.path:
    sys.path.insert(0, HERE)

from common import (  # noqa: E402
    FIXTURE_DIR, RenderError, load_plan, plan_digest, read_json, write_json,
    scan_files, private_data_hits,
)
import run as run_mod  # noqa: E402
import probe as probe_mod  # noqa: E402
import dedup as dedup_mod  # noqa: E402
import bias as bias_mod  # noqa: E402
import cluster as cluster_mod  # noqa: E402
import t01_bridge  # noqa: E402

DEFAULT_OUT = os.path.join(HERE, "results")


def _dump(doc, as_json=True):
    if as_json:
        print(json.dumps(doc, indent=2, sort_keys=True, ensure_ascii=False))
    else:
        print(json.dumps(doc, sort_keys=True, ensure_ascii=False))


def cmd_plan(args):
    plan, digest = load_plan()
    doc = {
        "schema": plan["schema"],
        "version": plan["version"],
        "plan_sha256": digest,
        "strata": plan["strata"],
        "sample_kinds": sorted(k for k, v in plan["sample_kinds"].items() if isinstance(v, dict)),
        "device": plan["device"],
        "classification_rules": plan["classification"]["rules"],
        "dedup": plan["dedup"]["method"],
        "clustering": {"algorithm": plan["clustering"]["algorithm"], "k": plan["clustering"]["k"], "min_size_floor": plan["clustering"]["min_size_floor"]},
        "trigger_bias": {"threshold": plan["trigger_bias"]["threshold"], "flag": plan["trigger_bias"]["flag"]},
        "cost": {"model_calls": plan["cost"]["model_calls"], "tokens": plan["cost"]["tokens"], "cost_usd": plan["cost"]["cost_usd"]},
    }
    _dump(doc, args.json)
    return 0


def cmd_probe(args):
    obs, entry = probe_mod.probe_fixture(args.fixture)
    if args.json:
        _dump(obs, True)
    else:
        print("ok - %s class=%s glassmorphism_rendered=%s surfaces=%d parser_agreement=%s" % (
            args.fixture, obs["page_class"], obs["glassmorphism_rendered"], len(obs["surfaces"]), obs["parser_agreement"]))
        for s in obs["surfaces"]:
            print("  - %s %s css=%s rendered=%s reasons=%s" % (
                s["surface_id"], s["classification"], s["css_declared"], s["rendered"], s["reason_codes"]))
    return 0


def cmd_run(args):
    plan, _ = load_plan()
    out_dir = args.out or DEFAULT_OUT
    result = run_mod.run_all(plan=plan)
    for period in ("p1", "p2"):
        write_json(os.path.join(out_dir, period + ".json"), result["periods"][period])
        write_json(os.path.join(out_dir, period + "-cost.json"), result["periods"][period]["cost"])
    write_json(os.path.join(out_dir, "cost.json"), result["pooled_cost"])
    if args.period:
        bundle = result["periods"][args.period]
        summary = {"period": args.period, "summary": bundle["summary"], "accounting": bundle["accounting"],
                   "bias": bundle["bias"], "dedup": {"before": bundle["dedup"]["before"], "after": bundle["dedup"]["after"]}}
        _dump(summary, args.json)
    else:
        _dump({"p1": result["periods"]["p1"]["summary"], "p2": result["periods"]["p2"]["summary"]}, args.json)
    return 0


def cmd_dedup(args):
    plan, _ = load_plan()
    result = run_mod.run_all(plan=plan)
    which = args.period or "pooled"
    report = result["pooled_dedup"] if which == "pooled" else result["periods"][which]["dedup"]
    _dump(report, args.json)
    return 0


def cmd_bias(args):
    plan, _ = load_plan()
    result = run_mod.run_all(plan=plan)
    bias = result["pooled_bias"] if args.period in (None, "pooled") else result["periods"][args.period]["bias"]
    _dump(bias, args.json)
    return 0


def cmd_cluster(args):
    plan, _ = load_plan()
    result = run_mod.run_all(plan=plan)
    _dump(result["clusters"], args.json)
    return 0


def render_cases_markdown(result, manifest):
    """Case cards (cases.md) generated from the deterministic run result."""
    by_id = {item["page_id"]: item for item in manifest["pages"]}
    p1 = {o["page_id"]: o for o in result["periods"]["p1"]["observations"]}
    p2 = {o["page_id"]: o for o in result["periods"]["p2"]["observations"]}
    lines = [
        "# T06 案例卡（cases.md）",
        "",
        "由 `render.py report --markdown` 从合成 fixture 与收录的渲染描述符确定性地生成；像素样本来自 ",
        "`chrome_verification.json`（本地 headless Chrome 录制），不是真实网站。",
        "",
    ]
    cards = [
        ("full_page_glass", "fx-full-001", "整页玻璃（全视口玻璃面）"),
        ("partial_glass", "fx-partial-001", "局部玻璃（仅导航栏）"),
        ("modal_local_glass", "fx-modal-001", "弹窗局部模糊（遮罩上的对话框）"),
        ("css_only_not_rendered", "fx-css-004", "仅 CSS 声明但未呈现（被不透明层完全遮挡）"),
        ("css_only_not_rendered", "fx-css-005", "仅 CSS 声明但未呈现（背后无可模糊内容）"),
        ("template_multi_domain", "fx-tpl-001", "同模板多域名（去重前 5 页 → 去重后 1 件作品）"),
        ("unnamed_cluster", "fx-grow-001", "未命名增长群组 C-unnamed-4 的成员（实色 pastel 卡片）"),
    ]
    for kind, page_id, title in cards:
        entry = by_id.get(page_id)
        obs = p1.get(page_id) or p2.get(page_id)
        if entry is None or obs is None:
            continue
        lines.append("## %s — `%s`" % (title, page_id))
        lines.append("")
        lines.append("- 类别/地区/站点年龄：`%s` / `%s` / `%s`；样本类型：`%s`（%s）；页面版本 `%s`" % (
            entry["category"], entry["region"], entry["site_age"], entry["sample_kind"], entry["sample_origin"], obs["page_version"][:16]))
        lines.append("- 页面分类：**`%s`**（glassmorphism_rendered=%s，parser_agreement=%s）" % (
            obs["page_class"], obs["glassmorphism_rendered"], obs["parser_agreement"]))
        for surface in obs["surfaces"]:
            c = surface["css_declared"]
            r = surface["rendered"]
            lines.append("- 面 `%s`：CSS `backdrop-filter: %s`，alpha=%s，layers=%s，border=%s，saturate=%s；渲染 blur_visible=%s，alpha_visible=%s，layered=%s，coverage=%s，blur_changed=%s，alpha_delta=%s，backdrop_stddev=%s；原因 `%s`" % (
                surface["surface_id"], c["backdrop_filter"], c["background_alpha"], c["layers"], c["border_highlight"], c["saturation"],
                r["blur_visible"], r["alpha_visible"], r["layered"], r["coverage"], r["blur_changed_fraction"], r["alpha_delta"], r["backdrop_stddev"], ",".join(surface["reason_codes"])))
        lines.append("")
    return "\n".join(lines) + "\n"


def cmd_report(args):
    plan, digest = load_plan()
    out_dir = args.out or DEFAULT_OUT
    manifest, html_by_page, _ = run_mod.load_fixture()
    result = run_mod.run_all(plan=plan)
    full_report = {
        "schema": "harness.taste.render.report/v1",
        "issue": 146,
        "synthetic": True,
        "plan_sha256": digest,
        "fixture_manifest_digest": manifest.get("manifest_digest"),
        "run_digest": result["run_digest"],
        "p1": {"summary": result["periods"]["p1"]["summary"], "accounting": result["periods"]["p1"]["accounting"],
               "dedup": result["periods"]["p1"]["dedup"], "bias": result["periods"]["p1"]["bias"], "cost": result["periods"]["p1"]["cost"]},
        "p2": {"summary": result["periods"]["p2"]["summary"], "accounting": result["periods"]["p2"]["accounting"],
               "dedup": result["periods"]["p2"]["dedup"], "bias": result["periods"]["p2"]["bias"], "cost": result["periods"]["p2"]["cost"]},
        "pooled_dedup": result["pooled_dedup"],
        "pooled_accounting": result["pooled_accounting"],
        "pooled_bias": result["pooled_bias"],
        "clusters": result["clusters"],
        "pooled_cost": result["pooled_cost"],
        "t01_observations": result["t01_observations"],
        "t01_source": result["t01_source"],
        "last_line": run_mod.assertable_last_line(result),
    }
    write_json(os.path.join(out_dir, "p1.json"), result["periods"]["p1"])
    write_json(os.path.join(out_dir, "p2.json"), result["periods"]["p2"])
    write_json(os.path.join(out_dir, "p1-cost.json"), result["periods"]["p1"]["cost"])
    write_json(os.path.join(out_dir, "p2-cost.json"), result["periods"]["p2"]["cost"])
    write_json(os.path.join(out_dir, "cost.json"), result["pooled_cost"])
    write_json(os.path.join(out_dir, "report.json"), full_report)
    write_json(os.path.join(out_dir, "clusters.json"), result["clusters"])
    write_json(os.path.join(out_dir, "bias.json"), result["pooled_bias"])
    write_json(os.path.join(out_dir, "dedup.json"), result["pooled_dedup"])
    write_json(os.path.join(out_dir, "t01-observations.json"), {"source": result["t01_source"], "observations": result["t01_observations"]})
    if args.markdown:
        cases_path = os.path.join(out_dir, "cases.md")
        with open(cases_path, "w", encoding="utf-8", newline="\n") as handle:
            handle.write(render_cases_markdown(result, manifest))
    if args.json:
        _dump(full_report, True)
    else:
        print(full_report["last_line"])
    return 0


def build_parser():
    parser = argparse.ArgumentParser(prog="render.py", description="Taste RSI T06 (#146): render-verified style probe, dedup, bias, unnamed clusters")
    sub = parser.add_subparsers(dest="command")
    p_plan = sub.add_parser("plan", help="print the frozen sampling plan summary and its sha256")
    p_plan.add_argument("--json", action="store_true", default=True)
    p_plan.set_defaults(func=cmd_plan)

    p_probe = sub.add_parser("probe", help="probe one fixture page and print its render observation")
    p_probe.add_argument("--fixture", required=True)
    p_probe.add_argument("--json", action="store_true")
    p_probe.set_defaults(func=cmd_probe)

    p_run = sub.add_parser("run", help="probe and account one period (p1|p2) over the fixture corpus")
    p_run.add_argument("--period", choices=["p1", "p2"], default=None)
    p_run.add_argument("--out", default=None)
    p_run.add_argument("--json", action="store_true")
    p_run.set_defaults(func=cmd_run)

    p_dedup = sub.add_parser("dedup", help="template dedup before/after counts and rates")
    p_dedup.add_argument("--period", choices=["p1", "p2", "pooled"], default="pooled")
    p_dedup.add_argument("--json", action="store_true")
    p_dedup.set_defaults(func=cmd_dedup)

    p_bias = sub.add_parser("bias", help="trigger-bias estimate (triggered CSS sample vs random control)")
    p_bias.add_argument("--period", choices=["p1", "p2", "pooled"], default=None)
    p_bias.add_argument("--json", action="store_true")
    p_bias.set_defaults(func=cmd_bias)

    p_cluster = sub.add_parser("cluster", help="unnamed cluster discovery over the two periods")
    p_cluster.add_argument("--json", action="store_true")
    p_cluster.set_defaults(func=cmd_cluster)

    p_report = sub.add_parser("report", help="recompute everything and write results/")
    p_report.add_argument("--out", default=None)
    p_report.add_argument("--markdown", action="store_true")
    p_report.add_argument("--json", action="store_true")
    p_report.set_defaults(func=cmd_report)
    return parser


def main(argv=None):
    parser = build_parser()
    args = parser.parse_args(argv)
    if not getattr(args, "func", None):
        parser.print_help()
        return 2
    try:
        return args.func(args)
    except RenderError as exc:
        print("not ok - %s: %s" % (exc.code, exc.message))
        return 1


if __name__ == "__main__":
    raise SystemExit(main())

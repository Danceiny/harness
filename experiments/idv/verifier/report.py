#!/usr/bin/env python3
"""V05 (#127): human-readable delivery report (Chinese) alongside the idv.report/v1 JSON.

Builds the summary from a report dict produced by pilot.evaluate() or
pilot.recheck_only(); it reads no verifier-side answers and writes nothing unless asked.

Run:
  python3 -B verifier/report.py --report report.json
  python3 -B verifier/report.py --sample          # public sample, fixed clock
"""
from __future__ import annotations

import argparse
import json
from pathlib import Path
import sys

VERIFIER_DIR = Path(__file__).resolve().parent
IDV_DIR = VERIFIER_DIR.parent
sys.path.insert(0, str(IDV_DIR))

CHECKS = ("web", "api", "quote")
LABELS = {"web": "前端版本", "api": "后端版本", "quote": "双人报价"}

RESULT_ZH = {"pass": "通过", "fail": "不通过", "insufficient": "证据不足",
             "unevaluated": "未评估"}
ACTION_ZH = {
    "match": "通过",
    "mismatch": "不通过，{owner}处理",
    "dependency": "证据不足，依赖项未通过，先处理 {owner}",
    "missing": "证据不足，缺少观察，请独立探针补证",
    "ambiguous": "证据不足，观察冲突，请重新取证",
    "provenance": "证据不足，来源或身份不可信，请独立复验",
    "time": "证据不足，观察过期，请重新取证",
    "scope": "证据不足，版本或适用范围不符，请重新取证",
    "binding": "证据不足，契约、清单或摘要不匹配，停止并核对原件",
    "incompatible": "不通过，前后端版本不匹配，{owner}处理",
}
OWNER_ZH = {"web": "发布负责人", "api": "发布负责人", "quote": "发布负责人"}


def _short(value):
    if isinstance(value, str) and len(value) == 40 and all(c in "0123456789abcdef" for c in value):
        return value[:8]
    if value is None or value == {} or value == []:
        return "—"
    return str(value)


def _observed(check):
    if check.get("observed") is None and check.get("result") == "insufficient" and check.get("reason") in (
            "missing", "ambiguous", "provenance", "time", "scope", "dependency"):
        return "—"
    return _short(check.get("observed"))


def _action(key, check):
    reason = check.get("reason", "")
    result = check.get("result", "")
    if result == "pass":
        return "通过"
    text = ACTION_ZH.get(reason, "证据不足，请复核")
    dep = ""
    if reason == "dependency":
        dep = ""
    if key == "quote" and result == "insufficient" and reason == "dependency":
        return "证据不足，依赖项未通过，切到目标版本后重测报价"
    return text.format(owner=OWNER_ZH.get(key, "发布负责人")) + dep


def render(report):
    """Human-readable Chinese summary: conditions, expected, observed, verdict and action,
    overall conclusion, minimal recheck scope and who handles it."""
    result = report.get("result")
    lines = ["交付验收单 · 任务 %s" % report.get("task", "—")]
    lines.append("条件 | 期望 | 独立观察 | 判定与动作")
    lines.append("---|---|---|---")
    checks = report.get("checks") or {}
    if not checks:
        lines.append("（没有逐项结果：%s）" % RESULT_ZH.get(result, result))
    for key in CHECKS:
        check = checks.get(key)
        if not check:
            continue
        evidence = check.get("evidence") or "—"
        verdict = RESULT_ZH.get(check.get("result"), check.get("result"))
        action = _action(key, check)
        lines.append("%s | %s | %s | %s，引用 %s" % (
            LABELS[key], _short(check.get("expected")), _observed(check),
            action if verdict == "通过" or action.startswith(verdict) else verdict + "，" + action,
            evidence))
    lines.append("")
    lines.append("**总体结论：%s。**" % RESULT_ZH.get(result, result))
    recheck = report.get("recheck") or []
    lines.append("最小复查范围：%s" % (", ".join(LABELS.get(k, k) for k in recheck) if recheck else "无需复查"))
    if result == "pass":
        lines.append("谁处理：无需处理，交付通过。")
    elif result == "unevaluated":
        lines.append("谁处理：旧任务无契约，未评估；除验收人外无需处理。")
    else:
        lines.append("谁处理：发布负责人核对目标环境与部署，验收人只复查上述受影响项并保留首次记录。")
    if "first_failure" in report:
        first = report["first_failure"]
        lines.append("首次失败记录（保留）：%s，受影响项 %s。" % (
            RESULT_ZH.get(first.get("result"), first.get("result")),
            ", ".join(first.get("recheck", [])) or "无"))
    if "rechecked" in report:
        lines.append("本轮只复查：%s。" % (", ".join(report["rechecked"]) or "无"))
    if report.get("closed_state_unchanged"):
        lines.append("原关闭状态保持不变（只读判定，不修改任何历史记录）。")
    return "\n".join(lines)


def summary_doc(report):
    """Machine summary paired with render(): report JSON plus the rendered text."""
    return {"schema": "idv.delivery/v1", "report": report, "summary_zh": render(report)}


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    source = parser.add_mutually_exclusive_group(required=True)
    source.add_argument("--report", help="path to an idv.report/v1 JSON file")
    source.add_argument("--sample", action="store_true", help="evaluate the public sample")
    parser.add_argument("--json", action="store_true", help="also print the paired JSON")
    args = parser.parse_args(argv)
    if args.sample:
        from fixture import sample
        from pilot import CONTRACT, build_manifest, digest, evaluate
        claim = sample(False)
        manifest = build_manifest(claim["task"], claim["environment"], claim["targets"], 1000)
        report = evaluate(claim, CONTRACT, (digest(CONTRACT), digest(manifest)), 1000,
                          manifest=manifest)
    else:
        doc = json.loads(Path(args.report).read_text())
        report = doc.get("report", doc)
    print(render(report))
    if args.json:
        print(json.dumps(summary_doc(report), ensure_ascii=False, indent=2))
    return 0


if __name__ == "__main__":
    sys.exit(main())

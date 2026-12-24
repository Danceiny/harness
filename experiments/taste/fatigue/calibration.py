#!/usr/bin/env python3
"""Taste RSI T05 (#145): holdout metrics — precision, recall, agreement, disagreements, abstentions.

Reads `holdout/labels.json` and runs the rule classifier on each holdout item. Pure offline,
deterministic, stdlib only.

What it reports:
  * per-class precision and recall of the classifier against the holdout labels (cause class);
  * the fatigue-class precision / recall against the T01 protocol MMI (>=0.80 / >=0.60);
  * raw agreement and Cohen's kappa between the two annotators (on cause), with their disagreements;
  * abstentions: annotator abstentions (弃判) and classifier abstentions (ambiguous -> unknown);
  * the calibration status: the labels are SIMULATED (no real human annotator), so
    `calibrated` is false and the only permitted output is 线索 (leads), never a calibrated
    fatigue verdict.

CLI:
  python3 -B experiments/taste/fatigue/calibration.py [--labels <labels.json>] [--json]
"""
from __future__ import annotations

import argparse
import json
import os
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import classify  # noqa: E402

DEFAULT_LABELS = os.path.join(HERE, "holdout", "labels.json")
REPORT_SCHEMA = "harness.taste.fatigue-calibration/v1"


def _cause_of(labels):
    if not isinstance(labels, dict):
        return None
    return labels.get("cause")


def gold_label(item):
    """Gold cause from the two annotators.
    Returns {cause, status, abstentions} where status is one of:
      agree        both labeled and agree
      one_abstain  one abstained, the other labeled -> the label is used, abstention recorded
      both_abstain both abstained -> gold abstain
      disagree     both labeled differently -> excluded from gold, kept as a disagreement
    """
    a = item["annotators"]["a"]
    b = item["annotators"]["b"]
    a_cause = None if a.get("abstain") else _cause_of(a.get("labels"))
    b_cause = None if b.get("abstain") else _cause_of(b.get("labels"))
    abstentions = []
    if a.get("abstain") or a_cause is None:
        abstentions.append("a")
    if b.get("abstain") or b_cause is None:
        abstentions.append("b")
    if a_cause is None and b_cause is None:
        return {"cause": None, "status": "both_abstain", "abstentions": abstentions}
    if a_cause is None:
        return {"cause": b_cause, "status": "one_abstain", "abstentions": abstentions}
    if b_cause is None:
        return {"cause": a_cause, "status": "one_abstain", "abstentions": abstentions}
    if a_cause == b_cause:
        return {"cause": a_cause, "status": "agree", "abstentions": abstentions}
    return {"cause": None, "status": "disagree", "abstentions": abstentions, "a": a_cause, "b": b_cause}


def cohen_kappa(pairs):
    """Cohen's kappa for a list of (rater_a, rater_b) category pairs."""
    if not pairs:
        return {"kappa": None, "raw_agreement": None, "n": 0, "observed": None, "expected": None}
    n = len(pairs)
    agree = sum(1 for x, y in pairs if x == y)
    po = agree / float(n)
    cats = sorted({c for pair in pairs for c in pair})
    expected = 0.0
    for cat in cats:
        pa = sum(1 for x, _ in pairs if x == cat) / float(n)
        pb = sum(1 for _, y in pairs if y == cat) / float(n)
        expected += pa * pb
    if expected >= 1.0:
        kappa = 1.0 if po >= 1.0 else 0.0
    else:
        kappa = (po - expected) / (1.0 - expected)
    return {"kappa": round(kappa, 6), "raw_agreement": round(po, 6), "n": n,
            "observed": round(po, 6), "expected": round(expected, 6)}


def _prf(tp, fp, fn):
    precision = (tp / float(tp + fp)) if (tp + fp) else None
    recall = (tp / float(tp + fn)) if (tp + fn) else None
    return {"tp": tp, "fp": fp, "fn": fn,
            "precision": None if precision is None else round(precision, 6),
            "recall": None if recall is None else round(recall, 6)}


def evaluate(labels_doc, classifier=classify.classify_comment):
    items = labels_doc.get("items", [])
    predictions = []
    golds = []
    per_class = {cause: {"tp": 0, "fp": 0, "fn": 0} for cause in classify.TAXONOMY_CAUSES}
    annotator_abstentions = {"a": 0, "b": 0}
    classifier_abstentions = 0
    disagreements = []
    gold_disagreements = []
    pairs = []
    gold_evaluable = 0

    for item in items:
        gold = gold_label(item)
        golds.append(gold)
        a = item["annotators"]["a"]
        b = item["annotators"]["b"]
        if a.get("abstain"):
            annotator_abstentions["a"] += 1
        if b.get("abstain"):
            annotator_abstentions["b"] += 1
        a_cause = None if a.get("abstain") else _cause_of(a.get("labels"))
        b_cause = None if b.get("abstain") else _cause_of(b.get("labels"))
        if a_cause is not None and b_cause is not None:
            pairs.append((a_cause, b_cause))
            if a_cause != b_cause:
                disagreements.append({"id": item["id"], "a": a_cause, "b": b_cause})
        if gold["status"] == "disagree":
            gold_disagreements.append({"id": item["id"], "a": gold.get("a"), "b": gold.get("b")})

        # object/attitude disagreements too (any annotator field)
        for field in ("object", "attitude"):
            av = None if a.get("abstain") or not a.get("labels") else a["labels"].get(field)
            bv = None if b.get("abstain") or not b.get("labels") else b["labels"].get(field)
            if av is not None and bv is not None and av != bv:
                disagreements.append({"id": item["id"], "field": field, "a": av, "b": bv})

        prediction = classifier({"comment_id": item.get("comment_id", item["id"]),
                                 "text": item.get("text", ""),
                                 "plain_text": item.get("text", "")})
        predicted_cause = None if prediction.get("ambiguous") else prediction.get("cause")
        if prediction.get("ambiguous") or predicted_cause in (None, "unknown"):
            classifier_abstentions += 1
            predicted_cause = None
        predictions.append({"id": item["id"], "predicted": predicted_cause,
                            "rule": prediction.get("rule"), "ambiguous": bool(prediction.get("ambiguous"))})

        if gold["status"] in ("disagree", "both_abstain"):
            continue
        gold_evaluable += 1
        g = gold["cause"]
        p = predicted_cause
        if g == p:
            if g in per_class:
                per_class[g]["tp"] += 1
        else:
            if p is not None and p in per_class:
                per_class[p]["fp"] += 1
            if g in per_class:
                per_class[g]["fn"] += 1

    metrics = {cause: _prf(v["tp"], v["fp"], v["fn"]) for cause, v in per_class.items()}
    fatigue = metrics["fatigue"]
    agreement = cohen_kappa(pairs)

    real_human = bool(labels_doc.get("real_human_labels"))
    meets_mmi = (fatigue["precision"] is not None and fatigue["recall"] is not None
                 and fatigue["precision"] >= classify.CALIBRATION_MIN_PRECISION
                 and fatigue["recall"] >= classify.CALIBRATION_MIN_RECALL)
    calibrated = bool(real_human and meets_mmi)
    if calibrated:
        output_kind = classify.CALIBRATED_LABEL
    else:
        output_kind = classify.LEAD_LABEL

    reasons = []
    if not real_human:
        reasons.append("labels_are_simulated_not_real_human")
    if fatigue["precision"] is None or fatigue["recall"] is None:
        reasons.append("fatigue_class_not_evaluable")
    elif not meets_mmi:
        reasons.append("below_mmi_precision_0.80_recall_0.60")

    return {
        "schema": REPORT_SCHEMA,
        "issue": 145,
        "n_items": len(items),
        "n_gold_evaluable": gold_evaluable,
        "metrics": metrics,
        "fatigue": fatigue,
        "mmi": {"min_precision": classify.CALIBRATION_MIN_PRECISION, "min_recall": classify.CALIBRATION_MIN_RECALL,
                "meets_mmi": meets_mmi},
        "agreement": agreement,
        "disagreements": disagreements,
        "gold_disagreements": gold_disagreements,
        "annotator_abstentions": annotator_abstentions,
        "classifier_abstentions": classifier_abstentions,
        "real_human_labels": real_human,
        "calibrated": calibrated,
        "calibration_reasons": reasons,
        "output_kind": output_kind,
        "statement": (
            "未校准：人工标注为模拟（无真实独立人工标注者），系统只输出线索（leads），不输出校准后的疲劳判定。"
            if not calibrated else
            "已校准：真实独立人工标注且达到精确率 >= 0.80、召回率 >= 0.60。"
        ),
        "predictions": predictions,
    }


def main(argv=None):
    parser = argparse.ArgumentParser(prog="calibration.py", description="Taste RSI T05 holdout metrics (offline)")
    parser.add_argument("--labels", default=DEFAULT_LABELS)
    parser.add_argument("--json", action="store_true")
    args = parser.parse_args(argv)
    with open(args.labels, encoding="utf-8") as handle:
        labels_doc = json.load(handle)
    report = evaluate(labels_doc)
    if args.json:
        print(json.dumps(report, indent=2, sort_keys=True, ensure_ascii=False))
    else:
        f = report["fatigue"]
        print("holdout items=%d evaluable=%d" % (report["n_items"], report["n_gold_evaluable"]))
        print("fatigue precision=%s recall=%s meets_mmi=%s" % (f["precision"], f["recall"], report["mmi"]["meets_mmi"]))
        print("agreement raw=%s kappa=%s disagreements=%d" % (
            report["agreement"]["raw_agreement"], report["agreement"]["kappa"], len(report["gold_disagreements"])))
        print("abstentions annotator_a=%d annotator_b=%d classifier=%d" % (
            report["annotator_abstentions"]["a"], report["annotator_abstentions"]["b"], report["classifier_abstentions"]))
        print("calibrated=%s output_kind=%s" % (report["calibrated"], report["output_kind"]))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())

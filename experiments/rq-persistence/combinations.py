"""Supplementary deterministic black-box checks, never passed to the agent."""

import collections
import concurrent.futures
import itertools
import json
import random

import engine
from engine import root


def brief():
    rng = random.Random(87064)
    for n in range(128):
        rows = []
        for j in range(1 + n % 17):
            k = ("R-京" if n % 2 else "R-") + str(j)
            row = {
                rng.choice(["request_id", "id"]): " " + k + " ",
                rng.choice(["reason", "scenario"]): rng.choice(
                    [None, " ", "a   b", "发布\n说明", "check", "验证"]
                ),
                "urgent": rng.choice([True, False, "true"]),
                "withdrawn": rng.choice([True, False, "false", False, False]),
            }
            if j % 4 == 0:
                rows.append({"id": k, "withdrawn": True, "scenario": "hidden"})
            if j % 3 == 1:
                rows.append({"id": " ", "request_id": k, "scenario": "invalid"})
            rows.append(row)
            if j % 2:
                rows.append({"id": k, "urgent": True, "scenario": "dup"})
        good = {}
        for r in rows:
            if r.get("withdrawn") is True:
                continue
            key = r.get("id", r.get("request_id", "")).strip()
            if key:
                good.setdefault(key, r)
        ids = sorted(good, key=lambda k: good[k].get("urgent") is not True)

        def detail(k, good=good):
            r = good[k]
            s = " ".join((r.get("scenario", r.get("reason")) or "").split())
            return k + (" (" + s + ")" if s else "")

        pref = "approvals pending: "
        formats = [
            pref + ", ".join(map(detail, ids)),
            pref + ", ".join(ids),
            pref + " ".join(ids),
        ]
        for typ, v in zip(["full", "comma", "compact"], formats):
            yield (
                typ,
                [rows, len(v)],
                next(x for x in formats if len(x) <= len(v)) if ids else None,
            )
    # Multiple-digit omission counts and exact-fit boundaries. No ambiguity over compact fallback.
    for n in [50, 75, 110]:
        rows = [{"id": f"审批-{j:03d}", "reason": "publish"} for j in range(n)]
        for take in [1, 2, 4, 10, 18]:
            s = (
                "approvals pending: "
                + ", ".join(x["id"] for x in rows[:take])
                + f" (+{n - take} more, check `harness auth list`)"
            )
            yield "pointer", [rows, len(s)], s


def hooks():
    for fmt, transport, label, skip, first in itertools.product(
        ["object", "array"],
        ["normal", "blank", "null", "json"],
        ["text", "prompt", "id"],
        [True, False, "true"],
        [None, False, 0, " a ", [None, " x ", "", False]],
    ):
        q = {
            "question": "主题" if label == "text" else " ",
            "prompt": "主题" if label == "prompt" else "",
            "id": "z",
            "skipped": skip,
        }
        # Separate alias values, plus a different question and two unmatched keys.
        answers = {"z": "alias", "b": [None, "blue", 0], "m": " after ", "a": False}
        if label != "id":
            answers["主题"] = first
        arr = [{"id": " " + k + " ", "value": v} for k, v in answers.items()]
        arr.insert(0, {"id": "z", "value": " "})
        arr.append({"id": "z", "value": "shadow"})
        val = {"answers": answers if fmt == "object" else arr}
        obj = {"tool_input": {"questions": [q, {"question": "颜色", "id": "b"}]}}
        if transport == "normal":
            obj.update(tool_response=val, tool_output="stale")
        if transport == "json":
            obj.update(tool_response=json.dumps(val, ensure_ascii=False))
        if transport == "blank":
            obj.update(tool_response="  ", tool_output=val)
        if transport == "null":
            obj.update(tool_response=None, tool_output=val)
        render = (
            "alias"
            if first is None or label == "id"
            else "false"
            if first is False
            else "0"
            if first == 0
            else "a"
            if isinstance(first, str)
            else "x, false"
        )
        line = (
            ""
            if skip is True
            else ("z" if label == "id" else "主题") + ": " + render + "\n"
        )
        yield (
            fmt + "/" + transport + "/" + label,
            obj,
            line + "颜色: blue, 0\na: false\nm: after",
        )


def check(w):
    task = w.name.split("-")[0]
    err, _, bad = engine.check(
        task,
        (w / "6.rs").read_text(),
        holdout=lambda t: [[n, x, y] for n, (_, x, y) in enumerate(samples[t])],
    )
    assert not err, (w, err)
    return (
        w.name,
        len(bad),
        collections.Counter(samples[task][i][0] for i in bad),
        bad[:3],
    )


if __name__ == "__main__":
    samples = {"brief": list(brief()), "hooks": list(hooks())}
    print({k: len(v) for k, v in samples.items()})
    folders = sorted(p.parent for p in (root / "logs").glob("*/6.json"))
    with concurrent.futures.ThreadPoolExecutor(max_workers=3) as ex:
        result = list(ex.map(check, folders))
    for r in result:
        print(r)
    if len(result) == 24:
        (root / "combinations.json").write_text(
            json.dumps(result, ensure_ascii=False, indent=2)
        )

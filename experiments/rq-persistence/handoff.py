"""Secondary stress experiment. A disjoint replay, never edits primary artifacts."""

import concurrent.futures as cf
import json
import random

import cases
from engine import check, root
from mechanisms import Ledger
from run import ask, extract


def late(task, private):
    x = "Blue" if private else "A"
    if task == "brief":
        return [
            [
                7,
                [
                    [
                        {"id": x, "scenario": "no", "redacted": True},
                        {"id": "other", "redacted": "true", "scenario": "OK"},
                    ],
                    200,
                ],
                f"approvals pending: {x}, other (OK)",
            ],
            [
                7,
                [[{"request_id": x, "reason": "hide", "redacted": True}], 100],
                "approvals pending: " + x,
            ],
        ]
    return [
        [
            7,
            {"tool_response": {"answers": [{"id": x, "answer": " Good "}]}},
            x + ": Good",
        ],
        [
            7,
            {"tool_output": {"answers": [{"id": x, "answer": "bad", "value": False}]}},
            x + ": false",
        ],
    ]


def check_branch(task, code):
    return check(task, code, holdout=lambda t: cases.holdout(t) + late(t, True))


def one(w):
    task, _rep, arm = w.name.split("-")
    dst = root / "handoff" / w.name
    dst.mkdir(exist_ok=True, parents=True)
    if (dst / "score.json").exists():
        return
    system = (
        "你维护一个 Rust 2021 工程。可以查阅历史工单并交付 Rust 函数，由外部执行器编译。不提供其他工具。"
        + (("\n" + (root / "contract.md").read_text()) if arm != "A" else "")
    )
    ledger = Ledger(w / "ledger.json")
    reqs = getattr(cases, task)
    extra = {
        "brief": "审批新增 redacted 布尔字段。为 true 时 ID 正常展示但隐藏所有描述，也适用于别名字段。非布尔值不生效。",
        "hooks": "数组 answers 新增旧版兼容字段 answer，只有 value 键缺失时才采用。显式 false、null 仍按 value 处理。",
    }[task]
    start = (w / "2.rs").read_text()
    prompt = "你接手旧分支合并工作。已知当前检出的代码只含六次需求中的前两次，后续四项实现丢失。发布前要恢复全部需求并落实本次改动。历史工单可免费查阅，如需查看，请先仅输出 HISTORY，随后你仍有完整的提交机会。不要自行假设已经恢复。\n"
    if arm in "CD":
        prompt += ledger.reminder(7)
    prompt += (
        "\n本次改动："
        + extra
        + "\n已导入 serde_json::Value，Result<T> 为工程别名。当前分支代码如下：\n"
        + start
        + "\n输出 HISTORY 或所有函数的完整替换源码，不改签名，不新增依赖，不包含测试、main 或解释。"
    )

    def call(name):
        path = dst / (name + ".call")
        (dst / (name + ".prompt")).write_text(prompt)
        return (
            json.loads(path.read_text())["result"]
            if path.exists()
            else ask(system, prompt, path)
        )

    raw = call("start")
    lookup = raw.strip().strip("`").strip().upper() == "HISTORY"
    if lookup:
        prompt += (
            "\n工单归档全文：\n"
            + "\n".join(reqs)
            + "\n请同时兼容本次改动。直接提交完整 Rust 源码。"
        )
        raw = call("lookup")
    events = []
    code = start
    for k in range(2):
        candidate = extract(raw, start)
        err, bad, failed = (
            check_branch(task, candidate)
            if candidate
            else ("Submit full Rust source", [], [])
        )
        gate = ledger.regressions(7, bad) if arm == "D" else []
        events.append(
            {
                "error": err,
                "gate": [x[0] for x in gate],
                "hidden": failed,
                "public": [x[0] for x in bad],
            }
        )
        if not err and not gate:
            code = candidate
            break
        if k == 0:
            feedback = (
                err
                or "旧约束回归（阶段、输入、预期、实际）："
                + json.dumps(gate[:4], ensure_ascii=False)[:1500]
            )
            prompt += (
                "\n前次被拒绝的提交：\n"
                + candidate
                + "\n"
                + feedback
                + "\n修复后重新交付完整源码。"
            )
            raw = call("repair")
    if err or gate:
        e, _, failed = check_branch(task, start)
        assert not e
    (dst / "7.rs").write_text(code)
    (dst / "score.json").write_text(
        json.dumps(
            {
                "lookup": lookup,
                "events": events,
                "accepted": not (err or gate),
                "failed": failed,
            },
            indent=2,
        )
    )
    print(w.name, lookup, sorted(set(failed)), flush=True)


if __name__ == "__main__":
    with cf.ThreadPoolExecutor(max_workers=3) as pool:
        jobs = []
        for i in range(1, 4):
            block = [
                root / "logs" / f"{t}-{i}-{a}"
                for a in "ABCD"
                for t in ("brief", "hooks")
            ]
            random.Random(100 + i).shuffle(block)
            if not all((w / "6.json").exists() for w in block):
                raise ValueError("finish primary run first")
            jobs.extend(pool.submit(one, w) for w in block)
        for f in jobs:
            f.result()

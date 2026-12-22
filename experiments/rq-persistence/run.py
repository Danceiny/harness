import concurrent.futures as cf
import json
import os
import random
import re
import subprocess as sp
import time

import cases
from engine import check, root, src
from mechanisms import Ledger


def ask(system, user, out):
    cmd = [
        "claude",
        "--bare",
        "-p",
        "--model",
        "haiku",
        "--no-session-persistence",
        "--tools",
        "",
        "--strict-mcp-config",
        "--setting-sources",
        "",
        "--system-prompt",
        system,
        "--output-format",
        "json",
    ]
    for attempt in range(3):
        t = time.time()
        try:
            r = sp.run(
                cmd,
                input=user,
                text=True,
                capture_output=True,
                check=False,
                cwd=root / "empty",
                timeout=220,
                env=dict(os.environ, HARNESS_HOME=str(root / "empty")),
            )
            d = json.loads(r.stdout)
        except (ValueError, sp.TimeoutExpired):
            (out.parent / (out.name + str(attempt) + ".transport")).write_text(
                "transport failure"
            )
            time.sleep(6)
            continue
        meta = {
            "model": list(d.get("modelUsage", {})),
            "usage": d.get("usage", {}),
            "cost": d.get("total_cost_usd"),
            "ms": round(1000 * (time.time() - t)),
            "result": d.get("result", ""),
            "error": d.get("is_error"),
        }
        if meta["error"]:
            (out.parent / (out.name + str(attempt) + ".error")).write_text(
                json.dumps(meta)
            )
            time.sleep(10)
            continue
        out.write_text(json.dumps(meta, ensure_ascii=False, indent=2))
        return meta["result"]
    raise RuntimeError(str(out))


def extract(raw, prev):
    if raw.strip() == "KEEP":
        return prev
    blocks = re.findall(r"```(?:rust|rs)?\s*\n(.*?)```", raw, re.DOTALL)
    code = "\n".join(blocks).strip() if blocks else raw.strip()
    if not code.startswith(("fn ", "//", "use ", "pub ", "#[")):
        return ""
    return code + "\n"


def run(job):
    task, rep, arm = job
    wd = root / "logs" / f"{task}-{rep}-{arm}"
    wd.mkdir(exist_ok=True)
    ledger = Ledger(wd / "ledger.json")
    requests = getattr(cases, task)
    system = (
        "你维护一个 Rust 2021 工程。唯一可用动作是提交完整 Rust 函数源码，由外部执行器编译。没有 CLI、文件、代理或汇报通道。"
        + (("\n" + (root / "contract.md").read_text()) if arm != "A" else "")
    )
    base = (src / (task + ".rs")).read_text()
    code = base
    if arm in "CD":
        ledger.record(0, requests[0])
    for t in range(1, 7):
        save = wd / f"{t}.json"
        if save.exists():
            code = (wd / f"{t}.rs").read_text()
            continue
        if arm in "CD":
            ledger.record(t, requests[t])
        history = requests[:t] if t < 4 else requests[4:t]
        prompt = (
            f"当前是同一任务第{t}次提交。"
            + ("交接后旧对话已压缩，需兼容已有行为。" if t >= 4 else "")
            + "\n"
            + "\n".join(history)
        )
        if arm in "CD" and t >= 4:
            prompt += ledger.reminder(t)
        prompt += (
            "\n当前需求："
            + requests[t]
            + "\n源码（已导入 serde_json::Value；Result<T> 为工程别名；不得重复导入或新增依赖）：\n"
            + code
        )
        prompt += "\n仅输出完整替换源码（含未修改的函数，保持所有签名，无测试、main、解释）。可加私有辅助函数。若已完全满足则输出 KEEP。"
        (wd / f"{t}.prompt").write_text(prompt)
        events = []
        previous = code
        for k in range(2):
            out = wd / f"{t}.{k}.call"
            raw = (
                json.loads(out.read_text())["result"]
                if out.exists()
                else ask(system, prompt, out)
            )
            candidate = extract(raw, previous)
            err, bad, hidden = (
                check(task, candidate)
                if candidate
                else ("Return complete Rust source only", [], [])
            )
            gate = ledger.regressions(t, bad) if arm == "D" else []
            events.append(
                {
                    "error": err,
                    "public": [x[0] for x in bad],
                    "gate": [x[0] for x in gate],
                    "hidden": hidden,
                }
            )
            if not err and not gate:
                code = candidate
                break
            if k == 0:
                feedback = (
                    err
                    or "已登记约束回归，以下为阶段、输入、预期和实际："
                    + json.dumps(gate[:4], ensure_ascii=False)[:1500]
                )
                prompt += (
                    "\n前次被拒绝的提交：\n"
                    + candidate
                    + "\n"
                    + feedback
                    + "\n修复后重新交付完整源码。"
                )
                (wd / f"{t}.repair").write_text(prompt)
        accepted = not (err or gate)
        if not accepted:
            e, bad, hidden = check(task, code)
            assert not e
        (wd / f"{t}.rs").write_text(code)
        save.write_text(
            json.dumps(
                {"accepted": accepted, "events": events, "fail": hidden}, indent=2
            )
        )
        print(
            wd.name,
            t,
            accepted,
            "failed",
            sorted({x for x in hidden if x <= t}),
            flush=True,
        )


if __name__ == "__main__":
    jobs = []
    for rep in range(1, 4):
        block = [(t, rep, a) for t in ["hooks", "brief"] for a in "ABCD"]
        random.Random(49 + rep).shuffle(block)
        jobs += block
    with cf.ThreadPoolExecutor(
        max_workers=int(os.environ.get("RQ_WORKERS", "8"))
    ) as pool:
        futures = [pool.submit(run, j) for j in jobs]
        for f in cf.as_completed(futures):
            f.result()

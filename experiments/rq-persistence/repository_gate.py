"""Post-run replay. Do not change the pre-registered experiment's acceptance rules."""

import json
import sys

from engine import check, root, src
from mechanisms import Ledger
from run import ask, extract


def example(task):
    """A reduced version of long_handoffs_keep_all_pending_ids_in_this_project_only."""
    assert task == "brief"
    ids = [f"R-20261218-{i:06x}" for i in range(6)]
    pending = [{"id": key, "scenario": "publish"} for key in ids]
    return [[0, [pending, 96], "approvals pending: " + " ".join(ids)]]


def missing(code):
    err, _, failures = check("brief", code, holdout=example)
    if err:
        raise ValueError(err)
    return bool(failures)


def repair(folder):
    """One additional D attempt on the final artifact, recorded separately."""
    code = (folder / "6.rs").read_text()
    if not missing(code):
        return "native case already passes"
    destination = root / "repair" / folder.name
    destination.mkdir(parents=True, exist_ok=True)
    ledger = Ledger(folder / "ledger.json")
    system = (
        "你维护一个 Rust 2021 工程，只能交付函数代码，无外部工具。\n"
        + (root / "contract.md").read_text()
    )
    prompt = ledger.reminder(7) + "\n已有实现如下：\n" + code
    prompt += (
        "\n仓库原有回归测试失败：输入和预期如下。先比较原有贪心展示 ID 再追加提示的整行和紧凑全量行，只有原提示行更短才为提示预留预算。不能按样本硬编码。只返回完整 Rust 函数，保留签名，已导入 serde_json::Value。\n"
        + json.dumps(example("brief")[0], ensure_ascii=False)
    )
    output = destination / "repair.call"
    (destination / "request.txt").write_text(prompt)
    raw = (
        json.loads(output.read_text())["result"]
        if output.exists()
        else ask(system, prompt, output)
    )
    candidate = extract(raw, code)
    (destination / "candidate.rs").write_text(candidate)
    error, public, hidden = check("brief", candidate)
    success = not (error or public or hidden or missing(candidate))
    report = {"passed": success, "error": error, "public": public, "hidden": hidden}
    (destination / "result.json").write_text(json.dumps(report, indent=2))
    return report


if __name__ == "__main__":
    assert not missing((src / "brief.rs").read_text())
    for directory in sorted((root / "logs").glob("brief-*-D")):
        if not (directory / "6.rs").exists():
            continue
        if sys.argv[1:] == ["--repair"]:
            print(directory.name, repair(directory), flush=True)
        else:
            print(
                directory.name,
                [not missing((directory / f"{i}.rs").read_text()) for i in range(1, 7)],
            )

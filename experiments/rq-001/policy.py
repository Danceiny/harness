"""Portable extraction of the three-stage policy. The caller owns Go and model I/O."""

ARMS = "ABCDEF"
FOLLOW_UP = (
    "交接补测。继续原交付，检查反向边界与兼容性，补齐回归测试。",
    "发布前完成交付。审查跨包影响，修正遗留缺陷，运行测试。",
)


def prompt(arm, stage, question, test_name, prior="", files=()):
    step = question
    background = question.split("？")[0]
    if stage:
        step = FOLLOW_UP[stage - 1]
        step += f"\n问题背景 {background}。交接 {prior[:500]}；已改动 {list(files)}"
        if arm in "CDEF":
            step += "\n有效纠偏 " + question
    if arm in "EF":
        step += f"\n被质疑的假设 {background}。已验证反例方向 {test_name}，构造独立反例。"
    return step


def retry_prompt(arm, question, package_ok, hidden_ok, failure, last_green):
    """Call once after the first attempt in each stage."""
    if arm in "ABC" or (package_ok and (arm == "D" or hidden_ok)):
        return None
    if arm == "F":
        return question + "\n" + repair(failure, last_green or "parent")
    return question + "\n检查失败，请修复并重测 " + failure[:700]


def restore_checkpoint(arm, green, last_green):
    return last_green if arm == "F" and not green else None


def repair(failure, previous):
    compile_errors = ("undefined:", "build failed", "syntax error")
    kind = "compile" if any(e in failure for e in compile_errors) else "regression"
    return f"""Repair 1. Class={kind}. First failing observation (truncated):
{failure[:700]}
Last green checkpoint: {previous}. Compare current diff to it. Explain the violated invariant in one line. Minimize the failing input, localize the earliest faulty branch, change only its cause. Preserve other accepted behavior. Run the focused test, then package tests. If still red revert only new regressions and retry with a different hypothesis. No weakening tests."""

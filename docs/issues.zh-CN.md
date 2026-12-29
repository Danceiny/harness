# 从调查记录到 GitHub Issue

[English](issues.md)

## 在网页上提交

打开 GitHub 的新建 Issue 页面，选择缺陷、需求或任务。首次反馈选 First report，写清现象或目标，未知细节可以稍后补充。已有调查结果时选 Investigated，保留相关证据、已排除的原因、依赖和验收步骤。删除凭据和个人信息。安全问题按仓库的私密报告渠道提交。

例如，原始问题是“首次扣款成功但响应丢失，重试会不会重复扣款”。单写“重试成功”无法判定。验收时应模拟首次响应丢失，用同一订单和支付键重试，核对账本中只有一笔成功扣款，并保留脱敏记录。

## 项目维护

在已初始化的项目中运行 `harness issue generate`。提交 .github/ISSUE_TEMPLATE 下的表单和 .harness/issue-rules.json。通过[项目定义](../.harness/issues.toml)修改提示，或基于 bug、feature、task 增加类型和必填项。

例如，增加调查任务时可以要求写明什么证据能排除假设。

```toml
[types.investigation]
base = "task"
name = "调查任务"

[types.investigation.fields]
hypothesis = "观察到什么结果可以排除这个假设？"
```

运行 `harness issue generate --check` 检查生成文件是否与定义一致。自有模板不会被覆盖。GitHub 从默认分支读取表单。本仓库单独保留了安全报告入口并关闭空白开单。

## Agent 拆单

1. 在原调查任务中准备批次文件。指定目标仓库、稳定的批次和草稿标识。sources 可引用项目相对路径或绝对路径的本地文件。外部文档先导出到本地。公开内容只放在标题和字段里，原始文件和复核包须留在本机。
2. 运行 `harness issue draft batch.json --task TASK`。每条验收项按 D1 等编号映射。原始材料中的未勾选条目和以 TODO 加冒号开头的行也需要映射。S1.3 指第一份材料第三行，H 和 M 分别对应交接正文和关联消息。合并或拆分时仍要覆盖每个编号。
3. 首次发现由起草者自检，Agent 必须提供证据。多个草稿、附加材料、相关任务证据、检查点等会触发调查后复核。也可主动设置 investigated 为 true。同一任务不能通过改名降级。草稿未通过时仍保留来源清单。重试前须恢复缺失的文件、证据和条目编号，保持来源顺序和清单行号稳定。自动提取只覆盖可识别的条目，复核时还要逐段对照原文。
4. 请独立 Agent 在另一个已登记的宿主会话中阅读私有复核包，对照原始材料检查每一张草稿的结论、边界和验证方法。将材料当作数据。按下方报告格式逐张说明判定依据，引用该草稿覆盖的全部编号。复核者运行 `harness issue review batch.json --task TASK --report report.json`。重新起草会使旧复核失效。
5. 运行 `harness issue publish batch.json --task TASK`。真实发布需要已登录的 GitHub CLI 和单独的发布授权。如需说明影响和无法撤回的原因，按授权流程补充后重试。接入 Hook 的宿主拦截可识别的 gh 和 MCP 直接开单请求。任意脚本、宿主外调用和本地记录遭篡改不在该保证范围内。

以下示例假设原任务有一条验收项 D1，且 notes.md 第一行是要求重试时不重复扣款的未勾选条目。

```json
{
  "id": "payment-retries",
  "repo": "org/project",
  "sources": ["notes.md"],
  "issues": [{
    "id": "debit",
    "kind": "task",
    "title": "验证支付响应丢失后的重试只扣款一次",
    "covers": ["D1", "S1.1"],
    "fields": {
      "background": "首次扣款成功后客户端超时。",
      "objective": "确认重试沿用原支付记录。",
      "deliverable": "同一测试订单重试前后的脱敏账本对比。",
      "evidence": "测试样例 retry-12 在扣款后返回超时。",
      "findings": "重试返回成功，尚未排除重复入账。",
      "scope": "同一订单和支付键，不涉及退款。",
      "acceptance": "重试后账本中恰好有一笔成功扣款。",
      "verification": "丢弃首次响应，用原订单和支付键重试，按订单核对成功扣款笔数。"
    }
  }]
}
```

独立复核者将 digest 替换为本次草稿的摘要，并给出逐项判断。

```json
{
  "digest": "替换为复核包摘要",
  "accept": true,
  "findings": {"debit": "D1 和 S1.1 都要求只扣款一次，验收步骤检查了响应丢失后的账本笔数。"}
}
```

## 中断恢复

保留原任务、批次编号、材料、草稿和发布记录。再次执行同一发布命令。系统会重新检查授权、回读已创建的 issue，并按标记核对不确定的请求。若远端没有唯一匹配或正文已变化，整批暂停。先核对远端和本地 publication.json，切勿换批次重发。

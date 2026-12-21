# 复述测试（restatement test）— SELL-05

目的：检验读者读完首屏/首段后，能不能用自己的话复述出我们想让他记住的那一句话；不能，就改表达，
不先投放。**本实验只写方法，未联系任何读者、未发布（离线材料）。**

## 每个变体想让读者记住的一句话

| 变体 | 英文（主） | 中文 | 要能复述出的核心概念 |
|---|---|---|---|
| A `A-coordination-cost` | Every parallel agent adds a coordination bill: measure it before you pay it. | 每多开一个并行 Agent，就多一笔协调成本：先量，再付。 | 并行 Agent 有协调成本（等待分钟、被阻塞 lane、人工分钟、结果混用）；加 Agent 前先用"每次合格交付成本"算账 |
| B `B-locate-the-wait` | Before you add another agent, find where the verification wait actually is. | 加下一个 Agent 之前，先定位验证等待到底在哪里。 | 验证等待藏在三处（共享席位、外部锁、门禁自身时长）；先定位再选修复 |

## 做法（需要单独授权后才能对真人执行）

1. **对象**：3–5 位目标受众（同一台机器上并行跑 2–4 个 coding agent 的 2–5 人团队技术负责人）。
   仅用公开或获授权渠道邀请；不群发、不联系个人；本目录不执行此步。
2. **材料**：每个变体只给一位读者看一个素材（默认 `variants/<id>/hero.md` 的正文部分，不含绑定表）；
   不同读者分到不同变体，避免互相提示。
3. **时长**：给读者看 30 秒，收起材料，不给笔记。
4. **复述**：10 分钟后问一句："用一句话说出你记住的内容。"（英文：*In one sentence, what do you
   remember?*）逐字记录原话，不纠正、不追问提示。
5. **追加两问**（只记录，不计入通过线）：
   - "如果现在要试，你会运行什么命令？"（看是否记住试用动作 `sh experiments/sell-05/try.sh` / `sell05-try-ok`）
   - "材料里有没有你觉得夸张或不信的数字？"（看是否出现绑定表以外的性能承诺）

## 通过线与判伪

- **通过**（某个变体）：
  - ≥3/5 位读者在无提示下复述出上表的**核心概念**（不要求逐字，同义即可）；
  - ≥2/5 位读者能说出试用动作（`try.sh` 或"一个有计时/预期输出的试用"）；
  - **0 位**读者复述出绑定表（`[C1]`–`[C7]`）以外的性能数字。
- **判伪**（任一）：
  - <2/5 位读者能复述核心概念；
  - 出现 **claim leak**：任何一位读者说出"节省 30%""快 10 倍""省 20 分钟"之类材料里没有绑定过的数字；
  - 读者记住了试用动作但说不清为什么值得试。
- **两个变体比较**：复述通过人数多的变体优先进入经授权的投放/试点；若两个都未过线，改写首屏后重测，
  不改产品。

## 记录格式（结果文件 `results/restatement.json`，执行时填写）

```json
{
  "schema": "harness.sell.restatement/v1",
  "variant": "A-coordination-cost",
  "readers": [
    {"id": "r1", "verbatim": "<原话>", "core_concept": true, "trial_action": false,
     "unsupported_number": null, "minutes_after_reading": 10}
  ],
  "passed": false,
  "note": "offline method only until a reader test is authorized"
}
```

## 当前状态

**未运行**（`not_run_offline_only`）。原因：issue #36 要求仅准备材料，不联系客户、不发布；任何读者测试
都属于对外触达，需要单独的授权 ask。通过此测试之前，两个变体都保持 `draft_offline_not_published`。

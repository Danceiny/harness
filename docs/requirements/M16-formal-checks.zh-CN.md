# M16 · 并发和状态机的形式化检查

[English](M16-formal-checks.md)

| | |
|---|---|
| 状态 | **已建成** |
| 版本 | 0.4 |
| 跟踪 | [#264](https://github.com/Danceiny/harness/issues/264) |
| 核对基准 | `0491cb0`，2026-12-24；于 `rsi/264-formal-checks` 收尾，2026-12-27 |

**现在，形式化检查通过是有意义的。** `harness formal init` 为任意合法名称写出模块名与文件名一致的模型、一个必须违反性质的改坏版本和一份配置。`harness formal check` 拒绝没有不变式或性质的配置，把解析错误算作失败，只有模型成立且改坏的版本确实违反性质时才通过。建议按整词匹配，harness 自己的一个真实状态机由单独的 CI 作业用 TLC 运行。

## 需求与范围

涉及重试、锁、投递保证或状态机的工作，可以附带一次模型检查。测试只试几种交错顺序，模型检查会把所有顺序都试一遍。默认关闭，项目或任务需要时才启用。

不在范围内：证明代码与模型一致；其他证明工具；把 TLC 打包进 harness。

## 设计

### 现在怎么工作

- `harness formal init <name>` 在 `.harness/formal/<name>/` 下写出：
  - `<module>.tla`：带一条不变式 `Bound` 的小模型；`<module>` 是 slug 把 `-` 换成 `_`，以数字开头或是 TLA+ 关键字时加前缀 `m_`，保持模块标识符合乎习惯（`retry-queue` → `retry_queue`，`9lives` → `m_9lives`，`module` → `m_module`）；模块名始终与文件主名一致，这是 TLC 的要求；
  - `<module>_broken.tla`：同一模型，但 `Next` 会走到 `x = 3`，违反 `Bound`；
  - `<module>.cfg`：写明 `SPECIFICATION Spec` 和 `INVARIANT Bound`；
  - `README.md`：列出这些文件以及怎么运行。
- `harness formal check <name>` 先读配置，若没有任何 `INVARIANT`/`INVARIANTS`/`PROPERTY`/`PROPERTIES` 指明性质（注释不算），直接拒绝；目录里没有改坏的版本也拒绝。然后对模型和改坏的版本各跑一次 `tlc`，每次用独立的临时 `-metadir`，不往仓库里写东西。只有模型退出码为 0 且没有报错、改坏的版本以性质违反退出（TLC 退出码 10–14，或输出说明性质被违反、到达死锁），检查才算通过。退出码 150/151 或解析/语义报错都算解析错误：检查失败，绝不当作违反性质。找不到 `tlc` 会点名并以 1 退出，不会悄悄通过。
- 改动前留下的 `spec.tla`、`spec.cfg`、`spec_broken.tla` 在按名找不到时仍会被找到，老目录补上改坏的版本后继续可用。
- `harness intake` 在目标或完成标准里出现触发词且按整词匹配时给出建议（`race` 不匹配 `trace`，`retrying` 不匹配 `retry`；`state machine`、`exactly-once`、`distributed lock` 按短语匹配）。
- 仓库在 `.harness/formal/authorization-request/` 下带一个 harness 的真实状态机：授权申请的各个状态（`needs-plan`、`pending`、`approved`、`denied`、`used`、`withdrawn`、`expired`、`unconfirmed`），性质是 `TypeOK` 和 `AtMostOnce`（`spent <= 1`）。改坏的版本允许从 `used` 再次 `Spend`，所以 `AtMostOnce` 会失败。
- `.github/workflows/ci.yml` 里的 `formal` 作业下载固定版本的 `tla2tools.jar`（v1.7.4，校验 SHA-256），在 PATH 上放一个 `tlc` 包装脚本，对仓库里的模型运行 `harness formal check authorization-request`。
- 手册要求把改坏的版本留在目录里，而不是看一眼再改回去。

### 目标方案

```toml
[[dod.item]]
id = "delivery-model"
text = "投递模型成立"
run = "harness formal check delivery"
when = ["src/queue/**"]
```

### 决定与备选

| 决定 | 备选 | 理由 |
|---|---|---|
| 直接用 TLC | 自己写检查器 | 现成、有人维护，公开资料讲的也是它 |
| 通过项目自己的检查项接入 | 在内核里加新闸门 | `when` 路径已经能选定适用的改动 |
| 把改坏的版本留成文件 | 相信一句“试过了” | 每次都会重跑，性质一旦被削弱就能看出来 |
| 解析错误算失败，绝不算违反性质 | 任何非零退出都当作抓到了缺陷 | 改坏的版本如果只是解析不过，证明不了性质 |
| 配置没写性质就拒绝 | 让 TLC 对空检查报成功 | 空模型通过正是这个 issue 要消除的假绿 |
| 按整词匹配 | 子串搜索 | `trace` 不是 `race` |
| 默认关闭 | 目标里有 “retry” 就强制 | 只凭目标里的一个词就拦住任务，理由不充分 |

### 失效情形

- **模型对，代码错。** 这项检查看不出来。报告只说哪个模型成立，绝不说代码已验证。
- **状态空间太大。** 单次 TLC 运行限时 300 秒；超时退出 127，算失败。把模型里的常量调小，并在 README 里写明。
- **同事的机器上没有 TLC。** 检查失败，并指出缺什么工具，不会悄悄通过。
- **改坏的版本跟着模型一起被削弱。** 检查仍会通过，但改坏的版本是 diff 里的文件，评审能看到；它应当保持小而固定。

## 实现

### 已有部分

| 部分 | 文件 | 符号 |
|---|---|---|
| 起始文件、配置检查、运行、判定、词表 | [formal.rs](../../rust/src/formal.rs) | `init`、`check`、`module_name`、`cfg_properties`、`suggested`、`find_tlc`、`classify`、`judge` |
| 命令 | [poteto.rs](../../rust/src/commands/poteto.rs) | `cmd_formal_init`、`cmd_formal_check` |
| 接任务时的建议 | [intake.rs](../../rust/src/intake.rs) | `crate::formal::suggested` |
| 真实状态机及其改坏的版本 | [authorization_request.tla](../../.harness/formal/authorization-request/authorization_request.tla) | `AtMostOnce`、`TypeOK` |
| 带真实 TLC 的 CI 作业 | [ci.yml](../../.github/workflows/ci.yml) | `formal` |
| 方法 | [formal.md](../../rust/data/playbooks/formal.md) | `Keep the broken variant.` |
| 用假 `tlc` 的端到端测试 | [tests/formal.rs](../../rust/tests/formal.rs) | `check_passes_when_the_model_holds_and_the_broken_variant_violates` |

### 剩余工作

#264 的验收没有剩余项。剩下的局限是：本仓库之外还没有任务通过 `[[dod.item]]` 用过模型检查。

## 评测

### 指标

| 指标 | 怎么算 | 目标（建议值） |
|---|---|---|
| 有意义的通过 | 改坏的版本确实违反性质的通过次数 ÷ 全部通过次数 | 100% |
| 找出预埋缺陷 | 模型发现的交错缺陷 ÷ 预埋的已知缺陷 | 至少 5 个中找出 4 个 |
| 多余的建议 | 给了与并发无关的任务的建议 ÷ 全部建议 | 不超过 20% |

### 用例

| 用例 | 预期 |
|---|---|
| 先 `harness formal init retry-queue`，再检查 | 能解析并通过，改坏的版本违反 `Bound` |
| `harness formal init 9lives` / `module` / `payment-client` | 模块名与文件一致（`m_9lives`、`m_module`、`payment_client`）并通过 |
| 模型保证最多投递一次 | 通过 |
| 同一模型允许第二次投递 | 失败，并指出违反了哪条性质 |
| 配置里没有不变式也没有性质的模型 | 在 TLC 运行之前被拒绝（退出 1） |
| 改坏的版本有解析错误 | 失败：解析错误不算违反性质 |
| 模型自己违反性质 | 失败 |
| 改坏的版本反而通过 | 失败：性质什么也没抓住 |
| 反例：目标是 “fix the trace view” | 不给建议 |
| 正例：目标是 “fix a race condition” | 给建议 |

### 已经跑过什么

2026-12-27 在 macOS（arm64，Java 8）上，用构建好的程序配合来自 `tla2tools.jar` v1.7.4 的 TLC 2.19（SHA-256 `936a262061c914694dfd669a543be24573c45d5aa0ff20a8b96b23d01e050e88`）：

- `harness formal init retry-queue`、`9lives`、`module`、`payment-client` 后各自 `harness formal check`：退出 0；模型成立，改坏的版本以 12 退出并报 `Invariant Bound is violated`。
- 对仓库里的模型运行 `harness formal check authorization-request`：退出 0；`authorization_request.tla` 成立（8 个不同状态），`authorization_request_broken.tla` 以 12 退出并报 `Invariant AtMostOnce is violated`。
- 配置里不写性质：拒绝，退出 1，TLC 没有运行。把改坏的版本改出语法错误：退出 1，提示 “a parse error is not a property violation”。
- `harness intake "Fix the trace view"` 不给形式化建议；`harness intake "Fix the race condition"` 给。
- `formal` 的 11 个单元测试和 `rust/tests/formal.rs` 的 7 个端到端测试（用假 `tlc`）全部通过。

2026-12-27，`formal` CI 作业在 GitHub Actions 上运行（run 52186710062）：下载并校验了 tla2tools.jar v1.7.4，`harness formal check authorization-request` 以 0 退出（`authorization_request.tla` 成立，`authorization_request_broken.tla` 以 12 退出），新建的 `formal init retry-queue` / `formal check retry-queue` 也以 0 退出。

### 说明不了什么

本仓库之外还没有任务用过模型，而且模型都很小（授权申请 8 个不同状态，生成的骨架 3 个）。

## 待决问题

- M16 没有未决问题。`formal` CI 作业是对每次改动都跑，还是只在 `.harness/formal/**` 或 `rust/src/formal.rs` 改动时跑，是一个成本选择；目前它足够便宜，每个拉取请求都跑。

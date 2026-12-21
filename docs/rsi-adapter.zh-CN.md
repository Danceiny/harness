# RSI 适配器

[English](rsi-adapter.md)

递归自我改进宿主（[Gear](https://github.com/rsi-gear/gear)、[Sage](https://github.com/ZHangZHengEric/Sage)、[RRSI](https://github.com/google-research/rrsi)、[RSIComposer](https://github.com/FreedomIntelligence/RSIComposer)、……）可以**提出**对工程师工作方式的改动。harness 仍然是**证据、授权、经济学适应度和什么被保留**的权威。

本页就是契约。Rust 接口：`harness::rsi`（候选）和 `harness::rsi_seeds`（回放种子）。CLI：`harness rsi sample|check|adopt|pr|rollback|seeds`。

## RSI 宿主可以改什么

| 允许的目标 | 示例 | 接受后的路径 |
|---|---|---|
| 手册 / 技能文本 | data/playbooks 下的方法页 | owner 决策请示 → 人工编辑 |
| 工具笔记 / 生成的工具 | `tools.toml`、M14 产物 | owner 决策请示 → `tool note` / 生成 |
| 完成标准检查提案 | 带回放证据的新检查 id | 指示 `harness evolve` replay/keep |
| 组织 pack / 技能草稿（0.5） | manifest 里的 `pack:<id>` 目标 | owner 决策 → 组织 pack 工作树 + `rev` 提升 |
| Hook 策略参数 | 绊线 standing、召回上限 | owner 决策请示 → 配置 diff |

## RSI 宿主绝不能做什么

- 没有 keep/revert 证据就把候选自动提升进活的工程师主目录。
- 绕过 `auth` 或改写长期授权。
- 把召回的 OpenViking / Mem0 文本当作已完成的完成标准项。
- 以双装第二个停止闸门的方式编辑 Agent 厂商设置（见[全景](integrations-landscape.zh-CN.md#同层同行共存--对照)）。
- 设置 `auto_adopt: true`——适配器会拒绝。

## 提交形态

一个候选是一个目录（通常是 git 工作树）加一个 manifest：

```json
{
  "schema": "harness.rsi.candidate/v0",
  "id": "cand_…",
  "host": "gear|sage|rrsi|rsicomposer|other",
  "hypothesis": "one sentence the host claims will improve the suite",
  "targets": ["playbook:intake", "tool:verify"],
  "bad_evidence": ["ev_…", "ev_…"],
  "good_evidence": ["ev_…"],
  "suite": "optional suite id or path",
  "diff_ref": "git commit or worktree path"
}
```

`rsi::validate_submission` 强制执行的规则：

1. `schema` 必须是 `harness.rsi.candidate/v0`。
2. `bad_evidence` 和 `good_evidence` 是**存在**于 `~/…/evidence/<project>/<day>/<id>/`（或旧式扁平 `*.json`）下的证据 id 的非空列表，或标记为 `external:…`。
3. `targets` 非空；每个条目点名 harness 认识的 kind（`playbook:`、`tool:`、`check:`、`config:`）。
4. 不得有 `auto_adopt: true` 字段——采用永远是单独的 harness 步骤。

## 源码候选（schema v1）

源码候选是在**独立 git 工作树**中提交的代码改动。它的 manifest 使用 `harness.rsi.candidate/v1`，绑定审阅者复现和撤销它所需的一切：

```json
{
  "schema": "harness.rsi.candidate/v1",
  "id": "cand_…",
  "host": "gear|sage|rrsi|rsicomposer|other",
  "hypothesis": "one sentence the host claims will improve the suite",
  "targets": ["source:src/calc.rs"],
  "bad_evidence": ["ev_…", "external:…"],
  "good_evidence": ["ev_…"],
  "suite": "optional suite id or path",
  "source": {
    "base_sha": "<40-hex commit>",
    "candidate_sha": "<40-hex commit; worktree HEAD>",
    "diff_sha256": "<64-hex sha256 of `git diff --binary --no-color --no-ext-diff --no-textconv <base> <candidate>`>",
    "allowed_paths": ["src/calc.rs", "docs/**"],
    "rollback": "how to undo this candidate (e.g. `git revert --no-edit <candidate_sha>`)",
    "worktree": "path to the independent worktree (relative to the manifest directory, or absolute)",
    "round": {"id": "round-1", "sha256": "<sha256 of the round descriptor bytes at base>"}
  }
}
```

**轮次描述符**（`harness.rsi.round/v1`，默认 `.harness/rsi/round.json`，从 `base_sha` 提交读取——绝不从候选的副本读取）列出了该轮次中候选不得触碰的路径：`grader`（测试、CI、轮次文件自身）、`permissions`（授权、策略、hook、生成器）、`budget`（经济学、RSI）。`base_ref` 指定 base 分支（默认：仓库主工作树中签出的分支，否则 `main`）。`source.round` 可选（`id`、`sha256`，以及描述符位于 `.harness/rsi/round.json` 之外路径时的 `file`）；给出时必须与 base 上的描述符匹配。没有描述符的仓库获得 harness 的默认轮次（见规则 6）。

`rsi::validate_source` 强制执行的规则（适用于所有 `harness rsi check`、`adopt`、`pr`、`rollback`）：

1. 形态：非空的 `id`、`hypothesis`、`targets`（每个是 `source:`）、`bad_evidence`、`good_evidence`；证据 id 存在于工程师主目录下或是 `external:…`；`base_sha` 和 `candidate_sha` 是完整的 40 位十六进制 SHA；`diff_sha256` 是 64 位十六进制；`allowed_paths` 和 `rollback` 非空；未知的 `source` / `source.round` 字段被拒绝（候选不能重述轮次）。
2. 工作树：路径是仓库的**链接**工作树，而不是主检出；`HEAD` 等于 `candidate_sha`；除了 manifest 本身没有未提交的改动。
3. Diff：计算出的 `diff_sha256` 与 manifest 匹配。
4. 基线：`base_sha` 存在，是 `candidate_sha` 的祖先，且等于 `base_ref` 当前的顶端；base 上的轮次描述符与 manifest 绑定匹配。如果 `base_ref` 移动了、候选未包含它，或轮次变了，拒绝并说 `baseline drift`。
5. 范围：每个改动路径匹配 `allowed_paths`（glob，`**` 跨目录）。
6. 受保护路径：没有改动路径匹配 `round.grader`、`round.permissions` 或 `round.budget`，且轮次描述符自身不可更改。没有描述符时，适用 harness 自己的保护面（`rust/tests/**`、`tests/**`、`.github/**`、`rust/src/auth.rs`、`rust/src/rules.rs`、`rust/src/economics.rs`、`rust/src/rsi.rs`、策略和 hook）。
7. 不得有 `auto_adopt`、`auto_merge`、`auto_apply`、`auto_promote`、`adopt: true` 或 `merge: …`——在顶层、`source` 内或 `source.round` 内。采用和合并是人工步骤。

`harness rsi check <dir>` 验证候选并打印绑定（`ok <id> …` 加上 `source base=… candidate=… diff=… round=…` 行）。`harness rsi adopt <dir>` 在聚焦任务上提交 owner 决策请示，附带绑定和回滚指令；它以 `2` 退出，因为仍需人类决定。`check` 和 `adopt` 都不写 base 分支、不创建工作树、不合并。`--baseline` 应用与 v0 相同的经济学适应度门禁。

### 样例、PR 草稿与回滚演示

```sh
harness rsi sample /tmp/rsi-sample                 # generate a self-contained sample candidate
harness rsi check /tmp/rsi-sample                  # validate the binding, scope and round
harness rsi adopt /tmp/rsi-sample                  # file the owner-decision ask (no write to main)
harness rsi pr /tmp/rsi-sample --out pr.md         # reviewable PR draft (text only; never pushes)
harness rsi rollback /tmp/rsi-sample               # demonstrate rollback in a detached scratch worktree
```

`harness rsi sample <dir>` 在 `main` 上写一个仓库，base 提交带轮次描述符，一个分离的链接工作树持有候选提交，以及 `manifest.json` 绑定两个 SHA、diff 哈希、允许范围和回滚指令。它只在 `<dir>` 下写入。

`harness rsi pr <dir>` 打印（或用 `--out PATH` 写入）Markdown PR 草稿：绑定、假设、证据、允许范围、改动文件、diffstat、审阅中的提交、回滚指令和复现命令。它从不推送、合并或开 PR。

`harness rsi rollback <dir>` 在工程师主目录下的分离临时工作树检出候选（登记租约，之后移除），在那里 revert `base..candidate`，检查结果树等于 base 树，并证明 base 分支和主检出没有移动。退出 `0` 表示回滚恢复了 base 树；不能干净应用的 revert 以 `2` 退出并给出原因，且不向 base 分支写任何东西。

## 采用路径

```text
RSI host → write candidate + manifest
         → harness rsi check <dir>
         → harness economics score --json > before.json   # optional fitness baseline
         → harness rsi adopt <dir> [--baseline before.json]
              check:*  → print evolve replay/keep instructions (nothing written)
              playbook:* / tool:* / config:* → owner-decision ask on the focused task
              source:* → owner-decision ask with the binding; `rsi pr` draft; `rsi rollback` demo
         → human / evolve keep | revert
```

对 `source:*` 候选，人的路径是：阅读 `rsi pr` 草稿，运行 `rsi rollback`，若接受则手工合并候选分支。harness 自身从不写 base 分支，也从不合并。

当聚焦任务的 Score 出现奖励指标回退或未通过请示/注意力卫生时，`--baseline` 拒绝采用——与 [`evolve keep`](economics.zh-CN.md#rsi-与-evolvescore-作为适应度)相同的适应度门禁。

## 与 evolve / economics 的关系

| 机制 | 职责 |
|---|---|
| `evolve` | 内层工程纪律：感知 → 提出 → 证明 → 保留 |
| RSI 宿主 | 对许多候选和套件做外层搜索 |
| 本适配器 | 接缝：候选只能带着可审计的坏/好证据进入 |
| `economics` Score / ΔScore | 用于保留和 `rsi adopt --baseline` 的适应度 |

harness 不实现 GEPA、OPRO、ACE 或 RRSI 搜索。当那些**输出**携带证据时，它接受它们。

## 回放种子（RSI-001）

回放种子是从历史中切出的任务，**在起始树上失败、在修复上通过**：生成器只看到任务和起始 SHA，验证器持有隐藏验收。目录位于 [`rsi/`](../rsi/README.md)：给生成器的卡片在 `rsi/seeds/`，隐藏验收脚本和参考元数据在 `rsi/hidden/`，拆分和分组在 `rsi/manifest.json`，筛除候选和缺口在 `rsi/gaps.json`。

| 命令 | 做什么 |
|---|---|
| `harness rsi seeds` | 验证目录与拆分，然后打印拆分、分组、筛除候选和缺口 |
| `harness rsi seeds --report` | 按需打印同一份报告 |
| `harness rsi seeds --blind <dir> [--split exploration\|holdout\|all]` | 写出给生成器的包：不透明 id、起始 SHA、任务、环境、起始树导出命令；拒绝泄露参考修复、哈希、断言或私有日志的包 |
| `harness rsi seeds --verify [--repo <path>] [--only <id>] [--target-dir <path>]` | 在临时工作树检出每个种子的起始和修复提交，各自构建 `harness`，运行隐藏验收：只有起始树失败且修复树通过才成立 |
| `harness rsi seeds --json` | 目录与缺口的 JSON |

隔离：生成器得到盲包和 `git archive <start_sha>`（没有 `.git`，没有后续提交），永远没有 `rsi/hidden/`。验证器拒绝答案字段、私有日志标记、未知分组、不在原组中的变体、没有探索种子的 holdout 问题，以及重复隐藏断言或点名修复提交的描述。这是文件和 manifest 的边界，不是沙箱：拥有完整历史或网络的生成器仍然可以读取后续提交。

# RSI-007 · 用 Gear 跑一次 Playbook 优化并和直接提案对照（issue #23）

## 结论

**负结果：这一轮没有值得采用的 playbook 改动。** 在同一批 3 个探索回放任务、同一模型
（`ccs-claude-openai--deepseek-v4.1-flash-1214[1m]`，claude CLI 2.1.353）和同一组单位预算上限下：

| 臂 | 结果 | 候选 playbook 通过 | 元调用（USD） | 候选评估（USD；任务尝试） | 超共享基线开销（USD） | 被上限截断的尝试 | 人工干预 | `harness rsi check` |
|---|---|---|---|---|---|---|---|---|
| 共享基线（`testing` 原样） | — | **2/3** | — | — | 基线本身 $0.4626（1 次超时未报成本） | 1 超时 | 0 | — |
| 直接提案（1 次反思 + 1 次评估） | **退化**（Δ −1） | **1/3** | 1（$0.0572） | 1（$1.3806；3 次） | $1.4378 | 1 次 max-turns、1 次 max-budget | 0 | ok（`cand_rsi007_direct`） |
| Gear ACE（2 轮：2 次反思 + 2 个候选评估） | **未提升**（Δ 0，提名 anchor） | **2/3**（= 原 playbook） | 2（$0.0647） | 2（$1.0238；6 次） | $1.0885（另有 2 次超时未报成本） | 2 超时 | 0 | ok（`cand_rsi007_anchor`） |

- **ACE 的两轮提案都没有超过基线**：第 0 轮 curator 加了 9 条 playbook 条目（基本是复述现有 `testing`
  内容），候选 `cand_1` 拿了 2/3（与基线持平，ACE 只在严格更高时接受）；第 1 轮 curator 返回空 delta
  （0 条 add/replace/remove，渲染成空的 `## Learned playbook` 小节），候选 `cand_2` 拿了 1/3。ACE 终态
  `stop`，提名 anchor → 最终候选就是未改动的原 playbook，manifest 为 `cand_rsi007_anchor`，已被
  `harness rsi check` 校验通过。
- **直接提案反而退化**：它加了 3 条较具体的条目（先盘点默认值/阈值出现的位置、成对写读流程测往返与幂等、
  多设置任务列清单），候选评估 1/3：`brief` 撞 40 轮上限（未改文件）、`report` 撞 $0.80 预算上限（未改
  文件），只有 `zcode` 通过。该候选的 manifest（`cand_rsi007_direct`）也通过了 `harness rsi check`，
  但**不建议采用**。
- **搜索开销**：ACE 比直接提案多 1 次元调用和 3 次任务尝试（2 个候选 × 3 任务 vs 1 个候选 × 3 任务），
  元调用本身很便宜（$0.05–$0.06，16 s），贵的是候选评估（每轮 3 次任务尝试，约 $0.5–$1.4）。两臂的
  实际花费都低于各自的单位上限之和，真正限制实验的是任务尝试被墙钟（480 s）和轮次/预算上限截断。
- **失败率**（按任务尝试计，含被上限截断和未改文件的尝试）：基线 1/3 失败；直接提案候选 2/3 失败
  （`error_max_turns` 41/40、`error_max_budget_usd` $0.81/$0.80）；ACE 搜索阶段 6 次尝试中 2 次超时、
  4 次完成，候选通过 3/6。3 个任务的样本量下，±1 个任务就是噪声范围：例如基线 `brief` 用 31 轮通过，
  ACE `cand_2` 的 `brief` 用 19 轮却未改任何文件，直接提案 `brief` 撞 40 轮上限——**本轮不能把任何差异
  归因于 playbook**。
- **人工时间**：全部 headless，**0 次人工干预**（`--permission-mode bypassPermissions`，stdin 关闭，
  `permission_denials` 0，无审批等待）；一键复跑脚本见下。采用与否是 owner 决策（`harness rsi adopt`
  会登记 owner-decision ask，本轮没有发起）。适配器实现 + 探索 + 运行 + 文档 = 本 worker 会话约 8 小时
  （其中真实对比运行约 30 分钟墙钟）。

**真与模拟，分清：**

| 项 | 性质 | 说明 |
|---|---|---|
| Gear 0.2.5 ACE 算法状态机、`MergePlaybook`、`CompareCandidates` | **真实** | 从 tag `v0.2.5`（commit `cb89ebaf…`）导入，`ace.py` / `playbook.py` 的 sha256 逐一校验；外部 Python 进程逐 step 驱动 `ACE.step`，所有 effect 由适配器执行 |
| 任务尝试 | **真实** | 3 个探索回放 seed 的 start tree（`git archive`，无历史），headless `claude -p` 真实模型调用，离线 `cargo build`，隐藏 `accept.sh` 通过 `harness prove` 记证据 |
| 元调用（curator / 直接提案） | **真实** | 真实模型调用，使用 Gear 自带的 ACE 反思 prompt + `add/replace/remove` schema（直接提案用同一 prompt/schema，只做一轮） |
| 离线 fixture（`adapter/fixture_grade.py`、`fixture/run_fixture.sh`、`results/fixture/`） | **模拟** | 3 个"任务"是对 playbook 文本做子串检查的玩具检查（无模型、无 cargo、无网络），每份输出都标 `"simulated": true`，对照表标题写 `SIMULATED (fixture)`；只证明适配器接线，不代表任务成功率。有 Gear 时跑真实 `ACE` 状态机（`engine: "gear-0.2.5"`）；没有 Gear 时（如 CI runner）跑内置的纯标准库 ACE 形回环（`engine: "builtin-fixture"`，同样探针无模型）；`RSI007_NO_GEAR=1` 强制后者 |
| Gear CLI `gear refine` 端到端 | **未跑成** | 本机没有 `hitch` 和 `docker`；最小失败样本在 [`results/real/gear-cli-failure-sample.txt`](results/real/gear-cli-failure-sample.txt) |

## 接入限制（Gear 0.2.5）

1. **Gear CLI 的 `gear refine` 在本机跑不起来**：Gear 的 Target profile 必须是 `--kind hitch`
   （Hitch 评估执行器，需要 `hitch` 可执行文件和 Docker/Harbor），而本机 `which hitch docker` 两者皆无。
   最小失败样本（scratch `HOME`，已脱敏）：

   ```text
   $ gear profile create default-target --kind hitch --adapter pi --model <model> --project proj
   {"code":"executable-unavailable","message":"Install or configure hitch","retryable":false}
   $ gear refine --rounds 1 --dry-run --project proj        # 无 Target profile
   {"code":"profile-unavailable","message":"Unable to load profile default-target","retryable":false}
   $ gear profile create default-target --kind codex --model gpt-5 --project proj   # 成功，但…
   $ gear refine --rounds 1 --dry-run --project proj        # 把 Codex profile 当 Target
   {"code":"profile-role-mismatch","message":"Hitch profiles are Target profiles; Codex profiles are Meta profiles","retryable":false}
   ```

   CLI 能安装（`npm install rsi-gear@0.2.5`，55 个包，17 s）、`gear setup --python python3` 能建好
   托管 Python、`gear doctor` 的 node/python/configuration/isolation 通过、`gear algorithm test gepa`
   离线通过；卡点只在 Target 执行器（Hitch/Docker）和 Meta 凭据（codex 需要 api.openai.com）。
2. **所以本轮用 Gear 0.2.5 的 Python SDK 驱动 ACE**：`rsi-gear@0.2.5` 的 npm 包内含 `python/gear/`，
   其中 `gear.algorithms.ace.ACE` 只依赖标准库即可导入（`psutil`、`PyYAML`、`tomli_w` 只有 benchmark
   等模块需要，托管 venv 里装了，但 `install_gear.sh` 用 `PYTHONPATH` 直接指向源码树即可，无需 pip 安装）。
   适配器扮演 Gear runtime 的角色执行 effect：`execute`（跑任务尝试 + 隐藏验收 + `harness prove` 记证据）、
   `read`（返回 playbook 文本页）、`meta`（一次 headless 模型调用，prompt/schema 原样取自
   `ACE.proposer`）、`candidate`（取 `MergePlaybook` 渲染后的新 playbook）。**这不是 Gear CLI 的 Hitch
   流水线**；它用的是同一份 Gear ACE 算法代码和同一套 playbook 合并/比较/接受规则，限制是 Gear 运行时的
   沙箱、证据工件、预算门控等没有参与。
3. **模型与预算**：任务 agent 和 curator 用同一个模型（deepseek-v4.1-flash，非前沿模型），任务尝试上限
   `--max-turns 40 --max-budget-usd 0.80`，墙钟 480 s；元调用 `--max-turns 2 --max-budget-usd 0.10`，
   120 s。超时被杀的任务尝试不会打印 result 信封，成本未知（报告中单列 `cost_unknown_attempts`，不假装
   总和是完整的）。
4. **样本量**：3 个任务 × 每候选 1 次尝试，没有 A/A 噪声带；`rsi` 里还有 1 个 holdout 变体（与 brief 同
   start/fix，不同验收），本轮未纳入。
5. **curator 看到的信息**：只有任务卡片（标题/描述）、每个任务的通过/失败和失败尝试的最后发言。隐藏验收
   断言、start SHA、参考修复都不给 curator 和任务 agent。真实 Gear 的 Meta 能读证据工件；这里只给了摘要。

## 候选 diff

- **ACE**：最终候选 = 原 playbook（`cand_rsi007_anchor`，diff 为空）。被 ACE 拒绝的两轮提案：
  第 0 轮 9 条 add（见 [`results/real/ace/report.json`](results/real/ace/report.json) 的 `ace.rounds[0].delta`，
  内容为对现有 testing playbook 的复述：写 claim、选测试层级、失败路径、确定性、最终树上跑 `harness prove`/`harness verify` 等）；
  第 1 轮空 delta（0 add/0 replace/0 remove）。
- **直接提案**：3 条 add，无 replace/remove（见 [`results/real/direct/candidate/candidate.diff`](results/real/direct/candidate/candidate.diff)）：
  改默认值/阈值/字段前先盘点所有出现位置并一起更新；成对写读/安装检查流程测往返与幂等；多设置任务先列清单再逐项对最终 diff 核验。
- 两个候选的 manifest 都通过 `harness rsi check`：
  `ok cand_rsi007_anchor host=gear targets=1 bad=1 good=2` 与
  `ok cand_rsi007_direct host=gear targets=1 bad=1 good=1`。

## 采用建议

**不采用本轮任何 playbook 改动。** 理由：ACE 没有接受任何提案（最终候选=原 playbook，2/3）；直接提案
退化到 1/3。保留的是**适配器与流程**：

- 用 `experiments/rsi-007/` 作为「外部进程 + Gear ACE + `harness.rsi.candidate/v0`」的可复跑路径；
  `harness rsi check` 对两类候选（改进 / 无改进 / 降级）都能校验。
- 下一轮想拿到可归因的信号，需要先解决噪声：把任务尝试的上限（轮次/墙钟/预算）调到任务能自然完成，
  或把批次扩到 ≥4 个任务 × 每候选 ≥2 次重复并加 A/A 噪声带（RSI-002 的成对比较），再比较直接提案与 ACE。
- 想评估 Gear 完整流水线（Hitch 评估、沙箱、证据工件、预算门控），需要在有 `hitch` 和 Docker 的机器上跑
  `gear refine`，本轮没有这个条件。

## 下一条假设

1. **如果 curator 能看到任务 agent 的 diff/工具轨迹（而不只是通过/失败+最后发言）**，它对 `report` 这类
   多次撞上限的任务才能提出有用的改法；当前 9 条复述说明它没有拿到失败原因。
2. **在任务尝试不撞上限的预算下（例如 `--max-turns 60 --max-budget-usd 1.20` 或更小更聚焦的批次）**，
   直接提案与 ACE 的差异才可能落在 playbook 内容上而不是墙钟噪声上。
3. **把 holdout 变体纳入评估**（4 个任务），并跑 A/A 重复，先量出噪声带，再判断 Δ 是否可归因。

## 复现命令

```sh
# 0. 构建 harness（离线）
cd rust && cargo build --locked --bin harness && cd ..

# 1. 安装固定版本 Gear 0.2.5（只有这一步需要网络），校验 commit 与文件 hash
sh experiments/rsi-007/adapter/install_gear.sh /tmp/rsi007-gear-pin
export PYTHONPATH=/tmp/rsi007-gear-pin/gear/python

# 2. 离线 fixture（无网络、无模型、无 cargo；SIMULATED）
sh experiments/rsi-007/fixture/run_fixture.sh experiments/rsi-007/results/fixture

# 3. 真实对比（需要 claude CLI + 模型代理，花真实模型费用，约 30–35 分钟）
WARM_TARGET=/tmp/rsi007-pilot/target sh experiments/rsi-007/run_real.sh /tmp/rsi007-real

# 4. 用 harness 校验提交里的候选（把提交的证据元数据恢复进一个 scratch HARNESS_HOME）
python3 experiments/rsi-007/adapter/test_adapter.py --bin target/debug/harness
```

`test_adapter.py` 会把 `results/{real,fixture}/evidence/*.meta.json` 恢复进临时 `HARNESS_HOME`，再对四个
候选目录跑 `harness rsi check`，并跑离线 fixture、降级路径和 playbook front matter 往返检查
（当前 63/63 通过；`rust/tests/rsi007.rs` 在 `make verify` 里调用它）。

## 证据与产物

| 路径 | 内容 |
|---|---|
| [`results/real/comparison.md`](results/real/comparison.md) / [`comparison.json`](results/real/comparison.json) | 真实对比表、每臂指标、候选 diff |
| [`results/real/baseline/report.json`](results/real/baseline/report.json) | 共享基线：3 次任务尝试、逐任务证据 id、成本/tokens/墙钟 |
| [`results/real/direct/report.json`](results/real/direct/report.json) + [`candidate/`](results/real/direct/candidate/manifest.json) | 直接提案臂：1 次元调用、3 次任务尝试、候选 manifest/diff |
| [`results/real/ace/report.json`](results/real/ace/report.json) + [`candidate/`](results/real/ace/candidate/manifest.json) | Gear ACE 臂：2 轮、2 次元调用、6 次任务尝试、每轮 delta 与 diff、终态提名 anchor |
| [`results/real/evidence/`](results/real/evidence/E-20261221-a940a0.meta.json) | 12 个 `harness prove` 证据的 `meta.json` 副本（真实运行；按 label 可对应到任务与候选） |
| [`results/real/gear-cli-failure-sample.txt`](results/real/gear-cli-failure-sample.txt) | Gear CLI `gear refine` 不可运行的最小失败样本 |
| [`results/fixture/`](results/fixture/comparison.md) | 离线 fixture（**模拟**）的同样结构：基线 0/3 → 直接提案 2/3、ACE 2 轮后 2/3 |
| [`batch.json`](batch.json) | 批次：3 个探索 seed 的盲测 id、start SHA、隐藏验收路径、模型与预算 |
| [`adapter/`](adapter/README.md) | Gear 适配器、任务 runner、直接提案臂、比较器、离线 fixture 检查、安装脚本、测试 |

证据 id 对照（真实运行）：

- 基线：`rsi-149ef6c5` 通过 `E-20261221-a940a0`；`rsi-23e3844a` 通过 `E-20261221-55f210`；
  `rsi-41d866fd` 失败 `E-20261221-cef834`。
- 直接提案候选：`rsi-149ef6c5` 通过 `E-20261221-d01f80`；`rsi-23e3844a` 失败 `E-20261221-9843b7`；
  `rsi-41d866fd` 失败 `E-20261221-4ed001`。
- ACE `cand_1`：通过 `E-20261221-2b9b46`、`E-20261221-c80cb6`（`rsi-23e3844a` 超时但树已改对，验收通过）；
  失败 `E-20261221-a18015`。
- ACE `cand_2`：通过 `E-20261221-09cf7b`；失败 `E-20261221-21e538`、`E-20261221-d16e94`。

## 实耗

- **真实模型花费**（按 claude 信封 `total_cost_usd` 求和，未含 3 次被墙钟杀掉、未打印信封的尝试）：
  对比正式运行 $0.4626（基线）+ $0.0572 + $1.3806（直接提案）+ $0.0647 + $0.5024 + $0.5214（ACE）
  = **$2.99 报告值**，另有 3 次超时尝试成本未报。正式运行之前的结构校准与试跑（brief/zcode/report
  各次约 $0.26–$0.52，另加 2 次被杀）约 **$1.6 报告值**。合计约 **$4.6 报告值**（模型费用，非精确账单）。
- **墙钟**：真实对比一次约 30 分钟（基线 501 s + 直接提案 384 s + ACE 两轮各约 8 分钟，任务尝试 3 路
  并发）；本 worker 会话总耗时约 8 小时（含 Gear CLI 探索、校准、适配器实现、真实运行、结果整理与文档）。
- **人工时间**：运行期间 0 次人工干预（headless）；适配器实现与探索是一次性的，已固化在
  `experiments/rsi-007/adapter/`。
- **worker 预算**：1 个 Orca worker 会话，按本轮实际 token 记账。

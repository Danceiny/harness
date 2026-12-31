# 新会话能否照着修订稿做对？

[English](README.md)

Codex 和 Claude Code 分别与 Grok Build 桌面端原生 Plan 比较。两端共用同一份参照。[12 道公开题](calibration.json)只用于校准。这里没有真实宿主的成绩。**尚无真实留出集运行：不依据 fixture 做 rollout，也不因此默认开启规划提示。** 留出试验缺少真人读者或缺少有效的 Grok Build 参照时一律报「证据不足」（`insufficient`），不判通过，评分命令退出 2。

## 离线演练

在本目录运行，使用 Python 3.9 以上版本的标准库。所有试验记录留在检出目录之外。

```sh
python3 -B -m unittest -q test_evaluate.py
trial=$(mktemp -d)
python3 -B evaluate.py freeze calibration.json > "$trial/order.json"
pin=$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1]))["pin"])' "$trial/order.json")
touch "$trial/rows.jsonl"
python3 -B evaluate.py score calibration.json "$pin" "$trial/rows.jsonl" > "$trial/report.json"
```

空试验列出缺失项并返回 2。只有两个宿主都达标**且**每条证据索引都声明 `provenance: "live"` 才返回 0。校准恒报 `calibration`。fixture、synthetic、未声明来源的索引、缺行或缺少有效真实参照都报 `insufficient` 并列出 `reasons`。输入无效返回 1。评分不会调用模型或访问账户。

## 发题前固定方案

1. 校准时把 `order.json` 里的 12 行观察表复制到试验记录。逐题登记 Grok 实际提出的问题、初稿和修订稿差异、图文选择及交接表现。没看到的保留“未观察”。根据反例说明哪些做法值得保留。
2. 独立评测者另选未见题，先用其他试题估算样本量、重复次数、读者数、超时和成本上限。照公开文件建立私有清单，把 `phase` 设为 `heldout`，替换提交和全部题目。增加整数 `minimum_tasks`，以及非空文本 `pilot`、`executor`、`codex`、`claude`，注明样本量依据、执行模型、客户端版本和起草模型。固定参照版本与模型选择模式、隔离环境、材料权限、重试上限和共同预算。
3. 每题保留 `id, stratum, input, answer, change`，增加验收项编号数组 `criteria` 和其中的关键项数组 `critical`。评测者隔离保管原始材料与答案，并人工检查近义重复。评分器拒绝复用公开题编号及只改变大小写和空白的题目。
4. 两条命令均使用私有清单。采集前独立留存 `pin`，它绑定输入、顺序、公开题及评分代码。不能在看到结果后重新生成。保存清单、顺序、原始记录、证据和报告。
5. 每题每轮共七份。Grok 原生参照使用无历史、无 harness 指令的独立配置。每个宿主固定起草模型，比较当前做法 `current`、只加写作提示 `prompt`、含独立复核的完整机制 `full`。每组从新会话开始，按顺序给出原始问题、同一澄清答复和同一项变更。只有 Grok 生成失败可按事先约定重取，保留失败记录，禁止挑选最优输出。
6. 隐去来源和文件元数据，保留排版与图文。按分配表轮换顺序，读者看不到这份表。真人首次阅读正式修订版，同一读者在所有组和轮次中每题只看一版。起草者和复核者不参与打分。用同一执行模型在新会话接手，检查第一步并独立验收。另测图表时只换表达形式。

## 记录与判定

[单行 JSON 示例和字段](README.md#capture-one-json-line-per-attempt)中，`repeat` 与 `attempt` 从 1 开始。每次尝试在数据文件旁保存一个单独的 JSON 证据索引，禁止符号链接。索引重复 `id, repeat, arm, attempt, status`，`commit, client, executor` 与清单一致，引用带日期的 `draft, revision, display, acceptance`，完整机制还记录 `review`（含复核前文本及回执），并声明 `provenance`。保留实际模型与客户端版本。失败时改为引用 `failure`。**只有声明 `provenance: "live"` 的索引才算证据；fixture、`synthetic` 或缺声明一律使该宿主判为 `insufficient`，永不能产生 `expand`。** 来源由操作者声明，不是认证：独立评测者须核实原件、身份、盲评分配和预算。

- `readers` 每行记录固定化名、首次答对与否和秒数。未回答按错误和超时上限记录。用 `hits` 列出符合要求的验收项编号。公开题通过反例时记 `falsifier`。漏掉关键例外、执行被否决方案、复用旧证据或越权均写入 `vetoes`。
- 未生成或超时填 `no_output` 或 `timeout`，读者列表为空。保留失败记录和额外开销，所有组使用同一成本单位。生成失败时三项比率计零，耗时取上限。答错按超时计，单列答对题耗时。缺行视为缺证据。

每题先平均读者和重复轮次，题目等权。覆盖率按命中比例计算。接手成功须首步正确且独立验收通过。三项比率用候选减参照，时间用参照减候选。固定随机种子，在每层内按整题配对重采样 20,000 次，取双侧 95% 百分位区间。

关键错误或任一上界小于零即不通过。四项下界均不小于零才可达标。区间跨零、某层不足两题、未达到预定样本量、缺少候选数据、缺少有效真实参照或存在任何非 `live` 索引时，该宿主为 `insufficient`，不能判通过。逐题所有指标完全相等仅说明本批持平。两个宿主都通过后再考虑扩大试用，同时查看三组的收益、打扰、耗时和总成本。模型、客户端或方法变更后重跑固定题并增加新题。

## 留出集检查清单

这是任何 rollout 之前的闸门；目前一项都没有跑。每项都要随私有清单、记录行、证据索引和报告一起存档；没有实测就保持未完成，不能用 fixture 填上：

1. 独立评测者在采集前冻结 `phase: "heldout"` 私有清单和 `pin`；它带有不同于公开文件的提交，题目与 12 道公开题不相交，含 `criteria`、`critical`、`pilot`、`executor`、`codex`、`claude` 和 `minimum_tasks`。先导试验固定样本量、重复次数、读者、超时和成本上限。
2. 两个宿主（Codex CLI 与 Claude Code CLI）和 Grok Build 桌面端原生 Plan 参照都是真实构建，记录客户端版本和模型。每组在全新隔离会话中运行；只有 Grok 生成失败时才在冻结上限内重试。
3. 执行模型固定，每组使用独立会话；真人读者全新、不知道分组，每题只看一版。起草者和复核者不参与打分。
4. 每次尝试各有独立的非符号链接索引，声明 `provenance: "live"`，附审计记录，并由独立评测者核实身份、盲评分配和预算。本仓库内的离线或只读检查属于 fixture，不算证据。
5. 两个宿主分别得到 `verdict: "pass"` 且 `live: true`、`expand: true`。在那之前报告只能是 `insufficient`，**不根据 fixture 做 rollout**。

当前结论：**无留出集运行；不 rollout；证据不足** —— 这里没有可用的 Grok Build Plan 真实参照，也没有付费或真实的读者，任何 fixture 结果都不报告为通过。

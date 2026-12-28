# MoonBit 与 Rust：双栈范围与验证口径

[English](moonbit-dual-stack.md)

**不要用 MoonBit 重写 harness，虽然它会快一些。** 这是实做之后的结论（[第 9 节](#9-实做之后moonbit-能给什么不能给什么)）：2026-12-26 用 MoonBit 做出了一条命令，结果和 Rust 版完全相同，耗时不到一半；钩子能省的那 2 毫秒，后来在 Rust 里也省到了。代价是 17.3 万行重写，还要为用户写的规则自带一个正则引擎。第 1 至 8 节是 2026-12-22 通过的方案原文。

## 1. 基线

除非某行另有来源，均为 2026-12-22 在 `origin/main` 的 `571a0a4`（干净工作树）上测得。本机没有安装 MoonBit（`which moon`、`moonc`、`moonrun` 均失败），因此下文没有任何 MoonBit 数字是在本机测的。

| 项 | 数值 | 来源 |
|---|---|---|
| Rust 源码 | `rust/src/` 下 76 个 `.rs` 文件，99,733 行：62,204 行生产代码、37,529 行测试（按每个文件的 `mod tests` 边界切分；三个仅测试文件 `testutil.rs`、`evolve/queue/tests.rs`、`economics/ledger/tests.rs` 计入测试） | 对 `rust/src/**/*.rs` 行计数 |
| Rust 测试代码 | `rust/tests/`：16 个文件，6,594 行（仅 `support/mod.rs` 就 1,514 行）；`rust/crates/harness-bridge`：5 个文件，791 行 | 行计数 |
| 测试函数 | 18 个编译出的测试 target 共定义 1,212 个——17 个有测试（lib 1,118、bridge 8，以及 `rust/tests/` 下各集成测试文件共 86 个，最大的是 docs 20、rsi_compare 19、golden 17），`src/main.rs` 为 0；实际运行 1,211 个，1 个 ignored（`cli::tests::command_line::write_the_file`） | 对 `cargo test --workspace --all-targets --no-run` 产出的每个二进制跑 `--list` |
| 门禁 | `make verify` = `cd rust && cargo test --workspace --all-targets --no-fail-fast` | `Makefile` |
| 门禁时长 | 安静机器上的受控测量：串行 9.68–10.30 分钟（均值 9.97、中位 9.92，3 次重复 × 2 条 lane）；并发 10.66–11.63 分钟。各阶段：lib 单测 375–408 s、golden 202–248 s、docs 1.6–4.6 s；冷编译 17.0–35.3 s，暖编译 0.03–0.12 s。在共享高负载机器上两次实测 1,407–1,448 s（23–24 分钟） | `experiments/rsi-006/results/full-gate-metrics.json`；高负载机器运行见 `experiments/sell-03/evidence-log.md` |
| CLI 表面 | `rust/command-line.txt`：171 行——1 行根、54 个顶层命令、116 条子命令路径（含 `task-recall bridge`） | 由 `rust/src/cli.rs` 的语法 `command_line_text()` 生成 |
| Golden 语料 | `rust/tests/golden/cases/*.json`：10 个文件、518 个用例——auth-check 276、tasks-v1 62、hooks-v1 40、auth 35、memory 23、setup 21、evidence-v1 17、report 17、leases 16、init-v1 11；`expected/*.json` 一一对应全部 518 个；目录 680 KB | cases 与 expected 文件 |
| 模块规模（总行 / 生产行） | `auth.rs` 7,244 / 4,032；`tasks.rs` 6,246 / 3,362；`integrations.rs` 5,423 / 3,361；`hooks.rs` 5,258 / 2,506；`commands/work.rs` 4,605 / 2,170；`commands/gates.rs` 4,561 / 2,822；`cli.rs` 3,399 / 2,894。纯逻辑候选：`shell.rs` 2,007 / 1,445；`evidence.rs` 1,713 / 1,083；`report.rs` 1,024 / 544；`claims.rs` 861 / 577；`levels.rs` 501 / 394；`rules.rs` 225 / 178 | `wc -l` 与 `mod tests` 切分 |
| 直接依赖 | `rust/Cargo.toml`：`serde`、`serde_json`（preserve_order）、`toml` 0.9、`toml_edit` 0.25、`regex` 1、`fancy-regex` 0.14、`chrono` 0.4（clock、std）、`libc` 0.2、`sha1`、`sha2`、`unicode-width` 0.2、`clap` 4（derive），以及路径 crate `harness-bridge`；`Cargo.lock` 解析出 92 个包 | `rust/Cargo.toml`、`rust/Cargo.lock` |
| Release 二进制 | 6,571,248 字节（6.3 MB），本机 `cargo build --release --locked`（rustc 1.96.0）；debug 二进制 27,851,008 字节。`rust/PORTING.md` 写的 1.5 MB 是更早构建的历史数字 | 对 `target/release/harness` 与 `target/debug/harness` 执行 `stat` |
| 启动延迟 | 共享负载下（load average 12–21）：进程派发基线 `/usr/bin/true` 最小 3.6–6.0 ms；`harness version` 最小 7.5 ms；`harness report` 最小 6.3 ms；`harness report lint -` 最小 6.6 ms；`harness --help` 最小 7.0 ms。较低负载时中位数 12–15 ms，其他会话跑 `cargo test` 时中位数 60–180 ms，所以只有最小值可用作基线；对比前须在安静机器（load 低于 2）上重测 | Python subprocess 循环，每条命令 n = 30–60，临时 `HARNESS_HOME` 与 `HOME` |
| 峰值 RSS | `/usr/bin/time -l` 的 maximum resident set size：`version` 6.57 MB、`--help` 4.29 MB、`report lint -` 6.64 MB、`whoami` 22.8 MB | macOS `time -l`，临时 home |
| 机器 | Apple M4 Pro，14 核，48 GiB 内存，macOS 27.4，rustc 1.96.0，cargo 1.96.0 | `sysctl`、`sw_vers`、`rustc --version` |

## 2. 两栈必须一致的可观察行为

Golden 语料是行为契约。第二个栈不允许"差不多就行"：对它声称实现的每条命令，在语料的归一化器（`rust/tests/support/mod.rs` 的 `normalize`）替换掉临时路径、生成的 id、测得的时长和版本串之后，以下每一项都必须完全一致。

- **stdout 与 stderr** 逐字节一致，包括行尾、末尾换行、基于 Unicode 宽度的预算和错误措辞。一条消息不同即失败。
- **退出码**：0 成功；1 需用户处理错误；2 stop-gate / 验证拒绝（也是 clap 的用法错误码）；3 授权需要人批准；4 只有人能做；64 是旧用法码（语料对记录的 argparse 用法错误也接受 clap 的 2）。
- **JSON 与 JSONL 记录**：pretty JSON 两空格缩进、键保持插入顺序、末尾换行（`util::json_text` 依赖 `serde_json` 的 `preserve_order`）；JSON Lines 每行一个紧凑对象；任务、证据、授权、租约记录保留全部字段及其顺序。
- **日志行与 `after` 快照**：golden 用例会快照临时 home 与仓库里的文件（`after`），所以持久化的字节与打印的字节同等重要。
- **Hook 线格式行为**：hook 事件以 JSON 走 stdin，stdout/stderr/退出码由 `hooks-v1`（40 例）与 `auth-check`（276 例）检查。

今天有两处 Rust 二进制打印的是其 crate 自己的文本，也已录进语料：`tasks-v1/cancel-asks-word` 里的 clap 用法错误，以及 `setup/doctor-broken-policy` 里的 `toml` crate 解析错误（"TOML parse error at line 1, column 6 ..."）。如果这些命令要用 MoonBit 重实现，就必须复刻这些字符串，否则语料需要一条显式的 `decided` 规则——这也是第一个切片里这些路径留在 Rust 的原因。

## 3. 范围：哪些可迁，哪些留在 Rust

切分依据是依赖，不是规模。只有判断逻辑是纯的或接近纯的模块才是候选：文本进，判定或格式串出，不碰 `flock`、不碰 `Command::new`、不碰 `libc`、不碰 git。

| 模块 | 规模（生产行） | 生产代码依赖 | 结论 |
|---|---|---|---|
| `report.rs`（`width`、`strip_fences`、`lead_of`、`lint`、`audience`、`skeleton`） | 1,024（544） | 5 条 `regex::Regex` 正则，加上 1 条 `fancy_regex` 围栏模式（用到反向引用、前瞻与 `(?s)`）；用 `unicode-width` 算 CJK 预算；未显式传 cfg/budget 时调 `config::load_engineer()`；自身无文件系统 | **第一个切片。** 显式传配置与默认值的 `lint` 是纯的；配置加载留给调用方 |
| `claims.rs`（`claims`、`leftovers`） | 861（577） | 7 处正则构造——15 条 claim 模式（中英，含 `(?i)`、`\b`、Unicode 分支）与 4 条带命名组的 leftover 模式；`util::truncate`；`problems` 那一半通过 `std::fs` 与 git 读证据元数据和仓库 | **候选**：只迁 `claims()`；`problems()` 留 Rust |
| `shell.rs`（`parse`、`expand`、`quote`） | 2,007（1,445） | 3 条正则；纯命令行读取器，仅 `resolve()` 调 `std::fs::symlink_metadata` 与 `read_link`，`expand` 读少数环境变量 | **候选**：`parse`/`expand`/`quote`；`resolve` 需文件系统垫片或留 Rust |
| `levels.rs` | 501（394） | 无正则、无文件系统；serde 枚举与校验（`SkillKind`、`DomainScope`、`Layer`、`Ladder`、晋升闸门） | **候选**；纯数据逻辑 |
| `rules.rs` | 225（178） | 只有授权规则的 serde 形态，含 `serde(flatten)` 余项捕获与 one-or-many 反序列化；自身无逻辑 | **受阻**：等 MoonBit TOML 解析器与类型解码能复刻这些形态；单独迁价值低 |
| `brief.rs` | 1,439（881） | `acceptance_line`/`dod_line`/`identity_text` 是字符串整形，但 `session_brief` 读 auth、clock、config、handoff、inbox、leases、tasks | **暂不迁**；只有行格式化函数是纯的，且很小 |
| `evidence.rs` | 1,713（1,083） | 31 处文件系统调用、2 处 `Command::new`、28 处 `libc`（`pipe`、`poll`、`killpg`）、1 处 `util::locked`；只有 `receipt` 是纯格式化 | **留 Rust**；进程监管与锁正是难点 |
| `record.rs`、`bundle.rs`、`memory.rs` | 1,542 / 1,686 / 1,452 | 文件系统、SHA-256/base64 封套、TOML 编辑与 `util::locked` | **留 Rust** |
| `auth.rs` | 7,244（4,032） | TOML 策略、4 处 `fancy_regex` 构造（28 处引用）、`rust/data/policy.default.toml` 里的环视与 `{options}` 规则模式、经 `update_json` 的锁、`libc::getppid` 祖先检测 | **留 Rust**；与规则引擎绑定最深的模块 |
| `tasks.rs`、`hooks.rs`、`integrations.rs`、`commands/*`、`cli.rs` | 6,246 / 5,258 / 5,423 / 14,123 / 3,399 | 文件系统写入、`flock`（`util::locked`）、子进程（生产代码中 14 个模块共 29 处 `Command::new`）、git、信号、agent 设置、clap 语法与帮助文本 | **留 Rust**；这些就是门禁、hook 与唯一的 CLI 入口 |

由此第一切片边界很清晰：MoonBit 拿文本进/文本出的判断；Rust 保留文件、锁、进程、git、语法与交付的二进制。

## 4. 双栈边界选项

### (a) 同一二进制，MoonBit 静态库经 FFI 链接

MoonBit 公开 FFI 文档（2026-12-22 抓取）说明：声明 `pkgtype(kind: "foreign_library")` 并用 `#export_name("...")` 导出函数的包，在 native 后端会构建成静态归档（`.a`，Windows 为 `.lib`），不是共享库；宿主调用导出函数前必须先调 `moonbit_init()`。MoonBit 也能通过 `extern "C" fn ... = "symbol"` 调 C、用 `native-stub` 挂 C stub 文件、用 `cc-link-flags` 链接 C 库。导出函数不能是泛型函数、带可选参数的函数、方法或无函数体的声明；文档还提醒 ABI 兼容性是目标但不保证。这是**从文档核实、未在本机运行**（无工具链）。

- **优点**：仍然只有一个 `harness` 二进制；`install.sh`、发布归档、`make verify` 与文档命令行测试保持单一入口；无需再匹配第二个 CLI 解析器。
- **缺点**：`cargo build` 必须按 target 构建或拉取 MoonBit 归档，于是门禁与四 target 发布矩阵（`.github/workflows/release.yml` 的 `macos-latest` arm64/x86_64、`ubuntu-latest` x86_64/aarch64 musl）多出一套工具链；引用计数规则与 C-ABI 字符串转换要跨边界；debug 与 release 的 native 后端可能不同（文档说 v0.10.4 中 macOS Apple Silicon 的 debug 默认用新 native 后端，而 release 用 C 后端）；MoonBit 运行时会链进一个当前 hook 路径启动只需个位数毫秒的二进制；`CONTRIBUTING.md` 第 1 条（"一个二进制，少量依赖"）也需要为新增的构建期依赖做明确决定。预构建并入库归档可免去贡献者装工具链，但会引入平台相关的纯二进制供应链项。

### (b) 两个二进制，只共享数据格式与 golden 语料

两栈各自构建 `harness` 二进制；对拍运行器在两者上回放同一批用例。

- **优点**：隔离干净；无 FFI/ABI 风险；性能与开发效率对比直接；任一方可放弃而不拆 FFI 层。
- **缺点**：每条共享命令都必须在 clap 的帮助/用法文本和 `toml`/正则错误措辞上逐字一致，却不能共享产出这些文本的代码；两套发布、两条安装路径、两倍缺陷面；而且在两边都拥有同一批命令时，"`install.sh` 安装哪个二进制、哪个才是产品"没有好答案。把 171 行的 CLI 表面完整实现第二遍，是数月工作量，收益与维护成本不成比例。

### (c) 用独立的 MoonBit 工具实现命令子集

一个独立二进制（暂名 `harness-moon`，放在 `experiments/`，不进 `make verify`）只实现一条命令或一个模块的逻辑；Rust 仍是唯一交付的 `harness`。

- **优点**：对产品与门禁零风险；语料对拍仍然精确；这是拿到 issue 所需性能与开发效率真实数字的最便宜方式；结论是基于证据的 go/no-go，而不是赌。
- **缺点**：这还不是产品的"双栈"，只是决定双栈是否值得建的实验；结论为正时，要交付仍需在 (a) 与 (b) 之间选型。

### 选型

从 **(c)** 开始，只做一条命令的纯逻辑。如果切片证明逐字节一致、速度/体积不差并出现可信的维护负责人，就把它升进 **(a)**——作为静态库链在原 Rust 命令后面，让 CLI 语法、帮助文本与 `command-line.txt` 仍保持单一来源。交付命令不要选 **(b)**：复制 clap 与 TOML/错误表面，是维护成本超过收益的地方。

## 5. 验证口径

### 可观察契约

只有对相同输入、在相同临时世界里，MoonBit 实现产出的归一化 stdout、stderr、退出码、持久化文件快照（`after`）与 JSON 记录都与 Rust 二进制相同，才算通过。"归一化"就是 `rust/tests/support/mod.rs` 的 `normalize` 原本做的：临时根与仓库路径、机器推导的工程师 id、请求/证据/租约/教训 id、place 与 scope 指纹、测得秒数、记录提交哈希、剩余空间 GB，以及 `harness <VER>` 串——其他一律不遮。任何新遮罩必须在语料 README 里论证，而不是为了消除 diff 而加。

### 共享语料与对拍运行器

语料留在原地：`rust/tests/golden/cases/*.json` 与 `expected/*.json` 不变，回放实现只有一份。

```text
golden 用例 ─► Rust 二进制    ─┐
            ─► MoonBit 二进制 ─┴─► 相同 World 席位 ─► normalize ─► diff stdout/stderr/exit/after
```

- 运行器构建与 `Template::build` 相同的席位（临时 git 仓库、裸 origin、工程师 `ada-test`、固定 `HARNESS_NOW`、`PATH=/usr/bin:/bin`、`TZ=UTC`），在各自独立的席位里对两个二进制依次跑每一步，比较归一化结果与 `after` 快照。
- 切片的语料范围是 6 个 `report/lint-*` 用例（stdin、文件、`--for` 预算、埋没结论、过短结论），再加至少 200 条合成 lint 输入：CJK 与 emoji 宽度、组合字符、制表符与换行、反引号与波浪线围栏（闭合与未闭合）、`**粗体**` 与 `__粗体__`、标题、分隔线、表格、列表开头、中英含糊措辞、冒号结尾的开头、空输入，以及低于/超出预算的报告。
- 运行器还覆盖同一命令的拒绝路径：未知受众、未知 action、缺失文件——逐项比较 stdout、stderr 与退出码。
- 任何 diff 都使切片失败。没有"差不多"，也不为 MoonBit 侧做逐用例接受；只有 Rust 二进制能通过 `HARNESS_GOLDEN_ACCEPT` 更新录制。

### 语法单一来源

`rust/command-line.txt` 由 `rust/src/cli.rs`（`command_line_text()`）生成，并由 `cli::tests::command_line` 校验；`rust/tests/docs.rs` 把交付文档里每处 `harness …` 提到都对到它。MoonBit 切片不得另造第二份语法文件：

- 切片处于 (c) 时，其二进制叫 `harness-moon`，绝不在交付文档中以 `harness …` 命名；文档里的命令行仍属 Rust。
- 模块升入 (a) 时，它就在现有 Rust 命令内部，语法、帮助文本与 `command-line.txt` 仍在一处生成，文档测试无需改动。
- 如果将来重提 (b)，必须有一条一致性测试，对两个二进制逐行跑 `command-line.txt` 并比较 `--help` 输出；该文件仍只能由一侧生成。

## 6. 对比指标

### 性能

所有测量都在安静机器（load average 低于 2）上运行，使用临时 `HARNESS_HOME` 与 `HOME`、`TZ=UTC`、`LANG=en_US.UTF-8`，并记录机器、OS、编译器与 MoonBit 版本。

| 指标 | 固定命令集 | 方法 |
|---|---|---|
| 启动延迟 | `version` 与 `--help` | 每项用 `hyperfine --warmup 10 --runs 100`，或 Python `time.perf_counter()` 子进程循环各跑 100 次；报最小值与中位数；减去同一循环测得的 `/usr/bin/true` 派发基线 |
| 单命令耗时 | `version`、`--help`、`report`、`report lint - --for lead < draft.md`、`auth check -- git push --force origin main`、`whoami`、`board` | 同一循环，每条命令 n ≥ 50，分别取中位数；同机 Rust 二进制是对照 |
| 门禁时长 | `make verify` | 在固定提交上 `time make verify`，串行、分冷/暖缓存；与记录基线比较时可用 `experiments/rsi-006/verify_matrix.py summarize`；若为 (a)，另单列 MoonBit 构建步骤耗时 |
| 二进制体积 | Release 构建 | 对 `target/release/harness` 与 MoonBit native release 二进制执行 `stat -f %z`（macOS）或 `stat -c %s`（Linux）；(a) 下另记链接后的二进制与 MoonBit `.a` 归档 |
| 峰值 RSS | `version`、`report lint -`、`whoami` | `/usr/bin/time -l`（macOS）或 `/usr/bin/time -v`（Linux）的 maximum resident set size，各跑三次取最小值 |

### 开发效率

取一个固定的小改动，且触及候选模块，例如："给 `report::lint` 加 `max_paragraphs` 上限、一条新消息及其测试"。先用 Rust 实现，再用 MoonBit 实现，各记：

- **改动规模**：`git diff --stat` 的增删行与被改文件数；语料 `expected/` 变化的行数。
- **时间**：从读需求到全部测试变绿的墙钟时间（若由 agent 完成，另记 token/证据）；干净构建与增量测试循环时间（`cargo test --lib report` 对比切片包的 `moon test`）分开记，避免与思考时间混在一起。
- **测试编写成本**：写了多少测试、新增测试行数，包括多少来自共享语料、多少是手写单测。
- **摩擦**：工具链或标准库绕路的次数（缺 TOML、缺正则环视、缺 Unicode 宽度表、FFI 垫片），计次数并附简短清单。

## 7. 风险与依赖

- **本机未安装 MoonBit 工具链。** 安装需从 `cli.moonbitlang.com` 下载（官方 Unix 脚本支持 Darwin arm64、Linux x86_64、Linux aarch64；可传版本号参数，也发布分版本归档与 `.sha256` 文件）。该脚本会写入 `$MOON_HOME`（默认 `~/.moon`），并可能向 shell 配置追加 PATH 行；因此切片应从固定版本的归档加校验和安装到临时 `MOON_HOME`，不要对着真实 home 跑脚本。工具链尚在 1.0 之前：文档说明 `moon.mod.json`/`moon.pkg.json` 已不再被接受，且 MoonBit 1.0 之前不支持发布 1.0.0 及以上版本。固定工具链版本、core 版本与校验和，并记在实验 README。
- **标准库缺口（2026-12-22 查公开文档与 `moonbitlang/core`、`moonbitlang/x` 仓库）**：
  - JSON：`core/json` 提供 `Json`、`parse`、`stringify(indent~)` 与 `Object(Map[String, Json])`，且 `core/builtin` 的 `Map` 是保持插入顺序的链式哈希表——对应 `serde_json` 的 `preserve_order`。但 pretty 输出的精确字节、字符串转义与数字格式化（`Json::Number(Double, repr~)` 对比 `serde_json` 的整数）**未验证**，必须对拍。
  - 正则：`core` 无正则；生态里有 `moonbitlang/regexp` 0.3.7（基于 VM，支持反向引用与 Unicode 通用类别），但其 README 未说明内联标志 `(?i)`/`(?s)`/`(?m)` 与前瞻/后顾。仅 `report` 的围栏模式就用了 `(?s)`、`\1` 与前瞻，而 `auth` 的策略规则大量依赖环视——这是一致性风险，或需 FFI 的缺口。
  - TOML：`core` 无；社区解析器有 `moonbit-community/toml` 0.5.2、`bobzhang/toml` 0.4.3、`Kaida-Amethyst/toml` 0.1.1、`finos/morphir-toml-edit` 0.1.0（保格式编辑），但没有标准库级实现；它们的错误文本不会与 `toml` crate 已录的字符串一致（`setup/doctor-broken-policy` 的 `TOML parse error at line 1, column 6 ...`）。
  - 锁与文件：`x/fs` 暴露创建/读/写/追加/sync/kind/stat/读目录/删除与权限，但没有 rename；`core/async/fs` 另有 `rename(..., replace?)`、`symlink` 与 `write_text`。两者都没有文档化的 `flock`，所以 `util::locked`（对排他建议锁做 15 秒超时）需要 C FFI；原子替换（`util::atomic_write`）可用 `rename` 加 `sync` 拼出。
  - 进程、信号、终端：`core/async/process`（实验性，需 `allow-experimental-packages`）有带超时取消处理器的 `run`/`spawn`/`wait_pid`；`killpg`、`getppid`、`poll` 与 stdin 的 `is_terminal` 在抓到的接口里都没有，需要 C FFI。
  - Unicode 宽度：`core/string` 与 `x/unicode` 里没找到东亚/显示宽度 API；`report::width` 与 `util::display_width` 依赖 `unicode-width` crate 的表，所以切片需要移植宽度表或 FFI，并在 CJK/emoji/组合字符输入上对拍。
  - 哈希与时间：`core/crypto` 有 `sha1` 与 `sha256`（已覆盖）；`x/time` 有带时区的日期时间与时长，但要匹配 `chrono` 的解析与本地格式化是待对拍项，不是现成结论。CLI 解析：`core/argparse` 存在，但 clap 的精确帮助与错误文本它复刻不了。
- **平台支持**：CI 在 Ubuntu x86_64 上验证；macOS job 仅在仓库公开时运行（`.github/workflows/ci.yml`），而发布目标是 macOS arm64/x86_64 与 Linux x86_64/aarch64 musl。MoonBit native 后端的默认值随 OS/架构与 debug/release 不同（新 native 后端对比 C 后端），所以切片必须在 macOS arm64 与 Linux x86_64 上都构建并对拍后才能声称支持。
- **双栈维护成本**：共享模块的每次行为变更都要在两栈各改一遍、各测一遍；每次 golden 变化都要对两栈审阅；贡献者的环境准备会从"Rust 1.85+、git 与 ps"变成两套工具链；hook 延迟是硬约束，hook 路径应留在 Rust。
- **归属**：目前没有第二栈维护者。MoonBit 代码、工具链固定与 CI 步骤有具名负责人，是切片之外任何推进的前提；否则切片只是一次性测量。

## 8. 建议：最小垂直切片

**切片：把 `report lint` 重实现为独立的 MoonBit native 二进制，放在 `make verify` 之外。**

- **命令与模块**：`experiments/moonbit-slice/` 里的独立二进制 `harness-moon`，接受 `lint [FILE|-] [--for AUDIENCE]`，实现 `rust/src/report.rs` 的 `report::width`、`strip_fences`、`lead_of`、`lint`（默认 `ReportConfig` 与显式 `--for` 预算）与受众查找。它读 stdin 或文件，打印与 `harness report lint` 相同的消息并以 0、2 或 1 退出。
- **验证**：对拍运行器在相同席位里对两个二进制回放 6 个 `report/lint-*` golden 用例加至少 200 条合成输入，比较归一化 stdout、stderr 与退出码；要求零 diff。
- **指标**：第 6 节的启动、单命令耗时、二进制体积与峰值 RSS 测量，对象是 `harness report lint - --for lead`；外加一个后续改动（一条新 lint 规则）在两栈各实现一遍的开发效率记录。
- **工期**：1 个 worker 会话（估计 2–4 小时），前提是工具链能从固定归档装进临时 `MOON_HOME`：约 500–700 行 MoonBit（含单测）、一层薄 CLI 包装、对拍脚本与测量脚本。不改产品代码、不改 `Cargo.toml`、不改 `Makefile`、不改文档中的命令面。
- **放弃条件**（任一即停止双栈路线）：
  1. 两个 worker 会话内达不到 6 个 golden 用例与合成语料的逐字节一致。
  2. 在安静机器上，MoonBit 二进制的启动或 `report lint` 中位耗时劣于 Rust，或 release 体积超过 Rust 的两倍。
  3. 实现的大部分逻辑需要 C FFI 垫片（例如把正则或 Unicode 宽度用 Rust 重实现后经 FFI 调回），说明 MoonBit 并未真正承载该模块。
  4. 工具链或构建无法可复现地固定，且不能在 Linux x86_64 与 macOS arm64 上构建。
  5. 同一后续改动的时间或行数超过 Rust 的两倍，且没有速度、体积或迭代时间的补偿收益。

### 值不值得

只有以下全部成立，双栈才值得：切片在不放宽 golden 的前提下达到逐字节一致；在固定命令集上 MoonBit 侧在启动、耗时、体积或峰值 RSS 上持平或更好；出现可复现的开发效率收益（同功能行数更少、测试循环更快或改动成本更低）；工具链可固定并在两个 CI 平台构建；且有具名维护者接手 MoonBit 代码与 CI 步骤。若一致性要靠绕开缺失正则/TOML/Unicode 能力的 FFI 垫片来买、门禁膨胀却没有可测的产品收益、同一批命令要在没有负责人时维护两遍，或唯一理由是"接触一门语言"而没有产品收益，那它就**不值得**。按今天的证据，诚实的回答是：先测切片，并把否定结果当作 issue #81 的有效结论。

## 9. 实做之后：MoonBit 能给什么，不能给什么

2026-12-26 把切片做出来了：用 MoonBit 写的 `harness report lint`，和 Rust 代码对拍 12,695 次，stdout、stderr 和退出码全部相同（其中 2,685 次对的是完整产品，其余对的是产品里单独的 `report.rs`）。代码、脚本和原始数字在 [`experiments/81-moonbit-slice`](../experiments/81-moonbit-slice/README.md)。为了比语言而不是比程序，Rust 一侧也只留这一条命令，用的是产品自己的 `report.rs`。

**从零用 MoonBit 做一个完全一样的 harness，会比 Rust 版有优势吗？速度上有，但在要紧的地方不大。** 做出来的这一条命令，耗时不到一半；每次工具调用都要跑的钩子，估计 10 毫秒里能省约 2 毫秒，后来 Rust 也省到了。做出来和维护起来都不会更便宜，用户自己写的规则需要另写一个正则引擎来支持。harness 已经有 Rust 版，为此重写不值得。

**MoonBit 领先的地方：**

| | MoonBit | Rust |
|---|---|---|
| `report lint` 检查 928 字符的草稿，整个进程 | 2.8 毫秒 | 6.7 毫秒 |
| 同一进程里再查一遍 | 0.04 毫秒 | 0.11 毫秒 |
| 65.6 万字符的文档 | 29 毫秒 | 86 毫秒 |
| 构造默认策略里的 23 条正则并试一条命令 | 0.02 毫秒，改写成 ASCII 字符类，随程序编译好 | 改写成 ASCII 字符类 4.4 毫秒，按原样 9 毫秒 |
| 检查草稿的峰值内存 | 3.4 MB | 5.1 MB |
| 二进制，去掉符号 | 1.1 MB | 2.3 MB |

第一行和第四行来自同一个特性：源码里的正则，MoonBit 在编译时就变成代码，Rust 每次启动都要现造。重复检查和大文档上的领先是别的原因，没有拆开分析。

**钩子能省的约 2 毫秒。** 对 `ls -la` 跑一次 `pre-tool` 钩子要编译策略里的 5 条正则，Rust 花 1.8–2.6 毫秒，而整个钩子约 10 毫秒；其余主要是启动和等 `git`。这 5 条都用了前瞻或标志，要先人手改写，MoonBit 才能接受。这是估算：没有用 MoonBit 做过钩子。

**这 2 毫秒，Rust 从 2026-12-28 起也省到了**，办法是根本不造：一条正则必需的词，命令里没有，就直接排除。新旧两版同场测，钩子从 7.4 毫秒降到 5.1 毫秒（[记录](../experiments/81-moonbit-ceiling/skipped.txt)）。可能匹配的正则仍要现造，那里 MoonBit 依然领先。

**没有领先的地方：**

- **用户自己写的规则。** 它们在运行时才读入，没法提前编译。默认策略的 39 条命令正则，MoonBit 核心库的引擎按原样一条都不接受：`\s`、`\w` 要改写成 POSIX 字符类，也没有前瞻。完全一样的 harness 得为这套语法自带引擎。改写后它能接受的 23 条，两边引擎耗时相同，约 4 毫秒。
- **另外 16 条内置正则**用了前瞻或标志，要靠人手改写，而它们正是决定哪些操作要人批准的代码。
- **Unicode。** `\w`、`\s`、`\b` 和 `(?i)` 只认 ASCII，核心库也没有显示宽度。切片为此带了 397 行生成的表。
- **向 `git` 问仓库根目录**，几乎每条命令都要做：3.5 毫秒，Rust 是 3.2 毫秒。
- **切片的改动循环。** 改动后类型检查 0.8 秒，Rust 是 0.1 秒；debug 构建 1.6–2.1 秒，Rust 是 0.2 秒；release 构建 12–15 秒，Rust 是 5–6 秒。
- **大输入更占内存**：65.6 万字符时 11 MB，Rust 是 6 MB。
- **工具链**还是候选版，也没有 Intel Mac 的发布包，而 harness 要发布到 Intel Mac。

**规模大了以后改动循环谁快，还没有定论。** MoonBit 核心库 39.7 万行，类型检查 2.5 秒，改动后 0.2–0.8 秒；harness 的 17.3 万行改动后要 15 秒，设 `CARGO_INCREMENTAL=1` 后 3 秒。但核心库是许多小包，harness 是一整个 crate，这里比的既是编译器也是代码布局。在核心库的一个末端包里改一处，重建全部测试要 34 秒，从零构建是 39 秒。

**第 7 节现在说错了的地方。** 核心库已有正则、文件锁、子进程、命令行参数解析和 SHA 哈希，MoonBit 版需要的 C 代码比当时估的少。TOML 仍然没有。

**工作量。** 切片只相当于 `rust/src` 17.3 万行（含测试）的 0.6%，而四天前那里还是 99,730 行。如果改为两栈并存，工作会被拆开：这几天里改过候选模块的 18 个提交，有 17 个同时改了别的模块。多数提交（217 个里的 199 个）根本没碰候选模块。

**对照第 8 节的成立条件：**

| 条件 | 结果 |
|---|---|
| 逐字节一致 | 这条命令做到了 |
| 速度、体积、内存持平或更好 | 做到了，大输入的内存除外 |
| 可复现的开发效率收益 | 没有证明：切片上更慢，规模大了不清楚。两栈各加一条新规则的对比没有做 |
| 工具链可固定、可构建 | Linux x86_64 上按校验和固定；第 8 节要求的 macOS arm64 没试 |
| 有具名维护者 | 没有 |

**怎么用这个结果。** 只留 Rust 一栈。过程中找到的两处浪费（每次等 `git` 固定睡 5 毫秒、为只用一次的正则生成 DFA）已在 Rust 里修好：`pre-tool` 钩子从约 30 毫秒降到 10 毫秒（[怎么找到的](../experiments/81-moonbit-ceiling/README.md)）。MoonBit 本来能在每次工具调用上省的 2 毫秒，Rust 也省到了。如果要新做一个主要拿固定规则检查文本的工具，用 MoonBit 起步更合适。

**这些数字不能说明什么。** 没有做出完整的 harness，也没有做钩子。MoonBit 代码是照着 Rust 写的第二版，这对它有利；重复检查的领先里，语言占多少、重写占多少，没有拆开。没有试过让 Rust 提前构造正则；后来发现，不造就够了。macOS 和 ARM 都没跑。

**什么时候重新考虑：** 有人愿意负责 MoonBit 这一栈；或者核心库的正则能接受策略所用的语法；或者 harness 的某一部分必须跑在 Rust 二进制到不了的地方。

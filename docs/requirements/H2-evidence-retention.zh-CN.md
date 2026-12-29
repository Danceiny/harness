# H2 · 验证记录和产物至少保留三个月

[English](H2-evidence-retention.md)

| | |
|---|---|
| 状态 | **已建成** |
| 版本 | 0.5 |
| 跟踪 | [#181](https://github.com/Danceiny/harness/issues/181)、[#236](https://github.com/Danceiny/harness/issues/236)、[#235](https://github.com/Danceiny/harness/issues/235)、[#265](https://github.com/Danceiny/harness/issues/265) |
| 核对基准 | `528a38f`，2026-12-28 |

**运行记录会保留，事后被改也能发现，还能脱敏后复制到本机之外。** #248 合并后，每条记录都有链式摘要，没留住的产物会列出原因。
`meta.json` 读不出来、或已封存记录的目录不见了，都算被改过，不算未知。点名和声明的产物有单文件 64 MB、单次运行 256 MB 上限，
超出会记入 `artifacts_not_kept`。项目可以在 `[evidence] artifacts` 里声明产物路径：闸门或检查运行后，这些路径下在本次运行期间
写入的文件不用 `--artifact` 就随记录保留。`[mirror] target` 会把每条写完的记录脱敏后复制出去，发送失败进队列，恢复后的本地
副本按清单核对。运行可以写明测的是什么，任务和项目的检查项都可以要求它。保留下限是 100 天，写得比它小的值（包括 90）会在原处
提高到 100 并说明。

## 需求与范围

每次验证都要留下命令、输出、退出码、提交和产物，至少保留三个月，有争议时能凭记录说清楚。
[基准案例](../case-hotel-benefits.zh-CN.md)第 8 行还提出一点：记录里要写明测的是哪个环境。

不在范围内：谁有权签收验收项（A1）；最终消息是否引用了运行记录（A11）；防范能控制该用户账号的人。

## 设计

### 现在怎么工作

- `harness prove` 和完成标准里的检查，每次运行写一个目录：`meta.json`、`output.log` 和 `artifacts/`。
  `harness prove --artifact` 可以点名产物，`project.toml` 里的 `[evidence] artifacts` 可以声明路径，闸门或检查运行后
  这些路径下在本次运行期间写入的文件随记录保留（#265）。
- 每次运行在 `seals.jsonl` 里加一行：每个文件的 SHA-256，以及对这些摘要和上一行计算的封印。
- 被改过的记录不算通过。`harness evidence show` 会指出是哪个文件并以 2 退出，闸门会重跑，引用它的证明、最终消息和任务包都会被拒绝。
  没有摘要的旧记录显示为未校验，仍然有效。
- 产物不存在、复制失败、与另一个产物重名或超过上限时，记入 `artifacts_not_kept`：单文件或目录树 64 MB，单次运行 256 MB。
  无法硬链接且超过 64 MB 的会话记录，超限原因写进日志。
- 声明的产物：`[evidence] artifacts` 列出相对仓库根的 glob（`**` 跨目录，`*` 不跨目录，前面加 `!` 表示排除）。闸门或检查
  运行结束后，匹配且是在本次运行期间写入的文件（修改时间不早于运行开始）会被复制进记录的 `artifacts/`；运行前就存在的
  文件不算本次运行的产物，也不会列出。声明的文件单个超过 64 MB，或单次运行合计超过 256 MB 的，连同原因记入
  `artifacts_not_kept`。增加路径只会多保留，立即生效；从列表里删掉路径会放宽已接受的契约：会先询问人，在人同意之前
  已接受的路径继续生效。
- `meta.json` 读不出来，或 `seals.jsonl` 里仍有某条记录的摘要而它的目录不见了，都算被改过：`evidence show` 以 2 退出并指出，
  `dod check` 和 `done` 拒绝。
- 在 `engineer.toml` 设了 `[mirror] target` 时，每条写完的记录先脱敏（私钥、常见 API 令牌、中国大陆手机号和身份证号），
  再送到本地目录（`dir:/路径`）或人选的命令。`MIRROR.json` 把发出的文件与 SHA-256 绑定，并记录原始封印和脱敏过的文件名。
  发送失败不影响本地记录，只等待在 `mirror-queue/pending.jsonl`，用 `harness evidence mirror --flush` 重试；
  `harness evidence mirror --verify` 核对恢复后的本地副本。
- 保留下限是 100 天，设得更小（包括 90）会被提高到它。文件里写的值低于下限时，会在原处改写成 100（其余各行保持原样），
  这次提高以 `retention.raised` 记入日志并在 stderr 说明；`harness doctor` 会注明是从多少提高的。只有 `harness gc` 会删除。
- 运行可以写明提交之外测的是什么。`harness prove --on-read hw='cat /sys/…/revision'` 在运行前执行该命令，保留它输出的第一行和命令本身，
  来源记为 `read`。`--on env=staging` 保留人或 Agent 自己声明的值，来源记为 `declared`，没有任何核实。读不出来的值（命令失败、
  没有输出或超过一分钟）会让这次运行不进行。回执末尾是 `on hw=B`，`harness evidence show` 逐个列出值和来源。
  没写这些值的运行没有 `under_test` 字段，旧记录读起来和以前一样。
- `harness dod add "…" --on hw=B` 建一个只能由「关于 `hw=B` 的通过运行」证明的任务检查项。`harness dod attest` 拒绝其他运行，
  并说出那次运行测的是什么；`harness dod check` 会再查一遍。这种检查项不能带 `--check`：harness 自己跑的检查只会复述别人告诉它的值。
- 项目的 `[[dod.item]]` 可以写 `on = { hw = "B" }` 和 `read = { hw = "<命令>" }`。运行 `run` 之前先读取每个值；对象不符就不启动检查，
  检查项不通过，并说出读到了什么。`on` 里的键没有对应的 `read` 时检查项不通过：契约里的值只能读取，不能声明。运行会记下这些值；
  通过的结果按「代码树 + 要求的值」记住，之后换板子不会推翻它，代码树变了会重跑。改动 `on` 或 `read` 和改动其他已接受的检查一样，要问人。

### 目标方案

| 部分 | 方案 |
|---|---|
| 声明产物 | 已实现：在 `project.toml` 里列出路径（`[evidence] artifacts`）。闸门或检查运行后，这些路径下在本次运行期间写入的文件随记录保留 |
| 上限 | 已实现：单文件或目录树 64 MB、单次运行 256 MB。超出的记入 `artifacts_not_kept`，不会悄悄丢掉 |
| 下限 | 已实现：100 天。三个自然月最长 92 天，90 天不够；写得更低的值会被提高 |
| 镜像 | 已实现：默认关闭，由人在 `engineer.toml` 里设置（`[mirror] target`）。每条写完的记录脱敏后交给本地目录或人选的命令，失败的留在磁盘队列里 |
| 被测对象 | 已实现：给运行附加键值（环境、设备、固件、接口版本），验收项可以要求特定的值（#236） |

镜像要先脱敏再发送，脱敏后的日志就对不上链里的摘要。所以副本要同时带上原来的链和实际发送内容的摘要，并写明哪些文件脱敏过。

### 决定与备选

| 决定 | 备选 | 理由 |
|---|---|---|
| 在记录旁边存链式摘要 | 用密钥签名 | 密钥和记录放在一起，同一个用户都能读到 |
| 由项目声明产物路径 | 保留运行写出的所有文件 | 构建输出会占满磁盘，还可能含密钥 |
| 用人自己选的复制命令 | 在二进制里内置存储客户端 | 复制工具已经有了，harness 只管队列和核对 |
| 镜像失败不阻塞 | 镜像成功才放行 | 本地记录就是证据，断网不该让工作停下 |

### 失效情形

- **整条链被重建到末尾。** 能写存储目录的人做得到。只有在别处引用过的封印或镜像能发现。
- **链中有一行损坏。** 它之前的记录都不再算数，因为无法判断哪条被改过。重跑检查即可恢复。
- **磁盘丢失。** 没有镜像时记录会一起丢失；有镜像时恢复的副本可按 `MIRROR.json` 核对，但脱敏后的文件不再对得上原始链。
- **证据 id 被引用到读不到那条记录的地方。** 写进拉取请求、issue，或别的机器会打开的交接里的 id，只值它那条记录能走多远：
  没有设 `[mirror] target` 时，记录只在本机，别处没有；会话结束就被回收的机器上，它很快哪里都没有。读的人拿到的只是一个编号。
  要把运行里的那一行——命令、数目、退出码——抄出来，代替点名 id，或者和 id 一起给。
- **镜像只按形状脱敏，不理解内容。** 私钥、常见 API 令牌和中国大陆手机号、身份证号会被替换；姓名、地址、其他密钥和任意个人数据不会。
- **会话记录没有封印。** 它们链接到 Agent 工具仍在写的文件。

## 实现

### 已有部分

| 部分 | 文件 | 符号 |
|---|---|---|
| 记录、产物、保留期 | [evidence.rs](../../rust/src/evidence.rs) | `Evidence`、`keep_artifact`、`artifacts_not_kept`、`KEEP_COPY_LIMIT`、`expired`、`purge` |
| 拒绝被改过的记录 | [evidence.rs](../../rust/src/evidence.rs) | `load_intact` |
| 链式摘要 | [seal.rs](../../rust/src/seal.rs) | `add`、`forget`、`standing`、`standing_at`、`altered`、`sealed_record` |
| 读不出或不见的记录 | [evidence.rs](../../rust/src/evidence.rs) | `altered_here`、`locate_anywhere` |
| 产物上限 | [evidence.rs](../../rust/src/evidence.rs) | `ARTIFACT_FILE_LIMIT`、`ARTIFACT_RUN_LIMIT` |
| 闸门或检查运行后保留声明的产物 | [evidence.rs](../../rust/src/evidence.rs)、[contract.rs](../../rust/src/contract.rs) | `run_recorded_declared`、`keep_declared`、`declared_matches`、`declared_artifacts` |
| 声明它们，以及删除路径 | [config.rs](../../rust/src/config.rs)、[contract.rs](../../rust/src/contract.rs) | `EvidenceConfig`、`weakenings` |
| 镜像到本机之外 | [mirror.rs](../../rust/src/mirror.rs) | `send`、`redact`、`mirror_record`、`flush`、`verify_root` |
| 镜像命令 | [gates.rs](../../rust/src/commands/gates.rs) | `cmd_evidence_mirror` |
| 保留下限与提高已写的值 | [config.rs](../../rust/src/config.rs) | `EVIDENCE_FLOOR_DAYS`、`migrate_retention` |
| 引用运行记录的证明和断言 | [claims.rs](../../rust/src/claims.rs) | `altered`、`problems` |
| 运行测的是什么 | [evidence.rs](../../rust/src/evidence.rs) | `UnderTest`、`under_test`、`missing_under_test` |
| 要求被测对象的检查项 | [tasks.rs](../../rust/src/tasks.rs)、[claims.rs](../../rust/src/claims.rs) | `dod_add_on`、`wanted_text`、`not_about`、`command_env` |
| 改动它要问人 | [contract.rs](../../rust/src/contract.rs) | `weakenings` |
| 任务包离开前的敏感内容检查 | [sensitive.rs](../../rust/src/sensitive.rs) | `Finding`、`scan_text`、`scan_value` |
| 不带原始日志的任务包记录 | [evidence.rs](../../rust/src/evidence.rs) | `LogOmitted`、`write_in` |
| 无日志记录的状态 | [seal.rs](../../rust/src/seal.rs) | `standing`、`omitted` |

### 剩余工作

1. 声明产物和 100 天下限（[#265](https://github.com/Danceiny/harness/issues/265)）：已实现。完成标准：下面的用例通过；从清单里删掉路径，与其他放松契约的改动一样要先问人。
2. 记录被测对象（#236）：已实现。完成标准：在 A 版硬件上通过，不能关闭 B 版硬件的验收项。

本页目标没有剩余要做的。接下来取决于实际使用：链式摘要下有没有存储存满三个月，以及大产物计算摘要要多久。

## 评测

### 指标

| 指标 | 怎么算 | 目标（建议值） |
|---|---|---|
| 静默丢失 | 既没保留也没列出的产物 ÷ 全部声明或点名的产物 | 0 |
| 改动漏检 | `harness evidence show` 没指出的被改文件 ÷ 测试集里的全部改动（不含重建整条链） | 0 |
| 提前删除 | 未到下限就被 `harness gc` 删掉的记录数 | 0 |
| 可恢复 | 恢复后校验通过的镜像记录 ÷ 全部镜像记录 | 100% |

### 用例

| 用例 | 预期 |
|---|---|
| 通过之后往 `output.log` 追加一行 | 以 2 退出，指出该文件，引用它的证明失效。现已成立 |
| `--artifact nope.txt` | 运行照常记录，产物列为未保留并写明原因。现已成立 |
| 日志和它的摘要一起改掉 | 链的下一行会暴露改动。现已成立 |
| 有摘要之前的旧记录 | 显示为未校验，既不算被改，也不算已校验。现已成立 |
| 读到 `hw=A` 的通过运行，被引用给要求 `hw=B` 的检查项 | 拒绝，并指出 `hw=A` 和读出它的命令。现已成立 |
| `--on-read` 的命令失败 | 不记录任何运行。现已成立 |
| 项目检查项 `on = { hw = "B" }`，板子读出 `A` | 不通过、不运行，并指出 `hw=A`。现已成立 |
| 同一检查项在 `B` 上通过后，板子换成 `A` | 这棵代码树仍算通过；代码树变了会重跑。现已成立 |
| 从不带日志的任务包导入的记录 | 显示为原文未附带，不算已核对；`load_intact` 拒绝它。自 #235 起成立 |
| 闸门把报告写进声明过的目录 | 不用 `--artifact` 也会保留。自 #265 起成立 |
| 该目录里有一份早于本次运行的报告 | 不当作本次运行的产物，也不列出。自 #265 起成立 |
| 声明的文件超过 64 MB，或单次运行的声明文件合计超过 256 MB | 记入 `artifacts_not_kept` 并写明原因。自 #265 起成立 |
| 从 `[evidence] artifacts` 删掉一条路径 | 按放宽契约询问；在人同意之前已接受的路径继续生效。自 #265 起成立 |
| `engineer.toml` 里写 `[retention] evidence_days = 90` | 在原处提高到 100，记入日志并说明；95 天前的运行仍被保留。自 #265 起成立 |
| 镜像目标连不上 | 运行仍然通过，记录留在队列里。现已成立 |
| 含假密钥的记录做镜像 | 副本里密钥已脱敏，`MIRROR.json` 写明脱敏过哪些文件。现已成立 |
| 改掉或删掉镜像副本里的文件 | `evidence mirror --verify` 指出并以 2 退出。现已成立 |
| `meta.json` 读不出来，或已封存记录的目录不见了 | 算被改过：`evidence show` 指出并以 2 退出，`dod check` 和 `done` 拒绝。现已成立 |
| 产物超过 64 MB | 记入 `artifacts_not_kept` 并写明原因。现已成立 |

### 已经跑过什么

2026-12-24 在 Linux 上，基于 `0491cb0`：`seal::tests` 的 7 个测试、`evidence::tests` 的 24 个测试和
`golden_evidence_v1` 通过。用构建好的二进制在临时目录里实测：往日志追加一行后，`harness evidence show` 显示 `ALTERED`
并以 2 退出，`harness dod check --no-run` 判引用它的验收项不通过；恢复文件后又显示为已校验。70 MB 的产物保留了下来，不存在的产物列出了原因。

2026-12-26 在 macOS 上，基于 `6323f9d` 的 `rsi/181-evidence-tamper-mirror` 分支：`mirror::tests` 的 4 个测试、`seal::tests` 的
读不出记录测试和 `evidence::tests` 的上限测试通过。用构建好的二进制在临时 home 中实测：把打印了假 `sk-…` 密钥和手机号的运行镜像到
`dir:`，副本里两处都已脱敏，`MIRROR.json` 写明 `meta.json` 和 `output.log`；`evidence mirror --verify` 通过，往镜像日志追加一行后
它指出 `output.log was changed` 并以 2 退出。镜像到失败的命令以 2 退出，本地记录仍为已校验，记录进入队列；`--flush` 到好目录后
发送成功且 `--verify` 通过。改坏 `meta.json` 后 `evidence show` 显示 `ALTERED` 并以 2 退出，`done` 拒绝被证明的检查项；删掉已封存
记录的目录后 `dod check` 同样指出；没有封印行的旧记录显示 `not verified` 并以 0 退出。

2026-12-24 在 Linux 上，基于 `b7a532c`：`a_run_on_hardware_a_cannot_attest_an_item_that_wants_hardware_b` 和
`what_a_run_is_about_is_refused_when_it_cannot_be_read_or_is_given_twice` 通过。用构建好的二进制在临时 home 中实测：从文件读到
`hw=A` 的运行被要求 `hw=B` 的检查项拒绝；文件改成 `B` 后，新的运行证明了它。这些值来自文件，不是真实硬件。
`a_project_item_on_hardware_b_reads_the_board_first_and_is_not_run_on_a`、`a_project_item_on_something_it_cannot_read_fails_without_running`
和 `what_a_project_check_must_run_on_is_held_like_its_command` 也通过了，那里的板子同样是一个文件。

2026-12-25 在本分支的 macOS 上：#235 的敏感检查 5 个测试及使用它的任务包测试通过；不带日志导出的任务包导入后为原文未附带，`load_intact` 拒绝它。镜像仍未实现。

2026-12-28 在 macOS 上，基于 `528a38f` 的 `rsi/265-evidence-artifacts` 分支：`evidence::tests`（33 个，含
`a_declared_artifact_written_during_a_gate_run_is_kept_without_being_named`、
`a_declared_file_older_than_the_run_is_not_taken_for_its_artifact`、
`a_declared_artifact_over_a_limit_is_listed_with_its_reason`、
`declared_artifacts_over_the_run_limit_are_listed_with_their_reason`、
`a_written_ninety_is_raised_to_one_hundred_and_keeps_a_95_day_old_run`）、`config::tests`（12 个，含
`loading_an_engineer_file_raises_a_written_ninety_in_place_and_journals_it`）、`contract::tests`（39 个，含
`removing_a_declared_artifact_path_is_a_weakening_and_adding_one_is_not`）、`commands::gates::command_tests` 的
gc 下限测试和 `tasks::tests::a_gate_run_keeps_files_written_under_declared_artifact_paths` 通过；`golden_setup` 和
`golden_hooks_v1` 因 `evidence kept 100 days` 和提高提示重新录制。新测试都在临时 home 上运行，没有改动真实的 engineer.toml。

### 说明不了什么

镜像的脱敏只在植入的形状上测过，没有在真实日志上测；大产物做镜像的开销和真实远端目标都还没测过。还没有哪份存储在链式摘要下
存满三个月，大产物计算摘要要多久也没测过。

## 待决问题

- 本地记录没了，镜像里的那份还算证据吗？建议可以查看，但验收项要重跑。

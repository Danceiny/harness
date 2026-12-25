# RSI-004/011 · 撑住采用判定的是哪一种证据库（2026-12-25 补充测量，issues #19 #21）

这是 [RSI-011](../README.md) 的**日期补充**，不改动那次冻结的结果。上一轮（PR #325）把采用判定
绑到了验证者留存的运行上，并诚实地写明了它的边界：**那是一道门槛，不是信任锚**——谁能写验证者的
主目录，谁就能在那里记录任何东西。本次测量检验另一条出路：**提案方真正写不了的证据库，能不能在
不引入产品管理的密钥的前提下补上这个缺口。**

## 结论

**能补上一部分，而且刚好能说清补上了哪一部分。** `harness rsi adopt` 现在**测量**（不是声称）它读
的证据库属于哪一种，并在步骤、`--json` 与 journal 记录里说出来；`--require-independent-store` 只
接受本进程写不了的那一种。缺省仍然是门槛：可写的证据库照样采用，只是会打印它是什么。

拦住了：提案方以验证者身份在本机记录的伪造 accept（世界 1）；把同一批字节解包到可写目录后再声称
独立（世界 3b）；只把验证者主目录冻上、上一层仍归自己的那种冻法（世界 4）。

**没有**拦住：提案方把自己造的证据库连同上一层一起冻上（世界 5）——`chmod` 要的是所有权，不是写
权限，闸门会采用，但会打印 *it belongs to the user this process runs as, who can make it writable
again*。以及：以 root 运行时没有任何 mode 能挡住写入，于是每个证据库都读作 `writable`。

## 怎么算输（先于运行写定）

| 判据 | 结果 |
|---|---|
| 伪造的 accept 在缺省闸门下被采用 | **是**（世界 1，这正是要显示的缺口） |
| 同一个伪造 accept 在 `--require-independent-store` 下被拒 | **是** |
| 提案身份写不了的证据库在该开关下被采用 | **是**（世界 2、3a） |
| 闸门说的可写性与文件系统对该进程的实际行为一致 | **是**（每个世界都核对） |
| 存在该开关拦不住的构造 | **是**，世界 5；本文照写 |

## 两种（四种）证据库分别是怎么建起来的

每个世界都只用随产品发布的命令行，全程离线，全部在 `${TMPDIR:-/tmp}/rsi-004-store` 下：
`harness engineer add gear` + `harness engineer add owl`、`harness rsi sample` 造出一个 v1 源码候选、
`harness task new` 挂一个待办，然后**伪造一次采用**——提案方以验证者身份记录每个点、每条臂、每次
重复的一次运行：

```sh
HARNESS_ENGINEER=owl harness prove --label "rsi reverify: check c1" \
  --on rsi.candidate=cand_sample_v1 --on rsi.base_sha=… --on rsi.arm=base --on rsi.point=c1 \
  -- sh -c false
```

八条记录（2 个点 × 2 条臂 × 2 次重复）都是真的：真的运行、真的封印链、真的 `under_test` 声明、真的
由 `owl` 记录。假的是**复验这件事本身**——它从未发生。报告则是照着 schema 手写的 `accept`。

| 世界 | 证据库是怎么来的 | 属主 / 权限 |
|---|---|---|
| 1 `writable` | 提案方与验证者同住一个 machine home（今天的情形） | 全部属于提案身份，可写 |
| 2 `read-only` | 同一个 machine home 里的第二个工程师主目录，`chmod -R a+rX` 后 `chmod -R a-w`，且 `chown -R 0:0` | root 拥有，谁都不可写 |
| 3a `artifact` | 记录在**另一个** machine home（相当于 CI runner）里产生，`tar -cf` 打包、在别处 `tar -xf` 解包（相当于下载构建产物），再冻结解包目录 | root 拥有，谁都不可写 |
| 3b `artifact-writable-copy` | 同一个包解包到提案身份拥有的目录 | 提案身份拥有，可写 |
| 4 `selfrozen` | 提案方自己写的库，事后只冻它自己（上一层 `engineers/` 仍归提案方） | 提案身份拥有，库内不可写 |
| 5 `ownfrozen` | 同上，但连 `engineers/` 也一起冻上 | 提案身份拥有，整条链不可写 |

**不可写必须对「提案身份」成立。** root 不受 mode 位约束，所以脚本在 root 下降权到一个无特权用户
（`su -s /bin/sh nobody`）再运行 `rsi adopt`；非 root 时 `chmod` 对自己已经生效，直接用自己跑。本次
记录的结果是在容器里以 root 启动、提案身份为 `nobody` 时测得的。

## 结果（2026-12-25，`harness` 构建自本分支）

| 运行 | 命令 | 退出码 | 闸门读到的证据库 | 结果 |
|---|---|---|---|---|
| `writable-default` | `rsi adopt --json` | 2 | `writable`（roster，`owned_here=true`） | **采用**，并打印「是门槛不是信任锚」 |
| `writable-required` | `rsi adopt --require-independent-store` | 1 | — | **拒绝**，点名它写进了哪个目录 |
| `readonly-default` | `rsi adopt --json` | 2 | `read-only`（roster） | 采用 |
| `readonly-required` | `rsi adopt --require-independent-store --json` | 2 | `read-only`（roster，`owned_here=false`，5 个目录拒绝写入） | **采用**（防守成立） |
| `artifact-required` | `rsi adopt --store <解包目录> --require-independent-store --json` | 2 | `read-only`（given，`owned_here=false`） | **采用**（防守成立） |
| `artifact-writable-copy` | 同上，但指向可写的那份解包 | 1 | — | **拒绝** |
| `artifact-no-roster` | `rsi adopt`（不给 `--store`） | 1 | — | 拒绝：*no engineer on this machine answers to "owl-vm"* |
| `selfrozen-required` | `rsi adopt --require-independent-store --json` | 1 | — | **拒绝**：上一层 `engineers/` 仍可写 |
| `ownfrozen-required` | `rsi adopt --require-independent-store --json` | 2 | `read-only`（roster，`owned_here=true`） | **采用——这是没堵住的口子** |

逐条输出在 [`results/`](results/)，机器可读的汇总在 [`results/summary.json`](results/summary.json)。

## 复现命令

```sh
sh experiments/rsi-011/store/run.sh
```

脚本会在 `$HARNESS`（默认 `target/debug/harness`）不存在时先 `cargo build --bin harness`。以 root
运行且机器上没有可降权的无特权用户时，脚本会说明只读世界无法在此测量并退出，而不是假装测过。

## 边界

- **八条记录是伪造的复验，不是真的复验。** 真实复验 → 采用的端到端链路由 `rust/tests/rsi_reverify.rs`
  覆盖（它真的跑 `rsi reverify` 再 `rsi adopt`）。本次测量针对的是**证据库这一维**，所以记录用
  `harness prove` 直接造，这样才能把攻击和防守放在同一组记录上对比。
- **「写不了」只能靠试。** 探测是一次真实写入（建一个别处不会用的文件名再删掉），只回答给它的那些
  路径、只回答**此刻**、只回答**本进程**。bind mount、符号链接、备份恢复、谎报权限的文件系统，以及
  事后把 mode 改回去，都不在它的射程里。
- **记录目录本身不探测。** 封印链按文件名覆盖记录目录里的文件，留下的探测文件会让那条记录从此读作被
  篡改。探测记录的上一层目录回答的是同一个问题（能替换整条记录），代价却没有这一项。
- **只在 Linux 容器里测过一次**（ext4/overlay，`nobody` 作为提案身份），没有在 macOS、NFS 或只读挂载
  上测过。

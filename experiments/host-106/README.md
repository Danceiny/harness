# HOST-106 · 将合适的重任务路由到远程 Linux worker（issue #106）

**结论先行。** 这是一份**离线模拟实验 + 纯函数策略模型**，不是真实远程主机或网络传输的实测。模拟器把「数据边界、平台兼容、可信输入传输、成本上限、本地回退、结果溯源、等价输出证明、路由启用前的证明闸门」写成显式输入与确定性规则：在 23 个合成负载用例中，**6 个可路由任务**的端到端耗时（含预检、传出、排队、远程计算、传回、本地校验）合计 **15.9 s**，仅本地执行为 **51.7 s**（**3.252×**，每个可路由任务都严格快于本地）；**17 个拒绝/回退用例**全部落到本地 worker，且所有 23 个用例的输出摘要与仅本地运行逐字节等价（`equivalent=true`）。在故意注入篡改、崩溃、平台漂移和运行时超时的 5 个对抗性回退里，浪费的远程阶段额外耗时 **68.446 s**，导致包含全部对抗用例的总耗时（869.876 s）反而高于仅本地总耗时（837.230 s）——这个成本被如实报告，不隐藏；生产启用前应把路由限制在可证明等价的平台上，并保留独立回退预算。

所有数字来自 `sim.py` 的确定性离散模型与合成 worker 替身（本地一个 + 远程三个 Linux 平台替身）。**没有连接任何真实远程主机，没有真实网络传输，没有执行真实编译或测试**，也没有读取真实 `~/.harness`。Rust 侧新增的纯函数策略模块 `rust/src/remote_route.rs`（无进程、无网络、无 I/O）与 Python 模型共享同一组拒绝代码和分类规则，由 `rust/tests/host_106.rs` 校验两者一致。

## 复现

```sh
sh experiments/host-106/replay.sh
python3 experiments/host-106/sim.py             # 人类可读对比表
python3 experiments/host-106/sim.py --json      # 机器可读报告（schema harness.host106.replay/v1）
python3 experiments/host-106/sim.py --proof     # 启用路由前的证明闸门
python3 experiments/host-106/sim.py --refusals  # 逐项具名的拒绝情形
python3 experiments/host-106/tests/test_host106.py
```

`replay.sh` 末行可断言：

`host106-replay-ok tests=36/36 cases=23 eligible=6 refused=17 equivalent=true speedup=3.252 saved_ms=35800 transfer_ms=1899 queue_ms=235 fallback_extra_ms=68446 bytes_out=25574816 bytes_back=3260020`

`rust/tests/host_106.rs` 在 `make verify` 中运行同一套测试与回放，并把 Rust 策略与 Python 模型的拒绝代码、路径分类、决策和端到端估算逐项对齐。全部离线、只用标准库、兼容 Python 3.9。

## 设计（显式输入与规则）

模型 `router.py` 的输入全部显式传入，没有隐式环境探测：

| 输入 | 内容 | 规则 |
| --- | --- | --- |
| 任务 `Job` | 名称、本地/远程合成耗时（ms）、所需 OS/架构/toolchain、`platform_sensitive`、`local_only`、输出字节数 | `local_only` 永不离开本地 |
| 输入文件 `InputFile` | 相对路径 + 字节内容 | 路径只分三类：`secret`（`.env*`、`*.pem`、`*.key`、`id_rsa*`、`secrets/**`、`*secret*` 等）、`private`（`private/**`、`pii/**`、`*.private`、`*.internal` 等）、其余 `public` |
| 数据边界 `DataBoundary` | 显式 `public` 允许清单（glob，默认空=全拒）+ `secret_authorizations`（路径 → 精确内容 SHA-256） | `secret` 永不离机，除非对**确切路径和确切内容摘要**单独授权；内容一变即再次拒绝；`private` 永不离开；不在允许清单的 `public` 也拒绝；清单本身只记路径/大小/SHA-256，不含内容或秘密值 |
| 平台矩阵 `Platform` / `Worker` | OS、架构、toolchain；远程 worker 的延迟、排队、带宽、可用性、故障与漂移注入 | 任务所需 OS/架构/toolchain 必须满足；`platform_sensitive` 任务只接受与本地完全相同的平台（否则输出摘要不等价） |
| 可信传输 | `build_manifest`/`manifest_digest_of_bytes`；`Tamper` 注入 `corrupt_input`/`corrupt_output`/`drifted_output`/`fail` | 发送方算清单摘要（按路径排序）；接收方用收到的字节重算并比对，**不匹配即在执行前拒绝**（`compute_ms=0`、`executed=false`）；返回后本地用收到的字节重算输出摘要，须等于 worker 报告值，且等于本地运行摘要 |
| 成本上限 `Limits` / `Budget` | `max_bytes`（进出字节）、`max_seconds`（远程墙钟秒）、`max_requests`（跨任务共享） | 预检按估算判定请求数/字节/时间，任一超限即本地回退且不发送任何字节；尝试后按**实际**耗时再判一次运行时上限（worker 比预估慢时仍能止损） |
| 收益 `estimate_ms` | 预检 + 传出 + 排队 + 远程计算 + 传回 + 校验 | 估算不严格快于本地即 `benefit-below-local`，本地执行 |
| 证明闸门 `Proven` | 布尔：回退、溯源、等价是否已证明 | 未证明时全部本地（`routing-not-proven`）；`sim.prove_routing()` 给出可断言的证明结果 |
| 结果 `Provenance` | `route`、`worker`、`worker_platform`、`refusal`、`input_digest`、`output_digest`、`local_output_digest`、`equivalent`、`bytes_out/back`、`preflight/transfer_out/queue/remote_compute/local_compute/transfer_back/verify_ms`、`total_ms` | 每个任务一条，含被拒绝与回退任务；回退任务的 `total_ms` = 已浪费的远程阶段 + 本地计算，`output_digest` 恒为本地运行摘要 |

**检查顺序**（首个不满足者给出具名拒绝）：`local-only` → `routing-not-proven` → 数据边界（`secret-local` 优先于 `data-boundary`）→ 平台兼容（`platform-incompatible` / `no-remote-worker`）→ 成本上限（`cost-limit-requests` → `cost-limit-bytes` → `cost-limit-time`）→ 收益（`benefit-below-local`）。尝试之后另有：`digest-mismatch-input`、`remote-failure`、`digest-mismatch-output`、`runtime-time-limit`、`non-equivalent-output`；这三类输出/时间拒绝都回退本地并保留浪费的时间。

**本地回退始终可用**：`route_job` 的每条路径都产生本地等价摘要——预检拒绝直接本地跑；传输/执行/校验失败则先计入已耗远程阶段，再用本地 worker 重跑并把 `route` 记为 `local-fallback`。

**Rust 侧产品钩子**：`rust/src/remote_route.rs` 是一个纯函数模块（`Boundary`、`classify_path`、`build_manifest`、`Platform`/`Worker`/`Job` 兼容矩阵、`decide`、`estimate_ms`、`charge_attempt`、`settle_attempt`、`local_provenance`、`runtime_time_limit`，14 个单元测试），没有接 CLI、没有新增命令（`rust/command-line.txt` 不变），也不读写任何状态。它是后续真正启用路由时可以复用的策略核：调用方负责在拿到真实远程结果后把字节与阶段耗时交给 `settle_attempt` 判定。

## 合成负载与端到端耗时对比表

合成场景：本地平台 `darwin/arm64/node-26`；远程 worker 三个——`linux-x64-a`（RTT 25 ms、排队 60 ms、20 B/ms）、`linux-arm64-a`（RTT 40 ms、排队 15 ms、25 B/ms）、`linux-x64-rust`（RTT 30 ms、排队 100 ms、20 B/ms）；会话上限 `max_bytes=40 MB`、`max_seconds=40`、`max_requests=6`；`public` 允许清单 `src/** docs/** rust/** tests/**`。端到端时间定义：`remote` = 预检 + 传出 + 排队 + 远程计算 + 传回 + 校验；`local-fallback` = 已发生的远程阶段 + 本地计算；`local` = 本地计算。

**可路由的 6 个任务（全部等价、全部快于本地）**

| 用例 | worker | 本地 ms | 预检 | 传出 | 排队 | 远程计算 | 传回+校验 | 路由后 ms | 占本地 |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `frontend-build` | linux-arm64-a | 4200 | 15 | 161 | 15 | 1500 | 79 | 1770 | 42% |
| `rust-unit` | linux-x64-rust | 30000 | 15 | 91 | 100 | 7800 | 48 | 8054 | 27% |
| `lint-check` | linux-arm64-a | 900 | 15 | 42 | 15 | 320 | 44 | 436 | 48% |
| `secret-authorized-build` | linux-arm64-a | 6000 | 15 | 45 | 15 | 2000 | 49 | 2124 | 35% |
| `docs-generate` | linux-arm64-a | 8000 | 15 | 841 | 15 | 1500 | 59 | 2430 | 30% |
| `asset-compile` | linux-arm64-a | 2600 | 15 | 65 | 15 | 900 | 91 | 1086 | 42% |
| **合计** | | **51700** | | | | | | **15900** | **3.252×** |

其中 `secret-authorized-build` 的 `.env` 仅因对确切内容摘要显式授权才被允许离开；`docs-generate` 双向传输 20 MB 仍因省下 6.5 s 计算而胜出；`lint-check` 只有 900 ms 本地时间，但传输+排队 72 ms 后仍优于本地。

**被拒绝或回退的 17 个用例（全部本地执行、输出等价）**

| 用例 | 路由 | 具名拒绝 | 本地 ms | 路由后 ms | 传输字节 |
| --- | --- | --- | ---: | ---: | ---: |
| `secret-deploy` | local-fallback | `secret-local` | 5000 | 5000 | 0 |
| `private-pii-export` | local-fallback | `data-boundary` | 7000 | 7000 | 0 |
| `unlisted-path` | local-fallback | `data-boundary` | 4000 | 4000 | 0 |
| `native-arm64-addon` | local-fallback | `platform-incompatible` | 12000 | 12000 | 0 |
| `windows-only-tool` | local-fallback | `platform-incompatible` | 3000 | 3000 | 0 |
| `huge-input` | local-fallback | `cost-limit-bytes` | 60000 | 60000 | 0 |
| `slow-remote-job` | local-fallback | `cost-limit-time` | 300000 | 300000 | 0 |
| `many-requests` | local-fallback | `cost-limit-requests` | 9000 | 9000 | 0 |
| `busy-queue-job` | local-fallback | `benefit-below-local` | 1000 | 1000 | 0 |
| `tiny-job` | local-fallback | `benefit-below-local` | 30 | 30 | 0 |
| `local-only-job` | local | `local-only` | 2500 | 2500 | 0 |
| `unproven-job` | local | `routing-not-proven` | 9000 | 9000 | 0 |
| `tampered-input` | local-fallback | `digest-mismatch-input` | 20000 | 20079 | 200256 |
| `tampered-output` | local-fallback | `digest-mismatch-output` | 20000 | 24126 | 300256 |
| `remote-crash` | local-fallback | `remote-failure` | 18000 | 18075 | 100256 |
| `runtime-overrun` | local-fallback | `runtime-time-limit` | 300000 | 361046 | 150256 |
| `environment-drift` | local-fallback | `non-equivalent-output` | 15000 | 18120 | 160276 |

前 12 个用例在预检即拒绝，**没有任何字节离开本地**（`bytes_out=0`）；后 5 个是注入故障的对抗性回退，浪费的远程阶段共 **68.446 s**（`fallback_extra_ms`）。汇总恒等式：`routed_total = local_only_total − eligible_saved + fallback_extra` 即 `869876 = 837230 − 35800 + 68446`。远程字节出 25,574,816、入 3,260,020；传输 1899 ms、排队 235 ms、远程计算 82020 ms、本地计算 785530 ms。

## 路由启用前的证明闸门（`sim.py --proof`）

`prove_routing()` 在模拟器上逐项证明并返回可断言的布尔值：`fallback`（崩溃、输入篡改、输出篡改都落到本地 worker 且有具名拒绝）、`provenance`（23 条记录都有 worker/平台/输入摘要/输出摘要/各阶段耗时，远程记录 worker 非 local 且 refusal 为空）、`equivalence`（全部 23 条输出摘要等于本地运行摘要）、`boundaries`（未授权密钥、私有数据、未列入清单路径、不兼容平台全部拒绝）、`cost_limits`（字节/时间/请求/运行时四种超限都拒绝）、`non_equivalent_output_refused`（自我一致但摘要不同的远程输出被拒绝）。`passed` 为全部项的合取；`routing-proven=false` 时任何任务都走本地（`routing-not-proven`）。

## 限制（哪些是模拟、哪些没有验证）

- **仅模拟**：远程 worker 是确定性的合成替身（`remote_worker_run`），时间按毫秒公式计算，不执行真实编译/测试，不产生真实负载；网络是固定带宽与 RTT 模型，没有丢包、抖动、重传或并发竞争；压缩/编码、TLS、认证、调度队列共享均未建模。
- **没有真实远程主机**：没有 SSH、容器、远程文件系统或真实 harness 二进制参与路由；`experiments/host-106` 不联网、不读真实 `~/.harness`。
- **合成负载**：23 个用例的耗时与字节数是手写常数，不是从真实项目采样；3.252× 只在「可路由且确实更快」的 6 个用例上成立，不等于真实工作负载的普遍加速。
- **输出等价是摘要相等**：只证明字节一致；不证明远程 worker 环境本身可信、不证明 worker 没有保留输入副本（数据边界靠「发什么」控制，不靠「对方不存」）。
- **Rust 模块未接入 CLI**：`rust/src/remote_route.rs` 只有纯函数和单元测试，没有接线到 `harness resource run`，也没有远程 worker 注册、凭证或传输实现；真正的路由还需要独立设计并经真实主机测量后再启用。
- **密钥授权绑定内容摘要**：换一个字节即需重新授权；模拟中授权表是内存里的路径→摘要映射，没有持久化、撤销或过期语义。
- **成本上限按会话累加**：`max_bytes` 按 `bytes_out + bytes_back` 计，`max_seconds` 按估算/实际远程耗时计，不包含本地排队或本地机器压力；也未与 P1-2 的准入槽位或 #105 的成本学习联动（未触碰 `rust/src/verif_cache.rs`、`experiments/host-105/`、`rust/tests/host_105.rs`）。

## 工作区选择与回执（#539）

运行 `python3 -B experiments/host-106/test_workspace_route.py`，或用上面的
`replay.sh` 一起运行。新增五组测试单独计数，原有 23 个合成用例的统计口径不变。

只有任务显式允许远端、路由证明有效且输入通过公开路径白名单时，才比较候选。
例如两台机器的计算与传输相同，第一台排队 30 ms、准备 100 ms，第二台排队
70 ms、准备 5 ms，第二台总成本低 55 ms。加入预检、双向传输、计算和本地核验后，
若仍不比本地快则留在本机。依赖摘要和 ABI 由用例提供，接收端对照目标观测值
检查系统、架构、工具链、ABI 和依赖。原生模块与 node_modules 不进入传输清单。

每次派发由调用者给出唯一尝试编号。模拟回执必须匹配该编号、任务、目标、环境、
输入清单和本地产物摘要。断连时保守计入本次尝试成本，远端状态保留为未知。
仅显式幂等的任务可在本地补跑一次，本地结果单独记录。该实验没有网络传输，
不提供真实远端身份认证，也不改变生产路由。

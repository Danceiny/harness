# Host-102 · 避免前端子模块的重复初始化（P1-1，issue #102）

**结论：** 前端子模块的初始化可以按路径按需进行，不必为每个父仓库工作区递归拉全部子模块；
初始化后先核对子模块 HEAD 与父仓库记录的 gitlink 一致、报告本地未提交改动、遇到冲突的本地改动就停下；
安装用固定版本 pnpm + 冻结 lockfile 离线完成，共享内容存储（硬链接），可写树（补丁包、生命周期脚本产物）
留在各自 checkout 本地；复用键覆盖子模块内容（含脏输入）、lockfile、workspace 清单、补丁、Node ABI、
包管理器版本、OS/架构/libc、构建参数与相关环境，缺输入即 miss，秘密不进 key 也不进日志；
按 key 加锁串行填充、写临时目录后原子改名发布、生产者失败不留半成品。
五个必测场景（两次修订切换、脏子模块、原生扩展 ABI、安装中断、纯后端任务）都有自动测试，
一条命令 `sh experiments/host-102/replay.sh` 全部跑通，末行可断言 `host102-replay-ok tests=24/24`。

本实验**没有改 `harness` 的 Rust 产品代码与 CLI**（`rust/command-line.txt` 不变），实现放在
`experiments/host-102/`，并新增一条 Rust 集成测试接入 `make verify`。

## 交付物

| 文件 | 内容 |
|---|---|
| [`bootstrap.py`](bootstrap.py) | 主工具，四个子命令：`select`（按路径初始化子模块并核对 gitlink/脏改动）、`key`（算复用键）、`install`（选择+key+命中复用或冻结安装+原子发布+本地物化）、`backend`（纯后端任务，不初始化任何子模块） |
| [`fake_pnpm.py`](fake_pnpm.py) / [`fake_pnpm.sh`](fake_pnpm.sh) | 确定性 pnpm 替身（**不是 pnpm**）：读同一份 `pnpm-lock.yaml` v9 子集与 workspace 布局，按 sha512 内容寻址 store、硬链接/拷贝导入、应用补丁、按 `onlyBuiltDependencies` 跑生命周期脚本、`rebuild --pending`、`--frozen-lockfile/--offline/--ignore-scripts/--store-dir/--package-import-method`；可注入故障（`HOST102_FAULT=kill-after-store` / `hold`） |
| [`fixture.py`](fixture.py) | 本地离线夹具：`file://` 裸仓库子模块（`frontend/web` 两个修订 v1/v2，`frontend/admin` 第二个子模块），确定性 `.tgz` 依赖与真实 pnpm 10.15.1 认可的冻结 lockfile；含 `shared-lib`（纯内容）、`native-addon`（postinstall 生成 ABI 产物）、带补丁的 `local-dep` 与 workspace 包 `apps/web`、`packages/ui` |
| [`bench.py`](bench.py) | 冷/热耗时与唯一磁盘占用；共享方案与直接 pnpm 基线对照；`--pnpm real` 实测、`--pnpm fake` 模拟；`--native-build-ms` 与 `--payload-bytes` 可调 |
| [`tests/test_host102.py`](tests/test_host102.py) | 24 个自动测试（23 个用替身，1 个在本机有 pnpm 10.15.1 时跑真实 pnpm，否则 skip） |
| [`replay.sh`](replay.sh) | 一条命令跑通全部测试与两臂基准，末行 `host102-replay-ok tests=24/24` |
| [`rust/tests/host_102.rs`](../../rust/tests/host_102.rs) | 接入 `make verify`：调用上面的测试与回放，断言结尾行与关键测试名 |

## 对应 issue #102 验收清单

| 验收项 | 落地 | 自动测试 |
|---|---|---|
| 按路径选择性初始化，停在记录的 gitlink | `bootstrap.py select`：只 `submodule update --init -- <path>`，核对 HEAD == `git ls-tree HEAD <path>` 的 160000 commit；`frontend/admin` 保持未初始化 | `test_select_initializes_only_the_named_path_at_its_gitlink`、`test_select_moves_a_clean_submodule_to_the_recorded_gitlink` |
| 核对子模块 HEAD 与 gitlink 一致，报告本地未提交改动 | `select` 返回 `gitlink`/`head`/`dirty`/`dirty_files`（每项含路径、状态、sha256，不输出内容） | `test_select_reports_local_uncommitted_edits` |
| 发现冲突的本地改动就停下并给出原因 | HEAD 与 gitlink 不一致且工作树脏 → 状态 `conflict`、退出码 2、不动本地文件也不动 HEAD，原因写明 from→to 与先提交/暂存/删除 | `test_select_stops_on_conflicting_local_edits_instead_of_overwriting`、`test_conflicting_dirty_edit_stops_install_before_touching_the_tree` |
| 固定版本包管理器 + 冻结 lockfile 安装 | `packageManager` 必须为 `pnpm@10.15.1` 且 `pnpm --version` 一致，否则 `package_manager_mismatch` 拒绝安装；命令固定带 `--frozen-lockfile --offline --package-import-method hardlink --config.side-effects-cache=false` | `test_frozen_offline_install_is_used_and_pnpm_is_pinned` |
| 缓存命中仍需 checkout 本地链接 | 命中时不调用 pnpm，按清单在各自 checkout 重建 `node_modules` 与全部相对符号链接，并验证每个链接解析在本 checkout 内 | `test_symlinks_are_recreated_on_a_cache_hit_and_live_in_the_checkout` |
| 共享 pnpm 内容存储 | store 按 sha512 内容寻址（`store/v10/files/<2>/<126>`，与 pnpm 布局一致）；同卷 `hardlink`，跨卷回退 `copy` | `test_content_store_is_shared_by_hardlink_while_writable_trees_are_checkout_local`、真实 pnpm 测试 |
| 虚拟存储链接、生命周期产物、原生扩展、可写依赖留在 checkout 本地；不把整棵可写树符号链接到别的 checkout | 纯内容包硬链接到 store；补丁包与有生命周期脚本的包用本地拷贝（`store-copy`/`blob`），互不共享 inode；链接全部相对路径，逃出 checkout 即拒绝物化 | 同上；另验证改 A 的 `native-addon/build/abi.json` 不影响 B |
| 复用键覆盖：子模块内容（含脏输入）、lockfile、workspace 清单、patch、Node ABI、包管理器版本、OS/架构/libc、构建参数、相关环境 | `key` 的规范材料（`harness.host102.key/v1`）：gitlink、HEAD、tree、脏文件 sha256 列表、lockfile sha256、全部 workspace `package.json`+`pnpm-workspace.yaml`、patch 文件 sha256、Node ABI、pnpm 版本、os/arch/libc、`--build-flag`、`NODE_ENV/NODE_OPTIONS/CFLAGS/CXXFLAGS/LDFLAGS/CPPFLAGS/PKG_CONFIG_PATH/npm_config_*` | `test_each_declared_input_changes_the_key` |
| 缺输入即 miss | 子模块未初始化、无 lockfile、缺 patch 文件、无 Node ABI、无 libc、无 pnpm 版本 → `key: null`、`missing: [...]`，安装仍可进行但标记 `disabled-missing-inputs` 不读写缓存 | `test_missing_inputs_are_a_miss_and_named` |
| 秘密不进 key 与日志 | 名字匹配 `token/secret/passw/credential/private/auth/cookie/api[-_]?key` 的环境变量只以 `excluded_env` 名字列出，不进规范材料、不打印值 | `test_environment_enters_only_when_relevant_and_secrets_never_enter`、`test_secret_environment_values_do_not_appear_in_logs_or_manifests` |
| 按 key 串行填充 | 每个 key 一个 `flock` 锁文件（`cache/locks/<key>.lock`）；后到者等锁，拿到后重查缓存，命中则直接复用 | `test_serialized_population_waits_for_the_holder_and_then_hits` |
| 原子发布 | 先在 `cache/.tmp/<key>.<pid>.<rand>/` 写全 manifest/key/blobs 与 `complete` 标记，再 `rename` 到 `cache/<key>`；读取时必须存在 `complete` 且内容匹配 | 同上、`test_an_incomplete_entry_left_by_a_crash_is_ignored_and_replaced` |
| 容忍生产者失败 | 安装失败或生产者被杀 → 不发布、不留 `complete`；下次重跑同 key 重新生产并成功；启动时清理同 key 的残留临时目录 | `test_producer_killed_mid_install_leaves_no_half_entry_and_next_run_recovers`、`test_a_failing_postinstall_is_not_published_and_does_not_poison_the_store` |
| 两个版本（两次修订切换） | 夹具 rev A 固定 `web@v1`（local-dep 1.0.0）、rev B 固定 `web@v2`（local-dep 2.0.0）；切到 B 得到新 key 与新内容，切回 A 命中旧 key | `test_two_revisions_switch_and_reuse_their_own_cache_entries`、`test_real_pnpm_frozen_offline_install_and_hardlink_reuse` |
| 脏子模块（本地改动被检测，冲突即停） | 脏输入改变 key，第二个干净 checkout 仍命中干净 key；冲突场景 `select` 停下且 `install` 不触碰工作树 | `test_dirty_content_changes_the_key_and_a_second_checkout_misses`、`test_conflicting_dirty_edit_stops_install_before_touching_the_tree` |
| 原生扩展（含 ABI 的 key 失配即 miss） | `native-addon` 的 postinstall 读 `HOST102_SIMULATED_ABI`（默认 `node -p process.versions.modules`）生成 `build/abi.json`；ABI 147→137 换 key、重跑安装、产出 137；另一 checkout 同 ABI 命中 | `test_abi_mismatch_is_a_key_miss_and_rebuilds_the_addon`、`test_abi_comes_from_the_simulated_node_when_not_overridden` |
| 安装中断（生产者失败后容错、不留半成品被当作命中） | 见上「容忍生产者失败」「原子发布」两条 | 同上 |
| 纯后端任务（不做递归前端初始化，直接可开工） | `backend` 子命令只列子模块状态并运行后端检查脚本，不初始化子模块、不建 store/cache、不改仓库文件；`backend/check.sh` 断言前端 `node_modules`/`package.json` 不存在 | `test_backend_task_initializes_no_submodule_and_writes_no_store_or_cache`、`test_backend_check_runs_without_any_frontend_package_tree` |
| 报告冷/热耗时与独立磁盘占用（唯一存储） | `bench.py`：按 (dev, inode) 去重算 `unique_bytes`，并同时给出每树 `logical_bytes` 与 `shared_bytes`；另有直接 pnpm 基线对照 | `test_bench_reports_cold_warm_and_unique_disk_and_marks_simulated` |
| 实测与模拟分开标注；未知不填 0 | 报告的 `evidence` 为 `measured`/`simulated`，`unknowns` 中 CoW 克隆重复、网络耗时、真实 registry 下载均为 `null` | 同上 |

## 设计要点

### 1. `select`：按路径、停在 gitlink、冲突即停

- 只对给定 `--path` 执行 `git submodule update --init -- <path>`（`protocol.file.allow=always` 只用于本地 `file://` 夹具），
  不传 `--recursive`，其它子模块保持未初始化。
- 每次先读 `git ls-tree HEAD -- <path>` 的 gitlink（mode `160000`），再对比子模块 `rev-parse HEAD`。
- 子模块已初始化但 HEAD 不同：若工作树脏 → `conflict`，给出 `from → to` 与处置建议，退出码 2；
  若干净 → `submodule update` 移动到 gitlink，状态 `updated`。
- 脏文件列表来自 `git status --porcelain=v1 -z --untracked-files=all`，对文件算 sha256、对符号链接算目标字符串 sha256，不输出文件内容。

### 2. `key`：缺输入即 miss，秘密不进 key

- 规范材料是固定字段的 JSON（排序键、紧凑分隔符）再 sha256，就是 key。
- 任何一个输入缺失都会在 `missing` 里点名并返回 `key: null`，调用方不读写缓存（仍可照常安装）。
- 名字像秘密的环境变量只列名字（`excluded_env`），不参与 key；只有白名单里的构建相关变量进入 key，且只存 sha256。
- 子模块未初始化时 `submodule` 入 `missing`，同时仍检查 lockfile 是否在磁盘上，便于同时报告多个缺口。

### 3. `install`：共享内容存储 + 隔离可写树

- 选 `hardlink` 还是 `copy` 看 store 与 checkout 是否同设备（`st_dev`）；硬链接失败时物化回退为拷贝。
- 安装参数固定：`install --frozen-lockfile --offline --store-dir <store> --package-import-method hardlink --config.side-effects-cache=false`。
  `side-effects-cache=false` 让 pnpm 把带生命周期脚本的包（原生扩展）复制到 checkout 而不是硬链接，避免 postinstall 原地写污染共享 store（本机用真实 pnpm 10.15.1 验证过：硬链接 + postinstall 直接改写文件会改到 store 里的同一 inode；关闭 side-effects-cache 后带脚本的包是独立 inode）。
- 发布缓存条目时逐文件分类：
  - `symlink`：记录相对目标，命中时在各自 checkout 重建；
  - `store`：字节与 store 中某个 sha512 文件一致且属于只读包 → 物化时硬链接到 store；
  - `store-copy`：字节与 store 一致但属于可写包（补丁包、带生命周期脚本的包）→ 物化时从 store 复制，不共享 inode；
  - `blob`：store 里没有的内容（补丁后的 `index.js`、原生构建产物 `build/abi.json`、`.modules.yaml`、`lock.yaml` 等）→ 存进缓存条目 `blobs/<sha256>`。
- 缓存条目结构：`cache/<key>/{manifest.json, key.json, complete, blobs/*}`；`.pnpm-workspace-state-v1.json` 中的绝对根路径在物化时替换为本 checkout 根。
- 锁与原子发布：`flock` 锁文件在 `cache/locks/<key>.lock`；先在 `.tmp/<key>.<pid>.<rand>` 写全，再 `rename`；`complete` 缺失或 manifest 损坏都视为 miss 并重建。
- 安装失败（pnpm 非零退出、postinstall 失败、生产者被 SIGKILL）不发布任何条目，下次同 key 重新生产。

### 4. `backend`：纯后端任务零前端开销

只读 `git submodule status` 与运行 `--check` 命令，不初始化子模块、不建 store/cache、不改仓库任何文件。

## 测试覆盖与结果

```
sh experiments/host-102/replay.sh
...
host102 tests: 24/24 passed
ok - bench fake (simulated): cold=447.7ms warm_new=339.1ms warm_same=199.8ms unique_bytes=26657
ok - bench real (measured): cold=808.5ms warm_new=450.3ms warm_same=360.6ms unique_bytes=29300
mode=measured
host102-replay-ok tests=24/24
```

- 23 个测试用确定性替身 `fake_pnpm.sh`，任何有 Python 3.9+、Git、Node 的机器都能离线跑；
  第 24 个 `test_real_pnpm_frozen_offline_install_and_hardlink_reuse` 在本机有 pnpm 10.15.1 时用真实 pnpm 跑同一套夹具，否则 `skipTest`（`make verify` 不因缺 pnpm 而红）。
- 测试不触碰真实 `~/.harness` 或任何真实配置：全部在 `tempfile.mkdtemp()` 下的临时夹具、临时 HOME、临时 store/cache 中运行。

## 冷/热耗时与磁盘占用（实测与模拟分开）

机器：14 核 arm64 macOS（Darwin 27.3.0），Node v26.3.0，pnpm 10.15.1，APFS。夹具很小（3 个本地 tarball、1 个 workspace 包、1 个原生扩展），
所以数字只说明方向，不能外推到真实前端。每格为 3–5 次运行的区间/中位数，单位毫秒。

**实测（真实 pnpm 10.15.1，离线，同一夹具）**

| 场景 | 冷（首 checkout） | 热（新 checkout 命中） | 热（同 checkout 再跑） | 基线：直接 pnpm 首个 | 基线：直接 pnpm 第二个 |
| --- | --- | --- | --- | --- | --- |
| 默认夹具（无原生构建耗时） | 761–942（中位 780） | 431–567（中位 445） | 318–403（中位 336） | 320–413（中位 340） | 321–382（中位 324） |
| `--native-build-ms 1500`（模拟原生构建 1.5s） | 2291–2431（中位 2332） | 434–473（中位 445） | 321–336 | 1851–1897（中位 1870） | 1847–1859（中位 1855） |
| `--payload-bytes 4000000`（共享内容 4MB） | 756–859 | 439–525 | 320–352 | — | — |

**模拟（确定性替身，墙钟时间真实）**

| 场景 | 冷 | 热（新 checkout） | 热（同 checkout） | 基线首个 | 基线第二个 |
| --- | --- | --- | --- | --- | --- |
| 默认夹具 | 436–440 | 309–329 | 192–210 | 110–119 | 108–122 |

**唯一磁盘占用（按 (设备, inode) 去重；硬链接/CoW 会夸大单树总量，故同时给出逻辑大小与共享字节）**

| 方案（实测，默认夹具） | store 逻辑/唯一 | cache 逻辑/唯一 | checkout1 逻辑/唯一 | checkout2 逻辑/唯一 | 总计唯一 |
| --- | --- | --- | --- | --- | --- |
| 共享方案 | 6563 / 2615 | 12400 / 12400 | 8920 / 4972 | 8920 / 4972 | **29300** |
| 基线（直接 pnpm，无复用缓存） | 6563 / 2615 | 0 / 0 | 8923 / 4975 | 8923 / 4975 | **16906** |

- 共享方案的唯一占用比基线多约 12.4KB：这是缓存条目自身的元数据（`manifest.json`、`key.json`、`lock.yaml` 与少量 blob）。
  在 3 个包的小夹具上它盖过了收益；真实前端包数多、原生构建贵时，收益来自**不重跑生命周期脚本**（见上表 1.5s 模拟：
  第二个 checkout 0.45s vs 基线 1.86s，省约 1.4s），而不是共享 store 内容——因为直接 pnpm 本身已用硬链接共享内容。
- 4MB 内容场景：共享方案唯一 4,025,456 字节 vs 基线 4,013,059 字节，差值仍是约 12.4KB 元数据，内容部分两者都靠硬链接只存一份。
- `--payload-bytes` 默认 3840 字节；`shared_bytes` 在 store 与两个 checkout 间为 3948 字节（`shared-lib` 的 3 个文件 + 2 个元数据文件），说明硬链接共享生效。
- **未知（null，不填 0）**：APFS 写时复制克隆的重复计数（本实验在共享卷上用硬链接，不适用）、网络耗时、真实 registry 下载耗时、基线所用 registry 缓存。

## 真实 pnpm 与替身的边界

- **真实 pnpm 已实测**：`--frozen-lockfile --offline --store-dir ... --package-import-method hardlink --config.side-effects-cache=false` 在本地 `file://` 夹具上的完整安装（含 `patchedDependencies` 补丁、`onlyBuiltDependencies` 门控的 postinstall、workspace 链接、`ignore-scripts` + `rebuild --pending`）、硬链接共享与可写包独立 inode、跨 checkout 命中复用。
- **替身 `fake_pnpm.py` 已实现的语义**（见文件头注释）：锁文件 v9 子集解析；frozen 与 workspace 清单比对；离线只允许 `file:` tarball；sha512 tarball 完整性；sha512 内容寻址 store（与 pnpm 的 `v10/files/<2>/<126>` 布局一致）；硬链接/拷贝导入；`patchedDependencies` 的 sha256 补丁哈希校验与单行 unified diff 应用；`onlyBuiltDependencies` 门控；`--ignore-scripts` 记录 pending 与 `rebuild --pending`；相对符号链接（根、各 workspace 包、`.pnpm/node_modules` 提升）；`HOST102_FAULT` 故障注入与调用日志。
- **替身未实现（未知）**：registry 元数据解析、peer 依赖解析与去重、`--prefer-offline` 的 staleness 检查、pnpm 的 side-effects cache 文件格式、`pnpm fetch`、lockfile 生成（`--no-frozen-lockfile`）、Windows 路径、真实的 pnpm 并发安装调度。夹具的 lockfile 由 `fixture.py` 直接写出并被真实 pnpm 10.15.1 冻结安装接受（`--no-frozen-lockfile` 重新生成后逐字节一致），所以替身与真实 pnpm 消费的是同一份锁文件。

## 复现命令

从仓库根目录运行（离线，只用标准库 Python 3.9+、Git、Node 18+；真实 pnpm 臂需要 PATH 上有 pnpm 10.15.1）：

```sh
sh experiments/host-102/replay.sh
python3 experiments/host-102/tests/test_host102.py
python3 experiments/host-102/bench.py --pnpm fake --json
python3 experiments/host-102/bench.py --pnpm real --json
python3 experiments/host-102/bench.py --pnpm real --native-build-ms 1500 --json
python3 experiments/host-102/bench.py --pnpm real --payload-bytes 4000000 --json
```

在 `make verify` 中运行：`cargo test --test host_102`（`rust/tests/host_102.rs` 调用上面的测试与回放）。

## 局限与未解决项

- **未接入 `harness` 产品 CLI**：与 `experiments/rsi-014/` 一样，本实验保持 `harness` 的 CLI 与行为不变，避免与 owner 在 `codex/host-resources` 分支上正在改的 `rust/src/cli.rs`、`rust/src/commands/mod.rs`、`rust/command-line.txt` 冲突。若要产品化，`bootstrap.py` 的 `select`/`key`/`install` 可直接映射成 `harness` 子命令，语义与测试可复用。
- **夹具很小**：3 个本地 tarball、1 个 workspace 包、1 个原生扩展；没有真实前端（Vite/Next/TS）的依赖图、没有真实 registry 下载、没有真实原生编译。因此耗时与磁盘数字只说明方向，不是真实前端收益的测量。冷/热数字包含 Python 启动与 `git` 子进程开销（约 50–100ms 量级），大夹具下占比会变小。
- **缓存元数据开销**：逐文件 manifest 在极小夹具上占比明显（约 12.4KB）；包数多时 manifest 会线性增长，本轮未做压缩或分片。
- **CoW 克隆未测**：`--package-import-method clone` 在 APFS 上会复制 inode，本实验的唯一占用统计会把它算成重复；本实验只用同卷硬链接。
- **跨卷共享 store**：`choose_import_method` 在 store 与 checkout 不同设备时回退 `copy`，此时内容不再共享，未在真实双卷环境实测。
- **`pnpm fetch` 预填充**：owner 的 `scripts/resource-bench.py` 走的是子模块 git 对象缓存与前端构建，本实验未实现 `pnpm fetch` 预热 store；离线夹具中 store 由首次安装填充。
- **下一条假设**：把 `select`/`key`/`install` 接入 `harness` 后，在真实前端仓库（有 Vite/Next 与真实原生扩展）上比较「共享方案」与「直接 pnpm」的冷/热耗时、唯一磁盘占用和生命周期脚本重跑次数，验证 1.5s 模拟里省下的时间在真实构建中是否成立。

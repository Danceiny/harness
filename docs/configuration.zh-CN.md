# 配置

[English](configuration.md)

三个文件，都是 TOML，除 `harness setup` 和 `harness init` 写出的内容外全部可选：

| 文件 | 范围 | 由谁写入 | 是否提交 |
|---|---|---|---|
| `$HARNESS_HOME/engineer.toml` | 这位工程师，所有项目 | `harness setup` | 否——它属于工程师自己 |
| `$HARNESS_HOME/policy.toml` | 这位工程师的授权策略 | `harness setup` | 否 |
| `<repo>/.harness/project.toml` | 一个仓库，所有工程师 | `harness init` | 是 |

`HARNESS_HOME` 默认是 `~/.harness`。`harness doctor` 检查这三个文件，无法加载就失败。下文所有默认值都是键缺失时得到的内容。

- [engineer.toml](#engineertoml)
- [project.toml](#projecttoml)
- [policy.toml](#policytoml)
- [通知：触达人类](#通知触达人类)
- [环境变量](#环境变量)
- [状态放在哪里](#状态放在哪里)

## engineer.toml

```toml
[engineer]
id = "ada-buildbox"          # unique per engineer; in every journal line and evidence record
name = "Ada"
role = "backend engineer"    # any role you can name: frontend, SRE, QA, data, mobile, architect ...
works_as = ""                # founder | ic | owner | lead | field | cio | device: `harness engineer as`
focus = ["go", "postgres", "payments"]
level = ""                   # display shorthand (e.g. P5); structured grade below
language = ""                # language for reports to people; empty follows the person
bio = ""                     # one line on how this engineer works

[engineer.grade]             # normative layer; ladder tops at P10 (company)
layer = ""                   # entry | task | module | system | cross_org | platform | company
label = ""                   # P5 … P10

# Channel grades by problem-domain × stack (optional)
# [[profiles]]
# domain = "payments"
# stack = "go"
# layer = "module"
# label = "P6"

# --- model tiers: which model does which kind of work -------------------------------------
[tiers.flagship]             # architecture, planning, review, hard debugging
agent = "claude"
model = "opus"

[tiers.flash]                # the bulk of execution: coding, tests, running, writing
agent = "claude"
model = "haiku"

[roles]                      # role → tier; add your own roles
architect = "flagship"
planner = "flagship"
reviewer = "flagship"
debugger = "flagship"
coder = "flash"
tester = "flash"
runner = "flash"
scribe = "flash"

[runners.claude]             # how to run an agent headlessly; {prompt} and {model} are filled in
command = ["claude", "-p", "{prompt}", "--model", "{model}"]
extra = []                   # arguments appended to every run

[runners.codex]
command = ["codex", "exec", "-m", "{model}", "-s", "workspace-write", "{prompt}"]

# --- reaching the human ---------------------------------------------------------------------
[notify]
command = ""                 # any program; see "Notify" below
timeout_seconds = 15

# --- authorization ---------------------------------------------------------------------------
[auth]
auto_after = 3               # approvals in a row before a standing grant; policy.toml can override per scenario
request_ttl_hours = 24       # an unanswered request expires
approval_ttl_hours = 4       # an unused approval expires (a red line's after 30 minutes at most)
native_prompt = "auto"       # Claude Code's own prompt: "auto" (only when you are there) | "always" | "never"
chat_approval = true         # `approve R-…` sent as a message of its own in the agent's chat is your answer
channels = []                # chat bridges allowed to relay your decisions; see "Notify" below
channel_identity = {}        # 通过已登记渠道说话的是谁：{ review-room = "Li Si" }；
                             # 记为批准人或签收人，未配置时记为 unverified（未核实）（#234）
protected_branches = ["main", "master", "trunk", "develop", "release", "release/*", "release-*", "prod", "production"]
                             # a push to these asks, and a force-push or a delete is a red line;
                             # the remote's default branch always counts

# --- environments ----------------------------------------------------------------------------
[environments]               # names of clusters, contexts, namespaces and hosts; globs
production = []              # e.g. ["eu-*"]: production, though the name does not say `prod`
local = []                   # e.g. ["prod-replica"]: never production, whatever the name says

# --- the stop gate ---------------------------------------------------------------------------
[stop]
enforce = true               # false: the stop hook only reports
max_blocks_without_progress = 3    # refusals in a row with no progress in between, then the task stalls; progress is
                                   # another open item, a changed tree or new evidence, not just any tool call
max_blocks_same_gaps = 10          # refusals against the same open items even with progress in between
max_blocks_per_turn = 12           # refusals in one turn, whatever the reasons
advance_queue = true               # 本轮明确要求推进队列或宿主未发送提问和答复时，提示下一项一次

# --- 路线检查点提示（M3，#257）------------------------------------------------------------------
# 只提示，从不拦截：同一规范化命令连续失败达到这个次数且中间没有编辑文件，或距上次检查点的时间
# 超过上次检查点时剩余时间的这个比例（且不少于 min_minutes），post-tool-failure hook 就要求写一行
# `harness checkpoint -m`。写了检查点会同时清零两个计数；每次连续失败提示一次，每个检查点提示一次。
[route]
enabled = true
same_command_failures = 3    # 同一命令连续失败次数（按空白规范化，取摘要前对密钥形状脱敏）
checkpoint_fraction = 0.25   # 距上次检查点超过当时剩余时间的这个比例时触发时间提示
min_minutes = 30             # 该间隔的下限，单位分钟

# --- the human's messages --------------------------------------------------------------------
[inbox]
require_triage = true
max_chars = 4000             # a longer message is stored truncated

# --- reports -----------------------------------------------------------------------------------
[report]
enforce_on_stop = true       # 检查最终回答
advisory_reply_style = false # 设为 true 时普通回答的纯格式问题只计数，不要求重写
audience = ""                # who usually reads the reports: lead, quality, programmer ...; empty: nobody in particular
lint_over_chars = 800        # 短答仍检查编号
lead_max_chars = 200         # the conclusion must fit in this; a paragraph below it may run to three of these
max_chars = 6000
max_highlights = 5           # bold key points: more than this and nothing is key
check_hedging = true         # flag vague hedging ("probably", "mostly done", "基本完成") in the opening conclusion

[brief]
max_chars = 2400             # budget of the session brief
mode = "default"             # "default"（已录制版式）| "trimmed"（必须项优先；RSI-008）

# --- memory ------------------------------------------------------------------------------------
[memory]
auto = true                  # 自动生成记忆和教训候选
backend = "auto"             # "auto" | "files" | "openviking" (| "mem0" reserved, experimental)
recall_in_brief = true        # false：会话简报不发搜索
recall_limit = 3              # 简报 Recall: 行最多显示几条（0：不显示）

[memory.openviking]
url = ""                     # empty: use what the `ov` CLI is configured for; http:// or https://
api_key_env = "OPENVIKING_API_KEY"
config_file = ""
timeout_seconds = 4
# https:// needs curl on PATH; files remain the source of truth either way.

# --- task recall (default: lark-cli + local corpus; docs/task-recall-bridge.md) ---
[task_recall]
provider = "auto"
suggest = "harness task-recall bridge"
index = "harness task-recall bridge"
timeout_seconds = 8

[loopx]
mirror = true                # add every new task of a bound project to its LoopX goal

# --- closed-task archive (enterprise knowledge base) ---------------------------------------------
# On `harness done`, publish a closed-task snapshot when configured.
# Built-in Feishu/Lark: backend = "lark-cli" (needs lark-cli on PATH, authenticated).
# Custom: set command (stdin JSON + HARNESS_EKB_* env); command wins over backend.
# See docs/ekb-lark-cli.md and docs/data-organization.md
[archive]
on_close = true
backend = ""                 # "lark-cli" for built-in publisher
command = ""
timeout_seconds = 60

[archive.lark]
parent_position = ""        # preferred: wiki node where closed-task docs land
# folder_token = ""         # or --parent-token for a folder
# wiki_token = ""
doc_format = "markdown"
as_identity = ""
dry_run = false

# --- evidence ----------------------------------------------------------------------------------
[retention]
evidence_days = 100          # 100 是下限（三个自然月最长 92 天）：写得更小会被提高到它

# 可选：把每条写完的证据记录复制到本机之外（#181）。target 为空时不启用。
# `dir:/路径` 写到本地目录；其他内容当作 shell 命令，负载从 stdin 传入。
[mirror]
target = ""                  # 例如 "dir:/mnt/backup/harness-evidence" 或一条复制命令
on_write = true              # 每条记录封存后立即镜像

# --- what sessions leave behind ----------------------------------------------------------------
[resources]
auto_reclaim = true          # give back processes, containers and worktrees once their session or time is over
disk_percent = 90            # say so once when a disk harness works on is this full; 0 never does
load_per_core = 2.0          # the same for the five-minute load per core
memory_percent = 90          # the same for the memory in use, cached files not counted

# --- lanes: tasks worked on in the background --------------------------------------------------
[lanes]
most = 0                     # how many work at once on this machine; 0 goes by the time mode of the task
orca = true                  # let Orca make the worktree and show the lane, when the front session runs in Orca

# --- updates -----------------------------------------------------------------------------------
[update]
auto = true                  # false on any engineer of this machine stops it for the one binary they share
after = ""                   # "@ada": wait until that engineer's human vouches for a release (docs/updates.md)

# --- harness drive -----------------------------------------------------------------------------
[run]
max_iterations = 6
time_limit = "2h"

# --- operations: yours, and where the organization's are ----------------------------------------
[org]
tools = "~/org-pack/tools.toml"   # its [tools.*]; a relative path starts at the engineer's home
providers = "~/org-pack/providers" # 为所有人登记一次的测试环境桥接器；tools 指向目录时，默认是它旁边的 providers/

[tools.vpn-up]
run = "sudo wg-quick up office"
about = "Bring the office VPN up"
```

层级是 token 效率的杠杆。一个层级可以是任何 Agent CLI 加任何模型：让 `flash` 指向本地模型、更便宜的厂商，或完全不同的 Agent 工具。`harness route` 显示当前生效的映射，`harness doctor` 在某个层级的 runner 不在 `PATH` 上时给出警告。

## project.toml

```toml
[project]
id = "payments"              # stable across machines; names the evidence and inbox of this project
name = "Payments"
base = ""                    # the branch changes are measured against; empty: the remote's default branch

# Org-tier pack git (skill bodies); harness manages checkout — see docs/data-organization.md
# [packs]
# remote = "git@example.com:org/acme-packs.git"
# rev = "2026.12.18"
# [domains]
# ids = ["payments", "acme-payments"]
# [stacks]
# ids = ["go"]

[gates]
verify = "make verify"       # the one command that says this tree is good
timeout_minutes = 30
interrogate_layers = []      # optional high-bar layers (e.g. ["system", "cross_org", "platform"] or ["2-2", "3-1", "3-2"]) requiring `harness interrogate`
require_block_recommendation = false  # require `--recommend` on `harness task block` so escalations carry options/defaults

# 验证缓存键的额外输入（#105）：任一输入变化就强制重新运行检查。
[[gates.input]]
kind = "toolchain"           # "toolchain" 或 "command"：在仓库根目录运行 value，对退出码和 stdout 取哈希
value = "rustc --version"

[[gates.input]]
kind = "file"                # 对文件内容取哈希；缺失是独立状态，不是空
value = "Cargo.lock"

[[gates.input]]
kind = "env"                 # 对环境变量值取哈希（未设置是独立状态）；像密钥的名字会被忽略
value = "RUSTFLAGS"

[dod]
disable = []                 # generic items to switch off here, e.g. ["pushed"] for a repository with no remote

[priority]
ladder = ["incident", "exposure", "gate", "hygiene"]   # highest class first; the default when absent

# How deeply a change is verified, by what it touches. Neither level is declared by default.
[risk.low]
path = ["docs/**", "*.md"]   # a change to nothing else runs these checks instead of the gate
run = "make docs-check"

[risk.high]
path = ["payments/**"]       # a change to any of these runs these checks on top of the gate
run = ["make e2e"]
level = "integration"        # and a passing `[[dod.item]]` at this test level or above: unit, integration, api, e2e

[lanes]
limit = 2                    # background lanes at once: lowers what the time mode or the engineer allows

# What a time mode allows here; a number left out keeps the built-in one. More lanes or less time for checks asks the human.
[time.sprint]                # overdue, blitz, sprint, standard, deep, open
lanes = 2                    # background lanes at once
wait = "10m"                 # for the human's answer, before taking a route that can be undone
checks = "30m"               # for the checks marked `further`; never more than 30% of the time left

# What a yes to a credential is good for, before the human says otherwise. The default is what stands here.
[secrets]
for = "task"                 # once, task, today, a duration (2h) or a time (18:30); never past the task
commands = "one"             # or any: every command of the task

[planning]
enabled = true               # 提示按需规划，已有计划的复核仍然生效

# 默认记录放行摘要。减少记录需要本人授权。
[audit]
on = true
days = 30
megabytes = 5

# 闸门或检查运行后随记录保留的产物（#265）。每项是相对仓库根的 glob（`**` 跨目录，`*` 不跨目录；
# 前面加 `!` 表示排除）。闸门或检查运行后，匹配且是在本次运行期间写入的文件会随记录保留；运行前就存在的
# 文件不算。单个文件超过 64 MB 或单次运行合计超过 256 MB 的，连同原因记入 `artifacts_not_kept`。
# 从列表里删掉路径会先询问人。
[evidence]
artifacts = ["dist/**", "reports/report.html", "!dist/tmp/**"]

# 封网窗口：期间长期授权不生效，命中的操作重新询问或直接禁止，提示写明原因和结束时间。
# 删除或放松已接受的窗口会向人提问。
[[freeze]]
from = "2026-12-24T00:00:00+08:00"    # 带时区偏移或 Z 的 ISO 8601；或本地时间配合 `timezone = "+08:00"`
until = "2026-12-26T00:00:00+08:00"   # 结束时刻不含在内
reason = "年末发布封网"
mode = "ask"                           # ask（默认）或 deny
scenarios = ["shared-change"]          # 可选；不写 = 所有场景
targets = ["pull-request-merge:*"]     # 可选，按范围匹配的 glob；不写 = 所有目标

# Extra Definition-of-Done items for every task in this repository.
[[dod.item]]
id = "api-tests"
text = "Backend API tests pass"
run = "make test-api"
level = "api"                     # optional: which test level it is
when = ["api/**", "server/**"]    # only for changes that touch these paths
further = false                   # true: may be left out, and is said to be, when the time for further checks is spent

# 需要指定的人或角色签收的项（#234）：不写 `run` 时只凭签收关闭；写了 `run` 时运行通过且签收有效才算通过。
# 他们在自己的终端或已登记渠道运行 `harness dod attest sre-accept --evidence "…"` 签收；Agent 不能代签。
[[dod.item]]
id = "sre-accept"
text = "Report reviewed by the SRE owner"
signer = "the SRE owner"

# An architecture rule: a check that proves itself. It runs on `bad`, which has to fail, and on `good`, then on `path`.
[[dod.item]]
id = "layer-domain"
text = "The domain layer does not import infrastructure"
run = "npx --no-install depcruise {path}"
path = "src/domain"
bad = "tests/architecture/bad"
good = "tests/architecture/good"
when = ["src/domain/**"]

# 必须在指定对象上通过的检查：先读取这些值，对象不符就不运行。
[[dod.item]]
id = "hil-rev-b"
text = "Hardware-in-the-loop tests pass on board revision B"
run = "make hil"
on = { hw = "B" }                                     # 这次运行必须测的是什么
read = { hw = "cat /sys/firmware/devicetree/base/revision" }   # 每个值怎么读出来：不能只是声明

# 在可验证环境上的检查（H8）：按事实写约束，由 `read` 命令和提供方读出。
[[dod.item]]
id = "book-with-addon"
text = "A rate with the add-on can be booked on the supplier sandbox"
run = "sh e2e/book_with_addon.sh"
provider = "lane"                                     # 由 .harness/providers/lane.toml 读出 `read` 没覆盖的值
read = { "data.rows" = "sh e2e/count_rates.sh" }
[dod.item.env]
"code.*" = { bound = "task" }                         # 每个服务跑的都是本任务的提交
"route.lane" = { isolate = "task" }                   # 本任务自己的泳道，不和任何人共享
"data.rows" = { at_least = 1, fresh_days = 1 }
"ext.supplier" = { equals = "sandbox" }
"client.app" = { one_of = ["oldest-supported", "latest"] }   # 每格跑一次：$HARNESS_TESTBED_CLIENT_APP
"observe.order" = { within_s = 300, until = "addon present" }

# 检查项在运行前后对环境做的事（H8）：全部经由提供方，每个操作先拿授权；无论运行通过与否，事后都退回、撤销。
[[dod.item]]
id = "delivered-everywhere"
text = "A message reaches the oldest and the newest client"
run = "sh e2e/delivery.sh"
provider = "devices"
claim = ["phone-old", "phone-new", "tablet"]          # 全部认领，或一个都不占：三台里只拿到两台就都退回
prepare = { "config.push" = "sandbox" }               # 运行前设置，运行后恢复
act = { send = "hello" }                              # 环境检查通过后的一次真实操作
# 绝不能缓存的检查：会访问网络、需要密钥或依赖会变化的接口，或者有副作用。
[[dod.item]]
id = "smoke"
text = "Staging smoke test passes"
run = "make smoke"
live = true                       # 从不缓存、从不记忆、从不合并运行：每次都运行

# 验证门禁的分片：所读文件不变时按片缓存。
[[gates.part]]
id = "docs"
run = "make docs-check"
reads = ["docs/**"]
# live = true                     # 在线的片每次都运行；非在线的片仍按片缓存

# 没人提也会到期的事：`harness upkeep` 会列出来，但从不执行（见 docs/fundamentals.zh-CN.md）。
[[upkeep]]
name = "restore rehearsal"
every = "90d"                # days or weeks; due when no passing run of `check` is on record within it
check = "scripts/restore-rehearsal.sh"

[[upkeep]]
name = "certificate of shop.example.com"
until = "2027-03-01"         # in place of `every` and `check`
before = "30d"               # due this long before the date (the default)
who = "the platform team"    # optional, with either form: whom to ask

# The project's operations: `harness tools` lists them, `harness x <name>` runs them, recorded.
[tools.deploy-staging]
run = "make deploy-staging"
about = "Deploy the current commit to staging"
kind = "release"             # logs | monitoring | release | rollback
args = "[SERVICE=<name>]"    # what it takes, in words
dry_run = "make deploy-staging DRY_RUN=1"   # `harness x --dry-run deploy-staging`: changes nothing, asks nothing
rollback = "undo-staging"    # the operation that undoes it; a release without one is listed with a warning

[tools.undo-staging]
run = "make undo-staging"
kind = "rollback"

[tools.prod-migrate]
run = "make migrate-prod"
about = "Apply pending migrations to production"
scenario = "data-loss"       # cannot be undone: needs the human's yes
scope = "prod-database"

# Project-specific irreversible actions. A project rule can ask or deny, never allow.
[[auth.rule]]
id = "prod-ssh"
scenario = "data-loss"
command = '^ssh\s+(?:\S+@)?prod-'    # `^`: the program ssh, not the word in a commit message
scope = "prod"

[environments]
production = ["shop-eu"]     # names that are production here; a project can add, only engineer.toml can exempt

[state]
dir = ".harness/tasks"       # ignored since 0.2: task records live in the engineer home only;
                              # old checkouts with this path are still excluded from `committed`

[sync]                        # ignored since 0.2: records are never committed or pushed; use
                              # `harness task export` / `harness task import` to move one
auto_commit = true
auto_push = true
message = "chore(harness): {action} {task} — {summary}"

[core]
path = ["src/trade/service/**/*.go"]                  # the paths whose dependencies are the human's to decide
dependency = ['^\s*import\s+".*/supplier', "client\\.New\\("]   # a line of a core path that matches one is a dependency
chain = ["src/report/**/*.go"]                        # paths that owe a call chain and no dependency question

# Problem domains and stacks this repo participates in (see docs/skills-and-levels.md).
[domains]
ids = []                     # e.g. ["hotel-distribution", "payments"]

[stacks]
ids = []                     # e.g. ["go", "typescript"]

[org.ladder]                 # display map; normative layers still use English ids
id = "alibaba-p-series"
entry = "入职门槛"
task = "P5"
module = "P6"
cross_module = "P7"
cross_org = "P8"
platform = "P9"
company = "P10"              # formal top of the ladder

[org.ladder.aliases]         # ByteDance comparison column — not official
task = "1-2"
module = "2-1"
cross_module = "2-2"
cross_org = "3-1"
platform = "3-2"
company = "4-1"

# Separate git repo of org packs — see docs/data-organization.md
[packs]
remote = ""                  # git remote of the org-packs repo
rev = ""                     # tag or commit on the org-packs repo
```

`harness packs sync` 按 `remote` 与 `rev` 把组织 pack 只读地取到工程师主目录
（`packs/org/<project-id>/<rev>/`）；`harness doctor` 报告固定版本的副本是否已同步、
`manifest.toml` 是否有效，`harness brief` 在字符预算内加载 `[domains].ids` 与 `[stacks].ids`
指定的 pack。组织 pack 只放内容：声明规则、工具或授权的 manifest 会被拒绝。→ [数据组织](data-organization.zh-CN.md#组织-pack-命令)


`when` 把条目限定在改动了匹配路径的任务上。「改动了」指相对分支离开默认分支的位置——已提交或未提交——不同的所有内容；在默认分支上那个位置正落在 `HEAD` 上、什么也显不出来，则指相对任务开始时。因此条目在工作提交并推送之后仍然适用，在特性分支和默认分支上都一样；而一个为了跟上默认分支而合入它的分支，不会被算上它带进来的那些上游文件。没有 `when` 时，条目适用于每个任务。在一个检出里新建、在另一个检出里干活的任务，运行 `harness task move --here` 之后在后者那里计量（→ [概念](concepts.zh-CN.md#任务)）。

合并不改变这一点。检出所在的提交全都进了默认分支之后，任务只对自己的提交在合并前那一刻比默认分支多出来的内容负责，每个合并请求都算，别人在这期间合入的改动不算。分支如果是压缩（squash）成一个提交合入的，或者是在服务器上变基后合入的，凡是它自己的提交和默认分支上新来的提交都改过的文件都算。合并之前就放弃或改写掉的内容不会再算回来，除非别人也改了同一个文件。

哪些提交属于这个任务，看这个检出的 git 日志（`git reflog`）和任务名下记录的运行：在这里做出来的提交，这里的分支在默认分支拿到它们之前就移到的提交，以及 harness 在上面运行过东西的提交。这样还说不清时，从任务开始以来的所有改动都算：任务直接在默认分支上干活；对它做过什么一无所知；日志有缺口、比任务开始得晚，或者任务已经开始超过三十天，日志可能丢了行。检出所在的提交还没有全部进默认分支时，只算当前这个分支，先前别的分支合入的不算。

对于单仓库任务，若完整的检出日志与任务运行记录能确认只快进同步过远端默认分支，且工作区干净，`reviewed` 会跳过评审并说明没有可供签认的改动。其他门禁照常执行。本地提交即使已推送，仍照常检查。

`[tools]` 是团队为运维操作拿到一个可发现入口的方式——部署、迁移、日志查询、测试账号——而不是一页 shell 片段 wiki。每次运行都记录为证据，不可撤销的操作照常走授权。

同样的表可以写在三个文件里：组织的（由 `engineer.toml` 的 `[org] tools` 指明）、工程师的、项目的。执行什么，以最近的文件为准，项目优先。`scenario` 则累加：近的文件只能多要求，不能少要求。`harness tools` 显示条目来自哪里、遮住了谁。

`scenario` 不只约束 `harness x`，也约束命令本身：Agent 自己输入 `make migrate-prod`，会遇到同样的询问。与 `dry_run` 完全一致的命令直接放行。命令按声明的开头识别，选项换了顺序就认不出，只剩内置规则检查。一个 `run` 里写了几条命令时，直接输入也认不出，`harness tools` 会指出，应改成脚本。从 `project.toml` 去掉 `scenario` 会先问你。组织的文件在它自己的仓库里改：Agent 不能改正在使用的这一份；这一份读不了时，沿用上次读到的内容。

`[core]` 指明依赖由人决定的路径：`path` 是相对仓库根的 glob，`dependency` 是逐行尝试的正则表达式。添加或移除匹配其中一行的编辑，会像不可撤销的操作一样被询问——每次编辑问一次；连续三次同意只为这一行生成长期授权，范围是 `core-path:<文件>#<摘要>`，所以三个不同的行不会累加成覆盖整个项目的授权。shell 写入的行在每次停止和 `harness done` 时判定，认可的范围与编辑时相同：批准、长期授权，或被人自己归类为该任务的决定的消息（`--kind decision`，点名文件）。`[[freeze]]` 窗口内，编辑不认长期授权，会重新询问；停止检查仍然认，这样封网前开始的工作可以收尾。只要还有依赖行没有被覆盖，完成标准里就有 `core-deps` 项，任务无法关闭。要回答某一行，用 `harness auth request owner-decision "<文件>: <行>" --scope core-path:<文件>`；也可以自己写更宽的授权：`harness auth grant owner-decision --scope core-path`（所有核心路径）或 `--scope core-path:<文件>`（一个文件）。旧版本靠计数得到的、范围写 `core-path@<项目>` 的项目级授权保留记录但不再生效，`harness doctor` 会点名。什么都没声明的仓库什么都不会被问。

改动了 `[core] path` 下的代码，交接里还要有**调用链**，与是否声明 `dependency` 无关；改动了 `[core] chain` 的 glob 下的代码也一样，这类路径只欠调用链、别的都不欠——它们的依赖行不会拿去问人。从任一份清单里去掉一条 glob 都是一次放宽，由人来回答，在人同意之前已接受的规则继续生效。在 `## Call chain` 下写 `Entry: POST /orders, limit 3 s` 和一张表：`hop | from → to | group | strength | timeout | retries | on failure | basis`，每个离开本进程的调用占一行。同时发出的几跳用同一个 `group`。`basis` 是一次运行（`E-…`）或一个文件。`strength` 在"从入口到这次调用的路上没有任何地方接住它的失败"时写 `strong`，有地方接住时写 `weak`，读不出来时写 `unknown: <谁知道>`。每一跳都挂在请求唯一的起点下面；链条停下来的地方，这一节里每个洞写一行：`Not followed: <什么> — <谁知道>`。有空格、调用可能超过时限、多层都在重试、某个调用方没人到达、或某个洞没有点名时，`chain` 项不通过，并指出是哪一跳。`harness chain` 把表格连同它的洞画成依赖图；`harness chain --against <file.py>:<函数>` 读 Python 代码，指出代码和表格不一致的地方。`[dod] disable = ["chain"]` 可关闭该项。→ [为什么，以及它说明不了什么](requirements/M6-call-chains.zh-CN.md)

`[[owners.area]]` 说明哪个团队拥有哪个目录树（`owner = "payments"`、`path = ["payments/**"]`，单个 glob 或列表）。当改动触及两个及以上 owner 时，任务的完成标准会增加 `owners` 项：交接记录需要 `## Owner map` 小节，每个被触及的 owner 一行（`behavior | owner | consumers | decider | evidence`——见 `business-architecture` 手册），每一格都要填：还不清楚的写 `unknown:` 加上怎么查清。只有表格才算对照表，标题下的列表不会被读取。空格、只写 `unknown`、写了 `unknown:` 后面没有内容、或负责人一格为空，都不通过并指出第几行哪一列；`unknown: ask finance` 算填了。没有区域覆盖的改动文件只列出，不拦截。没有声明区域的项目什么都不会被问，`[dod] disable = ["owners"]` 可关闭该项。`harness bootstrap --boundaries` 从 CODEOWNERS 起草区域，由你核对后写入；它自己不写任何文件。
`[evidence] artifacts` 列出这样的路径：闸门或检查运行后，匹配的文件不用人点名就会随记录保留。每项是
相对仓库根的 glob（`**` 跨目录，`*` 不跨目录，前面加 `!` 表示排除）。运行结束后，匹配且是在本次运行期间
写入的文件（修改时间不早于运行开始）会被复制进记录的 `artifacts/`；运行前就存在的文件不算本次运行的产物。
单个文件超过 64 MB，或单次运行的这些文件合计超过 256 MB 的，连同原因记入 `artifacts_not_kept`，不会悄悄丢掉。
增加路径只会多保留，立即生效；从列表里删掉路径会放宽已接受的契约，会先询问人，在人同意之前已接受的路径继续生效。
→ [证据](concepts.zh-CN.md#证据)

`[[owners.area]]` 说明哪个团队拥有哪个目录树（`owner = "payments"`、`path = ["payments/**"]`，单个 glob 或列表）。当改动触及两个及以上 owner 时，任务的完成标准会增加 `owners` 项：交接记录需要 `## Owner map` 小节，每个被触及的 owner 一行（`behavior | owner | consumers | decider | evidence`——见 `business-architecture` 手册），每一格都要填：还不清楚的写 `unknown:` 加上怎么查清。没有区域覆盖的改动文件只列出，不拦截。没有声明区域的项目什么都不会被问，`[dod] disable = ["owners"]` 可关闭该项。`harness bootstrap --boundaries` 从 CODEOWNERS 起草区域，由你核对后写入；它自己不写任何文件。
→ [组织分层](org-layers.zh-CN.md)

带有 `path`、`bad` 和 `good` 的 `[[dod.item]]` 是一条**架构规则**。`run` 里写 `{path}`，先在违规样例上运行，再在正常样例上运行，最后才检查代码。如果它在 `bad` 上通过或在 `good` 上失败，该项不通过，并说明规则未经证明：否则一条什么都没读到的规则会永远通过。请使用项目已有的工具。`harness bootstrap --boundaries` 能从配置识别 import-linter、dependency-cruiser、go-arch-lint、deptrac、packwerk 和 ArchUnit；[示例](../examples/architecture/project.toml)则不需要任何工具。

`[priority] ladder` 是项目给任务 `severity` 用的优先级阶梯，最高级在前。默认是 `["incident", "exposure", "gate", "hygiene"]`；项目也可以列出自己的等级（小写单词、不重复、至少一个）。`--severity` 必须是阶梯上的等级，并且除阶梯最后一级（默认 `hygiene`）之外，每一级都需要 `--severity-evidence "<事实>"`。`harness doctor` 打印当前生效的阶梯，会话简报打印阶梯与门禁冲突规则，`harness board` 先按等级排序。→ [优先级阶梯与 severity](concepts.zh-CN.md#任务)

`[risk.low]` 和 `[risk.high]` 各有 `path`（相对仓库根的 glob，前面加 `!` 表示再排除）和 `run`（命令），可以写一个或一个列表。缺少任意一个，该等级就不生效。`[risk.high]` 还可以写 `level`，与 `run` 并用或代替它：要有一个不低于该测试级别、`when` 匹配这次改动的 `[[dod.item]]` 通过。→ [风险多大，就验多深](concepts.zh-CN.md#项目)

### `.harness/tools.toml`——本仓库如何构建、测试和部署

`.harness/tools.toml` 是工具清单（M14）：机器需要的工具链，以及 setup、build、test、deploy 各步骤。
`harness bootstrap` 从 `go.mod`、`Cargo.toml`、`package.json`、Makefile 等文件检测它，`harness bootstrap --write`
只写一次；之后随代码一起评审和版本化。`harness tool generate` 根据它写出 `.harness/tools/` 下的纯 `sh` 脚本和技能，
`harness tool check` 指出被手工改过的生成文件。

```toml
version = 1

[[toolchain]]
name = "go"
need = ">=1.27"            # >=X、X（该前缀）或 =X.Y.Z；留空不约束
check = "go version"       # 留空即 `<name> --version`
learned_from = ["E-20261218-aaaaaa", "E-20261218-bbbbbb"]   # 可选：显示该需求的那两次运行

[[step]]
name = "test"
run = "make verify"
timeout = "30m"
after = ["build"]          # 可选：先运行的步骤
check = "test -f done"     # 可选：通过时跳过该步骤（--force 仍会运行）
```

- **同一个工具链失败出现两次，就成为一条声明。** 用固定规则读取有记录的运行输出：命令找不到
  （`sh: protoc: command not found`，退出码 127）或工具链报告版本过低（`go: go.mod requires go >= 1.22 …`、
  `requires rustc 1.85 or newer`……）。同一任务两次运行里出现同样的问题，就在 `harness evolve list`
  （`--kind toolchain`）和调研队列里成为候选，写明工具链、版本约束和两次运行。`harness evolve keep <id>`
  （先经人同意）写入带 `learned_from` 的 `[[toolchain]]` 条目；`harness evolve revert <id>` 放下它，同样的证据
  不再提出。`harness tool declare --name <名称> [--need <约束>] --runs <运行> --runs <运行>` 直接做同样的事。
  它只声明，不安装任何东西。声明之后，会话简报和 `harness doctor` 会说明这台机器缺什么，生成的 `check` 脚本会在
  每个步骤开头快速失败。
- **停止闸门要那两次运行。** 有记录的命令先失败、后来在同一提交上通过时，闸门要求三者之一：
  `harness tool learn --failed <id> --passed <id> --what "…" --run "<命令>"`（写入带 `learned_from` 的步骤）；
  `harness tool change --failed <id> --passed <id> --what "…" [--file <路径>]`（记录一次工具改动，写明两次运行；
  点名的文件必须在失败运行之后写过）；或 `harness tool note <failed> <passed> --because "…"`（其实是代码的问题）。
  只碰一下 `.harness/tools.toml` 或脚本而不写明两次运行，不再能回答闸门。
- **只认有记录的运行。** `harness prove` 和 `harness verify` 写出证据；没人记录的失败对规则不可见。
- → [M14](requirements/M14-learned-toolchain.zh-CN.md)

### k8s 泳道桥接器

泳道是一个打了 `harness.dev/lane=<名字>` 标签的命名空间，归属任务记在 `harness.dev/task=<任务 id>`。服务是一个
Deployment：它的仓库取 `harness.dev/repo`（没有就用名字），提交取 Pod 模板上的 `harness.dev/commit`（没有就用镜像
标签）。声明一次即可：

```toml
# .harness/providers/lane.toml
name = "lane"
command = "harness testbed serve k8s-lane --baseline staging --context staging"
dimensions = ["code", "route"]
ops = ["discover", "identify", "health", "claim", "unclaim", "prepare", "compensate"]
owner = "platform team"
[scenario]
claim = "shared-change"
unclaim = "shared-change"
prepare = "shared-change"
compensate = "shared-change"
```

`identify` 读的是从任务泳道发出的请求实际打到哪里：泳道里有这个 Deployment 就是它，否则是基线的，并标上
`(baseline staging)`；发布没完成时标上 `(rolling out: …)`。`bound = "task"` 只绑定任务改过的仓库，七位及以上的
缩写提交也算同一个提交；未提交的改动永远不会被部署，所以永远对不上。每次写入都是一个 JSON Patch，第一步先测
对象的 `resourceVersion`：由 API Server 裁决，不管两个写入方在哪台机器上，总有一方拿到 `conflict`。
任务 id 比标签值允许的长度（63 个字符）还长时（派生任务的 id 就会这样），标签记它的摘要，完整 id 写在注解
`harness.dev/task` 里。`code.<repo>` 的 `prepare` 和 `compensate` 会等发布完成，最多等提供方 `timeout_s` 的一半。

想在没有集群的情况下对真实 API Server 试一试：[k8s-real.sh](../rust/tests/fixtures/testbed/k8s-real.sh) 把
etcd、`kube-apiserver`、`kube-controller-manager` 和 `kubectl` 下载到一个目录，在本机启动，写入一个基线和两条
泳道，并在该目录里生成 kubeconfig 和清单：

```sh
rust/tests/fixtures/testbed/k8s-real.sh /tmp/k8s       # 打印 kubeconfig 和清单的路径
cp /tmp/k8s/lane.toml .harness/providers/lane.toml
KUBECONFIG=/tmp/k8s/kubeconfig harness testbed conform lane
rust/tests/fixtures/testbed/k8s-real.sh /tmp/k8s stop
```

这里没有 kubelet，没有任何 Pod 会运行，所以其中的 Deployment 都是 `replicas: 0`，由 controller manager 完成发布。
在有节点的集群上，`conform` 会把第一条泳道的第一个服务设成 `conformance-target`：请把这个服务的提交写在 Pod 模板的
`harness.dev/commit` 里，这样发布只是用已有的镜像重启；写在镜像标签里，就会去要一个不存在的镜像，一直停在 `rolling out`。

### compose 桥接器

k8s 泳道桥接器在笔记本上的对应物。一个实例就是一个 docker compose 项目，以 `docker compose ls --all` 列出的为准；
拥有它的任务记在其服务的标签 `harness.dev/task=<任务 id>` 上（项目名只能小写，任务 id 不是，所以名字装不下它）。
服务的仓库取标签 `harness.dev/repo`（没有就用服务名），提交取标签 `harness.dev/commit`（没有就用镜像标签）：

```toml
# .harness/providers/compose.toml
name = "compose"
command = "harness testbed serve compose"
dimensions = ["code", "route", "config"]
ops = ["discover", "identify", "health", "claim", "unclaim", "prepare", "compensate"]
owner = "the owner of this machine"
[scenario]
claim = "shared-change"
unclaim = "shared-change"
prepare = "shared-change"
compensate = "shared-change"
```

`route.lane` 是项目名，有任务拥有时带上 `(task <id>)`。容器没在运行的服务，`code.<repo>` 读作
`not running (exited)`，绝不是它上次跑过的提交。`config.<service>.<VAR>` 是容器实际运行时的环境变量值，只有按完整
键名点名时才读：环境变量里有密钥，`config.*` 一个也不读。事实的版本号是每个容器的 id 和启动时间，只有重建或重启
才会变。`prepare` 写一个 override 文件并运行 `docker compose up -d --no-deps <service>`，来设置 `code.<repo>`（镜像
标签或标签）或 `config.<service>.<VAR>`；它的撤销副作用自带要恢复的内容，值在此后被别人改过时，撤销以 `conflict`
拒绝。docker 没有比较并交换，所以每次写入都先拿项目的锁（用 `mkdir` 建的目录），在锁内读版本号，再写：笔记本上两个
会话同时写，总有一个拿到 `conflict`；中间有人手动跑 `docker compose up`，看不见。认领是 override 旁边的一个文件，
带只增不减的防护令牌。这些都放在 `--project-dir` 下的 `.harness-compose/<project>/`，没给就放在 compose 项目自己的
目录下：把 `.harness-compose/` 加进 `.gitignore`。守护进程不应答是 `unavailable`；当前用户打不开套接字是
`needs_human`，要找这台机器的主人。`--docker` 指定程序；`--snapshot <file>` 改为读写一个形如 `docker compose ls` 和
`docker inspect` 输出的 JSON 文件，不碰 docker，用来试规格。

### 契约是接受，不只是阅读

这个文件说明这里「完成」的含义，而 Agent 可以编辑它。所以每位工程师记住它为一个检出接受的条款——`[gates] verify`、`[dod] disable`、每个 `[[dod.item]]`（包括样例）和 `[[auth.rule]]`、每个 `[[owners.area]]`、每个 `[[upkeep]]`、每个 `[[freeze]]`、每个 `[tools.<name>]` 的 `scenario`——并把**放松**它们的改动（换一个 `verify` 命令、移除或更改检查、绊线、归属区域、`[[upkeep]]` 项或封网窗口、去掉操作的审批、关闭通用项）当作向人的提问。在获得批准之前，已接受的条款继续生效，任务不能关闭；只收紧的改动立即生效。用 `harness init --accept` 按现状接受文件。→ [授权](authorization.zh-CN.md#项目契约)

## policy.toml

见[授权](authorization.zh-CN.md#调整它)。`harness auth policy` 打印当前生效的策略；`harness auth policy --edit` 打开文件。

## 通知：触达人类

`[notify] command` 可以是任何程序。每个事件它都会在 stdin 收到一个 JSON 对象，同时以 `HARNESS_EVENT_<FIELD>` 环境变量收到相同字段：

```json
{
  "kind": "approval",
  "title": "Approval needed: Data or history is destroyed (protected-branch:main#baadb3a010)",
  "body": "git push --force origin main\n\nRead by harness:\n  Target: main ...",
  "urgent": true,
  "engineer": "ada-buildbox",
  "engineer_name": "Ada",
  "project": "payments",
  "task": "T-20260301-add-retry",
  "request": "R-20260301-a1b2c3",
  "at": "2026-03-01T09:30:00Z"
}
```

| `kind` | 何时 |
|---|---|
| `approval` | 有不可撤销操作在等你的同意——或问题已撤回 |
| `blocked` | 任务没有你就走不动，并说明确切需要什么 |
| `stalled` | Agent 在任务上停止取得进展 |
| `grant` | 创建了长期授权 |
| `late` | 任务必过的检查平时用时超过剩余时间：缩小范围，或推迟截止时间 |
| `parked` | Agent 根据对你某条消息的解读，暂停、取消或搁置了任务——引用原文，并给出重新拿起任务的命令 |
| `done` | 任务已关闭：结果、验证时的提交、证据、任何豁免或未做的检查 |

`urgent` 在等待你的事项上为 true：批准、停滞、验证时间不够，以及时间紧张的任务的阻塞。在环境中它是字符串 `true` 或 `false`。

对大多数渠道来说一行就够：

```toml
[notify]
# macOS (the title and the body go in as arguments: read out of the environment, some text makes osascript fail)
command = "osascript -e 'on run argv' -e 'display notification (item 2 of argv) with title (item 1 of argv)' -e 'end run' \"$HARNESS_EVENT_TITLE\" \"$HARNESS_EVENT_BODY\""
# Linux desktop
# command = 'notify-send "harness" "$HARNESS_EVENT_TITLE"'
# any webhook that accepts JSON
# command = 'curl -fsS -X POST -H "Content-Type: application/json" --data-binary @- "$MY_WEBHOOK_URL"'
```

没有配置命令时，事件只写入日志，你在对话里看到批准请求。

一个同时把**你的决定**转回来的聊天桥——在你从手机答复时运行 `harness auth approve`——必须是你注册过的桥：把它的名字列在 `[auth] channels` 下，并让桥把 `HARNESS_HUMAN_CHANNEL` 设置为该名字。未注册的名字会被忽略；命令来自 Agent 的 shell 时，已注册的名字也会被忽略。

### Orca 业务决策

负责人选择方案不会扩大执行权限。使用已登记的桌面通道时，需在 `[auth] channel_identity` 中把
`desktop` 映射到工程师 ID 或姓名。未绑定身份的通道无法选择。负责人也可通过自己的终端选择。

1. 模型调用 `harness decision propose --task TASK --question "选择哪个窗口？" --option "09:00" --option "16:00" --evidence "还剩两个窗口"`。
   使用完整任务 ID。第一个选项是推荐方案。可用 `--due` 指定 ISO 格式的决策截止时间，默认沿用任务截止时间。
   重复提交相同内容返回同一记录。修改待决问题的选项、截止时间或依据会使旧版本失效。
2. 负责人在 Orca 选择方案，也可读取 `harness board --json` 中的 `business_decisions` 并执行
   `harness decision choose --id ID --revision REVISION --option "09:00"`。
   未收到响应时先刷新看板核对回执。重复选择相同答案返回原回执，冲突答案会被拒绝。
3. 负责该任务的模型在简报中看到选择后，在任务会话中执行
   `harness decision claim --id ID --receipt RECEIPT`。只有任务绑定的会话能领取，每次选择仅能领取一次。
   执行前须核对现有权限。执行中断后应先核实目标状态，系统不会自动重新分配。交接后的新任务会话应回读目标并通过 `harness decision result --reconcile` 记录观察结果，不可重复执行。
4. 将 EVIDENCE_LABEL 替换为领取时返回的随机 `evidence_label`。若已交接，须改用新会话在 `harness brief` 中看到的核实标签，原会话的回读不可复用。通过 `harness prove --task TASK --label EVIDENCE_LABEL -- COMMAND` 回读目标系统，再执行
   `harness decision result --id ID --receipt RECEIPT --status succeeded --result "实际结果" --evidence E-ID`。
   若执行失败，使用 `failed`。执行者须提供领取后针对该任务的完整证据。成功记录须通过回读检查。
   系统无法判断命令是否实际检查了预期目标，仍需审阅关联证据。

## 环境变量

| 变量 | 含义 |
|---|---|
| `HARNESS_HOME` | 工程师主目录（默认 `~/.harness`）。不同的主目录就是不同的工程师。hook 不指定主目录：它们从启动 Agent 工具的环境中继承，所以同一操作系统用户下的第二位工程师要在那里设置它。那里没有设置时，在临时主目录里工作的会话可以把 stop 闸门指向自己在用的主目录（→ [stop 闸门与会话自己的主目录](#stop-闸门与会话自己的主目录)） |
| `HARNESS_HOOKS=off` | 让所有 hook 静默（总开关） |
| `HARNESS_HOOK_TIMEOUT` | hook 可以用的秒数，与工具自己的文件里写的一样（那个数字是 harness 写进去的）。这是 hook 作答的预算：超时的闸门会拒绝，其他事件放行并说明什么没有记下。hook 是手写的、或文件后来被改过时，用它来说明。测试直接启动 `harness hook`、没有工具在旁边切断时，把它和 `HARNESS_PATIENCE` 一起设上 |
| `HARNESS_UPDATE=off` | 不[自动升级](updates.zh-CN.md) |
| `HARNESS_PROJECT` | 把这个目录当作项目，而不是从工作目录发现 |
| `HARNESS_HUMAN_CHANNEL` | 由转发人的决定的聊天桥设置；只有名字列在 `[auth] channels` 中才被承认 |
| `HARNESS_NOW` | 固定时钟（ISO 8601）——用于测试与回放。固定的时钟上没有时间流逝：平时 git 答得慢就略去不写的内容，这时会等 git 答完，每次最多十分钟 |
| `HARNESS_PATIENCE` | harness 等 git、等另一个 harness 进程放开的锁、等它启动的多数其他程序（如 `ps`、`lsof` 和你的通知命令）时，至少等这么多秒——用于测试，也用于忙到启动一次 `git` 就要好几秒的机器。不设置时，它们各有自己的时限，从半秒到一分钟，过了就不等答案继续往下走 |
| `HARNESS_HOUSEKEEPING` | `off`：hook 不归还任何东西，也不检查磁盘和负载——用于测试和回放 |
| `HARNESS_APPLICATIONS` | 查找应用包的位置（默认 `/Applications`）——席位把它指向空目录 |
| `HARNESS_BIN` | Agent 插件启动器（`bin/harness`）在既不在 `install.sh` 位置也不在 `PATH` 上时，去哪里找二进制 |
| `HARNESS_SESSION`, `HARNESS_DELEGATED`, `HARNESS_DRIVEN`, `HARNESS_ROLE` | 由 harness 为它启动的进程设置；不需要你来设 |

安装脚本读取 `HARNESS_VERSION`、`HARNESS_INSTALL`、`HARNESS_INSTALL_DIR`、`HARNESS_BIN_DIR`、`HARNESS_REPO`、`HARNESS_RELEASE_URL` 和 `HARNESS_REF`；见 `install.sh --help`。

### stop 闸门与会话自己的主目录

`AGENTS.md` 要求测试或实验使用临时 `HARNESS_HOME`，这样的会话会给每条命令（`harness task …`、`harness prove -- …`、`harness auth …`）导出它。
stop hook 并不按命令运行：它在 Agent 自己的长驻进程里、在每一轮结束时运行，那里没有 `HARNESS_HOME`，默认读 `~/.harness/engineers/<name>`。
于是它会对着会话临时主目录里的记录回答「no task in hand」「no run recorded」。

所以在已接入 harness 的检出里，带着非默认 `HARNESS_HOME` 和会话（`HARNESS_SESSION`）运行的命令会写两个小文件：

- `<repo>/.harness/local/gate-home/<session>.json`——指针，按检出和会话各一份，永不提交（`local/` 被忽略）；
- `<engineer home>/gate-home/<checkout>/<session>.json`——所指主目录里的绑定，由同一条命令写入，写明同一个主目录、机器主目录、
  项目 id、检出摘要（git 目录摘要，同 `tasks/focus-<checkout>`）、根目录和会话。

之后该检出会话的 stop 闸门（以及这次会话的每个 hook 事件）在整个事件期间都读指针指向的工程师主目录，和带该 `HARNESS_HOME` 的命令一样。
指针来自可被改写的仓库，是外部输入，只有同时满足以下条件才被采信：

- 指针与所指主目录里的绑定逐字段一致；
- 所指目录是真实的工程师主目录：`<machine home>/engineers/<name>/engineer.toml`；
- 主目录及其机器主目录都不是 `~/.harness`、不在它里面、不在检出目录或仓库的 git 目录里——所以不可信仓库里伪造的指针无法把闸门引到人的真实主目录或仓库自己种下的假主目录；
- 项目 id、检出摘要、根目录和会话都与本检出、本会话相符——别的项目或别的会话的指针会被拒绝。

hook 自己的环境里设了 `HARNESS_HOME`（Agent 工具启动时带着它）时按原样使用它、忽略指针；完全没有指针时按原样读默认主目录。
stop 闸门给出的阴性回答（以及没有任务在手时 prompt 的那一行）会点名读了哪个主目录、为什么——默认主目录、指针指向的主目录、还是默认主目录外加被忽略的指针及原因——不一致时一眼可见，而不是悄无声息的缺失。
命令用会话自己的 `HARNESS_HOME` 运行时，不会向默认主目录写任何东西。

## 状态放在哪里

```text
$HARNESS_HOME/                    the engineer (mode 700; not in any repository)
  engineer.toml  policy.toml  auth.json
  contracts/<checkout>.json       the project contract this engineer accepted, per checkout
  tasks/<task>/task.json          the task record (one directory per task; the only place task records live)
  tasks/<task>/HANDOFF.md         the handoff
  tasks/<task>/asks.json          what somebody else has to do (when the task has asks)
  tasks/focus-<checkout>          the task in hand in one checkout (git-dir digest, empty when none)
  tasks/focus                     legacy single focus; read only when no focus-<checkout> exists
  memory/<name>.md
  lessons.jsonl
  distilled.jsonl                 what `harness session distill` proposed, and how far it read (mode 600)
  evidence/<project>/<day>/<id>/  meta.json, output.log, artifacts
  evidence/<project>/seals.jsonl  覆盖每条记录的摘要链
  mirror-queue/pending.jsonl      镜像失败后等待重试的记录
  evidence/<project>/<day>/sessions/<session>.jsonl, <session>-agent-<id>.jsonl
                                  transcripts: the session's, and those of its subagents
  sessions/<project>/<session>.json
                                  a session's record; _unplaced/ has the ones of no known repository
  inbox/<project>.jsonl
  journal/<month>.jsonl
  leases.json
  calls/<digest>                  一条 `git worktree add` 或 `docker compose up -d` 何时开始：以文件的时间为准；
                                  超过一周的，在写下一个时删除
  projects.json                   项目注册表（schema harness.projects/v1，mode 600）：每个已登记项目一条——id、
                                  名称、roots（绝对路径）、last_seen；由 `harness init` 和
                                  `harness project add` 在锁内写入
  current-project                 当前项目的 id，一行（mode 600）；由 `harness project use <id>` 写入，
                                  `harness project use --none` 删除
  projects/<project>/             per-project engineer state (e.g. the LoopX binding)
  projects/<project>/checkouts/<checkout>/
                                  per-checkout DoD state (git-dir digest, like tasks/focus-<checkout>):
                                  dod-cache.json  passed checks by tree content, merged under a lock
                                  dod-last.json   the last DoD verdicts in this checkout
                                  gates.json      the detected verification command of this checkout
  projects/<project>/dod-cache.json, dod-last.json, gates.json
                                  legacy shared files; read once as a seed by the checkout of the
                                  task their dod-last.json names (or the main checkout), never
                                  trusted by a sibling checkout and never deleted
  gate-home/<checkout>/<session>.json
                                  会话 stop 闸门指针的绑定：该会话的命令用的就是这个工程师主目录（mode 600）

<repo>/.harness/
  project.toml                    the project contract                          committed
  local/                          session state, caches, backups                ignored
    gate-home/<session>.json      指针：本检出的会话读哪个工程师主目录
```

代码和文档会提交并推送，所以任何机器都能继续。任务记录和交接永不提交：它们只保存在工程师主目录，`harness task export` / `harness task import` 以可移植任务包把单个任务迁移到另一台机器或另一位工程师。一切可以重新生成的东西留在本地。

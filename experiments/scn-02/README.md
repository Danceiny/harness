# SCN-02 · 场景规则包：SaaS、国内云、客户现场和硬件（issue #233）

**结论：不用自己写正则，就能让所在场景的危险操作先询问。** 仓库自带四个可读的 TOML 规则包
（`rust/data/packs/{saas,cn-cloud,on-site,hardware}.toml`，共 26 条 `[[auth.rule]]`），每条规则带一条
官方文档备注，并至少有一条应询问和一条应放行的样例；烧 eFuse、擦 flash、锁/解锁 bootloader、擦 nRF
是**红线**（`level = "red"`，在红色 `data-loss` 场景里）：每次都问、先要计划、不能变成长期授权、拒绝
`always`。`harness init` 和 `harness doctor` 按仓库文件与依赖推荐包，**不自动启用**；由人在自己的终端
运行 `harness auth packs apply <name>` 写进 `.harness/project.toml`（Agent 会话被拒绝，退出码 4）。
离线回放用真实二进制跑 159 条样例：**47 条应询问全部询问、55 条应放行全部放行、57 条开发/只读样例
0 误拦**。所有数字都是离线样例上的**实测**；真实使用中的误拦次数**未知**（口径见下）。

## 复现

```sh
sh experiments/scn-02/replay.sh
python3 -B experiments/scn-02/tests/test_scn02.py
```

`replay.sh` 的最后一行可断言：

`scn02-replay-ok tests=9/9 packs=4 rules=26 ask=47 allow=55 dev=57 false_blocks=0`

`rust/tests/scn_02.rs` 在 `make verify` 里用 cargo 构建的二进制（`CARGO_BIN_EXE_harness`）运行同一个
测试脚本。不联网、不调用模型、不碰真实 `~/.harness`：每个测试都在临时目录里建自己的 `HARNESS_HOME`。

## 规则包

| 包 | 规则数 | 红线 | 覆盖 |
|---|---|---|---|
| `saas` | 11 | 0 | `vercel --prod` / `vercel deploy --prod`、`vercel remove`、`wrangler deploy`、`wrangler delete`、`supabase db reset --linked\|--remote`、`supabase db push`、`stripe … --live`、`netlify deploy --prod`、`firebase deploy`、`fly deploy`、`heroku releases:rollback` / `config:set` … |
| `cn-cloud` | 5 | 0 | `aliyun ecs DeleteInstance` / `rds DeleteDBInstance` / `oss rm\|rb`、`aliyun … StopInstance` / `ReplaceSystemDisk`、`odpscmd -e 'drop table …'`、`ossutil rm\|rb`、`lark-cli im send` / `im +messages-send` |
| `on-site` | 3 | 1 | `scp`/`rsync` 数据文件到另一台主机（红线）、`psql -c 'DROP …'` / `mysql -e 'delete …'`（非 localhost）、`sqlcmd -S … -Q "DELETE FROM …"`（非 localhost） |
| `hardware` | 7 | 6 | `espefuse.py burn_efuse` / `burn_key` …、`esptool.py erase_flash` / `idf.py erase-flash`、`fastboot flashing lock\|unlock`、`nrfjprog --eraseall`、`aws iot create-job` …、`aws iot delete-thing` … |

每条规则在 `rust/data/packs/samples.json` 里都有应询问、应放行样例；另有 57 条开发/只读样例
（`vercel dev`、`wrangler dev`、`supabase start`、`aliyun ecs DescribeInstances`、`fastboot devices`、
`aws iot list-things`、`sqlcmd -Q "SELECT …"`、`espefuse.py summary`、`psql -h localhost -c 'DROP …'` 等）。

## 文档版本核对（2026-12-25 抓取）

| 工具 | 核对到的官方页面 | 备注 |
|---|---|---|
| Vercel CLI | https://vercel.com/docs/cli/deploy （`--prod`：部署到生产域名） | 页面未显示 CLI 版本：`unverified`；`remove` 页未抓：`unverified` |
| Wrangler | https://developers.cloudflare.com/workers/wrangler/commands/ （`wrangler dev` / `wrangler deploy`） | 页面未显示版本：`unverified`；子命令页未抓：`unverified` |
| Supabase CLI | https://supabase.com/docs/reference/cli/supabase-db-reset 与 `…/supabase-db-push` | 页面写明 `--linked` 在 v3 可用、v4 废弃改用 `--remote`；`db reset` 默认只重置本地，`--remote` 才重置链接项目 |
| Stripe CLI | https://docs.stripe.com/cli （`--live`：Select live mode for the specified account） | `refunds create` 子命令页 404：`unverified`（命令取自 issue 样例） |
| Netlify CLI | https://docs.netlify.com/api-and-cli-guides/cli-guides/get-started-with-cli/ （`netlify deploy --prod`） | 版本未显示：`unverified` |
| Firebase CLI | https://firebase.google.com/docs/cli （`firebase deploy`） | 版本未显示：`unverified` |
| Fly | https://docs.fly.io/flyctl （`fly deploy`、`fly apps destroy`） | 版本未显示：`unverified` |
| Heroku CLI | 未抓取 | `unverified`（命令取自公开语法） |
| 阿里云 CLI | https://www.alibabacloud.com/help/en/ecs/developer-reference/api-ecs-2014-05-26-deleteinstance、`…/rds/…/deletedbinstance` | 版本未显示：`unverified`；StopInstance 等页未抓：`unverified` |
| ossutil | https://www.alibabacloud.com/help/en/oss/developer-reference/rm （语法 `ossutil rm oss://bucket[/prefix] [-r] …`） | 版本未显示：`unverified` |
| odpscmd | MaxCompute 文档页 2026-12-25 不可达（404） | `unverified`（命令取自 issue 样例 `odpscmd -e 'drop table …'`） |
| lark-cli | https://github.com/larksuite/cli README（`lark-cli im +messages-send`） | 版本未显示：`unverified`；`lark-cli im send` 也匹配 |
| espefuse.py / esptool.py | https://docs.espressif.com/projects/esptool/en/latest/esp32/espefuse/burn-efuse-cmd.html、`…/espefuse/index.html`、`…/esptool/basic-commands.html` | 页面为 `latest`，未显示 release 号：`unverified`；文档用连字符（`burn-efuse`、`erase-flash`），规则两种写法都匹配 |
| fastboot | https://source.android.com/docs/core/architecture/bootloader/locking_unlocking （`fastboot flashing lock` / `unlock`） | 版本未显示：`unverified` |
| nrfjprog | https://docs.nordicsemi.com/bundle/nrf5x-downloader/page/UG/nrf5x_downloader.html 未抓取成功 | `unverified` |
| aws iot | https://docs.aws.amazon.com/cli/latest/reference/iot/create-job.html （AWS CLI 2.44.8 命令参考） | 已核对；`delete-*` 页未抓：`unverified` |
| sqlcmd | https://learn.microsoft.com/en-us/sql/tools/sqlcmd/sqlcmd-utility （`-Q "cmdline query"`） | 已核对 |

## 推荐，从不自动启用

- `harness init` 在写 `.harness/project.toml` 后打印 `Rule packs: looks like <标题> (证据, N in this repository): harness auth packs apply <name> adds N rules (M red lines) — asks before …`；
  `harness doctor` 在 Project 段打印同样一行（OK 级，不影响退出码）；`harness auth packs list` 也标出本仓库看起来需要哪个包。
- 证据：`vercel.json`、`wrangler.toml`、`supabase/config.toml`、`firebase.json`、`netlify.toml`、`fly.toml`、`Procfile`、`app.json`、
  `stripe`/`@supabase/supabase-js` 等依赖；`.aliyun/config.json`、`odps_config.ini`、`aliyun`/`odps`/`oss`/`lark` 依赖、CI 里的 `aliyun`/`odpscmd`/`ossutil`/`lark-cli`；
  `*.sql`、`migrations/`、带 `DATABASE_URL=` 的 `.env`、数据库客户端依赖；`platformio.ini`、`sdkconfig`、ESP-IDF `CMakeLists.txt`、
  提到 `espefuse.py`/`esptool.py`/`fastboot`/`nrfjprog`/`aws iot` 的脚本。
- 推荐只读文件、不写任何东西；所有规则已在 `project.toml` 里的包不再推荐。
- 启用只有 `harness auth packs apply <name>`：先过 `commands::human`（Agent 会话退出码 4，不写文件）；以人身份执行时把规则连同
  `# 文档备注` 追加到 `.harness/project.toml`，校验 TOML 可解析，再走 `contract::review`（只收紧，立即生效）；重复执行不重复添加。
  `harness auth packs show <name>` 只打印同样格式的 TOML。

## 红线处理

- `hardware` 的 `espefuse.burn`、`esptool.erase_flash`、`fastboot.lock`、`fastboot.unlock`、`nrfjprog.erase`、`awsiot.delete`
  与 `on-site.copy.data-out` 都带 `level = "red"` 且在红色 `data-loss` 场景（`on-site` 的拷贝在红色 `exposure` 场景）。
- 实测（`test_red_line_request_needs_a_plan_and_a_named_target`）：`fastboot flashing lock` 经 pre-tool hook 生成 `level = "red"`、
  `state = "needs-plan"` 的请求；不写计划不能批准；写计划后不带目标名不能批准；`--always` 被拒绝（"never becomes standing"）；
  带目标名批准一次后不产生 `data-loss` 长期授权。`harness auth grant data-loss --scope hardware-efuse --all-projects` 被拒绝（red line）。
- 这是内置红线机制，规则包只给规则加 `level = "red"`，没有新造机制；人可以照旧用 `policy.toml` 的 `[[reclassify]]` 把某个精确目标移出红线（仍会每次询问）。

## 误拦统计口径

- **离线实测**：四个包全部生效时，57 条开发/只读样例（四包各自的 `dev_allow` 加上 issue 点名的 11 条只读/开发命令）
  全部 `allow`，**误拦 0**；`false_blocks=0`。另外 55 条每条规则的 `allow` 样例全部放行。
- **真实使用**：**未知**（本实验离线，不接触真实仓库与真实会话）。口径：在项目 `.harness/project.toml` 打开 `[audit]`，
  照常工作后用 `harness auth audit --reason unmatched` 看没有规则认识哪些程序、`harness auth audit` 看哪些操作询问过；
  规则包认得的开发/只读命令不会增加询问，若某条规则在不该问的命令上触发，就是误拦，应改该规则的 `unless`。

## 文件

| 文件 | 内容 |
|---|---|
| `rust/data/packs/saas.toml` 等 4 个 | 规则包本体（`[[auth.rule]]` + 文档备注） |
| `rust/data/packs/samples.json` | 每条规则的应询问/应放行样例与各包的开发/只读样例 |
| `rust/src/packs.rs` | 解析、渲染、推荐、apply；单元测试 |
| `experiments/scn-02/tests/test_scn02.py` | 用真实二进制跑全部样例、推荐、人确认启用、红线 |
| `experiments/scn-02/replay.sh` | 一键回放，最后一行可断言 |
| `rust/tests/scn_02.rs` | 接入 `make verify` |
| `docs/auth-packs.md` / `.zh-CN.md` | 规则包、样例、推荐、红线、限制与版本核对说明 |

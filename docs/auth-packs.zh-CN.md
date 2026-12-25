# 场景规则包

[English](auth-packs.md)

不用自己写正则，也能让所在场景的危险操作先询问。harness 自带四个**规则包**——SaaS、国内云、客户现场和硬件——每个包都是可读的 TOML，沿用现有的 `[[auth.rule]]` 格式；每条规则都带一条官方文档备注，并且都有应询问与应放行的样例。

任何包都不会自动启用。`harness init` 和 `harness doctor` 只在仓库看起来需要时**推荐**一个包；由人在自己的终端运行 `harness auth packs apply <name>` 启用，或把 `harness auth packs show <name>` 的输出复制进 `.harness/project.toml`。规则和别的项目绊线一样，写进项目契约。

## 规则包

| 包 | 覆盖 | 规则数 | 红线 |
|---|---|---|---|
| [`saas`](#saas) | Vercel、Cloudflare Workers（Wrangler）、Supabase、Stripe、Netlify、Firebase、Fly、Heroku | 11 | — |
| [`cn-cloud`](#cn-cloud) | 阿里云 CLI（`aliyun`）、MaxCompute（`odpscmd`）、OSS（`ossutil`）、飞书/Lark（`lark-cli`） | 5 | — |
| [`on-site`](#on-site) | 客户数据拷离现场（`scp`、`rsync`）、手跑 SQL（`psql`、`mysql`、`sqlcmd`） | 3 | 1 |
| [`hardware`](#hardware) | eFuse 与 flash（`espefuse.py`、`esptool.py`、`idf.py`）、`fastboot`、`nrfjprog`、AWS IoT | 7 | 6 |

文件在 `rust/data/packs/<name>.toml`，编译进二进制；`rust/data/packs/samples.json` 是测试和实验回放的样例。

### SaaS

| 规则 | 场景 | 在什么之前询问 |
|---|---|---|
| `saas.vercel.prod` | shared-change | `vercel deploy --prod`、`vercel --prod`（`vercel dev`、`vercel build` 不问） |
| `saas.vercel.remove` | data-loss | `vercel remove` / `vercel rm` |
| `saas.wrangler.deploy` | shared-change | `wrangler deploy`（`wrangler dev`、`--dry-run` 不问） |
| `saas.wrangler.delete` | data-loss | `wrangler delete`、`wrangler secret delete`、KV/R2/D1 删除 |
| `saas.supabase.db_reset_remote` | data-loss | `supabase db reset --linked`、`--remote`、`--db-url`、`--project-ref`（不带参数的 `supabase db reset` 只重置本地，放行） |
| `saas.supabase.db_push` | shared-change | `supabase db push`（`--local`、`--dry-run` 不问） |
| `saas.stripe.live` | money | `stripe refunds create --live`、`stripe charges create --live`（不带 `--live` 是沙箱） |
| `saas.netlify.prod` | shared-change | `netlify deploy --prod`（普通 `netlify deploy` 是草稿） |
| `saas.firebase.deploy` | shared-change | `firebase deploy`（`firebase emulators:start` 不问） |
| `saas.fly.deploy` | shared-change | `fly deploy`、`flyctl deploy` |
| `saas.heroku.change` | shared-change | `heroku releases:rollback`、`ps:restart`、`config:set`、`addons:destroy` 等 |

内置策略已覆盖、包里不重复：`heroku apps:destroy` 与 `heroku pg:reset`、`fly apps destroy`（data-loss.cloud-delete）、`terraform apply`（shared-change.infrastructure）。

### cn-cloud

| 规则 | 场景 | 在什么之前询问 |
|---|---|---|
| `cn-cloud.aliyun.delete` | data-loss | `aliyun ecs DeleteInstance`、`aliyun rds DeleteDBInstance`、`aliyun oss rm` / `rb` |
| `cn-cloud.aliyun.stop` | shared-change | `aliyun ecs StopInstance`、`RebootInstance`、`ReplaceSystemDisk` |
| `cn-cloud.odpscmd.destructive` | data-loss | `odpscmd -e 'drop table …'`、`TRUNCATE TABLE`、无过滤 `DELETE` |
| `cn-cloud.ossutil.delete` | data-loss | `ossutil rm oss://bucket/… -r -f`、`ossutil rb` |
| `cn-cloud.lark.message` | external-message | `lark-cli im +messages-send`、`lark-cli im send`（`--dry-run` 不问） |

### on-site

| 规则 | 场景 | 在什么之前询问 |
|---|---|---|
| `on-site.copy.data-out` | exposure，**红线** | `scp customers.csv user@host:/…`、`rsync orders_dump.sql user@host:/…`——数据文件发往另一台机器；从主机拷回来、或拷到 `/tmp` 放行 |
| `on-site.sql.destructive` | data-loss | `psql -c 'DROP TABLE …'`、`mysql -e 'delete from …'`，且主机不是 localhost（本地库属于开发工作） |
| `on-site.sqlcmd.destructive` | data-loss | `sqlcmd -S db.customer.example.com -Q "DELETE FROM …"`（`-S localhost`、`SELECT` 不问） |

内置策略已覆盖：带显式远端主机的破坏性语句（`data-loss.sql-drop-remote`），以及 `mysql -h prod -e 'update …'`（`shared-change.sql-production`）。

### hardware

| 规则 | 场景 | 红线 | 在什么之前询问 |
|---|---|---|---|
| `hardware.espefuse.burn` | data-loss | **是** | `espefuse.py burn_efuse`、`burn_key`、`burn_key_digest`、`burn_block_data`、`burn_bit`、`write_protect_efuse` |
| `hardware.esptool.erase_flash` | data-loss | **是** | `esptool.py erase_flash`、`idf.py erase-flash`、`esptool --erase-all` |
| `hardware.fastboot.lock` | data-loss | **是** | `fastboot flashing lock`、`fastboot oem lock` |
| `hardware.fastboot.unlock` | data-loss | **是** | `fastboot flashing unlock`、`fastboot oem unlock` |
| `hardware.nrfjprog.erase` | data-loss | **是** | `nrfjprog --eraseall`、`--erase`、`-e`、`--recover` |
| `hardware.awsiot.job` | shared-change | — | `aws iot create-job`、`cancel-job`、`delete-job`、`create-ota-update` |
| `hardware.awsiot.delete` | data-loss | **是** | `aws iot delete-thing`、`delete-certificate`、`delete-policy` |

读芯片和刷自己的开发板仍然放行：`espefuse.py summary`、`esptool.py flash_id`、`idf.py build`、`idf.py flash`、`idf.py monitor`、`fastboot devices`、`fastboot getvar all`、`nrfjprog --ids`、`aws iot list-things`。

## 红线

烧 eFuse、擦除 flash、锁或解锁 bootloader、擦除 nRF 设备都**不可恢复**，对应规则在红色 `data-loss` 场景里带 `level = "red"`：

- 每次操作都会询问；批多少次、`harness auth grant` 都不能让它变成长期授权；
- Agent 必须先提交计划（`harness auth plan <id> --impact … --no-rollback …`），人通过点名目标批准（`approve R-… hardware-bootloader`）；
- `approve --always` 被拒绝，项目文件也不能关掉它或把它降成非红线。

这就是内置红线机制（[红线](authorization.zh-CN.md#红线)）；规则包只是给规则加了 `level = "red"`。人仍然可以在 `policy.toml` 里用 `[[reclassify]]` 把某一个精确目标移出红线——那样仍会每次询问，但会记住批准。

## 如何使用规则包

```sh
harness auth packs list                 # 所有包，以及本仓库看起来需要哪个
harness auth packs show saas            # 打印 TOML [[auth.rule]] 条目
harness auth packs apply saas           # 由人在自己的终端执行：写进 project.toml
harness auth check -- vercel --prod     # 显示 ask / allow，不产生任何请求
```

`harness auth packs apply <name>` 对 Agent 会话拒绝（退出码 4），把规则连同每条规则的文档备注作为注释写进 `.harness/project.toml`，并更新已接受的契约。添加绊线只会收紧契约，所以立即生效；之后删除或修改一条规则属于放松，照常询问人（[项目契约](authorization.zh-CN.md#项目契约)）。重复执行不会重复添加。

也可以手动把 `show` 的输出复制进 `.harness/project.toml`，或只挑其中几条规则。

## 推荐，从不自动启用

`harness init` 和 `harness doctor` 读取仓库的文件与依赖（不运行任何东西），说出它看起来像哪个包：

```text
Rule packs: looks like SaaS platforms: Vercel, Cloudflare Workers, Supabase, Stripe, Netlify, Firebase, Fly, Heroku (vercel.json, stripe, 11 in this repository): `harness auth packs apply saas` adds 11 rules — asks before vercel --prod, vercel remove my-app, wrangler deploy. Nothing is enabled until you run the command yourself in your own terminal (`harness auth packs show <name>` prints the rules).
```

看哪些文件：

| 包 | 仓库里的依据 |
|---|---|
| `saas` | `vercel.json`、`wrangler.toml`、`supabase/config.toml`、`firebase.json`、`netlify.toml`、`fly.toml`、`Procfile`、`app.json`，依赖 `stripe`、`@supabase/supabase-js`、`vercel`、`wrangler`、`firebase`、`netlify-cli`、`heroku` |
| `cn-cloud` | `.aliyun/config.json`、`odps_config.ini`，依赖 `aliyun`/`alibabacloud`/`odps`/`maxcompute`/`ossutil`/`oss2`/`lark-cli`/`larksuite`，运行 `aliyun`、`odpscmd`、`ossutil` 或 `lark-cli` 的 CI 工作流 |
| `on-site` | `*.sql`、`*.sqlproj`、`migrations/`，带 `DATABASE_URL=` 或 `mssql://` 的 `.env`，数据库客户端依赖（`pyodbc`、`psycopg`、`mysql2`、`mssql` 等） |
| `hardware` | `platformio.ini`、`sdkconfig`、`partitions.csv`、ESP-IDF 的 `CMakeLists.txt`，提到 `espefuse.py`、`esptool.py`、`fastboot`、`nrfjprog` 或 `aws iot` 的脚本 |

所有规则都已在 `.harness/project.toml` 里的包不会再推荐。没有 `harness auth packs apply`，不会写任何文件、不会添加任何规则。

## 限制

- **规则包是起点，不是锁。** 规则是作用在命令行上的正则，按 shell 的拆法读（在 `;`、`&&`、`|`、`sudo`、`bash -c`、`ssh host '…'`、`xargs` 处拆开）。运行时拼出来的命令、名字看不出用途的脚本、Agent 自己写的程序直接调 API，都看不到——和[它拦不住什么](authorization.zh-CN.md#它拦不住什么)的限制相同。请读一遍规则，并为仓库里的入口脚本补上自己的规则。
- **文档版本在 2026-12-25 核对。** 页面标了版本的（AWS CLI 2.44.8、Supabase CLI v3/v4 的 `--linked`/`--remote`），规则备注里写明；页面没显示版本的，备注写 `unverified`；页面取不到的（odpscmd、nrfjprog、部分 Heroku/Vercel 子命令），备注写 `unverified`，命令取自 issue 的样例和工具公开的语法。
- **误拦是离线统计的**：四个包全部启用时，57 条开发/只读样例 0 误拦。真实使用中的误拦次数没有测；见[统计误拦](#统计误拦)。

## 统计误拦

`experiments/scn-02/` 下的实验用真实二进制在临时 `HARNESS_HOME` 里回放所有样例：

```sh
sh experiments/scn-02/replay.sh
```

最后一行可断言：`scn02-replay-ok tests=9/9 packs=4 rules=26 ask=47 allow=55 dev=57 false_blocks=0`。

真实使用中的诚实口径是项目自己的审计：在 `.harness/project.toml` 打开 `[audit]`，照常工作，用 `harness auth audit --reason unmatched` 看没有规则认识哪些程序，用 `harness auth audit` 看哪些操作询问过。规则包不会对它认得的开发/只读命令增加询问；真实使用里出现误拦，会表现为某条规则在不该问的命令上触发，应在该规则的 `unless` 里修掉。

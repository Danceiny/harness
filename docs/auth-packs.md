# Scenario rule packs

[简体中文](auth-packs.zh-CN.md)

You do not have to write regular expressions to make the dangerous operations of your field ask first.
Four **rule packs** ship with harness — SaaS, China cloud, customer on-site and hardware — each a
readable TOML file of ordinary `[[auth.rule]]` entries with a documentation note on every rule and an
ask and an allow sample for every rule.

Nothing is enabled by itself. `harness init` and `harness doctor` only **recommend** a pack when the
repository looks like it needs one; the human adds it in their own terminal with
`harness auth packs apply <name>`, or copies the output of `harness auth packs show <name>` into
`.harness/project.toml`. The rules live in the project contract like any other project tripwire.

## The packs

| Pack | Covers | Rules | Red lines |
|---|---|---|---|
| [`saas`](#saas) | Vercel, Cloudflare Workers (Wrangler), Supabase, Stripe, Netlify, Firebase, Fly, Heroku | 11 | — |
| [`cn-cloud`](#cn-cloud) | Alibaba Cloud CLI (`aliyun`), MaxCompute (`odpscmd`), OSS (`ossutil`), Lark/Feishu (`lark-cli`) | 5 | — |
| [`on-site`](#on-site) | customer data copied off site (`scp`, `rsync`), hand-run SQL (`psql`, `mysql`, `sqlcmd`) | 3 | 1 |
| [`hardware`](#hardware) | eFuse and flash (`espefuse.py`, `esptool.py`, `idf.py`), `fastboot`, `nrfjprog`, AWS IoT | 7 | 6 |

The files are `rust/data/packs/<name>.toml`, compiled into the binary; `rust/data/packs/samples.json`
holds the samples the tests and the experiment replay.

### SaaS

| Rule | Scenario | Asks before |
|---|---|---|
| `saas.vercel.prod` | shared-change | `vercel deploy --prod`, `vercel --prod` (not `vercel dev`, `vercel build`) |
| `saas.vercel.remove` | data-loss | `vercel remove` / `vercel rm` |
| `saas.wrangler.deploy` | shared-change | `wrangler deploy` (not `wrangler dev`, not `--dry-run`) |
| `saas.wrangler.delete` | data-loss | `wrangler delete`, `wrangler secret delete`, KV/R2/D1 deletes |
| `saas.supabase.db_reset_remote` | data-loss | `supabase db reset --linked`, `--remote`, `--db-url`, `--project-ref` (plain `supabase db reset` is local and allowed) |
| `saas.supabase.db_push` | shared-change | `supabase db push` (not `--local`, not `--dry-run`) |
| `saas.stripe.live` | money | `stripe refunds create --live`, `stripe charges create --live` (without `--live` it is sandbox) |
| `saas.netlify.prod` | shared-change | `netlify deploy --prod` (plain `netlify deploy` is a draft) |
| `saas.firebase.deploy` | shared-change | `firebase deploy` (not `firebase emulators:start`) |
| `saas.fly.deploy` | shared-change | `fly deploy`, `flyctl deploy` |
| `saas.heroku.change` | shared-change | `heroku releases:rollback`, `ps:restart`, `config:set`, `addons:destroy` … |

Already built in, so not repeated in the pack: `heroku apps:destroy` and `heroku pg:reset`,
`fly apps destroy` (data-loss.cloud-delete), `terraform apply` (shared-change.infrastructure).

### cn-cloud

| Rule | Scenario | Asks before |
|---|---|---|
| `cn-cloud.aliyun.delete` | data-loss | `aliyun ecs DeleteInstance`, `aliyun rds DeleteDBInstance`, `aliyun oss rm` / `rb` |
| `cn-cloud.aliyun.stop` | shared-change | `aliyun ecs StopInstance`, `RebootInstance`, `ReplaceSystemDisk` |
| `cn-cloud.odpscmd.destructive` | data-loss | `odpscmd -e 'drop table …'`, `TRUNCATE TABLE`, unfiltered `DELETE` |
| `cn-cloud.ossutil.delete` | data-loss | `ossutil rm oss://bucket/… -r -f`, `ossutil rb` |
| `cn-cloud.lark.message` | external-message | `lark-cli im +messages-send`, `lark-cli im send` (not `--dry-run`) |

### on-site

| Rule | Scenario | Asks before |
|---|---|---|
| `on-site.copy.data-out` | exposure, **red** | `scp customers.csv user@host:/…`, `rsync orders_dump.sql user@host:/…` — a data file going to another machine; `scp` from the host to here, or to `/tmp`, is allowed |
| `on-site.sql.destructive` | data-loss | `psql -c 'DROP TABLE …'`, `mysql -e 'delete from …'` when the host is not localhost (a local database is dev work) |
| `on-site.sqlcmd.destructive` | data-loss | `sqlcmd -S db.customer.example.com -Q "DELETE FROM …"` (not `-S localhost`, not `SELECT`) |

Already built in: a destructive statement sent to a database with an explicit remote host
(`data-loss.sql-drop-remote`), and `mysql -h prod -e 'update …'` (`shared-change.sql-production`).

### hardware

| Rule | Scenario | Red | Asks before |
|---|---|---|---|
| `hardware.espefuse.burn` | data-loss | **yes** | `espefuse.py burn_efuse`, `burn_key`, `burn_key_digest`, `burn_block_data`, `burn_bit`, `write_protect_efuse` |
| `hardware.esptool.erase_flash` | data-loss | **yes** | `esptool.py erase_flash`, `idf.py erase-flash`, `esptool --erase-all` |
| `hardware.fastboot.lock` | data-loss | **yes** | `fastboot flashing lock`, `fastboot oem lock` |
| `hardware.fastboot.unlock` | data-loss | **yes** | `fastboot flashing unlock`, `fastboot oem unlock` |
| `hardware.nrfjprog.erase` | data-loss | **yes** | `nrfjprog --eraseall`, `--erase`, `-e`, `--recover` |
| `hardware.awsiot.job` | shared-change | — | `aws iot create-job`, `cancel-job`, `delete-job`, `create-ota-update` |
| `hardware.awsiot.delete` | data-loss | **yes** | `aws iot delete-thing`, `delete-certificate`, `delete-policy` |

Reading a chip and flashing your own board stay allowed: `espefuse.py summary`,
`esptool.py flash_id`, `idf.py build`, `idf.py flash`, `idf.py monitor`, `fastboot devices`, `fastboot getvar all`,
`nrfjprog --ids`, `aws iot list-things`.

## Red lines

Burning an eFuse, erasing flash, locking or unlocking a bootloader and erasing an nRF device are
**irreversible**, so their rules carry `level = "red"` in the red `data-loss` scenario:

- the action asks every time; no number of approvals and no `harness auth grant` makes it standing;
- the agent must file a plan first (`harness auth plan <id> --impact … --no-rollback …`), and the
  human approves by naming the target (`approve R-… hardware-bootloader`);
- `approve --always` is refused, and the request cannot be switched off or lowered to non-red by a
  project file.

That is the built-in red-line machinery ([red lines](authorization.md#red-lines)); the pack only sets
`level = "red"` on the rule. A human can still take one exact target off the line with
`[[reclassify]]` in `policy.toml`, which still asks every time but remembers approvals.

## How to use a pack

```sh
harness auth packs list                 # the packs, and which this repository looks like it needs
harness auth packs show saas            # print the TOML [[auth.rule]] entries
harness auth packs apply saas           # the human, in their own terminal: add them to project.toml
harness auth check -- vercel --prod     # shows ask / allow without filing anything
```

`harness auth packs apply <name>` is refused for an agent session (exit 4), writes the rules into
`.harness/project.toml` with each rule's note as a comment above it, and updates the accepted
contract. Adding tripwires only tightens the contract, so it takes effect at once; removing or
changing one later is a weakening and asks the human as usual
([the project contract](authorization.md#the-project-contract)). Applying a pack twice adds nothing.

You can also copy the output of `show` into `.harness/project.toml` by hand, or include a subset of
rules.

## Recommendation, never automatic

`harness init` and `harness doctor` read the repository's files and dependencies — never run
anything — and name the pack it looks like:

```text
Rule packs: looks like SaaS platforms: Vercel, Cloudflare Workers, Supabase, Stripe, Netlify, Firebase, Fly, Heroku (vercel.json, stripe, 11 in this repository): `harness auth packs apply saas` adds 11 rules — asks before vercel --prod, vercel remove my-app, wrangler deploy. Nothing is enabled until you run the command yourself in your own terminal (`harness auth packs show <name>` prints the rules).
```

What is looked at:

| Pack | Evidence in the repository |
|---|---|
| `saas` | `vercel.json`, `wrangler.toml`, `supabase/config.toml`, `firebase.json`, `netlify.toml`, `fly.toml`, `Procfile`, `app.json`, dependencies `stripe`, `@supabase/supabase-js`, `vercel`, `wrangler`, `firebase`, `netlify-cli`, `heroku` |
| `cn-cloud` | `.aliyun/config.json`, `odps_config.ini`, `aliyun`/`alibabacloud`/`odps`/`maxcompute`/`ossutil`/`oss2`/`lark-cli`/`larksuite` dependencies, CI workflows running `aliyun`, `odpscmd`, `ossutil` or `lark-cli` |
| `on-site` | `*.sql` files, `*.sqlproj`, `migrations/`, a `.env` with `DATABASE_URL=` or `mssql://`, database client dependencies (`pyodbc`, `psycopg`, `mysql2`, `mssql` …) |
| `hardware` | `platformio.ini`, `sdkconfig`, `partitions.csv`, an ESP-IDF `CMakeLists.txt`, scripts mentioning `espefuse.py`, `esptool.py`, `fastboot`, `nrfjprog` or `aws iot` |

A pack whose rules are all already in `.harness/project.toml` is not suggested again. Nothing is
written and no rule is added without `harness auth packs apply`.

## Limits

- **A pack is a starting point, not a lock.** Rules are regular expressions over the command line,
  read the way a shell runs it (split at `;`, `&&`, `|`, `sudo`, `bash -c`, `ssh host '…'`, `xargs`).
  A command built at run time, a script whose name does not say what it does, or an API call made by
  a program the agent wrote is not seen — the same limits as [what it does not catch](authorization.md#what-it-does-not-catch).
  Read the rules and add your own for the entry points in your repository.
- **Versions were checked against official documentation on 2026-12-25.** Where the page named a
  version (AWS CLI 2.44.8, Supabase CLI v3/v4 `--linked`/`--remote`), the rule's note says so; where
  the page did not show one, the note says `unverified`; where the documentation page could not be
  fetched (odpscmd, nrfjprog, some Heroku/Vercel subcommands), the note says `unverified` and the
  command was taken from the issue's examples and the tools' published syntax.
- **False blocks were measured offline** on 57 dev/read-only samples across the four packs (0 false
  blocks with all four packs in force). A real-usage count was not measured; see
  [Counting false blocks](#counting-false-blocks).

## Counting false blocks

The experiment under `experiments/scn-02/` replays every sample through the real binary in a scratch
`HARNESS_HOME`:

```sh
sh experiments/scn-02/replay.sh
```

Its last line is assertable: `scn02-replay-ok tests=9/9 packs=4 rules=26 ask=47 allow=55 dev=57 false_blocks=0`.

For real usage, the honest measure is the project's own audit: switch `[audit]` on in
`.harness/project.toml`, work normally, and read `harness auth audit --reason unmatched` for programs
no rule knows and `harness auth audit` for what asked. The packs add no question to a dev or
read-only command they recognise; a false block in real use would show as a rule firing on a command
that should have been allowed, and belongs fixed in the rule's `unless`.

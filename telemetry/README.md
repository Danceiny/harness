# Aggregate receiver

The Worker and the private Node service run the same validator and SQL. Both are disabled by default. The Node service binds only to loopback and has no forwarding or public-report route. The samples in this guide are synthetic.

## Test locally

With Node 22.13+ from this directory, run `node --test worker.test.mjs`. The tests exercise the SQL with the built-in SQLite adapter, including deduplication, transaction rollback, quota pressure, private access, small samples, draft review and expiry.

For an isolated enterprise trial, set a fresh local directory and start the receiver.

```sh
export DATABASE="$(mktemp -d)/trial.sqlite"
export COLLECT=on
export ADMIN_TOKEN="$(openssl rand -hex 32)"
node server.mjs
```

Use port 8787 on loopback. In production put a restricted HTTPS reverse proxy in front of this service. Require enterprise access controls for submissions and separate maintainer access to /admin/. Do not forward identity headers. Turn off request logs, tracing, body capture and analytics. Keep the database outside the repository. Supply ADMIN_TOKEN through a secret manager. Configure a separate database and secret for each organization. Test restoration and run cleanup before accepting traffic. The service deliberately uses the same conservative ingestion limits as the Worker.

## Upload protocol

POST /v1/aggregates with Content-Type application/json. Upgrade the receiver before updating clients. Schema 2 adds one bounded integer UTC day (whole days since 1970-01-01, no time of day). Replace the example day with the day the observations were collected. Schema 1 is still accepted without a day and remains attributed to its receipt date. The database schema is unchanged.

```json
{
  "schema": 2,
  "day": 20819,
  "batch": "aabbccddaabbccddaabbccddaabbccdd",
  "rate": 10000,
  "detail_rate": 0,
  "rows": [
    {"feature":"followup","metric":"attempts","dimension":"all","value":"all","count":2}
  ]
}
```

- Generate a random 128-bit batch value for each post and reuse it only on retry. Never derive it from user, session or device data. A receipt stores its SHA-256 digest, a random transaction claim and a UTC day for deduplication through day seven. It has no link to a particular aggregate row.
- Rate is the probability of selecting the entire report, in basis points from 1 to 10000. The conditional detail rate can be zero. The response carries suggestions for subsequent sampling. HTTP 400 means malformed data, 429 means stop for the UTC day, 503 means unavailable. Do not retry indefinitely.
- Maximum 64 KiB and 256 unique counters per post. Counts range from 1 to 1,000,000. See [fixed features and metrics](registry.json). One feature can have base counters and optional diagnostics. Send at most one extra dimension per post. Supported host values are codex, claude, opencode, orca, cli, desktop and other. OS values are macos, linux, windows and other. Version values are 0.2 and other.
- Schema 2 uses the observation day, feature, dimension and category. Reject future days, days before organization/trial launch and days older than seven UTC days. Budgets and deduplication still use receipt dates. Each schema 2 group gains one receiver-only delay count (delay_0d, delay_1d or delay_2_7d). Subtract their sum from reports for the number of legacy contributions. Operation, mission and quality features are aggregate-only.
- Never sum diagnostics into base totals. Base counters named estimate_* accumulate observations divided by reported sampling probability. They cannot correct opt-in bias, dropped batches, forged reports or unavailable host receipts. The visible rates are unweighted sample rates. Reports and retry receipts do not establish distinct users. Treat public traffic as untrusted and investigate anomalies before release.

## Official rollout checklist

Use a separate free Workers account, a fresh automatic-location D1 primary with replication off, and an isolated copy of [the disabled configuration](wrangler.toml). Set the database binding, initialize [the schema](schema.sql) in the selected database, and install ADMIN_TOKEN as a Worker secret with at least 32 random characters. Do not commit secrets. Validate a staged deployment with synthetic traffic and anonymous and authorized requests. Test the scheduled handler before enabling the collection route. Keep PUBLIC_MONTHS disabled until review is operational.

Confirm actual network processing locations, access policies, legal disclosures, backup windows and applicable transfer conditions. Workers can receive IP and transport metadata. Disabling Worker observability does not guarantee the infrastructure provider or a proxy stores no logs. Check all ingress and export settings independently. Preserve official opt-in only after privacy and budget verification. Never route failed enterprise submissions to official infrastructure.

The Worker reserves 80,000 estimated daily writes, including a conservative allowance per batch for deduplication and cleanup. The estimate excludes some scheduled jobs, external reads, invalid traffic and other account use. It is **not a billing cap**. Monitor real rows read and written, requests and CPU on a dedicated free account. Use the free quotas as the last stop and never upgrade automatically. Delayed guidance cannot control a sudden spike. For an emergency stop set COLLECT to off and remove ingestion routing.

## Review and retention

The daily job runs at 00:15 UTC. It expires daily totals after 90 calendar days and completed months after 24 months. From the eighth UTC day of the following month it creates a private draft, after the seven-day late-arrival window. Keep approved publications immutable. Monitor job failures and replay missed monthly work before the source days expire. After restoring a backup run cleanup before serving data. Backups may retain prior states beyond the live window.

Send the maintainer bearer token in Authorization only, over HTTPS. Never embed tokens in URLs. The private HTML report at GET /admin/report shows up to 500 recent day/month groups. GET /admin/drafts returns monthly bodies and digests. A reviewer checks participation, sample bias, concentration, reporting gaps, abuse and whether comparison with previous releases could reveal activity. If confidence is insufficient, withhold the month.

Public candidates include rounded observed command success percentages only for groups with at least 100 reporting contributions, at least 100 attempts and 20 each of success and failure. These thresholds are screening rules, not proof of anonymity. With PUBLIC_MONTHS on, POST /admin/approve with the reviewed month and digest as a JSON object. A mismatch returns 409. Only approved snapshots appear on GET /. Disable PUBLIC_MONTHS to withdraw the public surface. Published copies outside the service cannot be recalled.

## Continuous private organization collection

Use an isolated Worker and D1 database for each organization. Set ORGANIZATION to on, TRIAL and PUBLIC_MONTHS to off, AGGREGATE_ONLY to on and ORG_START to the agreed launch timestamp in Unix seconds. Store two independently generated 64-hex-character secrets under INGEST_KEY and ADMIN_TOKEN. Distribute only the write credential to participating clients. A shared write credential permits submissions and cannot prove identity or membership. Rotate it when access changes. Keep the admin credential outside the member configuration.

The Worker requires a bearer write credential for POST /v1/aggregates. Set COLLECT to on when ready. Before ORG_START, submissions are refused. After that instant the service continues until disabled. Organization mode takes precedence over legacy trial settings. With AGGREGATE_ONLY enabled, any extra dimension rejects the entire batch and the receipt asks for zero details. Set COLLECT to off to stop submissions while retaining private report access. The public overview, monthly drafts and approval routes remain inaccessible in organization mode.

Use the admin bearer credential for GET /admin/report (HTML) and GET /admin/summary (JSON). The summary returns two independent, potentially overlapping windows, first_30_days and rolling_30_days. Never add them together.

- The first window starts on the UTC date containing ORG_START. It closes at midnight UTC after the thirtieth calendar date. The rolling window includes today and up to 29 prior UTC dates since launch. The first and current dates may be partial. A closed window can still receive delayed observations until settled becomes true after seven more UTC days.
- Each window includes dates, elapsed_days, a closed flag, status, days_with_data, missing_days and per-feature reports and observed counts. A date with no base observations is a reporting gap. Future dates do not count as gaps. Scheduled and expired windows omit counts. Reports per feature cannot be summed to determine people or devices.
- Only daily all/all observations contribute. Monthly rows, breakdowns and sampling estimates are excluded. Save the first summary after the window closes and before the 90-day daily retention limit. Once any source day expires, that window is marked expired. Long-running collection does not extend data retention.

## Automatic delivery evidence

The ordinary close and review paths contribute to the existing private aggregate channel. The delivery family has six counters. `closures` counts every observed close, including tasks without evidence. `with_checks` counts closes with at least one indexed check. `checks` and `failed_checks` count captured runs and nonzero exits, including interrupted attempts. `recovered_commands` counts distinct commands per close with a failure followed by success. `reviews` counts ordinary reviews that present check records, including repeat views. These counters measure activity. Establish recipient acceptance and human effort separately.

No task ID, command text, evidence reference or diagnostic breakdown is sent for these counters. Existing off, local, managed policy and voluntary consent settings still apply. Voluntary uploads require the extended agreement. Deploy the registry and receiver before rolling out the clients. Delivery and its operation counts travel separately so an older receiver rejecting them with HTTP 400 delays only that batch. The client retries after one day within the original seven-day window.

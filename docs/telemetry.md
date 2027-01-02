# Optional aggregate diagnostics

[简体中文](telemetry.zh-CN.md)

New and upgraded personal installations start off. At a supported interactive setup or overview command, press Enter to decline. Scripts and recognized agent sessions do not receive the prompt. Only choose local collection on a machine where you want it. A trusted [managed policy](telemetry-policy.md) can require internal reporting. Review the effective policy before using a managed machine for personal projects.

- Check the current scope with `harness telemetry status`. A destination is not proof of delivery.
- Choose `harness telemetry local` for local counters or `harness telemetry preview` to inspect them and any pending uploads.
- Use `harness telemetry enable` in a human terminal to choose an available destination. Community uploads require a separate project choice. A managed internal service needs HTTPS and the system curl executable.
- Use `harness telemetry disable` to stop voluntary uploads and keep local counting. Pending reports are discarded. An in-flight request may already have left the machine. Resuming starts a new reporting window.
- Use `harness telemetry off` to stop voluntary collection and clear local counters or `harness telemetry purge` to reset even a damaged local file. Both remember the off preference for this scope.

## What is measured

Command families report completed attempts, exit status class and duration buckets. A successful process exit does not establish a successful business outcome. [Follow-up measurements](telemetry-followup.md) use separate counters. Help, invalid input, settings and processes that never finish are not general usage samples. The [registry](../telemetry/registry.json) limits labels. Do not send argv, messages, filenames or persistent identifiers.

Local state is stored in the machine home's telemetry directory, separated by policy. After the UTC day changes, the next activity can schedule delivery of sampled aggregates. Reports expire after seven days on rotation. A random batch key suppresses retries. One optional breakdown uses coarse host, platform or release series. Repeat use on days 1–7 and 1–30 is evaluated locally when the client runs after each window. Missing clients are unobserved. Never interpret reports as unique people. Lock contention, offline clients and sampling can reduce coverage.

## Privacy and operations

The network recipient may see IP addresses. Aggregation alone does not guarantee anonymity. A merged contribution cannot be isolated for deletion. Daily totals are retained for 90 days, monthly totals for 24 months. Recovery copies and infrastructure logs require separate review. Official service plans use global Cloudflare processing and automatic D1 placement. Community sharing is voluntary and limited to a selected checkout. See the [operator guide](../telemetry/README.md) for limits, monthly review and recovery.

## Streaming lookups

The stream checks consent at startup. Restart it after changing telemetry settings to resume counting. Lookups enqueue only fixed counters without waiting for disk. A background writer combines up to 128 samples or 25 ms of work, checks policy and consent again and drains on EOF. Preview may briefly lag. A full queue (512 samples), lock contention or abrupt termination can lose counts. A change of consent invalidates queued samples.

## Organization telemetry

In a GitHub organization checkout, run `harness telemetry enable` from your own terminal. Type `team` to check membership with GitHub CLI. Review the displayed destination and type `send` to join. The first interactive overview also offers this choice. Enter declines. No device administrator or Cloudflare client is required. Your login must have active membership and read access to the private configuration.

In that checkout use `harness telemetry status` to check the organization, destination and last acknowledged batch. `harness telemetry disable` drops queued uploads for this organization and keeps local statistics. `harness telemetry off` also clears that scope's counters. Restart running streams after changes. Organization consent lasts until withdrawn. The first and rolling 30-day reports do not set an end date. Existing data retention still applies.

Only a single plain github.com origin is recognized. The owner is a hint, not proof of membership. Ambiguous remotes and unsupported checkout layouts do not activate organization uploads. Other organizations need separate consent. Managed rules take precedence. A sender checks active membership and private repository access again before each upload. A changed endpoint requires renewed consent. GitHub can observe the configuration requests. No GitHub identity goes in the aggregate payload.

Use the organization’s existing private .github-private repository. Only members allowed to read all its content should receive access. Restrict write access to trusted maintainers because they can replace release assets. Clients through v0.2.25 require the legacy private harness-organization repository. New clients also check that legacy location if GitHub CLI cannot retrieve the primary repository metadata. An invalid response, a public repository or a missing release in a visible primary repository stops enrollment and upload. Keep both destinations identical during migration. Revoke access in both locations when offboarding. Publish a private release tagged harness-telemetry with an asset named telemetry.json. Set org to the lowercase organization login, endpoint to the private receiver HTTPS URL ending in /v1/aggregates, ingest_key to the 64 hexadecimal character write-only key, initial_rate to 10000 and aggregate_only to true. Never include an administrator credential. Members can read and copy the shared write key. Rotate it when membership changes. A submission does not prove who sent it. See [receiver configuration](../telemetry/README.md).

Before joining, run `harness telemetry check` in your own terminal to check GitHub access and review the destination without submitting statistics. Use `harness telemetry organizations` to list saved organization settings offline, or `harness telemetry disconnect` from any directory to stop all voluntary team uploads and discard their queued reports. Local counts remain. Mandatory device policies are unchanged.

Enrolled organizations can send eligible aggregates immediately with `harness telemetry send-now`. Pending batches take priority. Early delivery of today’s counters requires full core sampling, preserves local totals and respects retry delays.

## Extended counters and review

Choose once per destination. Future metrics in a selected category inherit the choice across upgrades. Sharing defaults to off. For an organization enter `team` and check the destination first. Enter `send` for all listed categories or `send basic,operations` for just those two. Change via `harness telemetry enable`. Enter preserves prior sharing. Stop sending with `harness telemetry disable` to retain local counters.

|Category|Scope|
|---|---|
|basic|Command totals, timing, cache, repeat use and permitted coarse environment details. Required for sending|
|operations|Individual operations, request results and diagnostic failures|
|mission|Tasks, acceptance, delivery checks, approvals, feedback and token bands|
|surfaces|Desktop, Orca and plugin actions|
|business|Declared ideas, deliveries, trials, sales and applied feedback|
|effort|Reported human time bands|

Basic agreements stay basic. Earlier extended agreements retain operations and task counts without newly declared feedback. Full agreements continue unchanged. Older partial grants get one optional review in a human terminal. Off, declined, local-only and automated sessions receive no migration question. Narrowing filters queued rows. Expanding never backfills local history. A narrower organization limit takes effect at the next successful profile check. Widening it again requires explicit renewal. Verification failure prevents sending.

Inspect consent_categories, effective_categories and the last known category_limit with `harness telemetry status`. See [administrator limits](../telemetry/category-policy.md). The coverage denominator is deduplicated batches accepted since the collector upgrade. Missing signals can reflect inactivity, consent, sampling or batch splitting. Never interpret them as a member participation rate.

Operations use fixed names without arguments. Extended counts include UTC observation day, request outcomes, approvals, handoff checks, joint task scores, decision counts and coarse token bands for explicit task usage reports. No extra transcript reads are required. Decision and nudge counts cannot measure actual hours. Token bands count reports and cannot reconstruct a bill. Legacy batches use receipt dates. New batches allow seven days of late delivery.

Check missing data, delays and sampling before comparing completed weeks and months. Process exits, request results, visible answers and qualified deliveries have separate meanings. Queue loss counts messages and lock loss counts batches. Abrupt exits and failed final writes can hide loss. Never rank individuals. Operation and feature views overlap.

### Surface actions and declared outcomes

Desktop, Orca and plugin actions count separately from commands. Handler success does not establish task completion. Small samples are hidden.

A person or authorized local integration may record one observed event with `harness telemetry outcome --kind trial`. Use only the fixed values below. No customer IDs, transaction amounts, project labels, durations or free text are accepted as values. As with other counters, recording is best effort and inactive when telemetry is off. The source must check evidence and deduplicate before reporting. Do not retry an ambiguous submission.

- Record each observed milestone once with `idea`, `delivered`, `trial`, `sale` or `feedback_applied`. They are independent event counts and cannot establish customer conversion.
- Record explicit reactions with `helpful` or `unhelpful`. Seven days after delivery report exactly one of `stable_7d` or `rework_7d` if the full period is known. Missing feedback and unobserved days are unknown.
- Record measured human effort per delivery in whole minutes using `human_0m`, `human_1_15m`, `human_16_60m` or `human_gt_60m`. Missing effort is never zero.

Autonomy indicators use scored closures from clients that support the indicator. The numerator requires all four delivery checks and either no nudges or no decisions, measured separately. Necessary approvals remain part of proper delivery.

## Connect without an installer

Run `harness telemetry enable --all` in an organization checkout. Confirm the destination with y on first connection. A connected team uses its pinned endpoint. Desktop and Orca offer these actions in Share statistics. Agent sessions hand off to a human terminal.

For one Git checkout, run `harness telemetry project` and enter a connected organization or choose `harness telemetry project --to community`. Confirm the recipient. A different clone needs its own choice. Team changes can suspend the project route. A recipient change starts a fresh queue. Check `harness telemetry status` and stop with `harness telemetry disable`.

[Community reports](https://harness-telemetry.harness-community.workers.dev/) are operated by Danceiny (use the privacy email on the linked dashboard). Only reviewed monthly aggregates are public. Cloudflare processes requests globally. Network providers may see IPs. No checkout names, paths, or persistent user identifiers are sent. Daily totals last 90 days and monthly totals 24 months. Merged contributions cannot be removed individually.

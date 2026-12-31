# Optional aggregate diagnostics

[简体中文](telemetry.zh-CN.md)

New and upgraded personal installations start off. At a supported interactive setup or overview command, press Enter to decline. Scripts and recognized agent sessions do not receive the prompt. Only choose local collection on a machine where you want it. A trusted [managed policy](telemetry-policy.md) can require internal reporting. Review the effective policy before using a managed machine for personal projects.

- Check the current scope with `harness telemetry status`. A destination is not proof of delivery.
- Choose `harness telemetry local` for local counters or `harness telemetry preview` to inspect them and any pending uploads.
- Use `harness telemetry enable` in a human terminal to choose an available destination. This build has no official destination. A managed internal service needs HTTPS and the system curl executable.
- Use `harness telemetry disable` to stop voluntary uploads and keep local counting. Pending reports are discarded. An in-flight request may already have left the machine. Resuming starts a new reporting window.
- Use `harness telemetry off` to stop voluntary collection and clear local counters or `harness telemetry purge` to reset even a damaged local file. Both remember the off preference for this scope.

## What is measured

Command families report completed attempts, exit status class and duration buckets. A successful process exit does not establish a successful business outcome. [Follow-up measurements](telemetry-followup.md) use separate counters. Help, invalid input, settings and processes that never finish are not general usage samples. The [registry](../telemetry/registry.json) limits labels. Do not send argv, messages, filenames or persistent identifiers.

Local state is stored in the machine home's telemetry directory, separated by policy. After the UTC day changes, the next activity can schedule delivery of sampled aggregates. Reports expire after seven days on rotation. A random batch key suppresses retries. One optional breakdown uses coarse host, platform or release series. Repeat use on days 1–7 and 1–30 is evaluated locally when the client runs after each window. Missing clients are unobserved. Never interpret reports as unique people. Lock contention, offline clients and sampling can reduce coverage.

## Privacy and operations

The network recipient may see IP addresses. Aggregation alone does not guarantee anonymity. A merged contribution cannot be isolated for deletion. Daily totals are retained for 90 days, monthly totals for 24 months. Recovery copies and infrastructure logs require separate review. Official service plans use global Cloudflare processing and automatic D1 placement. Do not enable official collection until cost, access, transfer and privacy review are complete. See the [operator guide](../telemetry/README.md) for limits, monthly review and recovery.

## Streaming lookups

The stream checks consent at startup. Restart it after changing telemetry settings to resume counting. Lookups enqueue only fixed counters without waiting for disk. A background writer combines up to 128 samples or 25 ms of work, checks policy and consent again and drains on EOF. Preview may briefly lag. A full queue (512 samples), lock contention or abrupt termination can lose counts. A change of consent invalidates queued samples.

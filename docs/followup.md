# Quick follow-ups

[简体中文](followup.zh-CN.md)

For repeated requests, start one `harness followup stream` process per engineer and project. Send one local request per line, including `hint` (host, session, task, text). Read ok and result or error per line. Close stdin to exit. Restart when identity or project changes.

Use `harness followup request` in an initialized project. Send one JSON object on standard input per call. Each line below is a separate request. Use non-sensitive facts you are allowed to store locally. Keep restricted material in its source system.

```json
{"op":"record","env":"uat","id":"latency","version":"v1","observed":1798400000,"detail":"P99 420 ms","evidence":"perf-run-37"}
{"op":"bind","host":"demo","session":"A","task":"release","answer":"a1","items":[{"claim":"P99 > 300 ms","facts":[{"env":"uat","id":"latency","version":"v1"}]}]}
{"op":"expand","host":"demo","session":"A","position":1}
{"op":"expand","task":"release","answer":"a1","position":1}
{"op":"lookup","env":"uat","id":"latency"}
{"op":"ask","intent":"current","host":"demo","session":"A","position":1,"question":"q","revision":1,"source":"latency"}
```

When binding an item, set its optional source for a current check and complete_source for a full decision check. With an adapter, “现在呢” can refresh a single bound item and “第二项现在怎么样” targets the original second item. A task mismatch or ambiguous question needs clarification.

## Read the original evidence

Record facts as work proceeds. Use an immutable version and an observation time in Unix seconds. Bind every claim to the displayed position and the precise fact versions. A session resolves the most recent bound answer. A task and answer ID resolve an earlier one. A project lookup returns the most recently observed version for that environment, unless a version is supplied. All three return historical observations. A newer observation marks affected claims as superseded.

Local recorded checks contribute exit, timeout and revision metadata. A stop hook can bind top-level list items when every item cites a local evidence ID on its line. A prompt hook can then expand a single ordinal such as “item 2”. Other hosts and formats need explicit bindings. An evidence reference does not guarantee the underlying log is still available.

## Refresh and deliver

Use the history intent for an explanation. For current status, send a stable question ID and an increasing revision to the [worker](followup-worker.md). A decision requires a complete_source identifier whose adapter rechecks all prerequisites, including newly added blockers. The immediate result is always unverified. A missing adapter leaves a pending job. Never report it as sent.

See [team access](followup-team.md) and [host acceptance](followup-hosts.md). A local lookup time excludes model generation and display latency.

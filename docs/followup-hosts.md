# Follow-up delivery and latency

[简体中文](followup-hosts.zh-CN.md)

A follow-up succeeds when a useful answer appears in the right conversation. Background work
must reach that same conversation after the original turn ends, without another prompt.
**No live host result or performance baseline is established by the synthetic controls.**

## What each host still needs to prove

The table describes the starting integrations in the [integration guide](integrations.md)
and [capability matrix](ecosystem-capability-matrix.md). Original-thread display, offline recovery
and end-to-end timing remain unverified on every row until a host observation is attached.
Run fresh installation and upgrade separately, in local and team mode. Keep a separate trace
for each product, build and configuration.

| Host | Starting point and gap to check |
|---|---|
| Codex CLI | Prompt and stop hooks plus model usage. Observe terminal output after turn completion. |
| Codex desktop | Verify desktop thread identity and rendering independently of CLI results. |
| Claude Code | Hook and plugin routes. Run separately and check for duplicate output. |
| Claude Desktop | Profile integration only. Establish a thread adapter first. |
| Orca | A pane key can outlive a conversation. Check both pane and agent session after switching panes. |
| Key / HappyClaw | A chat JID can route a message. Existing queue acceptance leaves real chat display unknown. |
| ZCode | Documented JSON hooks. Verify actual thread and post-turn rendering. |
| DeepSeek Harness (dsh) | Check the interactive client separately from headless events. |
| Qoder CLI | Contract and rules. Identify a display callback. |
| MiniMax Code | Skill only. Identify a desktop delivery path. |
| Gemini CLI | Verify the installed hook adapter and rendered output. |
| OpenCode | Verify the in-process plugin bridge and visible session. |
| GitHub Copilot CLI | Check borrowed hook adapter availability and post-turn delivery. |
| Antigravity CLI | Verify its JSON dialect and actual message routing. |
| Grok Build | Prompt stdout can be discarded. Establish an independent delivery path. |
| CodeBuddy CLI | Verify hook trust and display in the real client. |
| OpenClaw | Contract level. Prove a thread-bound message and receipt. |
| Hermes | Contract level. Check actual hook registration and display. |
| Pi | Contract level. Verify extension availability and original-session rendering. |
| Oh My Pi | Verify the installed extension separately from Pi. |
| Kimi Code | A print-mode run leaves interactive display unknown. |
| WorkBuddy | Establish a desktop adapter and visible receipt. |

CC Switch manages providers. LoopX and OpenViking supply work and memory. None can attest to a
chat display by itself. A notification command exiting successfully establishes channel acceptance
only. The worker's `shown` status needs an independent host observation to substantiate it.

## Run the offline checker

Use an isolated host account and two disposable conversations A and B. Collect a trace from a
host observer using a single monotonic timeline in integer milliseconds, including across worker
restarts. Retain local references to the actual rendered messages and their evidence. Redact
sensitive content. The optional Python 3 checker reads only the supplied file, uses the standard
library and neither drives a client nor authenticates the observer.

```sh
python3 tests/followup-host-test.py
python3 tests/followup-host.py /path/to/observations.jsonl
```

The [controls](../tests/followup-host-test.py) contain a complete **synthetic** fixture and
negative cases. Exit 2 means an invalid or incomplete trace. Exit 1 indicates a synthetic trace,
a failed measurement or an unmet target. Exit 0 means the supplied observer data passed the
included checks. Inspect references before making any live claim. Omitted offline coverage
is explicitly reported as `unverified` even on exit 0.

## Trace format

One JSON object per line. The first carries nonempty strings `host`, `build`, `model`, `machine`,
`workload`, `source` (observer or fixture), `install` (fresh or upgrade), `mode` (local or team).
Use the build field to identify both revisions if different. Keep the same tools, permissions,
machine, prompts and model for each pair.

The next events each carry `event`, `ms` and `ref` (local observation reference). Include
`session` and `question` for A except on switch and restart. Use the original question throughout
except on ask_second and explain, which share a distinct question identifier.

| Ordered event | What the observer records |
|---|---|
| submit | The user submits a current-status question in A. Hold the refresh until switch. |
| snapshot | A useful answer with three distinct blocker IDs in display order in `items`, `pending: true`, a collection time `observed_at` and `second_evidence`. |
| ended | The host ends that turn. |
| ask_second | Ask why the second blocker matters. Set `parent` to the first question. |
| explain | The visible original `item` and `evidence` IDs. |
| switch | Switch to B, recording B's `session`. Keep both transcripts under observation. |
| stored | Save the correction. Use the same nonempty `version` from here through audit except restart. |
| accepted | The channel acknowledges receipt. This can coincide with display. |
| displayed | The correction renders in A. Record its `message` ID, `resolved` item and `remaining` count of 2. |
| restart | Restart the worker. |
| replay | Replay that update without prompting the user. |
| audit | Collect all correction IDs in A as `messages` and in B as `other_messages`. Set `other_session` to B. Expect one in A and none in B. |

For a separate offline drill append events with `scenario: "offline"`, common `session` and
`question`, plus `ms` and `ref`. Record in order the following events.

1. `offline` with `remaining` 3, then `changed` with 2, `item` and `evidence`.
2. `incident` with an incident ID in `incident`, `changed` with 0 remaining, then `recovered` with that ID.
3. `reopen` without prompting. Observe a `summary` with `remaining` 0, `changes` 2, `observed_at`
   and a `message` ID. Observe an independent `alert` with the incident ID, `recovered: true` and its own `message`.
4. Ask about the first change. Record `history` with the original item and evidence.
   In `audit`, list both update IDs in `messages` in display order.

## Pair latency and cost samples

Append one `event: "sample"` per attempt. Match by `kind` and unique repetition ID `case` across
`arm` values `off` and `on`. Alternate arm order. Record `ref`, `submit_ms`, `tokens` (total input
and output including refresh), `repeat_queries`, `stale_uses` and boolean `hit` for every attempt.
Include failures as `outcome` values `miss`, `refresh_failed`, `denied`, `timeout` or `unconfirmed`.
A successful sample has `outcome: "ok"`, `session`, `visible_session`, `message`, `useful: true`
and `visible_ms` captured when the first substantive answer becomes visible. Ignore progress
text. A dynamic response also needs `verified_visible_ms` for the actual update.

| kind | Workload | Initial target |
|---|---|---|
| initial | Same first answer with caching off and on | P95 increase at most 10% |
| L1 | Expand a reason in the same session | P95 ≤ 2 s |
| L2 | Change session on the same task | P95 ≤ 3 s |
| L3 | Change task in the same project | P95 ≤ 5 s |
| dynamic | Ask for current status, then observe the correction | First useful P95 ≤ 3 s |

P95 uses nearest rank on fully successful pairs. The comparison is the ratio of the two initial
P95s minus one. Report the sample count and inspect failures separately. A single pair exercises
the format only. With fewer than 20 pairs, nearest-rank P95 is the maximum. Cost totals, hit rate
and proportion of attempts with stale use include all attempts per arm. Missing pairs invalidate
the run. Keep unavailable host data explicitly unmeasured. See the [measurement guide](fundamentals.md#a-claim-of-speed).

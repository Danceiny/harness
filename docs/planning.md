# One plan across sessions

[简体中文](planning.zh-CN.md)

Use a formal plan when a decision changes what another session should do. For a spelling fix, a direct answer usually suffices. For a retry rule, show the exit conditions and test a receipt arriving during backoff. If the user asks only for a plan, keep implementation separate.

Initialized projects suggest planning by default. To hide the guidance, set this in `.harness/project.toml`.

```toml
[planning]
enabled = false
```

An explicit save registers the task even with guidance disabled. **Registration makes independent review a condition of closing that task.** Check the adapter setup first. Turning off guidance leaves registered plans in force. A pre-tool hook can hold recognized implementation actions while the plan needs review. It still allows plan commands and selected read-only checks. This protection depends on the host sending those events.

Record a sanitized summary with `--note` when triaging a decision or change. Missing summaries block review. Personal notes and withdrawn corrections stay out.

## Read, revise and hand off

Use the same engineer home, checkout and full task ID in both hosts. In Codex or Claude Code, display the Markdown in a native preview or print it in the terminal. Use a table for comparisons and text for a diagram the host cannot render. Native panel binding and real cross-host results require separate client tests.

```sh
harness plan show --task "$task" --json
harness plan save --task "$task" --base new --stdin --reason "Retry timing changes the next action" < draft.md
harness plan show --task "$task"
```

The first read creates nothing. Edit a buffer containing only the `markdown` field. Keep the read-only `PLAN.md` in the task directory intact. The generated acceptance footer follows task state and does not change the revision. Submit nonblank UTF-8 Markdown up to 64 KiB, without the footer or NUL.

Use `rev` and `requirements` from the read that your edits used. Saving a changed registered plan reopens attested acceptance items. With the adapter configured below, record the actual author run for those exact bytes, including the final newline. Set `author` to the resulting evidence ID. Replace the example path and model in both configuration and command.

```sh
harness prove --task "$task" -- /opt/plan-adapter author "$task" writer-v1
harness plan save --task "$task" --base "$rev" --requirements "$requirements" --author-evidence "$author" --stdin < draft.md
harness plan show --task "$task" --json
```

Take the **new** `rev` for review. Only the explicit review command starts reviewer calls. A matching verdict is reused.

```sh
harness plan review --task "$task" --rev "$rev"
harness plan check --task "$task" --json
```

| Result | Next action |
|---|---|
| `absent` or `reviewed` | Check exits 0 for both. Require `reviewed` when a plan is expected. Verify acceptance and authorization separately. |
| `draft`, `revise`, `stale`, `invalid` | Check exits 2. Inspect `next`, findings and open criteria. Update affected decisions, diagrams and tests. Supply current author evidence and review again. Imported bundles omit local review and author receipts. |
| Save conflict | Exit 2 preserves the proposal separately. Compare it with the latest body and submit a reconciled revision. Use `--recover` only for a file/index mismatch after comparing `.PLAN.previous`, the observed file and the proposal. |
| Read or adapter error | Inspect the error and recorded run. Keep the draft. An adapter exit of 75 or a 120-second timeout gets one retry. |

### Formats and migration

`PLAN.md` and the task's `plan` index carry a format. This binary reads **v1** and writes v1 on every save. Plans written by harness 0.2.18–0.2.20 have an untagged progress footer and no `format` key in the index; they are read as v0 with the same layout, shown and repaired normally, and upgraded to v1 on the next save. `.PLAN.previous` is copied across that upgrade for comparison.

A plan with an unknown footer tag or index `format` (for example v2 from a newer harness) is **refused by name** and nothing is overwritten; a footer that names a format this harness does not read is never guessed. A torn footer (interrupted write) is the existing `conflict` case: the observed bytes are kept and repaired with `--recover`.

Existing tasks opened before formal plans existed need no migration: they keep loading with no `plan` index and no `plan_cases`, report `absent`, and are opted in only by an explicit `plan save`. The same holds after `harness task export`/`task import`: a bundle from 0.2.18–0.2.20 imports as v0 and is written as v1. Review receipts saved before the format was versioned are **not** reused: a plan with such a receipt reports `invalid` until reviewed again, and a saved `revise` without the current format is not treated as current. The adapter protocol, request and receipt fields are unchanged.

## Correction, handoff and replay across hosts

Each host uses a fresh session against the same engineer home and checkout. A registration, a save made by one host, a decision recorded from the human's message, and a checkpoint are observed by the next host without any private handoff channel:

- A plan registered by one host makes the other host's pre-tool hook refuse recognized implementation until `plan check` finds it `reviewed`; the refusal is the same in both directions.
- A human correction triaged as `change` or `decision` enters the requirements fingerprint. Until it has a non-sensitive `--note`, review is refused; saving a plan against the changed fingerprint leaves the other host seeing `stale` and its hook refusing, until the plan is updated with the new decision and reviewed again.
- `.PLAN.previous` keeps the body it replaced; a torn `.PLAN`, a missing review evidence record, or missing author evidence is refused for both hosts and repaired through the documented commands, never silently approved.

## Held-out evaluation and rollout

The paired evaluator in [experiments/plan-quality](../experiments/plan-quality/README.md) reports `insufficient` (never a pass) when a held-out run lacks live readers, a valid live Grok Build reference, or traces that declare `provenance: "live"`. The 12 public cases are calibration only. **No rollout is based on fixtures**; a rollout requires both hosts passing a live held-out trial.

## Test what a reader actually understood

For important exceptions, freeze contrasting questions from the requirements before drafting. Add one or more cases on save.

```sh
harness plan save --base "$rev" --requirements "$requirements" --stdin --author-evidence "$author" --case 'yes=One item remains. May it use the task wait?' --case 'no=May two items share that wait?' < draft.md
```

Omit the cases to retain them. To replace the set, supply the current requirements fingerprint and the full set of 1–16 questions. A change reopens review even for identical Markdown. Keep cases non-sensitive and separate from any held-out evaluation.

The first reader gets only the draft, the author's question and the ordered `questions` without the answer key. In addition to `answer`, return an `answers` array in order. Each entry has a `decision` of `yes`, `no` or `unclear` and a verbatim `quote` from the draft of at least four characters. Missing answers, disagreements and unsupported quotes prevent approval even if the second reading votes to pass. Inspect `review.model_verdict`, `review.answers` and `review.findings`. Literal matching cannot establish that a quote entails the answer. Independent review and execution tests still apply.

## Trusted adapter protocol

Install a trusted executable outside the repository. In [engineer.toml](configuration.md#engineertoml) use two distinct, explicit model IDs and a single absolute executable path per runner. No extra arguments or group/world write permission. The example names are placeholders. The operator supplies the adapter and controls permission to send data or incur charges.

```toml
[tiers.plan-author]
agent = "adapter"
model = "writer-v1"

[tiers.plan-review]
agent = "adapter"
model = "judge-v1"

[runners.adapter]
command = ["/opt/plan-adapter"]
```

The adapter must verify provider records and enforce isolation. Its entire successful output must be one JSON object up to 64 KiB with the actual `model`, `session` and provider `run` IDs. Each phase needs a distinct session and run.

| Arguments after the executable | Request and additional response fields |
|---|---|
| `author TASK MODEL` | Look up the original writer output by task. Return `markdown_sha256` of the authored bytes and a concrete `question` that tests the decision. |
| `read TASK MODEL SHA256` | Verify the digest of the private working directory's `request.json`. Answer the question from the supplied draft alone. Return `answer`. |
| `check TASK MODEL SHA256` | The second request adds requirements and the first answer. Return nonempty `checked` entries with `scenario` and `basis`. Use `verdict: pass` with empty `findings` or `revise` with findings specifying `location`, `counterexample`, `expected`, `severity` and `recheck`. |

The second request can include the task goal, acceptance criteria and decision notes. Remove sensitive material before review. Both reviewer responses must include `fresh: true`, `read_only: true` and `request_sha256`. Use new sessions without tools or prior chat. Local checks replay sealed records against the current plan and requirements. They depend on the adapter to attest actual provider behavior.

See the [local adapter example](../examples/plan-adapter/README.md) and [paired evaluation protocol](../experiments/plan-quality/README.md).

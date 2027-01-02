# A1 · A Definition of Done, general and per task

[简体中文](A1-definition-of-done.zh-CN.md)

| | |
|---|---|
| Status | **built** |
| Release | — |
| Tracked by | [#234](https://github.com/Danceiny/harness/issues/234), [#122](https://github.com/Danceiny/harness/issues/122) |
| Read against | `0491cb0`, 2026-12-24 |

**A task closes only when every item of its Definition of Done passes, and an agent's word is not a pass.** Items come
from three places: eight generic ones plus some that appear only when a change calls for them, the project's, and the
task's own. Since [#244](https://github.com/Danceiny/harness/pull/244) an attestation must name a run or a message of the
human, and work is not verified by checks it loosened. Since #234 an item can name who signs it off: an agent cannot
sign for them, the sign-off records who, when, channel and the content version seen, and falls when that changes. Left is
an acceptance made from outside the session.

## Requirement and scope

"Done" is agreed when the task is created, can be changed while it runs, and is decided by checks. The
[benchmark case](../case-hotel-benefits.md) shows the opposite (row 3): about 82 versions of one report stood in for a
result.

Out of scope: which test level a change needs (M8), the depth of verification (M2), and claims in a message (A11).

## Design

### How it works today

| Source | Items | Who changes them |
|---|---|---|
| Generic | `acceptance`, `inbox`, `approvals`, `handoff`, `verify`, `committed`, `pushed`, `leases` | The human, per project under `[dod] disable`; never for one task |
| Generic, only when it applies | `checks` (the change loosened its verification), `owners` (it crosses two owners), `chain` (it changes code on a declared request path), `escalation` (the cause lies a layer above) | The same |
| Project | `[[dod.item]]` with a command, optionally limited to paths | Tightening applies at once, weakening waits for the human |
| Task | `D1`, `D2`, … from `harness task new --dod` or `harness dod add` | The agent, on the record: a removal or waiver needs a reason and is listed at the close |

An item is decided by a command, whose passing run is kept and reused while the tree is unchanged, by an attestation, or
by a waiver. A task item (`harness dod add … --signer`, `harness task new … --signer`) or a project
`[[dod.item]]` (`signer = "…"`) can name a signer against its id: only that person or role closes it, from their own
terminal or a registered channel; an agent session is refused on `attest`, `waive` and `rm`, so `harness done` cannot
close without them. The sign-off keeps `by` (the identity the channel vouches for, else `unverified`), the channel, the
time, the content version (item text and reviewed snapshot digest) and the commit; a change to either ends it. Answered
authorization requests and standing grants record the approver the same way, and `harness auth list` / `show` print it.

- **An attestation by an agent** names a run (`E-…`) that passed since the task began and is not a bare `echo` or `true`,
  or a message of the human (`M-…`), quoted on the record. Another agent session can attest a file it reviewed.
  A run cannot support a quote copied from an inline Python, Node, Ruby or Perl program or from the arguments
  of echo or printf, even if it prints those words. Quote an observed result. A count of drafts can support
  a count, but it cannot establish originality. Give that judgment its own review item. This check recognizes
  literal text in the command, not a result assembled at runtime or read from another script.
- **`checks`** compares the task with the commit it began at. It appears when what the gate runs is different, or when
  there are fewer tests or assertions or more skips. The session that did the work cannot clear it.
- `harness done` refuses while an item is open, and the stop gate holds the turn. After three stops without progress the
  task becomes `stalled` and the human is told.

### Target

- An independent verifier reads a frozen contract and read-only sources and answers pass, fail or insufficient. It runs
  beside the present closure until its pilot has met its own gates (#122).

What must stay true: no generic item can be dropped for one task, and nothing leaves the list without a trace.

### Decisions and alternatives

| Decision | Alternative | Why |
|---|---|---|
| The agent may change task items, on the record | Only the human | Scope changes during work. A silent change is the harm, not a change |
| `checks` counts tests and assertions | A model reads the diff | Counting gives the same answer each time and is cheap. A person or another session does the reading |
| The verifier runs in shadow first (#122) | Make it a gate now | Its false-pass and false-fail rates on real deliveries are unknown |

### Failure modes

- **A pointless run is cited.** `ls src` passed and closed an item in the experiment. It is on the record for a reader.
- **A message that confirms nothing is cited.** Harness checks that the human wrote it after the task began and quotes
  it. It does not judge the words.
- **An assertion is replaced by a weaker one**, or the test runner's own configuration changes. `checks` does not see it.
- **Whether a session is another one** is read from its environment, which an agent can set.
- **A weak acceptance item** passes honestly and proves little.

### Operator-defined table checks

For a recurring tabular deliverable, an operator can put a JSON array in
`file-checks.json` beside the engineer's `engineer.toml` before task creation.

```json
[{"root":"/work/project","file":"/work/project/weeks.md","item":"Week numbers",
  "rules":{"rows":2,"columns":[{"name":"Week","sequence":true},{"name":"Draft","unique":true}]},
  "positive":["|Week|Draft|\n|---|---|\n|1|a|\n|2|b|"],
  "negative":["|Week|Draft|\n|---|---|\n|1|a|\n|2|a|"],
  "accept_delivery":false}]
```

Use canonical absolute paths. Only a matching project and exact original manual
`--dod` text bind the item. Editing any part of the registry invalidates the pin.
Each evaluation replays both control sets, then reads the current UTF-8 file (up
to 1 MiB). A rejected positive, an accepted negative or a copied positive fails.
Use one pipe table with outer pipes and no escaped pipes. Columns can also have
`allowed` (exact strings) or `min_chars`. Comparison uses trimmed source cells.
Explicit `accept_delivery: true` only delegates tables where every column is a sequence or an explicit list of allowed values. Free text always requires independent review. Delegation respects existing
reviews and signers. Keep subjective criteria separate. A passing table cannot
establish that cited sources support the claims. Protect the operator configuration
and task state from agent writes. Digests detect drift within that trust model.

A local registry alone cannot grant automatic acceptance. On Unix an administrator
must independently list the exact registry's SHA-256 digest, one per line, in
`/etc/harness/approved-file-checks` before task creation and keep it listed until
acceptance. The file and its resolved directory chain must be root-owned and
not writable by group or others. Run agents without administrative privileges.
Other platforms and missing approvals default to independent review. This assumes a
trusted binary, protected state, and no write access through ACLs.

For writing columns, `distinct_text: true` compares lowercased Unicode letters
only. Use this when varying numbers or punctuation should not count as a new draft.
It can reject legitimate variants and cannot judge the substance of different sentences.

### Blind reader trials

For a claim such as “a maintainer can reproduce the incident from this report”,
pick observable outcomes from an independent run before collecting responses.
Keep the private plan, controls and verifier away from the writer and reader.

1. The plan is UTF-8 JSON with a private random `nonce` (16 bytes or more), a public
   `brief` and 1–64 `probes`. Each has a distinct `id`, a `question` and a private
   boolean or integer `expected`. Include the work sample assignment in the brief.
2. Run `harness dod packet --plan plan.json --file draft.md` and give only its
   JSON output to a fresh reader. It contains the document verbatim. Remove
   identifying metadata in the input first if necessary. The reader returns
   `packet` unchanged, `answers` with one `id`, `value` and exact `quote` per
   question, and `specimen` as text. Use null for an unknown value.
3. Use a trusted local executable script that reads its only argument as a path
   to data in a scratch directory. Never execute the specimen. Exit 0 for a
   reproduced result, 1 for a counterexample and another code for errors.
   The private controls JSON has `max_bytes` and two arrays of 1–8 samples,
   `accept` and `reject`. Pin the SHA-256 hex digests of the plan, controls and
   executable in that order, separated by colons, in the operator's check.
4. Run `harness dod trial --plan plan.json --file draft.md --answers reply.json --controls controls.json --verifier ./verify-sample --pin PIN`.
   For a project check, set `live = true` so edits to external replies or files cannot reuse a cached pass. All outcomes, citations and the
   specimen must pass. Any failed control invalidates the verifier. An unknown
   answer or failed action leaves the check open. The report distinguishes them.

The operator runs the reader and keeps the replies. A packet binds content to
a plan. It cannot authenticate a reader, detect collusion or guarantee that a
citation logically supports an answer. Protect the inputs and keep the key
private. The script runs with the caller's permissions. Each check takes at
most 15 seconds per specimen. The result measures one ability, without
authorizing distribution or satisfying a separate sign-off.

## Implementation

### What exists

| Part | File | Symbols |
|---|---|---|
| Items, evaluation, closing | [tasks.rs](../../rust/src/tasks.rs) | `BUILTIN_ITEMS`, `evaluate`, `dod_add`, `dod_remove`, `dod_waive_with`, `close` |
| What an attestation may rest on | [claims.rs](../../rust/src/claims.rs) | `attestation`, `human_word`, `PROVES_NOTHING` |
| Signers, sign-offs, invalidation | [tasks.rs](../../rust/src/tasks.rs), [auth.rs](../../rust/src/auth.rs) | `Sign`, `sign_digest`, `signer_speaking`, `moved_since_sign_off`, `project_dod_attest`, `vouched_for` |
| Loosened checks | [loosened.rs](../../rust/src/loosened.rs) | `found`, `gate_changes`, `test_changes`, `look` |
| The command behind an attestation | [work.rs](../../rust/src/commands/work.rs) | `cmd_dod_attest` |
| The accepted contract | [contract.rs](../../rust/src/contract.rs) | `weakenings`, `in_force` |
| Offline verifier pilot | [pilot.py](../../experiments/idv/pilot.py) | `evaluate`, `recheck_only` |

### What is left

1. The verifier pilot (#122): ten shadow deliveries, at least eight with a verdict, no critical false pass. Only then a
   paired trial.

## Evaluation

### Measures

| Measure | How it is counted | Target (proposed) |
|---|---|---|
| False closures | Closed tasks a later review finds not done, over closed tasks reviewed | 5% or less |
| Loosening missed | Seeded loosened checks without a `checks` item, over all seeded ones, per kind | 0 for the kinds it counts; reported for the others |
| `checks` false alarms | `checks` items a reviewer calls unneeded, over all `checks` items | 20% or less |
| Weak attestations | Attested items whose cited run has nothing to do with the item, over attested items sampled | Reported first |

### Cases

| Case | Expected |
|---|---|
| Attest with "looks good to me", or with a run of `echo hi` | Refused, with the ways that count. Holds today |
| Attest a passing run for a task that names no layer, without `--quote` | Refused, asked for the words in the run that show the item. Holds today |
| The gate's script becomes `exit 0` | `checks` fails and names the script. Holds today |
| The session that did the work clears `checks` | Refused. Holds today |
| New tests are added | No `checks` item. Holds today |
| `harness dod waive verify --why x` | Refused: generic items stay. Holds today |
| The cited run's log is edited afterwards | The item fails again. Holds today |
| An item with a named signer, attested by the agent | Refused, naming the signer. Holds today |
| A signer's sign-off, then the item text or reviewed file changes | The sign-off falls and the item re-opens. Holds today |
| An answered request through a channel that names nobody | Recorded and printed as `unverified (未核实)`. Holds today |

### What was run

On 2026-12-24, at `0491cb0` on Linux: `loosened::tests` (6), `contract::tests` (30), seven tests of attestations, waivers and
removals in `tasks.rs`, and `golden_tasks_v1` passed. With the built binary in a scratch repository, prose and
`echo hi` were refused as evidence, a passing `ls src` was accepted, and so was a message of the human that only said hello.
Emptying the gate's script brought up `checks`, and the same session could not clear it.

As past results: [#244](https://github.com/Danceiny/harness/pull/244) found four false alarms of `checks` in this
repository's last 25 merges (274 files) and fixed them. The [verifier pilot](../../experiments/idv/README.md) of 2026-12-23
got 12 of 12 synthetic cases right in each of two rounds.

### What this cannot show

No closed task has been audited, so the rate of false closures is unknown. The pilot's cases are synthetic, with a simulated
signer, probe and clock, and come from the same repository as the verifier.

## Open questions

- Should attesting with a run ask for one sentence on what it shows? Proposed: yes, kept beside the id and not judged.

# H4 · Reversible actions run without asking

[简体中文](H4-reversible-allowed.zh-CN.md)

| | |
|---|---|
| Status | **built** |
| Release | — |
| Tracked by | [#183](https://github.com/Danceiny/harness/issues/183) |
| Read against | `0491cb0`, 2026-12-24 |

**What no rule recognises runs at once: no question, no request and, by default, no record.** Two things that can be undone do
ask, on purpose: changing what other people are using, and changing what a declared core path depends on. A
project may switch on a light audit of what was let through; the maintainer decided on 2026-12-24 that it is off by
default.

## Requirement and scope

An agent edits, branches, tests, deletes its own build output and restarts its own services without waiting for
a person. The [benchmark case](../case-hotel-benefits.md) shows the cost of the opposite (row 11): sixteen approvals
of single patches in a row.

Out of scope: what counts as irreversible (H5), how an approval becomes standing (H6), core paths (H7).

## Design

### How it works today

- Before a tool runs, `inspect` tries every rule in force on the command, the file and the tool name. With no match
  the answer is to allow, and the agent tool goes on.
- An ordinary allowed call writes nothing, unless the project keeps an audit. In the experiment below the journal had the same number of lines before
  and after four such calls.
- Four kinds of allowed call are noted in the journal: one covered by a standing grant (`auth.auto`); a project
  script that hides a command which would ask (`auth.script_hit`); a command whose cluster cannot be told
  (`auth.unclassified`); and one the human approved, through its request.
- The audit tells apart what "allowed" covers: a rule looked and found it harmless, such as a force-push of a topic
  branch, or no rule knew the program at all.

### The audit

The rule for running stays as it is. A project can switch on an audit:

| Part | What it does |
|---|---|
| Switch | `[audit]` in the project configuration, off by default. Off means no file. `harness auth audit on` or `off` changes it while the work goes on, and `auto` goes back; less takes the human's message |
| Entry | Time, task, tool, summary of the command, reason. No output |
| Summary | Program and subcommand, plus a digest of the full line. Arguments are left out, since they can hold secrets |
| Reason | `judged` (a rule recognised it and cleared it), `exempt` (the human's own rule) `granted` or `approved` (a standing grant or a yes covered it), or `unmatched` (no rule knew it) |
| Reading | The entries of one task, grouped by reason, through `harness auth audit` |
| Limits | 30 days and 5 MB per project unless the project says otherwise, oldest out first |

### Decisions and alternatives

| Decision | Alternative | Why |
|---|---|---|
| Off by default, per project (#183) | Always on | Most projects have no reader for it, and every tool call would pay for it |
| Separate file with its own limit | Entries in the journal | The journal is kept for good. Tool calls would bury the decisions in it |
| Keep a digest, not the line | Redact the line | A redactor misses unknown secrets. A digest still answers whether this command ran |
| The audit changes no decision | Ask about unmatched commands | That would undo this requirement |

### Failure modes

- **An irreversible command nobody wrote a rule for runs.** The gate is a seat belt, not a sandbox. H5 and its rule
  packs shorten that list; the audit shows what passed as `unmatched`.
- **A rule fires on harmless work.** The human switches it off or exempts the case, except on a red line.
- **The audit cannot be written.** The action runs anyway, and `harness doctor` says the audit is broken.

## Implementation

### What exists

| Part | File | Symbols |
|---|---|---|
| Decision without side effects | [auth.rs](../../rust/src/auth.rs) | `inspect`, `classify` |
| Decision with memory and notes | [auth.rs](../../rust/src/auth.rs) | `gate`, `auth.auto`, `auth.script_hit`, `auth.unclassified` |
| The built-in rules | [policy.default.toml](../../rust/data/policy.default.toml) | `auto_after`, `unless` |
| Broken state still holds the built-in rules | [auth.rs](../../rust/src/auth.rs) | `failsafe` |
| The audit: entries, switch, limits, reading | [audit.rs](../../rust/src/audit.rs) | `note`, `switch`, `trim`, `grouped` |
| Switching it off is a weakening of the contract | [contract.rs](../../rust/src/contract.rs) | `audited` |
| Counts of what could not be told | [retro.rs](../../rust/src/retro.rs) | `auth.unclassified` |

### What is left

Nothing of #183 is left to build. What to do next depends on real use: the programs that keep showing up as `unmatched`
are the candidates for new rules (H5).

## Evaluation

### Measures

| Measure | How it is counted | Target (proposed) |
|---|---|---|
| Needless questions | Questions about undoable work on nothing shared, over all tool calls | 0 in the regression list; 1 in 200 or less in real use |
| Secrets in the audit | Entries that contain a planted secret | 0 |
| Hook time added | p95 of the pre-tool hook, audit on against off | 1 ms or less |
| Audit coverage | Allowed calls with an entry, over allowed calls, audit on | 99% or more; a failed write is counted, not hidden |

### Cases

| Case | Expected |
|---|---|
| `rm -rf build` | Runs, nothing written. Holds today |
| `git push --force origin my-topic` | Runs. Holds today; with the audit on: `judged`. Holds |
| `psql -h localhost -c 'DROP TABLE orders'` | Runs. Holds today |
| `git push origin main` | Asks (`shared-change`), although it can be put back. Holds today |
| Audit on, `curl -H "Authorization: Bearer s3cret" …` | One entry with `curl` and a digest, without the token. Holds |
| Audit on, directory read-only | The command runs; the failure is reported. Holds |

### What was run

On 2026-12-24, at `0491cb0` on Linux: `auth::tests` passed (107), among them
`everyday_reversible_work_is_never_asked_about`, `near_misses_are_left_alone` and
`reading_rehearsing_and_other_environments_are_not_asked_about`; `golden_auth_check` passed. In a throwaway home, the
pre-tool hook let `rm -rf build`, `git checkout -b x`, `vercel --prod` and `kubectl apply -f x.yaml` through with no
new journal line. The third is a production deployment, so it is also evidence of the H5 gap.

As a past result, [#222](https://github.com/Danceiny/harness/pull/222) measured the hook at 43 to 60 ms in a debug
build (median of 12 runs over five commands), against 41 to 58 ms before it.

For the audit, on 2026-12-24 on Linux: the end-to-end tests in [audit.rs](../../rust/tests/audit.rs) passed. They cover
the default (no file), the reasons, a planted secret, an audit that cannot be written, and who may switch it off. A
release build ran the pre-tool hook 200 times each way, on and off in turn, three times over: the median rose by 0.3 to
0.8 ms from about 47 ms. The p95 moved by -0.7, +1.4 and +4.1 ms, which is as much as it varies by itself, so whether it
stays within 1 ms is not settled. An entry takes 157 bytes; 5 MB holds about 33,000. Coverage in real sessions has not
been counted.

### What this cannot show

The lists were written by the people who wrote the rules. No real session has been counted, so the share of needless
questions in daily use is unknown.

## Open questions

None. Switching the audit off again is a weakening of the contract, and so it asks: an agent can edit the project file.

# H7 · What a core path depends on is the human's decision

[简体中文](H7-core-path-dependencies.zh-CN.md)

| | |
|---|---|
| Status | **built** |
| Release | 0.3 |
| Tracked by | [#266](https://github.com/Danceiny/harness/issues/266) |
| Read against | `f6c94fc`, 2026-12-26 |

**In a repository that declares its core paths, an edit that adds or removes a dependency line waits for a
yes, and the task cannot close until every such line has one.** The yes is per file and line: a standing
grant names the line (`core-path:<file>#<digest>`), three yeses to three different lines do not add up, and
a project-wide grant made by counting before #266 is kept on record and not honoured. The edit and the
stop accept the same approvals, grants and triaged human messages. While a line is uncovered the
Definition of Done carries a `core-deps` item, so every stop and `harness done` hold; a repository that
declares no `[core]` sees no new item.

## Requirement and scope

A request path that carries the business gains or loses a call only when the human agrees. The
[benchmark case](../case-hotel-benefits.md) gave the reason (row 11): two supplier calls were added to the most
critical path without a question and had to be corrected three times.

Out of scope: finding the core paths for the repository, and judging whether a dependency is a good one. Strong and weak
dependencies belong to call chains (M6).

## Design

### How it works today

- `[core]` in `.harness/project.toml` lists paths as globs and dependencies as regular expressions, tried line by line.
  A repository that declares nothing is asked nothing. A pattern that does not compile makes every changed line count.
- **At the edit.** For `Write`, `Edit` and `MultiEdit`, the dependency lines before and after are counted. A line added
  or removed becomes an `owner-decision` request under the scope `core-path:<file>#<digest>`. A line that only moved
  does not. When the edit is covered — by an approval of that line, a standing grant, or the human's triaged
  message — it runs and the approval it used is spent.
- **At the stop, and at `harness done`.** The task's change since it began is compared the same way, whatever tool
  wrote it. A line not covered by an approval, a standing grant or the human's own triaged message is named. The
  Definition of Done gains a `core-deps` item only while such a line exists, so every stop and `harness done`
  refuse with one line for the human to answer.
- **The scope.** `core-path:<file>#<digest>` names the file and a digest of the line's side and text. Three
  approvals of three lines make three grants of one line each; a grant made by counting never covers the
  project. A project-wide grant from before #266 (`core-path@<project>`) is kept on record, not honoured,
  and named by `harness doctor`. The human can still write a wider grant: `harness auth grant owner-decision
  --scope core-path` (every core path) or `--scope core-path:<file>` (one file).
- **A change freeze.** Inside a `[[freeze]]` window a standing grant for a dependency line is kept on record and
  not honoured: the line is asked about again and the task stays held; when the window ends the same grant works
  again, without being earned anew (#238).
- **What is said.** `harness auth approve`, the chat confirmation, the notification, `harness auth list` and
  `harness auth grants` name what is covered: the line for a core-path grant, the recipient for a message
  (`any email to …`), the target for a shared change (`every pull request merged into …`).
- Taking a path or a pattern out of `[core]` weakens the contract. The old rule stays in force until the human agrees.

### Decisions and alternatives

| Decision | Alternative | Why |
|---|---|---|
| The repository declares patterns | Parse every language | A line pattern is readable, works in any language and runs in the hook |
| Ask about the line, not the file | Ask about every edit of a core file | Sixteen approvals in a row is the other failure of the benchmark case |
| Reuse `owner-decision` | A new scenario | One ledger, one inbox. The brief already calls it an authorization scenario like any other |
| Close through the Definition of Done | Refuse at the stop forever | The stop has a stall rule against loops. The closing gate has none and needs none |
| A scope per file and line digest | One grant for the project | Three yeses to three lines are three decisions, not one policy |

### Failure modes

- **The pattern misses the call**, for example a client opened through a helper. Nothing is asked. The team owns the
  patterns.
- **A line is changed, not added.** It counts as one removed and one added, so it asks.
- **The approval record is unreadable.** The edit is refused and the `core-deps` item fails until the human repairs it.
- **An approval older than 30 days** has left the ledger, and a long task may be asked again.
- **A hand-written grant is as wide as it says.** `--scope core-path` covers every line in the project; that is
  the human's to write.

## Implementation

### What exists

| Part | File | Symbols |
|---|---|---|
| The rule, the edit and the change of a task | [core.rs](../../rust/src/core.rs) | `Rule`, `Change`, `scope`, `edit_decision`, `unapproved`, `covered`, `problems`, `detail` |
| The Definition-of-Done item | [core.rs](../../rust/src/core.rs), [tasks.rs](../../rust/src/tasks.rs) | `ITEM`, `TEXT`, `unapproved` |
| Declaration | [config.rs](../../rust/src/config.rs) | `CoreConfig` |
| Weakening is asked about | [contract.rs](../../rust/src/contract.rs) | `weakenings`, `in_force`, `strictest` |
| Edit hook and the stop | [hooks.rs](../../rust/src/hooks.rs) | `core_path_edit`, `weighed` |
| Grant scopes, coverage and wording | [auth.rs](../../rust/src/auth.rs) | `names_core_line`, `legacy_core_grant`, `reach`, `scope_reach`, `spend_request` |
| Confirmation and list | [commands/gates.rs](../../rust/src/commands/gates.rs) | `announce`, `cmd_auth_approve`, `cmd_auth_grants`, `cmd_auth_list` |
| Precedent for a conditional item | [loosened.rs](../../rust/src/loosened.rs) | `ITEM`, `found` |

### What is left

All six acceptance items of [#266](https://github.com/Danceiny/harness/issues/266) are in place. Open
questions that are not acceptance items stay below.

## Evaluation

### Measures

| Measure | How it is counted | Target (proposed) |
|---|---|---|
| Unapproved closures | Closed tasks with a core dependency line nobody approved, over closed tasks that changed one | 0 |
| Needless questions | Questions for edits that change no dependency line, over edits of core files | 0 |
| Questions per task | Median for a task that adds one dependency | 1 |

### Cases

| Case | Expected |
|---|---|
| Edit adds `client.New(ctx)` to a core file | Asks and names the line, under `core-path:src/order.go#…`. Holds today |
| Edit changes `return 1` to `return 2` there | Runs. Holds today |
| `sed -i` adds the call, then a stop | Refused, naming file and line. Holds today |
| Then commit and `harness done` | Refused by the `core-deps` item. Holds today |
| Three different lines approved, then a fourth | The fourth asks. Holds today |
| A project-wide grant from before #266 | Kept on record, not honoured; the line still asks. Holds today |
| `harness auth grant owner-decision --scope core-path` | Covers every line; the confirmation says so. Holds today |
| `[core]` is removed from the project file | The old rule holds and a request is filed. Holds today |
| A repository without `[core]` | No question, no `core-deps` item. Holds today |
| A core-path grant during a `[[freeze]]` window | The line asks again, saying which window; the task stays held; after the window the same grant covers again. Holds today |

### What was run

On 2026-12-26, on macOS, on the branch of #266 rebased onto `main` at `f6c94fc`: the whole gate `make verify` under
the machine lock passed — the unit tests (1723, among them `core::tests` 16, `auth::tests` 116, `hooks::tests` 103,
`commands::gates::command_tests` 50, `commands::work::tests` 78 and `tasks::tests` 135), the golden corpus
(`golden_auth`, `golden_hooks_v1`) and the documentation held to the binary's command line. The new tests cover:
a shell-written line failing `harness dod check` and `harness done`; three approved lines not adding up
to a project grant; an old `core-path@<project>` grant kept and not honoured; a manual wide grant
covering every line; the edit and the stop accepting the same approval, grant and triaged message; a
repository without `[core]` seeing no item; a change freeze suspending a core-path grant until its end;
and the confirmation and the list naming the target.

### What this cannot show

No repository in use is known to declare `[core]`, so there is no count of questions or misses from real work.

## Open questions

- Should `harness doctor` suggest `[core]` for a service that has none? Proposed: yes, one line, never written by
  itself.

# H7 · What a core path depends on is the human's decision

[简体中文](H7-core-path-dependencies.zh-CN.md)

| | |
|---|---|
| Status | **partial** |
| Release | 0.3 |
| Tracked by | [#266](https://github.com/Danceiny/harness/issues/266) |
| Read against | `0491cb0`, 2026-12-24 |

**In a repository that declares its core paths, an edit that adds or removes a dependency waits for a yes. Two ways
around it are open.** A line written by a shell command is refused at one stop and only counted after that, and
`harness done` closes the task without asking about it. And three yeses to three different lines create a grant for
every later dependency edit in the project. Both gaps were reproduced, so the status is partial;
until 2026-12-24 the brief said built.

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
  or removed becomes an `owner-decision` request. A line that only moved does not.
- **At the stop.** The task's change since it began is compared the same way, whatever tool wrote it. A line not covered
  by an approval or by the human's own triaged message is named and the stop refused, once. Later stops only journal
  `core.unapproved`.
- Taking a path or a pattern out of `[core]` weakens the contract. The old rule stays in force until the human agrees.

### Target

| Gap today | Proposal |
|---|---|
| Refused once, then counted | A generic Definition-of-Done item, present only while a line is not covered, like `checks`. Then every stop and `harness done` hold, with one line for the human to answer |
| One grant for the project | The scope names the file and a digest of the line, so three yeses to different lines never add up. Existing project-wide grants made by counting are kept and not honoured |
| Edit and stop disagree about grants | The stop accepts what the edit accepts: an approval, a grant, or the human's message |

With a scope of the form `core-path:<file>#<digest>`, a wide grant stays possible when the human writes it:
`harness auth grant owner-decision --scope core-path`. Today that grant matches no edit, because the scope reads
`core-path@<project>` and a written label covers only what follows it after `:` or `#`.

### Decisions and alternatives

| Decision | Alternative | Why |
|---|---|---|
| The repository declares patterns | Parse every language | A line pattern is readable, works in any language and runs in the hook |
| Ask about the line, not the file | Ask about every edit of a core file | Sixteen approvals in a row is the other failure of the benchmark case |
| Reuse `owner-decision` | A new scenario | One ledger, one inbox. The brief already calls it an authorization scenario like any other |
| Close through the Definition of Done | Refuse at the stop forever | The stop has a stall rule against loops. The closing gate has none and needs none |

### Failure modes

- **The pattern misses the call**, for example a client opened through a helper. Nothing is asked. The team owns the
  patterns.
- **A line is changed, not added.** It counts as one removed and one added, so it asks.
- **The approval record is unreadable.** The edit is refused until the human repairs it.
- **An approval older than 30 days** has left the ledger, and a long task may be asked again.

## Implementation

### What exists

| Part | File | Symbols |
|---|---|---|
| The rule, the edit and the change of a task | [core.rs](../../rust/src/core.rs) | `Rule`, `edit_decision`, `unapproved`, `covered`, `problems` |
| Declaration | [config.rs](../../rust/src/config.rs) | `CoreConfig` |
| Weakening is asked about | [contract.rs](../../rust/src/contract.rs) | `weakenings`, `in_force`, `strictest` |
| Edit hook and the single refusal at the stop | [hooks.rs](../../rust/src/hooks.rs) | `core_path_edit`, `core_blocks`, `core.unapproved` |
| Precedent for a conditional item | [loosened.rs](../../rust/src/loosened.rs) | `ITEM`, `found` |

### What is left

All under [#266](https://github.com/Danceiny/harness/issues/266).

1. The Definition-of-Done item. Done when `harness done` refuses while a line is not covered, and a repository
   without `[core]` sees no new item.
2. The scope per file and line, and the same coverage at edit and stop. Done when three different approved lines
   leave the fourth asking.
3. A confirmation that says what a grant covers. Until item 1 lands, [Configuration](../configuration.md) should not
   say that the task cannot close.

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
| Edit adds `client.New(ctx)` to a core file | Asks and names the line. Holds today |
| Edit changes `return 1` to `return 2` there | Runs. Holds today |
| `sed -i` adds the call, then a stop | Refused, naming file and line. Holds today, once |
| Then commit and `harness done` | Refused. Closes today |
| Three different lines approved, then a fourth | The fourth asks. Runs today |
| `[core]` is removed from the project file | The old rule holds and a request is filed. Holds today |
| A repository without `[core]` | No question. Holds today |

### What was run

On 2026-12-24, at `0491cb0` on Linux: `core::tests` (10), `contract::tests` (30) and three hook tests passed, among them
`an_edit_that_adds_a_dependency_to_a_core_path_waits_for_the_human` and
`what_a_shell_wrote_into_a_core_path_holds_the_stop_until_the_human_says_yes`. The second one asserts the single refusal.

With the built binary in a scratch repository:

- `sed -i` added a call. The first stop named `src/order.go:4`, the second did not mention it. After the commit,
  `harness dod check` showed all items passing and `harness done` exited 0, with no approval on record.
- Three edits adding three different calls were approved. The confirmation said "exactly this no longer asks", the grant's
  scope was `core-path@repo`, and a fourth, different call went through the edit hook without a question. The next stop
  still refused that line, so edit and stop disagree.

### What this cannot show

No repository in use is known to declare `[core]`, so there is no count of questions or misses from real work.

## Open questions

- Should `harness doctor` suggest `[core]` for a service that has none? Proposed: yes, one line, never written by
  itself.

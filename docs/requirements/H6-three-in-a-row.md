# H6 · Three approvals in a row become automatic

[简体中文](H6-three-in-a-row.zh-CN.md)

| | |
|---|---|
| Status | **built** |
| Release | — |
| Tracked by | [#238](https://github.com/Danceiny/harness/issues/238), [#266](https://github.com/Danceiny/harness/issues/266) |
| Read against | `0491cb0`, 2026-12-24 |

**The third yes in a row to the same question creates a standing grant, and it no longer asks. Red lines are
excluded.** Since [#206](https://github.com/Danceiny/harness/pull/206), money, data loss, exposure, publishing and
access ask every time. For a shared change or a message, "the same question" means the same target, so the next pull
request in this repository also counts. The confirmation, the prompt and `harness auth grants` name the
target covered: for a merge, "every pull request merged into acme/shop"; for a core-path edit, that one line
of that file (`core-path:<file>#<digest>`).

## Requirement and scope

A person who says yes to the same thing every day stops reading. After three yeses in a row harness remembers, shows
what it remembered, and forgets it on request.

Out of scope: which actions ask at all (H5), and grouping different questions into one sitting (#156).

## Design

### How it works today

| Question | Standing grant made by counting covers |
|---|---|
| `external-message` | The same recipient, whatever the text |
| `shared-change` | The same kind of change to the same target: merges into this repository, this image whatever its tag, `kubectl apply` to this namespace |
| `owner-decision` that the agent declares | Exactly the same words |
| An edit of a core path | That one dependency line of that file only (`core-path:<file>#<digest>`); see [H7](H7-core-path-dependencies.md) |
| A rule of the human's own | This command in this directory, unless the rule sets `standing` |
| A red line, or a weakened contract | Nothing. It never becomes standing |

- The streak is counted per scenario, scope and project. A linked worktree belongs to its repository's project.
- A denial sets it to zero. A yes with `once` is not counted. `always` creates the grant at once, except on a red line.
- The human is told when a grant is made. `harness auth grants` lists each with its uses, and `harness auth revoke`
  ends one.
- `auto_after` changes the threshold, for all or per scenario; 0 means always ask.

### Target

What must stay true:

- A grant is never wider than the sentence the human read when saying yes. The confirmation names the target it
  covers (`reach`, `scope_reach` in `auth.rs`).
- A red line has no path to a standing grant: not by counting, not by `always`, not by hand, not from an old record.
- A change freeze suspends grants without erasing them (#238).

### Decisions and alternatives

| Decision | Alternative | Why |
|---|---|---|
| Red lines ask every time (#206) | Count them too | Three good publishes say nothing about the fourth |
| Shared changes are counted by target (#222) | By exact command | Pull request numbers and image tags change each time, so an exact match would never add up |
| Anything else is the exact command | By rule | A grant made by counting was never written down by a person |
| The human may exempt one exact target, with a reason | A switch for the class | One switch would silently open every future target |

### Failure modes

- **A habit becomes permission.** Three quick clicks are enough. The notice, the list and revoking are the way back.
- **The target is too wide.** `pull-request-merge` names the repository, not the target branch, which only the server
  knows.
- **A grant outlives its reason.** Grants made by counting do not expire.
- **An old grant on a red line.** It is kept, not honoured, and named by `harness doctor`.

## Implementation

### What exists

| Part | File | Symbols |
|---|---|---|
| Counting and creating a grant | [auth.rs](../../rust/src/auth.rs) | `decide_checked`, `streaks`, `auth.promote` |
| What a grant covers | [auth.rs](../../rust/src/auth.rs) | `covers`, `find_grant`, `honours` |
| Red level and exemption | [auth.rs](../../rust/src/auth.rs) | `level_of`, `Reclassified`, `RED_APPROVAL_MINUTES` |
| Listing and ending | [auth.rs](../../rust/src/auth.rs) | `grants`, `revoke`, `add_grant` |
| Width per rule, threshold | [policy.default.toml](../../rust/data/policy.default.toml) | `standing = "target"`, `auto_after = 3` |
| The confirmation in the chat | [hooks.rs](../../rust/src/hooks.rs) | `It is now a standing grant` |
| Suspending grants during a freeze | [freeze.rs](../../rust/src/freeze.rs) | `Window`, `active` |

### What is left

Naming the target covered ([#266](https://github.com/Danceiny/harness/issues/266)) is done: `auth::reach` and `auth::scope_reach` say what a confirmation, a prompt and
`harness auth grants` cover, and the text for a merge says "every pull request merged into acme/shop".

Suspending grants during a freeze (#238) is done: inside a `[[freeze]]` window a matching standing grant is kept and
not honoured, and works again when the window ends without counting anew. An emergency approval during a freeze
needs a reason and is single-use; it never becomes a standing grant.

## Evaluation

### Measures

| Measure | How it is counted | Target (proposed) |
|---|---|---|
| Questions saved | Uses of standing grants, over uses plus questions asked in the same scenarios | Reported, no target |
| Regretted grants | Grants revoked within 30 days, over grants created | 5% or less |
| Red leaks | Red-line actions that ran on a standing grant | 0 |
| Width stated | Kinds of grant whose confirmation names what is covered, over all kinds | 100% |

### Cases

| Case | Expected |
|---|---|
| Three pull requests merged with a yes each, then a fourth | The fourth runs. Holds today |
| Then a merge in another repository | Asks. Holds today |
| Yes, yes, no, yes | Asks again, the count is one. Holds today |
| `npm publish` approved three times | The fourth asks. Holds today |
| `always` on a red line | Refused, the question stays open. Holds today |
| A standing grant during a `[[freeze]]` window | Asks again with the reason and end time; works again at `until` with no new approvals. Holds today |
| Three yeses to merges | The confirmation names the repository. Holds today |

### What was run

On 2026-12-24, at `0491cb0` on Linux: `auth::tests` (107) passed, among them
`three_approvals_in_a_row_become_a_standing_grant`, `a_denial_restarts_the_count`,
`a_shared_change_is_remembered_by_what_it_reaches`, `a_red_line_asks_every_time_however_often_it_is_approved` and
`no_standing_grant_can_be_written_for_a_red_line`. With the built binary, `gh pr merge` 1, 2 and 3 were each refused,
approved in the chat hook and run. Number 4 ran without a question. The confirmation read "exactly this no longer asks",
and `harness auth grants` listed the scope `pull-request-merge:this-repository`.

On 2026-12-26 on macOS: `a_change_freeze_suspends_a_standing_grant_until_its_end`,
`during_a_freeze_an_emergency_approval_needs_a_reason_and_is_single_use`, `a_deny_freeze_refuses_with_reason_and_end_time_until_it_ends`,
`a_freeze_only_holds_for_the_scenarios_and_targets_it_names` and `a_freeze_window_is_read_from_a_cross_timezone_clock`
passed, with `tests/freeze.rs` (3) through the real binary.

On 2026-12-25, at the branch of [#266](https://github.com/Danceiny/harness/issues/266): the confirmation, the prompt and
`harness auth grants` name the target covered (`auth::reach`, `auth::scope_reach`); `commands::gates` test
`the_confirmation_and_the_list_say_what_a_grant_covers` passes, and the golden corpus was re-recorded for the wording.

### What this cannot show

Nobody has counted how many questions a real week of work saves, or how often a person regrets a grant. The human in
the experiment was a script.

## Open questions

- Should a grant made by counting expire when unused? Proposed: after 90 days without use, with a notice.

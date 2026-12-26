# A10 · Ask others first, do not wait last

[简体中文](A10-ask-first.zh-CN.md)

| | |
|---|---|
| Status | **built** |
| Release | 0.3 |
| Tracked by | [#155](https://github.com/Danceiny/harness/issues/155), [#156](https://github.com/Danceiny/harness/issues/156), [#270](https://github.com/Danceiny/harness/issues/270) |
| Read against | `61ef2efb`, 2026-12-26 |

**What a task needs from other people is a record, and a task cannot be put down as blocked while nobody has been
asked.** A block names the sent ask that carries it, so an unrelated sent ask no longer releases the stop. An ask
past its date asks for one act — follow up, agree a new date, answer or withdraw — and each date is reminded only
once. `harness ask send` with no id sends every draft of the task.

## Requirement and scope

An account, a permission, a route, a review: whatever someone else must do is found early, sent at once, and followed
until it is answered. The [benchmark case](../case-hotel-benefits.md) (row 5) raised a missing supplier route on day 2,
escalated it on day 17, and still had it open on day 25.

Out of scope: approvals of irreversible actions (H5), and how decisions are queued for the human
([#155](https://github.com/Danceiny/harness/issues/155), [#156](https://github.com/Danceiny/harness/issues/156)).

## Design

### How it works today

- `asks.json` beside the task record holds each ask: what, who, what it is for, why it cannot be done here, by when.
  It is a draft, then asked, then answered or withdrawn.
- Four ways to send: `notify` runs the engineer's own command and fails if nobody took it; `engineer` writes to
  another engineer's mailbox on this machine; `human` and `other` record that a person was handed the text.
  `harness ask send` with an id sends that draft; with no id it sends every draft of the task.
- A block names the ask that carries it: `harness task block --ask <id>`. The ask must exist on the task and have
  been sent; a draft, an answered or a withdrawn ask is refused, saying what to do instead. A block that names no
  ask, or names one that is not sent, is refused by the stop gate, which says to add an ask, send it and name it.
  An unrelated sent ask does not release the stop.
- An ask past its `by` date needs one act: follow up (`harness ask followup <id> --note "…"`, optionally with a new
  date `--by`), agree a new date (`harness ask reschedule <id> --by <when>`), answer it (`harness ask answer`) or
  withdraw it (`harness ask withdraw --why`). The next check — the stop gate or the session brief — names the date
  and those commands once; the ask records `reminded_by` and `reminded_at` for that date, so the same date is never
  reminded twice, whichever check came first. A new date is silent until it passes, then reminds once; an answered
  or withdrawn ask never reminds. A follow-up on an overdue ask is itself the act for that date.
- The brief says "none recorded" with a reminder, or how many wait on others, since when, and how many are late; a
  late ask that has not been reminded yet adds the one act.
- The stop gate refuses a blocked task whose block names no sent ask, a draft older than 30 minutes, and an overdue
  ask (once per date).
- `harness economics score` shows the time spent waiting on others apart from the rest. Two asks open in the same hour
  count as one hour.

### Target

1. A block names its ask. Sending an unrelated ask no longer releases the stop. **Built.**
2. An ask past its date needs one act: a follow-up, a new date, the route that does not need it, or a withdrawal. The
   agent is told once per date, not at every stop. **Built.**
3. At task creation the agent goes through what the acceptance items need from others. This stays guidance; harness
   cannot know what is missing.

### Decisions and alternatives

| Decision | Alternative | Why |
|---|---|---|
| A record with a rule | A chat message and a promise | A promise ends with the session. The record is on the board for the next agent |
| Harness does not chase by itself | Send reminders on a timer | A message to a person cannot be taken back. The agent decides, within its authority |
| Union of waiting time | Sum over asks | Ten people asked at once are still one hour of waiting |

### Failure modes

- **"Sent" that was not sent.** With `human` and `other` harness records what the agent says. A reference to the message
  is optional.
- **A need nobody noticed.** An active task with no ask at all is never refused, only reminded.
- **An unreadable ask record.** The ask rule then says nothing; it does not block.
- **An answer that does not help.** An answer ends the waiting. If the task is still blocked, the gate asks again who
  has been asked: a block that names an answered or withdrawn ask is refused, and says to take the task up or ask
  again and name the new ask.
- **A reminder given and dropped by the budget.** The overdue reminder rides the mandatory part of the brief (the
  body of the default layout, the must-have block of the trimmed one), so a reminder recorded as given is shown.

## Implementation

### What exists

| Part | File | Symbols |
|---|---|---|
| Record, sending, answers | [asks.rs](../../rust/src/asks.rs) | `Ask`, `FollowUp`, `add`, `send`, `send_all`, `answer`, `withdraw` |
| Late asks, waiting time, line for the brief | [asks.rs](../../rust/src/asks.rs) | `overdue`, `waiting`, `line` |
| One act for an overdue ask, once per date | [asks.rs](../../rust/src/asks.rs) | `is_overdue`, `needs_reminder`, `due_reminders`, `record_overdue_reminders`, `reminder_text`, `followup`, `reschedule` |
| A block names its ask | [asks.rs](../../rust/src/asks.rs) | `block_ask_problem`, `require_for_block` |
| Block with the ask on it | [tasks.rs](../../rust/src/tasks.rs) | `Blocked`, `block_with_ask` |
| Stop rule and its grace period | [asks.rs](../../rust/src/asks.rs) | `gate_problems`, `gate_problems_in`, `DRAFT_GRACE_MINUTES` |
| Where the rule is applied | [hooks.rs](../../rust/src/hooks.rs) | `crate::asks::gate_problems`, `crate::asks::record_overdue_reminders` |
| The brief's reminder | [brief.rs](../../rust/src/brief.rs) | `crate::asks::record_overdue_reminders` |
| Mailbox between engineers | [brief.rs](../../rust/src/brief.rs) | `peer_pending`, `peer_reply` |
| Waiting time in the score | [economics.rs](../../rust/src/economics.rs) | `waiting_seconds` |

### What is left

1. Point 3 of the target stays guidance; harness cannot know what a task's acceptance items need from others.
2. The order and timing of what reaches the human: [#155](https://github.com/Danceiny/harness/issues/155) and
   [#156](https://github.com/Danceiny/harness/issues/156) have experiments outside the product; per-item reminders stay the
   default until a real pilot shows the target holds.

Both open items are outside [#270](https://github.com/Danceiny/harness/issues/270); its cases are built and tested.

## Evaluation

### Measures

| Measure | How it is counted | Target (proposed) |
|---|---|---|
| Time to ask | From the first record of a need to its sending, median and worst | Median 10 minutes, worst 30 |
| Late and untouched | Asks past their date with no act within one working day, over late asks | 0 |
| Found late | Asks created after half of the task's time is gone, over all asks | Falls against a baseline |
| Waiting share | Waiting time over wall time, from `harness economics score` | Reported, no target |

### Cases

| Case | Expected |
|---|---|
| Task blocked, nobody asked | Stop refused, with the command to ask |
| A draft written 40 minutes ago | Stop refused; at 10 minutes it passes |
| Task blocked on a route, a sent ask about a chair | Refused: the block names no ask, and the chair ask does not count. A block naming the route ask, sent, passes |
| A sent ask past its date, nothing done since | One request to act in the next check (stop gate or brief); the same date is silent after |
| The same ask, with a new date agreed | Silent until that date, then one request |
| An ask answered, the task unblocked | Silent |
| `harness ask send` with no id, two drafts | Both drafts sent, each printed as a single send |
| A task with no ask and no block | Nothing refused, nothing written |

### What was run

On 2026-12-26, at `61ef2efb` on macOS: `cargo test --lib` (all 1759 unit tests, among them the new
`a_block_names_its_ask_and_an_unrelated_sent_ask_does_not_release_it`,
`an_overdue_ask_is_reminded_once_per_date_and_followup_or_reschedule_moves_it`,
`a_blocked_task_is_released_only_by_the_ask_it_names`,
`an_overdue_ask_refuses_the_stop_once_and_a_new_date_silences_it_until_then`,
`an_overdue_ask_asks_for_one_act_in_the_brief_and_then_stays_quiet`,
`ask_send_with_no_id_sends_every_draft_of_the_task`,
`ask_followup_and_reschedule_record_the_act_and_move_the_date`,
`task_block_names_a_sent_ask_and_refuses_a_draft_unknown_or_answered_one`), the golden corpus, the docs tests and
`make verify` passed; the evidence ids are in the pull request. With the real binary in a scratch home and a fixed
clock, the cases above were run: the chair ask did not release the stop, the named sent ask did, an overdue ask was
refused once with the acts and then silent, a rescheduled ask was silent until its new date, two drafts went out on
`ask send` with no id, and a task with no ask and no block passed untouched. Every hint that sends the agent to
block now names `--ask <id>` after asking and sending.

[ATT-01](../../experiments/att-01/README.md) replayed 20 synthetic events through its queue for human decisions. It
contacts nobody and is not part of the product.

[ATT-02](../../experiments/att-02/README.md) compared per-item reminders with decision windows on the same synthetic
event streams: the main stream cut interruptions by 50.3% with nothing newly overdue or omitted, but 10 of 10,000
further synthetic days gained an overdue or omitted item, so per-item stays the default. Handling minutes are a model,
not a measurement, and no real person was timed. One command returns to per-item.

### What this cannot show

No real person was asked in any of these runs, so nothing here says that people answer sooner. The time to ask has not
been measured on real tasks. "An unrelated ask does not count" is enforced by the block naming its ask; harness does
not judge whether the named ask is about the need.

## Open questions

- Should `other` require a reference, such as a link to the message? Proposed: yes, since the record is otherwise only
  a claim.

# A10 · Ask others first, do not wait last

[简体中文](A10-ask-first.zh-CN.md)

| | |
|---|---|
| Status | **built** |
| Release | 0.3 |
| Tracked by | [#155](https://github.com/Danceiny/harness/issues/155), [#156](https://github.com/Danceiny/harness/issues/156), [#270](https://github.com/Danceiny/harness/issues/270) |
| Read against | `0491cb0`, 2026-12-24 |

**What a task needs from other people is a record, and a task cannot be put down as blocked while nobody has been
asked.** Two weak spots remain. Any sent ask satisfies that rule, even an unrelated one. And an ask past its date is
counted in the brief but asks nothing of the agent, which is how a day-2 question can still wait until day 17.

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
- The brief says "none recorded" with a reminder, or how many wait on others, since when, and how many are late.
- The stop gate refuses a blocked task with no sent ask, and a draft older than 30 minutes.
- `harness economics score` shows the time spent waiting on others apart from the rest. Two asks open in the same hour
  count as one hour.

### Target

1. A block names its ask. Sending an unrelated ask no longer releases the stop.
2. An ask past its date needs one act: a follow-up, a new date, the route that does not need it, or a withdrawal. The
   agent is told once per date, not at every stop.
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
  has been asked.

## Implementation

### What exists

| Part | File | Symbols |
|---|---|---|
| Record, sending, answers | [asks.rs](../../rust/src/asks.rs) | `Ask`, `add`, `send`, `answer`, `withdraw` |
| Late asks, waiting time, line for the brief | [asks.rs](../../rust/src/asks.rs) | `overdue`, `waiting`, `line` |
| Stop rule and its grace period | [asks.rs](../../rust/src/asks.rs) | `gate_problems`, `DRAFT_GRACE_MINUTES` |
| Where the rule is applied | [hooks.rs](../../rust/src/hooks.rs) | `crate::asks::gate_problems` |
| Mailbox between engineers | [brief.rs](../../rust/src/brief.rs) | `peer_pending`, `peer_reply` |
| Waiting time in the score | [economics.rs](../../rust/src/economics.rs) | `waiting_seconds` |

### What is left

1. The first two points of the target, and one defect ([#270](https://github.com/Danceiny/harness/issues/270)): the help of `harness ask send` promises to send
   every draft when no id is given, but the command answers "no ask in this task". The function for it, `send_all`,
   has no caller.
2. The order and timing of what reaches the human: [#155](https://github.com/Danceiny/harness/issues/155) and
   [#156](https://github.com/Danceiny/harness/issues/156) have experiments outside the product; per-item reminders stay the
   default until a real pilot shows the target holds.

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
| Task blocked on a route, a sent ask about a chair | Refused: that ask does not cover the need; today it passes |
| A sent ask past its date, nothing done since | One request to act; today only a count in the brief |
| The same ask, with a new date agreed | Silent until that date |
| An ask answered, the task unblocked | Silent |

### What was run

On 2026-12-24, at `0491cb0` on Linux: the seven tests of `asks.rs` passed, among them
`the_gate_refuses_a_block_nobody_heard_of_and_an_ask_left_unsent` and
`an_ask_past_its_time_is_named_and_a_withdrawal_says_why`. With the real binary in a scratch home, the first case was
refused. The chair ask released the stop, a late ask appeared as a count in the brief and also let the stop pass, and
sending without an id failed. The new behaviour in cases three to five is not built.

[ATT-01](../../experiments/att-01/README.md) replayed 20 synthetic events through its queue for human decisions. It
contacts nobody and is not part of the product.

[ATT-02](../../experiments/att-02/README.md) compared per-item reminders with decision windows on the same synthetic
event streams: the main stream cut interruptions by 50.3% with nothing newly overdue or omitted, but 10 of 10,000
further synthetic days gained an overdue or omitted item, so per-item stays the default. Handling minutes are a model,
not a measurement, and no real person was timed. One command returns to per-item.

### What this cannot show

No real person was asked in any of these runs, so nothing here says that people answer sooner. The time to ask has not
been measured on real tasks.

## Open questions

- Should `other` require a reference, such as a link to the message? Proposed: yes, since the record is otherwise only
  a claim.

# Engineering basics

[简体中文](fundamentals.zh-CN.md)

Good teams test before they say it works, know how to take a release back, look at it afterwards and stop the
harm before they look for the cause. These habits slip when time is short or somebody new takes over. harness asks
for them by name. They are on after `harness init`, with nothing to configure.

## What is asked, and when

Every task keeps the [Definition of Done](concepts.md#definition-of-done) it had: acceptance, verification,
committed, pushed, handoff. The rest appears only where it applies.

| Item | Asked | Met by |
|---|---|---|
| `scope` | from `module` (P6) up | `## Scope` in the handoff: who it is for, what shows it worked, what is left out |
| `reproduced` | when the title says a defect is fixed and code changed | one command of the task that failed and later passed, or `## Reproduction` in the handoff |
| `tested` | from `module` (P6) up when code changed; on any layer for [weighty changes](#weighty-changes) other than infrastructure | a test added or edited; for a change of data structure, a passing run named `integration`, `e2e`, `api` or `migrate`; or `## Tests` in the handoff |
| `reviewed` | from `system` (P7) up; on any layer for weighty changes | another agent session, or the human, read the change |
| `debt` | when the change adds a `TODO`, `FIXME`, `HACK` or `XXX` that names no task or issue | the marker names one, or is gone |
| `rollback` | from `module` (P6) up; on any layer when the change touches migrations, Terraform, Helm or Kubernetes files | `## Rollback` in the handoff |
| `rollout` | from `system` (P7) up | `## Rollout` in the handoff: version, steps, what goes first, who is told |
| `decided` | from `system` (P7) up; on any layer when data structure or a contract changes | an answered question, or `## Decisions` in the handoff |
| `observed` | from `system` (P7) up | a task left by `harness task watch` |
| `agreed` | from `cross_org` (P8) up | `## Owner map` in the handoff |
| `adoption` | `platform` (P9) | `## Adoption` in the handoff |
| `timeline` | on an incident | `## Timeline` in the handoff |
| `aftermath` | on an incident | `## Temporary changes` in the handoff, and a related task with a date that owns the cause |

The items asked by layer apply once the task has changed a file. A change to prose alone (Markdown and the like) owes no `scope`, `tested`, `reviewed`, `rollout`, `rollback`, `observed` or `adoption`. Each layer keeps the items below it. A task with no layer is P5 and owes none of these unless its files or an incident
ask for them. Set the layer with `harness task edit --layer system`. `harness dod list` shows what a task owes.

harness sees that a section says something. It cannot tell whether the plan would work: read it in review, or
try the rollback once and record it with `harness prove`.

## From question to sign-off

There is no requirement record to fill in. `harness task card` prints one page from what the task already holds, and
ends with what nobody has said yet.

### Questions somebody else decides

```sh
harness ask add "Do discounted orders refund pro rata?" --who "Li Si" --default "pro rata, rounded down"
harness ask answer Q-20260301-a1b2c3 "Yes, rounded down" --from M-4
```

Work goes on with the default. If the task closes before an answer, `harness done` and the report list it as assumed.
Once answered, the report says who decided what, when and in which message.

### Signing off

`harness dod attest` checks what it is given:

- A message that says the item is untested or wrong is refused, even when the rest of it is a yes. If the "no" is about
  something else, add `--quote` with the words that confirm this item.
- From P6 up, a passing run also needs `--quote`: words from its command or output, such as the name of the test. An
  unrelated green run has none.
- When a message is triaged as `change`, every item attested before it opens again. Items decided by a command simply
  run again.

This compares words. A person who writes "fine" without looking still passes, and so does a quote that names the right
test with the wrong assertion.

### Fixing a defect

Run the command that shows the defect with `harness prove` before the fix, and the same command after it. If the fix is
already in, take it out with `git stash` and run the command once. Fixes of typos, wording and formatting are not
asked. harness cannot tell a failure caused by the defect from one you caused along the way.

## Design, review and tests

### Weighty changes

What a change touches decides how carefully it is handled, whatever the layer says. These paths weigh more:

| Touched | Known by |
|---|---|
| Data structure | migration directories, versioned `.sql`, `schema.sql`, `schema.prisma` |
| A contract others call by | `.proto`, `.thrift`, `.avsc`, `.graphql`, files named `openapi` or `swagger` |
| What production runs on | Terraform, Helm, Kubernetes |
| Money or access | code with `payment`, `billing`, `refund`, `auth`, `permission` and the like as a word in its path |
| Your own core paths | [`[core] path`](configuration.md) |

A file named another way is not recognised: declare it under `[core]`. Tests and prose never weigh.

### Review by somebody else

`harness dod check` prints a digest of the change. A second agent session reads the diff, or the human says yes in the
chat. The session that did the work cannot sign.

```sh
harness dod add "The refund is not locked against a second request" -t T-20260301-refund    # each finding is an item
harness dod attest reviewed -t T-20260301-refund --review 3f9c2a1b77de0412 --evidence "read the diff for races and rounding"
```

A finding, or a comment on the pull request, becomes an item, so it is met, waived or removed with a reason. harness
does not read comments from GitHub itself. Editing the code after the review asks for it again. Editing tests does not.

### Something left for later

```sh
harness task debt "Retry is a fixed sleep" --cost "slow under load" --in 30d
```

This makes a task with a date. Put its id in the comment, `TODO(T-…)`. The task closes only when the id is gone from
the code. Markers that were there before are left alone.

## Going out

```sh
harness task rollout
```

One page before the release: what ships and which of it is [weighty](#weighty-changes), the steps, the way back, who
looks afterwards, what was only assumed, and what is not ready. It reads the records and releases nothing.

## After release

```sh
harness task watch "refund complaints stay under 5 a day" --in 7d
```

This leaves a task that comes due in a week, related to the one that shipped. Closing the first does not close the look.

## Looking back

```sh
harness retro -t T-20260301-refund
harness task improve "Refunds are rehearsed on staging" --in 14d -t T-20260301-refund
```

`harness retro -t` puts one task on a page: planned and actual time, waiting on others, what changed in what was
asked, what was signed off again, failed runs, the look after release, repairs since, and improvements with their
owner and date. Nobody fills anything in.

A defect is tied to the work it repairs when both changed the same code within 90 days, or are related with
`harness task relate`. `harness done` on the fix names the earlier task. The same file is a lead, not a cause. Tasks
closed before this version did not record their files, so only a stated relation ties them.

`harness task improve` leaves a task with an owner and a date. An overdue one shows on the board and in the look back.
An incident needs one, or another dated task that owns the cause.

## During an incident

```sh
harness incident "refunds fail for 40% of users" --fact "500s since 16:02" --done "error rate under 0.1%"
```

This opens an urgent task and asks the human to declare the incident, by sending `approve R-…`. Nothing changes until
they do. Once declared, the steps they prepared beforehand run without asking, and a notification follows each one.
Without a [notification channel](configuration.md), the use is only in the journal.

Prepare a step in quiet times, from a request it made:

```sh
harness auth grant --like R-20260301-a1b2c3 --incident     # human: this exact step, only while an incident is declared
harness auth grant shared-change --scope cluster:rollout-undo:prod/pay:deployment/refund --incident
```

- A prepared step is one action on one target. Taking `refund` back does not cover `ledger`, a restart, or going back
  to a chosen revision.
- It holds while the incident's task is open, for at most four hours. After that the human declares again.
- An agent can open an incident but not declare one. A task that calls itself an incident unlocks nothing.
- Red lines ask during an incident too: destroying data, secrets, permissions, money.

`harness playbook incident` is the method on one page, including what to do when a step cannot be taken back, such as
firmware already on devices.

## Switching one off

`[dod] disable = ["observed"]` in `.harness/project.toml` switches an item off for the project. The human is asked,
because it loosens the project's contract.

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
| `rollback` | from `module` (P6) up; on any layer when the change touches migrations, Terraform, Helm or Kubernetes files | `## Rollback` in the handoff |
| `decided` | from `system` (P7) up | `## Decisions` in the handoff |
| `observed` | from `system` (P7) up | a task left by `harness task watch` |
| `agreed` | from `cross_org` (P8) up | `## Owner map` in the handoff |
| `adoption` | `platform` (P9) | `## Adoption` in the handoff |
| `timeline` | on an incident | `## Timeline` in the handoff |
| `aftermath` | on an incident | `## Temporary changes` in the handoff, and a related task that owns the cause |

The items asked by layer apply once the task has changed a file. A change to prose alone (Markdown and the like) owes no rollback, look or adoption. Each layer keeps the items below it. A task with no layer is P5 and owes none of these unless its files or an incident
ask for them. Set the layer with `harness task edit --layer system`. `harness dod list` shows what a task owes.

harness sees that a section says something. It cannot tell whether the plan would work: read it in review, or
try the rollback once and record it with `harness prove`.

## After release

```sh
harness task watch "refund complaints stay under 5 a day" --in 7d
```

This leaves a task that comes due in a week, related to the one that shipped. Closing the first does not close the look.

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

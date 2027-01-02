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
| `reproduced` | when the title, or [the message the task comes from](#fixing-a-defect), says something is broken, and code changed | one command of the task that failed and later passed, or `## Reproduction` in the handoff |
| `measured` | when code changed and the title promises something faster or cheaper, or the handoff gives a gain in numbers | [one benchmark run before and after](#a-claim-of-speed), or `## Measurements` in the handoff |
| `tested` | from `module` (P6) up when code changed; on any layer for [weighty changes](#weighty-changes) other than infrastructure | a test added or edited; for a change of data structure, a passing run named `integration`, `e2e`, `api` or `migrate`; or `## Tests` in the handoff |
| `reviewed` | from `system` (P7) up; on any layer for weighty changes and for a path in `[risk.high]` | another agent session, or the human, read the change |
| `debt` | when the change adds a `TODO`, `FIXME`, `HACK`, `XXX` or `TEMPORARY(` that names no open task of yours and no issue | the marker names one, or is gone |
| `repaid` | on a task made by `harness task debt` | [a commit took its marker out](#something-left-for-later), or `## Repaid` in the handoff |
| `rollback` | from `module` (P6) up; on any layer when the change touches migrations, Terraform, Helm or Kubernetes files, or is [a release](#a-release) | `## Rollback` in the handoff |
| `rollout` | from `system` (P7) up; on any layer for [a release](#a-release) | `## Rollout` in the handoff: version, steps, what goes first, who is told |
| `decided` | from `system` (P7) up; on any layer when data structure or a contract changes | an answered question, a [bet](#judgement) on the task, or `## Decisions` in the handoff |
| `observed` | from `system` (P7) up; on any layer for [a release](#a-release) | a task left by `harness task watch` |
| `agreed` | from `cross_org` (P8) up | `## Owner map` in the handoff |
| `adoption` | from `platform` (P9) up | `## Adoption` in the handoff |
| `worth` | from `platform` (P9) up | `## Worth` in the handoff: what it brings and costs, what is not done because of it, what stops it |
| `parts` | when the task was [split into parts](#splitting-work) | every acceptance item is carried, checked or signed, and every part is done |
| `accepted` | only for [`field`](#what-you-work-as) | `## Acceptance` in the handoff: who confirmed which version, where and when |
| `versions` | only for [`device`](#what-you-work-as) | `## Versions` in the handoff: what was tried together, and what was not |
| `timeline` | on an incident | `## Timeline` in the handoff |
| `cause` | when the handoff states a root cause, on an incident or a task with hypotheses | `## Root cause` in the handoff cites a [confirmed hypothesis](concepts.md#what-happened-and-why), or says `Unknown:` |
| `aftermath` | on an incident | `## Temporary changes` in the handoff, and a related task with a date that owns the cause |

The items asked by layer apply once the task has changed a file. A change to prose alone (Markdown and the like) owes no `scope`, `tested`, `reviewed`, `rollout`, `rollback`, `observed`, `adoption`, `accepted` or `versions`. Each layer keeps the items below it. A task with no layer is P5 and owes none of these unless its files or an incident
ask for them. Set the layer with `harness task edit --layer system`. `harness dod list` shows what a task owes.

harness sees that a section says something. It cannot tell whether the plan would work: read it in review, or
try the rollback once and record it with `harness prove`.

### A layer is an angle, not a size

The layer is the height from which somebody thinks about the work. It does not follow from the number of files or lines,
nor from which files change: one line can be P8 work, and thousands can be P5. So harness never derives a layer from a
change. What a change touches is its risk, and [weighty changes](#weighty-changes) and [releases](#a-release) are asked
about on every layer.

An agent can raise a layer. To lower one it names the message in which the human said so:
`harness task edit --layer task --from M-4`.

### A release

A change that gives a package a new version is a release. It owes `rollout`, `rollback` and `observed` at every layer:
how it goes out, how it is taken back, and who looks afterwards. harness reads the version in `Cargo.toml`,
`pyproject.toml`, `package.json`, `plugin.json`, `manifest.json`, `composer.json`, `pubspec.yaml`, `Chart.yaml`,
`setup.cfg`, `gradle.properties`, `build.gradle` and `VERSION`. A dependency's version, a `-SNAPSHOT` or `dev` version
and a package among tests or examples are not releases. A release made only by a Git tag, or from `pom.xml`, is not seen.

## What you work as

```sh
harness engineer as            # the seven, and what each changes
harness engineer as founder    # human: choose one; an agent adds --from M-n
```

`harness setup --as founder` chooses it at the start. It changes the layer some items are asked from, who
`harness report` writes for when `--for` is missing, and the highest layer you own.

| Position | For | Asked earlier | Not asked by layer | Reports for |
|---|---|---|---|---|
| `founder` | a founding engineer, team of five or fewer | `observed` P6 | `reviewed`, `agreed`; `rollout` only from P8 | business |
| `ic` | an engineer in a large organization | | | lead |
| `owner` | the owner of a direction | `decided`, `observed` P6 | | lead |
| `lead` | a team lead | `decided` P6, `agreed` P7 | | business |
| `field` | an engineer who delivers at the customer's | `accepted` P6 | | business |
| `cio` | whoever answers for an organization's technology | `decided` P6, `worth` P7 | | business |
| `device` | software that runs on devices | `versions`, `rollout`, `observed` P6 | | quality |

What a change calls for by itself is the same for everybody: a founder's schema change is still read by another
session. No position drops `tested`. A position is not a grade: nobody is ranked by it.

## Splitting work

```sh
harness task fork "Refund service" --carries D1 --due 2d --no-focus
harness task fork "Ledger export" --carries D2 --after refund-service --no-focus
harness task needs ledger-export -t refund-service    # or order existing forks
harness task plan
harness task plan --all
```

A part says which acceptance items of the whole it carries. It starts with no layer of its own: it owes what its own
change calls for. `harness task plan` shows the parts, the longest line of parts that wait for each other, what is at
risk, who has to answer, which parts are waiting and for whom, and the items nobody carries. A part that waits for an
unfinished sibling is not offered by the queue or the board's next pick, and the board says what it waits for; a
dependency that would close a circle is refused. The whole cannot close before its parts are settled: a fork is
settled by `harness done`, or by `harness task cancel <fork> --why "<reason>"` (written into the parent's handoff; a
cancellation without a reason does not settle it). A fork taken up in a sibling worktree binds to that checkout and is
checked there. `harness task export <parent> --with-forks` carries unfinished forks to another machine. A task nobody
split is asked nothing and has no `forks` item.

At risk means late, no date, due after the whole, due before what it waits for, or more than half the time gone with
no item settled. `--all` shows only that and the open questions, over all your open tasks, and counts the rest.
harness does not estimate work: the longest line is counted in parts, not in days.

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
- From P6 up — and of a task that names no layer, which is read as P6 here — a passing run also needs `--quote`: words
  from its command or output, such as the name of the test. An unrelated green run has none. A task that says
  `--layer task` (P5) is not asked.
- A run that failed supports nothing, whatever it printed: citing one is refused with the run, its command and its exit
  code, not with the quote. Words taken from that run's own output are said to be there; the failure is what has to be
  fixed. A failed run named beside a passing one that shows the words is accepted, as before.
- A run that started before the task record was created supports nothing either, however green it is. Its result was
  already in hand when the item was written, so the item could have been written to fit the result rather than the
  result answering the item. The refusal names the run and says that, because what it costs the reader is running the
  command again under the task. A run started after the record is taken, the same command and all.
- When a message is triaged as `change`, every item attested before it opens again. Items decided by a command simply
  run again.

This compares words. A person who writes "fine" without looking still passes, and so does a quote that names the right
test with the wrong assertion.

### Fixing a defect

A title often hides the defect: "the count is wrong, please fix it" becomes "Count orders regardless of capitals". So the
message a task comes from is read too, and a defect it reports is kept on the task with the id of that message.
`harness task new` says at once what is asked, while the defect can still be seen. A message of more than 600 characters
is not read this way. It is matched by words, so some reports are missed; and where it takes a wish for a defect, say so under
`## Reproduction`.

Run the command that shows the defect with `harness prove` before the fix, and the same command after it. If the fix is
already in, take it out with `git stash` and run the command once. Fixes of typos, wording and formatting are not
asked. harness cannot tell a failure caused by the defect from one you caused along the way.

### A claim of speed

```sh
git stash                                                    # the tree the task began with
harness prove --label bench -- ./bench/orders.sh 40000
git stash pop
harness prove --label bench -- ./bench/orders.sh 40000       # the tree as it stands
```

Both runs must pass, with the same command on the same kind of machine. harness checks that and shows both ids, times
and the platform; it does not judge the numbers. Put the input size in the command, and let the benchmark print its
spread. A figure measured elsewhere, in production for example, goes under `## Measurements`: before, after, the source,
the input size and the machine. A gain claimed only in the chat is not noticed.

Describe behavior in a Scenario / Before / After table, one action per row. Put regression checks under How you know. If reporting measurements too, put the metric table second in the same section. Only measurements need Reproduce, Evidence and Limits.

| Scenario | Before | After |
| --- | --- | --- |
| Cite a previously merged PR in an answer | Stop treats the citation as a new delivery claim and blocks the answer | Stop recognizes the historical reference and allows the answer |

For a material measurement, put the result in the pull request body under `## Before / After`.
Print the section with `harness report --pr` and check the filled draft with `harness report lint --pr body.md`.
The numbers go in a table, one metric a row, so that the two number columns are read against each other:
`Metric`, `Before`, `After`. Write units beside values (e.g. `120s` and `45s`) or keep a separate `Unit` column after `Metric`. What a reader needs beside them — how to repeat the measurement, what
proves it, where it stops — is written under the table as `Reproduce`, `Evidence` and `Limits`, where it can
be as long as it has to be. Give actual values, both revisions or sources, the command, workload,
environment, repetition count and limitations. Keep enough detail to repeat the observation if a temporary
log or chat disappears. With no comparable baseline, write `unavailable — reason` in the `Before` cell,
report the observed value and make no gain claim. The lint checks the fields, in the table and in the list
the table replaces. Reviewers judge comparability and the numbers. Link the PR from the handoff and release
notes.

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

A file named another way is not recognised: declare it under `[core]`. Tests and prose never weigh. A path the project names in
`[risk.high]` is read by somebody else too.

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

This makes a task with a date. Put its id in the comment, `TODO(T-…)`. A new marker has to name an open task of yours, or
an issue. Markers that were there before are left alone.

```sh
harness task debt                                                # what is left here, when it is due, where it is
harness task debt "Drop the old column" --cost "two writes per order" --when "./scripts/old-readers-gone.sh"
harness task due 20d -t T-20260301-debt-retry --why "the release comes first"
```

- **Due.** On its date it moves up the board and the brief names it. With `--when`, also as soon as that command passes.
  The command runs with `harness dod check` and `harness done`, at most once an hour, and on `harness task debt --check`.
  Reading the board runs nothing.
- **Put off.** A later date needs `--why`. The second time the human decides: `--said M-…`. The first date and the count stay
  on record.
- **Paid back.** The task closes when a commit took the marker out and its acceptance is met. A marker that moved to another
  file, or went with its file, is listed as `look again`. When git cannot show the end of it, say what happened under
  `## Repaid` in the handoff.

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

## What you did, for you alone

```sh
harness growth                       # a draft from the last 180 days
harness growth --gaps --layer P7     # what the record does not show yet
harness growth --out ~/half-year.md
```

`harness growth` turns the record into a draft for a review or a promotion. For each piece of work it gives the
problem, who decided what, what was done, what came of it, repairs since and lessons. Every line ends with the task,
question, run or lesson that holds it. What nobody recorded is listed as not recorded: a missing result stays
missing. Everyday work is only counted. An evidence log deleted by age is marked, so set `[retention] evidence_days`
before you need it.

`--gaps` holds the record against a layer, by default the one above what you own. It names each kind of experience
that is on record, with the latest tasks, and each that is not. It gives no score and no percentage. Not on record can
mean done and not written down. P10 (`company`) shows little there: whether a direction was right comes out years later.

- It reads your own tasks in your own home. There is no option for somebody else's, and nothing sends it anywhere.
  Whoever can read your files can still read the record.
- `--out` writes a file only you can read, and refuses a place inside a git repository.
- The record cannot tell your work from an agent's or a colleague's. Say yourself what was yours, and read the draft
  for names and figures that may not leave the team.

## During an incident

```sh
harness incident "refunds fail for 40% of users" --fact "500s since 16:02" --done "error rate under 0.1%"
```

This opens an urgent task and asks the human to declare the incident, by sending `approve R-…`. Nothing changes until
they do. Once declared, the steps they prepared beforehand run without asking, and a notification follows each one.
Without a [notification channel](configuration.md), the use is only in the journal.

When the message a task comes from sounds as if people are harmed right now ("the page is down for the whole office"),
`harness task new` says so in one line, with the command that makes this task an incident:
`harness task edit --severity incident --severity-evidence "…"`. From then on the task owes a timeline and an owner for
what is left. It is not an incident until somebody who read the message says so, and this declares nothing: prepared steps
still need `harness incident` and the human's word.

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

## Dates that hold

```sh
harness estimate                     # your dates of the last 90 days
harness estimate --days 180
```

Is your plan usually right, and do you say so before the date when it is not? `harness estimate` reads the finished
tasks you gave a date, in every project: the habit is yours, and one project alone rarely has enough of them. It shows
how long they took against the plan, as a median and the middle half, so that one runaway task does not carry the
result. It names the tasks furthest off, with what is on record: waiting on others, pauses, changes in what was asked,
failed runs. With fewer than 5 it shows no typical value.

- The plan is the first date you gave. A later date does not improve the numbers.
- What happened is the time on the calendar from giving the date to closing the task. Time worked is not recorded per
  task, so nights, waits and pauses are in it.
- Left out and counted apart: tasks with no date or only that of the task they came from, dates given when more than
  half the work was over, parts of a task that is counted whole, incidents, looks after a release, debts, improvements,
  cancelled tasks, and times that do not add up. Open tasks past their first date are counted apart too; the numbers
  look better without them.
- For the tasks that ended late, it says in how many the date was changed before it passed. A slip told only in the chat
  is not on record, and the page says so.

When you give a task its first date (`harness task new --due`, `harness task fork --due`, `harness task due`), one line may follow:

```text
Your last 9 plans took about 1.8 times as long (1.3 to 2.6): `harness estimate`
```

It comes only after 8 plans or more, when at least three in four ran over by a fifth or more. It changes no date and
stops nothing. Dates that turn out too generous draw no line.

The page is for you alone, like `harness growth`: it reads your own tasks in your own home, names nobody else, compares
no people and sends nothing. Whoever can read your files can still read it. Tasks differ, so the numbers say what
happened, not why. The record cannot tell a date you chose from one you were given, nor your work from an agent's.
`harness playbook estimating` is the method: a range instead of one number, a promise apart from an estimate, and how to
say that a date is at risk.

## Judgement

```sh
harness judge                        # before you start: is it worth it, what may it cost, who decides
harness judge test                   # one fork on the way
harness judge option --layer P8      # the same work from another height
```

Most of an engineer's judgement is not one big decision. It is the everyday forks of the work:

| Fork | What it is about |
|---|---|
| `worth` | Is it worth doing, and from which height? |
| `budget` | What may it cost, in time, money and people's attention? |
| `who` | Who decides, and who has to know? |
| `option` | Which way, and what carries that choice? |
| `test` | Where is it likely to be wrong, and what would show it? |
| `turn` | Go on, take another way, or stop? |

At each fork `harness judge` prints one question, the one that fits the title and goal of the work, with where to look and
what a good answer looks like. It gives no verdict and no score, and nothing refuses to go on without an answer.

The situation is found by the words of the title and goal, and those often miss. So the page also lists the other
situations it knows at that fork, and whoever reads it names the right one: `harness judge option --scene contract`.

**The layer changes the question, not the size of the work.** Take an import that failed twice this month because of one
bad row. Seen from P5, the question is which row broke it, and which test fails without the fix. Seen from P7, it is why one
bad row can stop a whole night's work, and who notices before the customer does. The change may be the same ten lines; what
is looked at, and what comes after them, is not. The page uses the task's layer (`harness task edit --layer`), and
harness never suggests one.

**What is already known** stands under the question as `Known:`, at most three lines, each with its source: the words it
was asked for in, how work like it ended and how long it took, whose files it touches, who has not answered yet, a decision
on record, files that were repaired often, runs that failed in a row. Where there is nothing, nothing is said. Work is taken
for alike by the words of its title, so some is missed and some may be beside the point. Git gets half a second for the
whole page, and what it could not tell in that time is left out.

### Taking a call

```sh
harness judge take option "One queue for all customers" --why "the largest one sends 40 a minute"
harness judge take option "One queue per customer" --why "two contracts promise it" --from M-4
```

A call is what is done and the fact it rests on, kept beside the task. From an agent it is a proposal. With `--from` and the
human's own message, or in the human's own terminal, it is the human's, and that one stands whatever an agent proposes later.
Nothing is edited: when the human chose something else, both stay, and `harness judge` on the next work like it shows what
was proposed, what the human chose, and why. This difference is what teaches the next proposal. The message is quoted, so
anybody can see whether it says that.

**The human only has to say it.** "No, one queue per customer" is triaged like any message. When it is a decision, a change
or feedback, and a proposal on that task still waits for the human's word, `harness inbox triage` names the proposal and
prints the command that keeps the answer. Whether the message answers it is for the agent to read; harness does not guess.

**An answer to a recommendation is kept without a command.** An agent that has to wait for you writes down what it would do
(`harness task block --recommend "…" --ask Q-…`) and closes the ask when you answer (`harness ask answer Q-… "…" --from M-4`).
The two are put side by side: on the next work like it, `harness task new` and `harness judge` show what was recommended and
your answer in your own words. If the agent named no message, its note of the answer is shown, and said to be that. A bare
"go" is left out. Harness does not say whether you agreed; whoever reads the two sees it. A proposal that was only said in
the chat is on no record.

**What is changed again and again comes back without a like title.** When the human changed the call at one fork on two or
more tasks in half a year, `harness judge` says so at that fork on any work, with the last one. `harness growth` shows you
all of them by fork, for you alone; from the third at one fork it asks whether there is one rule in them. A rule becomes a
[lesson](concepts.md#passing-on-what-you-know), which is at hand in the next session and can be passed on. `harness retro -t`
shows those of one task. Both pages list the answers to recommendations too. There is no rate, and an agreement is not counted.

`harness task new` names `harness judge` in one line from P6 up. A smaller task gets that line only when the human changed a
call on work like it, or such work was called off or had to be repaired. A call is no item of the Definition of Done, and
one on `option` does not meet `decided`.

### A budget that speaks

```sh
harness judge take budget "Two days" --why "ten people use the export" --stop-at 2d
harness judge turn
```

`--stop-at` is the point at which to think again. When it is past and the task is still open, the session brief says so in
one line, once. `harness judge turn` then shows what the budget was taken for, next to what has happened since. Going on is a
fine answer, but it takes a new call with its reason, and the old one stays in sight. If the human set the budget, only their
new word moves it.

It is not one of the other limits. The task's date (`--due`) is what others count on, and sets the
[mode of the clock](concepts.md#the-clock). The [reward indicators](economics.md#landed-evaluation) look at a task's time and decision
messages from outside. A [round budget](economics.md#round-budgets-reserve-settle-reconcile-a3-accounting) caps tokens and
refuses the next call. This one is what you thought the problem was worth, and it refuses nothing.

### Bets, the last step

```sh
harness bet add "Keep the queue in Postgres" --over "Kafka" --expect "the lag stays under a second" --in 30d
harness bet list
harness bet settle B-1 --missed --saw "4 s at the month's end"
```

For the few choices that are hard to take back, a call is not enough: whether it was right is not a check that passes. What
harness can do is hold the choice against what came of it. Before you know, you write down what you chose, what lost, what you expect to see and when to look. On that
day the session brief says so in one line, and the outcome is put beside the expectation. Choosing not to do something is a
choice too.

- The expectation cannot be edited, and the first outcome stands. What you learned since is a new bet.
- That it held is said on its day or later. An agent has to name a run that passed after the bet was made or the human's own
  message; the human says it in their own terminal. A miss, or that nobody can tell, can be said at any time by anybody.
- A bet also says whose call it was: an agent's, or the human's with the message it was made in (`--from M-4`).

An earlier call comes back when it is useful: a new bet or a new task on something like it gets one line with what was
expected then and what was seen, a miss first. `harness growth` and `harness retro -t` show the bets of their time or task.

Nobody has to bet. A bet on the task meets `decided`, since it holds the choice and what lost. From P7 up, `harness done` asks
once how you will know that the decision was right, if no bet says so. A few a month are enough, for what is hard to take back.

What it cannot tell: whether the expectation was worth having, or whether a good end was skill or luck. The page shows pairs
and counts, no rate and no score. Two choices are taken for alike by the words they share, so some are missed and one may
be beside the point. The bets are in your own home, and nothing sends them. `harness playbook judgement` is the method, with what
each layer asks.

## Upkeep

```sh
harness upkeep
```

What a system needs although nobody asked today. Each line has the fact behind it, where the fact comes from, and the
command that would make it a task. harness runs none of it and files none of it. With nothing due it says so in one line.

| Due | When | The fact |
|---|---|---|
| Dependencies | the last commit that touched a tracked lockfile is more than 90 days old | git |
| A check that goes both ways | the same command passed and failed on the same commit, with nothing uncommitted, within 30 days | harness's record: both runs |
| What the project declares | no passing run of its command within its period, its latest run failed, or its date is near | harness's record, or the declaration |

What only people know is declared once, in `.harness/project.toml`:

```toml
[[upkeep]]
name = "restore rehearsal"
every = "90d"                            # days or weeks
check = "scripts/restore-rehearsal.sh"   # its passing run is the fact

[[upkeep]]
name = "certificate of shop.example.com"
until = "2027-03-01"
before = "30d"                           # due this long before the date; 30d when left out
who = "the platform team"                # optional: whom to ask
```

A rehearsal's turn ends with a passing run of exactly that command, from the root of the project: `harness upkeep`
prints the `harness prove` line. There is no way to mark it done. When another system or person does the work, let
`check` read their result, such as the date of the last rehearsal report. For a certificate, a `check` that asks the
certificate itself (`openssl x509 -checkend`) is better than a date somebody has to keep right.

An item with a mistake in it is reported by name, and the others still count. Adding an item is free. Changing or
removing one asks the human, because it would tick off the duty by hand; until then the accepted one counts.

The session brief looks once a day per checkout. It gives this one line, only when something is due that it has not
named in the last 30 days and that no open task has in hand. `harness playbook upkeep` says what to ask about it on each layer.

What it cannot tell:

- An old lockfile is not a vulnerable one, and a recent commit to it may have updated little. harness looks nothing up
  online: run your ecosystem's audit tool.
- A shallow clone has no reliable dates, so it says "no data". Lockfiles among tests, examples and vendored code are left out,
  and only the first 20 are read.
- A check that went both ways may fail because of the test, a service, the network or an ignored file. Runs that were stopped or
  never started are not counted, nor are runs with uncommitted changes, because their content is not known to be the same.
- The record is this engineer's on this machine: a colleague's rehearsal does not show. Runs older than
  `[retention] evidence_days` may be gone, so keep them longer than the longest `every`.

## Taking on a system

```sh
harness takeover                       # the whole repository
harness takeover rust/src --days 180   # one directory or file
```

For a system nobody can explain any more, and for whoever is new to one. `harness takeover` puts on one page what git,
the files and your own record already say, needs nothing configured, runs nothing of the project's and writes nothing:

- how it is run and verified: the declared gate, checks and operations, and when each command last passed;
- where to start reading: documents that name it, entry points, and the code changed most and repaired most in the last
  365 days (`--days`);
- decisions, open tasks, debts, incidents, root causes, memories and lessons that touch it;
- who can be asked: the owners you declared, else those in CODEOWNERS, else up to five names from the latest commits, in
  the order of the alphabet and without a count;
- **what could not be found**, one question each. That list is the work of a takeover.

It ends with a line that makes a task of these questions, for you to run or not. What you find out goes where harness keeps
things already: `harness memory add`, `harness template adr`, `harness playbook add`. `harness playbook takeover` is the
method: run it first, follow one real request, change something small, write down what you had to find out. It also says
what to ask whoever leaves, when not to rewrite, and how to bring somebody in.

What the page cannot know:

- An entry point is known by its file name, a repair by the words of the commit. Neither is proof.
- The record is yours, on this computer. Runs and tasks of others are not in it. A task touches a directory when its files
  or its text name it.
- An old file is only counted. Whether much depends on it, and who uses the system from outside, harness cannot tell.
- A name in a commit can be wrong, a program's, or of somebody who left.
- It reads the latest 5000 commits and 300 tasks, and gives git 15 seconds for each answer. What was cut, or is missing in a
  shallow clone, is named.

## Reading somebody else's change

```sh
harness review refund-lock                    # a colleague's branch, after `git fetch`
harness review v1.4..v1.5                     # any two commits, branches or tags
harness review -t T-20260301-refund           # a task here: its record, and how to sign
harness playbook review                       # how to read it, and how to write a finding
```

A task review checks current Git and LayerFS changes automatically. It discovers nested repositories once per page.
A new review reads the workspace again. A dirty index, an untracked file or an uncertain baseline requires the full
snapshot. Complete LayerFS change lists save a query. Truncated lists are paged, and unreadable inputs cannot
validate an earlier check. Verification and signing still make their own observations.

The local `review-history` directory holds bounded counts keyed by file digests for the frequent-change hints.
Only a matching commit history can reuse them. A review taking at least one second also replaces
`review-last-slow.json` in the machine home. For individual measurements, `HARNESS_REVIEW_TIMING=1` prints
the same counters on standard error. Times are inclusive microseconds. Git includes child launch and wait,
so these numbers overlap. The record contains no command arguments or filenames. Existing consent settings
apply to the aggregate command latency buckets. The breakdown stays local.

One page with the facts a reader starts from. harness reads them from git and the record. It runs nothing of the change
and checks nothing out. This works in a repository that never saw `harness init`.

- **What it touches.** The files, [the weighty ones](#weighty-changes), and whose they are by `[[owners.area]]` or `CODEOWNERS`.
- **Tests and checks.** Code that changed while no test did, tests lost or skipped, and a verification command that no
  longer runs what it ran.
- **Changed often.** Files that at least three commits of the 90 days before say they repaired (a quarter of their commits
  or more), or that changed ten times and three times as often as the usual file.
- **What the author says.** Commit subjects and, for a task, its scope. These are claims, and stand apart from the facts.
- **Not seen.** What harness could not read or cannot know.
- **Questions.** Only those a fact above asks for. A change to a README gets none.

The change is compared from where it left the main branch, like a pull request. The main branch is `[project] base`, else
what `origin` calls its default, else `main` or `master`. harness does not fetch: it sees what you last fetched.

There is no verdict, no score and nothing about the author. The page signs nothing: [the rule above](#review-by-somebody-else)
stands, and the session that did the work cannot sign.

**Limits.** harness counts tests and assertions, so one replaced by a weaker one is not seen. Paths and commit subjects are
matched by pattern: a payment file named `utils.py` is not called weighty, and a repair whose subject says so in no known
word is not counted. Tests are not counted when more than 300 files may hold them. For a branch, only commits count; for a
task, uncommitted work does too. Comments on a pull request are not read.

## Switching one off

`[dod] disable = ["observed"]` in `.harness/project.toml` switches an item off for the project. The human is asked,
because it loosens the project's contract.

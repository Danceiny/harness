# Concepts

[简体中文](concepts.zh-CN.md)

harness has few moving parts. This page explains each one, why it exists, and the commands that touch it.

- [Engineer](#engineer)
- [Project](#project)
- [Task](#task)
- [Definition of Done](#definition-of-done)
- [Evidence](#evidence)
- [The clock](#the-clock)
- [Handoff](#handoff)
- [Inbox: the front desk](#inbox-the-front-desk)
- [Model tiers, delegation and driving](#model-tiers-delegation-and-driving)
- [Memory and lessons](#memory-and-lessons)
- [Leases and reclamation](#leases-and-reclamation)
- [Reports](#reports)
- [The journal](#the-journal)

Authorization has [its own page](authorization.md).

## Engineer

An engineer is a directory — `~/.harness` unless `HARNESS_HOME` says otherwise. It holds everything that
belongs to *who is working* rather than *what is being worked on*:

| File | What it is |
|---|---|
| `engineer.toml` | Identity (name, role, focus, language), model tiers, notify channel, retention |
| `policy.toml` | The authorization policy: scenarios, thresholds, tripwires |
| `auth.json` | Requests (each naming the checkout it came from), the counts towards standing grants, and the grants |
| `contracts/` | The project contract this engineer accepted: one file per place, one record per checkout |
| `tasks/<id>/` | One directory per task: `task.json`, `HANDOFF.md`, `asks.json` — the only place task records live (never committed) |
| `projects/<project>/checkouts/<checkout>/` | DoD cache, last verdicts and detected gate, per checkout |
| `memory/*.md` | Long memory, one fact per file |
| `lessons.jsonl` | Mistakes written down, and how often each came back |
| `distilled.jsonl` | What a model proposed to remember from past sessions, until you decide (→ [past sessions](sessions.md#what-they-are-worth-remembering)) |
| `playbooks/*.md` | The engineer's own playbooks, one page each |
| `exchange.json`, `exchange/` | The repository shared with other machines, what is passed on through it and taken in; and its checkout |
| `evidence/<project>/<day>/` | Every recorded verification: command, output, exit code, commit |
| `leases.json` | What tasks started and have not yet given back |
| `calls/` | When each `git worktree add` and `docker compose up -d` of a session began; those older than a week go when the next one begins |
| `journal/` | An append-only log of what happened |
| `inbox/<project>.jsonl` | The human's messages and how each was triaged |

One home is one engineer. Two servers are two engineers; a second `HARNESS_HOME` on the same machine is a
second engineer there. They share nothing unless you copy it. `harness setup` creates one, `harness whoami`
shows it, `harness doctor` checks it. Hooks name no home — they inherit `HARNESS_HOME` from the environment
the agent tool was started in — so the second engineer's sessions are the ones started with it set.

The role matters: it is in every session brief, so a "release engineer" and a "frontend engineer" on the same
repository start from different instincts.

**Several engineers on one machine.** `harness engineer add <name>` makes another engineer beside this
one, with a home of their own; `harness engineer list` shows them and the routes that send directories to
each. They share nothing by default — and that is still the rule for authority and memory. The
collaboration surface is explicit and file-based:

```sh
harness board --team                                    # every engineer here and their open tasks, read-only
harness task transfer T-… --to <engineer>               # hand one open task to them: the record moves, owner changes
harness ask send Q-… --channel engineer --to <engineer> # deliver an ask to their mailbox
harness ask reply Q-… "<what was done>"                 # answer a peer ask: the reply goes back to the asker
harness evidence show E-…                               # reads a peer's record by id when you have none (SHA-bound)
```

`harness brief` shows the peer asks in your mailbox and any reply to your own. Another engineer's
authority files are never touched (→ [authorization](authorization.md#what-an-agent-cannot-do)).

**Worker record.** Beside `engineer.toml` an engineer home can hold `worker.json`
(`harness.worker/v1`): the worker id, its organization and owner, the round whose ledger holds its
budget, and the history of executions — which agent tool and version ran each step, with its
evidence id and an authority digest — and of deliverables, content-addressed under one delivery
key. It is how the same work continues when the executing tool changes (→ [worker record](worker-record.md)).

### Team progress summaries across machines

`harness board --team` reads the engineers on this machine only. When the team works on separate
machines, each engineer exports a read-only summary (`harness.team.summary/v1`): open items with
their deadlines and blockers, pending decisions, and evidence ids. A preview is the default — nothing
is written until `--out FILE` names a file — and `--dry-run` previews even with `--out`.

```sh
harness summary export                                  # preview, nothing written
harness summary export --out alice-summary.json         # write this engineer's summary
harness summary merge alice-summary.json bob-summary.json   # order the team's open work
harness summary merge --stale-after 2h --out team.json alice-summary.json bob-summary.json
```

`harness summary merge` writes one file ordered by overdue risk and waiting-on-decision; each
source's `generated_at` is kept on every item, and a source older than `--stale-after` (default
`24h`) is marked `stale: true`, `latest: false` and ordered after fresh ones. A fresh summary of
the same engineer supersedes that engineer's older one. What never leaves the machine: per-person
counts of interceptions, corrections or messages (a count used for ranking would teach engineers to
route around the harness), message bodies, commands, logs and absolute paths. Common sensitive
values (phone numbers, resident ids, keys) are replaced with `[redacted]`. Files only: no service,
database or dashboard.

## The session brief

A session starts (or resumes, or is compacted) with the brief: who you are, the time, the task in hand,
and what in the brief changes what you do next. `harness brief` prints it; the session-start hook injects
the same text. The budget is `[brief] max_chars` characters (2400 by default).

Two layouts exist, chosen by `[brief] mode` in `engineer.toml` or one run with `harness brief --mode`:

| Mode | What it prints |
|---|---|
| `default` | Keeps the header, task and pending approval IDs (`Waiting:`). Other open work, untriaged messages and reminders use the remaining space. |
| `trimmed` | Keeps authorization (`Auth:`), goal, open items and next step. Shortens optional lines and skips reminders on resume and compaction. |

Both layouts read pending requests for the current project. The character budget is soft for required
fields. If the approval list alone exceeds the budget, the brief drops scenario names first. It keeps all IDs
when a compact list takes less space than a warning. Otherwise, on overflow, it keeps at least
the first ID, reports how many more are pending and directs the
reader to `harness auth list`. Check those requests before acting. Reading a brief grants no permission.

When the `harness` on `PATH` is older than the checkout the session works in, the brief adds one line naming
both versions and the headlines of what the checkout's `CHANGELOG.md` says was merged since: the behaviour
the binary it runs may not have. The check reads `rust/Cargo.toml` and the binary on `PATH` offline and
says nothing when there is no harness checkout, no `harness` on `PATH`, or the versions are equal or the
one on `PATH` is newer. `harness doctor` names the binary on `PATH`, its version and whether it came from
a release tag or a build of a checkout.

The frozen RSI-008 check still vetoes a brief missing any pending ID, contract weakening, blocked task's
reason or need, goal, open item or next step. A pointer to omitted IDs still fails that check.

## Project

A repository joins with `harness init`, which writes `.harness/project.toml` — the project's contract:

- `[gates] verify` — the one command that says "this tree is good". `init` finds it (`make verify`,
  `npm run test`, `cargo test`, `go test ./...`, `pytest`, …) and you can change it.
- `[[gates.part]]` — a part of that command, and the files it reads: see below.
- `[risk.low]`, `[risk.high]` — which changes owe less than the gate, and which owe more: see below.
- `[[dod.item]]` — extra Definition-of-Done items for every task here.
- `[tools.<name>]` — the project's operations, runnable with `harness x <name>`. An entry of the same name in
  `engineer.toml` gives way to it, except for the approval it asks for: that is kept.
- `[[auth.rule]]` — project-specific irreversible actions.

Until a repository has this file, harness is silent there: no hook says or blocks anything.

### Projects and the engineer home

The engineer and the board are machine-level and span repositories: tasks, memory, evidence and the
closure record live in the engineer home (`~/.harness`), never in a repository. A project is a place the
engineer works, not a precondition for using harness. The engineer home keeps a small registry of the
projects this engineer knows (`projects.json`, schema `harness.projects/v1`: id, name, absolute roots,
last seen) and the current project (`current-project`). `harness init` registers a repository when it
adopts it; `harness project add <path>` registers one by hand; `harness project list` shows the registry
and any state directory under `projects/` that is not registered; `harness project use <id>` selects the
current project and `harness project use --none` clears it; `harness project current` shows it. The state
under `projects/<id>/` is never moved, renamed or deleted by these commands.

Which project a command is about, in order:

1. `HARNESS_PROJECT`, or a repository reached with `-C <dir>` / `--cwd <dir>` (these are explicit);
2. `--project <id>`, a global option before the command (`harness --project harness evidence list`),
   resolved through the registry;
3. the repository the working directory is in — an adopted one wins over the current project, so
   stepping into a repository gives you that repository's context;
4. the current project (`harness project use <id>`), when the working directory is in no repository and
   its recorded root is still on disk (a root that is gone is reported, not used);
5. otherwise: none. Read commands (`evidence list`, `lane list`, `brief`, `board`, `task list`,
   `memory list`, `record`, `retro`, `whoami`, `doctor`) say so and, where a listing is empty, print the
   known projects and how to select one, exit 0. Commands that act on a code tree (`verify`, `prove`,
   `delegate`, `drive`, `lane start`, `x`, …) fail with an error that points at `harness project use <id>`
   and `--project <id>`.

Hooks are not part of this: they still use the repository the working directory is in and stay silent
outside an adopted repository, whatever current project is selected. And project-scope wiring
(`harness integrate --scope project|local`) writes into a repository only for an explicit choice — the
repository you are in, `-C`, `HARNESS_PROJECT` or `--project <id>` — never for the registry's current
project alone.

**Verify only what a change can break.** Name the parts of the gate and what each one reads:

```toml
[gates]
verify = "make verify"

[[gates.part]]
id = "web"
run = "make test-web"
reads = ["web/**", "api/schema.json"]

[[gates.part]]
id = "rest"
run = "make test-rest"
reads = ["**", "!web/**"]
```

While editing, `harness verify --part web` checks just the accepted `web` part, even before the first full run.
It can reuse a matching gate or development pass. Changes outside its inputs cost no test run, except that
unclaimed files count as inputs to every part. A live part always runs. When the tree or declared inputs
cannot be read, the whole gate runs instead. A development pass never verifies the gate, even if you check
every part this way. Run `harness verify --whole` for fresh full evidence. Use `--part` locally without
`--whole`, `--publishable` or `--workspace`.

The first `harness verify` in a checkout runs `make verify`; its pass counts for every part. After that a part
runs again only when a file it reads differs from the tree it last passed on. `harness verify`,
`harness dod check` and `harness done` all decide this way. The comparison is by content, not against a branch.

- A changed file that no part reads runs the whole command. So does a change that touches every part.
- The output of `harness verify` names which parts ran, with the changed files each reads, and which parts
  stood on an earlier pass. When it runs the whole command instead, it says why: no part has passed in
  this checkout yet (a fresh worktree starts with no receipts), the tree or declared inputs could not be
  read, the change touches every part or a path no part reads, a part runs the whole command itself, a
  contract change the human has not accepted yet (the whole gate runs under the terms in force, never a
  part under a pending one), or `--whole` was asked for. A project that declares no parts keeps the output
  it had before.
- `harness verify --part ID` prints as a development `check`, and a development pass never counts as a
  verification receipt for `harness verify`, `harness dod check` or `harness done`. `harness init` and
  `make docs-check`-style entries stay valid only for what they are: a fast local check.
- `reads` must name everything that can change the part's answer, shared code and fixtures too. harness cannot
  check that. Start from `**` and leave out with `!` what you know does not matter.
- Files git ignores, and tools outside the repository, are not seen (a mounted
  [LayerFS Workspace](integrations.md#layerfs--workspace-identity) sees the ignored files).
  `harness verify --whole` runs everything, and if it fails, what was remembered for this tree is dropped. Keep the whole command in CI.
- Adding or changing parts lets the gate skip work, so it is a question for the human like any other weakening.

**Verify as deeply as the change is risky.** Name the paths of each level, and the checks it owes at least:

```toml
[risk.low]
path = ["docs/**", "*.md"]          # when nothing else changed,
run = "make docs-check"             # this runs instead of the gate

[risk.high]
path = ["payments/**", "migrations/**"]   # when any of these changed,
run = ["make e2e", "make migrate-dry"]    # these run on top of the gate
```

The level comes from what the task changed, committed or not. One file outside `low` and the gate
runs; one file in `high` and the task has a `risk` item. What is at stake counts too: a task whose severity is
above the ladder's lowest class is never low-risk, and one at layer `system` or above is high-risk. A project
that declares no level is verified as before.

- **The levels are a baseline; one task can leave it while it runs.** When you say "just the quick checks" or "test this
  one thoroughly", the agent records it: `harness task depth light|full|deep --from M-n`, and `auto` goes back. An agent may
  ask for more on its own. Less takes your message, and even then a high-risk file keeps its checks.
- **Ask for a test level where unit tests prove too little.** Give a `[[dod.item]]` a `level` (`unit`, `integration`, `api`,
  `e2e`) and `[risk.high]` the lowest one, `level = "integration"`. A new query in a high-risk path that only unit tests
  cover then stays open, and the `risk` item names the missing level. A pass counts on the tree it was made on. The label
  is a claim: harness does not see whether the test uses a real database. Changing the label of an accepted check asks you.
  `harness init` drafts the levels it finds in the names of your scripts, as comments; `harness bootstrap --environments`
  prints the same drafts for a repository that is set up already.
- Only the human waives the high-risk checks: `harness dod waive risk --why "<why>"` in their own terminal, or by an
  agent that names their message (`M-…`) in `--why`. The waiver is on the record, and ends when the change
  touches another high-risk file.
- Adding or changing `low`, and taking a path or a check out of `high`, is a question for the human. More
  `high` applies at once. A script behind any of these checks is watched like the gate's own.
- `harness retro` shows the share of working time that went to checks. It needs a tool whose hooks report the end
  of a turn.

A project can make an engineer stricter. It cannot grant authority: a project rule with `decision = "allow"`
is ignored and reported. And it cannot quietly loosen itself: the engineer remembers the contract it accepted
for each checkout, and a change that weakens it — another `verify` command, a check or tripwire removed, an
owner area removed or changed, an operation's approval dropped, a generic item switched off — is a question for the human, not in force until they say yes
(→ [the project contract](authorization.md#the-project-contract)).

## Task

A task is the unit of work: a title, a goal, a deadline, a priority and a Definition of Done.

```sh
harness task new "Add retry to the payment client" --due 3h \
    --dod "Idempotency reviewed with the payments owner" \
    --check "Retry tests pass :: make test-retry"
```

**Priority** starts at P2 for ordinary work. An estimate such as `--due 3h` in the example above tells the
clock how much time is available. Neither approaching that deadline nor missing it makes a task P0.
Use `--not-important` for P3 work that can wait. Reserve `--why-important` for a P1 commitment or business
impact. A prerequisite can inherit the priority of work it blocks.

**P0 requires action now.** Record ongoing damage with `--harm now --why-urgent "orders are failing"`.
After recovery, run `harness task edit --harm none` and reassess the follow-up. For an irreversible window,
supply the latest safe start (`--critical-at`, an absolute ISO timestamp), closing time (`--due`) and
consequence of missing it (`--why-urgent`). The window alone qualifies only from that start until closing.
Use `harness board` to check the [priority and its reasons](requirements/M1-priority.md).

**Say why.** `--why-urgent` and `--why-important` record the reason, on `harness task new` and `harness task edit`; the
board shows it, and names what was claimed without one. `--goal` says for whom the work is and what changes for them,
and is a reason like the others. Without any, the session brief and the work order say that there is nothing beyond the
title, and what to do about it: write it down in the human's words if they said more (`harness task edit --goal "<for
whom, what changes>"`), else state the assumption, go on, and ask. A part without a reason of its own takes that of the
whole; a goal that only repeats the title is none. A task marked `--not-important` is not asked for one. `--harm now`
says damage is under way (it needs a fact: `--why-urgent`), `--harm possible` that it is a risk. A reason of
`--why-urgent` or `--why-important` is kept to 200 characters by cutting its end; when a longer reason is cut, the
command says so at the moment it is written, naming the flag, the original length and how many characters harness
dropped. The record still stores the cut string, and a reason within the limit (exactly 200 included) prints no
notice.

**What goes first.** Immediate interventions come first. `harness task order <id> <id>` keeps the human's
relative order among named tasks in their places on the board. An agent supplies `--from M-n`.
Replace the order or use `--clear` to withdraw it. Reassess impact, cost of delay and dependencies as
facts change. Waiting can affect the order within a level. A blocked task keeps its priority, but only
eligible tasks can be dispatched.

**Priority ladder and `severity`.** A project's `[priority] ladder` in `.harness/project.toml` classifies
impact. The default is `incident > exposure > gate > hygiene`. Class alone cannot establish the need for
an immediate intervention. A task states its class with `--severity <class>` (`harness task edit` changes
it) and, for every class above the ladder's lowest (`hygiene` by default), must name the fact that puts it
there with `--severity-evidence "<an error message, a data difference, a customer impact, a failing check>"` —
a class without a fact is refused, and so is a class the ladder does not list. The class is shown in
`harness task show`, the session brief (which also prints the ladder) and the handoff, recorded on the
closure line (`harness record` counts closed tasks by severity).

**When a lower gate blocks a higher class**, the ladder is the default that decides: a higher class may
override a lower one, but a lower-class gate that exists to prevent the higher-class harm itself (a
secret-scan gate blocking plaintext credentials, a money-path scenario check) is not a conflict — find the
path that satisfies both first. Only when no such path exists: take the higher class and record an exception
with the fact, the gate, the paths tried, the compensating control, an expiry and a follow-up task. A task
above the ladder's lowest class cannot be blocked with `harness task block` without `--tried "<path already
tried inside your authority>"` (repeatable) and `--why-human "<why none of them can resolve it — what only
the human can give>"`: the command refuses the block naming the missing flag, and the stop gate refuses to
let the agent stop on such a block until both are recorded and the block identifies a sent ask or the exact pending
decision described below. The exception itself
is a time-bounded waiver: `harness dod waive D2 --why "<why>" [--until <when>] [--compensate "<control>"] [--because <class>]`
records the expiry (the same durations, clock times and ISO dates `--due` takes; a past one is refused), the
compensating control and the ladder class (`--because` must be a class on the ladder). A waiver with
`--until` re-opens itself once the moment passes: the item becomes a failing verdict whose detail says
`waiver expired <when>` with the compensating control and the original why, so `harness dod check` exits
non-zero, `harness done` cannot close and the stop gate refuses; the first time the expiry is seen (in
`harness dod check`, `harness done` or the stop gate) one queued follow-up task `Re-check waiver <item> on <task>`
is created, never twice. A plain waiver without `--until` is permanent, as before, and records none of the
new fields. `harness task show`, the session brief, the handoff and `harness board` show
the tried paths and the why-human (unchanged when they are empty); `harness task show`, `harness dod list`,
the session brief, the handoff and the closure line (`harness record` counts waived items by `--because`
class) show a time-bounded waiver as `waived until <when> (because <class>; compensate: <control>)`, or
`waiver expired <when>` after expiry (unchanged for a plain waiver). The session brief prints the ladder and
this rule.
(→ [authorization](authorization.md#priority-conflicts-when-a-gate-blocks-a-higher-class))

**Layer** (`--layer`, `harness task edit --layer`) is the lowest ownership layer that can own the fix:
`task` (P5), `module` (P6), `system` (P7), `cross_org` (P8), `platform` (P9),
`company` (P10). Its P-code is accepted and
stored as the name; empty means not stated. An agent can raise a stated layer; lowering it takes the human's
message (`--from M-n`). It is shown in `harness task show`, the session brief and the
handoff; `harness task escalate --layer <above> --why "<the root cause>"` records a root cause above the
task's layer, and the `escalation` Definition-of-Done item refuses a fix below it until the task is
raised to that layer or an ask carries it to that layer's owner
(→ [org layers](org-layers.md#layer-ladder-org-seating)).

**States**: `queued` → `active` ⇄ `paused` → `done`, with `blocked` (only a human can unblock it — and it
says exactly what is needed and which ask or approval carries it, and above the
ladder's lowest class also what was already tried and why only a human can move it: `--tried … --why-human …`),
`stalled` (the agent stopped making progress; a human was notified) and `cancelled`. One task is in hand per
checkout, and a new task created while another is in hand in that checkout waits in the queue.

**What the task needs from someone else.** An ask is a record beside the task (`asks.json`): what must be
done, who does it, what it is for, why it cannot be done here and by when; it is a draft until sent, then
asked, then answered or withdrawn. `harness ask add` writes it, `harness ask send <id>` sends one and
`harness ask send` with no id sends every draft of the task; `harness ask answer` and `harness ask withdraw`
take it off the board. A block that needs a separate answer names its sent ask
(`harness task block --ask <id>`). A sent ask about something else cannot release the stop. An ask past its `by` date asks for one act: follow up (`harness ask followup <id> --note
"…"`, optionally with a new date `--by`), agree a new date (`harness ask reschedule <id> --by <when>`),
answer or withdraw. The next check (the stop gate or the brief) names the date and the acts once; that date
is recorded on the ask (`reminded_by`, `reminded_at`) and never reminds again. A new date is silent until it
passes; an answered or withdrawn ask never reminds. A task with no ask and no block is untouched.

**When the only need is an approval already sent**, follow the block command from `harness dod check`.
If the command omits `--ask`, keep the exact `--need` argument, including the target on a red line.
The CLI checks the task, checkout, pending state and the terms accepted by the notification channel.
It checks again at Stop. An ordinary block then needs no second notification. A separate recommendation,
urgent work or an incident still gets an escalation. Any additional need requires its own sent ask.
A channel receipt proves neither that the human read it nor that they agreed. The approval gate stays open.
After the decision, check the request and resume the task. Older receipts without the terms cannot carry the wait.

**One task in hand per checkout.** Sibling git worktrees of one repository are separate checkouts: each has
its own focus (`tasks/focus-<checkout>` in the engineer home, a short digest of the checkout's git
directory). A task focused in one worktree is not in hand in another, so the stop gate, the brief, the clock
and `harness done` / `dod check` / `checkpoint` in one worktree never resolve a task taken up in a sibling
worktree (a session that moved its task there is still held by it, see below); the `in_hand` fallback and the
stop gate's queue offer only tasks rooted in the checkout they run
in. The sessions, evidence, memory and tasks remain the engineer's, shared across checkouts; a task record
names its workspace root (`Task::root`). A home that still has the old single `tasks/focus` keeps working:
that record resolves only for the checkout the task it names belongs to, or for the main checkout when it
cannot be attributed, and is never trusted by a linked worktree.

Which checkout a directory is in, harness reads from git's own files, so a git that is slow to answer changes
nothing. Where that cannot be told, a command ends with exit code 1 and
`cannot tell which checkout … Nothing was done.`: run it again once git answers. In a hook, an ordinary
action goes on, one that needs approval is refused, and so is a stop.

**A task can go to the checkout its work is in.** A task is checked in the checkout it was made in. Often that
is the main one, and the work is then done in a worktree. What others merge into the main checkout, and what
they leave uncommitted there, is then held against the task, and it cannot close. In the worktree, run:

```sh
harness task move --here
```

From then on the task is checked there, and only what its branch changed counts. Its state stays as it is; one
in hand is in hand in that checkout and in no other. The session that moved it cannot stop in the old checkout
either while the task is open. `harness task focus`, `harness dod check` and a refused stop say when a task is
checked in another checkout than the one you are in.

Moving a task is no way around a check:

- **Only to another checkout of the same repository.** A clone is a repository of its own.
- **harness reads from the history where the work starts.** That is the commit where the branch left the default
  branch, also when the branch has been merged since. No option takes a commit. `base` in the project's settings
  counts only when it names a branch and, where the repository has a remote, one the remote has. On the default
  branch itself the work starts where the task began.
- **What the task was measured from stays on its record**, whole (`moves` in `task.json`): directory, branch,
  start, and the baseline of every repository below it.
- **What no longer counts is named, and takes a reason**: `--why "<whose it is, or where it was merged>"`. That is:
  - files nobody committed in the old checkout;
  - commits made in either of the two since the task began, merged or not, as long as some branch has them;
  - commits of the old checkout that the default branch does not have;
  - what git cannot tell: when its log of a checkout does not go back to where the task began, or when another
    branch is the default one now.

  A commit you brought over with a cherry-pick or a rebase counts here and is not named. What others landed is only
  counted: commits that the default branch has and that git's log of the checkout says came in, with a pull for
  example. harness cannot tell when one of those was made for this task in a third checkout, or is the squash of a
  branch that is deleted.
- **What is still open goes with it**: the task's requests that nobody has answered, its leases, and what its session
  was told in the old checkout and has not triaged.
- **It shows.** The handoff, `harness dod check` (also with `--json`, and of a closed task), `harness task show`,
  `harness done` and the message you get when the task closes say where it came from, where its work starts now, how
  many files count and did before, what was left behind, and why. They also name a repository below the root that the
  new checkout does not have: it is not checked any more.
- **The gate runs in the new checkout even when nothing differs there**, if anything had changed in the old one.

Run it again in the same checkout when the branch has taken in the default branch, or when the next branch starts
there: the work is then measured from the new point, under the same rules. A closed task does not move, nor one in
a [lane](#lanes-several-tasks-in-the-background), nor does a task in hand move into a checkout that has another one in
hand. In a LayerFS Workspace `harness task focus` moves the task.

**A task whose folder is gone goes along with whoever takes it up.** A worktree can go away while its task is open:
somebody removes it, or its lease runs out and `harness gc` gives it back. Nothing can be checked there any more.
`harness dod check` and `harness done` say so, and which command helps. In another checkout of the same repository,
take the task up:

```sh
harness task focus <id>
```

From then on it is checked there. The command says so in one line, and the task's log keeps it. Nothing is measured
anew: the change still counts from where the task began, so no reason is asked for. What nobody had committed in the
old folder is lost, and the log says that too. The task stays where it was:

- while its folder is there. Then `harness task move --here` is the way, under the rules above;
- in another repository. A clone is one, and so is a repository that was itself moved to another path;
- when its record does not say which repository it was of, as with a folder below the top of one. Put the folder back
  first, a worktree with `git worktree add`;
- in a checkout that lacks some of its work. Its work is what its branch has. Where that branch is gone, or it was on
  none, it is the commits harness ran something of the task on. A checkout that holds the same content from a squash
  merge does not lack it. `harness dod check` names the commits that are missing. Take the task up in a worktree of its
  branch, or say why they need not be checked: `harness task move <id> --here --why "<where it was merged>"`;
- in a lane. `harness lane drop <id>` gives it back.

Where others have merged since the task began, take it up in a worktree of its own branch. Their changes are then not
checked with it. A folder on a disk that is not connected looks gone too: connect the disk first.

**A task is put down on the human's word.** The stop gate holds an agent to the task in hand, so pausing it,
cancelling it or switching to another must not be a way out. Each needs the human — at their own terminal,
or by the agent naming the message in which they said so:

```sh
harness task pause --why "the vendor moved the date" --from M-12
```

The message must exist and be newer than the task; the human is shown what was read as their word (notify
event `parked`) and takes the task up again with `harness task focus <id>` if that was a misreading — which
works for a cancelled task too, on their word only. An agent decides alone only about a task that was its own
idea and never started. Work on the side needs no switch at all: do it, and close it with
`harness done --task <id>`.

Task ids are generated for readability — see [task ids](task-ids.md). Records live **only** in the
**engineer home** (`$HARNESS_HOME/tasks/<id>/` in 0.2) — never in a repository. To move one task
to another machine or engineer, export and import a portable bundle:

```sh
harness task export <id> --out payment-retry.task.json
harness task import payment-retry.task.json            # here; --to <engineer> for another engineer on this machine
```

The bundle carries the task record, handoff, asks and the evidence records the task
references — and the ones only its handoff names, so an id the next agent reads in the prose
is one they can open. An id named in the handoff that this engineer's store cannot produce is
listed as not carried, with the reason, at the export and again at the import: it is never
dropped in silence. Each file is bound by SHA-256. The bundle does not carry leases, auth grants,
the focus pointer, other tasks, memory, inbox, the journal, artifacts, or the engineer's identity
and policy. Raw logs are
not carried unless `--with-logs` is given: each record still carries its command, exit code,
commit and the log's SHA-256 and size, and an import marks a record without its log omitted, not
verified. Before writing, the export lists the files it will carry with their sizes and refuses
on common sensitive content, naming where it is and never the value; a person may allow each
finding by id (→ [what the check finds and does not](cli.md#recipes)). Import validates everything
before writing, re-points `root` at the local checkout (`--root PATH` when the bundle's root is
not on this machine), and refuses to overwrite an existing task id or evidence with different
content.

**Dynamic granularity:** one parent task can spawn unlimited **forks** (`harness task fork`) for
side threads while it is open; forks can wait for sibling forks (`--after`, cycles refused), each fork
closes with its own DoD and **writebacks** into the parent's handoff, and the parent cannot close while
any fork is unsettled (its `forks` item names each open fork; a fork cancelled with a written reason
settles). A fork taken up in another checkout binds to it and is checked there; `harness task export
--with-forks` carries unfinished forks. After the parent is **done**, unlimited **inquiries** (`harness
task inquire`) answer later questions; each answer is archived on the parent and becomes **context for
the next ask**. → [task lineage](task-lineage.md).

## Definition of Done

"Done" is the most abused word in software. Here it is a list, and each item is decided by something other
than the agent's confidence.

Every task gets the **generic items**:

| Item | Passes when |
|---|---|
| `acceptance` | The task states at least one acceptance item of its own |
| `inbox` | Every message from the human is triaged |
| `approvals` | No authorization request for this task in this checkout is still waiting |
| `handoff` | The handoff was updated and contains no machine-specific path |
| `verify` | The project's verification command passes on this tree |
| `committed` | Nothing is left uncommitted |
| `pushed` | The branch is on its remote |
| `leases` | Nothing the task started is still running or lying around |
| `checks` | Only when the change loosened what verifies it: somebody other than the agent that did the work has looked |

plus the project's `[[dod.item]]` entries, plus the **task's own items** (`D1`, `D2`, …), defined at creation
and changed when the scope changes (`harness dod add`, `harness dod rm --why`). Changing what done means is
allowed and never silent: a removed item stays on the record with its reason and is listed, like a waiver, in
the closing report the human gets. The generic items cannot be removed or waived for one task; the human
switches one off for the project under `[dod] disable`.

An item is decided in one of three ways:

- **a command** — `harness dod add "Retry tests pass" --check "make test-retry"`; exit code 0 is a pass and
  the run is kept as evidence;
- **an attestation** — `harness dod attest D1 --evidence "limits read against the contract, E-20261224-8c9e54"`;
  for things no command can decide. An agent's word alone is refused: the evidence names a run that passed
  (`harness prove -- <command>`, recorded since the task began, and not a bare `echo` or `true`) or a message
  in which the human confirmed it (`M-3`; their words are quoted on the record). The human attests in their
  own words, from their own terminal. Another agent session that read the finished file under
  `harness dod review` attests with `--review <digest>`;
- **a waiver** — `harness dod waive D2 --why "<reason>"`; visible in the handoff and in the closing record.
  With `--until <when>` it is time-bounded and re-opens the item once the moment passes; `--compensate
  "<control>"` and `--because <class>` record the compensating control and the ladder class it is under.

**An item can name who signs it off (#234).** `harness dod add "<item>" --signer "<person or role>"`, or
`harness task new … --dod "<item>" --signer "<who>"` for the task's own items; a project `[[dod.item]]` takes
`signer = "<who>"` (with or without `run`). Such an item is that signer's to close: in an agent session
`harness dod attest`, `harness dod waive` and `harness dod rm` on it are refused, naming whom to ask, so
`harness done` cannot close the task without them. They sign in their own terminal or through a registered
channel (`harness dod attest` in the item's place; for a project item its id). The sign-off records who was
taken for them (`by` — the engineer's name on `tty`, a registered channel's identity from
`[auth] channel_identity`, else `unverified`), the channel, the time, the content version seen (a digest of
the item text and a reviewed file's snapshot digest) and the commit. A change to that content or a commit
after the sign-off falls it and re-opens the item. What this does and does not prove under one system user
is in [Authorization](authorization.md#what-it-does-not-catch).

**The work is not verified by checks it loosened.** The contract remembers the gate's command line; what that
command runs is files, and so are the tests. The task is compared with the commit it began at, uncommitted
work included, and `checks` appears when the make target, package script or script behind the gate runs
something else now, or when the change as a whole has fewer tests or assertions, or more skipped ones. More
tests, moved tests and comments ask nothing. When the change is right, a separate agent session reads the
diff, or the human says yes, and it is recorded with the digest `harness dod check` shows:
`harness dod attest checks --review <digest> --evidence "<what was compared, or M-3>"`. A later edit there
asks again. It counts and does not understand: an assertion replaced by a weaker one, or a setting in the test
runner's own configuration, is not seen, and which session is speaking is taken from its environment.

`harness dod check` evaluates everything and exits 0 only when all of it passes. `harness done --summary
"<one line: the outcome>"` closes the task and records the commit it was verified at and the evidence ids
(the record stays in the engineer home, never committed).

**It is cheap to check often.** A command that passed is not run again while the tree has not changed: the
result is cached against the content of the working tree. Failures are never cached. That is the answer to
both failure modes — skipping verification, and running the whole gate after every edit.

**DoD state belongs to a checkout.** The verdict cache (`dod-cache.json`), the last verdicts
(`dod-last.json`) and the detected verification command (`gates.json`) live in the engineer home under
`projects/<project>/checkouts/<checkout>/`, keyed by the same git-directory digest as the focus. A pass
cached in one worktree is never trusted in a sibling, and the writes are locked merges, so two sessions
in one checkout keep each other's receipts instead of replacing the file. A home written before this
layout keeps working: the old project-wide `projects/<project>/dod-cache.json`, `dod-last.json` and
`gates.json` are a one-time seed for the checkout of the task their `dod-last.json` names (or for the main
checkout when it cannot be attributed), are never trusted by a different checkout, and are never
deleted.

**Contracts and approvals belong to a checkout too.** The accepted project contract is recorded per
checkout in the engineer home's `contracts/<place>.json` under `checkouts/<checkout>` (a place is the
repository's git common directory, shared by its linked worktrees), and every write is a locked merge.
Accepting or tightening the contract in one worktree never changes what is accepted in a sibling. A home
written before this layout keeps working: the old place-level record seeds only the checkout its recorded
root names (or the main checkout when that cannot be attributed), never a sibling. Authorization requests
record the checkout they were raised in: `harness auth list` still shows every waiting request of the
project, but the `approvals` Definition-of-Done item holds only the checkout that asked, and the same
scenario and scope in two checkouts are two requests. The count towards a standing grant and the grant
itself stay per project (the place), because a grant covers every checkout of the repository.

When a task has a recorded session, its inbox check uses that session even after a shell
restart. A request naming the task follows it. A request without a task still blocks if the
session matches or ownership is unknown. Starting a task in a checkout with only untracked
files records their starting content. New project files under `.harness/` and a new
`AGENTS.md` still require verification. If those files stay unchanged and untracked, they
alone do not trigger a build. Editing or staging them brings the repository checks back.

**It is enforced, not suggested.** Where the agent tool has a stop hook, ending a turn with open items is
refused with the list of what is open. Where it does not, `harness drive` holds the loop from outside. An
agent that keeps trying to stop without any progress in between (three refusals, by default) is not looped
forever: the task becomes `stalled` and the human is notified. Every stop of a turn is judged, also one that
follows a refusal. A turn that waits for a running subagent or check may pause once for each wait. A project file or task record that cannot be
read is itself a reason to refuse — a gate that cannot see does not open — and if the gate itself crashes it
still holds, then hands the task to the human.

**Queue requests apply to one turn.** With `[stop] advance_queue` enabled and nothing in hand, the
standalone request “Continue the queue” lets the stop hook name the next eligible task and refuse
one stop. Asking about the queue, quoting the request or asking for one delivery leaves unrelated
tasks out of the reply. A host that sends neither a prompt nor an answer keeps the one-time offer.

**A list of what is left is work to do.** A final message that lists open items ("TODO", "遗留", "待办",
"remaining", "pending", "follow-up") is refused until they are done. An unlabeled bullet counts beside a
claim of an outcome. An item may stay only when its line cites a blocked task (`harness task block --reason
"…" --need "…" --why-human "…" --ask <id>`, after `harness ask add` and `harness ask send`) or a pending
request. The same wording of a claim is refused once for missing evidence; the later ones
are counted for the record. When the human pauses the task (with `harness task pause`, or by triaging
their message `--kind stop`), the session that was working on it is not challenged: the pause records
that session on the task, so its next replies pass while another session's list is still challenged.

When the current message is tied to an active task in another worktree of this repository,
use that task ID for the follow-up check in the reporting checkout. The first refusal remembers
the link. A later run must pass on the reporting version and belong to the same task. This does
not move focus, close the task or transfer evidence between commits.
For actions awaiting a decision, cite a distinct request on each line of the TODO list.
The hook checks the linked task's own worktree and rejects requests from another task or
session. A pending request records why an action is on hold. It grants no permission
and cannot support a claim that the action took place.

**No task is no escape hatch.** In an initialized repository, a session with no task in hand (harness
installed mid-session, or no task created) that stops after claiming an outcome is refused once and pointed
at `harness task new` — a sentence is not a record. The claim's evidence ids are checked against the
project's own runs and commits, by the same rules as a task's; a session that just closed a task with
`harness done` is reporting a verified record and passes.

## Evidence

A claim without a run is a guess. Every verification is recorded:

```sh
harness verify                                   # the project's gate
harness prove --label bench -- make bench        # any command
harness evidence list
harness evidence show E-20260301-9d8892
```

Each record holds the command, working directory, exit code, duration, the full output, the commit and
branch, and any files named with `--artifact` or matched by the project's `[evidence] artifacts`
declaration and written during the run. It also holds the **inner argv** of any script, make target or
package script the command ran (`meta.json`'s `argv`; `harness evidence show` prints it as `argv:` lines):
the exact words each inner command ran with, the script read whether it lives inside the repository or
outside it. Two runs of the same script on the same commit can differ only in that argv — `cargo test -q`
against `cargo test`, say, where the quiet flag suppresses the per-test lines a by-name quote needs —
and `argv` is the field that tells them apart; `harness upkeep` compares it too, so two such runs are not
read as one check going both ways. A record with nothing inside (a plain command) stores no `argv` key,
and an older record reads without it. Records are kept for at least 100 days — the floor cannot be
configured away; a smaller number, including one written as 90, is raised to 100 and the file says so —
and `harness gc` removes older ones. Session transcripts are kept alongside when the agent tool hands them over.
The sessions from before harness come in with one command (→ [past sessions](sessions.md)).

The Definition of Done and the closing record refer to evidence by id, so "it passed" can always be opened.

**A record that changed is not a pass.** Each record's files are digested when it is made, and the digests are
chained outside the record. If the log, the metadata or an artifact differs later, `harness evidence show` names
the file and exits 2, `harness dod check` and `harness done` run the check again, and an attestation or a final
message that cites the run is refused. A record made before harness kept digests is shown as not verified; it
is not taken for a changed one. A record that arrived in a bundle exported without logs is shown as omitted
(`omitted`): its command, exit code, commit and log digest are here, its raw output is not, and it is not
treated as verified. An artifact that could not be kept — missing, failed to copy, or over the 64 MB file /
256 MB run limit — is listed with the reason. A record whose `meta.json` cannot be read, or whose sealed
directory is gone, is altered, not unknown. To show later that nothing was rewritten, quote the `seal:` line of
`harness evidence show` somewhere this machine cannot edit (→ [what the chain cannot see](architecture.md#evidence-is-sealed-in-a-chain)).

**A copy off the machine, redacted.** With `[mirror] target` in `engineer.toml`, each finished record is copied
out: a local directory (`dir:/path`) or a shell command that gets the payload on stdin. Every file is redacted
first (private keys, common API tokens, mainland China phone and resident-ID numbers) and a `MIRROR.json` binds
the sent files to their SHA-256 and records the original seal and what was redacted. A failed send never fails the
local record; it waits in the queue for `harness evidence mirror --flush`. `harness evidence mirror --verify`
checks a restored local copy against its manifest. Redaction covers those shapes only, not arbitrary personal data.

## The clock

Every task with a deadline is in a time mode, recomputed whenever it is looked at:

| Mode | Time left | What changes |
|---|---|---|
| `blitz` | ≤ 1 h | One goal, scope cut to the must-have; fan out immediately; narrow verification; do not wait for approvals — take the route that can be undone |
| `sprint` | ≤ 4 h | Parallelise independent parts; verify narrowly while working, the full gate once; wait up to 15 minutes for an approval |
| `standard` | ≤ 24 h | Plan first; delegate execution; full verification; wait up to 2 hours |
| `deep` | longer | Design before code; write decisions down; pay technical debt on the way; wait up to 8 hours |
| `overdue` | past | Say so first, re-plan with the human, cut scope |

Three limits come with the mode, and `harness clock` prints them: background lanes, how long to wait for you, and the time
for checks beyond what the change owes. `[time.<mode>]` in the [project file](configuration.md#projecttoml) changes them.

- **A wait that runs out is not a yes.** The next hook tells the agent once: take a route that can be undone and withdraw
  the request, or block the task. If you have been silent for two hours it does not wait at all.
- **Checks can be left out only where the project says so.** `further = true` on a `[[dod.item]]` marks one. Everything else runs,
  even when the task is overdue. What was left out is listed as `NOT RUN`, at the close too.
- **You hear early that there is not enough time**, when the checks that are owed usually take longer than what is left.

The mode is in the session brief, and the current time rides along with every message from the human — an
agent has no clock of its own, and "you last spoke 6 hours ago" changes what the right next step is.
`harness clock` prints the mode and what it implies; `harness task due` changes the deadline.

## Handoff

`HANDOFF.md` sits next to the task record. The top block is rewritten by harness from the task (state,
deadline, Definition of Done with what has passed); everything below belongs to whoever is doing the work:
current state, decisions and why, next steps, references, a dated log.

```sh
harness checkpoint -m "Backoff implemented; idempotency key still missing for refunds" \
  --next "test_refund_retry"
harness handoff            # print it
harness handoff --check    # is it portable?
```

`--next` is the one line that answers "what do I do now?". It goes **first** under "## Next steps",
above anything already written there, and the dated log line is appended as it always was — one
command, both halves of what the next reader needs. The session brief shows that first line as
`Next:`, so what you write there is what the next session is told.

Three rules make it work across sessions, models, agent tools and machines:

1. **It lives with the task record in the engineer home and travels as a bundle.** `harness task
export` / `harness task import` move the task, its handoff and the evidence it cites to another
machine or engineer; nothing is committed to a repository (`harness sync` says so).
2. **References are workspace-relative.** `harness handoff --check` — and the `handoff` item of the
   Definition of Done — reject absolute paths, home directories, any link target that starts with `/` and any
   link that resolves outside the workspace, through `../` or a symlink. A route in plain text, such as
   `/api/orders`, is not a file and passes; the roots listed for plain-text paths are `/Users`, `/home`,
   `/root`, `/private`, `/var/folders`, `/tmp`, `/opt`, `/mnt`, `/Volumes`, `/data`, `/srv`, `/etc`, `/usr`,
   `/workspace` and network shares.
3. **It describes the code in front of the next reader.** A checkpoint records a digest of the
   content the note was written on — the digest only, no file names. When the work is **put
   down**, `harness done`, `harness task pause` and `harness task block` refuse while the content
   has moved on since that note. Git names a tree by its content, so committing exactly what the
   note described is not a change, and a note no digest was recorded for is not called stale.
   While the agent is still working this is a remark at a stop and never a refusal, and an export
   says it and still writes the bundle — a task is often exported because the agent that knew it is
   gone.

A session that was compacted or resumed is told to trust the handoff over what it remembers.

## Inbox: the front desk

The human talks in one conversation; the work is many tasks. Without structure, a message is acted on, half
acted on, or forgotten. The prompt hook logs each message (`M-1`, `M-2`, …) and the agent must **triage**
it before stopping. Without that hook, capture a short summary with
`harness inbox add --summary "<sanitized summary>"` and use the returned id.

```sh
harness inbox triage M-7 --kind change --task T-20260301-add-retry --note "also retry on 429"
```

| Kind | Meaning | What follows |
|---|---|---|
| `task` | New work | `harness task new "<title>" --from M-7 …` (the message must name the task: `--from M-7` at creation, or `--task <id>`; without one, triage refuses and the message stays open) |
| `change` | The definition of an existing task changed | Update its Definition of Done |
| `question` | They want an answer | Answer it |
| `decision` | They decided something that was open | Record it in the handoff. With `--scope task` it holds for the whole task: it is shown first whenever the task is taken up, and in the brief |
| `feedback` | How they want the work done | Choose `--scope personal`, `--scope task` or `--scope project` |
| `stop` | Stop or switch | The task is paused and the agent may stop |
| `other` | None of these | — |

A message that is only an approval (`approve R-…`) is triaged by itself.

Only what a person wrote is a message. A notice of the agent tool, the report of a subagent and the message of
another session are not logged. When one arrives in the same prompt as the human's words, only the words are. A
report that the human quotes inside a line, indented, or in a paste that the tool marks stays part of their
message. One copied exactly as the tool delivers it, without that mark, looks no different from a delivered one and
is left out. A report does not start a new turn either: refused stops are counted until the human writes again
([`max_blocks_per_turn`](configuration.md)).

Earlier versions logged such a report as the human's message. It stays in the log, and
`harness inbox list --all` marks it `not the human's`. It no longer holds a stop, and every command that takes
the human's word (`--from M-7`, `harness dod attest`) refuses it and says why. What a task already took on from it
still applies until you put it aside: `harness inbox triage M-7 --kind other --note "<why>"`.

Triage is what the stop gate reads: a message with no kind holds the stop. `harness inbox triage M-7
--kind task` without `--task` is refused (exit 1) rather than recorded as triaged with no task behind it,
and a `task` record written before that rule, with no task linked, stays in `harness inbox list` and holds
the stop like an untriaged message.

### Shared rules

Ask who must follow a task, decision, change or correction before storing anything. Existing
triage records need no migration. Before truncating incoming text, the inbox checks English and
Chinese phrases for team policies and recurring engineering obligations. It records a review flag.
These heuristics can miss or overflag requirements. Review the original intent independently.

Use `harness inbox list --all` to review candidates and exceptions. Explain a personal or one-off
exception with `--note`. A flagged change needs explicit scope. Linking a flagged message through
`harness task new` with `--from` tracks it as a project obligation. For mixed messages, attach the
shared part to the project, put one-off limits in task acceptance and capture any personal part as
a separate sanitized summary. Keep the whole mixed message out of memory.

In an adopted repository, `harness memory add --type feedback` needs a personal source from this
checkout via `--from`. Flagged messages cannot be copied to memory even after a scope exception.
If authorized, `harness memory add --type reference --from M-8` saves just the repository paths
after verifying committed project evidence. Supply no text, name or cross-project flag.

- **Personal** preferences such as report style can go in memory with permission.
- **Task** instructions such as a one-time test limit belong in the linked task's Definition of Done.
- **Project** requirements apply to future contributors. Record them in Git when first raised.
  This scope also applies to a `change`, `decision` or `task` that introduces a shared requirement.

For example, a contributor asks that new export fields always appear in the sample. In the task
in hand, record that obligation immediately. Use `--task <id>` to name a specific task.

```sh
harness inbox triage M-8 --kind feedback --scope project
```

Find the nearest applicable guidance and tests. If the rule already exists, repair the missing link
or check. Otherwise add the rule once, including when it applies, exceptions and how to check it.
Keep shared content outside generated sections and keep raw messages, personal data and secrets out
of Git. Escalate conflicts to the owner. Until there is a valid reference, the task cannot finish.

After committing, repeat triage with the references together. Quote each argument for the shell.

```sh
harness inbox triage M-8 --kind feedback --scope project --rule 'AGENTS.md>docs/export.md#Update export examples' --rule 'tests/export.rs#examples_match'
```

Each path is relative to the repository root. Start a guidance chain at `AGENTS.md` or `CLAUDE.md`.
Module entries are allowed. Each file before a `>` must mention the next path. A rule in the entry file itself needs just
`--rule 'AGENTS.md#Update export examples'`. The text after `#` is a literal substring of the final
file. Checks such as a test in `tests/` can be cited directly. The task checks references in
the committed tree (`HEAD`), index and working tree. A reference alone cannot prove behavior.
Run the relevant check and show that it fails when the example goes stale. In a fresh clone with
empty personal memory, confirm that a second tool finds the rule. Record these two results separately.

To migrate older feedback, review only authorized notes locally, consolidate duplicates, and confirm
each rule still applies. Capture a sanitized summary for each gap. Cite existing guidance when possible.
Never bulk-copy a memory archive. Use `--note` to explain reassignment or removal of a project reference.
The inbox gate follows the task in this engineer's home across sessions. It cannot observe uncaptured messages or third-party private writes. Report that coverage as unknown.
Task export omits pending triage. Commit guidance before handing off.
The branch must still land before other checkouts on the default branch receive the change.

## Model tiers, delegation and driving

Using the most capable model for everything is slow and expensive; using the cheapest for everything fails
on the hard parts. harness separates **roles**, **tiers** and **runners**:

- roles `architect`, `planner`, `reviewer`, `debugger` → the `flagship` tier;
- roles `coder`, `tester`, `runner`, `scribe` → the `flash` tier;
- a tier is an agent CLI plus a model, set in `engineer.toml` — any CLI, any model, any provider.

```sh
harness route                     # who does what
harness delegate --role coder "Implement backoff in client/retry.py per the handoff; run make test-retry"
```

`delegate` writes a **work order** — the task and why it matters, the relevant part of the handoff, the instruction, the
boundaries and the required reply shape (`RESULT / CHANGED / EVIDENCE / CHOSE / OPEN`; `CHOSE` is what the order left open and the seat decided) — runs it on that tier, and
keeps the output as evidence. What comes back is a claim: the Definition of Done still decides.

A `claude` it starts does not take itself for part of your session. In a Claude Code session, one of the desktop app's
included, harness holds back the variables that Claude Code and the app set for that session: its id and inbox token,
the account, what hosts it. The session's level of effort (`CLAUDE_CODE_EFFORT_LEVEL`) stays behind too, because it
would outrank an `--effort` in the runner's command. The names that
[Claude Code's documentation](https://code.claude.com/docs/en/env-vars) leaves to you are passed on with the value they
have there, such as `CLAUDE_CONFIG_DIR`, `ANTHROPIC_BASE_URL`, `ANTHROPIC_AUTH_TOKEN` and `CLAUDE_CODE_USE_BEDROCK`. For
a few, such as `API_TIMEOUT_MS`, that value may be the app's. `harness drive`, `harness session distill` and lanes go by
the same list; a lane in a terminal of Orca starts with the environment of that terminal. In a session in the cloud only
the level of effort is held back: `claude` needs the rest there to sign commits and to have an id of its
own.

Keep an endpoint or a token of your own in the `env` of `~/.claude/settings.json`, or of the `settings.json` in your
`CLAUDE_CONFIG_DIR` if you set one. Every `claude` reads that file itself, workers included, so a level of effort there
holds for them too. harness sees only what a session hands to its commands: Claude Code keeps `CLAUDE_CODE_OAUTH_TOKEN`
to itself, and the app overrides an endpoint or a token from your shell profile.

`harness drive` is the outer loop for agent tools without a stop hook, and for unattended runs: it starts the
agent on the task in hand, checks the Definition of Done when the agent stops, and sends it back with the
open items until the task is done, blocked, or the iteration and time budgets are spent — then it marks the
task `stalled` and notifies the human.

### Lanes: several tasks in the background

One session can keep talking to you while other tasks are worked on:

```sh
harness task new "Export as CSV" --no-focus --check "exports :: make test-export"
harness lane start T-export T-retry     # a worktree, a branch and a headless agent for each
harness lane list                       # how each stands
harness lane wait                       # returns when one has something to tell; run it in the background
harness lane stop T-retry               # ends the worker, keeps its work
harness lane resume T-retry             # goes on from the handoff
harness lane limit 1                    # fewer at once from now on
```

- **Apart.** Each lane has a worktree on its own branch, in `<repository>-lanes/` beside the checkout, and its own
  agent sessions and handoff. It starts from the last commit: what is not committed here is not in it.
- **Limited.** The task's time mode sets how many work at once: 2 without a deadline, 4 beyond a day, otherwise 3
  (`[lanes] most` in the [configuration](configuration.md#engineertoml) fixes the number). Elevated machine
  pressure takes one away, critical pressure starts none. The rest queue in the board's order, and `harness lane list`
  says why. `[lanes] limit` in `.harness/project.toml` lowers the number for one project.
- **Changed in a sentence.** Say "run five" or "one at a time": the agent records it with
  `harness lane limit <n> --from M-n`. It holds at once, for this repository, until you say otherwise; `auto` goes back.
  On its own an agent can only lower the number.
- **Reported from the record.** The next prompt or session start in the checkout says once what became of each lane:
  done, not done, blocked, interrupted, or a question that waits. *Done* means that the task was closed and its
  Definition of Done passed again on the final tree; a worker's word changes nothing.
- **Continued.** A lane whose process died is shown as interrupted. `harness lane resume` goes on in the same worktree,
  from the handoff. It refuses while anything the last run started is alive, so two agents never share a worktree.
- **Merged by you or the front session.** harness merges nothing. It names files that more than one lane changed.
  The worktree of a finished lane is given back and its branch stays; one with uncommitted work is kept.
  `harness lane drop` gives up a lane that is not finished, by the same rule. Files git ignores go with a worktree.
- **In a worktree you made.** `--worktree <path>` works in one that exists, and never removes it.

**LayerFS for new lanes.** The default `auto` prefers a host mount from the first new lane when this checkout has a matching, readable local baseline. A named worktree or an existing lane takes precedence. If the pin is absent, stale or unreadable, or the baseline is unavailable, startup gives the reason and uses a Git worktree. Reviewing an existing task keeps its checkout and its uncommitted changes in place. A failure after starting a fork stops that task and reports its ownership record. Check it before retrying.

Use `harness lane list` to see how each lane obtained its checkout. With `--json`, `backend` is `layerfs`, `git` or `provided` for a caller-supplied worktree. This records the original selection. It does not establish current mount health.

Prepare a trusted, host-compatible directory containing only ignored `node_modules` or `target` directories for this revision. Keep credentials and the checkout out. With LayerFS 2.0.1 or 2.0.2 on PATH and a private local store named `dev`, run the following from the repository. Use a fresh project name for each baseline.

```sh
layerfs project init dev/warm1 /absolute/path/to/reviewed-seed --json
# Replace COMMIT with the full LayerFS commit printed above.
git config --local harness.layerfsBase "$(git rev-parse HEAD) dev/warm1 COMMIT"
```

Set `HARNESS_LANE_BACKEND=git` to bypass mounts, or `HARNESS_LANE_BACKEND=layerfs` to stop if a new lane cannot mount its baseline. Rebuild and pin after a Git revision, toolchain or ABI change. The pin checks commit IDs, not the ABI.

Each fork gets a locked Git worktree at `work`. Claude Code and Codex run there. Orca targets that exact path and falls back to a background worker if it cannot open the terminal. This does not change worktrees started directly by other apps.

Commit often. An interrupted backend can lose uncommitted writes. Unlike ordinary worktrees, these mounts survive lane drop and GC. Inspect the external `owner.json` and the workspace list, confirm no workers or clients remain, and save ignored files before cleanup. From the front checkout unlock and remove the clean linked worktree with Git, then retire the matching host workspace and branch with LayerFS. Never discard an unidentified workspace. Include the store and retained mounts when budgeting disk.

For ordinary Git lanes, when the front session runs inside Orca, Orca makes the worktree and shows the lane in a terminal
([integrations](integrations.md#orca-and-cc-switch--coexist)).

**Liveness, takeover after confirmed exit, alerts.** A lane that died or went quiet is only shown as
interrupted on the next look; nothing alerts you while you are away. [`experiments/rec-08/`](../experiments/rec-08/README.md)
holds the offline classifier and watchdog for the opposite: one execution instance is classified from real
signals — pid liveness, the lane record's standing and update time, Claude Code's `result.is_error`, the exit
code and the last progress moment — as normal completion, explicit error, process dead, no progress or still
running. Delivery is proven only by a passed check, a recorded delivery or a `done` lane standing; a count of
tool calls is not proof. A lost instance alerts once, and is handed to the next generation of the same work
item only after the old process is confirmed ended, the backoff has elapsed and the generation budget has room;
the previous round's record travels with it, and at most one generation may write. An unconfirmed exit, a live
pid, a human stop or an exhausted budget escalates instead of preempting. The pure Rust mirror is
`rust/src/liveness.rs`, checked against the Python model by `cargo test --test rec_08`; no product command
changes.

Because the task, the handoff and the Definition of Done are plain files — in the engineer home, moved as a
portable bundle — the same task can be started by one tool on a laptop and finished by another in the cloud.

## What happened, and why

Start with the order of things, on one clock:

```sh
harness timeline --since 2027-01-10T09:00:00Z --until 2027-01-10T11:00:00Z \
  --import deploy=deploys.csv --zone deploy=+08:00 --import logs=app.log --match 'logs=ERROR|timeout'
```

It merges commits, recorded runs and events with files you exported: one line per event, text, CSV or JSON, each with an
ISO 8601 time. Each row says where it comes from. Three things are said rather than guessed:

- **`no data`**: nobody recorded this stretch. It never means that nothing happened.
- **A time without a zone**: the file is refused until `--zone <track>=<offset>` states it.
- **`~`**: the clocks cannot tell which came first. Give the known difference with `--skew logs=5s`.

Then write down what may have caused it. That one thing came before another proves nothing:

```sh
harness hypothesis add "retry=3 floods the bank" --predicts "errors only with retry=3"
harness hypothesis refute H1 --by "app.log:3, the first error is older than the deploy"
harness hypothesis confirm H2 --with E-… --without E-…
```

Confirming takes two runs of this task, one with the cause and one without it, whose outcomes differ. They must also differ
in something on record: the command, the commit, or `harness prove --on <what>=<value>`. A check that passes once and
fails once with nothing changed is unstable, which is the symptom and not the cause.

A root cause then cites a confirmed hypothesis (`H2`), or says `Unknown:`. `harness report lint` checks a report and the
item `cause` checks `## Root cause` in the handoff. harness checks that the cited hypothesis was confirmed. Whether the
two runs test the right thing is for whoever reviews it.
→ [an incident of this repository, replayed](../examples/incident/README.md)

## Memory and lessons

**Memory** belongs to the engineer. Each Markdown file holds a fact, such as a personal preference or a
pointer to a [shared rule](#shared-rules). Other contributors need to find project requirements in Git
even with empty memory.

```sh
harness inbox triage M-9 --kind feedback --scope personal
harness memory add --type feedback --from M-9 "Use concise replies"
harness memory search deploy
```

The most relevant memories appear in the session brief. With [OpenViking](integrations.md#openviking--bridge)
configured, new facts are sent there too, and the brief asks the server once at session start (up to 500 ms, at
most `recall_limit` hits) and shows them as one `Recall:` line after the local `Remember:` line, skipping what the
local line already shows. `recall_in_brief = false` sends nothing.

**Written down by itself.** Enabled by default. Use `harness memory auto off` in your own terminal to pause. Repeated corrections are saved locally without calling a remote backend. Candidate text is stored in `candidates.jsonl` separately from the encrypted question archive.
Harness writes a **candidate** when a message is triaged as personal feedback (its `--note` if there is one, else the
message), and when a check of the task or the project fails and later passes. No model is asked.

```sh
harness memory candidates           # what was written down, and where it was seen
harness memory confirm C-1          # the human's word: now a memory or a lesson (an agent names it with --from M-n)
harness memory drop C-1             # wrong: it is not proposed again
```

A candidate is a guess. The brief shows the two newest as unconfirmed. It never becomes a check and is never passed
on. The same thing from another message or task confirms it by itself; one that does not come back within 30 days is
no longer shown. Text over 300 characters, or that looks like a secret or personal data, is not kept.

**Lessons** are the engineer's own mistakes. The first time, a lesson is a note. The second time
(`harness lesson add --same L-1 …`), ask first: did whoever made it have the rule in front of them?

- **No**: information was missing, not a check. Write the rule where the next one reads it before the work: `AGENTS.md`,
  or the page that such work starts from.
- **Yes**: words did not hold, and it should stop being prose:

```sh
harness lesson promote L-1 --check "make docs-check" --text "API docs regenerated"
```

turns it into a Definition-of-Done item that every later task in the project must pass. That is the
self-improvement loop: what words cannot prevent becomes a check, not one more reminder. `harness retro` reads the journal and shows
where time went — which items the stop gate caught most, how often tasks stalled, what was waived.

### Passing on what you know

A lesson stays with the engineer who learned it until the human says to pass it on:

```sh
harness lesson share L-3 --to bob --run E-20261225-1a2b3c --from M-12   # or --to all
harness lesson shared                # who holds it, and whether the mistake came back there
harness lesson withdraw L-3          # take it back from everybody who got it
```

- **It comes with proof.** `--run` names a run that passed and shows the rule works. A run that failed is refused.
- **The human decides.** An agent names the human's message. Without one, nothing goes over, and harness prints the
  lesson, who would get it and the run, to ask with. It does not check that the message is about this lesson.
- **It applies where it was learned.** A lesson of one project shows up only in that project. One noted with
  `--everywhere` applies in every project.
- **The receiver sees where it is from**, in the session brief and in `harness lesson list`. If it happens to them too,
  `harness lesson add --same` counts it, and `harness lesson shared` says that words did not help: make it a check.
  "Not noted again" is no proof that the lesson worked.
- **Knowledge goes over, a layer does not.** What an engineer can take on still shows only in
  [what they closed](record.md#who-has-done-such-work-before).

**A memory** goes the same way, on the human's word:

```sh
harness memory share staging-reset --to bob --from M-12   # again, after you changed it: brings the copy up to date
harness memory shared                                     # who holds it, and whether it is still what you know
harness memory withdraw staging-reset
```

A memory is a fact, so it goes with where it is from instead of a run, and facts go out of date: `harness memory shared`
says when you changed or forgot yours. It never replaces a memory of the receiver's, and one the receiver rewrites
is theirs from then on. Memories about a person (`--type user`) are refused. Copies are not sent to OpenViking.

**A playbook** is how you do a kind of work, on one page. harness ships its own; yours stand beside them:

```sh
harness playbook add money --file money.md --title "Moving money" --when "refunds, payouts"
harness playbook                                                     # the ones that ship, yours, and what others gave you
harness playbook share money --to bob --task T-20261224-refunds --from M-12
harness playbook shared                                              # who holds it, and how often it was opened there
harness playbook withdraw money
```

It goes with a closed task it was used on. harness does not check that the page was followed there. `harness playbook
shared` counts how often it was opened, because a page nobody reads changes nothing. The receiver finds it in
`harness playbook`, by the work it is for; the session brief does not print it. As with a memory, sharing again brings
the copy up to date, and nothing of the receiver's is replaced. A page is at most 12,000 characters, and cannot take
the name of one that ships.

None of them goes to an engineer who works for another organization. Knowledge that belongs to the team goes into the
[organization's repository](data-organization.md), and a check goes with the project. harness does not look for private
details in the text, so read it before you say yes.

#### On another machine

Engineers on different machines share a git repository, a private one for this alone. In a team the owner
sets it with `harness team exchange <repository>`, and each member joins as their team name. A machine
without that roster entry joins it once:

```sh
harness exchange join git@example.com:team/knowledge.git --as ada --from M-12
harness memory share staging-reset --to @bob --from M-13    # @ is an engineer on another machine; @all is everybody there
harness exchange sync                                       # hand over and take in; bob's machine does the same
harness exchange list                                       # who is there, and when each last synced
harness exchange leave
```

- **Everything above works across machines too**, one `sync` on each side later: updating, taking back, and what
  `harness lesson shared`, `memory shared` and `playbook shared` say. They show the other machine as of its last sync.
- **Nothing runs by itself.** Without a sync nothing goes over and nothing is taken back.
- **Syncs on one machine take turns.** The second says that it waits for the first. Passing something on or taking it back
  waits for neither.
- **What was said yes to is what goes.** Changing your copy changes nothing there until you share it again.
- **It leaves the machine.** Everybody who can read the repository can read it, and the repository's history keeps it
  after `withdraw`. What goes back to you is numbers: how often a lesson was noted again, tasks closed, pages opened.
- **Whoever can push to the repository can put text in front of your agents.** Joining it is the human's to say, or the
  team owner's when they name it on the roster. What comes in is kept as somebody else's and never replaces what is yours.
  harness does not check who pushed a directory.
- **What you remove or rewrite stays that way**: a sync does not put it back.

**A skill** of your agent tools (`~/.claude/skills/<name>` and the like) goes this way too, and only this way: engineers of
one user on one machine share their tools' skills already.

```sh
harness skill share pdf --to @bob --task T-20261224-forms --from M-12   # then `harness exchange sync`
harness skill list                               # on bob's machine: what waits for a yes
harness skill show ada/pdf@1a2b3c4d5e6f7081      # every file of it
harness skill accept ada/pdf@1a2b3c4d5e6f7081 --from M-7
harness skill shared                             # who installed it; `harness skill withdraw pdf` takes it back
```

- **A sync installs none.** A skill acts: a tool loads it by itself, it can bring programs, and it can ask to use tools
  without a question. So the human over there says yes, to exactly the content they saw. A change waits for a new yes.
- **Before each yes harness says what it holds**: the files, which of them are programs, what else its `SKILL.md` sets, such
  as `allowed-tools`. It does not judge whether that is safe. Read it.
- **It is installed for the tools harness is wired to**, under another name where that one is taken. One that is rewritten
  there is theirs: no update or withdrawal touches it. A withdrawal removes only the files harness wrote.
- **Text only**, at most 50 files and 200,000 bytes, without links. Hidden files (`.env`) and `__pycache__` are left out.
  Files with secrets under other names are not found out. `harness skill shared` does not know whether a skill is used.
- A project's skills go with its repository, and a plugin's with the plugin.

A lesson or memory of one project shows up where the project has the same id. This was tested with two homes on one
Linux machine and a repository on its disk, not yet between real machines or through a hosting service.

## Your own machines

Two machines of one person can hold the same memory and lessons, with no server between them.

```bash
harness peer pair
```

shows a one-time code. In your own terminal on the other machine:

```bash
harness peer join ABCD-EFGH-JKLM-NPQR
```

Then, on each, `harness peer serve` keeps them the same while it runs; `harness peer sync` does it once, with a machine
that is serving. `--at <address>` names a machine that is not found by itself. `harness peer list` shows them and
`harness peer remove <id>` ends it.

- **All memory and lessons go over, preferences included.** Skills, candidates, tasks, evidence and authorizations do
  not. Pair only machines that are yours.
- **The later change of a record wins**, a removal included, where *later* means by at least a whole second. A
  memory records the second it was written in, not the millisecond, so two changes to one record inside the same
  second are indistinguishable: both machines then keep the one whose text hashes higher. They still agree with
  each other — which of the two they agree on is arbitrary, and is not who wrote last. A text that is replaced is
  kept under `peers/replaced/`. A memory counts from when harness wrote it; a removal, and a file edited by hand,
  from the first sync that sees it, and never from before the change it replaces — so a machine whose clock reads
  earlier than its own records, one put right after running fast or back from a snapshot, does not lose later work
  to earlier work. A record that claims a time in the future counts from when this machine first saw it.
- **Who may.** Pairing, serving and removing are done by the human in their own terminal. An agent may run `sync` and
  `list`, and may not write under `peers/`, where the keys are.
- **The link.** Noise (`snow`), with each side's key fixed at pairing; the code is mixed into the pairing handshake and
  is good for one machine, ten minutes and a few wrong tries. A machine that serves tells whoever asks on the local
  network a random id and its port, no name.
- **Limits.** Nothing starts `serve` for you. A sync carries at most 8 MiB. Removing a machine stops further syncs; it
  cannot take back what that machine holds. Some networks and firewalls drop the question who is there: then use
  `--at`. Tested with two homes on one Linux machine, not yet between two real machines.

## Leases and reclamation

Agents start dev servers, create scratch directories, build worktrees and containers — and leave them.
Anything a task starts is registered:

```sh
harness lease add process 48213 --note "dev server on :8080"
harness lease add path /tmp/load-test-data --ttl 2h
harness gc --task T-20260301-load-test      # stop and remove what that task holds
harness gc                                  # everything expired or orphaned, plus evidence past retention
```

**Releasing the checkout you work in.** If you registered an open task's own worktree by hand without a
cleanup command, use `harness lease release <id>` before finishing the task. When the tree is clean and a
remote-tracking branch or tag contains HEAD, only the lease is removed. The checkout stays for the task's
final checks, even with submodules. Retire it separately. Extra worktrees still go through Git's normal removal
and stay leased if Git refuses. If an open task was checked in a worktree that is removed, harness names the task
and [how it goes on](#task).

**Hooks register what they can prove.** After each command, and when a turn ends, harness registers what the
session left running, for the task in hand, and tells the agent after the command that did it:

- a process whose environment carries the session's `HARNESS_SESSION` and that still runs under the agent or was
  left behind by its shell. One that made itself a daemon (a build server, `tmux`) may serve others: `harness lease
  list` shows it as unknown, and harness leaves it alone;
- a container, when `docker run -d` printed its id and nothing else on the line could have, or when `docker compose
  up -d` started it: compose lists it in the project of the directory the command ran in, and the engine says it
  was made there while the command ran. The project's older containers stay. Podman and remote engines are named as
  not registered;
- a worktree that `git worktree add` made while it ran. One that was there before is not the session's, whatever its
  commands say.

So a worktree or a container you made yourself stays yours when a command of the session finds it there. In Claude Code
that includes what you make while the command waits for you to allow it, up to three seconds before you do; other tools
do not say how long it waited, and there the wait counts as part of the command. What you or another session make while
the command runs looks the same as what it makes, and counts as its own. Two things show that it is not: git says that
it made no worktree (`fatal: …`), or Claude Code says that the command failed.

**The end of the session gives them back.** The hook starts `harness gc --auto` in the background: it also takes
processes, containers and worktrees you registered whose time ran out or whose task closed. When a session crashed, its agent
process is gone, and the next hook of any session does the same. A container is removed with what was written
inside it. A worktree stays while it has uncommitted changes, a commit no branch holds, a git lock with a reason, submodule
work or history that would be lost with it, or an open task or a process working in it; `harness lease list` says
why, and it is tried again after an hour. A leftover lock — none given, or git's own `initializing` once the tree
is formed — is unlocked and the same checks run. A clean tree that holds submodules is then removed; git refuses
that without `--force`, and harness uses `--force` only after those checks, never to override a lock that names a
reason. The removal is asked of the worktree's own repository, so a recorded root that is gone or that named a
parent checkout cannot keep it. A new file nobody has added counts as such a
change, also where your git is set not to show those (`status.showUntrackedFiles = no`). **Content the repository told git to ignore does
not hold a worktree back, and goes with it**: a `target/`, a `node_modules/` or a `.env` that `.gitignore` names is
removed along with the rest, and the release says how many such paths went (`worktree removed (2.0 KB, with 1 path git
ignores)`). That is a decision, not an oversight. Holding a worktree back for ignored content would free nothing on any
checkout that has ever built, and nothing in the shape of an ignored path tells a stale build directory apart from a
hand-written `.env` — so harness follows your own `.gitignore` rather than guess, and says what went. Ignored content
you mean to keep is kept by committing it, by moving it out of the worktree, or by holding the worktree under a lease
of its own. Run `harness gc --auto` by hand
before that and it names what it still keeps, why, and when it tries again. Paths, and leases with a `--cleanup`
command, wait for `harness gc`. To keep something past the session, take it on yourself: `harness lease add
process <pid> --ttl 3d`. `[resources] auto_reclaim = false` turns the giving back off.

What ties a process to its session is the environment, which so far only Claude Code passes on to the commands it
runs. In other tools nothing is found, and `harness lease add` remains the way. macOS hides the environment of the
programs it ships. All of this was run on Linux with a stand-in for the agent tool, not yet in a live session.

For tasks whose project directory is unavailable, see [task archive review](task-gc.md).

**What it gave back.** `harness gc` adds up what went: `Reclaimed 1.1 GB of disk, 2.8 GB of memory and 7.2 cores.`
Before a registered process is stopped, harness measures it and everything below it, and counts those that are gone
afterwards. Only what was measured is named. `at least` in front means there was more that nobody could measure: a
container, what an `other` lease held, or a process the system tells nothing about. `harness gc --dry-run` says the same
for what would go, and names what would be kept.

- *Memory* is what is there only because these processes run: what they wrote, in RAM, compressed or swapped out. A
  page several of them share counts once, and files the system can read again do not count, so it is less than the
  `RSS` of `ps` added up. On macOS it is the memory Activity Monitor shows for each process, less what that counts
  twice; on Linux it is the proportional set size (PSS) without files.
- *Cores* are the processor time used over at least half a second: 7.2 cores are 7.2 processors kept busy just then.

**Running short.** When a disk is 90% full, the five-minute load reaches 2 per core or 90% of the memory is in use, the
next prompt or session start says so once and names the task whose registered things hold the most (`[resources]` in
[configuration](configuration.md#engineertoml)). Cached files do not count as memory in use. In a Linux container with a
memory limit of its own (cgroup v2), the limit counts when it is nearer.

The `leases` item keeps a task open while it still holds something you registered, so cleaning up is part of done rather
than a favour. It counts what was registered from any directory, another project's included, and `harness gc --task <id>`
gives all of that back. What was registered for another task, or for none, stays, and so does what a hook found in
another project: that goes with its session, unless you add `--all`. Without `--task`, `harness gc` takes what is due in
the project at hand; with `--all`, or where there is none, in every project.

**What no lease covers.** `harness gc` also reads the worktree list of the checkout it stands in and names every
worktree outside every lease — what it holds, when it is locked and why (a lock with a reason is shown as
`locked: <reason>`; a bare lock as `locked, with no reason recorded`), and, when its directory is gone, that
`git worktree prune` clears the record. It names them and stops: a worktree harness did not register may be another
session's checkout, or the one you are in, and a lock on one is somebody's decision. Release the lock
(`git worktree unlock <path>`) and register the worktree with `harness lease add worktree <path>` to let `gc` give it
back. Everything else nobody leased — a process, a container, a scratch tree — it still cannot see, and says so.

A lease belongs to the task, the checkout (`root`) and — with `--env` — the environment it serves. A dev
server on `:8080` in `dev` and one on `:8080` in `staging` are two leases, not one; a browser profile
directory carries its task and environment in its path, so cookies are never shared between them:

```sh
harness lease add other port:8080 --env dev --task T-1 --cleanup "kill 48213"
harness lease add path .harness/local/browser/T-1/dev --env dev --task T-1
```

A lease with an active consumer is never reclaimed: a live process, an unexpired lease and an open task
keep it. A crashed owner (its process is gone) is due at once, and `harness gc` runs the cleanup command
the owner recorded on the lease when it started the resource — for a dev server, stopping the process
group it launched, so no listener is left behind. The command runs in the workspace of the project that was at hand when
the lease was registered, or in the directory you were in when there was none, and not where `harness gc` runs. When
that place is gone, it runs in an empty directory, because in another checkout the same names are other things, and the
output says so. What fails there stays on the list, and `harness lease release <id>` runs its command where you are. Files
of its own apart, harness only ever reclaims what is registered for this engineer. It never signals process 1, or a
process that runs the command itself, whoever it runs as.

**When nobody can tell.** On macOS, harness asks `ps` whether a registered process still runs. In a sandbox, such as the
one Codex runs commands in, no `ps` starts, and on a very busy machine it may not answer in time. `harness lease list`
and `harness board` then say `cannot tell whether it runs`, and the lease stays. `harness gc` gives back the rest, says
the same and ends with exit code 1. A process whose number nobody has any more is gone, and that is seen without `ps`.

**Writes that were cut off.** harness writes a file under a temporary name, such as
`.leases.json.6720227d.61925.tmp` (eight random digits, then the number of the process that writes), and renames it when
it is complete. An agent tool ends a hook that runs over its time limit. The signals that ask for that (SIGTERM, SIGINT
and SIGHUP) wait until the file has its name and, for a lease, until the journal has the line about it. SIGKILL waits
for nothing: the temporary file stays, and the change in it was not made. `harness gc` deletes such a file when its
process is gone and nothing has touched it for an hour. It looks through the machine home, but not in the homes of other
engineers, nor at evidence, which goes when its own time is up. `harness gc --auto` and `harness gc --task` leave
these files alone. Seen on macOS: Claude Code 2.1.288 sent SIGTERM, and SIGKILL 1.3 seconds later; Codex 0.160.0 sent
SIGKILL at once.

## Reports

A report is written for a reader. `harness report --for <audience>` prints a skeleton whose first line is the
conclusion, shaped for who will read it:

| Audience | Reader | What they need |
|---|---|---|
| `programmer` | Whoever reviews or continues the code | The micro view: what changed, where, how it was proven |
| `architect` | Whoever owns the system's shape | The macro view: boundaries, dependencies, trade-offs, debt |
| `quality` | Whoever answers for stability | Compatibility both ways, coverage, failure and rollback |
| `lead` | A manager with one minute | The outcome, and the decision or support you need |
| `product-logic` | The product manager | The rules: situation → outcome, and the defaults you chose |
| `product-design` | The designer | The flow as the user meets it |
| `visual` | Whoever judges how it looks | Screens and states, before and after |
| `business` | The business owner | Impact and result, in their units |

`harness report lint <file>` checks a draft: the conclusion comes first and is short, the whole fits its
budget, and the few things the reader must not miss are marked — a few, not everything. With the stop hook
installed, a long final message that buries its conclusion is sent back.

Set `audience` under `[report]` in `engineer.toml` to choose the usual reader and budget. The default still enforces report style and counts how often style alone would block an ordinary reply. Set `advisory_reply_style = true` under `[report]` to let ordinary replies omit bold emphasis or a default reader section, or introduce the answer with a colon. A factual answer to a lead need not say “no decision needed”. Length, hedging, identifier and evidence checks still apply.

A task reader (`harness task edit --for quality`) or a first line such as `For: quality` still applies that reader's full checks to long replies. Short replies still need meaningful names for IDs. Several readers get several files from `harness report --for lead,quality`. Checked together, their numbers and open items have to agree.

The journal's `turn.reply` counts reviews (`checks`), ordinary replies flagged only for style (`style_only`), and actual report refusals (`blocks`). It records the display widths of the final reply and its repeated prose (`final_width`, `repeated_width`). Missing or null means unmeasured. Each extra exact copy of a prose paragraph of at least 16 characters counts once. Above 64 KiB repetition is unmeasured. These counters store no text and cannot count intermediate messages shown by the host.

Ordinary parked and done notifications skip a repeated status and message already accepted by the same channel (`notify.duplicate`). Failures can retry. Incidents, urgent work and approvals still go through. Acceptance does not imply a human read it. An unavailable receipt or lock can result in another delivery.

## The journal

Everything above writes to an append-only journal: tasks opened and closed, stop-gate refusals, approvals,
standing grants, delegations, hook errors. It is what `harness retro` reads and what you read when you want
to know what your engineer actually did.

# Command reference

[简体中文](cli.zh-CN.md)

```text
harness [-C <dir>] [--project <id>] <command> [<args>]
```

`harness` with no arguments prints the overview; `harness <command> --help` explains a command and every
option. `-C <dir>` runs as if started in that directory. `--project <id>` (before the command) makes a
registered project the one this command is about, for shells outside any repository. The engineer and
the board are machine-level and span repositories → [concepts](concepts.md#projects-and-the-engineer-home).
This page lists every command with what it is for; the help text is the reference for options.

## Exit codes

Scripts, hooks and other tools branch on these.

| Code | Meaning |
|---|---|
| `0` | Done, yes, allowed |
| `1` | Error: something is wrong with the request or the setup |
| `2` | Not done: the Definition of Done has open items (`dod check`, `done`) — or, from a hook, a refusal |
| `3` | Waiting for the human's approval |
| `4` | No: denied, withdrawn or expired — or the command is the human's to run and an agent ran it |
| `64` | Usage error |

`harness prove -- <command>` returns the exit code of the command it ran. So does `harness x <operation>` —
or `3` / `4` when the operation needs an approval it does not have.

Some commands are **the human's**: they change who may do what, so they refuse (exit `4`) when the shell they
run in belongs to an agent tool. They are marked *human* below. → [authorization](authorization.md#what-an-agent-cannot-do)

## Start

| Command | What it does |
|---|---|
| `harness setup` | Create this machine's engineer: identity, policy, memory. Running it again keeps what exists; `--force` (*human*) rewrites the identity |
| `harness engineer record` | What each engineer on this machine has done, by area and layer, from closed tasks; `--area` and `--layer` ask who has done such work → [closure record](record.md#who-has-done-such-work-before) |
| `harness engineer as` | What this engineer works as; choosing is *human* (an agent adds `--from M-n`) → [engineering basics](fundamentals.md#what-you-work-as) |
| `harness project list` | The projects this engineer knows: the registry in the engineer home, plus state directories under `projects/` not registered (shown as unregistered); the current one is marked; `--json` (`harness.projects/v1`) |
| `harness project add` | Register a repository in the project registry: `harness project add <path>` (`--id`, `--name`); id and name come from its contract or are derived |
| `harness project remove` | Take a project out of the registry. Its state (`projects/<id>/`, evidence, tasks) is kept |
| `harness project use` | Make a registered project the current one for commands run outside any repository; `--none` clears it |
| `harness project current` | The current project, or that none is selected (`--json`) |
| `harness init` | Adopt the repository you are in: find its verification command, write `.harness/project.toml`, with the test levels it finds drafted as comments and the missing ones named, and register it in the project registry. `--accept` (*human*) takes a loosened project contract as it stands for this checkout |
| `harness integrate` | Wire harness into the agent tools on this machine; `--list`, `--dry-run`, `--scope`; `--remove` (*human*). A file it cannot read or write is named and left as it is (exit 1); the other tools are still wired. Outside a repository the user-scope tools are wired and a project-only tool (`dsh`) is skipped with a line saying why; `--scope project|local` without a project stays an error |
| `harness doctor --features` | Show active project settings for questions, candidates, planning hints, tool audit, snapshot compression and other local features as JSON. Run the ordinary health check separately for host wiring. |
| `harness doctor` | Check everything: runtime, engineer, policy, project, agent tools, tiers, bridges. Names the `harness` on `PATH`, its version and whether its receipt says it came from a release tag or a build, and warns when that binary is older than the checkout's `rust/Cargo.toml`. Reports Claude Code `disableAllHooks: true` when that key is readable. When the project pins `[packs]`, reports whether the pinned copy is synced and its manifest valid (and the declared domain / stack ids resolve). Exit 1 on a failure |
| `harness whoami` | Who this engineer is |
| `harness worker` | The worker record (`harness.worker/v1`): a seat that keeps its owner, organization, budget balance, deliverables, open items and execution history when the agent tool changes. `init` writes it (`--org`, `--owner`, `--round`); `show` reads it (`--json`, `--worker`); `use` appends a versioned execution (its session: `HARNESS_SESSION`, else the agent session noted above the command, else none); `deliver` records a content-addressed deliverable under one delivery key and marks that key effective in the worker's round, once; `check` validates it and says, for every deliverable and execution, whether its proof is here, in a store this machine cannot read, or nowhere; `migrate` derives one from old Engineer data → [worker record](worker-record.md) |
| `harness version` | The version |
| `harness followup request` | [Run one follow-up request](followup.md) |
| `harness followup stream` | [Process local requests for one project and identity over JSON lines](followup.md) |
| `harness followup serve` | [Serve one authenticated team request](followup.md) |
| `harness followup tick` | [Run due refreshes and deliveries](followup.md) |
| `harness self path` | Where harness is installed |
| `harness self update` | Update now. An installed release does this by itself while you use it → [updates](updates.md) |
| `harness self changes` | What the last update changed; `--short` for the few lines it announced |
| `harness self rollback` | Go back to the version before the last update; that update is not installed again by itself |
| `harness self trial` | How work went with this release here, against the one before → [one machine first](updates.md#one-machine-first) |
| `harness self vouch` | Let the machines that wait for this engineer have this release; *human* (an agent adds `--from M-n`). `--withdraw` takes it back |
| `harness self refresh` | Bring the hooks, contract and skill already wired for you up to this version; every update runs it |

## Work

| Command | What it does |
|---|---|
| `harness brief` | Where things stand: task, clock, open items, what waits for the human. `--mode trimmed` picks the trimmed layout. Names both versions when the `harness` on `PATH` is older than the checkout it works in (→ [the session brief](concepts.md#the-session-brief)) |
| `harness board` | Every open task and why it matters: harm under way, then the human's stated order, then severity and priority; `--team` adds every engineer on this machine, read-only; `--json` is one [snapshot for another program](#json-for-another-program) |
| `harness summary export` | Preview (default, writes nothing) or export this engineer's read-only team progress summary (`harness.team.summary/v1`) for other machines: open items, deadlines, blockers, pending decisions and evidence ids (`--out FILE`, `--json`; `--dry-run` previews even with `--out`) → [team progress summaries](concepts.md#team-progress-summaries-across-machines) |
| `harness summary merge` | Merge summary files from several machines into one file ordered by overdue risk and waiting-on-decision, marking each source's `generated_at` and marking sources older than `--stale-after` (default `24h`) as not latest (`--out FILE`, `--json`) → [team progress summaries](concepts.md#team-progress-summaries-across-machines) |
| `harness incident` | Open an incident with a fact and ask the human to declare it; with no argument, what is in force and which steps are prepared → [engineering basics](fundamentals.md#during-an-incident) |
| `harness task debt` | Leave something for later as a task with a date and a cost; it closes when a commit took its marker out of the code. Without a text: what is left here → [engineering basics](fundamentals.md#something-left-for-later) |
| `harness task improve` | Leave what will be done differently as a task with a date → [engineering basics](fundamentals.md#looking-back) |
| `harness task needs` | Say that a task waits until another is done; on a fork it orders sibling forks and refuses a cycle; `--drop` takes it back |
| `harness plan show`, `harness plan save`, `harness plan review`, `harness plan check` | [Read, revise and independently review one Markdown plan](planning.md) |
| `harness task plan` | A split task: who carries what, what decides the date, what is at risk, which parts are waiting and for whom; `--all` shows what needs you over all open tasks → [engineering basics](fundamentals.md#splitting-work) |
| `harness task rollout` | What ships and what is not ready, on one page → [engineering basics](fundamentals.md#going-out) |
| `harness task watch` | Leave a task that comes due when a release should be looked at |
| `harness clock` | How much time is left, and what that changes |
| `harness task new` | Start a task at P2 by default. Use `--why-important` for commitments. A hard window takes `--critical-at <ISO timestamp>` (latest safe start), `--due` and `--why-urgent`. Other options include `--dod`, `--signer "<who>"` for who signs the `--dod` items off, `--check "TEXT :: COMMAND"`, `--urgent`, `--important`, `--from M-n`, `--for <audience>` for who reads its reports, `--layer <task\|module\|system\|cross_org\|platform\|company>`, `--severity <class>` with `--severity-evidence "<fact>"` (a class above the ladder's lowest needs the fact). `--why-urgent` and `--why-important` are kept to 200 characters (cut from the end); a longer reason is still stored cut, and the command says how many characters were dropped. `--from-session` makes it of a [past session](sessions.md#making-a-task-of-one). |
| `harness task list` | List tasks by priority |
| `harness task show` | Show a task |
| `harness task card` | The requirement on one page: scope, acceptance, decisions, open questions, changes, and what nobody has said yet |
| `harness task focus` | Take a task in hand in the current checkout (one task in hand per checkout: a sibling worktree keeps its own). Putting an active one down for it is the human's call: `--from M-n` names the message in which they said so. A task whose folder is gone [moves here](concepts.md#task) |
| `harness task detach` | Detach the current session (`HARNESS_SESSION` or `--session`) from a task without changing global task state |
| `harness task pause` | Put the task down; it stays on the board. The human's call: at their terminal, or `--from M-n`. Refused while the handoff names no next step (`harness checkpoint --next`) |
| `harness task block` | Say the task cannot move, what is needed from the human, and optionally `--recommend` your proposed option/default and `--ask <id>` the sent ask that carries the block (a draft, unknown, answered or withdrawn ask is refused). A task above the ladder's lowest class must also give at least one `--tried "<path already tried inside your authority>"` (repeatable) and `--why-human "<why only a human can move it>"`. Refused while the handoff names no next step (`harness checkpoint --next`) |
| `harness task unblock` | Take a blocked task up again (it queues when another task is in hand) |
| `harness task cancel` | Cancel a task. The human's call, like pausing — except a queued task the agent created and never started, and a fork: an agent with a written `--why` settles the fork so its parent can close, and the reason is written into the parent's handoff |
| `harness task due` | Set or remove the deadline. Putting off what was left for later needs `--why` |
| `harness task edit` | Change title, goal, latest safe start (`--critical-at`), urgency, importance, their reasons (`--why-urgent`, `--why-important`, kept to 200 characters; a longer one is cut from the end and the command says how much was dropped), harm (`--harm now\|possible\|none`), reader (`--for <audience>`), layer or severity (`--severity <class> --severity-evidence "<fact>"`; `--severity none` clears) |
| `harness task order` | Put the human's own order on the board: the task ids, first to last; `--from M-n` names the message (an agent needs one), `--clear` takes it back |
| `harness task depth` | Verify one task `light`, `full` or `deep`, whatever the project's risk levels say; `auto` goes back. Verifying less needs the human's message: `--from M-n` |
| `harness task escalate` | Record that the root cause lives above this task's layer (`--layer <above> --why "<the root cause>"`); the task cannot close until raised to that layer or an ask to its owner is sent |
| `harness task move` | Give a started task to the checkout its work is in: `harness task move --here`, run in another worktree of the same repository. harness reads from the history where the work starts; `--why` says why what stays behind need not count → [one task in hand per checkout](concepts.md#task) |
| `harness task transfer` | Hand one open task to another engineer on this machine: the record moves to their home and the owner changes |
| `harness task export` | Write one task as a portable bundle (`harness.task.bundle/v1` JSON): record, handoff, asks and the evidence records it references, each file bound by SHA-256 (`--out FILE`, default stdout). `--with-forks` also carries the task's unfinished forks, each with its handoff, asks and evidence (closed forks stay behind). Lists every file it will carry with its size first; refuses on common sensitive content and names where it is, never the value; a person allows each finding by id with `--allow-sensitive S-…` (recorded in the bundle). Raw logs are **not** carried unless `--with-logs` is given: each record still carries its command, exit code, commit and the log's SHA-256 and size. Does not carry leases, auth grants, focus pointer, other tasks, memory, inbox, journal, artifacts, or engineer identity/policy |
| `harness task import` | Import a task bundle into this engineer's home (`--to <engineer>` for another on this machine, `--root PATH` for the local checkout): validates schema, task id and every evidence digest, re-points `root` at the local checkout, places any forks the bundle carried and prints the next ready part, and refuses to overwrite an existing task id (parent or fork) or evidence with different content. A record whose log the bundle did not carry is written as omitted, not verified: `harness evidence show` says `raw output not carried` |
| `harness dod list` | What done means for the task, including the project's items that name a signer and where their sign-off stands |
| `harness dod add` | Add an acceptance item, optionally with `--check <command>`, or with `--signer "<who>"` when a named person or role signs it off |
| `harness dod rm` | Remove an item of the task's own, with `--why`: kept on record and shown when the task closes |
| `harness dod attest` | Attest an item no command can prove, with `--evidence` naming a run that passed (`E-…`) or the human's message (`M-…`); `--quote` gives the words in it that show this item (asked of a run from P6 up, and of a task that names no layer) → [sign-off](fundamentals.md#signing-off) |
| `harness dod waive` | Waive an item, on the record, with `--why`; optional `--until <when>` (the waiver re-opens the item and leaves a follow-up task when it expires), `--compensate "<control>"` and `--because <class>` (a class on the priority ladder). `harness dod waive risk` waives the checks of a high-risk change: the human only |
| `harness dod check` | Evaluate every item. Exit 0 only when all pass; `--json` for tools |
| `harness done` | Close the task: runs the whole Definition of Done and closes only if it passes |
| `harness checkpoint` | Note progress in the task's handoff. `--next "<line>"` also writes that line first under "## Next steps" — what whoever picks the task up does next — above whatever already stands there (`--sync` is kept for compatibility; nothing is committed) |
| `harness handoff` | Print the handoff; `--check` tests that it is portable |
| `harness sync` | No-op: task records and handoffs live only in the engineer home and are never committed. Use `harness task export` / `harness task import` to move one |
| `harness inbox list` | The human's messages that are not triaged yet. `--all` lists every record and marks what the human did not write |
| `harness inbox show` | A message in full |
| `harness inbox add --summary "<summary>"` | Capture a sanitized local summary without hooks. It cannot authorize a stop or decision. |
| `harness inbox triage` | Say what a message is: task, change, question, decision, feedback, stop, other. `--kind task` needs `--task <id>` (or `harness task new --from M-n`); without one it exits 1 and the message stays open. New feedback requires `--scope personal`, `--scope task` or `--scope project`. Use repeatable `--rule` for [shared rules](concepts.md#shared-rules) |
| `harness ask add` | Record what somebody else has to do, as a draft; `--default` makes it a question they decide, with what is done until they answer |
| `harness ask list` | The task's asks, oldest first (`--json`) |
| `harness ask send` | Send a draft ask — `--channel notify\|human\|other`, or `--channel engineer --to <engineer>` for another engineer on this machine (refused, exit 4, when that engineer's worker is in another organization). With no id, send every draft of the task |
| `harness ask answer` | Record what was done or said in answer; `--from M-n` names the message that carries it |
| `harness ask reply` | Answer a peer ask in this engineer's mailbox; the reply goes back to the asker. Another organization's peer mail is not listed or shown, and a reply to it is refused (exit 4) |
| `harness ask board` | Every ask that is sent and not yet answered, by task |
| `harness ask withdraw` | The ask is no longer needed: say why |
| `harness ask followup` | Follow up on a sent ask: who was contacted and what they said (`--note`); `--by <when>` moves the date agreed |
| `harness ask reschedule` | Agree a new date for a sent ask (`--by <when>`); the old date stops reminding, the new one reminds once when it passes |
| `harness intake` | Draft a task from goal, done criteria and evidence; `--commit` creates it |
| `harness decision show` | Dawn show-work for a task's micro-change ledger |
| `harness decision record` | Record one micro-change (action / verdict / evidence) |
| `harness decision resolve` | Resolve the latest pending decision (`keep` / `discard`) |

## Prove

| Command | What it does |
|---|---|
| `harness verify` | Run the project's verification gate, recorded as evidence. With `[[gates.part]]`, only the parts whose files changed run; `--whole` runs all of it. The output names the parts that ran or stood on an earlier pass and why; when the whole gate runs instead it names the reason (no receipt in this checkout yet, unknown path, pending contract change, mixed parts, explicit `--whole`). Use `--part ID` to check one declared part during local development, shown as a `check`; its result cannot satisfy the gate. `[[gates.input]]` and dirty submodules extend the cache key; a second process with the same key joins in flight; `live = true` parts always run. A contract change the human has not accepted yet runs the whole gate under the terms in force. `--workspace <sandbox>:<name>` verifies a [LayerFS Commit](integrations.md#verify-a-commit-on-this-computer-or-in-a-sandbox) where it is mounted; `--publishable` also asks whether what was verified may go to main, as a [LayerFS Commit](integrations.md#check-before-a-publish) or a [git push](authorization.md#a-push-to-a-protected-branch), and prints the command. The gate takes a machine-wide heavy slot and a place slot. Files written during the run under `[evidence] artifacts` in `project.toml` are kept with the record |
| `harness queue status` | Show this place's gate slots: holders, waiters, pid and process group |
| `harness queue run` | Run a heavy command in a machine-wide heavy slot and a place gate slot: `harness queue run -- <command>`. Ctrl-C, or `kill` with the pid that `harness queue status` shows, stops the command too and frees the slot |
| `harness prove` | Run any command and keep its output as evidence: `harness prove -- <command>` |
| `harness evidence list` | Recent runs of the project in hand (`--json`): the working directory's repository, `--project <id>`, or the current project; `--all` crosses every project, `--task <id>` keeps to one task (one that is no longer here is found by its whole id). Outside a repository with no current project it says so and exits 0 |
| `harness chain` | Draw the call chain in the handoff, with the places it stops, and check its times, retries and shape (exit 2 when something is wrong); `--from <file.py>:<function>` drafts the table from Python code, strength included; `--against <file.py>:<function>` names where the code and the table disagree → [call chains](configuration.md) |
| `harness timeline` | Commits, recorded runs, events and imported files of deploys, configuration or logs on one clock (UTC), each with its source; a stretch nobody recorded says `no data` → [what happened, and why](concepts.md#what-happened-and-why) |
| `harness upkeep` | What is due although nobody asked: old lockfiles, checks that passed and failed on one commit, and what `[[upkeep]]` declares, each with its fact and the command that would make it a task; runs and files nothing → [upkeep](fundamentals.md#upkeep) |
| `harness review` | Somebody else's change on one page: `harness review <branch>`, `<base>..<tip>`, or `-t <task>`. Shows what weighs more, tests changed or lost, what the author says, what is not known, and the questions that follow. Runs and checks out nothing → [reading a change](fundamentals.md#reading-somebody-elses-change) |
| `harness judge` | The questions before the start, seen from the task's layer or `--layer`: `worth`, `budget`, `who`. Name one of these, or `option`, `test`, `turn`, for that fork alone; `--scene` names the situation when the title did not find it. Each with the facts on record → [judgement](fundamentals.md#judgement) |
| `harness judge take` | Keep the answer at a fork beside the task, with the fact it rests on (`--why`). An agent's is a proposal; the human's (`--from M-n`, or their own terminal) stands. On `budget`, `--stop-at` says when to think again |
| `harness bet add` | Write down a choice, what lost (`--over`), what will be seen (`--expect`) and when to look (`--in`) → [judgement](fundamentals.md#judgement) |
| `harness bet list` | Bets to look at now, those still ahead, and what came back |
| `harness bet settle` | Say what came of one: `--held`, `--missed` or `--unclear`, with what was seen (`--saw`) |
| `harness hypothesis add` | Write down a possible cause and what it `--predicts` |
| `harness hypothesis confirm` | Confirm it with two runs, one `--with` the cause and one `--without`, whose outcomes differ |
| `harness hypothesis refute` | Refute it, `--by` a run or a record |
| `harness hypothesis list` | Every hypothesis, what it predicts and what settled it |
| `harness interrogate` | Read-only review: every claim cites a failing run |
| `harness correct` | Replay a check on bad/good trees; `--promote` after it hangs red then green |
| `harness evidence show` | One run: what, where, on which commit, the inner argv of any script, make target or package script its command ran, the end of its output (`--log` for all, `--json`), and whether the record is still what was written: exit 2 when it is not |
| `harness evidence mirror` | Copy a record off this machine, redacted: `--to <dir:/path\|command>` (default: `[mirror] target`); `--flush` retries queued records; `--verify` checks a local mirror copy against its `MIRROR.json` digests. A failed mirror never fails the local record; it is queued |
| `harness tools` | The operations of the organization, the engineer and the project: what each runs, what it needs, how it is rehearsed and undone (`--json`) |
| `harness x` | Run a registered operation: authorized, recorded. `--dry-run` before the name runs its declared rehearsal |
| `harness testbed list` | The providers of verifiable environments this project and this engineer can use → [H8](requirements/H8-verifiable-environments.md) |
| `harness testbed discover` | The instances a provider offers |
| `harness testbed identify` | What a provider reads of an instance, with versions (`--key`, `--instance`) |
| `harness testbed conform` | Run the conformance kit against a provider and print the level it reaches, L0 to L4 |
| `harness testbed ledger` | What the task holds claimed and has not undone; it cannot close until both are empty |
| `harness testbed resolve` | Read what each project check needs of its environment, now: ready, gaps, asks drafted for what only a person gives. `harness task new` does it too |
| `harness testbed claim` | Claim single-use resources in their own system, each with a fencing token, all or none (asks first) |
| `harness testbed unclaim` | Give claims back |
| `harness testbed act` | Drive a business scenario through a provider (asks first); each effect it reports holds the task |
| `harness testbed compensate` | Undo one effect through its provider (asks first) |
| `harness testbed schema` | Print a JSON Schema of the provider protocol: `request`, `response` or `manifest` → [protocol](testbed-protocol.md) |
| `harness testbed serve` | Be a built-in bridge as a provider, for a manifest's `command`: `harness testbed serve k8s-lane --baseline staging` reads lanes with `kubectl` (`--context`, `--kubectl`), or a cluster snapshot file with `--cluster` |

An item made with `harness dod add "<item>" --signer "<who>"` (or `harness task new … --dod "<item>" --signer "<who>"`) is that person's to close: `harness dod attest`, `harness dod waive` and `harness dod rm` on it refuse in an agent session and name whom to ask, so `harness done` does not close the task without them. A project `[[dod.item]]` can name `signer = "<who>"` too (with or without `run`); its sign-off lives on the task, `harness dod attest <item id> --evidence "…"` in a human's own terminal or registered channel. They sign it from their own terminal or a registered chat bridge, and the record keeps who was taken for them, the channel, the time, the content version they saw (the item text and a reviewed file's snapshot digest) and the commit; a change to the content or a commit after the sign-off ends it. What that does and does not prove is in [Authorization](authorization.md#what-it-does-not-catch).

Run independent checks together with `harness prove --jobs 2 --check 'make lint' --check 'make test'`. Only group shell commands that can share a working directory without interfering. The default is one job, with up to eight allowed. Each check gets its own timeout (`--timeout` in minutes), evidence ID and log. A check that is out of time is stopped with everything it started. Ctrl-C does that to all of them. Read output with `harness evidence show <id> --log`. All checks run even after a failure. Receipts appear in command order and the first nonzero status in that order wins. Use the single-command form for live output, `--artifact` or `--on-read`.

`harness prove --on-read hw='cat /sys/…/revision' --on env=staging -- <command>` records what the run was made on beyond the commit: a value a command reads (`--on-read`, kept with the command) or one you state (`--on`, kept as declared). An item made with `harness dod add "<claim>" --on hw=B` is attested only by a passing run that recorded `hw=B`.

When the command exactly matches the project gate, `harness prove` runs it with the project time limit or a shorter requested timeout. A pass on an unchanged checkout supplies the evidence for `harness verify` and `harness done`. Run the gate directly. A wrapper that also runs other commands keeps its own evidence only.

## Authorize

| Command | Who | What it does |
|---|---|---|
| `harness auth check` | anyone | Would this action need approval? Changes nothing. One argument is read as a command line (`'cd pkg && npm publish'`); several are the words of one command |
| `harness auth request` | agent | Ask before an irreversible action no tripwire would catch |
| `harness auth wait` | agent | Block until a request is answered; an agent waits no longer than its [time mode](concepts.md#the-clock) allows |
| `harness auth plan` | agent | Say what a red line affects (`--impact`) and how it is undone (`--rollback`, or `--no-rollback` and why); only then is the human asked. A change [on another machine](authorization.md#on-another-machine) also takes `--rehearsal <run>`, or `--no-rehearsal` and why |
| `harness auth withdraw` | agent | Take a request back after taking a route that can be undone |
| `harness auth list` | anyone | Requests waiting for the human (every checkout of this project; a pending request holds only the checkout that asked, and [the same question](authorization.md#answering) from several is one line); `--all` for everything asked; `--json` |
| `harness auth show` | anyone | One request (`--json`). Exit 0 approved, 3 waiting, 4 denied or gone |
| `harness auth policy` | anyone | The scenarios and tripwires in force; `--edit` is the human's |
| `harness auth audit` | anyone | What ran without a question, by reason (`--task`, `--reason`, `--json`), where the project [keeps an audit](authorization.md#what-ran-without-a-question). `on`, `off` or `auto` switches it; less needs the human's message: `--from M-n` |
| `harness auth approve` | human | Approve a request; a red line also takes its target: `<id> <target>`. `--shown <digest>` refuses if the request is not the one that was displayed. `--once` keeps it out of the count, `--always` makes it a standing grant now |
| `harness auth deny` | human | Deny a request |
| `harness auth codex-list` | anyone | Every pending request of every repository as one numbered list with each option's repository, request, action and binding, and the confirmation entries open per option; with a list id, read that list again and what each option became. Never records a decision (→ [a numbered list](authorization.md#a-numbered-list-across-repositories-561)) |
| `harness auth codex-reply-list` | host | Registered Codex host only: record one bound, one-time choice of a numbered option (`--answer <number>=approve|deny --binding <digest>`, `--target` for a red line). An agent session cannot run it |
| `harness auth replay` | anyone | Local approval replay in JSON, optionally aggregate independent projects with `--everywhere` |
| `harness auth grants` | anyone | Standing grants, and the counts towards new ones |
| `harness auth grant` | human | Write a standing grant: `<scenario> --scope <label>` for everything under a rule's label, or `--like R-…` for exactly what a request asked; `--project`, `--all-projects`, `--expires` |
| `harness auth revoke` | human | Revoke a standing grant |
| `harness auth channel` | human | Let a program of yours pass on your answers: `harness auth channel desktop` for the [desktop app](desktop.md), `harness auth channel phone` for the [Android app](android.md). `--remove` ends it. Only in your own terminal |
| `harness secret run` | agent | Run a command with a credential in its environment and out of its output: `--use <name> -- <command>`. Asks first; `--for`, `--commands` and `--from M-n` say how far the yes goes → [credentials](authorization.md#credentials-by-name) |
| `harness secret list` | anyone | The registered credentials, what is allowed now and the last use; `--json`. Never a value |
| `harness secret check` | human | Whether a credential can be read. Prints no value |
| `harness secret revoke` | anyone | Ask again from now on |

## Think and delegate

| Command | What it does |
|---|---|
| `harness playbook` | Engineering method, one page each: the ones that ship, your own, and what others passed on to you |
| `harness playbook add` | Keep a playbook of your own: `--file`, with `--title` and `--when` |
| `harness playbook rm` | Remove a playbook of your own |
| `harness playbook share` | Pass a playbook of your own on to other engineers: `--to` (`@name` on another machine), and `--task` for a closed task it was used on; *human* (an agent adds `--from M-n`) → [passing on what you know](concepts.md#passing-on-what-you-know) |
| `harness playbook shared` | Who holds the playbooks you passed on, and how often they were opened there |
| `harness playbook withdraw` | Take a playbook you passed on back from everybody who got it |
| `harness template` | Task brief, context brief, design, ADR, RCA, test plan, status; **pack-repo**, **pack-domain**, **pack-stack** scaffolds |
| `harness packs sync` | Fetch the pinned `[packs] remote` + `rev` into the engineer home (`packs/org/<project-id>/<rev>/`), read-only; offline or unreachable remote uses the cached copy and says so; a failed sync never blocks a task. The pack's `tools.toml` (the organization's operations) comes with it: what a new revision adds to the contract is taken at once, what it drops is asked of the human and holds until then. `--rev`/`--remote` fetch one other revision. → [org pack commands](data-organization.md#org-pack-commands) |
| `harness packs list` | Every pack in the pinned copy — id, kind, scope, path, extends — marking the ids `[domains].ids` and `[stacks].ids` declare; `--dir` for a directory, `--json` |
| `harness packs show` | One pack's body and bindings by id; with no name, the manifest (`--dir`, `--json`) |
| `harness packs check` | Validate `manifest.toml` and every body: unique ids, kind/scope/path agree with the content, front matter agrees, bindings 5–9 on custom domains, no orphans, **no authority keys or files**, a `tools.toml` of nothing but `[tools.<name>]`; exit 1 on any error |
| `harness packs new` | Create a minimal pack from the shipped templates, or add one to an existing org pack (`--kind`, `--scope`, `--extends`, `--dir`), and run the same check |
| `harness route` | Which model tier does what |
| `harness delegate` | Hand one bounded piece of work to a tier, as a work order |
| `harness drive` | Hold a headless agent on the task until it is done, blocked or out of budget |
| `harness schedule` | One de-duplicated task list across the engineer's projects: `ready`, `waiting` with the reason for each wait, corrupt records as `gaps`, paused tasks never ready. `--passes`/`--slots` add capacity and selection; every ready row explains itself (`ordering_basis`, and `not_selected` why it was left out), every row carries `dependency_chain` to its roots with cycles named, the preview is deterministic and starts no process or model call. `--once`/`--watch`/`--stop` control dispatch → [global scheduling](global-scheduler.md#one-list-across-projects) |
| `harness lane start` | Work on tasks in the background, each in its own worktree; what exceeds the limit queues. `--worktree <path>` uses one that exists → [lanes](concepts.md#lanes-several-tasks-in-the-background) |
| `harness lane list` | How each lane stands, by its task record and checks; the project in hand (`--project <id>` or the current project outside a repository), or `--all` for every checkout; `--json` |
| `harness lane wait` | Return when a lane has something to tell |
| `harness lane limit` | More or fewer lanes at once from now on; `auto` goes back to the configuration. An agent needs the human's message for more: `--from M-n` |
| `harness lane stop` | End lanes and keep their work |
| `harness lane resume` | Go on with stopped or interrupted lanes, from the handoff |
| `harness lane drop` | Forget lanes and give their worktrees back; refused while anything in them is uncommitted |
| `harness report` | A conclusion-first report skeleton for an audience, or for several (`--for lead,quality`); `harness report lint` checks a draft for its reader, compares several, and that its root cause cites a confirmed hypothesis |
| `harness report --pr` | Print the searchable `## Before / After` block for behavior, measurements or both. Keep the scenario table first when using both. `harness report lint --pr body.md` checks its fields. [What to keep](fundamentals.md#a-claim-of-speed) |

## Project relations

[Working with project relations](project-relations.md)

| Command | What it does |
|---|---|
| `harness relation projects` | Show repository identities, including the host and nested project path |
| `harness relation scan` | Collect bounded local manifest, task and checkout references |
| `harness relation list` | Search active observations by project, resource, version or environment |
| `harness relation show` | Read one observation and its permitted provenance |
| `harness relation record` | Record or correct a dependency or clue. Default visibility is private |
| `harness relation withdraw` | Retract a local observation without destroying its history |
| `harness relation trace` | List possible consumers of a changed resource and the revision to check |
| `harness relation assess` | Record an impact finding and request a check or repair when warranted |
| `harness relation access` | Set or revoke one member’s rights to this project (human) |
| `harness relation route` | Designate the target project’s receiving node or freeze it (human) |
| `harness relation sync` | Refresh authorized views and retry queued requests |
| `harness relation waits` | List incoming requests, or step dependencies with `--task` |
| `harness relation reply` | Return the permitted result for the requested version and environment |
| `harness relation cancel` | Withdraw a local request without marking the step successful |

## Remember

| Command | What it does |
|---|---|
| `harness govern guide` | [Local task and history governance](governance.md). Use `--request -` for JSON on stdin and `--json` for machine output. |
| `harness session import` | Bring the past sessions of the agent tools on this machine under harness: `--dry-run` says what is there, `--agent` names a tool (repeatable). Safe to repeat → [past sessions](sessions.md) |
| `harness session list` | This repository's sessions, latest first: `--all`, `--project`, `--agent`, `--limit`; `--automated` adds the ones programs opened |
| `harness session show` | One session: where it worked, where its transcript is, how to go on with it. `--digest` prints what a model would get of it |
| `harness session recall` | Preview a local [Obelisk export](../experiments/obelisk/README.md) with `--usf FILE`. Add `--allow ID` to select a displayed user excerpt for this repository. List selections without arguments, search with `--search TEXT`, revoke with `--drop ID`. Task creation displays up to two matches. |
| `harness distill` | [Local question memory and organization pilot](question-distillation/pilot.md). Check `--status`, pause with `--off`, resume with `--on`, retry with `--tick` or change local retention with `--keep-days`. |
| `harness session distill` | Have the scribe's model read digests of past sessions and propose what to remember; asks before anything is sent. `--dry-run` sends nothing, `--since` (30d), `--all` for every project, `--keep` remembers without asking again → [what is sent](sessions.md#what-they-are-worth-remembering) |
| `harness session keep` | What was proposed: list it, keep `K-n` or `all`, `--drop` to turn down; *human*, or `--from M-n` |
| `harness session forget` | Drop what harness has of a session, never the tool's own file (`--imported`: every session an import added and nobody went on with since); *human* |
| `harness memory add` | Remember a fact, a preference, a piece of feedback or a pointer |
| `harness memory auto` | Whether harness writes candidates down by itself (the human switches it) |
| `harness memory candidates` | What it wrote down and nobody confirmed |
| `harness memory confirm` | Make a candidate a memory or a lesson |
| `harness memory drop` | Discard a candidate |
| `harness memory list` | List memories |
| `harness memory show` | Show one |
| `harness memory rm` | Forget one that turned out wrong |
| `harness memory share` | Pass a memory on to other engineers (`--to`; `@name` on another machine), or bring their copies up to date; *human* (an agent adds `--from M-n`) → [passing on what you know](concepts.md#passing-on-what-you-know) |
| `harness memory shared` | Who holds the memories you passed on, and whether they are still what you know |
| `harness memory withdraw` | Take a memory you passed on back from everybody who got it |
| `harness memory search` | Search memory (and OpenViking, when configured) |
| `harness mcp serve` | Serve the brief, memory search and candidate notes to a tool that speaks MCP |
| `harness mcp relay` | Record a launch receipt and exec an MCP stdio server with stdio untouched (`--service <name>`); harness can then reclaim it if orphaned → [host resources](host-resources.md#mcp-stdio-instances-across-processes) |
| `harness lesson add` | Note what went wrong and the rule that prevents it; `--same L-n` when it came back |
| `harness lesson list` | List lessons |
| `harness lesson promote` | Turn a lesson into a Definition-of-Done check for the project |
| `harness lesson share` | Pass a lesson on to other engineers: `--to` (`@name` on another machine), and `--run` for the run that shows it works; *human* (an agent adds `--from M-n`) → [passing on what you know](concepts.md#passing-on-what-you-know) |
| `harness lesson shared` | Who holds the lessons you passed on, and whether the mistake came back there |
| `harness lesson withdraw` | Take a lesson you passed on back from everybody who got it |
| `harness skill list` | The agent tools' skills here, and those from other machines that wait for a yes |
| `harness skill show` | Every file of a waiting skill |
| `harness skill accept` | Install a skill from another machine, exactly as shown; *human* (an agent adds `--from M-n`) → [on another machine](concepts.md#on-another-machine) |
| `harness skill share` | Offer a skill to engineers on other machines: `--to @name`, and `--task` for a closed task it was used on; *human* (an agent adds `--from M-n`) |
| `harness skill shared` | The skills you passed on, and where they are installed |
| `harness skill withdraw` | Take a skill you passed on back from everybody who installed it |
| `harness team exchange` | Name the git repository the team shares, or show it; the owner's to set; *human* → [a team's network](team-network.md) |
| `harness exchange join` | Join the git repository through which engineers on other machines are reached; `--as` is your name there; *human* (an agent adds `--from M-n`) → [on another machine](concepts.md#on-another-machine) |
| `harness exchange sync` | Take in what others pass on, hand over what you pass on, and what came of theirs |
| `harness exchange list` | Who is in the repository, when each last synced, and which harness runs there |
| `harness exchange leave` | Leave it: what others passed on goes from here, and yours from there |
| `harness peer pair` · `join <code>` | Pair two machines of yours, once; the human's to run; `--at` names the other → [your own machines](concepts.md#your-own-machines) |
| `harness peer serve` | Listen, and keep memory and lessons the same as on paired machines, while it runs; the human's to run |
| `harness peer sync` · `list` · `remove <id>` | Sync once (`--at` for one address); the paired machines; stop syncing with one, the human's to run |
| `harness lesson rm` | Remove a lesson |
| `harness retro` | What the journal says about how work has gone, the share of time spent on checks included; `-t` looks back on [one task](fundamentals.md#looking-back); `--hygiene` runs a Day-1 anti-bureaucracy and maintenance-tax audit |
| `harness growth` | For you alone: a draft of what you did, each line with its source; `--gaps` holds the record against a layer, without a score → [engineering basics](fundamentals.md#what-you-did-for-you-alone) |
| `harness estimate` | For you alone: how the dates you gave compare with what happened, and whether a slip was said before the date; `--days`, default 90 → [engineering basics](fundamentals.md#dates-that-hold) |
| `harness takeover` | Take on a system, a directory or a file: how it runs, where to read, what is on record, whom to ask, and what could not be found; `--days` sets how far back changes are counted (default 365) → [engineering basics](fundamentals.md#taking-on-a-system) |
| `harness delivery review` | Prepare [review evidence and follow-up](deliveries.md) from the task. Track effort, versioned capability use and recipient outcomes locally. |
| `harness record` | The engineer's closure record, read-only: per project, the current period against the previous equal-length one (`--period`, default `7d`) — closed tasks (exposure), per-closed-task corrections, stop-gate blocks, unsupported claims and decisions, kept-check hits, authorization usage; not comparable under 3 closed tasks; per model across a model change; `--project`, `--json` → [closure record](record.md) Use `--deliveries FILE` for a [local delivery comparison](deliveries.md) across repositories. |
| `harness economics score` | Score the focused task (or `--task`) on reward indicators and cost ledgers; `--layer <task\|module\|system\|cross_org\|platform\|company>` scores every task at that ownership layer across the engineers on this machine; `--json` for machines |
| `harness economics usage` | Tokens, cost and time by task and tier over `--days` (30), main sessions included → [token efficiency](requirements/A3-token-efficiency.md); `--task` for one task, `--pricing <file>` adds an estimate, `--json` |
| `harness economics diff` | ΔScore between two score JSON baselines; exit non-zero if reward indicators regressed (keep refused) |
| `harness economics round` | Start a capped round (`--id` with `--tokens`, `--cost`, optional `--pricing`), or `--uncapped` for replay-only; show one round; `--effective <run:candidate\|mainline:run>` marks a delivery that counted; `--list`; `--json` |
| `harness economics reserve` | Hold a token and cost upper bound against a round's cap and the session's 50/10/40 share before dispatching a model call. Exit 2 and `REFUSED (reason)` when over budget, unpriced, already held, usage unknown, or replay-only; `--no-write` checks without writing |
| `harness economics settle` | Settle a reserved call with its usage (`--event` JSON/file/stdin, or `--input`/`--output`/`--cache-read`/`--cache-write`/`--actual-cost`). Retries and repeated `--event-id` fold into one charge, the larger figure stands; `--usage-unknown` records unknown usage, never zero |
| `harness economics release` | Give a reservation back unused: nothing is charged |
| `harness economics void` | Void a held reservation or a settlement with unknown usage, so it no longer blocks or holds the cap |
| `harness economics reconcile` | Reconcile a round: dedupe counts and findings, actual vs estimated cost, 50/10/40 allocation, unknown calls listed apart, cost per effective delivery and zero-delivery cases; `--offline --events <file\|json\|->` replays raw events read-only and writes nothing; `--json` |
| `harness rsi check` | Validate an outer RSI candidate directory (manifest + evidence ids); nothing is kept |
| `harness rsi adopt` | Prepare adoption after validation; `--baseline` applies economics fitness; playbook/tool/config become owner asks |
| `harness rsi sample` | Generate a self-contained sample source candidate (repo + linked worktree + round + v1 manifest) under `<dir>` |
| `harness rsi check` | Validate an outer RSI candidate: v0 manifest + evidence ids, or v1 source binding (base/candidate SHAs, diff hash, scope, round, worktree, rollback); nothing is kept |
| `harness rsi adopt` | Prepare adoption after validation; `--baseline` applies economics fitness; playbook/tool/config/source become owner asks; never writes the base branch or merges |
| `harness rsi pr` | Write a reviewable PR draft for a validated source candidate (`--out PATH`); text only, never pushes or merges |
| `harness rsi rollback` | Demonstrate a source candidate's rollback in a detached scratch worktree and prove the base branch did not move |
| `harness rsi seeds` | Replay seeds from history: validate the split, `--blind <dir>` writes the generator bundle, `--verify` checks base fails and fix passes, `--report` prints groups and gaps |
| `harness rsi compare` | Run a baseline and a candidate harness on the same task (same fixture, model, budget, timeout) in isolated scratch homes; JSON item-by-item diff with A/A noise, failures and timeouts in the denominator, unstable results marked 待复验 and never adopted (`--plan`, `--out`, `--bins`, `--only`, `--dry-run`, `--json`) |
| `harness rsi reverify` | Independent reverification: frozen holdout fold, verifier-side grader, pre-declared min gain, repeated paired measurement, golden corpus from the base commit replayed against the candidate binary (`--candidate-bin` for an external binary; `source.expected_changes` declares changes; undeclared or declared-unchanged cases reject, a case not run is insufficient evidence), screens for hardcoding / skip-verification / human burden, accept/reject/insufficient-evidence with evidence ids, proposer summary, rotation |

## Evolve

| Command | What it does |
|---|---|
| `harness evolve list` | Every signal in the records: a hand fix, a toolchain failed twice, a stall met twice, a correction heard twice, a claim sent back. `--kind hand-fix\|toolchain\|stall\|correction\|claim` |
| `harness evolve queue --timing FILE` | Read-only timing advice from a dated file. See [RSI-013](rsi-adapter.md#when-to-start-rsi-013). |
| `harness evolve queue` | The research queue: each candidate with its source, hypothesis, expected impact, budget and falsification condition, ranked with reasons; unknown estimates are marked unknown. `--slots`, `--explore`, `--no-explore`, `--manual ID=SCORE`, `--all`, `--json` |
| `harness evolve reject` | Reject a hypothesis: it leaves the queue and returns only when new evidence appears; `--reason`, `--undo` |
| `harness evolve review` | Review predicted vs actual for one candidate (`--round <id>` charges the economics round's settlement; `--note`); `--list`, `--json` |
| `harness evolve order` | The work order that has the agent phrase the check for a candidate |
| `harness evolve replay` | Measure a check on the trees of two recorded runs; nothing is kept |
| `harness evolve settle` | Measure a hand fix's step on this machine; nothing is kept |
| `harness evolve keep` | Measure again, ask the human, and write what is verified where it lives — a tool step, a `[[toolchain]]` declaration (M14, declaration only), or a Definition-of-Done item. Keeping a contract check needs at least one `--quiet` commit where it stays silent, or `--no-quiet "<why>"` |
| `harness evolve revert` | Put a check down for good: journaled, and not proposed again for that evidence |

### Tool manifest (M14)

| Command | What it does |
|---|---|
| `harness bootstrap` | Detect this repository's toolchain and print its manifest (`--write` writes `.harness/tools.toml` and the generated scripts; `--boundaries`, `--linters`, `--environments` draft other things) |
| `harness tool learn` | Learn a fix made by hand into the repository's tool as a step naming both runs: `--failed`, `--passed`, `--what`, `--run`, `--check`, `--name` |
| `harness tool note` | Say a hand fix was the code after all: `--because`, `--task` |
| `harness tool change` | Record a change to the tool that names both runs: `--failed`, `--passed`, `--what`, `--file`, `--task`; the stop gate takes it only when the named file moved after the failing run |
| `harness tool declare` | Declare a `[[toolchain]]` from two recorded runs: `--name`, `--need`, `--check`, `--runs` (repeatable). Declaration only, never an install |
| `harness tool generate` | Write the scripts, skills and README again from `.harness/tools.toml` |
| `harness tool check` | Name a generated file that was edited by hand or is missing (exit 2) |

## Keep the machine clean

| Command | What it does |
|---|---|
| `harness lease add` | Register a process, a path, a container or a worktree a task started; `--env <name>` records the environment it serves (a port or profile name in one environment is not the same as in another) |
| `harness lease list` | What is held |
| `harness lease release` | Give one back now |
| `harness gc` | Give back expired leases, leases of closed tasks, and evidence past retention with the session records whose transcript goes, delete the files of [writes that were cut off](concepts.md#leases-and-reclamation), say [how much disk, memory and processor](concepts.md#leases-and-reclamation) that was, and name (never touch) the checkout's git worktrees no lease covers; `--dry-run`, and `--all` for every project instead of this one. `--task <id>` gives back all that this task holds, wherever it was registered, and no other lease. `--auto` is what the hooks run: only what is due without anybody asking, and it names nothing. A leased worktree that contains an initialised submodule, or carries a bare git lock with no reason recorded, is released once it is clean; a dirty submodule and a lock that records a reason keep it, named in the output ([leases and reclamation](concepts.md#leases-and-reclamation)) |
| `harness resource status` | Host capacity, pressure, active command owners, priority and wait queue as JSON |
| `harness resource run` | Run a foreground command in a shared slot: `--priority interactive\|normal\|low`, `--interactive`, `--parent <id>`, `--task <id>`, `--adaptive`; see [host resources](host-resources.md#operating-p1-2-pressure-priority-and-parent-budget) |
| `harness resource disk` | Measure managed scratch and optional paths in KiB; only `--apply` removes idle managed scratch |
| `harness resource costs` | Learned p95 cost per cached check and the executions avoided by cache hits and in-flight joins in this checkout (`--json`); see [host resources](host-resources.md#operating-p2-1-coalesce-deterministic-verification-and-learn-command-costs) |
| `harness resource mcp` | Count MCP stdio instances across processes with RSS/CPU, ownership (`harness` or `external`), evidence and redacted arguments: `--service <name>`, `--json` (`harness.resource.mcp/v1`), `--apply` reclaims harness-managed orphans after `--grace <duration>` (default 10m); read-only without `--apply`, see [host resources](host-resources.md#mcp-stdio-instances-across-processes) |

## Bridges

| Command | What it does |
|---|---|
| `harness loopx bind` | Use a LoopX goal for this project |
| `harness loopx unbind` | Stop using it |
| `harness loopx push` | Add the task to the bound goal as a todo validated by its Definition of Done |
| `harness loopx show` | The binding and the tasks pushed |
| `harness loopx status` | Read-only todo status pull (never claims) |
| `harness loopx version-ok` | Whether the installed LoopX CLI matches `loopx::SUPPORTED` |
| `harness rsi check` | Validate an RSI candidate directory (`manifest.json` + bad/good evidence, or a v1 source binding) |
| `harness rsi adopt` | Adopt a validated candidate via `correct` or owner-decision |
| `harness rsi pr` | PR draft for a validated source candidate (no push, no merge) |
| `harness rsi rollback` | Rollback demonstration for a validated source candidate |
| `harness rsi seeds` | Validate the replay-seed catalog and split; `--blind`, `--verify`, `--report`, `--json` |
| `harness rsi compare` | Run two harness binaries on the same task in isolation; itemized JSON diff, A/A noise, 待复验 for unstable results, never adopted |
| `harness rsi reverify` | Independent reverification of a source candidate on a verifier-side frozen holdout fold |
| `harness comments scan` | List comments that only repeat the line below, in a file. `--changed`: only those the task in hand added, in every file |
| `harness comments apply` | Delete whole-line restatements from a file |
| `harness formal init` | Write a TLA+ model (module name matching its file), a broken variant that must fail its property, the config and a README under `.harness/formal/<name>/` |
| `harness formal check` | Run `tlc` on the model and its broken variant; refuse a config with no invariant or property, treat a parse error as failure, and pass only when the model holds and the variant violates a property |
| `harness comments scan` | List comments that only repeat the code below, in a file. `--changed`: only those the task in hand added, in every file. A comment is judged whole; strings, here-documents, block scalars and Markdown headings are skipped |
| `harness comments apply` | Delete whole-line restatements from a file. Refuses the session that wrote the comments (exit 4); another session or the human runs it, and every deleted comment's text is recorded |
| `harness comments keep` | Record that a suspect comment stays, with `--because "<why>"` |
| `harness comments replace` | Record that a comment was replaced by a name, type, assertion or lint; `--check "<cmd with {path}>" --bad <file> --good <file>` proves the check fails on the bad sample and passes on the good one first |
| `harness comments report` | Every recorded outcome: deleted, kept with a reason, or replaced; `--json` |
| `harness comments score` | Precision and recall of the scanner on a labelled sample (`restatement: true|false`); `--json` |
| `harness formal init` | Write a TLA+ skeleton under `.harness/formal/<name>/` |
| `harness formal check` | Run `tlc` against a formal skeleton when present |
| `harness channel` | Deliver one notify event (JSON on stdin) to a chat; used by `[notify] command` |
| `harness hook` | Entry point for agent-tool hooks (reads the tool's JSON event on stdin) |

## Recipes

**A task from start to finish**

```sh
harness task new "Rate-limit the export endpoint" --due 4h \
    --dod "Limit agreed with the API owner" \
    --check "Limiter tests pass :: make test-limiter"
# ... work ...
harness checkpoint -m "Token bucket per account; 429 with Retry-After" --next "wire the config flag"
harness dod attest D1 --evidence "API owner agreed 60/min, M-3"
harness dod check
git add -A && git commit -m "Rate-limit the export endpoint" && git push   # -A: new files count too
harness done --summary "Export endpoint is limited to 60 requests a minute per account"
```

**Moving a task to another machine or engineer**

```sh
harness task export T-payments-20260301-add-retry --out retry.task.json
harness task export T-payments-20260301-add-retry --out retry.task.json --with-logs   # carry raw output too
harness task import retry.task.json                 # into this engineer's home, root re-pointed here
harness task import retry.task.json --to grace --root ~/work/payments   # another engineer on this machine
```

The bundle (schema `harness.task.bundle/v1`) carries `task.json`, `HANDOFF.md`, `asks.json` and the
evidence records the task references, each file with a size and SHA-256. `--with-forks` adds a `forks`
list of open forks, each shaped like the bundle itself (without the schema). It does **not** carry leases,
auth requests or grants, the focus pointer, other tasks, memory and lessons, inbox messages, the
journal, evidence artifacts or session transcripts, the micro-change ledger, the EKB publish record, or
the engineer's identity and policy. Import validates the whole bundle before writing anything, refuses
a tampered digest, a missing required file, an unknown schema, an existing task id, or an evidence id
that already exists with different content; a second import of the same bundle reports the task
exists and changes nothing.

**What leaves, and what the check finds.** Before writing, `harness task export` lists every file the
bundle would carry with its size and whether it travels. Raw logs (`output.log`) are **not** carried
unless `--with-logs` is given: each evidence record still carries its command, exit code, commit and the
log's SHA-256 and byte count (`log_sha256`, `log_size`, `log_included`), so the receiver can tell what ran
and can compare a log later; a record imported without its log is marked omitted (`omitted` in
`harness evidence show --json`, "raw output not carried"), is not treated as verified, and a check that
needs an intact record refuses it until it is run again. `--allow-sensitive S-…` lets a person allow a
finding by id; the allowance (engineer, channel, time, place) is written into the bundle's
`sensitive_allowances`, and an agent session cannot make it.

The check reads the task record, the handoff, the asks, every evidence record's `meta.json` as the
bundle carries it (`label`, `command`, `under_test` and any other field) and every log (decoded base64
runs included) for: a mainland China mobile number, an 18-digit mainland China resident ID with a
plausible birth date, a PEM private key (`-----BEGIN … PRIVATE KEY-----`), keys with a known prefix
(`AKIA…`, `sk-…`, `sk_live_…`, `ghp_…`, `xox…-…`, `AIza…`, a JSON Web Token), and a high-entropy token
(32+ characters of letters, digits and `+ / = _ -`, mixed case with a digit, not hex, not a path, 4.5
bits of entropy per character under 40 characters and 4.2 from 40 up). A hit refuses the export (exit 1)
and names the kind, the place and a finding id, never the value.

What the check does **not** find, and the reader should not assume it does: names, addresses and e-mail
addresses; bank card numbers; phone numbers, national IDs and other identifiers outside mainland China;
legacy 15-digit Chinese ID numbers; passwords and secrets that match no shape (a password in a sentence,
a key split across lines); encrypted or compressed data; images and other binary artifacts; anything the
bundle does not carry (leases, inbox, memory, the journal, artifacts, other tasks). A clean export means
only that none of the listed shapes was seen.

**Something that cannot be undone**

```sh
harness auth check -- npm publish                 # would this ask?
harness auth check -- 'cd sdk && npm publish'     # a whole command line: quote it
harness auth request publish --what "Publish payments-sdk 2.4.0 to the public registry" --scope npm
harness auth wait R-20260301-a1b2c3 --timeout 15m # exit 0: go · 3: still waiting · 4: no
```

**Bounded work to the fast tier**

```sh
harness route coder
harness delegate --role coder "Add table-driven tests for limiter.Allow in limiter_test.go; run make test-limiter"
```

**An unattended run**

```sh
harness drive --max-iterations 8 --time-limit 3h
```

**Cleaning up**

```sh
harness lease list
harness gc --dry-run
harness gc
```

**A research queue from the record**

```sh
harness evolve queue                               # top slots with the reasons for each position
harness evolve queue --slots 5 --explore 20       # persist how many slots, and the exploration share
harness evolve queue --manual Q-1063a97f=50 --note "blocks the release"
harness evolve reject Q-efa92ec1 --reason "a one-off, not a wall"
harness evolve review Q-1063a97f --round round-1 --note "after the round"
harness evolve review --list
```

**A round with token and cost caps**

```sh
harness economics round --id round-1 --tokens 200000 --cost 2.00
harness economics reserve --round round-1 --call c1 --run rsi-run-1 --candidate cand-1 --model sonnet --session rsi --tokens 40000
# ... dispatch the model call ...
harness economics settle --round round-1 --call c1 --input 40000 --output 4000 --cache-read 5000 --attempt 1 --event-id e1
harness economics round --id round-1 --effective rsi-run-1:cand-1
harness economics reconcile --round round-1 --offline --events events.json
```

## JSON for another program

A panel or an app reads harness through these, never through the files:

| Command | `schema` |
|---|---|
| `harness board --json` | `harness.board/v1` |
| `harness project list --json` · `harness project current --json` | `harness.projects/v1` |
| `harness auth list --json` · `harness auth show <id> --json` | `harness.auth.requests/v1` · `harness.auth.request/v1` |
| `harness ask list --json` | `harness.asks/v1` |
| `harness evidence list --json` · `harness evidence show <id> --json` | `harness.evidence.list/v1` · `harness.evidence/v1` |
| `harness handoff --json` | `harness.handoff/v1`: the text as last written, not brought up to date first |
| `harness resource mcp --json` | `harness.resource.mcp/v1` |
| `harness summary export --json` · `harness summary merge --json` | `harness.team.summary/v1`, `kind` `engineer` or `merge` |

They run no check and write nothing, in the repository or in the engineer home. `harness dod check` is not
one of them: even with `--no-run` it journals, and it files the follow-up of an expired waiver. New fields may
appear under the same schema; a field that goes away or changes meaning gets a new version.

[The same question](authorization.md#answering) from several worktrees is one entry of `requests`, with the other ids
in `also`; `harness auth list --all --json` lists every request by itself.

The board covers this engineer's work in every project: `requests` waiting for the human, open `asks`, `open`
tasks by priority and the last twenty `closed`. Each task carries the last verdict of every item:

- `status` is `pass`, `fail`, `skip`, `waived`, `not-run` (no time was left for it) or `unchecked`. An expired waiver is `fail`.
- `tree` says what those verdicts are worth now: `same` tree as when they were reached, `changed` since,
  `unknown` (git did not answer), `unchecked` (no verdict yet), or `recorded` for a closed task. Show a pass as a
  pass only when `tree` is `same` or `recorded`. It compares repository content and nothing else, such as
  a message that arrived since.

A record that cannot be read is an error with no JSON, not a shorter board. Output may hold private project
text, commands and paths.

# Architecture

[简体中文](architecture.zh-CN.md)

harness is a command-line program and a set of plain files. The default CLI requires no database or daemon.
Opting into [conditional testbed reads](testbed-ownership.md) can start a short-lived local cache.
A human can start a network service with `harness peer serve` ([your own machines](concepts.md#your-own-machines), [team network](team-network.md)). An installed release looks for a newer one while it is used, in a process that ends when it has
(→ [updates](updates.md)). This page explains how the parts fit and why they are built this way.

See [global scheduling](global-scheduler.md) for the optional cross-project execution loop.

See [host resources](host-resources.md) for optional, machine-local admission and scratch ownership;
heavy commands are scheduled by pressure, priority and parent budget (P1-2).

## The shape

```text
            the human                         agent tools
   chat · terminal · notify channel     Claude Code · Codex · any CLI
                 │                               │
                 │ approve / deny                │ hooks (or `harness drive`)
                 ▼                               ▼
        ┌──────────────────────────────────────────────────┐
        │                  harness (CLI)                   │
        │  brief · tasks · DoD · auth · evidence · clock   │
        │  inbox · handoff · route · memory · leases       │
        └───────────────┬──────────────────────┬───────────┘
                        │                      │
          the engineer home            the repository
            ~/.harness/                  .harness/
   identity · policy · grants         project.toml
   memory · lessons · evidence        local/ (ignored)
   tasks · handoffs · journal
   inbox · leases
        (this machine)
```

Two kinds of state, deliberately apart:

- **The engineer home** is *who is working*: identity, authority, memory, evidence, tasks and their
  handoffs. It stays on the machine and is never committed. A different home is a different engineer.
- **The repository** holds *what is being worked on*: the project's contract (`.harness/project.toml`),
  committed with the code. Task records live only in the engineer home; `harness task export` /
  `harness task import` move one task as a portable bundle when work moves to another machine or
  engineer.

Everything else (session state, caches, backups) is under `.harness/local/` and ignored.

## One turn, end to end

```text
session starts ─► hook session-start ─► brief: who you are · the time · task · clock · open items · memory
human speaks   ─► hook prompt        ─► message logged (M-n) · time and task line · chat approvals recorded
agent acts     ─► hook pre-tool      ─► can it be undone?  yes: silent
                                                           no:  scenario → grant? → request → human
               ─► hook post-tool     ─► progress noted
agent stops    ─► hook stop          ─► Definition of Done · untriaged messages · claims · leftovers · no task
                                          all pass: the turn ends
                                          open:     refused, with the list ─► agent continues
                                          no progress, repeatedly: task → stalled, human notified
```

Where an agent tool has no hooks, `harness drive` runs the same loop from the outside: start the agent on the
task, check the Definition of Done when it exits, send it back with what is open.

## Modules

| Module | Responsibility |
|---|---|
| `cli`, `commands` | Argument parsing; one function per command; exit codes |
| `paths`, `config` | Where things live; the three TOML files and their defaults |
| `tasks` | Task records, states, priority, the Definition of Done and its evaluation |
| `order` | The board's order: harm, the human's own order, priority, and what moved |
| `audit` | What ran without a question, written down for the projects that ask |
| `catalogue` | The operations of the three files as one list, and the tripwires they declare |
| `secrets` | Credentials by name: reading them, how long a yes holds, taking them out of the output |
| `risk` | The least a change is checked by, from its risk |
| `clock` | Time modes, wait budgets, presence |
| `auth` | Policy, requests, streaks, standing grants, who is answering, self-protection |
| `shell`, `tripwires` | Reading a command line as the simple commands it runs; the detectors a pattern cannot express |
| `layerfs` | Which LayerFS project and Branch a Workspace is, and what it holds that git does not see |
| `contract` | The project contract an engineer accepted, and what counts as loosening it |
| `lineage` | Process ancestry: is this shell an agent tool's? |
| `evidence`, `seal`, `mirror` | Recorded runs, retention, whether a record is still what was recorded, and an optional redacted copy off the machine |
| `handoff` | The handoff document and its portability check |
| `inbox` | The human's messages and their triage |
| `boundaries` | Drafts owner areas and architecture checks; runs a rule on its samples first |
| `comments` | Scans comments that restate the code below (whole comment, whole statement, strings and Markdown skipped); another session or the human applies deletions and the text is recorded; kept and replaced outcomes; precision and recall on a labelled sample |
| `review` | The facts of somebody else's change on one page, from git and the record; runs nothing, signs nothing |
| `chain`, `chain_python` | Checks the call chain in a handoff: cells, times, retries; draws it, and drafts it from Python code |
| `judge` | The question at a fork of the work, by layer (`data/judgement/`), with the facts on record, and the calls taken, only ever added to |
| `bets` | Choices with what was expected of them, only ever added to, and what settled them |
| `estimate` | The first date each finished task was given against when it closed, for the engineer alone |
| `timeline`, `hypotheses` | Merges commits, runs, events and imported files on one clock; the ledger of possible causes, and the check on a stated root cause |
| `brief` | The session brief and the per-message line |
| `snapshot` | The versioned, read-only JSON a panel or an app reads |
| `hooks` | The event handlers behind `harness hook` |
| `route` | Tiers, work orders, `delegate`, `drive` |
| `memory` | Memory files, lessons and their promotion |
| `candidates` | What is written down by itself, kept apart until confirmed |
| `sessions` | The tools' past sessions: a reader for each way of writing one down, the project it belongs to, its record |
| `lanes` | Tasks worked on in the background, one worktree each: turn, process, standing, news |
| `execution` | Unified execution claim: one writer per task and checkout, shared by drive, lanes and the scheduler; grants, handovers and generation checks follow `liveness` |
| `front` | The variables of the session at hand that a client harness starts must not inherit |
| `leases`, `reclaim` | What tasks start, finding it, and giving it back |
| `integrations`, `bootstrap`, `doctor` | Wiring agent tools; setup and init; health checks |
| `bridge::{loopx,openviking}`, `notify` | Bridges (module boundary for Wave-5 extraction; see [landscape](integrations-landscape.md)) |
| `adapter_wire` | Borrowed hook adapters (agent-hooks / agentseam → `harness hook`) |
| `rsi` | RSI candidate validation + adopt (v0 targets; v1 source binding, PR draft, rollback demo; never writes main) |
| `rsi_seeds`, `rsi_compare`, `rsi_reverify` | Replay seeds from history (blind bundle, base-fails/fix-passes verification); two harness binaries run on one task in isolated homes with an itemized diff and A/A noise (待复验, never adopted); independent reverification on verifier-side frozen holdout folds with screens, repeated paired measurement and rotation |
| `report`, `retro`, `journal` | Report shapes and lint; the retrospective; the append-only log |
| `evolve`, `economics`, `rsi` | Inner keep loop; Score / ΔScore fitness; outer RSI candidate seam ([meta-harness](meta-harness.md)) |
| `util`, `data` | Time, text, git and file helpers; the files compiled into the binary — the policy, the contract, the skill, the playbooks, the templates |

## Decisions

Each decision below was a choice between real alternatives. The reasoning is recorded so it can be
challenged.

### Files, not a service

**Decision.** All state is files: TOML for what people edit, JSON and JSON Lines for what harness writes,
Markdown for what both read.

**Why.** An engineer's state must be inspectable, diffable, movable to another machine with `rsync`, and
still there when harness itself is broken. A daemon adds a thing that can be down; a database adds a thing
that can be corrupt and opaque. Concurrent writers are handled with file locks and atomic replace.

**Cost.** No push notifications from harness itself (the notify channel is a command you choose), and
cross-machine views are only as fresh as the last `git push`.

### One binary, no interpreter

**Decision.** harness is one Rust binary, built for macOS and Linux (arm64 and x86_64) and downloaded by
`install.sh`, which checks its checksum. It needs nothing on the machine it runs on. The crates it depends on
are few and ordinary (serde, regex, clap, toml, chrono, snow for the encrypted link between machines, and ed25519-dalek for signatures between team members); each is a choice, said in the pull request that adds
it.

**Why.** "One command to install, works for years" does not survive a dependency tree, and it does not survive
an interpreter that has to be there. It also keeps hook start-up fast: a hook runs on every tool call, and a
compiled binary starts in about 4 ms where the Python kernel took 77–132 ms.

The other cost of a hook is git: on a busy machine, starting it takes far longer than what it then does. So the hook
before a tool call, the brief and a verdict ask git each question once, and `rust/tests/git_starts.rs` holds how often
each starts it. Where a directory is in git (the top, the common directory, the checkout's own git directory) is read
from git's files [without starting it](#the-checkout-is-read-from-files-and-a-silent-git-is-an-error), so a run that
lasts sees a repository that is made, removed or replaced. `HEAD`, the index and the files change, so what git says of
them is kept only while the work writes to no repository — for a verdict, until its checks may run — and is dropped as
soon as harness runs another command.

On a Mac `/usr/bin/git` is Apple's forwarder: it looks up the developer tools in use and starts the git in there, a second
program start each time. harness starts that git itself, the one `xcrun --find git` names. A git that comes before
`/usr/bin` in `PATH` is still the one that runs.

**Cost.** A release is built for each platform (`.github/workflows/release.yml`), and a machine with another
one builds from source with the Rust toolchain.

**What stays.** The Python the binary replaced is kept under `legacy/`, verbatim, as what the binary is
compared with — a hook's time, a command's output. Nothing builds, tests or installs it, and where the two
disagree the binary is right (`rust/PORTING.md`).

### Two state roots

**Decision.** Authority and memory live with the engineer; tasks and handoffs live with the repository.

**Why.** If authority lived in the repository, any contributor — or any agent with write access — could grant
it. If tasks lived with the engineer, a second machine could not continue. The split is what makes "two
installations are two engineers" and "any machine can pick this up" both true.

### Reversibility is the only authorization question

**Decision.** Undoable actions are never asked about; irreversible ones are grouped into scenarios with a
scope, and a streak of approvals becomes a standing grant.

**Why.** Permission systems fail in one of two directions: people stop reading the prompts, or the agent
cannot work. Asking only about what cannot be undone makes each question worth reading; promoting a streak
removes the questions that have become ritual.

**What a streak promotes** is the hard part. Too wide — "any mail", "any publish" — and three careful
approvals become a blank cheque nobody wrote. Too narrow and nothing is ever promoted. So the default is the
narrowest thing that still repeats: the same command from the same directory, or, for messages, the same
recipient. Anything wider is the human's sentence, written as a grant or as `standing` on a rule.

**Cost.** Tripwires read what is written. They catch the mechanical cases and an agent acting in good faith;
a command assembled at run time or hidden in a script is not seen, and they are not a sandbox. See
[SECURITY.md](../SECURITY.md).

### The agent cannot approve

**Decision.** `approve`, `deny`, `grant`, `revoke` and editing the policy require a terminal or a registered
human channel — and are refused there too when the shell descends from an agent tool. The pre-tool hook
refuses agent commands that invoke them, hand them to something that would run them elsewhere, or write the
authority files.

**Why.** An approval system the approved party can operate is not one. A terminal alone proves nothing: an
agent can make one. What an agent cannot easily change is what it descends from, so each session's first hook
records the agent tool's process and the human's commands look for it among their ancestors.

**Cost.** It is the same operating-system user, so this is a gate and not a boundary; and an IDE whose
integrated terminal descends from the process that runs the hooks is taken for the agent.

### The contract is remembered by the engineer

**Decision.** What a repository's `project.toml` demands is accepted once per checkout and remembered in the
engineer home, in one file per place (`contracts/<place>.json`) with a record per checkout. Every write is
a locked merge, so two checkouts accepting at once both keep their record; a place-level record from older
builds seeds only its own checkout (its recorded root, or the main checkout). A later change that demands
less is a question for the human in that checkout; one that demands more applies there. A question is
named by its words, which say what gives way and what takes its place, not by the whole file, so an added check does
not ask it again; and checkouts that wait with the same question share one answer. Authorization
requests record the checkout they came from: the human's list stays project-wide, the stop gate's
`approvals` item and contract review look only at the calling checkout, and the three-approval count and
the standing grant stay per place (the repository and its worktrees), because the grant covers every
checkout.

**Why.** The file that defines "done" sits in the repository the agent edits. Without a memory outside the
repository, the cheapest way to pass a gate is to rewrite it. Sibling worktrees share a project id and a
place, so one place-wide accepted contract let a tightening accepted in worktree A become B's terms
silently, and a pending request raised in A held B's Definition of Done.

A checkout seen for the first time is measured against what its place has accepted. Terms no looser than one
of those records are taken at once; looser ones are the same question. Otherwise a new worktree would be the
cheapest way around the memory: weaken the file there, and its first sight is a clean one.

**Cost.** The first contract seen in each place is trusted. Review it before adopting a repository you
did not write. A copy of a repository at another path is another place. An answer settles the checkouts that wait
at that moment and no later one, so a checkout with accepted terms of its own that comes to the same change next
week asks again: an answer that stood for later questions would outlive the human's change of mind, a freeze window
and a red line set since. An old place-level record is seeded into one checkout only.

### A LayerFS Workspace is named by its Branch

**Decision.** In a mounted LayerFS Workspace the place is the LayerFS project and the checkout is the Branch,
not the git directory. The kernel's mount table says that a directory is a LayerFS mount, and
`layerfs workspace list` on this computer says which Branch it holds. A task records its Branch, and works
wherever that Branch is mounted now. A mount those records do not name inherits nothing, and its contract is
the human's to accept.

**Why.** Every Workspace carries a whole `.git`, so two Branches of one project looked like two repositories:
grants stopped at the mount, and each one's first contract was trusted. One path holds different Branches in
turn, so the next Branch there took up the last one's task. No file in the tree is asked, because the agent
writes the tree.

**Cost.** One `layerfs` command per process, inside a LayerFS mount only. It is looked up on `PATH`, as `git`
is. A Branch is known by its name: one that is removed and made again under the same name is the same
checkout. A `layerfs project export` folder is an ordinary directory, with a place of its own.

### A Sandbox is verified from outside

**Decision.** harness runs on the host and reaches a LayerFS Workspace by its handle, through public `layerfs`
commands, whether it is mounted on this computer or in a Sandbox. `harness verify --workspace` keys a pass by the
LayerFS root, the command, the contract in force and the environment.

**Why.** Records and approvals mounted into a Sandbox would be the agent's to write. The root covers files git
ignores, so a pass cannot outlive a dependency it read. One path for both kinds leaves nothing to install.

**Cost.** Evidence is about a Commit, so work is committed before it is verified, and an agent in a Sandbox has
no hooks. In a mounted Workspace, every new Commit runs the gate once more, because which ignored files it
changed is not known.

### A LayerFS publish is refused, not asked about

**Decision.** `layerfs branch publish` without a passing verification, on a weakened contract or behind main is
refused by the hook, whatever was approved. harness checks and LayerFS publishes: the command has to name the
Commit and the main it was verified against, and LayerFS holds main to that name.

**Why.** An approval says that publishing is wanted. It cannot make an unverified Commit verified. Naming both
ends closes the gap between the check and the publish without a lock.

**Cost.** Seven or so `layerfs` commands before a publish, about a tenth of a second on a local Store. Only agents
with harness's hooks are held to it; holding everyone needs a check inside LayerFS.

### The task in hand belongs to a checkout

**Decision.** Focus is stored per checkout — `tasks/focus-<checkout>`, keyed by a digest of the checkout's
git directory (the main checkout `.git` and each linked worktree `.git/worktrees/<name>` differ) — and
hooks, the brief and the commands resolve the task in hand from the checkout they run in. Tasks, evidence,
memory and the engineer home are shared by every checkout; only the focus is per checkout. The old single
`tasks/focus` is still read when a checkout has no record of its own, but only for the task's own checkout.

**Why.** Several sessions working in parallel worktrees of one repository were in each other's way: a task
focused in worktree A made worktree B's stop gate hold the agent to A's task, B's stop refused to offer its
own queued work because A's task was "in hand", and `harness verify` in B recorded evidence against A's
task. Sharing one engineer home is what makes identity, memory and the board one place; the task in hand is
the one thing that must not be shared.

**Cost.** Closing, pausing or transferring a task clears every checkout's focus that named it; `task
focus` in one checkout pauses only what was in hand in that checkout.

The [task plan](planning.md) keeps reviewed Markdown separate from generated acceptance progress. A change to the body or requirements invalidates the review.

### A task goes to another checkout when somebody says so

**Decision.** `harness task move --here` (`moves.rs`) gives a started task to the checkout it runs in. It takes no
commit: the work starts at the merge base with the default branch; for a branch that was merged, at the merge base
with the side it was merged into. The old measure stays whole in `moves`. What no longer counts is named and takes
`--why` (`moves/behind.rs`). A repository the task had changed is not reported as untouched after the move
(`Baseline::begun`).

**Why.** A task's directory and start were fixed when it was made. One made in the main checkout and worked on in a
worktree answered for everything others merged meanwhile: more than two thousand files in one case, and five items
that nobody could turn green. Three smaller changes were weighed:

- *A reminder at `task new`.* It does not help a task that has begun, and most tasks are made in the right place.
- *Move at the first commit in a worktree.* It changes what is checked without anybody asking, and the task of a
  session that commits in several worktrees would go back and forth.
- *Move on `task focus`, as a fork does.* A fork starts at `HEAD`. Work committed before the focus would count for
  nobody.

So it is a command, and the places where the symptom shows point to it.

**One exception: its checkout is gone.** Then the task can be checked elsewhere or nowhere, and `task focus` takes it
along (`moves::follow`). The objections above do not hold there. It moves only when its folder is gone, so it does not
go back and forth. `base` and the commit of every baseline stay, so work committed before the focus still counts. And
because nothing is measured anew, there is nothing to ask a `--why` for.

One thing has to be made sure of instead: that the work is there. A checkout without it shows no change, and the task
could close on that. So `lacking` (`moves/behind.rs`) looks for the end of the task's branch. Where that is gone, or
there was none, it looks for the commits harness ran something of the task on. When `HEAD` has neither them nor their
content, the task stays where it was. When nothing says any more what was committed, the task moves and its log says
that.

**Cost.** Git does not say whose a commit is. That is read from the log of `HEAD` that every checkout keeps: a commit
counts as somebody else's only where the log says, in git's own words, that it came in. Everything else is named: also
what a tool writes there in its own words, and all of it where the log was cut short. So a reason is asked for too
often rather than too seldom, and a person reads it when the task closes. Whoever writes into git's own files can still
mislead it. A task that moves to the default branch itself, or is taken along there, starts where it began, so what
others merged since counts there again.

### The checkout is read from files, and a silent git is an error

**Decision.** `gitdir.rs` finds the repository, the checkout and its top from git's own files: `.git`, or the
`gitdir:` line in it, and `commondir`. It asks a `git` process only where somebody's settings decide:
`GIT_DIR` and its kin, `core.worktree`, `core.bare`, `safe.directory`, a bare repository. When neither can
tell, `paths::settled` is an error. Every command asks it before it does anything, and so do the hooks and the
MCP server. The project's id, where it comes from `origin`, is held to the same.

**Why.** The digest that names a checkout was made from what `git rev-parse` said, and a `git` that ran out of
time counted as "outside any repository". On an overloaded machine `harness lease add` then booked a lease
without its task, and `harness done` closed a task under a loosened contract, because under the wrong name
nobody had accepted another. Both exited with 0. Reading the files also takes the last start of `git` out of the
hooks around an ordinary action.

**Cost.** The rules of git's own search are repeated here, some 300 lines that a test holds to what `git` says
over twenty-two layouts. Where the checkout cannot be told, a command does nothing at all, not even what needs
no checkout.

### DoD state belongs to a checkout and is merged under a lock

**Decision.** The verdict cache (`dod-cache.json`), the last verdicts (`dod-last.json`) and the detected
gate (`gates.json`) live per checkout under `projects/<project id>/checkouts/<checkout>/` in the engineer
home, keyed by the same git-directory digest as the focus. Every write is a locked read-modify-write
(`util::update_json`, an advisory `flock`): the cache merges this pass's receipts into what is on disk and
keeps the newest 200, the detected gate is inserted under the lock, and the last verdicts are replaced under
it. Reads stay lock-free because files are replaced atomically. The old project-wide files directly under
`projects/<project id>/` are a one-time seed for the checkout of the task the old `dod-last.json` names (or
the main checkout when that cannot be attributed); a different checkout never trusts them, and they are
never deleted.

**Why.** Sibling worktrees of one repository share a project id and a place, so one project-wide cache let a
pass from worktree A count in worktree B when the tree content matched, two sessions finishing at once each
replaced the whole file and lost the other's receipts, and a gate detected from one worktree's files was
served to another.

**Cost.** State from an old home is seeded into one checkout only; the other checkouts start empty and run
their gate once. The old files stay on disk, ignored once their checkout writes its own state.

### Heavy gates take a place slot

**Decision.** A place — the repository and its worktrees — admits a limited number of heavy gates at once.
The default is two, so `harness verify` stays parallel across checkouts. The project's verification gate
takes a slot when it actually runs; a cached pass does not. `make verify` in this repository enters the same
queue through `harness queue run`, and a nested call that already holds the slot runs the tests directly.
`harness queue status` shows the limit, each holder (pid, process group, checkout) and each waiter. A waiter
prints that it is waiting. The place queue is per place, not machine-wide. `HARNESS_PLACE_SLOTS` sets the count.
A gate that actually runs also takes a machine-wide heavy slot from the same engineer home,
before the place slot, so two repositories cannot pile heavy gates onto one machine.

A gate stops with the run that started it. When `harness prove` or `harness verify` is out of time, or when one of
them or `harness queue run` is told to stop by Ctrl-C, `kill` or a closed terminal, the command and everything it
started are stopped first, and then the slot is free. What has not ended a few seconds later is killed.

**Why.** After checkout isolation, concurrent verify was correct, and an external lock was the remaining
scheduler. That lock waited even when the machine could run two gates. A place slot is capacity admission:
it keeps a third heavy gate from piling on, and it does not serialize verify for correctness.

The command that `harness queue run` starts leads a process group of its own. After its `queue run` was killed, that
is how the queue still sees the gate. But a signal to the outer command does not reach that group: a gate that had
timed out ran on unseen until it was done, in its slot or beside the gate that got the slot next. So each run
passes the signal on, to the groups it started itself and to no other.

**Cost.** A gate past the limit waits. A holder records its pid and the gate's process group, and when each
started. If the holder dies and the group is gone, the next status or admission reclaims the slot. A waiter that
stops heartbeating past the TTL is dropped. `kill -9` cannot be passed on: the gate runs on, and keeps its slot
until it ends. A process that has left the gate's group, as a daemon does, is not stopped. A run that was told to
stop is not recorded as evidence.

The start is there because the system gives a number to another process once the first is gone. When a holder was
known by its pid alone, a gate that had died still held one of two slots two days later: a desktop program had been
given its pid. An entry without a start, from an older harness, is held against the time at which the slot was taken:
a process that started later is not its holder. The group of its gate may have started at any time after that, so a
later group with the same number looks no different, and such a group counts for one day. The start is read from the
process table, never by starting `ps`, because a waiter looks five times a second. Where the table does not say it,
the number decides.

A waiter looks at the queue five times a second without the lock, and takes the lock only to join, to take a slot
and for a heartbeat every 20 seconds. When every look was a write under the lock, three waiters kept it taken 85%
of the time and twelve 94%, and a gate that could not get it for 15 seconds failed without running a test. A busy
lock now means waiting longer. After 90 seconds of it the gate stops and names the lock.

### Shared records are merged under a lock

**Decision.** Tasks, evidence, memory and the engineer identity stay one copy in the engineer home. Focus and
Definition-of-Done state stay per checkout. Saving `task.json` locks the record and merges this writer's
fields onto what is on disk. Same-checkout focus writes, handoff refreshes and checkpoints take the same
advisory lock. Journal appends stay unlocked: a concurrent append test kept every line intact.

**Why.** Two sessions of one engineer used to replace a shared file and lose the other writer's fields.
The lock makes the shared copy keep both edits. Per-checkout files stay separate so one worktree does not
overwrite another's focus or verdicts.

**Cost.** A writer waits up to the lock timeout when another process holds the same file. Readers stay
lock-free because files are replaced atomically.

### The exchange's checkout and its state file have a lock each

**Decision.** Git works in `exchange/`, the checkout of the repository shared with other machines, under a lock of
its own, one process at a time. `exchange.json` says what is passed on and what was taken in. Its lock is held only
to read the file, change it and write it back, never while git runs. Whoever needs both takes the checkout's first.
A second `harness exchange sync` says that it waits. After ten minutes it stops and names the lock.

**Why.** One lock used to cover both through a whole sync: a dozen calls of git, some of which wait for the network.
With four syncs at once and half a second added to every call, it was taken more than 99% of the time. Two or three
of the four gave up after 15 seconds, and so did a `harness memory share` beside them. Now the state file's lock is
taken 1.5% of the time, all four finish, and the share takes less than a second.

**Cost.** The state can change while git runs, so a sync reads it again before it writes down what it took in and
before every push. What is taken back after that last look still goes out, and the next sync removes it.

### A job in line for a host slot looks without a lock

**Decision.** A job that waits in `harness resource run` looks at the queue every 20 milliseconds without the queue's
lock. It takes the lock only to join, to change its record or to take a slot, and under it decides again. One process
at a time samples the host's pressure, and the jobs in line go by the last sample meanwhile. A busy lock means waiting
longer. After 90 seconds of it the job stops and names the lock.

**Why.** Every look used to take both locks, and a job that went without one of them for 15 seconds failed. On a busy
Mac a sample can take a second or two. With twelve jobs in line and a second added to every sample, the pressure's lock
was taken 99% of the time, and ten of the twelve failed without having run their commands. Now all twelve run. The
queue's lock, which was taken 11% to 19% of the time without the added second, is free as long as nothing changes.

**Cost.** Every decision is made twice, since what a look said can be out of date a moment later. A job in line may go
by a pressure sample that is seconds old.

### A task is put down on the human's word

**Decision.** Pausing, cancelling or switching away from the task in hand needs the human's terminal or the
message in which they said so; the human is shown what was read as their word.

**Why.** The stop gate holds an agent to a task. Any way of putting the task down that needed nobody's word
would be a way around the gate — the polite one.

### Enforce at the stop, not at every step

**Decision.** The Definition of Done is enforced when the agent tries to end its turn, not after each edit.

**Why.** Checking after every edit is the over-verification the method warns against, and it interrupts
thinking. The stop is the one moment where "is this actually done?" is the right question — and the moment
agents most often get it wrong.

**Cost.** A stop hook can be re-entered forever by an agent that makes no progress; hence the stall rule,
which ends in a notification instead of a loop.

When an agent hands the work back, the stop hook asks what is still unresolved, whose action is needed
and what the agent has tried. It checks English and Chinese phrases in the final reply even if there is
no success claim, no task, or a blocked task. The turn remembers the kind of gap, without copying the
reply. Quoted examples and code blocks are skipped. A fresh prompt resets the check.

For an approval wait, cite the pending request ID. The hook checks the checkout and task (or the session
for a taskless request). For a capability gap, link the sent ask, name the actual run ID in `--tried`
and explain `--why-human`. A failed probe can show a barrier. Only a passing check can support a result.
Existing acceptance and approval rules still apply. Phrase matching cannot establish whether a command
is appropriate. The hook never approves, spends a grant or runs that command.

A final reply that lists what is still to do ("TODO", "Remaining", "待办", "遗留") is sent back to do
that work, whether or not it claims success and whether or not a task is in hand (#494). An item may stay
only when its own line cites a record of this checkout: a task blocked on a sent ask with `--why-human`,
a pending or denied request of this task or session, a task the human holds, or one waiting on such a
task. One record covers one item. A queued task that could start now covers none. The turn remembers
only when the list was challenged and how long it was; a later reply without the list has to cite a
passing run made since or follow a task closed since. A human's stop, a question with no task, a paused
task, a detached session and a host's plan mode are left alone. The stall limit still ends the loop.
A held pause (`harness task pause`, or an inbox message triaged `--kind stop`) clears the checkout's focus
and the task's session claim, so the task records the session it was taken from in `paused_session`: the
session that ran the pause, or — when a person pauses at a terminal with no session of its own — the
session that held the task. The Stop gate reads it only where a paused task answers the todo or
handoff challenge, so that session is let go; another session's Stop is held as before, and the task is
never offered as in hand or as a queue candidate.

### Fail open

**Decision.** A hook that crashes, receives malformed input or meets an unknown event exits 0 and logs —
except the two gates. A crash while weighing an action falls back to the built-in tripwires and refuses what
trips one; a crash in the stop gate refuses the stop, up to the stall limit, then hands the task to the human.

**Why.** harness runs inside someone else's tool. Breaking the agent because harness has a bug would cost
more than the bug. The error is journaled and `harness doctor` shows it. But a broken state file must not be
a switch that turns the gates off — least of all one the agent can reach by damaging a file.

**Cost.** While harness is broken, an action that trips a built-in tripwire cannot be approved at all; the
human repairs first.

### A hook answers in time

**Decision.** Every hook keeps its own clock. The budget is the timeout the tool gives it — the number
harness itself wrote into the tool's hooks file — less what is kept to write the answer. Everything harness
waits for (a program, a lock) is cut off at that budget, and a hook that is still at work when the answer
is due is answered for by a second thread: a gate refuses, an event that gates nothing passes and says what
it did not record, and either way the timeout is on the journal, where `harness doctor` shows it.

**Why.** A tool takes a hook that is late for one that did not answer: Claude Code says that the hook
"didn't answer in time, so it didn't check this action", and runs the action. For a gate that is the wrong
direction: the check that did not happen reads as a check that passed. The budget alone is not the fix,
because the waits inside it add up to more than it — a lock waits fifteen seconds, one answer of git three,
and a hook asks for several — so on a busy machine a gate could be cut off by a wait that was never near
its own limit.

**Cost.** A gate that cannot finish refuses the action, and the agent has to try again: a machine that
stays busy makes an agent's turns cost more than they should. The refusal says what was not weighed, so a
person can see why, and the record says how long the hook had and how much of it it used.

### Verification results are cached against the tree

**Decision.** A passed check is reused while the content of the working tree (outside harness's own files)
is unchanged. Failures are never cached.

**What the key includes (#105).** By default the tree identity is every repository's content id
(tracked and untracked files), plus what a LayerFS Workspace sees that git does not; a project that declares
nothing keeps exactly that key. A project may add inputs in `.harness/project.toml` (`[[gates.input]]`:
a toolchain or other command's exit code and stdout, a dependency file's content, an environment variable's
value — hashed only, secret-looking names ignored), and every git submodule's HEAD and working-tree dirt is
always included (an uninitialised submodule has no working tree: its path, pinned commit and an
`uninitialised` token stand in, without running git in its directory; git commands harness runs pass
`-c submodule.recurse=false`). A changed input forces a miss; an input that cannot be answered (a failing command) turns
caching off for that pass rather than risk a false hit. Two processes that compute the same key at the same
time share one execution: one produces, the other joins in flight and reuses its evidence; a failed or dead
producer is taken over by the waiter. A check marked `live = true` (or a gate part that is) is never cached,
never joined and always runs. Per key, the last 50 completed durations give a nearest-rank p95 (fewer than 20
samples is unknown, never zero), and each cache hit or joined reuse counts as an avoided execution
(`harness resource costs`).

**Why.** It makes `harness dod check` cheap enough to run often, which removes the incentive to skip it —
and removes the opposite failure, running a thirty-minute gate after every small edit.

### Evidence is sealed in a chain

**Decision.** Recording a run adds a line to `evidence/<project>/seals.jsonl`: the SHA-256 of `meta.json`,
`output.log` and every artifact, and a seal over those digests and the seal of the line before. Whatever is
about to conclude something from a run compares it first. Retention drops the digests of a removed record and
keeps its line, because the lines after it build on it.

**What it catches.** A changed, removed or added file; a line rewritten to match a changed file; a line removed
while the record is still there. When the chain itself is broken, every record before the break stops counting,
because nothing tells which of them was rewritten. Running the checks again is the way out.

**What it cannot catch.** Harness runs as the user, and so does the agent. Whoever can write the store can
rebuild the chain from a line to its end, and for the newest record that is one line. Somebody who removes a
record's line and the mark in its `meta.json` turns it into one that was never digested. A key would not help: it would lie beside
the store. What helps is a copy out of reach: a seal covers every line before it, so one seal quoted in a pull
request shows any later rewrite of what it covers. `[mirror] target` makes such a copy: each record is redacted
first, sent to a local directory or the human's command, and bound by its own `MIRROR.json` (the original seal
is carried as the anchor). The mirror is off unless set, a failed send is queued rather than raised, and
`harness evidence mirror --verify` checks a restored local copy. A lost disk with no mirror is a lost record.
Session transcripts are not sealed: they are links to files the agent tool still writes.

### Replay baselines are guarded by path and content

**Decision.** A replay whose committed fixtures, expectations and recorded results are its baseline
compares every baseline path and its content before and after it runs. `experiments/rec-05/` is one:
`results/baseline.json` lists `policy.json` and every file under `fixtures/`, `scenarios/` and
`results/` with its SHA-256. A normal replay writes nothing and fails, naming the path, when any of
them is changed, added, deleted or renamed — including a write made while the replay runs. Only an
explicit single-sample update (`python3 -B replay.py --update SAMPLE`) rewrites that sample's
recorded result and the digests it moved, never the whole baseline at once: an unknown sample, a
changed file outside it, a selected sample whose expectation fails, a stale result of another sample,
or the old `--write` are refused and nothing is written. The golden corpus holds the same rule in
`rust/tests/support/baseline.rs`, where `HARNESS_GOLDEN_ACCEPT=<case id>` selects the cases that may
be recorded and nothing else; `harness rsi reverify` replays the base commit's own export.

**Why.** A baseline a replay can silently rewrite measures whatever the code last did; one the run
itself can change while it executes is not a before at all.

### Past sessions are linked, not converted

**Decision.** `harness session import` writes a small record for each session and hard-links the tool's own file
beside the evidence. It reads the start and the end of a file, never writes to a tool's files, and has no format
of its own. A tool's database is asked through the machine's `sqlite3`, and only for the list.

**Why.** A machine holds gigabytes of sessions, in formats that belong to others and change. A copy doubles them; a
converted copy also loses whatever the converter did not know. A link takes no space while the tool has the file,
and is the file once the tool has deleted its own.

**Cost.** No link crosses disks: such a session is listed without its transcript. Every way of writing needs a
reader, held to made-up files by the tests and to real ones by hand
([which](sessions.md#what-was-verified-for-each-tool)). One crate came with it, `ruzstd`: Codex and dsh compress
their files, and a decoder is not something to write here.

### A model proposes what to remember, a person decides

**Decision.** `harness session distill` writes what a model proposes to `distilled.jsonl`, and `harness session keep`
makes lessons and memories of what the person wants. Each proposal quotes the session it comes from, and harness
looks the quote up in the text it sent.

**Why.** Lessons and memories are read at the start of the sessions after, so a wrong one costs again each time, and
old sessions hold web pages and other people's words. Looking up a quote takes no judgement.

**Cost.** One more file of state, and a step for the person (`--keep` skips it). The quote shows that the words were
said, not that the conclusion is right.

### One portable hook dialect

**Decision.** Context on stdout, refusal as exit 2 with stderr, and nothing tool-specific except Claude
Code's native "ask".

**Why.** Every agent tool with hooks supports this much. One implementation, one test suite, and a new tool
needs a table of event names rather than new logic.

### Small always-loaded text

**Decision.** The contract every session carries is a dozen rules under a tested character budget; method
lives in playbooks loaded on demand.

**Why.** Instructions that are always present compete with the task for attention, and the longer they are
the less each line is followed. That trade-off is the maintenance-tax half of [harness economics](economics.md);
session tax, human attention cost and coordination cost sit on the same page.

### Honest integration levels

**Decision.** Every integration is labelled with what was verified, and `doctor` prints the label.

**Why.** "Supports twelve tools" is worth nothing when nine of them are an instruction file. Saying so lets
people pair the contract-level tools with `harness drive` and know where enforcement really exists.

The org object those parts form — leaders, seats, institution, sites — is [Org](org.md).

## What harness deliberately is not

- **Not an agent or a model router.** It starts agents through their own CLIs and routes by tier name.
- **Not a sandbox.** Use the agent tool's sandbox and least-privilege credentials for isolation.
- **Not a tracker.** Tasks are local to a repository; link them to your issue tracker in the task goal.
- **Not a CI system.** It records what was run on this machine; your CI still decides what merges.

## Disk budget across worktrees

Development and test builds keep compiled dependencies and skip the per-crate incremental
cache. Editing a crate costs a full rebuild of that crate. On a long-lived checkout with
space to spare, set `CARGO_INCREMENTAL=1` for that build. Changing the default leaves old
caches on disk. With builds stopped, only the `debug/incremental` subtree of a known Cargo
target directory needs removing to reclaim that cache.

For evidence, attach the smallest independently verifiable output. For tracked inputs record
the reachable Git commit and a binary-capable diff, including staged changes. Include required
untracked inputs separately. Keep a complete snapshot when the base cannot be retained.
Never hard-link a mutable source into evidence. A storage optimization must preserve independent
reads after the source changes or an older record expires.

### Proposed host policy for Rust, Go and TypeScript

Budget by filesystem across all workers. Count allocated bytes once per device and inode,
report shared clone sizes as estimates, and verify reclaimed space with free-space readings.
Before admitting a build, reserve its recent peak growth plus a free-space floor. If the
estimate is unknown, run one measured build. Under pressure, stop speculative builds, evict
cold reproducible caches to a higher free-space watermark, then recheck before admitting work.

| Stack | Reuse | Reclaim first when idle |
| --- | --- | --- |
| Rust | Registry and compatible compiler outputs | Per-worktree incremental sessions |
| Go | The build and module caches reported by Go | Cold build entries through Go tooling |
| TypeScript | Package store and immutable task results | Tool caches and regenerable build metadata |

Keep mutable outputs isolated. Key reusable results by toolchain, platform, flags, dependency
lock, inputs and relevant environment. Exclude active leases, installed dependencies, offline
sources, release outputs and evidence from eviction. Unknown paths are report-only. Require
a dry run with reasons and estimated bytes before enabling a new cleanup adapter.

### Sharing individual checks across checkouts

A checkout keeps its own verdicts. A sibling may borrow individual file checks
from the same repository. The automatic planner recognizes conjunctions of
regular-file tests (`test -s` and `test -f`). Unknown syntax keeps the original
gate. Explicit partitions take precedence. A part that runs the original gate
makes other commands in that pass redundant. A live check and a check requiring
declared local artifacts never borrow a pass.

An executor can opt declared, reproducible parts into sharing by setting
`HARNESS_VERIFY_RUNTIME` to an identity for the toolchain, dependencies and
environment. Leave it unset when hidden files, the checkout path, services or
local outputs can affect a result. Declare inputs and mark live checks before
enabling this. The executor supplies this identity. Harness cannot infer every
input to a shell script.

For two machines, `HARNESS_VERIFY_STORE` points to an existing absolute,
project-private shared directory with atomic rename, matching user IDs and
inter-host file locks. Each host needs the same origin, project and team.
The receiver checks the signer against its latest local signed team roster
and checks project, input, runtime and age on every borrowed pass. A receipt
expires after 24 hours. The store carries digests, not logs. Losing access
means re-executing checks for which no valid local proof exists.

The first successful ordinary verification can launch a daily audit. Its
worker checks the tree before and after running, records missing coverage as
incomplete, and advances the project cache generation on failure. A later
verification can retry an incomplete audit. A wrapper with its own selector
needs an exhaustive list of additional checks supplied by the executor in
`HARNESS_VERIFY_AUDIT_COMMANDS`, a JSON object mapping project IDs to arrays
of argument vectors. Include only checks approved for unattended execution.
The shared directory never supplies executable commands. The worker uses
the current checkout, so a concurrent edit can invalidate the attempt.

A failed audit also holds the affected tree. A short gate alone cannot clear
it. After fixing the underlying condition, use `harness verify --whole` with
the original inventory. The hold clears only after that inventory passes.

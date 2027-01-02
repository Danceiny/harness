# H3 · Environments are reclaimed

[简体中文](H3-reclaimed-environments.zh-CN.md)

| | |
|---|---|
| Status | **partial** |
| Release | 0.3 |
| Tracked by | [#182](https://github.com/Danceiny/harness/issues/182), [#104](https://github.com/Danceiny/harness/issues/104) |
| Read against | `bf74eeb6`, 2026-12-28 |

**In Claude Code, what a session provably started is registered by hooks and given back when it ends or crashes.** In
other agent tools no process can be tied to its session, so an agent leases it by hand. It holds with a real docker
daemon, a real browser and real node processes, under a stand-in for the agent; no live agent tool session has
been run ([h3-live](../../experiments/h3-live/README.md)).

## Requirement and scope

After a task, the machine is as it was: no server, container, scratch directory or worktree is left. Nothing that belongs
to someone else is touched, and no uncommitted work is lost.

Out of scope: queueing heavy work ([#103](https://github.com/Danceiny/harness/issues/103)) and build caches
([host resources](../host-resources.md)).

## Design

### How it works today

- `harness lease add` records a process, path, container, worktree or anything with a cleanup command: what it holds, for
  which task and checkout, until when (8 hours by default). A process is stored with its start time, so a reused pid
  never matches.
- The Definition of Done has a `leases` item. A task cannot close while something it leased is still there, whichever
  directory it was leased from. What a hook registered does not hold it.
- `harness gc` gives back what expired, what belongs to a closed task and what is already gone. A path is
  deleted only inside the workspace, the harness home or a temporary directory. A worktree goes through
  `git worktree remove` in the repository that worktree belongs to, which keeps one with uncommitted changes.
  A lock that names a reason keeps it; a leftover lock with no reason, or `initializing` on a formed tree, is
  unlocked first. A clean tree that holds submodules is removed with one `--force` after harness has shown
  the submodules themselves hold no work. Content `.gitignore` names does not hold a
  worktree back and goes with it; the release says how many such paths went. Keeping on ignored content would
  free nothing on a checkout that has built, and its shape does not tell a build directory from a `.env`.
  A worktree holding an initialised submodule is refused by `git worktree remove` even when clean; after the
  same proof that nothing would be lost (the superproject and each initialised submodule read on their own),
  the removal is repeated with `--force`; a dirty submodule holds the worktree and is named. A git lock with a
  recorded reason holds it too, the reason and the `git worktree unlock` way out named; a bare lock with no
  reason on a clean leased worktree is released first and the release says so (#763).
- `harness gc` also **names, without touching, the worktrees of the checkout it stands in that no lease covers**
  — what each holds, and, when its directory is gone, that `git worktree prune` clears the record. Leases,
  expired evidence and stale session records are the three books `gc` reclaims from; a worktree an engineer or
  an agent tool made by hand is in none of them, and `gc` said "Nothing to reclaim" beside fifteen of them. git
  keeps a book of its own, and `gc` reads it. It only reads: a worktree `gc` did not register carries no proof
  that it is not another session's checkout, so "register only on proof" keeps harness's hands off it as surely
  as it puts a registered one in reach. The checkout is the project's root, or, with no adopted project, the
  repository the current directory is in. The background `harness gc --auto` a hook starts does not survey, so
  a hook stays quiet.
- `harness gc` also deletes files of harness itself: the temporary ones a killed harness left before it could rename
  them ([how](../concepts.md#leases-and-reclamation)).
- The answer of `harness gc` says what was given back in disk, memory and cores; `--dry-run` says what would be. A
  registered process and everything below it is measured just before it is stopped, and counts when it is gone
  afterwards. `harness gc --auto` adds nothing up: nobody sees its answer when a hook runs it.
- Hooks register and reclaim without anybody asking, as the table shows. The work runs in the background as
  `harness gc --auto`; `[resources] auto_reclaim = false` turns it off.

| When | What happens | Proof required |
|---|---|---|
| After a command | Background processes, containers and worktrees are registered for the task in hand | The process carries this session's id, `docker run -d` printed the container id, compose lists the container in the command's directory and it was made while the command ran, or the worktree was |
| The session ends | What the hooks registered is given back in the background | The lease names this session |
| A crash | The next hook of any session does it | The agent's process is gone |
| Expiry or a closed task | Leases made by hand are given back as well, except paths and those with a cleanup command | The lease itself |
| Disk, load or memory above a limit | One warning, naming the task whose registered things hold most | The measured value |

What cannot be proven is named as unknown and left alone. Process 1 and the ancestors of the running command are never
signalled, whoever runs it.

### Target

The same in every agent tool that can pass the session id on, seen in live sessions and with a real container engine.

### Decisions and alternatives

| Decision | Alternative | Why |
|---|---|---|
| Register only on proof | Guess from names or ports | One wrong kill of another session's database costs more than ten forgotten servers |
| Reclaim in the background | Inside the hook | Stopping can take seconds. A hook may not |
| Kept things say why | Force removal | Uncommitted work cannot be brought back |
| Automatic leases do not hold a task open | The same gate as for leases by hand | A worktree would have to go before the work in it could be finished |
| Memory is what exists only because the processes run: the proportional set size (PSS) without files on Linux, the physical footprint less what a family shares on macOS | Resident size (RSS), added up | RSS counts a shared page in every process, includes files the system can read again, and loses what was swapped out |
| Cores are measured between two looks half a second apart | The percentage `ps` prints | That one is an average: over the whole life of the process on Linux, over up to a minute on macOS |
| What could not be measured is left out, and `at least` says that there was more | An estimate | Nobody could check it |

### Failure modes

- **A tool detaches itself** (a build server, a terminal multiplexer). It may serve others. Unknown, not touched.
- **An agent tool does not pass the session id on.** Nothing is found there, and leases stay manual.
- **A server is wanted beyond the session.** The agent leases it by hand with a longer time.
- **Reclaiming fails.** The lease stays with the reason and is tried again later.
- **`ps` does not answer** (in a sandbox on macOS, on a very busy machine). What may still run stays registered, and
  harness says that it cannot tell.

## Implementation

### What exists

| Part | File | Symbols |
|---|---|---|
| Finding what a session left, giving it back in the background, the warning | [reclaim.rs](../../rust/src/reclaim.rs) | `note_processes`, `note_command`, `kick`, `take_notice` |
| The record, what is due, giving back | [leases.rs](../../rust/src/leases.rs) | `add_in`, `due`, `release`, `held_for` |
| Safety of deletion and signals | [leases.rs](../../rust/src/leases.rs) | `may_delete`, `stop_process`, `never_signalled`, `release_worktree` |
| Process ancestry | [lineage.rs](../../rust/src/lineage.rs) | `ancestors`, `proc_stat`, `alive` |
| The item that holds a task | [tasks.rs](../../rust/src/tasks.rs) | `held_for`, `forget_gone` |
| The command | [gates.rs](../../rust/src/commands/gates.rs) | `cmd_gc`, `would_release` |
| Session records whose transcript is gone | [sessions/mod.rs](../../rust/src/sessions/mod.rs) | `stale` |
| What processes use, and what was given back | [footprint.rs](../../rust/src/footprint.rs) | `Meter`, `Reading`, `Tally`, `once` |
| Naming what no lease covers | [gates.rs](../../rust/src/commands/gates.rs) | `unleased_worktrees`, `standing_checkout`, `say_unleased` |
| After a command, at a stop and at the end of a session | [hooks.rs](../../rust/src/hooks.rs) | `note_started`, `note_left`, `session_end` |
| The page's own list of worktree sites | [docs.rs](../../rust/tests/docs.rs) | `worktree_sites`, `the_h3_page_names_every_place_the_product_makes_a_worktree` |

### Where the product makes a worktree, and when it leases it

Counted from `rust/src`, outside test modules. Every scratch worktree harness itself makes is leased;
two of them take the lease after the worktree exists, so a crash in between leaves a tree in no book.

| Site | What it makes | The lease |
|---|---|---|
| [team/update.rs](../../rust/src/team/update.rs) | a detached worktree for checking a teammate's repair | taken **before** the add, released after the private tree is gone |
| [correct.rs](../../rust/src/correct.rs) | a scratch tree for a correction | taken **before** the add, released if the add fails |
| [rsi.rs](../../rust/src/rsi.rs) (`rsi rollback`) | a detached scratch tree | taken **before** the add |
| [rsi_seeds.rs](../../rust/src/rsi_seeds.rs) (`export_tree`) | a detached scratch tree | taken **before** the add, released if the add fails |
| [evolve/mod.rs](../../rust/src/evolve/mod.rs) (`replay_one`) | a scratch tree under the scratch directory | taken **after** the add |
| [lanes.rs](../../rust/src/lanes.rs) (`lane start`) | the lane's own worktree | taken **after** the add, and only if no lease names it yet |
| [rsi.rs](../../rust/src/rsi.rs) (`make_sample`) | `candidate/` inside the sample repository it builds | **none**: the directory is one the user named on the command line, and its worktree is of that sample repository, not of the checkout |

An earlier reading of this counted five sites and named three of them. It missed `correct.rs`, `rsi_seeds.rs` and
`evolve/mod.rs` — two of which are the ones that lease before the add, so the reading was wrong in the direction of
making harness look worse. The count above is taken by searching for the argument list, not for the message strings
around it, which is what the earlier reading matched.

### What is left

1. A live session per agent tool. Done when the end of one real session leaves nothing.
   [`live-claude.sh`](../../experiments/h3-live/live-claude.sh) does it for Claude Code; it has not been run, because
   it needs a session without permission prompts.
2. `replay_one` in `evolve/mod.rs` and `lane start` in `lanes.rs` take the lease after the worktree exists. Done when
   they take it first, as `correct.rs` and `rsi_seeds.rs` do. No test can see the window between the two calls from
   outside the process, so this is an ordering argument, not a measured failure: nothing is known to have been left
   behind this way. A tree left in that window is a linked worktree of the checkout, so `harness gc` run in that
   checkout names it even with no lease — measured on 2026-12-28 with a worktree under the harness home's scratch
   directory. That makes the ordering tidiness rather than a hole: what it would cost is a reclaim that needs no
   person, not a tree nobody can find.

## Evaluation

### Measures

| Measure | How it is counted | Target (proposed) |
|---|---|---|
| Left behind | Processes, containers and worktrees started by a session and alive 5 minutes after it ended, over all it started | 5% or less |
| Wrong reclaims | Things given back that belonged to another session or held uncommitted work | 0 |
| Unknown | Things listed as unknown, over all things started | Reported per agent tool |
| Hook time added | p95 of the post-tool hook with and without registration | 5 ms or less |

### Cases

| Case | Expected |
|---|---|
| `nohup server &`, then the session ends | The server is gone. Holds, with a stand-in for the agent |
| The agent is killed | The next hook of any session gives the server back. Holds, with a stand-in |
| Negative: a pid was reused by another program | Left alone, the record is dropped. Holds today |
| Negative: `ps` does not answer | Nothing that may still run is given back. Holds today |
| Negative: a worktree with uncommitted changes | Kept, with the reason. Holds today |
| Negative: a worktree locked with a reason | Kept, the reason named. Holds today |
| A leftover lock and a clean tree that holds submodules | Given back. Holds today |
| A worktree dirtied only by ignored content | Given back, the release naming how many ignored paths went. Measured, holds today |
| Negative: a lease on process 1, run as root | Refused, no signal. Holds |
| A process of a sibling session | Not registered, not touched |
| `docker run -d`, then the session ends or the agent is killed | The container is gone; one started outside the session still runs. Holds, real docker, with a stand-in |
| `docker compose up -d` where one service of the project was up before the session | The service it made is gone; the older one still runs. Holds, real docker compose v5.8.1, with a stand-in |
| A headless browser, a watcher and a dev server that forks, then the session ends | Every process below them is gone, the browser's helpers included; a dev server started outside still runs. Holds, with a stand-in |
| A disk passes the limit twice in an hour | One warning |
| Memory passes its limit | One warning, naming the task whose registered processes hold the most. Holds today |
| `harness gc` stops a process with three children that share 64 MB | The shared memory counts once. Holds today |
| Negative: `harness gc` gives back a container, or what an `other` lease held | No number for it; the sum says `at least`. Holds today |

### What was run

On 2026-12-24, on Linux as root, with PR #253 merged into `main`: `make verify` passed. It includes the golden lease cases,
process 1 among them, and `rust/tests/reclaim.rs`, which starts a real server and worktree under a stand-in for the agent
and then ends or crashes the session. Containers were tested on command lines and output only. On macOS only the parsing
of the process list has a test.
A past run on local stand-ins went from 9 idle registered processes to 0 after three tasks closed and
`harness gc` ran ([HOST-104](../../experiments/host-104/README.md), 2026-12-23).

On 2026-12-28, with docker 29.10.2, Chromium 1243 and node 22 under a stand-in for the agent
([h3-live](../../experiments/h3-live/README.md)): a container and a server a session started were gone after it
ended, and after its agent was killed and another session's first hook ran, and so was the compose service
`docker compose up -d` made, while the project's service started before the session ran on. That run first found a
container made in the same second as the session's start, before it, taken as the session's: the start is written
to the second, so a container now has to be a second younger; 14 processes of a headless browser, a
watcher and a dev server were gone after the session ended. A container and a dev server started outside the
session ran on. CI now runs these three on its Linux runner.

On 2026-12-28, on a busy Mac, `harness lease add` was ended at the moment the new lease book lay there under its temporary
name. With SIGTERM and SIGKILL 1.3 seconds later, which is what Claude Code 2.1.288 sends a hook over its time limit,
0.2.14 lost or half recorded nine registrations of nine, and the changed version none of eight. With SIGKILL at once, as
Codex 0.160.0 does it, both left the file seven times (of ten and of eleven); `harness gc` deletes those. With 120
processes registered, the hook after a command run in the background took 15.5 seconds in 0.2.14 and 7.4 in the changed
version, and with none 7.2 and 5.0 (medians of six, turn by turn). It has ten, so on a machine this busy a hook can still
run out of time.

On 2026-12-29, in the sandbox of Codex 0.180.0 on macOS 27.4, where no `ps` starts, `harness lease list` of 0.2.17 called
a running process `gone`. The changed version says `cannot tell whether it runs`, and `gone` only of the two that were.

On 2026-12-29, on macOS 27.4 with 14 cores at load 36, `harness gc` stopped processes whose use was known. A process
that wrote 1,200 MB and three forks that read it and wrote 150 MB each, 1,650 MB in all, came back as `1.6 GB of
memory`; their RSS adds up to 4.7 GB. Three busy loops came back as 2.9 to 3.0 cores; by the processor time `ps` showed
for the three seconds before, they were 2.8 to 2.9. Measuring added 0.49 s to a `gc` that needed 8 to 29 s to stop a
family of 21 processes, and 0.44 s of that is the wait between the two looks. `--dry-run` was as quick as before for
that family (medians 0.96 s and 1.15 s, 18 runs each in turn). With six worktrees it took half a second more (0.83 s and
0.28 s, 38 runs each), because it now looks which of them hold uncommitted work. The golden cases had found a sum for a
process that was kept: everything runs below process 1, and something else had ended just then. Now a process that may
not be stopped counts for nothing. On Linux only the tests were run, by the hosted checks, no staged scene.

### What this cannot show

Nobody has counted what real sessions leave behind, so the first measure has no baseline. A process that hides its origin
looks the same as one that belongs to the human.

The sum of `harness gc` is what the stopped processes held, not what is free afterwards: other programs take memory in
the meantime. Memory shared with a process that goes on running counts in full on macOS and in proportion on Linux. That
is rare: a program that is started anew shares nothing it wrote. What a container used is not measured.

## Open questions

- Should a container be kept when data was written inside it? Today it is removed with the data, and the documentation says so. Proposed: name
  the container in the note of the session that started it.

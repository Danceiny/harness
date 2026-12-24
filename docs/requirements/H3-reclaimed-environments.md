# H3 · Environments are reclaimed

[简体中文](H3-reclaimed-environments.zh-CN.md)

| | |
|---|---|
| Status | **partial** |
| Release | 0.3 |
| Tracked by | [#182](https://github.com/Danceiny/harness/issues/182), [#104](https://github.com/Danceiny/harness/issues/104) |
| Read against | `0491cb0`, 2026-12-24 |

**What an agent registers, it must give back before the task closes. What it forgets to register stays behind.** A
lease is written by hand, and an expired one waits until somebody runs `harness gc`.
[PR #253](https://github.com/Danceiny/harness/pull/253) registers and reclaims by hook. It is open and not merged, so
this page describes `main` without it.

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
- The Definition of Done has a `leases` item. A task cannot close while something it leased is still there.
- `harness gc` gives back what expired, what belongs to a closed task and what is already gone. A path is
  deleted only inside the workspace, the harness home or a temporary directory. A worktree goes through
  `git worktree remove`, which keeps one with uncommitted changes.
- In a scratch run a process lease expired. The next prompt and the end of the session left the process running. The brief
  asked for `harness gc`, and that command stopped it.
- `stop_process` checks the start time, not who the process is. As root, a lease on process 1 would really signal it.

### Target

This follows #182 and the design in PR #253:

| When | What happens | Proof required |
|---|---|---|
| After a command | Background processes, containers and worktrees are registered for the task in hand | The process carries this session's id, `docker run -d` printed the container id, or this session made the worktree |
| The session ends | What the hooks registered is given back in the background | The lease names this session |
| A crash | The next hook of any session does it | The agent's process is gone |
| Expiry or a closed task | Leases made by hand are given back as well, except paths and those with a cleanup command | The lease itself |
| Disk or load above a limit | One warning, naming the task whose registered things hold most | The measured value |

What cannot be proven is listed as unknown and left alone. Process 1 and the ancestors of the running command are never
signalled, whoever runs it.

### Decisions and alternatives

| Decision | Alternative | Why |
|---|---|---|
| Register only on proof | Guess from names or ports | One wrong kill of another session's database costs more than ten forgotten servers |
| Reclaim in the background | Inside the hook | Stopping can take seconds. A hook may not |
| Kept things say why | Force removal | Uncommitted work cannot be brought back |
| Automatic leases do not hold a task open | The same gate as for leases by hand | A worktree would have to go before the work in it could be finished |

### Failure modes

- **A tool detaches itself** (a build server, a terminal multiplexer). It may serve others. Unknown, not touched.
- **An agent tool does not pass the session id on.** Nothing is found there, and leases stay manual.
- **A server is wanted beyond the session.** The agent leases it by hand with a longer time.
- **Reclaiming fails.** The lease stays with the reason and is tried again later.

## Implementation

### What exists

| Part | File | Symbols |
|---|---|---|
| The record, what is due, giving back | [leases.rs](../../rust/src/leases.rs) | `add_in`, `due`, `release`, `held_for` |
| Safety of deletion and signals | [leases.rs](../../rust/src/leases.rs) | `may_delete`, `stop_process`, `release_worktree` |
| Process ancestry | [lineage.rs](../../rust/src/lineage.rs) | `ancestors`, `proc_stat`, `alive` |
| The item that holds a task | [tasks.rs](../../rust/src/tasks.rs) | `held_for`, `forget_gone` |
| The command | [gates.rs](../../rust/src/commands/gates.rs) | `cmd_gc`, `stale_sessions` |
| End of a session: no reclaiming yet | [hooks.rs](../../rust/src/hooks.rs) | `session_end` |

### What is left

1. Registration, reclaiming, protection of process 1 and the warning (#182). All are in PR #253. Done when it is merged with
   the golden lease cases passing as root.
2. A live session per agent tool. The PR used a stand-in for the agent. Done when the end of one real session leaves nothing.
3. A real container engine. Done when a started container is gone after the session, and one from another session is not.
4. Browsers, watchers and dev servers of frontend work (#104). The leases with an environment name exist; its issue is open.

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
| `nohup server &`, then the session ends | The server is gone. Today it stays |
| The agent is killed | The next hook of any session gives the server back |
| Negative: a pid was reused by another program | Left alone, the record is dropped. Holds today |
| Negative: a worktree with uncommitted changes | Kept, with the reason. Holds today |
| Negative: a lease on process 1, run as root | Refused, no signal |
| A process of a sibling session | Not registered, not touched |
| A disk passes the limit twice in an hour | One warning |

### What was run

On 2026-12-24, at `0491cb0` on Linux: the 26 tests of `leases`, the 13 of `lineage` and the 2 of `host_104` passed. The expired
lease above was followed with the built binary, and `harness gc` kept an expired worktree that had an untracked file. The golden lease cases were **not** run: they include process 1, this
machine works as root, and `main` has no protection. PR #253 reports its own tests, and none of them was repeated here.
A past run on local stand-ins went from 9 idle registered processes to 0 after three tasks closed and
`harness gc` ran ([HOST-104](../../experiments/host-104/README.md), 2026-12-23).

### What this cannot show

Nobody has counted what real sessions leave behind, so the first measure has no baseline. A process that hides its origin
looks the same as one that belongs to the human.

## Open questions

- Should a container be kept when data was written inside it? PR #253 removes it with the data and says so. Proposed: name
  the container in the note of the session that started it.

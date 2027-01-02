# Global scheduling

[简体中文](global-scheduler.zh-CN.md)

Run `harness schedule --passes 12 --slots 2` to preview the current engineer's projects. The JSON gives ready and waiting tasks, dependency and harm sources, occupied workspaces, available capacity and selected IDs. Preview starts no workers. Without a pass budget it lists readiness only.

Use `harness schedule --once --passes 12 --slots 2` for one batch. Use `harness schedule --watch --passes 12 --slots 2 --interval 15` for a foreground loop. Neither installs a service. From another terminal, `harness schedule --stop` stops admission and leaves existing drives to finish. Starting another explicit run clears the stop indicator. Ordinary commands work independently.

## One list across projects

`harness schedule` without `--watch`, `--once` or `--stop` is the current engineer's task list: every open task across projects, one row per task id. `ready` lists what can start now; `waiting` lists the rest, each row with its `reasons`:

- a paused task never appears in `ready`; a human hold says `human hold from M-9` (or `hold by …`), a plain pause says `paused`;
- a blocked task names what stops it: `blocked: vendor console needs a login — needs the vendor login (ask A-7)`;
- an unmet dependency names the id and state waited for: `needs T-… (queued)` or `missing`;
- a task with no project root, or whose project root is gone, says `workspace unavailable: no project root` or `workspace unavailable: project root missing (…)`.

Records that cannot be trusted are reported once each under `gaps` and never listed as tasks: unreadable JSON, a missing `task.json`, a record whose id disagrees with its directory, an unknown state, or a task directory that is not a plain directory. `harness govern scan` and `harness govern overview` report the same `gaps` lines for the same engineer. The scan reads only the current engineer's home (`<engineer home>/tasks/`): another engineer's tasks on the same machine are never read or listed, and no gap line carries a machine path.

## Admission and recovery

The pass ceiling is daily per engineer in UTC. A pass is a runner invocation, which can involve multiple model calls. The model ledger provides additional headroom checks when a round is bound. Provider billing and limits still apply. Each dispatch reserves up to three passes. Reservations live under the engineer's schedule directory. A new process must reconcile existing reservations before using the same slots.

Ready time is estimated from the most recent task update and dependency completion times. Waiting time has a capped effect within a level. Even after four hours it cannot move ordinary work ahead of a ready P0. A prerequisite can inherit the priority of an urgent intervention or a commitment it blocks. The scheduler skips occupied workspaces, manual pauses, pending questions and unmet dependencies. It never approves actions. Do not enable execution for a roster containing projects you would not entrust to your configured runner.

## One execution claim

Manual `harness drive`, background `harness lane start` and scheduled `harness schedule --once` / `--watch` dispatches take the same execution claim before a runner writes anything: one claim per task and per checkout (`<machine home>/execution/claims.json`, guarded by a file lock). A second applicant for the same task or checkout is refused with the holder's generation, entry, pid and run. Two processes applying at the same moment leave exactly one holder.

A grant and a handover follow the liveness rules: a live pid is never preempted, the runner's process group counts as part of the writer when the driver is gone, and a holder whose state cannot be read (or was recorded without a pid) is reported as unknown and refused — never taken for exited. An expired lease on the task is named in the refusal but is not proof the old writer exited. Only a confirmed exit (the recorded process and its group are gone) hands the claim over, at the next generation.

Every holder records its generation; only the active generation may record an outcome, and a late result of an older generation is refused. Releasing a claim is idempotent, and a repeated handover never leaves two active writers.

## REC-05 ordering (`--rank rec05`)

`harness schedule --rank rec05` orders the ready tasks by the rules of REC-05 (`experiments/rec-05/`, issue #423): a waiting task that has been ready for `promote_after` seconds (14,400 = four hours) is promoted into its own lane and comes before every later arrival; otherwise ready tasks go by actual damage (largest first), then by ready time, then by key. The default (`--rank priority` or no flag) keeps the priority ordering above.

- **Damage comes from observed harm only.** A task's damage is the sum of the harm observed on the tasks its unit serves (harm under way, or a top-class incident with its fact) and on the tasks stuck behind it along `needs`/shared-execution edges — never from a priority label such as `--urgent` or a hard window. Each source task counts once, including in diamonds, and a block by a cycle is named on both sides: `死锁：T-a → T-b → T-a` (deadlock: T-a → T-b → T-a). Tasks that share a recorded execution (a merge leader) are one unit and cost one slot.
- **The starvation bound.** A task that stays ready and is not withdrawn is overtaken only by tasks that became ready inside its four-hour window `[ready, ready + promote_after)`; once promoted, no later arrival goes before it. The order names the pair reason (`a-promoted`, `more-damage`, `older`, `key-order`) in `ahead`/`behind` and in `reasons`, and carries `rank`, `lane`, `promoted`, `rec05_damage` and `waiting` on every ready row; waiting rows carry `rec05_damage`, `cycle` and `waiting_for`.
- **Opt-in.** Without `--rank rec05` the preview is byte-for-byte what the priority model (#776) produced. With it, the three counterexamples hold: a cycle blocks both tasks with the loop named while an independent task stays ready; a declared-urgent/P0 task with no observed harm has zero damage and ranks behind both harmed and promoted tasks; continuous higher-damage arrivals cannot hold a waiting task past its four-hour promotion.

Reproduce: `cargo test --test schedule_rank` replays all 17 fixtures and 2 scenarios of `experiments/rec-05/` in Rust against their hand-written expectations (table in the test output); `cargo test --test rec05_rank` exercises the same rules through the real `harness schedule --rank rec05` binary in a scratch home.

## Cooperative interruption

On contention, the watcher can request a lower-priority drive to yield. An ordinary runner reaches L1 at the end of its pass. An L2 runner watches the file named by `HARNESS_YIELD_REQUEST`. After recording progress and settling outstanding effects, copy the current request token to `HARNESS_YIELD_ACK` and exit successfully. An acknowledgement alone cannot release the workspace. The runner group must have exited and evidence and the checkpoint must be durable.

A yielded task returns to the queue with the remaining pass and time limits. Resume checks its definition, evidence and tree. An ambiguous launch or stale writer can block the slot. Inspect the schedule ledger, the drive checkpoint, process group and external outcomes before manual reconciliation. A missing PID alone does not prove delivery.

## Reproduction

Build from rust/ and run `sh tests/global-scheduler.sh` from the repository root. The test uses a disposable engineer, two repositories and a scripted runner. It exercises both checkpoint levels without contacting a model provider.

`cargo test --test unified_task_list` runs the task-list fixture through the real binary in a scratch home: two projects of one engineer, each wait with its reason, corrupt records as gaps, and a second engineer's home left unread.

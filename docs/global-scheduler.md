# Global scheduling

[简体中文](global-scheduler.zh-CN.md)

Run `harness schedule --passes 12 --slots 2` to preview the current engineer's projects. The JSON gives ready and waiting tasks, dependency and harm sources, occupied workspaces, available capacity and selected IDs. Preview starts no workers. Without a pass budget it lists readiness only.

Use `harness schedule --once --passes 12 --slots 2` for one batch. Use `harness schedule --watch --passes 12 --slots 2 --interval 15` for a foreground loop. Neither installs a service. From another terminal, `harness schedule --stop` stops admission and leaves existing drives to finish. Starting another explicit run clears the stop indicator. Ordinary commands work independently.

## Admission and recovery

The pass ceiling is daily per engineer in UTC. A pass is a runner invocation, which can involve multiple model calls. The model ledger provides additional headroom checks when a round is bound. Provider billing and limits still apply. Each dispatch reserves up to three passes. Reservations live under the engineer's schedule directory. A new process must reconcile existing reservations before using the same slots.

Ready time is estimated from the most recent task update and dependency completion times. Waiting time has a capped effect within a level. Even after four hours it cannot move ordinary work ahead of a ready P0. A prerequisite can inherit the priority of an urgent intervention or a commitment it blocks. The scheduler skips occupied workspaces, manual pauses, pending questions and unmet dependencies. It never approves actions. Do not enable execution for a roster containing projects you would not entrust to your configured runner.

## Cooperative interruption

On contention, the watcher can request a lower-priority drive to yield. An ordinary runner reaches L1 at the end of its pass. An L2 runner watches the file named by `HARNESS_YIELD_REQUEST`. After recording progress and settling outstanding effects, copy the current request token to `HARNESS_YIELD_ACK` and exit successfully. An acknowledgement alone cannot release the workspace. The runner group must have exited and evidence and the checkpoint must be durable.

A yielded task returns to the queue with the remaining pass and time limits. Resume checks its definition, evidence and tree. An ambiguous launch or stale writer can block the slot. Inspect the schedule ledger, the drive checkpoint, process group and external outcomes before manual reconciliation. A missing PID alone does not prove delivery.

## Reproduction

Build from rust/ and run `sh tests/global-scheduler.sh` from the repository root. The test uses a disposable engineer, two repositories and a scripted runner. It exercises both checkpoint levels without contacting a model provider.

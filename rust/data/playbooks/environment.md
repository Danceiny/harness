---
name: environment
title: Execution and Verification Environment
load_when: running operations such as deploys, logs or database work, verifying a change, creating worktrees, temp dirs or background processes, starting heavy builds, or cleaning up
---
# Execution and Verification Environment

Run operations through the organization's one CLI so they are discoverable, authorized and logged; persist every verification with `harness verify` (the project gate) or `harness prove` (any command); reclaim everything you create, and nothing you did not.

## Method
1. **Discover before improvising**: `harness tools` lists the registered operations (deploy, logs, db and so on); run them as `harness x <tool> [args]` instead of ad-hoc ssh, scripts or curl. Produces: the tool to use.
2. **Propose what is missing**: if the operation you need is not registered, run it the documented way once, then file `harness task new "Register <operation> as a harness tool" --important --not-urgent --goal "<command, inputs, auth scenario, what to log>"`. Produces: a registration task.
3. **Gate shared and production effects**: run `harness auth check -- <command>` first; for irreversible effects see `harness playbook authorization`. Produces: allow, or a grant request.
4. **Check the machine before heavy work** (full builds, large test suites, data jobs). Produces: one resource line in the checkpoint.
   - CPU: load average below the core count.
   - Memory: free memory above the job's known peak, no swapping.
   - Disk: free space on the target volume of at least twice the expected output.
   - Concurrency: no other heavy build or test run on this machine; serialize them, one at a time.
   - Caches: a private cache directory if other sessions may clean the shared one.
5. **Persist every verification you will cite**: `harness prove --label <name> -- <command>` keeps the command, output, exit code and git SHA for at least 100 days and prints an id such as `E-20260101-ab12cd`; cite the id and inspect it with `harness evidence show <id>`. Produces: evidence ids.
6. **Make it re-runnable by someone else**: run from the repo root, with no undocumented environment variables, no personal absolute paths, and pinned fixtures; verify against an environment no one else is changing, or record who was. Produces: a command a reviewer can paste.
7. **Lease what you create, when you create it**: `harness lease add <worktree|path|process|container> <path, pid or name> --ttl 24h` for every worktree, temp dir, container and background process. Produces: leases.
8. **Reclaim at close**: `harness gc --dry-run` to see the plan, review it, then `harness gc`. Never delete what you did not create or cannot prove unused, since another session may own it; report it instead. Produces: a reclaimed list.
9. **Remember the environment**: record quirks (a test needs a local service, a toolchain mismatch, a port clash) with `harness memory add`, and run `harness memory search` before debugging the environment. Produces: memory entries.

## Checks
- Did I check `harness tools` before writing an ad-hoc command?
- Is every result I cite backed by an evidence id (`harness verify`, `harness prove`) from the final SHA?
- Can someone else re-run each verification command from the repo root?
- Did I check CPU, memory and disk before heavy work, and is mine the only heavy build running?
- Is every worktree, temp dir and background process I created leased?
- Am I deleting only what I created or can prove unused?

## Anti-patterns
- ssh and hand-typed commands for a registered operation → `harness x <tool>`.
- "Tests pass" from terminal scrollback → an evidence id from `harness prove`.
- A full build on a nearly full disk or beside two other builds → check, serialize, and reclaim your own leftovers first.
- `rm -rf` on directories that "look stale" → only your leased resources; report the rest.
- A dev server left running after the task → lease its pid at start; `harness gc` at close.
- Verifying on a shared environment that another session is changing → isolate (own worktree, ports, data) or record the interference.
- Working in a worktree while the task is checked in the checkout it was made in, others' changes included → `harness task move --here` in the worktree.
- Giving up on an open task because its worktree was removed → `harness task focus <id>` in another checkout that has its work.
- Rediscovering the same environment quirk every session → `harness memory add` it once.

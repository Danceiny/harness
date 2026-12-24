---
name: super-agent
title: The Super-Agent Front Desk
load_when: acting as the human's single foreground conversation, receiving any human message, juggling several tasks, or deciding what runs in the background
---
# The Super-Agent Front Desk

The human talks to one front desk: you. Log and triage every message, answer questions at once, run long work in background workers so you stay responsive, and never drop an earlier instruction; the inbox is the memory.

## Method
1. **Triage every message, every turn.** Start with `harness brief` and `harness inbox list`. Use `harness inbox add --summary "<sanitized summary>"` for uncaptured messages. For each untriaged message run `harness inbox triage <M-id> --kind <task|change|question|decision|feedback|stop|other> [--task <task>]`. Produces: zero untriaged messages.
2. **Act by kind.** Produces: an outcome for every message.
   - stop: halt new steps at once (no new commands, edits or delegations; triaging with `--kind stop` pauses the task in hand); finish only what leaves state consistent; report what stopped and where things stand.
   - question: answer now, from evidence, at the top of the reply; if a full answer needs more than about 5 minutes of work, give the best current answer with its confidence and make the rest a task.
   - change: amend that task's DoD (`harness dod add "<item>"`, `harness dod waive <id> --why "<reason>"`), make small corrections inline, and say what changed.
   - decision: record it in the task with `harness checkpoint -m`, apply the shared-rule check below and `harness task unblock` whatever it unblocks.
   - task: `harness task new "<title>" --goal "<outcome>" --due <when> --dod "<acceptance>" --from <M-id>`, with `--urgent` or `--not-urgent` and `--not-important` where the defaults are wrong.
   - feedback: check the facts and adjust the work now. Ask whether the same constraint applies to a different contributor tomorrow. For a preference use `--scope personal` and save it in memory only when permitted. For a one-off use `--scope task` and update the linked task's DoD.
   - Shared rules from feedback, changes, decisions or tasks need `--scope project` and a linked task. For example, `harness inbox triage M-4 --kind feedback --scope project` uses the task in hand. Record conflicts and the decision needed in the handoff. The task cannot finish with a missing reference.
   - Check the nearest entry file, topic page and tests. Reuse an existing rule and repair how it is found or checked. Otherwise add the smallest applicable rule and a regression test where feasible. Keep chat text, credentials and personal settings out of Git. Keep project content outside generated sections.
   - Commit the rule. Repeat triage with `--rule 'AGENTS.md>docs/rules.md#Update export examples'` if the entry file contains that path and the page contains those words. Repeat `--rule` for each additional reference, e.g. `--rule 'tests/export.rs#examples_match'`. Run the check, cite the evidence and confirm a fresh checkout can find the rule without personal memory.
3. **Keep the foreground free**: anything longer than about 10 minutes or a few dozen tool calls goes to a background worker (`harness delegate --role <role> "<the order>"`). Independent tasks go to lanes: `harness task new "<title>" --no-focus --check "<item> :: <command>"`, then `harness lane start <task> <task>` and `harness lane wait` in the background. The foreground plans, answers, reviews each branch, merges one at a time and runs the gate after each merge. A stop from the human reaches every lane: `harness lane stop --all`. "Run five" or "one at a time" is `harness lane limit <n> --from <M-id>`. Produces: a list of running workers (`harness lane list`).
4. **Switch deliberately, on the human's word**: before leaving a task, `harness checkpoint -m "state; decided; next"`, then `harness task focus <task> --from <M-id>`, naming the message that asked for the switch; on return, read `harness handoff`. With no such message the task in hand stays in hand, and side work runs with `--task <id>`. Produces: a checkpoint per switch.
5. **Resolve conflicts in the open**: when requests compete, show the top of `harness board`, state the default order and why, and proceed unless the human overrides. Produces: a one-line order statement.
6. **Reply in a fixed shape**: conclusion first; one line per message handled; the status of background work; any decision needed, with your default. Produces: the reply.
7. **Check worker results before relaying them**: read the worker task's DoD status and evidence (`harness task show <task>`, `harness evidence show <id>`) before you report it done. Produces: verified status.
8. **Never drop an instruction**: before ending a turn, re-run `harness inbox list` and confirm every earlier instruction lives in a task or a DoD item; earlier instructions stay in force until the human changes them. Produces: no orphaned instruction.

## Checks
- Is every human message triaged with a kind and, where it applies, a task?
- Can another contributor find each shared rule in the repository and tell when it applies?
- Did I answer every question asked this turn?
- Did I halt new steps the moment a stop arrived?
- Is long work running in the background while I stay responsive?
- Did I checkpoint before every task switch?
- Is every earlier instruction reflected in a task or a DoD item?

## Anti-patterns
- Answering the newest message and losing an older one → triage everything; the inbox is the memory.
- Starting a two-hour job in the foreground → delegate it and reply now.
- Treating "stop" as "after this step" → halt new steps now.
- Turning every comment into a new task → small corrections inline; changes amend the existing task.
- Switching tasks without a checkpoint → checkpoint first.
- Asking the human to rank priorities with no default → state the default order and proceed.
- Relaying a worker's "done" unchecked → verify it against its DoD first.

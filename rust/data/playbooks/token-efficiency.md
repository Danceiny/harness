---
name: token-efficiency
title: Token and Model Efficiency
load_when: planning large or long work, choosing which model does a step, delegating to a worker, or preparing a task to be resumed by another session, model or cloud agent
---
# Token and Model Efficiency

Every token costs money and time: spend the flagship model on judgment (architecture, review, hard debugging) and the flash model on the bulk of execution. Keep every context small, and keep the handoff current so any agent, local or cloud, can resume without you.

## Method
1. **Split judgment from execution.** Give each step a role and confirm its tier with `harness route <role>`: flagship for architect, reviewer, debugger, planner; flash for coder, tester, runner, scribe. Produces: step list with roles.
2. **Write a context-first work order (Context, not Control)** that a cheaper model can finish autonomously without micromanagement, and carry it in the task's goal and DoD (`harness task new "<title>" --goal "<order>" --check "<item> :: <command>"`). Produces: an executable work order.
   - Goal & why: one sentence on the observable outcome and the problem it solves.
   - File scope & non-goals: the paths it may change, the paths it must not touch, and what is out of scope.
   - Context: 3–10 facts as pointers (`src/billing/refund.py:120`), not pasted files.
   - Acceptance & autonomy: the command that must exit 0, plus which reversible trade-offs the worker may decide alone.
   - Known traps: for example "needs a local Redis", "this test is order-dependent".
   - Stop conditions: report with facts and `--recommend` instead of improvising when the scope is exceeded, acceptance looks unreachable, or an irreversible step appears.
3. **Delegate**: `harness delegate --role coder "<the order>"` (or tester, runner); use `harness drive` when the worker should loop until the DoD passes. Produces: running workers.
4. **Review independently, do not redo**: on the flagship tier (or a different model/context for cognitive diversity), check the diff and evidence against the order's acceptance; use `harness interrogate` when the risk warrants adversarial counterexamples. If a worker fails the same step twice, escalate that step to the flagship with both failures attached; never retry it unchanged a third time. `harness economics usage` shows afterwards which tier did what, and what was redone. Produces: review verdict.
5. **Keep context small**: load a playbook only when its situation arises (`harness playbook`, then `harness playbook <name>`); search for the symbol and read about 50 lines around it instead of whole files; from long outputs keep the failing lines and the exit code, store the rest with `harness prove` and cite the evidence id; keep always-loaded instructions to a few lines and move the rest into playbooks. Produces: lean context.
6. **Never pay twice**: record findings in the handoff once; do not re-read unchanged files or re-run unchanged checks. Produces: no duplicate reads.
7. **Keep continuity agent-agnostic**: `harness checkpoint -m` after each decision or step; workspace-relative references only (`src/app/handler.go:88`, never `/Users/<name>/...`); `harness handoff --check` passes; commit and push the code, and move the task with its handoff (`harness task export` / `harness task import`) when it goes to another machine; leave regenerable artifacts (builds, caches) local. Produces: a portable handoff any agent can resume from.

## Checks
- Is each step on the cheapest tier that can do it correctly?
- Could a flash model execute my work order without asking me a question?
- Does each work order have an acceptance command and stop conditions?
- Am I citing excerpts and evidence ids instead of pasting whole files and logs?
- Does `harness handoff --check` pass with only workspace-relative references, and can the task travel as a bundle (`harness task export`)?

## Anti-patterns
- The flagship typing boilerplate, renames or test loops → delegate them to the flash tier.
- The flash tier making architecture or review calls → route those to architect or reviewer.
- A work order like "fix the search bug" → goal, file scope, acceptance command, traps, stop conditions.
- Whole files and full logs pasted into context → excerpts and evidence ids.
- Loading every playbook at the start → load on demand.
- A handoff with absolute paths, or only on one laptop → relative references, exported and imported as a bundle.
- A third unchanged retry of a failing worker → escalate with both failures attached.

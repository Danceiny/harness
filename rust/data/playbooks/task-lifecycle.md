---
name: task-lifecycle
title: Route requests and track responsibilities
load_when: a message mixes tasks and steps, or new evidence disputes a closure
---
# Route requests and track responsibilities

Split by independently requested outcomes. Never split the commands used to investigate one outcome.
Inspect the current board, referenced issues and closed work. An exact incident and its acceptance
matter more than focus, speaker or duration. Use the installed grammar to check support first.
For a version without routing, attach a follow-up by triage and use other for a standalone step.

Use `harness inbox route M-4 --input - --dry-run --json` with a JSON batch on stdin. Review candidates,
then submit without --dry-run only when [project] task_lifecycle = true. Otherwise keep using
single-message triage, attach follow-ups to their task and classify standalone steps as other. The agent supplies these decisions automatically. Do not ask
the user to label each step. Use stable part IDs and retry unchanged requests with the same key.

```json
{"request_id":"m4-v1","revision":0,"parts":[
 {"part_id":"version","intent":"request","route":"step"},
 {"part_id":"balance","intent":"question","route":"new","goal":"Explain the batch discrepancy"},
 {"part_id":"progress","intent":"question","route":"continue","target":"T-existing","goal":"Report payment investigation progress"}
]}
```

- step: only an operation and its direct result, with an optional target. No standalone task. Authorization still applies.
- new: independent outcome even if framed as a question. continue: same responsibility, supply target and goal.
- history: read a prior conclusion. reopen: counterevidence for the same incident, include target, cycle and reason.
- pending: clarify an ambiguous target without blocking other parts. none: information with no work.
- For a correction send only the revised parts with the current revision, a fresh key and a reason.
  Keep shared rules and stop instructions on their required triage paths.

Before replying, register explicit promises with `harness task obligations <id> --input -`.
Read the current cycle and responsibility_rev with `harness task obligations <id> --json`.
Use a fresh request_id and changes array. For add use source "promise:<reference>" and the exact sentence as goal.
For wait give id, condition, checkpoint and either who or until (RFC3339 times). Check back at the deadline.
For satisfy give id, conclusion and evidence containing source, scope, observation and method.
Use a redacted external report reference or this cycle's evidence ID. A reply alone does not discharge a promise.
Close only when all agreed responsibilities are met. Explicit confirmation is needed only if promised.

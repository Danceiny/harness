# Closure record

[简体中文](record.zh-CN.md)

Growth belongs to the engineer, and the record survives a change of model. Harness writes down
what happened at the close of each task from facts it already holds — never from the model's own
description of what it did — and `harness record` reads the record back as a read-only report.

## The closure line

Right after `harness done` closes a task, the binary appends one `closure` line to the engineer
home journal (`journal/YYYY-MM.jsonl`, a directory agents cannot write: it is on the authorization
authority list). The line carries:

| Field | What it holds |
|---|---|
| `task`, `project`, `head`, `closed_at` | The task id, project id, the commit the checks ran on, the close time |
| `agent`, `model` | The session's agent and model, from the session file the hooks wrote (`session.start` also logs the model) |
| `dod` | One entry per Definition-of-Done verdict: `id`, `source`, `status`, `evidence` (evidence id), `exit_code`, `head` — copied onto the line so the facts survive evidence retention |
| `signals` | Counts of the task's evolve signals: `hand-fix`, `stall`, `correction`, `claim` (from `harness evolve list`) |
| `blocks` | Stop-gate refusals (`stop.block` / `stop.stall`) recorded against the task |
| `messages` | Human messages attributed to the task: `total`, `decision`, `feedback` (from the inbox) |
| `auth` | Authorization requests filed for the task: `requests`, `approvals`, `denials` |
| `layer`, `areas` | The layer the task stated, and the areas it changed files in (`[[owners.area]]`); left out when there is none |
| `harness`, `knows` | The harness version, and how many lessons, memories and playbooks the engineer held at the close |

The journal is append-only and the line is never rewritten. Old journals without closure lines
still work: `harness record` derives a closure for each `task.state` done line from the records
the task left behind.

## The report

```sh
harness record                       # last 7 days vs the 7 days before, every project
harness record --period 14d          # any duration: 7d, 14d, 30d, 2w ...
harness record --project demo        # one project id
harness record --json                # the same facts as JSON
```

Per project, the current period is compared with the previous equal-length period:

- **Closed tasks** — the exposure every other number is divided by.
- **Per-closed-task counts** — corrections, stop-gate blocks, unsupported claims, decisions, hand
  fixes, stalls.
- **Kept checks** — for each check kept with `harness evolve keep` (or a lesson promoted to a
  check), the evidence index rows whose label is the check id, split into blocked (non-zero exit)
  and passed (exit 0).
- **Authorization usage** — requests, approvals, denials, automatic grants, refusals by policy and
  standing grants created.

There is **no single composite score** and nothing is relaxed automatically: the report is
read-only, and every number stands on its own.

A period with fewer than 3 closed tasks is **not comparable** — the report says so instead of
printing a rate over two data points. Periods that cross a model change are reported **per model,
side by side**, and are never compared across models as one trend: a model is only comparable
with itself, and only when it has at least 3 closed tasks in both periods.

## Who has done such work before

```sh
harness engineer record                               # every engineer on this machine
harness engineer record --area payments --layer P7    # who has done P7 work, or above, on payments
```

An engineer grows in two ways: harness itself gets better, and the engineer gathers context. Both show in the work.
This page lists, for each engineer on the machine, the areas they closed tasks in and at which layer: how many closed
without a correction, how many somebody else reviewed, with which harness version and model, and the latest tasks.
An area is a project, or one of the areas it names under `[[owners.area]]`. The same engineer can stand high in one
area and have nothing on record in another.

- It is for choosing who takes the next piece of work. You choose: nothing is assigned, scored or promoted.
- The layer is what the task stated. harness does not judge whether the thinking was at that height.
- "Without a correction" means that nobody gave feedback, corrected twice, sent a claim back or finished it by hand.
  Work nobody looked at also counts, so read it next to the reviews.
- Tasks closed before this version show without a layer or an area, under their project.
- An engineer of another organization is not read, and neither is the record of another machine.

## What it does not do

- It does not decide anything: no autonomy, standing permission or gate is changed by the record.
- It does not reopen done tasks, and it does not write to the inbox.
- Source keys on kept checks (`learned_by`, `learned_on`, `learned_from`, `door`, `measured`) are a
  separate step.

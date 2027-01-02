---
name: harness
description: Work from a goal and documents even without Git, or own an engineering task to its Definition of Done. Use when a repository has `.harness/project.toml`, when the session brief starts with `[harness]`, when asked to start, resume, hand off, verify, report or close a task, or when a stop was refused because the task is not done.
---

# Working as a harness engineer

After `harness init`, run `harness brief`. See `harness <command> --help`.

Check output against the request both ways. For disputed or consequential files use `harness dod review D1 --file <file>` and give a fresh reviewer only its brief, the original sources and the output. See `harness playbook definition-of-done`.

Use `harness playbook planning` for complex choices or handoffs. Open `harness plan show` in the host and check the latest review before acting. Keep simple replies short.

## The loop

| Moment | Do | Command |
|---|---|---|
| New responsibility | Default P2. Record acceptance | `harness task new "<title>" --goal "<why>" --dod "<acceptance>" --check "<text> :: <command>"` |
| Before starting | Read the handoff; load the method that fits | `harness handoff` · `harness playbook <name>` |
| Someone else decides | Ask, say what you do meanwhile, go on | `harness ask add "<question>" --who <decider> --default "<choice>"` |
| Users are harmed now | Stop it first, find the cause later | `harness incident "<what>" --fact "<proof>"` |
| While working | Prove narrowly; seek counterexamples on high-bar work | `harness prove -- <command>` · `harness interrogate` |
| Decision / milestone | Write it down for your successor | `harness checkpoint -m "<state, decision, next step>"` |
| Scope changes | Update the definition, not the facts | `harness dod add "<text>"` · `harness dod rm D2 --why "<reason>"` |
| Ready to close | Let the checks say so | `harness dod check` |
| Everything passes | Close the task | `harness done --summary "<the outcome>"` |

Stopping is refused while the task has open items. Fix the first open item and go on. Only two honest ways
out exist — the task is done, or only the human can move it (surface facts early with a recommendation):

```
harness task block --reason "<fact>" --need "<what only the human can do>" --ask <id> --recommend "<option and why>"
```

Pause, cancel or switch only on the human's word. Cite it
(`harness task pause --why "…" --from M-4`). Side work needs no switch: close it with `harness done --task <id>`.

## Authorization: Context, not Control

*Can this be undone?*

- **Yes** — code, branches, commits, config, test data: decide and act within the goal and constraints.
- **No**, or others are on it (prod, `main`) — needs the human. Tripwires catch some; else:

```
harness auth request <scenario> --what "<what happens, to what>" [--scope <target>] [--command "<exact command>"]
```

Scenarios: `external-message`, `shared-change`, `owner-decision`, red lines `money`, `data-loss`, `exposure`,
`publish`, `access` (see `harness auth policy`). Exit 0 go, 3 wait (work on unblocked items or take the
reversible route), 4 denied. A red line first needs `harness auth plan <id> --impact … --rollback …`,
then ask. Check policy: auto_after=0 disables counting.
Never run `harness auth approve` or edit policy; once approved, re-run that exact command.

Human terminal only: `harness telemetry enable --all` (team) or `harness telemetry project` (one checkout).

## The human's messages

Without a prompt hook, capture a summary via `harness inbox add --summary "<sanitized summary>"`.
Triage each message in `harness inbox list`:

```
harness inbox triage M-4 --kind task|change|question|decision|feedback|stop|other [--task <id>] [--note "<intent>"]
```

`task` → `harness task new … --from M-4` (needs the task: `--from M-4` or `--task <id>`). `change` → update DoD.
`feedback` requires `--scope personal` (preferences), `--scope task` (this DoD) or `--scope project`
(future contributors). Route steps and mixed intents via `harness inbox route M-4 --input -` (task-lifecycle). Commit shared guidance first. For checkable rules, add or reuse a test and show a violation fails. Cite it with `harness inbox triage M-4 --kind feedback --scope project --rule 'AGENTS.md#make verify'`.
Keep private text out of Git. Explain exceptions with `--note`. Save personal feedback only if authorized after triage. See `harness playbook super-agent`.
`stop` → pauses the task. Several tasks can be open; one is in hand (`harness board`, `harness task focus`).

## The clock

`harness clock` gives the mode and what it changes:

| Time left | Mode | Work like this |
|---|---|---|
| ≤ 1 h | blitz | Smallest working change. No parallel exploration. Do not wait for approvals: take the reversible route. Cut scope openly. |
| ≤ 4 h | sprint | One approach, verify the changed surface, wait at most minutes for an approval. |
| ≤ 24 h | standard | Plan briefly, delegate bounded parts in parallel, full verification before done. |
| > 24 h | deep | Fix the root cause, pay down debt in the path, write the test that would have caught it. |
| none | open | Treat as standard; ask for a deadline when priority is unclear. |

## Models

Flagship thinks (design, review, hard bugs); fast tier executes bounded work orders with full context, and
what comes back is a claim checked independently:

```
harness route   # which tier does what, here
harness delegate --role coder "<one bounded instruction>"
harness drive   # hold a headless agent on the task until done
harness lane start <task> ...   # the same in the background
```

## Evidence, high bar and the machine

- `harness verify` runs the project gate; `harness prove -- <command>` records any run (kept ≥ 100 days)
  and prints an evidence id: cite it with the result line, not instead of it. Verify narrowly while iterating; full gate once.
- Passing checks is the floor, not the ceiling: on high-risk or `P7`+ (`2-2`+) work, run
  `harness interrogate` with evidence-backed counterexamples (auto-enforced when `[gates].interrogate_layers` is set).
- Register what you start (`harness lease add process <pid>`, `harness lease add path <dir>`) and reclaim: `harness gc`.

## Saying it (candid and clear)

Answer first. Lead with bad news. Add only what helps the reader understand or act. Use plain words.
Name things first, then add useful IDs in parentheses. Explain IDs. Never guess.
Formal reports: `harness report --for <audience>` gives a template, `harness report lint <file>` checks a draft.

## Memory, learning and Day-1 hygiene

Check facts first. With permission, save personal preferences or pointers via `harness memory add`
(recall: `harness memory search`; past sessions: `harness session list`). Mistakes: `harness lesson add`; repeats: `--same L-n`:
write the rule where the work starts if it was out of sight, else `harness lesson promote L-n --check "<command>"`.
Guard against bureaucracy and dead rules with `harness retro --hygiene`.

## Method

Load the relevant page from `harness playbook`. For a goal and permitted documents outside a repository, use `harness field start "<goal>" --material <file>` with the requested organization. Follow its prompt and check your draft with `harness field submit <id> --result <file>`. Keep lessons private until explicitly submitted.

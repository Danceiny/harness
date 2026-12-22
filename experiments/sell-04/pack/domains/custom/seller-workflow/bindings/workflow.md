# Binding — Seller workflow steps and commands

The steps in order, with the harness command each one uses. Channel logic (how a demo is
published, who is contacted) is deliberately absent: it lives outside this pack and outside the
Rust core, and needs separate authorization.

| Step | What happens | Command |
|---|---|---|
| 1. Investigate | a problem source exists and is cited | `harness task new` (measure task) |
| 2. Measure | reproduce the problem, record evidence | `harness prove -- <script>` |
| 3. Authorize | the owner grants the offline scope | `harness ask add`, `harness ask send`, `harness ask answer` |
| 4. Draft | demo draft with start, expected output, failure handling, rollback | `harness prove -- sh experiments/sell-04/check_demo_draft.sh demo/demo-draft.md` |
| 5. Simulate | offline scripted trial, kept apart from user validation | `harness prove -- sh experiments/sell-04/trial_simulate.sh demo/demo-draft.md` |
| 6. Decide | continue / change / stop, naming the next task | `harness task new ... --no-focus` |
| 7. Validate | record the record with the validator | `python3 experiments/sell-04/validate_opportunity.py experiments/sell-04/opportunity.json` |

Handoff and resume: every step ends with `harness checkpoint -m "..."` followed by
`harness handoff --check -t <task>`, which fails the step when the handoff is missing, has nothing
recorded since creation, or holds an absolute path or a broken relative link; a second run of
`replay_sell04.sh` checks the handoff of every closed step again, reads the handoff and the
existing tasks, and continues from the first step that is not done, without creating a second task
for a step that already has one.

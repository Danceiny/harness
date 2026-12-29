---
name: planning
title: A plan another engineer can use
load_when: a user requests a plan, or a decision, dependency or handoff could change what to do
---
# A plan another engineer can use

Answer a simple question directly. Fixing the same typo in ten files rarely needs a plan. Changing one condition that affects the next turn often does. Reassess when the two clients behave differently or new evidence changes the decision. If asked only to plan, stay in research and design.

## Start from the decision

Read the request, current code, tests, constraints and accepted decisions. Identify what would change the answer. Ask only about choices you cannot settle from these sources. Use the host's own question UI. Preserve the answer against the task with a concise, non-sensitive note. Leave unobserved facts open.

Give the reader the outcome, the main tradeoff and a link to the current Markdown. Keep investigation notes and failed attempts in the handoff. State scope, affected paths, ordered steps, dependencies, expected effects, tests and rollback where relevant. For every consequential rule, give its source and one example that could prove the implementation wrong.

## Choose the smallest useful form

- A single exception takes a sentence. If only one item remains, an existing verified wait on the current task is sufficient.
- Compare nearby conditions in a table. Keep unrelated variables fixed.

| Open items | Verified waits | Decision |
| --- | --- | --- |
| One | One on the task | Allow |
| Two | The same wait used twice | Continue the uncovered item |

- Use a diagram to follow state across turns. For example, after a list disappears:

```mermaid
flowchart LR
  A[Earlier refusal] --> B{New evidence?}
  B -->|Yes| C[Check its scope]
  B -->|No| D[Continue work]
  C -->|Relevant| E[Allow]
  C -->|Unrelated| D
```

If diagrams are unavailable, give the same rule in text. A disappearance alone changes nothing. Check that later evidence covers the outstanding work. This example assumes a scope check. If the source leaves that undecided, ask instead of inventing it.

For an exception, freeze the adjacent cases from the requirement before drafting. Include the ordinary success path. On save, repeat `--case 'yes=Can one use the task wait?'` and `--case 'no=Can two share a wait?'` with the actual questions. The first reader answers without the key and quotes the draft. If the vote and reading disagree, fix the ambiguity and retest. Keep the key fixed unless the requirement changes.

## Keep one draft

1. Use `harness plan show --json` for the current revision, body and requirements fingerprint. The first save opts this task into formal review. For a new draft pipe only the authored Markdown into `harness plan save --base new --stdin --reason "cross-host decision"`. For later changes pass the observed revision and `--requirements` fingerprint. Keep the generated progress section out of the input.
2. Open the returned path in a native preview or print `harness plan show` in the terminal. Accept edits through the chat or a temporary buffer. Save through the same command. On conflict compare the retained proposal to the latest body. Merge independent edits against that version. Surface incompatible choices before proceeding. Do not directly overwrite the file.
3. Attach the trusted author adapter's recorded run using `--author-evidence` on save. Use `harness plan review --rev REV` outside the hook. An independent model first answers a scenario from the draft alone. A second reading checks that answer and the plan against requirements. Fix findings at their cited locations, then recheck the changed scenarios on the new revision. Stop repeating a failed approach after two unchanged attempts. Never substitute a self-review.
4. Run `harness plan check --json` before implementation, at handoff and after a correction. A draft, missing evidence, changed requirement or broken file calls for repair and renewed review. Keep doing independent research. A review grants no authority to execute or publish.
5. After a decision changes, revise affected steps, diagram, exceptions and tests together. Replace old conclusions with the current decision. Re-run the positive and negative cases. Use the task's acceptance records for progress. Let the next host read the original and show which condition must be checked first.

# Context brief — align with context, not control

Use this when kicking off a multi-seat feature, a cross-team initiative, or a P7–P10 (`2-2`–`4-1`) task so every seat understands the goal, the bar, and its decision boundary without micromanagement.

**Goal (one sentence)** — the observable customer or business outcome when this lands.

**Why now (Context)** — the core problem, the evidence behind it, and what it costs to wait.

**Already decided** — what the owner has settled on this matter, each with its date and where it is written. It is not asked again, and it settles nothing else.

**High-bar criteria (Done beyond minimum pass)** — what proves the root cause is solved at the right standard (include adversarial checks via `harness interrogate` for `system`/`cross_org`/`platform` scope).

- [ ] … `check: <command>`
- [ ] … (independent review / negative probe)

**Non-goals** — what we are deliberately not building or changing right now.

**Autonomy boundary (Context, not Control)**
- **Decide, and say what you chose (reversible):** architecture details inside this module, implementation choices, test data, refactors on touched paths.
- **Escalate with facts, options, and `--recommend` (irreversible or cross-org):** schema/contract breaks, external messages, money/data-loss risks, scope or priority trade-offs.

**Global dependencies & owners** — peer teams or external systems to ask on turn one (`harness ask add`).

**Escalation trigger** — the fact, metric, or root-cause layer (`harness task edit --layer`) that requires stopping and re-aligning.

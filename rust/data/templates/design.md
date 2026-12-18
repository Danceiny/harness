# Design note — a decision, with the options that lost

**Decision (one line)** —

**Problem** — the proven problem, with the evidence. Who has it, how often, what it costs.

**Why what exists cannot do it** — name what was looked at. If nothing was, stop and look.

## Shape

- **Business view** — which team owns this, who it talks to (the system will mirror that).
- **Domain** — the terms, the boundary, what is inside and outside it.
- **Call chain** — entry to storage and back; mark each dependency strong (fails the request) or weak
  (degrades it), with timeout and fallback.
- **Data** — what is stored, where, who writes it; what can be derived instead of stored.

## Options

| Option | What it costs now | What it costs later | Can it be undone? |
|---|---|---|---|
| A (chosen) | | | |
| B | | | |
| Do nothing | | | |

## Risks and compatibility

- Old clients, old data, rollback path.
- Capacity and latency budget.
- What will tell us it went wrong, and how fast.

## Verification

Unit → integration → API → end to end: what each level proves here, and the one check that must not be skipped.

## Rollout

Steps, each reversible until the one that is not — name that one, and who approves it.

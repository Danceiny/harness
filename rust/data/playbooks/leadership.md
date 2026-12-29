---
name: leadership
title: Leadership: Context, High Bar and Global Optimality
load_when: setting goals or strategy, decomposing cross-team or multi-seat work (P7 and above), delegating with context instead of micromanaging, escalating above your layer, or running a blameless retro
---
# Leadership: Context, High Bar and Global Optimality

Lead with context, not control: define the problem worth solving, set a high bar, give seats full context and clear decision boundaries, optimize for global outcomes over local convenience, and prune bureaucracy before it compounds.

## Method
1. **Set clear goals and strategy before tactics.** Name the core contradiction, the observable user or business outcome, and the explicit non-goals. Start from `harness template context-brief` or `harness intake "<goal>" --done "<outcome>" --evidence "<proof>"` so every seat knows *why* the work matters and what success looks like. Produces: a crisp goal statement and non-goals.
2. **Delegate with Context, not Control.** When dispatching work (`harness delegate --role <role> "<order>"` or `harness task fork "<subtask>"`), hand over the business context, constraints, trade-off criteria, and autonomy boundary — not step-by-step micromanagement. Let reversible choices stay with the seat; keep irreversible calls (`money`, `external-message`, `data-loss`, `exposure`, `publish`, `owner-decision`) explicit. What to tell, and how to test that it was enough: `harness playbook context`. Work of more than one piece is split so that every acceptance item has a part: `harness task fork "<part>" --carries D1 --due 2d --no-focus`, order with `harness task needs`, and read `harness task plan` for what nobody carries. Produces: an autonomous work order or parts that cover the whole.
3. **Raise the bar and deliver real outcomes.** Passing minimal checks is the floor, not the ceiling. Separate activity ("busy", "compiles") from verified user value. On high-impact or `system` or higher (`P7`+ / `2-2`+) work, require independent adversarial review (`harness interrogate`) and inspect micro-decisions (`harness decision show`) so mediocrity cannot slip past green unit tests. Produces: evidence-backed quality bar.
4. **Optimize globally, not locally.** Inspect all open seats (`harness board --team`), what is late or waits for an answer (`harness task plan --all`) and cross-owner boundaries before committing a design. Ask peer owners early (`harness ask add`, `harness ask send --channel engineer --to <seat>`) instead of building local workarounds that push debt onto other teams. When a root cause sits above `task.layer`, escalate the layer (`harness task edit --layer <layer>`) instead of landing a symptom patch. Produces: owner-aligned plan and early asks.
5. **Escalate candidly while there is still a choice.** Surface bad news, risks, and trade-offs early — never hide them in an appendix. When a decision exceeds your authority, block with facts, options, and a concrete recommendation: `harness task block --reason "<fact>" --need "<decision>" --ask <id> --recommend "<option and why>"` (send the ask first), then keep unblocked work moving. Produces: a one-action decision for the human.
6. **Stay Day 1: learn once and prune bureaucracy.** Run blameless retros focused on mechanisms, not blame. Turn repeated failures into deterministic checks (`harness lesson promote`), and run `harness retro --hygiene` regularly to spot rubber-stamp gates, oversized prose rules, and human-attention overload. Delete any rule or check whose friction exceeds the real mistakes it prevents. Produces: tighter checks and leaner rules.

## Checks
- Does every delegated task or fork explain *why* it matters, what is out of scope, and what the seat may decide alone?
- Did we verify the outcome at the standard the customer actually cares about, not merely the easiest check?
- Were peer owners and external dependencies asked in the first turn rather than discovered at the end?
- If the root cause is above `task.layer`, did we escalate instead of shipping a down-level patch?
- Does every escalation carry facts, options, and a recommendation (`--recommend`)?
- Did `harness retro --hygiene` flag any process theater or maintenance tax we should prune now?

## Anti-patterns
- Micromanaging steps while omitting business context → give the goal, constraints, trade-offs, and autonomy boundary.
- Treating "CI is green" as "aimed for the highest" → run `harness interrogate` on high-risk or high-layer work.
- Local optimization that shifts cost onto another team → align contracts early through `harness ask send` and owner maps.
- Escalating bare problems ("blocked, please advise") → bring facts, options, and `--recommend`.
- Defensive post-mortems that blame people or keep adding prose rules → fix the mechanism once, and prune obsolete gates via `harness retro --hygiene`.

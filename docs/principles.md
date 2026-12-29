# Operating Principles and Leadership

[简体中文](principles.zh-CN.md)

Culture posters do not change agent or team behavior; mechanisms do. `harness` distills six
operating principles and five leadership principles — strongly influenced by **Context, not Control**
and high-agency engineering cultures such as ByteDance's ByteStyle and Leadership Principles — into
daily habits, on-demand playbooks, and mechanical checks.

Where a principle can be verified mechanically, `harness` enforces or audits it. Where it calls for
judgment, it lives in an on-demand playbook (`harness playbook leadership`, `harness playbook expression`,
`harness playbook long-term`) rather than bloating every prompt.

## The six operating principles

| Principle | What it means in practice | Mechanism in `harness` | Bureaucracy / failure anti-pattern it prevents |
|---|---|---|---|
| **Aim for the highest** (追求极致) | Passing unit tests is the floor, not the ceiling. Solve root causes, raise the quality bar, and escape the gravity of "good enough". | `harness interrogate` (adversarial challenges backed by failing evidence); `[gates] interrogate_layers` auto-enforces adversarial review on high-layer (`P7`–`P10` / `2-2`–`4-1`) tasks; `harness decision show` | Shipping green-CI patches that hide defects or solve symptoms instead of causes |
| **Be grounded and courageous** (务实敢为) | Go straight to facts and user value; act boldly on reversible work without waiting for permission; test hypotheses with real runs. | Reversible actions run silently; `harness prove` / `harness verify` ground claims in command runs; `harness intake` pins goal, done and evidence up front | Endless analysis without execution, or asking permission for reversible code/config changes |
| **Be open and humble** (开放谦逊) | Facts over ego. When corrected, inspect evidence before defending your prior answer; seek counterexamples; learn once into durable checks. | `harness inbox triage M-4 --kind feedback --scope project`, `harness lesson add`, `harness lesson promote`, `harness correct`; blameless `harness template rca` | Rationalizing mistakes, repeating the same correction across sessions, blaming people instead of missing mechanisms |
| **Be candid and clear** (坦诚清晰) | Lead with the conclusion, put bad news on line one, avoid hedging, separate facts from guesses, and escalate with options and a recommendation. | `harness report lint` (pyramid shape + conclusion hedge check), `harness task block --recommend`, `[gates] require_block_recommendation`, honest integration levels | Burying bad news in appendices, vague conclusions ("probably works" / "基本完成"), tossing raw blockers to leaders |
| **Always Day 1** (始终创业) | Stay lean and close to customer value. A harness that only adds rules becomes the bureaucracy it was built to replace. | `harness retro --hygiene` (flags recurring unpromoted lessons, rubber-stamp waivers, human-attention overload, approvals nobody answers, and `AGENTS.md` / DoD bloat); tested character budgets on `contract.md` and `SKILL.md`; files, not a service | Big-company disease: process theater, rubber-stamp gates, ever-growing prompt prose |
| **Champion diversity** (多元兼容) | Use diverse models, roles, and perspectives — independent cross-context verification, multi-audience reports, and constraint-shaped teams rather than one template. | Model tiers (`harness route`, `harness delegate`), multi-seat collaboration (`harness board --team`, `harness ask send --channel engineer`), 8 reader audiences (`harness report --for`) | Echo-chamber self-review, one-size-fits-all org charts, writing engineer jargon for business readers |

## The five leadership principles (Leaders and P7–P10 / 2-2–4-1 seats)

In [Org](org.md), leadership operates on two surfaces: the **human leader** (who sets direction,
taste, and irreversible boundaries) and **high-layer seats** (`system` / `P7` / `2-2` through
`company` / `P10` / `4-1`, who decompose, coordinate, and evolve the system). Both follow five rules
(detailed in `harness playbook leadership`):

1. **Build clear goals and strategy.** Name the core contradiction, the observable customer outcome,
   and explicit non-goals before writing code (`harness template context-brief`, `harness intake`).
2. **Empower through Context, not Control.** Hand seats what is already decided, the constraints, the
   trade-off rules and their autonomy boundaries — never step-by-step micromanagement (`harness delegate`, `harness task fork`).
   Keep reversible choices autonomous and irreversible calls gated by scenario (`harness auth policy`).
   What to tell, and how to see that it was enough: [When to inform, when to control](context.md).
3. **Raise the bar and deliver real outcomes.** Separate activity from verified value. Turn on
   `[gates] interrogate_layers = ["system", "cross_org", "platform"]` (or `["2-2", "3-1", "3-2"]`)
   so high-leverage tasks cannot close without adversarial counterexample verification.
4. **Drive global optimality and candid collaboration.** Coordinate directly with peer owners early
   (`harness ask add`, `harness ask send --channel engineer`, `harness board --team`), escalate the
   ownership layer (`harness task edit --layer`) when the root cause sits above `task.layer`, and
   escalate blockers with options plus `--recommend`.
5. **Keep learning and prune the institution.** Treat every miss and false alarm as RSI input
   (`harness lesson promote`, `harness evolve`), and run `harness retro --hygiene` to remove rules
   whose friction outweighs the mistakes they prevent.

## The anti-bureaucracy invariant

> **If a rule or gate adds more friction than the real mistakes it prevents, tighten it or delete it.**

Adding a check is easy; keeping the system lean over months is hard. Every new check should answer:
which recorded failure does it stop (`harness correct`, `harness evolve replay`), and what prose rule
can be deleted once the check exists? Run `harness retro --hygiene` to audit maintenance tax, waiver
churn, and human-attention overhead on real ledger data.

## Related

- [Org](org.md) — leader vs. seat responsibilities and the company loop
- [Org layers](org-layers.md) — P5–P10 (`1-2`–`4-1`) ownership ladder and escalation
- [Engineering method](methodology.md) — `leadership` and the other on-demand playbooks
- [Economics](economics.md) — session tax, maintenance tax, human attention, and coordination ledgers
- [Configuration](configuration.md) — `[gates] interrogate_layers`, `require_block_recommendation`, `[report] check_hedging`

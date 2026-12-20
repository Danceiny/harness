# Harness economics

harness is not a token-saving slogan. It keeps four cost ledgers, partitioned by **who pays**, so that
mechanisable cost moves into checks, clocks and handoffs, and people keep attention for irreversible
decisions.

## The four ledgers (MECE by who pays)

One question sorts every cost: *whose scarce resource was spent?* Mixing ledgers hides which failure you
are paying for. The four answers are mutually exclusive and cover the whole bill.

| Ledger | Who pays | Boundary (one sentence) | Signals | What pays it down |
|---|---|---|---|---|
| **Session tax** | The running agent session | Tokens, context shape and agent wall time while a model is working a task | Input/output tokens, mean response size, compaction count, flagship vs flash share | Small always-loaded [contract](methodology.md); [tiers and work orders](configuration.md); handoffs; `token-efficiency` playbook; **A3** accounting in 0.3 |
| **Maintenance tax** | Future sessions | Growth of always-on or discoverable harness/repo assets that every later task must carry | Contract character budget (tested); playbook size budgets (tested); growth of project rules and skills | Load method on demand; refuse playbooks that only exhort; a repository-level harness-volume ratchet belongs with the repo that needs it — a large monorepo's harness-budget gate is the precedent, not a harness core feature today |
| **Human attention cost** | The task owner at the desk | What that one human spends *acting on this task* — messaging, reading, approving, correcting — including when nobody else is involved | Human messages and characters; bare "continue" nudges; corrections after a false "done"; time spent babysitting an idle agent; re-reads of a report | Stop gate; evidence-cited claims (**A11**); pyramid reports (**X1**); time modes (**A9**); a budget of decision messages, not status asks |
| **Coordination cost** | Other people or external systems | Calendar time and context ferrying blocked on someone *who is not* the task owner (or on an outside system the owner cannot run alone) | Asks sent early vs found late; open time of asks; board *waiting on others*; serial external blockers (supplier, reviewer, permissions, infra) | Asks first (**A10**); board that separates waiting from work; front desk that dispatches without re-briefing (**A8**) |

### Human attention cost vs coordination cost

| | Human attention cost | Coordination cost |
|---|---|---|
| Payer | The task owner | Another person, team or external system |
| Typical failure | Nudge loops, false "done", unreadably long reports | Late asks, reviewer queue, supplier account, permission grants |
| Can it happen alone? | Yes — one human and one agent | No — needs a second party (or an outside system) |
| Case tell | 23 bare "continue"s; 20 corrections after success claims | Asks found in week three; review on day 18 |

A day of the owner tapping "continue" with no open ask is **human attention cost**, coordination zero.
A week blocked on a supplier account the owner already asked for is **coordination cost**; the owner's
idle calendar that week is not re-booked as attention cost unless they are still messaging and
re-reading. If both happen in one stretch, split the signals: owner messages → attention; ask open
time → coordination. Never double-count the same hour in both ledgers.

**Org return** is not a fifth ledger. It is the outcome when these four costs fall: thinner collaboration,
judgment left for irreversible decisions. Measure return by the drop in the four costs against the
[hotel-benefits benchmark](case-hotel-benefits.md), not as a parallel book that reuses the same numbers.

## Reward, evaluation, solution

The ledgers are the *cost axes*. The optimisation problem needs three more names, kept distinct:

| Name | Question | In harness |
|---|---|---|
| **Reward** | What should a good run *increase*? | Verified closure of everything **within the engineer's reach**, under the time mode and the human decision budget, with external needs already issued as asks — not "the model looked busy" and not "coordination wait went to zero" |
| **Evaluation** | How do you *score* a run after the fact (and at stop)? | Machine-checked Definition of Done + evidence ids, then the four ledger meters against the [case targets](case-hotel-benefits.md#what-two-hours-can-mean) |
| **Solution** | What *artefact* turns a bad policy into a better one? | harness itself: stop gate, DoD, auth scenarios, clock, handoff, tiers/delegate, asks-first, report lint, leases — gates that reshape the agent's policy without replacing the model |

### Reward function

Reward is **not** “minimise all four costs.” Coordination cost that is real (supplier account, reviewer
queue) must stay visible; collapsing it into the two-hour clock would train the agent to pretend.

Write it as a constrained objective:

1. **Primary (must).** Every engineer-reachable DoD item is decided by a check or an attested evidence
   id on the current tree — `harness done` would succeed. Claims without evidence score zero.
2. **Subject to budgets (must not blow).** Wall clock for engineer-reachable work inside the time mode
   (case target: two hours on a learned toolchain); human attention inside the decision budget (case
   target: ≤ five decision messages; waiting for the human counted apart, ≤ fifteen minutes);
   session tax not unbounded (fresh lanes, flash for mechanical work; **A3** will meter this).
3. **Coordination hygiene (must shape, not erase).** Every outside dependency is an **ask already
   sent** with who / what / by when; open ask time is reported beside work time, not hidden inside
   “still working.” Late discovery of an ask is a reward failure even if the owner typed nothing.

Informally:

```text
R = 1[DoD_reachable passed with evidence]
    × 1[wall_clock_reachable ≤ mode budget]
    × 1[human_decision_msgs ≤ budget]
    × 1[every_external_need has a sent ask]
  − λ_s · normalised(session tax)
  − λ_a · normalised(human attention beyond decisions)
  − λ_m · Δ(maintenance tax this task introduced)
```

λ terms are product knobs for 0.3+ metering; today the gates enforce the indicators more than the
weighted penalties. Maintenance tax is usually charged across tasks (ratchet), not inside one reward
spike — still attributed when a task grew the always-on surface without shrinking something else.

### Evaluation function

Evaluation is how you know R was earned. It is **not** the agent's summary and **not** a single
token count.

| Layer | What it checks | Source |
|---|---|---|
| Gate (online) | Stop / `done` / claim citations | DoD items, evidence store, ask records |
| Ledger (online) | Who paid how much on this task | `harness economics` — see [Landed evaluation](#landed-evaluation) |
| Ledger (not yet) | Session tokens/cost; maintenance ratchet | **A3** usage ingest; repo-level harness-volume gate |
| Benchmark (offline) | Same input → comparable score | [Hotel-benefits case](case-hotel-benefits.md): fixed docs + baselines; second run after tools are learned |

A run that burns fewer tokens but fails DoD fails evaluation. A run that waits a week on a sent ask can
still pass the engineer-reachable evaluation; that week is coordination cost on the board, excluded
from the two-hour clock by definition.

### Landed evaluation

```sh
harness economics score              # focused task
harness economics score --task T-…   # one task
harness economics score --layer P7   # every task at one ownership layer, across the engineers here
harness economics score --json       # machine-readable Score (save as a baseline)
harness economics diff --before before.json --after after.json
```

Four **reward indicators** (exit 0 only when all pass; otherwise exit 2, same band as `harness dod check`):

| Indicator | Pass when |
|---|---|
| `dod_ok` | `evaluate(..., run=false)` has no failing items |
| `clock_ok` | reachable wall clock ≤ mode budget (blitz 1h, sprint 4h, standard 24h; deep/open uncapped) |
| `attention_ok` | inbox messages with `kind=decision` on this task ≤ **5** |
| `asks_hygiene_ok` | `asks::gate_problems` is empty (no stale draft; a blocked task has a sent ask) |

**Layer scoreboard (`--layer`).** The task is the row; the ownership layer (P5–P9, `task.layer`) is
the evaluation unit the reward section above calls `R_layer`. `harness economics score --layer system`
reads every task at that layer from the engineers on this machine — read-only, no command run — and
holds the same four indicators for the layer as a whole: `dod_ok` when every task is `done` with no
failing closing item, `clock_ok` when every task's reachable wall clock is inside its mode budget,
`attention_ok` when each task is inside its decision budget, `asks_hygiene_ok` when no task has a
stale draft or a block nobody was asked about. A layer with no task yet does not pass. Session and
maintenance tax stay unmetered here too.

Reachable wall clock (coordination not double-counted):

```text
wall_total      = now_or_closed − created
ask_open_sum    = union of sent-ask open spans (`asks::waiting`)
wall_reachable  = max(0, wall_total − ask_open_sum)
```

Ledger lines today: human attention (messages / decisions / nudges), coordination (draft/asked/answered
+ waiting seconds). **Session tax** and **maintenance tax** print `not metered` — do not invent
numbers. The session brief carries one Economics line for the focused task.

### RSI and evolve: Score as fitness

Economics does not search. The inner loop (`harness evolve`) and an outer RSI host (candidate +
evidence) propose changes; Score / ΔScore decide whether a proposal may be **kept**.

```text
baseline:  harness economics score --json > before.json
…change / replay…
after:     harness economics score --json > after.json
delta:     harness economics diff --before before.json --after after.json
keep:      harness evolve keep <id> … [--baseline before.json]
```

| Gate | When | Rule |
|---|---|---|
| Task hygiene | every `evolve keep` / `rsi adopt` with a task | Refuse if `asks_hygiene_ok` or `attention_ok` fails on that task — do not grow playbooks/checks while asks are stale or the human is over the decision budget |
| ΔScore | `evolve keep --baseline` / `rsi adopt --baseline` | Refuse if any reward indicator went true→false (`reward_regressed`) |
| Measurement | already in evolve | Replay/settle must verify before keep (unchanged) |
| Owner decision | evolve keep + RSI playbook/tool/config | Human still approves; RSI never auto-writes those targets |

`dod_ok` may stay false at keep time: adding a check is how DoD improves. Session/maintenance metering
remains later; outer RSI is landed as [`rsi check|adopt`](rsi-adapter.md) with the same fitness Diff.

The brief line still points at `harness economics` as the topic; the runnable commands are
`economics score` and `economics diff`.

### Solution

The **solution** is the harness operating layer — the set of mechanisms that make high-R policies the
easy path and low-R policies fail closed:

| Failure the case showed | Solution mechanism |
|---|---|
| Agent stops until "continue" | Stop gate; task put down only on the human's word |
| "Done" without proof | DoD + evidence-cited claims (**A11**) |
| One giant session | Handoffs, lanes, flash work orders, small contract |
| Outside needs found late | Asks first (**A10**); board splits waiting vs work |
| Human drowned in status | Inbox triage; pyramid reports; decision-message budget |
| Toolchain re-learned forever | Learn once into tools (**M14**); cuts maintenance tax |

harness is not the reward and not the evaluator of business taste. It is the **solution scaffolding**:
it maximises the chance that whatever model you plug in is scored by Evaluation and shaped toward
Reward. Swap the model; keep R, E and the gates.

## How the hotel-benefits case prices each ledger

The roadmap is judged against [one real feature that took twenty-five days](case-hotel-benefits.md). The
numbers there are the price list; this page only maps them to ledgers.

| Ledger | What the case paid | What two hours under harness means for that ledger |
|---|---|---|
| Session tax | ~7.9 billion input tokens vs ~23 million output (≈340∶1); mean response ~290 k tokens; 236+ compactions; one 593 h session | Fresh context per lane; flagship thinks, flash executes; tokens and cost accounted per task and tier (**A3**, not measured yet) |
| Maintenance tax | 32 checkouts; toolchain re-learned every time; nineteen takeover pastes | One workspace root; learned setup becomes tools once (**M14**); always-loaded text stays small |
| Human attention cost | 159 human messages (61 % under 40 characters); 23 bare "continue" nudges; 20 corrections after a success claim | At most five decision messages; stop gate ends the nudge loop; claims cite evidence; reports pass the pyramid once |
| Coordination cost | Outside asks found in week three; supplier and permission blockers surfaced one by one; first real review on day 18 | Asks sent in the first minutes; waiting time on the board from the start; work remaining counted apart from waiting on others |

The capacity was never missing: ten lanes at a modest rate have enough output tokens in two hours for the
code and tests. Session shape burned session tax; the nudge loop burned human attention. Model quality
was not the scarce resource.

Idle wall clock (76 % with nobody running) is a **split signal**: the fraction spent waiting on an open
ask or an outside party → coordination cost; the fraction spent with the owner still owning an
unblocked thread and tapping continue → human attention cost. The case mixes both; harness must keep
them separate on the board.

## Enforced today, advised today, planned for 0.3

| Concern | Today | Kind | Next mechanism |
|---|---|---|---|
| Contract always loaded | Dozen rules under a tested character budget; playbooks on demand | enforces (size) / advises (content) | Keep the budget; do not grow the always-on surface without shrinking something else — see [Architecture](architecture.md#small-always-loaded-text) |
| Flagship vs flash | Roles → tiers → runners; `harness delegate` with work orders | supports | **A3**: tokens, cost and time per task and tier from what agents report; a budget by time mode beside the clock; in standard and deep mode, mechanical work delegated or waived with a reason — [Design brief](design-brief.md) |
| Time modes | Brief carries mode; depth and wait are guidance | advises | **A9**: hard numbers for lanes, approval wait, verification depth |
| Human babysitting | Stop gate; inbox triage | enforces / supports | Human-message budget visible on the board next to the clock; hard wait budgets by presence |
| Claims of done | Stop gate; evidence ids on claims (**A11**) | enforces | — |
| Waiting on others | Asks as records; board columns (**A10**) | enforces | — |
| Playbook bloat | Size budget and "names a harness command" in the test suite | enforces | — |
| Repository harness volume | Outside harness; project `AGENTS.md` and local gates | — | Optional project ratchet; not part of the 0.3 core |

Do not read "partial" on **A3** as "already metering." Delegation exists; the session-tax ledger that
would sit next to the clock does not yet. The same is true for a counted human-attention budget: the
case defines the target (five decision messages); the board does not yet show the spend.

## What this page is not

Same boundaries as the [design brief](design-brief.md#what-is-not-covered):

- Not a Windows or sandbox story.
- Not a substitute for CI: harness records what ran on this machine; merge policy stays yours.
- Not a claim that coordination cost compresses to zero: supplier account fixes, reviewer queues and
  real orders stay outside the two-hour engineer budget on purpose — they must appear as asks, not as
  surprise week-three waits, and must not be misread as the owner failing to "try harder" (that would
  be confusing coordination cost with human attention cost).

## Where to go next

- [Landed evaluation](#landed-evaluation) — `harness economics` / `--json` / `diff`
- [RSI and evolve](#rsi-and-evolve-score-as-fitness) — ΔScore as keep fitness
- [Command reference](cli.md) — where `economics` sits among the other commands
- [The benchmark case](case-hotel-benefits.md) — the measured 25-day run and the thirteen causes
- [Design brief](design-brief.md) — **A3**, **A9**, **M11**, and the release that turns them into mechanisms
- [Engineering method](methodology.md) — `token-efficiency` and the other playbooks
- [Architecture](architecture.md#small-always-loaded-text) — why the always-loaded contract stays short

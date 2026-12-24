# Harness economics

[简体中文](economics.zh-CN.md)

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
    × 1[wall_clock_reachable ≤ deadline budget]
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
| Ledger (rounds) | Who paid how much in tokens and cost on a round, and what each effective delivery cost | `harness economics round` / `reserve` / `settle` / `reconcile` — [Round budgets](#round-budgets-reserve-settle-reconcile-a3-accounting); maintenance ratchet still not metered |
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
| `dod_ok` | `evaluate(..., run=false)` has no failing items; a closed task keeps the verdict it closed with |
| `clock_ok` | reachable wall clock ≤ deadline budget (`deadline − created`), or uncapped when no deadline is set |
| `attention_ok` | inbox messages with `kind=decision` on this task ≤ **5** |
| `asks_hygiene_ok` | `asks::gate_problems` is empty (no stale draft; a blocked task has a sent ask) |

**Layer scoreboard (`--layer`).** The task is the row; the ownership layer (P5–P10, `task.layer`) is
the evaluation unit the reward section above calls `R_layer`. `harness economics score --layer system`
reads every task at that layer from the engineers on this machine — read-only, no command run — and
holds the same four indicators for the layer as a whole: `dod_ok` when every task is `done` with no
failing closing item, `clock_ok` when every task's reachable wall clock is inside its deadline budget,
`attention_ok` when each task is inside its decision budget, `asks_hygiene_ok` when no task has a
stale draft or a block nobody was asked about. A layer with no task yet does not pass. Session and
maintenance tax stay unmetered here too.

#### Clock rule: the budget is the deadline, not the time left (#271)

```text
budget          = deadline − created        (no deadline: uncapped)
judged_at       = closed | result.at | updated | created, for a closed task; else now
wall_total      = judged_at − created
ask_open_sum    = union of sent-ask open spans, clipped at judged_at (`asks::waiting`)
wall_reachable  = max(0, wall_total − ask_open_sum)
clock_ok        = budget is uncapped or wall_reachable ≤ budget
```

**Which rule, and why.** Two readings were possible: pick a budget from the time mode at creation, or
compare directly with the deadline. The score uses the deadline: the budget is `deadline − created`,
fixed when the task is created. The old rule picked a mode from the *time left* and compared the
*time since creation* with that mode's hours (blitz 1h, sprint 4h, standard 24h); a three-day task in
its last half hour fell into blitz and was compared with 71 hours elapsed, so it scored `clock=FAIL`
while still on time. A budget from the creation-time mode would have fixed that case but left `deep`
uncapped (more than a day: a long task could never fail the clock) and has no cap for a task without
a deadline. The deadline is the time the task was actually given, so reaching it on time or not is a
fact that does not change while the task stays open.

**Closed tasks freeze at their close moment.** A closed task (state `done` or `cancelled`, or a
record carrying `closed`) is judged at `closed` — falling back to `result.at`, then `updated`, then
`created`, for records written before `closed` existed. Every part of the score reads that moment: the wall span
ends there, sent-ask spans are clipped there (an ask answered or withdrawn later does not extend
them), the inbox is replayed up to that moment (decisions and nudges count only when said and triaged
by then; a re-triage afterwards does not change them), and `dod_ok` is the verdict recorded at close.
Re-scoring a closed task later returns the same score.

**Reading a Score.** `Wall` carries `clock_rule` (`deadline`; older scores have
`remaining-mode`), `budget_seconds` (`deadline − created`, null when uncapped), `judged_at` and
`closed`. `mode` is still printed for reference (the probe line the time mode gives at the judged
moment), but it no longer picks the budget.

**Comparability and `economics diff`.** Scores written before this change used `remaining-mode` and
carry no `clock_rule` field; they load as `remaining-mode`. Old scores are only comparable with other
old scores under the old rule, and new scores with new scores. `diff` refuses to mix the two: when
`before` and `after` were scored under different rules, `comparable` is false, `allow_keep` is false
and the reason names both rules — re-score both sides with the current binary and diff again.
`evolve keep --baseline` / `rsi adopt --baseline` use the same gate and inherit that refusal. For
old baselines, the delta line still prints the old `remaining-mode` label; there is no silent
upgrade.

Ledger lines today: human attention (messages / decisions / nudges), coordination (draft/asked/answered
+ waiting seconds). **Session tax** is metered per round by the [round budget ledger](#round-budgets-reserve-settle-reconcile-a3-accounting),
not by `economics score`; the score's session-tax line still prints `not metered (A3)` and maintenance
tax prints `not metered (ratchet)` — do not invent numbers. The session brief carries one Economics
line for the focused task.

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
| ΔScore | `evolve keep --baseline` / `rsi adopt --baseline` | Refuse if any reward indicator went true→false (`reward_regressed`), or if the two scores were taken under different clock rules (`comparable: false`) |
| Measurement | already in evolve | Replay/settle must verify before keep (unchanged) |
| Owner decision | evolve keep + RSI playbook/tool/config | Human still approves; RSI never auto-writes those targets |

`dod_ok` may stay false at keep time: adding a check is how DoD improves. Session/maintenance metering
remains later; outer RSI is landed as [`rsi check|adopt`](rsi-adapter.md) with the same fitness Diff.

The brief line still points at `harness economics` as the topic; the runnable commands are
`economics score` and `economics diff`.

### Round budgets: reserve, settle, reconcile (A3 accounting)

Session tax was named and not metered. A **round** meters it: an experiment round with an absolute
token cap and cost ceiling, split 50/10/40 across the roadmap's three pools, kept as plain files under
`<engineer home>/rounds/<round id>/` (no daemon, no network). `harness economics round --id <id>
--tokens <n> --cost <usd>` starts one; a round started with `--uncapped` is replay-only and can never
dispatch.

```sh
harness economics round --id round-1 --tokens 200000 --cost 2.00
harness economics reserve --round round-1 --call c1 --run rsi-run-1 --candidate cand-1 --model sonnet --session rsi --tokens 40000
# ... dispatch the model call ...
harness economics settle --round round-1 --call c1 --input 40000 --output 4000 --cache-read 5000 --attempt 1 --event-id e1
harness economics round --id round-1 --effective rsi-run-1:cand-1
harness economics reconcile --round round-1
```

**Every model call is recorded once**: run, candidate, mainline, model, input/output tokens, cache
read/write tokens and the pricing version it was priced under. `calls.jsonl` is append-only; a call's
state is folded from it. `call_id` is the dedupe key — retries share one `call_id`, a repeated
`event_id` is a duplicate, and when a retry or a second event reaches a settled call the larger figure
stands and the difference is a recorded finding. One call is charged once.

**Reserve before, settle after.** `economics reserve` writes an upper bound of tokens and cost
against the cap and the session's share; concurrent calls see each other's holds before either
settles. Dispatch is refused (exit 2, nothing written) when the cap or the session's share cannot
hold the reservation (`over_budget`), when the model has no price in the round's pricing
(`unknown_price`), when the call is already held or settled (`already_reserved` / `already_settled`),
when a call's usage or cost is unknown (`unknown_usage`), or when the round is replay-only. Holds
live in the ledger, so a restart — a new process folding the same round — sees every hold the dead
process left and cannot dispatch past the cap; its holds can still be settled or released.
`economics release` gives a hold back unused; `economics settle --usage-unknown` records a call that
ran without a known usage, and `economics void` drops an unknown call's hold once it is written off.

**Unknown is a line of its own.** A call with no usage, `"usage": null`, or a model with no price is
listed under `Unknown`, holds its reserved upper bound against the cap, blocks further dispatch until
a late usage event completes it or it is voided, and is never counted as zero in tokens or cost.

**Actual and estimated are kept apart.** A settlement is `actual` when the provider reported the
cost (`--actual-cost` / `actual_cost_micro`) and `estimate` when usage was priced from the round's
`pricing.json` (micro-USD per million tokens by model, including cache read/write). A round names its
pricing version; the built-in list is only a placeholder.

**50/10/40 settlement.** Each session's cap is its share of the round's cap: `rsi` 50 %, `seller`
10 % (Storyteller & Seller), `org` 40 % (Organization & Ecosystem). Each settled call is charged once
to the session it names. The reconciliation lists per session and per delivery (`run:candidate`, or
`mainline:run` for a mainline change) the tokens, actual cost, estimated cost, and the **cost per
effective delivery** — only deliveries marked effective (`round --id <id> --effective <delivery>`)
count — and names the **zero-delivery** cases: deliveries that spent with no effective delivery,
with their spend. With no effective delivery, cost per delivery is `n/a`, never a division by zero.
A delivery is marked effective once: marking it again writes nothing. `harness worker deliver`
marks its delivery key in the worker's round itself ([worker record](worker-record.md#commands)),
so a scheduler that books a delivery in the worker record has booked it here too, and one that
also runs `round --effective` still counts it once.

**Offline replay.** `economics reconcile --round <id> --offline --events <file|json|->` replays raw
usage events (JSON array, object or JSON Lines) over the round's cap and pricing: dedupes retries and
repeated events, keeps unknown apart, and writes nothing and dispatches nothing. It works on an
uncapped round too, which is the only way an uncapped round reconciles.

A sample with retries, duplicate events and unknown usage lives in `rust/src/economics/ledger/tests.rs`
(`offline_replay_dedupes_retries_and_duplicates_lists_unknown_apart_and_writes_nothing`), the
reserve/settle/restart order in the other tests of that module, and the 50/10/40 example settlement
with actual vs estimated, cost per effective delivery and zero delivery in
`the_50_10_40_example_settlement_separates_actual_from_estimated_and_lists_zero_delivery`.

### Metering an agent session into a round

Nobody has to type `settle` for a Claude Code or Codex session. Bind the session to a round in the
environment it starts from, and the hooks harness already installs reserve each turn and settle each
model call from what the tool itself records:

```sh
harness economics round --id round-2 --tokens 2000000 --cost 20 --pricing pricing.json
export HARNESS_ROUND=round-2 HARNESS_ROUND_POOL=rsi   # HARNESS_ROUND_RUN names the run (default claude-<session id>)
claude                                                # each turn: reserved at the prompt, settled at Stop
codex                                                 # or: reserved at the prompt, settled per model request
harness economics reconcile --round round-2
```

A session that names no round is not metered and nothing is written. A session under a tool whose
usage harness cannot read is refused at its prompt rather than spent unmetered.

**Source, under Claude Code.** Every hook event names the session transcript (`transcript_path`). Each assistant
entry carries the API response's `message.id`, `model` and `usage` (`input_tokens`, `output_tokens`,
`cache_read_input_tokens`, `cache_creation_input_tokens`), written by Claude Code from the API's
reply. That is the cheapest reliable record: nothing to wrap, nothing estimated, and a message id
that stays the same when the session is resumed. Each message is one call, `claude:<message id>`,
charged to `HARNESS_ROUND_POOL` under the run's name. Entries stamped before the round was created
are not charged to it; Claude Code's own error notices (`<synthetic>`) are not model calls.

**Before a turn** (the prompt hook): what the transcript already holds is settled, then a turn hold
of `HARNESS_ROUND_TURN_TOKENS` tokens (default 200 000), priced at the dearest rate in the round's
pricing, is reserved. If the round cannot hold it — over the cap or the pool's share, a call of
unknown usage outstanding, a replay-only round, no pool named — the prompt is refused with the
reason, and no model call is made. Claude Code has no hook before each API call, so the turn is the
finest point at which spending can be refused; a turn that outspends its hold is still recorded.

**After a turn** (Stop, SessionEnd): each new message is settled with its model and tokens, priced
from the round's pricing, and the turn hold is released (kept while the stop gate keeps the turn
going). A message whose usage cannot be read is settled as unknown, holds the turn bound — never zero
— and blocks the next turn until it is voided (`harness economics void`). A call that takes the round
past its cap is recorded all the same; the next prompt is refused.

**Dedupe.** A message written over several lines is one call. The settlement's event id carries
the figure, so the same usage seen again — the hook fired twice, a resumed session that repeats its
history in a new transcript, a lost read cursor — writes nothing; a larger figure for the same message
is folded in, billed once. A cursor per transcript (`sources.json` in the round) spares re-reading.

**Pricing.** Claude Code writes full model ids (`claude-sonnet-4-5-20250929`); the built-in
pricing names only `opus`, `sonnet`, `haiku`, and no name is guessed. Start the round with a pricing
that names the ids, or every call is settled with an unknown cost and blocks the next turn.

**Source, under Codex.** Codex reports usage on a hook instead of in a file, and more finely: its
`PostModelRequest` hook fires once per model request with the provider's own figures — `token_usage`
(`input_tokens`, which counts `cached_input_tokens` too, plus `cache_write_input_tokens` and
`output_tokens`), `response_id`, `model`, `request_id` and `attempt_number`. `harness integrate
codex` wires it as a seventh hook; it returns at once when the session names no round. Each request
is one call, `codex:<response id>` (or `codex:<request id>#<attempt>` when the provider named no
response), so a retry and a model fallback are the separate calls they are, and compaction — which
spends as well — is recorded with `kind` on the call. Settling happens as each request ends, so by
the time the turn stops there is nothing left to read: Stop only gives the turn hold back. A Codex
request that was cancelled or failed carries no `token_usage`; it is settled as unknown, never as
zero, which blocks the next turn until it is voided. That is the cost of not inventing a number.

A sampling hook cannot refuse anything — Codex treats a model-request hook's output as diagnostic —
so the prompt is still where a turn is refused, the same as under Claude Code.

**Subagents.** A task agent's calls spend the same budget, and harness charges them to the round of
the session that spawned it, as calls of their own, marked in the ledger with the agent that made
them (`made by subagent <agent> of this session`). There is no child round: neither tool gives a
subagent a budget, a cap or a session id of its own, so a round under it would be an invention.
Claude Code writes a subagent's messages into the same transcript marked `isSidechain: true`, each
with its own `message.id`; Codex names the agent on the request itself (`agent_id`, `agent_type`).
Dedupe is by the provider's id either way, so a subagent's usage is counted once and never twice
with its parent's.

**Integration level.** Tested against synthetic fixtures written in the shape each tool really
records — a Claude Code transcript, a Codex `PostModelRequest` event
(`rust/src/economics/meter/fixtures/`, tests in `rust/src/economics/meter/tests.rs`: duplicate
events, a resumed session, unknown usage, a subagent's calls counted once, a session with no round,
over-cap refusal, through the real hook entry point). **Not verified:** a live session of either
tool. The Codex shape is taken from Codex's published hook contract
(`codex-rs/hooks/src/events/model_request.rs`, `codex-rs/protocol/src/protocol.rs`), not from a
Codex run; the Claude Code shape from a 2.1.42 transcript on the author's machine. Treat Codex
metering as built to the contract until you have seen it settle on your own machine — and trust the
Codex hooks in `/hooks` after integrating, or the hook never runs.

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
| Flagship vs flash | Roles → tiers → runners; `harness delegate` with work orders; round budget caps with reserve/settle (A3) | supports / enforces (rounds) | **A3**: tokens, cost and time per task and tier from what agents report; a budget by time mode beside the clock; in standard and deep mode, mechanical work delegated or waived with a reason — [Design brief](design-brief.md) |
| Time modes | Brief carries mode; depth and wait are guidance | advises | **A9**: hard numbers for lanes, approval wait, verification depth |
| Human babysitting | Stop gate; inbox triage | enforces / supports | Human-message budget visible on the board next to the clock; hard wait budgets by presence |
| Claims of done | Stop gate; evidence ids on claims (**A11**) | enforces | — |
| Waiting on others | Asks as records; board columns (**A10**) | enforces | — |
| Playbook bloat | Size budget and "names a harness command" in the test suite | enforces | — |
| Repository harness volume | Outside harness; project `AGENTS.md` and local gates | — | Optional project ratchet; not part of the 0.3 core |

Do not read "partial" on **A3** as "automatic metering." A round's token and cost ledger exists and
enforces caps when a host calls `economics reserve` before a model call and `economics settle` after
it, and a Claude Code or Codex session bound to a round (`HARNESS_ROUND`) is reserved per turn and
settled per call from what the tool records — a subagent's calls with it; ordinary sessions, and
other agent tools, are not metered. The score's session-tax line stays
`not metered (A3)`. The same is true for a counted human-attention budget: the case defines the target
(five decision messages); the board does not yet show the spend.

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
- [Round budgets](#round-budgets-reserve-settle-reconcile-a3-accounting) — `round` · `reserve` · `settle` · `release` · `void` · `reconcile`
- [Metering an agent session](#metering-an-agent-session-into-a-round) — `HARNESS_ROUND`, settled from what Claude Code or Codex records
- [RSI and evolve](#rsi-and-evolve-score-as-fitness) — ΔScore as keep fitness
- [Command reference](cli.md) — where `economics` sits among the other commands
- [The benchmark case](case-hotel-benefits.md) — the measured 25-day run and the thirteen causes
- [Design brief](design-brief.md) — **A3**, **A9**, **M11**, and the release that turns them into mechanisms
- [Engineering method](methodology.md) — `token-efficiency` and the other playbooks
- [Architecture](architecture.md#small-always-loaded-text) — why the always-loaded contract stays short

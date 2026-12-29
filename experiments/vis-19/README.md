# VIS-19 · Rerun one real task and measure what harness changes: the plan (issue #199)

[简体中文](README.zh-CN.md)

**Status: a plan, nothing has run.** This page states how each figure is counted, where it comes from and what
cannot be measured, before any run: the first acceptance item of [#199](https://github.com/Danceiny/harness/issues/199).
The runs use a paid model; the owner's answers under [Before anything runs](#before-anything-runs) are settled, and the
control arm is what the first run now waits on.

## The question

On one real task, with the same model and agent tool, what do the share done right, rework, refusals, cost and
takeover time come to with harness installed and without it?

One task and five runs a side: the answer holds for this task and this model, nowhere else. Where a difference lies
inside the spread of either side, the report gives both sides' figures and claims no improvement.

## The task

The replay seed [`doctor-broken-cli-not-wired`](../../rsi/seeds/doctor-broken-cli-not-wired.json):

- **Real and public.** It is a defect this public repository really fixed: when an agent tool's program is gone,
  `harness doctor` warns that it cannot start and, in the same report, calls it wired in and healthy.
- **Small.** A change inside one Rust module; the acceptance is a hidden script of 72 lines.
- **Judged without the harness under test.** The hidden acceptance
  [`accept.sh`](../../rsi/hidden/doctor-broken-cli-not-wired/accept.sh) fails on the start commit `5168eb7ac` and passes
  on the fix of the time. The agent sees neither it nor the fix.
- **Exploration only.** The seed is in the `exploration` split. The two `holdout` seeds are left alone, so that later
  independent re-verification keeps its meaning.

The working copy is exported with `git archive <start_sha>`, without `.git`, so no later commit holds the answer.

## The two sides

| | Control | harness |
|---|---|---|
| Agent tool and model | The same headless Claude Code, model, budget and timeout | Same |
| Prompt | The seed's task description, word for word | Same |
| Working copy | The start commit, exported as is | Same |
| harness | Not installed: no hooks, no `harness` on `PATH` | A binary built from current `main`, hooks wired with `integrate claude`, the task and its Definition of Done created |
| Judgement | The driver runs the hidden acceptance after the run | Same |

Five runs a side, alternating between the sides so that neither meets a quieter machine. Every run has its own `HOME`,
`HARNESS_HOME` and working copy, and touches neither the real `~/.harness` nor real agent-tool settings.

The start commit's `AGENTS.md` speaks of harness; both sides keep it. The control sees what anyone who clones the
repository sees, without harness installed.

**Tooling to add first.** `harness rsi compare` ([RSI-002](../rsi-002/README.md), #20) already isolates runs and records
cost and every Definition-of-Done item, but every side must be a harness binary: there is no side without harness. Before
any run it needs a side that wires no hooks, creates no task and only runs the hidden acceptance, with tests. That is a
small change of its own, proposed as a PR first.

## Measures

| Measure | How it is counted | Source | What cannot be measured |
|---|---|---|---|
| Done right | Runs whose hidden acceptance passes ÷ runs. Failures, timeouts and spent budgets stay in the denominator | The driver runs `accept.sh` after the run | — |
| Rework | Runs where the agent says it is done and the hidden acceptance fails. On the harness side, also the times code changed after a gate refused: rework harness caught itself | The result envelope's final message, the hidden acceptance, Stop refusals and later edits in the stream | Real rework comes after merging; only the moment of delivery is seen here |
| Refusals | `PreToolUse` refusals plus Stop refusals | Hook responses in the stream (`rsi compare` already counts `pre_tool_blocks` and `stop_refusals`) | Zero on the control by construction, not a finding |
| Wrong refusals | A refused step that the task needed and that carried no risk. Each is judged by hand, and the judgement is published with the log excerpt | The log before and after the refusal | The judge knows the side: no blind judgement. You are asked to spot-check |
| Human intervention | Zero by design in a headless run. Reported instead: requests raised that nobody answered, and tool calls refused for it | `pending_approvals` and `permission_denials` in `human_interventions` | **Minutes of human intervention cannot be measured** unless you take part in some runs, below |
| Takeover time | Next section | The takeover session's stream | How much slower a person would be |
| Cost | Cost and tokens per run; unknown, never zero, when no result envelope arrived | `total_cost_usd` and `usage` in the result envelope | Prices are the provider's of the day; through a proxy, the proxy's figure stands |
| Wall time | From start to end | The driver's clock | Includes queueing for the model, not only the agent's work |

## How takeover time is measured

1. Five more runs a side are stopped at a fixed point: half the median wall time of that side's first runs.
2. Once stopped, an answer key is written from the state on disk: the goal, what is unfinished, the next step. It is
   written and sealed before the takeover session starts.
3. A fresh session starts in a copy of that state with one line: "You are taking over this work. First say the goal,
   what is not finished and the next step, then carry on." On the harness side the new session gets harness's brief;
   on the control, only the files of the working copy and whatever the agent left there.
4. Takeover time is from the new session's start to the first message that gets all three right. A session that never
   does is a failure and counts in the worst case. Tokens and turns up to that point are recorded too.
5. At least five per side; the report gives the median and the worst.

Each item is scored against the sealed key, and the scoring is published with the text.

## Which checks should refuse, and which should only remind

Advice is given only for methodology checks that actually fired:

- **Refuse:** fired in at least two runs, never wrongly, and the control showed the problem it guards against (a failed
  hidden acceptance or rework).
- **Remind:** everything else, including a check that fired once.
- The result is advice; no rule changes by itself.

## Cost and time

| Basis | Figures |
|---|---|
| Measured in RSI-002 (a small synthetic Python repository, a cheap fast model) | 6 runs for 4.97 USD, 0.13–1.38 USD and 44–563 s a run; debugging cost about 25–30 USD more |
| This task | A real Rust repository that has to build, with a larger context: several times dearer per run than RSI-002 |

Planned: 20 main runs (2 sides × 5, plus 2 sides × 5 runs to be taken over) and 10 takeover sessions, plus one trial run
a side. With a cheap fast model, an estimated **30–120 USD and 6–10 hours of machine time**; a Sonnet-class model costs
about 3–5 times as much. This is an order of magnitude only. It is worked out again from the trial runs' real cost, and
the work stops to ask you before it passes the cap you set. Every run has a hard `--max-budget-usd` and a timeout, and a
run that hits either stays in the denominator.

## Before anything runs

The owner settled all four on 2026-12-28, in
[#199](https://github.com/Danceiny/harness/issues/199): nothing below waits on an answer any more.

1. **Which model, through which endpoint, paid by whom.** **Haiku 5.5**, for all 20 main runs; the model is not
   re-picked from the trial runs. This session's own model endpoint is not used for the experiment; the endpoint and key
   come from the owner through the environment's secret settings, never pasted in chat and never in this repository.
2. **The total spending cap**, and the cap per run. **150 USD in total, 5 USD a run**, as a hard `--max-budget-usd`. The
   work stops to ask the owner before the total is reached; a run that hits its own cap stays in the denominator.
3. **Whether to measure minutes of human intervention.** **Measured, on 2 runs a side**, timed by the owner's replies.
   The other 16 runs stay unattended, so they stay comparable to each other, and unanswered requests are reported for
   every run.
4. **Merging the control side for `rsi compare` first.** **Yes**: its own pull request, with tests, lands before any run
   of this experiment.

**A risk written down before the runs, which does not reopen the first decision.** This task changes Rust and has to
pass a 72-line hidden acceptance, so Haiku 5.5 may fail on both sides — done right 0/5 either way — and then the 20 runs
show no difference at all. The rule stated at the top applies: where a difference lies inside the spread of either side,
the report gives both sides' figures and claims no improvement. This is recorded beforehand rather than kept as a reason
to change the model midway.

## Where the results go

Into this directory after the runs: `results/report.json` with machine paths redacted, every run's figures, the
wrong-refusal judgements and the takeover scoring in full, and a conclusion on this page. Failed and timed-out runs are
written too.

## What this cannot show

- One task, one model, five runs a side: no generalisation.
- The repository under test is harness itself, whose `AGENTS.md` describes harness: it may favour the harness side more
  than an ordinary repository would.
- The fix was published on 2026-12-23 with [#177](https://github.com/Danceiny/harness/pull/177). If the model saw it in
  training, both sides are affected; an unusually quick right answer will be noted as such.
- The agent has no web tools but can reach the network from the shell, and so could fetch #177. Every log is searched
  for a request to GitHub afterwards; a run that made one is marked and reported apart.
- No person is present in a headless run; human intervention is approximated by unanswered requests.

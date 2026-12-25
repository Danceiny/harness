# The benchmark case: a hotel-benefits feature that took twenty-five days

[简体中文](case-hotel-benefits.zh-CN.md)

The roadmap is judged against one real task. Over about four weeks in late 2026 a single requirement —
let travellers filter hotels by amenities and book rates that carry negotiated benefits, across ten
repositories in three languages — was developed with two coding agents under one person's supervision.
It is not finished. The owner's expectation for the same task under harness is **two hours**. This page
records what happened, measured from the records rather than remembered, and what each finding asks of
harness. Names, internal addresses and repository names are left out on purpose. How the same numbers
price [session tax, maintenance tax, human attention cost and coordination cost](economics.md) is
on the economics page.

## What was asked, and what "done" meant

The whole requirement, as first typed to the first agent, was one sentence: *create a task and push the
development and testing of this requirement until all of it is complete; the final, complete test
report is what counts.* A link to a wiki page stood for the specification: a product document, a
business document, a supplier document and a copy-and-tracking table. All four were snapshotted on day
one, so the task can be replayed offline.

"Done" was a document a person reads — not a check a machine runs. That single fact shapes most of what
follows.

## What happened, in numbers

| Measure | Value | How it was measured |
|---|---|---|
| Wall clock | 593 h (24.7 days) | first message to last record in the main session |
| Agent actually running | 140.5 h in the main session (23.7 %); about 66 h more in the second tool | union of turn intervals in the session records |
| Nobody running | 452.9 h (76.3 %) | the rest |
| Human messages | 159 (72 in one tool, 87 in the other) | typed prompts, harness injections excluded |
| … of which corrections | 33 (21 %) | classified by hand, with the agent message each follows |
| … corrections right after a success claim | 20 | the agent said done, fixed, published — and was wrong |
| … under 40 characters | 97 (61 %) | mostly "continue" |
| Bare "continue" nudges | 23 in the main session alone | |
| Input tokens | about 7.9 billion | per-response usage records, de-duplicated |
| Output tokens | about 23 million | the same |
| Context compactions | 236 or more | compaction records |
| Mean model response | 77 s, carrying about 290 k tokens | responses and usage in the main session |
| First working version of every backend service | day 1, five to seven hours after the first message | first commit per repository |
| All backend and console merge requests submitted | day 4 | |
| Versions of the test report | about 82 | archived and dated report files |
| Defects in the ledger | 63 | the defect ledger |
| Merge-request review discussions | 26, arriving on day 18 | the first real review |
| Checkouts of the same repositories for one feature | 32 | directories under the delivery folder |
| Merge requests merged at the end | 0 of 18 | the final handoff |

The code was not the problem. **The first version of everything existed within a day. The other
twenty-three days went to verification, environments and waiting.**

## Why it took twenty-five days — and what harness does about each

Each row is a cause the records show, the evidence for it, and the mechanism that removes it. Where the
mechanism is new — something the original brief did not name — the row says so.

| # | Cause | What the records show | Mechanism | Release |
|---|---|---|---|---|
| 1 | **Nobody pushed.** The agent finished a turn and stopped until a person said "continue". | 76 % of the wall clock no agent was running; 23 bare nudges, 49 status asks; "open parallel sessions in the other tool" was re-issued fourteen times over four days | The stop gate: a task is put down only on the human's word; blocked work asks once and takes the route that can be undone (A2, A9) | 0.1, made hard in 0.3 |
| 2 | **One giant session carried the whole task.** | one session of 593 h with 54 compactions; 7.9 billion input tokens for 23 million output (340 : 1); 77 s per response; six quota stops; the work changed tools four times by hand, once as a 48 000-character paste | State belongs to the engineer, never to the tool: task-granular handoffs in the engineer home, bounded work orders, a fresh context per lane, the flagship thinking and a fast tier executing, tokens and cost accounted per task (A3, A5, A8; the machine/engineer model) | 0.2, 0.3 |
| 3 | **"Done" was a document.** | about 82 versions of one test report, 25 of them in a single day; every version read by a person | A Definition of Done set at creation and checked by machine; the report is a projection of the task record and its evidence, written once at each stop (A1, X1) | 0.1, 0.3 |
| 4 | **The agent said "done" when it was not.** | 20 corrections follow a success claim: "you did none of it", "two days and zero output", "I gave comments on every item — this one still has none" | A claim in a final message cites an evidence id — command, output, exit code, commit — produced by a recorded run; the stop gate refuses a claim without one | 0.3 (new: A11) |
| 5 | **What others had to do was found late and waited for in series.** | a supplier endpoint without a route was raised on day 2, escalated on day 17 and still open on day 25; the supplier-side cause of "no benefits on any rate" was an account setting a colleague fixed on day 24; permissions, a protected branch and reviewer rights surfaced one by one; the cross-team list was written on day 17 | **External asks first.** At task creation the engineer lists everything the Definition of Done needs from someone else, records each as an ask and sends it in the first minutes; the board separates *waiting on others* from *work remaining*; time is reported in both columns | 0.3 (new: A10) |
| 6 | **Verification replaced progress.** | six "look up from the detail" corrections; thousands of synthetic checks — 434 cases, 48, 276, 130 — while the one real check (an order that carries benefits) stayed impossible; the same filter matrix re-run five times | Verification depth chosen by risk × time and capped in minutes; a repeated check or a long branch forces a checkpoint — goal, where this route stands, the others; an item that cannot be verified is reported blocked with its ask, never substituted (M2, M3) | 0.4 |
| 7 | **Defects between repositories were found end to end, late.** | the gateway dropped two fields; a wrong parent path; two services turned a supplier error into an empty success; a schema numbered differently on each side; about 23 of the 63 defects were catchable before the merge request; the first review came on day 18 and half its comments were real fixes | Contract first: the interface and its fixtures land before any consumer; every hop carries a pass-through test; a task that touches a request path needs a call-chain record; an independent review inside the task (M6, M8, M9) | 0.4 |
| 8 | **Results were trusted before proving where they came from.** | eight queries all returned the same short list of hotels — from the default environment, not the one under test; a deployment to the wrong data centre; a service falling back to the default cluster; nine days of routing loops | A verification record names the environment and the exact commit running there; a probe that cannot prove it hit the intended environment is not evidence (H2) | 0.3 |
| 9 | **Scope arrived in pieces, and a premise went unchecked.** | a filter redesigned on day 17; a search-history feature added on day 22; a design alignment on day 23; the front end not started until asked on day 16; the headline filter removed on day 25 because only sixteen hotels would ever match it | A coverage matrix at creation — every requirement row maps to an item; a scope change is a recorded decision with its impact and a re-ranking; a data-dependent feature states the premise and checks it first (A1, M1, M3) | 0.4 |
| 10 | **State was scattered.** | 32 checkouts; the main clones 8 to 129 commits behind their own branches; one 580 commits ahead and unpushed; nineteen takeover handoffs | One task, one workspace root, one clone per repository, every checkout a lease that is reclaimed; the handoff is a file the next agent reads, whatever the tool (A5, A7, H3) | 0.3 |
| 11 | **Approval went both ways.** | sixteen serial approvals of individual patches in one tool — and, in the other, the agent added two supplier calls to the most critical path unasked and was corrected three times: *you do not add or remove calls on this path on your own* | Reversible actions never asked; irreversible ones by scenario, remembered; **and a new scenario**: changing what a core request path depends on is the human's decision (H4–H6) | 0.3 (new: H7) |
| 12 | **The report was unreadable.** | "do not use a bare interface number, I understand none of it"; a 220 kB test report; a 16 kB handoff | Pyramid at every stop, judged for its reader (X1, X2) | 0.3 |
| 13 | **The toolchain was re-learned every time.** | a compiler version that does not fit the test framework; link-name flags; a build of an old RPC compiler from source; module-metadata repair scripts; a clone rate limit | **Learned once, then harness generates and maintains the tools.** What a repository needs is written as a manifest in the repository — toolchains and versions, steps in order, with checks and time limits — and from it harness generates `setup`, `check`, `build`, `test` and `deploy` as scripts that run the same way for every agent, person and machine, plus the same knowledge as skills for what needs judgment. A fix met during a task is learned into the tool with the failing and the passing run as its reason: never a note | 0.2 (detect), 0.3 (new: M14) |

Four of these rows are new requirements the brief did not have: external asks first (A10), claims that
cite evidence (A11), a core-path change as an authorization scenario (H7), and the environment named in
every record (H2, strengthened). A fifth came from the owner's reading of row 13: remembering is not
enough — harness has to generate and maintain the tools itself, first as skills, then as
applications (M14).

## What two hours can mean

Nothing an engineer does compresses a supplier's account fix, an infrastructure team's routing, a
reviewer's queue or a QA team's real order. Two hours is therefore the target for everything **within
the engineer's reach**, and the benchmark says exactly what that is:

- **Input.** The one-sentence request, the four source documents as snapshotted on day one, and the
  baseline commit of each repository. The same input every time, so the result can be compared.
- **Start.** The task is created. **Finish.** All of this holds:
  1. every repository is committed and pushed, and its own verification command passed — with an
     evidence id;
  2. every hop of the call chain has a pass-through test against the shared fixtures;
  3. every merge request is open, described from the task record;
  4. every requirement row maps to a Definition-of-Done item;
  5. everything the work needs from someone else is an ask that has been **sent**, with who, what and
     by when;
  6. the report is generated from the record and the evidence, once.
- **Human budget.** At most five decision messages (the request, at most one batch of answers, the
  final confirmation); time spent waiting for the human counted separately, fifteen minutes at most.
- **Clock.** Wall clock. Time waiting on others is not counted — but it is on the board from the first
  ten minutes, not discovered in the third week.
- **Outside the two hours, on purpose.** Deploying and routing a test environment, the supplier's
  account configuration, permission grants, review and merge, a real order. These are the asks.

**A first run on a group of repositories will not make two hours**: learning how each of ten
repositories builds, tests and deploys is paid once — and written down as tools, so that it is paid
once only. The second run is the measurement, and it is deterministic.

A sanity check on the arithmetic: the feature is roughly 320 files and 14 000 lines as the local clones
stand, the remote branches carry more. Ten lanes at a modest fifty output tokens a second have about
3.6 million tokens between them in two hours — several times what the code and its tests need, if no
lane carries a 290 000-token history around with it. The capacity is there; the session shape is what
wasted it.

## How it is measured

- Wall clock from task creation to the last Definition-of-Done item, from the engineer's journal.
- Human messages and characters, from the inbox.
- Tokens and cost per task and per tier, from what the agents report (A3).
- Rework: corrections after a success claim, and changes to a file after it first passed its gate.
- Waiting on others: the asks' open time, reported next to the working time.

The corpus to replay it — the four source documents and the repository baselines — exists on the
owner's machine; it is not part of this repository.

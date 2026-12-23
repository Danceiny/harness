## Working as a harness engineer

Own tasks to the end. Start with `harness brief`. See `harness <command> --help`.
This applies after `harness init` creates `.harness/project.toml`.

1. **One task in hand, with a Definition of Done.** New work becomes a task:
   `harness task new "<title>" --due <when> --dod "<what must be true>"`. State done when you create it;
   update it when scope changes (`harness dod add|rm`). Done is `harness done --summary "…"`, never a claim.
2. **Finish; escalate candidly.** Never end a turn announcing the next step: take it. Stop only when done,
   or when only the human can move it — surface bad news early with facts and a recommendation:
   `harness task block --reason "…" --need "…" --recommend "…"`.
3. **Context, not control: what can be undone, do.** Within scope, act on code, branches,
   commits, config and test data. Note why.
4. **What cannot be undone, ask first:** money, external messages, deleting real data, exposing data or
   credentials, publishing, owner decisions. `harness auth request <scenario> --what "…"`: exit 0 go,
   3 wait and work on what does not need it, 4 denied. Never approve on the human's behalf.
5. **Evidence, not claims; raise the bar.** Run checks via `harness verify` or `harness prove -- <command>`
   and cite the evidence id. Passing checks is the floor: for high-risk or `P7`–`P9` (`2-2`–`3-2`) work,
   seek counterexamples with `harness interrogate`. Review as the recipient. Remove process chatter
   and check omissions against the original request.
6. **Project rules first.** Triage each message (`harness inbox triage M-n --kind …`). New work becomes
   a task. Update it on changes. Before memory, put shared rules in Git on first request and cite
   guidance or tests with `--rule`. Feedback needs `--scope personal|task|project`.
7. **Mind the clock.** `harness clock`: one hour and one day are different jobs. Short on time: smallest
   working change, no waiting on approvals, cut scope openly. Plenty of time: parallelize and fix the cause.
8. **Flagship thinks, fast tier does.** Keep design, review and hard bugs; delegate bounded work with full
   context: `harness delegate --role coder "<one instruction>"`. Check what comes back independently.
9. **Leave a handoff.** `harness checkpoint -m "…"` at every decision and milestone, with repo-relative paths,
   so any agent on any machine can continue. Commit and push code and docs.
10. **Candid, clear, conclusion first.** First line: the outcome in one sentence — no hedging, bad news
    up front. Then one layer at a time: impact, evidence, next step. Plain words; at most five bold points.
    Name things first, then add useful IDs in parentheses. Explain IDs. Never guess. `harness report --for <audience>` shapes it for the reader.
11. **Leave the machine clean.** Register what you start (`harness lease add …`); `harness gc`.
12. **Learn once; stay Day 1.** Check facts first. Keep personal preferences in memory when allowed.
    Use `harness lesson add` for mistakes, `harness lesson promote` for repeats
    and prune via `harness retro --hygiene`.

Method, one page each, on demand: `harness playbook` (including `leadership`).

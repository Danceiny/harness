---
name: test-report
title: Test reports for release and defect handoff
load_when: writing or reviewing a test report, recommending release, or handing a defect to the next engineer
---
# Test reports for release and defect handoff

## Author one report from evidence
1. **Route.** Run guide on one reader question. If unclear, ask which journey and outcome
   to verify. Use only matching scenarios. Treat suggested sources as hypotheses. Map
   them to the project's service catalog, read-only tools and runbooks.
2. **Draft.** Run init on the same journey. Split independent paths into cases with
   stable IDs. Write TOML first. Use `harness template test-report` for the human outline.
   The fictional `harness report test example` shows shape only. Never copy its facts.
3. **Trace.** Start at the deployed revision and route. Follow one business key and
   time window to the last confirmed effect. Code alone cannot prove a run. For each
   case name required_infra up front. In cases.infra record system, kind, record ID,
   timestamp with zone, finding and direct URL in investigation order. Arrows show
   inspection order only. Never invent provider URLs.
4. **Repair.** Validate after every edit. Follow subject, evidence and repair. Keep
   required checks and failures intact. After two attempts without progress, name
   the exact gap and owner. Warn early when needed.
5. **Review.** Preview HTML. Check the first screen, long labels and evidence access
   as the recipient. Set reviewed only after the checklist passes. Validate again.
6. **Deliver.** Pass the final source_sha256 from validation. Deliver checks that input
   before replacing a generated .html or .md. On failure, never present an older file
   as current. Keep the receipt and dated snapshot. Update one stable report, linking
   the prior round and highlighting changes in scope, risk and recommendation.

```sh
harness report test guide "RPC callback ledger"
harness report test init "RPC callback ledger" > candidate.toml
# Fill in observed facts. Preview only, even if the draft exits 2.
harness report test html candidate.toml > draft.html
harness report test validate candidate.toml
harness report test deliver candidate.toml review.html "$source_sha256"
```

## Choose the visual and its evidence
Use coverage and blockers first. Combine rows across boundaries. Redact secrets and
personal data. Links are checked offline for shape only.

| Scenario | Visual and required observations |
|---|---|
| UI | Steps and expected vs actual, real screenshot or recording, client and role. |
| HTTP / RPC | Request vs response, gateway and service path, LogID and trace span links. |
| Queue / job | Timeline from message or trigger through consumer execution record to result. Include retries and dead letters. |
| Data | Before/after records for the same key. Correlate cache, database, ledger and reconciliation. |
| Performance | Same load, duration and baseline vs observation. Link scoped metrics. |
| Partner | Pair redacted exchange with partner ID, timestamp and ticket. |

Check CI, runtime, config revision and feature cohort when they affect the outcome.
For absence, show where and when you searched. For missing proof name the reason,
substitute, owner and recovery. For intermittent failures keep original evidence,
trigger path, initial frequency and separate retries. Stable reproduction is optional.
A clean retry cannot prove a fix.

## Decide in three steps
1. Count each planned case once on this build. PASS meets the expectation, FAIL contradicts
   it, BLOCKED names an obstacle, NOT RUN awaits execution, N/A cites an agreed exclusion.
   Split results by journey. Trace every required criterion to evidence from the tested
   environment. Report untested paths separately from observed damage.
2. Assess each scope against its agreed exit criteria. Any confirmed required failure
   means **unmet**, even with blocked cases. Otherwise missing required proof means
   **undetermined**. Only complete required proof means **met**. Never infer this from
   a pass percentage. Preserve unknowns alongside failures.
3. Recommend release, limited release, delay or stop. Name the affected users, alternatives,
   costs and what would change the advice. Limited release needs demonstrated isolation
   including existing data and background work. The release owner decides. Record their
   decision separately when known.

## Report quality gate
Add a separate report-quality item to the Definition of Done for manually created tasks.
For report intake the item is drafted automatically. Record the review against the snapshot
before attesting it. A failing product can have an accepted report.

- [ ] A first-time reader can identify scope, verdict, recommendation and material changes.
- [ ] Counts reconcile. Each required criterion links to matching proof or an explicit gap.
- [ ] A replacement engineer can understand each defect, retrace the steps, open the
      relevant evidence and start investigating without contacting the author.
- [ ] Each blocker names an owner or dispatch route, next action, retest condition and review trigger.

If any check fails, keep the report open. For urgent risk, warn immediately with observed
facts, unknowns, containment advice and missing proof. A warning never completes handoff.

## Example review
Reject “99% green, conditionally passed, see logs.” It hides which guarantee remains unknown.
Prefer “Refund now arrived on time. 99 passed, one blocked. Exit undetermined because duplicate
delivery is untested. Keep release on hold. Payments will replay the callback when the fixture
returns. Reassess after the ledger shows exactly one refund.” Link the actual run and ledger
in the defect detail before signing off.

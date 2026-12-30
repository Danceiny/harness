---
name: test-report
title: Test reports for release and defect handoff
load_when: writing or reviewing a test report, recommending release, or handing a defect to the next engineer
---
# Test reports for release and defect handoff

## Agent authoring loop

Start from one reader decision. Use `harness template test-report` for the human outline.
Write in the readers' language. Keep one stable
report for everyone. Before replacing a reviewed round, freeze its build, results, evidence
references and decisions in a dated snapshot. Link it from the new round. Compare against
that named round. Flag changed scope and stale evidence before comparing counts.

1. **Route the question.** Run guide on a concrete journey. If it returns clarify, inspect
   the acceptance criteria or ask which user outcome matters. Choose only the matching
   scenarios. Treat suggested systems as hypotheses. Map them to the local service catalog,
   configured read-only tools and runbooks. Do not guess company URLs or upload evidence.
2. **Draft the smallest candidate.** Use init with the same journey. Read just the selected
   fields and one shape example per boundary. Use stable case IDs. Split independent paths.
   Write a candidate before rendering. Use fresh observations only. Do not edit the HTML.
3. **Gather evidence by claim.** Start from the actual version and request in the tested
   environment. Follow one correlation ID to the last confirmed effect. Record each
   source, operation, clock and direct record in investigation order. Stop at the first
   unavailable boundary and give the recovery action. A code path alone proves no run.
4. **Repair only diagnosed gaps.** Validate on every edit. Inspect subject, evidence and
   repair. Keep the scope, failed cases and required sources intact. After two attempts
   without progress on the same missing evidence, stop and report the exact blocker.
5. **Review the candidate.** Open the draft. The first screen must explain the decision.
   Check that a new engineer can find the first divergent step and open the right record.
   Check long labels and thin screens. Confirm links as the recipient before setting
   reviewed. Validate again. Keep the source digest. Do not change it after this point.
6. **Deliver the checked version.** Deliver rechecks the file before writing. Compare the
   source digest with the accepted one. A nonzero exit leaves any previous output in
   place. Never present that stale file as this round. Attach the receipt to the quality
   item. Neither a structural pass nor a delivery receipt authorizes release.

```sh
harness report test guide "RPC callback ledger"
harness report test init "RPC callback ledger" > candidate.toml
# Fill the selected fields with observed facts. Preserve the prior round.
harness report test validate candidate.toml
harness report test html candidate.toml > draft.html
# Review, then save source_sha256 from this validation in the shell variable below.
harness report test validate candidate.toml
harness report test deliver candidate.toml review.html "$source_sha256"
```

Use a new filename for each round. `harness report test example` prints a fictional fixture.
Check, render and html give previews. Validate and deliver reject the example.org evidence.
Use `harness report test render candidate.toml` for a Markdown draft. A draft may be open
(exit 2). Only deliver to a .md or .html output. Link shape is checked offline.

## Choose the smallest useful visual
| Reader question | View | Evidence rule |
|---|---|---|
| What still blocks release? | Coverage matrix and blocker table first | Keep the denominator and untested cases visible |
| Where did the request diverge? | Request/response comparison and linked service path | Label every hop with the actual system, record and observation |
| Did a retry cause duplicate effects? | Observation timeline and before/after business records | Keep attempts and outcomes separate |
| Did performance change? | Baseline versus measured result under matched load | Never invent a trend from two unrelated windows |
| What did a person see? | Expected vs actual with direct capture | Preserve the entry action and surrounding UI |

## Connect the systems behind a case
Name the sources needed to prove the claim in required_infra before collecting evidence.
For each observation add a cases.infra table in investigation order. Record the system,
record ID, timestamp with zone, finding and direct URL from the actual company tool.
A required source without a matching row in that case leaves the report open.
Old reports without a list remain readable. No provider credentials or network are needed.

| Question | Where to look | What to link |
|---|---|---|
| What ran and who reached it? | CI, deployment, gateway, mesh, identity | Build, live revision, route, cohort and role decision |
| What configuration was effective? | Configuration centre, feature flags, cache | Consumed revision, evaluated flag and cache hit or miss |
| Where did the request stop? | Service logs, APM, external provider | LogID, trace span, outbound request and partner receipt |
| Did background work finish? | Broker, scheduler, workers | Message ID, consumer attempt, retry or dead letter and job result |
| Did the business effect occur? | Database, ledger, reconciliation | Redacted before/after query and correlated transaction |
| How large is the impact? | Metrics, alerts, issue tracker | Scoped time window, baseline, affected series and owner ticket |

A trace with no second callback cannot prove idempotency. Arrows show inspection order only.
Distinguish a missing event from a missing source. Use HTML for expandable detail.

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

## Evidence by scenario
Combine rows when the defect crosses boundaries. Use real captures. Redact secrets and
personal data while retaining safe correlation IDs. Check links as the intended reader.
Keep the ID next to a deep link scoped to the actual event, environment and time window.

| Scenario | Required observations and direct entry points |
|---|---|
| UI | Readable screenshot with the discrepancy marked, or recording of the interaction. Include surrounding state and related request. |
| HTTP / RPC | Endpoint or service and method, redacted request and response, LogID or Trace link to that call. |
| Queue / scheduled task | Trigger, message or run ID, execution record, consumer logs and resulting state. A successful enqueue alone proves no downstream effect. |
| Data / cross-service | Before and after records, expected invariant, correlated timeline and trace links across the failing boundary. |
| Performance | Load, duration, baseline, observed metric and a time-scoped dashboard or run link. |
| Third party | Redacted exchange, partner request ID, timestamp and accessible tracking record. |

If an event is absent, show where and when you searched and the last observed event.
For missing or inaccessible proof name the reason, substitute, owner and recovery step.
An intermittent failure can qualify with the original traceable evidence, trigger path,
initial frequency and separate retry results. Stable reproduction is optional. A clean
retry does not prove a fix.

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

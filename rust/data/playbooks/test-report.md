---
name: test-report
title: Test reports for release and defect handoff
load_when: writing or reviewing a test report, recommending release, or handing a defect to the next engineer
---
# Test reports for release and defect handoff

Start with `harness template test-report`. Write in the readers' language. Keep one stable
report for everyone. Before replacing a reviewed round, freeze its build, results, evidence
references and decisions in a dated snapshot. Link it from the new round. Compare against
that named round. Flag changed scope and stale evidence before comparing counts.

## Run the structured checks
Use a new filename for each round. Keep an open draft separate from the reviewed report.

```sh
harness report test init > round-1.toml
# Fill in the facts and check recipient access before setting reviewed to true.
harness report test check round-1.toml
harness report test render round-1.toml > draft.md
harness report test html round-1.toml > review.html
# Separate fictional example for learning the fields.
harness report test example > demo.toml
```

Check, render and html return 2 for an incomplete handoff. Render still prints the open
draft for early warning. Invalid TOML or unreadable input is an error. Zero means the
report passed structural checks, **never permission to release**. A documented failure
can pass. The tool checks link shape offline. Only the reviewer can confirm the target,
access and content. Keep the signed review and snapshot with the quality item.
For later rounds fill in previous and changes. The tool reads only the named file.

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

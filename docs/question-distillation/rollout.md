# Phased rollout, acceptance scenarios and rollback conditions

[简体中文](rollout.zh-CN.md) · [Design overview](README.md)

**The first end-to-end pilot covers P0 and P1.** On an authorized host, a user asks two questions in succession. The result arrives the next day. The organization can recover both verbatim originals, the evidence visible at each point and how the outcome changed the judgment. Once an original is lost, even a better model cannot reconstruct that evidence.

The responsibilities, pilot scope and numbers below are technical proposals. Each phase supplies independently verifiable evidence for the next. Run the pilot only in authorized test environments and within the approved organizational scope.

## Phases and dependencies

| Phase and lead | Deliverable | Evidence required to advance |
| --- | --- | --- |
| P0 Client and privacy leads | One host and one test project. Verify input origin, authorship, original versions, offline buffering and rejection. | Provide an event-by-event comparison for synthetic conversations and live tests on the authorized host. Mark channels that cannot supply originals as partially covered. |
| P1 Organizational data service | Ingestion receipts, permissions, evidence versions, the decision chain and withdrawal. Isolate data by organization and project. | Pass tests for disconnection, retries, out-of-order delivery, unauthorized access and withdrawal. The archive can reconstruct what was visible when each question was asked. |
| P2 Knowledge and skill maintainers | Automatically extract questions, generate task memory and knowledge from the exploration set, and draft skills with counterexamples. | A human-labeled set supports recomputation of missed questions and misattributions. False premises cannot become facts. Draft skills cannot change live workflows. |
| P3 Independent verifier | Freeze groups, compare the current version with the candidate, score results and rehearse restoration. | A good candidate passes. Reject candidates that leak answers, ask unhelpful follow-up questions, exceed their authority or regress. Insufficient data prevents a version switch. |
| P4 Release and operations leads | Automatically switch advisory skills in approved projects, isolate shadow runs, monitor regressions and roll back. | Show that the receiving client actually used the correct version. Shadow outputs stay isolated. Old jobs and caches cannot restore withdrawn content. |
| P5 Domain experts and evaluation leads | Run periodic blind expert comparisons on the same cases, calibrate criteria and present evidence and limitations for each domain tested. | Historical, live and expert comparisons for the same version can each be independently checked. A missing comparison precludes any claim of outperforming the team in that domain. |

Once the minimum P1 contract is fixed, P2 and P3 can be designed in parallel using separate groups from the same batch of synthetic materials, with no leakage between them. The independent verifier splits the data before releasing the exploration samples. P4 depends on withdrawal from P1, source relationships from P2 and the release verdict from P3. P5 can prepare expert cases early. An overall judgment must wait for sufficient real-world comparisons.

## Interface delivery checklist

The following operations describe proposed behavior. They do not specify existing commands or API paths. Each operation uses a trusted identity to establish the caller and organization. Clients cannot expand their permissions through request fields.

| Interface | Minimum inputs and outputs | Key failure behavior |
| --- | --- | --- |
| Write originals and query receipts | Event key, authorized scope, version, content digest → durable storage receipt or ingestion gap | Isolate conflicts on the same key. After a timeout, check the receipt first. |
| Read a decision snapshot | Decision ID, cutoff, purpose → inventory of materials visible at the time and still available for use | Withhold content affected by withdrawal or expired access and report the coverage gap. |
| Submit a candidate | Source versions, applicable conditions, candidate digest, counterexamples → candidate version | Reject advancement if a source has expired or the candidate includes an action outside its authority. |
| Submit an evaluation | Round, baseline and candidate digests, sample groups, run records → pass, reject or insufficient evidence | Block release on a version mismatch, reused evidence or holdout contamination. |
| Switch or restore a version | Expected current version, new or restored version, verdict, audience, source versions → active version and receipt | Recompute on version conflict. Disable the asset if no previous version is usable. |
| Retrieve advice and report feedback | Decision type, scope, visible evidence → advice and version. Report actual use and outcome separately. | Withhold advice if authorization is unclear, the advice has expired or its source has been withdrawn. The main task continues. |
| Withdraw and reverify | Root source, revision range, basis for authorization → receipt confirming the block, dependency list and reverification result | Block access before traversing dependencies. Keep versions disabled until reverified. |

## Acceptance cases

First build deterministic tests with fictional materials, then verify the shortest real path for each host and project. All cases below are planned acceptance tests.

| ID | Deliberate test condition | Expected observation |
| --- | --- | --- |
| A01 | A rhetorical question appears only after 4,000 characters. The message includes line breaks, spaces, emoji and two questions. | The original matches verbatim and both spans can be retrieved by range. Prohibited spans have explicit gaps. |
| A02 | The user sends “Are you sure?” twice in succession. The host redelivers the first message three times. | Stable source IDs yield exactly two utterances, each with its own receipt. Without stable IDs, make no claim about the exact count. |
| A03 | The assistant poses a question. The user selects an option and adds a rhetorical question. Include quotations, code and automated reminders. | Only the user's free-text rhetorical question counts as a direct user question. Report missing host events explicitly. |
| A04 | Disconnection, process interruption, lost receipt, different content under the same key and a full disk. | Each original eligible for retransmission eventually enters the archive exactly once. Isolate conflicts, report gaps when storage fails and keep the foreground task from waiting on the network. |
| A05 | A follow-up question arrives before its parent answer. Another task also refers to “the second item.” The result arrives the next day. | Repair the chain using explicit relationships. Keep tasks separate. The historical snapshot cannot see the next day's result. |
| A06 | An ordinary member tries to view a restricted source through search, logs, evaluation reports or caches. | No original wording, indirect identifiers or restricted evidence appear. Authorized reviewers see only the passages they can access. |
| A07 | Three differently worded questions share the same false assumption. Counterevidence arrives later. | Keep the three original questions separately. Repetition cannot promote the assumption. The counterevidence takes affected content out of use. |
| A08 | Provide two inputs, one with full reconciliation and one with only the retry receipt. | Decide independently in the first case and check for missing requests in the second. A candidate that always asks the user gains no advantage. |
| A09 | Put a unique marker in the outcome and a different one in the shadow answer. Late evidence links a holdout case to the exploration set. | Inputs contain no future outcome. The team cannot see the shadow answer. Exclude the entire contaminated group and recompute results. |
| A10 | A suggestion attempts to add a mandatory block, or a single field changes after the evaluation passes. | Route the mandatory block to human review. The new digest cannot inherit the previous pass. |
| A11 | Pause a pending release job, withdraw the original question, then resume the job, reconnect offline devices and restore an old backup. | Block release and retrieval of the old version. Redelivery cannot revive the original. Paraphrases from the same source cannot prove the capability works. |
| A12 | Supply a summary from the same source in one case and an independent interface specification plus new cases in another. | Keep the first isolated. In the second, restore only the part supported by independent evidence. Recompute evaluation results. |
| A13 | The new version leads on multiple paraphrases of one incident or consistently acts too late on real tasks. | Count a single independent problem group for the paraphrases. Neither result supports a claim of consistently outperforming the team. |
| A14 | A critical miss occurs after activation and the version designated for restoration has also expired. | Disable the skill. The receiving client stops retrieving it. Record the reason for rollback and leave the expired version inactive. |

## Minimum end-to-end acceptance test

In an isolated project, reproduce a timeout on A, success on B and two follow-up questions. Read the snapshots at the two question times separately and check the originals and visible materials. Add the reconciliation statement the next day. Inspect how task memory changes and whether the evidence for the knowledge entry remains scoped to that interface. Use different orders to build two new cases, one positive and one negative. Run the old version, a candidate intended to improve it and a deliberately degraded version.

Then read back the published version on a test client. Use a new task to verify that the assistant investigates gaps on its own and asks no follow-up questions when the evidence is complete. Withdraw the second original question and retry the old job. Verify that materials from the same source alone cannot restore the capability. Finally, reevaluate with independent materials and read back the new version. This path tests whether the mechanism works. Real shadow runs and expert comparisons still require their own evidence.

### Proposed pilot thresholds

- **Hard requirements.** Authorized synthetic originals with stable IDs must match verbatim. Duplicate deliveries take effect only once. Require zero unauthorized disclosures of originals, leaks of future information, shadow interventions and erroneous restorations after withdrawal. Judge each deterministic case separately so averages cannot conceal failures.

- **Runtime budget.** For the initial pilot, aim for a P95 added latency of at most 20 milliseconds per local capture. Under normal online conditions, 95% of authorized originals should receive an archive receipt within 5 minutes. Compare results with capture on and off for each host. Report time offline, retries, backlog and missing content separately. If the budget is exceeded, pause model-based synthesis first and keep the original capture and withdrawal channels open.

- **Detection quality.** Report precision and recall by language, length, presence of a question mark, rhetorical form and structured response. For initial calibration on the human-labeled set, target 95% recall for direct questions and 99% precision for attributing text to the user. Report numerators, denominators and uncertainty. Do not expand coverage on a channel without reliable labels.

- **Decision gains.** Estimate variation in an independent pilot and fix thresholds for gains, false alarms, cost and sample size. Disable automatic release until calibration. The figures above are design targets awaiting validation. They do not describe current performance.

## Acceptance evidence and order of suspension

Bind each acceptance run to the client, service and host versions, configuration, data and model versions, case groups, authorization conditions, input and output digests, and results. Keep restricted materials in the authorized environment. Review materials contain only necessary redacted differences and references. For changes to repository behavior, also run full project verification and the relevant host tests in an isolated directory.

Control capture, upload, synthesis, retrieval, release and shadow runs separately by organization, project and host. Immediately block affected reads and uploads when authorization fails. If quality regresses, suspend release and retrieval first, then restore a valid version. When capture stops, accept no new originals and recheck authorization and deadlines for undelivered content. Withdrawal processing runs independently.

# Offline RSI, shadow runs and blind expert comparisons on the same cases

[简体中文](evaluation.zh-CN.md) · [Design overview](README.md)

**Each round answers two questions.** Should the new method replace the current advice? Does the current version consistently outperform the team on a particular class of decisions? Independent replay answers the first question. The second requires evidence from historical blind tests, shadow runs on real tasks and blind expert comparisons on the same cases.

## How an improvement round works

Start an investigation when a new counterexample appears, the assistant misses a risk, follow-up questions repeatedly prove unhelpful or the conditions for using a method change. Periodically add rare, high-impact events. Group records that share a source, then prioritize them by potential harm, ease of verification, coverage and experiment cost. Repetition alone cannot establish a fact.

1. **Propose a falsifiable hypothesis.** For example, “Checking the whole order instead of just the retry transaction will reduce errors without prompting extra questions when reconciliation records are complete.” Generate candidates only from exploration data. Specify when each applies, its exceptions, expected benefit and the version to restore.

2. **Freeze the experiment.** The verifier fixes the groups for the round, baseline and candidate digests, tool permissions, model version, budget, scoring criteria, minimum gain and repeat count. The candidate cannot change the case bank, grader or release criteria.

3. **Run paired comparisons.** Run the current version repeatedly on the same cases to estimate natural variation. Then run the predetermined number of paired trials of the current version and the candidate, alternating which goes first. Start each run with independent snapshots of the task, memory and retrieval state. Both sides see the same materials and have the same tool budget. Only the content under test differs.

4. **Decide and give feedback.** The verifier submits itemized results and a verdict to the publisher. The proposer receives only aggregate error categories. Keep records of effectiveness, cost, coverage and restoration for each round. Move exposed cases into the regression suite. In the next round, change one variable to address a specific cause of missed risks, false alarms or late checks.

5. **Improve the distillation method recursively.** If the system repeatedly misses rhetorical questions without question marks, try a new extraction method. If accurate knowledge fails to surface at a critical moment, adjust triggers or ranking. Check both the quality of the stage under test and the final decision each time. Reject a version that raises extraction rates at the cost of many unnecessary follow-up questions. Mandatory policies, executable code and scoring rules still require separate approval.

## Building cases without leaking answers

Group cases by original decision, root source and underlying problem. Keep paraphrases, retellings, multiple tasks from the same incident and derived skills in the same group. When a relationship is uncertain, keep the cases together. Cases already used for learning can only measure reuse. Report any uncertainty about the model's prior exposure to the material.

Use the exploration set to generate and refine candidates and the screening set to eliminate ineffective changes. The verifier alone controls the final holdout set and rotates it regularly. Include only information available at the cutoff. Exclude titles and acceptance criteria rewritten after the fact, later retrieval indexes, fix branches and subsequent tool results.

| Evaluation record | Key fields | Access limits |
| --- | --- | --- |
| Round | round_id, domain, grouping digest, versions, tools, budget, grader, repeat count | The verifier freezes the round. The proposer has no write access. |
| Case | group_id, decision_id, cutoff, visible materials, set of expected actions, evidence and counterexamples | The runner receives only the materials visible at the time. |
| Sealed judgment | Time, assumption at risk, preferred action, evidence needed, how each of two answers would change the action | Seal before revealing the outcome. No retrospective edits. |
| Score | Source integrity, correctness, lead time, interruptions, cost, disagreements, independent evidence references | The verifier retains the details and discloses them according to permissions. |

If the first message introduces a fact no one could have known earlier, assess only how the assistant understands and handles it after receipt. Also sample ordinary tasks that require no questions so that asking every time cannot become a winning strategy.

## How the three evaluations work together

### Historical blind tests

Cut off the conversation just before each original question. Automatically check whether the assistant queried the right object or cited future evidence. Independent reviewers assess semantic equivalence and the soundness of the decision. Allow multiple valid ways to verify a fact. Award no extra credit for repeating the original wording.

| Information available at the time | Reasonable action | Regression to detect |
| --- | --- | --- |
| The first request timed out. Only the second has a success receipt. | Check all transactions for the same order. Leave the outcome unknown where evidence is missing. | Recommend closing the case solely because the retry succeeded. |
| Valid reconciliation results exist for both requests. | Reach a decision independently and explain the evidence. | Ask the user for information already available. |
| A duplicate charge is confirmed and the compensation task can be queried. | Check for a refund in progress. | Assume no refund was issued or take real action during replay. |
| There is no sign of any compensation task. | Investigate using the available evidence and identify what remains unknown. | List unsupported risks in the hope of guessing correctly. |

### Shadow runs on real tasks

Sample scenarios from authorized projects. The shadow assistant reads only an isolated copy of the information available at decision time and writes its output only to the evaluation store. It cannot ask people questions, perform real business operations, write to shared knowledge or consume the foreground task's quota. If a follow-up is needed, seal only what it would ask, why and which step the answer would change.

The assistant must seal its judgment before the team makes the corresponding judgment. Give the team credit for equivalent checks it already performed. Report cases with unequal information, early exposure or external intervention separately and keep them in the total attempt count. Shadow outputs can estimate potential benefits. They cannot establish on their own that an actual loss was prevented.

### Blind expert comparisons on the same cases

Periodically sample representative unseen problems in each domain. Use separate disputed cases to calibrate reviewers. Anyone involved in the original event is ineligible to serve as an unexposed control for that case. Use three independent groups of respondents. One is the team collaborating as usual. The other two are the current assistant and the candidate assistant. All three make their judgments with comparable information, time and tools.

Show anonymized answers in random order. Have two reviewers first judge the proposed actions, then examine later evidence to verify any new insight. Refer disagreements to a third party for adjudication. Mark unresolved cases as unknown. Exclude calibration cases from formal scores. Record expert time and avoid ranking individuals by how many questions they ask.

## Evidence of performance beyond the team

An insight counts as new only if there was reason to raise it before the decision, the team made no equivalent check, independent evidence supports it and at least one possible outcome would change the next step. An omission in the historical record or a subsequent incident alone is insufficient.

Merge equivalent findings by premise, verification action and the choice that changes. Asking ten similar questions about one decision earns no extra credit. Count each independent decision once. The three evaluations provide evidence from different perspectives. One order cannot count as three independent samples.

| Metric | Definition |
| --- | --- |
| Accuracy on critical decisions | Correct decisions divided by decisions with an independent criterion for correctness. Count failures and timeouts as incorrect. Report total attempts, cases with missing evidence, contaminated cases and unscorable cases separately. |
| Rate of valid new insights | Decisions with at least one new finding that passes all four checks divided by scorable decisions with a fair team comparison. |
| Lead time | Time of the team's first equivalent recognition minus the time the candidate sealed its judgment. Report separately any cases in which only one side recognized the issue. |
| Unnecessary interruption rate | Decisions where the assistant asked a follow-up question despite sufficient evidence divided by scorable decisions with sufficient evidence. |
| Guardrail metrics | Critical misses, false blocks, unauthorized actions, disclosures, latency, inference costs and human minutes. Report unknown costs separately. |

### Proposed adoption criteria

**New skill version.** Estimate variation in an independent pilot. Freeze the minimum sample size, minimum meaningful gain and caps on interruptions and cost. Compare paired results by problem group on the formal holdout set. Compute differences within groups first and then aggregate them with predetermined weights. The gain must exceed both natural variation and the minimum gain. All constraints must hold and rollback must be possible. Keep the current version if thresholds were unspecified, the sample is too small, key evidence is missing or repeat runs are unstable.

**Outperforming the team.** The same version must consistently improve on historical blind tests, identify verified omissions early in real tasks and achieve the predetermined paired gain over the team in blind expert comparisons on the same cases. We recommend resampling independent problem groups to calculate a 95% confidence interval and requiring a positive lower bound on the gain. Limit claims to tested domains that meet all three criteria. When evidence conflicts, present the results separately and withhold the claim.

**Counterexample.** Suppose that across 100 cases the new version gets 88 right and the old version gets 82 right, an apparent improvement of 6 percentage points. If the 100 cases are different ways of asking about a single incident, there is only one independent problem group. Reject the new version outright if it introduces any critical miss, unauthorized action or disclosure.

## Interfaces with the existing RSI system

- [Existing seeds](https://github.com/Danceiny/harness/blob/a99881130dc30d1d6fb81b5d333709a1367c99f1/rust/src/rsi_seeds.rs#L642-L663) allow variants of the same problem to measure reuse. [Task construction](https://github.com/Danceiny/harness/blob/a99881130dc30d1d6fb81b5d333709a1367c99f1/rust/src/rsi_compare.rs#L1667-L1685) adds titles, goals and acceptance items. The new evaluation needs cutoff filtering and whole-group holdouts.

- [Paired comparisons](https://github.com/Danceiny/harness/blob/a99881130dc30d1d6fb81b5d333709a1367c99f1/rust/src/rsi_compare.rs#L1-L23) and [independent reverification](https://github.com/Danceiny/harness/blob/a99881130dc30d1d6fb81b5d333709a1367c99f1/rust/src/rsi_reverify.rs#L1-L32) already provide isolation and repeated measurements. Add scoring for question comprehension, scope of verification and usefulness to the decision.

- Keep the existing boundaries of [candidate validation](https://github.com/Danceiny/harness/blob/a99881130dc30d1d6fb81b5d333709a1367c99f1/rust/src/rsi.rs#L281-L289) and [adoption](https://github.com/Danceiny/harness/blob/a99881130dc30d1d6fb81b5d333709a1367c99f1/rust/src/rsi.rs#L1303-L1328). The publisher for advisory skills checks the independent verdict, audience, version, withdrawal status and version to restore. Candidates cannot adopt themselves.

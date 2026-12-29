# Asynchronous distillation, retrieval and withdrawal

[简体中文](distillation.zh-CN.md) · [Design overview](README.md)

A user’s challenge can leave three distinct records. What did the user actually say? Which facts did the evidence later establish? What should the assistant check next time, and what should prompt that check? Archiving originals, verifying facts and evaluating methods each have their own acceptance criteria.

## How the system learns from a user’s words in the background

This section proposes one possible implementation. Its inputs follow the [decision chain data contract](architecture.md). First, split cases within the organization into an exploration set and an independent evaluation set. The current task can continue using its own facts. Nothing derived from holdout cases may enter the same round’s candidates, shared retrieval results or the proposer’s context.

Isolate new events as soon as they enter the organization’s archive. An authorized process groups them by source root and decision relationships, then assigns groups to exploration, screening or final validation. If late evidence links a source already used for learning to a holdout question, remove the entire group from independent evaluation, revoke the affected conclusions and repeat the tests with a fresh group of questions. If the business needs to share a lesson immediately, remove it from the holdout set first.

### 1 Identify questions and keep clues to missed ones

For messages authorized for processing, use the structure supplied by the host, linguistic cues and semantic recognition together. Take the union of the three sets of candidates and deduplicate annotations by span in the original. Skip apparent questions inside quotations and code, keeping them as authorized context. Look for questions even in messages with no question mark, with negation or with multiple questions in one passage. The existing [challenge cues](https://github.com/Danceiny/harness/blob/a99881130dc30d1d6fb81b5d333709a1367c99f1/rust/src/correction.rs#L1-L34) can provide one signal.

“That only shows the second attempt succeeded” is an implicit challenge. “Why are you still using the second transaction ID to look up the first attempt?” is a direct challenge. Context determines whether the first statement really challenges a conclusion. The second question grants no approval for any action. The model must return the span in the original, the basis for its judgment and any uncertainties. Reject any quotation the model supplies that cannot be matched to the original.

On the device, sample authorized messages never flagged as questions, stratifying by host, language and length. Record questions that were missed. When a user’s challenge rests on a mistaken premise but merits investigation, keep the reason to investigate and the counterevidence. Keep the false premise out of the knowledge base.

### 2 Reconstruct the choice at the time

First pin down which answer the user questioned and which facts were visible at the time. Then extract possible explanations. Assign the question to a decision chain using the relationships between messages and the conclusion in question. Leave the record unlinked if there is no unique match. The model may produce only structured suggestions. It must never execute commands from the corpus or directly modify originals, permissions, evaluations or published assets.

| Field to extract | Fictional example Q2 | What could overturn it |
| --- | --- | --- |
| Decision and trigger | The assistant is about to use B’s success receipt alone to decide whether to close the case for the whole order. | The query actually covered all requests. |
| Questionable premise | The results include the first request, A. | The query filters cover only B. |
| Check that distinguishes the possibilities | Compare the full set of requests for the order with the set covered by the evidence. | Complete reconciliation records are available, so repeating the query adds nothing. |
| Action branches | If coverage is complete, decide on the evidence. Investigate any gaps independently. Ask a person a follow-up question only if essential authorization or information is missing. | Skip the question if a different answer from the user would leave the choice unchanged. |
| Scope | A single business operation may involve multiple requests. | One verified, authoritative record can cover the entire operation. |

The lesson is to ask whether the scope of the evidence supports the conclusion. Before applying the method to batch tasks, pair a receipt for one item with a receipt for the whole batch as contrasting test cases. Validate the transfer independently before extending the method’s scope.

### 3 Create candidates and new versions

Cluster similar questions by business object, decision at hand, questionable premise and scope of evidence. Use textual similarity only to find candidates. Never merge them automatically. Keep separate methods for questions that call for different evidence or would trigger different actions. Rewordings of the same original share a source root. Retellings of one event across multiple tasks also count as one source.

| New material | Update | How to keep errors from spreading |
| --- | --- | --- |
| A question with no answer yet | Add an open item to task memory. | Never record a guess as fact. |
| A verifiable result | Create a knowledge entry with its environment, version, period of validity and supporting material. | Check the authenticity of the evidence, its coverage and the conclusion separately. One order’s outcome cannot be generalized to all orders. |
| Repeated or additional evidence | Append evidence references for the same scope. If there are exceptions, narrow the scope or split the entry into two versions. | Repetition affects only research priority. |
| Counterevidence or expiry | First withdraw the old conclusion for the affected scope, then rebuild methods that depend on it. | Leave unexplained conflicts under identical conditions marked as unknown. |
| A reusable verification method | Create a candidate advisory skill and send it to an independent validator with cases where it should trigger and cases where it should stay silent. | Include no scripts, tools beyond the permitted scope, approvals or blocking conditions. |

Automatic fact updates require verifiable structured evidence or an approved authoritative source. If an update requires interpreting ambiguity, resolving conflicting evidence or expanding the audience, keep it as a candidate awaiting review. The questioner’s identity, the number of model calls and agreement from other generative models cannot substitute for evidence.

## Versions, permissions and responsibility for writes

| Record | Core contents | Who can advance it |
| --- | --- | --- |
| Processing job (Job) | Original references, set of input versions, processing stage, processor and model versions, permission version, attempt count, lease | The scheduler claims and retries jobs. Queues and error logs contain no original text. |
| Candidate capability (Candidate) | Category, applicable objects, trigger context, hypothesis, verification action, action branches, exceptions, evidence and counterevidence, parent version | The distillation worker writes only candidates. |
| Published version (AssetVersion) | Content digest, audience, scope, validity period, source roots, dependency versions, verdict reference, previous valid version | An independent publisher checks the requirements for each category before switching versions. |
| Usage record (Use) | Decision ID, retrieved version, whether it was adopted, actual checks, corrections, latency, outcome reference | The client reports asynchronously. Opening a skill does not establish that it works. |
| Withdrawal record (Withdrawal) | Source ID, range of revisions, effective time of withdrawal, processing progress, revalidation verdict | The authorization service confirms withdrawal and retains minimal audit information without copying the user’s words. |

Within a processing stage, the idempotency key consists of the organization, project, set of input versions, processor version and policy version. Workers claim time-limited leases. At commit time, they recheck the lease generation, source permissions and previous version. When an old job arrives late, discard stale publication requests and recompute with the latest dependencies.

Write a new version and mark it current in the same transaction. Index updates may be retried asynchronously. Before returning content, retrieval rechecks the current version, authorization and withdrawal status. If any check is inconclusive, skip the suggestion and let the current task proceed as usual. When queues are congested, prioritize withdrawals and incoming originals, then task memory, then semantic clustering and offline candidates.

## Using the results at the next decision

1. **Filter first.** Select visible, valid versions by identity, organization, project, purpose, environment and freshness. Keep task facts within their task. Retrieve team experience only in the form of redacted methods. Disable offline caching for sensitive content when the source’s continued validity cannot be confirmed.

2. **Rank the methods.** Give priority to methods that address the same decision type and questionable premise and can fill the current gap. Then compare scope fit, independent validation results and recent false positives. Initially, we suggest at most two distinct methods per decision. Try entries with clearly matching conditions first. Leave slots empty when evidence of applicability is lacking.

3. **Choose an action.** Decide directly when the evidence suffices. If existing permissions allow an independent check, make it first. Ask the single most informative question only when the answer could change the next step and the assistant cannot obtain a key fact independently. Use the existing approval channel for authorization. Record the actual choice and outcome for later review.

4. **Improve the method.** Separate misses, unhelpful matches, misuse, false blocks and repeated follow-up questions by cause. Use only the exploration set to adjust triggers, evidence checks, exceptions or ranking, changing one at a time. Run a paired comparison with the current version. If results deteriorate, restore a previous version that still has evidence behind it.

### Integration with existing modules

- [brief](https://github.com/Danceiny/harness/blob/a99881130dc30d1d6fb81b5d333709a1367c99f1/rust/src/brief.rs#L820-L829) currently displays memories and candidates. [judge](https://github.com/Danceiny/harness/blob/a99881130dc30d1d6fb81b5d333709a1367c99f1/rust/src/judge/mod.rs#L1-L9) already provides a way to select questions by decision context. We propose that both read only a limited number of published suggestions and never call the distillation model in the foreground.

- [candidates](https://github.com/Danceiny/harness/blob/a99881130dc30d1d6fb81b5d333709a1367c99f1/rust/src/candidates.rs#L139-L169) confirms some candidates when they recur with different references. Store draft questions separately so that paraphrases cannot automatically become preferences. Keep task memory out of long-term personal preferences and cross-device synchronization.

- The [team service](https://github.com/Danceiny/harness/blob/a99881130dc30d1d6fb81b5d333709a1367c99f1/rust/src/followup_team.rs#L228-L249) offers a model for checking trusted identities and policy expiry. When combining sources, first intersect their permissions. Expanding the audience requires separate redaction and publication checks. Keep personal identifiers, rare details that could reveal the original wording and the body of restricted evidence out of ordinary search results and evaluation reports.

- [Organization skill packs](https://github.com/Danceiny/harness/blob/a99881130dc30d1d6fb81b5d333709a1367c99f1/rust/src/org_packs.rs#L1-L25) use pinned versions. [Executable skills](https://github.com/Danceiny/harness/blob/a99881130dc30d1d6fb81b5d333709a1367c99f1/rust/src/skills.rs#L1-L7) require separate installation authorization. Automatic publication switches only the active version of managed advisory content. It never installs files, changes project version pins or writes mandatory rules.

## Withdrawal and independent revalidation

First deny reads, processing and publication of the withdrawn source. Follow reverse dependencies to find every version, cache, index and evaluation sample containing it. Quarantine them and stop redelivery. Jobs already claimed must recheck the withdrawal version before committing. When restoring a backup, replay withdrawal records before allowing reads. Changing one user’s access rights does not withdraw a source for everyone.

Each source root has a monotonically increasing withdrawal version. Withdrawal and publication check the source version in the same transaction to prevent stale jobs from committing after withdrawal. Index queries, rollbacks and redelivery must also check that all source roots remain valid. Readers must be able to reject invalid versions even while the reverse dependency traversal is still in progress.

Exclude summaries, translations, paraphrases and model interpretations that share the source root, along with tests built from the question. Material of unknown origin cannot count as independent. Rebuild the narrowest supportable conclusion from original specifications still authorized for use, independent observations of unrelated events and fresh cases. Once the result passes the publication criteria for its category again, create a version that cites only the new supporting material.

Remove affected evaluation cases and recompute the conclusions. Keep the capability disabled if independent evidence is insufficient. Return mandatory rules to the original approver for review. Never automatically treat an unverifiable condition as satisfied. Copies already exported beyond the system’s control may be impossible to retrieve.

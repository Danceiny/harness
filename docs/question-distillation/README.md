# Distilling team skills from users’ original questions and challenges

[简体中文](README.zh-CN.md) · [Run the single-host pilot](pilot.md)

**Release behavior.** [Local question memory](pilot.md) is on after installation or upgrade. The organization design and acceptance criteria follow. Sharing originals and publishing skills require separate grants.

The next time the team faces a similar situation, it should spot overlooked assumptions earlier, know what to check and recognize when to ask a follow-up question. Every question users ask and every challenge they raise is worth preserving in their own words.

## Scope

- **Preserve the source material as complete decision chains.** Link the key context before each question, the user’s exact words, the answer at the time, every follow-up question, the actual outcome and the evidence that verified it. Keep unanswered questions and doubts that later proved unfounded. Label model paraphrases and inferences separately.

- **Store originals centrally with tiered access.** The organization holds the original decision chains. Its distillation system can process the full text. By default, ordinary members use only redacted results. People authorized to access the originals can review the basis for those results.

- **Distill asynchronously at runtime.** As work progresses, automatically derive and revise knowledge base entries, memories and skills from questions. Preserve the sources and verification evidence for every version. Only people with the appropriate permissions can trace a result back to originals that remain authorized.

- **Use tiered autonomy.** What a result can change determines when it can take effect. New leads can go straight into the task record. Mandatory organization rules require human approval.

- **Retain independently verifiable capabilities after withdrawal.** Stop using the withdrawn originals. Related knowledge and skills can remain in use only after excluding material from the same source, finding independent evidence and passing reverification.

- **Use offline recursive self-improvement (RSI).** The goal is to outperform the current team. Combine historical blind tests, shadow runs on real tasks and periodic blind expert comparisons on the same cases. Test whether the assistant can identify critical questions the team might miss and use independent evidence to verify whether they improve decisions.

## Technical design and phased rollout

Start by testing one complete decision chain. Preserve two consecutive follow-up questions separately. Redelivery by the host must leave the message count unchanged. Evidence obtained the next day should be able to correct the original conclusion while staying out of the previous day’s blind test materials.

**Runtime architecture.** The host preserves authorized input locally. A background process selects material and delivers it to the organization’s archive of originals. The organization groups records by decision and source, keeping learning and independent verification separate. The publisher switches only to approved versions. The next task retrieves what fits its context. Withdrawal can block reuse through old jobs, caches and rollbacks.

| Phase | Deliverables | Design and acceptance criteria |
| --- | --- | --- |
| P0–P1 | Verbatim originals, durable storage receipts, permissions and historical snapshots | [01 Source material architecture and decision chain data contract](architecture.md) |
| P2 | Derive verifiable ways to check evidence from original questions and manage versions of knowledge and memory | [02 Asynchronous distillation, retrieval and withdrawal](distillation.md) |
| P3–P5 | Use independent replay to decide whether to enable advice, then test for improvement on real tasks and against experts | [03 Offline RSI, shadow runs and blind expert comparisons on the same cases](evaluation.md) |
| All phases | Interfaces, 14 acceptance scenarios, the smallest end-to-end path and stop conditions | [04 Phased rollout, acceptance scenarios and rollback conditions](rollout.md) |

This overview records the agreed limits on behavior. The technical pages propose implementation approaches and pilot thresholds. Host support and performance still need verification in an authorized environment.

## A complete decision chain

In this fictional example, the user asks two questions in succession. The first points out that the status of the initial charge is unknown. The second challenges the choice of lookup key.

| When | Exact words or record at the time | What was known then |
| --- | --- | --- |
| Before the first question | The initial request A timed out. The assistant said, “Retry B succeeded. We can close the case.” | Only B had a success receipt. |
| User’s first challenge | “Did the first attempt actually result in a charge?” | A needs checking. It is still unclear whether there was a double charge. |
| Assistant’s answer | “I checked. There’s only one charge.” | The query filtered on B alone, so it could never find A. |
| User’s follow-up question | “How can you find the first attempt using the second attempt’s transaction ID?” | The user has identified a flaw in the way the assistant gathered evidence. |
| Assistant’s correction | “I only checked B. I’ll use the order ID to check both requests.” | A’s final status is still missing. |
| Actual outcome and evidence | The next day’s reconciliation statement listed two posted charges, A and B, for the same order. | Both charges are confirmed. The statement first became available the next day. |

**How to check for completeness.** Revisit any question and identify the statement the user was responding to, the evidence available at the time and the later evidence that changed the assessment. Leave unanswered questions open and append corrections after the original answer.

### What can get lost when recording a user’s words

The existing [inbox](https://github.com/Danceiny/harness/blob/a99881130dc30d1d6fb81b5d333709a1367c99f1/rust/src/inbox.rs#L272-L330) cleans up text, keeps at most 4,000 characters by default and suppresses identical messages sent close together. The inbox alone cannot reconstruct the verbatim originals.

**Recommendation.** Record each message and each revision at an authorized source of user input. If a user asks “Are you sure?” twice in succession, keep both questions. Count repeated deliveries of one message by the host only once. Distinguish options drafted by the assistant, answers selected by the user and text typed by the user. Flag any missing source, original text or link between records.

## Who can see what in the same decision chain

| User | Example from the first charge | Access limits |
| --- | --- | --- |
| Organization’s distillation service | Compare both original questions, the query filters and the results to derive the lesson “A single lookup cannot rule out other charges.” | Process full originals within the scope authorized by the organization. |
| Ordinary members and their assistants | Receive a redacted case and steps for checking a retry after a timeout. | By default, they cannot see who asked, the exact wording, the order ID or the original reconciliation statement. |
| People authorized to trace results to their sources | Review which query the second question challenged and how later evidence confirmed the issue. | Review only the originals and evidence they have permission to see. |

**Grant separate permissions for access to original text, access to raw evidence and publication of results.** For example, a reviewer who may read the original question but lacks access to the statement sees only the verification conclusion cleared for disclosure. Permission to run a distillation job grants no automatic right to browse the source material.

**Manage permissions by source.** Queue only references and recheck permissions before execution, retries and display. When a member loses access, stop serving the corresponding content to that member. When a user withdraws material, stop its use for everyone. Copies already exported may be impossible to recover.

**Acceptance example.** The same access limits must apply when an ordinary member tries to reconstruct an order by searching for the exact words, opening the source of a case or reading a replay report. If unusual phrasing, an amount and a date could still identify someone after names are removed, hold back the example and keep the checking method if it can stand alone.

The existing [team follow-up service](https://github.com/Danceiny/harness/blob/a99881130dc30d1d6fb81b5d333709a1367c99f1/docs/followup-team.zh-CN.md) shares approved summaries and evidence references while personal conversations stay on the local machine. Central custody of originals requires new collection and storage capabilities. The existing summary service can distribute redacted results.

### Which capabilities can survive withdrawal of the originals?

**Suspend use first, then reverify independently.** Trace sources and versions to find all directly and indirectly dependent memories, knowledge, skills, cases and indexes. Quarantine affected versions and propagate the withdrawal marker to caches, queued jobs and recovery procedures so stale copies cannot reenter distillation. Use only independent material that remains authorized for reverification.

| After the user withdraws “How can you find the first attempt using the second attempt’s transaction ID?” | Required response |
| --- | --- |
| Only a summary, a paraphrase and a test generated from the question remain | All three share one source and cannot corroborate each other. Disable conclusions that depend on them. |
| An independently written interface specification and raw query results for other orders are available | Reverify query coverage from these sources. Restore only the knowledge the evidence supports. Replay the skill on new cases from independent sources in similar contexts. Publish a new version once it passes. |
| The question was an evaluation sample | Remove it from future replays, exclude cases from the same source from the valid sample and recalculate the scores. Withdraw the corresponding capability claim if the evidence is insufficient. |
| The question led to a human-approved organization rule | Approval establishes that the rule was authorized. People still decide whether to amend or repeal it. If enforcement depends on withdrawn material, require manual handling and block automatic clearance. |

**Acceptance example.** Rerun an old task. Search, redelivery and replay must all fail to recover the withdrawn wording or paraphrases from the same source. An old summary and the original approval alone cannot restore a skill. After reverification with independent evidence, the new version points only to its new sources.

## How asynchronous learning works at runtime

**Proposed workflow.** Authorized projects preserve permitted inputs locally. A background process selects key context and sends authorized originals to the organization’s archive by event ID, version and authorization scope. Clear local copies awaiting delivery after checking the receipt confirming durable storage. Archiving, distillation and evaluation all run without blocking the conversation.

The background process updates the same decision chain whenever a question, answer, follow-up question or new piece of evidence arrives. A question can enter the record even without an answer. Retry failed uploads, process duplicate deliveries only once and append late evidence according to when it actually became known. Mark originals that cannot be preserved as missing. Never use a model to fill the gaps.

### How to turn a challenge into a reusable way to make decisions

**Store the user’s own words and inferences separately.** Identify each original question and the answer it refers to in each message. Allow several questions in one sentence and retain challenges even when they lack a question mark. Distinguish quotations, assistant-drafted questions and questions users asked in their own words. The second challenge suggests the following candidate method.

| What to extract | What this follow-up question teaches |
| --- | --- |
| Trigger | Someone is drawing a conclusion about an entire order from the result of one request. |
| Assumption under challenge | The available evidence covers everything the conclusion applies to. |
| How to check | Compare the requests the query can cover with those actually sent for the order. Identify any gaps. |
| Next step | If there is a gap, first read the details you have permission to access. Ask a person only when you cannot obtain a critical lead yourself and it would change the assessment. |
| When the method does not apply | Valid evidence already covers every request. Decide on that evidence directly. |

For the next similar decision, retrieve verified methods by the assumption under challenge and the scope in which each method applies. For example, if a batch job has only one success receipt, check whether the evidence covers the entire batch. This hypothesis about transfer needs verification on independent batch cases. Record the method actually used, subsequent corrections and the outcome for the next round of improvements.

### When each type of result takes effect

| Result | When it takes effect | Example from the same order |
| --- | --- | --- |
| Source material | Archive automatically within the authorized scope | Preserve both challenges verbatim and link each to the answer at the time. |
| Task memory | Update automatically for use only in the current task | Record the first charge as unknown, then update the record to two posted charges after reconciliation. |
| Knowledge base | Automatically update knowledge within its scope when evidence supports it | Query logs show that the interface filters by a single transaction ID. The result cannot rule out other charges on the same order. |
| Questioning methods and skills | Generate candidates automatically and activate them automatically once they pass offline replay | After a timeout and retry, first ask yourself, “Can my query rule out a charge on the first attempt?” Check it yourself whenever possible. |
| Mandatory organization rules | Take effect after human approval | For example, require a reconciliation statement before closing any order with an anomaly. |
| Outdated or incorrect content | Automatically downgrade, quarantine and reverify it | When the interface starts returning all transactions by order, suspend the old query method and review the skills that depend on it. |

**Limits on what a question establishes.** Repeated questions warrant investigation. Repetition alone can neither prove a double charge nor authorize a refund. Treat a skill as an organization rule if it can block closure, change permissions or add or remove mandatory steps.

**Keep the evidence and conditions of use for every version.** When new evidence arrives, the background process checks the original conclusion and supplements it, narrows its scope, replaces it or disables it as needed. When old and new evidence conflict, suspend the affected conclusion and any skills that depend on it. Restore an older version only if valid evidence still supports it. Otherwise, keep the answer unknown.

**Integration with existing mechanisms.** A [memory candidate](https://github.com/Danceiny/harness/blob/a99881130dc30d1d6fb81b5d333709a1367c99f1/rust/src/candidates.rs#L127-L168) can currently receive automatic confirmation when it recurs across different sources. The [RSI interface](https://github.com/Danceiny/harness/blob/a99881130dc30d1d6fb81b5d333709a1367c99f1/rust/src/rsi.rs#L281-L288) bars candidates from requesting their own adoption. Store draft questions separately. Have an independent publishing service check the exact version that passed evaluation and serve advisory skills only within the authorized scope. Installing scripts or tools still follows the [existing authorization process](https://github.com/Danceiny/harness/blob/a99881130dc30d1d6fb81b5d333709a1367c99f1/rust/src/skills.rs#L1-L7).

## How offline RSI finds questions the team missed

**Original questions provide a basis for evaluation.** Test whether the assistant can recognize risks experts identified and verify new insights the team has never recorded. The following proposed procedures and criteria combine three forms of evaluation.

### Learning what to ask next time from one question

In each round, select cases involving unresolved disagreements, repeated follow-up questions, incorrect conclusions and risks that surfaced only afterward. Compare successful judgments and unnecessary interruptions across similar tasks to identify changes that can be tested. Change one key step at a time. For example, replace “Stop once the retry succeeds” with “First check which requests the evidence covers across the entire order.”

Pause the replay just before each user message. At the first pause, test whether the assistant notices that A’s status is unknown. At the second, test whether it recognizes the limits of looking up B alone. Seal the assistant’s choice to check on its own, ask a follow-up question or decide directly, along with the evidence that would change its next step. Only then reveal that original question and the subsequent outcome. If there were no clues to guide a decision before the first message, test only how well the assistant understands the question after receiving it.

### An example that goes beyond the original question

Return to the charge example. Suppose the assistant also discovers an automated compensation job and asks, “Has the compensation job already initiated a refund? Could a manual refund pay it twice?” This raises a question about the refund stage. The user’s original concern was the scope of the charge query.

If the compensation records available at the time already showed a refund in progress and no one had performed an equivalent check, an independent reviewer could conclude that checking for pending refunds first would change the next decision. Without that evidence, keep the idea as a hypothesis to test. If the evidence is already sufficient, the assistant should explain it directly and spare the user a repeat check. Replay never issues a real refund.

### Separating prior exposure to an answer from learned judgment

The [existing replay seeds](https://github.com/Danceiny/harness/blob/a99881130dc30d1d6fb81b5d333709a1367c99f1/rust/src/rsi_seeds.rs#L642-L663) support different variants of the same question. Report reuse on familiar questions and transfer to unfamiliar questions separately. When testing transfer, reserve every phrasing and derivative of the same event exclusively for evaluation.

Freeze the task description, memories, skills, retrieval indexes and tool results at the versions visible at the time. An authorized verifier holds the hidden original questions, subsequent facts and scoring criteria. If new evidence links a previously learned case and a held-out case to the same event, remove the entire group from blind testing and rescore. The proposer receives only aggregate error categories. Experts use redacted material by default and still need separate permission to see originals.

### How the three evaluations work together

| Evaluation | Procedure | Questions it can answer |
| --- | --- | --- |
| Historical blind tests | Run paired replays of each candidate version and the previous version on unseen cases. Include counterexamples where the risk has been ruled out and no further question is needed. | Can the assistant still spot the problem in a different context? Does it ask questions indiscriminately? |
| Shadow runs on real tasks | At the actual decision point, answer independently using the same visible material. Seal the judgment and timestamp. Compare only once the real outcome is known. | Which risks can the assistant usefully flag before the team decides? |
| Blind expert comparisons on the same cases | Periodically sample unfamiliar and disputed cases. Experts and the assistant submit independent judgments with equal information, tools and time. Independent reviewers then compare the anonymized submissions. | Does the assistant identify critical questions that go beyond equivalent checks the experts already made and could change the decision? |

**Isolate shadow outputs.** Read only authorized task snapshots and write answers only to an isolated evaluation store. Prohibit business operations, messages to the team, task changes and writes to shared memory. If a person intervenes under an existing emergency procedure, record the time of first exposure and report the sample separately. Exclude it from gains attributed to independent comparisons.

**Count each decision once.** Suppose a shadow assistant spots a pending refund, an expert later confirms that it warrants checking and a historical replay follows. All three records refer to the same order and still count as one independent case. If a candidate has already seen the answer, later replays can test only reuse. A shadow judgment alone cannot establish that an actual loss was prevented.

**Suggested isolation test.** Insert distinct markers into a test case’s later reconciliation statement and its shadow answer. Verify that the statement marker never appears in earlier candidate inputs or retrieval results and that the shadow marker never appears in the team’s tasks, memories, notifications or search results. Keep an audit record of any case with leakage and exclude it from independent comparisons.

### When to enable a new version and when to claim it outperforms the team

| Claim | Proposed criteria |
| --- | --- |
| A new version of an advisory skill can be enabled | Repeat runs of the previous version with the same model and budget to estimate natural variation. On the same cases, the new version’s gain must exceed both that variation and a preset minimum. Once it passes risk checks, apply the update under tiered autonomy. |
| The assistant consistently outperforms the team on a class of decisions | The same version shows consistent improvement on unseen historical questions, identifies verified omissions in time on real tasks and outperforms the current team in comparisons on the same cases. Report the three lines of evidence separately and limit the claim to the domain tested. |

Divide the number of correct decisions at critical points by the total number of scorable decisions. Group by independent question for paired comparisons. Include failures and timeouts in the denominator. Report cases without independent scoring criteria separately, with a count. Also report detection lead time, verified new findings that changed decisions, major risks missed, false blocks, extra follow-up questions and cost. Count different phrasings of the same risk only once.

**Set criteria before evaluation.** Specify the sample size, minimum gain and limits on interruptions and cost in advance. Insufficient samples or conflicting results preclude a claim of superior performance. If historical replays go well but the assistant consistently raises questions only after real decisions, count these as late detections and test an earlier trigger in the next round.

Reject candidates that exceed their authority, leak information or introduce a new failure to detect a major risk. If an active version regresses, quarantine it under tiered autonomy and restore an older version that remains valid. Add the failures to the next round of exploration and reverify on new independent cases.

The existing [paired comparison](https://github.com/Danceiny/harness/blob/a99881130dc30d1d6fb81b5d333709a1367c99f1/rust/src/rsi_compare.rs#L1-L22) and [independent reverification](https://github.com/Danceiny/harness/blob/a99881130dc30d1d6fb81b5d333709a1367c99f1/rust/src/rsi_reverify.rs#L1-L31) mechanisms already provide isolation, repeated measurements, counterexamples and rollback that can be reused. New evaluation methods are needed to determine whether two checks found the same risk, whether decisions actually improved and how the assistant compares with the current team.

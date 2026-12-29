# Source material architecture and decision chain data contract

[简体中文](architecture.zh-CN.md) · [Design overview](README.md)

**Design goal.** If a user asks “Are you sure?” and then sends the same question again, the system should keep two separate messages. Even if the host redelivers the first message three times, the organization’s archive should still contain just two. Keep authorized originals even when there is no reply, no task ID or no indication yet that the user is challenging an answer.

## System boundaries

We propose adding the capture adapters and local outbox to the existing Rust client. On the organization’s side, separate the responsibilities for safeguarding originals, distilling them, validating the results and publishing them. Initially, each could run as a separate worker in one service, with its own restricted identity. The client can continue the user’s task while offline.

```mermaid
flowchart TD
  A["Authorized host events"] --> B["Controlled local staging"]
  B --> I["Local screening and authorization checks"]
  I -->|Authorized originals| C["Organization’s archive of originals"]
  C -->|Durable storage receipt| B
  C --> D["Isolated grouping and decision chains"]
  D -->|Exploration samples| E["Asynchronous distillation"]
  D -->|Independent holdout samples| F["Isolated evaluation"]
  E -->|Candidate capabilities| F
  E -->|Facts and task memory| G["Tiered publication"]
  F -->|Independent verdict| G
  G -->|Retrieval by permission| H["Next decision"]
```

Every read that crosses a boundary in the diagram requires authorization by organization, project, principal, purpose and source version. We propose controlled object storage for the original content and a relational database for events, source relationships, permissions, receipts and pending work. Initially, schedule work by writing to a pending work table in the same transaction as the data. This prevents work from being lost between saving data and sending a message. Other deployment choices must preserve the same receipt and isolation requirements.

## Integration with existing modules

The integration points below refer to [the main branch of harness at a9988113](https://github.com/Danceiny/harness/tree/a99881130dc30d1d6fb81b5d333709a1367c99f1). The right column describes proposed responsibilities. Test host registration, handler behavior and actual event delivery separately.

| Integration point | Current behavior | Proposed boundaries |
| --- | --- | --- |
| [prompt](https://github.com/Danceiny/harness/blob/a99881130dc30d1d6fb81b5d333709a1367c99f1/rust/src/hooks.rs#L1410-L1452) and [inbox](https://github.com/Danceiny/harness/blob/a99881130dc30d1d6fb81b5d333709a1367c99f1/rust/src/inbox.rs#L274-L324) | Host input is sanitized, truncated and deduplicated over a short interval. | Capture authorized blocks of user content before transformation. First check that capture is enabled for the project, authorization is valid and the author’s identity is trustworthy. Preserve existing triage and approval paths. |
| [Claude registration](https://github.com/Danceiny/harness/blob/a99881130dc30d1d6fb81b5d333709a1367c99f1/rust/src/integrations.rs#L1781-L1806), [Codex registration](https://github.com/Danceiny/harness/blob/a99881130dc30d1d6fb81b5d333709a1367c99f1/rust/src/integrations.rs#L1842-L1866) and [structured answers](https://github.com/Danceiny/harness/blob/a99881130dc30d1d6fb81b5d333709a1367c99f1/rust/src/hooks.rs#L2184-L2196) | Claude restricts tool name matching. The handler combines a question and answer into one message. | Receive the assistant’s question, the user’s selection and the user’s free text separately. Test each host and explicitly record gaps for events it fails to deliver. |
| [turn_over](https://github.com/Danceiny/harness/blob/a99881130dc30d1d6fb81b5d333709a1367c99f1/rust/src/hooks.rs#L3038-L3058) and [delivered](https://github.com/Danceiny/harness/blob/a99881130dc30d1d6fb81b5d333709a1367c99f1/rust/src/followup.rs#L411-L462) | They can retrieve the last assistant message and link supporting material to lists with explicit references. | Record each answer actually shown and its position. Never infer intermediate answers the host omits. |
| [Asynchronous delivery](https://github.com/Danceiny/harness/blob/a99881130dc30d1d6fb81b5d333709a1367c99f1/rust/src/followup_worker.rs#L99-L153) and [team interface](https://github.com/Danceiny/harness/blob/a99881130dc30d1d6fb81b5d333709a1367c99f1/rust/src/followup_team.rs#L70-L94) | Delivery deduplicates by route and revision and can combine updates. The team interface accepts only source references. | Adapt the receipt and retry logic. Archive originals through a separate path that handles each event individually and never merges distinct messages. |
| [Answers and facts](https://github.com/Danceiny/harness/blob/a99881130dc30d1d6fb81b5d333709a1367c99f1/rust/src/followup.rs#L222-L289) and [evidence reads](https://github.com/Danceiny/harness/blob/a99881130dc30d1d6fb81b5d333709a1367c99f1/rust/src/evidence.rs#L1646-L1678) | They can retrieve a fact version by answer position and check for missing or altered local evidence. | Add references to business outcomes and links to their verification. A successful exit code cannot establish the status of a charge. |

## The smallest unit of original content

We propose assigning stable event IDs per source. For text the user typed, preserve the original characters, punctuation, whitespace, line breaks and versions. Build a separate normalized copy for search. If the source supplies only formatted text, mark it as transformed. Preserving verbatim originals does not entail collecting full host payloads, unsent drafts or entire private conversations.

The local adapter preserves authorized content blocks. A local background process first screens them using the boundaries of the user’s own words, structure and context. Within its authorization, it revisits unclassified input. Neither a question mark nor the current classification should be the sole criterion. Store no body text for content that lacks processing authorization. The organization links events, distills meaning and manages versions only after receiving authorized originals. If the adapter cannot distinguish user text from system content, report only a gap in the source.

We propose that each organization-managed project specify the permitted sources, fields, devices, purposes, retention periods and processing environments. If authorization covers a whole message, keep the message and the span of the question. If it covers only a fragment, treat that fragment as the original and never reconstruct masked content. Record source coordinates separately from byte ranges within the fragment. For samples that were never uploaded, check for missed questions on the device. When the retention period expires without authorization to archive the content, keep only the gap statistics allowed by policy.

### Core records and constraints

The following names form a proposed data contract. Every record carries `schema_version`, `org_id`, `project_id` and an internal ID containing no personal names or body text. Use UTC for timestamps. Mark missing fields as unknown and give the reason.

| Record | Required fields | Invariant |
| --- | --- | --- |
| Original event (Event) | host, source_scope, message_id, revision, actor_kind, kind, occurred_at, observed_at, source_seq, body_ref, digest, fidelity, policy_rev | A given message version from one source maps to exactly one body. Keep author identity separate from the host name. |
| Question span (Question) | event_ref, start_byte, end_byte, kind, author_basis, extractor_rev, confidence | Use UTF-8 byte ranges in the original, inclusive at the start and exclusive at the end. Both endpoints must fall on character boundaries. Multiple questions may share one original. |
| Decision chain (Decision) | decision_id, task_ref, session_ref, turn_ref, parent_ref, answer_ref, item_no, as_of, visible_refs, coverage | Before triage, task_ref may be empty. Each question has its own list of material visible when it was asked. |
| Evidence | source_ref, revision, scope, observed_at, available_at, integrity, outcome, verifier | Distinguish when something happened, when the system learned of it and whether a reader had access at the time. Material with a missing original or failed authenticity check cannot establish a fact. |
| Source relationship (Edge) | from_version, relation, to_version, recorded_at, method, confidence | Represent answers, challenges, support, refutations, corrections and derivations. Preserve historical relationships and make each correction explicitly supersede the earlier relationship. |
| Receipt | event_key, digest, archive_ref, committed_at, policy_rev, state | Acknowledge durable storage and remove the local outbox copy only when both the original and its metadata can be verified by key. |

Distinguish direct user input, user selections, assistant, system, tool, human paraphrase and unknown origin. For fidelity, distinguish an original, an authorized fragment, transformed text, truncated text and missing text. Selecting “Yes” establishes only that the user made that selection. If the user types “Why the second charge?” in a free-text field, extract that question separately.

### Event identity and deduplication

The source key consists of the organization, project, host source scope, original message ID and revision. The host scope must cover the account, session or device namespace in which the host actually guarantees uniqueness. The archive receipt also binds the authorized fragment’s range in the original and the authorization version. Return the original receipt for the same archive key and content. Quarantine different content under the same key. A change to fragment authorization does not count as a new message. An edit creates a new version.

If the host supplies no stable message ID, the device generates a local ID on first receipt for its own upload retries. When separate deliveries have identical text, mark them as possible duplicates, retain both observations and exclude them from exact frequency counts. Repeated follow-up questions from the user and repeated paraphrases by a model cannot count as multiple pieces of factual evidence.

## Reconstructing the context of a follow-up question

| Fictional event | Relationship | Material available at the time |
| --- | --- | --- |
| A1 The assistant recommends closing the case | Cites retry receipt E1 | Only the second attempt is known to have succeeded. |
| Q1 The user questions the first charge | Refers to A1 | Keep E1. The outcome of the first attempt is unknown. |
| A2 The assistant checks only the second attempt | Answers Q1 and cites query E2 | The filters in E2 cover only the second attempt. |
| Q2 The user questions the scope of the query | Refers to A2 and follows up on Q1 | E1 and E2 are visible. No reconciliation result is available yet. |
| E3 Reconciliation the next day | Supports the posting of both charges and refutes A2 | Append the result to the same decision chain. Never add it retroactively to the material visible at Q1 or Q2. |

Prefer explicit reply links from the host, then use the task, answer version and referenced item. Proximity in time or similarity in meaning can only suggest a link for review. Reuse across tasks requires a new decision record. If “What about the second item?” has no unique referent, keep the original wording and leave the target unresolved.

## Loss, out-of-order delivery and offline operation

1. Within a fixed time limit, local intake performs only eligibility checks, the minimum necessary safeguards and an atomic write. Check original records for missing outbox entries. If a lock times out, the disk is full or the body cannot be retained, let the host continue working. Record a gap without the body and fetch the content again only if an authorized source allows it.

2. The background worker sends each event with a stable key. The organization first stages and verifies the body, then atomically commits the event index, receipt and pending work item. Orphaned objects from interrupted writes remain unsearchable and are removed under the retention policy. If a response is lost, check for a receipt first. If the outcome is still unknown, resend with the original key.

3. Recompute affected decisions and outputs when results arrive late. Read historical snapshots using the versions visible at the time. Withdrawal or expired permissions take precedence over redelivery. For hosts without an upstream event inventory, report only observed counts. There is no way to guarantee that nothing was missed.

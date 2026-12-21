---
name: approval-channels
kind: binding
load_when: a seat prepares an approval request, or asks how an approval arrives
---
# Pinecone Desk approval channels

Bound nouns for the shared helpdesk-data-scope domain, from `approval_requirements` in the input.

| Scenario | Approver named in the input | Channel |
|---|---|---|
| `money` | finance lead | none yet: the finance lead has no harness seat (`approval_requirements.missing`) |
| `data-loss` | operations lead (Mara) | operations lead |
| `external-message` | operations lead (Mara) | operations lead |

## Rules

- A seat never performs an irreversible action itself; it prepares the request and escalates.
- Until the finance lead has a harness seat and a channel, a money approval cannot arrive; the ticket waits and the open question is asked of Mara.
- The input names no approver for changing the refund policy text; the draft routes it to the operations lead as the closest named owner and lists it as an open question.

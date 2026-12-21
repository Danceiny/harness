---
name: pinecone-desk-ops
kind: domain
scope: custom
extends: [helpdesk-data-scope]
load_when: checking what a Pinecone Desk seat may read or write in the helpdesk, helpdesk data, or the Deskline snippets
---
# Pinecone Desk operations

What is in scope for the six-person Pinecone Desk team working in its helpdesk account.

## Rules for this company

- May read: the shared helpdesk ticket queue, the FAQ site, the written refund policy and partner order status (read-only).
- May write: ticket replies, FAQ drafts and ticket tags — nothing else in the helpdesk or on the FAQ site.
- Must not touch: payment card numbers, customer passwords, and a full customer address beyond the open ticket.
- Call recordings attached to a ticket: whether they may be read is unknown; a seat does not read them and asks Mara.
- Deskline macros, triggers and snippets live in the helpdesk account. A seat may propose a change to one, but the change is applied by a person.
- Tickets arrive from three partner webshops into the one shared queue; a ticket's partner is recorded in its tag, not in the reply.
- Money approvals go to the finance lead, who has no harness seat yet; until that is fixed, a money approval has no channel to arrive on and the ticket waits.

## Bindings

- `bindings/deskline-snippets.md` — the Deskline language, where snippets live and what a macro may say.
- `bindings/data-scope.md` — the full read / write / must-not-touch list for this company.

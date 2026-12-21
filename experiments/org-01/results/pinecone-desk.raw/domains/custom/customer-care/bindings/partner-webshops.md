---
name: partner-webshops
kind: binding
load_when: a ticket comes from a partner webshop, or a reply would mention a partner's order status
---
# Pinecone Desk partner webshops

Pinecone Desk answers tickets for three partner webshops out of one shared helpdesk queue.

## Bound nouns

- **Partner webshops** — three, named only in the helpdesk account; the input does not list their names.
- **Shared queue** — all three partners' tickets land in the one helpdesk queue and are told apart by ticket tag.
- **Partner order status** — readable, read-only, through the helpdesk.

## Open questions that bind this file

1. Whether partner webshops allow quoting their internal order status to customers is
   unresolved (`industry_constraints.unclear`). Until Mara answers, a reply describes only
   what the customer can already see and never quotes partner-internal status.
2. Whether call recordings attached to a ticket may be read is unresolved (`data_scope.unknown`).
   Until answered, no seat opens them.

## Not in scope

- The partner's internal systems: no seat has access beyond the read-only order status.
- A partner's own terms for refunds: the consumer rule and Pinecone Desk's written refund
  policy govern the reply.

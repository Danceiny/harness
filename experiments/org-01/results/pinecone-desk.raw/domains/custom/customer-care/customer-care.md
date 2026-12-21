---
name: customer-care
kind: domain
scope: custom
extends: [refund-policy, reply-rules]
load_when: working any Pinecone Desk customer ticket, refund request or FAQ update for one of the three partner webshops
---
# Pinecone Desk customer care

This is how the shared refund-policy and reply-rules domains apply to the Pinecone Desk helpdesk: one shared queue for tickets from three partner webshops.

## Rules for this company

- Every Pinecone Desk ticket reply states the order number and never promises a delivery date.
- The 200 USD line in the shared refund policy is Pinecone Desk's line: any refund or goodwill credit above 200 USD, or anything outside the written refund policy, goes to the finance lead before a customer is promised anything.
- Refunds requested within 14 days of delivery for an unused item must be granted, whatever the partner webshop's own habits.
- Whether a partner's internal order status may be quoted to a customer is unresolved; until it is answered, replies describe only what the customer can see and never quote partner-internal status.
- Call recordings attached to a ticket are not read by any seat until the privacy question is answered.
- A repeated question on three or more tickets in one week gets a FAQ draft on the Pinecone Desk FAQ site that week; the draft names the ticket ids and contains no customer data.
- FAQ drafts are never published by a seat; publishing on the FAQ site stays with a person.

## Bindings

- `bindings/refund-thresholds.md` — the 200 USD line, the 14-day window and the approval route.
- `bindings/partner-webshops.md` — the three partner webshops and the unanswered quoting question.
- `bindings/irreversible-actions.md` — the four actions that need approval.

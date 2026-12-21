---
name: helpdesk-data-scope
kind: domain
scope: shared
load_when: reading a ticket, an order lookup or an attachment, or writing anything into a ticket
---
# Helpdesk data scope

A support seat reads what the open ticket needs and nothing more.

## Invariant sentences

- A seat reads the ticket queue, the published policy documents and the order status it is given; it never reads a payment card number or a customer password, and it never repeats either in a reply, a tag or an article.
- A customer's address is used only on the open ticket it belongs to; it is never copied into another ticket, a FAQ draft or a report.
- Order status is read-only: a seat may look it up to answer the ticket and may not alter it.
- When a record type is not on the may-read list, the seat treats it as out of scope and asks a person rather than guessing.
- Text written into a ticket (reply or tag) or into a FAQ draft carries no personal data beyond what the ticket already holds.

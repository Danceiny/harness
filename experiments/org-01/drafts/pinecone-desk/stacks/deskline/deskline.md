---
name: deskline
kind: stack
load_when: writing, changing or proposing a Deskline macro, trigger or snippet for the helpdesk
---
# Deskline: helpdesk macros, triggers and snippets

The helpdesk has its own macro and trigger language called Deskline, and snippets live inside the helpdesk account. This pack is about what those macros may say once they run.

## Rules

- A macro is a reply template, so every macro must satisfy the reply rules: it includes the order-number placeholder, and it contains no delivery-date promise.
- A macro that quotes money — a refund or a goodwill credit — must not be sent without the refund decision note on the ticket.
- Triggers may tag and route a ticket. A trigger does not send a reply that promises money or a date on its own.
- A snippet contains no customer data. Placeholders are filled from the open ticket only.
- A change to a macro or trigger that could break a rule is written up as a proposed change and goes to the operations lead before it is applied in the helpdesk account. Seats may write ticket replies, FAQ drafts and ticket tags; the helpdesk configuration itself is not in a seat's write scope.
- Until the partner-quoting question is answered, no macro quotes a partner webshop's internal order status to a customer.

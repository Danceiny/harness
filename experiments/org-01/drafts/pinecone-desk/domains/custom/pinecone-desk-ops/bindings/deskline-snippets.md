---
name: deskline-snippets
kind: binding
load_when: a Deskline macro, trigger or snippet is being read, proposed, changed or used to answer a ticket
---
# Deskline snippets

Pinecone Desk's helpdesk has a macro and trigger language called **Deskline**. Snippets live in the
helpdesk account, not in a repository.

## Bound nouns

- **Deskline** — the helpdesk macro and trigger language.
- **Macro** — a saved reply template; once sent it is a reply and obeys the reply rules.
- **Trigger** — an automatic tag or route applied to an incoming ticket.
- **Snippet** — a reusable block held in the helpdesk account.

## Rules

- A Deskline macro must include the order-number placeholder and must contain no delivery-date promise.
- A macro that mentions a refund or goodwill credit is only sent when the ticket carries the
  refund decision note.
- A snippet contains no customer data: card numbers, passwords, addresses beyond the open ticket.
- A trigger may tag and route; it does not itself send a promise of money or a date.
- Seats write ticket replies, FAQ drafts and ticket tags. Changing a macro, trigger or snippet in
  the helpdesk account is outside a seat's write scope: the seat proposes the change in writing
  and a person applies it.
- No macro quotes a partner webshop's internal order status until the partner-quoting question is answered.

## Source

- The input names Deskline and where snippets live. It does not supply the snippet contents; read
  them from the helpdesk account before relying on any wording.

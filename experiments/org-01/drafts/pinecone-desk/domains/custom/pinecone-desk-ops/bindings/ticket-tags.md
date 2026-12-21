---
name: ticket-tags
kind: binding
load_when: tagging a ticket, routing a ticket, or checking what a tag may contain
---
# Pinecone Desk ticket tags

Bound nouns for the shared helpdesk-data-scope domain.

| Noun | Meaning for Pinecone Desk |
|---|---|
| Tag | a label on a ticket; seats may write tags, and a tag carries no customer data |
| Partner tag | the tag that records which of the three partner webshops the ticket came from |
| Deskline trigger | an automatic tag or route applied to an incoming ticket; a person applies changes to triggers |

## Rules

- A tag contains no card number, password, or address beyond the open ticket.
- A partner's identity is recorded in the partner tag, not in the reply text.
- A tag never carries a refund decision; the decision note lives on the ticket.

---
name: data-scope
kind: binding
load_when: checking whether a Pinecone Desk seat may read, write or store a piece of helpdesk data
---
# Pinecone Desk data scope

Bound nouns for the shared helpdesk-data-scope domain.

## May read

- the shared helpdesk ticket queue
- the FAQ site
- the written refund policy
- partner order status (read-only)

## May write

- ticket replies
- FAQ drafts
- ticket tags

## Must not touch

- payment card numbers
- customer passwords
- a full customer address beyond the open ticket

## Unknown — treated as not allowed until Mara answers

- whether call recordings attached to a ticket may be read
- which regional privacy rule applies to those recordings

## Notes

- Refund decisions need the written refund policy and order status only; no seat has finance access.
- The helpdesk account and the FAQ site have no git repository behind them
  (`existing_assets.repo`), so no pack or binding is stored in a company repository today.

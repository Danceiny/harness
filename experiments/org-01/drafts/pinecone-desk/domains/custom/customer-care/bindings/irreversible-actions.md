---
name: irreversible-actions
kind: binding
load_when: an action on this list is proposed, or a seat is unsure whether an action needs approval
---
# Pinecone Desk irreversible actions

Four actions are irreversible for Pinecone Desk. Each needs recorded approval before it happens.

| Action | Approver named in the input | Channel |
| --- | --- | --- |
| Any refund or goodwill credit above 200 USD | finance lead | none yet — the finance lead has no harness seat (`approval_requirements.missing`) |
| Deleting a customer account | operations lead (Mara) | operations lead |
| Sending a mass e-mail to more than 50 customers | operations lead (Mara) | operations lead |
| Changing the refund policy text | **not named** — open question | finance lead is the closest named money approver, but this is unconfirmed |

## Rules

- A seat never performs an irreversible action itself; it prepares the request and escalates.
- "Above 200 USD" is read per request, not per credit: several smaller credits for one
  request count as one amount.
- A mass e-mail is measured by recipients, not by messages; more than 50 customers means 51 or more.
- Deleting a customer account includes any helpdesk action that removes the customer record.
- If the action is not on this list and not clearly reversible, it goes to Mara before it is done.

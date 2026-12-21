---
name: refund-thresholds
kind: binding
load_when: a refund or goodwill credit is being decided for a Pinecone Desk customer
---
# Pinecone Desk refund thresholds

Bound nouns for the shared refund-policy domain.

| Rule | Value for Pinecone Desk | Source |
| --- | --- | --- |
| Consumer rule | A refund requested within 14 days of delivery must be granted if the item is unused | industry_constraints.known |
| Approval line | Any refund or goodwill credit above 200 USD | approval_requirements.irreversible |
| Money approver | finance lead — no harness seat yet, so the approval channel is open | approval_requirements.approvers.money; approval_requirements.missing |
| Policy text | The written refund policy held by Pinecone Desk; changing it is itself irreversible | goals G2; data_scope.may_read |
| Reply wording | State the order number; never promise a delivery date | industry_constraints.known |

Note: the written refund policy text itself was not supplied in the input. Where a request
falls outside the two rules above, the reviewer reads the written policy and, if it does not
settle the case, escalates rather than inferring a clause.

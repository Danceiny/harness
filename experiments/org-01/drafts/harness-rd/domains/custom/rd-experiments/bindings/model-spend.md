---
name: model-spend
kind: binding
load_when: a round plans model calls, or spend would push monthly spend past the unresolved budget question
---
# Model spend (Danceiny/harness)

Bound nouns for the shared data-boundaries domain, from `budget` in the input.

| Budget line | Value in the input | Note |
|---|---|---|
| `budget.monthly_usd` | 120 USD | ceiling for seats + tokens |
| `budget.token_usd_per_month` | 60 USD | model calls |
| `people.existing[0].monthly_cost_usd` | 90 USD | the existing `default` seat |
| Estimated new seat | 40 USD/month | from `budget.notes` |
| `people.to_hire.budget_usd_per_month` | 60 USD | for new seats |
| `people.to_hire.max_new_seats` | 2 | |

## Rules

- The draft's arithmetic (90 + 40 + 60 = 190 USD/month against 120; two new seats 2 x 40 = 80 USD against 60) is an open `budget_conflict` question.
- Until the repository owner answers it, a round states its model-spend ceiling up front and pauses before exceeding 60 USD/month in total.
- A round records actual cost from the model envelope (`total_cost_usd`, `num_turns`, wall time) in its report.

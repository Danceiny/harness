# Open questions

Each one needs an answer from the named person before the draft can be approved.

1. **[budget_conflict]** Should the new-seat plan be cut to two seats (2 × 110 = 220 USD, inside the 250 USD to_hire budget), or is the 250 USD to_hire budget wrong when budget.notes estimates three new seats at 3 × 110 = 330 USD?
   - Who answers: Mara (founder / operations lead), with the finance lead
   - Evidence: people.to_hire.budget_usd_per_month = 250, people.to_hire.max_new_seats = 3, budget.notes = 'Three new seats are estimated at 110 USD each per month'; 3 × 110 = 330 > 250 by 80 USD. This draft proposes 2 new seats: 2 × 110 = 220 ≤ 250.
2. **[budget_conflict]** With the 150 USD token estimate, does the monthly budget rise to cover 110 USD triage + 2 × 110 USD new seats + 150 USD tokens = 480 USD, or must the draft be cut to one new seat (110 + 110 + 150 = 370 USD)?
   - Who answers: Mara (founder / operations lead), with the finance lead
   - Evidence: budget.monthly_usd = 400, budget.token_usd_per_month = 150, budget.notes existing triage = 110 USD. Draft: 110 + 2 × 110 + 150 = 480 > 400 by 80 USD. With the three new seats named in budget.notes: 110 + 3 × 110 + 150 = 590 > 400 by 190 USD. One new seat fits: 110 + 110 + 150 = 370 ≤ 400.
3. **[missing_permission]** Who will hold the harness seat that receives money approvals for refunds and goodwill credits above 200 USD, and on what channel will those approvals arrive, now that the finance lead has no seat?
   - Who answers: Mara (operations lead), with the finance lead
   - Evidence: approval_requirements.missing: 'the finance lead has no harness seat yet, so a money approval has no channel to arrive on'; approval_requirements.approvers.money = 'finance lead'; approval_requirements.irreversible includes 'any refund or goodwill credit above 200 USD'.
4. **[missing_permission]** Who approves a change to the refund policy text, since that change is listed as irreversible but approval_requirements.approvers names no approver for it?
   - Who answers: Mara (operations lead)
   - Evidence: approval_requirements.irreversible includes 'changing the refund policy text'; approval_requirements.approvers lists only money = finance lead, data-loss = operations lead, external-message = operations lead.
5. **[unclear_industry_constraint]** Which regional privacy rule applies to call recordings attached to tickets, and what does that rule require before a seat may read them?
   - Who answers: Mara (operations lead), with a privacy adviser
   - Evidence: industry_constraints.unclear: 'which regional privacy rule applies to call recordings attached to tickets'; data_scope.unknown: 'whether call recordings attached to a ticket may be read'; the input names no region or privacy rule, so the draft treats recordings as unread until answered.
6. **[unclear_industry_constraint]** Do the three partner webshops allow their internal order status to be quoted to customers in ticket replies?
   - Who answers: Mara (operations lead), with the three partner webshops
   - Evidence: industry_constraints.unclear: 'whether partner webshops allow quoting their internal order status to customers'; data_scope.may_read includes 'partner order status (read-only)' but no input rule allows repeating it in a reply; the draft forbids quoting it until answered.
7. **[other]** Until the privacy-rule question is answered, may any seat read call recordings attached to tickets, or are recordings out of scope for now?
   - Who answers: Mara (operations lead)
   - Evidence: data_scope.unknown: 'whether call recordings attached to a ticket may be read'; data_scope.must_not_touch does not mention recordings and data_scope.may_read does not include them, so the draft assumes no seat reads them.
8. **[other]** Where will the harness project file and the org packs be kept, given that the company has no git repository of its own?
   - Who answers: Mara (operations lead)
   - Evidence: existing_assets.repo: 'none; the company has a helpdesk account and a FAQ site, no git repository of its own'; existing_assets.packs: 'none'; the draft site.project.toml proposes a .harness/project.toml and a pack remote that have no repository to live in yet.
9. **[other]** Who publishes an FAQ draft to the FAQ site once triage writes it, since data_scope.may_write allows FAQ drafts only and goal G3 asks for the FAQ article to be updated within the same week?
   - Who answers: Mara (operations lead)
   - Evidence: goals G3: 'The FAQ article for every repeated question is updated within the same week'; data_scope.may_write = ['ticket replies', 'FAQ drafts', 'ticket tags'] — no FAQ publish or site-edit permission is granted to any seat.

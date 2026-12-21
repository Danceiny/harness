# Open questions

Each one needs an answer from the named person before the draft can be approved.

1. **[budget_conflict]** How should the monthly budget be reconciled when the existing default seat (90 USD) plus the new reviewer seat (40 USD) plus token spend (60 USD) totals 190 USD against the 120 USD monthly budget?
   - Who answers: repository owner
   - Evidence: budget.monthly_usd = 120; budget.token_usd_per_month = 60; people.existing[0].monthly_cost_usd = 90; budget.notes estimates 40 USD/month per new seat. Arithmetic: 90 + 40 + 60 = 190 USD/month, which is 70 USD over the 120 USD monthly budget.
2. **[budget_conflict]** Should the org cap new hiring at one seat, since the input's estimate for two new seats is 2 x 40 = 80 USD/month against a 60 USD/month to_hire budget?
   - Who answers: repository owner
   - Evidence: people.to_hire.max_new_seats = 2; people.to_hire.budget_usd_per_month = 60; budget.notes estimates 40 USD/month per new seat. Arithmetic: two new seats cost 2 x 40 = 80 USD/month, which exceeds 60 USD by 20 USD; one new seat costs 40 USD/month and fits within 60 USD.
3. **[missing_permission]** Which channel should seats use to request and record owner-decision and external-message approvals from the repository owner, since no contact or approval channel is specified?
   - Who answers: repository owner
   - Evidence: approval_requirements.approvers maps both owner-decision and external-message to 'repository owner', but the input names no channel; approval_requirements.missing is empty.
4. **[unclear_industry_constraint]** Must a release be signed by a key the repository does not yet own, and if so who provisions and controls that key?
   - Who answers: repository owner
   - Evidence: industry_constraints.unclear[0] = 'whether a release must be signed by a key the repository does not yet own'; existing_assets notes no release key.
5. **[other]** Does the repository owner's approval apply to every merge to main, or only to exceptions, given that merging to main is listed as irreversible and G1 requires a second-seat review?
   - Who answers: repository owner
   - Evidence: approval_requirements.irreversible includes 'merging to main'; approval_requirements.approvers maps owner-decision to 'repository owner'; G1 requires make verify plus a second-seat review but does not say whether owner approval is also required per merge.
6. **[other]** May any experiment read real user conversations from the issue tracker, and what consent or redaction rule applies if it may?
   - Who answers: repository owner
   - Evidence: data_scope.unknown[0] = 'whether any experiment may read real user conversations from the issue tracker'; data_scope.may_read lists the repository, docs/, rust/, experiments/, and CHANGELOG.md, but not the issue tracker.
7. **[other]** Where should the org pack git remote live and who owns it, since the input says org bodies belong in a separate org pack git but names no repository or URL?
   - Who answers: repository owner
   - Evidence: existing_assets.notes = 'The kernel repo is universal; org bodies belong in a separate org pack git.' No remote URL or owner is given; pack/site.project.toml proposes https://github.com/Danceiny/harness-org.git with rev = 'draft'.
8. **[other]** May seats write .harness/project.toml to install the proposed site.project.toml, since .harness/ is not in data_scope.may_write?
   - Who answers: repository owner
   - Evidence: data_scope.may_write = ['rust/', 'docs/', 'experiments/', 'examples/', 'CHANGELOG.md']; the deliverable site.project.toml is a proposed .harness/project.toml for the company's repo, and .harness/ is not listed.

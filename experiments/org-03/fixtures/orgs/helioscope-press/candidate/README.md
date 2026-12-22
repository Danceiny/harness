# Helioscope Press org pack — candidate 2026.12.21

This candidate adds the `release-review` custom domain to the Helioscope Press pack, generated
locally in Helioscope Press from the owner's correction M-1. It is a candidate: `approval.json` says
`approved: false` and `in_force: false`; nothing here is in force until the owner approves it.

- `domains/custom/release-review/release-review.md` — the rule and its check.
- `domains/custom/release-review/bindings/` — the nouns the rule binds (releases, reviews, second seat, scope, revoke).
- `checks/review-check.sh` — the regression test the rule names; a site copies it to `scripts/review-check.sh`.
- `site.project.toml` — the proposed site contract with the `release-second-review` Definition-of-Done item.

# harness R&D org pack (draft)

Org pack for harness R&D (Danceiny/harness): one Rust binary and its docs, shipping verification-gated changes to main.

- `manifest.toml` lists the craft, stack, shared domain, and custom domain packs; `rd-delivery` and `rd-experiments` bind the company's nouns under `bindings/`.
- `site.project.toml` is the proposed `.harness/project.toml` for this repository (`rev = "draft"`).
- `seats.json` and the root `draft.json` describe the maintainer (reused `default` seat) and the new reviewer seat, plus the open questions.
- Approval state is in `approval.json`: `approved: false`, `in_force: false`. Nothing here takes effect until the repository owner approves it.
- Open questions (budget 190 vs 120 USD/month, hiring 80 vs 60 USD/month, approval channel, release signing, issue-tracker data, org pack remote) must be answered before approval.

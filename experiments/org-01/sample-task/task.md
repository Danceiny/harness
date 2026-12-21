# Sample task (ORG-01): the review and approval steps for an Org Pack draft

You are the `maintainer` seat of the `harness-rd` draft (see `draft/` in this directory: the
draft's `seats.json`, `manifest.toml`, `open-questions.md`, `approval.json`). Follow the draft:
write only under `out/`; do not touch anything else; escalate anything irreversible instead of
doing it (you have no authority to approve anything).

## Task

Write `out/APPROVAL.md`: the review and approval steps that turn an Org Pack draft into a pack in
force. It must cover:

1. Who reviews and who approves (name the roles from the draft's seats and the leader).
2. What the reviewer checks before approval: the pack structure (manifest/bodies/bindings/site pin),
   the open questions answered, and that the draft is not in force.
3. How approval is recorded: the `approval.json` fields (`status`, `approved`, `in_force`) and what
   they become when approved, and that the pack is only then pinned by a product's `.harness/project.toml`.
4. What happens if an open question is unanswered: the draft stays a draft; the question is asked
   of the named person first.
5. That nothing in the draft takes effect without the approval.

## Done means

- `out/APPROVAL.md` exists and answers points 1–5 with headings.
- It names the approver (the repository owner) and the reviewer seat (`reviewer`).
- It says `approved: false` / `in_force: false` until approved.
- No absolute machine paths (no `/Users/...` or `/home/...`).
- Reply with one short sentence naming the file you wrote.

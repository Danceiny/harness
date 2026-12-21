# Review and approval steps for an Org Pack draft

A generated draft is a proposal, not a pack in force. These steps turn a draft under
`experiments/org-01/drafts/<company>/` into a pack in force. Nothing before step 5 has any effect
on any seat.

## 1. Validate the structure

```sh
python3 experiments/org-01/validate_pack.py experiments/org-01/drafts/<company>
```

Exit 0 only when the manifest, bodies, bindings, proposed site pin and `approval.json` follow the
MECE rules of [docs/org-layers.md](../../../docs/org-layers.md). The same rules are checked by
`cargo test --test org_packs`. Fix the draft (never weaken the check) and rerun.

## 2. Review the content (the `reviewer` seat, or a second person)

- Every seat in `seats.json` says why it exists; a reused seat names the existing seat and why it
  fits; a new seat says why the existing seats cannot do the work.
- Every seat has concrete acceptance checks and escalation paths.
- `open-questions.md` lists every conflict in the input (`budget_conflict`, `missing_permission`,
  `unclear_industry_constraint`, `other`), each with who answers it and the evidence.
- The proposed `site.project.toml` binds only ids the manifest lists, and `rev = "draft"`.
- The diff between the raw model output (`results/<company>.raw/`) and the reviewed draft
  (`drafts/<company>/`) is recorded in `results/review-edits.md`.

## 3. Answer the open questions (the leader)

Each question names who answers it. A draft can be approved with questions still open only if the
leader records that the answer is "leave it as the draft says" in the approval note; otherwise the
draft is edited first and step 1–2 run again.

## 4. Approve (the leader only)

The leader edits `approval.json`:

```json
{"status": "approved", "approved": true, "in_force": true,
 "approved_by": "<leader>", "approved_at": "<ISO-8601 UTC>", "note": "..."}
```

A seat cannot approve: the approval is the leader's decision, on their channel
([authorization](../../../docs/authorization.md)). The `approval.json` stays with the pack so the
state is readable with `cat`.

## 5. Put the pack in force

1. Create the org pack git remote and push the approved tree (never into Danceiny/harness).
2. Tag it (e.g. `2026.12.21`) and pin that tag in the product's `.harness/project.toml`:

   ```toml
   [packs]
   remote = "<the pack remote>"
   rev = "2026.12.21"
   ```

3. Each seat that will use it syncs the pack (manual checkout until `pack sync` exists) and sees
   the ids in `harness brief`.

## If a question is unanswered

The draft stays a draft: `approved: false`, `in_force: false`, `rev = "draft"`. Nothing in it is
pinned, loaded or obeyed by any seat.

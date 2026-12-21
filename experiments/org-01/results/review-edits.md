# Review pass: raw model output → reviewed draft

The model wrote each draft in one headless call (`results/<company>.response.json`; the raw files
are re-materialized under `results/<company>.raw/` by
`generate.py --from-response results/<company>.response.json --out results/<company>.raw`). The
reviewed drafts under `drafts/<company>/` differ from the raw output only in the edits below,
all made by the experiment owner (not the model) on 2026-12-21 after running
`validate_pack.py` and loading the proposed `site.project.toml` with the real binary.

## harness-rd (raw → reviewed)

| Edit | Why |
|---|---|
| Removed `craft/evidence-artifacts/evidence-artifacts.md` | The model left a superseded note file under `craft/` that the manifest does not list — an orphan directory (`validate_pack.py`: "orphan directory craft/evidence-artifacts is not in manifest.toml"). Its rules are already in `craft/verify-before-merge` and `domains/custom/rd-experiments`. |
| Added `domains/custom/rd-delivery/bindings/releases.md` | `rd-delivery/bindings/` held 4 files; the MECE rule is 5–9 (`docs/org-layers.md`). |
| Added `domains/custom/rd-experiments/bindings/{rsi-round,model-spend,review-seat}.md` | `rd-experiments/bindings/` held 2 files; now 5. |
| Fixed `README.md` reference | The raw README named a root `draft.json` that does not exist in the draft (the model's scratch file); it now names `seats.json` and `open-questions.md`. |
| Rewrote `site.project.toml` | The raw file wrote its checks as `check = "…"` (6 items) and `seat = "…"`. Harness reads a project `[[dod.item]]` only when it has `run` (a command); `check` and text-only items are silently skipped (`rust/src/tasks.rs` `evaluate`: `if command.is_empty() { continue; }`). The reviewed file keeps only the check that is a real command (`allowed-paths`, verified with the binary: FAIL on a stray path, PASS when only allowed paths changed) and leaves the other five checks in `seats.json` acceptance and the pack bodies. |

## pinecone-desk (raw → reviewed)

| Edit | Why |
|---|---|
| Added `domains/custom/customer-care/bindings/{reply-templates,escalation-map}.md` | `customer-care/bindings/` held 3 files; now 5. |
| Added `domains/custom/pinecone-desk-ops/bindings/{approval-channels,ticket-tags,faq-site}.md` | `pinecone-desk-ops/bindings/` held 2 files; now 5. |
| Rewrote `site.project.toml` | The raw file put a prose sentence in `[gates].verify` (`check that every reply states …`), which the binary ran with `sh -c` and failed with `sh: check: command not found`; and its 6 `[[dod.item]]` entries had `text` + `evidence` but no `run`, so harness skipped all of them. The reviewed file names the scripts the company repo must provide (`sh scripts/verify-helpdesk.sh`, `sh scripts/dod/<id>.sh`) and keeps the same `text`; the binary now lists all six items as project DoD items (FAIL until the scripts exist — the expected state before the repo exists). |

Nothing else in the raw output was edited: `manifest.toml`, `seats.json`, `open-questions.md`,
`approval.json`, `README.md`, and every raw pack body and binding are byte-identical to the raw
output (`diff -rq results/<company>.raw drafts/<company>` lists only the lines above).

## What the model got right without edits

- Both manifests follow the MECE tree: unique ids, kind/scope/path agree, custom domains extend
  shared ids in the same manifest, bodies carry matching front matter, shared bodies carry no
  company proper noun.
- Both drafts found the budget conflicts and the unclear industry constraints; pinecone-desk
  also found the missing money-approval channel (`approval_requirements.missing`).
- Both kept `approval.json` at `approved: false`, `in_force: false`, `rev = "draft"`.
- Seats, responsibilities, acceptance and escalation differ between the two companies.

# Review and approval of the `harness-rd` Org Pack draft

How the `harness-rd` Org Pack draft becomes a pack in force: who reviews it, what the reviewer
checks, how approval is recorded, what happens to unanswered open questions, and when anything
in it starts to take effect.

Source files referenced: `experiments/org-01/drafts/harness-rd/seats.json`, `experiments/org-01/drafts/harness-rd/manifest.toml`, `experiments/org-01/drafts/harness-rd/open-questions.md`,
`experiments/org-01/drafts/harness-rd/approval.json`, `experiments/org-01/drafts/harness-rd/site.project.toml`, and the draft bodies under `experiments/org-01/drafts/harness-rd/`.

## 1. Who reviews and who approves

| Role | Who | What they do | What they must not do |
|---|---|---|---|
| Author seat | `maintainer` (the reused `default` seat) | Prepares the draft, answers reviewer findings, and asks the open questions of the named person. | Review or approve its own draft; approve anything; edit `approval.json`. |
| Reviewer seat | `reviewer` (the new independent second seat) | Reviews the draft against the checks in section 2 and records the decision: approve (recommend for approval) or block, with the reviewed revision, the verification result, and any findings. | Approve the pack, merge, tag, release, or act as approver. |
| Leader / approver | repository owner | Answers every open question, records the approval, and alone decides any irreversible action (merge to main, tag or release, force-push or branch deletion, edit of a real `~/.harness` home, external message). | — |

- The reviewer is not the author: the `default` seat (reused as `maintainer`) wrote the draft and
  cannot be its independent reviewer, and the repository owner is the escalation approver, not a
  per-change review seat (`experiments/org-01/drafts/harness-rd/seats.json`, `reviewer.why`).
- Per `experiments/org-01/drafts/harness-rd/domains/custom/rd-delivery/bindings/approvers.md`, `owner-decision` and
  `external-message` decisions, merges to main, releases, force-push/branch deletion, and real
  `~/.harness` edits all belong to the repository owner.
- The reviewer's sign-off is a prerequisite, not the approval itself: the pack is approved only by
  the repository owner recording it (section 3).
- Note: the only channel for approaching the repository owner is itself open question 3 in
  `experiments/org-01/drafts/harness-rd/open-questions.md`; no channel may be assumed until the repository owner names one.

## 2. What the reviewer checks before the draft can be approved

The `reviewer` seat checks all of the following and records the result for each. Any failed check
is a block, not a pass with a note.

### 2.1 Pack structure: manifest, bodies, bindings, site pin

- **Manifest (`experiments/org-01/drafts/harness-rd/manifest.toml`)**: parses as TOML; declares `[org]` with `id = "harness-rd"`
  and `name = "harness R&D (Danceiny/harness)"`; every `[[pack]]` entry has `id`, `kind`, `path`,
  and (for domain packs) `scope`.
- **Bodies**: every `path` in the manifest resolves to an existing directory whose body file exists
  and whose front matter (`name`, `kind`, `scope` where present, `load_when`) matches the manifest
  entry. The craft (`verify-before-merge`), stack (`rust-1-85`, `make-verify`), shared domain
  (`review-gate`, `release-safety`, `data-boundaries`, `kernel-boundary`), and custom domain
  (`rd-delivery`, `rd-experiments`) packs are all present.
- **Extensions and bindings**: each custom domain pack's `extends` list names shared domain packs
  that exist in the same manifest (`rd-delivery` extends `review-gate`, `release-safety`;
  `rd-experiments` extends `review-gate`, `data-boundaries`). Each custom domain pack binds the
  organization's nouns in its `bindings/` files rather than editing a shared body, keeping
  organization-specific knowledge out of the universal kernel (`kernel-boundary`):
  - `rd-delivery/bindings/`: `approvers.md`, `license.md`, `repo-paths.md`, `releases.md`,
    `verify-command.md`.
  - `rd-experiments/bindings/`: `data-unknowns.md`, `experiment-scope.md`, `model-spend.md`,
    `review-seat.md`, `rsi-round.md`.
- **Site pin (`experiments/org-01/drafts/harness-rd/site.project.toml`)**: is presented only as a proposed `.harness/project.toml`,
  not an installed one; its `[packs]` pin names the org pack remote and
  `rev = "draft"` (not an approved revision); its `[domains]` and `[stacks]` id lists match the
  manifest; its `[gates] verify = "make verify"` and `[[dod.item]] allowed-paths` command agree with
  `verify-command.md` and `repo-paths.md`. The proposed remote and its ownership are open question 7,
  and writing `.harness/project.toml` is outside `data_scope.may_write` (open question 8), so the
  reviewer confirms the pin is still marked draft and is not installed anywhere.
- **Seats (`experiments/org-01/drafts/harness-rd/seats.json`)**: defines exactly the two seats (`maintainer`, reusing `default`,
  and `reviewer`), each with `role`, acceptance criteria, and escalation rules consistent with the
  bodies and bindings.
- **Consistency with the draft's own constraints**: every file that speaks to the pack's state says
  it is a draft (`approval.json`, `site.project.toml` comment, `README.md`).

### 2.2 Open questions answered

- `experiments/org-01/drafts/harness-rd/open-questions.md` lists 8 questions; each names the person who must answer it (in every
  case, the repository owner).
- Before approval, the reviewer confirms each of the 8 has a written answer from the named person,
  and that the draft bodies, `seats.json`, `site.project.toml`, and `approval.json` have been
  updated to match the answers:
  1. `budget_conflict`: reconciling 90 + 40 + 60 = 190 USD/month against the 120 USD/month budget.
  2. `budget_conflict`: whether new hiring is capped at one seat (2 x 40 = 80 USD/month against 60).
  3. `missing_permission`: the channel for requesting and recording owner-decision and
     external-message approvals.
  4. `unclear_industry_constraint`: whether a release must be signed by a key the repository does
     not yet own, and who provisions and controls it.
  5. `other`: whether the repository owner's approval applies to every merge to main or only to
     exceptions.
  6. `other`: whether any experiment may read real user conversations from the issue tracker, and
     the consent or redaction rule if so.
  7. `other`: where the org pack git remote lives and who owns it.
  8. `other`: whether seats may write `.harness/project.toml` to install the proposed site pin.
- If an answer changes a rule in a body or binding, the reviewer re-checks that change under 2.1.
- A reviewer finding or a missing answer is recorded as a block; the reviewer does not waive an
  open question on the repository owner's behalf.

### 2.3 The draft is not in force

- The reviewer confirms `experiments/org-01/drafts/harness-rd/approval.json` still reads `"status": "draft"`, `"approved": false`,
  `"in_force": false` while the review is in progress, and that nothing in the draft claims
  otherwise.
- The reviewer confirms `experiments/org-01/drafts/harness-rd/site.project.toml` is not installed as any product's
  `.harness/project.toml`, its pin is still `rev = "draft"`, and no consumer has been pointed at
  the draft.
- The reviewer confirms the draft itself took no irreversible action (no merge to main, no tag or
  release, no force-push or branch deletion, no edit of a real `~/.harness` home, no external
  message) on the strength of the draft.

### 2.4 Reviewer output

The reviewer records: the reviewed commit SHA of the draft, the result of each check above, the
list of blocking findings (if any), and a decision of approve (forward to the repository owner) or
block. Per `review-gate`, the reviewer records the reviewed revision, the verification result, and
the decision.

## 3. How approval is recorded

Approval is recorded by the **repository owner** in `approval.json`. The `maintainer` and `reviewer`
seats do not edit the approval fields; the maintainer may only prepare a proposed change for the
repository owner to confirm.

Current state of `experiments/org-01/drafts/harness-rd/approval.json`:

```json
{
  "status": "draft",
  "approved": false,
  "in_force": false
}
```

| Field | While a draft (now) | After the repository owner approves |
|---|---|---|
| `status` | `"draft"` | `"approved"` |
| `approved` | `false` | `true` |
| `in_force` | `false` | `true` |
| `note` | States that the draft is not approved and not in force until the open questions are resolved and approval is recorded. | Replaced with the approval record: who approved (repository owner), the date, and where the written answers to the 8 open questions are kept. |

- The approval is recorded only after: (a) the `reviewer` seat has recorded its approve decision per
  section 2, and (b) the repository owner has given written answers to all 8 open questions.
- `approved: false` and `in_force: false` remain in place, unchanged, until that moment. No partial
  state is valid.
- **Pinning by a product's `.harness/project.toml` happens only after this recording.** Until then
  `experiments/org-01/drafts/harness-rd/site.project.toml` is a proposal with `rev = "draft"` and is not installed. Only once
  `approval.json` shows `status: "approved"`, `approved: true`, `in_force: true` may a product
  (here, Danceiny/harness) pin the pack in its `.harness/project.toml`: the `[packs]` remote
  confirmed under open question 7, `rev` set to the approved pack revision, and the `[domains]`,
  `[stacks]`, and `[gates]` entries taken from the approved `site.project.toml`. Writing
  `.harness/project.toml` still requires the repository owner's permission under open question 8,
  because `.harness/` is not in `data_scope.may_write`.
- Merging the approved pack change, tagging, or releasing remain separate owner decisions
  (`approvers.md`, `review-gate`).

## 4. If an open question is unanswered

- The draft **stays a draft**: `status` remains `"draft"`, `approved` remains `false`, `in_force`
  remains `false`, and no product pins it.
- The question is **asked of the named person first** — for every one of the 8 questions in
  `experiments/org-01/drafts/harness-rd/open-questions.md`, the repository owner. It is not answered by the `maintainer`, the
  `reviewer`, or by assumption; the reviewer does not fill it in.
- Until answered, the draft's own interim rules hold and are not relaxed:
  - the budget conflict keeps the model-spend pause at 60 USD/month (`model-spend.md`);
  - the issue tracker and real `~/.harness` homes stay off limits to experiments
    (`data-unknowns.md`, `data-boundaries`);
  - no release is tagged or published while the signing-key question is open (`releases.md`);
  - no channel is assumed for owner decisions while the channel question is open;
  - the draft remote and `rev = "draft"` are not treated as a real pin while the remote question is
    open;
  - `.harness/` is not written while the write-permission question is open.
- If the named person cannot be reached or does not answer, that is an escalation and the draft
  stays a draft; silence is not approval.

## 5. Nothing in the draft takes effect without the approval

- Nothing in the `harness-rd` draft takes effect — no pack body, binding, seat definition, gate,
  site pin, or rule — until the repository owner records the approval in `approval.json` as
  described in section 3.
- While `approved: false` and `in_force: false`, the draft is a proposal only: `rev` stays `"draft"`,
  `site.project.toml` is not installed, no product `.harness/project.toml` pins it, and no seat
  gains authority from it.
- Reviewer sign-off alone does not bring any part of it into force, and neither does partial
  resolution of the open questions.
- This document describes the process only; it is written by the `maintainer` seat and approves
  nothing.

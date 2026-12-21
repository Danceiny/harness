---
name: verify-before-merge
kind: craft
load_when: when preparing any change to the Rust binary or shipped text for review
---
# Verify Before Merge

A change reaches the main branch only through a verified, reviewed path. Authoring and review are separate acts: the seat that wrote the change does not approve it.

- Run the repository's verification command on the exact revision being proposed; a passing run from an earlier revision does not count.
- Attach the full command output and the commit SHA to the review request; a summary without output is not evidence.
- If verification fails, the change is not ready for review; fix it, or record why the failure is pre-existing and unrelated.
- Review the diff's file list, not only the diff: reject changes that write outside the allowed paths or touch the main branch directly.
- Push to a feature branch only; the merge to main is a separate, approved action.
- A second seat, not the author, records the review decision and may block on missing evidence.

## Experiments and claims

- An experiment ships as a reviewable artifact with evidence, never as an unverified claim.
- The artifact names the question, the command that ran, the inputs, the captured output, and the revision it ran on.
- Claims in the artifact must match captured output; mark anything not measured as a hypothesis.
- An experiment that would read personal data is not run until the data boundary is answered in writing.


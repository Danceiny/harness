---
name: release-safety
kind: domain
scope: shared
load_when: when a change touches release process, versioning, or published artifacts
---
# Release Safety

- Tagging or publishing a release is an irreversible action and needs the owner's approval before it happens.
- Shipped text keeps the project's license header rules; a change that removes or alters a header is blocked.
- Force-pushing or deleting a branch needs the owner's approval and is never done to rewrite shared history.
- A release that requires signing waits until the signing-key rule is stated in writing.
- No seat edits the real home directory of any person.

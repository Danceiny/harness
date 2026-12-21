---
name: releases
kind: binding
load_when: a release, tag, version bump, or CHANGELOG entry is proposed
---
# Releases (Danceiny/harness)

Bound nouns for the shared release-safety domain.

| Noun | Where it lives | Rule |
|---|---|---|
| Release tag | `v*` tag pushed to the remote | Irreversible: repository owner approval before the tag is pushed |
| Release workflow | `.github/workflows/release.yml` | Builds the four platform binaries and `SHA256SUMS` on a `v*` tag |
| Version | `rust/Cargo.toml` `version` and the plugin manifest | Kept in agreement by a test |
| CHANGELOG | `CHANGELOG.md` under `## [Unreleased]` | Every behaviour change adds a line there in the same PR |
| Signing key | none yet | Whether a release must be signed by a key the repository does not yet own is an open question |

## Rules

- A seat never pushes a tag, publishes a release, or force-pushes a branch; it prepares the change and escalates to the repository owner.
- No release is tagged or published until the repository owner answers the signing-key question.
- A version bump and its CHANGELOG entry travel in the same reviewed change.

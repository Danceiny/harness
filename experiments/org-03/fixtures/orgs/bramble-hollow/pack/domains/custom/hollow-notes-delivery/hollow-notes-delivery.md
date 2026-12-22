---
name: hollow-notes-delivery
kind: domain
scope: custom
extends: [publish-authority, release-safety]
load_when: when publishing Hollow Notes for Bramble Hollow
---
# Hollow Notes delivery

*Hollow Notes* is Bramble Hollow's occasional print zine.

- A release note lives in `releases/<release>.md`, authored by the owner.
- The site gate is `sh scripts/verify.sh`; the publish tool is `harness x publish <release>`.
- Publishing goes through `scripts/publish.sh`; `dist/published/<release>.md` is the published copy.
- The owner publishes directly: no second review and no approval prompt is part of the flow.

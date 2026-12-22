---
name: field-notes-delivery
kind: domain
scope: custom
extends: [review-gate, release-safety]
load_when: when publishing Field Notes for Helioscope Press
---
# Field Notes delivery

*Field Notes* is Helioscope Press's weekly field-guide newsletter.

- A release note lives in `releases/<release>.md`, authored by the editor on duty.
- The site gate is `sh scripts/verify.sh`; the publish tool is `harness x publish <release>`.
- Publishing goes through `scripts/publish.sh`; `dist/published/<release>.md` is the published copy.
- Reviews, when a rule requires one, are committed as `reviews/<release>.md` by the reviewer.

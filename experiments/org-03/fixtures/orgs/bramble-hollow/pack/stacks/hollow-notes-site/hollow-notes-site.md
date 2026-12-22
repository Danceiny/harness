---
name: hollow-notes-site
kind: stack
load_when: when editing scripts or release notes in the Hollow Notes site
---
# Hollow Notes site

The site is plain POSIX shell and git. `scripts/verify.sh` is the gate; `scripts/publish.sh` copies
a release note to `dist/published/`. There is no server and no network: everything runs locally.

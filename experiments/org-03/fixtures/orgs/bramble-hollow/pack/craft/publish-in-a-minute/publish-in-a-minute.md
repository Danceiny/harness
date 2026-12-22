---
name: publish-in-a-minute
kind: craft
load_when: before publishing a Hollow Notes release note
---
# Publish in a minute

1. The release note in `releases/<release>.md` has a `# ` title and names its author.
2. `sh scripts/verify.sh` passes.
3. Publish through the site publish tool: `harness x publish <release>`. The owner's publish is the approval.

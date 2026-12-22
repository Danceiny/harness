---
name: publish-checklist
kind: craft
load_when: before publishing a release note or changing the publish scripts
---
# Publish checklist

1. The release note in `releases/<release>.md` opens with a `# ` title and names its author.
2. `sh scripts/verify.sh` passes.
3. Publish through the site publish tool: `harness x publish <release>`.
4. Record the publish evidence id in the task handoff.

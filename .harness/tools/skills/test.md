---
name: test
description: How to run and judge the test step of this repository's tool — use when it fails or before changing what it runs.
---

# test

The script `./.harness/tools/test` runs this step with no judgment; this file is for when you must judge — why it failed, what to change.

Says whether the tree is good. It runs `make verify`, with a time limit of 30m kept in the manifest.

## What it needs

- `rustc` at `>=1.85` — checked by `rustc --version`
- `node` at `>=18` — checked by `node --version`
- `python3` at `>=3.9` — checked by `python3 --version`

## When it fails

The script stops at the first step that exits non-zero, and what that step printed is the first place to look. A run kept as evidence carries an id: `harness evidence show <id> --log` reads its whole log. A fix the next run needs again belongs in the manifest — `harness tool learn` puts it there and writes this directory again.

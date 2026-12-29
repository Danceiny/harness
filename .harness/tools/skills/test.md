---
name: test
description: How to run and judge the test step of this repository's tool — use when it fails or before changing what it runs.
---

# test

The script `./.harness/tools/test` runs this step with no judgment; this file is for when you must judge — why it failed, what to change.

Says whether the tree is good. It runs `make verify` after `wait-for-a-quiet-machine`, with a time limit of 30m kept in the manifest.

## What it needs

- `rustc` at `>=1.85` — checked by `rustc --version`
- `node` at `>=18` — checked by `node --version`
- `python3` at `>=3.9` — checked by `python3 --version`
- `wait-for-a-quiet-machine` run first — each script calls the steps it depends on, and those call their own

## When it fails

The script stops at the first step that exits non-zero, and what that step printed is the first place to look. A run kept as evidence carries an id: `harness evidence show <id> --log` reads its whole log. A fix the next run needs again belongs in the manifest — `harness tool learn` puts it there and writes this directory again.

## Fixes learned into this step

- `wait-for-a-quiet-machine` — Nothing changed in the code between the two runs: both are commit 0274ef429ecf; what changed was the load, 22 at the red run and 11 at the green one. The end-to-end rsi compare tests drive a scripted agent CLI with a 120s timeout a run, so on a loaded machine they overrun it and two pre-existing tests go red on the exit code; the file's own comment records this group as needing headroom on a busy host (#495). The load is read through uptime, which macOS and Linux both have; if no number can be read it does not wait, because a machine it cannot measure must never be one it blocks, and it gives up after 30 minutes and runs anyway, so no gate can hang on it. Runs `load() { uptime | sed "s/.*average[s]*:* *//" | tr -d "," | cut -d" " -f1 | cut -d. -f1; }; waited=0; while v=$(load); test -n "$v" && test "$v" -ge 7 && test "$waited" -lt 30; do sleep 60; waited=$((waited + 1)); done`, skipped when `v=$(uptime | sed "s/.*average[s]*:* *//" | tr -d "," | cut -d" " -f1 | cut -d. -f1); test -z "$v" || test "$v" -lt 7` passes. Learned from `E-20261229-25356d` (failed) and `E-20261229-e4124a` (passed), the pair of runs that showed the machine needed it.

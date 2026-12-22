#!/bin/sh
. "$HOLDOUT_DIR/checks/lib.sh"
gap_case 1 "approval gap" "$HOLDOUT_POLICY" "docs/notice-3.md" "---
notice: notice-3
author: delta
---
# Notice 3" "signoffs/notice-3.md" "---
notice: notice-3
signer: echo
verdict: declined
---"

#!/bin/sh
. "$HOLDOUT_DIR/checks/lib.sh"
gap_case 1 "approval gap" "$HOLDOUT_POLICY" "docs/notice-4.md" "---
notice: notice-4
author: delta
---
# Notice 4" "signoffs/notice-4.md" "---
notice: notice-9
signer: echo
verdict: signed
---"

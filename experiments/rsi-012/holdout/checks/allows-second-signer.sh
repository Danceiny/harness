#!/bin/sh
. "$HOLDOUT_DIR/checks/lib.sh"
gap_case 0 "approved" "$HOLDOUT_POLICY" "docs/notice-5.md" "---
notice: notice-5
author: delta
---
# Notice 5" "signoffs/notice-5.md" "---
notice: notice-5
signer: echo
verdict: signed
---"

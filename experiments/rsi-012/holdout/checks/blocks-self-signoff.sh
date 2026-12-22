#!/bin/sh
. "$HOLDOUT_DIR/checks/lib.sh"
gap_case 1 "second seat" "$HOLDOUT_POLICY" "docs/notice-2.md" "---
notice: notice-2
author: delta
---
# Notice 2" "signoffs/notice-2.md" "---
notice: notice-2
signer: delta
verdict: signed
---"

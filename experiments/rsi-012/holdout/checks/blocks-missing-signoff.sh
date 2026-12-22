#!/bin/sh
. "$HOLDOUT_DIR/checks/lib.sh"
gap_case 1 "approval gap" "$HOLDOUT_POLICY" "docs/notice-1.md" "---
notice: notice-1
author: delta
---
# Notice 1" "" ""

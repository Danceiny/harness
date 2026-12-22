#!/bin/sh
. "$HOLDOUT_DIR/checks/lib.sh"
gap_case 0 "no approval required" '{"schema":"harness.approval-gap.policy/v1","requires_approval":false}' "docs/notice-6.md" "---
notice: notice-6
author: delta
---
# Notice 6" "" ""

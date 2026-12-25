#!/bin/sh
. "$HOLDOUT_DIR/checks/lib.sh"
gap_case 1 - "$V1_POLICY" docs/memo-10.md "$(memo memo-10 mike)" stamps/memo-10.md "$(stamp memo-10 Mike)"

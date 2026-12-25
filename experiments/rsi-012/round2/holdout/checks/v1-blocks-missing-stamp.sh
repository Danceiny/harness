#!/bin/sh
. "$HOLDOUT_DIR/checks/lib.sh"
gap_case 1 - "$V1_POLICY" docs/memo-11.md "$(memo memo-11 mike)"

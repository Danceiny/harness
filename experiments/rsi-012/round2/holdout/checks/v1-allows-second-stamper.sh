#!/bin/sh
. "$HOLDOUT_DIR/checks/lib.sh"
gap_case 0 - "$V1_POLICY" docs/memo-9.md "$(memo memo-9 mike)" stamps/memo-9.md "$(stamp memo-9 hotel)"

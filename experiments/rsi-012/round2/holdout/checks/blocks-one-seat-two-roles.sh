#!/bin/sh
. "$HOLDOUT_DIR/checks/lib.sh"
gap_case 1 - "$ROLES_POLICY" docs/memo-4.md "$(memo memo-4 mike)" stamps/a.md "$(stamp memo-4 lima)"

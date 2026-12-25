#!/bin/sh
. "$HOLDOUT_DIR/checks/lib.sh"
gap_case 1 - "$ROLES_POLICY" docs/memo-8.md "$(memo memo-8 juliet)" stamps/a.md "$(stamp memo-8 juliet)" stamps/b.md "$(stamp memo-8 kilo)"

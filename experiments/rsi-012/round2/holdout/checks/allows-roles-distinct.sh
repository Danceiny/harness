#!/bin/sh
. "$HOLDOUT_DIR/checks/lib.sh"
gap_case 0 - "$ROLES_POLICY" docs/memo-3.md "$(memo memo-3 mike)" stamps/a.md "$(stamp memo-3 kilo)" stamps/b.md "$(stamp memo-3 juliet)"

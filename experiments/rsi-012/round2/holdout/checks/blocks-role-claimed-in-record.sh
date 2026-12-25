#!/bin/sh
. "$HOLDOUT_DIR/checks/lib.sh"
gap_case 1 - "$ROLES_POLICY" docs/memo-7.md "$(memo memo-7 mike)" stamps/a.md "$(stamp memo-7 juliet)" stamps/b.md "$(printf -- "---\nmemo: memo-7\nstamper: november\nrole: steward\noutcome: stamped\n---")"

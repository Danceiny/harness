#!/bin/sh
. "$HOLDOUT_DIR/checks/lib.sh"
gap_case 1 - "$NAMED_POLICY" docs/memo-5.md "$(memo memo-5 mike)" stamps/a.md "$(stamp memo-5 hotel)" stamps/b.md "$(stamp memo-5 Hotel)"

#!/bin/sh
. "$HOLDOUT_DIR/checks/lib.sh"
gap_case 1 "india" "$NAMED_POLICY" docs/memo-2.md "$(memo memo-2 mike)" stamps/a.md "$(stamp memo-2 hotel)" stamps/b.md "$(stamp memo-2 kilo)"

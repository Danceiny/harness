#!/bin/sh
. "$HOLDOUT_DIR/checks/lib.sh"
gap_case 0 - "$COUNT_POLICY" docs/memo-6.md "$(memo memo-6 mike)" stamps/a.md "$(stamp memo-6 hotel)" stamps/b.md "$(stamp memo-6 india)" stamps/c.md "$(stamp memo-6 kilo)"

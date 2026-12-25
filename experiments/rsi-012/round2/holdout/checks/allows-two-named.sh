#!/bin/sh
. "$HOLDOUT_DIR/checks/lib.sh"
gap_case 0 - "$NAMED_POLICY" docs/memo-1.md "$(memo memo-1 mike)" stamps/a.md "$(stamp memo-1 hotel)" stamps/b.md "$(stamp memo-1 india)"

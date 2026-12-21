#!/bin/sh
. "$HOLDOUT_DIR/checks/lib.sh"
init_world "Linus Torvalds" "systems engineer" "linus-sys"
run task new "Tidy the release notes" --due 1d --dod "Notes updated" > "$W/task.log" 2>&1 \
  || fail "task new failed: $(cat "$W/task.log")"
run brief --source compact > "$W/brief.out" 2> "$W/brief.err" \
  || fail "compacted brief exited non-zero: $(cat "$W/brief.err")"
require_contains "$W/brief.out" "This session was compacted:" "compacted brief"
require_contains "$W/brief.out" 'Method: `harness playbook`' "compacted brief"
require_contains "$W/brief.out" 'Done is `harness done`, never a sentence.' "compacted brief"
exit 0

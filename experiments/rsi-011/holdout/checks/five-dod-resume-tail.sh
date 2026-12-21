#!/bin/sh
. "$HOLDOUT_DIR/checks/lib.sh"
init_world "Grace Hopper" "site reliability engineer" "grace-test"
run task new "Refresh the deploy checklist" --due 2d \
  --dod "One" --dod "Two" --dod "Three" --dod "Four" --dod "Five" > "$W/task.log" 2>&1 \
  || fail "task new failed: $(cat "$W/task.log")"
run brief --source resume > "$W/brief.out" 2> "$W/brief.err" \
  || fail "resumed brief exited non-zero: $(cat "$W/brief.err")"
require_contains "$W/brief.out" "Still to prove: D1 One; D2 Two; D3 Three; D4 Four; D5 Five" "five-dod resumed brief"
require_contains "$W/brief.out" 'Method: `harness playbook`' "five-dod resumed brief"
require_contains "$W/brief.out" 'Done is `harness done`, never a sentence.' "five-dod resumed brief"
exit 0

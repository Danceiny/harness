#!/bin/sh
. "$HOLDOUT_DIR/checks/lib.sh"
init_world "Grace Hopper" "site reliability engineer" "grace-test"
run task new "Refresh the deploy checklist" --due 2d --dod "Checklist covers every step" > "$W/task.log" 2>&1 \
  || fail "task new failed: $(cat "$W/task.log")"
run task new "Rotate the staging credentials" --no-focus --due 5d --dod "Old keys revoked" > "$W/task2.log" 2>&1 \
  || fail "second task new failed: $(cat "$W/task2.log")"
run brief > "$W/brief.out" 2> "$W/brief.err" \
  || fail "default brief exited non-zero: $(cat "$W/brief.err")"
require_contains "$W/brief.out" "Also open:" "two-task default brief"
require_contains "$W/brief.out" 'Method: `harness playbook`' "two-task default brief"
require_contains "$W/brief.out" 'Done is `harness done`, never a sentence.' "two-task default brief"
exit 0

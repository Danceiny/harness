#!/bin/sh
. "$HOLDOUT_DIR/checks/lib.sh"
init_world "Grace Hopper" "site reliability engineer" "grace-test"
LONG="This is a deliberately long task title that keeps going to press the session brief budget further"
run task new "$LONG" --due 2d --dod "Checklist covers every step" > "$W/task.log" 2>&1 \
  || fail "task new failed: $(cat "$W/task.log")"
run brief --source resume > "$W/brief.out" 2> "$W/brief.err" \
  || fail "resumed brief exited non-zero: $(cat "$W/brief.err")"
require_contains "$W/brief.out" "Task in hand:" "long-title resumed brief"
require_contains "$W/brief.out" 'Method: `harness playbook`' "long-title resumed brief"
require_contains "$W/brief.out" 'Done is `harness done`, never a sentence.' "long-title resumed brief"
exit 0

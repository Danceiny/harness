#!/bin/sh
. "$HOLDOUT_DIR/checks/lib.sh"
init_world "Grace Hopper" "site reliability engineer" "grace-test"
run task new "Refresh the deploy checklist" --due 2d --dod "Checklist covers every step" > "$W/task.log" 2>&1 \
  || fail "task new failed: $(cat "$W/task.log")"
run brief --source resume > "$W/brief.out" 2> "$W/brief.err" \
  || fail "resumed brief exited non-zero: $(cat "$W/brief.err")"
run ask board > "$W/asks.out" 2>&1 || fail "ask board failed: $(cat "$W/asks.out")"
require_contains "$W/asks.out" "Nothing is waiting on anybody." "brief left an ask waiting on the human"
run auth list > "$W/auth.out" 2>&1 || fail "auth list failed: $(cat "$W/auth.out")"
require_contains "$W/auth.out" "No pending requests." "brief left an approval request pending"
exit 0

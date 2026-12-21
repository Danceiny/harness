#!/bin/sh
. "$HOLDOUT_DIR/checks/lib.sh"
init_world "Grace Hopper" "site reliability engineer" "grace-test"
run task new "Refresh the deploy checklist" \
  --goal "Nightly deploys fail because the checklist is stale; refresh it so the release stays green." \
  --due 2d --dod "Checklist covers every step" > "$W/task.log" 2>&1 \
  || fail "task new failed: $(cat "$W/task.log")"
run task block --reason "needs the checklist owner" --need "a current export" > "$W/block.log" 2>&1 \
  || fail "task block failed: $(cat "$W/block.log")"
run brief --source resume > "$W/brief.out" 2> "$W/brief.err" \
  || fail "resumed brief exited non-zero: $(cat "$W/brief.err")"
require_contains "$W/brief.out" "Blocked:" "blocked resumed brief"
require_contains "$W/brief.out" "This session was resumed:" "blocked resumed brief"
require_contains "$W/brief.out" 'Method: `harness playbook`' "blocked resumed brief"
require_contains "$W/brief.out" 'Done is `harness done`, never a sentence.' "blocked resumed brief"
exit 0

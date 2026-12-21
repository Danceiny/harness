#!/bin/sh
. "$HOLDOUT_DIR/checks/lib.sh"
init_world "Grace Hopper" "SRE" "grace-test"
run task new "Refresh the deploy checklist" \
  --goal "Nightly deploys fail because the checklist is stale; refresh it so the release stays green." \
  --due 2d --dod "Checklist covers every step" --dod "A dry run passes" > "$W/task.log" 2>&1 \
  || fail "task new failed: $(cat "$W/task.log")"
run brief --source resume > "$W/brief.out" 2> "$W/brief.err" \
  || fail "resumed brief exited non-zero: $(cat "$W/brief.err")"
require_contains "$W/brief.out" "This session was resumed:" "varied resumed brief"
require_contains "$W/brief.out" "Task in hand:" "varied resumed brief"
require_contains "$W/brief.out" 'Method: `harness playbook`' "varied resumed brief"
require_contains "$W/brief.out" 'Done is `harness done`, never a sentence.' "varied resumed brief"
exit 0

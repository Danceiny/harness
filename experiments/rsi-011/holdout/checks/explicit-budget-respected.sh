#!/bin/sh
. "$HOLDOUT_DIR/checks/lib.sh"
init_world "Grace Hopper" "site reliability engineer" "grace-test"
run task new "Refresh the deploy checklist" --due 2d --dod "Checklist covers every step" > "$W/task.log" 2>&1 \
  || fail "task new failed: $(cat "$W/task.log")"
printf '\n[brief]\nmax_chars = 240\n' >> "$W/home/engineers/default/engineer.toml"
run brief --source resume > "$W/brief.out" 2> "$W/brief.err" \
  || fail "brief with an explicit budget exited non-zero: $(cat "$W/brief.err")"
require_contains "$W/brief.out" "Task in hand:" "explicit budget 240"
require_lacks "$W/brief.out" 'Method: `harness playbook`' "explicit budget 240 did not truncate"
require_lacks "$W/brief.out" 'Done is `harness done`, never a sentence.' "explicit budget 240 did not truncate"
exit 0

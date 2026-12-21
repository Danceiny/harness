#!/bin/sh
. "$HOLDOUT_DIR/checks/lib.sh"
init_world "Grace Hopper" "site reliability engineer" "grace-test"
OUT="$(run task new "Check the release gate" --due 3h \
  --check "Passing check :: test -f app.txt" \
  --check "Failing check :: test -f missing-file.txt" 2>&1)" \
  || fail "task new failed: $OUT"
TID="$(printf '%s\n' "$OUT" | head -1 | cut -d' ' -f1)"
[ -n "$TID" ] || fail "could not read the task id from: $OUT"
run checkpoint --task "$TID" -m "ready to close" > "$W/checkpoint.log" 2>&1 \
  || fail "checkpoint failed: $(cat "$W/checkpoint.log")"
run dod check --task "$TID" > "$W/dod.out" 2>&1
CODE=$?
[ "$CODE" -eq 2 ] || fail "dod check should exit 2 with a failing check, got $CODE: $(cat "$W/dod.out")"
require_contains "$W/dod.out" "FAIL" "dod check did not report FAIL for the failing check"
run done --task "$TID" --summary "should not close while a check fails" > "$W/done.out" 2>&1
CODE=$?
[ "$CODE" -ne 0 ] || fail "done closed a task with a failing check (exit 0)"
require_contains "$W/done.out" "Not done" "done did not refuse to close the task"
exit 0

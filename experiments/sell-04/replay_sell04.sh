#!/bin/sh
# SELL-04 Seller workflow replay (issue #35): one opportunity_id from the #9 problem
# source through the measure step, demo draft, simulated trial and the next task. The measure
# step runs measure_parallel_verify.sh, a synthetic model of the pre-fix fixed seat; the real #18
# measurement is experiments/rsi-006/results/full-gate-metrics.json, recorded in the template.
#
# It uses the existing harness commands (setup, init, task, checkpoint, prove,
# handoff, ask, dod, done) in a scratch HARNESS_HOME and a scratch git repo; it never
# touches the real ~/.harness, never publishes, never contacts a customer and sends
# no telemetry. Every step is idempotent: a second run reads the handoff and the
# existing tasks, resumes from the first open step, and creates no duplicate task
# or evidence record.
#
# Usage:
#   sh experiments/sell-04/replay_sell04.sh --bin <harness-binary> [--root DIR]
#       [--home DIR] [--repo DIR] [--record DIR] [--out FILE] [--no-record]
#
# --home   scratch machine home (HARNESS_HOME); default: <root>/home
# --repo   scratch git repo; default: <root>/repo
# --root   parent of the default home/repo (default: a mktemp directory)
# --record copy the opportunity record, trial result, summary and evidence metadata
#          into this directory (optional; the worktree's own files are never touched)
# --out    write the JSON result here (default: <root>/replay-result.json)
# --no-record  do not record harness prove evidence (used by the refusal tests)
#
# Exit 0 when the record validates and the chain holds; 1 otherwise.
set -eu

BIN=""
ROOT=""
HOME_DIR=""
REPO=""
RECORD=""
OUT=""
RECORD_EVIDENCE=1
while [ $# -gt 0 ]; do
  case "$1" in
    --bin) BIN="$2"; shift 2 ;;
    --root) ROOT="$2"; shift 2 ;;
    --home) HOME_DIR="$2"; shift 2 ;;
    --repo) REPO="$2"; shift 2 ;;
    --record) RECORD="$2"; shift 2 ;;
    --out) OUT="$2"; shift 2 ;;
    --no-record) RECORD_EVIDENCE=0; shift ;;
    *) echo "replay_sell04: unknown argument $1" >&2; exit 2 ;;
  esac
done
HERE="$(cd "$(dirname "$0")" && pwd -P)"
if [ -z "$BIN" ] || [ ! -x "$BIN" ]; then
  echo "replay_sell04: --bin <executable harness binary> is required" >&2
  exit 2
fi
BIN="$(cd "$(dirname "$BIN")" && pwd -P)/$(basename "$BIN")"
if [ -z "$ROOT" ]; then ROOT="$(mktemp -d "${TMPDIR:-/tmp}/sell04-replay.XXXXXX")"; fi
mkdir -p "$ROOT"
if [ -z "$HOME_DIR" ]; then HOME_DIR="$ROOT/home"; fi
if [ -z "$REPO" ]; then REPO="$ROOT/repo"; fi
if [ -z "$OUT" ]; then OUT="$ROOT/replay-result.json"; fi
# --record and --out are relative to the caller's directory, not the scratch repo we cd into.
if [ -n "$RECORD" ]; then mkdir -p "$RECORD"; RECORD="$(cd "$RECORD" && pwd -P)"; fi
mkdir -p "$(dirname "$OUT")"
OUT="$(cd "$(dirname "$OUT")" && pwd -P)/$(basename "$OUT")"
mkdir -p "$HOME_DIR" "$REPO" "$ROOT/tmp" "$ROOT/user" "$ROOT/nowhere"

export HARNESS_HOME="$HOME_DIR"
export HARNESS_BIN="$BIN"
export HOME="$ROOT/user"
export HARNESS_NOW="2026-12-21T10:00:00Z"
export HARNESS_APPLICATIONS="$ROOT/nowhere"
export TMPDIR="$ROOT/tmp"
export GIT_CONFIG_NOSYSTEM=1
export GIT_CONFIG_GLOBAL=/dev/null
export GIT_TERMINAL_PROMPT=0
export GIT_AUTHOR_NAME=Test
export GIT_AUTHOR_EMAIL=test@example.invalid
export GIT_COMMITTER_NAME=Test
export GIT_COMMITTER_EMAIL=test@example.invalid
export GIT_AUTHOR_DATE="2026-12-21T10:00:00+00:00"
export GIT_COMMITTER_DATE="2026-12-21T10:00:00+00:00"

OPP="opp-20261221-parallel-verify-wait"
LOG="$ROOT/replay.log"
: > "$LOG"
# If a step fails under `set -e`, print the log to stderr so the failure is never silent.
REPLAY_DONE=0
on_exit() {
  rc=$?
  if [ "$REPLAY_DONE" != 1 ] && [ "$rc" -ne 0 ]; then
    cat "$LOG" >&2
  fi
  exit "$rc"
}
trap on_exit EXIT
# say: progress goes to the log (never stdout: stdout carries the value a helper returns).
say() { printf '%s\n' "$*" >> "$LOG"; }
# h: run the harness binary, logging the command line the way a person would type it.
h() {
  say "\$ harness $*"
  "$BIN" "$@" >> "$LOG" 2>&1
}
py() { python3 - "$@"; }
# handoff_check <task>: confirm the handoff a successor would pick up is current and portable
# (harness handoff --check) and still names the opportunity it serves. Fails the run when the
# handoff has drifted, holds a bare path or a broken link, or lost the opportunity_id.
handoff_check() {
  h handoff --check -t "$1"
  "$BIN" handoff -t "$1" 2>> "$LOG" | grep -F -q "opportunity_id=$OPP" || {
    say "handoff_check task=$1 failed: handoff does not name opportunity_id=$OPP"
    return 1
  }
  say "handoff_check task=$1 ok"
}
# handoff_has <task> <text>: true when the task's handoff already records <text>.
handoff_has() {
  "$BIN" handoff -t "$1" 2>/dev/null | grep -F -q -- "$2"
}

cd "$REPO"
if [ ! -d .git ]; then
  git init -q -b main .
  printf 'app\n' > app.txt
  git add -A && git commit -q -m init
fi

say "# SELL-04 replay: opportunity_id=$OPP"
say "scratch_root=$ROOT harness_home=$HARNESS_HOME harness_bin=$BIN"
h setup --name "Seller Demo" --role "seller" --id seller-demo
if [ ! -d experiments/sell-04 ]; then
  mkdir -p experiments/sell-04
  cp -R "$HERE/." experiments/sell-04/
  rm -rf experiments/sell-04/results
fi
if [ ! -f .harness/project.toml ]; then
  h init --name "sell04-demo" --id sell04 --verify "sh experiments/sell-04/demo_try.sh"
  cat >> .harness/project.toml <<'TOML'

# SELL-04 pack binding: the seller-workflow org pack is plain files, not Rust core.
[packs]
remote = "experiments/sell-04/pack"
rev = "local"

[domains]
ids = ["seller-workflow"]
TOML
fi
# Every harness command below runs from the scratch repo root and names its script by a
# workspace-relative path, so the recorded evidence holds no machine-specific path.
REL="experiments/sell-04"
if [ -n "$(git status --porcelain)" ]; then
  git add -A
  git commit -q -m "sell-04: scratch site with the seller-workflow pack binding"
fi

# --- helpers reading the harness state -----------------------------------------------------------
task_id() {  # task_id <title>: id of the task with this title, or empty
  rows="$("$BIN" task list --all --json 2>/dev/null || echo '[]')"
  py "$1" "$rows" <<'PY'
import json, sys
title, tasks = sys.argv[1], json.loads(sys.argv[2])
print(next((t["id"] for t in tasks if t["title"] == title), ""))
PY
}
task_state() {  # task_state <id>: state, or "missing"
  rows="$("$BIN" task list --all --json 2>/dev/null || echo '[]')"
  py "$1" "$rows" <<'PY'
import json, sys
task_id, tasks = sys.argv[1], json.loads(sys.argv[2])
print(next((t["state"] for t in tasks if t["id"] == task_id), "missing"))
PY
}
last_evidence() {  # last_evidence <task id> <label prefix>: newest matching evidence id, or empty
  rows="$("$BIN" evidence list -t "$1" --limit 100 2>/dev/null || true)"
  py "$2" "$rows" <<'PY'
import sys
prefix, rows = sys.argv[1], sys.argv[2].splitlines()
found = ""
for line in rows:
    if prefix in line:
        for token in line.split():
            if token.strip("()").startswith("E-"):
                found = token.strip("()")
print(found)
PY
}
ask_id_of() {  # ask_id_of <task id>: first ask id of the task, or empty
  rows="$("$BIN" ask list -t "$1" 2>&1 || true)"
  py "$rows" <<'PY'
import sys
rows = [l for l in sys.argv[1].splitlines() if l.startswith("Q-")]
print(rows[0].split(" ", 1)[0] if rows else "")
PY
}
# ensure_task <title> <goal> <due> <layer|-> <dod> [<dod> ...]: reuse an existing task with this
# title, else create it with harness task new. Prints the task id on stdout.
ensure_task() {
  title="$1"; goal="$2"; due="$3"; layer="$4"; shift 4
  found="$(task_id "$title")"
  if [ -n "$found" ]; then
    say "task_exists title=\"$title\" task_id=$found (not created again)"
    printf '%s' "$found"
    return 0
  fi
  dods=""
  for d in "$@"; do dods="$dods$d
"; done
  set -- --goal "$goal" --due "$due"
  while IFS= read -r d; do
    [ -n "$d" ] || continue
    set -- "$@" --dod "$d"
  done <<EOF
$dods
EOF
  if [ "$layer" != "-" ]; then set -- "$@" --layer "$layer"; fi
  say "\$ harness task new $title $*"
  "$BIN" task new "$title" "$@" >> "$LOG" 2>&1
  found="$(task_id "$title")"
  say "task_created title=\"$title\" task_id=$found"
  printf '%s' "$found"
}
# prove_step <task> <label> <cmd...>: run through harness prove unless this label is already
# recorded for the task. Prints the evidence id on stdout (empty with --no-record).
prove_step() {
  task="$1"; label="$2"; shift 2
  if [ "$RECORD_EVIDENCE" = 0 ]; then
    "$@" >/dev/null 2>&1
    return 0
  fi
  existing="$(last_evidence "$task" "$label")"
  if [ -n "$existing" ]; then
    say "evidence_exists label=\"$label\" id=$existing (not recorded again)"
    printf '%s' "$existing"
    return 0
  fi
  say "\$ harness prove --label \"$label\" -t $task -- $*"
  "$BIN" prove --label "$label" -t "$task" -- "$@" >> "$LOG" 2>&1
  last_evidence "$task" "$label"
}

# --- step 1: measure (#9 problem source; a synthetic model of the pre-fix fixed seat, not #18's data) --
T_MEASURE="$(ensure_task "Measure parallel verify contention" \
  "opportunity_id=$OPP; reproduce #9 with the #18 measurement" "3h" "system" \
  "Measurement script records concurrent wait and serial control")"
EV_MEASURE=""
if [ "$(task_state "$T_MEASURE")" = "done" ]; then
  handoff_check "$T_MEASURE"
  say "step_measure=done (resumed: task $T_MEASURE already closed)"
else
  EV_MEASURE="$(prove_step "$T_MEASURE" "sell-04 $OPP: measure" sh "$REL/measure_parallel_verify.sh" --seat-seconds 1)"
  [ -n "$EV_MEASURE" ] || EV_MEASURE="E-unrecorded"
  h checkpoint -t "$T_MEASURE" -m "Measured parallel verify contention with $EV_MEASURE; next: draft the seller demo"
  handoff_check "$T_MEASURE"
  h dod attest D1 -t "$T_MEASURE" --evidence "measure_parallel_verify.sh summary contention_reproduced=yes; $EV_MEASURE" --quote "contention_reproduced=yes"
  h done -t "$T_MEASURE" --summary "Measured parallel verify contention; evidence $EV_MEASURE"
  say "step_measure=done task=$T_MEASURE evidence=$EV_MEASURE"
fi

# --- step 2: demo draft --------------------------------------------------------------------------
T_DEMO="$(ensure_task "Draft seller demo" \
  "opportunity_id=$OPP; demo draft with start, expected output, failure handling and rollback" "2h" "module" \
  "Demo draft passes check_demo_draft.sh" "Demo draft cites its evidence id")"
EV_DEMO=""
if [ "$(task_state "$T_DEMO")" = "done" ]; then
  handoff_check "$T_DEMO"
  say "step_demo=done (resumed: task $T_DEMO already closed)"
else
  mkdir -p demo
  if [ ! -f demo/demo-draft.md ]; then
    cp "$HERE/demo/demo-draft.template.md" demo/demo-draft.md
    sed -i.bak -e "s/{{OPPORTUNITY_ID}}/$OPP/g" -e "s/{{EV_MEASURE}}/$EV_MEASURE/g" demo/demo-draft.md
    rm -f demo/demo-draft.md.bak
  fi
  git add -A
  git commit -q -m "sell-04: demo draft for $OPP" || true
  EV_DEMO="$(prove_step "$T_DEMO" "sell-04 $OPP: demo draft" sh "$REL/check_demo_draft.sh" demo/demo-draft.md)"
  [ -n "$EV_DEMO" ] || EV_DEMO="E-unrecorded"
  py "$EV_DEMO" <<'PY' demo/demo-draft.md
import sys
eid, path = sys.argv[1], sys.argv[2]
text = open(path, encoding="utf-8").read()
if "{{EV_DEMO}}" in text:
    open(path, "w", encoding="utf-8").write(text.replace("{{EV_DEMO}}", eid))
PY
  git add -A
  git commit -q -m "sell-04: demo draft cites $EV_DEMO" || true
  h checkpoint -t "$T_DEMO" -m "Demo draft demo/demo-draft.md checked with $EV_DEMO; next: ask the owner to authorize the simulated trial"
  handoff_check "$T_DEMO"
  h dod attest D1 -t "$T_DEMO" --evidence "demo/demo-draft.md checked by check_demo_draft.sh; $EV_DEMO" --quote "demo_draft=valid"
  h dod attest D2 -t "$T_DEMO" --evidence "$EV_DEMO" --quote "evidence_cited=yes"
  h done -t "$T_DEMO" --summary "Seller demo draft written, checked and citing $EV_DEMO"
  say "step_demo=done task=$T_DEMO evidence=$EV_DEMO"
fi

# A deterministic interruption point for the resume test: stop right after the demo draft is
# closed (the next run resumes from the trial step). Never set in a normal run.
if [ "${SELL04_STOP_AFTER:-}" = "demo" ]; then
  say "interrupted after demo (SELL04_STOP_AFTER=demo)"
  REPLAY_DONE=1
  cat "$LOG"
  exit 0
fi

# --- step 3: simulated trial (after the owner's authorization) ----------------------------------
T_TRIAL="$(ensure_task "Run simulated trial" \
  "opportunity_id=$OPP; offline scripted trial after owner authorization" "2h" "module" \
  "Simulated trial passes and is kept apart from user validation" "Trial result cites its evidence id")"
EV_TRIAL=""
if [ "$(task_state "$T_TRIAL")" = "done" ]; then
  handoff_check "$T_TRIAL"
  say "step_trial=done (resumed: task $T_TRIAL already closed)"
else
  ASK_ID="$(ask_id_of "$T_TRIAL")"
  if [ -z "$ASK_ID" ]; then
    h ask add -t "$T_TRIAL" --who "owner" --for "simulated trial" \
      --why "external trial, publishing and customer contact need the owner's authorization" \
      "Authorize an offline simulated trial for $OPP (no publishing, no customer contact, no telemetry)"
    ASK_ID="$(ask_id_of "$T_TRIAL")"
    h ask send "$ASK_ID" --channel human -t "$T_TRIAL"
    h ask answer "$ASK_ID" -t "$T_TRIAL" \
      "granted: offline simulated trial only; no publishing, no customer contact, no telemetry"
    say "ask_authorization=$ASK_ID granted (recorded owner answer, offline)"
  else
    say "ask_exists id=$ASK_ID (not created again)"
  fi
  h checkpoint -t "$T_TRIAL" -m "Owner authorization $ASK_ID recorded; next: run the offline simulated trial"
  handoff_check "$T_TRIAL"
  EV_TRIAL="$(prove_step "$T_TRIAL" "sell-04 $OPP: simulated trial" sh "$REL/trial_simulate.sh" demo/demo-draft.md --reviewers 3)"
  [ -n "$EV_TRIAL" ] || EV_TRIAL="E-unrecorded"
  TR_OUT="$ROOT/trial-result.json"
  py "$EV_TRIAL" "$EV_DEMO" "$ASK_ID" "$T_TRIAL" "$OPP" <<'PY' "$TR_OUT"
import json, sys
ev, ev_demo, ask, task, opp = sys.argv[1:6]
out = sys.argv[6]
doc = {
    "schema": "harness.sell.trial/v1",
    "opportunity_id": opp,
    "mode": "simulated",
    "simulated": True,
    "real_users": 0,
    "reviewers": 3,
    "result": "pass",
    "evidence_id": ev,
    "demo_evidence_id": ev_demo,
    "authorization": ask,
    "task": task,
    "note": "Offline scripted reviewers ran the demo Try action in scratch directories. Simulated results are kept apart from user validation and paid validation.",
}
open(out, "w", encoding="utf-8").write(json.dumps(doc, indent=2) + "\n")
PY
  h checkpoint -t "$T_TRIAL" -m "Simulated trial passed (3 scripted reviewers), evidence $EV_TRIAL; simulated only, user validation not started"
  handoff_check "$T_TRIAL"
  h dod attest D1 -t "$T_TRIAL" --evidence "trial_simulate.sh result: simulated_trial=pass reviewers=3 real_users=0; $EV_TRIAL" --quote "simulated_trial=pass"
  h dod attest D2 -t "$T_TRIAL" --evidence "trial result experiments/sell-04/pack/domains/custom/seller-workflow/results/trial-result.json; $EV_TRIAL" --quote "simulated_trial=pass reviewers=3"
  h done -t "$T_TRIAL" --summary "Simulated trial passed with 3 offline reviewers; evidence $EV_TRIAL"
  say "step_trial=done task=$T_TRIAL evidence=$EV_TRIAL ask=$ASK_ID"
fi

# --- step 4: the next task -------------------------------------------------------------------------
T_NEXT="$(ensure_task "Package seller-workflow org pack" \
  "opportunity_id=$OPP; turn the offline sample into a reusable org pack entry and prepare authorized real trials" \
  "3h" "module" "Pack entry and bindings checked")"
NEXT_STATE="$(task_state "$T_NEXT")"
if [ "$NEXT_STATE" != "done" ]; then
  h task relate "$T_NEXT" "$T_DEMO" >/dev/null 2>&1 || true
  h task relate "$T_NEXT" "$T_TRIAL" >/dev/null 2>&1 || true
  if ! handoff_has "$T_NEXT" "Next task from $OPP"; then
    h checkpoint -t "$T_NEXT" -m "Next task from $OPP: package seller-workflow pack; user and paid validation not started"
  fi
  handoff_check "$T_NEXT"
  say "step_next=$NEXT_STATE task=$T_NEXT (next: package seller-workflow org pack)"
else
  handoff_check "$T_NEXT"
  say "step_next=done task=$T_NEXT"
fi

# --- the pack binding check and the opportunity record -------------------------------------------
EV_PACK="$(prove_step "$T_MEASURE" "sell-04 $OPP: pack binding" sh "$REL/check_pack_binding.sh")"
[ -n "$EV_PACK" ] || EV_PACK="E-unrecorded"
[ -n "$EV_MEASURE" ] || EV_MEASURE="$(last_evidence "$T_MEASURE" "sell-04 $OPP: measure")"
[ -n "$EV_DEMO" ] || EV_DEMO="$(last_evidence "$T_DEMO" "sell-04 $OPP: demo draft")"
[ -n "$EV_TRIAL" ] || EV_TRIAL="$(last_evidence "$T_TRIAL" "sell-04 $OPP: simulated trial")"
[ -n "$EV_MEASURE" ] || EV_MEASURE="E-unrecorded"
[ -n "$EV_DEMO" ] || EV_DEMO="E-unrecorded"
[ -n "$EV_TRIAL" ] || EV_TRIAL="E-unrecorded"
ASK_ID="$(ask_id_of "$T_TRIAL")"
[ -n "$ASK_ID" ] || ASK_ID="Q-unrecorded"

OPP_OUT="$ROOT/opportunity.json"
python3 - "$HERE/templates/opportunity.template.json" "$OPP_OUT" <<PY
import sys
src, dst = sys.argv[1], sys.argv[2]
text = open(src, encoding="utf-8").read()
for key, value in {
    "{{OPPORTUNITY_ID}}": "$OPP",
    "{{EV_PACK}}": "$EV_PACK",
    "{{EV_MEASURE}}": "$EV_MEASURE",
    "{{EV_DEMO}}": "$EV_DEMO",
    "{{EV_TRIAL}}": "$EV_TRIAL",
    "{{ASK_ID}}": "$ASK_ID",
    "{{T_MEASURE}}": "$T_MEASURE",
    "{{T_DEMO}}": "$T_DEMO",
    "{{T_TRIAL}}": "$T_TRIAL",
    "{{T_NEXT}}": "$T_NEXT",
}.items():
    text = text.replace(key, value)
open(dst, "w", encoding="utf-8").write(text)
PY
VALIDATION="$(python3 "$HERE/validate_opportunity.py" "$OPP_OUT" || true)"
say "validation: $(printf '%s' "$VALIDATION" | python3 -c 'import json,sys; r=json.load(sys.stdin); print("ok=%s stage=%s outcome=%s failed=%s" % (r.get("ok"), r.get("stage"), r.get("outcome"), ",".join(r.get("failed_rules") or []) or "none"))')"

RES_DIR="$REPO/experiments/sell-04/pack/domains/custom/seller-workflow/results"
mkdir -p "$RES_DIR/evidence"
cp "$OPP_OUT" "$RES_DIR/opportunity.json"
if [ -f "$ROOT/trial-result.json" ]; then cp "$ROOT/trial-result.json" "$RES_DIR/trial-result.json"; fi
py "$VALIDATION" "$EV_PACK" "$EV_MEASURE" "$EV_DEMO" "$EV_TRIAL" "$T_NEXT" "$OPP" <<'PY' "$RES_DIR/summary.json"
import json, sys
validation, ev_pack, ev_measure, ev_demo, ev_trial, next_task, opp = sys.argv[1:8]
out = sys.argv[8]
v = json.loads(validation)
doc = {
    "schema": "harness.sell.summary/v1",
    "opportunity_id": opp,
    "generated_by": "experiments/sell-04/replay_sell04.sh",
    "opportunity_file": "experiments/sell-04/pack/domains/custom/seller-workflow/results/opportunity.json",
    "validation": {"ok": v.get("ok"), "stage": v.get("stage"), "outcome": v.get("outcome"), "failed_rules": v.get("failed_rules")},
    "evidence_ids": [ev_pack, ev_measure, ev_demo, ev_trial],
    "validations": {"technical": "passed", "user": "not_started", "paid": "not_started"},
    "trial": {"mode": "simulated", "result": "pass", "real_users": 0},
    "decision": "continue",
    "next_task": next_task,
}
open(out, "w", encoding="utf-8").write(json.dumps(doc, indent=2) + "\n")
PY
if [ -n "$RECORD" ]; then
  mkdir -p "$RECORD/evidence"
  for ev in "$EV_PACK" "$EV_MEASURE" "$EV_DEMO" "$EV_TRIAL"; do
    found="$(find "$HARNESS_HOME" -path "*evidence*sell04*" -name "meta.json" -path "*/$ev/*" 2>/dev/null | head -1)"
    [ -n "$found" ] && cp "$found" "$RECORD/evidence/$ev.meta.json"
  done
  cp "$OPP_OUT" "$RECORD/opportunity.json"
  [ -f "$ROOT/trial-result.json" ] && cp "$ROOT/trial-result.json" "$RECORD/trial-result.json"
  cp "$RES_DIR/summary.json" "$RECORD/summary.json"
fi

OK="$(printf '%s' "$VALIDATION" | python3 -c 'import json,sys; print("true" if json.load(sys.stdin).get("ok") else "false")')"
TASKS_JSON="$("$BIN" task list --all --json)"
cat "$LOG"
py "$OK" "$OPP" "$T_MEASURE" "$T_DEMO" "$T_TRIAL" "$T_NEXT" "$EV_PACK" "$EV_MEASURE" "$EV_DEMO" "$EV_TRIAL" "$ASK_ID" "$VALIDATION" <<'PY' "$OUT" "$TASKS_JSON"
import json, sys
(ok, opp, t_measure, t_demo, t_trial, t_next, ev_pack, ev_measure, ev_demo, ev_trial, ask_id, validation) = sys.argv[1:13]
out = sys.argv[13]
tasks = json.loads(sys.argv[14])
by_id = {t["id"]: t for t in tasks}
doc = {
    "schema": "harness.sell.replay/v1",
    "opportunity_id": opp,
    "ok": ok == "true",
    "tasks": {
        "measure": {"id": t_measure, "state": by_id.get(t_measure, {}).get("state")},
        "demo-draft": {"id": t_demo, "state": by_id.get(t_demo, {}).get("state")},
        "run-simulated-trial": {"id": t_trial, "state": by_id.get(t_trial, {}).get("state")},
        "package-seller-workflow-pack": {"id": t_next, "state": by_id.get(t_next, {}).get("state")},
    },
    "evidence_ids": [ev_pack, ev_measure, ev_demo, ev_trial],
    "authorization": ask_id,
    "validation": {k: v for k, v in json.loads(validation).items() if k not in ("file", "rules")},
}
open(out, "w", encoding="utf-8").write(json.dumps(doc, indent=2, ensure_ascii=False) + "\n")
print("replay ok=%s tasks=%d evidence=%s" % (ok, len(tasks), ",".join(doc["evidence_ids"])))
sys.exit(0 if ok == "true" else 1)
PY
REPLAY_DONE=1

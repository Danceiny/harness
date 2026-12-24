#!/bin/sh
# Run the research queue on the historical sample under a scratch HARNESS_HOME.
#
#   sh experiments/rsi-009/scripts/run_queue.sh [output-dir]
#
# Without an output directory the outputs go to a fresh scratch directory, whose path is printed:
# a replay never rewrites the committed artifacts. Pass `experiments/rsi-009/results` to re-record
# them on purpose (that is how the committed ones were produced).
#
# The sample is a sanitized copy of one engineer's records (tasks, journal, inbox, evidence index)
# taken on 2026-12-21. It never touches the real ~/.harness: the script copies the sample into a
# temporary home, points each task's root at this repository (so the upstream-pin check and the
# evidence durations read a real git repository), and runs the binary built from rust/.
set -eu
here=$(cd "$(dirname "$0")/.." && pwd)
repo=$(cd "$here/../.." && pwd)
out=${1:-$(mktemp -d "${TMPDIR:-/tmp}/rsi-009-out-XXXXXX")}
bin=${HARNESS_BIN:-"$repo/target/debug/harness"}
if [ ! -x "$bin" ]; then
  (cd "$repo/rust" && cargo build --locked --bin harness --offline >/dev/null)
fi
scratch=$(mktemp -d "${TMPDIR:-/tmp}/rsi-009-XXXXXX")
trap 'rm -rf "$scratch"' EXIT
mkdir -p "$scratch/home/engineers/default"
cp -R "$here/sample/tasks" "$here/sample/journal" "$here/sample/inbox" "$here/sample/evidence" "$scratch/home/engineers/default/"
printf '[engineer]\nid = "rsi-009-sample"\n' > "$scratch/home/engineers/default/engineer.toml"
printf 'default = "default"\n' > "$scratch/home/machine.toml"
# Point every task's root at this repository: the sample keeps the records, not a machine path.
python3 - "$scratch/home/engineers/default/tasks" "$repo" <<'PY'
import glob, json, os, sys
tasks_dir, repo = sys.argv[1], sys.argv[2]
for path in glob.glob(os.path.join(tasks_dir, '*', 'task.json')):
    task = json.load(open(path))
    task['root'] = repo
    json.dump(task, open(path, 'w'), ensure_ascii=False, indent=2)
PY
mkdir -p "$out"
run() { HARNESS_HOME="$scratch/home" HOME="$scratch/fakehome" "$bin" "$@"; }
run evolve queue --json > "$out/queue.json"
run evolve queue > "$out/queue.txt"
run evolve queue --all --json > "$out/queue-all.json"
# An adjusted queue in a second scratch home: 5 slots, 40% held for exploration.
run evolve queue --slots 5 --explore 40 > "$out/queue-adjusted.txt"
# Rejection, reopening on new evidence, and review against an economics round, as a transcript.
{
  echo '$ harness evolve reject Q-efa92ec1 --reason "verify is already the project gate; a second check would duplicate it"'
  run evolve reject Q-efa92ec1 --reason "verify is already the project gate; a second check would duplicate it"
  echo '$ harness evolve queue --json | (suppressed ids)'
  run evolve queue --json | python3 -c "import json,sys; q=json.load(sys.stdin); print('ranked:', [e['id'] for e in q['ranked']]); print('suppressed:', [s['id'] for s in q['suppressed']])"
  echo '$ append one newer stop.block against verify (2026-12-21T10:00:00Z), then queue'
  printf '{"ts":"2026-12-21T10:00:00Z","kind":"stop.block","engineer":"rsi-009-sample","project":"harness","session":"demo-new","task":"T-harness-20261221-claim-and-complete-github-issue","open":["verify"]}\n' >> "$scratch/home/engineers/default/journal/2026-12.jsonl"
  run evolve queue --json | python3 -c "import json,sys; q=json.load(sys.stdin); print('reopened:', [(e['id'], e['reopened'], e['plan']['impact'], e['plan']['repeat']) for e in q['reopened']])"
  echo '$ harness economics round --id rsi-009-round --tokens 200000 --cost 2.00'
  run economics round --id rsi-009-round --tokens 200000 --cost 2.00
  echo '$ harness economics reserve ... ; harness economics settle ... ; harness economics round --effective ...'
  run economics reserve --round rsi-009-round --call c1 --run rsi-009-run --candidate T-harness-20261221-claim-and-complete-github-issue --model sonnet --session rsi --tokens 40000
  run economics settle --round rsi-009-round --call c1 --input 30000 --output 3000 --cache-read 5000 --attempt 1 --event-id e1
  run economics round --id rsi-009-round --effective rsi-009-run:T-harness-20261221-claim-and-complete-github-issue
  echo '$ harness evolve review Q-1063a97f --round rsi-009-round --note "first review on the sample"'
  run evolve review Q-1063a97f --round rsi-009-round --note "first review on the sample"
  echo '$ harness evolve review --list'
  run evolve review --list
} > "$out/reject-reopen-review.txt" 2>&1
echo "wrote $out/queue.json $out/queue.txt $out/queue-all.json $out/queue-adjusted.txt $out/reject-reopen-review.txt"

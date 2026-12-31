#!/bin/sh
# Two repositories, one engineer, a local cooperative runner and no external service.
set -eu
bin="$(pwd)/target/debug/harness"
scratch=$(mktemp -d)
trap 'rm -rf "$scratch"' EXIT
export HOME="$scratch" HARNESS_HOME="$scratch/home" HARNESS_RESOURCE_PRESSURE_FILE="$scratch/pressure"
unset HARNESS_ROUND HARNESS_ENGINEER HARNESS_SESSION HARNESS_DRIVEN HARNESS_DELEGATED HARNESS_SCHEDULED
echo '{"level":"ok"}' > "$scratch/pressure"
cd "$scratch"
"$bin" setup --name Test --role tester >/dev/null
cat > runner <<'RUNNER'
#!/bin/sh
echo "$PWD" >> "$HOME/calls"
RUNNER
chmod +x runner
cat > "$HARNESS_HOME/engineers/default/engineer.toml" <<EOF

[tiers.flash]
agent="local-test"
model="fixture"
[runners.local-test]
command=["$scratch/runner","{prompt}"]
EOF
for id in alpha beta; do
  mkdir "$scratch/$id"
  cd "$scratch/$id"
  git init -q
  git -c user.name=Fixture -c user.email=fixture@example.org commit -qm base --allow-empty
  "$bin" init --id "$id" --verify true >/dev/null
  "$bin" task new "work-$id" --goal "local" --due 1d --dod "checked" --no-focus >/dev/null
done
"$bin" schedule --passes 6 --slots 2 > "$scratch/preview"
cat "$scratch/preview"
test ! -f "$scratch/calls"
# Scheduled workers must not acquire the caller's fallback thread identity.
CODEX_THREAD_ID=11111111-2222-3333-4444-555555555555 "$bin" schedule --once --passes 6 --slots 2
if grep -q '11111111-2222-3333-4444-555555555555' "$HARNESS_HOME"/engineers/default/tasks/T-*/task.json; then
  echo 'scheduled task retained the caller thread' >&2
  exit 1
fi
cat "$HARNESS_HOME/engineers/default/schedule/ledger.json"
test "$(sort -u "$scratch/calls" | wc -l)" -eq 2
test "$(wc -l < "$scratch/calls")" -eq 6
"$bin" schedule --once --passes 6 --slots 2
test "$(wc -l < "$scratch/calls")" -eq 6

# Start a new ordinary job, then inject ongoing harm while the only slot is busy.
# Acknowledgement is optional. Both paths must resume exactly once.
for level in L1 L2; do
  cd "$scratch/alpha"
  "$bin" task new "slow-$level" --goal "local" --due 1d --dod checked --no-focus >/dev/null
  export LEVEL="$level"
  cat > "$scratch/runner" <<'RUNNER'
#!/bin/sh
set -eu
echo "${PWD##*/}" >> "$HOME/order-$LEVEL"
if [ "${PWD##*/}" = alpha ] && mkdir "$HOME/first-$LEVEL" 2>/dev/null; then
  for tick in $(seq 1 900); do
    if test -s "$HARNESS_YIELD_REQUEST"; then
      if test "$LEVEL" = L2; then cp "$HARNESS_YIELD_REQUEST" "$HARNESS_YIELD_ACK"; fi
      exit 0
    fi
    sleep 0.2
  done
  exit 2
fi
RUNNER
  "$bin" schedule --watch --passes 30 --slots 1 --interval 1 > "$scratch/log-$level" &
  pid=$!
  trap '"$bin" schedule --stop >/dev/null; wait "$pid" || true; cat "$scratch/log-$level"; rm -rf "$scratch"' EXIT
  for tick in $(seq 1 900); do test ! -d "$scratch/first-$level" || break; sleep 0.2; done
  test -d "$scratch/first-$level"
  cd "$scratch/beta"
  "$bin" task new "urgent-$level" --goal "local" --due 1h --dod checked --no-focus --harm now --why-urgent "blocked fixture" >/dev/null
  for tick in $(seq 1 1500); do
    if test "$(wc -l < "$scratch/order-$level")" -ge 6 &&
       grep -q '"workers": {}' "$HARNESS_HOME/engineers/default/schedule/ledger.json"; then
      break
    fi
    kill -0 "$pid"
    sleep 0.2
  done
  grep -q '"workers": {}' "$HARNESS_HOME/engineers/default/schedule/ledger.json"
  "$bin" schedule --stop >/dev/null
  wait "$pid"
  trap 'rm -rf "$scratch"' EXIT
  cat "$scratch/order-$level"
  test "$(paste -sd, "$scratch/order-$level")" = "alpha,beta,beta,beta,alpha,alpha"
  grep -q requested_yield "$scratch/log-$level"
done

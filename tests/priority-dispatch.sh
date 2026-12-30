#!/bin/sh
# Start a real worker with one free slot and two aging competitors.
set -eu
bin="${HARNESS_TEST_BINARY:-$PWD/target/debug/harness}"
scratch=$(mktemp -d)
trap 'rm -rf "$scratch"' EXIT
export HOME="$scratch" HARNESS_HOME="$scratch/home" HARNESS_RESOURCE_PRESSURE_FILE="$scratch/pressure"
unset HARNESS_ROUND HARNESS_ENGINEER HARNESS_SESSION HARNESS_DRIVEN HARNESS_DELEGATED HARNESS_SCHEDULED
echo '{"level":"ok"}' > "$scratch/pressure"
export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1
cd "$scratch"
"$bin" setup --name Test --role tester >/dev/null
cat > runner <<'RUNNER'
#!/bin/sh
echo "${PWD##*/}" >> "$HOME/calls"
RUNNER
chmod +x runner
cat >> "$HARNESS_HOME/engineers/default/engineer.toml" <<EOF

[tiers.flash]
agent="local-test"
model="fixture"
[runners.local-test]
command=["$scratch/runner","{prompt}"]
EOF
for id in eight-days four-hours outage; do
  mkdir "$scratch/$id"
  cd "$scratch/$id"
  git init -q
  git -c user.name=Fixture -c user.email=fixture@example.org commit -qm base --allow-empty
  "$bin" init --id "$id" --verify true >/dev/null
  set --
  case "$id" in
    eight-days) export HARNESS_NOW=2026-01-01T12:00:00Z ;;
    four-hours) export HARNESS_NOW=2026-01-09T08:00:00Z ;;
    outage)
      export HARNESS_NOW=2026-01-09T12:00:00Z
      set -- --harm now --why-urgent 'Checkout requests are failing' ;;
  esac
  "$bin" task new "$id" --goal "local check" --due 1h --dod checked --no-focus "$@" >/dev/null
done
"$bin" schedule --once --slots 1 --passes 3 > "$scratch/selection"
cat "$scratch/calls"
test "$(paste -sd, "$scratch/calls")" = "outage,outage,outage"
grep -q '"wait_bonus":4' "$scratch/selection"
grep -q '"wait_bonus":5' "$scratch/selection"

#!/bin/sh
# Offline by default. --try permits a temporary download if no CLI is installed.
set -eu
bin=$(command -v harness || true)
umask 077
box=$(mktemp -d /tmp/harness-demo.XXXXXXXX)
trap 'rm -rf "$box"' EXIT
trap 'exit 1' HUP INT TERM
cd "$box"
mkdir home checkout
case "$bin" in
  /*) ;;
  *)
    if [ "${1:-}" != --try ]; then
      echo 'Install the full Harness CLI first or use --try.' >&2
      exit 1
    fi
    echo 'Downloading the demo CLI (v0.2.22) into a temporary home...'
    export HOME="$box/home" PATH=/usr/bin:/bin:/usr/sbin:/sbin
    curl -qfsSL --retry 2 https://raw.githubusercontent.com/Danceiny/harness/v0.2.22/install.sh -o install.sh
    if command -v sha256sum >/dev/null; then sum=$(sha256sum install.sh); else sum=$(shasum -a 256 install.sh); fi
    test "${sum%% *}" = 0c2397e0a2a612065758624a31e6b98181553f3a2b053f9dc7d1385593cc8749 || { echo 'Installer checksum mismatch' >&2; exit 1; }
    env -i HOME="$HOME" PATH="$PATH" HARNESS_HOME="$box/engineer" sh install.sh --release --version v0.2.22 --no-setup --no-integrate >setup.log || { cat setup.log >&2; exit 1; }
    bin="$HOME/.local/bin/harness" ;;
esac
echo 'TWO TAPS. HOW MANY CHARGES?'
echo 'Scripted replay · real Harness evidence · temporary checkout'
env -i HOME="$box/home" HARNESS_HOME="$box/engineer" CLI="$bin" PATH=/usr/bin:/bin:/usr/sbin:/sbin sh -eu <<'REPLAY'
cd checkout
git init -q
export HARNESS_SESSION=checkout
"$CLI" init >/dev/null
echo
echo '1 / Challenge the claim'
echo 'A single tap works. Now replay the same order twice.'
"$CLI" task new 'One charge per order' --due 1h --dod 'Charge a retry once and two distinct orders twice.' >../task
head -1 ../task
cat >retry.sh <<'CHECK'
set -eu
one=$(printf 'order-1\n' | sh charge.sh)
retry=$(printf 'order-1\norder-1\n' | sh charge.sh)
two=$(printf 'order-1\norder-2\n' | sh charge.sh)
printf 'Single tap: %s   Retry: %s   Separate orders: %s\n' "$one" "$retry" "$two"
test "$one" = 1 && test "$retry" = 1 && test "$two" = 2
CHECK
echo 'awk "END { print NR }"' >charge.sh
"$CLI" prove -- sh retry.sh >../before || :
cat ../before
grep -q 'Retry: 2' ../before
"$CLI" checkpoint -m 'Hold the rollout. Deduplicate by order ID and rerun retry.sh.' >/dev/null
echo
echo '2 / Switch sessions without copying the chat'
export HARNESS_SESSION=review
"$CLI" handoff >../note
grep -F 'Hold the rollout.' ../note
"$CLI" evidence list --limit 1 >../previous
grep 'exit=1' ../previous
echo
echo '3 / Reuse the test'
echo 'sort -u | awk "END { print NR }"' >charge.sh
"$CLI" prove -- sh retry.sh >../after
cat ../after
grep -q 'Retry: 1   Separate orders: 2' ../after
"$CLI" evidence list --limit 2 >../history
grep -q 'exit=0' ../history
grep -q 'exit=1' ../history
echo
echo 'One retry, one charge. Both results survived the handoff.'
echo 'Still open: concurrent requests. This fixture only tested sequential retries.'
echo 'Try it in your project: save a checkpoint, switch agents, then inspect the evidence.'
REPLAY

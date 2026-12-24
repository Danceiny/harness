#!/bin/sh
# Two Orca terminals can outlive the same panel request. Stop the first in
# its download, deliver the retry, then force a failure and check cleanup.
set -eu
root=$(cd "$(dirname "$0")/.." && pwd -P)
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
trap 'exit 1' HUP INT TERM
mkdir -p "$tmp/bin" "$tmp/home" "$tmp/tmp"
cat > "$tmp/bin/curl" <<'STUB'
#!/bin/sh
echo download >> "$HOME/calls"
while [ ! -f "$HOME/finish" ]; do sleep 0.1; done
exit 1
STUB
chmod +x "$tmp/bin/curl"
install_once() {
  env -i PATH="$tmp/bin:/usr/bin:/bin:/usr/sbin:/sbin" HOME="$tmp/home" \
    HARNESS_HOME="$tmp/home/.harness" TMPDIR="$tmp/tmp" \
    sh "$root/install.sh" --release --if-missing --version v9.9.9 --no-integrate --no-setup
}
install_once >"$tmp/first" 2>&1 &
pid=$!
i=0
while [ ! -s "$tmp/home/calls" ]; do
  i=$((i+1)); [ "$i" -lt 200 ] || { cat "$tmp/first"; exit 1; }
  sleep 0.1
done
install_once >"$tmp/retry" 2>&1 &
second=$!
i=0
while [ ! -s "$tmp/retry" ] && [ "$i" -lt 100 ]; do i=$((i+1)); sleep 0.1; done
touch "$tmp/home/finish"
wait "$second"
if wait "$pid"; then echo "Failed download claimed success"; exit 1; fi
grep -q 'installation may be running' "$tmp/retry"
[ "$(wc -l <"$tmp/home/calls")" -eq 1 ]
[ ! -e "$tmp/home/.local/bin/.harness-install.lock" ]
# A late worker which passed the plugin's initial guard must not reinstall.
mkdir -p "$tmp/home/.local/share/harness"
echo kept > "$tmp/home/.local/share/harness/.install"
install_once >"$tmp/late" 2>&1
grep -q 'Existing Harness kept' "$tmp/late"
grep -qx kept "$tmp/home/.local/share/harness/.install"
[ "$(wc -l <"$tmp/home/calls")" -eq 1 ]
[ ! -e "$tmp/home/.local/bin/.harness-install.lock" ]
echo 'Concurrent, failed and late Orca installs passed'

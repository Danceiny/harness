#!/bin/sh
# H3 for the processes of frontend work, with a stand-in for the agent. The session starts three things
# in the background: a headless browser with a debugging port, which forks helpers of its own; a watcher
# (`node --watch`); and a dev server that forks a worker. Another dev server is started outside any
# session. After the session ends, every process of the first three must be gone, the helpers included,
# and the other server must still run.
#
# Needs: node, a Chromium or Chrome (CHROME, else the first found of /opt/pw-browsers/chromium,
# google-chrome, chromium), git.
# Usage: stand-in-frontend.sh <harness binary> <scratch dir>
set -eu
HARNESS=$(cd "$(dirname "$1")" && pwd)/$(basename "$1")
dir=$2
if [ -z "${CHROME:-}" ]; then
    for c in /opt/pw-browsers/chromium "$(command -v google-chrome || true)" "$(command -v chromium || true)"; do
        [ -n "$c" ] && [ -x "$c" ] && CHROME=$c && break
    done
fi
[ -n "${CHROME:-}" ] || { echo "no Chromium or Chrome found: set CHROME" >&2; exit 2; }
rm -rf "$dir"; mkdir -p "$dir/repo" "$dir/user"
ln -s /bin/sh "$dir/agent"   # an agent tool as harness sees one: a process that is not a shell
export HOME="$dir/user" HARNESS_HOME="$dir/home" HARNESS CHROME GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1
cd "$dir/repo"
"$dir/agent" -c 'git init -q -b main; git config user.email a@example.invalid; git config user.name t;
  "$HARNESS" setup --name ada >/dev/null; "$HARNESS" init --verify true --id demo >/dev/null; git add -A; git commit -q -m start'

# A dev server that forks a worker, as bundlers do.
cat > server.js <<'JS'
const { fork } = require('child_process');
if (process.argv[2] === 'worker') { setInterval(() => {}, 1000); }
else { fork(__filename, ['worker']); require('http').createServer((q, s) => s.end('ok')).listen(0); }
JS
echo 'setInterval(() => {}, 1000);' > app.js

node server.js > /dev/null 2>&1 &
foreign=$!
echo "outside any session: dev server $foreign"

cat > "$dir/session.sh" <<'SESSION'
hook() { printf '{"session_id":"S1","cwd":"%s"%s}' "$PWD" "$2" | "$HARNESS" hook "$1" --agent claude; }
bash_call() { hook post-tool ",\"tool_name\":\"Bash\",\"tool_input\":{\"command\":\"$1\"},\"tool_response\":{\"stdout\":\"\"}"; }
hook session-start '' >/dev/null
export HARNESS_SESSION=S1
# Each in a shell of its own that returns at once, as an agent tool's Bash call does.
sh -c 'nohup "$CHROME" --headless=new --no-sandbox --remote-debugging-port=0 --user-data-dir=../profile about:blank > ../chrome.log 2>&1 & echo $! > ../browser.pid'
 bash_call 'nohup chrome --headless --remote-debugging-port=0 &'
sh -c 'nohup node --watch app.js > /dev/null 2>&1 & echo $! > ../watcher.pid'
 bash_call 'nohup node --watch app.js &'
sh -c 'nohup node server.js > /dev/null 2>&1 & echo $! > ../server.pid'
 bash_call 'nohup node server.js &'
sleep 2
"$HARNESS" lease list | grep -c "registered by a hook" | sed 's/^/registered by the hooks: /'
# Every process under the three, the browser's helpers among them, read before the session ends.
descendants() { for p in "$@"; do echo "$p"; descendants $(pgrep -P "$p" || true); done; }
descendants $(cat ../browser.pid ../watcher.pid ../server.pid) | sort -u > ../started
hook session-end ',"reason":"exit"'
SESSION

"$dir/agent" -c "$(cat "$dir/session.sh")"   # -c, as an agent tool runs a command
started=$(cat ../started)
echo "the session's processes before it ended: $(echo "$started" | wc -l)"

for _ in $(seq 1 60); do
    alive=$(for p in $started; do kill -0 "$p" 2>/dev/null && echo "$p"; done || true)
    [ -z "$alive" ] && break
    sleep 0.5
done
echo "after the session ended:"
echo "  its processes still running: $(echo "$alive" | grep -c . || true)"
echo "  the other dev server: $(kill -0 "$foreign" 2>/dev/null && echo still running || echo GONE)"
foreign_ok=$(kill -0 "$foreign" 2>/dev/null && echo yes || true)
pkill -P "$foreign" 2>/dev/null || true; kill "$foreign" 2>/dev/null || true
for p in $alive; do kill "$p" 2>/dev/null || true; done
[ -z "$alive" ] && [ -n "$foreign_ok" ]

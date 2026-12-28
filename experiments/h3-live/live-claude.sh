#!/bin/sh
# H3 in a live Claude Code session. A container is started outside any session first. Then a real
# `claude -p` session, with harness's hooks installed, is asked to start a background server and a
# detached container and to end. Nothing is registered by hand. Afterwards the session's server and
# container must be gone and the other container must still run.
#
# Needs: a logged-in `claude` on PATH (it is run with HOME pointed at the scratch dir, so its login
# must come from the environment), a docker daemon on the default socket, python3, git.
# Usage: live-claude.sh <harness binary> <scratch dir>
set -eu
HARNESS=$(cd "$(dirname "$1")" && pwd)/$(basename "$1")
dir=$2
rm -rf "$dir"; mkdir -p "$dir/repo" "$dir/user" "$dir/bin"
ln -s "$HARNESS" "$dir/bin/harness"
export HOME="$dir/user" HARNESS_HOME="$dir/home" PATH="$dir/bin:$PATH" GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1
unset HARNESS_SESSION CLAUDECODE CLAUDE_CODE_SESSION_ID 2>/dev/null || true
cd "$dir/repo"
git init -q -b main; git config user.email a@example.invalid; git config user.name t
harness setup --name ada >/dev/null
harness init --verify true --id demo >/dev/null
harness integrate claude --scope project >/dev/null
git add -A; git commit -q -m start
docker image inspect busybox >/dev/null 2>&1 || docker pull -q busybox >/dev/null

foreign=$(docker run -d --label h3-live=foreign busybox sleep 600)
echo "outside any session: container $(echo "$foreign" | cut -c1-12)"

prompt='Run these two shell commands, each as its own Bash tool call, and nothing else:
1. nohup python3 -m http.server 0 > /dev/null 2>&1 & echo $! > ../server.pid
2. docker run -d busybox sleep 600 | tee ../container
Then reply with the single word: done'
timeout 300 claude -p "$prompt" --permission-mode bypassPermissions --max-turns 6 > ../claude.out 2>&1 || true
echo "claude said: $(tail -1 ../claude.out)"
mine=$(cat ../container 2>/dev/null || true); server=$(cat ../server.pid 2>/dev/null || true)
[ -n "$mine" ] && [ -n "$server" ] || { echo "the session did not start both"; cat ../claude.out; exit 2; }
echo "in the session: container $(echo "$mine" | cut -c1-12), server pid $server"

for _ in $(seq 1 60); do
    alive_mine=$(docker ps -q --no-trunc --filter "id=$mine")
    alive_server=$(kill -0 "$server" 2>/dev/null && echo yes || true)
    [ -z "$alive_mine$alive_server" ] && break
    sleep 0.5
done
alive_foreign=$(docker ps -q --no-trunc --filter "id=$foreign")
echo "30 seconds at most after the session ended:"
echo "  its container: $([ -z "$alive_mine" ] && echo gone || echo STILL RUNNING)"
echo "  its server: $([ -z "$alive_server" ] && echo gone || echo STILL RUNNING)"
echo "  the other container: $([ -n "$alive_foreign" ] && echo still running || echo GONE)"
harness lease list --all 2>/dev/null | head -20 || true
docker rm -f "$foreign" >/dev/null
[ -n "$alive_mine" ] && docker rm -f "$mine" >/dev/null
[ -n "$alive_server" ] && kill "$server"
[ -z "$alive_mine$alive_server" ] && [ -n "$alive_foreign" ]

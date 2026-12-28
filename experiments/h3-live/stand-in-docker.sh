#!/bin/sh
# H3 against a real container engine, with a stand-in for the agent (rust/tests/reclaim.rs does the same
# without docker). Outside any session, a container is started, and service `old` of a compose project.
# A session then starts a container, a server and the whole compose project (`old` is already up, so only
# `new` is made); its post-tool hooks see the commands return, and the session ends. Afterwards the
# session's container, server and `new` must be gone, and the other container and `old` must still run.
#
# Needs: a docker daemon on the default socket, the busybox image (pulled if missing), python3, git.
# With CRASH=1 the agent is killed instead of ending the session, and the next session's first hook
# must give the things back.
# Usage: [CRASH=1] stand-in-docker.sh <harness binary> <scratch dir>
set -eu
HARNESS=$(cd "$(dirname "$1")" && pwd)/$(basename "$1")
dir=$2
rm -rf "$dir"; mkdir -p "$dir/repo" "$dir/user"
ln -s /bin/sh "$dir/agent"   # an agent tool as harness sees one: a process that is not a shell
export HOME="$dir/user" HARNESS_HOME="$dir/home" HARNESS GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1
cd "$dir/repo"

"$dir/agent" -c 'git init -q -b main; git config user.email a@example.invalid; git config user.name t;
  "$HARNESS" setup --name ada >/dev/null; "$HARNESS" init --verify true --id demo >/dev/null; git add -A; git commit -q -m start'
docker image inspect busybox >/dev/null 2>&1 || docker pull -q busybox >/dev/null

foreign=$(docker run -d --label h3-live=foreign busybox sleep 600)
printf 'services:\n  old: {image: busybox, command: sleep 600}\n  new: {image: busybox, command: sleep 600}\n' > compose.yml
docker compose -p h3live up -d old 2>/dev/null
old=$(docker compose -p h3live ps -q old)
echo "outside any session: container $(echo "$foreign" | cut -c1-12), compose service old $(echo "$old" | cut -c1-12)"

# One session is one agent process: its hooks and its commands run under it.
cat > "$dir/session.sh" <<'SESSION'
hook() { printf '{"session_id":"S1","cwd":"%s"%s}' "$PWD" "$2" | "$HARNESS" hook "$1" --agent claude; }
bash_call() { hook post-tool ",\"tool_name\":\"Bash\",\"tool_input\":{\"command\":\"$1\"},\"tool_response\":{\"stdout\":\"$2\"}"; }
hook session-start '' >/dev/null
sleep 1   # the start is written to the second; what is made in that second is not taken as the session's
mine=$(HARNESS_SESSION=S1 docker run -d busybox sleep 600); echo "$mine" > ../container
HARNESS_SESSION=S1 sh -c 'nohup python3 -m http.server 0 >/dev/null 2>&1 & echo $! > ../server.pid'; sleep 0.3
bash_call 'docker run -d busybox sleep 600' "$mine"
bash_call 'nohup python3 -m http.server 0 &' ''
HARNESS_SESSION=S1 docker compose -p h3live up -d 2>/dev/null
bash_call 'docker compose -p h3live up -d' ''
"$HARNESS" lease list
if [ -n "${CRASH:-}" ]; then kill -9 $$; fi
hook session-end ',"reason":"exit"'
SESSION
"$dir/agent" -c "$(cat "$dir/session.sh")" || true   # -c, as an agent tool runs a command
if [ -n "${CRASH:-}" ]; then
    echo "the agent was killed; another session starts"
    "$dir/agent" -c 'printf "{\"session_id\":\"S2\",\"cwd\":\"%s\"}" "$PWD" | "$HARNESS" hook session-start --agent claude >/dev/null'
fi

mine=$(cat ../container); server=$(cat ../server.pid); new=$(docker compose -p h3live ps -a -q new)
echo "in session S1: container $(echo "$mine" | cut -c1-12), server pid $server"
for _ in $(seq 1 60); do
    alive_mine=$(docker ps -q --no-trunc --filter "id=$mine"; docker ps -q --no-trunc --filter "id=$new")
    alive_server=$(kill -0 "$server" 2>/dev/null && echo yes || true)
    [ -z "$alive_mine$alive_server" ] && break
    sleep 0.5
done
alive_foreign=$(docker ps -q --no-trunc --filter "id=$foreign")
alive_old=$(docker ps -q --no-trunc --filter "id=$old")
echo "after the session $([ -n "${CRASH:-}" ] && echo crashed || echo ended):"
echo "  its container and compose service new: $([ -z "$alive_mine" ] && echo gone || echo STILL RUNNING)"
echo "  its server: $([ -z "$alive_server" ] && echo gone || echo STILL RUNNING)"
echo "  the other container: $([ -n "$alive_foreign" ] && echo still running || echo GONE)"
echo "  compose service old: $([ -n "$alive_old" ] && echo still running || echo GONE)"
docker rm -f "$foreign" >/dev/null
docker compose -p h3live down -t 0 >/dev/null 2>&1
[ -z "$alive_mine$alive_server" ] && [ -n "$alive_foreign" ] && [ -n "$alive_old" ]

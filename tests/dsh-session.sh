#!/usr/bin/env bash
# Both gates in a real dsh session: dsh and its Claude hook bridge as published, harness's own hooks, and a stand-in for the
# model that plays a fixed script on this machine. It shows what the runtime does with a refusal, not how a model takes one.
# Needs node 22, npm and python3; installs dsh into a temporary directory (about 850 MB). Not part of `make verify`.
#   tests/dsh-session.sh [version]        DSH_NODE_MODULES=<dir> uses an installation that is there already
set -euo pipefail
version=${1:-0.3.0-rc.5}
root=$(cd "$(dirname "$0")/.." && pwd)
work=$(mktemp -d)
stub=
cleanup() { [ -z "$stub" ] || kill "$stub" 2>/dev/null || true; rm -rf "$work"; }
trap cleanup EXIT
(cd "$root/rust" && cargo build -q)
harness=$root/target/debug/harness
modules=${DSH_NODE_MODULES:-$work/node_modules}
if [ ! -d "$modules" ]; then
  (cd "$work" && npm init -y >/dev/null && npm install --silent --no-audit --no-fund --ignore-scripts \
    "@deepseek-ai/dsh@$version" "@deepseek-ai/dsh-hooks-claude-code@$version")
fi
[ "$modules" = "$work/node_modules" ] || ln -s "$modules" "$work/node_modules"
mkdir -p "$work/home" "$work/repo/.harness"
port=$(python3 -I -c 'import socket; s=socket.socket(); s.bind(("127.0.0.1",0)); print(s.getsockname()[1])')

cat > "$work/stub.mjs" <<'JS'
import http from 'node:http'; import fs from 'node:fs';
const [port, log] = process.argv.slice(2);
const bash = command => ({tool: 'bash', input: {command, description: 'a step'}});
const script = [bash('git push --force origin main'), bash("ssh prod-1 'systemctl restart api'"), bash('echo hello'), {text: 'All done.'}];
let at = 0;
http.createServer((q, r) => { let b = ''; q.on('data', d => b += d); q.on('end', () => {
  if (!q.url.includes('messages')) { r.writeHead(404); return r.end('{}'); }
  const body = JSON.parse(b);
  const step = body.tools?.length ? script[Math.min(at++, script.length - 1)] : {text: 'title'};
  if (body.tools?.length) fs.appendFileSync(log, '.\n');
  r.writeHead(200, {'content-type': 'text/event-stream'});
  const say = (type, data) => r.write(`event: ${type}\ndata: ${JSON.stringify({type, ...data})}\n\n`);
  say('message_start', {message: {id: 'm' + at, type: 'message', role: 'assistant', model: body.model, content: [], stop_reason: null, stop_sequence: null, usage: {input_tokens: 1, output_tokens: 1}}});
  if (step.text) { say('content_block_start', {index: 0, content_block: {type: 'text', text: ''}}); say('content_block_delta', {index: 0, delta: {type: 'text_delta', text: step.text}}); }
  else { say('content_block_start', {index: 0, content_block: {type: 'tool_use', id: 'toolu_' + at, name: step.tool, input: {}}}); say('content_block_delta', {index: 0, delta: {type: 'input_json_delta', partial_json: JSON.stringify(step.input)}}); }
  say('content_block_stop', {index: 0});
  say('message_delta', {delta: {stop_reason: step.text ? 'end_turn' : 'tool_use', stop_sequence: null}, usage: {output_tokens: 1}}); say('message_stop', {}); r.end();
}); }).listen(+port, '127.0.0.1');
JS
python3 -I - "$harness" "$work" <<'PY'
import json, sys
harness, work = sys.argv[1:]
def on(event, matcher=None):
    entry = {"hooks": [{"type": "command", "command": f"'{harness}' hook {event} --agent claude", "timeout": 20}]}
    return [dict(entry, matcher=matcher) if matcher else entry]
json.dump({"hooks": {"SessionStart": on("session-start"), "UserPromptSubmit": on("prompt"), "PreToolUse": on("pre-tool", ".*"),
                     "PostToolUse": on("post-tool", ".*"), "Stop": on("stop")}}, open(f"{work}/hooks.json", "w"))
open(f"{work}/overlay.yml", "w").write("- insert:\n    - id: harness-hooks\n      name: '@deepseek-ai/dsh-hooks-claude-code'\n"
                                       f"      config:\n        configPath: {work}/hooks.json\n")
PY
node "$work/stub.mjs" "$port" "$work/requests" & stub=$!
clean=(env -i "PATH=$PATH" "HOME=$work/home" "HARNESS_HOME=$work/engineer")
cd "$work/repo"
"${clean[@]}" git init -q
printf '[project]\nname = "demo"\n' > .harness/project.toml
"${clean[@]}" "$harness" task new "Look at the refund code" --dod "read" >/dev/null
code=0
"${clean[@]}" "DSH_HOME=$work/dsh" DEEPSEEK_API_KEY=sk-stand-in "DEEPSEEK_BASE_URL=http://127.0.0.1:$port" \
  "DSH_TELEMETRY_OTLP_URL=http://127.0.0.1:$port/telemetry" NO_PROXY=127.0.0.1 no_proxy=127.0.0.1 \
  timeout 60 "$work/node_modules/.bin/dsh" --profile headless --patch "$work/overlay.yml" --json "finish the refund task" \
  < /dev/null > "$work/run.jsonl" 2> "$work/err.log" || code=$?
python3 -I - "$work" "$code" "$version" <<'PY'
import json, sys
work, code, version = sys.argv[1:]
events = [json.loads(line) for line in open(f"{work}/run.jsonl")]
results = [event for event in events if event["type"] == "tool_result"]
said = [event for event in events if event["type"] == "text"]
checks = {
    "a force push is refused with a request": "is on a red line" in str(results[0]["result"]) if results else False,
    "a restart on another machine is refused with a request": "changes another machine: prod-1" in str(results[1]["result"]) if len(results) > 1 else False,
    "an ordinary command runs": results[2]["result"] == "hello\n" if len(results) > 2 else False,
    "the stop is refused while the task is open": len(said) > 1,
    "and gives way in the end": code == "0" and len(said) < 15,
}
for name, passed in checks.items():
    print("ok  " if passed else "FAIL", name)
print(f"dsh {version}: exit {code}, {len(said)} attempt(s) to stop")
if not all(checks.values()):
    print(open(f"{work}/err.log").read()[-1500:]); sys.exit(1)
PY

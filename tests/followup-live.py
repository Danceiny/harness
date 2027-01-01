#!/usr/bin/env python3
"""macOS: real CLI processes, synthetic loopback model and isolated driver. No GUI claims.

HARNESS_BIN=/path/to/harness python3 tests/followup-live.py codex --runs 20
Run with claude separately. The driver supplies context and routes a synthetic update
back to the same host thread. No agent settings are installed. The measured interval
includes the driver and ends on completed agent output, not on actual screen paint.
Pass --telemetry-local to check isolated counters without enabling uploads. Both
cache arms then have telemetry enabled. For an isolated telemetry A/B, use
followup-l3.py. The fixture arm reads the same fact as the project lookup.
"""
import argparse
import hashlib
import http.server
import json
import math
import os
from pathlib import Path
import queue
import subprocess
import shutil
import tempfile
import threading
import time
import uuid

ROOT = Path(__file__).resolve().parents[1]
BINARY = Path(os.environ.get("HARNESS_BIN", ROOT / "target/debug/harness")).resolve()
CLOCK = time.monotonic_ns


def elapsed(start):
    return round((CLOCK() - start) / 1e6, 2)


class Model(http.server.BaseHTTPRequestHandler):
    """Scripted SSE endpoints. Protocol usage of zero means unmetered."""
    def log_message(self, *_):
        pass

    def do_POST(self):
        body = json.loads(self.rfile.read(int(self.headers["content-length"])))
        key = "messages" if "messages" in body else "input"
        # Claude Code may append a system message after the user turn.
        incoming = (next(item for item in reversed(body[key]) if item.get("role") == "user")
                    if key == "messages" else body[key][-1])
        question = json.dumps(incoming, ensure_ascii=False)
        if "resolved-item-two" in question:
            text = "Blocker 2 resolved. Two remain."
        elif "420 ms" in question:
            text = "Blocker 2: P99 420 ms, over 300 ms."
        elif "observed-3" in question:
            text = "Three blockers at 10:00 UTC. Current status unverified."
        else:
            text = "Three blockers: database, latency, export."
        self.server.sizes.append(len(json.dumps(body).encode()))
        self.send_response(200)
        self.send_header("content-type", "text/event-stream")
        self.end_headers()

        def event(kind, **payload):
            data = json.dumps(dict(type=kind, **payload))
            self.wfile.write(f"event: {kind}\ndata: {data}\n\n".encode())

        uid = uuid.uuid4().hex
        usage = dict(input_tokens=0, output_tokens=0)
        if key == "messages":
            event("message_start", message=dict(type="message", id="msg_" + uid, role="assistant",
                  model=body["model"], content=[], usage=usage, stop_reason=None, stop_sequence=None))
            event("content_block_start", index=0, content_block=dict(type="text", text=""))
            event("content_block_delta", index=0, delta=dict(type="text_delta", text=text))
            event("content_block_stop", index=0)
            event("message_delta", delta=dict(stop_reason="end_turn", stop_sequence=None), usage=usage)
            event("message_stop")
        else:
            event("response.created", response=dict(id=uid))
            item = dict(type="message", id="m" + uid, role="assistant",
                        content=[dict(type="output_text", text=text)])
            event("response.output_item.done", output_index=0, item=item)
            event("response.completed", response=dict(id=uid, usage=dict(usage, total_tokens=0)))


class Client:
    def __init__(self, host, cwd, env, port):
        self.host, self.seq = host, 0
        self.q = queue.Queue()
        self.err = tempfile.TemporaryFile()
        url = f"http://127.0.0.1:{port}"
        if host == "codex":
            provider = ('model_providers.loop={name="loop",base_url="' + url +
                        '/v1",env_key="LOCAL_ONLY",wire_api="responses"}')
            args = ["codex", "app-server", "-c", 'model="scripted"', "-c",
                    'model_provider="loop"', "-c", provider, "-c", "analytics.enabled=false"]
        else:
            self.sid = str(uuid.uuid4())
            args = ["claude", "-p", "--verbose", "--input-format", "stream-json", "--output-format",
                    "stream-json", "--tools", "", "--session-id", self.sid, "--model", "sonnet"]
        profile = f'(version 1)(allow default)(deny network*)(allow network-outbound (remote ip "localhost:{port}"))'
        self.p = subprocess.Popen(["/usr/bin/sandbox-exec", "-p", profile, *args],
                                  cwd=cwd, env=dict(env, ANTHROPIC_BASE_URL=url),
                                  stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=self.err,
                                  text=True, start_new_session=True)
        def read():
            for line in self.p.stdout:
                self.q.put(json.loads(line))
            self.q.put(None)
        threading.Thread(target=read, daemon=True).start()

    def start(self):
        if self.host == "codex":
            self.call("initialize", dict(clientInfo=dict(name="local-observer", version="1")))
            self.send(dict(method="initialized"))
            self.sid = self.call("thread/start", dict(model="scripted", modelProvider="loop",
                                 approvalPolicy="never", sandbox="read-only"))["thread"]["id"]

    def send(self, obj):
        self.p.stdin.write(json.dumps(obj, ensure_ascii=False) + "\n")
        self.p.stdin.flush()

    def read(self):
        try:
            obj = self.q.get(timeout=90)
        except queue.Empty:
            obj = None
        if obj is None:
            self.err.seek(0)
            raise RuntimeError(self.err.read()[-1000:].decode(errors="replace"))
        return obj

    def call(self, method, params):
        self.seq += 1
        self.send(dict(id=self.seq, method=method, params=params))
        while True:
            obj = self.read()
            if obj.get("id") == self.seq:
                if "error" in obj:
                    raise RuntimeError(obj["error"])
                return obj["result"]

    def answer(self, text):
        if self.host == "codex":
            self.call("turn/start", dict(threadId=self.sid, input=[dict(type="text", text=text)]))
            result = None
            while True:
                event = self.read()
                params = event.get("params", {})
                if event.get("method") == "item/completed" and params["item"]["type"] == "agentMessage":
                    assert params["threadId"] == self.sid
                    result = params["item"]["text"]
                if event.get("method") == "turn/completed":
                    if not result:
                        raise RuntimeError(params)
                    return result
        self.send(dict(type="user", session_id=self.sid, parent_tool_use_id=None,
                       message=dict(role="user", content=text)))
        while True:
            event = self.read()
            if event.get("type") == "result":
                if event.get("is_error"):
                    raise RuntimeError(event.get("result"))
                assert event["session_id"] == self.sid
                return event["result"]

    def close(self):
        self.p.terminate()
        try:
            self.p.wait(timeout=4)
        except subprocess.TimeoutExpired:
            self.p.kill()
            self.p.wait()
        self.err.close()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("host", choices=["codex", "claude"])
    parser.add_argument("--runs", type=int, default=20)
    parser.add_argument("--stream", action="store_true", help="Use the persistent JSONL bridge")
    parser.add_argument("--telemetry-local", action="store_true",
                        help="Check local metrics in the scratch home, with uploads disabled")
    args = parser.parse_args()
    if args.runs < 1:
        parser.error("positive count required")
    with tempfile.TemporaryDirectory(prefix="followup-live-") as temp:
        base = Path(temp).resolve()
        cwd = base / "project"
        (cwd / ".harness").mkdir(parents=True)
        (base / ".codex").mkdir()
        (base / ".claude").mkdir()
        (cwd / ".harness/project.toml").write_text('[project]\nid="demo"\nname="demo"\n')
        env = dict(HOME=str(base), PATH=os.environ["PATH"], TMPDIR=str(base), LOCAL_ONLY="fake",
                   HARNESS_HOME=str(base / "private"), CODEX_HOME=str(base / ".codex"),
                   CLAUDE_CONFIG_DIR=str(base / ".claude"), CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC="1",
                   ANTHROPIC_API_KEY="fake", DISABLE_AUTOUPDATER="1", DISABLE_TELEMETRY="1",
                   GIT_CONFIG_GLOBAL=os.devnull, NO_PROXY="127.0.0.1")
        server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Model)
        server.sizes = []
        threading.Thread(target=server.serve_forever, daemon=True).start()
        # Give each experiment its own executable identity so we can wait for
        # detached ticks without waiting for unrelated work sharing the same binary.
        worker = base / "harness"
        shutil.copy2(BINARY, worker)
        if args.telemetry_local:
            subprocess.run([worker, "telemetry", "local"], cwd=cwd, env=env,
                           capture_output=True, check=True, timeout=30)
        client = Client(args.host, cwd, env, server.server_port)
        try:
            client.start()
            print(json.dumps(dict(host=args.host, binary=hashlib.sha256(BINARY.read_bytes()).hexdigest(),
                                  stream=args.stream, model="local scripted", screen="unverified", tokens=None,
                                  warmup=client.answer("List blockers"))), flush=True)
            if args.stream:
                with subprocess.Popen([worker, "followup", "stream"], cwd=cwd, env=env, text=True,
                                      stdin=subprocess.PIPE, stdout=subprocess.PIPE) as bridge:
                    try:
                        benchmark(args, client, cwd, env, server, bridge)
                    finally:
                        bridge.stdin.close()
                        bridge.wait(timeout=10)
            else:
                benchmark(args, client, cwd, env, server)
        finally:
            client.close()
            server.shutdown()
            # A deliver action can reach the observer before its status is
            # persisted, and a tick can still be processing older receipts.
            deadline = time.monotonic() + 180
            while time.monotonic() < deadline:
                procs = subprocess.check_output(["/bin/ps", "-axo", "command="], text=True)
                if not any(line.startswith(str(worker) + " followup tick") for line in procs.splitlines()):
                    break
                time.sleep(.5)
            else:
                raise RuntimeError("background tick did not exit")
        if args.telemetry_local:
            preview = json.loads(subprocess.check_output([worker, "telemetry", "preview"],
                                                         cwd=cwd, env=env, timeout=30))
            assert preview["mode"] == "local" and not preview["sending"]
            assert not any(preview[k] for k in ("pending", "queued", "today", "breakdown"))
            counters = preview["local"]
            print(json.dumps(dict(local=counters, host=args.host)), flush=True)
            # Each request uses a synthetic current check. The adapter never
            # reports display, even when the script reads the resulting turn.
            expected = dict(queued=args.runs, accepted=args.runs, shown=0, bind_ok=args.runs,
                            l1_hit=2 * args.runs + 1, l2_hit=args.runs, l3_hit=args.runs)
            for key, value in expected.items():
                actual = counters.get("followup/" + key, 0)
                if actual != value:
                    raise AssertionError((key, value, actual))
            assert not any(token in json.dumps(preview) for token in
                           (client.sid, "run-37", "observed-3", "420 ms", str(cwd)))

def benchmark(args, client, cwd, env, server, bridge=None):
    def run(payload, *cmd):
        if bridge:
            if cmd:
                payload = dict(op="hint", host=args.host, session=client.sid, task="release", text=payload["prompt"])
            bridge.stdin.write(json.dumps(payload, ensure_ascii=False) + "\n")
            bridge.stdin.flush()
            reply = json.loads(bridge.stdout.readline())
            if not reply.get("ok"):
                raise RuntimeError(reply)
            return reply["result"]["hint"] if cmd else reply["result"]
        result = subprocess.run([cwd.parent / "harness", *(cmd or ("followup", "request"))], input=json.dumps(payload),
                                cwd=cwd, env=env, text=True, capture_output=True, timeout=90)
        if result.returncode:
            raise RuntimeError(result.stderr)
        return result.stdout if cmd else json.loads(result.stdout)

    # Caller is the test bridge, not an installed hook. Cache-off reads the same local fixture.
    fact = dict(env="demo", id="latency", version="v1")
    observation = dict(fact, observed=1798400000, evidence="run-37", detail="P99 420 ms")
    fixture = cwd / "source.json"
    fixture.write_text(json.dumps(observation))
    record = dict(observation, op="record")
    summary = dict(env="demo", id="summary", version="v1")
    run(dict(summary, op="record", observed=1798400000, evidence="run-38", detail="observed-3"))
    bind = dict(op="bind", host=args.host, session=client.sid, task="release", answer="v1",
                items=[dict(claim="Three blockers", source="status", facts=[summary]),
                       dict(claim="Latency", facts=[fact]), dict(claim="Export", facts=[summary])])
    path = Path(env["HARNESS_HOME"]) / "engineers/default/projects/demo/followup"
    adapter = path / "adapter"
    adapter.write_text("""#!/bin/sh
case "$HARNESS_FOLLOWUP" in
    *'"action":"verify"'*) echo '{"status":"verified","major":false}' ;;
    *'"action":"deliver"'*)
        printf '%s' "$HARNESS_FOLLOWUP" > "incoming.$$"
        mv "incoming.$$" "message.$$"
        echo '{"status":"accepted"}' ;;
    *) echo '{"status":"accepted"}' ;;
esac
""")
    adapter.chmod(0o700)

    def hint(text):
        return run(dict(session_id=client.sid, prompt=text, cwd=str(cwd)),
                   "hook", "prompt", "--agent", args.host)

    def update(start):
        deadline = time.monotonic() + 60
        while time.monotonic() < deadline:
            for pending in path.glob("message.*"):
                msg = json.loads(pending.read_text())
                if msg["session"] != client.sid or msg["host"] != args.host or msg["source"] != "status":
                    raise RuntimeError("wrong update route")
                pending.unlink()
                # The driver submits a new turn after the original one ended. No person is typing.
                if client.answer("Synthetic source result: resolved-item-two") != "Blocker 2 resolved. Two remain.":
                    raise RuntimeError("correction missing")
                return elapsed(start)
            time.sleep(.02)
        raise RuntimeError("no background delivery")

    def measure(kind, arm, sample):
        target = other if kind in ("L2", "L3") else client
        before = len(server.sizes)
        start = CLOCK()
        if kind == "initial":
            if arm:
                run(record)
                run(bind)
            ready = CLOCK()
            result = target.answer("List blockers")
            expected = "Three blockers: database, latency, export."
        elif kind == "dynamic":
            context = hint("第一项现在呢？") if arm else "observed-3"
            if arm and "Live verification queued" not in context:
                raise RuntimeError(f"refresh did not queue for {sample}: {context[-600:]}")
            ready = CLOCK()
            result = target.answer("Current status? " + context)
            expected = "Three blockers at 10:00 UTC. Current status unverified."
        else:
            if not arm:
                context = fixture.read_text()
            elif kind == "L1":
                context = hint("第二项为什么阻塞？")
            elif kind == "L2":
                context = json.dumps(run(dict(op="expand", task="release", answer="v1", position=2)))
            else:
                context = json.dumps(run(dict(op="lookup", env="demo", id="latency")))
            ready = CLOCK()
            result = target.answer("Why is item two blocked? " + context)
            expected = "Blocker 2: P99 420 ms, over 300 ms."
        latency = elapsed(start)
        if result != expected or len(server.sizes) <= before:
            raise RuntimeError(f"unexpected {kind} result: {result!r}")
        row = dict(kind=kind, cache_enabled=arm, telemetry="local" if args.telemetry_local else "off",
                   sample=sample, output_ms=latency, preparation_ms=(ready - start) / 1e6,
                   model_body_bytes=sum(server.sizes[before:]))
        if kind == "dynamic" and arm:
            if sample == 0:
                second = CLOCK()
                result = client.answer("Why item two? " + hint("第二项为什么阻塞？"))
                if "420 ms" not in result:
                    raise RuntimeError("lost original second item")
                row["second_ms"] = elapsed(second)
            row["correction_ms"] = update(start)
        print(json.dumps(row), flush=True)
        return row

    other = Client(args.host, cwd, env, server.server_port)
    try:
        other.start()
        assert other.sid != client.sid
        other.answer("Work on another task")
        rows = []
        for sample in range(args.runs):
            for kind in ("initial", "L1", "L2", "L3", "dynamic"):
                for arm in ((False, True) if sample % 2 == 0 else (True, False)):
                    rows.append(measure(kind, arm, sample))
    finally:
        other.close()
    report = {}
    for kind in ("initial", "L1", "L2", "L3", "dynamic"):
        def p95(arm, metric="output_ms"):
            values = sorted(r[metric] for r in rows if r["cache_enabled"] == arm and r["kind"] == kind)
            return values[math.ceil(.95 * len(values)) - 1]
        report[kind] = dict(cache_off=p95(False), cache_on=p95(True),
                            cache_preparation=p95(True, "preparation_ms"))
        if kind == "dynamic":
            report[kind]["driver_correction"] = p95(True, "correction_ms")
    overhead = (report["initial"]["cache_on"] / report["initial"]["cache_off"] - 1) * 100
    print(json.dumps(dict(host=args.host, stream=args.stream, paired=args.runs, telemetry="local" if args.telemetry_local else "off",
                          p95_ms=report, initial_cache_overhead_pct=round(overhead, 2),
                          tokens=None, model="scripted", gui="unverified", routing="test driver")), flush=True)


if __name__ == "__main__":
    main()

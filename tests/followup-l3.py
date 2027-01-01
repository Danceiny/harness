"""Compare identical project lookups with telemetry off/local. No outside traffic.

HARNESS_BIN=/path/to/harness python3 tests/followup-l3.py
Add --host codex or --host claude on macOS for completed CLI output via a
scripted local model. Each arm uses the same lookup and sends the same prompt.
"""
import argparse
from contextlib import ExitStack
import hashlib
import http.server
import json
import math
import os
from pathlib import Path
import runpy
import subprocess
import tempfile
import threading
import time

LIVE = runpy.run_path(str(Path(__file__).with_name("followup-live.py")))
BINARY = LIVE["BINARY"]
CLOCK = time.monotonic_ns
FACT = dict(id="latency", env="demo", version="v1", evidence="local-test",
            observed=1798400000, detail="P99 420 ms")
QUERY = dict(op="lookup", env="demo", id="latency")


def percentile(rows, metric, p):
    values = sorted(r[metric] for r in rows)
    return round(values[math.ceil(len(values) * p) - 1], 4)


def command(root, env, *args):
    return subprocess.check_output([BINARY, *args], cwd=root, env=env, timeout=60, text=True)


def setup(root, mode, stack):
    (root / ".harness").mkdir(parents=True)
    (root / ".harness/project.toml").write_text('[project]\nid="demo"\nname="demo"\n')
    env = dict(HOME=str(root), PATH=os.defpath, TMPDIR=str(root), HARNESS_NO_UPDATE="1",
               HARNESS_HOME=str(root / "private"), GIT_CONFIG_GLOBAL=os.devnull, GIT_CONFIG_NOSYSTEM="1")
    command(root, env, "telemetry", mode)
    proc = stack.enter_context(subprocess.Popen(
        [BINARY, "followup", "stream"], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
        text=True, cwd=root, env=env))
    stack.callback(proc.terminate)
    assert send(proc, dict(FACT, op="record"))["saved"]
    return proc, env


def send(proc, payload):
    proc.stdin.write(json.dumps(payload) + "\n")
    proc.stdin.flush()
    response = json.loads(proc.stdout.readline())
    assert response["ok"], response
    return response["result"]


def make_host(root, name, stack):
    server = stack.enter_context(http.server.ThreadingHTTPServer(("127.0.0.1", 0), LIVE["Model"]))
    server.sizes = []
    threading.Thread(target=server.serve_forever, daemon=True).start()
    stack.callback(server.shutdown)
    (root / ".codex").mkdir()
    (root / ".claude").mkdir()
    env = dict(HOME=str(root), PATH=os.environ["PATH"], TMPDIR=str(root), LOCAL_ONLY="fake",
               HARNESS_HOME=str(root / "isolated"), CODEX_HOME=str(root / ".codex"),
               CLAUDE_CONFIG_DIR=str(root / ".claude"), CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC="1",
               ANTHROPIC_API_KEY="fake", DISABLE_AUTOUPDATER="1", DISABLE_TELEMETRY="1",
               GIT_CONFIG_GLOBAL=os.devnull, GIT_CONFIG_NOSYSTEM="1", NO_PROXY="127.0.0.1")
    client = LIVE["Client"](name, root, env, server.server_port)
    stack.callback(client.close)
    client.start()
    client.answer("List blockers")
    return client


def benchmark(args):
    with tempfile.TemporaryDirectory(prefix="l3-pairs-") as tmp, ExitStack() as stack:
        root = Path(tmp).resolve()
        modes = ("off", "local")
        streams = {m: setup(root / m, m, stack) for m in modes}
        host = make_host(root, args.host, stack) if args.host else None
        rows = []
        for i in range(-2, args.pairs):
            for mode in modes[::(-1 if i % 2 else 1)]:
                start = CLOCK()
                reply = send(streams[mode][0], QUERY)
                returned = CLOCK()
                assert reply == dict(fact=FACT, historical=True, scope="project"), reply
                row = dict(telemetry=mode, sample=i, lookup_ms=(returned - start) / 1e6)
                if host:
                    prompt = "Why is item two blocked? " + json.dumps(reply, sort_keys=True)
                    submitted = CLOCK()
                    result = host.answer(prompt)
                    done = CLOCK()
                    assert result == "Blocker 2: P99 420 ms, over 300 ms.", result
                    row.update(host_ms=(done - submitted) / 1e6, total_ms=(done - start) / 1e6)
                if i >= 0:
                    rows.append(row)
        for mode, (proc, env) in streams.items():
            proc.stdin.close()
            assert proc.wait(timeout=30) == 0
            preview = json.loads(command(root / mode, env, "telemetry", "preview"))
            assert not preview["sending"] and not preview["pending"]
            counters = preview["local"]
            if mode == "off":
                assert not counters
            else:
                assert counters["followup/l3_hit"] == args.pairs + 2, counters
                assert counters["followup/request_ok"] == args.pairs + 3, counters
                assert not counters.get("quality/queue_drop") and not counters.get("quality/lock_drop")
        return rows


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--host", choices=["claude", "codex"])
    parser.add_argument("--pairs", type=int, default=100)
    args = parser.parse_args()
    if not 20 <= args.pairs <= 200:
        parser.error("use 20..200 pairs per batch (bounded stream queue)")
    rows = benchmark(args)
    result = dict(sha256=hashlib.sha256(BINARY.read_bytes()).hexdigest(), pairs=args.pairs,
                  host=args.host, model="loopback scripted" if args.host else None, gui=False)
    for row in rows:
        print(json.dumps(row))
    for mode in ("off", "local"):
        arm = [r for r in rows if r["telemetry"] == mode]
        metrics = {k: dict(p50=percentile(arm, k, .50), p95=percentile(arm, k, .95))
                   for k in arm[0] if k.endswith("_ms")}
        if args.host:
            metrics["slowest_turn"] = max(arm, key=lambda r: r["total_ms"])
        result[mode] = metrics
    print(json.dumps(result))


if __name__ == "__main__":
    main()

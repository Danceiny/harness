#!/usr/bin/env python3
"""Compare fresh identify processes reading a real Git HEAD through two providers.

All Harness state lives in a temporary home. Each provider call runs git exactly
once. A nonzero --hold-ms holds just the concurrent socket requests open to
exercise overlap. Never use that group to estimate normal latency.
"""
import argparse
import concurrent.futures
import hashlib
import json
import math
import os
from pathlib import Path
import socketserver
import subprocess
import tempfile
import threading
import time


class Server(socketserver.ThreadingUnixStreamServer):
    daemon_threads = True
    request_queue_size = 64


class Provider(socketserver.StreamRequestHandler):
    def handle(self):
        server = self.server
        with server.lock:
            server.connections += 1
        for raw in self.rfile:
            with server.lock:
                server.calls += 1
                server.active += 1
                server.peak = max(server.peak, server.active)
            try:
                request = json.loads(raw)
                if request["op"] != "identify" or request["keys"] != ["code.head"]:
                    raise ValueError("unexpected operation or key")
                if server.hold:
                    time.sleep(server.hold)
                head = server.head()
                result = {"ok": True, "facts": {"code.head": {"value": head, "version": head}}}
                self.wfile.write(json.dumps(result).encode() + b"\n")
            except Exception as error:
                with server.lock:
                    server.errors.append(str(error))
                return
            finally:
                with server.lock:
                    server.active -= 1


def benchmark(args, root):
    home = root / "home"
    home.mkdir(mode=0o700)
    (home / "engineer.toml").write_text('[engineer]\nid="live"\n')
    conf = root / ".harness/providers"
    conf.mkdir(parents=True)
    (conf.parent / "project.toml").write_text('[project]\nname="live"\n')
    (conf / "lane.toml").write_text(
        'name="lane"\ncommand="head.sh"\ndimensions=["code"]\nops=["identify"]\n'
    )
    script = conf / "head.sh"
    script.write_text(r'''#!/bin/sh
set -eu
IFS= read -r request
echo read >> calls
rev=$(git -C "$LIVE_REPO" rev-parse --verify HEAD)
printf '{"ok":true,"facts":{"code.head":{"value":"%s","version":"%s"}}}\n' "$rev" "$rev"
''')
    script.chmod(0o700)
    env = dict(HOME=str(root), HARNESS_HOME=str(home), PATH="/usr/bin:/bin",
               HARNESS_UPDATE="off", LIVE_REPO=str(args.project),
               GIT_CONFIG_NOSYSTEM="1", GIT_OPTIONAL_LOCKS="0", LC_ALL="C")

    def head():
        return subprocess.check_output(["git", "-C", args.project, "rev-parse", "--verify", "HEAD"],
                                       env=env, text=True, timeout=15).strip()

    commit = head()
    cmd = [args.binary, "testbed", "identify", "lane", "--key", "code.head"]
    expected = f"code.head={commit} (version {commit})"
    log = root / "calls"
    log.touch()
    directory = home / "tb-cache"
    directory.mkdir(mode=0o700)
    directory = directory / "providers"
    directory.mkdir(mode=0o700)
    address = directory / "lane.sock"

    def group(mode, workers, server=None):
        child_env = env.copy()
        if server:
            child_env.update(HARNESS_TESTBED_POOL_PROVIDER="lane", HARNESS_TESTBED_SCOPE="live")
        barrier = threading.Barrier(workers) if workers > 1 else None

        def invoke(index):
            if index >= 0 and barrier:
                barrier.wait(timeout=60)
            start = time.perf_counter()
            result = subprocess.run(cmd, cwd=root, env=child_env, text=True,
                                    capture_output=True, timeout=70)
            elapsed = (time.perf_counter() - start) * 1000
            if result.returncode or result.stdout.strip() != expected:
                raise RuntimeError(f"unexpected result: {result.stdout} {result.stderr}")
            return elapsed

        cold = invoke(-1) if workers == 1 else None
        before = len(log.read_text().splitlines())
        if server and cold is not None and server.calls != 1:
            raise RuntimeError("first pooled read did not use the socket provider")
        hold_ms = args.hold_ms if server and workers > 1 else 0
        if server:
            connections, calls = server.connections, server.calls
            server.hold = hold_ms / 1000
            server.peak = 0
        start = time.perf_counter()
        with concurrent.futures.ThreadPoolExecutor(workers) as executor:
            # Submit complete waves so the barrier also works on Python with
            # bounded executor submission and the final wave is never partial.
            samples = []
            for i in range(math.ceil(args.samples / workers)):
                samples.extend(executor.map(invoke, range(i * workers, (i + 1) * workers)))
        seconds = time.perf_counter() - start
        shell = len(log.read_text().splitlines()) - before
        requests = server.calls - calls if server else 0
        if server and server.errors:
            raise RuntimeError(server.errors)
        if server and (shell or not requests):
            raise RuntimeError(f"pooled measurement used {shell} shell and {requests} socket reads")
        if not server and shell != len(samples):
            raise RuntimeError(f"expected one shell call per read, observed {shell}")
        ordered = sorted(samples)
        return dict(mode=mode, workers=workers, hold_ms=hold_ms, first_ms=cold,
                    first_connections=connections if server and cold is not None else None,
                    samples_ms=samples, count=len(samples), calls_per_s=len(samples) / seconds,
                    p50_ms=ordered[math.ceil(.5 * len(samples)) - 1],
                    p95_ms=ordered[math.ceil(.95 * len(samples)) - 1],
                    shell_calls=shell, socket_calls=requests,
                    socket_connections=server.connections - connections if server else 0,
                    peak_socket_requests=server.peak if server else 0,
                    saved_git_calls=len(samples) - shell - requests)

    groups = [group("standalone", n) for n in (1, args.workers)]
    if not args.direct_only:
        with Server(str(address), Provider) as server:
            address.chmod(0o600)
            server.lock = threading.Lock()
            server.calls = server.connections = server.active = server.peak = 0
            server.hold, server.head, server.errors = 0, head, []
            thread = threading.Thread(target=server.serve_forever, args=(.05,), daemon=True)
            thread.start()
            try:
                groups.extend(group("pooled", n, server) for n in (1, args.workers))
            finally:
                server.shutdown()
                thread.join()
    if head() != commit:
        raise RuntimeError("repository changed during measurement")
    return dict(project=args.project.name, head=commit, binary_sha256=hashlib.sha256(
        args.binary.read_bytes()).hexdigest(), groups=groups)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("project", type=Path)
    parser.add_argument("--direct-only", action="store_true")
    parser.add_argument("--samples", type=int, default=16)
    parser.add_argument("--workers", type=int, default=8)
    parser.add_argument("--hold-ms", type=int, default=0)
    args = parser.parse_args()
    if args.samples < 2 or not 2 <= args.workers <= 64 or not 0 <= args.hold_ms <= 5000:
        parser.error("need >=2 samples, 2..64 workers and 0..5000 ms hold")
    args.binary = args.binary.resolve(strict=True)
    args.project = args.project.resolve(strict=True)
    with tempfile.TemporaryDirectory(dir="/tmp", prefix="live-") as td:
        report = benchmark(args, Path(td))
    print(json.dumps(report, indent=2))


if __name__ == "__main__":
    main()

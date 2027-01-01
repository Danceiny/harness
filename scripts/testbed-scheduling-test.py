#!/usr/bin/env python3
"""Exercise broker limits and namespace isolation with independent CLI processes.

Run with the path of the compiled binary. The local socket fixture deliberately
holds replies to create contention. Timings are not a latency benchmark.
"""
import collections
import concurrent.futures
import json
import os
from pathlib import Path
import socketserver
import subprocess
import sys
import tempfile
import threading
import time


class Provider(socketserver.StreamRequestHandler):
    def handle(self):
        s = self.server
        with s.changed:
            s.connections += 1
            connection = s.connections
        for raw in self.rfile:
            req = json.loads(raw)
            key, = req["keys"]
            if not req["actor"] or (req["op"], req["provider"], req["v"]) != ("identify", "lane", 1):
                raise RuntimeError("unexpected provider request")
            project = key.split(".")[1]
            with s.changed:
                s.actors.add(req["actor"])
                s.calls.append(dict(key=key, id=req["id"], connection=connection))
                if project == "shared":
                    # Keep the same semantic request in flight in all four
                    # namespaces. A merged request cannot satisfy this barrier.
                    s.shared += 1
                    s.changed.notify_all()
                    if not s.changed.wait_for(lambda: s.shared == 4, timeout=10):
                        raise RuntimeError("the four isolation reads did not overlap")
                else:
                    s.active[project] += 1
                    s.peaks[project] = max(s.peaks[project], s.active[project])
                    s.peak = max(s.peak, sum(s.active.values()))
                    s.changed.notify_all()
                    s.changed.wait_for(lambda: s.peak >= 8, timeout=10)
            if project != "shared":
                time.sleep(.3)
                with s.changed:
                    s.active[project] -= 1
            fact = dict(value=req["id"], version="1")
            self.wfile.write(json.dumps(dict(ok=True, facts={key: fact})).encode() + b"\n")


class Server(socketserver.ThreadingUnixStreamServer):
    daemon_threads = True
    request_queue_size = 64

    def handle_error(self, request, client_address):
        with self.changed:
            self.errors.append(str(sys.exc_info()[1]))


def check(binary, root, server, env):
    projects = ["a", "b", "c"]
    for project in projects:
        conf = root / project / ".harness/providers"
        conf.mkdir(parents=True)
        (conf.parent / "project.toml").write_text(f'[project]\nname="{project}"\n')
        (conf / "lane.toml").write_text(
            'name="lane"\ncommand="false"\ndimensions=["code"]\nops=["identify"]\ntimeout_s=45\n'
        )

    def identify(project, key, tenant="alpha"):
        result = subprocess.run([binary, "testbed", "identify", "lane", "--key", key],
                                cwd=root / project, env=dict(env, HARNESS_TESTBED_SCOPE=tenant),
                                timeout=60, text=True, capture_output=True)
        if result.returncode:
            raise RuntimeError(f"{project}/{tenant}/{key}: {result.stdout} {result.stderr} {server.errors[:1]}")
        with server.changed:
            for row in server.calls:
                if row["key"] == key and result.stdout.strip() == f"{key}={row['id']} (version 1)":
                    return row["id"]
        raise RuntimeError(f"reply did not match provider: {result.stdout}")

    keys = [f"code.{p}.{i}" for p in projects for i in range(8)]
    scopes = [("a", "alpha"), ("b", "alpha"), ("c", "alpha"), ("a", "beta")]
    with concurrent.futures.ThreadPoolExecutor(24) as pool:
        # Saturate one project's budget, then interleave the two other projects.
        group = [pool.submit(identify, "a", f"code.a.{i}") for i in range(8)]
        with server.changed:
            server.changed.wait_for(lambda: server.peaks["a"] >= 4, timeout=5)
        group.extend(pool.submit(identify, p, f"code.{p}.{i}") for i in range(8) for p in ("b", "c"))
        ids = [job.result() for job in group]
        same = [pool.submit(identify, p, "code.shared", t) for p, t in scopes]
        shared_ids = [job.result() for job in same]

    if len(server.actors) != 1:
        raise RuntimeError("actor differed between reads")
    if server.errors:
        raise RuntimeError(server.errors)
    if sorted(r["key"] for r in server.calls) != sorted(keys + ["code.shared"] * 4):
        raise RuntimeError("missing or duplicated provider calls")
    if len(set(ids + shared_ids)) != 28:
        raise RuntimeError("a result leaked across projects or tenants")
    if server.peak != 8 or server.peaks["a"] != 4 or max(server.peaks.values()) > 4:
        raise RuntimeError(f"limits exceeded or contention insufficient: {server.peak}, {server.peaks}")
    shared_connections = {r["connection"] for r in server.calls if r["key"] == "code.shared"}
    if len(shared_connections) != 4:
        raise RuntimeError("connection shared across namespaces")
    return dict(distinct_requests=len(ids), global_peak=server.peak, project_peaks=server.peaks,
                connections=server.connections, isolation_scopes=scopes, isolation_replies=shared_ids,
                calls=server.calls)


def main(binary, root):
    home = root / "home"
    home.mkdir(mode=0o700)
    (home / "engineer.toml").write_text('[engineer]\nid="test"\n')
    cache = home / "tb-cache"
    cache.mkdir(mode=0o700)
    providers = cache / "providers"
    providers.mkdir(mode=0o700)
    env = dict(PATH="/usr/bin:/bin", HOME=str(root), HARNESS_HOME=str(home),
               HARNESS_UPDATE="off", HARNESS_TESTBED_POOL_PROVIDER="lane")
    with Server(str(providers / "lane.sock"), Provider) as server:
        server.changed = threading.Condition()
        server.calls, server.errors = [], []
        server.actors = set()
        server.peak = server.connections = server.shared = 0
        server.peaks = collections.Counter()
        server.active = collections.Counter()
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            # Own the broker explicitly so no helper outlives this isolated test.
            with subprocess.Popen([binary, "--internal-testbed-cache-v2"], cwd=root, env=env) as helper:
                try:
                    deadline = time.monotonic() + 15
                    while not (cache / "v2.sock").exists():
                        if helper.poll() is not None or time.monotonic() > deadline:
                            raise RuntimeError("broker did not start")
                        time.sleep(.02)
                    report = check(binary, root, server, env)
                    if helper.poll() is not None:
                        raise RuntimeError("broker exited before the last read")
                    print(json.dumps(report, indent=2))
                finally:
                    helper.terminate()
        finally:
            server.shutdown()
            thread.join()


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="tb-fair-", dir="/tmp") as tmp:
        main(Path(sys.argv[1]).resolve(strict=True), Path(tmp))

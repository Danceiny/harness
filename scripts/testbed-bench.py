#!/usr/bin/env python3
"""Measure the real identify CLI and the same local shell provider directly.

Example: python3 scripts/testbed-bench.py target/debug/harness > run.json
Each group uses a fresh project and HOME. Cold means first invocation, not
eviction of OS file caches. RSS is the largest child peak, not total memory.
"""
import argparse
import concurrent.futures
import hashlib
import json
import math
import multiprocessing
import os
from pathlib import Path
import platform
import resource
import subprocess
import tempfile
import time

FACT = '{"ok":true,"facts":{"code.search":{"value":"abc123","version":"v1","at":"2026-12-01T12:00:00Z"}}}'
REQUEST = b'{"v":1,"op":"identify","provider":"lane","instance":"t42","keys":["code.search"],"deadline_s":60}\n'


def measure(binary, mode, workers, samples):
    with tempfile.TemporaryDirectory(prefix="tb-bench-") as temp:
        root = Path(temp)
        project = root / "project"
        providers = project / ".harness" / "providers"
        providers.mkdir(parents=True)
        (project / ".harness/project.toml").write_text('[project]\nname = "bench"\n')
        (providers / "lane.toml").write_text(
            'name = "lane"\ncommand = "read.sh"\ndimensions = ["code"]\nops = ["identify"]\n'
        )
        provider = providers / "read.sh"
        provider.write_text("#!/bin/sh\nIFS= read -r request || exit 1\nprintf '%s\\n' '" + FACT + "'\n")
        provider.chmod(0o700)
        env = dict(HOME=temp, HARNESS_HOME=str(root / "home"),
                   PATH="/usr/bin:/bin", HARNESS_UPDATE="off", LC_ALL="C")
        args = [binary, "testbed", "identify", "lane", "--instance", "t42", "--key", "code.search"]
        expected = "code.search=abc123 (version v1)"
        if mode == "direct":
            args, expected = [str(provider)], FACT

        def invoke(_):
            start = time.perf_counter_ns()
            run = subprocess.run(args, cwd=project, env=env, capture_output=True,
                                 input=REQUEST if mode == "direct" else b"", timeout=15)
            elapsed = (time.perf_counter_ns() - start) / 1e6
            if run.returncode or run.stdout.decode().strip() != expected:
                raise RuntimeError((args, run.returncode, run.stdout, run.stderr))
            return elapsed

        cold = invoke(0)
        with concurrent.futures.ThreadPoolExecutor(workers) as pool:
            before = resource.getrusage(resource.RUSAGE_CHILDREN)
            start = time.perf_counter()
            raw = list(pool.map(invoke, range(samples)))
            wall = time.perf_counter() - start
            after = resource.getrusage(resource.RUSAGE_CHILDREN)
        ordered = sorted(raw)
        return dict(mode=mode, concurrency=workers, samples=samples,
                    first_ms=cold, ms=raw, wall_s=wall, calls_per_s=samples / wall,
                    p50_ms=ordered[math.ceil(samples * .50) - 1],
                    p95_ms=ordered[math.ceil(samples * .95) - 1],
                    cpu_s=after.ru_utime + after.ru_stime - before.ru_utime - before.ru_stime,
                    largest_child_peak_bytes=after.ru_maxrss * (1 if platform.system() == "Darwin" else 1024))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--against", type=Path, help="interleave a second CLI in alternating order")
    parser.add_argument("--samples", type=int, default=64)
    args = parser.parse_args()
    if args.samples < 16:
        parser.error("need at least 16 samples")
    binary = args.binary.resolve(strict=True)
    if args.against:
        other = args.against.resolve(strict=True)
        pairs = []
        for i in range(args.samples):
            order = [binary, other] if i % 2 == 0 else [other, binary]
            # Each side has one first call and one repeat in a new fixture.
            pairs.append({str(path): measure(str(path), "cli", 1, 1) for path in order})
        print(json.dumps(dict(pairs=pairs), indent=2))
        return
    # One fresh process per group isolates child resource counters.
    with multiprocessing.get_context("spawn").Pool(1, maxtasksperchild=1) as pool:
        groups = [pool.apply(measure, (str(binary), mode, workers, args.samples))
                  for workers in (1, 4, 16) for mode in ("direct", "cli")]
    print(json.dumps(dict(platform=platform.platform(), binary=str(binary),
                          sha256=hashlib.sha256(binary.read_bytes()).hexdigest(),
                          groups=groups), indent=2))


if __name__ == "__main__":
    main()

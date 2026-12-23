#!/usr/bin/env python3
"""HOST-104 (#104) measurements: warm vs cold build time and idle process counts.

Two kinds of number, labelled apart:

* **measured** — actually run on this machine against the local fixtures: the compiler
  stand-in (`fixtures/compiler.py`), the real `harness` binary in a scratch home, and
  local 127.0.0.1 listeners/processes. Wall times and process counts.
* **simulated** — a deterministic model of a real Vite/Next/pnpm project, computed from
  the measured per-file cost (no real toolchain runs): for example what a 400-file build
  would cost if each file cost what one measured fixture file costs, or how many idle
  processes a pnpm monorepo of N packages would leave under the same rules.
* **unknown** — what this offline experiment cannot measure at all: real Vite/Next
  optimizer times, real Chromium memory, real network-bound dev server startup, and
  the host-wide process count. Reported as `null` with a reason, never as 0.

Run: python3 experiments/host-104/bench.py [--json] [--out FILE]
Prints a human table (or JSON with --json); no network; never the real home.
"""

from __future__ import annotations

import argparse
import json
import os
import platform
import statistics
import sys
import tempfile
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO = HERE.parent.parent
sys.path.insert(0, str(HERE))

import cache  # noqa: E402
import services  # noqa: E402

BINARY = os.environ.get("HARNESS_BIN") or str(REPO / "target" / "debug" / "harness")
WORK = 100000


def build_fixture(root: Path, files: int) -> Path:
    source = root / "src"
    source.mkdir(parents=True, exist_ok=True)
    for index in range(files):
        (source / ("file%d.js" % index)).write_text(
            "export const item%d = %d;\n" % (index, index * 7919) * 60, encoding="utf-8"
        )
    (source / "main.js").write_text("import './file0.js';\n", encoding="utf-8")
    return source


def measure_builds(rounds: int = 3, files: int = 8) -> dict:
    """Cold vs warm build wall time, measured on the local compiler stand-in."""
    root = Path(tempfile.mkdtemp(prefix="host104-bench-build-"))
    try:
        cold, warm, hits, misses = [], [], 0, 0
        for round_index in range(rounds):
            source = build_fixture(root / ("r%d" % round_index), files)
            shared = cache.BuildCache(root / ("cache-%d" % round_index))
            started = time.perf_counter()
            first = shared.build(source, root / ("out-cold-%d" % round_index), work=WORK)
            cold.append(time.perf_counter() - started)
            if first.status == "miss" and first.compiled:
                misses += 1
            # Warm: same inputs, a second checkout.
            other = root / ("other-%d" % round_index)
            other.mkdir()
            source_copy = other / "src"
            import shutil

            shutil.copytree(source, source_copy)
            started = time.perf_counter()
            second = shared.build(source_copy, other / "dist", work=WORK)
            warm.append(time.perf_counter() - started)
            if second.status == "hit" and not second.compiled:
                hits += 1
            if first.outputs != second.outputs:
                raise AssertionError("warm build produced different output")
        return {
            "kind": "measured",
            "what": "compiler stand-in (%d files, work=%d), same inputs, cold vs warm from an empty cache"
            % (files, WORK),
            "files": files,
            "rounds": rounds,
            "cold_seconds": [round(value, 4) for value in cold],
            "warm_seconds": [round(value, 4) for value in warm],
            "cold_median_seconds": round(statistics.median(cold), 4),
            "warm_median_seconds": round(statistics.median(warm), 4),
            "speedup_median": round(statistics.median(cold) / statistics.median(warm), 2),
            "misses": misses,
            "hits": hits,
            "per_file_cold_seconds": round(statistics.median(cold) / files, 4),
            "per_file_warm_seconds": round(statistics.median(warm) / files, 4),
        }
    finally:
        cache.remove_tree(root)


def measure_idle_processes() -> dict:
    """Idle registered processes before and after reclaim, measured with the real binary."""
    if not os.path.exists(BINARY):
        return {
            "kind": "unknown",
            "what": "idle process counts",
            "value": None,
            "why": "harness binary not built (set HARNESS_BIN or build target/debug/harness)",
        }
    root = Path(tempfile.mkdtemp(prefix="host104-bench-proc-"))
    sandbox = services.Sandbox(BINARY, root)
    try:
        svc = services.Services(sandbox)
        tasks = []
        for index in range(3):
            task = sandbox.task("Bench task %d" % index)
            tasks.append(task)
            svc.start_dev_server(task=task, checkout="checkout-a", env="dev")
            svc.start_watcher(task=task, checkout="checkout-a", env="dev")
            svc.start_browser(task=task, checkout="checkout-a", env="dev")
        before = svc.idle_processes(checkout="checkout-a")
        leases_before = len(sandbox.leases(checkout="checkout-a"))
        # Close every task: their leases become due, and gc reclaims the services.
        for task in tasks:
            sandbox.cancel_task(task)
        sandbox.gc(checkout="checkout-a")
        services.wait_until(
            lambda: not svc.idle_processes(checkout="checkout-a"), timeout=15, what="idle processes to stop"
        )
        after = svc.idle_processes(checkout="checkout-a")
        leases_after = len(sandbox.leases(checkout="checkout-a"))
        return {
            "kind": "measured",
            "what": "registered processes (dev servers, watchers, browsers) for 3 tasks before and after reclaim",
            "tasks": 3,
            "processes_before": len(before),
            "processes_after": len(after),
            "leases_before": leases_before,
            "leases_after": leases_after,
            "reclaimed": len(before) - len(after),
        }
    finally:
        sandbox.close()


def measure_crashed_reclaim() -> dict:
    """A crashed owner's listener count before and after reclaim, measured."""
    if not os.path.exists(BINARY):
        return {
            "kind": "unknown",
            "what": "crashed-owner listener reclaim",
            "value": None,
            "why": "harness binary not built",
        }
    import signal

    root = Path(tempfile.mkdtemp(prefix="host104-bench-crash-"))
    sandbox = services.Sandbox(BINARY, root)
    try:
        svc = services.Services(sandbox)
        task = sandbox.task("Crashed bench")
        server = svc.start_dev_server(task=task, checkout="checkout-a", env="dev")
        port = server.extra["port"]
        before = 1 if services.listening(port) else 0
        os.kill(server.pid, signal.SIGKILL)
        services.wait_until(lambda: not services.alive(server.pid), timeout=5, what="owner death")
        orphaned = 1 if services.listening(port) else 0
        sandbox.gc(checkout="checkout-a")
        services.wait_until(lambda: not services.listening(port), timeout=5, what="listener release")
        after = 1 if services.listening(port) else 0
        return {
            "kind": "measured",
            "what": "listeners of one crashed dev server before crash, after crash, after gc",
            "listening_before_crash": before,
            "listening_after_crash": orphaned,
            "listening_after_gc": after,
            "unclaimed_listeners": after,
        }
    finally:
        sandbox.close()


def simulated_project(measured_build: dict, files: int = 400) -> dict:
    """A model, not a measurement: scale the measured per-file cold cost to a real project.

    No real Vite/Next/pnpm run happens here; the numbers are arithmetic on the measured
    fixture cost and are labelled `simulated`.
    """
    per_file = measured_build.get("per_file_cold_seconds")
    if not per_file:
        return {
            "kind": "simulated",
            "what": "400-file project build",
            "value": None,
            "why": "no measured per-file cost to scale",
        }
    per_file_warm = measured_build.get("per_file_warm_seconds") or 0.0
    cold = per_file * files
    warm = per_file_warm * files
    if warm <= 0:
        return {
            "kind": "simulated",
            "what": "400-file project build",
            "value": None,
            "why": "no measured warm per-file cost to scale",
        }
    return {
        "kind": "simulated",
        "what": "400-file project build (per-file cost scaled from the fixture; NOT a real Vite/Next run)",
        "files": files,
        "cold_seconds": round(cold, 2),
        "warm_seconds": round(warm, 2),
        "speedup": round(cold / warm, 1),
        "basis": "measured fixture: %.4f s/file cold, %.4f s/file warm (hash + copy)"
        % (per_file, per_file_warm),
    }


def unknown_items() -> list[dict]:
    return [
        {
            "kind": "unknown",
            "what": "real Vite optimizer / Next build output warm vs cold time",
            "value": None,
            "why": "no real pnpm/Vite/Next toolchain or node_modules here; the compiler is a stand-in",
        },
        {
            "kind": "unknown",
            "what": "real browser (Chromium) memory and profile size",
            "value": None,
            "why": "the browser is a stand-in that holds a profile directory and a cookie jar only",
        },
        {
            "kind": "unknown",
            "what": "host-wide idle process count",
            "value": None,
            "why": "counts are limited to processes this engineer registered as leases; a host scan is not performed",
        },
        {
            "kind": "unknown",
            "what": "real network-bound dev server startup latency",
            "value": None,
            "why": "only a local 127.0.0.1 http.server listener is measured",
        },
    ]


def collect(rounds: int = 3) -> dict:
    measured_build = measure_builds(rounds=rounds)
    return {
        "schema": "harness.host104.bench/v1",
        "machine": {
            "system": platform.system(),
            "release": platform.release(),
            "machine": platform.machine(),
            "python": platform.python_version(),
            "cpus": os.cpu_count(),
        },
        "measured": {
            "build": measured_build,
            "idle_processes": measure_idle_processes(),
            "crashed_reclaim": measure_crashed_reclaim(),
        },
        "simulated": [simulated_project(measured_build)],
        "unknown": unknown_items(),
    }


def table(report: dict) -> str:
    lines = []
    build = report["measured"]["build"]
    lines.append(
        "measured  build (compiler stand-in, %d files): cold median %.3f s, warm median %.3f s, speedup %.2fx (%d misses, %d hits)"
        % (
            build["files"],
            build["cold_median_seconds"],
            build["warm_median_seconds"],
            build["speedup_median"],
            build["misses"],
            build["hits"],
        )
    )
    idle = report["measured"]["idle_processes"]
    if idle.get("kind") == "measured":
        lines.append(
            "measured  idle processes (registered, 3 tasks): %d before reclaim -> %d after (%d leases -> %d)"
            % (
                idle["processes_before"],
                idle["processes_after"],
                idle["leases_before"],
                idle["leases_after"],
            )
        )
    else:
        lines.append("unknown   idle processes: %s" % idle.get("why", "not measured"))
    crash = report["measured"]["crashed_reclaim"]
    if crash.get("kind") == "measured":
        lines.append(
            "measured  crashed owner: %d listener before -> %d after crash -> %d after gc (unclaimed %d)"
            % (
                crash["listening_before_crash"],
                crash["listening_after_crash"],
                crash["listening_after_gc"],
                crash["unclaimed_listeners"],
            )
        )
    else:
        lines.append("unknown   crashed owner: %s" % crash.get("why", "not measured"))
    for row in report["simulated"]:
        if row.get("value", 1) is None:
            lines.append("simulated %s: unknown (%s)" % (row["what"], row.get("why", "")))
        else:
            lines.append(
                "simulated %s: cold %.2f s, warm %.2f s, speedup %.1fx (%s)"
                % (row["what"], row["cold_seconds"], row["warm_seconds"], row["speedup"], row["basis"])
            )
    for row in report["unknown"]:
        lines.append("unknown   %s: %s" % (row["what"], row["why"]))
    return "\n".join(lines)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--json", action="store_true")
    parser.add_argument("--out", default="")
    parser.add_argument("--rounds", type=int, default=3)
    args = parser.parse_args()
    report = collect(rounds=args.rounds)
    text = json.dumps(report, indent=2, sort_keys=True) if args.json else table(report)
    if args.out:
        Path(args.out).write_text(
            json.dumps(report, indent=2, sort_keys=True) + "\n", encoding="utf-8"
        )
    print(text)
    return 0


if __name__ == "__main__":
    sys.exit(main())

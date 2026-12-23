#!/usr/bin/env python3
"""Measure cold/warm bootstrap elapsed time and unique disk use for P1-1 (#102).

  python3 experiments/host-102/bench.py --pnpm fake --json
  python3 experiments/host-102/bench.py --pnpm real --json   # requires pnpm 10.15.1 on PATH
  python3 experiments/host-102/bench.py --pnpm real --payload-bytes 4000000 --json

Two arms are measured on the same fixture:
  shared plan   bootstrap.py install: select + key + cache lookup + frozen offline install +
                atomic publish + checkout-local materialization
  baseline      select + direct pinned frozen offline install (`pnpm install --frozen-lockfile
                --offline` against the same shared store), no reuse cache: what two checkouts do
                today

The `fake` arm uses the deterministic stand-in (fake_pnpm.py) so the run works offline everywhere;
its label is "simulated". The `real` arm runs the actual pinned pnpm offline; its label is
"measured". Unknown values are null, never 0.

Disk accounting: every regular file under the measured paths is identified by (device, inode).
`logical_bytes` sums file sizes per path (what `du`-style per-tree totals show, inflated by hard
links); `unique_bytes` sums each inode once across all measured paths. Copy-on-write clones
(APFS) have distinct inodes and are NOT deduplicated here, so a clone-import method would
overcount unique bytes; this experiment imports by hardlink on a shared volume.
"""

from __future__ import annotations

import argparse
import json
import os
import platform
import shutil
import stat
import subprocess
import sys
import tempfile
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))

import fixture  # noqa: E402

BOOT = HERE / "bootstrap.py"
FAKE = HERE / "fake_pnpm.sh"


def measure_disk(paths):
    """Returns logical/unique/shared bytes per path and overall, deduplicated by (dev, ino)."""
    inode_sizes = {}
    inode_paths = {}
    logical = {}
    for name, path in paths.items():
        path = Path(path)
        total = 0
        if path.exists():
            for dirpath, dirnames, filenames in os.walk(path, followlinks=False):
                for filename in filenames:
                    full = os.path.join(dirpath, filename)
                    st = os.lstat(full)
                    if not stat.S_ISREG(st.st_mode):
                        continue
                    total += st.st_size
                    key = (st.st_dev, st.st_ino)
                    inode_sizes[key] = st.st_size
                    inode_paths.setdefault(key, set()).add(name)
        logical[name] = total
    unique = sum(inode_sizes.values())
    per_path = {}
    for name in paths:
        mine = [key for key, holders in inode_paths.items() if name in holders]
        only = [key for key in mine if len(inode_paths[key]) == 1]
        per_path[name] = {
            "logical_bytes": logical[name],
            "unique_only_bytes": sum(inode_sizes[key] for key in only),
            "shared_bytes": sum(inode_sizes[key] for key in mine if len(inode_paths[key]) > 1),
        }
    return {"unique_bytes": unique, "per_path": per_path}


def detect_node_abi():
    """(abi, source): the running Node's ABI, or a fixed simulated one when Node is absent."""
    try:
        proc = subprocess.run(["node", "-p", "process.versions.modules"],
                              capture_output=True, text=True)
        if proc.returncode == 0 and proc.stdout.strip():
            return proc.stdout.strip(), "node"
    except OSError:
        pass
    return "147", "simulated"


def bench_env(native_build_ms, node_abi):
    env = dict(os.environ)
    env["HOST102_SIMULATED_ABI"] = node_abi
    if native_build_ms is not None:
        env["HOST102_NATIVE_BUILD_MS"] = str(native_build_ms)
    return env


def run_bootstrap(repo, path, store, cache, pnpm, extra_env=None, node_abi=None):
    command = [
        sys.executable, str(BOOT), "install", "--repo", str(repo), "--path", path,
        "--store", str(store), "--cache", str(cache), "--pnpm", str(pnpm), "--json",
    ]
    if node_abi is not None:
        command += ["--node-abi", node_abi]
    env = dict(os.environ)
    if extra_env:
        env.update(extra_env)
    started = time.monotonic()
    proc = subprocess.run(command, capture_output=True, text=True, env=env)
    elapsed_ms = (time.monotonic() - started) * 1000.0
    payload = None
    if proc.stdout.strip().startswith("{"):
        try:
            payload = json.loads(proc.stdout)
        except ValueError:
            payload = None
    return {
        "exit_code": proc.returncode,
        "elapsed_ms": round(elapsed_ms, 1),
        "payload": payload,
        "stderr": proc.stderr.strip()[-500:],
    }


def run_baseline(repo, path, store, pnpm, extra_env=None):
    """Select the submodule, then a direct pinned frozen offline install with no reuse cache."""
    select = subprocess.run(
        [sys.executable, str(BOOT), "select", "--repo", str(repo), "--path", path, "--json"],
        capture_output=True, text=True, env=extra_env or None)
    if select.returncode != 0:
        return {"exit_code": select.returncode, "elapsed_ms": None, "stderr": select.stderr[-300:]}
    command = [str(pnpm), "install", "--frozen-lockfile", "--offline", "--store-dir", str(store),
               "--package-import-method", "hardlink", "--config.side-effects-cache=false"]
    env = dict(extra_env or os.environ)
    env["CI"] = "1"
    env["NO_COLOR"] = "1"
    started = time.monotonic()
    proc = subprocess.run(command, cwd=str(Path(repo) / path), env=env,
                          capture_output=True, text=True)
    elapsed_ms = (time.monotonic() - started) * 1000.0
    return {"exit_code": proc.returncode, "elapsed_ms": round(elapsed_ms, 1),
            "stderr": (proc.stderr or proc.stdout).strip()[-300:]}


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--pnpm", choices=["fake", "real"], default="fake")
    parser.add_argument("--payload-bytes", type=int, default=None,
                        help="size of the shared-lib file (default: fixture's 3840 bytes)")
    parser.add_argument("--native-build-ms", type=int, default=None,
                        help="sleep in the fixture's postinstall to simulate a native build")
    parser.add_argument("--json", action="store_true")
    parser.add_argument("--keep", action="store_true", help="keep the temporary fixture for inspection")
    args = parser.parse_args(argv)

    pnpm = str(FAKE) if args.pnpm == "fake" else "pnpm"
    pnpm_version = None
    if args.pnpm == "real":
        try:
            proc = subprocess.run([pnpm, "--version"], capture_output=True, text=True)
            if proc.returncode == 0:
                pnpm_version = proc.stdout.strip()
        except OSError:
            pnpm_version = None
        if pnpm_version != "10.15.1":
            sys.stderr.write(
                "bench: real pnpm 10.15.1 is required for the measured arm; found %r\n"
                % (pnpm_version,))
            return 2
    else:
        pnpm_version = "10.15.1 (fake-pnpm stand-in)"

    root = Path(tempfile.mkdtemp(prefix="host102-bench-"))
    try:
        build_kwargs = {}
        if args.payload_bytes is not None:
            build_kwargs["shared_payload_bytes"] = args.payload_bytes
        desc = fixture.build(root / "fx", **build_kwargs)
        co1 = fixture.checkout(desc, root / "co1", "a")
        co2 = fixture.checkout(desc, root / "co2", "a")
        store = root / "store"
        cache = root / "cache"

        abi, abi_source = detect_node_abi()
        extra_env = bench_env(args.native_build_ms, abi)
        cold = run_bootstrap(co1, "frontend/web", store, cache, pnpm, extra_env=extra_env, node_abi=abi)
        warm_new_checkout = run_bootstrap(co2, "frontend/web", store, cache, pnpm, extra_env=extra_env, node_abi=abi)
        warm_same_checkout = run_bootstrap(co1, "frontend/web", store, cache, pnpm, extra_env=extra_env, node_abi=abi)
        disk = measure_disk({
            "store": store,
            "cache": cache,
            "checkout_1_node_modules": co1 / "frontend" / "web" / "node_modules",
            "checkout_2_node_modules": co2 / "frontend" / "web" / "node_modules",
        })

        # Baseline: the same two checkouts, same shared store, no reuse cache, direct pnpm.
        base_co1 = fixture.checkout(desc, root / "base1", "a")
        base_co2 = fixture.checkout(desc, root / "base2", "a")
        base_store = root / "base-store"
        base_first = run_baseline(base_co1, "frontend/web", base_store, pnpm, extra_env=extra_env)
        base_second = run_baseline(base_co2, "frontend/web", base_store, pnpm, extra_env=extra_env)
        base_disk = measure_disk({
            "store": base_store,
            "checkout_1_node_modules": base_co1 / "frontend" / "web" / "node_modules",
            "checkout_2_node_modules": base_co2 / "frontend" / "web" / "node_modules",
        })
        baseline = {
            "first_checkout": base_first,
            "second_checkout": base_second,
            "two_checkouts_elapsed_ms": (
                round((base_first["elapsed_ms"] or 0) + (base_second["elapsed_ms"] or 0), 1)
                if base_first["elapsed_ms"] is not None and base_second["elapsed_ms"] is not None
                else None),
            "disk": base_disk,
        }
        node = None
        try:
            node = subprocess.run(["node", "--version"], capture_output=True, text=True).stdout.strip()
        except OSError:
            node = None
        report = {
            "evidence": "simulated" if args.pnpm == "fake" else "measured",
            "label": ("simulated: deterministic fake-pnpm stand-in (wall clock is real)"
                      if args.pnpm == "fake" else "measured: real pnpm %s offline" % pnpm_version),
            "pnpm": {"kind": args.pnpm, "version": pnpm_version},
            "node": node,
            "node_abi": {"value": abi, "source": abi_source},
            "platform": {"os": platform.system().lower(), "arch": platform.machine().lower()},
            "payload_bytes": args.payload_bytes,
            "native_build_ms": args.native_build_ms,
            "cold": cold,
            "warm_new_checkout": warm_new_checkout,
            "warm_same_checkout": warm_same_checkout,
            "disk": disk,
            "baseline": baseline,
            "delta": {
                "unique_bytes_shared_plan_minus_baseline":
                    disk["unique_bytes"] - base_disk["unique_bytes"],
            },
            "unknowns": {
                "cow_clone_duplication": None,
                "network_time": None,
                "real_registry_download": None,
                "baseline_registry_cache": None,
            },
        }
        if args.json:
            sys.stdout.write(json.dumps(report, sort_keys=True) + "\n")
        else:
            sys.stdout.write("evidence: %s\n" % report["label"])
            sys.stdout.write("shared plan: cold=%sms warm_new=%sms warm_same=%sms unique_bytes=%s\n" % (
                cold["elapsed_ms"], warm_new_checkout["elapsed_ms"],
                warm_same_checkout["elapsed_ms"], disk["unique_bytes"]))
            for name, row in disk["per_path"].items():
                sys.stdout.write("  %s: logical=%s unique_only=%s shared=%s\n" % (
                    name, row["logical_bytes"], row["unique_only_bytes"], row["shared_bytes"]))
            sys.stdout.write("baseline: first=%sms second=%sms two_checkouts=%sms unique_bytes=%s\n" % (
                base_first["elapsed_ms"], base_second["elapsed_ms"],
                baseline["two_checkouts_elapsed_ms"], base_disk["unique_bytes"]))
        ok = all(x["exit_code"] == 0 for x in (cold, warm_new_checkout, warm_same_checkout))
        ok = ok and base_first["exit_code"] == 0 and base_second["exit_code"] == 0
        return 0 if ok else 1
    finally:
        if args.keep:
            sys.stderr.write("bench: kept %s\n" % root)
        else:
            shutil.rmtree(root, ignore_errors=True)


if __name__ == "__main__":
    sys.exit(main())

"""Run seeded, interleaved, paired benchmark rounds of bench.py arms.

Each scheduled arm run gets a fresh scratch root and its own bench.py subprocess,
sampled for host pressure, process-tree RSS, background load and disk deltas.
Raw rows (which contain private scratch paths) are written only to the private
scratch root.  Run paired_report.py on that file to emit the sanitized report.

    python3 paired.py SOURCE ROOT --pairs git:layer,git:source --rounds 3 --seed 42
"""

import argparse
import datetime
import json
import os
from pathlib import Path
import platform
import shutil
import signal
import subprocess
import sys
import time

from failure import FAILURE_CATEGORIES, OK, judge_result, summarize_failures
from interleave import DEFAULT_PAIRS, parse_pairs, schedule, validate_schedule
from measure import RoundSampler, disk_delta, disk_snapshot

HERE = Path(__file__).resolve().parent


def utc_now():
    return datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def parse_ps_tree_rows():
    from measure import parse_ps, _run

    return parse_ps(_run(["ps", "-Ao", "pid=,ppid=,pcpu=,rss=,args="]))


def cleanup_arm(root: Path, arm_root: Path, workers: int, daemon_marker: str):
    """Best-effort teardown of a timed-out or crashed arm: unmount, stop its daemon."""
    notes = []
    env = dict(os.environ)
    env.update(
        LAYERFS_ROOT=str(arm_root / "lr"),
        LAYERFS_CALLER="demo",
        HARNESS_HOME=str(arm_root / "har"),
    )
    if arm_root.exists() and (arm_root / "lr").exists():
        for i in range(workers):
            try:
                subprocess.run(
                    ["layerfs", "workspace", "unmount", f"host:f{i}", "--discard", "--force"],
                    env=env,
                    capture_output=True,
                    timeout=20,
                )
            except Exception:
                notes.append("unmount-command-failed")
    # Detached daemon: its config path carries this arm's scratch root.
    try:
        for row in parse_ps_tree_rows():
            if daemon_marker in row["command"] and "layerfs-daemon" in row["command"]:
                try:
                    os.kill(row["pid"], signal.SIGTERM)
                    notes.append("daemon-terminated")
                except OSError:
                    pass
    except Exception:
        notes.append("daemon-scan-failed")
    try:
        mounts = subprocess.check_output(["mount"], text=True, timeout=10)
        if str(arm_root) in mounts:
            points = [
                line.split(" on ")[1].split(" type ")[0]
                for line in mounts.splitlines()
                if str(arm_root) in line and " on " in line
            ]
            for point in points:
                if platform.system() == "Darwin":
                    subprocess.run(["umount", "-f", point], capture_output=True, timeout=20)
                else:
                    subprocess.run(["fusermount3", "-uz", point], capture_output=True, timeout=20)
                notes.append("forced-unmount")
    except Exception:
        notes.append("mount-check-failed")
    return notes


def run_arm(root, source, arm, arm_root, workers, timeout, memory_period, tree_period, keep=False, npm_cache=None):
    if arm_root.exists():
        raise RuntimeError("arm root must be new")
    # bench.py creates the arm root itself and requires it to be new.
    env = dict(os.environ)
    env.update(
        HOME=str(root / "home"),
        LAYERFS_CALLER="demo",
        GIT_CONFIG_GLOBAL="/dev/null",
        GIT_CONFIG_SYSTEM="/dev/null",
    )
    if npm_cache:
        env["npm_config_cache"] = str(npm_cache)
    started_utc = utc_now()
    started = time.monotonic()
    load_start = list(os.getloadavg())
    # For LayerFS arms the store under <arm_root>/lr is a real artifact: measure it as its
    # own tree and keep it out of the arm's directory walk, since the mounts are skipped
    # there and the store is where the shared layers live.
    disk_trees = {"arm": arm_root}
    disk_exclude = ()
    if arm != "git":
        disk_trees["store"] = arm_root / "lr" / "home"
        disk_exclude = (arm_root / "lr",)
    disk_before = disk_snapshot(disk_trees, str(root), exclude=disk_exclude)
    child = None
    sampler = RoundSampler(
        lambda: [child.pid] if child is not None else [],
        markers_provider=lambda: (str(arm_root),),
        memory_period=memory_period,
        tree_period=tree_period,
    )
    sampler.start()
    command = [
        sys.executable,
        "-B",
        str(HERE / "bench.py"),
        str(source),
        str(arm_root),
        "--workers",
        str(workers),
        "--backend",
        arm,
    ]
    timed_out = False
    stdout = ""
    stderr = ""
    exit_code = None
    try:
        child = subprocess.Popen(
            command,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            env=env,
            start_new_session=True,
        )
        # Baseline for the tree increment: right after spawn, before the arm does any work.
        sampler.baseline()
        try:
            stdout, stderr = child.communicate(timeout=timeout)
            exit_code = child.returncode
        except subprocess.TimeoutExpired:
            timed_out = True
            try:
                os.killpg(child.pid, signal.SIGKILL)
            except OSError:
                pass
            stdout, stderr = child.communicate(timeout=30)
            exit_code = child.returncode
    finally:
        sampler.stop()
    ended = time.monotonic()
    ended_utc = utc_now()
    load_end = list(os.getloadavg())
    cleanup_notes = cleanup_arm(root, arm_root, workers, str(arm_root))
    # Keep the completed arm tree for measuring, then clean it.  A failed or timed-out
    # round is left in place for inspection (cleanup_arm already unmounted its mounts).
    partial = timed_out or exit_code != 0
    disk_after = disk_snapshot(disk_trees, str(root), exclude=disk_exclude)
    result_path = arm_root / (arm + ".json")
    result = None
    try:
        if result_path.is_file():
            result = json.loads(result_path.read_text())
    except Exception:
        result = None
    verdict = judge_result(exit_code, timed_out, stderr, result)
    if not keep and not partial and arm_root.exists() and not cleanup_notes:
        if str(arm_root) not in subprocess.run(["mount"], capture_output=True, text=True).stdout:
            try:
                shutil.rmtree(arm_root)
                cleanup_notes = ["root-removed"]
            except OSError:
                cleanup_notes = ["root-remove-failed"]
    total_s = None
    prep_s = build_s = None
    if isinstance(result, dict):
        prep_s = result.get("prep_s")
        build_s = result.get("build_s")
        if isinstance(prep_s, (int, float)) and isinstance(build_s, (int, float)):
            total_s = prep_s + build_s
    if timed_out and exit_code is None:
        exit_code = -9
    row = {
        "pair": None,
        "round": None,
        "arm": arm,
        "root_rel": arm_root.name,
        "started_utc": started_utc,
        "ended_utc": ended_utc,
        "duration_s": ended - started,
        "exit_code": exit_code,
        "timed_out": timed_out,
        "category": verdict["category"],
        "stage": verdict["stage"],
        "prep_s": prep_s,
        "build_s": build_s,
        "total_s": total_s,
        "worker_s": result.get("worker_s") if isinstance(result, dict) else None,
        "child_cpu_s": result.get("child_cpu_s") if isinstance(result, dict) else None,
        "builds_min": result.get("builds_min") if isinstance(result, dict) else None,
        "equivalent": result.get("equivalent") if isinstance(result, dict) else None,
        "recovery": result.get("recovery") if isinstance(result, dict) else None,
        "sampling": sampler.summary(load_start, load_end),
        "disk": disk_delta(disk_before, disk_after),
        "cleanup_notes": cleanup_notes,
        "stderr_tail": stderr[-2000:],
    }
    return row


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("source", type=Path, help="reference source with dist/ built")
    parser.add_argument("root", type=Path, help="new private scratch root")
    parser.add_argument("--pairs", default=",".join(f"{a}:{b}" for a, b in DEFAULT_PAIRS))
    parser.add_argument("--rounds", type=int, default=3)
    parser.add_argument("--seed", type=int, default=0)
    parser.add_argument("--alternate", action="store_true", default=True)
    parser.add_argument("--no-alternate", dest="alternate", action="store_false")
    parser.add_argument("--workers", type=int, default=2)
    parser.add_argument("--timeout", type=int, default=900, help="seconds per arm run")
    parser.add_argument("--memory-period", type=float, default=0.5)
    parser.add_argument("--tree-period", type=float, default=1.0)
    parser.add_argument("--co-tenant-note", default="", help="observed other work on this host")
    parser.add_argument("--npm-cache", type=Path, default=None,
                        help="private npm cache directory (warmed beforehand by an offline install)")
    parser.add_argument("--keep-roots", action="store_true", help="leave per-arm scratch roots")
    parser.add_argument("--report-only-plan", action="store_true", help="write schedule and exit")
    args = parser.parse_args()

    root = args.root.resolve()
    if root.exists():
        parser.error(f"root must be new: {root}")
    root.mkdir(mode=0o700)
    (root / "home").mkdir(mode=0o700)
    pairs = parse_pairs(args.pairs)
    rows_plan = schedule(pairs, args.rounds, args.seed, args.alternate)
    validate_schedule(rows_plan)
    tools = {
        "platform": platform.system(),
        "machine": platform.machine(),
        "cpus": os.cpu_count(),
        "node": subprocess.run(["node", "-v"], capture_output=True, text=True).stdout.strip(),
        "npm": subprocess.run(["npm", "-v"], capture_output=True, text=True).stdout.strip(),
        "layerfs": subprocess.run(["layerfs", "--version"], capture_output=True, text=True).stdout.strip(),
    }
    raw = {
        "meta": {
            "created_utc": utc_now(),
            "seed": args.seed,
            "rounds": args.rounds,
            "alternate": args.alternate,
            "pairs": [list(p) for p in pairs],
            "workers": args.workers,
            "timeout_s": args.timeout,
            "co_tenant_note": args.co_tenant_note,
            "tools": tools,
        },
        "schedule": rows_plan,
        "rows": [],
    }
    raw_path = root / "paired.json"
    if args.report_only_plan:
        raw_path.write_text(json.dumps(raw, indent=2))
        print(json.dumps(rows_plan, indent=2))
        return

    run_index = 0
    for plan in rows_plan:
        for position, arm in enumerate(plan["order"]):
            arm_root = root / f"r{plan['round']}-{plan['pair']}-{arm}"
            print(f"[{utc_now()}] round {plan['round']} pair {plan['pair']} arm {arm} "
                  f"({position + 1}/2) -> {arm_root.name}", flush=True)
            row = run_arm(
                root,
                args.source.resolve(),
                arm,
                arm_root,
                args.workers,
                args.timeout,
                args.memory_period,
                args.tree_period,
                keep=args.keep_roots,
                npm_cache=args.npm_cache,
            )
            row.update({"pair": plan["pair"], "round": plan["round"], "position": position})
            raw["rows"].append(row)
            print(json.dumps({k: row[k] for k in (
                "pair", "round", "arm", "category", "exit_code", "duration_s",
                "prep_s", "build_s", "total_s")}), flush=True)
            raw_path.write_text(json.dumps(raw, indent=2))
            run_index += 1

    raw["failures"] = summarize_failures(raw["rows"])
    raw_path.write_text(json.dumps(raw, indent=2))
    print(f"wrote {raw_path}", flush=True)


if __name__ == "__main__":
    main()

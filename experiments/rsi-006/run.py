#!/usr/bin/env python3
"""RSI-006 (issue #18): reproduce the parallel-verify stall and prove the seat isolation.

Standard library only. Every experiment runs in scratch clones under --base (default
/tmp/rsi-006); the real ~/.harness is never touched (HARNESS_HOME is a scratch directory).

Modes:
  old-concurrent   two clones at --old-rev run the golden corpus at once (shared /tmp/harness-golden)
  new-concurrent   two clones at --new-rev (one of them with a deliberately failing test, commit
                   made in the clone) run `harness prove -- cargo test --test golden` at once
  serial-control   the same golden run alone, in one clone at --new-rev
  interrupt        start two runs, SIGKILL one, let the other finish, then show the stale seat
                   root is reclaimed by the next replay
  evidence         two concurrent `harness prove` commands with different exit codes in one
                   scratch home: distinct ids, heads and exit codes

Each mode prints one JSON object and appends it to <base>/results.jsonl.
"""
import argparse
import fcntl
import json
import os
import re
import shutil
import signal
import subprocess
import sys
import threading
import time
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
LOCK = "/tmp/harness-golden-verify.lock"
CARGO = os.environ.get("CARGO", "cargo")


def now():
    return time.time()


def clone(rev, dest):
    if dest.exists():
        shutil.rmtree(dest)
    subprocess.run(
        ["git", "clone", "-q", "--shared", "--no-checkout", str(REPO), str(dest)],
        check=True,
    )
    subprocess.run(["git", "-C", str(dest), "checkout", "-q", rev], check=True)
    return dest


def git(dest, *args):
    return subprocess.run(
        ["git", "-C", str(dest), *args], check=True, capture_output=True, text=True
    ).stdout.strip()


def commit(dest, message):
    git(dest, "add", "-A")
    subprocess.run(
        [
            "git", "-C", str(dest),
            "-c", "user.name=rsi-006", "-c", "user.email=rsi-006@example.invalid",
            "commit", "-q", "-m", message,
        ],
        check=True,
    )
    return git(dest, "rev-parse", "HEAD")


def cargo_env(home, tmpdir, extra=None):
    env = dict(os.environ)
    env["HARNESS_HOME"] = str(home)
    env["TMPDIR"] = str(tmpdir)
    env["HARNESS_NOW"] = ""
    env["HARNESS_ENGINEER"] = ""
    env.pop("HARNESS_SESSION", None)
    env.pop("HARNESS_HUMAN_CHANNEL", None)
    for marker in ("CLAUDECODE", "CURSOR_AGENT", "CODEX_AGENT", "ORCA_SESSION_ID"):
        env.pop(marker, None)
    if extra:
        env.update(extra)
    return env


def build(dest, env):
    t0 = now()
    p = subprocess.run(
        [CARGO, "test", "--offline", "--workspace", "--all-targets", "--no-run"],
        cwd=dest / "rust", env=env, capture_output=True, text=True,
    )
    return {
        "cold_build_s": round(now() - t0, 2),
        "exit": p.returncode,
        "tail": "\n".join((p.stdout + p.stderr).strip().splitlines()[-3:]),
    }


def run_golden(dest, env, extra_args=(), label=""):
    t0 = now()
    cmd = [CARGO, "test", "--offline", "--test", "golden", *extra_args]
    p = subprocess.run(cmd, cwd=dest / "rust", env=env, capture_output=True, text=True)
    out = p.stdout + p.stderr
    summary = re.findall(r"test result: .*", out)
    golden = re.findall(r"^golden .*$", out, re.M)
    failures = re.findall(r"^test (\S+) \.\.\. FAILED$", out, re.M)
    return {
        "label": label,
        "command": " ".join(cmd),
        "start": round(t0, 2),
        "end": round(now(), 2),
        "wall_s": round(now() - t0, 2),
        "exit": p.returncode,
        "summary": summary[-1] if summary else "",
        "golden": golden,
        "failures": failures,
        "head": git(dest, "rev-parse", "HEAD"),
        "log_tail": "\n".join(out.strip().splitlines()[-8:]),
    }


def prove_golden(dest, env, label, extra_args=()):
    """`harness prove -- cargo test --test golden` inside dest, with the scratch home."""
    t0 = now()
    binary = dest / "target" / "debug" / "harness"
    # The golden tests live under rust/; `prove -- <cmd>` runs in the repository root.
    inner = " ".join([CARGO, "test", "--offline", "--test", "golden", *extra_args])
    cmd = [
        str(binary), "prove", "--label", label, "--timeout", "30", "--",
        "sh", "-c", f"cd rust && {inner}",
    ]
    p = subprocess.run(cmd, cwd=dest, env=env, capture_output=True, text=True)
    out = p.stdout + p.stderr
    receipt = re.search(r"(E-\d{8}-[0-9a-f]{6}) (PASS|FAIL\((\d+)\)|TIMEOUT)", out)
    summary = re.findall(r"test result: .*", out)
    return {
        "label": label,
        "start": round(t0, 2),
        "end": round(now(), 2),
        "wall_s": round(now() - t0, 2),
        "exit": p.returncode,
        "evidence": receipt.group(1) if receipt else "",
        "verdict": receipt.group(2) if receipt else "",
        "summary": summary[-1] if summary else "",
        "head": git(dest, "rev-parse", "HEAD"),
        "log_tail": "\n".join(out.strip().splitlines()[-8:]),
    }


def concurrently(fns):
    results = [None] * len(fns)

    def call(i, fn):
        results[i] = fn()

    threads = [threading.Thread(target=call, args=(i, fn)) for i, fn in enumerate(fns)]
    t0 = now()
    for t in threads:
        t.start()
    for t in threads:
        t.join()
    return results, round(now() - t0, 2)


def hold_lock():
    """Keep wrapper users out while an old-code replay writes the shared /tmp/harness-golden."""
    f = open(LOCK, "w")
    fcntl.flock(f, fcntl.LOCK_EX)
    return f


def seat_roots(tmpdir):
    return sorted(p.name for p in Path(tmpdir).glob("harness-golden-*"))


def evidence_records(home):
    out = []
    root = Path(home) / "engineers" / "default" / "evidence"
    if not root.is_dir():
        return out
    for meta in sorted(root.glob("*/*/*/meta.json")):
        try:
            out.append(json.loads(meta.read_text()))
        except Exception:
            pass
    return out


def mode_old_concurrent(args, base):
    env = cargo_env(base / "home", base / "tmp")
    (base / "tmp").mkdir(parents=True, exist_ok=True)
    a = clone(args.old_rev, base / "old-a")
    b = clone(args.old_rev, base / "old-b")
    cold = {"a": build(a, env), "b": build(b, env)}
    lock = hold_lock()
    try:
        # A short area by default (golden_tasks_v1, 61 cases): enough to reproduce the shared-seat
        # collision without holding the machine-wide lock for the whole corpus.
        chosen = [args.area] if args.area else ["golden_tasks_v1"]
        serial = run_golden(a, env, chosen, "serial")
        runs, wall = concurrently([
            lambda: run_golden(a, env, chosen, "old-a"),
            lambda: run_golden(b, env, chosen, "old-b"),
        ])
    finally:
        lock.close()
    return {
        "mode": "old-concurrent",
        "rev": args.old_rev,
        "area": args.area or "golden_tasks_v1",
        "cold_build": cold,
        "serial_control": serial,
        "concurrent_wall_s": wall,
        "runs": runs,
        "shared_seat_dir": "/tmp/harness-golden",
        "note": "old code: both replays use the fixed /tmp/harness-golden/<case> seats",
    }


def failing_clone(args, base, env, src):
    """A clone at --new-rev with one committed change that makes golden_report fail."""
    b = clone(args.new_rev, base / "new-b")
    expected = b / "rust/tests/golden/expected/report.json"
    text = expected.read_text()
    data = json.loads(text)
    # Change the first recorded stdout of one case: the binary still prints the original.
    cases = data["cases"]
    first = sorted(cases)[0]
    for step in cases[first]["expect"]:
        if step.get("out"):
            step["out"] = step["out"] + "RSI-006-DELIBERATE-MISMATCH\n"
            break
    expected.write_text(json.dumps(data, indent=2, ensure_ascii=False) + "\n")
    sha = commit(b, "rsi-006: deliberate failing expectation (scratch clone only)")
    cold = build(b, env)
    return b, sha, cold


def mode_new_concurrent(args, base):
    env = cargo_env(base / "home", base / "tmp")
    (base / "tmp").mkdir(parents=True, exist_ok=True)
    a = clone(args.new_rev, base / "new-a")
    cold_a = build(a, env)
    b, b_sha, cold_b = failing_clone(args, base, env, a)
    # One serial control first (warm cache, no contention).
    serial = prove_golden(a, env, "rsi-006 serial control", [args.area] if args.area else [])
    runs, wall = concurrently([
        lambda: prove_golden(a, env, "rsi-006 commit A (passing)", [args.area] if args.area else []),
        lambda: prove_golden(b, env, "rsi-006 commit B (failing)", [args.area] if args.area else []),
    ])
    recs = {r["id"]: r for r in evidence_records(base / "home")}
    bound = []
    for run in runs:
        meta = recs.get(run["evidence"], {})
        bound.append({
            "evidence": run["evidence"],
            "expected_head": run["head"],
            "recorded_head": meta.get("head", ""),
            "recorded_exit_code": meta.get("exit_code"),
            "recorded_branch": meta.get("branch", ""),
            "recorded_cwd": meta.get("cwd", ""),
            "head_matches": meta.get("head", "") == run["head"],
            "exit_matches": meta.get("exit_code") == run["exit"],
        })
    return {
        "mode": "new-concurrent",
        "rev_a": git(a, "rev-parse", "HEAD"),
        "rev_b": b_sha,
        "area": args.area or "all",
        "cold_build": {"a": cold_a, "b": cold_b},
        "serial_control": serial,
        "concurrent_wall_s": wall,
        "runs": runs,
        "evidence_binding": bound,
        "seat_roots_left": seat_roots(base / "tmp"),
        "exit_codes_distinct": len({r["exit"] for r in runs}) == len(runs),
        "evidence_ids_distinct": len({r["evidence"] for r in runs}) == len(runs) and all(r["evidence"] for r in runs),
    }


def mode_serial_control(args, base):
    env = cargo_env(base / "home", base / "tmp")
    (base / "tmp").mkdir(parents=True, exist_ok=True)
    a = clone(args.new_rev, base / "serial")
    cold = build(a, env)
    warm = build(a, env)
    run = run_golden(a, env, [args.area] if args.area else [], "serial-control")
    return {
        "mode": "serial-control",
        "rev": args.new_rev,
        "area": args.area or "all",
        "cold_build": cold,
        "warm_build": warm,
        "run": run,
        "seat_roots_left": seat_roots(base / "tmp"),
    }


def mode_interrupt(args, base):
    env = cargo_env(base / "home", base / "tmp")
    (base / "tmp").mkdir(parents=True, exist_ok=True)
    a = clone(args.new_rev, base / "int-a")
    b = clone(args.new_rev, base / "int-b")
    build(a, env)
    build(b, env)
    area = [args.area] if args.area else ["golden_tasks_v1"]
    # Start B (the survivor) and A (to be killed) at the same time.
    started = {}

    def start(name, dest):
        proc = subprocess.Popen(
            [CARGO, "test", "--offline", "--test", "golden", *area],
            cwd=dest / "rust", env=env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
            text=True, start_new_session=True,
        )
        started[name] = proc
        return proc

    procs = {}
    t_start = now()
    ta = threading.Thread(target=lambda: procs.__setitem__("a", start("a", a)))
    tb = threading.Thread(target=lambda: procs.__setitem__("b", start("b", b)))
    ta.start(); tb.start(); ta.join(); tb.join()
    time.sleep(args.kill_after)
    # Kill A's whole process group (cargo + the golden test binary), like a cancelled worker.
    victim = procs["a"]
    killed_pid = victim.pid
    try:
        os.killpg(os.getpgid(victim.pid), signal.SIGKILL)
    except ProcessLookupError:
        pass
    victim.wait()
    killed_at = round(now() - t_start, 2)
    survivor = procs["b"]
    out_b, _ = survivor.communicate()
    wall = round(now() - t_start, 2)
    roots_after_kill = seat_roots(base / "tmp")
    # A stale root of the killed replay: the root names the pid of the replay's test binary,
    # which the process-group kill took down with cargo. Any root whose pid is gone is stale.
    def alive(pid):
        try:
            os.kill(pid, 0)
            return True
        except ProcessLookupError:
            return False
        except PermissionError:
            return True

    stale = []
    for root in roots_after_kill:
        m = re.match(r"harness-golden-(?:template-)?(\d+)-\d+$", root)
        if m and not alive(int(m.group(1))):
            stale.append(root)
    # The next replay in A (a fast area) sweeps stale roots whose pid is gone.
    after = run_golden(a, env, ["golden_setup"], "after-interrupt")
    roots_after_next = seat_roots(base / "tmp")
    return {
        "mode": "interrupt",
        "rev": args.new_rev,
        "area": area[0],
        "killed_pid": killed_pid,
        "killed_exit": victim.returncode,
        "killed_after_s": killed_at,
        "survivor_wall_s": wall,
        "survivor_exit": survivor.returncode,
        "survivor_summary": (re.findall(r"test result: .*", out_b) or [""])[-1],
        "roots_after_kill": roots_after_kill,
        "stale_root_of_killed": stale,
        "next_replay": {k: after[k] for k in ("exit", "summary", "wall_s")},
        "roots_after_next_replay": roots_after_next,
        "stale_reclaimed": all(r not in roots_after_next for r in stale) if stale else None,
    }


def mode_evidence(args, base):
    env = cargo_env(base / "home", base / "tmp")
    (base / "tmp").mkdir(parents=True, exist_ok=True)
    repo = clone(args.new_rev, base / "ev")
    binary = repo / "target" / "debug" / "harness"
    if not binary.is_file():
        build(repo, env)
    def prove(label, code):
        t0 = now()
        p = subprocess.run(
            [str(binary), "prove", "--label", label, "--", "sh", "-c",
             f"echo {label}; exit {code}"],
            cwd=repo, env=env, capture_output=True, text=True,
        )
        m = re.search(r"(E-\d{8}-[0-9a-f]{6}) (PASS|FAIL\((\d+)\))", p.stdout + p.stderr)
        return {"label": label, "start": round(t0, 2), "exit": p.returncode,
                "evidence": m.group(1) if m else "", "verdict": m.group(2) if m else ""}
    runs, wall = concurrently([
        lambda: prove("rsi-006-ev-ok", 0),
        lambda: prove("rsi-006-ev-fail", 3),
    ])
    recs = {r["id"]: r for r in evidence_records(base / "home")}
    bound = [{
        "label": r["label"], "evidence": r["evidence"],
        "expected_exit": r["exit"],
        "recorded_exit_code": recs.get(r["evidence"], {}).get("exit_code"),
        "recorded_head": recs.get(r["evidence"], {}).get("head", "")[:12],
        "matches": recs.get(r["evidence"], {}).get("exit_code") == r["exit"],
    } for r in runs]
    return {
        "mode": "evidence",
        "rev": args.new_rev,
        "wall_s": wall,
        "runs": runs,
        "binding": bound,
        "ids_distinct": len({r["evidence"] for r in runs}) == 2 and all(r["evidence"] for r in runs),
        "exits_distinct": len({r["exit"] for r in runs}) == 2,
        "all_match": all(b["matches"] for b in bound),
        "index_lines": len(evidence_records(base / "home")),
    }


def mode_lease_reclaim(args, base):
    """The existing lease + gc: an expired path lease (a seat root a killed run left) is reclaimed."""
    env = cargo_env(base / "home", base / "tmp")
    (base / "tmp").mkdir(parents=True, exist_ok=True)
    repo = clone(args.new_rev, base / "lease")
    binary = repo / "target" / "debug" / "harness"
    if not binary.is_file():
        build(repo, env)
    stale = base / "tmp" / "harness-golden-999999-1"
    (stale / "some__case").mkdir(parents=True, exist_ok=True)
    (stale / "some__case" / "x").write_text("x")
    t0 = time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime(now()))
    env["HARNESS_NOW"] = t0
    add = subprocess.run(
        [str(binary), "lease", "add", "path", str(stale), "--ttl", "1m",
         "--note", "rsi-006 stale seat root of a killed replay"],
        cwd=repo, env=env, capture_output=True, text=True,
    )
    later = time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime(now() + 120))
    env["HARNESS_NOW"] = later
    gc = subprocess.run([str(binary), "gc"], cwd=repo, env=env, capture_output=True, text=True)
    return {
        "mode": "lease-reclaim",
        "lease_add_exit": add.returncode,
        "lease_add": (add.stdout + add.stderr).strip(),
        "gc_at": later,
        "gc_exit": gc.returncode,
        "gc": (gc.stdout + gc.stderr).strip(),
        "stale_exists_after_gc": stale.exists(),
    }


MODES = {
    "lease-reclaim": mode_lease_reclaim,
    "old-concurrent": mode_old_concurrent,
    "new-concurrent": mode_new_concurrent,
    "serial-control": mode_serial_control,
    "interrupt": mode_interrupt,
    "evidence": mode_evidence,
}


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("mode", choices=sorted(MODES))
    p.add_argument("--old-rev", default="b3858d1")
    p.add_argument("--new-rev", default="HEAD")
    p.add_argument("--base", default="/tmp/rsi-006")
    p.add_argument("--area", default="", help="one golden test name (e.g. golden_setup); default all")
    p.add_argument("--kill-after", type=float, default=6.0)
    args = p.parse_args()
    base = Path(args.base) / args.mode
    base.mkdir(parents=True, exist_ok=True)
    # `--new-rev HEAD` means this checkout's HEAD, not the clone's (which starts at origin/main).
    if args.new_rev == "HEAD":
        args.new_rev = git(REPO, "rev-parse", "HEAD")
    if args.old_rev == "old":
        args.old_rev = git(REPO, "rev-parse", "HEAD~2")
    result = MODES[args.mode](args, base)
    result["at"] = time.strftime("%Y-%m-%dT%H:%M:%S%z")
    text = json.dumps(result, indent=2, ensure_ascii=False)
    print(text)
    with open(Path(args.base) / "results.jsonl", "a") as f:
        f.write(json.dumps(result, ensure_ascii=False) + "\n")


if __name__ == "__main__":
    main()

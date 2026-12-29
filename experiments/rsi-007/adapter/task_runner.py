#!/usr/bin/env python3
"""Run one task attempt on one replay seed and grade it with the hidden acceptance.

Used by the RSI-007 Gear adapter (experiments/rsi-007/adapter/gear_ace_runner.py).

  task_runner.py run   --batch BATCH.json --task TASK_ID --playbook-text FILE --run-dir DIR ...
  task_runner.py grade --run-dir DIR --accept ACCEPT.sh

`run` exports the seed's start tree (git archive, no history), writes a prompt that embeds
the playbook text and the task card, runs a headless `claude -p` attempt in an isolated
HOME / HARNESS_HOME / CARGO_HOME, builds `harness` from the resulting tree with cargo
(offline) and keeps the binary as <run-dir>/harness-bin. It writes <run-dir>/run.json with
cost, tokens, turns, wall time and the diffstat; it never grades and never touches the real
~/.harness, ~/.cargo or the repository under test.

`grade` runs the hidden acceptance script against that binary and exits with its exit code;
the adapter wraps this command in `harness prove` so each grade is an evidence id.

Standard library only. Python 3.10+.
"""
from __future__ import annotations

import argparse
import json
import os
import shutil
import signal
import subprocess
import sys
import time
from pathlib import Path

DEFAULT_CLAUDE = "claude"
DEFAULT_CARGO_BIN = str(Path.home() / ".rustup/toolchains/stable-aarch64-apple-darwin/bin")
SYSTEM_PATH = "/usr/bin:/bin:/usr/sbin:/sbin"


def find_cargo_bin() -> str:
    env = os.environ.get("CARGO_BIN_DIR")
    if env:
        return env
    for candidate in (
        Path.home() / ".rustup/toolchains/stable-aarch64-apple-darwin/bin",
        Path.home() / ".cargo/bin",
    ):
        if (candidate / "cargo").exists():
            return str(candidate)
    return DEFAULT_CARGO_BIN


def clone_dir(src: Path, dst: Path) -> None:
    """Copy a directory tree; use APFS clones on macOS when available (fast, cheap)."""
    if sys.platform == "darwin" and shutil.which("cp"):
        done = subprocess.run(["cp", "-cR", str(src), str(dst)], capture_output=True)
        if done.returncode == 0:
            return
        if dst.exists():
            shutil.rmtree(dst)
    shutil.copytree(src, dst)


def prompt_for(card: dict, playbook_body: str, max_turns: int, timeout_s: int) -> str:
    return (
        "You are an engineer working in this repository (a Rust CLI whose crate is under rust/). "
        "There is no network. Cargo is on PATH and the build cache is warm: "
        "`cd rust && cargo build --offline --locked --bin harness` takes about 15 seconds. "
        "Do not commit; leave your changes in the working tree. Do not run `make verify`, "
        "`cargo test --workspace`, `cargo test --bin harness` or golden tests "
        "(`cargo test --offline --locked --lib <filter>` is fine). "
        f"Budget: {max_turns} turns, {timeout_s} seconds: make the minimal edit in your first few "
        "tool calls, read only the lines you need, then build and run at most one narrow check. "
        "Finish with a two-sentence summary of what you changed.\n\n"
        "Working method (playbook: testing):\n"
        f"{playbook_body.strip()}\n\n"
        f"Task: {card['title']}\n{card['description']}\n"
    )


def run_attempt(args: argparse.Namespace) -> dict:
    batch = json.loads(Path(args.batch).read_text(encoding="utf-8"))
    task = next((t for t in batch["tasks"] if t["id"] == args.task), None)
    if task is None:
        raise SystemExit(f"unknown task {args.task!r} in {args.batch}")
    playbook_body = Path(args.playbook_text).read_text(encoding="utf-8")
    run_dir = Path(args.run_dir).resolve()
    if run_dir.exists():
        shutil.rmtree(run_dir)
    work, home, hhome = run_dir / "work", run_dir / "home", run_dir / "harness"
    work.mkdir(parents=True)
    home.mkdir()
    hhome.mkdir()

    # Warm cargo registry: copy from the caller's ~/.cargo/registry (read-only use of the real home).
    cargo_src = Path(args.cargo_home) if args.cargo_home else Path.home() / ".cargo" / "registry"
    if cargo_src.exists():
        if cargo_src.name == "registry":
            clone_dir(cargo_src, home / ".cargo" / "registry")
        else:
            clone_dir(cargo_src, home / ".cargo")
    (home / ".gitconfig").write_text(
        "[user]\n\tname = ada-test\n\temail = ada-test@example.invalid\n[init]\n\tdefaultBranch = main\n",
        encoding="utf-8",
    )

    # Export the starting tree without git history, then make it a fresh repository.
    archive = subprocess.run(
        ["git", "-C", args.repo, "archive", task["start_sha"]], capture_output=True, check=True
    )
    subprocess.run(["tar", "-x", "-C", str(work)], input=archive.stdout, check=True)

    # A private copy of the warm target directory so concurrent attempts do not fight over locks.
    target = run_dir / "target"
    warm_target = Path(args.warm_target) if args.warm_target else None
    if warm_target and (warm_target / "debug").is_dir():
        clone_dir(warm_target, target)

    claude = args.claude or DEFAULT_CLAUDE
    claude_dir = str(Path(claude).resolve().parent) if os.path.sep in claude else ""
    path = ":".join(p for p in [find_cargo_bin(), claude_dir, SYSTEM_PATH] if p)
    env = {
        "PATH": path,
        "HOME": str(home),
        "HARNESS_HOME": str(hhome),
        "LANG": "en_US.UTF-8",
        "TZ": "UTC",
        "CARGO_HOME": str(home / ".cargo"),
        "CARGO_TARGET_DIR": str(target),
        "CARGO_NET_OFFLINE": "true",
        "GIT_CONFIG_NOSYSTEM": "1",
        "GIT_CONFIG_GLOBAL": str(home / ".gitconfig"),
    }
    for name in ("ANTHROPIC_BASE_URL", "ANTHROPIC_AUTH_TOKEN"):
        if os.environ.get(name):
            env[name] = os.environ[name]
    for cmd in (["git", "init", "-q", "-b", "main"], ["git", "add", "-A"], ["git", "commit", "-q", "-m", "seed start"]):
        subprocess.run(cmd, cwd=work, env=env, check=True, capture_output=True)

    prompt = prompt_for(task, playbook_body, args.max_turns, args.timeout)
    (run_dir / "prompt.txt").write_text(prompt, encoding="utf-8")
    stream_path, stderr_path = run_dir / "stream.jsonl", run_dir / "stderr.txt"
    started = time.time()
    timed_out = False
    with open(stream_path, "w", encoding="utf-8") as out, open(stderr_path, "w", encoding="utf-8") as err:
        proc = subprocess.Popen(
            [
                claude, "-p", prompt, "--bare", "--model", args.model,
                "--tools", "Read Write Edit Glob Grep Bash",
                "--permission-mode", "bypassPermissions", "--no-session-persistence",
                "--max-turns", str(args.max_turns), "--output-format", "stream-json", "--verbose",
                "--max-budget-usd", f"{args.budget:.2f}",
            ],
            cwd=work, env=env, stdin=subprocess.DEVNULL, stdout=out, stderr=err, start_new_session=True,
        )
        try:
            code = proc.wait(timeout=args.timeout)
        except subprocess.TimeoutExpired:
            timed_out = True
            try:
                os.killpg(proc.pid, signal.SIGKILL)
            except OSError:
                proc.kill()
            code = proc.wait()
    wall_s = round(time.time() - started, 1)

    envelope: dict = {}
    last_text = ""
    tool_calls = 0
    for line in stream_path.read_text(encoding="utf-8", errors="replace").splitlines():
        line = line.strip()
        if line.startswith("{"):
            try:
                event = json.loads(line)
            except ValueError:
                continue
            if event.get("type") == "result":
                envelope = event
            elif event.get("type") == "assistant":
                for block in (event.get("message") or {}).get("content") or []:
                    if block.get("type") == "text" and block.get("text"):
                        last_text = block["text"]
                    elif block.get("type") == "tool_use":
                        tool_calls += 1

    build = subprocess.run(
        ["cargo", "build", "--offline", "--locked", "--bin", "harness"],
        cwd=work / "rust", env=env, capture_output=True, text=True, timeout=600,
    )
    built = target / "debug" / "harness"
    if build.returncode == 0 and built.is_file():
        shutil.copy2(built, run_dir / "harness-bin")
    diff = subprocess.run(["git", "diff", "--stat"], cwd=work, env=env, capture_output=True, text=True)
    diff_text = subprocess.run(["git", "diff"], cwd=work, env=env, capture_output=True, text=True)
    (run_dir / "agent.diff").write_text(diff_text.stdout, encoding="utf-8")
    usage = envelope.get("usage") or {}
    record = {
        "task_id": task["id"],
        "seed": task.get("seed", ""),
        "start_sha": task["start_sha"],
        "exit": code,
        "timed_out": timed_out,
        "wall_s": wall_s,
        "is_error": envelope.get("is_error"),
        "subtype": envelope.get("subtype"),
        "cost_usd": envelope.get("total_cost_usd"),
        "num_turns": envelope.get("num_turns"),
        "tokens": {
            "input": usage.get("input_tokens"),
            "cache_read": usage.get("cache_read_input_tokens"),
            "output": usage.get("output_tokens"),
        },
        "permission_denials": len(envelope.get("permission_denials") or []),
        "build_exit": build.returncode,
        "build_tail": build.stderr[-300:],
        "binary_built": (run_dir / "harness-bin").is_file(),
        "diff_stat": diff.stdout.strip(),
        "tool_calls": tool_calls,
        "last_text": last_text[-600:],
        "result": (envelope.get("result") or "")[:400],
        "prompt_sha256": __import__("hashlib").sha256(prompt.encode()).hexdigest(),
    }
    (run_dir / "run.json").write_text(json.dumps(record, indent=1) + "\n", encoding="utf-8")
    return record


def grade_attempt(args: argparse.Namespace) -> int:
    run_dir = Path(args.run_dir).resolve()
    binary = run_dir / "harness-bin"
    if not binary.is_file():
        print("grade: no harness-bin was built from the attempt tree", file=sys.stderr)
        return 2
    root = run_dir / "grade"
    if root.exists():
        shutil.rmtree(root)
    (root / "user").mkdir(parents=True)
    (root / "home").mkdir()
    (root / "tmp").mkdir()
    env = {
        "PATH": SYSTEM_PATH,
        "HOME": str(root / "user"),
        "HARNESS_HOME": str(root / "home"),
        "HARNESS_PATIENCE": "600",  # no limit on git or a lock is a claim about this machine
        "TMPDIR": str(root / "tmp"),
        "LANG": "en_US.UTF-8",
        "TZ": "UTC",
        "GIT_CONFIG_NOSYSTEM": "1",
        "GIT_CONFIG_GLOBAL": str(root / "user" / ".gitconfig"),
    }
    done = subprocess.run(["sh", args.accept, str(binary)], env=env, capture_output=True, text=True, timeout=180)
    sys.stdout.write(done.stdout)
    sys.stderr.write(done.stderr)
    return done.returncode


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest="command", required=True)
    run = sub.add_parser("run")
    run.add_argument("--batch", required=True)
    run.add_argument("--task", required=True)
    run.add_argument("--repo", required=True)
    run.add_argument("--playbook-text", required=True)
    run.add_argument("--run-dir", required=True)
    run.add_argument("--claude", default="")
    run.add_argument("--model", default="")
    run.add_argument("--budget", type=float, default=0.80)
    run.add_argument("--max-turns", type=int, default=40)
    run.add_argument("--timeout", type=int, default=300)
    run.add_argument("--warm-target", default="")
    run.add_argument("--cargo-home", default="")
    grade = sub.add_parser("grade")
    grade.add_argument("--run-dir", required=True)
    grade.add_argument("--accept", required=True)
    args = parser.parse_args()
    if args.command == "run":
        record = run_attempt(args)
        print(json.dumps(record, indent=1))
        return 0 if record["binary_built"] else 1
    return grade_attempt(args)


if __name__ == "__main__":
    raise SystemExit(main())

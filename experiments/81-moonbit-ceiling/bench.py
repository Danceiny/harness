"""Where harness's own time goes, per command: the bound on what any rewrite of it could save.

    python3 bench.py BINARY [OTHER_BINARY ...] [--runs 100]

Runs each command in a scratch home and an empty git repository, the binaries taking turns, and
prints wall time over an empty process, and the CPU time of harness and its children together.
"""
import argparse, json, os, statistics, subprocess, tempfile, time
from pathlib import Path

ask = argparse.ArgumentParser()
ask.add_argument("binaries", nargs="+")
ask.add_argument("--runs", type=int, default=100)
ask.add_argument("--hook", action="append", default=[], help="another command to put to the hook")
args = ask.parse_args()

cases = json.loads((Path(__file__).resolve().parents[2] / "rust/tests/golden/cases/report.json").read_text())
cases = cases if isinstance(cases, list) else cases["cases"]
draft = next(c for c in cases if c["id"] == "report/lint-pyramid-stdin")["steps"][0]["stdin"]

with tempfile.TemporaryDirectory() as home:
    env = {"HOME": home, "HARNESS_HOME": f"{home}/h", "PATH": "/usr/bin:/bin", "TZ": "UTC", "LANG": "en_US.UTF-8"}
    work = f"{home}/w"
    subprocess.run(["git", "init", "-q", work], env=env, check=True)
    def event(command):
        return json.dumps({"session_id": "s", "cwd": work, "hook_event_name": "PreToolUse", "tool_name": "Bash",
                           "tool_input": {"command": command}})
    commands = {
        "version": (["version"], ""),
        "report lint": (["report", "lint", "-", "--for", "lead"], draft),
        "auth check": (["auth", "check", "--", "git", "push", "--force", "origin", "main"], ""),
        "hook pre-tool": (["hook", "pre-tool", "--agent", "claude"], event("ls -la")),
    }
    for command in args.hook:
        commands[command[:14]] = (commands["hook pre-tool"][0], event(command))
    arms = {("true", ""): (["/usr/bin/true"], ""), ("git rev-parse", ""): (["git", "rev-parse", "--show-toplevel"], "")}
    for name, (argv, stdin) in commands.items():
        for i, binary in enumerate(args.binaries):
            arms[(name, "ABCDEF"[i])] = ([os.path.abspath(binary), *argv], stdin)
    wall, cpu, said = ({arm: [] for arm in arms} for _ in range(3))
    for run in range(args.runs + 5):
        for arm, (argv, stdin) in arms.items():
            before, start = os.times(), time.perf_counter()
            done = subprocess.run(argv, input=stdin, text=True, capture_output=True, env=env, cwd=work)
            took, after = time.perf_counter() - start, os.times()
            if run >= 5:
                wall[arm].append(took * 1e3)
                cpu[arm].append((after[2] + after[3] - before[2] - before[3]) * 1e3)
            said[arm] = (done.returncode, done.stdout, done.stderr)
    empty = statistics.median(wall[("true", "")])
    print(f"runs {args.runs}; load {os.getloadavg()[0]:.2f}; wall ms: minimum, median, median over `true`; cpu ms: mean")
    for arm in arms:
        w = wall[arm]
        print(f"{arm[0]:14} {arm[1]:1}  {min(w):6.2f} {statistics.median(w):6.2f} {statistics.median(w) - empty:6.2f}   {statistics.mean(cpu[arm]):6.2f}")
    for name in commands:
        outputs = {said[arm] for arm in arms if arm[0] == name}
        print(f"{name}: {'one' if len(outputs) == 1 else 'DIFFERENT'} stdout, stderr and exit code across the binaries")

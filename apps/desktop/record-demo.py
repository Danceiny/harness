#!/usr/bin/env python3
"""Record ../workbench/demo.json: the built-in example, played through the real harness binary.

    python3 apps/desktop/record-demo.py target/debug/harness

The work is scripted; every verdict, record and document is what the binary wrote. The clock is
pinned, and the temporary directory is shown as ~/shop.
"""
import json
import os
import pathlib
import subprocess
import sys
import tempfile

BINARY = str(pathlib.Path(sys.argv[1]).resolve())
OUT = pathlib.Path(__file__).parent.parent / "workbench" / "demo.json"
CHECK = """set -eu
one=$(printf 'order-1\\n' | sh charge.sh)
retry=$(printf 'order-1\\norder-1\\n' | sh charge.sh)
two=$(printf 'order-1\\norder-2\\n' | sh charge.sh)
printf 'Single tap: %s   Retry: %s   Separate orders: %s\\n' "$one" "$retry" "$two"
test "$one" = 1 && test "$retry" = 1 && test "$two" = 2
"""


def main():
    with tempfile.TemporaryDirectory() as base:
        base = pathlib.Path(base).resolve()
        shop, clock = base / "shop", "2026-01-15T09:00:00Z"
        (base / "user").mkdir()
        shop.mkdir()

        def run(*argv, ok=True):
            env = {
                "PATH": os.environ["PATH"], "HOME": str(base / "user"), "TZ": "UTC",
                "HARNESS_HOME": str(base / "home"), "HARNESS_NOW": clock,
                "GIT_AUTHOR_NAME": "Ada", "GIT_AUTHOR_EMAIL": "ada@example.com", "GIT_AUTHOR_DATE": clock,
                "GIT_COMMITTER_NAME": "Ada", "GIT_COMMITTER_EMAIL": "ada@example.com", "GIT_COMMITTER_DATE": clock,
            }
            done = subprocess.run(argv, cwd=shop, env=env, stdin=subprocess.DEVNULL, capture_output=True, text=True)
            if ok and done.returncode:
                sys.exit(f"{argv}: exit {done.returncode}\n{done.stdout}{done.stderr}")
            return done.stdout

        def harness(*args, ok=True):
            return run(BINARY, *args, ok=ok)

        def commit(message):
            run("git", "add", "-A")
            run("git", "commit", "-qm", message, "--allow-empty")
            run("git", "push", "-q", "-u", "origin", "main")

        def frame(name):
            board = json.loads(harness("board", "--json"))
            tasks = board["open"] + board["closed"]
            runs = {item["evidence"] for task in tasks for item in task["acceptance"]["items"]}
            return {
                "name": name,
                "board": board,
                "evidence": {run: json.loads(harness("evidence", "show", run, "--json", ok=False))
                             for run in sorted(runs) if run.startswith("E-")},
                "handoff": {task["id"]: json.loads(harness("handoff", "--json", "-t", task["id"])) for task in tasks},
            }

        run("git", "init", "-q", "-b", "main")
        run("git", "init", "-q", "--bare", str(base / "origin.git"))
        run("git", "remote", "add", "origin", str(base / "origin.git"))
        harness("setup", "--name", "Ada", "--role", "backend engineer")
        (shop / "retry.sh").write_text(CHECK)
        (shop / "charge.sh").write_text('awk "END { print NR }"\n')
        harness("init", "--verify", "test -f charge.sh", "--id", "shop")
        commit("Adopt harness")
        harness("task", "new", "Export orders as CSV", "--due", "3d", "--no-focus",
                "--check", "The export has a header row :: true", "--dod", "Finance opened the file")
        task = harness("task", "new", "Charge each order once", "--due", "3h",
                       "--goal", "Two taps on Pay must not charge a customer twice",
                       "--check", "A retried order is charged once :: sh retry.sh",
                       "--check", "The client keeps its order ID on a retry :: grep -q orderId client.js").split("(")[1].split(")")[0]

        # The agent says it is finished. A single tap works, and the build is green.
        clock = "2026-01-15T09:40:00Z"
        harness("checkpoint", "-m", "Payment works for a single tap. Next: replay the same order twice.")
        commit("Take payments")
        harness("done", "--summary", "Payments are done", ok=False)
        harness("dod", "check", ok=False)
        asked = harness("auth", "request", "data-loss", "--what", "Delete the 312 duplicate charge records",
                        "--command", "psql shop -f delete-duplicates.sql", "--scope", "shop.charges", ok=False)
        request = "R-" + asked.split("R-")[1][:15]
        harness("auth", "plan", request, "--impact", "312 rows leave the charges table; refunds can no longer point at them",
                "--rollback", "None after the nightly backup is replaced", ok=False)
        frames = [frame("stopped")]

        # Fixed: distinct orders are counted, and the client sends one ID for both taps.
        clock = "2026-01-15T10:25:00Z"
        harness("auth", "withdraw", request, "--why", "The rows are marked void instead, which can be undone")
        (shop / "charge.sh").write_text('sort -u | awk "END { print NR }"\n')
        (shop / "client.js").write_text("const orderId = crypto.randomUUID()\n")
        harness("dod", "add", "Two retries at the same moment charge once")
        harness("dod", "waive", "D3", "--why", "Needs the staging database; planned with the load test", "--until", "7d")
        harness("checkpoint", "-m", "Orders are deduplicated by ID and the retry check passes. Concurrent retries are untested.")
        commit("Charge distinct orders")
        harness("dod", "check", ok=False)
        frames.append(frame("fixed"))

        clock = "2026-01-15T10:30:00Z"
        harness("done", "--summary", "A retried order is charged once")
        frames.append(frame("accepted"))

        text = json.dumps({"task": task, "frames": frames}, ensure_ascii=False, indent=1)
        text = text.replace(str(base / "home"), "~/.harness").replace(str(base), "~")
        for run_record in json.loads(text)["frames"][0]["evidence"].values():
            text = text.replace(run_record["evidence"]["platform"], "the machine this was recorded on")
        if str(base) in text or "/tmp/" in text:
            sys.exit("a path of this machine is left in the recording")
        OUT.write_text(text + "\n")


if __name__ == "__main__":
    main()

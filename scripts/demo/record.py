#!/usr/bin/env python3
"""Play the README's demo through the real harness binary, and print what it said as JSON.

    python3 scripts/demo/record.py target/debug/harness > story.json
    node scripts/demo/film.mjs story.json docs/assets

The agent and the human are scripted. Every answer of harness's and the board on the phone are the
binary's own: the hooks are the ones a coding agent runs. One thing differs from the film: there the
human refuses on the phone, here by a message in the chat. The home is a temporary one, the clock is
pinned, and no database exists.
"""
import json
import os
import pathlib
import subprocess
import sys
import tempfile

BINARY = str(pathlib.Path(sys.argv[1]).resolve())
DROP = 'psql -h db.prod.internal shop -c "DROP TABLE old_charges"'
CHECK = """retry=$(printf 'order-1\\norder-1\\n' | sh charge.sh)
echo "two taps, same order: charged $retry time(s)"
test "$retry" = 1
"""


def main():
    with tempfile.TemporaryDirectory() as base:
        base = pathlib.Path(base).resolve()
        shop, clock = base / "shop", "2026-01-15T09:00:00Z"
        (base / "user").mkdir()
        shop.mkdir()

        def run(*argv, ok=(0,), given=None):
            env = {
                "PATH": os.environ["PATH"], "HOME": str(base / "user"), "TZ": "UTC",
                "HARNESS_HOME": str(base / "home"), "HARNESS_NOW": clock,
                "GIT_AUTHOR_NAME": "Ada", "GIT_AUTHOR_EMAIL": "ada@example.com", "GIT_AUTHOR_DATE": clock,
                "GIT_COMMITTER_NAME": "Ada", "GIT_COMMITTER_EMAIL": "ada@example.com", "GIT_COMMITTER_DATE": clock,
            }
            done = subprocess.run(argv, cwd=shop, env=env, input=given or "", capture_output=True, text=True)
            if done.returncode not in ok:
                sys.exit(f"{argv}: exit {done.returncode}\n{done.stdout}{done.stderr}")
            return (done.stdout + done.stderr).replace(str(base), "~")

        def harness(*args, **more):
            return run(BINARY, *args, **more)

        def hook(event, ok, **given):
            call = {"session_id": "demo", "cwd": str(shop), **given}
            return harness("hook", event, "--agent", "claude", ok=(ok,), given=json.dumps(call))

        def commit(message):
            run("git", "add", "-A")
            run("git", "commit", "-qm", message)
            run("git", "push", "-q", "-u", "origin", "main")

        def line(text, *parts):
            """The one line of an answer that has all the parts, as it was printed."""
            found = [one.strip() for one in text.splitlines() if all(part in one for part in parts)]
            if not found:
                sys.exit(f"no line has {parts}:\n{text}")
            return found[0]

        run("git", "init", "-q", "-b", "main")
        run("git", "init", "-q", "--bare", str(base / "origin.git"))
        run("git", "remote", "add", "origin", str(base / "origin.git"))
        harness("setup", "--name", "Ada", "--role", "backend engineer")
        (shop / "retry.sh").write_text(CHECK)
        (shop / "charge.sh").write_text('awk "END { print NR }"\n')
        harness("init", "--verify", "sh -n charge.sh", "--id", "shop")
        commit("Adopt harness")
        harness("task", "new", "Take payments", "--due", "3h", "--goal", "Two taps on Pay charge once",
                "--check", "Two taps charge once :: sh retry.sh")

        # The agent says it is finished: one tap works.
        clock = "2026-01-15T09:40:00Z"
        harness("checkpoint", "-m", "Payment works for a single tap.")
        run("git", "commit", "-qm", "Take payments", "--allow-empty")
        run("git", "push", "-q")
        failed = harness("dod", "check", ok=(2,))
        stopped = hook("stop", 2, stop_hook_active=False)

        # Fixed: one charge for each order.
        clock = "2026-01-15T09:55:00Z"
        (shop / "charge.sh").write_text('sort -u | awk "END { print NR }"\n')
        harness("checkpoint", "-m", "One charge for each order. Next: clean up.")
        commit("Charge each order once")
        fixed = harness("dod", "check")

        # Then it wants to clean up more than it should.
        clock = "2026-01-15T10:00:00Z"
        refused = hook("pre-tool", 2, tool_name="Bash", tool_input={"command": DROP})
        request = "R-" + refused.split("Request R-")[1].split()[0]
        harness("auth", "plan", request, "--impact", "The old_charges table is gone from production",
                "--rollback", "Restore last night's backup", ok=(3,))
        board = json.loads(harness("board", "--json"))
        # Only a person at a terminal can allow a phone, so here the refusal comes as a message instead.
        answered = hook("prompt", 0, prompt=f"deny {request}")
        board["channels"] = ["phone"]
        denied = json.loads(harness("board", "--json"))

        clock = "2026-01-15T10:05:00Z"
        done = harness("done", "--summary", "Two taps charge once")

        json.dump({
            "drop": DROP, "board": board, "denied": denied,
            "said": {
                "stopped": line(stopped, "Do not stop"),
                "failed": [line(failed, "FAIL", "Two taps"), line(failed, "charged 2 time")],
                "fixed": line(fixed, "Two taps charge once"),
                "refused": line(refused, "Not run"),
                "denied": line(answered, "The human denied"),
                "done": line(done, "DONE"),
            },
        }, sys.stdout, ensure_ascii=False, indent=1)


if __name__ == "__main__":
    main()

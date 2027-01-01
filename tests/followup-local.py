"""Exercise the documented requests through a built binary, without model or host time."""
import json
import os
from pathlib import Path
import subprocess
import tempfile
import time

root = Path(__file__).resolve().parents[1]
binary = Path(os.environ.get("HARNESS_BIN", root / "target/debug/harness")).resolve()
examples = (root / "docs/followup.md").read_text().split("```json\n")[1].split("```")[0]
with tempfile.TemporaryDirectory(prefix="followup-local-") as temp:
    home = Path(temp)
    project = home / "demo"
    (project / ".harness").mkdir(parents=True)
    (project / ".harness/project.toml").write_text('[project]\nid="demo"\nname="demo"\n')
    env = dict(HOME=temp, HARNESS_HOME=str(home / "private"), PATH="/usr/bin:/bin")

    def send(request, expect=True):
        start = time.monotonic()
        result = subprocess.run(
            [binary, "followup", "request"], cwd=project, env=env,
            input=json.dumps(request), capture_output=True, text=True, timeout=45,
        )
        elapsed = time.monotonic() - start
        print(request["op"], round(elapsed * 1000), "ms", flush=True)
        assert (result.returncode == 0) == expect, result.stderr
        return json.loads(result.stdout) if expect else None

    record, bind, session, task, lookup, ask = map(json.loads, examples.splitlines())
    assert send(record)["saved"]
    assert send(bind)["answer"] == "a1"
    # One-shot reads defer counts to CLI completion. Include failed requests
    # and assert the operation, request and cache denominators independently.
    def telemetry(mode):
        return subprocess.check_output([binary, "telemetry", mode], env=env, cwd=project, timeout=45)

    telemetry("local")
    assert send(session) == send(task)
    assert send(lookup)["fact"]["detail"] == "P99 420 ms"
    send(dict(session, session="B"), False)
    send(dict(lookup, env="production"), False)
    send(dict(record, version="v2", detail="P99 220 ms", observed=1798400010))
    assert send(task)["superseded"]
    assert send(session)["facts"][0]["version"] == "v1"
    assert send(lookup)["fact"]["version"] == "v2"
    counters = json.loads(telemetry("preview"))["local"]
    for key, expected in {"attempts": 9, "request_ok": 7, "request_error": 2,
                          "l1_hit": 2, "l1_miss": 1, "l2_hit": 2,
                          "l3_hit": 2, "l3_miss": 1, "superseded": 2}.items():
        assert counters["followup/" + key] == expected, (key, counters)
    assert counters["op_followup_request/success"] == 7, counters
    assert counters["op_followup_request/failure"] == 2, counters
    telemetry("off")
    result = send(ask)
    assert not result["current_verified"] and not result["verification"]["started"]
    assert send(ask)["verification"]["duplicate"]
    send(dict(ask, intent="decision"), False)
    print("PASS: isolated local CLI. Timings exclude all host and model work.")

    # A second project prevents pending work from the missing-adapter test
    # above from sharing the outbox with the hook test.
    (project / ".harness/project.toml").write_text('[project]\nid="live"\nname="live"\n')
    private = home / "private/engineers/default/projects/live/followup"
    private.mkdir(parents=True)
    adapter = private / "adapter"
    adapter.write_text("""#!/bin/sh
printf '%s\\n' "$HARNESS_FOLLOWUP" >>actions
case "$HARNESS_FOLLOWUP" in
  *verify*) echo '{"status":"verified","major":false}' ;;
  *) echo '{"status":"accepted"}' ;;
esac
""")
    adapter.chmod(0o700)
    send(record)
    bind["host"] = "codex"
    bind["items"][0]["source"] = "latency"
    send(bind)

    def prompt(sid):
        result = subprocess.run(
            [binary, "hook", "prompt", "--agent", "codex"], env=env, cwd=project,
            input=json.dumps(dict(session_id=sid, prompt="现在呢？", cwd=str(project))),
            text=True, capture_output=True, timeout=90, check=True,
        )
        return result.stdout

    assert "Live verification queued" in prompt("A")
    assert "420 ms" not in prompt("B")
    log = private / "actions"
    for _ in range(60):
        if log.exists() and "deliver" in log.read_text():
            break
        time.sleep(0.5)
    events = list(map(json.loads, log.read_text().splitlines()))
    assert [event["action"] for event in events] == ["verify", "deliver"]
    assert all(event["session"] == "A" for event in events)
    print("PASS: prompt to background adapter. Client display still unverified.")

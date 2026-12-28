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
    assert send(session) == send(task)
    assert send(lookup)["fact"]["detail"] == "P99 420 ms"
    send(dict(session, session="B"), False)
    send(dict(lookup, env="production"), False)
    send(dict(record, version="v2", detail="P99 220 ms", observed=1798400010))
    assert send(task)["superseded"]
    assert send(session)["facts"][0]["version"] == "v1"
    assert send(lookup)["fact"]["version"] == "v2"
    result = send(ask)
    assert not result["current_verified"] and not result["verification"]["started"]
    assert send(ask)["verification"]["duplicate"]
    send(dict(ask, intent="decision"), False)
    print("PASS: isolated local CLI. Timings exclude all host and model work.")

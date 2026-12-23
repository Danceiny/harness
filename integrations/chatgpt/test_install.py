"""Optional smoke test using an installed Codex CLI without a model or account."""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
from zipfile import ZipFile


def smoke(root):
    home = root / "home"
    (home / ".codex").mkdir(parents=True)
    market = root / "market"
    index = market / ".agents/plugins/marketplace.json"
    index.parent.mkdir(parents=True)
    source = {"source": "local", "path": "./plugins/harness"}
    policy = {"installation": "AVAILABLE", "authentication": "ON_INSTALL"}
    plugin = dict(name="harness", source=source, policy=policy, category="Productivity")
    index.write_text(json.dumps(dict(name="danceiny", plugins=[plugin])))
    package = root / "harness.zip"
    subprocess.run([sys.executable, str(Path(__file__).with_name("package.py")), str(package)], check=True)
    with ZipFile(package) as archive:
        archive.extractall(market / "plugins/harness")
    env = dict(HOME=str(home), CODEX_HOME=str(home / ".codex"),
               HARNESS_HOME=str(home / ".harness"), PATH=os.environ["PATH"])
    for args in [["marketplace", "add", str(market)], ["add", "harness@danceiny"]]:
        subprocess.run(["codex", "plugin", *args], cwd=home, env=env, check=True, timeout=45)
    client = dict(clientInfo=dict(name="harness_test", version="1"), capabilities=dict(experimentalApi=True))
    with subprocess.Popen(["codex", "app-server", "--listen", "stdio://"], cwd=home, env=env,
                          stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True) as proc:
        try:
            def send(method, params, request_id=None):
                message = dict(method=method, params=params)
                if request_id:
                    message["id"] = request_id
                print(json.dumps(message), file=proc.stdin, flush=True)
                if request_id:
                    for line in proc.stdout:
                        reply = json.loads(line)
                        if reply.get("id") == request_id:
                            return reply["result"]
                    raise RuntimeError("Codex exited before replying")

            send("initialize", client, 1)
            send("initialized", {})
            servers = send("mcpServerStatus/list", {}, 2)["data"]
            server = next(s for s in servers if s["pluginId"] == "harness@danceiny")
            assert not server["toolsError"], server["toolsError"]
            assert set(server["tools"]) == {
                "harness_resume", "harness_evidence", "harness_handoff", "harness_checkpoint"
            }
            print("PASS: installed ZIP serves all four tools in Codex")
        finally:
            proc.terminate()


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as tmp:
        smoke(Path(tmp))

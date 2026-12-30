"""Run with the Python MCP SDK (>=1.21.1,<2; CI pins 1.30.0) and an absolute HARNESS_TEST_BINARY.

The supported range is checked before the SDK is imported, so a wrong version says so plainly.
"""
import asyncio
from datetime import timedelta
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

sys.path.insert(0, str(Path(__file__).resolve().parent))
import mcp_compat

mcp_compat.require()

from mcp import ClientSession, StdioServerParameters  # noqa: E402
from mcp.client.stdio import stdio_client  # noqa: E402


async def test(home):
    cli = home / ".local/share/harness/bin/harness"
    cli.parent.mkdir(parents=True)
    shutil.copy2(os.environ["HARNESS_TEST_BINARY"], cli)
    project = home / "test project"
    project.mkdir()
    env = dict(HOME=str(home), HARNESS_HOME=str(home / ".harness"), PATH=os.environ["PATH"])
    config = home / ".config/harness-mcp/project"
    config.parent.mkdir(parents=True)
    root = Path(__file__).resolve().parent
    server = json.loads((root / "mcp.json").read_text())["mcpServers"]["harness"]
    params = StdioServerParameters(command=server["command"], env=env,
                                   args=[a.replace("${PLUGIN_ROOT}", str(root)) for a in server["args"]])

    def run(*args):
        return subprocess.check_output([str(cli), *args], cwd=project, env=env, text=True)

    subprocess.run(["git", "init", "-q"], env=env, cwd=project, check=True)
    run("init")
    run("task", "new", "Verify handoff", "--due", "1h", "--dod", "Second session reads note")
    run("prove", "--", "true")
    tid = json.loads(run("task", "show", "--json"))["id"]
    for first in (True, False):
        async with stdio_client(params) as streams, ClientSession(*streams) as session:
            ready = await session.initialize()
            assert ready.serverInfo.version == json.loads((root / "plugin.json").read_text(encoding="utf-8"))["version"]
            assert len((await session.list_tools()).tools) == 4

            async def invoke(name, error=False, **args):
                r = await session.call_tool("harness_" + name, args, read_timeout_seconds=timedelta(seconds=60))
                assert bool(r.isError) == error, r
                return r.content[0].text

            if first:
                await invoke("resume", True)
                config.write_text(str(project) + "\n")
            assert json.loads(await invoke("resume"))["id"] == tid
            assert "E-" in await invoke("evidence")
            if first:
                await invoke("resume", True, cwd="/")
                await invoke("checkpoint", True, task_id="wrong", message="bad")
                await invoke("checkpoint", True, task_id=tid, message="bad\nheading")
                await invoke("checkpoint", task_id=tid, message="Review fixture $(touch unsafe)")
            else:
                note = await invoke("handoff")
                assert "Review fixture $(touch unsafe)" in note
                assert not (project / "unsafe").exists()
                print("PASS: two SDK sessions, real evidence, correct task and literal checkpoint")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as tmp:
        asyncio.run(test(Path(tmp)))

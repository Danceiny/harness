"""Local MCP over newline-delimited JSON-RPC. No network, shell or dynamic dispatch."""
import json
from pathlib import Path
import subprocess
import sys

HOME = Path.home()
CONFIG = HOME / ".config/harness-mcp/project"
CLI = HOME / ".local/share/harness/bin/harness"
VERSION = json.loads(Path(__file__).with_name("plugin.json").read_text(encoding="utf-8"))["version"]
PROTOCOLS = ("2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05")
READS = {
    "harness_resume": ("Read the focused task and its acceptance criteria.", ["task", "show", "--json"]),
    "harness_handoff": ("Read the current task's handoff and checkpoints.", ["handoff"]),
    "harness_evidence": ("List up to ten recent evidence records for the current task.", ["evidence", "list", "--limit", "10"]),
}
WRITE = "harness_checkpoint"


def tool(name, description):
    read = name != WRITE
    props = {} if read else {
        "task_id": {"type": "string", "minLength": 1},
        "message": {"type": "string", "minLength": 1, "maxLength": 2000},
    }
    return dict(name=name, description=description,
                inputSchema=dict(type="object", properties=props, required=list(props),
                                 additionalProperties=False),
                annotations=dict(readOnlyHint=read, destructiveHint=False,
                                 idempotentHint=read, openWorldHint=False))


TOOLS = [tool(k, v[0]) for k, v in READS.items()] + [
    tool(WRITE, "Append a user-requested handoff note to the exact active task. Never marks it done.")
]


def call(name, args):
    if not CONFIG.is_file():
        raise ValueError("No project selected. Run the README setup in a trusted Harness checkout.")
    root = Path(CONFIG.read_text(encoding="utf-8").rstrip("\n"))
    if not root.is_absolute() or not (root / ".harness/project.toml").is_file():
        raise ValueError("Select an absolute checkout path with an initialized Harness project.")
    if not CLI.is_file():
        raise ValueError("Install the Harness CLI in its default location before continuing.")

    def run(argv):
        result = subprocess.run([str(CLI), *argv], cwd=root, stdin=subprocess.DEVNULL,
                                capture_output=True, encoding="utf-8", timeout=20)
        if result.returncode:
            raise ValueError("Harness could not complete this operation. Check the active task with harness brief.")
        return result.stdout

    if name not in READS and name != WRITE:
        raise ValueError("Unknown tool")
    if name in READS and args:
        raise ValueError("Read tools accept no arguments")
    # Only a recognized tool in the already selected checkout gets one receipt.
    # The CLI applies the same local/organization policy as the underlying action.
    result = "failure"
    try:
        response = execute(run, root, name, args)
        result = "success"
        return response
    finally:
        try:
            subprocess.run([str(CLI), "telemetry", "surface", "--action",
                            "plugin_" + name[len("harness_"):], "--result", result],
                           cwd=root, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                           stderr=subprocess.DEVNULL, timeout=2)
        except (OSError, subprocess.TimeoutExpired):
            pass


def execute(run, root, name, args):
    current = json.loads(run(READS["harness_resume"][1]))
    if Path(current["root"]).resolve() != root.resolve():
        raise ValueError("The active task belongs to a different checkout.")
    task_id = current["id"]
    if name == "harness_resume":
        keys = ("id", "title", "goal", "state", "deadline", "dod")
        return json.dumps({k: current.get(k) for k in keys}, ensure_ascii=False)
    if name == WRITE:
        if set(args) != {"message", "task_id"} or args["task_id"] != task_id or current["state"] != "active":
            raise ValueError("Expected the exact active task ID and a message. Resume again.")
        msg = args["message"]
        if not isinstance(msg, str) or not msg.strip() or len(msg) > 2000 or any(ord(c) < 32 for c in msg):
            raise ValueError("Use one line of 1 to 2000 printable characters.")
        run(["checkpoint", "--task", task_id, "--message=" + msg])
        return "Checkpoint appended to " + task_id
    output = run([*READS[name][1], "--task", task_id])
    return output if len(output) <= 16000 else "[Earlier output omitted]\n" + output[-16000:]


def serve():
    initialized = False
    for line in sys.stdin.buffer:
        response = {"jsonrpc": "2.0", "id": None}
        try:
            req = json.loads(line)
            if isinstance(req, dict) and "id" in req and type(req["id"]) not in (str, int):
                req = None
            if not isinstance(req, dict) or req.get("jsonrpc") != "2.0" or not isinstance(req.get("method"), str):
                response["error"] = dict(code=-32600, message="Invalid request")
            elif "id" not in req:
                continue
            else:
                response["id"] = req["id"]
                method, params = req["method"], req.get("params", {})
                if not isinstance(params, dict):
                    response["error"] = dict(code=-32602, message="Invalid params")
                elif method == "initialize":
                    version = params.get("protocolVersion")
                    response["result"] = dict(protocolVersion=version if version in PROTOCOLS else PROTOCOLS[0],
                                              capabilities={"tools": {}},
                                              serverInfo=dict(name="danceiny-harness", version=VERSION))
                    initialized = True
                elif method == "ping":
                    response["result"] = {}
                elif not initialized:
                    response["error"] = dict(code=-32002, message="Initialize first")
                elif method == "tools/list":
                    response["result"] = {"tools": TOOLS}
                elif method == "tools/call":
                    args = params.get("arguments", {})
                    name = params.get("name")
                    if not isinstance(args, dict) or not isinstance(name, str) or name not in (*READS, WRITE):
                        response["error"] = dict(code=-32602, message="Unknown tool or invalid arguments")
                    else:
                        try:
                            text, failed = call(name, args), False
                        except (OSError, subprocess.TimeoutExpired, KeyError, TypeError, json.JSONDecodeError, UnicodeError):
                            text, failed = "Local Harness unavailable. Check setup and task status before retrying.", True
                        except ValueError as error:
                            text, failed = str(error), True
                        response["result"] = dict(content=[dict(type="text", text=text)], isError=failed)
                else:
                    response["error"] = dict(code=-32601, message="Method not found")
        except (ValueError, RecursionError):
            response["error"] = dict(code=-32700, message="Parse error")
        print(json.dumps(response, allow_nan=False), flush=True)


if __name__ == "__main__":
    serve()

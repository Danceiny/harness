"""One isolated question to a model: nothing but the text given here reaches it.

No CLAUDE.md, memory, hooks, skills, connectors or tools, and no saved session, so an arm differs from
another only in the text the experiment gives it. A temporary HARNESS_HOME keeps the real one out.
"""

import json
import os
import subprocess
import tempfile
import time

# What a parent session leaves in the environment would change the model, the effort or the login.
DROPPED = (
    "ANTHROPIC_", "CLAUDE_CODE_", "CLAUDECODE", "CLAUDE_EFFORT", "CLAUDE_PID", "CLAUDE_AGENT_SDK_", "HARNESS_",
)


def environment(scratch):
    env = {name: value for name, value in os.environ.items() if not name.startswith(DROPPED)}
    env["HARNESS_HOME"] = os.path.join(scratch, "harness-home")
    return env


def ask(system, prompt, model, schema=None, thinking=None, budget=0.25, timeout=300):
    """The answer as a dict: text, value (with a schema: the matching object), error, model, cost, tokens."""
    started = time.monotonic()
    result = {
        "text": "", "value": None, "error": "", "model": "", "cost_usd": 0.0, "input_tokens": 0, "output_tokens": 0,
    }
    command = [
        "claude", "-p", "--safe-mode", "--model", model, "--tools", "", "--strict-mcp-config",
        "--disable-slash-commands", "--no-session-persistence", "--output-format", "json",
        "--max-budget-usd", "%.2f" % budget, "--system-prompt", system,
    ]
    if schema:
        command += ["--max-turns", "3", "--json-schema", json.dumps(schema, ensure_ascii=False)]
    else:
        command += ["--max-turns", "1"]
    with tempfile.TemporaryDirectory(prefix="ctx-01-") as scratch:
        env = environment(scratch)
        if thinking is not None:
            env["MAX_THINKING_TOKENS"] = str(thinking)
        try:
            done = subprocess.run(
                command, input=prompt, cwd=scratch, env=env, capture_output=True, text=True,
                encoding="utf-8", timeout=timeout,
            )
        except subprocess.TimeoutExpired:
            result["error"] = "timeout"
            return result
    envelope = {}
    for line in done.stdout.splitlines():
        if line.startswith("{"):
            try:
                envelope = json.loads(line)
            except ValueError:
                continue
    usage = envelope.get("usage") or {}
    result["model"] = ",".join(sorted(envelope.get("modelUsage") or {}))
    result["cost_usd"] = envelope.get("total_cost_usd") or 0.0
    result["input_tokens"] = sum(
        usage.get(key) or 0
        for key in ("input_tokens", "cache_creation_input_tokens", "cache_read_input_tokens")
    )
    result["output_tokens"] = usage.get("output_tokens") or 0
    result["seconds"] = round(time.monotonic() - started, 1)
    result["text"] = envelope.get("result") or ""
    result["value"] = envelope.get("structured_output")
    if envelope.get("is_error") or not (isinstance(result["value"], dict) if schema else result["text"]):
        result["error"] = str(envelope.get("subtype") or done.stderr[-200:] or "no answer")
    return result

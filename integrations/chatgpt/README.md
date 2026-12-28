# Harness for ChatGPT desktop

[简体中文](README.zh-CN.md)

Switch agents without copying a transcript. Ask “What is still unproven on my current task?”
Then ask “Leave a handoff with the next check.” In another session, ask “What did we decide?”

## Select one trusted checkout

Requires macOS or Linux, Python 3.9+ on PATH, and the full [Harness CLI](https://github.com/Danceiny/harness/releases/tag/v0.2.6)
installed in its default location. The plugin never downloads or executes an installer.
In the root of the repository you want to share, initialize Harness if needed and select it:

```sh
harness init
mkdir -p "$HOME/.config/harness-mcp"
pwd -P > "$HOME/.config/harness-mcp/project"
harness brief
```

If there is no active task, create one in the CLI before opening the plugin.
Restart the client after selecting a project. Remove the project file to disable access.
For other MCP clients, launch Python with `-I` and the absolute path to server.py over stdio.

## Data and permissions

The server runs locally as your OS user. Tools read the current task, acceptance criteria,
recent evidence summaries and handoff, and can append a checkpoint to the active task.
Tool results are shared with the calling AI client and may contain private project text.
Only select a project you are authorized to share. The adapter has no network service or telemetry.
It does not expose shell commands, arbitrary paths, approvals or task closure.
Use the CLI to change task focus or manage authorization. One selected checkout per OS user.

The test suite uses the MCP SDK, supported in the range >=1.21.1,<2 (CI pins 1.30.0); see
[TESTING.md](TESTING.md) for the verified versions, limits and manual checks.

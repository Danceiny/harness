# Desktop integration checks

[简体中文](TESTING.zh-CN.md)

The plugin runtime (`server.py`) uses only the Python standard library (Python 3.9+, macOS or
Linux). The MCP SDK is a test dependency only.

## Supported MCP SDK range

`test_mcp.py` and SDK-based clients are supported with `mcp >=1.21.1,<2`; CI pins `mcp==1.30.0`
in `requirements-test.txt` and runs Python 3.12 on Linux. `mcp_compat.py` checks the installed
version before the SDK is imported: an unsupported or missing version prints the installed
version, the supported range, the pinned version and the install command, and exits 2.

Verified on 2026-12-25, macOS arm64, Python 3.12.15, against a built harness 0.2.9, each in a fresh
virtual environment with pip's default resolution:

- pass: 1.21.1, 1.21.2, 1.22.0, 1.23.3, 1.24.0, 1.25.0, 1.26.0, 1.27.2, 1.28.1, 1.29.0, 1.29.1
  and 1.30.0;
- fail: 1.20.0 and 1.21.0 (fresh pip resolves pydantic 2.14.4, and those `mcp` releases import
  `eval_type_backport`, which that pydantic removed), 2.0.0 and 2.4.1 (the SDK's `call_tool`
  timeout type and `isError`/`is_error` name changed; `test_mcp.py` is not adapted to 2.x), and
  older 1.x releases (no `read_timeout_seconds` or incompatible releases).

Not verified: Python 3.10 and 3.11 locally (CI uses Python 3.12), Linux locally (the `mcp` job
above runs on Linux), other 1.x releases, and 2.x.

## Run locally

From the repository root, with the Harness binary built (`target/debug/harness`):

```sh
python3 -m venv /tmp/harness-mcp-venv
/tmp/harness-mcp-venv/bin/python -m pip install -r integrations/chatgpt/requirements-test.txt
python3 integrations/chatgpt/test_mcp_version.py
HARNESS_TEST_BINARY="$PWD/target/debug/harness" /tmp/harness-mcp-venv/bin/python integrations/chatgpt/test_mcp.py
python3 integrations/chatgpt/package.py /tmp/harness-chatgpt.zip
```

`test_mcp.py` uses its own temporary directory for `HOME`, `HARNESS_HOME` and the project; it
launches the configured server twice with the official client SDK, checks the task and evidence,
and verifies the saved checkpoint. `test_mcp_version.py` needs only the standard library and
tests the supported range, the refusal message and the pinned requirement.

## Codex plugin install check (`test_install.py`)

`test_install.py` needs the `codex` CLI on PATH and no account or model. CI runs it in the
`codex plugin install (Linux)` job (`codex-plugin` in `.github/workflows/ci.yml`) with
`@openai/codex@0.177.4` installed from npm on Node 22, in a temporary home. Verified on
2026-12-25, macOS arm64: pass with `@openai/codex@0.177.4` and with the local `codex-cli 0.160.0`;
Linux was left to CI.

To run it by hand with the pinned CLI:

```sh
tmp="$(mktemp -d)"
npm install --prefix "$tmp/codex" --no-audit --no-fund --ignore-scripts @openai/codex@0.177.4
PATH="$tmp/codex/node_modules/.bin:$PATH" python3 integrations/chatgpt/test_install.py
```

The test uses its own temporary directory for `HOME`, `CODEX_HOME` and `HARNESS_HOME`; it never
reads `~/.codex` or `~/.harness`. It installs a fresh ZIP in a disposable local marketplace and
verifies that the Codex app server discovers all four tools.

For desktop directory distribution confirm [local MCP eligibility](https://developers.openai.com/plugins/deploy/desktop-only)
with OpenAI and validate the packaged workflow in the desktop client before submitting.

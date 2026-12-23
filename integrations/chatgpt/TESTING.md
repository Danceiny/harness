# Desktop integration checks

Run from this directory with a built Harness executable and Python 3.12 with the MCP SDK.
The SDK is only a test dependency. The plugin runtime uses the Python standard library.

```sh
HARNESS_TEST_BINARY="$PWD/../../target/debug/harness" uv run --with mcp==1.30.0 python test_mcp.py
python3 package.py /tmp/harness-chatgpt.zip
```

The test uses isolated home and project directories. It launches the configured server twice
with the official client SDK, checks the task and evidence, and verifies the saved checkpoint.
For desktop directory distribution confirm [local MCP eligibility](https://developers.openai.com/plugins/deploy/desktop-only)
with OpenAI and validate the packaged workflow in the desktop client before submitting.

With Codex CLI 0.177.4, run `python3 test_install.py` to install a fresh ZIP in a disposable
local marketplace and verify that the app server actually discovers all four tools.

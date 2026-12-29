# 桌面集成检查

[English](TESTING.md)

插件运行时（`server.py`）只用 Python 标准库（Python 3.9 及以上，macOS 或 Linux）。只有测试依赖 MCP SDK。

## 支持的 MCP SDK 版本范围

`test_mcp.py` 和基于 SDK 的客户端支持 `mcp >=1.21.1,<2`。CI 在 `requirements-test.txt` 中固定使用 `mcp==1.30.0`，运行环境为 Linux 和 Python 3.12。
`mcp_compat.py` 在导入 SDK 前检查已安装的版本。如果版本不受支持或未安装，它会输出当前安装版本、支持范围、固定版本和安装命令，并以状态码 2 退出。

2026-12-25 在 macOS arm64、Python 3.12.15 上使用已构建的 harness 0.2.9 验证。每个版本都使用全新的虚拟环境，由 pip 按默认方式解析依赖。

- 通过的版本有 1.21.1、1.21.2、1.22.0、1.23.3、1.24.0、1.25.0、1.26.0、1.27.2、1.28.1、1.29.0、1.29.1 和 1.30.0。
- 失败的版本包括 1.20.0 和 1.21.0（全新环境下 pip 选用 pydantic 2.14.4，该版本已移除这两个 `mcp` 版本要导入的 `eval_type_backport`）、2.0.0 和 2.4.1（SDK 更改了 `call_tool` 的超时类型及 `isError`/`is_error` 的命名，`test_mcp.py` 尚未适配 2.x），以及更早的 1.x 版本（缺少 `read_timeout_seconds` 或存在版本不兼容）。

本地未验证 Python 3.10 和 3.11（CI 使用 Python 3.12），也未在本地验证 Linux（上述 `mcp` 作业在 Linux 上运行）。其余 1.x 和 2.x 版本未经验证。

## 本地运行

构建好 Harness 二进制文件（`target/debug/harness`）后，在仓库根目录运行以下命令。

```sh
python3 -m venv /tmp/harness-mcp-venv
/tmp/harness-mcp-venv/bin/python -m pip install -r integrations/chatgpt/requirements-test.txt
python3 integrations/chatgpt/test_mcp_version.py
HARNESS_TEST_BINARY="$PWD/target/debug/harness" /tmp/harness-mcp-venv/bin/python integrations/chatgpt/test_mcp.py
python3 integrations/chatgpt/package.py /tmp/harness-chatgpt.zip
```

`test_mcp.py` 为 `HOME`、`HARNESS_HOME` 和项目使用独立的临时目录。它通过官方客户端 SDK 两次启动配置好的服务器，检查任务和证据，并验证保存的检查点。
`test_mcp_version.py` 只需要标准库，用来测试支持范围、拒绝提示和固定版本要求。

## Codex 插件安装检查（`test_install.py`）

`test_install.py` 要求 PATH 中能找到 `codex` CLI，无需账号或模型。CI 的 `codex plugin install (Linux)` 作业（`.github/workflows/ci.yml` 中的 `codex-plugin`）在 Node 22 上通过 npm 安装 `@openai/codex@0.177.4`，并使用临时主目录运行测试。
2026-12-25 在 macOS arm64 上验证时，`@openai/codex@0.177.4` 和本机的 `codex-cli 0.160.0` 均通过。Linux 交由 CI 验证。

手动使用固定版本的 CLI 运行测试时，执行以下命令。

```sh
tmp="$(mktemp -d)"
npm install --prefix "$tmp/codex" --no-audit --no-fund --ignore-scripts @openai/codex@0.177.4
PATH="$tmp/codex/node_modules/.bin:$PATH" python3 integrations/chatgpt/test_install.py
```

测试为 `HOME`、`CODEX_HOME` 和 `HARNESS_HOME` 使用独立的临时目录，不会读取 `~/.codex` 或 `~/.harness`。它将新打包的 ZIP 安装到临时本地插件市场，并验证 Codex 应用服务器能否发现全部四个工具。

如需通过桌面插件目录分发，请在提交前向 OpenAI 确认[本地 MCP 的准入条件](https://developers.openai.com/plugins/deploy/desktop-only)，并在桌面客户端中验证打包后的工作流程。

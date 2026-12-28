# Tutorial: connect an assistant

Let Claude, ChatGPT, Codex, Gemini, Cursor or VS Code use your cluster through the [MCP server](https://github.com/synapseclouddev/synapse-mcp).

> A connected assistant can run any command on your machines, without a sandbox. Keep the approval of tool calls on and read each command before you allow it. Logs and results can hold text that tries to instruct the assistant.

## Claude on the web, Desktop and mobile (nothing to install)

This works with clusters on [app.synapsecloud.dev](https://app.synapsecloud.dev) that have a machine connected.

1. Open [claude.ai/customize/connectors](https://claude.ai/customize/connectors).
2. Choose **+**, then **Add custom connector**.
3. Name it `Synapse`, address `https://mcp.synapsecloud.dev/mcp`. Leave the client ID and secret empty.
4. Choose **Add**, then **Connect**. Sign in to the dashboard, check the account and choose **Continue**.
5. In a conversation, turn the connector on and ask "list my Synapse machines".

Access ends after 7 days: connect again. On Team and Enterprise plans an owner adds the connector first.

## Everything else: sign in once

Install [uv](https://docs.astral.sh/uv/), then:

```bash
uvx synapsecloud-mcp login
```

For a server of your own, add its address and `--token` to paste the admin token:

```bash
uvx synapsecloud-mcp login http://127.0.0.1:7878 --token
```

The package is `synapsecloud-mcp`. `synapse-mcp` on PyPI is an unrelated project: do not give it your token.

## Claude Code

```bash
claude mcp add --scope user --transport stdio synapse -- uvx synapsecloud-mcp
```

## Claude Desktop, Cursor, Gemini CLI

Add to the configuration file of the client:

```json
{
  "mcpServers": {
    "synapse": { "command": "uvx", "args": ["synapsecloud-mcp"] }
  }
}
```

| Client | File |
|---|---|
| Claude Desktop | macOS `~/Library/Application Support/Claude/claude_desktop_config.json`, Windows `%APPDATA%\Claude\claude_desktop_config.json`, Linux `~/.config/Claude/claude_desktop_config.json` |
| Cursor | `~/.cursor/mcp.json` |
| Gemini CLI | `~/.gemini/settings.json`. Keep `trust` as `false` |

Restart the client.

## Codex CLI

Add to `~/.codex/config.toml`:

```toml
[mcp_servers.synapse]
command = "uvx"
args = ["synapsecloud-mcp"]
env_vars = ["SYNAPSE_URL", "SYNAPSE_TOKEN"]
default_tools_approval_mode = "writes"
```

## VS Code

Create `.mcp.json` at the root of the workspace:

```json
{
  "mcpServers": {
    "synapse": { "type": "stdio", "command": "uvx", "args": ["synapsecloud-mcp"] }
  }
}
```

## ChatGPT

ChatGPT connects only to remote servers and cannot send a fixed token. Use the Secure MCP Tunnel of OpenAI, as in the [ChatGPT guide](https://github.com/synapseclouddev/synapse-mcp/blob/main/docs/setup.md#chatgpt). Never publish the server without authentication.

## Check the connection

Ask "list my Synapse nodes". Then "run `uname -a` on a Linux machine".

## The tools

The names are `object_action`. The hosted server has all of them except `tasks_save` and `jobs_save`.

| Area | Tools |
|---|---|
| Send work | `jobs_run`, `jobs_test`, `jobs_wasm`, `workflows_run`, `workflows_import` |
| Follow work | `jobs_list`, `jobs_get`, `jobs_results`, `tasks_get`, `tasks_log`, `tasks_output`, `tasks_save`, `jobs_save`, `workflows_list`, `workflows_get` |
| Stop work | `jobs_cancel`, `workflows_cancel` |
| Machines and cluster | `nodes_list`, `nodes_add`, `nodes_drain`, `nodes_resume`, `nodes_install`, `nodes_revoke`, `cluster_get` |

To send a local folder, set `SYNAPSE_MCP_PROJECTS`; to limit what one assistant may use, create a [key of an application](cli-reference.md#synapse-key). Both are described in the [synapse-mcp README](https://github.com/synapseclouddev/synapse-mcp#readme).

# 1-prompt setup for phone-cli

Paste the prompt below into Claude Code, Codex, Cursor, Gemini CLI, OpenClaw, Hermes, or Pi to install `phone-cli`, register its skill, and connect a real or virtual Apple or Android device.

## Universal setup prompt

```text
Install phone-cli (`npm install -g phone-cli`, or run each command below with `npx -y phone-cli`), register the skill (`phone skill install`, or `phone skill install --agent <claude|codex|cursor|gemini|openclaw|hermes|pi> --scope user`, or `phone skill install --dir <client-skills-dir>`), run `phone doctor`, and walk me through connecting my iPhone, Android, TV, watch, or local vphone-cli 3.x device using https://github.com/lusor-ai/phone-cli/blob/main/skills/phone/onboarding.md and https://github.com/lusor-ai/phone-cli/blob/main/skills/phone/install.md.
```

Running `phone skill install` with no `--agent` flag auto-detects installed local agent directories (`.claude`, `.codex`, `.cursor`, `.gemini`, `.openclaw`, `.hermes`, `.pi/agent` or `.pi`, and `.agents`) and installs the full 4-file skill bundle into all of them in one command. Local control requires zero LLM API keys and zero Lusor account. To run device commands on hosted Lusor Cloud iPhones or Cloud Androids, export `LUSOR_API_KEY` from `https://app.lusor.ai` and pass `--cloud`. In `--cloud` mode, `phone --cloud browser ws` (alias `phone --cloud cdp ws`) supports only `ws` with `--device <id>` (returning the Cloud CDP WebSocket URL), not `tabs`, `eval`, `url`, or `call`.

## Quick setup by agent

### Claude Code

Register the skill and local stdio MCP server:

```bash
npm install -g phone-cli
phone skill install --agent claude --scope user
claude mcp add phone -- phone mcp
```

For Lusor Cloud Phones (`--cloud`), export `LUSOR_API_KEY` and register the cloud server:

```bash
export LUSOR_API_KEY="lusor_..."
claude mcp add phone-cloud -- phone mcp --cloud
```

Or add `.mcp.json` to your project:

```json
{
  "mcpServers": {
    "phone": {
      "command": "phone",
      "args": ["mcp"]
    }
  }
}
```

### Codex

Register the skill and local stdio MCP server:

```bash
npm install -g phone-cli
phone skill install --agent codex --scope user
codex mcp add phone -- phone mcp
```

For Lusor Cloud Phones (`--cloud`):

```bash
export LUSOR_API_KEY="lusor_..."
codex mcp add phone-cloud -- phone mcp --cloud
```

Or add the entry to `~/.codex/config.toml`:

```toml
[mcp_servers.phone]
command = "phone"
args = ["mcp"]
```

To target Lusor Cloud in `~/.codex/config.toml`, change `args` to `["mcp", "--cloud"]` with `LUSOR_API_KEY` set in your environment.

### Cursor

Register the skill:

```bash
npm install -g phone-cli
phone skill install --agent cursor --scope user
```

Add the local stdio MCP server to `~/.cursor/mcp.json` (all projects) or `.cursor/mcp.json` (one project):

```json
{
  "mcpServers": {
    "phone": {
      "command": "phone",
      "args": ["mcp"]
    }
  }
}
```

For Lusor Cloud Phones, change `"args"` to `["mcp", "--cloud"]` and ensure `LUSOR_API_KEY` is exported in the environment that launches Cursor.

### Gemini CLI

Register the skill:

```bash
npm install -g phone-cli
phone skill install --agent gemini --scope user
```

Add the local stdio MCP server to `~/.gemini/settings.json`:

```json
{
  "mcpServers": {
    "phone": {
      "command": "phone",
      "args": ["mcp"]
    }
  }
}
```

For Lusor Cloud Phones, change `"args"` to `["mcp", "--cloud"]` and export `LUSOR_API_KEY`.

### OpenClaw

Register the skill:

```bash
npm install -g phone-cli
phone skill install --agent openclaw --scope user
```

Add the local stdio MCP server under `mcp.servers` in `openclaw.json` (or load the bundled `integrations/openclaw/plugin.json` together with its sibling `integrations/openclaw/mcp.json`):

```json
{
  "mcp": {
    "servers": {
      "phone": {
        "command": "phone",
        "args": ["mcp"]
      }
    }
  }
}
```

For Lusor Cloud Phones, change `"args"` to `["mcp", "--cloud"]` and set `LUSOR_API_KEY` in the OpenClaw process environment.

### Hermes

Register the skill:

```bash
npm install -g phone-cli
phone skill install --agent hermes --scope user
```

Add the local stdio MCP server to `~/.hermes/config.yaml` with `trust: untrusted`. Setting `trust: untrusted` makes Hermes prompt for approval on read tools as well as mutating write actions, and approval-off modes can bypass it:

```yaml
mcp_servers:
  phone:
    command: "phone"
    args: ["mcp"]
    trust: untrusted
```

For Lusor Cloud Phones, change `args` to `["mcp", "--cloud"]` and set `LUSOR_API_KEY` in your shell environment. You can also install the bundled `integrations/hermes/plugin.json` and `integrations/hermes/mcp.json` files directly.

### Pi

Install the `phone-cli` binary and the native zero-dependency Pi package (recommended):

```bash
npm install -g phone-cli
pi install npm:pi-phone-cli
```

`pi-phone-cli` installs the native Pi extension (18 flat `phone_*` tools and `/phone [devices|doctor|snapshot|read]`) together with the bundled `SKILL.md`.

Or, if you prefer to install only the skill and wire stdio MCP manually:

```bash
npm install -g phone-cli
phone skill install --agent pi --scope user
```

Add the local stdio MCP server to `~/.pi/agent/mcp.json`:

```json
{
  "mcpServers": {
    "phone": {
      "command": "phone",
      "args": ["mcp"]
    }
  }
}
```

For Lusor Cloud Phones, change `"args"` to `["mcp", "--cloud"]` (or pass `cloud: true` in `pi-phone-cli`) and export `LUSOR_API_KEY`. You can also pair `phone-cli` and `pi-phone-cli` with `@lusor/pi-phone-use` (`pi install npm:@lusor/pi-phone-use`) when you want hosted Lusor account tools alongside the flat `phone` CLI.

# phone-cli MCP server configuration

`phone mcp` runs a stdio JSON-RPC 2.0 MCP server that exposes 11 tools: `phone_devices`, `phone_doctor`, `phone_snapshot`, `phone_tap`, `phone_type`, `phone_swipe`, `phone_scroll`, `phone_press`, `phone_open`, `phone_screenshot`, and `phone_cdp`.

Local mode (`phone mcp`) requires zero LLM API keys and zero Lusor account. It connects to iPhones (native zero-Xcode iOS 27+ built directly into the single `phone` binary over USB, Wi-Fi, or Tailscale, with optional `PHONE_IOS_DRIVER_BIN` override, or WebDriverAgent over an isolated tunnel, `iproxy`, or iOS Simulator via `--wda-url`) and Android phones (USB `adb`, Wireless Debugging over Wi-Fi, or Android Emulators).

Cloud mode (`phone mcp --cloud`) runs those tools on hosted Lusor Cloud iPhones and Cloud Androids. In `--cloud` mode, `phone_cdp` (and `phone --cloud cdp`) supports only `ws` with `--device <id>` (returning the Cloud CDP WebSocket URL), not `tabs`, `eval`, or `url`. Export `LUSOR_API_KEY` from `https://app.lusor.ai` in the process environment instead of placing raw keys inside config files.

## Exposed MCP tools

- `phone_devices`: List attached local devices or Lusor Cloud devices.
- `phone_doctor`: Run environment and device connection diagnostics.
- `phone_snapshot`: Read the current accessibility tree with monotonic `seq` and `e0..eN` refs.
- `phone_tap`: Tap a snapshot ref, coordinates, or 0-based declarative selector.
- `phone_type`: Type text into the focused field or a targeted element.
- `phone_swipe`: Swipe by coordinates or direction.
- `phone_scroll`: Scroll by direction with an optional screen-fraction amount (`0.05..0.95`, default `0.6`).
- `phone_press`: Press a hardware or navigation key.
- `phone_open`: Open an app identifier, app name, or URL.
- `phone_screenshot`: Capture a PNG screenshot (path or base64).
- `phone_cdp`: Inspect mobile browser tabs or WebViews over CDP (local supports `tabs`, `ws`, `eval`, and `url`; `--cloud` supports only `ws` with `--device <id>`).

## Prerequisites

```bash
npm install -g phone-cli
phone --version
phone doctor
```

## Bundled config files

- `mcp.json`: Local zero-account stdio server (`phone mcp`).
- `mcp-cloud.json`: Hosted Lusor Cloud stdio server (`phone mcp --cloud`).

## Client configurations

### Claude Code

Register from the CLI:

```bash
# Local (no account)
claude mcp add phone -- phone mcp

# Lusor Cloud (requires LUSOR_API_KEY in environment)
claude mcp add phone-cloud -- phone mcp --cloud
```

Or copy `mcp.json` (or `mcp-cloud.json`) to `.mcp.json` at your project root. Pair with `phone skill install --agent claude`.

### Codex

Register from the CLI:

```bash
# Local (no account)
codex mcp add phone -- phone mcp

# Lusor Cloud (requires LUSOR_API_KEY in environment)
codex mcp add phone-cloud -- phone mcp --cloud
```

Or add the TOML entry to `~/.codex/config.toml`:

```toml
[mcp_servers.phone]
command = "phone"
args = ["mcp"]
```

For Lusor Cloud in `~/.codex/config.toml`:

```toml
[mcp_servers.phone]
command = "phone"
args = ["mcp", "--cloud"]
```

If your Codex tooling reads JSON MCP configs directly, copy `mcp.json` or `mcp-cloud.json`. Pair with `phone skill install --agent codex`.

### Cursor

Add `mcp.json` (or `mcp-cloud.json`) contents to `~/.cursor/mcp.json` (all projects) or `.cursor/mcp.json` (one project):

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

Pair with `phone skill install --agent cursor`.

### OpenClaw

Add the stdio server under `mcp.servers` in `openclaw.json`:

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

For Lusor Cloud, set `"args"` to `["mcp", "--cloud"]` and provide `LUSOR_API_KEY` in the OpenClaw process environment. Pair with `phone skill install --agent openclaw`.

### Hermes

Add the stdio server to `~/.hermes/config.yaml` with `trust: untrusted`. Setting `trust: untrusted` makes Hermes prompt for approval on read tools as well as mutating write actions, and approval-off modes can bypass it:

```yaml
mcp_servers:
  phone:
    command: "phone"
    args: ["mcp"]
    trust: untrusted
```

For Lusor Cloud, set `args` to `["mcp", "--cloud"]` and export `LUSOR_API_KEY`. You can also use `../hermes/plugin.json` and `../hermes/mcp.json`. Pair with `phone skill install --agent hermes`.

### Pi

Add `mcp.json` (or `mcp-cloud.json`) contents to `~/.pi/agent/mcp.json`:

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

Pair with `phone skill install --agent pi`.

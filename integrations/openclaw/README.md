# phone-cli for OpenClaw

Connect OpenClaw to real iPhones (iOS 27+ over USB, Wi-Fi, or Tailscale with zero Xcode) and Android phones (USB `adb`, Wireless Debugging over Wi-Fi, or Android Emulators) through the bundled skill and local stdio `phone mcp` server.

## Install the CLI and skill

```bash
npm install -g phone-cli
phone skill install --agent openclaw --scope user
phone doctor
```

Pass `--scope project` instead of `--scope user` to install the skill only in the current project.

## Wire local stdio MCP

This directory ships an Agent Plugins 1.0.0 bundle with `plugin.json` and a sibling `mcp.json` running `npx -y phone-cli mcp` over stdio. OpenClaw Agent Plugins bundles read MCP servers from sibling `mcp.json` and ignore inline `mcpServers` in `plugin.json`, so keep both files together when loading the bundle.

To configure `openclaw.json` manually instead, add the `phone` server under `mcp.servers` (using `npx -y phone-cli mcp`, or `"command": "phone", "args": ["mcp"]` after a global install):

```json
{
  "mcp": {
    "servers": {
      "phone": {
        "command": "npx",
        "args": ["-y", "phone-cli", "mcp"]
      }
    }
  }
}
```

Local mode requires zero LLM API keys and zero Lusor account. `phone mcp` exposes 11 tools: `phone_devices`, `phone_doctor`, `phone_snapshot`, `phone_tap`, `phone_type`, `phone_swipe`, `phone_scroll`, `phone_press`, `phone_open`, `phone_screenshot`, and `phone_cdp`.

## Optional Lusor Cloud Phone mode

To run the MCP tools on hosted Lusor Cloud iPhones or Cloud Androids, export `LUSOR_API_KEY` from `https://app.lusor.ai` in the OpenClaw process environment and update `args`. In `--cloud` mode, `phone_cdp` (and `phone --cloud cdp`) supports only `ws` with `--device <id>` (returning the Cloud CDP WebSocket URL), not `tabs`, `eval`, or `url`:

```json
{
  "mcp": {
    "servers": {
      "phone": {
        "command": "npx",
        "args": ["-y", "phone-cli", "mcp", "--cloud"]
      }
    }
  }
}
```

## Verify the connection

Run a quick check before starting an OpenClaw session:

```bash
phone devices
phone snapshot
```

Confirm that `phone snapshot` prints a monotonic `seq` number and `e0..eN` element refs.

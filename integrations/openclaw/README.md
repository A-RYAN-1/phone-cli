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

Add the `phone` server under `mcp.servers` in `openclaw.json` (or load `plugin.json` from this directory):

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

Local mode requires zero LLM API keys and zero Lusor account. `phone mcp` exposes 11 tools: `phone_devices`, `phone_doctor`, `phone_snapshot`, `phone_tap`, `phone_type`, `phone_swipe`, `phone_scroll`, `phone_press`, `phone_open`, `phone_screenshot`, and `phone_cdp`.

## Optional Lusor Cloud Phone mode

To run the MCP tools on hosted Lusor Cloud iPhones or Cloud Androids, export `LUSOR_API_KEY` from `https://app.lusor.ai` in the OpenClaw process environment and update `args`. In `--cloud` mode, `phone_cdp` (and `phone --cloud cdp`) supports only `ws` with `--device <id>` (returning the Cloud CDP WebSocket URL), not `tabs`, `eval`, or `url`:

```json
{
  "mcp": {
    "servers": {
      "phone": {
        "command": "phone",
        "args": ["mcp", "--cloud"]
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

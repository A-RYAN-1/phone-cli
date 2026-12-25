# phone-cli for Pi

Connect Pi to real iPhones (iOS 27+ over USB, Wi-Fi, or Tailscale with zero Xcode) and Android phones (USB `adb`, Wireless Debugging over Wi-Fi, or Android Emulators) using the bundled skill and local stdio `phone mcp` server.

## Install the CLI and skill

```bash
npm install -g phone-cli
phone skill install --agent pi --scope user
phone doctor
```

Pass `--scope project` instead of `--scope user` to scope the skill to a single repository.

## Wire local stdio MCP

Add the `phone` server to `~/.pi/agent/mcp.json`:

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

Local mode requires zero LLM API keys and zero Lusor account. `phone mcp` exposes 11 tools: `phone_devices`, `phone_doctor`, `phone_snapshot`, `phone_tap`, `phone_type`, `phone_swipe`, `phone_scroll`, `phone_press`, `phone_open`, `phone_screenshot`, and `phone_cdp`.

## Optional Lusor Cloud Phone mode

To drive hosted Lusor Cloud iPhones or Cloud Androids with the flat commands and MCP tools, export `LUSOR_API_KEY` from `https://app.lusor.ai` and pass `--cloud`. In `--cloud` mode, `phone_cdp` (and `phone --cloud cdp`) supports only `ws` with `--device <id>` (returning the Cloud CDP WebSocket URL), not `tabs`, `eval`, or `url`:

```json
{
  "mcpServers": {
    "phone": {
      "command": "phone",
      "args": ["mcp", "--cloud"]
    }
  }
}
```

## Optional pairing with @lusor/pi-phone-use

`phone-cli` handles direct, zero-account local phone control and `--cloud` device commands. If you also want Pi tools for Lusor Cloud account management and hosted phone workflows in the same session, install `@lusor/pi-phone-use`:

```bash
pi install npm:@lusor/pi-phone-use
```

Both packages can stay installed together without conflict.

## Verify the connection

```bash
phone devices
phone snapshot
```

Confirm that `phone snapshot` prints a monotonic `seq` number and `e0..eN` element refs.

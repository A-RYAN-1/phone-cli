# phone-cli for Pi

Connect Pi to real iPhones (iOS 27+ over USB, Wi-Fi, or Tailscale with zero Xcode), pre-iOS 27 iPhones and Xcode Simulators (`phone wda`), local `vphone-cli` 3.x VMs, and Android devices (USB `adb`, Wireless Debugging over Wi-Fi, or Android Emulators).

## Install the native Pi package (recommended)

Install the `phone-cli` binary and the zero-dependency `pi-phone-cli` Pi package:

```bash
npm install -g phone-cli
pi install npm:pi-phone-cli
phone doctor
```

`pi-phone-cli` registers 18 flat `phone_*` tools directly in Pi (`phone_devices`, `phone_doctor`, `phone_snapshot`, `phone_read`, `phone_tap`, `phone_type`, `phone_swipe`, `phone_scroll`, `phone_press`, `phone_open`, `phone_screenshot`, `phone_browser`, `phone_cdp`, `phone_map`, `phone_walk`, `phone_wda`, `phone_record`, and `phone_watch`), the `/phone [devices|doctor|snapshot|read]` command, and the bundled `SKILL.md` with zero runtime dependencies and no Lusor account required.

## Alternative: install only the skill and manual stdio MCP

If you prefer not to install the Pi extension package, install the skill directly and register `phone mcp` manually:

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

Local mode requires zero LLM API keys and zero Lusor account. `phone mcp` exposes 16 tool names (15 listed in `tools/list` plus the backwards-compatible `phone_cdp` alias): `phone_devices`, `phone_doctor`, `phone_snapshot`, `phone_read`, `phone_tap`, `phone_type`, `phone_swipe`, `phone_scroll`, `phone_press`, `phone_open`, `phone_screenshot`, `phone_browser`, `phone_cdp`, `phone_map_show`, `phone_map_route`, and `phone_map_validate`.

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

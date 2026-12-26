# phone-cli for Roo Code

Connect Roo Code to real iPhones (iOS 27+ over USB, Wi-Fi, or Tailscale with zero Xcode; `--wda-url` remains available for older iOS versions or iOS Simulator) and Android phones (USB `adb`, Wireless Debugging over Wi-Fi, or Android Emulators) through direct local stdio configuration for `phone mcp`.

Local mode requires zero Lusor account and zero LLM API key. This integration uses local JSON files directly and does not depend on any external marketplace or hub.

## Install options

Zero-install mode runs directly through `npx -y phone-cli mcp` with no global install required. The bundled `mcp.json` and `mcp-cloud.json` files use `npx -y phone-cli mcp` by default.

Global install puts the `phone` binary (and `phone-cli` alias) on your `PATH` for faster startup:

```bash
npm install -g phone-cli
phone --version
phone doctor
```

If you install globally, replace `"command": "npx"` and `"args": ["-y", "phone-cli", "mcp"]` with `"command": "phone"` and `"args": ["mcp"]` in `.roo/mcp.json`.

## Exposed MCP tools

`phone mcp` runs a stdio JSON-RPC 2.0 MCP server with 11 tools:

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

## Local stdio MCP setup

Copy `mcp.json` to `.roo/mcp.json` at your project root (or open the Roo Code MCP settings panel and select Edit Project MCP). To make `phone` available across all workspaces instead, select Edit Global MCP to edit `mcp_settings.json`. When both define `phone`, the project `.roo/mcp.json` entry takes precedence.

```json
{
  "mcpServers": {
    "phone": {
      "command": "npx",
      "args": ["-y", "phone-cli", "mcp"],
      "disabled": false,
      "alwaysAllow": []
    }
  }
}
```

With a global `npm install -g phone-cli` install:

```json
{
  "mcpServers": {
    "phone": {
      "command": "phone",
      "args": ["mcp"],
      "disabled": false,
      "alwaysAllow": []
    }
  }
}
```

Keep `alwaysAllow` empty until you choose which read-only tools (such as `phone_devices`, `phone_doctor`, or `phone_snapshot`) can run without approval prompts.

## Optional Lusor Cloud Phone mode

To run the MCP tools on hosted Lusor Cloud iPhones or Cloud Androids, export `LUSOR_API_KEY` from `https://app.lusor.ai` in the editor process environment instead of placing raw keys inside `.roo/mcp.json`, then copy `mcp-cloud.json` to `.roo/mcp.json`:

```json
{
  "mcpServers": {
    "phone": {
      "command": "npx",
      "args": ["-y", "phone-cli", "mcp", "--cloud"],
      "disabled": false,
      "alwaysAllow": []
    }
  }
}
```

In `--cloud` mode, `phone_cdp` (and `phone --cloud cdp`) supports only `ws` with `--device <id>` (returning the Cloud CDP WebSocket URL), not `tabs`, `eval`, or `url`.

## Verify the connection

Run read-only checks before starting a Roo Code task:

```bash
npx -y phone-cli devices
npx -y phone-cli snapshot
```

With a global install, run `phone devices` and `phone snapshot`. Confirm that `snapshot` prints a monotonic `seq` number and `e0..eN` element refs.

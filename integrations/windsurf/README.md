# phone-cli for Windsurf

Connect Windsurf Cascade to real iPhones (iOS 27+ over USB, Wi-Fi, or Tailscale with zero Xcode; `--wda-url` remains available for older iOS versions or iOS Simulator) and Android phones (USB `adb`, Wireless Debugging over Wi-Fi, or Android Emulators) through the stdio `phone mcp` server.

Local mode requires zero Lusor account and zero LLM API key.

## Install options

Zero-install mode runs directly through `npx -y phone-cli mcp` with no global install required. The bundled `mcp.json` and `mcp-cloud.json` files use `npx -y phone-cli mcp` by default.

Global install puts the `phone` binary (and `phone-cli` alias) on your `PATH` for faster startup:

```bash
npm install -g phone-cli
phone --version
phone doctor
```

If you install globally, replace `"command": "npx"` and `"args": ["-y", "phone-cli", "mcp"]` with `"command": "phone"` and `"args": ["mcp"]` in your Windsurf MCP config file.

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

Open the MCP config file from Cascade using **Open MCP config file** (or **View Raw Config**). Current Windsurf Cascade and Devin Desktop builds use `~/.config/devin/mcp_config.json` (or project `.devin/mcp_config.json`); legacy Windsurf builds use `~/.codeium/windsurf/mcp_config.json`. Merge `mcp.json` into that file:

```json
{
  "mcpServers": {
    "phone": {
      "command": "npx",
      "args": ["-y", "phone-cli", "mcp"]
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
      "args": ["mcp"]
    }
  }
}
```

Refresh MCP servers in Windsurf after saving your MCP config file.

## Optional Lusor Cloud Phone mode

To run the MCP tools on hosted Lusor Cloud iPhones or Cloud Androids, export `LUSOR_API_KEY` from `https://app.lusor.ai` in your shell environment before launching Windsurf and merge `mcp-cloud.json` into your Windsurf MCP config file (`~/.config/devin/mcp_config.json` on current builds, or `~/.codeium/windsurf/mcp_config.json` on legacy builds). Windsurf interpolates `${env:LUSOR_API_KEY}` from the host environment so no raw key is stored in JSON:

```json
{
  "mcpServers": {
    "phone": {
      "command": "npx",
      "args": ["-y", "phone-cli", "mcp", "--cloud"],
      "env": {
        "LUSOR_API_KEY": "${env:LUSOR_API_KEY}"
      }
    }
  }
}
```

In `--cloud` mode, `phone_cdp` (and `phone --cloud cdp`) supports only `ws` with `--device <id>` (returning the Cloud CDP WebSocket URL), not `tabs`, `eval`, or `url`.

## Verify the connection

Run read-only checks before starting a Cascade session:

```bash
npx -y phone-cli devices
npx -y phone-cli snapshot
```

With a global install, run `phone devices` and `phone snapshot`. Confirm that `snapshot` prints a monotonic `seq` number and `e0..eN` element refs.

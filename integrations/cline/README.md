# phone-cli for Cline

Connect Cline to real iPhones (iOS 27+ over USB, Wi-Fi, or Tailscale with zero Xcode; `--wda-url` remains available for older iOS versions or iOS Simulator) and Android phones (USB `adb`, Wireless Debugging over Wi-Fi, or Android Emulators) through the stdio `phone mcp` server.

Local mode requires zero Lusor account and zero LLM API key.

## Install options

Zero-install mode runs directly through `npx -y phone-cli mcp` with no global install required. The bundled `mcp.json` and `mcp-cloud.json` files use `npx -y phone-cli mcp` by default.

Global install puts the `phone` binary (and `phone-cli` alias) on your `PATH` for faster startup:

```bash
npm install -g phone-cli
phone --version
phone doctor
```

If you install globally, replace `"command": "npx"` and `"args": ["-y", "phone-cli", "mcp"]` with `"command": "phone"` and `"args": ["mcp"]` in `cline_mcp_settings.json`.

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

In the Cline IDE extension, open the Cline panel, select the MCP Servers icon, open the Configure tab, and select Configure MCP Servers to open `cline_mcp_settings.json`. For the Cline CLI, edit `~/.cline/data/settings/cline_mcp_settings.json` (or the path set in `CLINE_MCP_SETTINGS_PATH`).

Merge `mcp.json` into `cline_mcp_settings.json`:

```json
{
  "mcpServers": {
    "phone": {
      "command": "npx",
      "args": ["-y", "phone-cli", "mcp"],
      "disabled": false,
      "autoApprove": []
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
      "autoApprove": []
    }
  }
}
```

Keep `autoApprove` empty until you decide which read-only tools (such as `phone_devices`, `phone_doctor`, or `phone_snapshot`) you want Cline to run without prompting.

## Optional Lusor Cloud Phone mode

To run the MCP tools on hosted Lusor Cloud iPhones or Cloud Androids, export `LUSOR_API_KEY` from `https://app.lusor.ai` in the editor or CLI process environment instead of placing raw keys inside `cline_mcp_settings.json`, then merge `mcp-cloud.json`:

```json
{
  "mcpServers": {
    "phone": {
      "command": "npx",
      "args": ["-y", "phone-cli", "mcp", "--cloud"],
      "disabled": false,
      "autoApprove": []
    }
  }
}
```

In `--cloud` mode, `phone_cdp` (and `phone --cloud cdp`) supports only `ws` with `--device <id>` (returning the Cloud CDP WebSocket URL), not `tabs`, `eval`, or `url`.

## Verify the connection

Run read-only checks before starting a Cline task:

```bash
npx -y phone-cli devices
npx -y phone-cli snapshot
```

With a global install, run `phone devices` and `phone snapshot`. Confirm that `snapshot` prints a monotonic `seq` number and `e0..eN` element refs.

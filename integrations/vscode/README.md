# phone-cli for VS Code and GitHub Copilot

Connect VS Code and GitHub Copilot to real iPhones (iOS 27+ over USB, Wi-Fi, or Tailscale with zero Xcode; `--wda-url` remains available for older iOS versions or iOS Simulator) and Android phones (USB `adb`, Wireless Debugging over Wi-Fi, or Android Emulators) through the stdio `phone mcp` server.

Local mode requires zero Lusor account and zero LLM API key.

## Install options

Zero-install mode runs directly through `npx -y phone-cli mcp` with no global install required. The bundled `mcp.json` and `mcp-cloud.json` files use `npx -y phone-cli mcp` by default.

Global install puts the `phone` binary (and `phone-cli` alias) on your `PATH` for faster startup:

```bash
npm install -g phone-cli
phone --version
phone doctor
```

If you install globally, replace `"command": "npx"` and `"args": ["-y", "phone-cli", "mcp"]` with `"command": "phone"` and `"args": ["mcp"]` in `.vscode/mcp.json`.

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

Copy `mcp.json` to `.vscode/mcp.json` in your workspace (or merge the `phone` entry into your VS Code user-profile `mcp.json`):

```json
{
  "servers": {
    "phone": {
      "type": "stdio",
      "command": "npx",
      "args": ["-y", "phone-cli", "mcp"]
    }
  }
}
```

With a global `npm install -g phone-cli` install:

```json
{
  "servers": {
    "phone": {
      "type": "stdio",
      "command": "phone",
      "args": ["mcp"]
    }
  }
}
```

You can also add the server to your VS Code user profile from a terminal:

```bash
code --add-mcp '{"name":"phone","type":"stdio","command":"npx","args":["-y","phone-cli","mcp"]}'
```

## Optional Lusor Cloud Phone mode

To run the MCP tools on hosted Lusor Cloud iPhones or Cloud Androids, copy `mcp-cloud.json` to `.vscode/mcp.json`. VS Code prompts for `LUSOR_API_KEY` (created at `https://app.lusor.ai`) through its `inputs` password prompt instead of storing a raw key in JSON:

```json
{
  "inputs": [
    {
      "type": "promptString",
      "id": "lusor-api-key",
      "description": "Lusor API key from https://app.lusor.ai",
      "password": true
    }
  ],
  "servers": {
    "phone": {
      "type": "stdio",
      "command": "npx",
      "args": ["-y", "phone-cli", "mcp", "--cloud"],
      "env": {
        "LUSOR_API_KEY": "${input:lusor-api-key}"
      }
    }
  }
}
```

For non-interactive Agent Host sessions that do not support `${input:...}` prompts, export `LUSOR_API_KEY` in the host environment and omit the `inputs` and `env` blocks so `phone-cli` inherits the key from the process environment.

In `--cloud` mode, `phone_cdp` (and `phone --cloud cdp`) supports only `ws` with `--device <id>` (returning the Cloud CDP WebSocket URL), not `tabs`, `eval`, or `url`.

## Verify the connection

Run read-only checks before starting a session:

```bash
npx -y phone-cli devices
npx -y phone-cli snapshot
```

With a global install, run `phone devices` and `phone snapshot`. Confirm that `snapshot` prints a monotonic `seq` number and `e0..eN` element refs.

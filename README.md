# phone-cli

[![phone-cli MCP server](https://glama.ai/mcp/servers/lusor-ai/phone-cli/badges/score.svg)](https://glama.ai/mcp/servers/lusor-ai/phone-cli)

Let your agent control any phone.

![phone-cli controlling a real iPhone and Android from the terminal](.github/assets/phone-cli-demo.png)

`phone-cli` gives coding agents a single command-line tool and stdio MCP server for real iPhones, Android phones, emulators, and optional cloud phones. Local mode runs directly on your machine with no Lusor account, no model API key, and no telemetry.

```bash
npm install -g phone-cli
phone devices
phone doctor
phone snapshot
```

You can also run without installing globally via `npx phone-cli devices`. Global installation provides both the `phone` binary and the `phone-cli` alias.

In `v0.1.0`, prebuilt npm release binaries ship for macOS (`arm64`, `x64`) and Linux (`x64`). Windows and Linux (`arm64`) currently require building from source with Rust (`cargo build --release` from [github.com/lusor-ai/phone-cli](https://github.com/lusor-ai/phone-cli)) until prebuilt release assets are published.

## Platform support

`phone-cli` combines native iOS 27 accessibility tree and HID input, Android `adb` control across USB, Wi-Fi, and emulators, generational `{ ref, seq }` snapshot refs, built-in agent skills and MCP, and an optional `--cloud` flag in one CLI.

| Target | Connection and OS | Screen reading and input | Browser CDP | Account and cost |
| --- | --- | --- | --- | --- |
| Real iPhone (iOS 27+) | USB, Wi-Fi, or Tailscale built directly into the single `phone` binary. Prebuilt `v0.1.0` npm binaries ship for macOS (`arm64`, `x64`) and Linux (`x64`); build from source with Rust on Windows and Linux (`arm64`). No Xcode, WebDriverAgent, Apple Developer signing, or separate `phone-ios` binary required. | Reads the iOS accessibility tree directly with native HID touch and keyboard input, without capturing a Mac iPhone Mirroring window or relying on Vision OCR (unlike screen-mirroring tools for personal iPhone control). | Safari CDP | Free locally, no account, no model API key, no telemetry. |
| Real Android and emulators | USB `adb`, Wireless Debugging or `adb connect` over Wi-Fi, and Android Emulators. Prebuilt `v0.1.0` npm binaries ship for macOS (`arm64`, `x64`) and Linux (`x64`); build from source with Rust on Windows and Linux (`arm64`). | Reads the Android UI accessibility tree with `{ ref, seq }` refs, plus ASCII and Unicode typing. | Chrome CDP | Free locally, no account, no model API key, no telemetry. |
| Optional `--cloud` | Same flat control commands against hosted Lusor Cloud iPhones and Cloud Androids using `LUSOR_API_KEY`. | Same control commands, `{ ref, seq }` refs, and `phone mcp` tools for unattended or parallel runs. | `phone --cloud --device <id> cdp ws` returns the Cloud Android CDP WebSocket URL (`tabs`, `eval`, and `url` are local-only). | Optional Lusor Cloud account and credits when you pass `--cloud`. |

Native iOS 27+ accessibility tree and HID input are built directly into the single `phone` binary (no Xcode, no WebDriverAgent, and no separate `phone-ios` binary required). `PHONE_IOS_DRIVER_BIN` remains an optional override, and `--wda-url <url>` remains available for older iOS runners or iOS Simulator.

## 1-prompt agent setup

Paste this prompt into Claude Code, Codex, Cursor, OpenClaw, Hermes, or Pi:

```text
Install phone-cli (`npm install -g phone-cli`), register the skill for this client (`phone skill install --agent <claude|codex|cursor|openclaw|hermes|pi> --scope user`, or `phone skill install --target <client-skills-dir>` for another client skill path), run `phone doctor`, and walk me through connecting my iPhone or Android phone using https://github.com/lusor-ai/phone-cli/blob/main/skills/phone/onboarding.md and https://github.com/lusor-ai/phone-cli/blob/main/skills/phone/install.md.
```

You can also inspect or install the skill directly for a specific agent. When `--agent` is omitted, `phone skill install` writes `.agents/skills/phone/SKILL.md` by default; pass `--target <dir>` to write to a custom directory:

```bash
phone skill show
phone skill install
phone skill install --agent claude --scope user
phone skill install --agent codex --scope user
phone skill install --agent cursor --scope project
phone skill install --agent openclaw --scope user
phone skill install --agent hermes --scope user
phone skill install --agent pi --scope user
phone skill install --target ./custom-skills-dir
```

### MCP server setup

`phone mcp` starts a stdio JSON-RPC 2.0 MCP server that exposes 11 tools locally, or against Lusor Cloud phones when you pass `--cloud`: `phone_devices`, `phone_doctor`, `phone_snapshot`, `phone_tap`, `phone_type`, `phone_swipe`, `phone_scroll`, `phone_press`, `phone_open`, `phone_screenshot`, and `phone_cdp`.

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

Pass `["-y", "phone-cli", "mcp", "--cloud"]` with `LUSOR_API_KEY` in the server environment to expose your Lusor Cloud workspace phones through the same `phone_*` tools.

## Safe first run and actions

Every command prints compact, token-efficient text by default. Add `--json` when a script needs strict JSON output.

Start with read-only checks to confirm your driver and inspect what is on screen:

```bash
phone doctor
phone devices
phone snapshot
```

Before acting, read the refs printed by `phone snapshot` and pick the control you want. Element refs such as `e4` and `e2` below are illustrative examples from a snapshot; always run a fresh `phone snapshot` after an action before referencing new elements:

```bash
# 1. Open an app or URL and capture a snapshot (seq + e0..eN refs)
phone open com.apple.Preferences
phone snapshot

# 2. Tap a ref from your snapshot output with a --seq guard
phone tap e4 --seq 1

# 3. Take a fresh snapshot before targeting elements on the new screen
phone snapshot
phone type "Wi-Fi" --ref e2 --clear --submit

# 4. Scroll, swipe, and return to the home screen (back and recent are Android keys)
phone scroll down --amount 0.6
phone swipe up
phone press home

# 5. Save a screenshot or inspect browser tabs over CDP
phone screenshot ./screen.png
phone cdp tabs
```

### Generational refs and `StaleRefError`

`phone snapshot` (alias `phone tree`, pass `-i` for interactive elements only) assigns a monotonic `seq` number and `e0..eN` element refs to the current screen. Session state is stored automatically per device under `~/.phone-cli/sessions/` (override with `--session` or `--id`).

Passing `--seq <n>` on `phone tap` or `phone type --ref` rejects stale refs when the snapshot sequence has advanced after prior actions or waits, returning a fresh screen instead of acting on an outdated ref. You can also target elements live by 0-based selector (`--text`, `--desc`, or `--res`, with optional `--index`) or by coordinates (`phone tap 540 1200`).

## Command reference

### Global flags

| Flag | Description |
| --- | --- |
| `--device <id>`, `-d <id>` | Target a specific device ID or serial when more than one phone is connected. |
| `--platform <ios\|android>` | Restrict device resolution to `ios` or `android`. |
| `--wda-url <url>` | Connect to an isolated WebDriverAgent runner URL instead of native iOS 27. |
| `--cloud` | Run the command against Lusor Cloud phones using `LUSOR_API_KEY`. |
| `--session <name>`, `--id <name>` | Override the default per-device session stored in `~/.phone-cli/sessions/`. |
| `--json` | Emit strict JSON output instead of compact text. |

### Commands

| Command | Usage | Description |
| --- | --- | --- |
| `devices` | `phone devices` | List connected local iOS and Android devices, or workspace devices with `--cloud`. |
| `doctor` | `phone doctor [ios\|android\|cloud]` | Check driver health, transport readiness, and credentials for `ios`, `android`, or `cloud`. |
| `snapshot` | `phone snapshot [-i]` (alias `phone tree`) | Read the active UI accessibility tree and stamp `seq` plus `e0..eN` element refs. Pass `-i` for interactive elements only. |
| `tap` | `phone tap <ref> [--seq <n>]` / `phone tap <x> <y>` / `phone tap --text\|--desc\|--res <val> [--index <n>]` | Tap a snapshot ref with optional `seq` guard, exact coordinates, or a live 0-based selector. |
| `type` | `phone type <text> [--ref <eN> [--seq <n>] \| --text\|--desc\|--res <val> [--index <n>]] [--clear] [--submit]` | Enter ASCII or Unicode text into the focused field or a targeted element, with optional `seq` guard, 0-based selector `--index`, clear, and submit. |
| `swipe` | `phone swipe <x1> <y1> <x2> <y2> [--ms <n>]` / `phone swipe <up\|down\|left\|right> [--ms <n>]` | Perform a coordinate swipe or a directional swipe, with optional duration in milliseconds (`--ms`). |
| `scroll` | `phone scroll <up\|down\|left\|right> [--amount <0.05..0.95>]` | Scroll in a direction by a screen fraction (`0.05` to `0.95`, default `0.6`). |
| `press` | `phone press <key>` | Send a key: `home`, `back` (Android), `enter`, `backspace`, `tab`, `escape`, `up`, `down`, `left`, `right`, `recent` (Android), `search`, `volume-up`, `volume-down`, or `power`. |
| `open` | `phone open <app-or-url>` | Launch an app by bundle ID, package name, or URL. |
| `screenshot` | `phone screenshot [path] [--base64]` | Save a PNG screenshot to the given path or a default file path, or print base64-encoded PNG data with `--base64`. |
| `cdp` | `phone cdp <tabs\|ws\|eval <expr>\|url [url]> [--port <n>] [--tab <id-or-index>]` | Inspect browser tabs, print WebSocket endpoints, evaluate a required JavaScript `<expr>`, or read (or navigate to an optional `[url]`) the active URL locally over Safari or Chrome CDP. In `--cloud` mode, only `phone --cloud --device <id> cdp ws` is supported for Cloud Android (`tabs`, `eval`, and `url` are local-only). |
| `skill` | `phone skill [show\|install] [--agent claude\|codex\|cursor\|openclaw\|hermes\|pi] [--scope user\|project] [--target <dir>]` | Print or install the `phone-cli` agent skill for your coding agent (writes `.agents/skills/phone/SKILL.md` by default when `--agent` is omitted). |
| `mcp` | `phone mcp` | Start the stdio JSON-RPC 2.0 MCP server exposing the 11 `phone_*` tools locally or with `--cloud`. |

## Need unattended or parallel phones?

Local mode runs on your own iPhone, Android device, or emulator with no account and no model key. When you need unattended runs, clean wipes, or parallel phones, create `LUSOR_API_KEY` at [app.lusor.ai](https://app.lusor.ai) and pass `--cloud` to run control commands and `phone mcp` against Lusor Cloud iPhones and Cloud Androids (in `--cloud` mode, `cdp` supports `phone --cloud --device <id> cdp ws` for Cloud Android; `tabs`, `eval`, and `url` are local-only). Source lives at [github.com/lusor-ai/phone-cli](https://github.com/lusor-ai/phone-cli) and documentation lives at [docs.lusor.ai](https://docs.lusor.ai).

## Contributing

Report a reproducible issue with sanitized command output at [github.com/lusor-ai/phone-cli/issues](https://github.com/lusor-ai/phone-cli/issues). To contribute an app skill, follow [CONTRIBUTING.md#app-skills](https://github.com/lusor-ai/lusor/blob/main/CONTRIBUTING.md#app-skills).

## Credits

`phone-cli` builds on these open-source projects and standards:

- [`idevice`](https://github.com/jkcoxson/idevice) and [`jktcp`](https://github.com/jkcoxson/jktcp) by Jackson Coxson (MIT License): CoreDevice tunnel, RSD, DDI/Cryptex1, HID, and WebInspector protocol stack powering zero-Xcode iOS 27+ control.
- Android Platform Tools (`adb` and `uiautomator`) and Chrome DevTools Protocol (CDP): Android device control, UI accessibility tree, and browser inspection.
- [Appium WebDriverAgent](https://github.com/appium/WebDriverAgent) (BSD-3-Clause): optional `--wda-url` fallback for older iOS versions and iOS Simulators.
- [Model Context Protocol (MCP)](https://modelcontextprotocol.io): stdio JSON-RPC 2.0 server exposed by `phone mcp`.

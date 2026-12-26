# phone-cli Claude Plugin

Claude Plugin Directory bundle for [`phone-cli`](https://github.com/lusor-ai/phone-cli), an MIT-licensed developer CLI for inspecting accessibility hierarchies, debugging Safari and Chrome WebViews via CDP, and running explicit step-by-step QA checks on your own iOS 27+ and Android test devices.

## What this plugin does

- Adds the `phone` skill and `/phone-cli:phone` command so Claude Code runs explicit, user-requested `phone` CLI commands over Bash while you build and test your own mobile apps.
- Inspects native UI accessibility trees with generational `{ ref, seq }` element references (`phone snapshot -i --json`), captures screenshots (`phone screenshot`), records QA sessions (`phone record`), opens a local live viewer (`phone live`), and attaches to Safari or Chrome WebViews (`phone browser`).
- Runs individual explicit UI test steps (`phone tap`, `phone type`, `phone press`, `phone scroll`, `phone open`) only when you ask to verify a flow on a connected test device.

## Supported targets, permissions, and data handling

- **Local iOS 27+ test devices:** USB, Wi-Fi, or Tailscale without Xcode or WebDriverAgent. All commands run locally on your machine with no Lusor account, no model API key, and no telemetry.
- **Local Android test devices and emulators:** USB `adb`, Wireless Debugging over Wi-Fi, or local Android Emulators. All traffic stays local on your machine.
- **Optional `--cloud` test devices:** Passing `--cloud` with `LUSOR_API_KEY` targets dedicated cloud test phones inside your authorized Lusor workspace at `app.lusor.ai`.

## Install the CLI

```bash
npm install -g phone-cli
phone devices
phone doctor
```

You can also run without a global install via `npx -y phone-cli`. For local stdio MCP configuration (`phone mcp`) in Claude Code outside the Claude Plugin Directory, see `integrations/claude-code` in [`github.com/lusor-ai/phone-cli`](https://github.com/lusor-ai/phone-cli).

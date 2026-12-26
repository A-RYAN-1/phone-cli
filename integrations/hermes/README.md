# phone-cli for Hermes

Connect Hermes Agent to real iPhones (iOS 27+ over USB, Wi-Fi, or Tailscale with zero Xcode) and Android phones (USB `adb`, Wireless Debugging over Wi-Fi, or Android Emulators) through the `agent-plugins` 1.0.0 manifest (`plugin.json` and `mcp.json`) and the bundled `phone` skill.

## Install the CLI and skill

```bash
npm install -g phone-cli
phone skill install --agent hermes --scope user
phone doctor
```

Pass `--scope project` instead of `--scope user` to install the skill only in the current project.

## Wire local stdio MCP

This directory includes `plugin.json` (with `com.nousresearch.hermes` set to `trust: "untrusted"`) and `mcp.json` (local stdio `phone mcp`, exposing `phone_devices`, `phone_doctor`, `phone_snapshot`, `phone_tap`, `phone_type`, `phone_swipe`, `phone_scroll`, `phone_press`, `phone_open`, `phone_screenshot`, and `phone_cdp`). Keeping `trust: "untrusted"` makes Hermes prompt for approval on read tools as well as mutating write actions, and approval-off modes can bypass it.

To configure `~/.hermes/config.yaml` directly:

```yaml
mcp_servers:
  phone:
    command: "phone"
    args: ["mcp"]
    trust: untrusted
```

Local mode requires zero LLM API keys and zero Lusor account.

## Optional Lusor Cloud Phone mode

To run the MCP tools on hosted Lusor Cloud iPhones or Cloud Androids, export `LUSOR_API_KEY` from `https://app.lusor.ai` in your environment and switch `args` to `["mcp", "--cloud"]`. In `--cloud` mode, `phone_cdp` (and `phone --cloud cdp`) supports only `ws` with `--device <id>` (returning the Cloud CDP WebSocket URL), not `tabs`, `eval`, or `url`:

```yaml
mcp_servers:
  phone:
    command: "phone"
    args: ["mcp", "--cloud"]
    trust: untrusted
```

## Verify the connection

```bash
phone devices
phone snapshot
```

In a running Hermes session, reload MCP configuration after editing `~/.hermes/config.yaml`.

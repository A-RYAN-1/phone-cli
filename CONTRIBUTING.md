# Contributing to phone-cli

`github.com/lusor-ai/phone-cli` is the open-source home for the Rust `phone` CLI, built-in stdio MCP server, agent skills under `skills/`, IDE integrations under `integrations/`, and the experimental pure-Blood companion under `experimental/phone-cli-blood/`.

## Contributor License Agreement

Before a pull request can be merged, contributors sign the Lusor Contributor License Agreement (v1.0) at [lusor.ai/cla](https://lusor.ai/cla) (full text in [CLA.md](./CLA.md)). The v1.0 CLA covers contributions submitted to any Lusor repository, so contributors who have already signed it on another Lusor repository do not need to sign again. After signing, comment `@cla-bot check` on your pull request to trigger a recheck.

## Pull request guidelines

### 1. CLI, drivers, and MCP server (`crates/`)

Keep changes focused, avoid `unsafe` code and `.unwrap()` calls in production paths, and keep local phone control free of model API keys and telemetry.

Verify your branch from `crates/` before opening a pull request:

```bash
cargo fmt --all -- --check
cargo clippy -p phone-cli --all-targets -- -D warnings
cargo test -p phone-cli -p lusor-format -p lusor-drivers
```

Include a short note in your pull request describing the device or emulator and OS version you tested against. Local phone control supports iPhone over USB, Wi-Fi, Tailscale, isolated WebDriverAgent tunnels (`--wda-url`), and iOS Simulators, and Android over Wi-Fi (`adb connect` and Wireless Debugging), USB `adb`, and Android Emulators.

### 2. Agent skills and integrations (`skills/`, `integrations/`)

- Keep instructions deterministic and clear for `phone devices`, `phone doctor`, `phone snapshot`, `phone tap`, `phone type`, `phone swipe`, `phone scroll`, `phone press`, `phone open`, `phone screenshot`, `phone cdp`, and `phone mcp`.
- Never include personal credentials, emails, phone numbers, session IDs, or API tokens.
- Verify packaging scripts with `node --check bin/phone.js` and `bash -n install.sh`.

## Privacy and security rules

Never commit personal emails, phone numbers, payment card numbers, bearer tokens, JWTs, API keys, pairing records, or raw session IDs. Report vulnerabilities privately via [SECURITY.md](./.github/SECURITY.md).

## License

`phone-cli` is licensed under the [MIT License](./LICENSE).

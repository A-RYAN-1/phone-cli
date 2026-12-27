# Contributing to phone-cli

`github.com/lusor-ai/phone-cli` is the pull request home for the Rust `phone` CLI, platform drivers, MCP server, sanitized app maps under `app_maps/`, and documentation under `docs/`. Until the app skills catalog cutover completes, mobile app skill pull requests go to [github.com/lusor-ai/lusor](https://github.com/lusor-ai/lusor) (`skills-unverified/<app>/SKILL.md` for new skills and hiring challenges, and `skills/<app>/` for verified updates). `browseapps.sh` renders interactive visual App Maps and verified guides from the catalog.

## Contributor License Agreement

Before a pull request can be merged, contributors sign the Lusor Contributor License Agreement (v1.0) at [lusor.ai/cla](https://lusor.ai/cla) (full text in [CLA.md](./CLA.md)). The v1.0 CLA covers contributions submitted to any Lusor repository, including `github.com/lusor-ai/phone-cli`, so contributors who have already signed it on another Lusor repository do not need to sign again. After signing, comment `@cla-bot check` on your pull request to trigger a recheck.

## Pull request types

### 1. CLI, drivers, and MCP server

The Rust workspace lives under `crates/`. Keep changes focused, avoid `unsafe` code and `.unwrap()` calls in production paths, and keep local control free of model API keys and telemetry.

Verify your branch from `crates/` before opening a pull request:

```bash
cargo fmt --all -- --check
cargo clippy -p phone-cli --all-targets -- -D warnings
cargo test -p phone-cli
```

Include a short note in your pull request describing the real device or emulator and OS version you tested against. Remember that local phone control supports iPhone over USB, Wi-Fi, Tailscale, isolated WebDriverAgent tunnels (`--wda-url`), and iOS Simulators, and Android over Wi-Fi (`adb connect` and Wireless Debugging), USB `adb`, and Android Emulators.

### 2. Mobile app skills (transition routing)

Until the app skills catalog cutover completes, open mobile app skill pull requests on [github.com/lusor-ai/lusor](https://github.com/lusor-ai/lusor) following [lusor-ai/lusor CONTRIBUTING.md#app-skills](https://github.com/lusor-ai/lusor/blob/main/CONTRIBUTING.md#app-skills):

- **New app skills and hiring challenges.** Submit under `skills-unverified/<app>/SKILL.md` in `github.com/lusor-ai/lusor`.
- **Verified updates to existing app skills.** Submit under `skills/<app>/` in `github.com/lusor-ai/lusor` (with optional `references/*.md` files when needed).
- Write clear, concise steps that work with `phone snapshot`, `phone tap`, `phone type`, `phone scroll`, and `phone press`.
- Never include personal account credentials, emails, phone numbers, session IDs, or private tokens.
- Note the app version, platform (`ios` or `android`), and device or emulator used to verify the skill.

### 3. Sanitized app maps (`app_maps/<app>/app-map.json`)

App maps store sanitized screen graphs that power `phone map route` and visual App Maps on `browseapps.sh`. Every submitted file must follow [app_maps/SCHEMA.md](./app_maps/SCHEMA.md).

Capture, sanitize, and verify your map locally before committing:

```bash
# 1. Explore an app locally with zero LLM API keys (supports --checkpoint and --resume)
phone walk --app com.android.settings --max-steps 20 --max-depth 3 \
  --checkpoint /tmp/walk.checkpoint.json \
  --out /tmp/raw-map.json

# Or record transitions while navigating manually on your phone:
phone map record --steps 15 --interval-ms 1000 --out /tmp/raw-map.json

# 2. Scrub PII, secrets, session IDs, and raw coordinate-only point edges
phone map sanitize /tmp/raw-map.json --out app_maps/android-settings/app-map.json

# 3. Verify strict schema compliance and route lookup
phone map validate app_maps/android-settings/app-map.json --strict
phone map show app_maps/android-settings/app-map.json --format mermaid
phone map route app_maps/android-settings/app-map.json --to "Wi-Fi"
```

Pull requests adding or modifying `app_maps/<app>/app-map.json` must pass `phone map validate <path> --strict` with zero errors.

## Privacy and security rules

Never commit personal emails, phone numbers, payment card numbers, bearer tokens, JWTs, API keys, pairing records, or raw `session_id` fields in code, fixtures, skills, or app maps. Do not add private hostnames or vendor-specific glue.

## License

`phone-cli` is licensed under the [MIT License](./LICENSE).

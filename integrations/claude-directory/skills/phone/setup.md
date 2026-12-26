# phone-cli local test device setup

## Install

```bash
npm install -g phone-cli
phone --version
```

You can also run without a global install via `npx -y phone-cli`. Prebuilt binaries ship on npm for macOS (`arm64`, `x64`) and Linux (`x64`); on Windows and Linux (`arm64`), build from source with Rust from `https://github.com/lusor-ai/phone-cli`.

## Connect an Android test device or emulator

1. Install Android Platform Tools (`adb`).
2. Connect over USB with USB Debugging enabled, pair over Wi-Fi (`adb pair` / `adb connect`), or start an Android Emulator.
3. Verify readiness:

```bash
phone doctor
phone devices --json
```

## Connect an iOS 27+ test iPhone (no Xcode required)

1. Connect your iPhone over USB, local Wi-Fi, or Tailscale and trust the host computer.
2. Enable Developer Mode on the test iPhone when prompted.
3. Verify readiness:

```bash
phone doctor
phone devices --json
```

## Optional Lusor cloud test phone

Set `LUSOR_API_KEY` from `https://app.lusor.ai` and pass `--cloud`:

```bash
phone --cloud devices --json
phone --cloud --device <device_id> snapshot -i --json
```

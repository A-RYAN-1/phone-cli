---
name: phone
description: Inspect accessibility trees, debug Safari and Chrome WebViews, capture screenshots, and run explicit step-by-step QA tests on your own iOS 27+ or Android apps during development with phone-cli.
---

# phone (mobile app QA and UI inspection)

Use `phone-cli` over Bash to inspect UI hierarchy, verify layout and accessibility labels, debug WebViews, and run explicit developer QA steps on your own connected iOS 27+ or Android test devices (or optional `--cloud` test phones in your Lusor workspace).

## Scope and safety rules

- Operate only on test devices the developer connects locally (USB, Wi-Fi, Tailscale, or Android Emulators) or dedicated cloud test phones in their authorized Lusor workspace when `--cloud` is explicitly requested.
- Run only deterministic commands for the developer's explicit inspection or QA step. Do not run open-ended background loops, submit purchases, or act on third-party accounts outside the requested app test.
- Always read the current screen (`phone snapshot -i --json`) before tapping or typing so every action targets a verified element reference `{ ref, seq }`.
- Never blindly repeat a mutating command after an ambiguous failure; re-read the screen first.

## Install and device check

```bash
npm install -g phone-cli
phone devices --json
phone doctor
```

If `phone` is not installed or no test device appears, read `skills/phone/setup.md`.

## Core inspection and QA commands

Every command supports `--device <id>` (when multiple devices are connected) and `--json` for structured output. Add `--cloud` with `LUSOR_API_KEY` only when targeting a Lusor cloud test phone.

### Inspect screens and UI trees

```bash
phone devices --json
phone snapshot -i --json
phone read --json
phone screenshot ./screen.png
```

`phone snapshot -i --json` returns the interactive accessibility tree with monotonic `seq` and element refs (`e0`, `e1`, ...), labels, text, resource IDs, and bounds.

### Explicit QA test steps

```bash
phone open com.example.myapp
phone tap e3 --seq 1
phone type "test@example.com" --ref e5 --seq 2 --clear
phone press back
phone press home
phone scroll down
```

If the UI changed between reading and acting, `phone` returns `stale_ref` with a fresh snapshot; select the new ref from that fresh snapshot rather than replaying earlier steps.

### WebView debugging, live preview, and QA recordings

```bash
phone browser tabs --json
phone browser url --json
phone browser eval "document.title"
phone live --read-only
phone record --out ./qa-recording --max-steps 30 --interval-ms 1000 --sanitize
```

## Data handling

- Local mode talks directly to your connected iPhone (iOS 27+ over USB, Wi-Fi, or Tailscale without Xcode) or Android device/emulator over `adb`. No Lusor account, no LLM API key, and no telemetry are used.
- Optional `--cloud` mode uses `LUSOR_API_KEY` to connect exclusively to dedicated cloud test devices in your Lusor workspace.

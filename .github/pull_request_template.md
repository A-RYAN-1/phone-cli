## Summary

- What changed and why.

## Device and verification

- Device / emulator and OS version tested (iPhone iOS 27+ over USB/Wi-Fi/Tailscale, WDA tunnel/Simulator, or Android over USB/Wi-Fi/Emulator):
- Checks run (`cargo fmt --all -- --check`, `cargo clippy -p phone-cli --all-targets -- -D warnings`, `cargo test -p phone-cli -p lusor-format -p lusor-drivers`):

## Checklist

- [ ] No secrets, pairing records, or personal data included
- [ ] Local phone control remains free of model API keys and default telemetry
- [ ] Lusor CLA v1.0 signed at https://lusor.ai/cla

# phone-cli-blood (experimental)

Experimental companion to `phone-cli` written in pure [Blood](https://github.com/anomalyco/blood) (`0.0.22`, MIT).

> **Experimental pre-alpha notice.** Default `phone-cli` is pure Rust and is the supported production binary. Blood (`0.0.22`) is a pre-alpha compiler and language toolchain. This companion is experimental and covers deterministic local device control and XML screen formatting only. It does not import or call Blood TLS or cryptography libraries, does not use `std.Unsafe`, has zero external C imports, has zero third-party dependencies, and does not talk to cloud endpoints.

## What this companion includes

`phone-cli-blood` compiles to a single 1.36 MiB native binary implementing the flat `phone` CLI verbs over local Android `adb` and loopback iPhone WebDriverAgent (`--wda-url`).

- **Flat phone commands (`src/cli.blood`, `src/main.blood`).** Implements `devices`, `doctor`, `snapshot` (alias `tree`), `tap`, `type`, `swipe`, `scroll`, `press`, `open`, `screenshot`, and `format`. Accepts global flags (`-d`/`--device`, `--wda-url`, `--session`/`--id`, `--json`, `-V`/`--version`, `-h`/`--help`) anywhere in `argv`.
- **Generational snapshot refs and Blood typed effects (`src/interact.blood`).** Stamps monotonic `seq` counters and `e0..eN` snapshot refs on every screen read. Verifies live screen continuity across turns before tapping a restored ref, returns `stale_ref` with a fresh snapshot when the screen changed or was invalidated, and resolves declarative selectors (`--text`, `--desc`, `--res`, 0-based `--index`) live. Device I/O is modeled as a Blood `service DeviceTransport` effect so unit tests run directly against a typed fake layer.
- **Local transports (`src/adb.blood`, `src/wda.blood`).**
  - **Android (`AdbTransport`).** Uses fixed-argv `adb` invocations through `std.sys.Process` with no shell string interpolation. Works with Android phones over Wi-Fi (`adb connect` and Wireless Debugging), USB `adb`, and Android Emulators.
  - **iPhone (`WdaTransport`).** Speaks plain HTTP/1.1 over loopback TCP (`http://127.0.0.1:8100`, `http://localhost:8100`, or `http://[::1]:8100`) using `std.sys.Net` and `std.sys.Poll`. Works with an isolated local tunnel (`--wda-url`), USB `iproxy`, or iOS Simulators, and rejects `https://`, credentials, and non-loopback hosts.
- **Confined session storage (`src/session.blood`).** Persists cross-turn snapshots atomically under `~/.phone-cli/sessions/` (or `PHONE_CLI_SESSION_DIR`) with `0700` directory permissions, `0600` file permissions, exclusive non-blocking per-session file locks, symlink rejection via `lstat`, and fail-closed device conflict checks.
- **Deterministic XML parser and formatter (`src/uiautomator.blood`, `src/format.blood`, `src/filter.blood`, `src/sanitize.blood`, `src/app_names.blood`, `src/keys.blood`).** Matches `@lusor/format` (TypeScript) and `lusor-format` (Rust) byte-for-byte across all 3 committed Android XML fixtures and 269/269 golden formatter cases.

## Build and test

Requires the Blood `0.0.22` toolchain (`blood` on `PATH`).

```bash
blood --all-errors check
blood lint
blood test
blood build --release -o ./phone-cli-blood
```

## CLI usage

```bash
./phone-cli-blood --version
./phone-cli-blood devices [--json]
./phone-cli-blood doctor [--json]

# Open an app alias, package/bundle ID, or URL
./phone-cli-blood open com.android.settings
./phone-cli-blood open https://example.com

# Read the UI tree with generational seq + e0..eN refs
./phone-cli-blood snapshot -i
./phone-cli-blood tree --json

# Tap by snapshot ref, coordinates, or 0-based declarative selector
./phone-cli-blood tap e11 --seq 1
./phone-cli-blood tap 540 659
./phone-cli-blood tap --text "Network & internet" --index 0

# Type text into the focused field or a targeted element
./phone-cli-blood type "wifi"
./phone-cli-blood type "wifi" --ref e2 --seq 2 --clear --submit

# Swipe, scroll, press keys, and capture a PNG screenshot
./phone-cli-blood swipe up --ms 250
./phone-cli-blood swipe 540 1600 540 600 --ms 300
./phone-cli-blood scroll down --amount 0.4
./phone-cli-blood press back
./phone-cli-blood press home
./phone-cli-blood screenshot ./screen.png
./phone-cli-blood screenshot --base64 --json

# Deterministic offline XML formatting
./phone-cli-blood format --file bench/fixtures/medium_feed.xml --format default
./phone-cli-blood format --file bench/fixtures/medium_feed.xml --format compact
./phone-cli-blood format --file bench/fixtures/medium_feed.xml --format markdown --seq 1
```

Supported `press` keys are `home`, `back`, `enter`, `backspace`, `tab`, `escape`, `up`, `down`, `left`, `right`, `recent`, `search`, `volume-up`, `volume-down`, and `power`.

## Benchmark highlights

Measured on Linux x86_64 (AMD EPYC 7F72, Blood `0.0.22`, `rustc 1.94.1`, `bun 1.4.4`, `node v22.23.4`). Full methodology, SHA-256 parity checks, and caveats are in [BENCHMARKS.md](BENCHMARKS.md).

| Metric | TypeScript / Node | Rust (`phone` / `lusor-format`) | Blood (`phone-cli-blood`) |
| --- | ---: | ---: | ---: |
| Stripped release binary size | 102.34 MiB (Bun runtime) | 6.57 MiB `phone` / 0.53 MiB bench | 1.36 MiB |
| Cold `--version` startup (25-run median / p95) | 11.37 / 14.09 ms (Bun), 37.11 / 46.08 ms (Node wrapper) | 1.65 / 2.33 ms (`phone`), 0.94 / 1.43 ms (bench) | 1.11 / 1.72 ms |
| Single-shot CLI format (`medium_feed.xml`, median / p95) | 25.89 / 30.41 ms | 1.77 / 2.14 ms | 2.01 / 2.51 ms |
| In-process `large_catalog.xml` default (median / p95) | 4,623.9 / 5,725.1 us | 624.6 / 681.4 us | 1,400.0 / 1,436.0 us |
| In-process `large_catalog.xml` compact (median / p95) | 2,694.9 / 3,790.1 us | 569.7 / 696.9 us | 994.0 / 1,377.6 us |
| Output byte parity across all 3 XML fixtures + 269 golden cases | Baseline | Exact match | Exact match |

Run the 3-way parity and benchmark script from this directory:

```bash
bash bench/run.sh
```

## License

MIT. See [LICENSE](LICENSE).

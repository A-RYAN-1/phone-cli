# TypeScript vs Rust vs Blood benchmarks

Reproducible 3-way parity and performance benchmarks comparing TypeScript (`@lusor/format` via Bun and the Node `phone.js` wrapper), Rust (`phone-cli` and `lusor-format`), and Blood (`phone-cli-blood`).

> **Experimental status.** Default `phone-cli` is pure Rust. Blood (`0.0.22`) is a pre-alpha compiler. `phone-cli-blood` omits TLS, cryptography, native iOS 27 USB drivers, MCP, CDP, and cloud APIs on purpose.

## Machine and toolchains

Measured from `bash bench/run.sh` on 2026-12-25:

- **OS:** Linux `6.8.0-52-generic` x86_64 GNU/Linux
- **CPU:** AMD EPYC 7F72 24-Core Processor (48 vCPU)
- **Blood:** `blood 0.0.22 (#22a8a91f, store vintage #97d9c993)` (`blood build --release`)
- **Rust:** `rustc 1.94.1 (e408947bf 2026-03-25)` (`cargo build --release`)
- **TypeScript runtime:** `bun 1.4.4`
- **Node runtime:** `node v22.23.4`

## Reproduce

Run from `experimental/phone-cli-blood` inside a `phone-cli` or `lusor` checkout (or set `LUSOR_REPO_ROOT` to the checkout path):

```bash
bash bench/run.sh
```

Optional environment variables let you point the startup and size checks at prebuilt artifacts:

```bash
PHONE_CLI_RUST_BIN=/path/to/target/release/phone \
PHONE_CLI_NODE_WRAPPER=/path/to/packages/phone-cli/bin/phone.js \
bash bench/run.sh
```

The script builds `phone-cli-blood` and the Rust `lusor-format` benchmark binary in release mode inside a temporary directory, checks byte-exact SHA-256 parity across all fixtures before timing anything, and exits non-zero if any output differs by a single byte.

## Fixture provenance

All three XML inputs are committed under `bench/fixtures/` so anyone can reproduce exact counts and SHA-256 digests without an attached phone:

- `bench/fixtures/small_settings.xml` (11,573 B, 31 XML nodes, 30 visible, 14 interactive): synthetic Android `uiautomator dump` XML modeling a Settings screen (`1080x2400`) with a search bar, list rows, switches, and named XML entities.
- `bench/fixtures/medium_feed.xml` (27,623 B, 105 XML nodes, 104 visible, 59 interactive): synthetic Android `uiautomator dump` XML modeling a reader feed with single-quoted and double-quoted attributes, named and numeric entities, Korean Hangul labels, a `password="true"` input, and Android 16 `drawing-order` attributes.
- `bench/fixtures/large_catalog.xml` (111,397 B, 440 XML nodes, 390 visible, 152 interactive): synthetic dense e-commerce hierarchy (`1080x2400`) with a `com.android.systemui` status bar, filter chips, multi-column cards, and off-screen clipped nodes.

## 1. Byte-exact output parity

All three implementations parse the same XML fixtures (`1080x2400`) and emit identical UTF-8 output bytes in both `default` and `compact` modes.

| Fixture | Raw XML | Visible nodes | Interactive | Mode | Output bytes | SHA-256 prefix (TS = Rust = Blood) |
| --- | ---: | ---: | ---: | --- | ---: | --- |
| `small_settings.xml` | 11,573 B | 30 | 14 | `default` | 2,226 B | `4c53944a15bd234d` |
| `small_settings.xml` | 11,573 B | 30 | 14 | `compact` | 447 B | `7c011f4a57b10ab4` |
| `medium_feed.xml` | 27,623 B | 104 | 59 | `default` | 8,798 B | `ffae1870017cd6c4` |
| `medium_feed.xml` | 27,623 B | 104 | 59 | `compact` | 2,574 B | `8462ee4b5b7ac4df` |
| `large_catalog.xml` | 111,397 B | 390 | 152 | `default` | 32,667 B | `c7ec8cfd5364ed1a` |
| `large_catalog.xml` | 111,397 B | 390 | 152 | `compact` | 5,492 B | `3d7f85506b23b62b` |

`phone-cli-blood format --parity-json` also passed **269/269** cases in `golden_parity.json` with 0 mismatches.

## 2. Stripped release binary sizes

| Artifact | Unstripped | Stripped | Scope |
| --- | ---: | ---: | --- |
| Blood CLI (`phone-cli-blood`) | 1,424,784 B (1.36 MiB) | 1,424,784 B (1.36 MiB) | Flat local CLI, ADB, loopback HTTP WDA, XML parser/formatter; zero TLS/crypto |
| Rust CLI (`phone`) | 6,890,704 B (6.57 MiB) | 6,890,704 B (6.57 MiB) | Full production CLI: iOS 27 native driver, ADB, WDA, `--cloud` (`rustls`), MCP, CDP, skills |
| Rust bench (`phone-cli-rust-bench`) | 751,064 B (0.72 MiB) | 555,392 B (0.53 MiB) | Minimal XML parse + format binary only; no CLI subcommands or networking |
| Bun runtime (`bun`) | 107,308,936 B (102.34 MiB) | n/a | Runtime required to execute TypeScript directly (excludes `node_modules`) |

## 3. Cold `--version` CLI startup latency

25 sequential process spawns after 3 warmups.

| Command | Median | p95 | Min | Max |
| --- | ---: | ---: | ---: | ---: |
| Blood CLI (`phone-cli-blood --version`) | 1.11 ms | 1.72 ms | 0.97 ms | 1.81 ms |
| Rust CLI (`phone --version`) | 1.65 ms | 2.33 ms | 1.44 ms | 2.66 ms |
| Rust bench (`phone-cli-rust-bench --version`) | 0.94 ms | 1.43 ms | 0.85 ms | 1.92 ms |
| TypeScript (`bun bench/ts-bench.ts --version`) | 11.37 ms | 14.09 ms | 8.89 ms | 16.70 ms |
| Node npm wrapper (`node phone.js --version`, `PHONE_CLI_BIN=phone`) | 37.11 ms | 46.08 ms | 34.01 ms | 47.22 ms |

Direct native execution avoids roughly 35.5 ms of Node wrapper startup overhead on every command.

## 4. In-process XML parse and format latency

Each runtime warms up 3 iterations, then times each individual parse-and-format iteration in memory across `N` iterations while accumulating total output bytes to prevent dead-code elimination.

| Fixture and mode | Iters | TS (Bun) median / p95 | Rust median / p95 | Blood median / p95 | Blood vs TS (median) | Rust vs Blood (median) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `small_settings.xml` (`default`) | 500 | 388.0 / 829.5 us | 56.7 / 64.4 us | 133.6 / 187.3 us | 2.90x faster | 2.36x faster |
| `small_settings.xml` (`compact`) | 500 | 248.7 / 542.0 us | 43.7 / 49.6 us | 95.1 / 131.9 us | 2.62x faster | 2.18x faster |
| `medium_feed.xml` (`default`) | 200 | 1,126.6 / 1,890.8 us | 236.9 / 298.0 us | 392.8 / 413.2 us | 2.87x faster | 1.66x faster |
| `medium_feed.xml` (`compact`) | 200 | 720.6 / 1,420.5 us | 140.6 / 152.6 us | 273.2 / 394.6 us | 2.64x faster | 1.94x faster |
| `large_catalog.xml` (`default`) | 100 | 4,623.9 / 5,725.1 us | 624.6 / 681.4 us | 1,400.0 / 1,436.0 us | 3.30x faster | 2.24x faster |
| `large_catalog.xml` (`compact`) | 100 | 2,694.9 / 3,790.1 us | 569.7 / 696.9 us | 994.0 / 1,377.6 us | 2.71x faster | 1.74x faster |

## 5. End-to-end single-shot CLI latency

25 sequential process spawns after 3 warmups reading `medium_feed.xml` (27.6 KB, 105 nodes) from disk, parsing XML, formatting in `default` mode, and writing to stdout.

| Command | Median | p95 | Min | Speedup vs TS (median) |
| --- | ---: | ---: | ---: | ---: |
| TypeScript (`bun bench/ts-bench.ts --file ...`) | 25.89 ms | 30.41 ms | 24.17 ms | 1.0x |
| Rust (`phone-cli-rust-bench --file ...`) | 1.77 ms | 2.14 ms | 1.30 ms | 14.6x |
| Blood (`phone-cli-blood format --file ...`) | 2.01 ms | 2.51 ms | 1.52 ms | 12.9x |

## Caveats

1. **Feature scope drives binary size.** The 6.57 MiB Rust `phone` binary includes the built-in zero-Xcode iOS 27 native driver, `rustls`/`aws-lc-rs` for `--cloud`, the MCP server, CDP, and the skill installer. `phone-cli-blood` (1.36 MiB) omits all of those. The minimal Rust parse-and-format binary (`phone-cli-rust-bench`) is 0.53 MiB stripped.
2. **Rust leads in-process XML throughput.** `lusor-format` and `lusor-drivers` in Rust run 1.66x to 2.36x faster than Blood in-process across all 6 fixture/mode combinations, while Blood runs 2.62x to 3.30x faster than TypeScript on Bun and has lower tail variance than Bun JIT/GC spikes.
3. **Device I/O dominates live phone turns.** Real `adb shell uiautomator dump` or iPhone WDA `/state` calls take tens to hundreds of milliseconds on the device itself. Sub-2 ms native startup and sub-millisecond XML formatting matter most for short-lived CLI calls (`devices`, `doctor`, sequential shell turns) and offline tree formatting.
4. **Pre-alpha compiler status.** Blood `0.0.22` is early-stage software and may introduce breaking syntax or standard library changes across versions. Use the Rust `phone-cli` binary for production work.

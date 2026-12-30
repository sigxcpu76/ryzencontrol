# Ryzen Control

Clean-room Linux telemetry and tuning control center for AMD Ryzen (Zen 3 / Zen 4 / Zen 5) processors, built with **Rust + Tauri v2**.

## Architecture

- **`crates/ryzen-core`** — Shared Rust hardware library:
  - Granite Ridge (`0x620205`) PM table parser (PPT, TDC, EDC, thermal limit/temp, peak/avg Vcore, SoC voltage/current/power, VDDIO, FCLK/UCLK/MCLK, per-CCD temps, per-core temp/power/C0/C6/limit/effective clock).
  - Topology and preferred core markers (`★` / `●`) from `amd_pstate_prefcore_ranking`.
  - Safe-by-default RSMU mailbox write helpers (gated behind root + `--enable-smu-writes`).
- **`crates/ryzencontrold`** — Root systemd daemon serving JSON-lines over Unix socket (`/run/ryzencontrold.sock`).
- **`src-tauri`** — Tauri v2 desktop app (`ryzencontrol`):
  - Connects to `ryzencontrold` when running, or falls back directly to in-process `ryzen-core` read-only telemetry.
  - Persistent profiles (`~/.config/ryzencontrol/profiles.json`).
  - Built-in multi-threaded Rust stress test.
- **`ui/`** — Zero-bundler HTML/CSS/JS frontend with persistent DOM nodes and smooth CSS transitions for live core bars and circular gauges.

## Kernel Requirements

Monitoring uses world-readable Linux interfaces (`ryzen_smu` sysfs, `hwmon`, `cpufreq`, `/proc`). Full hardware tuning writes require `ryzen_smu` and `ryzencontrold` running as root (`--enable-smu-writes`).

## Packaging

Native packages (`.deb` for Debian/Ubuntu and `.pkg.tar.zst` for Arch Linux) are built via GitHub Actions on `v*` tags. AppImage is intentionally omitted because installing and managing the root `ryzencontrold.service` systemd unit requires native package integration.

## Build from Source

```bash
cargo build --release
```

Outputs:
- `target/release/ryzencontrold`
- `target/release/ryzencontrol`

## Local Install

```bash
chmod +x packaging/install.sh
./packaging/install.sh
```

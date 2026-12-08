# D2PT Hero Grid Sync

Open-source, lightweight **Tauri v2** desktop app (plus headless CLI) that keeps your local Dota 2 `hero_grid_config.json` files synced with **Dota2ProTracker Hero Grid Studio** presets or personal Sync URLs across one or more local Steam profiles.

## Download & Quick Start (No Build Required)

Download the latest build directly from **[GitHub Releases](https://github.com/dota2protracker/d2pt-hero-grid-syncer/releases)**:

- **Windows (easiest — portable `.exe`):** Download `D2PT-Hero-Grid-Sync-windows-x86_64-portable.exe` and double-click it to run (no installer needed). *(Or grab the `*-setup.exe` / `*.msi` installer.)*
- **macOS:** Download the `*.dmg` (`aarch64` for Apple Silicon, `x64` for Intel).
- **Linux:** Download the `*.AppImage` or `*.deb`.

### How to use
1. Launch **D2PT Hero Grid Sync** — your local Steam accounts are detected automatically, and your existing `hero_grid_config.json` is backed up once as `hero_grid_config.backup.json` in the same folder.
2. Select your Steam account(s) and choose a built-in D2PT preset (or paste a Sync URL / personal token from [Dota2ProTracker Hero Grid Studio](https://dota2protracker.com/meta-hero-grids)).
3. Click **Sync Now** — or leave it running in the system tray to stay updated automatically.

> **Note (Beta):** Early beta builds are not EV code-signed yet, so Windows SmartScreen may show *"Windows protected your PC"* on first launch. Click **More info → Run anyway**, or build from source below.

## Features

- **Zero-framework Tauri v2 desktop app:** Pure Rust core + lightweight vanilla HTML/CSS/JS UI (~5–10 MB installer, no Electron/Chromium runtime overhead).
- **Automatic Steam profile discovery:** Finds your Steam folder (Windows Registry / Linux / Flatpak / macOS) and parses `config/loginusers.vdf` so you select accounts by Steam persona name rather than raw numeric IDs.
- **Managed Tab Merge (default):** Updates only the grid tabs owned by your configured Sync URLs while preserving custom grids you created inside Dota 2. (Optional *Replace Entire File* mode included.)
- **Built-in Presets & Personal Sync Tokens:** Select official presets (`d2pt-classic`, `role-tier-list`, `pro-meta`) from the UI dropdown (configured in `presets.json`), or paste a full Sync URL or personal token directly.
- **Automatic One-Time Backup & Restore:** Saves your pre-existing `hero_grid_config.json` once as `hero_grid_config.backup.json` in the same folder before the first sync write (never overwriting it with synced D2PT grids), with atomic temp-file-then-rename writes.
- **Dota 2 Running Guard:** Detects running `dota2.exe` / `dota2` processes and defers writes until Dota 2 exits so Steam Cloud or Dota’s exit save doesn’t clobber your synced grid.
- **Efficient `ETag` Polling:** Sends `If-None-Match` headers and skips disk writes on `304 Not Modified`.
- **Release Channels:** Switch between `Stable`, `Release Candidate (RC)`, and `Beta` channels inside the app.

## Repository Layout

```text
crates/
  sync-core/   Pure Rust sync engine (Steam discovery, VDF parser, Valve v3 validator, merge, backups, HTTP client)
  cli/         Headless CLI binary (`d2pt-grid-sync`) built on `sync-core`
src-tauri/     Tauri v2 desktop wrapper (tray icon, autostart, background scheduler, IPC commands, updater)
ui/            Zero-framework HTML/CSS/JS desktop interface
.github/       Cross-platform CI & tagged release workflows (Windows, Linux, macOS)
```

## Sync URL Contract

A Sync URL returns a valid Valve `version: 3` `hero_grid_config.json` payload:

- **Public preset URLs:** `https://dota2protracker.com/meta-hero-grids/sync/preset/<slug>.json` (e.g., `d2pt-classic`, `role-tier-list`, `pro-meta`)
- **Personal capability URLs:** `https://dota2protracker.com/meta-hero-grids/sync/<token>.json`
- **Optional response headers:** `ETag`, `X-D2PT-Patch`, `X-D2PT-Source-Name`, `X-D2PT-Schema`

By default, only `https://dota2protracker.com` (and subdomains) are allowed. Self-hosted HTTPS or localhost URLs require enabling **Allow custom Sync URL hosts** in Settings.

## Development

### Run Core & CLI Tests (No GUI Libraries Needed)

```bash
cargo test --workspace
cargo run --package d2pt-grid-sync-cli -- discover
```

### Run / Build the Tauri v2 Desktop App

Install [Tauri v2 prerequisites](https://v2.tauri.app/start/prerequisites/) for your OS (on Ubuntu/Debian Linux: `libwebkit2gtk-4.1-dev`, `libayatana-appindicator3-dev`, `librsvg2-dev`, `patchelf`, `pkg-config`), then:

```bash
cargo install tauri-cli --version "^2"
cargo tauri dev
# or build installers:
cargo tauri build
```

## Release Channels

- `vX.Y.Z-beta.N` → **Beta** prerelease (`channel-beta`)
- `vX.Y.Z-rc.N` → **Release Candidate** prerelease (`channel-rc`)
- `vX.Y.Z` → **Stable** release (`latest`)

## License

MIT — see [LICENSE](LICENSE).

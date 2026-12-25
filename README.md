# D2PT Hero Grid Sync

Automatically keeps your Dota 2 hero pick screen grids up to date with **[Dota2ProTracker](https://dota2protracker.com/meta-hero-grids)** — without erasing your own custom grids.

<p align="center">
  <img src="docs/app-screenshot.png" alt="D2PT Hero Grid Sync desktop app" width="600" />
</p>

## Download

Get the latest version from **[GitHub Releases](https://github.com/dota2protracker/d2pt-hero-grid-syncer/releases)** — no coding or setup tools needed:

- **Windows (easiest — no install needed):** Download **`D2PT-Hero-Grid-Sync-windows-x86_64-portable.exe`** and double-click it to run. *(Or download the `*-setup.exe` installer if you prefer a normal Start Menu install.)*
- **macOS:** Download the **`*.dmg`** file (`aarch64` for Apple Silicon M1–M4, `x64` for Intel Macs).
- **Linux:** Download the **`*.AppImage`** or **`*.deb`** file.

> **Windows SmartScreen warning (Beta):** Because beta builds are not code-signed yet, Windows may show *"Windows protected your PC"* the first time you open it. Click **More info → Run anyway** (the full source code is public right here in this repository).

---

## How to Use (30 Seconds)

1. **Choose your Steam account(s)**
   Open the app. It automatically finds your Steam folder and lists your accounts by your Steam display name. Click **Choose** and check the account(s) you play Dota 2 on.
2. **Choose your grids**
   Click **Change** in Step 2:
   - Pick a built-in preset (**D2PT Classic**, **Role Tier List**, or **Pro Meta**), **or**
   - Paste a Sync URL or personal token from **[Dota2ProTracker Hero Grid Studio](https://dota2protracker.com/meta-hero-grids)** into the box and click **Add**.
3. **Click `SYNC NOW`**
   Your hero grids are updated right away. Next time you open Dota 2 and go to the **Heroes** tab, select the D2PT grid from the grid dropdown.

When you close the window, the app keeps running quietly in your **system tray** (near the clock) and checks for meta updates every 30 minutes. Right-click the tray icon anytime to **Open**, **Sync Now**, or **Quit**.

---

## Good to Know

- **Your own grids stay safe:** By default, the app only updates D2PT tabs and keeps any custom hero grids you made in Dota 2.
- **Automatic one-time backup:** Before changing your grids for the first time, the app saves a copy of your original grid file as `hero_grid_config.backup.json` in the same folder and never overwrites it. To revert anytime, open **Advanced options → Steam & backups** and click **Restore**.
- **Safe while playing:** If Dota 2 is open, the app waits until you close the game before updating the file so Dota 2 / Steam Cloud won't overwrite it.
- **100% VAC-safe:** This tool only edits Dota 2's standard local hero grid file (the exact same file Dota's built-in Hero Grid Editor uses). It never attaches to Dota 2, reads game memory, or modifies game binaries.
- **Start with Windows/macOS (optional):** Open **Advanced options → Settings** and turn on **Start when I log in** if you never want to think about updating grids again.

---

## For Developers

### Repository Layout

```text
crates/
  sync-core/   Pure Rust sync engine (Steam discovery, VDF parser, Valve v3 validator, merge, backups, HTTP client)
  cli/         Headless CLI binary (`d2pt-grid-sync`) built on `sync-core`
src-tauri/     Tauri v2 desktop wrapper (tray icon, autostart, background scheduler, IPC commands, updater)
ui/            Zero-framework HTML/CSS/JS desktop interface
presets.json   Built-in D2PT preset definitions (overridable via `<config_dir>/presets.json`)
.github/       Cross-platform CI & tagged release workflows (Windows, Linux, macOS)
```

### Sync URL Contract

A Sync URL returns a valid Valve `version: 3` `hero_grid_config.json` payload:

- **Public preset URLs:** `https://dota2protracker.com/meta-hero-grids/sync/preset/<slug>.json` (`d2pt-classic`, `role-tier-list`, `pro-meta`)
- **Personal capability URLs:** `https://dota2protracker.com/meta-hero-grids/sync/<token>.json` (users can also paste just the raw token or a Studio share URL)
- **Optional response headers:** `ETag`, `X-D2PT-Patch`, `X-D2PT-Source-Name`, `X-D2PT-Schema`

By default, only HTTPS URLs on `dota2protracker.com` (and subdomains) are allowed across initial requests and all HTTP redirects. Self-hosted HTTPS or localhost URLs require enabling **Allow Sync URLs from other sites** in **Advanced options → Settings**.

### Build & Test from Source

Building from source requires **Rust 1.98 or newer** and a **stable Go toolchain** (used by the browser-compatible HTTP client).

```bash
# Run core & CLI tests (no GUI libraries needed)
cargo test --workspace
cargo run --package d2pt-grid-sync-cli -- discover
```

To run or build the Tauri v2 desktop app, install [Tauri v2 prerequisites](https://v2.tauri.app/start/prerequisites/) for your OS (on Ubuntu/Debian Linux: `libwebkit2gtk-4.1-dev`, `libayatana-appindicator3-dev`, `librsvg2-dev`, `patchelf`, `pkg-config`), then:

```bash
cargo install tauri-cli --version "^2"
cargo tauri dev
# or build installers:
cargo tauri build
```

### Release Channels

- `vX.Y.Z-beta.N` → **Beta** prerelease (`channel-beta`)
- `vX.Y.Z-rc.N` → **Release Candidate** prerelease (`channel-rc`)
- `vX.Y.Z` → **Stable** release (`latest`)

## License

MIT — see [LICENSE](LICENSE).

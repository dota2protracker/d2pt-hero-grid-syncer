# Changelog

## v0.1.0-beta.1

- Initial Tauri v2 desktop app and headless `d2pt-grid-sync` CLI release.
- Automatic local Steam installation and profile discovery via `loginusers.vdf`.
- Built-in D2PT preset selector backed by `presets.json` (`d2pt-classic`, `role-tier-list`, `pro-meta`) plus support for pasting full Sync URLs, Studio share links, or personal tokens.
- Managed Tab Merge and Replace All sync modes with Dota 2 running-process deferral and `ETag` (`304 Not Modified`) polling.
- One-time sibling backup (`hero_grid_config.backup.json`) in the profile's `570/remote/cfg` folder with one-click restore.
- Security hardening: redirect-hop host/HTTPS validation, Steam3 ID path-traversal checks, symlink checks, token redaction, abuse rate/count limits, and least-privilege Tauri permissions.

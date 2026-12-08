# Security Policy

## Client Trust Model

D2PT Hero Grid Sync writes to local Steam configuration files (`userdata/<steam3_id>/570/remote/cfg/hero_grid_config.json`). To keep users safe:

- Remote Sync URLs (and every HTTP redirect hop) are restricted to HTTPS on `dota2protracker.com` by default (custom hosts require explicit opt-in), with embedded URL credentials and control characters rejected.
- Remote payloads are capped at 2 MiB and strictly validated against Valve's `version: 3` `hero_grid_config.json` schema before any disk write.
- Steam profile IDs are strictly validated as positive numeric Steam3 IDs (preventing path traversal), symbolic links are rejected on backup/restore, and personal capability tokens are redacted in logs and masked in the UI.
- All file writes use temp-file-then-atomic-rename, and existing user grids are backed up once as `hero_grid_config.backup.json` in the same folder without being overwritten by subsequent D2PT syncs.
- Tauri frontend capabilities follow least privilege (`core:default` and `dialog:allow-open` only; no arbitrary shell/URL opener).
- Release updates are verified with Ed25519 signatures via Tauri's built-in updater.

## Reporting a Vulnerability

Please report security issues privately via GitHub Security Advisories on this repository rather than opening a public issue.

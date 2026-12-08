# AI Maintenance & Release Guide (`AGENTS.md`)

This repository is designed to be **AI-managed** from issue triage through beta/RC releases, with deterministic CI gates and strict binary supply-chain guardrails.

## Architecture Boundaries

- Put **all business logic** (Steam discovery, VDF parsing, Valve v3 validation, tab merging, backup/restore, HTTP syncing, config/state persistence) in `crates/sync-core/`.
- Keep `src-tauri/` a thin IPC + tray + scheduler + updater wrapper over `d2pt-sync-core`.
- Keep `ui/` framework-free vanilla HTML/CSS/JS (no `npm` / `node_modules` unless explicitly approved).

## Mandatory Pre-Merge Checks

Every PR (AI-authored or community-authored) must pass:
1. `cargo fmt --all -- --check`
2. `cargo clippy --workspace --all-targets -- -D warnings`
3. `cargo test --workspace`
4. Cross-platform `src-tauri` clippy/check on Windows, Linux, and macOS (`.github/workflows/ci.yml`)

When fixing any bug in VDF parsing, grid validation, tab merging, backups, or Dota deferral, **add a deterministic regression test in `crates/sync-core`** first.

## Release Workflow (`beta` → `rc` → `stable`)

1. Bump the version consistently across all three files:
   - `Cargo.toml` (`[workspace.package].version`)
   - `src-tauri/Cargo.toml` (`[package].version`)
   - `src-tauri/tauri.conf.json` (`version`)
2. Follow SemVer prerelease naming:
   - Beta: `v0.1.0-beta.1`, `v0.1.0-beta.2`
   - Release Candidate: `v0.1.0-rc.1`
   - Stable: `v0.1.0`
3. Push the git tag (`git tag v... && git push origin v...`). `.github/workflows/release.yml` automatically:
   - Builds Windows, Linux, and macOS desktop installers + CLI binaries.
   - Signs updater bundles with `TAURI_SIGNING_PRIVATE_KEY` (stored only in GitHub Actions Secrets).
   - Publishes prereleases for `-beta` and `-rc` and updates the rolling `channel-beta` / `channel-rc` updater manifests.
   - Routes `stable` publication through the `stable-release` GitHub Environment (configure required reviewers there if a human 1-click sign-off is desired).

## Security Guardrails (Non-Negotiable)

- **Never** run untrusted external PR code inside workflows with access to `TAURI_SIGNING_PRIVATE_KEY` or code-signing certificates (`pull_request_target` must never check out PR head code).
- **Never** commit private signing keys, `.env` files, or user Steam tokens.
- Keep `allow_custom_hosts = false` by default and preserve strict Valve v3 payload validation + 2 MiB payload size limits in `crates/sync-core/src/grid.rs` and `http.rs`.

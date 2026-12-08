# Contributing

Thanks for helping improve **D2PT Hero Grid Sync**!

## Getting Started

1. Fork the repository and create a feature/bugfix branch from `main`.
2. Run core tests (works on any OS without GUI dependencies):
   ```bash
   cargo fmt --all -- --check
   cargo clippy --workspace --all-targets -- -D warnings
   cargo test --workspace
   ```
3. If modifying `src-tauri/` or `ui/`, test the desktop app with `cargo tauri dev`.
4. Open a Pull Request describing the change and how it was tested.

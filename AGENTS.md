# AGENTS.md — hd2-mod-manager

Project-level engineering guidelines for AI coding agents working on this repository.

## Architecture & Invariants

- **Desktop Host & Core Engine**: Tauri 2 + pure Rust (`src-tauri/src/core/`), Windows 11 native WebView2 (DirectWrite GPU + Mica).
- **Frontend UI**: React 19 + TypeScript + Tailwind CSS v4 + Radix UI + Motion + Lucide icons + Sonner toasts.
- **Data Format Compatibility**: Fully compatible with existing `HD2MM` data directories (`config.yml`, `settings.yml`, `auth.json`, `favorites.json`, `mod_locks.yml`, `war_status_cache.json`, `deploy_state.json`, `mods/<id>/mod.yml`, `mods/<id>/options.yml`, and legacy `mods/mod_name.json` / `mods/mod_list.json`).
- **Two-Stage Zero-Copy Deployment**:
  - Import stage copies archives/folders into the manager's local `mods/<id>/` directory so source downloads can be deleted safely.
  - Deploy stage uses NTFS hardlinks (`std::fs::hard_link`) + incremental diff when source and game `data/` share the same volume, falling back to file copy across volumes.
- **System Browser Auth**: No embedded browser engine; use `tauri-plugin-opener` (`ShellExecuteW`) for system browser auth and `nxm://` protocol handoff.
- **Unified Layout Primitives**: All top-level views must use `<PageShell>` (`src/components/layout/PageShell.tsx`) to maintain consistent header heights and spacing.

## Common Commands

- Frontend dev server: `pnpm dev`
- Type-check & frontend build: `pnpm build`
- Rust unit tests: `cargo test --manifest-path src-tauri/Cargo.toml`
- Release desktop binary: `pnpm tauri:build` (outputs `src-tauri/target/release/hd2mm.exe`)

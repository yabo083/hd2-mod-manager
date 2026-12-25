# HD2MM — Helldivers 2 Mod Manager

A fast, minimalist, GPU-accelerated **Helldivers 2** Mod Manager built with **Tauri 2 (Rust)**, **React 19**, **Tailwind CSS v4**, **Radix UI**, and **Motion**.

一款轻量、极简、原生 GPU 加速的《绝地潜兵2》Mod 管理器。

## Highlights / 核心特性

- **Zero-Copy Incremental Deployment (NTFS Hardlinks)**  
  Two-stage isolation: imported mods (`.zip` / `.7z` / `.rar` / folder / drag-and-drop) are safely stored inside your local `mods/` library, while deploying to `Helldivers 2/data` uses **NTFS hardlinks + incremental diff** — **0 bytes written**, **0 duplicate disk space**, millisecond sync (automatically falls back to copy across drives).
- **Interactive Archive Conflict Timeline (`<ConflictTimeline />`)**  
  Visualizes shared Archive Hash `patch_N` load order priority, collapses consecutive slots per mod, highlights the active mod, and lets you jump straight to conflicting mods with one click.
- **Built-in Dual-Source Marketplace (Nexus Mods & AyakaMods)**  
  Browse Helldivers 2 mods with real categories, search history & state persistence, cross-site Favorites (`favorites.json`), installed status detection, bounded disk LRU + 14-day TTL cover thumbnail cache, direct authorized downloads, and native Windows `nxm://` protocol handling.
- **Native Windows 11 Visual Craft**  
  Frameless Win11 Mica chrome, DirectWrite crisp typography, Obsidian / Ivory monochrome + Super Earth Gold design system, pointer-based 120 FPS spring drag-to-reorder, and a ~15 MB single standalone executable.
- **Drop-In Data Compatibility**  
  Auto-discovers Steam library installations via `libraryfolders.vdf` and stays 100% compatible with existing `HD2MM` directory layouts (`config.yml`, `mod.yml`, `options.yml`, `mod_locks.yml`, `war_status_cache.json`).

## Development / 开发与构建

### Prerequisites

- Node.js `>= 24` & `pnpm >= 12`
- Rust `>= 1.89` (MSVC toolchain on Windows)

### Commands

```powershell
# Install frontend dependencies
pnpm install

# Run frontend typecheck + production bundle
pnpm build

# Run Rust core unit tests
cargo test --manifest-path src-tauri/Cargo.toml

# Build standalone Windows release binary (src-tauri/target/release/hd2mm.exe)
pnpm tauri:build
```

## License

[MIT](./LICENSE)

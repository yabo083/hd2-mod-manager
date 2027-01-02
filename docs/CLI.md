# HD2MM CLI & MCP Control Plane Reference

HD2MM provides a full headless control plane designed for both **AI coding agents** (mod authoring, automated iteration, diagnostics) and **power users**, sharing one cross-process workspace lock (`hd2mm.lock`) with the desktop GUI.

- **Headless CLI**: `hd2mm --cli [GLOBAL_OPTIONS] <SUBCOMMAND>`
- **Stdio MCP Server**: `hd2mm --mcp` (JSON-RPC 2.0)

---

## Global Options & Output Contract

| Flag | Default | Description |
| :--- | :--- | :--- |
| `--data-dir <PATH>` | Auto (`HD2MM_DATA_DIR` / portable) | Target a specific HD2MM data directory |
| `--format <json\|compact\|table>` | `json` | Output format on `stdout` (`json` pretty, `compact` single-line, `table` aligned text) |
| `-q, --quiet` | `false` | Suppress `stdout` body on success (exit code only) |
| `-h, --help` / `-V, --version` | — | Print help or version and exit `0` |

### Exit Codes & Error Envelope

Errors are always written as strict JSON to `stderr`:

```json
{ "ok": false, "code": "NOT_FOUND", "error": "未找到 Mod：foo" }
```

| Exit Code | `code` | Meaning |
| :--- | :--- | :--- |
| `0` | — | Success |
| `1` | `INTERNAL_ERROR` | Runtime / I/O / archive extraction failure |
| `2` | `INVALID_ARGS` | Invalid CLI syntax, flag combination, or parameter value |
| `3` | `NOT_FOUND` | Unknown `mod_id`, `group_id`, `profile_id`, option ID, or missing source file |
| `4` | `CONFLICT` | Precondition failure (duplicate collision under `--on-duplicate fail`, workspace lock busy, unconfigured game `data/` dir) |

---

## Mod Authoring & Agent Iteration Recipes

### 1. One-Command Build -> Replace -> Deploy Loop (Recommended)

```powershell
# Transactionally replace an installed mod from a newly built zip/folder,
# preserve its order/group/options/locks, enable it, and hardlink-deploy to game data:
hd2mm --cli replace MyArmorMod .\build\MyArmorMod.zip --enable --deploy
```

If the HD2MM desktop GUI is open, its live filesystem watcher automatically picks up the update and turns the sync indicator button green (`Applied`).

### 2. First-Time Import with Group + Source Binding + Deploy

```powershell
hd2mm --cli import .\build\MyArmorMod.zip --overwrite --group "护甲与外观" --bind-source --enable --deploy
```

### 3. Inspect a Mod's Payload Files, Conflicts & Option IDs

```powershell
hd2mm --cli inspect MyArmorMod
hd2mm --cli options list MyArmorMod
hd2mm --cli options select MyArmorMod opt_variant_b --deploy
```

### 4. IAS / Local Export Folder Auto-Sync via CLI

```powershell
# Bind IAS main bootstrap to an export directory with a version wildcard:
hd2mm --cli source set IAS_Bootstrap D:\IAS_Exports --pattern "IAS * 引导包.zip" --auto-sync --sync-now

# Check & batch-sync all bound mods that have newer local exports, then deploy:
hd2mm --cli source check --format table
hd2mm --cli source sync --all --deploy
```

### 5. Self-Discover Full Control Surface (for AI Agents)

```powershell
hd2mm --cli schema
```

---

## Full Subcommand Catalog

| Category | Subcommands |
| :--- | :--- |
| **Status & Diff** | `status`, `diff` (`plan`), `list [--enabled\|--disabled] [--group] [--search] [--updates-only]`, `inspect <mod_id>` (`show`), `conflicts [--mod <id>]`, `schema` |
| **Mod Lifecycle** | `import <src...>` (`install`), `replace <mod_id> [src]` (`update`), `remove <mod_id...>` (`delete`) |
| **State & Order** | `toggle (--enable\|--disable) [--deploy] <id...>`, `meta set`, `options list\|select`, `reorder`, `move <id> (--top\|--bottom\|--before\|--after)`, `lock` / `unlock` |
| **Groups** | `group list\|create\|update\|delete\|assign\|unassign\|reorder\|sync-order\|auto-categorize` |
| **Local Sources** | `source get\|set\|clear\|check\|sync` |
| **Deploy & Profiles** | `deploy [--dry-run]`, `purge [--dry-run]`, `profile list\|save\|switch\|delete`, `loadout export\|import`, `export`, `config get\|set` |

---

## MCP Tool Parity (`hd2mm --mcp`)

22 core mod-management primitives are exposed over standard Stdio JSON-RPC 2.0 MCP:
`hd2mm_get_status`, `hd2mm_get_diff`, `hd2mm_list_mods`, `hd2mm_inspect_mod`, `hd2mm_get_conflicts`, `hd2mm_import_mod`, `hd2mm_replace_mod`, `hd2mm_delete_mods`, `hd2mm_toggle_mods`, `hd2mm_update_mod_meta`, `hd2mm_set_mod_options`, `hd2mm_reorder_mods`, `hd2mm_move_mod`, `hd2mm_manage_locks`, `hd2mm_manage_groups`, `hd2mm_manage_local_source`, `hd2mm_deploy`, `hd2mm_purge`, `hd2mm_list_profiles`, `hd2mm_switch_profile`, `hd2mm_export_loadout`, `hd2mm_export_mods`.

CLI-only host utilities (`config get|set`, `profile save|delete`, `loadout import`, `options list`, and `schema`) are available directly via `hd2mm --cli`.

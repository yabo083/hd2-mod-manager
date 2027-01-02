//! Unified Agent Control Plane & Stdio JSON-RPC 2.0 MCP Server (`hd2mm --mcp`).
//!
//! All mutating operations execute under the cross-process `hd2mm.lock` workspace write lock
//! (`with_agent_lock`), ensuring safe concurrency between `--cli`, `--mcp`, and a live GUI.
//! Both `core::cli` (`hd2mm --cli`) and `run_mcp_server` (`hd2mm --mcp`) dispatch into the
//! single-source-of-truth [`execute_tool`] engine below.

use std::collections::HashSet;
use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{json, Value};

use crate::core::config;
use crate::core::deploy;
use crate::core::exporter;
use crate::core::groups;
use crate::core::importer::{self, DuplicateImportAction};
use crate::core::local_source;
use crate::core::locks;
use crate::core::models::OptionGroup;
use crate::core::options;
use crate::core::paths::AppPaths;
use crate::core::profiles;
use crate::core::repository;
use crate::core::safety;
use crate::core::store;

/// Maximum bytes allowed per JSON-RPC stdio line (1 MiB) to prevent memory exhaustion.
pub const MAX_MCP_LINE_BYTES: usize = 1024 * 1024;

/// Budget for acquiring the cross-process HD2MM workspace write lock in `--cli` / `--mcp`.
const AGENT_LOCK_TIMEOUT: Duration = Duration::from_secs(10);

/// Deterministic CLI exit codes following POSIX / `gh` / `kubectl` conventions.
pub const EXIT_OK: i32 = 0;
pub const EXIT_ERROR: i32 = 1;
pub const EXIT_INVALID_ARGS: i32 = 2;
pub const EXIT_NOT_FOUND: i32 = 3;
pub const EXIT_CONFLICT: i32 = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentErrorKind {
    Internal,
    InvalidArgs,
    NotFound,
    Conflict,
}

#[derive(Debug, Clone)]
pub struct AgentError {
    pub kind: AgentErrorKind,
    pub message: String,
}

impl AgentError {
    pub fn internal(msg: impl Into<String>) -> Self {
        let message = msg.into();
        let kind = if message == store::LOCK_BUSY_MESSAGE {
            AgentErrorKind::Conflict
        } else {
            AgentErrorKind::Internal
        };
        Self { kind, message }
    }

    pub fn invalid_args(msg: impl Into<String>) -> Self {
        Self {
            kind: AgentErrorKind::InvalidArgs,
            message: msg.into(),
        }
    }

    pub fn not_found(msg: impl Into<String>) -> Self {
        Self {
            kind: AgentErrorKind::NotFound,
            message: msg.into(),
        }
    }

    pub fn conflict(msg: impl Into<String>) -> Self {
        Self {
            kind: AgentErrorKind::Conflict,
            message: msg.into(),
        }
    }

    pub fn exit_code(&self) -> i32 {
        match self.kind {
            AgentErrorKind::Internal => EXIT_ERROR,
            AgentErrorKind::InvalidArgs => EXIT_INVALID_ARGS,
            AgentErrorKind::NotFound => EXIT_NOT_FOUND,
            AgentErrorKind::Conflict => EXIT_CONFLICT,
        }
    }

    pub fn code_str(&self) -> &'static str {
        match self.kind {
            AgentErrorKind::Internal => "INTERNAL_ERROR",
            AgentErrorKind::InvalidArgs => "INVALID_ARGS",
            AgentErrorKind::NotFound => "NOT_FOUND",
            AgentErrorKind::Conflict => "CONFLICT",
        }
    }
}

impl From<String> for AgentError {
    fn from(message: String) -> Self {
        Self::internal(message)
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum BoundedLine {
    Eof,
    Line(String),
    TooLong,
}

/// Read a single `\n`-terminated line from `reader` without allocating more than `max_bytes`.
/// When a line exceeds `max_bytes`, the remainder up to the next `\n` (or EOF) is drained
/// safely so subsequent requests on the stream remain framed.
pub fn read_bounded_line<R: BufRead>(reader: &mut R, max_bytes: usize) -> io::Result<BoundedLine> {
    let mut buf = Vec::new();
    let mut exceeded = false;
    loop {
        let chunk = reader.fill_buf()?;
        if chunk.is_empty() {
            if exceeded {
                return Ok(BoundedLine::TooLong);
            }
            if buf.is_empty() {
                return Ok(BoundedLine::Eof);
            }
            return Ok(BoundedLine::Line(
                String::from_utf8_lossy(&buf).into_owned(),
            ));
        }

        if let Some(nl_pos) = chunk.iter().position(|&b| b == b'\n') {
            let take = nl_pos + 1;
            if !exceeded {
                if buf.len() + nl_pos > max_bytes {
                    exceeded = true;
                } else {
                    buf.extend_from_slice(&chunk[..nl_pos]);
                }
            }
            reader.consume(take);
            if exceeded {
                return Ok(BoundedLine::TooLong);
            }
            if buf.last() == Some(&b'\r') {
                buf.pop();
            }
            return Ok(BoundedLine::Line(
                String::from_utf8_lossy(&buf).into_owned(),
            ));
        }

        let len = chunk.len();
        if !exceeded {
            if buf.len() + len > max_bytes {
                exceeded = true;
                buf.clear();
            } else {
                buf.extend_from_slice(chunk);
            }
        }
        reader.consume(len);
    }
}

/// Run a mutating agent operation under the cross-process HD2MM workspace write lock, so
/// `--mcp` / `--cli` never race the GUI or each other.
pub fn with_agent_lock<T, F>(paths: &AppPaths, f: F) -> Result<T, AgentError>
where
    F: FnOnce() -> Result<T, AgentError>,
{
    let guard = store::acquire_workspace_lock(paths, AGENT_LOCK_TIMEOUT).map_err(AgentError::from)?;
    let out = f();
    drop(guard);
    out
}

/// Build a ready-to-paste `mcpServers` JSON snippet pointing to the current `hd2mm.exe --mcp`.
pub fn build_mcp_config_snippet(paths: &AppPaths) -> String {
    let exe = std::env::current_exe()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|_| "hd2mm.exe".to_string());
    let payload = json!({
        "mcpServers": {
            "hd2mm": {
                "command": exe,
                "args": ["--mcp"],
                "env": {
                    "HD2MM_DATA_DIR": paths.base_dir.to_string_lossy()
                }
            }
        }
    });
    serde_json::to_string_pretty(&payload).unwrap_or_default()
}

/// Legacy wrapper delegating to `core::cli::run_cli` so any existing callers stay compatible.
pub fn run_cli(paths: &AppPaths, args: &[String]) -> i32 {
    crate::core::cli::run_cli(paths, args)
}

/// Run a standard JSON-RPC 2.0 Stdio MCP Server (`hd2mm --mcp`).
pub fn run_mcp_server(paths: &AppPaths) {
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut reader = io::BufReader::new(stdin.lock());
    let mut out = io::BufWriter::new(stdout.lock());

    loop {
        let line = match read_bounded_line(&mut reader, MAX_MCP_LINE_BYTES) {
            Ok(BoundedLine::Eof) | Err(_) => break,
            Ok(BoundedLine::TooLong) => {
                let err_resp = json!({
                    "jsonrpc": "2.0",
                    "id": null,
                    "error": {
                        "code": -32600,
                        "message": format!("Invalid Request: line exceeds {MAX_MCP_LINE_BYTES} byte limit")
                    }
                });
                let _ = writeln!(out, "{err_resp}");
                let _ = out.flush();
                continue;
            }
            Ok(BoundedLine::Line(l)) => l,
        };

        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let req: Value = match serde_json::from_str(trimmed) {
            Ok(v) => v,
            Err(e) => {
                let err_resp = json!({
                    "jsonrpc": "2.0",
                    "id": null,
                    "error": { "code": -32700, "message": format!("Parse error: {e}") }
                });
                let _ = writeln!(out, "{err_resp}");
                let _ = out.flush();
                continue;
            }
        };

        if let Some(resp) = handle_mcp_request(paths, &req) {
            let _ = writeln!(out, "{resp}");
            let _ = out.flush();
        }
    }
}

pub fn handle_mcp_request(paths: &AppPaths, req: &Value) -> Option<Value> {
    if !req.is_object() {
        return Some(json!({
            "jsonrpc": "2.0",
            "id": null,
            "error": { "code": -32600, "message": "Invalid Request: root must be a JSON object" }
        }));
    }
    let id = req.get("id").cloned();
    if let Some(ref id_v) = id {
        if !(id_v.is_string() || id_v.is_number() || id_v.is_null()) {
            return Some(json!({
                "jsonrpc": "2.0",
                "id": null,
                "error": { "code": -32600, "message": "Invalid Request: id must be string, number, or null" }
            }));
        }
    }
    if req.get("jsonrpc").and_then(|v| v.as_str()) != Some("2.0") {
        let resp_id = id.unwrap_or(Value::Null);
        return Some(json!({
            "jsonrpc": "2.0",
            "id": resp_id,
            "error": { "code": -32600, "message": "Invalid Request: jsonrpc must be '2.0'" }
        }));
    }

    let Some(method) = req.get("method").and_then(|v| v.as_str()) else {
        let resp_id = id.unwrap_or(Value::Null);
        return Some(json!({
            "jsonrpc": "2.0",
            "id": resp_id,
            "error": { "code": -32600, "message": "Invalid Request: method must be a string" }
        }));
    };

    if id.is_none() || method.starts_with("notifications/") {
        return None;
    }
    let id_val = id.unwrap();

    match method {
        "initialize" => {
            let requested = req
                .get("params")
                .and_then(|p| p.get("protocolVersion"))
                .and_then(|v| v.as_str())
                .unwrap_or("2024-11-05");
            let negotiated = match requested {
                "2024-11-05" | "2025-03-26" | "2025-06-18" => requested,
                _ => "2024-11-05",
            };
            Some(json!({
                "jsonrpc": "2.0",
                "id": id_val,
                "result": {
                    "protocolVersion": negotiated,
                    "capabilities": { "tools": {} },
                    "serverInfo": {
                        "name": "hd2mm",
                        "version": env!("CARGO_PKG_VERSION")
                    }
                }
            }))
        }
        "ping" => Some(json!({
            "jsonrpc": "2.0",
            "id": id_val,
            "result": {}
        })),
        "tools/list" => Some(json!({
            "jsonrpc": "2.0",
            "id": id_val,
            "result": { "tools": mcp_tool_definitions() }
        })),
        "tools/call" => {
            let Some(params) = req.get("params").and_then(|v| v.as_object()) else {
                return Some(json!({
                    "jsonrpc": "2.0",
                    "id": id_val,
                    "error": { "code": -32602, "message": "Invalid params: object expected" }
                }));
            };
            let Some(tool_name) = params.get("name").and_then(|v| v.as_str()) else {
                return Some(json!({
                    "jsonrpc": "2.0",
                    "id": id_val,
                    "error": { "code": -32602, "message": "Invalid params: missing tool name" }
                }));
            };
            let tool_args = match params.get("arguments") {
                None => json!({}),
                Some(v) if v.is_object() => v.clone(),
                Some(_) => {
                    return Some(json!({
                        "jsonrpc": "2.0",
                        "id": id_val,
                        "error": { "code": -32602, "message": "Invalid params: arguments must be an object" }
                    }));
                }
            };
            if !is_known_tool(tool_name) {
                return Some(json!({
                    "jsonrpc": "2.0",
                    "id": id_val,
                    "error": { "code": -32602, "message": format!("Unknown tool: {tool_name}") }
                }));
            }
            match execute_tool(paths, tool_name, &tool_args) {
                Ok(data) => Some(json!({
                    "jsonrpc": "2.0",
                    "id": id_val,
                    "result": {
                        "content": [{
                            "type": "text",
                            "text": serde_json::to_string_pretty(&data).unwrap_or_default()
                        }],
                        "isError": false
                    }
                })),
                Err(err) => Some(json!({
                    "jsonrpc": "2.0",
                    "id": id_val,
                    "result": {
                        "content": [{ "type": "text", "text": err.message }],
                        "isError": true
                    }
                })),
            }
        }
        _ => Some(json!({
            "jsonrpc": "2.0",
            "id": id_val,
            "error": { "code": -32601, "message": format!("Method not found: {method}") }
        })),
    }
}

pub fn is_known_tool(name: &str) -> bool {
    matches!(
        name,
        "hd2mm_get_status"
            | "hd2mm_get_diff"
            | "hd2mm_list_mods"
            | "hd2mm_inspect_mod"
            | "hd2mm_get_conflicts"
            | "hd2mm_import_mod"
            | "hd2mm_replace_mod"
            | "hd2mm_delete_mods"
            | "hd2mm_toggle_mods"
            | "hd2mm_update_mod_meta"
            | "hd2mm_set_mod_options"
            | "hd2mm_reorder_mods"
            | "hd2mm_move_mod"
            | "hd2mm_manage_locks"
            | "hd2mm_manage_groups"
            | "hd2mm_manage_local_source"
            | "hd2mm_deploy"
            | "hd2mm_purge"
            | "hd2mm_list_profiles"
            | "hd2mm_switch_profile"
            | "hd2mm_export_loadout"
            | "hd2mm_export_mods"
    )
}

pub fn mcp_tool_definitions() -> Value {
    json!([
        {
            "name": "hd2mm_get_status",
            "description": "Get Helldivers 2 Mod Manager status: game data dir, NTFS hardlink readiness, detailed deploy diff summary, enabled mod count, total patch files, and archive conflict count.",
            "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false }
        },
        {
            "name": "hd2mm_get_diff",
            "description": "Inspect the full planned deployment file list and exact sync drift breakdown (added/updated, removed, disk-modified, game-dir drifted, mode changed) without modifying disk.",
            "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false }
        },
        {
            "name": "hd2mm_list_mods",
            "description": "List locally installed Helldivers 2 mods with order, enabled status, category, size, lock state, option counts, and local update source status.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "enabled_only": { "type": "boolean", "description": "Return only currently enabled mods." },
                    "disabled_only": { "type": "boolean", "description": "Return only currently disabled mods." },
                    "group": { "type": "string", "description": "Filter by group ID or name (case-insensitive)." },
                    "search": { "type": "string", "description": "Filter by substring matching id/name/author/description/category." },
                    "updates_only": { "type": "boolean", "description": "Return only mods with a pending local update source." }
                },
                "additionalProperties": false
            }
        },
        {
            "name": "hd2mm_inspect_mod",
            "description": "Inspect full details for a single mod by mod_id: metadata, differential option tree, bound local_source status, archive conflicts involving this mod, and resolved payload patch files.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "mod_id": { "type": "string" }
                },
                "required": ["mod_id"],
                "additionalProperties": false
            }
        },
        {
            "name": "hd2mm_get_conflicts",
            "description": "Inspect shared Helldivers 2 Archive Hashes and exact patch_0..patch_N load order priority across enabled mods.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "mod_id": { "type": "string", "description": "Optional filter to conflicts involving this mod_id." }
                },
                "additionalProperties": false
            }
        },
        {
            "name": "hd2mm_import_mod",
            "description": "Import one or more local Mod archives (.zip/.7z/.rar), folders, or HD2MM bundles into the library. Supports duplicate policies (keep_both, overwrite, fail), group assignment, optional local_source binding, immediate enable, and atomic deploy.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "source_paths": { "type": "array", "items": { "type": "string" }, "description": "Local archive or folder paths to import." },
                    "on_duplicate": { "type": "string", "enum": ["keep_both", "overwrite", "fail"] },
                    "name_hint": { "type": "string", "description": "Optional override name when importing a single source." },
                    "category": { "type": "string", "description": "Optional category/group name." },
                    "group": { "type": "string", "description": "Optional target group ID or name." },
                    "enable": { "type": "boolean", "description": "Enable imported mods immediately." },
                    "deploy": { "type": "boolean", "description": "Deploy immediately after import." },
                    "bind_source": { "type": "boolean", "description": "Bind imported local source path for future updates." },
                    "auto_sync": { "type": "boolean", "description": "Enable auto_sync when bind_source is true." },
                    "dry_run": { "type": "boolean", "description": "Inspect conflicts without modifying disk." }
                },
                "required": ["source_paths"],
                "additionalProperties": false
            }
        },
        {
            "name": "hd2mm_replace_mod",
            "description": "Transactionally replace an existing installed Mod in place from a local archive/folder (or from its bound local_source when source_path is omitted), preserving id, display name, order, enabled, group, locks, options, and fallback cover.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "mod_id": { "type": "string" },
                    "source_path": { "type": "string", "description": "Optional archive/folder path; omit to sync from the mod's bound local_source." },
                    "enable": { "type": "boolean", "description": "Ensure the mod is enabled after replacing." },
                    "deploy": { "type": "boolean", "description": "Deploy immediately after replacing." },
                    "dry_run": { "type": "boolean", "description": "Validate target & source without mutating disk." }
                },
                "required": ["mod_id"],
                "additionalProperties": false
            }
        },
        {
            "name": "hd2mm_delete_mods",
            "description": "Permanently remove one or more installed mods from the local library (pruning mod_locks.yml and mod_groups.json), optionally re-deploying.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "mod_ids": { "type": "array", "items": { "type": "string" } },
                    "deploy": { "type": "boolean" },
                    "dry_run": { "type": "boolean" }
                },
                "required": ["mod_ids"],
                "additionalProperties": false
            }
        },
        {
            "name": "hd2mm_toggle_mods",
            "description": "Enable or disable one or more mods by ID (respecting linked mod lock groups). Optionally deploy immediately.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "mod_ids": { "type": "array", "items": { "type": "string" } },
                    "enabled": { "type": "boolean" },
                    "deploy": { "type": "boolean" }
                },
                "required": ["mod_ids", "enabled"],
                "additionalProperties": false
            }
        },
        {
            "name": "hd2mm_update_mod_meta",
            "description": "Partially update metadata fields (name, author, link, category, description) on an installed mod.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "mod_id": { "type": "string" },
                    "name": { "type": "string" },
                    "author": { "type": "string" },
                    "link": { "type": "string" },
                    "category": { "type": "string" },
                    "description": { "type": "string" }
                },
                "required": ["mod_id"],
                "additionalProperties": false
            }
        },
        {
            "name": "hd2mm_set_mod_options",
            "description": "Select or deselect differential option choices on a mod by choice ID (respecting single-select radio vs multi-select groups), optionally deploying immediately.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "mod_id": { "type": "string" },
                    "select": { "type": "array", "items": { "type": "string" } },
                    "deselect": { "type": "array", "items": { "type": "string" } },
                    "deploy": { "type": "boolean" }
                },
                "required": ["mod_id"],
                "additionalProperties": false
            }
        },
        {
            "name": "hd2mm_reorder_mods",
            "description": "Set exact mod load order using a list of mod IDs (higher index overrides lower index on shared archives).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "ordered_ids": { "type": "array", "items": { "type": "string" } },
                    "deploy": { "type": "boolean" }
                },
                "required": ["ordered_ids"],
                "additionalProperties": false
            }
        },
        {
            "name": "hd2mm_move_mod",
            "description": "Move a single mod relative to load order: top, bottom, before another mod_id, or after another mod_id.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "mod_id": { "type": "string" },
                    "position": { "type": "string", "enum": ["top", "bottom", "before", "after"] },
                    "target_id": { "type": "string", "description": "Required when position is 'before' or 'after'." },
                    "deploy": { "type": "boolean" }
                },
                "required": ["mod_id", "position"],
                "additionalProperties": false
            }
        },
        {
            "name": "hd2mm_manage_locks",
            "description": "Link (lock) or unlink (unlock) mods in mod_locks.yml so locked mods toggle together.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "action": { "type": "string", "enum": ["lock", "unlock"] },
                    "mod_ids": { "type": "array", "items": { "type": "string" } }
                },
                "required": ["action", "mod_ids"],
                "additionalProperties": false
            }
        },
        {
            "name": "hd2mm_manage_groups",
            "description": "List, create, update, delete, reorder, assign/unassign mods, auto-categorize, or sync load order by groups.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "action": { "type": "string", "enum": ["list", "create", "update", "delete", "assign", "unassign", "reorder", "sync_order", "auto_categorize"] },
                    "group_id": { "type": "string" },
                    "name": { "type": "string" },
                    "color": { "type": "string" },
                    "collapsed": { "type": "boolean" },
                    "mod_ids": { "type": "array", "items": { "type": "string" } },
                    "ordered_ids": { "type": "array", "items": { "type": "string" } },
                    "deploy": { "type": "boolean" }
                },
                "required": ["action"],
                "additionalProperties": false
            }
        },
        {
            "name": "hd2mm_manage_local_source",
            "description": "Inspect, bind, unbind, check, or sync local update sources (single archive, build folder, or watched folder + version glob such as IAS exports).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "action": { "type": "string", "enum": ["get", "set", "clear", "check", "sync", "sync_all"] },
                    "mod_id": { "type": "string" },
                    "path": { "type": "string" },
                    "pattern": { "type": "string" },
                    "auto_sync": { "type": "boolean" },
                    "sync_now": { "type": "boolean" },
                    "deploy": { "type": "boolean" }
                },
                "required": ["action"],
                "additionalProperties": false
            }
        },
        {
            "name": "hd2mm_deploy",
            "description": "Run incremental NTFS hardlink deployment (zero disk writes on same drive) to sync enabled mods into Helldivers 2/data. Pass dry_run=true to preview planned files without modifying disk.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "dry_run": { "type": "boolean", "description": "If true, compute and return the deploy plan without touching game files." }
                },
                "additionalProperties": false
            }
        },
        {
            "name": "hd2mm_purge",
            "description": "Remove all deployed *.patch_* files from Helldivers 2/data while keeping the local mod library intact. Pass dry_run=true to list files that would be removed.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "dry_run": { "type": "boolean", "description": "If true, list matching patch files without deleting anything." }
                },
                "additionalProperties": false
            }
        },
        {
            "name": "hd2mm_list_profiles",
            "description": "List saved Mod Profiles.",
            "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false }
        },
        {
            "name": "hd2mm_switch_profile",
            "description": "Switch active mod loadout to a saved profile by profile_id, optionally deploying immediately.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "profile_id": { "type": "string" },
                    "deploy": { "type": "boolean" }
                },
                "required": ["profile_id"],
                "additionalProperties": false
            }
        },
        {
            "name": "hd2mm_export_loadout",
            "description": "Export current enabled mod loadout (order, links, selected options) as a structured JSON document.",
            "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false }
        },
        {
            "name": "hd2mm_export_mods",
            "description": "Export one or more installed mods as standard HD2 mod loader packages (single zip, folder, batch separate zips, or a single bundle zip with manifest.json).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "mod_ids": { "type": "array", "items": { "type": "string" } },
                    "dest_path": { "type": "string", "description": "Target .zip file path (for zip/bundle_zip) or target directory path (for folder/separate_zips)." },
                    "output_mode": { "type": "string", "enum": ["zip", "folder", "separate_zips", "bundle_zip"] },
                    "payload_mode": { "type": "string", "enum": ["full", "selected"] }
                },
                "required": ["mod_ids", "dest_path", "output_mode"],
                "additionalProperties": false
            }
        }
    ])
}

/// Helper: require a valid configured game `data/` directory up front whenever `deploy == true`.
fn require_deploy_dir_if(paths: &AppPaths, do_deploy: bool) -> Result<Option<PathBuf>, AgentError> {
    if !do_deploy {
        return Ok(None);
    }
    let dir = config::load_install_dir(paths)
        .filter(|p| p.is_dir())
        .ok_or_else(|| {
            AgentError::conflict("未配置有效的 Helldivers 2 data 目录，已中止需要部署的操作")
        })?;
    Ok(Some(dir))
}

fn parse_string_array_arg(args: &Value, key: &str, allow_empty: bool) -> Result<Vec<String>, AgentError> {
    let arr = args
        .get(key)
        .and_then(|v| v.as_array())
        .ok_or_else(|| AgentError::invalid_args(format!("{key} 必须是字符串数组")))?;
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let s = item
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| AgentError::invalid_args(format!("{key} 中包含非字符串或空项")))?;
        out.push(s.to_string());
    }
    if !allow_empty && out.is_empty() {
        return Err(AgentError::invalid_args(format!("{key} 不能为空")));
    }
    Ok(out)
}

fn parse_mod_ids_arg(args: &Value, key: &str) -> Result<Vec<String>, AgentError> {
    let raw = parse_string_array_arg(args, key, false)?;
    for id in &raw {
        safety::validate_mod_id(id).map_err(AgentError::invalid_args)?;
    }
    Ok(raw)
}

fn resolve_group_id_by_ref(paths: &AppPaths, raw_ref: &str) -> Option<String> {
    let needle = raw_ref.trim();
    if needle.is_empty() {
        return None;
    }
    let all = groups::list_groups(paths, None);
    if let Some(g) = all.iter().find(|g| g.id == needle) {
        return Some(g.id.clone());
    }
    all.iter()
        .find(|g| g.name.eq_ignore_ascii_case(needle))
        .map(|g| g.id.clone())
}

fn collect_choice_ids(groups_list: &[OptionGroup], out: &mut HashSet<String>) {
    for g in groups_list {
        for c in &g.choices {
            out.insert(c.id.clone());
            if !c.children.is_empty() {
                collect_choice_ids(&c.children, out);
            }
        }
    }
}

fn apply_option_selection_recursive(
    groups_list: &mut [OptionGroup],
    select_set: &HashSet<String>,
    deselect_set: &HashSet<String>,
) -> Result<(), AgentError> {
    for g in groups_list {
        if !g.multiple {
            let matched_selects: Vec<String> = g
                .choices
                .iter()
                .filter(|c| select_set.contains(&c.id))
                .map(|c| c.id.clone())
                .collect();
            if matched_selects.len() > 1 {
                return Err(AgentError::invalid_args(format!(
                    "单选分组「{}」不能同时选中多个选项：{}",
                    g.name,
                    matched_selects.join(", ")
                )));
            }
            if let Some(chosen) = matched_selects.first() {
                for c in &mut g.choices {
                    c.selected = c.id == *chosen;
                }
            } else {
                for c in &mut g.choices {
                    if deselect_set.contains(&c.id) {
                        c.selected = false;
                    }
                }
            }
        } else {
            for c in &mut g.choices {
                if select_set.contains(&c.id) {
                    c.selected = true;
                } else if deselect_set.contains(&c.id) {
                    c.selected = false;
                }
            }
        }
        for c in &mut g.choices {
            if !c.children.is_empty() {
                apply_option_selection_recursive(&mut c.children, select_set, deselect_set)?;
            }
        }
    }
    Ok(())
}

/// Execute any HD2MM control-plane tool (shared by `--cli` and `--mcp`).
pub fn execute_tool(paths: &AppPaths, name: &str, args: &Value) -> Result<Value, AgentError> {
    match name {
        "hd2mm_get_status" => {
            let settings = config::load_settings(paths);
            let install_dir = config::load_install_dir(paths);
            let mods = repository::list_mods(paths);
            let plan = deploy::build_plan(paths, Some(&mods));
            let diff = deploy::compute_diff(
                paths,
                install_dir.as_deref(),
                &settings.deploy_mode,
                &plan,
            );
            let local_updates = mods
                .iter()
                .filter(|m| {
                    m.local_source_status
                        .as_ref()
                        .is_some_and(|s| s.state == "update_available")
                })
                .count();
            Ok(json!({
                "base_dir": paths.base_dir.to_string_lossy(),
                "install_dir": install_dir.as_ref().map(|p| p.to_string_lossy().to_string()),
                "can_hardlink": deploy::can_hardlink(paths, install_dir.as_deref()),
                "is_dirty": diff.state == "dirty",
                "diff": diff,
                "enabled_mod_count": plan.enabled_mod_count,
                "total_mod_count": mods.len(),
                "total_patch_files": plan.files.len(),
                "total_bytes": plan.total_bytes,
                "conflict_count": plan.conflicts.len(),
                "local_updates_available": local_updates
            }))
        }
        "hd2mm_get_diff" => {
            let settings = config::load_settings(paths);
            let install_dir = config::load_install_dir(paths);
            let mods = repository::list_mods(paths);
            let plan = deploy::build_plan(paths, Some(&mods));
            let diff = deploy::compute_diff(
                paths,
                install_dir.as_deref(),
                &settings.deploy_mode,
                &plan,
            );
            let planned: Vec<Value> = plan
                .files
                .iter()
                .map(|f| {
                    json!({
                        "target_name": f.target_name,
                        "mod_id": f.mod_id,
                        "mod_name": f.mod_name,
                        "archive_hash": f.archive_hash,
                        "patch_number": f.patch_number,
                        "size": f.size
                    })
                })
                .collect();
            Ok(json!({
                "install_dir": install_dir.as_ref().map(|p| p.to_string_lossy().to_string()),
                "deploy_mode": settings.deploy_mode,
                "can_hardlink": deploy::can_hardlink(paths, install_dir.as_deref()),
                "is_dirty": diff.state == "dirty",
                "diff": diff,
                "total_files": plan.files.len(),
                "total_bytes": plan.total_bytes,
                "conflict_count": plan.conflicts.len(),
                "files": planned
            }))
        }
        "hd2mm_list_mods" => {
            let enabled_only = args
                .get("enabled_only")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let disabled_only = args
                .get("disabled_only")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let updates_only = args
                .get("updates_only")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let search = args
                .get("search")
                .and_then(|v| v.as_str())
                .map(|s| s.trim().to_lowercase())
                .filter(|s| !s.is_empty());
            let group_filter = args
                .get("group")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty());

            let all_mods = repository::list_mods(paths);
            let group_member_set: Option<HashSet<String>> = if let Some(gref) = group_filter {
                let all_groups = groups::list_groups(paths, Some(&all_mods));
                if gref.eq_ignore_ascii_case("default") || gref == "__default__" {
                    let claimed: HashSet<&str> = all_groups
                        .iter()
                        .flat_map(|g| g.mod_ids.iter().map(String::as_str))
                        .collect();
                    Some(
                        all_mods
                            .iter()
                            .filter(|m| !claimed.contains(m.id.as_str()))
                            .map(|m| m.id.clone())
                            .collect(),
                    )
                } else if let Some(found) = all_groups
                    .iter()
                    .find(|g| g.id == gref || g.name.eq_ignore_ascii_case(gref))
                {
                    Some(found.mod_ids.iter().cloned().collect())
                } else {
                    return Err(AgentError::not_found(format!("未找到分组：{gref}")));
                }
            } else {
                None
            };

            let mods: Vec<_> = all_mods
                .into_iter()
                .filter(|m| {
                    if enabled_only && !m.enabled {
                        return false;
                    }
                    if disabled_only && m.enabled {
                        return false;
                    }
                    if updates_only
                        && m.local_source_status
                            .as_ref()
                            .is_none_or(|s| s.state != "update_available")
                    {
                        return false;
                    }
                    if let Some(ref set) = group_member_set {
                        if !set.contains(&m.id) {
                            return false;
                        }
                    }
                    if let Some(ref kw) = search {
                        let hay = format!(
                            "{} {} {} {} {}",
                            m.id, m.name, m.author, m.description, m.category
                        )
                        .to_lowercase();
                        if !hay.contains(kw) {
                            return false;
                        }
                    }
                    true
                })
                .collect();
            serde_json::to_value(mods).map_err(|e| AgentError::internal(e.to_string()))
        }
        "hd2mm_inspect_mod" => {
            let mod_id = args
                .get("mod_id")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| AgentError::invalid_args("缺少 mod_id"))?;
            safety::validate_mod_id(mod_id).map_err(AgentError::invalid_args)?;
            let meta = repository::get_mod(paths, mod_id)
                .ok_or_else(|| AgentError::not_found(format!("未找到 Mod：{mod_id}")))?;
            let opt_groups = options::load_groups(paths, mod_id);
            let all_mods = repository::list_mods(paths);
            let plan = deploy::build_plan(paths, Some(&all_mods));
            let conflicts: Vec<_> = plan
                .conflicts
                .into_iter()
                .filter(|c| c.entries.iter().any(|e| e.mod_id == mod_id))
                .collect();
            let mod_group = groups::list_groups(paths, Some(&all_mods))
                .into_iter()
                .find(|g| g.mod_ids.iter().any(|id| id == mod_id))
                .map(|g| json!({ "id": g.id, "name": g.name, "color": g.color }));

            // Resolve active payload files even if the mod is currently disabled
            let mut probe_mod = meta.clone();
            probe_mod.enabled = true;
            let single_plan = deploy::build_plan(paths, Some(&[probe_mod]));
            let payload_files: Vec<Value> = single_plan
                .files
                .iter()
                .map(|f| {
                    json!({
                        "target_name": f.target_name,
                        "archive_hash": f.archive_hash,
                        "patch_number": f.patch_number,
                        "size": f.size,
                        "source_path": f.source_path.to_string_lossy()
                    })
                })
                .collect();
            let mut lock_group_ids: Vec<String> = locks::expand_ids(paths, &[mod_id.to_string()])
                .into_iter()
                .collect();
            lock_group_ids.sort();

            Ok(json!({
                "mod": meta,
                "group": mod_group,
                "lock_group_ids": if lock_group_ids.len() > 1 { lock_group_ids } else { Vec::new() },
                "options": opt_groups,
                "conflicts": conflicts,
                "payload_file_count": payload_files.len(),
                "payload_files": payload_files
            }))
        }
        "hd2mm_get_conflicts" => {
            let mod_filter = args
                .get("mod_id")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty());
            if let Some(mid) = mod_filter {
                safety::validate_mod_id(mid).map_err(AgentError::invalid_args)?;
            }
            let mods = repository::list_mods(paths);
            let plan = deploy::build_plan(paths, Some(&mods));
            let filtered: Vec<_> = if let Some(mid) = mod_filter {
                plan.conflicts
                    .into_iter()
                    .filter(|c| c.entries.iter().any(|e| e.mod_id == mid))
                    .collect()
            } else {
                plan.conflicts
            };
            serde_json::to_value(filtered).map_err(|e| AgentError::internal(e.to_string()))
        }
        "hd2mm_import_mod" => {
            let source_strs = parse_string_array_arg(args, "source_paths", false)?;
            let source_paths: Vec<PathBuf> = source_strs.iter().map(PathBuf::from).collect();
            for p in &source_paths {
                if !p.exists() {
                    return Err(AgentError::not_found(format!(
                        "导入源不存在：{}",
                        p.display()
                    )));
                }
            }
            let on_dup_raw = args
                .get("on_duplicate")
                .and_then(|v| v.as_str())
                .unwrap_or("keep_both")
                .trim()
                .to_ascii_lowercase();
            let fail_on_dup = match on_dup_raw.as_str() {
                "keep_both" | "overwrite" => false,
                "fail" => true,
                other => {
                    return Err(AgentError::invalid_args(format!(
                        "无效的 on_duplicate 策略：{other}（可选 keep_both / overwrite / fail）"
                    )));
                }
            };
            let dup_action = DuplicateImportAction::parse(&on_dup_raw);
            let name_hint = args
                .get("name_hint")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty());
            if name_hint.is_some() && source_paths.len() > 1 {
                return Err(AgentError::invalid_args(
                    "--name 仅在导入单个源时可用".to_string(),
                ));
            }
            if name_hint.is_some() && importer::is_bundle_source(&source_paths[0]) {
                return Err(AgentError::invalid_args(
                    "合集压缩包（hd2mm_bundle.json）不支持 --name 覆盖名称",
                ));
            }
            let category = args
                .get("category")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .unwrap_or("");
            let group_ref = args
                .get("group")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let do_enable = args.get("enable").and_then(|v| v.as_bool()).unwrap_or(false);
            let do_deploy = args.get("deploy").and_then(|v| v.as_bool()).unwrap_or(false);
            let bind_source = args
                .get("bind_source")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let auto_sync = args
                .get("auto_sync")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let dry_run = args
                .get("dry_run")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);

            if bind_source {
                for p in &source_paths {
                    if importer::is_bundle_source(p) {
                        return Err(AgentError::invalid_args(format!(
                            "合集压缩包不支持 --bind-source：{}",
                            p.display()
                        )));
                    }
                    let abs = if p.is_absolute() {
                        p.clone()
                    } else {
                        std::fs::canonicalize(p).unwrap_or_else(|_| p.clone())
                    };
                    local_source::validate_local_source(paths, &abs.to_string_lossy(), None)
                        .map_err(AgentError::invalid_args)?;
                }
            }

            if let Some(gref) = group_ref {
                if resolve_group_id_by_ref(paths, gref).is_none() {
                    return Err(AgentError::not_found(format!("未找到分组：{gref}")));
                }
            }

            if dry_run {
                let conflicts = importer::inspect_import_conflicts_with_options(
                    paths,
                    &source_paths,
                    name_hint,
                    fail_on_dup,
                );
                return Ok(json!({
                    "dry_run": true,
                    "source_paths": source_strs,
                    "on_duplicate": on_dup_raw,
                    "conflict_count": conflicts.len(),
                    "conflicts": conflicts
                }));
            }

            let deploy_target = require_deploy_dir_if(paths, do_deploy)?;

            let map_import_err = |e: String| -> AgentError {
                if let Some(msg) = e.strip_prefix(importer::DUPLICATE_CONFLICT_PREFIX) {
                    AgentError::conflict(msg.trim())
                } else {
                    AgentError::internal(e)
                }
            };

            with_agent_lock(paths, || {
                let locked_group_id = if let Some(gref) = group_ref {
                    Some(
                        resolve_group_id_by_ref(paths, gref)
                            .ok_or_else(|| AgentError::not_found(format!("未找到分组：{gref}")))?,
                    )
                } else {
                    None
                };

                let mut imported = Vec::new();
                let mut touched_ids: HashSet<String> = HashSet::new();
                for sp in &source_paths {
                    let batch = if let Some(hint) = name_hint {
                        vec![importer::import_mod_with_options(
                            paths,
                            sp,
                            category,
                            dup_action,
                            Some(hint),
                        )
                        .map_err(map_import_err)?]
                    } else {
                        importer::import_mods_or_bundle_with_exclusions(
                            paths,
                            sp,
                            category,
                            dup_action,
                            Some(&touched_ids),
                        )
                        .map_err(map_import_err)?
                    };

                    if bind_source {
                        if batch.len() != 1 {
                            return Err(AgentError::invalid_args(format!(
                                "源「{}」包含 {} 个 Mod，仅单个 Mod 源支持 --bind-source",
                                sp.display(),
                                batch.len()
                            )));
                        }
                        let abs = if sp.is_absolute() {
                            sp.clone()
                        } else {
                            std::fs::canonicalize(sp).unwrap_or_else(|_| sp.clone())
                        };
                        let _ = local_source::bind_local_source(
                            paths,
                            &batch[0].mod_id,
                            &abs.to_string_lossy(),
                            None,
                            auto_sync,
                            true,
                        )
                        .map_err(AgentError::internal)?;
                    }

                    // Apply group + enable incrementally per completed source so a later source
                    // failure never leaves earlier imported mods missing their requested state.
                    let batch_ids: Vec<String> = batch.iter().map(|r| r.mod_id.clone()).collect();
                    if let Some(ref gid) = locked_group_id {
                        groups::assign_mods_to_group(paths, &batch_ids, Some(gid))
                            .map_err(AgentError::internal)?;
                    }
                    if do_enable {
                        let expanded = locks::expand_ids(paths, &batch_ids);
                        for id in expanded {
                            if let Some(mut m) = repository::get_mod(paths, &id) {
                                if !m.enabled {
                                    m.enabled = true;
                                    repository::save_meta(&m).map_err(AgentError::internal)?;
                                }
                            }
                        }
                    }

                    for r in &batch {
                        touched_ids.insert(r.mod_id.clone());
                    }
                    imported.extend(batch);
                }

                let deploy_res = if let Some(ref install_dir) = deploy_target {
                    let settings = config::load_settings(paths);
                    Some(
                        deploy::deploy(paths, install_dir, &settings.deploy_mode)
                            .map_err(AgentError::internal)?,
                    )
                } else {
                    None
                };

                Ok(json!({
                    "ok": true,
                    "imported": imported,
                    "enabled": do_enable,
                    "deploy": deploy_res
                }))
            })
        }
        "hd2mm_replace_mod" => {
            let mod_id = args
                .get("mod_id")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| AgentError::invalid_args("缺少 mod_id"))?;
            safety::validate_mod_id(mod_id).map_err(AgentError::invalid_args)?;

            let source_opt = args
                .get("source_path")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let do_enable = args.get("enable").and_then(|v| v.as_bool()).unwrap_or(false);
            let do_deploy = args.get("deploy").and_then(|v| v.as_bool()).unwrap_or(false);
            let dry_run = args
                .get("dry_run")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);

            let existing = repository::get_mod(paths, mod_id)
                .ok_or_else(|| AgentError::not_found(format!("未找到要替换的 Mod：{mod_id}")))?;

            if dry_run {
                let resolved_src = if let Some(src) = source_opt {
                    let p = PathBuf::from(src);
                    if !p.exists() {
                        return Err(AgentError::not_found(format!("替换源不存在：{src}")));
                    }
                    if std::fs::symlink_metadata(&p)
                        .map(|m| m.file_type().is_symlink())
                        .unwrap_or(false)
                    {
                        return Err(AgentError::invalid_args("安全拦截：不支持符号链接替换源"));
                    }
                    p.to_string_lossy().to_string()
                } else {
                    let cfg = existing.local_source.as_ref().ok_or_else(|| {
                        AgentError::conflict(format!(
                            "未提供 source_path，且 Mod「{}」未绑定本地更新源",
                            existing.name
                        ))
                    })?;
                    let cand = local_source::resolve_candidate(cfg)
                        .map_err(AgentError::internal)?
                        .ok_or_else(|| {
                            AgentError::not_found(format!(
                                "本地更新源中未找到匹配文件：{}",
                                cfg.path
                            ))
                        })?;
                    cand.path.to_string_lossy().to_string()
                };
                return Ok(json!({
                    "dry_run": true,
                    "mod_id": existing.id,
                    "mod_name": existing.name,
                    "source_path": resolved_src,
                    "would_enable": do_enable || existing.enabled,
                    "would_deploy": do_deploy
                }));
            }

            let deploy_target = require_deploy_dir_if(paths, do_deploy)?;

            with_agent_lock(paths, || {
                let (imp_val, source_used) = if let Some(src) = source_opt {
                    let src_path = Path::new(src);
                    if !src_path.exists() {
                        return Err(AgentError::not_found(format!("替换源不存在：{src}")));
                    }
                    if std::fs::symlink_metadata(src_path)
                        .map(|m| m.file_type().is_symlink())
                        .unwrap_or(false)
                    {
                        return Err(AgentError::invalid_args("安全拦截：不支持符号链接替换源"));
                    }
                    let imp = importer::replace_mod_in_place(paths, mod_id, src_path)
                        .map_err(AgentError::internal)?;
                    (
                        serde_json::to_value(&imp).map_err(|e| AgentError::internal(e.to_string()))?,
                        src.to_string(),
                    )
                } else {
                    let sync_res = local_source::sync_mod_from_local_source(paths, mod_id)
                        .map_err(|e| {
                            if e.contains("尚未绑定") {
                                AgentError::conflict(e)
                            } else if e.contains("未在本地更新源中找到") || e.contains("未找到 Mod") {
                                AgentError::not_found(e)
                            } else {
                                AgentError::internal(e)
                            }
                        })?;
                    let src_file = sync_res.source_file.clone();
                    (
                        serde_json::to_value(&sync_res)
                            .map_err(|e| AgentError::internal(e.to_string()))?,
                        src_file,
                    )
                };

                if do_enable {
                    let expanded = locks::expand_ids(paths, &[mod_id.to_string()]);
                    for id in expanded {
                        if let Some(mut m) = repository::get_mod(paths, &id) {
                            if !m.enabled {
                                m.enabled = true;
                                repository::save_meta(&m).map_err(AgentError::internal)?;
                            }
                        }
                    }
                }

                let deploy_res = if let Some(ref install_dir) = deploy_target {
                    let settings = config::load_settings(paths);
                    Some(
                        deploy::deploy(paths, install_dir, &settings.deploy_mode)
                            .map_err(AgentError::internal)?,
                    )
                } else {
                    None
                };

                Ok(json!({
                    "ok": true,
                    "mod_id": mod_id,
                    "source_used": source_used,
                    "result": imp_val,
                    "deploy": deploy_res
                }))
            })
        }
        "hd2mm_delete_mods" => {
            let ids = parse_mod_ids_arg(args, "mod_ids")?;
            let do_deploy = args.get("deploy").and_then(|v| v.as_bool()).unwrap_or(false);
            let dry_run = args
                .get("dry_run")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);

            let existing_ids: HashSet<String> = repository::list_mods(paths)
                .into_iter()
                .map(|m| m.id)
                .collect();
            let missing: Vec<&str> = ids
                .iter()
                .map(String::as_str)
                .filter(|id| !existing_ids.contains(*id))
                .collect();
            if !missing.is_empty() {
                return Err(AgentError::not_found(format!(
                    "存在未知 mod_id: {}",
                    missing.join(", ")
                )));
            }

            if dry_run {
                return Ok(json!({
                    "dry_run": true,
                    "would_delete_ids": ids,
                    "would_deploy": do_deploy
                }));
            }

            let deploy_target = require_deploy_dir_if(paths, do_deploy)?;

            with_agent_lock(paths, || {
                let mut deleted = Vec::new();
                for id in &ids {
                    if repository::delete_mod(paths, id).map_err(AgentError::internal)? {
                        deleted.push(id.clone());
                    }
                }
                let valid: HashSet<String> = repository::list_mods(paths)
                    .into_iter()
                    .map(|m| m.id)
                    .collect();
                locks::prune(paths, &valid);
                groups::prune(paths, &valid);

                let deploy_res = if let Some(ref install_dir) = deploy_target {
                    let settings = config::load_settings(paths);
                    Some(
                        deploy::deploy(paths, install_dir, &settings.deploy_mode)
                            .map_err(AgentError::internal)?,
                    )
                } else {
                    None
                };

                Ok(json!({
                    "ok": true,
                    "deleted_count": deleted.len(),
                    "deleted_ids": deleted,
                    "deploy": deploy_res
                }))
            })
        }
        "hd2mm_toggle_mods" => {
            let ids = parse_mod_ids_arg(args, "mod_ids")?;
            let enabled = args
                .get("enabled")
                .and_then(|v| v.as_bool())
                .ok_or_else(|| AgentError::invalid_args("缺少 enabled 布尔参数"))?;
            let do_deploy = args.get("deploy").and_then(|v| v.as_bool()).unwrap_or(false);

            let existing_ids: HashSet<String> = repository::list_mods(paths)
                .into_iter()
                .map(|m| m.id)
                .collect();
            let unknown: Vec<String> = ids
                .iter()
                .filter(|id| !existing_ids.contains(*id))
                .cloned()
                .collect();
            if !unknown.is_empty() {
                return Err(AgentError::not_found(format!(
                    "存在未知 mod_id: {}",
                    unknown.join(", ")
                )));
            }

            let deploy_target = require_deploy_dir_if(paths, do_deploy)?;

            let (updated, deploy_res) = with_agent_lock(paths, || {
                let expanded = locks::expand_ids(paths, &ids);
                let mut updated = Vec::new();
                for id in expanded {
                    if let Some(mut m) = repository::get_mod(paths, &id) {
                        if m.enabled != enabled {
                            m.enabled = enabled;
                            repository::save_meta(&m).map_err(AgentError::internal)?;
                            updated.push(id);
                        }
                    }
                }
                let deploy_res = if let Some(ref install_dir) = deploy_target {
                    let settings = config::load_settings(paths);
                    Some(
                        deploy::deploy(paths, install_dir, &settings.deploy_mode)
                            .map_err(AgentError::internal)?,
                    )
                } else {
                    None
                };
                Ok((updated, deploy_res))
            })?;
            Ok(json!({
                "ok": true,
                "enabled": enabled,
                "updated_ids": updated,
                "deploy": deploy_res
            }))
        }
        "hd2mm_update_mod_meta" => {
            let mod_id = args
                .get("mod_id")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| AgentError::invalid_args("缺少 mod_id"))?;
            safety::validate_mod_id(mod_id).map_err(AgentError::invalid_args)?;

            let updated = with_agent_lock(paths, || {
                let mut meta = repository::get_mod(paths, mod_id)
                    .ok_or_else(|| AgentError::not_found(format!("未找到 Mod：{mod_id}")))?;
                if let Some(v) = args.get("name").and_then(|v| v.as_str()) {
                    let trimmed: String = v.trim().chars().take(256).collect();
                    meta.name = if trimmed.is_empty() {
                        meta.id.clone()
                    } else {
                        trimmed
                    };
                }
                if let Some(v) = args.get("author").and_then(|v| v.as_str()) {
                    meta.author = v.trim().chars().take(128).collect();
                }
                if let Some(v) = args.get("link").and_then(|v| v.as_str()) {
                    meta.link = v.trim().chars().take(2048).collect();
                }
                if let Some(v) = args.get("category").and_then(|v| v.as_str()) {
                    let req_cat: String = v.trim().chars().take(64).collect();
                    let canonical = groups::sync_mod_category(paths, &meta.id, &req_cat)
                        .map_err(AgentError::internal)?;
                    meta.category = canonical;
                }
                if let Some(v) = args.get("description").and_then(|v| v.as_str()) {
                    meta.description = v.trim().chars().take(16_384).collect();
                }
                repository::save_meta(&meta).map_err(AgentError::internal)?;
                Ok(meta)
            })?;
            serde_json::to_value(updated).map_err(|e| AgentError::internal(e.to_string()))
        }
        "hd2mm_set_mod_options" => {
            let mod_id = args
                .get("mod_id")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| AgentError::invalid_args("缺少 mod_id"))?;
            safety::validate_mod_id(mod_id).map_err(AgentError::invalid_args)?;

            let select_ids = if args.get("select").is_some() {
                parse_string_array_arg(args, "select", true)?
            } else {
                Vec::new()
            };
            let deselect_ids = if args.get("deselect").is_some() {
                parse_string_array_arg(args, "deselect", true)?
            } else {
                Vec::new()
            };
            if select_ids.is_empty() && deselect_ids.is_empty() {
                return Err(AgentError::invalid_args(
                    "请至少提供一个 select 或 deselect 选项 ID",
                ));
            }
            let do_deploy = args.get("deploy").and_then(|v| v.as_bool()).unwrap_or(false);

            let select_set: HashSet<String> = select_ids.into_iter().collect();
            let deselect_set: HashSet<String> = deselect_ids.into_iter().collect();
            let overlap: Vec<&str> = select_set
                .intersection(&deselect_set)
                .map(String::as_str)
                .collect();
            if !overlap.is_empty() {
                return Err(AgentError::invalid_args(format!(
                    "同一选项不能同时出现在 select 和 deselect 中：{}",
                    overlap.join(", ")
                )));
            }

            if repository::get_mod(paths, mod_id).is_none() {
                return Err(AgentError::not_found(format!("未找到 Mod：{mod_id}")));
            }
            let deploy_target = require_deploy_dir_if(paths, do_deploy)?;

            with_agent_lock(paths, || {
                if repository::get_mod(paths, mod_id).is_none() {
                    return Err(AgentError::not_found(format!("未找到 Mod：{mod_id}")));
                }
                let mut opt_groups = options::load_groups(paths, mod_id);
                let mut all_known = HashSet::new();
                collect_choice_ids(&opt_groups, &mut all_known);

                let unknown: Vec<&str> = select_set
                    .iter()
                    .chain(deselect_set.iter())
                    .map(String::as_str)
                    .filter(|cid| !all_known.contains(*cid))
                    .collect();
                if !unknown.is_empty() {
                    return Err(AgentError::not_found(format!(
                        "Mod「{mod_id}」中不存在选项 ID：{}",
                        unknown.join(", ")
                    )));
                }

                apply_option_selection_recursive(&mut opt_groups, &select_set, &deselect_set)?;
                options::save_groups(paths, mod_id, &opt_groups).map_err(AgentError::internal)?;

                let deploy_res = if let Some(ref install_dir) = deploy_target {
                    let settings = config::load_settings(paths);
                    Some(
                        deploy::deploy(paths, install_dir, &settings.deploy_mode)
                            .map_err(AgentError::internal)?,
                    )
                } else {
                    None
                };

                Ok(json!({
                    "ok": true,
                    "mod_id": mod_id,
                    "options": opt_groups,
                    "deploy": deploy_res
                }))
            })
        }
        "hd2mm_reorder_mods" => {
            let raw_ordered = parse_mod_ids_arg(args, "ordered_ids")?;
            let do_deploy = args.get("deploy").and_then(|v| v.as_bool()).unwrap_or(false);
            let mut ordered = Vec::with_capacity(raw_ordered.len());
            let mut seen = HashSet::new();
            for s in raw_ordered {
                if !seen.insert(s.clone()) {
                    return Err(AgentError::invalid_args(format!(
                        "ordered_ids 包含重复项: {s}"
                    )));
                }
                ordered.push(s);
            }
            let all_mods = repository::list_mods(paths);
            let existing: HashSet<&str> = all_mods.iter().map(|m| m.id.as_str()).collect();
            let unknown: Vec<&str> = ordered
                .iter()
                .map(String::as_str)
                .filter(|id| !existing.contains(*id))
                .collect();
            if !unknown.is_empty() {
                return Err(AgentError::not_found(format!(
                    "存在未知 mod_id: {}",
                    unknown.join(", ")
                )));
            }
            // Append any omitted mods deterministically so order values never collide
            for m in &all_mods {
                if !seen.contains(&m.id) {
                    ordered.push(m.id.clone());
                }
            }
            let deploy_target = require_deploy_dir_if(paths, do_deploy)?;
            let deploy_res = with_agent_lock(paths, || {
                repository::save_order(paths, &ordered).map_err(AgentError::internal)?;
                if let Some(ref install_dir) = deploy_target {
                    let settings = config::load_settings(paths);
                    Ok(Some(
                        deploy::deploy(paths, install_dir, &settings.deploy_mode)
                            .map_err(AgentError::internal)?,
                    ))
                } else {
                    Ok(None)
                }
            })?;
            Ok(json!({
                "ok": true,
                "applied_count": ordered.len(),
                "deploy": deploy_res
            }))
        }
        "hd2mm_move_mod" => {
            let mod_id = args
                .get("mod_id")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| AgentError::invalid_args("缺少 mod_id"))?;
            safety::validate_mod_id(mod_id).map_err(AgentError::invalid_args)?;

            let position = args
                .get("position")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .unwrap_or("");
            let target_id = args
                .get("target_id")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty());
            if let Some(tid) = target_id {
                safety::validate_mod_id(tid).map_err(AgentError::invalid_args)?;
            }
            let do_deploy = args.get("deploy").and_then(|v| v.as_bool()).unwrap_or(false);

            if !matches!(position, "top" | "bottom" | "before" | "after") {
                return Err(AgentError::invalid_args(format!(
                    "无效的 position：{position}（可选 top / bottom / before / after）"
                )));
            }
            if matches!(position, "before" | "after") {
                let tid = target_id.ok_or_else(|| {
                    AgentError::invalid_args("before / after 必须提供 target_id")
                })?;
                if tid == mod_id {
                    return Err(AgentError::invalid_args("target_id 不能与 mod_id 相同"));
                }
                if repository::get_mod(paths, tid).is_none() {
                    return Err(AgentError::not_found(format!("未找到目标 Mod：{tid}")));
                }
            }
            if repository::get_mod(paths, mod_id).is_none() {
                return Err(AgentError::not_found(format!("未找到 Mod：{mod_id}")));
            }

            let deploy_target = require_deploy_dir_if(paths, do_deploy)?;

            with_agent_lock(paths, || {
                let all_mods = repository::list_mods(paths);
                if !all_mods.iter().any(|m| m.id == mod_id) {
                    return Err(AgentError::not_found(format!("未找到 Mod：{mod_id}")));
                }
                let mut ids: Vec<String> = all_mods
                    .into_iter()
                    .map(|m| m.id)
                    .filter(|id| id != mod_id)
                    .collect();

                let new_index = match position {
                    "top" => {
                        ids.insert(0, mod_id.to_string());
                        0
                    }
                    "bottom" => {
                        ids.push(mod_id.to_string());
                        ids.len() - 1
                    }
                    "before" | "after" => {
                        let tid = target_id.ok_or_else(|| {
                            AgentError::invalid_args("before / after 必须提供 target_id")
                        })?;
                        if tid == mod_id {
                            return Err(AgentError::invalid_args("target_id 不能与 mod_id 相同"));
                        }
                        let pos = ids.iter().position(|id| id == tid).ok_or_else(|| {
                            AgentError::not_found(format!("未找到目标 Mod：{tid}"))
                        })?;
                        let insert_at = if position == "before" { pos } else { pos + 1 };
                        ids.insert(insert_at, mod_id.to_string());
                        insert_at
                    }
                    other => {
                        return Err(AgentError::invalid_args(format!(
                            "无效的 position：{other}（可选 top / bottom / before / after）"
                        )));
                    }
                };

                repository::save_order(paths, &ids).map_err(AgentError::internal)?;
                let deploy_res = if let Some(ref install_dir) = deploy_target {
                    let settings = config::load_settings(paths);
                    Some(
                        deploy::deploy(paths, install_dir, &settings.deploy_mode)
                            .map_err(AgentError::internal)?,
                    )
                } else {
                    None
                };

                Ok(json!({
                    "ok": true,
                    "mod_id": mod_id,
                    "new_order": new_index,
                    "deploy": deploy_res
                }))
            })
        }
        "hd2mm_manage_locks" => {
            let action = args
                .get("action")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim();
            let ids = parse_mod_ids_arg(args, "mod_ids")?;
            let existing: HashSet<String> = repository::list_mods(paths)
                .into_iter()
                .map(|m| m.id)
                .collect();
            let missing: Vec<&str> = ids
                .iter()
                .map(String::as_str)
                .filter(|id| !existing.contains(*id))
                .collect();
            if !missing.is_empty() {
                return Err(AgentError::not_found(format!(
                    "存在未知 mod_id: {}",
                    missing.join(", ")
                )));
            }
            match action {
                "lock" => {
                    if ids.len() < 2 {
                        return Err(AgentError::invalid_args("锁定联动至少需要 2 个 mod_id"));
                    }
                    with_agent_lock(paths, || {
                        locks::lock_ids(paths, &ids).map_err(AgentError::internal)
                    })?;
                    Ok(json!({ "ok": true, "action": "lock", "mod_ids": ids }))
                }
                "unlock" => {
                    with_agent_lock(paths, || {
                        locks::unlock_ids(paths, &ids).map_err(AgentError::internal)
                    })?;
                    Ok(json!({ "ok": true, "action": "unlock", "mod_ids": ids }))
                }
                other => Err(AgentError::invalid_args(format!(
                    "无效的 action：{other}（可选 lock / unlock）"
                ))),
            }
        }
        "hd2mm_manage_groups" => {
            let action = args
                .get("action")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim();
            match action {
                "list" => serde_json::to_value(groups::list_groups(paths, None))
                    .map_err(|e| AgentError::internal(e.to_string())),
                "create" => {
                    let name = args
                        .get("name")
                        .and_then(|v| v.as_str())
                        .ok_or_else(|| AgentError::invalid_args("缺少分组名称 name"))?;
                    if name.trim().is_empty() {
                        return Err(AgentError::invalid_args("分组名称不能为空"));
                    }
                    let color = args
                        .get("color")
                        .and_then(|v| v.as_str())
                        .unwrap_or("#6b9bb5");
                    let g = with_agent_lock(paths, || {
                        groups::create_group(paths, name, color).map_err(|e| {
                            if e.contains("已存在同名分组") {
                                AgentError::conflict(e)
                            } else if e.contains("不能为空") {
                                AgentError::invalid_args(e)
                            } else {
                                AgentError::internal(e)
                            }
                        })
                    })?;
                    serde_json::to_value(g).map_err(|e| AgentError::internal(e.to_string()))
                }
                "update" => {
                    let gid = args
                        .get("group_id")
                        .and_then(|v| v.as_str())
                        .ok_or_else(|| AgentError::invalid_args("缺少 group_id"))?;
                    let gname = args.get("name").and_then(|v| v.as_str());
                    let color = args.get("color").and_then(|v| v.as_str());
                    let collapsed = args.get("collapsed").and_then(|v| v.as_bool());
                    if gname.is_none() && color.is_none() && collapsed.is_none() {
                        return Err(AgentError::invalid_args(
                            "请至少指定一个要修改的字段（name / color / collapsed）",
                        ));
                    }
                    if let Some(n) = gname {
                        if n.trim().is_empty() {
                            return Err(AgentError::invalid_args("分组名称不能为空"));
                        }
                    }
                    let g = with_agent_lock(paths, || {
                        groups::update_group(paths, gid, gname, color, collapsed).map_err(|e| {
                            if e.contains("未找到分组") {
                                AgentError::not_found(e)
                            } else if e.contains("已存在同名分组") {
                                AgentError::conflict(e)
                            } else if e.contains("不能为空") {
                                AgentError::invalid_args(e)
                            } else {
                                AgentError::internal(e)
                            }
                        })
                    })?;
                    serde_json::to_value(g).map_err(|e| AgentError::internal(e.to_string()))
                }
                "delete" => {
                    let gid = args
                        .get("group_id")
                        .and_then(|v| v.as_str())
                        .ok_or_else(|| AgentError::invalid_args("缺少 group_id"))?;
                    with_agent_lock(paths, || {
                        groups::delete_group(paths, gid).map_err(|e| {
                            if e.contains("未找到分组") {
                                AgentError::not_found(e)
                            } else {
                                AgentError::internal(e)
                            }
                        })
                    })?;
                    Ok(json!({ "ok": true, "deleted_group_id": gid }))
                }
                "assign" => {
                    let gid_raw = args
                        .get("group_id")
                        .and_then(|v| v.as_str())
                        .ok_or_else(|| AgentError::invalid_args("缺少 group_id"))?;
                    let mod_ids = parse_mod_ids_arg(args, "mod_ids")?;
                    let gid = with_agent_lock(paths, || {
                        let gid = resolve_group_id_by_ref(paths, gid_raw)
                            .ok_or_else(|| AgentError::not_found(format!("未找到分组：{gid_raw}")))?;
                        let existing: HashSet<String> = repository::list_mods(paths)
                            .into_iter()
                            .map(|m| m.id)
                            .collect();
                        let missing: Vec<&str> = mod_ids
                            .iter()
                            .map(String::as_str)
                            .filter(|id| !existing.contains(*id))
                            .collect();
                        if !missing.is_empty() {
                            return Err(AgentError::not_found(format!(
                                "存在未知 mod_id: {}",
                                missing.join(", ")
                            )));
                        }
                        groups::assign_mods_to_group(paths, &mod_ids, Some(&gid))
                            .map_err(AgentError::internal)?;
                        Ok(gid)
                    })?;
                    Ok(json!({ "ok": true, "group_id": gid, "mod_ids": mod_ids }))
                }
                "unassign" => {
                    let mod_ids = parse_mod_ids_arg(args, "mod_ids")?;
                    with_agent_lock(paths, || {
                        let existing: HashSet<String> = repository::list_mods(paths)
                            .into_iter()
                            .map(|m| m.id)
                            .collect();
                        let missing: Vec<&str> = mod_ids
                            .iter()
                            .map(String::as_str)
                            .filter(|id| !existing.contains(*id))
                            .collect();
                        if !missing.is_empty() {
                            return Err(AgentError::not_found(format!(
                                "存在未知 mod_id: {}",
                                missing.join(", ")
                            )));
                        }
                        groups::assign_mods_to_group(paths, &mod_ids, None)
                            .map_err(AgentError::internal)
                    })?;
                    Ok(json!({ "ok": true, "group_id": Value::Null, "mod_ids": mod_ids }))
                }
                "reorder" => {
                    let ordered = parse_string_array_arg(args, "ordered_ids", false)?;
                    with_agent_lock(paths, || {
                        let existing_groups: HashSet<String> = groups::list_groups(paths, None)
                            .into_iter()
                            .map(|g| g.id)
                            .collect();
                        let unknown: Vec<&str> = ordered
                            .iter()
                            .map(String::as_str)
                            .filter(|gid| !existing_groups.contains(*gid))
                            .collect();
                        if !unknown.is_empty() {
                            return Err(AgentError::not_found(format!(
                                "存在未知分组 ID: {}",
                                unknown.join(", ")
                            )));
                        }
                        groups::reorder_groups(paths, &ordered).map_err(AgentError::internal)
                    })?;
                    Ok(json!({ "ok": true, "ordered_ids": ordered }))
                }
                "sync_order" => {
                    let do_deploy = args.get("deploy").and_then(|v| v.as_bool()).unwrap_or(false);
                    let deploy_target = require_deploy_dir_if(paths, do_deploy)?;
                    let deploy_res = with_agent_lock(paths, || {
                        groups::sync_load_order_by_groups(paths).map_err(AgentError::internal)?;
                        if let Some(ref install_dir) = deploy_target {
                            let settings = config::load_settings(paths);
                            Ok(Some(
                                deploy::deploy(paths, install_dir, &settings.deploy_mode)
                                    .map_err(AgentError::internal)?,
                            ))
                        } else {
                            Ok(None)
                        }
                    })?;
                    Ok(json!({ "ok": true, "deploy": deploy_res }))
                }
                "auto_categorize" => {
                    let count = with_agent_lock(paths, || {
                        groups::auto_categorize_ungrouped(paths).map_err(AgentError::internal)
                    })?;
                    Ok(json!({ "ok": true, "categorized_count": count }))
                }
                other => Err(AgentError::invalid_args(format!("未知 group action：{other}"))),
            }
        }
        "hd2mm_manage_local_source" => {
            let action = args
                .get("action")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim();
            match action {
                "get" => {
                    let mod_id = args
                        .get("mod_id")
                        .and_then(|v| v.as_str())
                        .ok_or_else(|| AgentError::invalid_args("缺少 mod_id"))?;
                    safety::validate_mod_id(mod_id).map_err(AgentError::invalid_args)?;
                    let meta = repository::get_mod(paths, mod_id)
                        .ok_or_else(|| AgentError::not_found(format!("未找到 Mod：{mod_id}")))?;
                    Ok(json!({
                        "mod_id": meta.id,
                        "mod_name": meta.name,
                        "local_source": meta.local_source,
                        "status": meta.local_source_status
                    }))
                }
                "set" => {
                    let mod_id = args
                        .get("mod_id")
                        .and_then(|v| v.as_str())
                        .ok_or_else(|| AgentError::invalid_args("缺少 mod_id"))?;
                    safety::validate_mod_id(mod_id).map_err(AgentError::invalid_args)?;
                    if repository::get_mod(paths, mod_id).is_none() {
                        return Err(AgentError::not_found(format!("未找到 Mod：{mod_id}")));
                    }
                    let raw_path = args
                        .get("path")
                        .and_then(|v| v.as_str())
                        .ok_or_else(|| AgentError::invalid_args("缺少 path"))?;
                    let trimmed_path = raw_path.trim();
                    if trimmed_path.is_empty() {
                        return Err(AgentError::invalid_args("本地更新源路径不能为空"));
                    }
                    if !Path::new(trimmed_path).is_absolute() {
                        return Err(AgentError::invalid_args("本地更新源必须使用绝对路径"));
                    }
                    if !Path::new(trimmed_path).exists() {
                        return Err(AgentError::not_found(format!(
                            "所选本地更新源不存在：{trimmed_path}"
                        )));
                    }
                    let pattern = args.get("pattern").and_then(|v| v.as_str());
                    let auto_sync = args
                        .get("auto_sync")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false);
                    let sync_now = args
                        .get("sync_now")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false);
                    let do_deploy = args.get("deploy").and_then(|v| v.as_bool()).unwrap_or(false);
                    let deploy_target = require_deploy_dir_if(paths, do_deploy)?;

                    with_agent_lock(paths, || {
                        let prev = repository::get_mod(paths, mod_id)
                            .ok_or_else(|| AgentError::not_found(format!("未找到 Mod：{mod_id}")))?
                            .local_source;
                        let bound = local_source::bind_local_source(
                            paths,
                            mod_id,
                            raw_path,
                            pattern,
                            auto_sync,
                            !sync_now,
                        )
                        .map_err(AgentError::invalid_args)?;
                        let synced = if sync_now {
                            match local_source::sync_mod_from_local_source(paths, mod_id) {
                                Ok(r) => Some(r),
                                Err(err) => {
                                    if let Some(mut m) = repository::get_mod(paths, mod_id) {
                                        m.local_source = prev;
                                        let _ = repository::save_meta(&m);
                                    }
                                    return Err(AgentError::internal(err));
                                }
                            }
                        } else {
                            None
                        };
                        let deploy_res = if let Some(ref install_dir) = deploy_target {
                            let settings = config::load_settings(paths);
                            Some(
                                deploy::deploy(paths, install_dir, &settings.deploy_mode)
                                    .map_err(AgentError::internal)?,
                            )
                        } else {
                            None
                        };
                        Ok(json!({
                            "ok": true,
                            "mod_id": mod_id,
                            "local_source": bound.local_source,
                            "synced": synced,
                            "deploy": deploy_res
                        }))
                    })
                }
                "clear" => {
                    let mod_id = args
                        .get("mod_id")
                        .and_then(|v| v.as_str())
                        .ok_or_else(|| AgentError::invalid_args("缺少 mod_id"))?;
                    safety::validate_mod_id(mod_id).map_err(AgentError::invalid_args)?;
                    with_agent_lock(paths, || {
                        local_source::clear_local_source(paths, mod_id).map_err(|e| {
                            if e.contains("未找到 Mod") {
                                AgentError::not_found(e)
                            } else {
                                AgentError::internal(e)
                            }
                        })
                    })?;
                    Ok(json!({ "ok": true, "mod_id": mod_id }))
                }
                "check" => {
                    if let Some(mod_id) = args
                        .get("mod_id")
                        .and_then(|v| v.as_str())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    {
                        safety::validate_mod_id(mod_id).map_err(AgentError::invalid_args)?;
                        let meta = repository::get_mod(paths, mod_id)
                            .ok_or_else(|| AgentError::not_found(format!("未找到 Mod：{mod_id}")))?;
                        return Ok(json!({
                            "items": [{
                                "mod_id": meta.id,
                                "mod_name": meta.name,
                                "local_source": meta.local_source,
                                "status": meta.local_source_status
                            }]
                        }));
                    }
                    let items: Vec<Value> = repository::list_mods(paths)
                        .into_iter()
                        .filter(|m| m.local_source.is_some())
                        .map(|m| {
                            json!({
                                "mod_id": m.id,
                                "mod_name": m.name,
                                "local_source": m.local_source,
                                "status": m.local_source_status
                            })
                        })
                        .collect();
                    let updates_available = items
                        .iter()
                        .filter(|it| {
                            it.get("status")
                                .and_then(|s| s.get("state"))
                                .and_then(|v| v.as_str())
                                == Some("update_available")
                        })
                        .count();
                    Ok(json!({
                        "bound_count": items.len(),
                        "updates_available": updates_available,
                        "items": items
                    }))
                }
                "sync" => {
                    let mod_id = args
                        .get("mod_id")
                        .and_then(|v| v.as_str())
                        .ok_or_else(|| AgentError::invalid_args("缺少 mod_id"))?;
                    safety::validate_mod_id(mod_id).map_err(AgentError::invalid_args)?;
                    if repository::get_mod(paths, mod_id).is_none() {
                        return Err(AgentError::not_found(format!("未找到 Mod：{mod_id}")));
                    }
                    let do_deploy = args.get("deploy").and_then(|v| v.as_bool()).unwrap_or(false);
                    let deploy_target = require_deploy_dir_if(paths, do_deploy)?;
                    with_agent_lock(paths, || {
                        let res = local_source::sync_mod_from_local_source(paths, mod_id)
                            .map_err(|e| {
                                if e.contains("未找到 Mod") || e.contains("未在本地更新源中找到") {
                                    AgentError::not_found(e)
                                } else if e.contains("尚未绑定") {
                                    AgentError::conflict(e)
                                } else {
                                    AgentError::internal(e)
                                }
                            })?;
                        let deploy_res = if let Some(ref install_dir) = deploy_target {
                            let settings = config::load_settings(paths);
                            Some(
                                deploy::deploy(paths, install_dir, &settings.deploy_mode)
                                    .map_err(AgentError::internal)?,
                            )
                        } else {
                            None
                        };
                        Ok(json!({
                            "ok": true,
                            "synced": res,
                            "deploy": deploy_res
                        }))
                    })
                }
                "sync_all" => {
                    let do_deploy = args.get("deploy").and_then(|v| v.as_bool()).unwrap_or(false);
                    let deploy_target = require_deploy_dir_if(paths, do_deploy)?;
                    with_agent_lock(paths, || {
                        let mods = repository::list_mods(paths);
                        let mut synced = Vec::new();
                        let mut failed = Vec::new();
                        for m in mods {
                            let needs_update = m
                                .local_source_status
                                .as_ref()
                                .is_some_and(|s| s.state == "update_available");
                            if !needs_update {
                                continue;
                            }
                            match local_source::sync_mod_from_local_source(paths, &m.id) {
                                Ok(r) => synced.push(r),
                                Err(e) => failed.push(json!({
                                    "mod_id": m.id,
                                    "mod_name": m.name,
                                    "error": e
                                })),
                            }
                        }
                        let deploy_res = if let Some(ref install_dir) = deploy_target {
                            let settings = config::load_settings(paths);
                            Some(
                                deploy::deploy(paths, install_dir, &settings.deploy_mode)
                                    .map_err(AgentError::internal)?,
                            )
                        } else {
                            None
                        };
                        if !failed.is_empty() {
                            let detail: Vec<String> = failed
                                .iter()
                                .map(|f| {
                                    format!(
                                        "{}: {}",
                                        f.get("mod_id").and_then(|v| v.as_str()).unwrap_or("?"),
                                        f.get("error").and_then(|v| v.as_str()).unwrap_or("")
                                    )
                                })
                                .collect();
                            return Err(AgentError::internal(format!(
                                "部分本地更新源同步失败（成功 {}，失败 {}）：{}",
                                synced.len(),
                                failed.len(),
                                detail.join("；")
                            )));
                        }
                        Ok(json!({
                            "ok": true,
                            "synced": synced,
                            "failed": failed,
                            "deploy": deploy_res
                        }))
                    })
                }
                other => Err(AgentError::invalid_args(format!(
                    "未知 local_source action：{other}"
                ))),
            }
        }
        "hd2mm_deploy" => {
            let dry_run = args
                .get("dry_run")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let install_dir = config::load_install_dir(paths)
                .filter(|p| p.is_dir())
                .ok_or_else(|| AgentError::conflict("未配置有效的 Helldivers 2 data 目录"))?;
            if dry_run {
                let settings = config::load_settings(paths);
                let plan = deploy::build_plan(paths, None);
                let diff = deploy::compute_diff(
                    paths,
                    Some(&install_dir),
                    &settings.deploy_mode,
                    &plan,
                );
                let planned: Vec<Value> = plan
                    .files
                    .iter()
                    .map(|f| {
                        json!({
                            "target_name": f.target_name,
                            "mod_id": f.mod_id,
                            "archive_hash": f.archive_hash,
                            "patch_number": f.patch_number,
                            "size": f.size
                        })
                    })
                    .collect();
                return Ok(json!({
                    "dry_run": true,
                    "install_dir": install_dir.to_string_lossy(),
                    "deploy_mode": settings.deploy_mode,
                    "is_dirty": diff.state == "dirty",
                    "diff": diff,
                    "total_files": plan.files.len(),
                    "total_bytes": plan.total_bytes,
                    "conflict_count": plan.conflicts.len(),
                    "files": planned
                }));
            }
            let res = with_agent_lock(paths, || {
                let settings = config::load_settings(paths);
                deploy::deploy(paths, &install_dir, &settings.deploy_mode)
                    .map_err(AgentError::internal)
            })?;
            serde_json::to_value(res).map_err(|e| AgentError::internal(e.to_string()))
        }
        "hd2mm_purge" => {
            let dry_run = args
                .get("dry_run")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let install_dir = config::load_install_dir(paths)
                .ok_or_else(|| AgentError::conflict("未配置有效的 Helldivers 2 data 目录"))?;
            let safe_dir =
                safety::validate_game_data_dir(&install_dir).map_err(AgentError::conflict)?;
            if dry_run {
                let mut files = Vec::new();
                let rd = std::fs::read_dir(&safe_dir)
                    .map_err(|e| AgentError::internal(e.to_string()))?;
                for entry in rd.flatten() {
                    if entry.path().is_file() {
                        let name = entry.file_name().to_string_lossy().to_string();
                        if safety::is_safe_patch_filename(&name) {
                            files.push(name);
                        }
                    }
                }
                files.sort();
                return Ok(json!({
                    "dry_run": true,
                    "install_dir": safe_dir.to_string_lossy(),
                    "would_remove_count": files.len(),
                    "files": files
                }));
            }
            let res = with_agent_lock(paths, || {
                deploy::purge_all(paths, &safe_dir).map_err(AgentError::internal)
            })?;
            serde_json::to_value(res).map_err(|e| AgentError::internal(e.to_string()))
        }
        "hd2mm_list_profiles" => serde_json::to_value(profiles::list_profiles(paths))
            .map_err(|e| AgentError::internal(e.to_string())),
        "hd2mm_switch_profile" => {
            let pid = args
                .get("profile_id")
                .and_then(|v| v.as_str())
                .ok_or_else(|| AgentError::invalid_args("缺少 profile_id"))?;
            let do_deploy = args.get("deploy").and_then(|v| v.as_bool()).unwrap_or(false);
            let deploy_target = require_deploy_dir_if(paths, do_deploy)?;
            let (prof, deploy_res) = with_agent_lock(paths, || {
                let prof = profiles::switch_profile(paths, pid).map_err(|e| {
                    if e.contains("未找到") {
                        AgentError::not_found(e)
                    } else {
                        AgentError::internal(e)
                    }
                })?;
                let deploy_res = if let Some(ref install_dir) = deploy_target {
                    let settings = config::load_settings(paths);
                    Some(
                        deploy::deploy(paths, install_dir, &settings.deploy_mode)
                            .map_err(AgentError::internal)?,
                    )
                } else {
                    None
                };
                Ok((prof, deploy_res))
            })?;
            Ok(json!({ "profile": prof, "deploy": deploy_res }))
        }
        "hd2mm_export_loadout" => {
            let raw = profiles::export_loadout_json(paths).map_err(AgentError::internal)?;
            serde_json::from_str(&raw).map_err(|e| AgentError::internal(e.to_string()))
        }
        "hd2mm_export_mods" => {
            let ids = parse_mod_ids_arg(args, "mod_ids")?;
            let dest = args
                .get("dest_path")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| AgentError::invalid_args("缺少 dest_path"))?;
            let out_mode = exporter::ExportOutputMode::parse(
                args.get("output_mode")
                    .and_then(|v| v.as_str())
                    .unwrap_or("zip"),
            )
            .map_err(AgentError::invalid_args)?;
            let pay_mode = exporter::ExportPayloadMode::parse(
                args.get("payload_mode")
                    .and_then(|v| v.as_str())
                    .unwrap_or("full"),
            )
            .map_err(AgentError::invalid_args)?;
            let existing: HashSet<String> = repository::list_mods(paths)
                .into_iter()
                .map(|m| m.id)
                .collect();
            let missing: Vec<&str> = ids
                .iter()
                .map(String::as_str)
                .filter(|id| !existing.contains(*id))
                .collect();
            if !missing.is_empty() {
                return Err(AgentError::not_found(format!(
                    "未找到要导出的 Mod：{}",
                    missing.join(", ")
                )));
            }
            let res = with_agent_lock(paths, || {
                exporter::export_mods(
                    paths,
                    &ids,
                    Path::new(dest),
                    out_mode,
                    pay_mode,
                    |_| {},
                )
                .map_err(AgentError::internal)
            })?;
            serde_json::to_value(res).map_err(|e| AgentError::internal(e.to_string()))
        }
        other => Err(AgentError::invalid_args(format!("未知工具：{other}"))),
    }
}

use std::collections::HashSet;
use std::io::{self, BufRead, Write};
use std::time::Duration;

use serde_json::{json, Value};

use crate::core::config;
use crate::core::deploy;
use crate::core::exporter;
use crate::core::locks;
use crate::core::paths::AppPaths;
use crate::core::profiles;
use crate::core::repository;
use crate::core::safety;
use crate::core::store;

/// Maximum bytes allowed per JSON-RPC stdio line (1 MiB) to prevent memory exhaustion.
pub const MAX_MCP_LINE_BYTES: usize = 1024 * 1024;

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

/// Budget for acquiring the cross-process HD2MM workspace write lock in `--cli` / `--mcp`.
const AGENT_LOCK_TIMEOUT: Duration = Duration::from_secs(10);

/// Run a mutating agent operation under the cross-process HD2MM workspace write lock, so
/// `--mcp` / `--cli` never race the GUI or each other.
fn with_agent_lock<T, F>(paths: &AppPaths, f: F) -> Result<T, String>
where
    F: FnOnce() -> Result<T, String>,
{
    let guard = store::acquire_workspace_lock(paths, AGENT_LOCK_TIMEOUT)?;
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

/// Run headless `--cli <subcommand> [args...]` printing strict JSON to stdout (never panics on invalid handle).
pub fn run_cli(paths: &AppPaths, args: &[String]) -> i32 {
    let result = dispatch_cli(paths, args);
    match result {
        Ok(val) => {
            let text = serde_json::to_string_pretty(&val).unwrap_or_default();
            let mut out = io::stdout().lock();
            if writeln!(out, "{text}").is_err() || out.flush().is_err() {
                return 1;
            }
            0
        }
        Err(err) => {
            let mut errout = io::stderr().lock();
            let _ = writeln!(errout, "{}", json!({ "ok": false, "error": err }));
            let _ = errout.flush();
            1
        }
    }
}

fn dispatch_cli(paths: &AppPaths, args: &[String]) -> Result<Value, String> {
    let Some(cmd) = args.first().map(String::as_str) else {
        return Err(
            "用法: hd2mm --cli <status|list|conflicts|toggle|deploy|purge|profile|loadout|export>"
                .to_string(),
        );
    };

    match cmd {
        "status" => call_tool(paths, "hd2mm_get_status", &json!({})),
        "list" => {
            let enabled_only = args.iter().any(|a| a == "--enabled");
            call_tool(paths, "hd2mm_list_mods", &json!({ "enabled_only": enabled_only }))
        }
        "conflicts" => call_tool(paths, "hd2mm_get_conflicts", &json!({})),
        "toggle" => {
            let mut enable_flag: Option<bool> = None;
            let mut ids = Vec::new();
            for a in &args[1..] {
                match a.as_str() {
                    "--enable" => enable_flag = Some(true),
                    "--disable" => enable_flag = Some(false),
                    _ => ids.push(a.clone()),
                }
            }
            let enabled = enable_flag.ok_or_else(|| "请指定 --enable 或 --disable".to_string())?;
            if ids.is_empty() {
                return Err("请至少提供一个 mod_id".to_string());
            }
            call_tool(
                paths,
                "hd2mm_toggle_mods",
                &json!({ "mod_ids": ids, "enabled": enabled }),
            )
        }
        "deploy" => {
            let dry_run = args.iter().any(|a| a == "--dry-run");
            call_tool(paths, "hd2mm_deploy", &json!({ "dry_run": dry_run }))
        }
        "purge" => {
            let dry_run = args.iter().any(|a| a == "--dry-run");
            call_tool(paths, "hd2mm_purge", &json!({ "dry_run": dry_run }))
        }
        "profile" => match args.get(1).map(String::as_str) {
            Some("list") => call_tool(paths, "hd2mm_list_profiles", &json!({})),
            Some("save") => {
                let name = args.get(2).ok_or_else(|| "请提供方案名称".to_string())?;
                let prof = with_agent_lock(paths, || profiles::save_profile(paths, name, None))?;
                Ok(serde_json::to_value(prof).map_err(|e| e.to_string())?)
            }
            Some("switch") => {
                let pid = args.get(2).ok_or_else(|| "请提供 profile_id".to_string())?;
                let auto_deploy = args.iter().any(|a| a == "--deploy");
                call_tool(
                    paths,
                    "hd2mm_switch_profile",
                    &json!({ "profile_id": pid, "deploy": auto_deploy }),
                )
            }
            _ => Err("用法: hd2mm --cli profile <list|save <name>|switch <id> [--deploy]>".into()),
        },
        "loadout" => match args.get(1).map(String::as_str) {
            Some("export") => call_tool(paths, "hd2mm_export_loadout", &json!({})),
            Some("import") => {
                let file = args.get(2).ok_or_else(|| "请提供 loadout.json 文件路径".to_string())?;
                let raw = std::fs::read_to_string(file).map_err(|e| e.to_string())?;
                let rep = with_agent_lock(paths, || profiles::import_loadout_json(paths, &raw))?;
                Ok(serde_json::to_value(rep).map_err(|e| e.to_string())?)
            }
            _ => Err("用法: hd2mm --cli loadout <export|import <path>>".into()),
        },
        "export" => {
            let mut dest = None;
            let mut output_mode = "zip".to_string();
            let mut payload_mode = "full".to_string();
            let mut mod_ids: Vec<String> = Vec::new();
            let mut i = 1;
            while i < args.len() {
                match args[i].as_str() {
                    "--dest" | "-o" => {
                        i += 1;
                        dest = args.get(i).cloned();
                    }
                    "--mode" => {
                        i += 1;
                        if let Some(m) = args.get(i) {
                            output_mode = m.clone();
                        }
                    }
                    "--payload" => {
                        i += 1;
                        if let Some(p) = args.get(i) {
                            payload_mode = p.clone();
                        }
                    }
                    other => mod_ids.push(other.to_string()),
                }
                i += 1;
            }
            let dest_path = dest.ok_or_else(|| {
                "用法: hd2mm --cli export <mod_id...> --dest <path> [--mode zip|folder|separate_zips|bundle_zip] [--payload full|selected]".to_string()
            })?;
            call_tool(
                paths,
                "hd2mm_export_mods",
                &json!({
                    "mod_ids": mod_ids,
                    "dest_path": dest_path,
                    "output_mode": output_mode,
                    "payload_mode": payload_mode
                }),
            )
        }
        other => Err(format!("未知子命令：{other}")),
    }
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
            match call_tool(paths, tool_name, &tool_args) {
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
                        "content": [{ "type": "text", "text": err }],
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

fn is_known_tool(name: &str) -> bool {
    matches!(
        name,
        "hd2mm_get_status"
            | "hd2mm_list_mods"
            | "hd2mm_get_conflicts"
            | "hd2mm_toggle_mods"
            | "hd2mm_reorder_mods"
            | "hd2mm_deploy"
            | "hd2mm_purge"
            | "hd2mm_list_profiles"
            | "hd2mm_switch_profile"
            | "hd2mm_export_loadout"
            | "hd2mm_export_mods"
    )
}

fn mcp_tool_definitions() -> Value {
    json!([
        {
            "name": "hd2mm_get_status",
            "description": "Get Helldivers 2 Mod Manager status: game data dir, NTFS hardlink readiness, dirty sync state, enabled mod count, total patch files, and archive conflict count.",
            "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false }
        },
        {
            "name": "hd2mm_list_mods",
            "description": "List locally installed Helldivers 2 mods with order, enabled status, category, size, lock state, and option counts.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "enabled_only": { "type": "boolean", "description": "Return only currently enabled mods." }
                },
                "additionalProperties": false
            }
        },
        {
            "name": "hd2mm_get_conflicts",
            "description": "Inspect shared Helldivers 2 Archive Hashes and exact patch_0..patch_N load order priority across enabled mods.",
            "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false }
        },
        {
            "name": "hd2mm_toggle_mods",
            "description": "Enable or disable one or more mods by ID (respecting linked mod lock groups). Call hd2mm_deploy afterwards to sync to game data.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "mod_ids": { "type": "array", "items": { "type": "string" } },
                    "enabled": { "type": "boolean" }
                },
                "required": ["mod_ids", "enabled"],
                "additionalProperties": false
            }
        },
        {
            "name": "hd2mm_reorder_mods",
            "description": "Set exact mod load order using a list of mod IDs (higher index overrides lower index on shared archives).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "ordered_ids": { "type": "array", "items": { "type": "string" } }
                },
                "required": ["ordered_ids"],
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

fn call_tool(paths: &AppPaths, name: &str, args: &Value) -> Result<Value, String> {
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
                "conflict_count": plan.conflicts.len()
            }))
        }
        "hd2mm_list_mods" => {
            let enabled_only = args
                .get("enabled_only")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let mods: Vec<_> = repository::list_mods(paths)
                .into_iter()
                .filter(|m| !enabled_only || m.enabled)
                .collect();
            serde_json::to_value(mods).map_err(|e| e.to_string())
        }
        "hd2mm_get_conflicts" => {
            let mods = repository::list_mods(paths);
            let plan = deploy::build_plan(paths, Some(&mods));
            serde_json::to_value(plan.conflicts).map_err(|e| e.to_string())
        }
        "hd2mm_toggle_mods" => {
            let arr = args
                .get("mod_ids")
                .and_then(|v| v.as_array())
                .ok_or_else(|| "mod_ids 必须是非空字符串数组".to_string())?;
            let mut ids = Vec::with_capacity(arr.len());
            for item in arr {
                let s = item
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| "mod_ids 中包含非字符串或空项".to_string())?;
                safety::validate_mod_id(s)?;
                ids.push(s.to_string());
            }
            if ids.is_empty() {
                return Err("mod_ids 不能为空".to_string());
            }
            let enabled = args
                .get("enabled")
                .and_then(|v| v.as_bool())
                .ok_or_else(|| "缺少 enabled 布尔参数".to_string())?;

            let existing_ids: HashSet<String> =
                repository::list_mods(paths).into_iter().map(|m| m.id).collect();
            let unknown: Vec<String> = ids
                .iter()
                .filter(|id| !existing_ids.contains(*id))
                .cloned()
                .collect();
            if !unknown.is_empty() {
                return Err(format!("存在未知 mod_id: {}", unknown.join(", ")));
            }

            // Lock expansion + the write it drives must happen atomically together.
            let updated = with_agent_lock(paths, || {
                let expanded = locks::expand_ids(paths, &ids);
                let mut updated = Vec::new();
                for id in expanded {
                    if let Some(mut m) = repository::get_mod(paths, &id) {
                        if m.enabled != enabled {
                            m.enabled = enabled;
                            repository::save_meta(&m)?;
                            updated.push(id);
                        }
                    }
                }
                Ok(updated)
            })?;
            Ok(json!({ "ok": true, "enabled": enabled, "updated_ids": updated }))
        }
        "hd2mm_reorder_mods" => {
            let arr = args
                .get("ordered_ids")
                .and_then(|v| v.as_array())
                .ok_or_else(|| "ordered_ids 必须是字符串数组".to_string())?;
            let mut ordered = Vec::with_capacity(arr.len());
            let mut seen = HashSet::new();
            for item in arr {
                let s = item
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| "ordered_ids 中包含非字符串或空项".to_string())?;
                safety::validate_mod_id(s)?;
                if !seen.insert(s.to_string()) {
                    return Err(format!("ordered_ids 包含重复项: {s}"));
                }
                ordered.push(s.to_string());
            }
            let all_mods = repository::list_mods(paths);
            let existing: HashSet<&str> = all_mods.iter().map(|m| m.id.as_str()).collect();
            let unknown: Vec<&str> = ordered
                .iter()
                .map(String::as_str)
                .filter(|id| !existing.contains(*id))
                .collect();
            if !unknown.is_empty() {
                return Err(format!("存在未知 mod_id: {}", unknown.join(", ")));
            }
            // Append any omitted mods deterministically so order values never collide
            for m in &all_mods {
                if !seen.contains(&m.id) {
                    ordered.push(m.id.clone());
                }
            }
            with_agent_lock(paths, || repository::save_order(paths, &ordered))?;
            Ok(json!({ "ok": true, "applied_count": ordered.len() }))
        }
        "hd2mm_deploy" => {
            let dry_run = args
                .get("dry_run")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let install_dir = config::load_install_dir(paths)
                .filter(|p| p.is_dir())
                .ok_or_else(|| "未配置有效的 Helldivers 2 data 目录".to_string())?;
            if dry_run {
                let settings = config::load_settings(paths);
                let plan = deploy::build_plan(paths, None);
                let is_dirty = deploy::is_dirty(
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
                    "is_dirty": is_dirty,
                    "total_files": plan.files.len(),
                    "total_bytes": plan.total_bytes,
                    "conflict_count": plan.conflicts.len(),
                    "files": planned
                }));
            }
            // Settings are read under the lock so a concurrent settings change cannot make
            // the plan and the mode disagree.
            let res = with_agent_lock(paths, || {
                let settings = config::load_settings(paths);
                deploy::deploy(paths, &install_dir, &settings.deploy_mode)
            })?;
            serde_json::to_value(res).map_err(|e| e.to_string())
        }
        "hd2mm_purge" => {
            let dry_run = args
                .get("dry_run")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let install_dir = config::load_install_dir(paths)
                .ok_or_else(|| "未配置有效的 Helldivers 2 data 目录".to_string())?;
            let safe_dir = safety::validate_game_data_dir(&install_dir)?;
            if dry_run {
                let mut files = Vec::new();
                let rd = std::fs::read_dir(&safe_dir).map_err(|e| e.to_string())?;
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
            let res = with_agent_lock(paths, || deploy::purge_all(paths, &safe_dir))?;
            serde_json::to_value(res).map_err(|e| e.to_string())
        }
        "hd2mm_list_profiles" => {
            serde_json::to_value(profiles::list_profiles(paths)).map_err(|e| e.to_string())
        }
        "hd2mm_switch_profile" => {
            let pid = args
                .get("profile_id")
                .and_then(|v| v.as_str())
                .ok_or_else(|| "缺少 profile_id".to_string())?;
            let do_deploy = args.get("deploy").and_then(|v| v.as_bool()).unwrap_or(false);
            let deploy_target = if do_deploy {
                let dir = config::load_install_dir(paths)
                    .filter(|p| p.is_dir())
                    .ok_or_else(|| "未配置有效的 Helldivers 2 data 目录，已中止切换".to_string())?;
                Some(dir)
            } else {
                None
            };
            // Profile switch (+ optional deploy) must be one atomic workspace transaction.
            let (prof, deploy_res) = with_agent_lock(paths, || {
                let prof = profiles::switch_profile(paths, pid)?;
                let deploy_res = if let Some(ref install_dir) = deploy_target {
                    let settings = config::load_settings(paths);
                    Some(deploy::deploy(paths, install_dir, &settings.deploy_mode)?)
                } else {
                    None
                };
                Ok((prof, deploy_res))
            })?;
            Ok(json!({ "profile": prof, "deploy": deploy_res }))
        }
        "hd2mm_export_loadout" => {
            let raw = profiles::export_loadout_json(paths)?;
            serde_json::from_str(&raw).map_err(|e| e.to_string())
        }
        "hd2mm_export_mods" => {
            let arr = args
                .get("mod_ids")
                .and_then(|v| v.as_array())
                .ok_or_else(|| "mod_ids 必须是非空字符串数组".to_string())?;
            let mut ids = Vec::with_capacity(arr.len());
            for item in arr {
                let s = item
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| "mod_ids 中包含非字符串或空项".to_string())?;
                safety::validate_mod_id(s)?;
                ids.push(s.to_string());
            }
            let dest = args
                .get("dest_path")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| "缺少 dest_path".to_string())?;
            let out_mode = exporter::ExportOutputMode::parse(
                args.get("output_mode")
                    .and_then(|v| v.as_str())
                    .unwrap_or("zip"),
            )?;
            let pay_mode = exporter::ExportPayloadMode::parse(
                args.get("payload_mode")
                    .and_then(|v| v.as_str())
                    .unwrap_or("full"),
            )?;
            let res = with_agent_lock(paths, || {
                exporter::export_mods(
                    paths,
                    &ids,
                    std::path::Path::new(dest),
                    out_mode,
                    pay_mode,
                    |_| {},
                )
            })?;
            serde_json::to_value(res).map_err(|e| e.to_string())
        }
        other => Err(format!("未知工具：{other}")),
    }
}

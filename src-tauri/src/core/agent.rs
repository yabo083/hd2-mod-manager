use std::io::{self, BufRead, Write};

use serde_json::{json, Value};

use crate::core::config;
use crate::core::deploy;
use crate::core::locks;
use crate::core::paths::AppPaths;
use crate::core::profiles;
use crate::core::repository;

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

/// Run headless `--cli <subcommand> [args...]` printing strict JSON to stdout.
pub fn run_cli(paths: &AppPaths, args: &[String]) -> i32 {
    let result = dispatch_cli(paths, args);
    match result {
        Ok(val) => {
            println!("{}", serde_json::to_string_pretty(&val).unwrap_or_default());
            0
        }
        Err(err) => {
            eprintln!("{}", json!({ "ok": false, "error": err }));
            1
        }
    }
}

fn dispatch_cli(paths: &AppPaths, args: &[String]) -> Result<Value, String> {
    let Some(cmd) = args.first().map(String::as_str) else {
        return Err(
            "用法: hd2mm --cli <status|list|conflicts|toggle|deploy|purge|profile|loadout>"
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
        "deploy" => call_tool(paths, "hd2mm_deploy", &json!({})),
        "purge" => call_tool(paths, "hd2mm_purge", &json!({})),
        "profile" => match args.get(1).map(String::as_str) {
            Some("list") => call_tool(paths, "hd2mm_list_profiles", &json!({})),
            Some("save") => {
                let name = args.get(2).ok_or_else(|| "请提供方案名称".to_string())?;
                let prof = profiles::save_profile(paths, name, None)?;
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
                let rep = profiles::import_loadout_json(paths, &raw)?;
                Ok(serde_json::to_value(rep).map_err(|e| e.to_string())?)
            }
            _ => Err("用法: hd2mm --cli loadout <export|import <path>>".into()),
        },
        other => Err(format!("未知子命令：{other}")),
    }
}

/// Run a standard JSON-RPC 2.0 Stdio MCP Server (`hd2mm --mcp`).
pub fn run_mcp_server(paths: &AppPaths) {
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut out = io::BufWriter::new(stdout.lock());

    for line_res in stdin.lock().lines() {
        let Ok(line) = line_res else { break };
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
    let id = req.get("id").cloned();
    let method = req.get("method").and_then(|v| v.as_str()).unwrap_or("");

    // Notifications (no `id`) do not expect a response
    if id.is_none() || method.starts_with("notifications/") {
        return None;
    }
    let id_val = id.unwrap();

    match method {
        "initialize" => Some(json!({
            "jsonrpc": "2.0",
            "id": id_val,
            "result": {
                "protocolVersion": "2024-11-05",
                "capabilities": { "tools": {} },
                "serverInfo": {
                    "name": "hd2mm",
                    "version": env!("CARGO_PKG_VERSION")
                }
            }
        })),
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
            let params = req.get("params").cloned().unwrap_or_else(|| json!({}));
            let tool_name = params.get("name").and_then(|v| v.as_str()).unwrap_or("");
            let tool_args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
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
            "description": "Run incremental NTFS hardlink deployment (zero disk writes on same drive) to sync enabled mods into Helldivers 2/data.",
            "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false }
        },
        {
            "name": "hd2mm_purge",
            "description": "Remove all deployed *.patch_* files from Helldivers 2/data while keeping the local mod library intact.",
            "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false }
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
            Ok(json!({
                "base_dir": paths.base_dir.to_string_lossy(),
                "install_dir": install_dir.as_ref().map(|p| p.to_string_lossy().to_string()),
                "can_hardlink": deploy::can_hardlink(paths, install_dir.as_deref()),
                "is_dirty": deploy::is_dirty(paths, install_dir.as_deref(), &settings.deploy_mode, &plan),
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
            let ids: Vec<String> = args
                .get("mod_ids")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|x| x.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();
            let enabled = args
                .get("enabled")
                .and_then(|v| v.as_bool())
                .ok_or_else(|| "缺少 enabled 布尔参数".to_string())?;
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
            Ok(json!({ "ok": true, "enabled": enabled, "updated_ids": updated }))
        }
        "hd2mm_reorder_mods" => {
            let ordered: Vec<String> = args
                .get("ordered_ids")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|x| x.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();
            repository::save_order(paths, &ordered)?;
            Ok(json!({ "ok": true, "count": ordered.len() }))
        }
        "hd2mm_deploy" => {
            let settings = config::load_settings(paths);
            let install_dir = config::load_install_dir(paths)
                .ok_or_else(|| "未配置 Helldivers 2 data 目录".to_string())?;
            let res = deploy::deploy(paths, &install_dir, &settings.deploy_mode)?;
            serde_json::to_value(res).map_err(|e| e.to_string())
        }
        "hd2mm_purge" => {
            let install_dir = config::load_install_dir(paths)
                .ok_or_else(|| "未配置 Helldivers 2 data 目录".to_string())?;
            let res = deploy::purge_all(paths, &install_dir)?;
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
            let prof = profiles::switch_profile(paths, pid)?;
            let do_deploy = args.get("deploy").and_then(|v| v.as_bool()).unwrap_or(false);
            let deploy_res = if do_deploy {
                let settings = config::load_settings(paths);
                let install_dir = config::load_install_dir(paths)
                    .ok_or_else(|| "未配置 Helldivers 2 data 目录".to_string())?;
                Some(deploy::deploy(paths, &install_dir, &settings.deploy_mode)?)
            } else {
                None
            };
            Ok(json!({ "profile": prof, "deploy": deploy_res }))
        }
        "hd2mm_export_loadout" => {
            let raw = profiles::export_loadout_json(paths)?;
            serde_json::from_str(&raw).map_err(|e| e.to_string())
        }
        other => Err(format!("未知工具：{other}")),
    }
}

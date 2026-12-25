pub mod core;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_opener::OpenerExt;

use crate::core::agent;
use crate::core::auth::{self, AuthBundle, AyakaAuth, NexusAuth};
use crate::core::config;
use crate::core::deploy;
use crate::core::favorites;
use crate::core::image_cache::ImageCacheService;
use crate::core::importer;
use crate::core::locks;
use crate::core::marketplace::{self, RemoteFile, RemoteMod, SearchPage};
use crate::core::models::{
    AppSettings, CacheStats, DeployResult, DeployStatusSummary, ImportResult, ModMeta, OptionGroup,
    PurgeResult,
};
use crate::core::nxm;
use crate::core::options;
use crate::core::paths::{AppPaths, STEAM_APP_ID};
use crate::core::profiles::{self, LoadoutImportReport, ModProfile};
use crate::core::repository;
use crate::core::updater::{self, UpdateCheckResult};
use crate::core::war_api;

pub struct AppState {
    pub paths: AppPaths,
    pub image_cache: Arc<ImageCacheService>,
}

#[derive(Debug, Clone, Serialize)]
struct LibrarySnapshot {
    mods: Vec<ModMeta>,
    status: DeployStatusSummary,
    settings: AppSettings,
    auth: AuthBundle,
    nxm_registered: bool,
    war_text: String,
    cache_stats: CacheStats,
    favorites: Vec<RemoteMod>,
    profiles: Vec<ModProfile>,
}

#[derive(Debug, Clone, Serialize)]
struct DownloadProgressEvent {
    task_id: String,
    current: u64,
    total: u64,
    message: String,
    status: String, // "running" | "done" | "error"
}

fn build_library_snapshot(state: &AppState) -> LibrarySnapshot {
    let settings = config::load_settings(&state.paths);
    let install_dir = config::load_install_dir(&state.paths);
    let auth = auth::load_auth(&state.paths);
    let mut mods = repository::list_mods(&state.paths);

    let plan = deploy::build_plan(&state.paths, Some(&mods));
    let mut conflict_counts: HashMap<String, usize> = HashMap::new();
    for c in &plan.conflicts {
        let mut seen = std::collections::HashSet::new();
        for e in &c.entries {
            if seen.insert(&e.mod_id) {
                *conflict_counts.entry(e.mod_id.clone()).or_insert(0) += 1;
            }
        }
    }
    for m in &mut mods {
        m.conflict_count = *conflict_counts.get(&m.id).unwrap_or(&0);
    }

    let can_hl = deploy::can_hardlink(&state.paths, install_dir.as_deref());
    let dirty = deploy::is_dirty(
        &state.paths,
        install_dir.as_deref(),
        &settings.deploy_mode,
        &plan,
    );

    let status = DeployStatusSummary {
        install_dir: install_dir.map(|p| p.to_string_lossy().to_string()),
        base_dir: state.paths.base_dir.to_string_lossy().to_string(),
        can_hardlink: can_hl,
        is_dirty: dirty,
        enabled_mod_count: plan.enabled_mod_count,
        total_mod_count: mods.len(),
        total_patch_files: plan.files.len(),
        total_bytes: plan.total_bytes,
        conflicts: plan.conflicts,
    };

    LibrarySnapshot {
        mods,
        status,
        settings,
        auth,
        nxm_registered: nxm::is_nxm_registered_to_self(),
        war_text: war_api::load_cached_text(&state.paths),
        cache_stats: state.image_cache.stats(),
        favorites: favorites::load_favorites(&state.paths),
        profiles: profiles::list_profiles(&state.paths),
    }
}

#[tauri::command]
fn get_snapshot(state: State<'_, AppState>) -> LibrarySnapshot {
    build_library_snapshot(&state)
}

#[tauri::command]
fn get_mod_options(state: State<'_, AppState>, mod_id: String) -> Vec<OptionGroup> {
    options::load_groups(&state.paths, &mod_id)
}

#[tauri::command]
fn save_mod_options(
    state: State<'_, AppState>,
    mod_id: String,
    groups: Vec<OptionGroup>,
) -> Result<LibrarySnapshot, String> {
    options::save_groups(&state.paths, &mod_id, &groups)?;
    Ok(build_library_snapshot(&state))
}

#[tauri::command]
fn toggle_mods(
    state: State<'_, AppState>,
    mod_ids: Vec<String>,
    enabled: bool,
) -> Result<LibrarySnapshot, String> {
    let expanded = locks::expand_ids(&state.paths, &mod_ids);
    for id in expanded {
        if let Some(mut m) = repository::get_mod(&state.paths, &id) {
            if m.enabled != enabled {
                m.enabled = enabled;
                repository::save_meta(&m)?;
            }
        }
    }
    Ok(build_library_snapshot(&state))
}

#[tauri::command]
fn lock_mods(state: State<'_, AppState>, mod_ids: Vec<String>) -> Result<LibrarySnapshot, String> {
    locks::lock_ids(&state.paths, &mod_ids)?;
    Ok(build_library_snapshot(&state))
}

#[tauri::command]
fn unlock_mods(
    state: State<'_, AppState>,
    mod_ids: Vec<String>,
) -> Result<LibrarySnapshot, String> {
    locks::unlock_ids(&state.paths, &mod_ids)?;
    Ok(build_library_snapshot(&state))
}

#[tauri::command]
fn reorder_mods(
    state: State<'_, AppState>,
    ordered_ids: Vec<String>,
) -> Result<LibrarySnapshot, String> {
    repository::save_order(&state.paths, &ordered_ids)?;
    Ok(build_library_snapshot(&state))
}

#[derive(Debug, Deserialize)]
struct UpdateModMetaPayload {
    id: String,
    name: String,
    author: String,
    link: String,
    category: String,
    description: String,
}

#[tauri::command]
fn update_mod_meta(
    state: State<'_, AppState>,
    payload: UpdateModMetaPayload,
) -> Result<LibrarySnapshot, String> {
    let mut meta = repository::get_mod(&state.paths, &payload.id)
        .ok_or_else(|| "Mod 不存在".to_string())?;
    meta.name = if payload.name.trim().is_empty() {
        meta.id.clone()
    } else {
        payload.name.trim().chars().take(256).collect()
    };
    meta.author = payload.author.trim().chars().take(128).collect();
    meta.link = payload.link.trim().chars().take(2048).collect();
    meta.category = payload.category.trim().chars().take(64).collect();
    meta.description = payload.description.trim().chars().take(16_384).collect();
    repository::save_meta(&meta)?;
    Ok(build_library_snapshot(&state))
}

#[tauri::command]
fn delete_mod(state: State<'_, AppState>, mod_id: String) -> Result<LibrarySnapshot, String> {
    repository::delete_mod(&state.paths, &mod_id)?;
    let valid: std::collections::HashSet<String> = repository::list_mods(&state.paths)
        .into_iter()
        .map(|m| m.id)
        .collect();
    locks::prune(&state.paths, &valid);
    Ok(build_library_snapshot(&state))
}

#[tauri::command]
async fn deploy_mods(state: State<'_, AppState>) -> Result<(DeployResult, LibrarySnapshot), String> {
    let paths = state.paths.clone();
    let settings = config::load_settings(&paths);
    let install_dir = config::load_install_dir(&paths)
        .ok_or_else(|| "请先在「账号与设置」中配置 Helldivers 2 的 data 目录".to_string())?;
    let mode = settings.deploy_mode.clone();

    let res = tokio::task::spawn_blocking(move || deploy::deploy(&paths, &install_dir, &mode))
        .await
        .map_err(|e| e.to_string())??;
    Ok((res, build_library_snapshot(&state)))
}

#[tauri::command]
async fn purge_mods(state: State<'_, AppState>) -> Result<(PurgeResult, LibrarySnapshot), String> {
    let paths = state.paths.clone();
    let install_dir = config::load_install_dir(&paths)
        .ok_or_else(|| "请先配置游戏 data 目录".to_string())?;
    let res = tokio::task::spawn_blocking(move || deploy::purge_all(&paths, &install_dir))
        .await
        .map_err(|e| e.to_string())??;
    Ok((res, build_library_snapshot(&state)))
}

#[tauri::command]
async fn import_local_mods(
    state: State<'_, AppState>,
    source_paths: Vec<String>,
) -> Result<(Vec<ImportResult>, LibrarySnapshot), String> {
    let paths = state.paths.clone();
    let results = tokio::task::spawn_blocking(move || {
        let mut out = Vec::new();
        for sp in source_paths {
            out.push(importer::import_mod(&paths, &PathBuf::from(sp), "")?);
        }
        Ok::<Vec<ImportResult>, String>(out)
    })
    .await
    .map_err(|e| e.to_string())??;
    Ok((results, build_library_snapshot(&state)))
}

#[tauri::command]
fn set_install_dir(state: State<'_, AppState>, dir: String) -> Result<LibrarySnapshot, String> {
    let trimmed = dir.trim();
    if trimmed.is_empty() {
        return Err("游戏目录不能为空".to_string());
    }
    let mut p = PathBuf::from(trimmed);
    if p.join("data").is_dir()
        && p.file_name()
            .map(|n| !n.to_string_lossy().eq_ignore_ascii_case("data"))
            .unwrap_or(true)
    {
        p = p.join("data");
    }
    if !p.is_dir() {
        return Err(format!("所选游戏目录不存在：{}", p.display()));
    }
    let canon = std::fs::canonicalize(&p).unwrap_or_else(|_| p.clone());
    if canon.parent().is_none() {
        return Err("安全拦截：不能将磁盘根目录设为游戏 data 目录".to_string());
    }
    config::save_install_dir(&state.paths, &p).map_err(|e| e.to_string())?;
    Ok(build_library_snapshot(&state))
}

#[tauri::command]
fn update_settings(
    app: AppHandle,
    state: State<'_, AppState>,
    theme: Option<String>,
    deploy_mode: Option<String>,
    window_material: Option<String>,
    surface_opacity: Option<u8>,
    library_view: Option<String>,
) -> Result<LibrarySnapshot, String> {
    let mut settings = config::load_settings(&state.paths);
    if let Some(t) = theme {
        if matches!(t.as_str(), "system" | "dark" | "light") {
            settings.theme = t.clone();
            if let Some(win) = app.get_webview_window("main") {
                let tauri_theme = match t.as_str() {
                    "dark" => Some(tauri::Theme::Dark),
                    "light" => Some(tauri::Theme::Light),
                    _ => None,
                };
                let _ = win.set_theme(tauri_theme);
                apply_window_material(&win, &settings.window_material);
            }
        }
    }
    if let Some(dm) = deploy_mode {
        if matches!(dm.as_str(), "auto" | "hardlink" | "copy") {
            settings.deploy_mode = dm;
        }
    }
    if let Some(mat) = window_material {
        if matches!(mat.as_str(), "mica" | "mica_alt" | "acrylic" | "solid") {
            settings.window_material = mat.clone();
            if let Some(win) = app.get_webview_window("main") {
                apply_window_material(&win, &mat);
            }
        }
    }
    if let Some(op) = surface_opacity {
        settings.surface_opacity = op.clamp(55, 100);
    }
    if let Some(lv) = library_view {
        if matches!(lv.as_str(), "list" | "grid") {
            settings.library_view = lv;
        }
    }
    config::save_settings(&state.paths, &settings)?;
    Ok(build_library_snapshot(&state))
}

fn apply_window_material(win: &tauri::WebviewWindow, material: &str) {
    use tauri::window::{Effect, EffectsBuilder};
    let effects = match material {
        "mica" => EffectsBuilder::new().effect(Effect::Mica).build(),
        "mica_alt" => EffectsBuilder::new().effect(Effect::Tabbed).build(),
        "acrylic" => EffectsBuilder::new().effect(Effect::Acrylic).build(),
        _ => EffectsBuilder::new().clear_effects().build(),
    };
    let _ = win.set_effects(effects);
}

#[tauri::command]
async fn refresh_war_status(state: State<'_, AppState>) -> Result<String, String> {
    war_api::fetch_and_cache(&state.paths).await
}

#[tauri::command]
fn launch_game(app: AppHandle) -> Result<(), String> {
    app.opener()
        .open_url(format!("steam://rungameid/{STEAM_APP_ID}"), None::<&str>)
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn open_path(app: AppHandle, path: String) -> Result<(), String> {
    let trimmed = path.trim();
    if trimmed.starts_with("http://")
        || trimmed.starts_with("https://")
        || trimmed.starts_with("steam://")
        || trimmed.starts_with("nxm://")
    {
        // Direct Win32 ShellExecuteW via tauri-plugin-opener — NEVER truncates `&` query params like cmd.exe!
        app.opener()
            .open_url(trimmed, None::<&str>)
            .map_err(|e| e.to_string())
    } else {
        app.opener()
            .open_path(trimmed, None::<&str>)
            .map_err(|e| e.to_string())
    }
}

// ============================================================================
// Auth, Clipboard Smart-Detect & nxm://
// ============================================================================

#[tauri::command]
fn read_clipboard_text() -> String {
    arboard::Clipboard::new()
        .ok()
        .and_then(|mut cb| cb.get_text().ok())
        .unwrap_or_default()
}

#[tauri::command]
fn check_clipboard_for_auth(site: String) -> Option<String> {
    let text = read_clipboard_text();
    if site == "nexus" {
        return auth::looks_like_nexus_api_key(&text);
    }
    if site == "ayaka" {
        let extracted = auth::extract_cookie_smart(&text);
        if extracted.contains("xf_user=") || extracted.contains("xf_session=") {
            return Some(extracted);
        }
    }
    None
}

#[tauri::command]
async fn validate_nexus_auth(
    state: State<'_, AppState>,
    api_key: String,
) -> Result<LibrarySnapshot, String> {
    let validated = marketplace::validate_nexus_key(&api_key).await?;
    let mut bundle = auth::load_auth(&state.paths);
    bundle.nexus = validated;
    auth::save_auth(&state.paths, &bundle)?;
    Ok(build_library_snapshot(&state))
}

#[tauri::command]
fn logout_nexus(state: State<'_, AppState>) -> Result<LibrarySnapshot, String> {
    let mut bundle = auth::load_auth(&state.paths);
    bundle.nexus = NexusAuth::default();
    auth::save_auth(&state.paths, &bundle)?;
    Ok(build_library_snapshot(&state))
}

#[tauri::command]
async fn validate_ayaka_auth(
    state: State<'_, AppState>,
    api_key: String,
    cookie: String,
) -> Result<LibrarySnapshot, String> {
    let validated = marketplace::validate_ayaka_auth(&api_key, &cookie).await?;
    let mut bundle = auth::load_auth(&state.paths);
    bundle.ayaka = validated;
    auth::save_auth(&state.paths, &bundle)?;
    Ok(build_library_snapshot(&state))
}

#[tauri::command]
fn logout_ayaka(state: State<'_, AppState>) -> Result<LibrarySnapshot, String> {
    let mut bundle = auth::load_auth(&state.paths);
    bundle.ayaka = AyakaAuth::default();
    auth::save_auth(&state.paths, &bundle)?;
    Ok(build_library_snapshot(&state))
}

#[tauri::command]
fn register_nxm(state: State<'_, AppState>) -> Result<LibrarySnapshot, String> {
    nxm::register_nxm_protocol()?;
    Ok(build_library_snapshot(&state))
}

#[tauri::command]
fn get_mcp_config_snippet(state: State<'_, AppState>) -> String {
    agent::build_mcp_config_snippet(&state.paths)
}

#[tauri::command]
async fn check_for_updates() -> Result<UpdateCheckResult, String> {
    updater::check_github_release().await
}

// ============================================================================
// Marketplace & Cover Cache
// ============================================================================

#[tauri::command]
async fn search_marketplace(
    state: State<'_, AppState>,
    source: String,
    query: String,
    category: String,
    sort: String,
    page: usize,
    include_adult: bool,
) -> Result<SearchPage, String> {
    let auth = auth::load_auth(&state.paths);
    if source == "ayaka" {
        marketplace::search_ayaka(&auth.ayaka, &state.image_cache, &query, &category, &sort, page)
            .await
    } else {
        marketplace::search_nexus(
            &auth.nexus,
            &state.image_cache,
            &query,
            &category,
            &sort,
            page,
            18,
            include_adult,
        )
        .await
    }
}

#[tauri::command]
fn toggle_favorite(
    state: State<'_, AppState>,
    mod_item: RemoteMod,
) -> Result<(bool, Vec<RemoteMod>), String> {
    favorites::toggle_favorite(&state.paths, mod_item)
}

#[tauri::command]
fn save_profile(
    state: State<'_, AppState>,
    name: String,
    existing_id: Option<String>,
) -> Result<(ModProfile, LibrarySnapshot), String> {
    let prof = profiles::save_profile(&state.paths, &name, existing_id.as_deref())?;
    Ok((prof, build_library_snapshot(&state)))
}

#[tauri::command]
fn switch_profile(
    state: State<'_, AppState>,
    profile_id: String,
) -> Result<(ModProfile, LibrarySnapshot), String> {
    let prof = profiles::switch_profile(&state.paths, &profile_id)?;
    Ok((prof, build_library_snapshot(&state)))
}

#[tauri::command]
fn delete_profile(
    state: State<'_, AppState>,
    profile_id: String,
) -> Result<LibrarySnapshot, String> {
    profiles::delete_profile(&state.paths, &profile_id)?;
    Ok(build_library_snapshot(&state))
}

#[tauri::command]
async fn bisect_deploy_subset(
    state: State<'_, AppState>,
    enabled_ids: Vec<String>,
) -> Result<(DeployResult, LibrarySnapshot), String> {
    let paths = state.paths.clone();
    let settings = config::load_settings(&paths);
    let install_dir = config::load_install_dir(&paths)
        .filter(|p| p.is_dir())
        .ok_or_else(|| "请先在「账号与设置」中配置有效的 Helldivers 2 data 目录".to_string())?;
    let mode = settings.deploy_mode.clone();

    let res = tokio::task::spawn_blocking(move || {
        // Snapshot previous enabled IDs so any deploy failure cleanly rolls back `mod.yml`
        let prev_enabled: Vec<String> = repository::list_mods(&paths)
            .into_iter()
            .filter(|m| m.enabled)
            .map(|m| m.id)
            .collect();

        profiles::apply_exact_enabled_set(&paths, &enabled_ids)?;
        match deploy::deploy(&paths, &install_dir, &mode) {
            Ok(dep) => Ok(dep),
            Err(err) => {
                let _ = profiles::apply_exact_enabled_set(&paths, &prev_enabled);
                Err(err)
            }
        }
    })
    .await
    .map_err(|e| e.to_string())??;

    Ok((res, build_library_snapshot(&state)))
}

#[tauri::command]
fn export_loadout_json(state: State<'_, AppState>) -> Result<String, String> {
    profiles::export_loadout_json(&state.paths)
}

#[tauri::command]
fn import_loadout_json(
    state: State<'_, AppState>,
    raw_json: String,
) -> Result<(LoadoutImportReport, LibrarySnapshot), String> {
    let rep = profiles::import_loadout_json(&state.paths, &raw_json)?;
    Ok((rep, build_library_snapshot(&state)))
}

#[tauri::command]
async fn get_remote_files(
    state: State<'_, AppState>,
    mod_item: RemoteMod,
) -> Result<Vec<RemoteFile>, String> {
    let auth = auth::load_auth(&state.paths);
    if mod_item.source == "ayaka" {
        marketplace::get_ayaka_mod_files(&auth.ayaka, &mod_item).await
    } else {
        marketplace::get_nexus_mod_files(&auth.nexus, &mod_item.remote_id).await
    }
}

#[tauri::command]
async fn cache_cover_image(state: State<'_, AppState>, url: String) -> Result<String, String> {
    let path = marketplace::fetch_and_cache_cover(Arc::clone(&state.image_cache), &url).await?;
    Ok(path.to_string_lossy().to_string())
}

#[tauri::command]
fn clear_image_cache(state: State<'_, AppState>) -> CacheStats {
    state.image_cache.clear();
    state.image_cache.stats()
}

#[tauri::command]
async fn start_remote_download(
    app: AppHandle,
    state: State<'_, AppState>,
    task_id: String,
    mod_item: RemoteMod,
    file: RemoteFile,
    nxm_key: Option<String>,
    nxm_expires: Option<String>,
) -> Result<(ImportResult, LibrarySnapshot), String> {
    let auth = auth::load_auth(&state.paths);
    let (dl_url, cookie, api_key) = if mod_item.source == "nexus" {
        let u = marketplace::resolve_nexus_download_url(
            &auth.nexus,
            &mod_item.remote_id,
            &file.file_id,
            nxm_key.as_deref(),
            nxm_expires.as_deref(),
        )
        .await?;
        (u, None, None)
    } else {
        if file.download_url.is_empty() {
            return Err("未找到有效下载链接".to_string());
        }
        (
            file.download_url.clone(),
            Some(auth.ayaka.cookie.clone()),
            Some(auth.ayaka.api_key.clone()),
        )
    };

    let app_clone = app.clone();
    let tid = task_id.clone();
    let res = marketplace::download_and_import(
        &state.paths,
        &dl_url,
        &mod_item,
        cookie.as_deref(),
        api_key.as_deref(),
        move |cur, tot, msg| {
            let _ = app_clone.emit(
                "download-progress",
                DownloadProgressEvent {
                    task_id: tid.clone(),
                    current: cur,
                    total: tot,
                    message: msg.to_string(),
                    status: "running".to_string(),
                },
            );
        },
    )
    .await;

    match res {
        Ok(imp) => {
            let _ = app.emit(
                "download-progress",
                DownloadProgressEvent {
                    task_id,
                    current: 1,
                    total: 1,
                    message: format!("已自动复制到本地 Mod 库：{}", imp.mod_name),
                    status: "done".to_string(),
                },
            );
            Ok((imp, build_library_snapshot(&state)))
        }
        Err(err) => {
            let _ = app.emit(
                "download-progress",
                DownloadProgressEvent {
                    task_id,
                    current: 0,
                    total: 0,
                    message: err.clone(),
                    status: "error".to_string(),
                },
            );
            Err(err)
        }
    }
}

#[tauri::command]
async fn handle_nxm_uri(
    app: AppHandle,
    state: State<'_, AppState>,
    uri: String,
    task_id: String,
) -> Result<(ImportResult, LibrarySnapshot), String> {
    let parsed = nxm::parse_nxm_uri(&uri).ok_or_else(|| format!("无效的 nxm 链接：{uri}"))?;
    let auth = auth::load_auth(&state.paths);
    let mod_item = marketplace::get_nexus_mod_info(&auth.nexus, &parsed.mod_id.to_string())
        .await
        .unwrap_or(RemoteMod {
            source: "nexus".to_string(),
            remote_id: parsed.mod_id.to_string(),
            name: format!("Nexus Mod #{}", parsed.mod_id),
            author: String::new(),
            summary: String::new(),
            version: String::new(),
            picture_url: String::new(),
            cached_cover_path: None,
            page_url: format!(
                "https://www.nexusmods.com/{}/mods/{}",
                parsed.game_domain, parsed.mod_id
            ),
            downloads: 0,
            endorsements: 0,
            updated_at: String::new(),
            category: String::new(),
            adult_content: false,
        });

    let file = RemoteFile {
        file_id: parsed.file_id.to_string(),
        name: format!("file #{}", parsed.file_id),
        version: String::new(),
        size_bytes: 0,
        category: "MAIN".to_string(),
        download_url: String::new(),
        description: String::new(),
    };

    start_remote_download(app, state, task_id, mod_item, file, parsed.key, parsed.expires).await
}

pub fn run() {
    nxm::auto_repair_stale_hd2mm_nxm();
    let paths = AppPaths::resolve_default();
    let _ = paths.ensure_runtime_dirs();
    let image_cache = Arc::new(ImageCacheService::default_at(paths.cover_cache_dir()));

    // Startup background cache prune (keeps disk usage bounded <= 120MB & 14-day TTL)
    let prune_cache = Arc::clone(&image_cache);
    std::thread::spawn(move || {
        prune_cache.prune();
    });

    let initial_nxm: Option<String> = std::env::args()
        .skip(1)
        .find(|a| a.to_lowercase().starts_with("nxm://"));

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_single_instance::init(|app, args, _cwd| {
            if let Some(win) = app.get_webview_window("main") {
                let _ = win.unminimize();
                let _ = win.set_focus();
            }
            if let Some(nxm_arg) = args.iter().find(|a| a.to_lowercase().starts_with("nxm://")) {
                let _ = app.emit("nxm-link", nxm_arg.clone());
            }
        }))
        .manage(AppState { paths, image_cache })
        .setup(move |app| {
            let state = app.state::<AppState>();
            let settings = config::load_settings(&state.paths);
            if let Some(win) = app.get_webview_window("main") {
                let tauri_theme = match settings.theme.as_str() {
                    "dark" => Some(tauri::Theme::Dark),
                    "light" => Some(tauri::Theme::Light),
                    _ => None,
                };
                let _ = win.set_theme(tauri_theme);
                apply_window_material(&win, &settings.window_material);
            }
            if let Some(uri) = initial_nxm.clone() {
                let handle = app.handle().clone();
                std::thread::spawn(move || {
                    std::thread::sleep(std::time::Duration::from_millis(800));
                    let _ = handle.emit("nxm-link", uri);
                });
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_snapshot,
            get_mod_options,
            save_mod_options,
            toggle_mods,
            lock_mods,
            unlock_mods,
            reorder_mods,
            update_mod_meta,
            delete_mod,
            deploy_mods,
            purge_mods,
            import_local_mods,
            set_install_dir,
            update_settings,
            refresh_war_status,
            launch_game,
            open_path,
            read_clipboard_text,
            check_clipboard_for_auth,
            validate_nexus_auth,
            logout_nexus,
            validate_ayaka_auth,
            logout_ayaka,
            register_nxm,
            get_mcp_config_snippet,
            check_for_updates,
            search_marketplace,
            toggle_favorite,
            save_profile,
            switch_profile,
            delete_profile,
            bisect_deploy_subset,
            export_loadout_json,
            import_loadout_json,
            get_remote_files,
            cache_cover_image,
            clear_image_cache,
            start_remote_download,
            handle_nxm_uri,
        ])
        .run(tauri::generate_context!())
        .expect("error while running HD2MM Tauri application");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::models::{OptionChoice, OptionGroup};
    use tempfile::tempdir;

    #[test]
    fn test_hardlink_deploy_and_conflicts() {
        let tmp = tempdir().unwrap();
        let app_root = tmp.path().join("HD2MM");
        let game_data = tmp.path().join("Game").join("data");
        std::fs::create_dir_all(&game_data).unwrap();
        let paths = AppPaths::new(app_root.clone());
        paths.ensure_runtime_dirs().unwrap();

        for (id, order, content) in [("mod_a", 0, b"AAA"), ("mod_b", 1, b"BBB")] {
            let mdir = paths.mods_dir().join(id);
            let pdir = mdir.join("payloads").join("default");
            std::fs::create_dir_all(&pdir).unwrap();
            std::fs::write(pdir.join("9ba626afa44a3aa3.patch_0"), content).unwrap();
            let meta = ModMeta {
                id: id.to_string(),
                guid: String::new(),
                name: id.to_string(),
                author: String::new(),
                link: String::new(),
                order,
                enabled: true,
                description: String::new(),
                category: String::new(),
                preview: None,
                mod_dir: mdir.to_string_lossy().to_string(),
                preview_abs: None,
                payload_mtime: 0.0,
                total_bytes: 0,
                is_locked: false,
                conflict_count: 0,
                option_count: 1,
            };
            repository::save_meta(&meta).unwrap();
            options::save_groups(
                &paths,
                id,
                &[OptionGroup {
                    id: "g".into(),
                    name: "默认".into(),
                    description: String::new(),
                    image: None,
                    multiple: false,
                    choices: vec![OptionChoice {
                        id: "c".into(),
                        name: "默认".into(),
                        description: String::new(),
                        image: None,
                        payload: Some(r"payloads\default".into()),
                        selected: true,
                        children: vec![],
                    }],
                }],
            )
            .unwrap();
        }

        let res = deploy::deploy(&paths, &game_data, "auto").unwrap();
        assert_eq!(res.total_files, 2);
        assert_eq!(res.linked_count, 2);
        assert_eq!(res.written_bytes, 0);
        assert_eq!(res.conflicts.len(), 1);
        assert_eq!(res.conflicts[0].entries.len(), 2);

        // Second deploy -> 100% kept
        let res2 = deploy::deploy(&paths, &game_data, "auto").unwrap();
        assert_eq!(res2.kept_count, 2);
        assert_eq!(res2.linked_count, 0);
    }

    #[test]
    fn test_nxm_and_smart_cookie_extraction() {
        let link = nxm::parse_nxm_uri("nxm://helldivers2/mods/4664/files/14438?key=abc&expires=999").unwrap();
        assert_eq!(link.mod_id, 4664);
        assert_eq!(link.file_id, 14438);
        assert_eq!(link.key.as_deref(), Some("abc"));

        let curl = r#"curl 'https://ayakamods.com/' -H 'cookie: xf_user=123; xf_session=xyz' --compressed"#;
        assert_eq!(auth::extract_cookie_smart(curl), "xf_user=123; xf_session=xyz");
    }

    #[test]
    fn test_image_cache_lru_and_clear() {
        let tmp = tempdir().unwrap();
        let cache = ImageCacheService::new(tmp.path().join("covers"), 1024 * 1024, 14);
        // Generate valid 4x4 PNG
        let mut img = image::RgbImage::new(4, 4);
        img.put_pixel(0, 0, image::Rgb([59, 130, 246]));
        let mut buf = Vec::new();
        image::DynamicImage::ImageRgb8(img)
            .write_to(&mut std::io::Cursor::new(&mut buf), image::ImageFormat::Png)
            .unwrap();

        let p = cache.put_bytes("https://example.com/a.png", &buf).unwrap();
        assert!(p.is_file());
        assert!(cache.get_cached_path("https://example.com/a.png").is_some());
        assert_eq!(cache.stats().file_count, 1);
        assert_eq!(cache.clear(), 1);
        assert_eq!(cache.stats().file_count, 0);
    }

    #[test]
    fn test_profiles_and_loadout_roundtrip() {
        let tmp = tempdir().unwrap();
        let paths = AppPaths::new(tmp.path().join("HD2MM"));
        paths.ensure_runtime_dirs().unwrap();

        for (id, order, enabled) in [("mod_1", 0, true), ("mod_2", 1, false)] {
            let mdir = paths.mods_dir().join(id);
            std::fs::create_dir_all(&mdir).unwrap();
            let meta = ModMeta {
                id: id.into(),
                guid: String::new(),
                name: id.into(),
                author: String::new(),
                link: String::new(),
                order,
                enabled,
                description: String::new(),
                category: String::new(),
                preview: None,
                mod_dir: mdir.to_string_lossy().to_string(),
                preview_abs: None,
                payload_mtime: 0.0,
                total_bytes: 0,
                is_locked: false,
                conflict_count: 0,
                option_count: 0,
            };
            repository::save_meta(&meta).unwrap();
        }

        let prof = profiles::save_profile(&paths, "战术风", None).unwrap();
        assert_eq!(prof.enabled_count, 1);

        // Flip state, then switch back to profile
        profiles::apply_exact_enabled_set(&paths, &["mod_2".into()]).unwrap();
        assert!(!repository::get_mod(&paths, "mod_1").unwrap().enabled);
        assert!(repository::get_mod(&paths, "mod_2").unwrap().enabled);

        profiles::switch_profile(&paths, &prof.id).unwrap();
        assert!(repository::get_mod(&paths, "mod_1").unwrap().enabled);
        assert!(!repository::get_mod(&paths, "mod_2").unwrap().enabled);

        // Loadout export & import
        let exported = profiles::export_loadout_json(&paths).unwrap();
        profiles::apply_exact_enabled_set(&paths, &[]).unwrap();
        let rep = profiles::import_loadout_json(&paths, &exported).unwrap();
        assert_eq!(rep.matched_count, 1);
        assert!(repository::get_mod(&paths, "mod_1").unwrap().enabled);

        // Regression test P1-3: reject unsupported schema_version
        let bad_ver = r#"{"schema_version": 99, "exported_at": "", "mods": []}"#;
        assert!(profiles::import_loadout_json(&paths, bad_ver).is_err());

        // Regression test P0-2: restoring empty selected_choices clears all option checkboxes
        options::save_groups(
            &paths,
            "mod_1",
            &[OptionGroup {
                id: "g1".into(),
                name: "组1".into(),
                description: String::new(),
                image: None,
                multiple: true,
                choices: vec![OptionChoice {
                    id: "c1".into(),
                    name: "项1".into(),
                    description: String::new(),
                    image: None,
                    payload: Some("payloads/a".into()),
                    selected: false,
                    children: vec![],
                }],
            }],
        )
        .unwrap();
        let prof_empty = profiles::save_profile(&paths, "全不勾", None).unwrap();
        // Now check c1
        let mut gs = options::load_groups(&paths, "mod_1");
        gs[0].choices[0].selected = true;
        options::save_groups(&paths, "mod_1", &gs).unwrap();
        // Switch back to prof_empty -> c1 MUST become false!
        profiles::switch_profile(&paths, &prof_empty.id).unwrap();
        assert!(!options::load_groups(&paths, "mod_1")[0].choices[0].selected);
    }

    #[test]
    fn test_mcp_jsonrpc_handshake_and_tools() {
        let tmp = tempdir().unwrap();
        let paths = AppPaths::new(tmp.path().join("HD2MM"));
        paths.ensure_runtime_dirs().unwrap();

        let init_resp = agent::handle_mcp_request(
            &paths,
            &serde_json::json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize" }),
        )
        .unwrap();
        assert_eq!(init_resp["result"]["serverInfo"]["name"], "hd2mm");

        let list_resp = agent::handle_mcp_request(
            &paths,
            &serde_json::json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }),
        )
        .unwrap();
        let tools = list_resp["result"]["tools"].as_array().unwrap();
        assert!(tools.len() >= 9);

        let status_resp = agent::handle_mcp_request(
            &paths,
            &serde_json::json!({
                "jsonrpc": "2.0",
                "id": 3,
                "method": "tools/call",
                "params": { "name": "hd2mm_get_status", "arguments": {} }
            }),
        )
        .unwrap();
        assert_eq!(status_resp["result"]["isError"], false);
    }

    #[test]
    fn test_updater_semver_comparison() {
        assert!(updater::is_newer_version("1.0.0", "1.0.1"));
        assert!(updater::is_newer_version("1.2.0", "v2.0.0"));
        assert!(updater::is_newer_version("1.2.0", "1.10.0"));
        assert!(updater::is_newer_version("2.0.0-beta.1", "2.0.0"));
        assert!(updater::is_newer_version("2.0.0-beta.1", "2.0.0-beta.2"));
        assert!(updater::is_newer_version("2.0.0-beta.2", "2.0.0-beta.10"));
        assert!(!updater::is_newer_version("2.0.0", "2.0.0-rc.1"));
        assert!(!updater::is_newer_version("2.0.0", "v2.0.0"));
        assert!(!updater::is_newer_version("2.0.0", "1.9.9"));
    }

    #[test]
    fn test_nexus_thumbnail_candidate_url() {
        assert_eq!(
            marketplace::nexus_thumbnail_candidate(
                "https://staticdelivery.nexusmods.com/mods/6119/images/12345/12345-1712345-987.png"
            )
            .as_deref(),
            Some(
                "https://staticdelivery.nexusmods.com/mods/6119/images/thumbnails/12345/12345-1712345-987.png"
            )
        );
        // Already a thumbnail -> None
        assert_eq!(
            marketplace::nexus_thumbnail_candidate(
                "https://staticdelivery.nexusmods.com/mods/6119/images/thumbnails/12345/a.jpg"
            ),
            None
        );
        // Non-Nexus CDN -> None
        assert_eq!(
            marketplace::nexus_thumbnail_candidate("https://ayakamods.com/data/resource_icons/0/1.jpg"),
            None
        );
    }

    #[test]
    fn test_safety_containment_and_mod_id_guards() {
        use crate::core::safety;

        // mod_id traversal & Windows reserved device names
        for bad in [
            "",
            " ",
            ".",
            "..",
            "../evil",
            "..\\evil",
            "a/b",
            "a\\b",
            "C:\\Windows",
            "CON",
            "nul",
            "COM1.txt",
            "lpt9",
            " lead",
        ] {
            assert!(safety::validate_mod_id(bad).is_err(), "expected error for {bad:?}");
        }
        assert!(safety::validate_mod_id("my_mod_v2").is_ok());

        // sanitize_windows_name protects reserved names & lengths
        assert_eq!(safety::sanitize_windows_name("CON"), "mod_CON");
        assert_eq!(safety::sanitize_windows_name(".."), "unnamed_mod");
        let long = "a".repeat(250);
        assert!(safety::sanitize_windows_name(&long).chars().count() <= 120);

        // Repository delete_mod & options::save_groups reject traversal
        let tmp = tempdir().unwrap();
        let paths = AppPaths::new(tmp.path().join("HD2MM"));
        paths.ensure_runtime_dirs().unwrap();
        let sentinel = tmp.path().join("sentinel.txt");
        std::fs::write(&sentinel, "keep").unwrap();

        assert!(repository::delete_mod(&paths, "..\\..").is_err());
        assert!(repository::delete_mod(&paths, "../..").is_err());
        assert!(sentinel.is_file());
        assert!(options::save_groups(&paths, "..\\..", &[]).is_err());
        assert!(options::save_groups(&paths, "nonexistent_mod", &[]).is_err());

        // options::selected_payload_roots blocks escaped payloads
        let mdir = paths.mods_dir().join("safe_mod");
        std::fs::create_dir_all(&mdir).unwrap();
        let escaped_yaml = "- id: g1\n  name: G\n  multiple: false\n  choices:\n    - id: c1\n      name: C\n      payload: '..\\\\..\\\\..'\n      selected: true\n";
        std::fs::write(mdir.join("options.yml"), escaped_yaml).unwrap();
        assert!(options::selected_payload_roots(&paths, "safe_mod").is_empty());

        // purge_all blocks non-data directories
        let wrong_dir = tmp.path().join("not_game_folder");
        std::fs::create_dir_all(&wrong_dir).unwrap();
        std::fs::write(wrong_dir.join("9ba626afa44a3aa3.patch_0"), b"x").unwrap();
        assert!(deploy::purge_all(&paths, &wrong_dir).is_err());
        assert!(wrong_dir.join("9ba626afa44a3aa3.patch_0").is_file());

        // deploy stale-file deletion ignores path-traversal entries in deploy_state.json
        let game_data = tmp.path().join("Game").join("data");
        std::fs::create_dir_all(&game_data).unwrap();
        let outside = tmp.path().join("Game").join("keep_me.txt");
        std::fs::write(&outside, b"important").unwrap();
        let bad_state = serde_json::json!({
            "version": 1,
            "install_dir": game_data.to_string_lossy(),
            "updated_at": 0.0,
            "files": {
                "..\\keep_me.txt": {
                    "source": "", "mod_id": "x", "archive_hash": "x",
                    "patch_number": 0, "size": 1, "mtime_ns": 0, "mode": "copy"
                }
            }
        });
        std::fs::write(paths.deploy_state_file(), bad_state.to_string()).unwrap();
        deploy::deploy(&paths, &game_data, "auto").unwrap();
        assert!(outside.is_file(), "traversal entry in deploy_state must not delete outside files");
    }

    #[test]
    fn test_importer_blocks_manifest_traversal_zip_slip_and_preserves_existing_on_failure() {
        use std::io::Write;

        let tmp = tempdir().unwrap();
        let paths = AppPaths::new(tmp.path().join("HD2MM"));
        paths.ensure_runtime_dirs().unwrap();

        // 1. Import a valid mod with a GUID
        let v1_src = tmp.path().join("mod_v1");
        std::fs::create_dir_all(v1_src.join("opt1")).unwrap();
        std::fs::write(
            v1_src.join("manifest.json"),
            r#"{"Guid":"guid-test-1","Name":"MyMod","Options":[{"Name":"Opt1","Include":"opt1"}]}"#,
        )
        .unwrap();
        std::fs::write(v1_src.join("opt1").join("9ba626afa44a3aa3.patch_0"), b"V1_DATA").unwrap();
        let imp1 = importer::import_mod(&paths, &v1_src, "").unwrap();
        assert_eq!(imp1.mod_id, "MyMod");

        // 2. Try updating the SAME GUID with a malicious manifest.json attempting traversal
        let v2_bad = tmp.path().join("mod_v2_bad");
        std::fs::create_dir_all(&v2_bad).unwrap();
        std::fs::write(
            v2_bad.join("manifest.json"),
            r#"{"Guid":"guid-test-1","Name":"MyMod","Options":[{"Name":"Evil","Include":"../../outside"}]}"#,
        )
        .unwrap();
        assert!(importer::import_mod(&paths, &v2_bad, "").is_err());

        // Existing v1 payload MUST still be intact thanks to staging!
        let roots = options::selected_payload_roots(&paths, "MyMod");
        assert_eq!(roots.len(), 1);
        assert!(roots[0].join("9ba626afa44a3aa3.patch_0").is_file());

        // 2b. Valid update replacing preview.png with preview.jpg cleans stale preview.png
        let mod_dir = paths.mods_dir().join("MyMod");
        std::fs::create_dir_all(mod_dir.join("images")).unwrap();
        std::fs::write(mod_dir.join("images").join("preview.png"), b"OLD_PNG").unwrap();
        let v2_ok = tmp.path().join("mod_v2_ok");
        std::fs::create_dir_all(v2_ok.join("opt1")).unwrap();
        std::fs::write(
            v2_ok.join("manifest.json"),
            r#"{"Guid":"guid-test-1","Name":"MyMod","IconPath":"cover.jpg","Options":[{"Name":"Opt1","Include":"opt1"}]}"#,
        )
        .unwrap();
        std::fs::write(v2_ok.join("cover.jpg"), b"NEW_JPG").unwrap();
        std::fs::write(v2_ok.join("opt1").join("9ba626afa44a3aa3.patch_0"), b"V2_DATA").unwrap();
        importer::import_mod(&paths, &v2_ok, "").unwrap();
        assert!(!mod_dir.join("images").join("preview.png").exists(), "stale preview.png should be cleaned on update");
        assert!(mod_dir.join("images").join("preview.jpg").is_file());

        // 3. ZIP with traversal entry must be rejected and temp/extract_* cleaned up
        let bad_zip_path = tmp.path().join("evil.zip");
        {
            let f = std::fs::File::create(&bad_zip_path).unwrap();
            let mut zw = zip::ZipWriter::new(f);
            let opts = zip::write::SimpleFileOptions::default();
            zw.start_file("../escape.txt", opts).unwrap();
            zw.write_all(b"evil").unwrap();
            zw.finish().unwrap();
        }
        assert!(importer::import_mod(&paths, &bad_zip_path, "").is_err());
        let leftover_extracts: Vec<_> = std::fs::read_dir(paths.temp_dir())
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().starts_with("extract_"))
            .collect();
        assert!(leftover_extracts.is_empty(), "extract temp dir must be cleaned up on error");

        // 4. Archive bomb size cap test
        let bomb_zip = tmp.path().join("bomb.zip");
        {
            let f = std::fs::File::create(&bomb_zip).unwrap();
            let mut zw = zip::ZipWriter::new(f);
            let opts = zip::write::SimpleFileOptions::default();
            zw.start_file("9ba626afa44a3aa3.patch_0", opts).unwrap();
            zw.write_all(&vec![b'A'; 4096]).unwrap();
            zw.finish().unwrap();
        }
        let err = importer::import_mod_with_limits(&paths, &bomb_zip, "", 100, 1024, 1024);
        assert!(err.is_err(), "archive exceeding byte budget must be rejected");
    }
}

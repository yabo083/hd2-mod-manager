pub mod core;

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_opener::OpenerExt;

use crate::core::agent;
use crate::core::auth::{self, AuthStatusBundle, AyakaAuth, NexusAuth};
use crate::core::config;
use crate::core::deploy;
use crate::core::exporter::{self, ExportOutputMode, ExportPayloadMode, ExportResult};
use crate::core::favorites;
use crate::core::groups::{self, ModGroup};
use crate::core::image_cache::ImageCacheService;
use crate::core::importer::{self, DuplicateImportAction, ImportConflictItem};
use crate::core::local_source;
use crate::core::locks;
use crate::core::marketplace::{self, NexusSearchQuery, RemoteFile, RemoteMod, SearchPage};
use crate::core::models::{
    AppSettings, CacheStats, DeployResult, DeployStatusSummary, ImportResult, LocalSourceConfig,
    LocalSourceStatus, LocalSourceSyncResult, ModMeta, OptionGroup, PurgeResult,
};
use crate::core::nxm;
use crate::core::options;
use crate::core::paths::{AppPaths, STEAM_APP_ID};
use crate::core::profiles::{self, LoadoutImportReport, ModProfile};
use crate::core::repository;
use crate::core::safety;
use crate::core::store;
use crate::core::updater::{self, UpdateCheckResult};
use crate::core::war_api;
use crate::core::watcher::{self, WatcherSuppression, WorkspaceWatcherHandle};

pub struct AppState {
    pub paths: AppPaths,
    pub image_cache: Arc<ImageCacheService>,
    /// In-process serialization for every mutating workspace operation. Combined with the
    /// cross-process `hd2mm.lock` OS lock (see [`store::acquire_write_lock`]) this makes
    /// threads inside this process queue cheaply while `--cli` / `--mcp` / a second GUI
    /// instance are serialized by the OS file lock.
    pub op_lock: Arc<std::sync::Mutex<()>>,
    /// Monotonic snapshot sequence. Stamped at the START of every snapshot build so that a
    /// snapshot started after a mutation committed always outranks any slower snapshot that
    /// started before it (the frontend drops out-of-order snapshots).
    pub snapshot_seq: Arc<AtomicU64>,
    /// Lossless FIFO handoff for `nxm://` URIs. URIs are pushed by the CLI startup scan and by
    /// the single-instance callback, then drained exactly once by the frontend.
    pub pending_nxm: Arc<std::sync::Mutex<VecDeque<String>>>,
    /// Shared suppression guard so internal GUI write-lock mutations do not echo back as
    /// external `"workspace-disk-changed"` events.
    pub watcher_suppression: Arc<WatcherSuppression>,
    /// Live background filesystem watcher handle (populated during Tauri `.setup()`).
    pub watcher: Arc<std::sync::Mutex<Option<WorkspaceWatcherHandle>>>,
    /// Single-flight guard for background `local_source` auto-sync worker.
    pub auto_sync_running: Arc<AtomicBool>,
    pub auto_sync_pending: Arc<AtomicBool>,
}

#[derive(Debug, Clone, Serialize)]
struct LocalSourcePreview {
    suggested_pattern: Option<String>,
    parent_dir: Option<String>,
    status: LocalSourceStatus,
    is_dir: bool,
}

#[derive(Debug, Clone, Serialize)]
struct LocalSourceErrorEvent {
    mod_id: String,
    mod_name: String,
    error: String,
}

#[derive(Debug, Clone, Serialize)]
struct BatchLocalSourceSyncResult {
    synced: Vec<LocalSourceSyncResult>,
    failed: Vec<LocalSourceErrorEvent>,
}

/// Sync the external directories watched by `WorkspaceWatcherHandle` to match all currently
/// bound `local_source` entries across installed mods.
fn refresh_watcher_source_dirs_inner(
    watcher_mutex: &Arc<std::sync::Mutex<Option<WorkspaceWatcherHandle>>>,
    mods: &[ModMeta],
) {
    let dirs = local_source::collect_watch_directories(mods);
    if let Ok(guard) = watcher_mutex.lock() {
        if let Some(ref handle) = *guard {
            handle.set_source_dirs(dirs);
        }
    }
}

/// Panic-safe RAII resetter for `auto_sync_running`.
struct RunningFlagGuard(Arc<AtomicBool>);
impl Drop for RunningFlagGuard {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

/// Single-flight background auto-sync worker triggered when an external `local_source` directory
/// changes on disk. Waits for files to settle outside the workspace lock, then acquires the
/// workspace lock and executes transactional `sync_mod_from_local_source` for eligible mods.
///
/// Transient workspace-lock contention (`LOCK_BUSY_MESSAGE`) is retried with short backoff rather
/// than dropping the update or spamming error toasts.
fn schedule_local_source_auto_sync(
    app: AppHandle,
    paths: AppPaths,
    op_lock: Arc<std::sync::Mutex<()>>,
    suppression: Arc<WatcherSuppression>,
    running: Arc<AtomicBool>,
    pending: Arc<AtomicBool>,
) {
    pending.store(true, Ordering::SeqCst);
    if running
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return;
    }

    let running_for_err = Arc::clone(&running);
    if std::thread::Builder::new()
        .name("hd2mm-local-source-sync".to_string())
        .spawn(move || {
            let mut should_reschedule = false;
            {
                let _running_guard = RunningFlagGuard(Arc::clone(&running));
                const MAX_COALESCED_PASSES: usize = 6;
                let mut lock_retry_count = 0usize;

                for _ in 0..MAX_COALESCED_PASSES {
                    if !pending.swap(false, Ordering::SeqCst) {
                        break;
                    }
                    let mods = repository::list_mods(&paths);
                    let mut any_synced = false;
                    let mut hit_lock_busy = false;

                    for m in mods {
                        let Some(ref cfg) = m.local_source else {
                            continue;
                        };
                        if !cfg.auto_sync {
                            continue;
                        }
                        let needs_update = m
                            .local_source_status
                            .as_ref()
                            .map(|s| s.state == "update_available")
                            .unwrap_or(false);
                        if !needs_update {
                            continue;
                        }
                        let Ok(Some(cand)) = local_source::resolve_candidate(cfg) else {
                            continue;
                        };
                        if !local_source::is_candidate_settled(
                            &cand,
                            std::time::Duration::from_millis(450),
                        ) {
                            continue;
                        }

                        enum LockSyncOutcome {
                            Skipped,
                            Result(Result<LocalSourceSyncResult, String>),
                        }

                        // Re-verify auto_sync & update status under the workspace lock before mutating.
                        let outcome = {
                            let guard = match store::acquire_write_lock(
                                &op_lock,
                                &paths,
                                store::WORKSPACE_LOCK_TIMEOUT,
                            ) {
                                Ok(g) => g,
                                Err(ref e) if e == store::LOCK_BUSY_MESSAGE => {
                                    hit_lock_busy = true;
                                    break;
                                }
                                Err(e) => {
                                    let _ = app.emit(
                                        "local-source-error",
                                        LocalSourceErrorEvent {
                                            mod_id: m.id.clone(),
                                            mod_name: m.name.clone(),
                                            error: e,
                                        },
                                    );
                                    continue;
                                }
                            };
                            let suppress =
                                suppression.begin_scoped(watcher::CAT_MODS | watcher::CAT_CONFIG);
                            let res = match repository::get_mod(&paths, &m.id) {
                                Some(fresh)
                                    if fresh
                                        .local_source
                                        .as_ref()
                                        .is_some_and(|c| c.auto_sync)
                                        && fresh
                                            .local_source_status
                                            .as_ref()
                                            .is_some_and(|s| s.state == "update_available") =>
                                {
                                    LockSyncOutcome::Result(
                                        local_source::sync_mod_from_local_source(&paths, &m.id),
                                    )
                                }
                                _ => LockSyncOutcome::Skipped,
                            };
                            drop(suppress);
                            drop(guard);
                            res
                        };

                        match outcome {
                            LockSyncOutcome::Result(Ok(synced)) => {
                                any_synced = true;
                                let _ = app.emit("local-source-synced", synced);
                            }
                            LockSyncOutcome::Result(Err(err)) => {
                                let _ = app.emit(
                                    "local-source-error",
                                    LocalSourceErrorEvent {
                                        mod_id: m.id.clone(),
                                        mod_name: m.name.clone(),
                                        error: err,
                                    },
                                );
                            }
                            LockSyncOutcome::Skipped => {}
                        }
                    }

                    if any_synced {
                        let _ = app.emit(
                            "workspace-disk-changed",
                            watcher::WorkspaceDiskChangedEvent {
                                kind: "mods".to_string(),
                                kinds: vec!["mods".to_string()],
                                paths: Vec::new(),
                            },
                        );
                    }

                    if hit_lock_busy && lock_retry_count < 3 {
                        lock_retry_count += 1;
                        pending.store(true, Ordering::SeqCst);
                        std::thread::sleep(std::time::Duration::from_millis(1200));
                    }
                }
            }
            // Running guard has now dropped (`running == false`); check if a late event arrived.
            if pending.load(Ordering::SeqCst) {
                should_reschedule = true;
            }
            if should_reschedule {
                schedule_local_source_auto_sync(app, paths, op_lock, suppression, running, pending);
            }
        })
        .is_err()
    {
        running_for_err.store(false, Ordering::SeqCst);
    }
}

/// Run a mutating closure while holding BOTH the in-process `op_lock` and the cross-process
/// HD2MM workspace lock, suppressing only the specified watcher categories while the lock is held.
async fn with_write_lock_scoped_async<T, F>(
    state: &State<'_, AppState>,
    suppress_mask: u8,
    f: F,
) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce(&AppPaths) -> Result<T, String> + Send + 'static,
{
    let op_lock = Arc::clone(&state.op_lock);
    let paths = state.paths.clone();
    let suppression = Arc::clone(&state.watcher_suppression);
    tokio::task::spawn_blocking(move || {
        // Acquire the workspace lock FIRST so external writers (--cli / --mcp) holding the lock
        // ahead of us are never suppressed while we wait.
        let guard = store::acquire_write_lock(&op_lock, &paths, store::WORKSPACE_LOCK_TIMEOUT)?;
        let suppress = suppression.begin_scoped(suppress_mask);
        let out = f(&paths);
        // Drop suppression before releasing the workspace lock so any waiting CLI/MCP writer
        // that acquires `hd2mm.lock` immediately after us is NEVER suppressed.
        drop(suppress);
        drop(guard);
        out
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Run a mutating closure while holding BOTH the in-process `op_lock` and the cross-process
/// HD2MM workspace lock. The (blocking) guard is acquired and released inside a blocking task,
/// so it is never held across an `.await` and never stalls the async runtime.
/// Never use for code that awaits network I/O inside `f`.
async fn with_write_lock_async<T, F>(state: &State<'_, AppState>, f: F) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce(&AppPaths) -> Result<T, String> + Send + 'static,
{
    with_write_lock_scoped_async(state, watcher::CAT_ALL, f).await
}

/// Owned-`AppPaths` convenience flavour of [`with_write_lock_async`] for the heavy
/// deploy / purge / import / bisect closures that move `paths` into their callees.
async fn with_write_lock_blocking<T, F>(state: &State<'_, AppState>, f: F) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce(AppPaths) -> Result<T, String> + Send + 'static,
{
    with_write_lock_async(state, move |paths| f(paths.clone())).await
}

#[derive(Debug, Clone, Serialize)]
struct LibrarySnapshot {
    snapshot_seq: u64,
    mods: Vec<ModMeta>,
    status: DeployStatusSummary,
    settings: AppSettings,
    os_dark: bool,
    auth: AuthStatusBundle,
    nxm_registered: bool,
    war_text: String,
    cache_stats: CacheStats,
    favorites: Vec<RemoteMod>,
    profiles: Vec<ModProfile>,
    groups: Vec<ModGroup>,
}

#[derive(Debug, Clone, Serialize)]
struct DownloadProgressEvent {
    task_id: String,
    current: u64,
    total: u64,
    message: String,
    status: String, // "running" | "done" | "error"
}

/// Build a full library snapshot with a freshly minted monotonic sequence number.
///
/// The sequence is minted **before** any disk read: if snapshot A starts, then a mutation
/// commits, then snapshot B starts, `B.snapshot_seq > A.snapshot_seq` is guaranteed even if A
/// takes longer to walk the disk. The frontend relies on this to drop stale snapshots.
fn build_library_snapshot_inner(
    paths: &AppPaths,
    image_cache: &Arc<ImageCacheService>,
    snapshot_seq_counter: &Arc<AtomicU64>,
) -> LibrarySnapshot {
    let snapshot_seq = snapshot_seq_counter.fetch_add(1, Ordering::SeqCst) + 1;
    let settings = config::load_settings(paths);
    let install_dir = config::load_install_dir(paths);
    let auth = auth::load_auth(paths);
    let mut mods = repository::list_mods(paths);

    let plan = deploy::build_plan(paths, Some(&mods));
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

    let can_hl = deploy::can_hardlink(paths, install_dir.as_deref());
    let diff = deploy::compute_diff(paths, install_dir.as_deref(), &settings.deploy_mode, &plan);
    let dirty = diff.state == "dirty";

    let status = DeployStatusSummary {
        install_dir: install_dir.map(|p| p.to_string_lossy().to_string()),
        base_dir: paths.base_dir.to_string_lossy().to_string(),
        can_hardlink: can_hl,
        is_dirty: dirty,
        diff,
        enabled_mod_count: plan.enabled_mod_count,
        total_mod_count: mods.len(),
        total_patch_files: plan.files.len(),
        total_bytes: plan.total_bytes,
        conflicts: plan.conflicts,
    };

    let mod_groups = groups::list_groups(paths, Some(&mods));

    LibrarySnapshot {
        snapshot_seq,
        mods,
        status,
        settings,
        os_dark: config::is_os_dark_mode(),
        auth: auth.to_public(),
        nxm_registered: nxm::is_nxm_registered_to_self(),
        war_text: war_api::load_cached_text(paths),
        cache_stats: image_cache.stats(),
        favorites: favorites::load_favorites(paths),
        profiles: profiles::list_profiles(paths),
        groups: mod_groups,
    }
}

/// Build a snapshot (heavy disk walk + registry probes) on the blocking pool so the async
/// runtime thread stays responsive.
async fn build_snapshot_async(state: &State<'_, AppState>) -> Result<LibrarySnapshot, String> {
    let paths = state.paths.clone();
    let image_cache = Arc::clone(&state.image_cache);
    let seq = Arc::clone(&state.snapshot_seq);
    tokio::task::spawn_blocking(move || build_library_snapshot_inner(&paths, &image_cache, &seq))
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn get_snapshot(state: State<'_, AppState>) -> Result<LibrarySnapshot, String> {
    build_snapshot_async(&state).await
}

#[tauri::command]
async fn get_mod_options(
    state: State<'_, AppState>,
    mod_id: String,
) -> Result<Vec<OptionGroup>, String> {
    let paths = state.paths.clone();
    tokio::task::spawn_blocking(move || options::load_groups(&paths, &mod_id))
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn save_mod_options(
    state: State<'_, AppState>,
    mod_id: String,
    groups: Vec<OptionGroup>,
) -> Result<LibrarySnapshot, String> {
    with_write_lock_async(&state, move |paths| {
        options::save_groups(paths, &mod_id, &groups)
    })
    .await?;
    build_snapshot_async(&state).await
}

#[tauri::command]
async fn toggle_mods(
    state: State<'_, AppState>,
    mod_ids: Vec<String>,
    enabled: bool,
) -> Result<LibrarySnapshot, String> {
    with_write_lock_async(&state, move |paths| {
        let expanded = locks::expand_ids(paths, &mod_ids);
        for id in expanded {
            if let Some(mut m) = repository::get_mod(paths, &id) {
                if m.enabled != enabled {
                    m.enabled = enabled;
                    repository::save_meta(&m)?;
                }
            }
        }
        Ok(())
    })
    .await?;
    build_snapshot_async(&state).await
}

#[tauri::command]
async fn lock_mods(
    state: State<'_, AppState>,
    mod_ids: Vec<String>,
) -> Result<LibrarySnapshot, String> {
    with_write_lock_async(&state, move |paths| locks::lock_ids(paths, &mod_ids)).await?;
    build_snapshot_async(&state).await
}

#[tauri::command]
async fn unlock_mods(
    state: State<'_, AppState>,
    mod_ids: Vec<String>,
) -> Result<LibrarySnapshot, String> {
    with_write_lock_async(&state, move |paths| locks::unlock_ids(paths, &mod_ids)).await?;
    build_snapshot_async(&state).await
}

#[tauri::command]
async fn reorder_mods(
    state: State<'_, AppState>,
    ordered_ids: Vec<String>,
) -> Result<LibrarySnapshot, String> {
    with_write_lock_async(&state, move |paths| {
        repository::save_order(paths, &ordered_ids)
    })
    .await?;
    build_snapshot_async(&state).await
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
async fn update_mod_meta(
    state: State<'_, AppState>,
    payload: UpdateModMetaPayload,
) -> Result<LibrarySnapshot, String> {
    with_write_lock_async(&state, move |paths| {
        let mut meta =
            repository::get_mod(paths, &payload.id).ok_or_else(|| "Mod 不存在".to_string())?;
        meta.name = if payload.name.trim().is_empty() {
            meta.id.clone()
        } else {
            payload.name.trim().chars().take(256).collect()
        };
        meta.author = payload.author.trim().chars().take(128).collect();
        meta.link = payload.link.trim().chars().take(2048).collect();
        let requested_cat: String = payload.category.trim().chars().take(64).collect();
        let id_copy = meta.id.clone();
        let canonical_cat = groups::sync_mod_category(paths, &id_copy, &requested_cat)?;
        meta.category = canonical_cat;
        meta.description = payload.description.trim().chars().take(16_384).collect();
        repository::save_meta(&meta)
    })
    .await?;
    build_snapshot_async(&state).await
}

#[tauri::command]
async fn delete_mod(
    state: State<'_, AppState>,
    mod_id: String,
) -> Result<LibrarySnapshot, String> {
    with_write_lock_async(&state, move |paths| {
        repository::delete_mod(paths, &mod_id)?;
        let valid: std::collections::HashSet<String> = repository::list_mods(paths)
            .into_iter()
            .map(|m| m.id)
            .collect();
        locks::prune(paths, &valid);
        groups::prune(paths, &valid);
        Ok(())
    })
    .await?;
    let snap = build_snapshot_async(&state).await?;
    refresh_watcher_source_dirs_inner(&state.watcher, &snap.mods);
    Ok(snap)
}

/// Delete multiple mods by ID, pruning `mod_locks.yml` and `mod_groups.json` even if a
/// subset fails (e.g. symlink guard or busy handle), so disk state stays consistent.
fn delete_mods_batch_inner(paths: &AppPaths, mod_ids: &[String]) -> Result<usize, String> {
    if mod_ids.is_empty() {
        return Ok(0);
    }
    let mut unique_ids = Vec::with_capacity(mod_ids.len());
    let mut seen = std::collections::HashSet::new();
    for raw in mod_ids {
        let valid = safety::validate_mod_id(raw)?;
        if seen.insert(valid.to_string()) {
            unique_ids.push(valid.to_string());
        }
    }
    let mut count = 0usize;
    let mut errors: Vec<String> = Vec::new();
    for id in &unique_ids {
        match repository::delete_mod(paths, id) {
            Ok(true) => count += 1,
            Ok(false) => {}
            Err(e) => errors.push(format!("{id}: {e}")),
        }
    }
    let valid: std::collections::HashSet<String> = repository::list_mods(paths)
        .into_iter()
        .map(|m| m.id)
        .collect();
    locks::prune(paths, &valid);
    groups::prune(paths, &valid);
    if !errors.is_empty() {
        return Err(format!(
            "已删除 {count} 个 Mod，但部分删除失败：{}",
            errors.join("；")
        ));
    }
    Ok(count)
}

#[tauri::command]
async fn batch_delete_mods(
    state: State<'_, AppState>,
    mod_ids: Vec<String>,
) -> Result<(usize, LibrarySnapshot), String> {
    let deleted = with_write_lock_blocking(&state, move |paths| {
        delete_mods_batch_inner(&paths, &mod_ids)
    })
    .await?;
    let snap = build_snapshot_async(&state).await?;
    refresh_watcher_source_dirs_inner(&state.watcher, &snap.mods);
    Ok((deleted, snap))
}

#[tauri::command]
async fn create_group(
    state: State<'_, AppState>,
    name: String,
    color: String,
) -> Result<(ModGroup, LibrarySnapshot), String> {
    let group = with_write_lock_async(&state, move |paths| {
        groups::create_group(paths, &name, &color)
    })
    .await?;
    Ok((group, build_snapshot_async(&state).await?))
}

#[tauri::command]
async fn update_group(
    state: State<'_, AppState>,
    group_id: String,
    name: Option<String>,
    color: Option<String>,
    collapsed: Option<bool>,
) -> Result<(ModGroup, LibrarySnapshot), String> {
    let group = with_write_lock_async(&state, move |paths| {
        groups::update_group(
            paths,
            &group_id,
            name.as_deref(),
            color.as_deref(),
            collapsed,
        )
    })
    .await?;
    Ok((group, build_snapshot_async(&state).await?))
}

#[tauri::command]
async fn set_group_collapsed(
    state: State<'_, AppState>,
    group_id: String,
    collapsed: bool,
) -> Result<u64, String> {
    let seq_counter = Arc::clone(&state.snapshot_seq);
    // Suppress ONLY `CAT_CONFIG` (`mod_groups.json`) so concurrent external `mods/` or `game_data/`
    // edits are never suppressed, and bump `snapshot_seq` INSIDE the workspace lock so returned
    // sequence order strictly matches commit order.
    with_write_lock_scoped_async(&state, watcher::CAT_CONFIG, move |paths| {
        groups::set_group_collapsed(paths, &group_id, collapsed)?;
        let seq = seq_counter.fetch_add(1, Ordering::SeqCst) + 1;
        Ok(seq)
    })
    .await
}

#[tauri::command]
async fn delete_group(
    state: State<'_, AppState>,
    group_id: String,
) -> Result<LibrarySnapshot, String> {
    with_write_lock_async(&state, move |paths| groups::delete_group(paths, &group_id)).await?;
    build_snapshot_async(&state).await
}

#[tauri::command]
async fn reorder_groups(
    state: State<'_, AppState>,
    ordered_ids: Vec<String>,
) -> Result<LibrarySnapshot, String> {
    with_write_lock_async(&state, move |paths| groups::reorder_groups(paths, &ordered_ids)).await?;
    build_snapshot_async(&state).await
}

#[tauri::command]
async fn assign_mods_to_group(
    state: State<'_, AppState>,
    mod_ids: Vec<String>,
    group_id: Option<String>,
) -> Result<LibrarySnapshot, String> {
    with_write_lock_async(&state, move |paths| {
        groups::assign_mods_to_group(paths, &mod_ids, group_id.as_deref())
    })
    .await?;
    build_snapshot_async(&state).await
}

#[tauri::command]
async fn auto_categorize_ungrouped(
    state: State<'_, AppState>,
) -> Result<(usize, LibrarySnapshot), String> {
    let count = with_write_lock_async(&state, groups::auto_categorize_ungrouped).await?;
    Ok((count, build_snapshot_async(&state).await?))
}

#[tauri::command]
async fn sync_load_order_by_groups(
    state: State<'_, AppState>,
) -> Result<LibrarySnapshot, String> {
    with_write_lock_async(&state, groups::sync_load_order_by_groups).await?;
    build_snapshot_async(&state).await
}

#[tauri::command]
async fn deploy_mods(state: State<'_, AppState>) -> Result<(DeployResult, LibrarySnapshot), String> {
    let res = with_write_lock_blocking(&state, move |paths| {
        let install_dir = config::load_install_dir(&paths)
            .ok_or_else(|| "请先在「账号与设置」中配置 Helldivers 2 的 data 目录".to_string())?;
        let mode = config::load_settings(&paths).deploy_mode;
        deploy::deploy(&paths, &install_dir, &mode)
    })
    .await?;
    Ok((res, build_snapshot_async(&state).await?))
}

#[tauri::command]
async fn purge_mods(state: State<'_, AppState>) -> Result<(PurgeResult, LibrarySnapshot), String> {
    let res = with_write_lock_blocking(&state, move |paths| {
        let install_dir = config::load_install_dir(&paths)
            .ok_or_else(|| "请先配置游戏 data 目录".to_string())?;
        deploy::purge_all(&paths, &install_dir)
    })
    .await?;
    Ok((res, build_snapshot_async(&state).await?))
}

#[tauri::command]
async fn check_import_conflicts(
    state: State<'_, AppState>,
    source_paths: Vec<String>,
) -> Result<Vec<ImportConflictItem>, String> {
    let paths = state.paths.clone();
    tokio::task::spawn_blocking(move || {
        let srcs: Vec<PathBuf> = source_paths.into_iter().map(PathBuf::from).collect();
        importer::inspect_import_conflicts(&paths, &srcs)
    })
    .await
    .map_err(|e| e.to_string())
}

#[tauri::command]
async fn import_local_mods(
    state: State<'_, AppState>,
    source_paths: Vec<String>,
    conflict_actions: Option<HashMap<String, String>>,
    default_action: Option<String>,
) -> Result<(Vec<ImportResult>, LibrarySnapshot), String> {
    let results = with_write_lock_blocking(&state, move |paths| {
        let saved_policy = config::load_settings(&paths).duplicate_import_policy;
        let fallback_raw = default_action.as_deref().unwrap_or(&saved_policy);
        let fallback_action = DuplicateImportAction::parse(fallback_raw);
        let overrides = conflict_actions.unwrap_or_default();

        let mut out = Vec::new();
        let mut batch_touched_ids: std::collections::HashSet<String> =
            std::collections::HashSet::new();
        for sp in source_paths {
            let action = overrides
                .get(&sp)
                .map(|v| DuplicateImportAction::parse(v))
                .unwrap_or(fallback_action);
            let batch = importer::import_mods_or_bundle_with_exclusions(
                &paths,
                &PathBuf::from(&sp),
                "",
                action,
                Some(&batch_touched_ids),
            )?;
            for r in &batch {
                batch_touched_ids.insert(r.mod_id.clone());
            }
            out.extend(batch);
        }
        Ok(out)
    })
    .await?;
    Ok((results, build_snapshot_async(&state).await?))
}

#[tauri::command]
async fn replace_mod_from_path(
    state: State<'_, AppState>,
    mod_id: String,
    source_path: String,
) -> Result<(ImportResult, LibrarySnapshot), String> {
    let imp = with_write_lock_blocking(&state, move |paths| {
        importer::replace_mod_in_place(&paths, &mod_id, &PathBuf::from(source_path.trim()))
    })
    .await?;
    Ok((imp, build_snapshot_async(&state).await?))
}

#[tauri::command]
async fn preview_local_source(
    state: State<'_, AppState>,
    path: String,
    pattern: Option<String>,
) -> Result<LocalSourcePreview, String> {
    let paths = state.paths.clone();
    tokio::task::spawn_blocking(move || {
        let (validated_path, clean_pattern) =
            local_source::validate_local_source(&paths, &path, pattern.as_deref())?;
        let is_dir = validated_path.is_dir();
        let suggested_pattern = if !is_dir {
            validated_path
                .file_name()
                .and_then(|s| s.to_str())
                .and_then(local_source::suggest_version_pattern)
        } else {
            None
        };
        let parent_dir = if !is_dir {
            validated_path
                .parent()
                .map(|p| p.to_string_lossy().to_string())
        } else {
            Some(validated_path.to_string_lossy().to_string())
        };
        let probe_cfg = LocalSourceConfig {
            path: validated_path.to_string_lossy().to_string(),
            pattern: clean_pattern,
            auto_sync: false,
            last_synced_file: None,
            last_synced_mtime_ns: 0,
            last_synced_size: 0,
            last_synced_at: None,
        };
        let status = local_source::inspect_status(&probe_cfg);
        Ok(LocalSourcePreview {
            suggested_pattern,
            parent_dir,
            status,
            is_dir,
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn set_mod_local_source(
    state: State<'_, AppState>,
    mod_id: String,
    path: String,
    pattern: Option<String>,
    auto_sync: bool,
    sync_now: bool,
) -> Result<(Option<LocalSourceSyncResult>, LibrarySnapshot), String> {
    let synced = with_write_lock_blocking(&state, move |paths| {
        let prev_source = repository::get_mod(&paths, &mod_id).and_then(|m| m.local_source);
        local_source::bind_local_source(
            &paths,
            &mod_id,
            &path,
            pattern.as_deref(),
            auto_sync,
            !sync_now,
        )?;
        if sync_now {
            match local_source::sync_mod_from_local_source(&paths, &mod_id) {
                Ok(res) => Ok(Some(res)),
                Err(err) => {
                    // Roll back the binding so bind+sync_now is atomic on failure.
                    if let Some(mut m) = repository::get_mod(&paths, &mod_id) {
                        m.local_source = prev_source;
                        let _ = repository::save_meta(&m);
                    }
                    Err(err)
                }
            }
        } else {
            Ok(None)
        }
    })
    .await?;
    let snap = build_snapshot_async(&state).await?;
    refresh_watcher_source_dirs_inner(&state.watcher, &snap.mods);
    Ok((synced, snap))
}

#[tauri::command]
async fn clear_mod_local_source(
    state: State<'_, AppState>,
    mod_id: String,
) -> Result<LibrarySnapshot, String> {
    with_write_lock_async(&state, move |paths| {
        let _ = local_source::clear_local_source(paths, &mod_id)?;
        Ok(())
    })
    .await?;
    let snap = build_snapshot_async(&state).await?;
    refresh_watcher_source_dirs_inner(&state.watcher, &snap.mods);
    Ok(snap)
}

#[tauri::command]
async fn sync_mod_local_source(
    state: State<'_, AppState>,
    mod_id: String,
) -> Result<(LocalSourceSyncResult, LibrarySnapshot), String> {
    let res = with_write_lock_blocking(&state, move |paths| {
        local_source::sync_mod_from_local_source(&paths, &mod_id)
    })
    .await?;
    Ok((res, build_snapshot_async(&state).await?))
}

#[tauri::command]
async fn sync_all_local_sources(
    state: State<'_, AppState>,
) -> Result<(BatchLocalSourceSyncResult, LibrarySnapshot), String> {
    let batch = with_write_lock_blocking(&state, move |paths| {
        let mods = repository::list_mods(&paths);
        let mut synced = Vec::new();
        let mut failed = Vec::new();
        for m in mods {
            let needs_update = m
                .local_source_status
                .as_ref()
                .map(|s| s.state == "update_available")
                .unwrap_or(false);
            if !needs_update {
                continue;
            }
            match local_source::sync_mod_from_local_source(&paths, &m.id) {
                Ok(r) => synced.push(r),
                Err(e) => failed.push(LocalSourceErrorEvent {
                    mod_id: m.id.clone(),
                    mod_name: m.name.clone(),
                    error: e,
                }),
            }
        }
        Ok(BatchLocalSourceSyncResult { synced, failed })
    })
    .await?;
    Ok((batch, build_snapshot_async(&state).await?))
}

#[tauri::command]
async fn export_mods(
    app: AppHandle,
    state: State<'_, AppState>,
    mod_ids: Vec<String>,
    dest_path: String,
    output_mode: String,
    payload_mode: String,
) -> Result<ExportResult, String> {
    let out_mode = ExportOutputMode::parse(&output_mode)?;
    let pay_mode = ExportPayloadMode::parse(&payload_mode)?;
    let dest = PathBuf::from(dest_path.trim());
    let app_prog = app.clone();
    with_write_lock_blocking(&state, move |paths| {
        exporter::export_mods(&paths, &mod_ids, &dest, out_mode, pay_mode, move |ev| {
            let _ = app_prog.emit("export-progress", ev);
        })
    })
    .await
}

#[tauri::command]
async fn set_install_dir(
    state: State<'_, AppState>,
    dir: String,
) -> Result<LibrarySnapshot, String> {
    let dir_for_probe = dir.clone();
    let resolved = tokio::task::spawn_blocking(move || -> Result<PathBuf, String> {
        let trimmed = dir_for_probe.trim();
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
        Ok(p)
    })
    .await
    .map_err(|e| e.to_string())??;

    let resolved_for_watch = resolved.clone();
    with_write_lock_async(&state, move |paths| {
        config::save_install_dir(paths, &resolved)
    })
    .await?;
    if let Ok(guard) = state.watcher.lock() {
        if let Some(ref handle) = *guard {
            handle.set_install_dir(Some(resolved_for_watch));
        }
    }
    build_snapshot_async(&state).await
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
async fn update_settings(
    app: AppHandle,
    state: State<'_, AppState>,
    theme: Option<String>,
    deploy_mode: Option<String>,
    window_material: Option<String>,
    surface_opacity: Option<u8>,
    library_view: Option<String>,
    accent_color: Option<String>,
    language: Option<String>,
    duplicate_import_policy: Option<String>,
    github_mirror: Option<String>,
    star_prompt_status: Option<String>,
    star_prompt_snooze_until: Option<u64>,
) -> Result<LibrarySnapshot, String> {
    let valid_theme = theme.filter(|t| matches!(t.as_str(), "system" | "dark" | "light"));
    let valid_deploy_mode =
        deploy_mode.filter(|dm| matches!(dm.as_str(), "auto" | "hardlink" | "copy"));
    let valid_material = window_material
        .filter(|mat| matches!(mat.as_str(), "mica" | "mica_alt" | "acrylic" | "solid"));
    let valid_opacity = surface_opacity.map(|op| op.clamp(55, 100));
    let valid_library_view = library_view.filter(|lv| matches!(lv.as_str(), "list" | "grid"));
    let valid_accent = accent_color
        .as_deref()
        .and_then(config::normalize_hex_color);
    let valid_language = language.filter(|l| matches!(l.as_str(), "system" | "zh-CN" | "en-US"));
    let valid_dup_policy = duplicate_import_policy
        .filter(|p| matches!(p.as_str(), "ask" | "overwrite" | "keep_both"));
    let valid_github_mirror = match github_mirror {
        Some(raw) => Some(updater::normalize_mirror_setting(&raw).ok_or_else(|| {
            "镜像地址无效：仅支持内置加速节点或公网 https:// 镜像前缀（禁止内网/本地地址及查询参数）"
                .to_string()
        })?),
        None => None,
    };
    let valid_star_status = star_prompt_status
        .filter(|s| matches!(s.as_str(), "pending" | "snoozed" | "dismissed" | "starred"));

    // Clone the sanitised payload into the blocking task so the YAML write stays off the
    // async runtime thread; the window material/theme apply happens back on the async side.
    let saved = {
        let valid_theme = valid_theme.clone();
        let valid_deploy_mode = valid_deploy_mode.clone();
        let valid_material = valid_material.clone();
        let valid_library_view = valid_library_view.clone();
        let valid_accent = valid_accent.clone();
        let valid_language = valid_language.clone();
        let valid_dup_policy = valid_dup_policy.clone();
        let valid_github_mirror = valid_github_mirror.clone();
        let valid_star_status = valid_star_status.clone();
        with_write_lock_async(&state, move |paths| {
            // Apply ONLY the requested partial fields onto fresh disk state so concurrent
            // partial updates (e.g. debounced opacity + theme toggle) never clobber each other.
            let mut fresh = config::load_settings(paths);
            if let Some(ref t) = valid_theme {
                fresh.theme = t.clone();
            }
            if let Some(ref dm) = valid_deploy_mode {
                fresh.deploy_mode = dm.clone();
            }
            if let Some(ref mat) = valid_material {
                fresh.window_material = mat.clone();
            }
            if let Some(op) = valid_opacity {
                fresh.surface_opacity = op;
            }
            if let Some(ref lv) = valid_library_view {
                fresh.library_view = lv.clone();
            }
            if let Some(ref ac) = valid_accent {
                fresh.accent_color = ac.clone();
            }
            if let Some(ref lang) = valid_language {
                fresh.language = lang.clone();
            }
            if let Some(ref dp) = valid_dup_policy {
                fresh.duplicate_import_policy = dp.clone();
            }
            if let Some(ref gm) = valid_github_mirror {
                fresh.github_mirror = gm.clone();
            }
            if let Some(ref sp) = valid_star_status {
                fresh.star_prompt_status = sp.clone();
                if sp != "snoozed" {
                    fresh.star_prompt_snooze_until = 0;
                } else if star_prompt_snooze_until.is_none() {
                    let now = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|d| d.as_secs())
                        .unwrap_or(0);
                    fresh.star_prompt_snooze_until = now.saturating_add(7 * 86_400);
                }
            }
            if let Some(until) = star_prompt_snooze_until {
                if fresh.star_prompt_status == "snoozed" {
                    fresh.star_prompt_snooze_until = config::clamp_star_snooze_until(until);
                }
            }
            config::save_settings(paths, &fresh)?;
            Ok(fresh)
        })
        .await?
    };

    if let Some(win) = app.get_webview_window("main") {
        if let Some(ref t) = valid_theme {
            let tauri_theme = match t.as_str() {
                "dark" => Some(tauri::Theme::Dark),
                "light" => Some(tauri::Theme::Light),
                _ => None,
            };
            let _ = win.set_theme(tauri_theme);
            apply_window_material(&win, &saved.window_material);
        } else if let Some(ref mat) = valid_material {
            apply_window_material(&win, mat);
        }
    }

    build_snapshot_async(&state).await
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
fn open_external_url(app: AppHandle, url: String) -> Result<(), String> {
    let validated = safety::validate_public_https_url(&url)?;
    // Direct Win32 ShellExecuteW via tauri-plugin-opener — preserves `&` query params safely.
    app.opener()
        .open_url(validated.as_str(), None::<&str>)
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn open_local_dir(app: AppHandle, state: State<'_, AppState>, path: String) -> Result<(), String> {
    let install_dir = config::load_install_dir(&state.paths);
    let safe_dir =
        safety::validate_open_local_dir(&path, &state.paths.base_dir, install_dir.as_deref())?;
    app.opener()
        .open_path(safe_dir.to_string_lossy().as_ref(), None::<&str>)
        .map_err(|e| e.to_string())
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
    with_write_lock_async(&state, move |paths| {
        let mut bundle = auth::load_auth(paths);
        bundle.nexus = validated;
        auth::save_auth(paths, &bundle)
    })
    .await?;
    build_snapshot_async(&state).await
}

#[tauri::command]
async fn logout_nexus(state: State<'_, AppState>) -> Result<LibrarySnapshot, String> {
    with_write_lock_async(&state, move |paths| {
        let mut bundle = auth::load_auth(paths);
        bundle.nexus = NexusAuth::default();
        auth::save_auth(paths, &bundle)
    })
    .await?;
    build_snapshot_async(&state).await
}

#[tauri::command]
async fn validate_ayaka_auth(
    state: State<'_, AppState>,
    api_key: String,
    cookie: String,
) -> Result<LibrarySnapshot, String> {
    let validated = marketplace::validate_ayaka_auth(&api_key, &cookie).await?;
    with_write_lock_async(&state, move |paths| {
        let mut bundle = auth::load_auth(paths);
        bundle.ayaka = validated;
        auth::save_auth(paths, &bundle)
    })
    .await?;
    build_snapshot_async(&state).await
}

#[tauri::command]
async fn logout_ayaka(state: State<'_, AppState>) -> Result<LibrarySnapshot, String> {
    with_write_lock_async(&state, move |paths| {
        let mut bundle = auth::load_auth(paths);
        bundle.ayaka = AyakaAuth::default();
        auth::save_auth(paths, &bundle)
    })
    .await?;
    build_snapshot_async(&state).await
}

#[tauri::command]
async fn register_nxm(state: State<'_, AppState>) -> Result<LibrarySnapshot, String> {
    // Registry writes block — keep them off the async runtime thread.
    let registered = tokio::task::spawn_blocking(nxm::register_nxm_protocol)
        .await
        .map_err(|e| e.to_string())?;
    registered?;
    build_snapshot_async(&state).await
}

/// Append one `nxm://` URI to the handoff queue (FIFO).
fn enqueue_pending_nxm(queue: &Arc<std::sync::Mutex<VecDeque<String>>>, uri: String) {
    queue
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .push_back(uri);
}

/// Drain every queued `nxm://` URI in exact arrival (FIFO) order, leaving the queue empty.
fn drain_pending_nxm(queue: &Arc<std::sync::Mutex<VecDeque<String>>>) -> Vec<String> {
    let mut guard = queue
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    guard.drain(..).collect()
}

/// Hand every `nxm://` URI that arrived via CLI startup or the single-instance callback to the
/// frontend. The queue is drained atomically, so each URI is delivered exactly once.
#[tauri::command]
fn take_pending_nxm(state: State<'_, AppState>) -> Vec<String> {
    drain_pending_nxm(&state.pending_nxm)
}

#[tauri::command]
fn get_mcp_config_snippet(state: State<'_, AppState>) -> String {
    agent::build_mcp_config_snippet(&state.paths)
}

#[tauri::command]
async fn check_for_updates(state: State<'_, AppState>) -> Result<UpdateCheckResult, String> {
    let mirror = config::load_settings(&state.paths).github_mirror;
    updater::check_github_release_with_mirror(&mirror).await
}

#[tauri::command]
async fn install_update_and_relaunch(
    app: AppHandle,
    state: State<'_, AppState>,
    download_url: String,
    sha256_url: Option<String>,
) -> Result<(), String> {
    let current_exe = std::env::current_exe().map_err(|e| format!("无法获取当前程序路径：{e}"))?;
    let mirror = config::load_settings(&state.paths).github_mirror;

    let app_prog = app.clone();
    let staged_new = updater::download_and_stage_update_with_mirror(
        &current_exe,
        &download_url,
        sha256_url.as_deref(),
        &mirror,
        move |ev| {
            let _ = app_prog.emit("update-progress", ev);
        },
    )
    .await
    .inspect_err(|err| {
        let _ = app.emit(
            "update-progress",
            updater::UpdateProgressEvent {
                downloaded: 0,
                total: 0,
                stage: "error".to_string(),
                message: err.clone(),
            },
        );
    })?;

    let _ = app.emit(
        "update-progress",
        updater::UpdateProgressEvent {
            downloaded: 1,
            total: 1,
            stage: "installing".to_string(),
            message: "正在原位替换程序文件（数据、配置与快捷方式完整保留）...".to_string(),
        },
    );

    // Acquire the workspace write lock so we never exit mid-deploy or mid-import, then perform
    // the in-place executable replacement via `self-replace` and spawn the updated binary with
    // `--wait-pid`. `staged_new` (a `tempfile::TempPath`) is auto-deleted when dropped.
    let current_exe_clone = current_exe.clone();
    let swap_res = with_write_lock_async(&state, move |_paths| {
        updater::apply_staged_update(&staged_new)?;
        drop(staged_new);
        let cur_pid = std::process::id().to_string();
        std::process::Command::new(&current_exe_clone)
            .args(["--wait-pid", &cur_pid])
            .spawn()
            .map_err(|spawn_err| format!("替换完成但自动重启失败，请手动重新打开 HD2MM：{spawn_err}"))?;
        Ok(())
    })
    .await;

    if let Err(err) = swap_res {
        let _ = app.emit(
            "update-progress",
            updater::UpdateProgressEvent {
                downloaded: 0,
                total: 0,
                stage: "error".to_string(),
                message: err.clone(),
            },
        );
        return Err(err);
    }

    let _ = app.emit(
        "update-progress",
        updater::UpdateProgressEvent {
            downloaded: 1,
            total: 1,
            stage: "restarting".to_string(),
            message: "原位替换完成，正在重启至最新版本...".to_string(),
        },
    );

    // Allow the IPC Ok response to flush to WebView before exiting cleanly.
    let app_exit = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(180));
        app_exit.exit(0);
    });
    Ok(())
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
    // Strict source allowlist + bounded pagination (defends against infinite deep-page crawls).
    if source != "nexus" && source != "ayaka" {
        return Err(format!("不支持的市场来源：{source}"));
    }
    let page = page.clamp(1, 500);

    let auth = auth::load_auth(&state.paths);
    if source == "ayaka" {
        marketplace::search_ayaka(&auth.ayaka, &state.image_cache, &query, &category, &sort, page)
            .await
    } else {
        marketplace::search_nexus(
            &auth.nexus,
            &state.image_cache,
            &NexusSearchQuery {
                query: &query,
                category: &category,
                sort: &sort,
                page,
                page_size: 18,
                include_adult,
            },
        )
        .await
    }
}

#[tauri::command]
async fn toggle_favorite(
    state: State<'_, AppState>,
    mod_item: RemoteMod,
) -> Result<(bool, Vec<RemoteMod>), String> {
    with_write_lock_async(&state, move |paths| {
        favorites::toggle_favorite(paths, mod_item)
    })
    .await
}

#[tauri::command]
async fn save_profile(
    state: State<'_, AppState>,
    name: String,
    existing_id: Option<String>,
) -> Result<(ModProfile, LibrarySnapshot), String> {
    let prof = with_write_lock_async(&state, move |paths| {
        profiles::save_profile(paths, &name, existing_id.as_deref())
    })
    .await?;
    Ok((prof, build_snapshot_async(&state).await?))
}

#[tauri::command]
async fn switch_profile(
    state: State<'_, AppState>,
    profile_id: String,
) -> Result<(ModProfile, LibrarySnapshot), String> {
    let prof = with_write_lock_async(&state, move |paths| {
        profiles::switch_profile(paths, &profile_id)
    })
    .await?;
    Ok((prof, build_snapshot_async(&state).await?))
}

#[tauri::command]
async fn delete_profile(
    state: State<'_, AppState>,
    profile_id: String,
) -> Result<LibrarySnapshot, String> {
    with_write_lock_async(&state, move |paths| {
        profiles::delete_profile(paths, &profile_id)
    })
    .await?;
    build_snapshot_async(&state).await
}

#[tauri::command]
async fn bisect_deploy_subset(
    state: State<'_, AppState>,
    enabled_ids: Vec<String>,
) -> Result<(DeployResult, LibrarySnapshot), String> {
    let paths_for_probe = state.paths.clone();
    let install_dir = tokio::task::spawn_blocking(move || {
        config::load_install_dir(&paths_for_probe).filter(|p| p.is_dir())
    })
    .await
    .map_err(|e| e.to_string())?
    .ok_or_else(|| "请先在「账号与设置」中配置有效的 Helldivers 2 data 目录".to_string())?;

    let res = with_write_lock_blocking(&state, move |paths| {
        let mode = config::load_settings(&paths).deploy_mode;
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
    .await?;

    Ok((res, build_snapshot_async(&state).await?))
}

#[tauri::command]
async fn export_loadout_json(state: State<'_, AppState>) -> Result<String, String> {
    let paths = state.paths.clone();
    tokio::task::spawn_blocking(move || profiles::export_loadout_json(&paths))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn import_loadout_json(
    state: State<'_, AppState>,
    raw_json: String,
) -> Result<(LoadoutImportReport, LibrarySnapshot), String> {
    let rep = with_write_lock_async(&state, move |paths| {
        profiles::import_loadout_json(paths, &raw_json)
    })
    .await?;
    Ok((rep, build_snapshot_async(&state).await?))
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
async fn clear_image_cache(state: State<'_, AppState>) -> Result<CacheStats, String> {
    // Recursive directory walk + unlink is blocking I/O.
    let cache = Arc::clone(&state.image_cache);
    tokio::task::spawn_blocking(move || {
        cache.clear();
        cache.stats()
    })
    .await
    .map_err(|e| e.to_string())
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
    // Phase 1 (streaming HTTP Range resumable download) runs WITHOUT the workspace write lock:
    // partial bytes land in `temp/downloads/<key>.part`, so no workspace state is mutated.
    let download_res = marketplace::download_archive_to_temp(
        &state.paths,
        &dl_url,
        &mod_item,
        &file.file_id,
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

    // Phase 2 (extract + import + metadata merge) mutates the workspace, so it takes the
    // write lock — and the guard is released inside the blocking task, never across an await.
    let res = match download_res {
        Ok((archive_path, _filename)) => {
            let _ = app.emit(
                "download-progress",
                DownloadProgressEvent {
                    task_id: task_id.clone(),
                    current: 1,
                    total: 1,
                    message: "正在解压并复制到本地 Mod 库...".to_string(),
                    status: "running".to_string(),
                },
            );
            let import_mod_item = mod_item.clone();
            let cleanup_archive = archive_path.clone();
            let imported = with_write_lock_blocking(&state, move |paths| {
                marketplace::import_downloaded_archive(&paths, &archive_path, &import_mod_item)
            })
            .await;
            if imported.is_err() {
                let _ = std::fs::remove_file(&cleanup_archive);
            }

            match imported {
                // Phase 3a (cover download) stays outside the lock; phase 3b applies it under it.
                Ok(imp) if !mod_item.picture_url.is_empty() => {
                    if let Ok((ext, bytes)) =
                        marketplace::download_cover_bytes(&mod_item.picture_url).await
                    {
                        let mod_id = imp.mod_id.clone();
                        let _ = with_write_lock_blocking(&state, move |paths| {
                            marketplace::apply_remote_cover(&paths, &mod_id, &ext, &bytes)
                        })
                        .await;
                    }
                    Ok(imp)
                }
                other => other,
            }
        }
        Err(err) => Err(err),
    };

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
            Ok((imp, build_snapshot_async(&state).await?))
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
async fn discard_partial_download(
    state: State<'_, AppState>,
    source: String,
    mod_id: String,
    file_id: String,
) -> Result<bool, String> {
    let paths = state.paths.clone();
    tokio::task::spawn_blocking(move || {
        marketplace::discard_partial_download(&paths, &source, &mod_id, &file_id)
    })
    .await
    .map_err(|e| e.to_string())?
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

    // Startup background cache prune (<= 120MB & 14-day TTL) + orphan temp sweep
    // (extract_*/stage_* older than 2h, stale .part downloads older than 7 days).
    let prune_cache = Arc::clone(&image_cache);
    let sweep_paths = paths.clone();
    std::thread::spawn(move || {
        prune_cache.prune();
        let _ = sweep_paths.sweep_stale_temp(
            std::time::Duration::from_secs(2 * 3600),
            std::time::Duration::from_secs(7 * 24 * 3600),
        );
    });

    // Lossless `nxm://` handoff: the URI arriving as a CLI argument is queued BEFORE the
    // webview boots, so the frontend drains it via `take_pending_nxm` whenever it is ready.
    // No `sleep(800ms)` guessing and no chance of losing the link to a race.
    let pending_nxm: Arc<std::sync::Mutex<VecDeque<String>>> =
        Arc::new(std::sync::Mutex::new(VecDeque::new()));
    for arg in std::env::args().skip(1) {
        if arg.to_lowercase().starts_with("nxm://") {
            enqueue_pending_nxm(&pending_nxm, arg);
        }
    }

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_single_instance::init(|app, args, _cwd| {
            if let Some(win) = app.get_webview_window("main") {
                let _ = win.unminimize();
                let _ = win.set_focus();
            }
            let state = app.state::<AppState>();
            let mut queued = false;
            for arg in args.iter() {
                if arg.to_lowercase().starts_with("nxm://") {
                    enqueue_pending_nxm(&state.pending_nxm, arg.clone());
                    queued = true;
                }
            }
            if queued {
                // The URI itself stays in the queue; this is only a wake-up signal so the
                // frontend never has to poll — and never loses an event it wasn't listening for.
                let _ = app.emit("nxm-link-pending", ());
            }
        }))
        .manage(AppState {
            paths,
            image_cache,
            op_lock: Arc::new(std::sync::Mutex::new(())),
            snapshot_seq: Arc::new(AtomicU64::new(0)),
            pending_nxm,
            watcher_suppression: Arc::new(WatcherSuppression::new()),
            watcher: Arc::new(std::sync::Mutex::new(None)),
            auto_sync_running: Arc::new(AtomicBool::new(false)),
            auto_sync_pending: Arc::new(AtomicBool::new(false)),
        })
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::Focused(true) = event {
                let _ = window.emit("workspace-focus-check", ());
            }
        })
        .setup(move |app| {
            // Safe to sweep `.old`/`.new.*` only after `single_instance` confirms we are the sole instance.
            updater::cleanup_old_exe_for_current();
            let state = app.state::<AppState>();
            // Dynamically scope Tauri asset:// protocol to ONLY mods/ and cache/covers/
            // (never exposes auth.json or arbitrary files on disk).
            let asset_scope = app.asset_protocol_scope();
            let _ = asset_scope.allow_directory(state.paths.mods_dir(), true);
            let _ = asset_scope.allow_directory(state.paths.cover_cache_dir(), true);

            // Start real-time filesystem watcher for `mods/`, workspace config, game `data/`,
            // and any external bound `local_source` directories.
            let initial_install_dir = config::load_install_dir(&state.paths);
            let initial_mods = repository::list_mods(&state.paths);
            let initial_source_dirs = local_source::collect_watch_directories(&initial_mods);
            let app_for_watch = app.handle().clone();
            let paths_for_watch = state.paths.clone();
            let op_lock_for_watch = Arc::clone(&state.op_lock);
            let sup_for_watch = Arc::clone(&state.watcher_suppression);
            let running_for_watch = Arc::clone(&state.auto_sync_running);
            let pending_for_watch = Arc::clone(&state.auto_sync_pending);
            let watcher_handle = watcher::spawn_workspace_watcher(
                state.paths.clone(),
                initial_install_dir,
                Arc::clone(&state.watcher_suppression),
                move |ev| {
                    let has_local_source = ev.kinds.iter().any(|k| k == "local_source");
                    let _ = app_for_watch.emit("workspace-disk-changed", ev);
                    if has_local_source {
                        schedule_local_source_auto_sync(
                            app_for_watch.clone(),
                            paths_for_watch.clone(),
                            Arc::clone(&op_lock_for_watch),
                            Arc::clone(&sup_for_watch),
                            Arc::clone(&running_for_watch),
                            Arc::clone(&pending_for_watch),
                        );
                    }
                },
            );
            if !initial_source_dirs.is_empty() {
                watcher_handle.set_source_dirs(initial_source_dirs);
            }
            if let Ok(mut guard) = state.watcher.lock() {
                *guard = Some(watcher_handle);
            }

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
            batch_delete_mods,
            create_group,
            update_group,
            set_group_collapsed,
            delete_group,
            reorder_groups,
            assign_mods_to_group,
            auto_categorize_ungrouped,
            sync_load_order_by_groups,
            deploy_mods,
            purge_mods,
            check_import_conflicts,
            import_local_mods,
            replace_mod_from_path,
            preview_local_source,
            set_mod_local_source,
            clear_mod_local_source,
            sync_mod_local_source,
            sync_all_local_sources,
            export_mods,
            set_install_dir,
            update_settings,
            refresh_war_status,
            launch_game,
            open_external_url,
            open_local_dir,
            read_clipboard_text,
            check_clipboard_for_auth,
            validate_nexus_auth,
            logout_nexus,
            validate_ayaka_auth,
            logout_ayaka,
            register_nxm,
            get_mcp_config_snippet,
            check_for_updates,
            install_update_and_relaunch,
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
            discard_partial_download,
            handle_nxm_uri,
            take_pending_nxm,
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
                local_source: None,
                local_source_status: None,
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
                local_source: None,
                local_source_status: None,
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
        assert!(!updater::is_newer_version("2.0.0", "2.0.0+build.99"));
        assert!(!updater::is_newer_version("2.0.0", "1.9.9"));
        assert!(!updater::is_newer_version("2.0.0", "not-a-version"));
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

    /// Issue #21: two mods shipping case-differing archive hashes (`9BA6...` vs `9ba6...`) must
    /// be detected as a conflict and assigned distinct `patch_N` targets, because NTFS would
    /// otherwise resolve both to the same deployed file and silently overwrite one another.
    #[test]
    fn test_archive_hash_case_insensitive_conflict_detection() {
        let tmp = tempdir().unwrap();
        let paths = AppPaths::new(tmp.path().join("HD2MM"));
        let game_data = tmp.path().join("Game").join("data");
        std::fs::create_dir_all(&game_data).unwrap();
        paths.ensure_runtime_dirs().unwrap();

        for (id, order, hash, content) in [
            ("mod_upper", 0, "9BA626AFA44A3AA3", b"UPPER".as_slice()),
            ("mod_lower", 1, "9ba626afa44a3aa3", b"LOWER".as_slice()),
        ] {
            let mdir = paths.mods_dir().join(id);
            let pdir = mdir.join("payloads").join("default");
            std::fs::create_dir_all(&pdir).unwrap();
            std::fs::write(pdir.join(format!("{hash}.patch_0")), content).unwrap();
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
                local_source: None,
                local_source_status: None,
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

        let plan = deploy::build_plan(&paths, None);
        // Both case variants collapse onto ONE normalized archive hash.
        assert_eq!(plan.files.len(), 2);
        assert_eq!(plan.files[0].archive_hash, "9ba626afa44a3aa3");
        assert_eq!(plan.files[1].archive_hash, "9ba626afa44a3aa3");
        assert_eq!(plan.files[0].patch_number, 0);
        assert_eq!(plan.files[1].patch_number, 1);
        assert_ne!(plan.files[0].target_name, plan.files[1].target_name);

        // And it is reported as a real conflict between the two mods.
        assert_eq!(plan.conflicts.len(), 1);
        assert_eq!(plan.conflicts[0].archive_hash, "9ba626afa44a3aa3");
        let distinct: std::collections::HashSet<&str> = plan.conflicts[0]
            .entries
            .iter()
            .map(|e| e.mod_id.as_str())
            .collect();
        assert_eq!(distinct.len(), 2);

        // Deploying writes both files; neither overwrites the other.
        let res = deploy::deploy(&paths, &game_data, "auto").unwrap();
        assert_eq!(res.total_files, 2);
        assert_eq!(
            std::fs::read(game_data.join("9ba626afa44a3aa3.patch_0")).unwrap(),
            b"UPPER"
        );
        assert_eq!(
            std::fs::read(game_data.join("9ba626afa44a3aa3.patch_1")).unwrap(),
            b"LOWER"
        );
        assert!(!deploy::is_dirty(
            &paths,
            Some(&game_data),
            "auto",
            &deploy::build_plan(&paths, None)
        ));
    }

    /// Issue #21: switching from `hardlink` to `copy` must be detected as dirty and must
    /// replace the hardlink with an independent physical copy.
    #[test]
    fn test_hardlink_to_copy_mode_switch_replaces_link() {
        let tmp = tempdir().unwrap();
        let paths = AppPaths::new(tmp.path().join("HD2MM"));
        let game_data = tmp.path().join("Game").join("data");
        std::fs::create_dir_all(&game_data).unwrap();
        paths.ensure_runtime_dirs().unwrap();

        let mdir = paths.mods_dir().join("mod_hl");
        let pdir = mdir.join("payloads").join("default");
        std::fs::create_dir_all(&pdir).unwrap();
        std::fs::write(pdir.join("9ba626afa44a3aa3.patch_0"), b"PAYLOAD").unwrap();
        let meta = ModMeta {
            id: "mod_hl".to_string(),
            guid: String::new(),
            name: "mod_hl".to_string(),
            author: String::new(),
            link: String::new(),
            order: 0,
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
                local_source: None,
                local_source_status: None,
        };
        repository::save_meta(&meta).unwrap();
        options::save_groups(
            &paths,
            "mod_hl",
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

        // Hardlink deploy on the same volume.
        let res = deploy::deploy(&paths, &game_data, "hardlink").unwrap();
        assert_eq!(res.linked_count, 1, "expected hardlink mode, got {:?}", res.mode_used);
        let dst = game_data.join("9ba626afa44a3aa3.patch_0");
        let src = pdir.join("9ba626afa44a3aa3.patch_0");
        assert!(
            same_file::is_same_file(&src, &dst).unwrap_or(false),
            "payload and deployed target must share one inode after hardlink deploy"
        );
        assert!(!deploy::is_dirty(
            &paths,
            Some(&game_data),
            "hardlink",
            &deploy::build_plan(&paths, None)
        ));

        // Switching to `copy` must be reported dirty even though sizes/mtimes are identical.
        assert!(
            deploy::is_dirty(
                &paths,
                Some(&game_data),
                "copy",
                &deploy::build_plan(&paths, None)
            ),
            "hardlink -> copy switch must be dirty"
        );

        let res2 = deploy::deploy(&paths, &game_data, "copy").unwrap();
        assert_eq!(res2.copied_count, 1, "expected copy mode, got {:?}", res2.mode_used);
        assert!(
            !same_file::is_same_file(&src, &dst).unwrap_or(false),
            "copy deploy must replace the hardlink with an independent physical file"
        );
        assert_eq!(std::fs::read(&dst).unwrap(), b"PAYLOAD");
        // Overwriting the copy must not touch the mod payload.
        std::fs::write(&dst, b"MUTATED").unwrap();
        assert_eq!(std::fs::read(&src).unwrap(), b"PAYLOAD");
        assert!(!deploy::is_dirty(
            &paths,
            Some(&game_data),
            "copy",
            &deploy::build_plan(&paths, None)
        ));
    }

    /// Issue #21: atomic writes never truncate/lose data, and the workspace lock actually
    /// serializes writers (including inside one process).
    #[test]
    fn test_atomic_write_overwrite_and_workspace_lock_contention() {
        let tmp = tempdir().unwrap();
        let paths = AppPaths::new(tmp.path().join("HD2MM"));
        paths.ensure_runtime_dirs().unwrap();

        let target = paths.base_dir.join("config.yml");
        store::atomic_write_text(&target, "first\n").unwrap();
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "first\n");
        store::atomic_write_text(&target, "second-value\n").unwrap();
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "second-value\n");

        // No temp files left behind.
        let leftovers: Vec<_> = std::fs::read_dir(&paths.base_dir)
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
            .collect();
        assert!(
            leftovers.is_empty(),
            "atomic write must clean up its temp file: {leftovers:?}"
        );

        // Lock contention: while held, a second acquisition with a short timeout fails friendly.
        let guard = store::acquire_workspace_lock(&paths, std::time::Duration::from_secs(5)).unwrap();
        let err = store::acquire_workspace_lock(&paths, std::time::Duration::from_millis(120))
            .expect_err("second lock attempt must time out while the first is held");
        assert_eq!(err, store::LOCK_BUSY_MESSAGE);
        assert!(err.contains("另一个 HD2MM 实例"));
        drop(guard);

        // And it succeeds again once released.
        let guard2 = store::acquire_workspace_lock(&paths, std::time::Duration::from_secs(5)).unwrap();
        drop(guard2);
    }

    /// Issue #21: writing a fresh `.jpg` cover must remove stale `.webp` / `.png` siblings,
    /// otherwise `get_cached_path` (which probes webp -> jpg -> png) would keep serving the
    /// stale image.
    #[test]
    fn test_image_cache_clears_stale_extension_siblings() {
        let tmp = tempdir().unwrap();
        let cache = ImageCacheService::new(tmp.path().join("covers"), 1024 * 1024, 14);

        let mut img = image::RgbImage::new(4, 4);
        img.put_pixel(0, 0, image::Rgb([59, 130, 246]));
        let mut buf = Vec::new();
        image::DynamicImage::ImageRgb8(img)
            .write_to(&mut std::io::Cursor::new(&mut buf), image::ImageFormat::Png)
            .unwrap();

        let url = "https://example.com/cover.png";
        // Seed a stale `.webp` sibling for that URL.
        let hash_hex = {
            use sha2::Digest;
            let mut h = sha2::Sha256::new();
            h.update(url.as_bytes());
            hex::encode(h.finalize())
        };
        let stale_webp = cache.cache_dir().join(format!("{hash_hex}.webp"));
        std::fs::write(&stale_webp, b"STALE_WEBP").unwrap();
        assert!(stale_webp.is_file());

        let saved = cache.put_bytes(url, &buf).unwrap();
        assert!(saved.is_file());
        assert!(saved.to_string_lossy().ends_with(".jpg"));
        assert!(
            !stale_webp.exists(),
            "stale .webp sibling must be removed after writing .jpg"
        );
        assert_eq!(
            cache.get_cached_path(url).unwrap(),
            saved,
            "cache lookup must resolve to the fresh .jpg"
        );
    }

    /// Issue #21: partial deploy failure must still persist the files already written so they
    /// are never orphaned (owned by nobody, so never cleaned up later).
    #[test]
    fn test_partial_deploy_failure_persists_written_entries() {
        let tmp = tempdir().unwrap();
        let paths = AppPaths::new(tmp.path().join("HD2MM"));
        let game_data = tmp.path().join("Game").join("data");
        std::fs::create_dir_all(&game_data).unwrap();
        paths.ensure_runtime_dirs().unwrap();

        // A mod with two payload files, one of which we sabotage mid-deploy.
        let mdir = paths.mods_dir().join("mod_partial");
        let pdir = mdir.join("payloads").join("default");
        std::fs::create_dir_all(&pdir).unwrap();
        std::fs::write(pdir.join("9ba626afa44a3aa3.patch_0"), b"GOOD").unwrap();
        std::fs::write(pdir.join("aaaa1111bbbb2222.patch_0"), b"ALSO_GOOD").unwrap();
        let meta = ModMeta {
            id: "mod_partial".to_string(),
            guid: String::new(),
            name: "mod_partial".to_string(),
            author: String::new(),
            link: String::new(),
            order: 0,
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
                local_source: None,
                local_source_status: None,
        };
        repository::save_meta(&meta).unwrap();
        options::save_groups(
            &paths,
            "mod_partial",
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

        // Block the SECOND target with a directory so `std::fs::copy` fails on it.
        let plan = deploy::build_plan(&paths, None);
        assert_eq!(plan.files.len(), 2);
        let second = plan.files[1].target_name.clone();
        std::fs::create_dir_all(game_data.join(&second)).unwrap();

        let err = deploy::deploy(&paths, &game_data, "copy");
        assert!(err.is_err(), "deploy must fail when a target path is a directory");

        // The first file was written, and its manifest entry MUST already be on disk.
        let first = plan.files[0].target_name.clone();
        assert!(game_data.join(&first).is_file());
        let state_raw = std::fs::read_to_string(paths.deploy_state_file()).unwrap();
        let state_json: serde_json::Value = serde_json::from_str(&state_raw).unwrap();
        assert!(
            state_json["files"].get(&first).is_some(),
            "partially deployed file must be recorded in deploy_state.json: {state_raw}"
        );
    }

    #[test]
    fn test_zero_trust_auth_redaction_url_allowlist_and_local_dir_confinement() {
        use crate::core::auth::AuthBundle;

        // 1. AuthBundle::to_public() must NEVER serialize raw API keys or cookies
        let bundle = AuthBundle {
            nexus: NexusAuth {
                api_key: "SUPER_SECRET_NEXUS_KEY--12345".into(),
                username: "Helldiver".into(),
                user_id: 42,
                is_premium: true,
                avatar_url: String::new(),
            },
            ayaka: AyakaAuth {
                api_key: "SUPER_SECRET_AYAKA_KEY".into(),
                cookie: "xf_user=999; xf_session=TOPSECRET".into(),
                username: "DiverA".into(),
            },
        };
        let pub_json = serde_json::to_string(&bundle.to_public()).unwrap();
        assert!(!pub_json.contains("SUPER_SECRET"));
        assert!(!pub_json.contains("xf_session"));
        assert!(pub_json.contains("\"logged_in\":true"));
        assert!(pub_json.contains("\"has_api_key\":true"));
        assert!(pub_json.contains("\"has_cookie\":true"));

        // 2. HTTPS & host allowlist blocks SSRF, non-HTTPS, IP literals, and spoofed suffixes
        for bad_url in [
            "",
            "http://ayakamods.com/file.zip",
            "file:///C:/Windows/win.ini",
            "javascript:alert(1)",
            "steam://rungameid/553850",
            "https://127.0.0.1/admin",
            "https://169.254.169.254/latest/meta-data",
            "https://localhost/api",
            "https://foo.localhost/api",
            "https://user:pass@ayakamods.com/",
            "https://evil-ayakamods.com/file.zip",
            "https://ayakamods.com.evil.com/file.zip",
        ] {
            assert!(
                safety::validate_https_host_allowlist(bad_url, &["ayakamods.com"]).is_err(),
                "expected rejection for {bad_url}"
            );
        }
        assert!(
            safety::validate_https_host_allowlist(
                "https://ayakamods.com/games/helldivers-2.119/",
                &["ayakamods.com"]
            )
            .is_ok()
        );
        assert!(
            safety::validate_https_host_allowlist(
                "https://staticdelivery.nexusmods.com/mods/6119/images/1.png",
                &["nexusmods.com", "ayakamods.com"]
            )
            .is_ok()
        );

        // 3. validate_open_local_dir confines opening to workspace/game directories only
        let tmp = tempdir().unwrap();
        let base_dir = tmp.path().join("HD2MM");
        let mod_dir = base_dir.join("mods").join("demo");
        let game_data = tmp.path().join("Game").join("data");
        let outside_dir = tmp.path().join("Outside");
        let fake_exe = base_dir.join("evil.exe");
        std::fs::create_dir_all(&mod_dir).unwrap();
        std::fs::create_dir_all(&game_data).unwrap();
        std::fs::create_dir_all(&outside_dir).unwrap();
        std::fs::write(&fake_exe, b"MZ").unwrap();

        assert!(safety::validate_open_local_dir(
            &mod_dir.to_string_lossy(),
            &base_dir,
            Some(&game_data)
        )
        .is_ok());
        assert!(safety::validate_open_local_dir(
            &game_data.to_string_lossy(),
            &base_dir,
            Some(&game_data)
        )
        .is_ok());
        assert!(safety::validate_open_local_dir(
            &outside_dir.to_string_lossy(),
            &base_dir,
            Some(&game_data)
        )
        .is_err());
        assert!(safety::validate_open_local_dir(
            &fake_exe.to_string_lossy(),
            &base_dir,
            Some(&game_data)
        )
        .is_err());
        assert!(safety::validate_open_local_dir(
            r"\\attacker\share\evil.exe",
            &base_dir,
            Some(&game_data)
        )
        .is_err());
        assert!(safety::validate_open_local_dir(
            "//attacker/share/evil",
            &base_dir,
            Some(&game_data)
        )
        .is_err());
    }

    /// Issue #25: snapshots must carry a strictly increasing `snapshot_seq` so the frontend can
    /// drop out-of-order responses from slower, older disk walks.
    #[test]
    fn test_snapshot_seq_is_strictly_monotonic() {
        let tmp = tempdir().unwrap();
        let paths = AppPaths::new(tmp.path().join("HD2MM"));
        paths.ensure_runtime_dirs().unwrap();
        let image_cache = Arc::new(ImageCacheService::default_at(paths.cover_cache_dir()));
        let seq = Arc::new(AtomicU64::new(0));

        let first = build_library_snapshot_inner(&paths, &image_cache, &seq);
        let second = build_library_snapshot_inner(&paths, &image_cache, &seq);
        let third = build_library_snapshot_inner(&paths, &image_cache, &seq);

        assert_eq!(first.snapshot_seq, 1);
        assert_eq!(second.snapshot_seq, 2);
        assert_eq!(third.snapshot_seq, 3);
        assert!(second.snapshot_seq > first.snapshot_seq);
        assert!(third.snapshot_seq > second.snapshot_seq);
        assert_eq!(seq.load(Ordering::SeqCst), 3);
    }

    /// Issue #25: the `nxm://` handoff queue must preserve exact FIFO order and hand each URI to
    /// the frontend exactly once.
    #[test]
    fn test_pending_nxm_queue_is_lossless_fifo() {
        let queue: Arc<std::sync::Mutex<VecDeque<String>>> =
            Arc::new(std::sync::Mutex::new(VecDeque::new()));

        let uris = [
            "nxm://helldivers2/mods/111/files/222?key=a&expires=1",
            "nxm://helldivers2/mods/333/files/444?key=b&expires=2",
            "nxm://helldivers2/mods/555/files/666?key=c&expires=3",
        ];
        for uri in uris {
            enqueue_pending_nxm(&queue, uri.to_string());
        }

        // First drain returns everything in exact arrival order...
        assert_eq!(drain_pending_nxm(&queue), uris.to_vec());
        // ...and the queue is now completely empty, so a second drain yields nothing.
        assert!(drain_pending_nxm(&queue).is_empty());
        assert!(queue
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .is_empty());

        // The queue stays usable afterwards.
        enqueue_pending_nxm(&queue, "nxm://helldivers2/mods/777/files/888".to_string());
        assert_eq!(
            drain_pending_nxm(&queue),
            vec!["nxm://helldivers2/mods/777/files/888".to_string()]
        );
    }

    #[test]
    fn test_mcp_hardening_dry_run_bounded_reader_and_nxm_exact_matching() {
        use std::io::Cursor;
        use crate::core::agent::BoundedLine;

        // 1. Bounded stdio line reader rejects oversized lines without OOM and stays framed
        let input = format!("{}\n{{\"ok\":true}}\n", "x".repeat(64));
        let mut cursor = Cursor::new(input.as_bytes());
        assert_eq!(agent::read_bounded_line(&mut cursor, 32).unwrap(), BoundedLine::TooLong);
        assert_eq!(
            agent::read_bounded_line(&mut cursor, 32).unwrap(),
            BoundedLine::Line("{\"ok\":true}".to_string())
        );
        assert_eq!(agent::read_bounded_line(&mut cursor, 32).unwrap(), BoundedLine::Eof);

        // 2. JSON-RPC 2.0 strict validation: explicit null id gets reply; invalid id/method -> -32600
        let tmp = tempdir().unwrap();
        let paths = AppPaths::new(tmp.path().join("HD2MM"));
        paths.ensure_runtime_dirs().unwrap();

        let null_id_resp = agent::handle_mcp_request(
            &paths,
            &serde_json::json!({ "jsonrpc": "2.0", "id": null, "method": "ping" }),
        )
        .unwrap();
        assert_eq!(null_id_resp["id"], serde_json::Value::Null);
        assert!(null_id_resp.get("result").is_some());

        let bad_id_resp = agent::handle_mcp_request(
            &paths,
            &serde_json::json!({ "jsonrpc": "2.0", "id": {"bad": 1}, "method": "ping" }),
        )
        .unwrap();
        assert_eq!(bad_id_resp["error"]["code"], -32600);

        let missing_method_resp = agent::handle_mcp_request(
            &paths,
            &serde_json::json!({ "jsonrpc": "2.0", "id": 7 }),
        )
        .unwrap();
        assert_eq!(missing_method_resp["error"]["code"], -32600);

        // 3. MCP deploy & purge dry_run preview without touching disk
        let game_data = tmp.path().join("Game").join("data");
        std::fs::create_dir_all(&game_data).unwrap();
        config::save_install_dir(&paths, &game_data).unwrap();

        let mdir = paths.mods_dir().join("m1");
        let pdir = mdir.join("payloads").join("default");
        std::fs::create_dir_all(&pdir).unwrap();
        std::fs::write(pdir.join("9ba626afa44a3aa3.patch_0"), b"AAA").unwrap();
        repository::save_meta(&ModMeta {
            id: "m1".into(),
            guid: String::new(),
            name: "m1".into(),
            author: String::new(),
            link: String::new(),
            order: 0,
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
            option_count: 0,
                local_source: None,
                local_source_status: None,
        })
        .unwrap();

        let dry_deploy = agent::handle_mcp_request(
            &paths,
            &serde_json::json!({
                "jsonrpc": "2.0",
                "id": 10,
                "method": "tools/call",
                "params": { "name": "hd2mm_deploy", "arguments": { "dry_run": true } }
            }),
        )
        .unwrap();
        assert_eq!(dry_deploy["result"]["isError"], false);
        assert!(!game_data.join("9ba626afa44a3aa3.patch_0").exists(), "dry_run deploy must not write files");

        deploy::deploy(&paths, &game_data, "auto").unwrap();
        assert!(game_data.join("9ba626afa44a3aa3.patch_0").is_file());
        let dry_purge = agent::handle_mcp_request(
            &paths,
            &serde_json::json!({
                "jsonrpc": "2.0",
                "id": 11,
                "method": "tools/call",
                "params": { "name": "hd2mm_purge", "arguments": { "dry_run": true } }
            }),
        )
        .unwrap();
        assert_eq!(dry_purge["result"]["isError"], false);
        assert!(game_data.join("9ba626afa44a3aa3.patch_0").is_file(), "dry_run purge must not delete files");

        // 4. NXM exact command matching & non-hijacking auto-repair
        let self_exe = tmp.path().join("curr").join("hd2mm.exe");
        std::fs::create_dir_all(self_exe.parent().unwrap()).unwrap();
        std::fs::write(&self_exe, b"EXE").unwrap();

        let self_cmd = format!("\"{}\" \"%1\"", self_exe.display());
        assert!(nxm::command_matches_exe(&self_cmd, &self_exe));
        assert!(!nxm::should_auto_repair_command(&self_cmd, &self_exe));

        let stale_cmd = format!("\"{}\" \"%1\"", tmp.path().join("old_missing").join("hd2mm.exe").display());
        assert!(nxm::should_auto_repair_command(&stale_cmd, &self_exe));

        let other_exe = tmp.path().join("hd2mm_folder").join("vortex.exe");
        std::fs::create_dir_all(other_exe.parent().unwrap()).unwrap();
        std::fs::write(&other_exe, b"VORTEX").unwrap();
        let other_cmd = format!("\"{}\" \"%1\"", other_exe.display());
        assert!(!nxm::command_matches_exe(&other_cmd, &self_exe));
        assert!(!nxm::should_auto_repair_command(&other_cmd, &self_exe));

        let custom_missing_cmd = format!("\"{}\" \"%1\"", tmp.path().join("hd2mm-custom.exe").display());
        assert!(!nxm::should_auto_repair_command(&custom_missing_cmd, &self_exe));

        assert!(nxm::parse_nxm_uri("nxm://helldivers2/mods/0/files/10").is_none());
        assert!(nxm::parse_nxm_uri("nxm://helldivers2/mods/10/files/-1").is_none());
    }

    #[test]
    fn test_accent_color_validation_and_legacy_settings_compat() {
        assert_eq!(config::normalize_hex_color("#F5C518").as_deref(), Some("#f5c518"));
        assert_eq!(config::normalize_hex_color(" #38bdf8 ").as_deref(), Some("#38bdf8"));
        for bad in ["", "f5c518", "#fff", "#12345g", "red", "url(javascript:alert(1))"] {
            assert!(config::normalize_hex_color(bad).is_none(), "expected None for {bad:?}");
        }

        let tmp = tempdir().unwrap();
        let paths = AppPaths::new(tmp.path().join("HD2MM"));
        paths.ensure_runtime_dirs().unwrap();
        // Legacy settings.yml without `accent_color` must cleanly default to `#f5c518`
        std::fs::write(paths.settings_file(), "theme: dark\ndeploy_mode: auto\n").unwrap();
        let loaded = config::load_settings(&paths);
        assert_eq!(loaded.accent_color, "#f5c518");
        assert_eq!(loaded.language, "system");
    }

    #[test]
    fn test_updater_sha256_parsing_and_legacy_cleanup() {
        let valid_hash = "66ebc0299f43cd6a05483c38fc9bf778b9a4517432cabbbc76b41f8c91efba38";
        assert_eq!(
            updater::parse_sha256_file(&format!("{valid_hash}  hd2mm-windows-x64.exe\n")).as_deref(),
            Some(valid_hash)
        );
        assert!(updater::parse_sha256_file("not-a-hash  hd2mm.exe").is_none());
        assert!(updater::parse_sha256_file("").is_none());

        let tmp = tempdir().unwrap();
        let exe_path = tmp.path().join("hd2mm.exe");
        let old_exe = tmp.path().join("hd2mm.exe.old");
        let stale_new = tmp.path().join("hd2mm.exe.new.abc123");
        let data_file = tmp.path().join("settings.yml");
        std::fs::write(&exe_path, b"CURRENT_BINARY").unwrap();
        std::fs::write(&old_exe, b"OLD_BINARY").unwrap();
        std::fs::write(&stale_new, b"STALE_TEMP").unwrap();
        std::fs::write(&data_file, b"theme: dark\n").unwrap();

        // Startup cleanup removes legacy `.old` and stale `.new.*` while keeping exe & user data
        updater::cleanup_old_exe_beside(&exe_path);
        assert!(!old_exe.exists());
        assert!(!stale_new.exists());
        assert!(exe_path.is_file());
        assert!(data_file.is_file());

        // Mid-flight self-replace recovery: if hd2mm.exe was relocated and swap failed, recover it
        std::fs::remove_file(&exe_path).unwrap();
        let relocated = tmp.path().join(".hd2mm.abcdef123456.__relocated__.exe");
        std::fs::write(&relocated, b"ORIGINAL_BINARY").unwrap();
        assert!(updater::recover_relocated_exe(&exe_path, &[tmp.path().to_path_buf()]));
        assert_eq!(std::fs::read(&exe_path).unwrap(), b"ORIGINAL_BINARY");
        assert!(!relocated.exists());

        // Windows FILE_ATTRIBUTE_TEMPORARY clearing on staged tempfile
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            const FILE_ATTRIBUTE_TEMPORARY: u32 = 0x100;

            let tf = tempfile::Builder::new()
                .prefix("hd2mm.exe.new.")
                .tempfile_in(tmp.path())
                .unwrap();
            let tp = tf.into_temp_path();
            updater::clear_temporary_attribute(&tp);
            let attrs = std::fs::metadata(&tp).unwrap().file_attributes();
            assert_eq!(
                attrs & FILE_ATTRIBUTE_TEMPORARY,
                0,
                "FILE_ATTRIBUTE_TEMPORARY must be cleared before self-replace copy"
            );
        }
    }

    #[test]
    fn test_export_single_selected_separate_and_bundle_roundtrip() {
        let tmp = tempdir().unwrap();
        let src_paths = AppPaths::new(tmp.path().join("HD2MM_SRC"));
        src_paths.ensure_runtime_dirs().unwrap();

        // Create Mod A (multi-option with cover + option image) and Mod B (simple flat mod)
        let mod_a_dir = src_paths.mods_dir().join("mod_a");
        std::fs::create_dir_all(mod_a_dir.join("payloads").join("opt_2k")).unwrap();
        std::fs::create_dir_all(mod_a_dir.join("payloads").join("opt_4k")).unwrap();
        std::fs::create_dir_all(mod_a_dir.join("images")).unwrap();
        std::fs::write(
            mod_a_dir.join("payloads").join("opt_2k").join("9ba626afa44a3aa3.patch_0"),
            b"PATCH_2K",
        )
        .unwrap();
        std::fs::write(
            mod_a_dir.join("payloads").join("opt_4k").join("9ba626afa44a3aa3.patch_0"),
            b"PATCH_4K",
        )
        .unwrap();
        std::fs::write(mod_a_dir.join("images").join("preview.png"), b"PNG_COVER").unwrap();
        std::fs::write(mod_a_dir.join("images").join("opt2k.jpg"), b"JPG_OPT").unwrap();
        repository::save_meta(&ModMeta {
            id: "mod_a".into(),
            guid: String::new(),
            name: "Armor Pack: Ultra".into(),
            author: "Tester".into(),
            link: "https://example.com/mod-a".into(),
            order: 0,
            enabled: true,
            description: "Multi-option armor mod".into(),
            category: "Armor".into(),
            preview: Some("images/preview.png".into()),
            mod_dir: mod_a_dir.to_string_lossy().to_string(),
            preview_abs: None,
            payload_mtime: 0.0,
            total_bytes: 0,
            is_locked: false,
            conflict_count: 0,
            option_count: 2,
                local_source: None,
                local_source_status: None,
        })
        .unwrap();
        options::save_groups(
            &src_paths,
            "mod_a",
            &[OptionGroup {
                id: "tex".into(),
                name: "Texture Quality".into(),
                description: "Choose resolution".into(),
                image: None,
                multiple: false,
                choices: vec![
                    OptionChoice {
                        id: "opt_2k".into(),
                        name: "2K".into(),
                        description: "Balanced".into(),
                        image: Some("images/opt2k.jpg".into()),
                        payload: Some("payloads\\opt_2k".into()),
                        selected: true,
                        children: vec![],
                    },
                    OptionChoice {
                        id: "opt_4k".into(),
                        name: "4K".into(),
                        description: "Sharp".into(),
                        image: None,
                        payload: Some("payloads\\opt_4k".into()),
                        selected: false,
                        children: vec![],
                    },
                ],
            }],
        )
        .unwrap();

        let mod_b_dir = src_paths.mods_dir().join("mod_b");
        std::fs::create_dir_all(mod_b_dir.join("payloads").join("default")).unwrap();
        std::fs::write(
            mod_b_dir.join("payloads").join("default").join("aabbccddeeff0011.patch_0"),
            b"VOICE_MOD",
        )
        .unwrap();
        repository::save_meta(&ModMeta {
            id: "mod_b".into(),
            guid: "11111111-2222-4333-8444-555555555555".into(),
            name: "Voice Pack".into(),
            author: "Audio".into(),
            link: String::new(),
            order: 1,
            enabled: true,
            description: "Simple voice mod".into(),
            category: "Audio".into(),
            preview: None,
            mod_dir: mod_b_dir.to_string_lossy().to_string(),
            preview_abs: None,
            payload_mtime: 0.0,
            total_bytes: 0,
            is_locked: false,
            conflict_count: 0,
            option_count: 1,
                local_source: None,
                local_source_status: None,
        })
        .unwrap();

        // 1. Single Mod full `.zip` export -> manifest.json has valid RFC-4122 Guid, Version=1, Include array
        let single_zip = tmp.path().join("mod_a_full.zip");
        let res_full = exporter::export_mods(
            &src_paths,
            &["mod_a".into()],
            &single_zip,
            ExportOutputMode::Zip,
            ExportPayloadMode::Full,
            |_| {},
        )
        .unwrap();
        assert_eq!(res_full.exported_count, 1);
        assert!(single_zip.is_file());

        {
            let mut za = zip::ZipArchive::new(std::fs::File::open(&single_zip).unwrap()).unwrap();
            let mut mraw = String::new();
            std::io::Read::read_to_string(&mut za.by_name("manifest.json").unwrap(), &mut mraw)
                .unwrap();
            let mv: serde_json::Value = serde_json::from_str(&mraw).unwrap();
            assert_eq!(mv["Version"], 1);
            assert!(uuid::Uuid::parse_str(mv["Guid"].as_str().unwrap()).is_ok());
            assert_eq!(mv["Name"], "Armor Pack: Ultra");
            assert_eq!(mv["IconPath"], "icon.png");
            let subs = mv["Options"][0]["SubOptions"].as_array().unwrap();
            assert_eq!(subs.len(), 2);
            assert!(subs[0]["Include"].is_array());
        }

        // Round-trip into a fresh HD2MM workspace preserves metadata, cover & both options
        let dst_paths = AppPaths::new(tmp.path().join("HD2MM_DST"));
        dst_paths.ensure_runtime_dirs().unwrap();
        let imp_a = importer::import_mod(&dst_paths, &single_zip, "Armor").unwrap();
        assert_eq!(imp_a.mod_name, "Armor Pack: Ultra");
        assert_eq!(imp_a.option_count, 2);
        let imported_a = repository::get_mod(&dst_paths, &imp_a.mod_id).unwrap();
        assert!(imported_a.preview_abs.is_some());

        // 2. Single Mod `Selected` mode exports ONLY the active 2K patch flattened at root
        let selected_zip = tmp.path().join("mod_a_selected.zip");
        exporter::export_mods(
            &src_paths,
            &["mod_a".into()],
            &selected_zip,
            ExportOutputMode::Zip,
            ExportPayloadMode::Selected,
            |_| {},
        )
        .unwrap();
        {
            let mut za = zip::ZipArchive::new(std::fs::File::open(&selected_zip).unwrap()).unwrap();
            let mut buf = Vec::new();
            std::io::Read::read_to_end(
                &mut za.by_name("9ba626afa44a3aa3.patch_0").unwrap(),
                &mut buf,
            )
            .unwrap();
            assert_eq!(buf, b"PATCH_2K");
        }

        // 3. Batch `SeparateZips` exports two independent `.zip` archives into a directory
        let sep_dir = tmp.path().join("separate_out");
        let res_sep = exporter::export_mods(
            &src_paths,
            &["mod_a".into(), "mod_b".into()],
            &sep_dir,
            ExportOutputMode::SeparateZips,
            ExportPayloadMode::Full,
            |_| {},
        )
        .unwrap();
        assert_eq!(res_sep.exported_count, 2);
        assert_eq!(res_sep.output_paths.len(), 2);
        assert!(PathBuf::from(&res_sep.output_paths[0]).is_file());
        assert!(PathBuf::from(&res_sep.output_paths[1]).is_file());

        // 4. Batch `BundleZip` exports single archive with `hd2mm_bundle.json` and round-trips via `import_mods_or_bundle`
        let bundle_zip = tmp.path().join("my_pack.zip");
        let res_bundle = exporter::export_mods(
            &src_paths,
            &["mod_a".into(), "mod_b".into()],
            &bundle_zip,
            ExportOutputMode::BundleZip,
            ExportPayloadMode::Full,
            |_| {},
        )
        .unwrap();
        assert_eq!(res_bundle.exported_count, 2);
        assert!(bundle_zip.is_file());

        let dst_bundle = AppPaths::new(tmp.path().join("HD2MM_BUNDLE_DST"));
        dst_bundle.ensure_runtime_dirs().unwrap();
        let imported_all = importer::import_mods_or_bundle(&dst_bundle, &bundle_zip, "").unwrap();
        assert_eq!(imported_all.len(), 2);
        let listed = repository::list_mods(&dst_bundle);
        assert_eq!(listed.len(), 2);

        // 5. Direct file payload root (not directory) + canonical UUID normalization (`urn:uuid:...`)
        let mod_c_dir = src_paths.mods_dir().join("mod_c");
        std::fs::create_dir_all(mod_c_dir.join("payloads")).unwrap();
        std::fs::write(
            mod_c_dir.join("payloads").join("0123456789abcdef.patch_0"),
            b"FILE_PAYLOAD",
        )
        .unwrap();
        repository::save_meta(&ModMeta {
            id: "mod_c".into(),
            guid: "urn:uuid:11111111-2222-4333-8444-555555555555".into(),
            name: "Single File Payload Mod".into(),
            author: String::new(),
            link: String::new(),
            order: 2,
            enabled: true,
            description: String::new(),
            category: String::new(),
            preview: None,
            mod_dir: mod_c_dir.to_string_lossy().to_string(),
            preview_abs: None,
            payload_mtime: 0.0,
            total_bytes: 0,
            is_locked: false,
            conflict_count: 0,
            option_count: 1,
                local_source: None,
                local_source_status: None,
        })
        .unwrap();
        options::save_groups(
            &src_paths,
            "mod_c",
            &[OptionGroup {
                id: "default_group".into(),
                name: "Default".into(),
                description: String::new(),
                image: None,
                multiple: false,
                choices: vec![OptionChoice {
                    id: "default".into(),
                    name: "Default".into(),
                    description: String::new(),
                    image: None,
                    payload: Some("payloads\\0123456789abcdef.patch_0".into()),
                    selected: true,
                    children: vec![],
                }],
            }],
        )
        .unwrap();
        let file_zip = tmp.path().join("mod_c_file.zip");
        exporter::export_mods(
            &src_paths,
            &["mod_c".into()],
            &file_zip,
            ExportOutputMode::Zip,
            ExportPayloadMode::Full,
            |_| {},
        )
        .unwrap();
        {
            let mut za = zip::ZipArchive::new(std::fs::File::open(&file_zip).unwrap()).unwrap();
            let mut buf = Vec::new();
            std::io::Read::read_to_end(
                &mut za.by_name("0123456789abcdef.patch_0").unwrap(),
                &mut buf,
            )
            .unwrap();
            assert_eq!(buf, b"FILE_PAYLOAD");
            let mut mraw = String::new();
            std::io::Read::read_to_string(&mut za.by_name("manifest.json").unwrap(), &mut mraw)
                .unwrap();
            let mv: serde_json::Value = serde_json::from_str(&mraw).unwrap();
            assert_eq!(mv["Guid"], "11111111-2222-4333-8444-555555555555");
        }

        // 6. Malicious bundle with duplicate folder amplification is rejected cleanly
        let dup_bundle_dir = tmp.path().join("dup_bundle");
        std::fs::create_dir_all(dup_bundle_dir.join("m1")).unwrap();
        std::fs::write(
            dup_bundle_dir.join("m1").join("9ba626afa44a3aa3.patch_0"),
            b"X",
        )
        .unwrap();
        std::fs::write(
            dup_bundle_dir.join("hd2mm_bundle.json"),
            r#"{"format":"hd2mm_bundle","version":1,"exported_at":"2026-01-01T00:00:00Z","payload_mode":"full","mods":[{"folder":"m1","name":"A","guid":"","category":"","enabled":true,"order":0},{"folder":"m1","name":"A2","guid":"","category":"","enabled":true,"order":1}]}"#,
        )
        .unwrap();
        assert!(importer::import_mods_or_bundle(&dst_bundle, &dup_bundle_dir, "").is_err());
    }

    #[test]
    fn test_importer_rejects_empty_or_external_tool_archives() {
        use std::io::Write;

        let tmp = tempdir().unwrap();
        let paths = AppPaths::new(tmp.path().join("HD2MM"));
        paths.ensure_runtime_dirs().unwrap();

        // 1. Archive containing an external tool (.exe) without any *.patch_* files
        let tool_zip = tmp.path().join("HD2LobbyBrowser.zip");
        {
            let f = std::fs::File::create(&tool_zip).unwrap();
            let mut zw = zip::ZipWriter::new(f);
            let opts = zip::write::SimpleFileOptions::default();
            zw.start_file("HD2LobbyBrowser/HD2LobbyBrowser.exe", opts).unwrap();
            zw.write_all(b"MZ_FAKE_TOOL").unwrap();
            zw.finish().unwrap();
        }
        let err = importer::import_mod(&paths, &tool_zip, "").unwrap_err();
        assert!(err.contains("HD2LobbyBrowser.exe"), "unexpected error: {err}");
        assert!(repository::list_mods(&paths).is_empty(), "must not leave empty shell mod dir");

        // 2. Archive containing only a README (no patches and no tools)
        let empty_zip = tmp.path().join("readme_only.zip");
        {
            let f = std::fs::File::create(&empty_zip).unwrap();
            let mut zw = zip::ZipWriter::new(f);
            let opts = zip::write::SimpleFileOptions::default();
            zw.start_file("README.txt", opts).unwrap();
            zw.write_all(b"hello").unwrap();
            zw.finish().unwrap();
        }
        let err2 = importer::import_mod(&paths, &empty_zip, "").unwrap_err();
        assert!(err2.contains("空壳"), "unexpected error: {err2}");
        assert!(repository::list_mods(&paths).is_empty(), "must not leave empty shell mod dir");
    }

    #[test]
    fn test_resumable_download_range_206_200_fallback_and_temp_sweeper() {
        use std::io::{Read, Write};
        use std::net::TcpListener;
        use std::sync::atomic::{AtomicUsize, Ordering as AtomOrd};

        // 1. Content-Range parser coverage
        let cr = marketplace::parse_content_range("bytes 100-199/500").unwrap();
        assert_eq!(cr.start, Some(100));
        assert_eq!(cr.end, Some(199));
        assert_eq!(cr.total, Some(500));
        let cr416 = marketplace::parse_content_range("bytes */500").unwrap();
        assert_eq!(cr416.start, None);
        assert_eq!(cr416.total, Some(500));
        assert!(marketplace::parse_content_range("bytes 200-100/500").is_none());

        // Build a valid payload bytes buffer (a real small ZIP)
        let payload = {
            let mut cursor = std::io::Cursor::new(Vec::<u8>::new());
            {
                let mut zw = zip::ZipWriter::new(&mut cursor);
                let opts = zip::write::SimpleFileOptions::default();
                zw.start_file("9ba626afa44a3aa3.patch_0", opts).unwrap();
                zw.write_all(&vec![b'H'; 4096]).unwrap();
                zw.finish().unwrap();
            }
            cursor.into_inner()
        };
        let split_at = payload.len() / 2;

        // 2. Local HTTP server that intentionally cuts off the first request mid-body, then
        // honors `Range: bytes=<split_at>-` with `206 Partial Content` on the second request.
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let payload_srv = payload.clone();
        let req_count = Arc::new(AtomicUsize::new(0));
        let req_count_srv = Arc::clone(&req_count);
        let server_thread = std::thread::spawn(move || {
            for _ in 0..2 {
                let (mut sock, _) = listener.accept().unwrap();
                let mut req_buf = [0u8; 2048];
                let n = sock.read(&mut req_buf).unwrap_or(0);
                let req_text = String::from_utf8_lossy(&req_buf[..n]).to_string();
                let idx = req_count_srv.fetch_add(1, AtomOrd::SeqCst);

                if idx == 0 {
                    // Send Content-Length = full size, write only half, then close connection
                    let hdr = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nETag: \"v1\"\r\nContent-Disposition: attachment; filename=\"resumable.zip\"\r\nConnection: close\r\n\r\n",
                        payload_srv.len()
                    );
                    let _ = sock.write_all(hdr.as_bytes());
                    let _ = sock.write_all(&payload_srv[..split_at]);
                    let _ = sock.flush();
                } else {
                    let req_low = req_text.to_ascii_lowercase();
                    let expected_range = format!("range: bytes={split_at}-");
                    assert!(
                        req_low.contains(&expected_range),
                        "expected Range header in retry request, got:\n{req_text}"
                    );
                    assert!(
                        req_low.contains("if-range: \"v1\""),
                        "expected If-Range header in retry request, got:\n{req_text}"
                    );
                    assert!(
                        req_low.contains("accept-encoding: identity"),
                        "expected identity Accept-Encoding header, got:\n{req_text}"
                    );
                    // Intentionally omit Content-Disposition on 206 to verify saved filename preservation
                    let rest = &payload_srv[split_at..];
                    let hdr = format!(
                        "HTTP/1.1 206 Partial Content\r\nContent-Length: {}\r\nContent-Range: bytes {}-{}/{}\r\nETag: \"v1\"\r\nConnection: close\r\n\r\n",
                        rest.len(),
                        split_at,
                        payload_srv.len() - 1,
                        payload_srv.len()
                    );
                    let _ = sock.write_all(hdr.as_bytes());
                    let _ = sock.write_all(rest);
                    let _ = sock.flush();
                }
            }
        });

        let tmp = tempdir().unwrap();
        let paths = AppPaths::new(tmp.path().join("HD2MM"));
        paths.ensure_runtime_dirs().unwrap();
        let remote_mod = marketplace::RemoteMod {
            source: "nexus".into(),
            remote_id: "2329".into(),
            name: "Warhammer".into(),
            author: String::new(),
            summary: String::new(),
            version: String::new(),
            picture_url: String::new(),
            cached_cover_path: None,
            page_url: String::new(),
            downloads: 0,
            endorsements: 0,
            updated_at: String::new(),
            category: String::new(),
            adult_content: false,
        };
        let url = url::Url::parse(&format!("http://127.0.0.1:{port}/resumable.zip")).unwrap();

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let (final_archive, fname) = rt
            .block_on(marketplace::download_archive_resumable_for_test(
                &paths,
                url,
                &remote_mod,
                "58013",
                |_, _, _| {},
            ))
            .unwrap();
        server_thread.join().unwrap();

        assert_eq!(req_count.load(AtomOrd::SeqCst), 2);
        assert_eq!(fname, "resumable.zip");
        assert_eq!(std::fs::read(&final_archive).unwrap(), payload);
        // The resumed ZIP imports cleanly
        let imp = importer::import_mod(&paths, &final_archive, "").unwrap();
        assert!(imp.mod_id.ends_with("_resumable"), "unexpected mod_id: {}", imp.mod_id);

        // 2b. Server returning 200 OK instead of 206 truncates stale `.part` cleanly (no corruption)
        let key2 = marketplace::partial_download_key("nexus", "2329", "99999");
        std::fs::write(paths.downloads_dir().join(format!("{key2}.part")), b"STALE_PREFIX").unwrap();
        let listener2 = TcpListener::bind("127.0.0.1:0").unwrap();
        let port2 = listener2.local_addr().unwrap().port();
        let payload_srv2 = payload.clone();
        let srv2 = std::thread::spawn(move || {
            let (mut sock, _) = listener2.accept().unwrap();
            let mut req_buf = [0u8; 2048];
            let _ = sock.read(&mut req_buf);
            let hdr = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nContent-Disposition: attachment; filename=\"fresh.zip\"\r\nConnection: close\r\n\r\n",
                payload_srv2.len()
            );
            let _ = sock.write_all(hdr.as_bytes());
            let _ = sock.write_all(&payload_srv2);
            let _ = sock.flush();
        });
        let url2 = url::Url::parse(&format!("http://127.0.0.1:{port2}/opaque")).unwrap();
        let (final_archive2, fname2) = rt
            .block_on(marketplace::download_archive_resumable_for_test(
                &paths,
                url2,
                &remote_mod,
                "99999",
                |_, _, _| {},
            ))
            .unwrap();
        srv2.join().unwrap();
        assert_eq!(fname2, "fresh.zip");
        assert_eq!(std::fs::read(&final_archive2).unwrap(), payload);

        // 3. discard_partial_download removes existing .part/.part.json cleanly
        let key = marketplace::partial_download_key("nexus", "999", "111");
        let part_file = paths.downloads_dir().join(format!("{key}.part"));
        let meta_file = paths.downloads_dir().join(format!("{key}.part.json"));
        std::fs::write(&part_file, b"PARTIAL").unwrap();
        std::fs::write(&meta_file, b"{}").unwrap();
        assert!(marketplace::discard_partial_download(&paths, "nexus", "999", "111").unwrap());
        assert!(!part_file.exists());
        assert!(!meta_file.exists());

        // 4. Startup orphan temp sweeper cleans stale extract_*/stage_* and old .part files
        let orphan_extract = paths.temp_dir().join("extract_old_test");
        let orphan_stage = paths.temp_dir().join("stage_old_test");
        let keep_dir = paths.temp_dir().join("unrelated_keep");
        std::fs::create_dir_all(&orphan_extract).unwrap();
        std::fs::create_dir_all(&orphan_stage).unwrap();
        std::fs::create_dir_all(&keep_dir).unwrap();
        let stale_part = paths.downloads_dir().join("dl_stale.part");
        std::fs::write(&stale_part, b"OLD").unwrap();

        let (rd, rf) = paths.sweep_stale_temp(
            std::time::Duration::ZERO,
            std::time::Duration::ZERO,
        );
        assert!(rd >= 2);
        assert!(rf >= 1);
        assert!(!orphan_extract.exists());
        assert!(!orphan_stage.exists());
        assert!(!stale_part.exists());
        assert!(keep_dir.is_dir(), "non-orphan dirs must never be swept");
    }

    #[test]
    fn test_mod_groups_lifecycle_auto_categorize_sync_order_and_prune() {
        let tmp = tempdir().unwrap();
        let paths = AppPaths::new(tmp.path().join("HD2MM"));
        paths.ensure_runtime_dirs().unwrap();

        for (id, order, name, desc) in [
            ("mod_voice", 0, "Megumin Voice Pack", "Explosion audio sfx"),
            ("mod_gun", 1, "Desert Eagle GS-17", "Pistol weapon skin"),
            ("mod_armor", 2, "Sifria O-3 Armor", "Full armor outfit"),
        ] {
            let mdir = paths.mods_dir().join(id);
            let pdir = mdir.join("payloads").join("default");
            std::fs::create_dir_all(&pdir).unwrap();
            std::fs::write(pdir.join("9ba626afa44a3aa3.patch_0"), b"X").unwrap();
            repository::save_meta(&ModMeta {
                id: id.into(),
                guid: String::new(),
                name: name.into(),
                author: String::new(),
                link: String::new(),
                order,
                enabled: true,
                description: desc.into(),
                category: String::new(),
                preview: None,
                mod_dir: mdir.to_string_lossy().to_string(),
                preview_abs: None,
                payload_mtime: 0.0,
                total_bytes: 0,
                is_locked: false,
                conflict_count: 0,
                option_count: 1,
                local_source: None,
                local_source_status: None,
            })
            .unwrap();
        }

        // 1. Starter groups seeded on first load without mutating disk
        let initial = groups::list_groups(&paths, None);
        assert_eq!(initial.len(), 4);
        assert!(!paths.groups_file().exists());

        // 2. Smart auto-categorize assigns all 3 into matching starter groups & updates category
        let moved = groups::auto_categorize_ungrouped(&paths).unwrap();
        assert_eq!(moved, 3);
        let after_auto = groups::list_groups(&paths, None);
        assert!(after_auto.iter().find(|g| g.id == "grp_audio").unwrap().mod_ids.contains(&"mod_voice".to_string()));
        assert!(after_auto.iter().find(|g| g.id == "grp_weapon").unwrap().mod_ids.contains(&"mod_gun".to_string()));
        assert!(after_auto.iter().find(|g| g.id == "grp_armor").unwrap().mod_ids.contains(&"mod_armor".to_string()));

        // 3. Create custom group, move mods into it (one-to-one invariant), rename & reorder
        let custom = groups::create_group(&paths, "战术精选", "#d47a3e").unwrap();
        groups::assign_mods_to_group(&paths, &["mod_gun".into(), "mod_armor".into()], Some(&custom.id)).unwrap();
        let after_assign = groups::list_groups(&paths, None);
        assert!(after_assign.iter().find(|g| g.id == "grp_weapon").unwrap().mod_ids.is_empty());
        assert_eq!(after_assign.iter().find(|g| g.id == custom.id).unwrap().mod_ids.len(), 2);

        groups::update_group(&paths, &custom.id, Some("核心配装"), Some("#3b6998"), Some(true)).unwrap();
        assert_eq!(repository::get_mod(&paths, "mod_gun").unwrap().category, "核心配装");

        groups::reorder_groups(&paths, &[custom.id.clone(), "grp_audio".into()]).unwrap();
        groups::sync_load_order_by_groups(&paths).unwrap();
        let sorted_mods = repository::list_mods(&paths);
        // `custom` (mod_gun, mod_armor) comes before `grp_audio` (mod_voice)
        assert_eq!(sorted_mods[2].id, "mod_voice");

        // 4. Deleting a group preserves its member mods and resets their category
        groups::delete_group(&paths, &custom.id).unwrap();
        assert!(repository::get_mod(&paths, "mod_gun").is_some());
        assert_eq!(repository::get_mod(&paths, "mod_gun").unwrap().category, "");

        // 5. Batch delete removes mods and prunes both locks & groups (tolerates nonexistent IDs)
        locks::lock_ids(&paths, &["mod_voice".into(), "mod_gun".into()]).unwrap();
        let deleted = delete_mods_batch_inner(
            &paths,
            &["mod_voice".into(), "nonexistent_mod".into()],
        )
        .unwrap();
        assert_eq!(deleted, 1);
        assert!(groups::list_groups(&paths, None)
            .iter()
            .find(|g| g.id == "grp_audio")
            .unwrap()
            .mod_ids
            .is_empty());
        assert!(locks::load_groups(&paths).is_empty());

        // 6. Deleted starter group does NOT resurrect on reload
        groups::delete_group(&paths, "grp_audio").unwrap();
        assert!(!groups::list_groups(&paths, None)
            .iter()
            .any(|g| g.id == "grp_audio"));

        // 7. sync_mod_category normalizes case and clears on empty
        let canon = groups::sync_mod_category(&paths, "mod_gun", "武器外观").unwrap();
        assert_eq!(canon, "武器外观");
        assert!(groups::list_groups(&paths, None)
            .iter()
            .find(|g| g.id == "grp_weapon")
            .unwrap()
            .mod_ids
            .contains(&"mod_gun".to_string()));
        let cleared = groups::sync_mod_category(&paths, "mod_gun", "").unwrap();
        assert!(cleared.is_empty());

        // 8. Legacy category migration produces deterministic stable IDs across snapshots & writes
        let tmp2 = tempdir().unwrap();
        let p2 = AppPaths::new(tmp2.path().join("HD2MM2"));
        p2.ensure_runtime_dirs().unwrap();
        let mdir = p2.mods_dir().join("legacy_m");
        std::fs::create_dir_all(mdir.join("payloads").join("default")).unwrap();
        std::fs::write(mdir.join("payloads").join("default").join("9ba626afa44a3aa3.patch_0"), b"X").unwrap();
        repository::save_meta(&ModMeta {
            id: "legacy_m".into(),
            guid: String::new(),
            name: "Legacy Mod".into(),
            author: String::new(),
            link: String::new(),
            order: 0,
            enabled: true,
            description: String::new(),
            category: "CustomLegacyCat".into(),
            preview: None,
            mod_dir: mdir.to_string_lossy().to_string(),
            preview_abs: None,
            payload_mtime: 0.0,
            total_bytes: 0,
            is_locked: false,
            conflict_count: 0,
            option_count: 1,
                local_source: None,
                local_source_status: None,
        })
        .unwrap();
        let snap1 = groups::list_groups(&p2, None);
        let snap2 = groups::list_groups(&p2, None);
        let id1 = snap1.iter().find(|g| g.name == "CustomLegacyCat").unwrap().id.clone();
        let id2 = snap2.iter().find(|g| g.name == "CustomLegacyCat").unwrap().id.clone();
        assert_eq!(id1, id2, "migrated legacy group ID must be deterministic across snapshots");
        // Updating the migrated group by its snapshot ID succeeds on the first write!
        groups::update_group(&p2, &id1, Some("RenamedLegacy"), None, None).unwrap();
        assert_eq!(repository::get_mod(&p2, "legacy_m").unwrap().category, "RenamedLegacy");

        // 9. Corrupt mod_groups.json is backed up and never silently wiped on write
        std::fs::write(p2.groups_file(), "{corrupt json").unwrap();
        assert!(groups::create_group(&p2, "ShouldFail", "#6b9bb5").is_err());
        assert!(p2.groups_file().with_extension("json.bak").is_file());
    }

    #[test]
    fn test_same_name_overwrite_conflict_detection_and_metadata_preservation() {
        use std::io::Write;

        let tmp = tempdir().unwrap();
        let paths = AppPaths::new(tmp.path().join("HD2MM"));
        paths.ensure_runtime_dirs().unwrap();

        // 1. Import initial bare `.patch_0` zip (NO manifest.json, NO GUID)
        let v1_zip = tmp.path().join("CustomRifle.zip");
        {
            let f = std::fs::File::create(&v1_zip).unwrap();
            let mut zw = zip::ZipWriter::new(f);
            let opts = zip::write::SimpleFileOptions::default();
            zw.start_file("9ba626afa44a3aa3.patch_0", opts).unwrap();
            zw.write_all(b"V1_PATCH").unwrap();
            zw.finish().unwrap();
        }
        let imp1 = importer::import_mod(&paths, &v1_zip, "武器外观").unwrap();
        assert_eq!(imp1.mod_id, "CustomRifle");
        assert!(!imp1.updated_existing);

        // User enables it, adds a cover image, edits author/link/description, and assigns a category
        let mut m = repository::get_mod(&paths, &imp1.mod_id).unwrap();
        let img_dir = PathBuf::from(&m.mod_dir).join("images");
        std::fs::create_dir_all(&img_dir).unwrap();
        std::fs::write(img_dir.join("preview.png"), b"EXISTING_COVER_PNG").unwrap();
        m.preview = Some("images/preview.png".into());
        m.enabled = true;
        m.order = 5;
        m.author = "ModAuthor".into();
        m.link = "https://example.com/rifle".into();
        m.description = "User note".into();
        repository::save_meta(&m).unwrap();

        // 2. Prepare a v2 zip with the SAME name (still no GUID)
        let v2_dir = tmp.path().join("v2_src");
        std::fs::create_dir_all(&v2_dir).unwrap();
        let v2_zip = v2_dir.join("CustomRifle.zip");
        {
            let f = std::fs::File::create(&v2_zip).unwrap();
            let mut zw = zip::ZipWriter::new(f);
            let opts = zip::write::SimpleFileOptions::default();
            zw.start_file("9ba626afa44a3aa3.patch_0", opts).unwrap();
            zw.write_all(b"V2_PATCH_UPDATED").unwrap();
            zw.finish().unwrap();
        }

        // Pre-flight conflict check detects the same-name collision without extracting
        let conflicts = importer::inspect_import_conflicts(&paths, std::slice::from_ref(&v2_zip));
        assert_eq!(conflicts.len(), 1);
        assert_eq!(conflicts[0].existing_mod_id, "CustomRifle");

        // 3. Overwrite mode replaces payload transactionally while preserving enabled/order/category/meta!
        let imp2 = importer::import_mod_with_options(
            &paths,
            &v2_zip,
            "",
            DuplicateImportAction::Overwrite,
            None,
        )
        .unwrap();
        assert_eq!(imp2.mod_id, "CustomRifle");
        assert!(imp2.updated_existing);
        assert_eq!(repository::list_mods(&paths).len(), 1);

        let updated = repository::get_mod(&paths, "CustomRifle").unwrap();
        assert!(updated.enabled, "enabled state must be preserved on same-name overwrite");
        assert_eq!(updated.order, 5, "load order must be preserved");
        assert_eq!(updated.category, "武器外观", "category must be preserved");
        assert_eq!(updated.author, "ModAuthor", "author must be preserved");
        assert_eq!(updated.link, "https://example.com/rifle", "link must be preserved");
        assert_eq!(updated.description, "User note", "description must be preserved");
        assert_eq!(
            updated.preview.as_deref(),
            Some("images/preview.png"),
            "existing cover image must survive overwrite when replacement ships none"
        );
        assert_eq!(
            std::fs::read(PathBuf::from(&updated.mod_dir).join("images").join("preview.png")).unwrap(),
            b"EXISTING_COVER_PNG"
        );
        let roots = options::selected_payload_roots(&paths, "CustomRifle");
        assert_eq!(
            std::fs::read(roots[0].join("9ba626afa44a3aa3.patch_0")).unwrap(),
            b"V2_PATCH_UPDATED"
        );

        // 4. Failed same-name overwrite (empty zip) leaves existing V2 payload 100% intact
        let bad_zip = tmp.path().join("bad_src").join("CustomRifle.zip");
        std::fs::create_dir_all(bad_zip.parent().unwrap()).unwrap();
        {
            let f = std::fs::File::create(&bad_zip).unwrap();
            let mut zw = zip::ZipWriter::new(f);
            let opts = zip::write::SimpleFileOptions::default();
            zw.start_file("README.txt", opts).unwrap();
            zw.write_all(b"no patches").unwrap();
            zw.finish().unwrap();
        }
        assert!(importer::import_mod_with_options(
            &paths,
            &bad_zip,
            "",
            DuplicateImportAction::Overwrite,
            None,
        )
        .is_err());
        assert_eq!(
            std::fs::read(roots[0].join("9ba626afa44a3aa3.patch_0")).unwrap(),
            b"V2_PATCH_UPDATED"
        );

        // 5. KeepBoth mode creates a distinct `CustomRifle_2` copy without touching original
        let imp3 = importer::import_mod_with_options(
            &paths,
            &v2_zip,
            "",
            DuplicateImportAction::KeepBoth,
            None,
        )
        .unwrap();
        assert_eq!(imp3.mod_id, "CustomRifle_2");
        assert!(!imp3.updated_existing);
        assert_eq!(repository::list_mods(&paths).len(), 2);

        // 6. Batch exclusion guard prevents two same-name files in one drop from overwriting each other
        let mut batch_touched = std::collections::HashSet::new();
        batch_touched.insert("CustomRifle".to_string());
        let imp4 = importer::import_mods_or_bundle_with_exclusions(
            &paths,
            &v2_zip,
            "",
            DuplicateImportAction::Overwrite,
            Some(&batch_touched),
        )
        .unwrap();
        assert_eq!(imp4[0].mod_id, "CustomRifle_3");
        assert!(!imp4[0].updated_existing);

        // 7. duplicate_import_policy persists cleanly in settings.yml
        let mut s = config::load_settings(&paths);
        assert_eq!(s.duplicate_import_policy, "ask");
        s.duplicate_import_policy = "overwrite".into();
        config::save_settings(&paths, &s).unwrap();
        assert_eq!(config::load_settings(&paths).duplicate_import_policy, "overwrite");
    }

    #[test]
    fn test_compute_diff_detects_disk_inode_and_game_dir_drift() {
        let tmp = tempdir().unwrap();
        let app_root = tmp.path().join("HD2MM");
        let game_data = tmp.path().join("Game").join("data");
        std::fs::create_dir_all(&game_data).unwrap();
        let paths = AppPaths::new(app_root);
        paths.ensure_runtime_dirs().unwrap();

        let mdir = paths.mods_dir().join("watch_mod");
        let pdir = mdir.join("payloads").join("default");
        std::fs::create_dir_all(&pdir).unwrap();
        let src_patch = pdir.join("9ba626afa44a3aa3.patch_0");
        std::fs::write(&src_patch, b"V1_DATA").unwrap();

        let meta = ModMeta {
            id: "watch_mod".into(),
            guid: String::new(),
            name: "Watch Mod".into(),
            author: String::new(),
            link: String::new(),
            order: 0,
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
                local_source: None,
                local_source_status: None,
        };
        repository::save_meta(&meta).unwrap();

        // 1. Unconfigured install_dir
        let plan = deploy::build_plan(&paths, None);
        let d_unconf = deploy::compute_diff(&paths, None, "auto", &plan);
        assert_eq!(d_unconf.state, "unconfigured");

        // 2. Never deployed -> dirty
        let d_never = deploy::compute_diff(&paths, Some(&game_data), "auto", &plan);
        assert_eq!(d_never.state, "dirty");
        assert_eq!(d_never.added_or_updated, 1);
        assert!(d_never.reasons.contains(&"never_deployed".to_string()));

        // 3. Deploy -> synced
        deploy::deploy(&paths, &game_data, "auto").unwrap();
        let plan2 = deploy::build_plan(&paths, None);
        let d_synced = deploy::compute_diff(&paths, Some(&game_data), "auto", &plan2);
        assert_eq!(d_synced.state, "synced");
        assert_eq!(d_synced.added_or_updated, 0);
        assert!(d_synced.last_deployed_at.is_some());

        // 4. Modify source patch on disk -> disk_modified
        std::fs::write(&src_patch, b"V2_EXTENDED_DATA").unwrap();
        let plan3 = deploy::build_plan(&paths, None);
        let d_disk = deploy::compute_diff(&paths, Some(&game_data), "auto", &plan3);
        assert_eq!(d_disk.state, "dirty");
        assert_eq!(d_disk.disk_modified, 1);
        assert!(d_disk.reasons.contains(&"disk_modified".to_string()));

        // 5. Re-deploy -> synced again, then delete game data file -> game_dir_drifted
        deploy::deploy(&paths, &game_data, "auto").unwrap();
        std::fs::remove_file(game_data.join("9ba626afa44a3aa3.patch_0")).unwrap();
        let plan4 = deploy::build_plan(&paths, None);
        let d_drift = deploy::compute_diff(&paths, Some(&game_data), "auto", &plan4);
        assert_eq!(d_drift.state, "dirty");
        assert_eq!(d_drift.game_dir_drifted, 1);
        assert!(d_drift.reasons.contains(&"game_dir_drifted".to_string()));

        // 6. Mode change ("auto" -> "copy") detected cleanly
        deploy::deploy(&paths, &game_data, "auto").unwrap();
        let plan5 = deploy::build_plan(&paths, None);
        let d_mode = deploy::compute_diff(&paths, Some(&game_data), "copy", &plan5);
        assert_eq!(d_mode.state, "dirty");
        assert_eq!(d_mode.mode_changed, 1);

        // 7. Copy mode detects game data file corruption/truncation
        deploy::deploy(&paths, &game_data, "copy").unwrap();
        std::fs::write(game_data.join("9ba626afa44a3aa3.patch_0"), b"SHORT").unwrap();
        let plan6 = deploy::build_plan(&paths, None);
        let d_copy_drift = deploy::compute_diff(&paths, Some(&game_data), "copy", &plan6);
        assert_eq!(d_copy_drift.state, "dirty");
        assert_eq!(d_copy_drift.game_dir_drifted, 1);

        // 8. Configured-but-missing install_dir reports `install_dir_missing` while preserving `last_deployed_at`
        let missing_dir = tmp.path().join("MissingDrive").join("data");
        let d_missing = deploy::compute_diff(&paths, Some(&missing_dir), "auto", &plan6);
        assert_eq!(d_missing.state, "unconfigured");
        assert!(d_missing.reasons.contains(&"install_dir_missing".to_string()));
        assert!(
            d_missing.last_deployed_at.is_some(),
            "missing install_dir must preserve last_deployed_at from deploy_state.json"
        );
    }

    #[test]
    fn test_fast_group_collapse_and_watcher_classifier() {
        let tmp = tempdir().unwrap();
        let paths = AppPaths::new(tmp.path().join("HD2MM"));
        paths.ensure_runtime_dirs().unwrap();
        let game_data = tmp.path().join("Game").join("data");
        std::fs::create_dir_all(&game_data).unwrap();

        // Fast collapse initializes on first call and updates cleanly thereafter
        groups::set_group_collapsed(&paths, "grp_armor", true).unwrap();
        let list1 = groups::list_groups(&paths, None);
        assert!(list1.iter().find(|g| g.id == "grp_armor").unwrap().collapsed);
        groups::set_group_collapsed(&paths, "grp_armor", false).unwrap();
        let list2 = groups::list_groups(&paths, None);
        assert!(!list2.iter().find(|g| g.id == "grp_armor").unwrap().collapsed);

        // Uninitialized groups file falls back to `update_group` for normalization & setting initialized=true
        std::fs::write(
            paths.groups_file(),
            r#"{"version":1,"initialized":false,"groups":[{"id":"grp_weapon","name":"武器外观","color":"INVALID","order":5,"collapsed":false,"mod_ids":["nonexistent"]}]}"#,
        )
        .unwrap();
        groups::set_group_collapsed(&paths, "grp_weapon", true).unwrap();
        let list3 = groups::list_groups(&paths, None);
        let gw = list3.iter().find(|g| g.id == "grp_weapon").unwrap();
        assert!(gw.collapsed);
        assert!(gw.mod_ids.is_empty(), "stale mod_ids must be normalized away");
        assert!(gw.color.starts_with('#'), "invalid color must be normalized");

        // UNC (including mixed-case `\\?\UnC\`), verbatim, mixed separator, and Unicode case normalization
        assert_eq!(
            watcher::normalize_for_cmp(std::path::Path::new(r"\\?\UnC\Server\Share\Mods\")),
            watcher::normalize_for_cmp(std::path::Path::new(r"//server/share/mods"))
        );
        assert_eq!(
            watcher::normalize_for_cmp(std::path::Path::new(r"\\?\C:\Café\Mods")),
            watcher::normalize_for_cmp(std::path::Path::new(r"c:/café/mods"))
        );

        // Deterministic starvation-free DebounceBuffer (max_latency caps continuous bursts + priority + path cap)
        let mut buf = watcher::DebounceBuffer::default();
        let t0 = std::time::Instant::now();
        let debounce = std::time::Duration::from_millis(300);
        let max_lat = std::time::Duration::from_millis(1000);
        for i in 0..30 {
            let p = paths.mods_dir().join(format!("mod_{i}"));
            buf.record("config", Some(&p), t0 + std::time::Duration::from_millis(i * 10));
        }
        buf.record("game_data", None, t0 + std::time::Duration::from_millis(400));
        buf.record("mods", None, t0 + std::time::Duration::from_millis(800));
        assert!(buf.take_if_ready(t0 + std::time::Duration::from_millis(900), debounce, max_lat).is_none());
        // Even though last_event_at was at 800ms (< 300ms quiet), max_latency=1000ms forces flush at 1050ms
        let ev = buf
            .take_if_ready(t0 + std::time::Duration::from_millis(1050), debounce, max_lat)
            .expect("must flush once max_latency elapses");
        assert_eq!(ev.kind, "mods");
        assert_eq!(ev.kinds, vec!["config", "game_data", "mods"]);
        assert!(ev.paths.len() <= 16);

        // Overflow mask records exact affected category (e.g. game_data, never hardcoded "mods")
        let mut ov_buf = watcher::DebounceBuffer::default();
        ov_buf.record_mask(watcher::CAT_GAME_DATA, t0);
        let ov_ev = ov_buf
            .take_if_ready(t0 + std::time::Duration::from_millis(400), debounce, max_lat)
            .expect("overflow mask should flush");
        assert_eq!(ov_ev.kind, "game_data");
        assert_eq!(ov_ev.kinds, vec!["game_data"]);

        // Category-scoped suppression: CAT_CONFIG does NOT suppress game_data or mods, and
        // suppression ends immediately on guard drop (zero blind post-lock grace window).
        let sup = Arc::new(WatcherSuppression::new());
        assert!(!sup.is_suppressed());
        {
            let _g = sup.begin_scoped(watcher::CAT_CONFIG);
            assert!(sup.is_category_suppressed(watcher::CAT_CONFIG));
            assert!(!sup.is_category_suppressed(watcher::CAT_MODS));
            assert!(!sup.is_category_suppressed(watcher::CAT_GAME_DATA));
        }
        assert!(!sup.is_suppressed());

        // Watcher path classification
        let base = &paths.base_dir;
        let mods = paths.mods_dir();
        assert_eq!(
            watcher::classify_relevant_path(&base.join(".hd2mm-abc.tmp"), base, &mods, Some(&game_data)),
            None
        );
        assert_eq!(
            watcher::classify_relevant_path(&base.join("hd2mm.lock"), base, &mods, Some(&game_data)),
            None
        );
        assert_eq!(
            watcher::classify_relevant_path(&base.join("deploy_state.json"), base, &mods, Some(&game_data)),
            Some("config")
        );
        assert_eq!(
            watcher::classify_relevant_path(&mods.join("IAS_2.3.1"), base, &mods, Some(&game_data)),
            Some("mods")
        );
        assert_eq!(
            watcher::classify_relevant_path(
                &mods.join("m1").join("payloads").join("default").join("9ba626afa44a3aa3.patch_0"),
                base,
                &mods,
                Some(&game_data)
            ),
            Some("mods")
        );
        assert_eq!(
            watcher::classify_relevant_path(
                &mods.join("m1").join("payloads.bak.123").join("9ba626afa44a3aa3.patch_0"),
                base,
                &mods,
                Some(&game_data)
            ),
            None
        );
        assert_eq!(
            watcher::classify_relevant_path(
                &game_data.join("9ba626afa44a3aa3.patch_0"),
                base,
                &mods,
                Some(&game_data)
            ),
            Some("game_data")
        );
        // Vanilla game archives in data/ must be ignored
        assert_eq!(
            watcher::classify_relevant_path(
                &game_data.join("9ba626afa44a3aa3"),
                base,
                &mods,
                Some(&game_data)
            ),
            None
        );

        // Live watcher integration test using deterministic ready signal (no arbitrary sleep)
        // + verifying external game_data write arrives even while CAT_CONFIG is suppressed!
        let (tx, rx) = std::sync::mpsc::channel();
        let (ready_tx, ready_rx) = std::sync::mpsc::sync_channel(1);
        let live_sup = Arc::new(WatcherSuppression::new());
        let handle = watcher::spawn_workspace_watcher_with_ready(
            paths.clone(),
            Some(game_data.clone()),
            Arc::clone(&live_sup),
            Some(ready_tx),
            move |ev| {
                let _ = tx.send(ev);
            },
        );
        ready_rx
            .recv_timeout(std::time::Duration::from_secs(3))
            .expect("watcher should signal ready");
        {
            // Simulate concurrent `set_group_collapsed` (suppresses only CAT_CONFIG)
            let _cfg_guard = live_sup.begin_scoped(watcher::CAT_CONFIG);
            std::fs::write(game_data.join("9ba626afa44a3aa3.patch_0"), b"EXTERNAL").unwrap();
        }
        let received = rx
            .recv_timeout(std::time::Duration::from_secs(3))
            .expect("watcher should deliver external game_data patch event");
        assert_eq!(received.kind, "game_data");
        // Drop cleanly joins the background watcher thread with bounded wait
        drop(handle);
    }

    #[test]
    fn test_local_source_version_glob_replace_and_watcher() {
        use std::io::Write;
        let tmp = tempdir().unwrap();
        let paths = AppPaths::new(tmp.path().join("HD2MM"));
        paths.ensure_runtime_dirs().unwrap();
        let export_dir = tmp.path().join("IAS_Exports");
        std::fs::create_dir_all(&export_dir).unwrap();

        // 1. Version wildcard suggestion
        assert_eq!(
            local_source::suggest_version_pattern("IAS 2.3.1 引导包.zip").as_deref(),
            Some("IAS * 引导包.zip")
        );
        assert_eq!(
            local_source::suggest_version_pattern("IAS_v2.3.0_FirstPerson.zip").as_deref(),
            Some("IAS_*_FirstPerson.zip")
        );
        assert_eq!(local_source::suggest_version_pattern("CustomMod.zip"), None);

        // 2. Reject self-referential bindings inside HD2MM mods/temp/cache & path-traversal globs
        assert!(local_source::validate_local_source(
            &paths,
            &paths.mods_dir().to_string_lossy(),
            None
        )
        .is_err());
        assert!(local_source::validate_local_source(
            &paths,
            &export_dir.to_string_lossy(),
            Some("../evil*.zip")
        )
        .is_err());

        // Helper to build a minimal valid HD2 patch zip
        let write_zip = |zip_path: &std::path::Path, content: &[u8]| {
            let f = std::fs::File::create(zip_path).unwrap();
            let mut zw = zip::ZipWriter::new(f);
            let opts = zip::write::SimpleFileOptions::default();
            zw.start_file("9ba626afa44a3aa3.patch_0", opts).unwrap();
            zw.write_all(content).unwrap();
            zw.finish().unwrap();
        };

        // 3. Initial import of IAS 2.3.0 bootstrap archive
        let v1 = export_dir.join("IAS 2.3.0 引导包.zip");
        write_zip(&v1, b"IAS_230_BOOTSTRAP");
        let imp = importer::import_mod(&paths, &v1, "机制与界面").unwrap();
        let mut meta = repository::get_mod(&paths, &imp.mod_id).unwrap();
        meta.name = "IAS 引导包".to_string();
        meta.enabled = true;
        meta.order = 3;
        repository::save_meta(&meta).unwrap();

        // 4. Bind watched folder + glob (`mark_current_synced = true`) -> starts up_to_date
        let bound = local_source::bind_local_source(
            &paths,
            &imp.mod_id,
            &export_dir.to_string_lossy(),
            Some("IAS * 引导包.zip"),
            false,
            true,
        )
        .unwrap();
        assert_eq!(
            bound.local_source_status.as_ref().map(|s| s.state.as_str()),
            Some("up_to_date")
        );

        // 5. Simulate IAS generating v2.3.1 zip in the same export folder (newer mtime/name)
        std::thread::sleep(std::time::Duration::from_millis(30));
        let v2 = export_dir.join("IAS 2.3.1 引导包.zip");
        write_zip(&v2, b"IAS_231_BOOTSTRAP_NEW");
        let checked = repository::get_mod(&paths, &imp.mod_id).unwrap();
        let st = checked.local_source_status.as_ref().unwrap();
        assert_eq!(st.state, "update_available");
        assert_eq!(st.resolved_name.as_deref(), Some("IAS 2.3.1 引导包.zip"));

        // 6. Sync in place -> preserves custom name, enabled, order, category, and local_source
        let sync_res = local_source::sync_mod_from_local_source(&paths, &imp.mod_id).unwrap();
        assert_eq!(sync_res.mod_id, imp.mod_id);
        assert_eq!(sync_res.mod_name, "IAS 引导包");
        assert_eq!(sync_res.source_file, "IAS 2.3.1 引导包.zip");

        let after = repository::get_mod(&paths, &imp.mod_id).unwrap();
        assert_eq!(after.name, "IAS 引导包");
        assert!(after.enabled);
        assert_eq!(after.order, 3);
        assert_eq!(after.category, "机制与界面");
        assert_eq!(
            after.local_source_status.as_ref().map(|s| s.state.as_str()),
            Some("up_to_date")
        );
        let roots = options::selected_payload_roots(&paths, &imp.mod_id);
        assert_eq!(
            std::fs::read(roots[0].join("9ba626afa44a3aa3.patch_0")).unwrap(),
            b"IAS_231_BOOTSTRAP_NEW"
        );

        // 7. Failed replace (empty/corrupt zip) preserves v2.3.1 payload intact
        let bad_zip = export_dir.join("broken.zip");
        std::fs::write(&bad_zip, b"not a zip").unwrap();
        assert!(importer::replace_mod_in_place(&paths, &imp.mod_id, &bad_zip).is_err());
        assert_eq!(
            std::fs::read(roots[0].join("9ba626afa44a3aa3.patch_0")).unwrap(),
            b"IAS_231_BOOTSTRAP_NEW"
        );

        // 8. Watcher classifies external source files as `local_source` while ignoring `.crdownload`/`.part`
        let sources = vec![(export_dir.clone(), false)];
        assert_eq!(
            watcher::classify_relevant_path_with_sources(
                &export_dir.join("IAS 2.3.2 引导包.zip"),
                &paths.base_dir,
                &paths.mods_dir(),
                None,
                &sources
            ),
            Some("local_source")
        );
        assert_eq!(
            watcher::classify_relevant_path_with_sources(
                &export_dir.join("IAS 2.3.2 引导包.zip.crdownload"),
                &paths.base_dir,
                &paths.mods_dir(),
                None,
                &sources
            ),
            None
        );
    }

    #[test]
    fn test_cli_control_plane_and_mcp_parity() {
        use std::io::Write;
        let tmp = tempdir().unwrap();
        let paths = AppPaths::new(tmp.path().join("HD2MM"));
        paths.ensure_runtime_dirs().unwrap();
        let game_data = tmp.path().join("Helldivers2").join("data");
        std::fs::create_dir_all(&game_data).unwrap();
        let build_dir = tmp.path().join("ModBuilds");
        std::fs::create_dir_all(&build_dir).unwrap();

        let run = |args: &[&str]| {
            let owned: Vec<String> = args.iter().map(|s| (*s).to_string()).collect();
            core::cli::dispatch_cli_for_test(&paths, &owned)
        };

        // 1. Help, schema, invalid args (exit 2), not found (exit 3)
        let (code_help, _) = run(&["--help"]);
        assert_eq!(code_help, core::agent::EXIT_OK);
        let (code_schema, schema_res) = run(&["schema"]);
        assert_eq!(code_schema, core::agent::EXIT_OK);
        assert!(schema_res.unwrap()["mcp_tools"].as_array().unwrap().len() >= 22);
        let (code_bad, _) = run(&["--unknown-flag"]);
        assert_eq!(code_bad, core::agent::EXIT_INVALID_ARGS);
        let (code_nf, _) = run(&["inspect", "nonexistent_mod"]);
        assert_eq!(code_nf, core::agent::EXIT_NOT_FOUND);

        // 2. Configure game data dir via CLI
        let gdir_str = game_data.to_string_lossy().to_string();
        let (code_cfg, _) = run(&["config", "set", "--install-dir", &gdir_str]);
        assert_eq!(code_cfg, core::agent::EXIT_OK);

        // Helper to build a two-option mod zip
        let write_multi_opt_zip = |zip_path: &std::path::Path, a_bytes: &[u8], b_bytes: &[u8]| {
            let f = std::fs::File::create(zip_path).unwrap();
            let mut zw = zip::ZipWriter::new(f);
            let opts = zip::write::SimpleFileOptions::default();
            zw.start_file("OptionA/9ba626afa44a3aa3.patch_0", opts).unwrap();
            zw.write_all(a_bytes).unwrap();
            zw.start_file("OptionB/9ba626afa44a3aa3.patch_0", opts).unwrap();
            zw.write_all(b_bytes).unwrap();
            zw.finish().unwrap();
        };

        let v1_zip = build_dir.join("HeroArmor_1.0.zip");
        write_multi_opt_zip(&v1_zip, b"V1_OPT_A", b"V1_OPT_B");
        let v1_str = v1_zip.to_string_lossy().to_string();

        // 3. One-shot import + group + enable + deploy
        let (code_imp, imp_val) = run(&[
            "import",
            &v1_str,
            "--name",
            "Hero Armor",
            "--group",
            "护甲与外观",
            "--enable",
            "--deploy",
        ]);
        assert_eq!(code_imp, core::agent::EXIT_OK);
        let mod_id = imp_val.unwrap()["imported"][0]["mod_id"]
            .as_str()
            .unwrap()
            .to_string();
        assert_eq!(
            std::fs::read(game_data.join("9ba626afa44a3aa3.patch_0")).unwrap(),
            b"V1_OPT_A"
        );

        // 4. Duplicate with `--on-duplicate fail` returns exit 4 (CONFLICT)
        let (code_dup, _) = run(&[
            "import",
            &v1_str,
            "--name",
            "Hero Armor",
            "--on-duplicate",
            "fail",
        ]);
        assert_eq!(code_dup, core::agent::EXIT_CONFLICT);

        // 5. Inspect + options select (radio switch to OptionB + deploy)
        let (code_insp, insp_val) = run(&["inspect", &mod_id]);
        assert_eq!(code_insp, core::agent::EXIT_OK);
        let insp_json = insp_val.unwrap();
        assert_eq!(insp_json["payload_file_count"].as_u64(), Some(1));
        let choices = insp_json["options"][0]["choices"].as_array().unwrap();
        let opt_a_id = choices[0]["id"].as_str().unwrap().to_string();
        let opt_b_id = choices[1]["id"].as_str().unwrap().to_string();

        // Selecting two choices in a single-select radio group must fail with INVALID_ARGS (2)
        let (code_radio_err, _) = run(&["options", "select", &mod_id, &opt_a_id, &opt_b_id]);
        assert_eq!(code_radio_err, core::agent::EXIT_INVALID_ARGS);

        let (code_opt, _) = run(&["options", "select", &mod_id, &opt_b_id, "--deploy"]);
        assert_eq!(code_opt, core::agent::EXIT_OK);
        assert_eq!(
            std::fs::read(game_data.join("9ba626afa44a3aa3.patch_0")).unwrap(),
            b"V1_OPT_B"
        );

        // 6. Transactional in-place replace with V2 zip + deploy (preserves OptionB selection!)
        let v2_zip = build_dir.join("HeroArmor_1.1.zip");
        write_multi_opt_zip(&v2_zip, b"V2_OPT_A", b"V2_OPT_B_UPDATED");
        let v2_str = v2_zip.to_string_lossy().to_string();
        let (code_rep, _) = run(&["replace", &mod_id, &v2_str, "--enable", "--deploy"]);
        assert_eq!(code_rep, core::agent::EXIT_OK);
        assert_eq!(
            std::fs::read(game_data.join("9ba626afa44a3aa3.patch_0")).unwrap(),
            b"V2_OPT_B_UPDATED"
        );

        // 7. Meta update + diff check (synced) + source bind/check/sync
        let (code_meta, _) = run(&["meta", "set", &mod_id, "--author", "AgentDev"]);
        assert_eq!(code_meta, core::agent::EXIT_OK);
        let (code_diff, diff_val) = run(&["diff"]);
        assert_eq!(code_diff, core::agent::EXIT_OK);
        assert_eq!(diff_val.unwrap()["diff"]["state"].as_str(), Some("synced"));

        let bdir_str = build_dir.to_string_lossy().to_string();
        let (code_src_set, _) = run(&[
            "source",
            "set",
            &mod_id,
            &bdir_str,
            "--pattern",
            "HeroArmor_*.zip",
        ]);
        assert_eq!(code_src_set, core::agent::EXIT_OK);
        std::thread::sleep(std::time::Duration::from_millis(30));
        let v3_zip = build_dir.join("HeroArmor_1.2.zip");
        write_multi_opt_zip(&v3_zip, b"V3_OPT_A", b"V3_OPT_B_FINAL");
        let (code_src_chk, chk_val) = run(&["source", "check"]);
        assert_eq!(code_src_chk, core::agent::EXIT_OK);
        assert_eq!(chk_val.unwrap()["updates_available"].as_u64(), Some(1));
        let (code_src_sync, _) = run(&["source", "sync", "--all", "--deploy"]);
        assert_eq!(code_src_sync, core::agent::EXIT_OK);
        assert_eq!(
            std::fs::read(game_data.join("9ba626afa44a3aa3.patch_0")).unwrap(),
            b"V3_OPT_B_FINAL"
        );

        // 8. MCP tools/call parity check (`hd2mm_inspect_mod`)
        let mcp_resp = core::agent::handle_mcp_request(
            &paths,
            &serde_json::json!({
                "jsonrpc": "2.0",
                "id": 99,
                "method": "tools/call",
                "params": { "name": "hd2mm_inspect_mod", "arguments": { "mod_id": mod_id } }
            }),
        )
        .unwrap();
        assert_eq!(mcp_resp["result"]["isError"].as_bool(), Some(false));
        let text = mcp_resp["result"]["content"][0]["text"].as_str().unwrap();
        assert!(text.contains("AgentDev"));

        // 9. Remove + deploy cleans game_data
        let (code_rm, _) = run(&["remove", &mod_id, "--deploy"]);
        assert_eq!(code_rm, core::agent::EXIT_OK);
        assert!(!game_data.join("9ba626afa44a3aa3.patch_0").exists());

        // 10. Regression coverage for B1/B2/M1-M6/m1-m5:
        // - `config set --install-dir` rejects non-`data` directories
        let non_data_dir = tmp.path().join("NotGameDir");
        std::fs::create_dir_all(&non_data_dir).unwrap();
        let (code_bad_dir, _) = run(&[
            "config",
            "set",
            "--install-dir",
            &non_data_dir.to_string_lossy(),
        ]);
        assert_eq!(code_bad_dir, core::agent::EXIT_INVALID_ARGS);

        // - `--on-duplicate keep_both` (snake_case) & `--name` overriding manifest Name & GUID fail
        let guid_zip = build_dir.join("GuidMod.zip");
        {
            let f = std::fs::File::create(&guid_zip).unwrap();
            let mut zw = zip::ZipWriter::new(f);
            let opts = zip::write::SimpleFileOptions::default();
            zw.start_file("manifest.json", opts).unwrap();
            zw.write_all(br#"{"Guid":"11111111-2222-3333-4444-555555555555","Name":"ManifestOriginal"}"#)
                .unwrap();
            zw.start_file("9ba626afa44a3aa3.patch_0", opts).unwrap();
            zw.write_all(b"GUID_V1").unwrap();
            zw.finish().unwrap();
        }
        let gz_str = guid_zip.to_string_lossy().to_string();
        let (c_name, v_name) = run(&["import", &gz_str, "--name", "ForcedName", "--on-duplicate", "keep_both"]);
        assert_eq!(c_name, core::agent::EXIT_OK);
        assert_eq!(v_name.unwrap()["imported"][0]["mod_name"].as_str(), Some("ForcedName"));

        // Same-GUID import under `--on-duplicate fail` MUST abort with CONFLICT (exit 4), never overwrite!
        let (c_guid_fail, _) = run(&["import", &gz_str, "--on-duplicate", "fail"]);
        assert_eq!(c_guid_fail, core::agent::EXIT_CONFLICT);

        // `--on-duplicate overwrite` works cleanly
        let (c_ov, _) = run(&["import", &gz_str, "--on-duplicate", "overwrite"]);
        assert_eq!(c_ov, core::agent::EXIT_OK);

        // - `profile delete` unknown ID returns NOT_FOUND (3), `profile save ""` returns INVALID_ARGS (2)
        let (c_pdel, _) = run(&["profile", "delete", "no_such_profile"]);
        assert_eq!(c_pdel, core::agent::EXIT_NOT_FOUND);
        let (c_psave, _) = run(&["profile", "save", "   "]);
        assert_eq!(c_psave, core::agent::EXIT_INVALID_ARGS);

        // - `loadout import` preserves backward-compatible top-level `matched_count` / `missing_mods`
        let (c_lexp, lexp_val) = run(&["loadout", "export"]);
        assert_eq!(c_lexp, core::agent::EXIT_OK);
        let lo_file = tmp.path().join("loadout.json");
        std::fs::write(&lo_file, serde_json::to_string(&lexp_val.unwrap()).unwrap()).unwrap();
        let (c_limp, limp_val) = run(&["loadout", "import", &lo_file.to_string_lossy()]);
        assert_eq!(c_limp, core::agent::EXIT_OK);
        let limp_json = limp_val.unwrap();
        assert!(limp_json.get("matched_count").is_some());
        assert!(limp_json.get("missing_mods").is_some());

        // - `--format compact`, `--format table`, `--quiet`, `--version` via unified `execute_cli_args`
        let out_compact = core::cli::execute_cli_args(
            &paths,
            &["--format".into(), "compact".into(), "status".into()],
        );
        assert_eq!(out_compact.exit_code, core::agent::EXIT_OK);
        assert!(!out_compact.stdout.as_deref().unwrap().contains('\n'));

        let out_table = core::cli::execute_cli_args(
            &paths,
            &["--format".into(), "table".into(), "list".into()],
        );
        assert_eq!(out_table.exit_code, core::agent::EXIT_OK);
        assert!(out_table.stdout.as_deref().unwrap().contains("CATEGORY"));

        let out_quiet = core::cli::execute_cli_args(&paths, &["-q".into(), "status".into()]);
        assert_eq!(out_quiet.exit_code, core::agent::EXIT_OK);
        assert!(out_quiet.stdout.is_none());

        let out_ver = core::cli::execute_cli_args(&paths, &["--version".into()]);
        assert_eq!(out_ver.exit_code, core::agent::EXIT_OK);
    }

    #[test]
    fn test_star_prompt_settings_persistence_and_validation() {
        let tmp = tempdir().unwrap();
        let paths = AppPaths::new(tmp.path().join("HD2MM"));
        paths.ensure_runtime_dirs().unwrap();

        // Raw legacy settings.yml without `star_prompt_*` keys loads cleanly with defaults
        std::fs::write(
            paths.settings_file(),
            "theme: dark\ndeploy_mode: hardlink\nwindow_material: mica\nsurface_opacity: 85\n",
        )
        .unwrap();
        let legacy = config::load_settings(&paths);
        assert_eq!(legacy.theme, "dark");
        assert_eq!(legacy.deploy_mode, "hardlink");
        assert_eq!(legacy.star_prompt_status, "pending");
        assert_eq!(legacy.star_prompt_snooze_until, 0);

        // Snoozed clamps extreme future timestamps (prevents permanent snooze via u64::MAX)
        let mut s = legacy;
        s.star_prompt_status = "snoozed".to_string();
        s.star_prompt_snooze_until = u64::MAX;
        config::save_settings(&paths, &s).unwrap();
        let loaded = config::load_settings(&paths);
        assert_eq!(loaded.star_prompt_status, "snoozed");
        assert!(loaded.star_prompt_snooze_until < u64::MAX);
        assert!(loaded.star_prompt_snooze_until > 0);

        // Non-snoozed statuses reset snooze_until cleanly
        s.star_prompt_status = "starred".to_string();
        config::save_settings(&paths, &s).unwrap();
        let starred = config::load_settings(&paths);
        assert_eq!(starred.star_prompt_status, "starred");
        assert_eq!(starred.star_prompt_snooze_until, 0);

        // Invalid status falls back to "pending" safely
        s.star_prompt_status = "bogus_status".to_string();
        s.star_prompt_snooze_until = 12345;
        config::save_settings(&paths, &s).unwrap();
        let fallback = config::load_settings(&paths);
        assert_eq!(fallback.star_prompt_status, "pending");
        assert_eq!(fallback.star_prompt_snooze_until, 0);
    }

    #[test]
    fn test_github_mirror_validation_routing_and_tag_extraction() {
        // 1. Preset normalization & custom HTTPS mirror validation
        assert_eq!(updater::normalize_mirror_setting("auto").as_deref(), Some("auto"));
        assert_eq!(updater::normalize_mirror_setting("DIRECT").as_deref(), Some("direct"));
        assert_eq!(
            updater::normalize_mirror_setting("https://gh-proxy.com").as_deref(),
            Some("gh-proxy.com")
        );
        assert_eq!(
            updater::normalize_mirror_setting("https://mirror.example.org/gh").as_deref(),
            Some("https://mirror.example.org/gh/")
        );

        // Reject unsafe mirrors (http, localhost, bare IP, embedded credentials, query/fragment)
        assert!(updater::normalize_mirror_setting("http://gh-proxy.com/").is_none());
        assert!(updater::normalize_mirror_setting("https://localhost/").is_none());
        assert!(updater::normalize_mirror_setting("https://127.0.0.1/").is_none());
        assert!(updater::normalize_mirror_setting("https://user:pass@mirror.example.org/").is_none());
        assert!(updater::normalize_mirror_setting("https://mirror.example.org/?x=1").is_none());
        assert!(updater::normalize_mirror_setting("not-a-mirror").is_none());

        // 2. Route plans
        let direct_plan = updater::resolve_route_plan("direct");
        assert_eq!(direct_plan.len(), 1);
        assert!(direct_plan[0].mirror_base.is_none());

        let auto_plan = updater::resolve_route_plan("auto");
        assert_eq!(auto_plan.len(), 5);
        assert!(auto_plan[0].mirror_base.is_none());
        assert_eq!(auto_plan[1].label, "gh-proxy.com");

        let fast_plan = updater::resolve_route_plan("ghfast.top");
        assert_eq!(fast_plan.len(), 5);
        assert_eq!(fast_plan[0].label, "ghfast.top");
        assert!(fast_plan.last().unwrap().mirror_base.is_none());

        // Custom HTTPS mirror fails over ONLY to GitHub Direct (respects user isolation)
        let custom_plan = updater::resolve_route_plan("https://mirror.example.org/");
        assert_eq!(custom_plan.len(), 2);
        assert_eq!(custom_plan[0].label, "mirror.example.org");
        assert!(custom_plan[1].mirror_base.is_none());

        // Independent hash verification NEVER trusts the binary's own mirror
        let hash_routes = updater::independent_hash_routes(&fast_plan[0], &fast_plan);
        assert!(hash_routes[0].mirror_base.is_none(), "direct GitHub must be tried first");
        assert!(
            hash_routes.iter().all(|r| r.mirror_base != fast_plan[0].mirror_base),
            "binary mirror must never vouch for its own SHA-256"
        );
        assert!(hash_routes.len() >= 2);

        // 3. Mirror URL wrapping rejects non-GitHub target URLs
        let wrapped = updater::build_mirror_url(
            "https://gh-proxy.com/",
            "https://github.com/yabo083/hd2-mod-manager/releases/download/v2.6.0/hd2mm-windows-x64.exe",
        )
        .unwrap();
        assert_eq!(
            wrapped,
            "https://gh-proxy.com/https://github.com/yabo083/hd2-mod-manager/releases/download/v2.6.0/hd2mm-windows-x64.exe"
        );
        assert!(
            updater::build_mirror_url("https://gh-proxy.com/", "https://evil.example.com/a.exe")
                .is_err()
        );

        // 4. Tag extraction selects the HIGHEST SemVer tag across multiple links
        assert_eq!(
            updater::extract_release_tag_from_text(
                "https://gh-proxy.com/https://github.com/yabo083/hd2-mod-manager/releases/tag/v2.6.0"
            )
            .as_deref(),
            Some("2.6.0")
        );
        assert_eq!(
            updater::extract_release_tag_from_text(
                r#"<a href="/yabo083/hd2-mod-manager/releases/tag/v2.1.0">Old</a><a href="/yabo083/hd2-mod-manager/releases/tag/v2.7.1-beta.1">New</a>"#
            )
            .as_deref(),
            Some("2.7.1-beta.1")
        );

        // 5. Persistence: legacy missing key defaults to "auto", tampered value fails closed to "direct"
        let tmp = tempdir().unwrap();
        let paths = AppPaths::new(tmp.path().join("HD2MM"));
        paths.ensure_runtime_dirs().unwrap();
        std::fs::write(paths.settings_file(), "theme: dark\n").unwrap();
        let mut s = config::load_settings(&paths);
        assert_eq!(s.github_mirror, "auto");
        s.github_mirror = "ghfast.top".to_string();
        config::save_settings(&paths, &s).unwrap();
        assert_eq!(config::load_settings(&paths).github_mirror, "ghfast.top");

        s.github_mirror = "http://evil.local/".to_string();
        config::save_settings(&paths, &s).unwrap();
        assert_eq!(config::load_settings(&paths).github_mirror, "direct");

        // 6. CLI `config set --github-mirror` accepts valid presets & rejects unsafe URLs (exit 2)
        let (ok_code, _) = core::cli::dispatch_cli_for_test(
            &paths,
            &["config".into(), "set".into(), "--github-mirror".into(), "gh-proxy.com".into()],
        );
        assert_eq!(ok_code, core::agent::EXIT_OK);
        assert_eq!(config::load_settings(&paths).github_mirror, "gh-proxy.com");
        let (bad_code, _) = core::cli::dispatch_cli_for_test(
            &paths,
            &["config".into(), "set".into(), "--github-mirror".into(), "http://127.0.0.1/".into()],
        );
        assert_eq!(bad_code, core::agent::EXIT_INVALID_ARGS);
    }
}

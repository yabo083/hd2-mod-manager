//! Real-time filesystem watcher for HD2MM workspace and active game `data/` directory.
//!
//! Monitors `mods/` (recursively), workspace root state files (non-recursively), and the active
//! Helldivers 2 `data/` directory (non-recursively, filtering strictly to `*.patch_*` files) with:
//! - Receipt-time classification + category-scoped lock-held suppression so internal GUI writes
//!   never echo back, while external `--cli` / `--mcp` writers that acquire the lock immediately
//!   after us (or touch unrelated categories) are NEVER dropped;
//! - A bounded event channel (`sync_channel(256)`) plus an exact per-category `overflow_mask` so
//!   write storms never grow memory without bound and never misreport event kinds;
//! - Starvation-free debounced flushing (`DebounceBuffer` with quiet window + max-latency cap)
//!   and bounded-timeout thread shutdown on `Drop`.

use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Mutex, RwLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use serde::Serialize;

use crate::core::paths::AppPaths;
use crate::core::safety;

pub const EVENT_CHANNEL_CAPACITY: usize = 256;
pub const CMD_CHANNEL_CAPACITY: usize = 16;
pub const DEBOUNCE_WINDOW: Duration = Duration::from_millis(320);
const MAX_DEBOUNCE_LATENCY: Duration = Duration::from_millis(1200);
const SHUTDOWN_WAIT_TIMEOUT: Duration = Duration::from_secs(2);
const MAX_PENDING_PATHS: usize = 16;

pub const CAT_MODS: u8 = 1 << 0;
pub const CAT_GAME_DATA: u8 = 1 << 1;
pub const CAT_CONFIG: u8 = 1 << 2;
pub const CAT_LOCAL_SOURCE: u8 = 1 << 3;
/// Internal workspace categories (excludes external `CAT_LOCAL_SOURCE`, which is never suppressed
/// by internal HD2MM workspace writes).
pub const CAT_ALL: u8 = CAT_MODS | CAT_GAME_DATA | CAT_CONFIG;

pub type WatchSourceDirs = Vec<(PathBuf, bool)>;
type PendingSourceDirs = Arc<Mutex<Option<WatchSourceDirs>>>;

/// Payload emitted to the frontend as `"workspace-disk-changed"`.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct WorkspaceDiskChangedEvent {
    /// Highest-priority changed category (`"mods"` > `"local_source"` > `"game_data"` > `"config"`).
    pub kind: String,
    /// All distinct relevant categories observed within the coalesced debounce window.
    pub kinds: Vec<String>,
    /// Bounded sample (up to 16) of changed paths.
    pub paths: Vec<String>,
}

/// Category-scoped, lock-held suppression tracker.
///
/// Callers MUST call [`WatcherSuppression::begin_scoped`] **after** acquiring the workspace write
/// lock and drop the guard **before** (or right as) releasing the lock. There is NO blind global
/// post-drop grace window, so an external `--cli` / `--mcp` writer acquiring `hd2mm.lock` right
/// after a GUI mutation is detected immediately, and narrow GUI writes (e.g. `set_group_collapsed`
/// suppressing only `CAT_CONFIG`) never suppress `mods/` or `game_data/` changes.
#[derive(Debug, Default)]
pub struct WatcherSuppression {
    mods_ops: AtomicUsize,
    game_ops: AtomicUsize,
    config_ops: AtomicUsize,
}

impl WatcherSuppression {
    pub fn new() -> Self {
        Self::default()
    }

    /// Begin suppressing all categories while holding the workspace write lock.
    pub fn begin(self: &Arc<Self>) -> SuppressionGuard {
        self.begin_scoped(CAT_ALL)
    }

    /// Begin suppressing only the specified category bitmask (`CAT_MODS`, `CAT_GAME_DATA`, `CAT_CONFIG`).
    pub fn begin_scoped(self: &Arc<Self>, mask: u8) -> SuppressionGuard {
        if (mask & CAT_MODS) != 0 {
            self.mods_ops.fetch_add(1, Ordering::SeqCst);
        }
        if (mask & CAT_GAME_DATA) != 0 {
            self.game_ops.fetch_add(1, Ordering::SeqCst);
        }
        if (mask & CAT_CONFIG) != 0 {
            self.config_ops.fetch_add(1, Ordering::SeqCst);
        }
        SuppressionGuard {
            inner: Arc::clone(self),
            mask,
        }
    }

    /// Returns true if the given category bit is currently suppressed by an active internal write.
    pub fn is_category_suppressed(&self, cat_bit: u8) -> bool {
        if (cat_bit & CAT_MODS) != 0 && self.mods_ops.load(Ordering::SeqCst) > 0 {
            return true;
        }
        if (cat_bit & CAT_GAME_DATA) != 0 && self.game_ops.load(Ordering::SeqCst) > 0 {
            return true;
        }
        if (cat_bit & CAT_CONFIG) != 0 && self.config_ops.load(Ordering::SeqCst) > 0 {
            return true;
        }
        false
    }

    pub fn is_suppressed(&self) -> bool {
        self.mods_ops.load(Ordering::SeqCst) > 0
            || self.game_ops.load(Ordering::SeqCst) > 0
            || self.config_ops.load(Ordering::SeqCst) > 0
    }
}

pub struct SuppressionGuard {
    inner: Arc<WatcherSuppression>,
    mask: u8,
}

impl Drop for SuppressionGuard {
    fn drop(&mut self) {
        if (self.mask & CAT_MODS) != 0 {
            self.inner.mods_ops.fetch_sub(1, Ordering::SeqCst);
        }
        if (self.mask & CAT_GAME_DATA) != 0 {
            self.inner.game_ops.fetch_sub(1, Ordering::SeqCst);
        }
        if (self.mask & CAT_CONFIG) != 0 {
            self.inner.config_ops.fetch_sub(1, Ordering::SeqCst);
        }
    }
}

enum WatcherCmd {
    SetInstallDir(Option<PathBuf>),
    SyncSourceDirs,
    Shutdown,
}

/// Handle stored in Tauri `AppState` to dynamically update watched roots (e.g. when the user
/// changes the Helldivers 2 `data/` directory or binds/unbinds local update sources) and cleanly
/// shut down the watcher thread on exit.
pub struct WorkspaceWatcherHandle {
    cmd_tx: Mutex<Option<mpsc::SyncSender<WatcherCmd>>>,
    pending_source_dirs: PendingSourceDirs,
    done_rx: Mutex<Option<mpsc::Receiver<()>>>,
    join: Mutex<Option<JoinHandle<()>>>,
}

impl WorkspaceWatcherHandle {
    pub fn set_install_dir(&self, dir: Option<PathBuf>) {
        if let Ok(guard) = self.cmd_tx.lock() {
            if let Some(ref tx) = *guard {
                let _ = tx.try_send(WatcherCmd::SetInstallDir(dir));
            }
        }
    }

    /// Coalescing latest-wins source-dir update so a busy command channel can never drop the
    /// newest watched local-source directory set.
    pub fn set_source_dirs(&self, dirs: Vec<(PathBuf, bool)>) {
        if let Ok(mut slot) = self.pending_source_dirs.lock() {
            *slot = Some(dirs);
        }
        if let Ok(guard) = self.cmd_tx.lock() {
            if let Some(ref tx) = *guard {
                let _ = tx.try_send(WatcherCmd::SyncSourceDirs);
            }
        }
    }
}

impl Drop for WorkspaceWatcherHandle {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.cmd_tx.lock() {
            if let Some(tx) = guard.take() {
                let _ = tx.try_send(WatcherCmd::Shutdown);
                drop(tx);
            }
        }
        // Wait with a bounded timeout for the thread's completion signal so a stalled emit
        // callback during app teardown can never hang process exit indefinitely.
        let finished = if let Ok(mut rx_guard) = self.done_rx.lock() {
            if let Some(rx) = rx_guard.take() {
                rx.recv_timeout(SHUTDOWN_WAIT_TIMEOUT).is_ok()
            } else {
                true
            }
        } else {
            false
        };
        if finished {
            if let Ok(mut jg) = self.join.lock() {
                if let Some(handle) = jg.take() {
                    let _ = handle.join();
                }
            }
        }
    }
}

/// Normalize a path for case-insensitive prefix/equality comparisons across Windows verbatim
/// (`\\?\C:\...`), verbatim UNC (`\\?\UNC\server\share`, any casing), plain UNC (`\\server\share`),
/// mixed path separators, and Unicode casing.
pub fn normalize_for_cmp(p: &Path) -> String {
    let lower = p.to_string_lossy().replace('/', "\\").to_lowercase();
    let stripped = if let Some(rest) = lower.strip_prefix(r"\\?\unc\") {
        format!(r"\\{rest}")
    } else if let Some(rest) = lower.strip_prefix(r"\\?\") {
        rest.to_string()
    } else {
        lower
    };
    stripped.trim_end_matches('\\').to_string()
}

fn path_eq_ci(a: &Path, b: &Path) -> bool {
    normalize_for_cmp(a) == normalize_for_cmp(b)
}

fn path_starts_with_ci(path: &Path, root: &Path) -> bool {
    let p = normalize_for_cmp(path);
    let r = normalize_for_cmp(root);
    if p == r {
        return true;
    }
    p.starts_with(&r) && p.as_bytes().get(r.len()) == Some(&b'\\')
}

pub fn category_bit(kind: &str) -> u8 {
    match kind {
        "mods" => CAT_MODS,
        "game_data" => CAT_GAME_DATA,
        "config" => CAT_CONFIG,
        "local_source" => CAT_LOCAL_SOURCE,
        _ => 0,
    }
}

/// Classify a filesystem path against our watched workspace roots.
/// Returns `Some("mods" | "game_data" | "config")` when the path matters to sync state, or `None`
/// for transient temp/lock/cache/unrelated files.
pub fn classify_relevant_path(
    path: &Path,
    base_dir: &Path,
    mods_dir: &Path,
    install_dir: Option<&Path>,
) -> Option<&'static str> {
    classify_relevant_path_with_sources(path, base_dir, mods_dir, install_dir, &[])
}

/// Classify a filesystem path against workspace roots PLUS external watched local-source folders.
pub fn classify_relevant_path_with_sources(
    path: &Path,
    base_dir: &Path,
    mods_dir: &Path,
    install_dir: Option<&Path>,
    source_dirs: &[(PathBuf, bool)],
) -> Option<&'static str> {
    let fname = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
    let lower = fname.to_ascii_lowercase();

    // Ignore HD2MM atomic temp files and advisory lock file everywhere.
    if lower.starts_with(".hd2mm-") && lower.ends_with(".tmp") {
        return None;
    }
    if lower == "hd2mm.lock" {
        return None;
    }

    // 1. Inside game `data/` directory: ONLY care about `*.patch_*` files (never vanilla archives).
    if let Some(game_dir) = install_dir {
        if path_starts_with_ci(path, game_dir) {
            if safety::is_safe_patch_filename(fname) {
                return Some("game_data");
            }
            return None;
        }
    }

    // 2. Inside `mods/` directory: care about patches, metadata, options, and directory ops.
    if path_starts_with_ci(path, mods_dir) {
        // Ignore transient transactional backup folders created during overwrite swaps
        if path.components().any(|c| {
            let seg = c.as_os_str().to_string_lossy().to_ascii_lowercase();
            seg.starts_with("payloads.bak.") || seg.starts_with("images.bak.")
        }) {
            return None;
        }
        // Direct child of `mods/` (e.g. adding/removing/renaming a mod folder such as `IAS_2.3.1`)
        if path
            .parent()
            .map(|p| path_eq_ci(p, mods_dir))
            .unwrap_or(false)
        {
            return Some("mods");
        }
        if safety::is_safe_patch_filename(fname)
            || matches!(
                lower.as_str(),
                "mod.yml" | "options.yml" | "mod_name.json" | "mod_list.json" | "manifest.json"
            )
            || path.is_dir()
            || !fname.contains('.')
        {
            return Some("mods");
        }
        return None;
    }

    // 3. Direct workspace root files (`base_dir/<file>`): react to config/state edits (e.g. CLI/MCP).
    if path
        .parent()
        .map(|p| path_eq_ci(p, base_dir))
        .unwrap_or(false)
        && matches!(
            lower.as_str(),
            "config.yml"
                | "settings.yml"
                | "deploy_state.json"
                | "mod_groups.json"
                | "mod_locks.yml"
                | "profiles.json"
        )
    {
        return Some("config");
    }

    // 4. External watched local-source directories (IAS exports / local mod builds).
    if !source_dirs.is_empty() {
        if lower.ends_with(".tmp")
            || lower.ends_with(".crdownload")
            || lower.ends_with(".part")
            || lower.ends_with(".partial")
            || lower.ends_with(".download")
        {
            return None;
        }
        for (src_dir, recursive) in source_dirs {
            let matched = if *recursive {
                path_starts_with_ci(path, src_dir)
            } else {
                path.parent().map(|p| path_eq_ci(p, src_dir)).unwrap_or(false)
            };
            if matched {
                return Some("local_source");
            }
        }
    }

    None
}

pub fn is_relevant_event_kind(kind: &EventKind) -> bool {
    matches!(
        kind,
        EventKind::Create(_) | EventKind::Modify(_) | EventKind::Remove(_) | EventKind::Any
    )
}

/// A pre-classified, receipt-time accepted filesystem change item placed on the bounded channel.
struct ClassifiedItem {
    kind: &'static str,
    path: PathBuf,
    received_at: Instant,
}

/// Deterministic, starvation-free debouncer for relevant filesystem events.
/// Priority for the primary `kind` scalar: `"mods"` > `"local_source"` > `"game_data"` > `"config"`.
#[derive(Debug, Default)]
pub struct DebounceBuffer {
    kinds: BTreeSet<&'static str>,
    paths: HashSet<String>,
    first_event_at: Option<Instant>,
    last_event_at: Option<Instant>,
}

impl DebounceBuffer {
    pub fn record(&mut self, kind: &'static str, path: Option<&Path>, now: Instant) {
        self.kinds.insert(kind);
        if let Some(p) = path {
            if self.paths.len() < MAX_PENDING_PATHS {
                self.paths.insert(p.to_string_lossy().to_string());
            }
        }
        if self.first_event_at.is_none() {
            self.first_event_at = Some(now);
        }
        self.last_event_at = Some(now);
    }

    pub fn record_mask(&mut self, mask: u8, now: Instant) {
        if (mask & CAT_MODS) != 0 {
            self.record("mods", None, now);
        }
        if (mask & CAT_GAME_DATA) != 0 {
            self.record("game_data", None, now);
        }
        if (mask & CAT_CONFIG) != 0 {
            self.record("config", None, now);
        }
        if (mask & CAT_LOCAL_SOURCE) != 0 {
            self.record("local_source", None, now);
        }
    }

    pub fn is_pending(&self) -> bool {
        !self.kinds.is_empty()
    }

    pub fn time_until_flush(
        &self,
        now: Instant,
        debounce: Duration,
        max_latency: Duration,
    ) -> Option<Duration> {
        let last = self.last_event_at?;
        let first = self.first_event_at?;
        let quiet_rem = debounce.saturating_sub(now.saturating_duration_since(last));
        let cap_rem = max_latency.saturating_sub(now.saturating_duration_since(first));
        Some(quiet_rem.min(cap_rem))
    }

    pub fn take_if_ready(
        &mut self,
        now: Instant,
        debounce: Duration,
        max_latency: Duration,
    ) -> Option<WorkspaceDiskChangedEvent> {
        let rem = self.time_until_flush(now, debounce, max_latency)?;
        if !rem.is_zero() {
            return None;
        }
        let primary = if self.kinds.contains("mods") {
            "mods"
        } else if self.kinds.contains("local_source") {
            "local_source"
        } else if self.kinds.contains("game_data") {
            "game_data"
        } else {
            "config"
        };
        let kinds: Vec<String> = self.kinds.iter().map(|s| (*s).to_string()).collect();
        let mut paths: Vec<String> = self.paths.drain().collect();
        paths.sort();
        self.kinds.clear();
        self.first_event_at = None;
        self.last_event_at = None;
        Some(WorkspaceDiskChangedEvent {
            kind: primary.to_string(),
            kinds,
            paths,
        })
    }
}

/// Start the background filesystem watcher thread. Returns a handle for live `install_dir` updates
/// and clean shutdown on `Drop`. Any watcher initialization failure is logged to `stderr` and
/// degrades cleanly to a no-op handle so the app never crashes on exotic filesystems.
pub fn spawn_workspace_watcher<F>(
    paths: AppPaths,
    initial_install_dir: Option<PathBuf>,
    suppression: Arc<WatcherSuppression>,
    on_change: F,
) -> WorkspaceWatcherHandle
where
    F: Fn(WorkspaceDiskChangedEvent) + Send + 'static,
{
    spawn_workspace_watcher_with_ready(paths, initial_install_dir, suppression, None, on_change)
}

/// Same as [`spawn_workspace_watcher`] with an optional `ready_tx` signaled once initial OS
/// directory watches are registered (used by deterministic tests to eliminate fixed sleeps).
pub fn spawn_workspace_watcher_with_ready<F>(
    paths: AppPaths,
    initial_install_dir: Option<PathBuf>,
    suppression: Arc<WatcherSuppression>,
    ready_tx: Option<mpsc::SyncSender<()>>,
    on_change: F,
) -> WorkspaceWatcherHandle
where
    F: Fn(WorkspaceDiskChangedEvent) + Send + 'static,
{
    let (cmd_tx, cmd_rx) = mpsc::sync_channel::<WatcherCmd>(CMD_CHANNEL_CAPACITY);
    let (fs_tx, fs_rx) = mpsc::sync_channel::<ClassifiedItem>(EVENT_CHANNEL_CAPACITY);
    let (done_tx, done_rx) = mpsc::sync_channel::<()>(1);
    let overflow_mask = Arc::new(AtomicU8::new(0));
    let pending_source_dirs: PendingSourceDirs = Arc::new(Mutex::new(None));
    let thread_pending_sources = Arc::clone(&pending_source_dirs);

    let base_dir =
        std::fs::canonicalize(&paths.base_dir).unwrap_or_else(|_| paths.base_dir.clone());
    let mods_dir = std::fs::canonicalize(paths.mods_dir()).unwrap_or_else(|_| paths.mods_dir());
    let shared_install_dir: Arc<RwLock<Option<PathBuf>>> = Arc::new(RwLock::new(
        initial_install_dir
            .clone()
            .filter(|p| p.is_dir())
            .map(|p| std::fs::canonicalize(&p).unwrap_or(p)),
    ));
    let shared_source_dirs: Arc<RwLock<Vec<(PathBuf, bool)>>> = Arc::new(RwLock::new(Vec::new()));

    let cb_base = base_dir.clone();
    let cb_mods = mods_dir.clone();
    let cb_install = Arc::clone(&shared_install_dir);
    let cb_sources = Arc::clone(&shared_source_dirs);
    let cb_suppression = Arc::clone(&suppression);
    let cb_overflow = Arc::clone(&overflow_mask);

    let join = std::thread::Builder::new()
        .name("hd2mm-fs-watcher".to_string())
        .spawn(move || {
            let mut watcher = match RecommendedWatcher::new(
                move |res: notify::Result<Event>| {
                    let ev = match res {
                        Ok(ev) => ev,
                        Err(e) => {
                            eprintln!("[hd2mm-watcher] watch error: {e}");
                            return;
                        }
                    };
                    if !is_relevant_event_kind(&ev.kind) {
                        return;
                    }
                    let install_guard = cb_install.read().ok();
                    let install_ref = install_guard.as_deref().and_then(|o| o.as_deref());
                    let sources_guard = cb_sources.read().ok();
                    let sources_ref: &[(PathBuf, bool)] =
                        sources_guard.as_deref().map_or(&[], Vec::as_slice);
                    let now = Instant::now();
                    for p in &ev.paths {
                        let Some(kind) = classify_relevant_path_with_sources(
                            p,
                            &cb_base,
                            &cb_mods,
                            install_ref,
                            sources_ref,
                        ) else {
                            continue;
                        };
                        let bit = category_bit(kind);
                        // Receipt-time, category-scoped suppression decision (evaluated ONCE).
                        if cb_suppression.is_category_suppressed(bit) {
                            continue;
                        }
                        let item = ClassifiedItem {
                            kind,
                            path: p.clone(),
                            received_at: now,
                        };
                        if let Err(mpsc::TrySendError::Full(_)) = fs_tx.try_send(item) {
                            cb_overflow.fetch_or(bit, Ordering::AcqRel);
                        }
                    }
                },
                notify::Config::default(),
            ) {
                Ok(w) => w,
                Err(e) => {
                    eprintln!("[hd2mm-watcher] failed to initialize filesystem watcher: {e}");
                    if let Some(tx) = ready_tx {
                        let _ = tx.try_send(());
                    }
                    let _ = done_tx.try_send(());
                    return;
                }
            };

            let _ = std::fs::create_dir_all(&mods_dir);
            if let Err(e) = watcher.watch(&base_dir, RecursiveMode::NonRecursive) {
                eprintln!(
                    "[hd2mm-watcher] failed to watch base_dir ({}): {e}",
                    base_dir.display()
                );
            }
            if let Err(e) = watcher.watch(&mods_dir, RecursiveMode::Recursive) {
                eprintln!(
                    "[hd2mm-watcher] failed to watch mods_dir ({}): {e}",
                    mods_dir.display()
                );
            }

            let mut watched_install_dir: Option<PathBuf> = None;
            let update_watched_game_dir =
                |watcher: &mut RecommendedWatcher,
                 current: &mut Option<PathBuf>,
                 shared: &Arc<RwLock<Option<PathBuf>>>,
                 next: Option<PathBuf>| {
                    let next_canon = next
                        .filter(|p| p.is_dir())
                        .map(|p| std::fs::canonicalize(&p).unwrap_or(p));
                    if *current == next_canon {
                        return;
                    }
                    if let Some(old) = current.take() {
                        let _ = watcher.unwatch(&old);
                    }
                    if let Some(dir) = next_canon {
                        match watcher.watch(&dir, RecursiveMode::NonRecursive) {
                            Ok(()) => *current = Some(dir),
                            Err(e) => eprintln!(
                                "[hd2mm-watcher] failed to watch install_dir ({}): {e}",
                                dir.display()
                            ),
                        }
                    }
                    if let Ok(mut w) = shared.write() {
                        *w = current.clone();
                    }
                };
            update_watched_game_dir(
                &mut watcher,
                &mut watched_install_dir,
                &shared_install_dir,
                initial_install_dir,
            );

            let mut watched_source_dirs: Vec<(PathBuf, bool)> = Vec::new();
            let update_watched_source_dirs =
                |watcher: &mut RecommendedWatcher,
                 current: &mut Vec<(PathBuf, bool)>,
                 shared: &Arc<RwLock<Vec<(PathBuf, bool)>>>,
                 protected_roots: &[&Path],
                 next: Vec<(PathBuf, bool)>| {
                    let mut normalized_next: Vec<(PathBuf, bool)> = Vec::new();
                    let mut seen: HashSet<String> = HashSet::new();
                    for (dir, rec) in next {
                        if !dir.is_dir() {
                            continue;
                        }
                        let canon = std::fs::canonicalize(&dir).unwrap_or(dir);
                        let key = normalize_for_cmp(&canon);
                        if seen.insert(key) {
                            normalized_next.push((canon, rec));
                        }
                    }

                    // Unwatch removed or mode-changed source directories (skipping protected workspace roots)
                    let mut already_active: Vec<(PathBuf, bool)> = Vec::new();
                    for (old_dir, old_rec) in current.drain(..) {
                        let still_same = normalized_next
                            .iter()
                            .any(|(d, r)| path_eq_ci(d, &old_dir) && *r == old_rec);
                        if still_same {
                            already_active.push((old_dir, old_rec));
                        } else {
                            let is_protected = protected_roots
                                .iter()
                                .any(|root| path_starts_with_ci(&old_dir, root));
                            if !is_protected {
                                let _ = watcher.unwatch(&old_dir);
                            }
                        }
                    }

                    let mut active: Vec<(PathBuf, bool)> = Vec::new();
                    for (dir, rec) in normalized_next {
                        if already_active
                            .iter()
                            .any(|(d, r)| path_eq_ci(d, &dir) && *r == rec)
                        {
                            active.push((dir, rec));
                            continue;
                        }
                        let is_protected = protected_roots
                            .iter()
                            .any(|root| path_starts_with_ci(&dir, root));
                        if is_protected {
                            continue;
                        }
                        let mode = if rec {
                            RecursiveMode::Recursive
                        } else {
                            RecursiveMode::NonRecursive
                        };
                        match watcher.watch(&dir, mode) {
                            Ok(()) => active.push((dir, rec)),
                            Err(e) => eprintln!(
                                "[hd2mm-watcher] failed to watch local_source dir ({}): {e}",
                                dir.display()
                            ),
                        }
                    }

                    *current = active.clone();
                    if let Ok(mut w) = shared.write() {
                        *w = active;
                    }
                };

            if let Some(tx) = ready_tx {
                let _ = tx.try_send(());
            }

            let mut debounce = DebounceBuffer::default();

            loop {
                // Drain control commands and detect channel disconnect cleanly.
                let mut should_exit = false;
                loop {
                    match cmd_rx.try_recv() {
                        Ok(WatcherCmd::SetInstallDir(next)) => {
                            update_watched_game_dir(
                                &mut watcher,
                                &mut watched_install_dir,
                                &shared_install_dir,
                                next,
                            );
                        }
                        Ok(WatcherCmd::SyncSourceDirs) => {
                            // Handled via latest-wins `thread_pending_sources` check below.
                        }
                        Ok(WatcherCmd::Shutdown) | Err(mpsc::TryRecvError::Disconnected) => {
                            should_exit = true;
                            break;
                        }
                        Err(mpsc::TryRecvError::Empty) => break,
                    }
                }
                if should_exit {
                    break;
                }

                // Apply latest-wins `pending_source_dirs` even if a burst filled `cmd_tx`.
                if let Some(next_sources) = thread_pending_sources
                    .lock()
                    .ok()
                    .and_then(|mut slot| slot.take())
                {
                    let mut protected: Vec<&Path> = vec![base_dir.as_path(), mods_dir.as_path()];
                    if let Some(ref g) = watched_install_dir {
                        protected.push(g.as_path());
                    }
                    update_watched_source_dirs(
                        &mut watcher,
                        &mut watched_source_dirs,
                        &shared_source_dirs,
                        &protected,
                        next_sources,
                    );
                }

                let now = Instant::now();
                let wait = debounce
                    .time_until_flush(now, DEBOUNCE_WINDOW, MAX_DEBOUNCE_LATENCY)
                    .unwrap_or(Duration::from_millis(120))
                    .min(Duration::from_millis(120));

                match fs_rx.recv_timeout(wait) {
                    Ok(item) => {
                        // Already classified and accepted at receipt time; never re-suppress here.
                        debounce.record(item.kind, Some(&item.path), item.received_at);
                    }
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                }

                let ov = overflow_mask.swap(0, Ordering::AcqRel);
                if ov != 0 {
                    debounce.record_mask(ov, Instant::now());
                }

                // Starvation-free flush check executed on every iteration.
                if let Some(ev) =
                    debounce.take_if_ready(Instant::now(), DEBOUNCE_WINDOW, MAX_DEBOUNCE_LATENCY)
                {
                    on_change(ev);
                }
            }

            let _ = done_tx.try_send(());
        })
        .ok();

    WorkspaceWatcherHandle {
        cmd_tx: Mutex::new(Some(cmd_tx)),
        pending_source_dirs,
        done_rx: Mutex::new(Some(done_rx)),
        join: Mutex::new(join),
    }
}

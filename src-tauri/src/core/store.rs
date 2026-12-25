//! Crash-safe atomic file writes and HD2MM workspace write locking.
//!
//! Every persistent HD2MM state file (`config.yml`, `settings.yml`, `auth.json`,
//! `favorites.json`, `mod_locks.yml`, `deploy_state.json`, `profiles.json`,
//! `war_status_cache.json`, `mods/<id>/mod.yml`, `mods/<id>/options.yml`,
//! `mods/mod_list.json`, `mods/mod_name.json`) is written through this module so a
//! crash, power loss, or a concurrently running HD2MM instance (`--cli` / `--mcp` /
//! a second GUI window) can never observe a truncated or half-written file.
//!
//! Toolchain note: `std::fs::File::try_lock` / `unlock` were stabilized in Rust 1.89;
//! `Cargo.toml` pins `rust-version = "1.89"` and the build is verified with
//! `rustc 1.89.0`, so the stable API is used directly (no `fs2`/`fs4` dependency).

use std::fs::{File, OpenOptions, TryLockError};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use uuid::Uuid;

use crate::core::paths::AppPaths;

/// Name of the cross-process advisory lock file created inside the HD2MM base directory.
pub const WORKSPACE_LOCK_FILE: &str = "hd2mm.lock";

/// Friendly message surfaced to the UI / CLI when the write lock is contended past the timeout.
pub const LOCK_BUSY_MESSAGE: &str = "另一个 HD2MM 实例或后台任务正在执行写入操作，请稍后重试";

/// Default budget for acquiring the workspace write lock.
pub const WORKSPACE_LOCK_TIMEOUT: Duration = Duration::from_secs(10);

const LOCK_POLL_INTERVAL: Duration = Duration::from_millis(25);

/// Removes the sibling temp file if we bail out before the atomic rename succeeds.
struct TempFileGuard {
    path: Option<PathBuf>,
}

impl TempFileGuard {
    fn new(path: PathBuf) -> Self {
        Self { path: Some(path) }
    }

    fn disarm(&mut self) {
        self.path = None;
    }
}

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        if let Some(path) = self.path.take() {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// `<parent>/<name>.<pid>.<uuid>.tmp` — unique per process *and* per call so concurrent
/// writers never clobber each other's temp file, while staying a sibling of the target
/// (required for an atomic same-directory rename).
fn sibling_temp_path(target: &Path) -> Result<PathBuf, String> {
    let Some(file_name) = target.file_name() else {
        return Err(format!("无效的目标文件路径：{}", target.display()));
    };
    let name = file_name.to_string_lossy();
    let parent = target.parent().unwrap_or_else(|| Path::new(""));
    Ok(parent.join(format!(
        "{name}.{}.{}.tmp",
        std::process::id(),
        Uuid::new_v4().simple()
    )))
}

/// Atomically write `bytes` to `path`.
///
/// Guarantees:
/// 1. Parent directories are created when missing.
/// 2. Data is written to a unique sibling temp file (RAII-cleaned on any error).
/// 3. `sync_all()` is called and the handle is closed *before* the rename, so a crash can
///    never leave a half-written file under the final name and Windows never reports a
///    sharing violation during replacement.
/// 4. The replacement itself is atomic (`MoveFileExW(MOVEFILE_REPLACE_EXISTING |
///    MOVEFILE_WRITE_THROUGH)` on Windows, `rename(2)` elsewhere) and never deletes the
///    existing file first.
pub fn atomic_write_bytes(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("创建目录失败 ({}): {e}", parent.display()))?;
        }
    }

    let tmp_path = sibling_temp_path(path)?;
    let mut cleanup = TempFileGuard::new(tmp_path.clone());

    {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp_path)
            .map_err(|e| format!("创建临时文件失败 ({}): {e}", tmp_path.display()))?;
        file.write_all(bytes)
            .map_err(|e| format!("写入临时文件失败 ({}): {e}", tmp_path.display()))?;
        file.sync_all()
            .map_err(|e| format!("刷新临时文件失败 ({}): {e}", tmp_path.display()))?;
        // `file` drops here: the handle is closed before the rename.
    }

    replace_file(&tmp_path, path)?;
    cleanup.disarm();
    Ok(())
}

/// Atomically write UTF-8 `text` to `path` (see [`atomic_write_bytes`]).
pub fn atomic_write_text(path: &Path, text: &str) -> Result<(), String> {
    atomic_write_bytes(path, text.as_bytes())
}

#[cfg(not(windows))]
fn replace_file(tmp: &Path, target: &Path) -> Result<(), String> {
    std::fs::rename(tmp, target).map_err(|e| {
        format!(
            "原子替换文件失败 ({} -> {}): {e}",
            tmp.display(),
            target.display()
        )
    })
}

#[cfg(windows)]
fn replace_file(tmp: &Path, target: &Path) -> Result<(), String> {
    // Raw Win32 FFI (zero extra crate deps). MOVEFILE_REPLACE_EXISTING makes replacing an
    // existing file a single atomic operation; we NEVER fall back to `remove_file(target)`.
    extern "system" {
        fn MoveFileExW(
            lp_existing_file_name: *const u16,
            lp_new_file_name: *const u16,
            dw_flags: u32,
        ) -> i32;
    }
    const MOVEFILE_REPLACE_EXISTING: u32 = 0x1;
    const MOVEFILE_WRITE_THROUGH: u32 = 0x8;

    let from = win32_wide_path(tmp);
    let to = win32_wide_path(target);
    let ok = unsafe {
        MoveFileExW(
            from.as_ptr(),
            to.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    };
    if ok == 0 {
        let err = std::io::Error::last_os_error();
        return Err(format!(
            "原子替换文件失败 ({} -> {}): {err}",
            tmp.display(),
            target.display()
        ));
    }
    Ok(())
}

/// Encode a path as a NUL-terminated UTF-16 buffer, switching to the `\\?\` verbatim form
/// for long paths (mirrors what `std::fs` does internally; `MoveFileExW` otherwise rejects
/// anything past MAX_PATH).
#[cfg(windows)]
fn win32_wide_path(path: &Path) -> Vec<u16> {
    const MAX_NON_VERBATIM_LEN: usize = 240;

    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map(|cwd| cwd.join(path))
            .unwrap_or_else(|_| path.to_path_buf())
    };
    let text = abs.to_string_lossy().replace('/', "\\");
    let final_text = if text.len() > MAX_NON_VERBATIM_LEN && !text.starts_with(r"\\?\") {
        if let Some(unc) = text.strip_prefix(r"\\") {
            format!(r"\\?\UNC\{unc}")
        } else {
            format!(r"\\?\{text}")
        }
    } else {
        text
    };
    final_text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Path of the cross-process advisory lock file for this HD2MM data directory.
pub fn workspace_lock_file(paths: &AppPaths) -> PathBuf {
    paths.base_dir.join(WORKSPACE_LOCK_FILE)
}

/// Exclusive advisory OS lock on `<base_dir>/hd2mm.lock`, released automatically on drop.
#[derive(Debug)]
pub struct FileLockGuard {
    file: Option<File>,
}

impl Drop for FileLockGuard {
    fn drop(&mut self) {
        if let Some(file) = self.file.take() {
            // Explicit unlock, then the handle is closed right after this block.
            let _ = file.unlock();
        }
    }
}

/// Acquire an exclusive advisory OS lock on `<base_dir>/hd2mm.lock`, polling every 25ms
/// until `timeout` elapses.
///
/// Serializes both separate processes (`--cli`, `--mcp`, a second GUI instance) and separate
/// lock handles inside the same process (Windows `LockFileEx` / POSIX `flock` are per-handle).
/// On timeout the user-facing [`LOCK_BUSY_MESSAGE`] is returned.
pub fn acquire_workspace_lock(paths: &AppPaths, timeout: Duration) -> Result<FileLockGuard, String> {
    std::fs::create_dir_all(&paths.base_dir).map_err(|e| {
        format!(
            "无法创建 HD2MM 数据目录 ({}): {e}",
            paths.base_dir.display()
        )
    })?;
    let lock_path = workspace_lock_file(paths);
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&lock_path)
        .map_err(|e| format!("无法打开工作区锁文件 ({}): {e}", lock_path.display()))?;

    let deadline = Instant::now() + timeout;
    loop {
        match file.try_lock() {
            Ok(()) => {
                return Ok(FileLockGuard { file: Some(file) });
            }
            Err(TryLockError::WouldBlock) => {
                if Instant::now() >= deadline {
                    return Err(LOCK_BUSY_MESSAGE.to_string());
                }
                std::thread::sleep(LOCK_POLL_INTERVAL);
            }
            Err(TryLockError::Error(e)) => {
                return Err(format!(
                    "获取工作区写锁失败 ({}): {e}",
                    lock_path.display()
                ));
            }
        }
    }
}

/// Holds BOTH the in-process mutex and the cross-process OS file lock.
pub struct WorkspaceWriteGuard<'a> {
    _proc: std::sync::MutexGuard<'a, ()>,
    _file: FileLockGuard,
}

/// Two-level write lock: an in-process `Mutex` (so sibling threads in this process queue up
/// cheaply instead of busy-polling the OS lock) plus the cross-process [`acquire_workspace_lock`].
///
/// Never call this re-entrantly from a thread that already holds the same `proc_lock`.
pub fn acquire_write_lock<'a>(
    proc_lock: &'a Mutex<()>,
    paths: &AppPaths,
    timeout: Duration,
) -> Result<WorkspaceWriteGuard<'a>, String> {
    let proc_guard = proc_lock
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let file_guard = acquire_workspace_lock(paths, timeout)?;
    Ok(WorkspaceWriteGuard {
        _proc: proc_guard,
        _file: file_guard,
    })
}

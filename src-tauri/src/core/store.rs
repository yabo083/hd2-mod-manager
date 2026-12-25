//! Crash-safe atomic file writes and HD2MM workspace write locking.
//!
//! Every persistent HD2MM state file (`config.yml`, `settings.yml`, `auth.json`,
//! `favorites.json`, `mod_locks.yml`, `deploy_state.json`, `profiles.json`,
//! `war_status_cache.json`, `mods/<id>/mod.yml`, `mods/<id>/options.yml`,
//! `mods/mod_list.json`, `mods/mod_name.json`) is written through this module so a
//! crash, power loss, or a concurrently running HD2MM instance (`--cli` / `--mcp` /
//! a second GUI window) can never observe a truncated or half-written file.
//!
//! Atomic replacement delegates to `tempfile::NamedTempFile::persist`, and cross-process
//! advisory locking uses Rust 1.89's stabilized `std::fs::File::try_lock` / `unlock`.

use std::fs::{File, OpenOptions, TryLockError};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::core::paths::AppPaths;

/// Name of the cross-process advisory lock file created inside the HD2MM base directory.
pub const WORKSPACE_LOCK_FILE: &str = "hd2mm.lock";

/// Friendly message surfaced to the UI / CLI when the write lock is contended past the timeout.
pub const LOCK_BUSY_MESSAGE: &str = "另一个 HD2MM 实例或后台任务正在执行写入操作，请稍后重试";

/// Default budget for acquiring the workspace write lock.
pub const WORKSPACE_LOCK_TIMEOUT: Duration = Duration::from_secs(10);

const LOCK_POLL_INTERVAL: Duration = Duration::from_millis(25);

/// Atomically write `bytes` to `path` via `tempfile::NamedTempFile::persist`.
///
/// Guarantees:
/// 1. Parent directories are created when missing.
/// 2. Data is written to a unique sibling temp file in the same directory (auto-removed on drop).
/// 3. `sync_all()` flushes file contents to disk before `persist()` atomically replaces `path`
///    (`MoveFileExW(MOVEFILE_REPLACE_EXISTING)` on Windows via `FILE_SHARE_DELETE`, or
///    `rename(2)` on Unix), with a Windows `std::fs::rename` fallback for >MAX_PATH verbatim
///    paths where `tempfile`'s direct `MoveFileExW` call may fail.
///    (Note: `tempfile::persist` does not pass `MOVEFILE_WRITE_THROUGH` or fsync the parent dir.)
pub fn atomic_write_bytes(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if path.file_name().is_none() {
        return Err(format!("无效的目标文件路径：{}", path.display()));
    }
    let parent = match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => {
            std::fs::create_dir_all(p)
                .map_err(|e| format!("创建目录失败 ({}): {e}", p.display()))?;
            p
        }
        _ => Path::new("."),
    };

    let mut tmp = tempfile::Builder::new()
        .prefix(".hd2mm-")
        .suffix(".tmp")
        .tempfile_in(parent)
        .map_err(|e| format!("创建临时文件失败 ({}): {e}", parent.display()))?;

    tmp.write_all(bytes)
        .map_err(|e| format!("写入临时文件失败 ({}): {e}", tmp.path().display()))?;
    tmp.as_file()
        .sync_all()
        .map_err(|e| format!("刷新临时文件失败 ({}): {e}", tmp.path().display()))?;

    match tmp.persist(path) {
        Ok(_file) => Ok(()),
        Err(pe) => {
            #[cfg(windows)]
            {
                // `tempfile::NamedTempFile::persist` invokes `MoveFileExW` without `\\?\`
                // verbatim prefixing. For >MAX_PATH targets, close the handle and fall back
                // to `std::fs::rename` (which applies verbatim long-path prefixing in std).
                let is_long_path_err = pe.error.raw_os_error() == Some(206)
                    || pe.error.kind() == std::io::ErrorKind::NotFound
                    || path.as_os_str().len() > 240;
                if is_long_path_err {
                    let tp = pe.file.into_temp_path();
                    if std::fs::rename(&tp, path).is_ok() {
                        return Ok(());
                    }
                    return Err(format!(
                        "原子替换文件失败 ({} -> {}): {}",
                        tp.display(),
                        path.display(),
                        pe.error
                    ));
                }
            }
            Err(format!(
                "原子替换文件失败 ({} -> {}): {}",
                pe.file.path().display(),
                path.display(),
                pe.error
            ))
        }
    }
}

/// Atomically write UTF-8 `text` to `path` (see [`atomic_write_bytes`]).
pub fn atomic_write_text(path: &Path, text: &str) -> Result<(), String> {
    atomic_write_bytes(path, text.as_bytes())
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

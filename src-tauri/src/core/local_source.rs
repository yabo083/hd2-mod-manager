//! Local update source binding and automatic/one-click sync for locally generated mods
//! (such as IAS main bootstrap & first-person patch archives or local mod development builds).
//!
//! Supports three source layouts:
//! 1. Single local archive file (`.zip` / `.7z` / `.rar`) at a fixed path.
//! 2. Unpacked local Mod folder containing `*.patch_*` files (and optional `manifest.json`).
//! 3. Watched export directory + case-insensitive glob pattern (e.g. `IAS * 引导包.zip`), always
//!    selecting the newest matching archive (tie-breaking by filename descending).

use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

use globset::{GlobBuilder, GlobMatcher};
use regex::Regex;
use walkdir::WalkDir;

use crate::core::importer;
use crate::core::models::{LocalSourceConfig, LocalSourceStatus, LocalSourceSyncResult, ModMeta};
use crate::core::paths::AppPaths;
use crate::core::repository;
use crate::core::safety;
use crate::core::watcher;

const MAX_DIR_SCAN_ENTRIES: usize = 8_192;
const MAX_FOLDER_WALK_ENTRIES: usize = 4_096;
const MAX_PATTERN_CHARS: usize = 160;
pub const MAX_WATCHED_SOURCE_DIRS: usize = 32;

const SUPPORTED_ARCHIVE_EXTS: [&str; 3] = ["zip", "7z", "rar"];

#[derive(Debug, Clone)]
pub struct ResolvedCandidate {
    pub path: PathBuf,
    pub name: String,
    pub size: u64,
    pub mtime_ns: i128,
    pub is_dir: bool,
}

fn version_token_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)(^|[\s._\-(\[])v?\d+\.\d+(?:\.\d+)*(?:-[A-Za-z0-9.]+)?($|[\s._\-)\]])")
            .unwrap()
    })
}

/// Suggest a reusable wildcard glob when a filename embeds a version number
/// (e.g. `"IAS 2.3.1 引导包.zip"` -> `Some("IAS * 引导包.zip")`,
/// `"IAS_v2.3.0_FP.zip"` -> `Some("IAS_*_FP.zip")`).
/// Returns `None` when no version segment is detected.
pub fn suggest_version_pattern(filename: &str) -> Option<String> {
    let trimmed = filename.trim();
    if trimmed.is_empty() {
        return None;
    }
    let path = Path::new(trimmed);
    let ext = path.extension().and_then(|s| s.to_str());
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(trimmed);

    let re = version_token_regex();
    if !re.is_match(stem) {
        return None;
    }
    let replaced = re.replace_all(stem, "${1}*${2}").into_owned();
    if replaced == stem || replaced.trim_matches('*').is_empty() {
        return None;
    }
    Some(match ext {
        Some(e) if !e.is_empty() => format!("{replaced}.{e}"),
        _ => replaced,
    })
}

fn compile_pattern(raw: &str) -> Result<GlobMatcher, String> {
    let pat = raw.trim();
    if pat.is_empty() {
        return Err("匹配规则不能为空".to_string());
    }
    if pat.chars().count() > MAX_PATTERN_CHARS {
        return Err(format!("匹配规则长度超出限制（最多 {MAX_PATTERN_CHARS} 字符）"));
    }
    if pat.contains(['/', '\\', '\0']) || pat.contains("..") {
        return Err("匹配规则仅支持文件名通配符（例如 IAS * 引导包.zip），禁止包含路径分隔符".to_string());
    }
    GlobBuilder::new(pat)
        .case_insensitive(true)
        .literal_separator(true)
        .build()
        .map(|g| g.compile_matcher())
        .map_err(|e| format!("通配符规则语法无效：{e}"))
}

fn file_fingerprint(path: &Path) -> Option<(u64, i128)> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return None;
    }
    let size = meta.len();
    let mtime_ns = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos() as i128)
        .unwrap_or(0);
    Some((size, mtime_ns))
}

fn folder_patch_fingerprint(dir: &Path) -> Option<(u64, i128)> {
    let meta = std::fs::symlink_metadata(dir).ok()?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return None;
    }
    let mut total_size = 0u64;
    let mut latest_mtime_ns = 0i128;
    let mut patch_count = 0usize;
    let mut visited = 0usize;

    for entry in WalkDir::new(dir).follow_links(false).into_iter().flatten() {
        visited += 1;
        if visited > MAX_FOLDER_WALK_ENTRIES {
            break;
        }
        if entry.path_is_symlink() || !entry.file_type().is_file() {
            continue;
        }
        let fname = entry.file_name().to_string_lossy();
        if !safety::is_safe_patch_filename(&fname) {
            continue;
        }
        if let Ok(m) = entry.metadata() {
            patch_count += 1;
            total_size = total_size.saturating_add(m.len());
            let ns = m
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_nanos() as i128)
                .unwrap_or(0);
            if ns > latest_mtime_ns {
                latest_mtime_ns = ns;
            }
        }
    }

    if patch_count == 0 {
        return None;
    }
    Some((total_size, latest_mtime_ns))
}

fn is_supported_archive(path: &Path) -> bool {
    path.extension()
        .and_then(|s| s.to_str())
        .map(|ext| SUPPORTED_ARCHIVE_EXTS.contains(&ext.to_ascii_lowercase().as_str()))
        .unwrap_or(false)
}

/// Validate a user-supplied local update source configuration before saving it to `mod.yml`.
pub fn validate_local_source(
    paths: &AppPaths,
    raw_path: &str,
    raw_pattern: Option<&str>,
) -> Result<(PathBuf, Option<String>), String> {
    let trimmed = raw_path.trim();
    if trimmed.is_empty() {
        return Err("本地更新源路径不能为空".to_string());
    }
    if trimmed.contains("://") || trimmed.chars().any(|c| c == '\0' || (c as u32) < 0x20) {
        return Err("本地更新源路径无效".to_string());
    }
    let candidate = PathBuf::from(trimmed);
    // Reject relative paths so saved bindings in `mod.yml` never depend on process CWD.
    if !candidate.is_absolute() {
        return Err("本地更新源必须使用绝对路径".to_string());
    }
    if !candidate.exists() {
        return Err(format!("所选本地更新源不存在：{trimmed}"));
    }
    if std::fs::symlink_metadata(&candidate)
        .map(|m| m.file_type().is_symlink())
        .unwrap_or(false)
    {
        return Err("安全拦截：不支持将符号链接设为本地更新源".to_string());
    }

    let canon = std::fs::canonicalize(&candidate)
        .map_err(|e| format!("无法解析本地更新源路径：{e}"))?;

    // Disallow binding inside HD2MM's own workspace directory (`base_dir`, covering `mods/`,
    // `temp/`, `cache/`) or the configured game `data/` directory to prevent infinite auto-sync
    // loops; direct edits inside `mods/` and game `data/` are already live-watched automatically.
    let norm_cand = watcher::normalize_for_cmp(&canon);
    let mut forbidden_roots = vec![paths.base_dir.clone()];
    if let Some(install_dir) = crate::core::config::load_install_dir(paths) {
        forbidden_roots.push(install_dir);
    }
    for forbidden in forbidden_roots {
        let canon_forb = std::fs::canonicalize(&forbidden).unwrap_or(forbidden);
        let norm_forb = watcher::normalize_for_cmp(&canon_forb);
        if norm_cand == norm_forb
            || (norm_cand.starts_with(&norm_forb)
                && norm_cand.as_bytes().get(norm_forb.len()) == Some(&b'\\'))
        {
            return Err(
                "不能将 HD2MM 工作区目录（mods / temp / cache）或游戏 data 目录设为本地更新源；直接修改这些目录时管理器已自动实时监测"
                    .to_string(),
            );
        }
    }

    let clean_pattern = raw_pattern
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    if let Some(ref pat) = clean_pattern {
        if !canon.is_dir() {
            return Err("配置了文件名匹配规则时，更新源路径必须是文件夹".to_string());
        }
        let _ = compile_pattern(pat)?;
    } else if canon.is_file() && !is_supported_archive(&canon) {
        return Err("仅支持 .zip / .7z / .rar 压缩包文件或 Mod 文件夹作为本地更新源".to_string());
    }

    // Persist a clean canonical path (stripping Windows `\\?\` verbatim prefix for display)
    // so `..` segments or 8.3 short paths are normalized once at bind time.
    let clean_display = strip_verbatim_prefix(&canon);
    Ok((clean_display, clean_pattern))
}

pub fn strip_verbatim_prefix(p: &Path) -> PathBuf {
    let raw = p.to_string_lossy();
    if let Some(rest) = raw
        .strip_prefix(r"\\?\UNC\")
        .or_else(|| raw.strip_prefix(r"\\?\unc\"))
    {
        return PathBuf::from(format!(r"\\{rest}"));
    }
    if let Some(rest) = raw.strip_prefix(r"\\?\") {
        return PathBuf::from(rest);
    }
    p.to_path_buf()
}

/// Resolve the active candidate archive or folder on disk for a bound `LocalSourceConfig`.
pub fn resolve_candidate(cfg: &LocalSourceConfig) -> Result<Option<ResolvedCandidate>, String> {
    let source = Path::new(cfg.path.trim());
    if !source.exists() {
        return Ok(None);
    }
    let meta = match std::fs::symlink_metadata(source) {
        Ok(m) => m,
        Err(_) => return Ok(None),
    };
    if meta.file_type().is_symlink() {
        return Ok(None);
    }

    if let Some(pat) = cfg.pattern.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        if !meta.is_dir() {
            return Ok(None);
        }
        let matcher = compile_pattern(pat)?;
        let Ok(rd) = std::fs::read_dir(source) else {
            return Ok(None);
        };
        let mut best: Option<ResolvedCandidate> = None;
        for (idx, entry) in rd.flatten().enumerate() {
            if idx >= MAX_DIR_SCAN_ENTRIES {
                break;
            }
            let p = entry.path();
            let Some(fname) = p.file_name().and_then(|s| s.to_str()) else {
                continue;
            };
            if !matcher.is_match(fname) {
                continue;
            }
            let Ok(emeta) = std::fs::symlink_metadata(&p) else {
                continue;
            };
            if emeta.file_type().is_symlink() {
                continue;
            }
            let cand = if emeta.is_file() && is_supported_archive(&p) {
                let Some((size, mtime_ns)) = file_fingerprint(&p) else {
                    continue;
                };
                ResolvedCandidate {
                    path: p.clone(),
                    name: fname.to_string(),
                    size,
                    mtime_ns,
                    is_dir: false,
                }
            } else if emeta.is_dir() {
                let Some((size, mtime_ns)) = folder_patch_fingerprint(&p) else {
                    continue;
                };
                ResolvedCandidate {
                    path: p.clone(),
                    name: fname.to_string(),
                    size,
                    mtime_ns,
                    is_dir: true,
                }
            } else {
                continue;
            };

            let better = match &best {
                None => true,
                Some(prev) => {
                    cand.mtime_ns > prev.mtime_ns
                        || (cand.mtime_ns == prev.mtime_ns
                            && cand.name.to_lowercase() > prev.name.to_lowercase())
                }
            };
            if better {
                best = Some(cand);
            }
        }
        return Ok(best);
    }

    if meta.is_file() {
        if !is_supported_archive(source) {
            return Ok(None);
        }
        let Some((size, mtime_ns)) = file_fingerprint(source) else {
            return Ok(None);
        };
        let name = source
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| cfg.path.clone());
        return Ok(Some(ResolvedCandidate {
            path: source.to_path_buf(),
            name,
            size,
            mtime_ns,
            is_dir: false,
        }));
    }

    if meta.is_dir() {
        let Some((size, mtime_ns)) = folder_patch_fingerprint(source) else {
            return Ok(None);
        };
        let name = source
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| cfg.path.clone());
        return Ok(Some(ResolvedCandidate {
            path: source.to_path_buf(),
            name,
            size,
            mtime_ns,
            is_dir: true,
        }));
    }

    Ok(None)
}

/// Fast read-only status check used during `list_mods` / snapshots (never extracts archives).
pub fn inspect_status(cfg: &LocalSourceConfig) -> LocalSourceStatus {
    let Ok(Some(cand)) = resolve_candidate(cfg) else {
        return LocalSourceStatus {
            state: "missing".to_string(),
            resolved_path: None,
            resolved_name: None,
            candidate_size: 0,
            candidate_mtime: 0.0,
        };
    };

    let same_name = if cand.is_dir && cfg.pattern.as_deref().unwrap_or("").trim().is_empty() {
        true
    } else {
        cfg.last_synced_file
            .as_deref()
            .map(|s| s.eq_ignore_ascii_case(&cand.name))
            .unwrap_or(false)
    };
    let up_to_date = cfg.last_synced_at.is_some()
        && same_name
        && cfg.last_synced_size == cand.size
        && cfg.last_synced_mtime_ns == cand.mtime_ns;

    LocalSourceStatus {
        state: if up_to_date {
            "up_to_date"
        } else {
            "update_available"
        }
        .to_string(),
        resolved_path: Some(cand.path.to_string_lossy().to_string()),
        resolved_name: Some(cand.name),
        candidate_size: cand.size,
        candidate_mtime: (cand.mtime_ns as f64) / 1_000_000_000.0,
    }
}

/// Collect unique external directories that should be watched by `WorkspaceWatcherHandle`
/// to detect local source updates in real time.
///
/// Returns `(directory, recursive)` pairs:
/// - Single archive files and glob-watched export directories (e.g. Downloads / IAS exports) are
///   watched **non-recursively** (`recursive = false`) to stay lightweight.
/// - Direct unpacked Mod folder sources (no glob pattern) are watched **recursively**
///   (`recursive = true`) so edits inside nested option/payload subfolders are caught.
pub fn collect_watch_directories(mods: &[ModMeta]) -> Vec<(PathBuf, bool)> {
    let mut index_by_key: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    let mut out: Vec<(PathBuf, bool)> = Vec::new();
    for m in mods {
        let Some(ref cfg) = m.local_source else {
            continue;
        };
        let p = Path::new(cfg.path.trim());
        let has_pattern = cfg
            .pattern
            .as_deref()
            .map(str::trim)
            .is_some_and(|s| !s.is_empty());
        let target = if p.is_dir() {
            Some((p.to_path_buf(), !has_pattern))
        } else {
            p.parent()
                .filter(|par| par.is_dir())
                .map(|par| (par.to_path_buf(), false))
        };
        if let Some((dir, recursive)) = target {
            let key = watcher::normalize_for_cmp(&dir);
            if let Some(&idx) = index_by_key.get(&key) {
                // Upgrade to recursive if another bound mod watches the same directory as a folder source.
                if recursive {
                    out[idx].1 = true;
                }
            } else if out.len() < MAX_WATCHED_SOURCE_DIRS {
                index_by_key.insert(key, out.len());
                out.push((dir, recursive));
            }
        }
    }
    out
}

/// Bind or update a Mod's `local_source` configuration in `mod.yml`.
/// When `sync_now` is `false` and `mark_current_synced` is `true`, snapshots the currently resolved
/// candidate fingerprint as already synced so the mod starts in `"up_to_date"` state until the
/// source actually changes next time.
pub fn bind_local_source(
    paths: &AppPaths,
    mod_id: &str,
    raw_path: &str,
    raw_pattern: Option<&str>,
    auto_sync: bool,
    mark_current_synced: bool,
) -> Result<ModMeta, String> {
    let valid_id = safety::validate_mod_id(mod_id)?;
    let (source_path, pattern) = validate_local_source(paths, raw_path, raw_pattern)?;
    let mut meta = repository::get_mod(paths, valid_id)
        .ok_or_else(|| format!("未找到 Mod：{valid_id}"))?;

    let mut cfg = LocalSourceConfig {
        path: source_path.to_string_lossy().to_string(),
        pattern,
        auto_sync,
        last_synced_file: None,
        last_synced_mtime_ns: 0,
        last_synced_size: 0,
        last_synced_at: None,
    };

    if mark_current_synced {
        if let Ok(Some(cand)) = resolve_candidate(&cfg) {
            cfg.last_synced_file = Some(cand.name);
            cfg.last_synced_mtime_ns = cand.mtime_ns;
            cfg.last_synced_size = cand.size;
            cfg.last_synced_at = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .ok()
                .map(|d| d.as_secs_f64());
        }
    }

    meta.local_source = Some(cfg.clone());
    repository::save_meta(&meta)?;
    meta.local_source_status = Some(inspect_status(&cfg));
    Ok(meta)
}

/// Remove a Mod's `local_source` binding from `mod.yml`.
pub fn clear_local_source(paths: &AppPaths, mod_id: &str) -> Result<ModMeta, String> {
    let valid_id = safety::validate_mod_id(mod_id)?;
    let mut meta = repository::get_mod(paths, valid_id)
        .ok_or_else(|| format!("未找到 Mod：{valid_id}"))?;
    meta.local_source = None;
    meta.local_source_status = None;
    repository::save_meta(&meta)?;
    Ok(meta)
}

/// Transactionally replace `mod_id` from its bound `local_source` candidate and record the new
/// fingerprint in `mod.yml`.
pub fn sync_mod_from_local_source(
    paths: &AppPaths,
    mod_id: &str,
) -> Result<LocalSourceSyncResult, String> {
    let valid_id = safety::validate_mod_id(mod_id)?;
    let meta = repository::get_mod(paths, valid_id)
        .ok_or_else(|| format!("未找到 Mod：{valid_id}"))?;
    let mut cfg = meta
        .local_source
        .clone()
        .ok_or_else(|| format!("Mod「{}」尚未绑定本地更新源", meta.name))?;

    let cand = resolve_candidate(&cfg)?
        .ok_or_else(|| format!("未在本地更新源中找到匹配的有效文件或目录：{}", cfg.path))?;

    let imp = importer::replace_mod_in_place(paths, valid_id, &cand.path)?;

    // Re-read the freshly saved meta and stamp the synced candidate fingerprint.
    let mut refreshed = repository::get_mod(paths, valid_id)
        .ok_or_else(|| format!("同步后未能重新加载 Mod：{valid_id}"))?;
    cfg.last_synced_file = Some(cand.name.clone());
    cfg.last_synced_mtime_ns = cand.mtime_ns;
    cfg.last_synced_size = cand.size;
    cfg.last_synced_at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .map(|d| d.as_secs_f64());
    refreshed.local_source = Some(cfg);
    repository::save_meta(&refreshed)?;

    Ok(LocalSourceSyncResult {
        mod_id: imp.mod_id,
        mod_name: imp.mod_name,
        source_file: cand.name,
        option_count: imp.option_count,
    })
}

/// Verify that a candidate archive file has finished writing (size > 0 and `(size, mtime_ns)`
/// unchanged across `settle_delay`) before triggering background auto-sync.
pub fn is_candidate_settled(cand: &ResolvedCandidate, settle_delay: std::time::Duration) -> bool {
    if cand.is_dir {
        std::thread::sleep(settle_delay);
        return folder_patch_fingerprint(&cand.path)
            .map(|(sz, mt)| sz == cand.size && mt == cand.mtime_ns && sz > 0)
            .unwrap_or(false);
    }
    if cand.size == 0 {
        return false;
    }
    std::thread::sleep(settle_delay);
    let Some((sz2, mt2)) = file_fingerprint(&cand.path) else {
        return false;
    };
    if sz2 != cand.size || mt2 != cand.mtime_ns || sz2 == 0 {
        return false;
    }
    // Verify the file can be opened for read (not exclusively locked by writer)
    std::fs::File::open(&cand.path).is_ok()
}

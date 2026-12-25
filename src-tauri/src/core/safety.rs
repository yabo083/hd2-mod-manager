use std::path::{Component, Path, PathBuf};
use std::sync::OnceLock;

use regex::Regex;

const WINDOWS_RESERVED_NAMES: [&str; 22] = [
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

const MAX_FILENAME_CHARS: usize = 120;

fn patch_filename_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)^[A-Za-z0-9._-]+\.patch_\d+(?:\.[A-Za-z0-9_]+)?$").unwrap())
}

pub fn is_windows_reserved_name(segment: &str) -> bool {
    let trimmed = segment.trim_end_matches(['.', ' ']);
    let stem = trimmed.split('.').next().unwrap_or(trimmed);
    WINDOWS_RESERVED_NAMES
        .iter()
        .any(|reserved| stem.eq_ignore_ascii_case(reserved))
}

/// Sanitize a display name into a safe single-segment Windows/POSIX directory or file stem.
pub fn sanitize_windows_name(name: &str) -> String {
    let cleaned: String = name
        .trim()
        .chars()
        .map(|c| {
            if matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') || (c as u32) < 0x20
            {
                '_'
            } else {
                c
            }
        })
        .collect();
    let mut trimmed = cleaned.trim_matches(['.', ' ']).to_string();
    if trimmed.chars().count() > MAX_FILENAME_CHARS {
        trimmed = trimmed.chars().take(MAX_FILENAME_CHARS).collect();
        trimmed = trimmed.trim_end_matches(['.', ' ']).to_string();
    }
    if trimmed.is_empty() || trimmed == "." || trimmed == ".." {
        return "unnamed_mod".to_string();
    }
    if is_windows_reserved_name(&trimmed) {
        return format!("mod_{trimmed}");
    }
    trimmed
}

/// Strictly validate a `mod_id` so it is guaranteed to be a single safe directory name under `mods/`.
pub fn validate_mod_id(mod_id: &str) -> Result<&str, String> {
    if mod_id.is_empty() || mod_id != mod_id.trim() {
        return Err("无效的 Mod ID：不能为空或包含首尾空白".to_string());
    }
    if mod_id == "." || mod_id == ".." {
        return Err("无效的 Mod ID：禁止相对路径".to_string());
    }
    if mod_id.chars().any(|c| {
        matches!(c, '/' | '\\' | ':' | '\0') || (c as u32) < 0x20
    }) {
        return Err(format!("无效的 Mod ID（包含非法路径字符）：{mod_id}"));
    }
    if is_windows_reserved_name(mod_id) {
        return Err(format!("无效的 Mod ID（Windows 保留设备名）：{mod_id}"));
    }
    let mut comps = Path::new(mod_id).components();
    match (comps.next(), comps.next()) {
        (Some(Component::Normal(_)), None) => Ok(mod_id),
        _ => Err(format!("无效的 Mod ID（必须为单级目录名）：{mod_id}")),
    }
}

/// Parse a relative path (e.g. from an archive entry, `manifest.json`, or `options.yml`) and
/// ensure it contains ONLY safe normal relative components (no root, drive prefix, `..`, or reserved names).
pub fn safe_rel_path(raw: &str) -> Result<PathBuf, String> {
    let normalized = raw.trim().replace('\\', "/");
    if normalized.is_empty() {
        return Err("路径不能为空".to_string());
    }
    if normalized.starts_with('/') || normalized.starts_with("//") {
        return Err(format!("禁止绝对路径：{raw}"));
    }
    if normalized.chars().any(|c| c == '\0' || (c as u32) < 0x20) {
        return Err(format!("路径包含非法控制字符：{raw}"));
    }

    let mut out = PathBuf::new();
    for seg in normalized.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            return Err(format!("禁止父级路径穿越：{raw}"));
        }
        if seg.contains(':') {
            return Err(format!("禁止盘符或流路径：{raw}"));
        }
        if is_windows_reserved_name(seg) {
            return Err(format!("路径包含 Windows 保留设备名：{raw}"));
        }
        out.push(seg);
    }

    if out.as_os_str().is_empty() {
        return Err(format!("无效的相对路径：{raw}"));
    }
    Ok(out)
}

/// Resolve `rel` inside `root`, verifying:
/// 1. `rel` is a safe relative path (no absolute prefix or `..`).
/// 2. The target exists and is not a symlink escaping `root`.
/// 3. The canonical target path starts with the canonical `root` path.
pub fn resolve_within(root: &Path, rel: &str) -> Result<PathBuf, String> {
    let safe_rel = safe_rel_path(rel)?;
    let canon_root =
        std::fs::canonicalize(root).map_err(|e| format!("无法规范化根目录 ({}): {e}", root.display()))?;
    let candidate = root.join(&safe_rel);

    // Reject symlinks anywhere along the relative components inside `root`.
    let mut cur = root.to_path_buf();
    for comp in safe_rel.components() {
        cur.push(comp);
        if let Ok(meta) = std::fs::symlink_metadata(&cur) {
            if meta.file_type().is_symlink() {
                return Err(format!("安全拦截：禁止符号链接路径 ({rel})"));
            }
        }
    }

    if !candidate.exists() {
        return Err(format!("目标路径不存在：{rel}"));
    }
    let canon_target = std::fs::canonicalize(&candidate)
        .map_err(|e| format!("无法规范化目标路径 ({rel}): {e}"))?;
    if !canon_target.starts_with(&canon_root) {
        return Err(format!("安全拦截：路径逃逸出允许根目录 ({rel})"));
    }
    Ok(canon_target)
}

/// Verify a filename is a single-segment `.patch_<N>` filename (no directory separators or traversal).
pub fn is_safe_patch_filename(name: &str) -> bool {
    if name.is_empty() || name.contains(['/', '\\', ':', '\0']) || name.contains("..") {
        return false;
    }
    let mut comps = Path::new(name).components();
    matches!((comps.next(), comps.next()), (Some(Component::Normal(_)), None))
        && patch_filename_regex().is_match(name)
}

/// Validate that a directory is a safe Helldivers 2 `data` directory before destructive operations like purge.
pub fn validate_game_data_dir(dir: &Path) -> Result<PathBuf, String> {
    if !dir.is_dir() {
        return Err(format!("游戏 data 目录不存在：{}", dir.display()));
    }
    let canon = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    if canon.parent().is_none() {
        return Err(format!("安全拦截：不能将磁盘根目录设为游戏目录（{}）", dir.display()));
    }
    let is_data_dir = canon
        .file_name()
        .map(|n| n.to_string_lossy().eq_ignore_ascii_case("data"))
        .unwrap_or(false);
    if !is_data_dir {
        return Err(format!(
            "安全拦截：目录名称不是 Helldivers 2 的 data 目录（{}）",
            dir.display()
        ));
    }
    Ok(canon)
}

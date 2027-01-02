use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use serde::{Deserialize, Serialize};
use walkdir::WalkDir;

use crate::core::local_source;
use crate::core::locks;
use crate::core::models::{LocalSourceConfig, ModMeta};
use crate::core::options;
use crate::core::paths::AppPaths;
use crate::core::safety;
use crate::core::store;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct ModYml {
    #[serde(default)]
    guid: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    author: String,
    #[serde(default)]
    link: String,
    #[serde(default = "default_order")]
    order: i64,
    #[serde(default)]
    enabled: bool,
    #[serde(default)]
    description: String,
    #[serde(default)]
    category: String,
    #[serde(default)]
    preview: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    local_source: Option<LocalSourceConfig>,
}

fn default_order() -> i64 {
    9999
}

pub fn sanitize_name(name: &str) -> String {
    safety::sanitize_windows_name(name)
}

pub fn list_mods(paths: &AppPaths) -> Vec<ModMeta> {
    let mods_dir = paths.mods_dir();
    let Ok(rd) = std::fs::read_dir(&mods_dir) else {
        return Vec::new();
    };
    let lmap = locks::lock_map(paths);
    let mut mods = Vec::new();
    for entry in rd.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        if !path.join("mod.yml").is_file() && !path.join("payloads").is_dir() {
            continue;
        }
        if let Some(meta) = load_mod_dir(paths, &path, &lmap) {
            mods.push(meta);
        }
    }
    mods.sort_by(|a, b| {
        a.order
            .cmp(&b.order)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.id.to_lowercase().cmp(&b.id.to_lowercase()))
    });
    mods
}

pub fn get_mod(paths: &AppPaths, mod_id: &str) -> Option<ModMeta> {
    let valid_id = safety::validate_mod_id(mod_id).ok()?;
    let mod_dir = safety::resolve_within(&paths.mods_dir(), valid_id).ok()?;
    if !mod_dir.is_dir() {
        return None;
    }
    let lmap = locks::lock_map(paths);
    load_mod_dir(paths, &mod_dir, &lmap)
}

pub fn find_by_guid(paths: &AppPaths, guid: &str) -> Option<ModMeta> {
    let target = guid.trim().to_lowercase();
    if target.is_empty() {
        return None;
    }
    list_mods(paths)
        .into_iter()
        .find(|m| !m.guid.trim().is_empty() && m.guid.trim().to_lowercase() == target)
}

/// Find an existing installed Mod matching `name` (case-insensitive exact display name first,
/// falling back to case-insensitive sanitized folder ID).
pub fn find_by_name(paths: &AppPaths, name: &str) -> Option<ModMeta> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return None;
    }
    let mods = list_mods(paths);
    if let Some(exact) = mods
        .iter()
        .find(|m| m.name.trim().eq_ignore_ascii_case(trimmed))
    {
        return Some(exact.clone());
    }
    let safe_id = sanitize_name(trimmed);
    mods.into_iter()
        .find(|m| m.id.eq_ignore_ascii_case(&safe_id))
}

pub fn save_meta(mod_meta: &ModMeta) -> Result<(), String> {
    let mod_dir = PathBuf::from(&mod_meta.mod_dir);
    std::fs::create_dir_all(&mod_dir).map_err(|e| e.to_string())?;
    let yml = ModYml {
        guid: mod_meta.guid.clone(),
        name: mod_meta.name.clone(),
        author: mod_meta.author.clone(),
        link: mod_meta.link.clone(),
        order: mod_meta.order,
        enabled: mod_meta.enabled,
        description: mod_meta.description.clone(),
        category: mod_meta.category.clone(),
        preview: mod_meta.preview.clone(),
        local_source: mod_meta.local_source.clone(),
    };
    let text = serde_yaml::to_string(&yml).map_err(|e| e.to_string())?;
    store::atomic_write_text(&mod_dir.join("mod.yml"), &text)
}

pub fn save_order(paths: &AppPaths, ordered_ids: &[String]) -> Result<(), String> {
    for (idx, mod_id) in ordered_ids.iter().enumerate() {
        if let Some(mut meta) = get_mod(paths, mod_id) {
            if meta.order != idx as i64 {
                meta.order = idx as i64;
                save_meta(&meta)?;
            }
        }
    }
    Ok(())
}

pub fn delete_mod(paths: &AppPaths, mod_id: &str) -> Result<bool, String> {
    let valid_id = safety::validate_mod_id(mod_id)?;
    let raw_dir = paths.mods_dir().join(valid_id);
    if !raw_dir.exists() {
        return Ok(false);
    }
    if std::fs::symlink_metadata(&raw_dir)
        .map(|m| m.file_type().is_symlink())
        .unwrap_or(false)
    {
        return Err("安全拦截：禁止删除符号链接 Mod 目录".to_string());
    }
    let mod_dir = safety::resolve_within(&paths.mods_dir(), valid_id)?;
    if !mod_dir.is_dir() {
        return Ok(false);
    }
    std::fs::remove_dir_all(&mod_dir).map_err(|e| e.to_string())?;
    Ok(true)
}

fn load_mod_dir(
    paths: &AppPaths,
    mod_dir: &Path,
    lmap: &std::collections::HashMap<String, std::collections::BTreeSet<String>>,
) -> Option<ModMeta> {
    let mod_id = mod_dir.file_name()?.to_string_lossy().to_string();
    let yml: ModYml = std::fs::read_to_string(mod_dir.join("mod.yml"))
        .ok()
        .and_then(|s| serde_yaml::from_str(&s).ok())
        .unwrap_or_default();

    let preview = match yml.preview {
        Some(ref p) if !p.trim().is_empty() => Some(p.clone()),
        _ => {
            let auto = mod_dir.join("images").join("preview.png");
            if auto.is_file() {
                Some("images/preview.png".to_string())
            } else {
                None
            }
        }
    };

    let preview_abs = preview.as_ref().and_then(|rel| {
        let p = safety::resolve_within(mod_dir, rel).ok()?;
        if p.is_file() {
            Some(p.to_string_lossy().to_string())
        } else {
            None
        }
    });

    let (payload_mtime, total_bytes) = payload_stats(mod_dir);
    let groups = options::load_groups(paths, &mod_id);
    let local_source_status = yml
        .local_source
        .as_ref()
        .map(local_source::inspect_status);

    Some(ModMeta {
        id: mod_id.clone(),
        guid: yml.guid,
        name: if yml.name.trim().is_empty() {
            mod_id.clone()
        } else {
            yml.name
        },
        author: yml.author,
        link: yml.link,
        order: yml.order,
        enabled: yml.enabled,
        description: yml.description,
        category: yml.category,
        preview,
        mod_dir: mod_dir.to_string_lossy().to_string(),
        preview_abs,
        payload_mtime,
        total_bytes,
        is_locked: lmap.contains_key(&mod_id),
        conflict_count: 0,
        option_count: options::count_choices(&groups),
        local_source: yml.local_source,
        local_source_status,
    })
}

fn payload_stats(mod_dir: &Path) -> (f64, u64) {
    let payloads = mod_dir.join("payloads");
    let root = if payloads.is_dir() {
        payloads.as_path()
    } else {
        mod_dir
    };
    let mut latest_mtime: f64 = 0.0;
    let mut total_bytes: u64 = 0;

    for entry in WalkDir::new(root).follow_links(false).into_iter().flatten() {
        if entry.path_is_symlink() || !entry.file_type().is_file() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_lowercase();
        if !name.contains(".patch_") {
            continue;
        }
        if let Ok(meta) = entry.metadata() {
            total_bytes += meta.len();
            if let Ok(modified) = meta.modified() {
                if let Ok(dur) = modified.duration_since(UNIX_EPOCH) {
                    let secs = dur.as_secs_f64();
                    if secs > latest_mtime {
                        latest_mtime = secs;
                    }
                }
            }
        }
    }

    if latest_mtime == 0.0 {
        if let Ok(meta) = std::fs::metadata(mod_dir) {
            if let Ok(modified) = meta.modified() {
                if let Ok(dur) = modified.duration_since(UNIX_EPOCH) {
                    latest_mtime = dur.as_secs_f64();
                }
            }
        }
    }

    (latest_mtime, total_bytes)
}

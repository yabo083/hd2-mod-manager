use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use serde::{Deserialize, Serialize};
use walkdir::WalkDir;

use crate::core::locks;
use crate::core::models::ModMeta;
use crate::core::options;
use crate::core::paths::AppPaths;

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
}

fn default_order() -> i64 {
    9999
}

pub fn sanitize_name(name: &str) -> String {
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
    let trimmed = cleaned.trim_end_matches(['.', ' ']).to_string();
    if trimmed.is_empty() {
        "unnamed_mod".to_string()
    } else {
        trimmed
    }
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
    let mod_dir = paths.mods_dir().join(mod_id);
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
    };
    let text = serde_yaml::to_string(&yml).map_err(|e| e.to_string())?;
    let target = mod_dir.join("mod.yml");
    let tmp = mod_dir.join("mod.yml.tmp");
    std::fs::write(&tmp, text).map_err(|e| e.to_string())?;
    if std::fs::rename(&tmp, &target).is_err() {
        let _ = std::fs::remove_file(&target);
        std::fs::rename(&tmp, &target).map_err(|e| e.to_string())?;
    }
    Ok(())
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
    let mod_dir = paths.mods_dir().join(mod_id);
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
        let p = mod_dir.join(rel.replace('\\', std::path::MAIN_SEPARATOR_STR));
        if p.is_file() {
            Some(p.to_string_lossy().to_string())
        } else {
            None
        }
    });

    let (payload_mtime, total_bytes) = payload_stats(mod_dir);
    let groups = options::load_groups(paths, &mod_id);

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

    for entry in WalkDir::new(root).into_iter().flatten() {
        if !entry.file_type().is_file() {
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

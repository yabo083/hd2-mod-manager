use std::collections::HashSet;
use std::path::PathBuf;

use crate::core::models::OptionGroup;
use crate::core::paths::AppPaths;
use crate::core::safety;
use crate::core::store;

pub fn options_file(paths: &AppPaths, mod_id: &str) -> Result<PathBuf, String> {
    let valid_id = safety::validate_mod_id(mod_id)?;
    Ok(paths.mods_dir().join(valid_id).join("options.yml"))
}

fn validate_group_paths(groups: &[OptionGroup]) -> Result<(), String> {
    for group in groups {
        if let Some(ref img) = group.image {
            if !img.trim().is_empty() {
                safety::safe_rel_path(img)?;
            }
        }
        for choice in &group.choices {
            if let Some(ref img) = choice.image {
                if !img.trim().is_empty() {
                    safety::safe_rel_path(img)?;
                }
            }
            if let Some(ref payload) = choice.payload {
                if !payload.trim().is_empty() {
                    safety::safe_rel_path(payload)?;
                }
            }
            if !choice.children.is_empty() {
                validate_group_paths(&choice.children)?;
            }
        }
    }
    Ok(())
}

pub fn load_groups(paths: &AppPaths, mod_id: &str) -> Vec<OptionGroup> {
    let Ok(path) = options_file(paths, mod_id) else {
        return Vec::new();
    };
    let Ok(raw) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    serde_yaml::from_str::<Vec<OptionGroup>>(&raw).unwrap_or_default()
}

pub fn save_groups(paths: &AppPaths, mod_id: &str, groups: &[OptionGroup]) -> Result<(), String> {
    let valid_id = safety::validate_mod_id(mod_id)?;
    validate_group_paths(groups)?;
    let mod_dir = safety::resolve_within(&paths.mods_dir(), valid_id)?;
    if !mod_dir.is_dir() {
        return Err(format!("Mod 目录不存在：{valid_id}"));
    }
    let path = mod_dir.join("options.yml");
    let yaml = serde_yaml::to_string(groups).map_err(|e| e.to_string())?;
    store::atomic_write_text(&path, &yaml)
}

pub fn selected_payload_roots(paths: &AppPaths, mod_id: &str) -> Vec<PathBuf> {
    let Ok(valid_id) = safety::validate_mod_id(mod_id) else {
        return Vec::new();
    };
    let Ok(mod_dir) = safety::resolve_within(&paths.mods_dir(), valid_id) else {
        return Vec::new();
    };
    let groups = load_groups(paths, valid_id);
    let mut roots = Vec::new();
    let mut seen = HashSet::new();

    fn collect(
        mod_dir: &PathBuf,
        group_list: &[OptionGroup],
        roots: &mut Vec<PathBuf>,
        seen: &mut HashSet<PathBuf>,
    ) {
        for group in group_list {
            for choice in &group.choices {
                if !choice.selected {
                    continue;
                }
                if let Some(payload) = &choice.payload {
                    if let Ok(canonical) = safety::resolve_within(mod_dir, payload) {
                        if seen.insert(canonical.clone()) {
                            roots.push(canonical);
                        }
                    }
                }
                if !choice.children.is_empty() {
                    collect(mod_dir, &choice.children, roots, seen);
                }
            }
        }
    }

    collect(&mod_dir, &groups, &mut roots, &mut seen);

    if groups.is_empty() {
        if let Ok(fallback) = safety::resolve_within(&mod_dir, "payloads/default") {
            if fallback.is_dir() {
                roots.push(fallback);
            }
        } else if mod_dir.is_dir() {
            roots.push(mod_dir);
        }
    }

    roots
}

pub fn count_choices(groups: &[OptionGroup]) -> usize {
    let mut total = 0;
    for g in groups {
        for c in &g.choices {
            total += 1;
            if !c.children.is_empty() {
                total += count_choices(&c.children);
            }
        }
    }
    total
}

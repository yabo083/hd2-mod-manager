use std::collections::HashSet;
use std::path::PathBuf;

use crate::core::models::OptionGroup;
use crate::core::paths::AppPaths;

pub fn options_file(paths: &AppPaths, mod_id: &str) -> PathBuf {
    paths.mods_dir().join(mod_id).join("options.yml")
}

pub fn load_groups(paths: &AppPaths, mod_id: &str) -> Vec<OptionGroup> {
    let path = options_file(paths, mod_id);
    let Ok(raw) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    serde_yaml::from_str::<Vec<OptionGroup>>(&raw).unwrap_or_default()
}

pub fn save_groups(paths: &AppPaths, mod_id: &str, groups: &[OptionGroup]) -> Result<(), String> {
    let path = options_file(paths, mod_id);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let yaml = serde_yaml::to_string(groups).map_err(|e| e.to_string())?;
    std::fs::write(path, yaml).map_err(|e| e.to_string())
}

pub fn selected_payload_roots(paths: &AppPaths, mod_id: &str) -> Vec<PathBuf> {
    let mod_dir = paths.mods_dir().join(mod_id);
    let groups = load_groups(paths, mod_id);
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
                    let normalized = payload.replace('\\', std::path::MAIN_SEPARATOR_STR);
                    let candidate = mod_dir.join(normalized);
                    if candidate.exists() {
                        let canonical = std::fs::canonicalize(&candidate).unwrap_or(candidate);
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
        let fallback = mod_dir.join("payloads").join("default");
        if fallback.is_dir() {
            roots.push(std::fs::canonicalize(&fallback).unwrap_or(fallback));
        } else if mod_dir.is_dir() {
            roots.push(std::fs::canonicalize(&mod_dir).unwrap_or(mod_dir));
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

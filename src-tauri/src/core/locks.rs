use std::collections::{BTreeSet, HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::core::paths::AppPaths;

#[derive(Debug, Serialize, Deserialize)]
struct LockGroupEntry {
    mods: Vec<String>,
}

pub fn load_groups(paths: &AppPaths) -> Vec<BTreeSet<String>> {
    let Ok(raw) = std::fs::read_to_string(paths.mod_locks_file()) else {
        return Vec::new();
    };
    let Ok(val) = serde_yaml::from_str::<serde_yaml::Value>(&raw) else {
        return Vec::new();
    };

    let items = if let Some(seq) = val.as_sequence() {
        seq.clone()
    } else if let Some(seq) = val
        .as_mapping()
        .and_then(|m| m.get("groups"))
        .and_then(|v| v.as_sequence())
    {
        seq.clone()
    } else {
        return Vec::new();
    };

    let mut groups = Vec::new();
    for item in items {
        let raw_ids = if let Some(seq) = item
            .as_mapping()
            .and_then(|m| m.get("mods"))
            .and_then(|v| v.as_sequence())
        {
            seq.clone()
        } else if let Some(seq) = item.as_sequence() {
            seq.clone()
        } else {
            continue;
        };
        let ids: BTreeSet<String> = raw_ids
            .into_iter()
            .filter_map(|v| v.as_str().map(|s| s.trim().to_string()))
            .filter(|s| !s.is_empty())
            .collect();
        if ids.len() >= 2 {
            groups.push(ids);
        }
    }
    merge_overlaps(groups)
}

pub fn save_groups(paths: &AppPaths, groups: Vec<BTreeSet<String>>) -> Result<(), String> {
    let merged = merge_overlaps(groups.into_iter().filter(|g| g.len() >= 2).collect());
    if merged.is_empty() {
        let _ = std::fs::remove_file(paths.mod_locks_file());
        return Ok(());
    }
    std::fs::create_dir_all(&paths.base_dir).map_err(|e| e.to_string())?;
    let data: Vec<LockGroupEntry> = merged
        .into_iter()
        .map(|g| LockGroupEntry {
            mods: g.into_iter().collect(),
        })
        .collect();
    let yaml = serde_yaml::to_string(&data).map_err(|e| e.to_string())?;
    std::fs::write(paths.mod_locks_file(), yaml).map_err(|e| e.to_string())
}

pub fn lock_ids(paths: &AppPaths, ids: &[String]) -> Result<(), String> {
    let set: BTreeSet<String> = ids
        .iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    if set.len() < 2 {
        return Ok(());
    }
    let mut groups = load_groups(paths);
    groups.push(set);
    save_groups(paths, groups)
}

pub fn unlock_ids(paths: &AppPaths, ids: &[String]) -> Result<(), String> {
    let remove: HashSet<&str> = ids.iter().map(String::as_str).collect();
    let groups: Vec<BTreeSet<String>> = load_groups(paths)
        .into_iter()
        .map(|g| g.into_iter().filter(|id| !remove.contains(id.as_str())).collect())
        .collect();
    save_groups(paths, groups)
}

pub fn expand_ids(paths: &AppPaths, ids: &[String]) -> HashSet<String> {
    let mut expanded: HashSet<String> = ids.iter().cloned().collect();
    let groups = load_groups(paths);
    let mut changed = true;
    while changed {
        changed = false;
        for g in &groups {
            if g.iter().any(|id| expanded.contains(id)) && !g.iter().all(|id| expanded.contains(id)) {
                for id in g {
                    expanded.insert(id.clone());
                }
                changed = true;
            }
        }
    }
    expanded
}

pub fn lock_map(paths: &AppPaths) -> HashMap<String, BTreeSet<String>> {
    let mut map = HashMap::new();
    for g in load_groups(paths) {
        for id in &g {
            map.insert(id.clone(), g.clone());
        }
    }
    map
}

pub fn prune(paths: &AppPaths, valid_ids: &HashSet<String>) {
    let groups: Vec<BTreeSet<String>> = load_groups(paths)
        .into_iter()
        .map(|g| g.into_iter().filter(|id| valid_ids.contains(id)).collect())
        .collect();
    let _ = save_groups(paths, groups);
}

fn merge_overlaps(groups: Vec<BTreeSet<String>>) -> Vec<BTreeSet<String>> {
    let mut merged: Vec<BTreeSet<String>> = Vec::new();
    for group in groups {
        let mut current = group;
        let mut idx = 0;
        while idx < merged.len() {
            if merged[idx].iter().any(|x| current.contains(x)) {
                let other = merged.remove(idx);
                current.extend(other);
            } else {
                idx += 1;
            }
        }
        if current.len() >= 2 {
            merged.push(current);
        }
    }
    merged
}

//! Persistent Mod library grouping (`mod_groups.json`) with starter categories,
//! custom group creation/reordering/coloring, one-to-one mod assignment, and optional
//! keyword-based auto-categorization for ungrouped mods.
//!
//! Grouping is purely organizational: it NEVER silently mutates a mod's `order` (load priority)
//! unless the user explicitly invokes `sync_load_order_by_groups`. Assigning a mod to a group
//! also keeps `mod.yml`'s `category` field in sync for full backward compatibility.

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};
use sha1::{Digest, Sha1};
use uuid::Uuid;

use crate::core::config::normalize_hex_color;
use crate::core::models::ModMeta;
use crate::core::paths::AppPaths;
use crate::core::repository;
use crate::core::safety;
use crate::core::store;

const MAX_GROUP_NAME_CHARS: usize = 64;
const DEFAULT_GROUP_COLOR: &str = "#6b9bb5";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModGroup {
    pub id: String,
    pub name: String,
    #[serde(default = "default_group_color")]
    pub color: String,
    #[serde(default)]
    pub order: i64,
    #[serde(default)]
    pub collapsed: bool,
    #[serde(default)]
    pub mod_ids: Vec<String>,
}

fn default_group_color() -> String {
    DEFAULT_GROUP_COLOR.to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct GroupsFile {
    #[serde(default = "default_schema_version")]
    version: u32,
    #[serde(default)]
    initialized: bool,
    #[serde(default)]
    groups: Vec<ModGroup>,
}

fn default_schema_version() -> u32 {
    1
}

/// Starter groups seeded once on first initialization so players immediately have an organized
/// structure they can rename, reorder, customize, or delete freely.
fn starter_groups() -> Vec<ModGroup> {
    vec![
        ModGroup {
            id: "grp_armor".into(),
            name: "护甲与外观".into(),
            color: "#8c5a8a".into(), // 绛紫
            order: 0,
            collapsed: false,
            mod_ids: Vec::new(),
        },
        ModGroup {
            id: "grp_weapon".into(),
            name: "武器外观".into(),
            color: "#c84b3c".into(), // 朱砂
            order: 1,
            collapsed: false,
            mod_ids: Vec::new(),
        },
        ModGroup {
            id: "grp_audio".into(),
            name: "音效与语音".into(),
            color: "#6b9bb5".into(), // 天青
            order: 2,
            collapsed: false,
            mod_ids: Vec::new(),
        },
        ModGroup {
            id: "grp_gameplay".into(),
            name: "机制与界面".into(),
            color: "#5d9b7e".into(), // 竹青
            order: 3,
            collapsed: false,
            mod_ids: Vec::new(),
        },
    ]
}

fn normalize_group_color(raw: &str) -> String {
    normalize_hex_color(raw).unwrap_or_else(default_group_color)
}

fn normalize_group_name(raw: &str) -> Result<String, String> {
    let trimmed: String = raw.trim().chars().take(MAX_GROUP_NAME_CHARS).collect();
    if trimmed.is_empty() {
        return Err("分组名称不能为空".to_string());
    }
    Ok(trimmed)
}

fn load_groups_file_readonly(paths: &AppPaths) -> GroupsFile {
    let path = paths.groups_file();
    let Ok(raw) = std::fs::read_to_string(&path) else {
        return GroupsFile {
            version: 1,
            initialized: false,
            groups: Vec::new(),
        };
    };
    serde_json::from_str::<GroupsFile>(&raw).unwrap_or(GroupsFile {
        version: 1,
        initialized: true,
        groups: Vec::new(),
    })
}

fn load_groups_file_strict(paths: &AppPaths) -> Result<GroupsFile, String> {
    let path = paths.groups_file();
    if !path.is_file() {
        return Ok(GroupsFile {
            version: 1,
            initialized: false,
            groups: Vec::new(),
        });
    }
    let raw = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
    match serde_json::from_str::<GroupsFile>(&raw) {
        Ok(f) => Ok(f),
        Err(e) => {
            let bak = path.with_extension("json.bak");
            let _ = std::fs::copy(&path, bak);
            Err(format!(
                "mod_groups.json 格式损坏，已备份为 mod_groups.json.bak，未覆盖原文件（{e}）"
            ))
        }
    }
}

/// Deterministic stable ID for legacy `mod.category` migration so read-only snapshots and
/// subsequent first-write operations always resolve the exact same group ID.
fn deterministic_category_group_id(normalized_lower: &str) -> String {
    let mut h = Sha1::new();
    h.update(b"hd2mm-group-cat:v1:");
    h.update(normalized_lower.as_bytes());
    let digest = hex::encode(h.finalize());
    format!("grp_cat_{}", &digest[..10])
}

fn persist_groups_file(paths: &AppPaths, file: &GroupsFile) -> Result<(), String> {
    let json = serde_json::to_string_pretty(file).map_err(|e| e.to_string())?;
    store::atomic_write_text(&paths.groups_file(), &json)
}

/// Normalize in-memory groups: deduplicate mod membership (first group wins), prune nonexistent
/// mod IDs when `valid_mod_ids` is provided, and sort by `order`.
fn normalize_groups(mut groups: Vec<ModGroup>, valid_mod_ids: Option<&HashSet<String>>) -> Vec<ModGroup> {
    groups.sort_by_key(|g| g.order);
    let mut claimed: HashSet<String> = HashSet::new();
    for (idx, g) in groups.iter_mut().enumerate() {
        g.order = idx as i64;
        g.color = normalize_group_color(&g.color);
        g.mod_ids.retain(|id| {
            let exists = valid_mod_ids.map(|s| s.contains(id)).unwrap_or(true);
            exists && claimed.insert(id.clone())
        });
    }
    groups
}

/// Seed starter groups + migrate any existing `mod.category` labels on first load (read-only safe).
fn build_initial_groups(mods: &[ModMeta]) -> Vec<ModGroup> {
    let mut groups = starter_groups();
    let mut name_to_idx: HashMap<String, usize> = groups
        .iter()
        .enumerate()
        .map(|(i, g)| (g.name.to_ascii_lowercase(), i))
        .collect();

    const PALETTE: [&str; 6] = [
        "#3b6998", "#d47a3e", "#c45a65", "#5d9b7e", "#6b9bb5", "#8c5a8a",
    ];

    for m in mods {
        let cat = m.category.trim();
        if cat.is_empty() {
            continue;
        }
        let key = cat.to_ascii_lowercase();
        let idx = if let Some(&i) = name_to_idx.get(&key) {
            i
        } else {
            let new_idx = groups.len();
            let color = PALETTE[new_idx % PALETTE.len()].to_string();
            groups.push(ModGroup {
                id: deterministic_category_group_id(&key),
                name: cat.chars().take(MAX_GROUP_NAME_CHARS).collect(),
                color,
                order: new_idx as i64,
                collapsed: false,
                mod_ids: Vec::new(),
            });
            name_to_idx.insert(key, new_idx);
            new_idx
        };
        groups[idx].mod_ids.push(m.id.clone());
    }
    groups
}

/// List all groups aligned with the current Mod list. Does NOT mutate disk during read-only snapshot.
pub fn list_groups(paths: &AppPaths, mods: Option<&[ModMeta]>) -> Vec<ModGroup> {
    let owned_mods;
    let mod_slice = match mods {
        Some(m) => m,
        None => {
            owned_mods = repository::list_mods(paths);
            &owned_mods
        }
    };
    let valid_ids: HashSet<String> = mod_slice.iter().map(|m| m.id.clone()).collect();
    let file = load_groups_file_readonly(paths);
    if !file.initialized && !paths.groups_file().is_file() {
        return normalize_groups(build_initial_groups(mod_slice), Some(&valid_ids));
    }
    normalize_groups(file.groups, Some(&valid_ids))
}

fn load_or_init_for_write(paths: &AppPaths) -> Result<(GroupsFile, Vec<ModMeta>), String> {
    let mods = repository::list_mods(paths);
    let valid_ids: HashSet<String> = mods.iter().map(|m| m.id.clone()).collect();
    let mut file = load_groups_file_strict(paths)?;
    if !file.initialized && !paths.groups_file().is_file() {
        file.groups = build_initial_groups(&mods);
        file.initialized = true;
    }
    file.groups = normalize_groups(file.groups, Some(&valid_ids));
    file.initialized = true;
    Ok((file, mods))
}

pub fn create_group(paths: &AppPaths, name: &str, color: &str) -> Result<ModGroup, String> {
    let clean_name = normalize_group_name(name)?;
    let (mut file, _) = load_or_init_for_write(paths)?;
    if file
        .groups
        .iter()
        .any(|g| g.name.eq_ignore_ascii_case(&clean_name))
    {
        return Err(format!("已存在同名分组「{clean_name}」"));
    }
    let next_order = file.groups.iter().map(|g| g.order).max().unwrap_or(-1) + 1;
    let group = ModGroup {
        id: format!("grp_{}", &Uuid::new_v4().simple().to_string()[..8]),
        name: clean_name,
        color: normalize_group_color(color),
        order: next_order,
        collapsed: false,
        mod_ids: Vec::new(),
    };
    file.groups.push(group.clone());
    persist_groups_file(paths, &file)?;
    Ok(group)
}

pub fn update_group(
    paths: &AppPaths,
    group_id: &str,
    name: Option<&str>,
    color: Option<&str>,
    collapsed: Option<bool>,
) -> Result<ModGroup, String> {
    let (mut file, mods) = load_or_init_for_write(paths)?;
    let Some(pos) = file.groups.iter().position(|g| g.id == group_id) else {
        return Err(format!("未找到分组：{group_id}"));
    };

    let mut renamed_to: Option<String> = None;
    if let Some(raw_name) = name {
        let clean = normalize_group_name(raw_name)?;
        if file
            .groups
            .iter()
            .enumerate()
            .any(|(i, g)| i != pos && g.name.eq_ignore_ascii_case(&clean))
        {
            return Err(format!("已存在同名分组「{clean}」"));
        }
        if file.groups[pos].name != clean {
            file.groups[pos].name = clean.clone();
            renamed_to = Some(clean);
        }
    }
    if let Some(raw_color) = color {
        file.groups[pos].color = normalize_group_color(raw_color);
    }
    if let Some(col) = collapsed {
        file.groups[pos].collapsed = col;
    }

    let updated = file.groups[pos].clone();
    persist_groups_file(paths, &file)?;

    // Keep `mod.yml`'s `category` aligned when a group is renamed.
    if let Some(new_cat) = renamed_to {
        let member_set: HashSet<&str> = updated.mod_ids.iter().map(String::as_str).collect();
        for mut m in mods {
            if member_set.contains(m.id.as_str()) && m.category != new_cat {
                m.category = new_cat.clone();
                repository::save_meta(&m)?;
            }
        }
    }

    Ok(updated)
}

/// Fast-path collapse toggle that mutates ONLY `mod_groups.json` without scanning every Mod
/// directory on disk once `mod_groups.json` has been initialized. Falls back to `update_group`
/// on first-run or uninitialized files so starter groups & migrations are persisted cleanly.
pub fn set_group_collapsed(
    paths: &AppPaths,
    group_id: &str,
    collapsed: bool,
) -> Result<(), String> {
    if !paths.groups_file().is_file() {
        let _ = update_group(paths, group_id, None, None, Some(collapsed))?;
        return Ok(());
    }
    let mut file = load_groups_file_strict(paths)?;
    if !file.initialized {
        let _ = update_group(paths, group_id, None, None, Some(collapsed))?;
        return Ok(());
    }
    let Some(grp) = file.groups.iter_mut().find(|g| g.id == group_id) else {
        return Err(format!("未找到分组：{group_id}"));
    };
    if grp.collapsed != collapsed {
        grp.collapsed = collapsed;
        persist_groups_file(paths, &file)?;
    }
    Ok(())
}

/// Delete a group container; all member Mods remain installed and return to Default/Ungrouped.
pub fn delete_group(paths: &AppPaths, group_id: &str) -> Result<(), String> {
    let (mut file, mods) = load_or_init_for_write(paths)?;
    let Some(pos) = file.groups.iter().position(|g| g.id == group_id) else {
        return Err(format!("未找到分组：{group_id}"));
    };
    let removed = file.groups.remove(pos);
    for (idx, g) in file.groups.iter_mut().enumerate() {
        g.order = idx as i64;
    }
    persist_groups_file(paths, &file)?;

    let removed_members: HashSet<&str> = removed.mod_ids.iter().map(String::as_str).collect();
    for mut m in mods {
        if removed_members.contains(m.id.as_str())
            && m.category.trim().eq_ignore_ascii_case(&removed.name)
        {
            m.category.clear();
            repository::save_meta(&m)?;
        }
    }
    Ok(())
}

pub fn reorder_groups(paths: &AppPaths, ordered_ids: &[String]) -> Result<(), String> {
    let (mut file, _) = load_or_init_for_write(paths)?;
    let rank: HashMap<&str, usize> = ordered_ids
        .iter()
        .enumerate()
        .map(|(i, id)| (id.as_str(), i))
        .collect();
    let tail = ordered_ids.len() + 1000;
    file.groups.sort_by_key(|g| {
        (
            rank.get(g.id.as_str()).copied().unwrap_or(tail),
            g.order,
        )
    });
    for (idx, g) in file.groups.iter_mut().enumerate() {
        g.order = idx as i64;
    }
    persist_groups_file(paths, &file)
}

/// Assign one or more Mods to `target_group_id` (`None` moves them to Default/Ungrouped).
pub fn assign_mods_to_group(
    paths: &AppPaths,
    mod_ids: &[String],
    target_group_id: Option<&str>,
) -> Result<(), String> {
    if mod_ids.is_empty() {
        return Ok(());
    }
    let mut clean_ids: Vec<String> = Vec::with_capacity(mod_ids.len());
    let mut id_set: HashSet<String> = HashSet::new();
    for raw in mod_ids {
        let valid = safety::validate_mod_id(raw)?;
        if id_set.insert(valid.to_string()) {
            clean_ids.push(valid.to_string());
        }
    }

    let (mut file, mods) = load_or_init_for_write(paths)?;
    let existing_mods: HashSet<&str> = mods.iter().map(|m| m.id.as_str()).collect();
    clean_ids.retain(|id| existing_mods.contains(id.as_str()));
    if clean_ids.is_empty() {
        return Ok(());
    }

    let target_name = if let Some(gid) = target_group_id.filter(|s| !s.trim().is_empty()) {
        let Some(g) = file.groups.iter().find(|g| g.id == gid) else {
            return Err(format!("未找到目标分组：{gid}"));
        };
        Some((gid.to_string(), g.name.clone()))
    } else {
        None
    };

    // Remove from all previous groups first (one-to-one membership invariant)
    for g in &mut file.groups {
        g.mod_ids.retain(|id| !id_set.contains(id));
    }

    let new_category = if let Some((ref gid, ref gname)) = target_name {
        if let Some(target) = file.groups.iter_mut().find(|g| g.id == *gid) {
            for id in &clean_ids {
                target.mod_ids.push(id.clone());
            }
        }
        gname.clone()
    } else {
        String::new()
    };

    persist_groups_file(paths, &file)?;

    for mut m in mods {
        if id_set.contains(&m.id) && m.category != new_category {
            m.category = new_category.clone();
            repository::save_meta(&m)?;
        }
    }

    Ok(())
}

/// Optional deterministic keyword heuristic to organize currently-ungrouped Mods into matching
/// starter groups (audio / weapon / armor / gameplay). Never moves already-grouped Mods.
pub fn auto_categorize_ungrouped(paths: &AppPaths) -> Result<usize, String> {
    let (mut file, mods) = load_or_init_for_write(paths)?;
    let claimed: HashSet<String> = file
        .groups
        .iter()
        .flat_map(|g| g.mod_ids.iter().cloned())
        .collect();

    let find_group_idx = |groups: &[ModGroup], id_hint: &str, name_hints: &[&str]| -> Option<usize> {
        groups
            .iter()
            .position(|g| g.id == id_hint)
            .or_else(|| {
                groups.iter().position(|g| {
                    let low = g.name.to_ascii_lowercase();
                    name_hints.iter().any(|h| low.contains(h))
                })
            })
    };

    let idx_audio = find_group_idx(&file.groups, "grp_audio", &["音效", "语音", "audio", "sound", "voice"]);
    let idx_weapon = find_group_idx(&file.groups, "grp_weapon", &["武器", "weapon", "gun"]);
    let idx_armor = find_group_idx(&file.groups, "grp_armor", &["护甲", "外观", "armor", "skin"]);
    let idx_gameplay = find_group_idx(&file.groups, "grp_gameplay", &["机制", "界面", "工具", "ui", "hud", "patch"]);

    let mut assigned_count = 0usize;
    let mut cat_updates: HashMap<String, String> = HashMap::new();

    for m in &mods {
        if claimed.contains(&m.id) {
            continue;
        }
        let hay = format!("{} {} {}", m.name, m.description, m.category).to_ascii_lowercase();

        let target_idx = if [
            "voice", "sound", "audio", "sfx", "bgm", "music", "音效", "语音", "配音", "音乐",
        ]
        .iter()
        .any(|k| hay.contains(k))
        {
            idx_audio
        } else if [
            "ias", "physics", "hud", "ui", "first person", "fps", "shader", "liltoon", "lobby",
            "引导", "前置", "物理", "第一人称", "界面",
        ]
        .iter()
        .any(|k| hay.contains(k))
        {
            idx_gameplay
        } else if [
            "rifle", "pistol", "gun", "weapon", "shotgun", "sniper", "smg", "bomb", "500kg",
            "stratagem", "cannon", "eagle", "gs-17", "sr24", "dp8", "武器", "沙漠之鹰", "炮",
            "枪", "手枪", "步枪",
        ]
        .iter()
        .any(|k| hay.contains(k))
        {
            idx_weapon
        } else if [
            "armor", "helmet", "cape", "suit", "swimsuit", "skin", "outfit", "o-3", "body",
            "护甲", "头盔", "披风", "外观", "服装", "泳装", "替换", "完整版", "形态键",
        ]
        .iter()
        .any(|k| hay.contains(k))
        {
            idx_armor
        } else {
            None
        };

        if let Some(ti) = target_idx {
            let gname = file.groups[ti].name.clone();
            file.groups[ti].mod_ids.push(m.id.clone());
            cat_updates.insert(m.id.clone(), gname);
            assigned_count += 1;
        }
    }

    if assigned_count > 0 {
        persist_groups_file(paths, &file)?;
        for mut m in mods {
            if let Some(new_cat) = cat_updates.get(&m.id) {
                if m.category != *new_cat {
                    m.category = new_cat.clone();
                    repository::save_meta(&m)?;
                }
            }
        }
    }

    Ok(assigned_count)
}

/// Keep `mod_groups.json` in sync when a Mod's `category` field is edited directly in
/// `DetailInspector`. Empty category moves the mod to Default/Ungrouped; non-empty category
/// moves it into the matching group (creating one if it does not yet exist) and returns the
/// canonical group name so `mod.yml` casing matches the group.
pub fn sync_mod_category(paths: &AppPaths, mod_id: &str, category: &str) -> Result<String, String> {
    let valid_id = safety::validate_mod_id(mod_id)?;
    let trimmed: String = category.trim().chars().take(MAX_GROUP_NAME_CHARS).collect();
    let (mut file, mods) = load_or_init_for_write(paths)?;
    if !mods.iter().any(|m| m.id == valid_id) {
        return Err(format!("未找到 Mod：{valid_id}"));
    }

    for g in &mut file.groups {
        g.mod_ids.retain(|id| id != valid_id);
    }

    let canonical_name = if trimmed.is_empty() {
        String::new()
    } else if let Some(existing) = file
        .groups
        .iter_mut()
        .find(|g| g.name.eq_ignore_ascii_case(&trimmed))
    {
        existing.mod_ids.push(valid_id.to_string());
        existing.name.clone()
    } else {
        let next_order = file.groups.iter().map(|g| g.order).max().unwrap_or(-1) + 1;
        file.groups.push(ModGroup {
            id: format!("grp_{}", &Uuid::new_v4().simple().to_string()[..8]),
            name: trimmed.clone(),
            color: default_group_color(),
            order: next_order,
            collapsed: false,
            mod_ids: vec![valid_id.to_string()],
        });
        trimmed
    };

    persist_groups_file(paths, &file)?;
    Ok(canonical_name)
}

/// Remove deleted Mod IDs from `mod_groups.json`. Never overwrites a corrupt groups file.
pub fn prune(paths: &AppPaths, valid_ids: &HashSet<String>) {
    if !paths.groups_file().is_file() {
        return;
    }
    let Ok(mut file) = load_groups_file_strict(paths) else {
        return;
    };
    let mut changed = false;
    for g in &mut file.groups {
        let before = g.mod_ids.len();
        g.mod_ids.retain(|id| valid_ids.contains(id));
        if g.mod_ids.len() != before {
            changed = true;
        }
    }
    if changed {
        let _ = persist_groups_file(paths, &file);
    }
}

/// Reorder all installed Mods so their load priority (`order`) follows the exact visual group order
/// (Group 1's mods, Group 2's mods, ..., followed by ungrouped mods, preserving relative order
/// inside each group).
pub fn sync_load_order_by_groups(paths: &AppPaths) -> Result<(), String> {
    let mods = repository::list_mods(paths);
    let groups = list_groups(paths, Some(&mods));
    let mut ordered_ids: Vec<String> = Vec::with_capacity(mods.len());
    let mut seen: HashSet<String> = HashSet::new();

    // Preserve each mod's relative existing load order within its group
    for g in &groups {
        let member_set: HashSet<&str> = g.mod_ids.iter().map(String::as_str).collect();
        for m in &mods {
            if member_set.contains(m.id.as_str()) && seen.insert(m.id.clone()) {
                ordered_ids.push(m.id.clone());
            }
        }
    }
    for m in &mods {
        if seen.insert(m.id.clone()) {
            ordered_ids.push(m.id.clone());
        }
    }

    repository::save_order(paths, &ordered_ids)
}

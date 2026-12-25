use std::collections::{HashMap, HashSet};

use chrono::Local;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::core::models::OptionGroup;
use crate::core::options;
use crate::core::paths::AppPaths;
use crate::core::repository;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProfileModState {
    pub id: String,
    pub enabled: bool,
    pub order: i64,
    /// `None` means the mod had no options.yml when saved; `Some(vec)` is exact selection (including `Some([])` for all unchecked).
    #[serde(default)]
    pub selected_choices: Option<Vec<String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModProfile {
    pub id: String,
    pub name: String,
    pub updated_at: String,
    pub enabled_count: usize,
    pub mods: Vec<ProfileModState>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LoadoutModEntry {
    pub id: String,
    pub name: String,
    pub order: i64,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub link: String,
    #[serde(default)]
    pub selected_choices: Option<Vec<String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LoadoutDocument {
    pub schema_version: u32,
    pub exported_at: String,
    pub mods: Vec<LoadoutModEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LoadoutImportReport {
    pub matched_count: usize,
    pub missing_mods: Vec<String>,
}

/// Group-qualified selection keys (`group_path::choice_id`) prevent collisions across sibling/nested groups.
fn collect_selected_choice_keys(groups: &[OptionGroup], prefix: &str) -> Vec<String> {
    let mut out = Vec::new();
    for g in groups {
        let gpath = if prefix.is_empty() {
            g.id.clone()
        } else {
            format!("{prefix}/{}", g.id)
        };
        for c in &g.choices {
            if c.selected {
                out.push(format!("{gpath}::{}", c.id));
            }
            if !c.children.is_empty() {
                out.extend(collect_selected_choice_keys(
                    &c.children,
                    &format!("{gpath}/{}", c.id),
                ));
            }
        }
    }
    out
}

fn apply_selected_choice_keys(
    groups: &mut [OptionGroup],
    selected_set: &HashSet<String>,
    prefix: &str,
) {
    for g in groups {
        let gpath = if prefix.is_empty() {
            g.id.clone()
        } else {
            format!("{prefix}/{}", g.id)
        };
        let single_radio = !g.multiple && g.choices.len() > 1;
        let mut radio_picked = false;
        for c in &mut g.choices {
            let qualified = format!("{gpath}::{}", c.id);
            let want = selected_set.contains(&qualified) || selected_set.contains(&c.id);
            if single_radio {
                if want && !radio_picked {
                    c.selected = true;
                    radio_picked = true;
                } else {
                    c.selected = false;
                }
            } else {
                c.selected = want;
            }
            if !c.children.is_empty() {
                apply_selected_choice_keys(
                    &mut c.children,
                    selected_set,
                    &format!("{gpath}/{}", c.id),
                );
            }
        }
    }
}

pub fn list_profiles(paths: &AppPaths) -> Vec<ModProfile> {
    let Ok(raw) = std::fs::read_to_string(paths.profiles_file()) else {
        return Vec::new();
    };
    serde_json::from_str(&raw).unwrap_or_default()
}

fn load_profiles_strict(paths: &AppPaths) -> Result<Vec<ModProfile>, String> {
    let path = paths.profiles_file();
    if !path.is_file() {
        return Ok(Vec::new());
    }
    let raw = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
    match serde_json::from_str::<Vec<ModProfile>>(&raw) {
        Ok(list) => Ok(list),
        Err(e) => {
            // Preserve corrupt file as backup instead of silently wiping all saved profiles
            let bak = path.with_extension("json.bak");
            let _ = std::fs::copy(&path, bak);
            Err(format!(
                "profiles.json 格式损坏，已备份为 profiles.json.bak（{e}）"
            ))
        }
    }
}

fn persist_profiles(paths: &AppPaths, profiles: &[ModProfile]) -> Result<(), String> {
    std::fs::create_dir_all(&paths.base_dir).map_err(|e| e.to_string())?;
    let json = serde_json::to_string_pretty(profiles).map_err(|e| e.to_string())?;
    let target = paths.profiles_file();
    let tmp = target.with_extension("json.tmp");
    std::fs::write(&tmp, json).map_err(|e| e.to_string())?;
    if std::fs::rename(&tmp, &target).is_err() {
        let _ = std::fs::remove_file(&target);
        std::fs::rename(&tmp, &target).map_err(|e| e.to_string())?;
    }
    Ok(())
}

pub fn save_profile(
    paths: &AppPaths,
    name: &str,
    existing_id: Option<&str>,
) -> Result<ModProfile, String> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err("配装方案名称不能为空".to_string());
    }
    let mods = repository::list_mods(paths);
    let mut states = Vec::with_capacity(mods.len());
    let mut enabled_count = 0usize;
    for m in &mods {
        if m.enabled {
            enabled_count += 1;
        }
        let groups = options::load_groups(paths, &m.id);
        let selected_choices = if groups.is_empty() {
            None
        } else {
            Some(collect_selected_choice_keys(&groups, ""))
        };
        states.push(ProfileModState {
            id: m.id.clone(),
            enabled: m.enabled,
            order: m.order,
            selected_choices,
        });
    }

    let id = existing_id
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| format!("prof_{}", &Uuid::new_v4().simple().to_string()[..8]));

    let profile = ModProfile {
        id: id.clone(),
        name: trimmed.to_string(),
        updated_at: Local::now().format("%Y-%m-%d %H:%M").to_string(),
        enabled_count,
        mods: states,
    };

    let mut all = load_profiles_strict(paths)?;
    if let Some(pos) = all.iter().position(|p| p.id == id) {
        all[pos] = profile.clone();
    } else {
        all.insert(0, profile.clone());
    }
    persist_profiles(paths, &all)?;
    Ok(profile)
}

pub fn switch_profile(paths: &AppPaths, profile_id: &str) -> Result<ModProfile, String> {
    let all = load_profiles_strict(paths)?;
    let profile = all
        .into_iter()
        .find(|p| p.id == profile_id)
        .ok_or_else(|| format!("未找到配装方案：{profile_id}"))?;

    let state_map: HashMap<&str, &ProfileModState> =
        profile.mods.iter().map(|s| (s.id.as_str(), s)).collect();

    for mut m in repository::list_mods(paths) {
        if let Some(st) = state_map.get(m.id.as_str()) {
            let mut changed = false;
            if m.enabled != st.enabled {
                m.enabled = st.enabled;
                changed = true;
            }
            if m.order != st.order {
                m.order = st.order;
                changed = true;
            }
            if changed {
                repository::save_meta(&m)?;
            }
            if let Some(ref choices) = st.selected_choices {
                let mut groups = options::load_groups(paths, &m.id);
                if !groups.is_empty() {
                    let set: HashSet<String> = choices.iter().cloned().collect();
                    apply_selected_choice_keys(&mut groups, &set, "");
                    options::save_groups(paths, &m.id, &groups)?;
                }
            }
        } else if m.enabled {
            m.enabled = false;
            repository::save_meta(&m)?;
        }
    }

    Ok(profile)
}

pub fn delete_profile(paths: &AppPaths, profile_id: &str) -> Result<Vec<ModProfile>, String> {
    let mut all = load_profiles_strict(paths)?;
    all.retain(|p| p.id != profile_id);
    persist_profiles(paths, &all)?;
    Ok(all)
}

pub fn apply_exact_enabled_set(paths: &AppPaths, enabled_ids: &[String]) -> Result<(), String> {
    let target: HashSet<&str> = enabled_ids.iter().map(String::as_str).collect();
    for mut m in repository::list_mods(paths) {
        let want = target.contains(m.id.as_str());
        if m.enabled != want {
            m.enabled = want;
            repository::save_meta(&m)?;
        }
    }
    Ok(())
}

pub fn export_loadout_json(paths: &AppPaths) -> Result<String, String> {
    let mods = repository::list_mods(paths);
    let entries: Vec<LoadoutModEntry> = mods
        .into_iter()
        .filter(|m| m.enabled)
        .map(|m| {
            let groups = options::load_groups(paths, &m.id);
            let selected_choices = if groups.is_empty() {
                None
            } else {
                Some(collect_selected_choice_keys(&groups, ""))
            };
            LoadoutModEntry {
                id: m.id,
                name: m.name,
                order: m.order,
                author: m.author,
                link: m.link,
                selected_choices,
            }
        })
        .collect();

    let doc = LoadoutDocument {
        schema_version: 1,
        exported_at: Local::now().to_rfc3339(),
        mods: entries,
    };
    serde_json::to_string_pretty(&doc).map_err(|e| e.to_string())
}

pub fn import_loadout_json(
    paths: &AppPaths,
    raw_json: &str,
) -> Result<LoadoutImportReport, String> {
    let doc: LoadoutDocument =
        serde_json::from_str(raw_json).map_err(|e| format!("解析 loadout.json 失败：{e}"))?;
    if doc.schema_version != 1 {
        return Err(format!(
            "不支持的配装清单版本：v{}（当前支持 v1）",
            doc.schema_version
        ));
    }

    let mut local_mods = repository::list_mods(paths);
    let mut used_indices: HashSet<usize> = HashSet::new();
    let mut matched_pairs: Vec<(usize, &LoadoutModEntry)> = Vec::new();
    let mut missing_mods: Vec<String> = Vec::new();

    // One-to-one matching (priority: exact id -> link -> name)
    for entry in &doc.mods {
        let idx = local_mods
            .iter()
            .enumerate()
            .find(|(i, m)| !used_indices.contains(i) && m.id == entry.id)
            .or_else(|| {
                if entry.link.trim().is_empty() {
                    None
                } else {
                    local_mods.iter().enumerate().find(|(i, m)| {
                        !used_indices.contains(i)
                            && m.link.trim().eq_ignore_ascii_case(entry.link.trim())
                    })
                }
            })
            .or_else(|| {
                local_mods.iter().enumerate().find(|(i, m)| {
                    !used_indices.contains(i) && m.name.eq_ignore_ascii_case(&entry.name)
                })
            })
            .map(|(i, _)| i);

        if let Some(i) = idx {
            used_indices.insert(i);
            matched_pairs.push((i, entry));
        } else {
            missing_mods.push(entry.name.clone());
        }
    }

    // Sort matched by imported order, then assign normalized contiguous order 0..N
    matched_pairs.sort_by_key(|(_, e)| e.order);

    let mut next_order = 0i64;
    for (local_idx, entry) in &matched_pairs {
        let m = &mut local_mods[*local_idx];
        m.enabled = true;
        m.order = next_order;
        next_order += 1;
        repository::save_meta(m)?;

        if let Some(ref choices) = entry.selected_choices {
            let mut groups = options::load_groups(paths, &m.id);
            if !groups.is_empty() {
                let set: HashSet<String> = choices.iter().cloned().collect();
                apply_selected_choice_keys(&mut groups, &set, "");
                options::save_groups(paths, &m.id, &groups)?;
            }
        }
    }

    for (i, m) in local_mods.iter_mut().enumerate() {
        if !used_indices.contains(&i) {
            let mut changed = false;
            if m.enabled {
                m.enabled = false;
                changed = true;
            }
            if m.order != next_order {
                m.order = next_order;
                changed = true;
            }
            next_order += 1;
            if changed {
                repository::save_meta(m)?;
            }
        }
    }

    Ok(LoadoutImportReport {
        matched_count: matched_pairs.len(),
        missing_mods,
    })
}

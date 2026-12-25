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
    #[serde(default)]
    pub selected_choices: Vec<String>,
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
    pub selected_choices: Vec<String>,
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

fn collect_selected_choice_ids(groups: &[OptionGroup]) -> Vec<String> {
    let mut out = Vec::new();
    for g in groups {
        for c in &g.choices {
            if c.selected {
                out.push(c.id.clone());
                if !c.children.is_empty() {
                    out.extend(collect_selected_choice_ids(&c.children));
                }
            }
        }
    }
    out
}

fn apply_selected_choice_ids(groups: &mut [OptionGroup], selected_set: &HashSet<String>) {
    for g in groups {
        for c in &mut g.choices {
            c.selected = selected_set.contains(&c.id);
            if !c.children.is_empty() {
                apply_selected_choice_ids(&mut c.children, selected_set);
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

fn persist_profiles(paths: &AppPaths, profiles: &[ModProfile]) -> Result<(), String> {
    std::fs::create_dir_all(&paths.base_dir).map_err(|e| e.to_string())?;
    let json = serde_json::to_string_pretty(profiles).map_err(|e| e.to_string())?;
    std::fs::write(paths.profiles_file(), json).map_err(|e| e.to_string())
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
        states.push(ProfileModState {
            id: m.id.clone(),
            enabled: m.enabled,
            order: m.order,
            selected_choices: collect_selected_choice_ids(&groups),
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

    let mut all = list_profiles(paths);
    if let Some(pos) = all.iter().position(|p| p.id == id) {
        all[pos] = profile.clone();
    } else {
        all.insert(0, profile.clone());
    }
    persist_profiles(paths, &all)?;
    Ok(profile)
}

pub fn switch_profile(paths: &AppPaths, profile_id: &str) -> Result<ModProfile, String> {
    let all = list_profiles(paths);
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
            if !st.selected_choices.is_empty() {
                let mut groups = options::load_groups(paths, &m.id);
                if !groups.is_empty() {
                    let set: HashSet<String> = st.selected_choices.iter().cloned().collect();
                    apply_selected_choice_ids(&mut groups, &set);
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
    let mut all = list_profiles(paths);
    all.retain(|p| p.id != profile_id);
    persist_profiles(paths, &all)?;
    Ok(all)
}

/// Set the exact set of enabled mod IDs (ignores lock groups; used by Crash Bisect Wizard).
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
            LoadoutModEntry {
                id: m.id,
                name: m.name,
                order: m.order,
                author: m.author,
                link: m.link,
                selected_choices: collect_selected_choice_ids(&groups),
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

    let mut local_mods = repository::list_mods(paths);
    let mut matched_ids = HashSet::new();
    let mut missing_mods = Vec::new();

    for entry in &doc.mods {
        let found = local_mods.iter_mut().find(|m| {
            m.id == entry.id
                || (!entry.link.trim().is_empty()
                    && m.link.trim().eq_ignore_ascii_case(entry.link.trim()))
                || m.name.eq_ignore_ascii_case(&entry.name)
        });
        if let Some(m) = found {
            m.enabled = true;
            m.order = entry.order;
            repository::save_meta(m)?;
            if !entry.selected_choices.is_empty() {
                let mut groups = options::load_groups(paths, &m.id);
                if !groups.is_empty() {
                    let set: HashSet<String> = entry.selected_choices.iter().cloned().collect();
                    apply_selected_choice_ids(&mut groups, &set);
                    options::save_groups(paths, &m.id, &groups)?;
                }
            }
            matched_ids.insert(m.id.clone());
        } else {
            missing_mods.push(entry.name.clone());
        }
    }

    // Disable local mods not in the imported loadout
    for m in &mut local_mods {
        if !matched_ids.contains(&m.id) && m.enabled {
            m.enabled = false;
            repository::save_meta(m)?;
        }
    }

    Ok(LoadoutImportReport {
        matched_count: matched_ids.len(),
        missing_mods,
    })
}

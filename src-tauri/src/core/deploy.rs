use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Component, Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use regex::Regex;
use serde::{Deserialize, Serialize};
use walkdir::WalkDir;

use crate::core::models::{
    ArchiveConflict, ArchiveConflictEntry, DeployDiffSummary, DeployResult, ModMeta, PurgeResult,
};
use crate::core::options;
use crate::core::paths::AppPaths;
use crate::core::repository;
use crate::core::safety;
use crate::core::store;

const COMPANION_SUFFIXES: [&str; 3] = ["", ".gpu_resources", ".stream"];

/// `archive_hash -> ((parent_dir, original patch number) -> Vec<(source file, companion suffix)>)`
type PatchGroupMap = BTreeMap<String, BTreeMap<(String, usize), Vec<(PathBuf, String)>>>;

/// Shared `*.patch_<N>[.<companion>]` matcher (compiled once, not per `build_plan` call).
fn patch_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)^(.+?)\.patch_(\d+)(\.\w+)?$").unwrap())
}

#[derive(Debug, Clone)]
pub struct PlannedFile {
    pub target_name: String,
    pub source_path: PathBuf,
    pub archive_hash: String,
    pub patch_number: usize,
    pub mod_id: String,
    pub mod_name: String,
    pub size: u64,
    pub mtime_ns: i128,
}

#[derive(Debug, Clone, Default)]
pub struct DeployPlan {
    pub files: Vec<PlannedFile>,
    pub conflicts: Vec<ArchiveConflict>,
    pub total_bytes: u64,
    pub enabled_mod_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct DeployStateFile {
    #[serde(default)]
    version: u32,
    #[serde(default)]
    install_dir: String,
    #[serde(default)]
    updated_at: f64,
    #[serde(default)]
    files: HashMap<String, DeployStateEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
struct DeployStateEntry {
    source: String,
    mod_id: String,
    archive_hash: String,
    patch_number: usize,
    size: u64,
    mtime_ns: i128,
    mode: String,
}

fn same_volume_prefix(prefix_a: Option<Component<'_>>, prefix_b: Option<Component<'_>>) -> bool {
    match (prefix_a, prefix_b) {
        (Some(Component::Prefix(pa)), Some(Component::Prefix(pb))) => {
            pa.as_os_str().eq_ignore_ascii_case(pb.as_os_str())
        }
        _ => true,
    }
}

pub fn is_same_volume(path_a: &Path, path_b: &Path) -> bool {
    let a = std::fs::canonicalize(path_a).unwrap_or_else(|_| path_a.to_path_buf());
    let b = std::fs::canonicalize(path_b).unwrap_or_else(|_| path_b.to_path_buf());
    same_volume_prefix(a.components().next(), b.components().next())
}

fn file_mtime_ns(path: &Path) -> (u64, i128) {
    let Ok(meta) = std::fs::metadata(path) else {
        return (0, 0);
    };
    let size = meta.len();
    let ns = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos() as i128)
        .unwrap_or(0);
    (size, ns)
}

pub fn build_plan(paths: &AppPaths, preloaded_mods: Option<&[ModMeta]>) -> DeployPlan {
    let owned_mods;
    let mods = match preloaded_mods {
        Some(slice) => slice,
        None => {
            owned_mods = repository::list_mods(paths);
            &owned_mods
        }
    };

    let patch_re = patch_regex();
    let mut archive_next_index: HashMap<String, usize> = HashMap::new();
    let mut archive_owners: BTreeMap<String, Vec<ArchiveConflictEntry>> = BTreeMap::new();
    let mut planned_files: Vec<PlannedFile> = Vec::new();
    let mut total_bytes: u64 = 0;
    let mut enabled_mod_count = 0;

    for m in mods.iter().filter(|m| m.enabled) {
        enabled_mod_count += 1;
        let payload_roots = options::selected_payload_roots(paths, &m.id);
        if payload_roots.is_empty() {
            continue;
        }
        let mut seen_sources: HashSet<PathBuf> = HashSet::new();

        for root in payload_roots {
            if !root.exists() {
                continue;
            }
            // Group per (archive_hash -> (parent_dir_lower, orig_patch_num) -> Vec<(PathBuf, suffix)>)
            let mut grouped: PatchGroupMap = BTreeMap::new();

            let mut candidates: Vec<PathBuf> = if root.is_file() {
                if std::fs::symlink_metadata(&root)
                    .map(|m| m.file_type().is_symlink())
                    .unwrap_or(false)
                {
                    Vec::new()
                } else {
                    vec![root.clone()]
                }
            } else {
                WalkDir::new(&root)
                    .follow_links(false)
                    .into_iter()
                    .flatten()
                    .filter(|e| !e.path_is_symlink() && e.file_type().is_file())
                    .map(|e| e.into_path())
                    .collect()
            };
            candidates.sort();

            let canon_root = std::fs::canonicalize(&root).unwrap_or_else(|_| root.clone());
            for item in candidates {
                let resolved = std::fs::canonicalize(&item).unwrap_or(item);
                if !resolved.starts_with(&canon_root) {
                    continue;
                }
                if !seen_sources.insert(resolved.clone()) {
                    continue;
                }
                let Some(fname) = resolved.file_name().and_then(|s| s.to_str()) else {
                    continue;
                };
                if !safety::is_safe_patch_filename(fname) {
                    continue;
                }
                let Some(caps) = patch_re.captures(fname) else {
                    continue;
                };
                // Normalize to lowercase: on case-insensitive filesystems (NTFS) `9BA6...`
                // and `9ba6...` resolve to the SAME deployed target file, so they must also
                // share one grouping / conflict / output key. Otherwise two mods shipping
                // case-differing archive hashes would bypass conflict detection and
                // silently overwrite each other in the game `data` directory.
                let archive_hash = caps[1].to_ascii_lowercase();
                let Ok(orig_num) = caps[2].parse::<usize>() else {
                    continue;
                };
                let extra_suffix = caps.get(3).map(|g| g.as_str().to_string()).unwrap_or_default();
                let parent_key = resolved
                    .parent()
                    .map(|p| p.to_string_lossy().to_lowercase())
                    .unwrap_or_default();

                grouped
                    .entry(archive_hash)
                    .or_default()
                    .entry((parent_key, orig_num))
                    .or_default()
                    .push((resolved, extra_suffix));
            }

            for (archive_hash, patch_groups) in grouped {
                for (_group_key, mut group_files) in patch_groups {
                    let counter = archive_next_index.entry(archive_hash.clone()).or_insert(0);
                    let assigned_num = *counter;
                    *counter += 1;

                    archive_owners
                        .entry(archive_hash.clone())
                        .or_default()
                        .push(ArchiveConflictEntry {
                            mod_id: m.id.clone(),
                            mod_name: m.name.clone(),
                            patch_number: assigned_num,
                            preview_abs: m.preview_abs.clone(),
                        });

                    group_files.sort_by(|a, b| {
                        a.1.to_lowercase()
                            .cmp(&b.1.to_lowercase())
                            .then_with(|| a.0.cmp(&b.0))
                    });

                    for (src_path, extra_suffix) in group_files {
                        let (size, mtime_ns) = file_mtime_ns(&src_path);
                        let target_name =
                            format!("{archive_hash}.patch_{assigned_num}{extra_suffix}");
                        planned_files.push(PlannedFile {
                            target_name,
                            source_path: src_path,
                            archive_hash: archive_hash.clone(),
                            patch_number: assigned_num,
                            mod_id: m.id.clone(),
                            mod_name: m.name.clone(),
                            size,
                            mtime_ns,
                        });
                        total_bytes += size;
                    }
                }
            }
        }
    }

    let conflicts = archive_owners
        .into_iter()
        .filter(|(_, entries)| {
            let distinct: HashSet<&str> = entries.iter().map(|e| e.mod_id.as_str()).collect();
            distinct.len() >= 2
        })
        .map(|(archive_hash, entries)| ArchiveConflict {
            archive_hash,
            entries,
        })
        .collect();

    DeployPlan {
        files: planned_files,
        conflicts,
        total_bytes,
        enabled_mod_count,
    }
}

pub fn can_hardlink(paths: &AppPaths, install_dir: Option<&Path>) -> bool {
    let Some(dir) = install_dir else {
        return false;
    };
    if !dir.exists() {
        return false;
    }
    let probe = if paths.mods_dir().exists() {
        paths.mods_dir()
    } else {
        paths.base_dir.clone()
    };
    probe.exists() && is_same_volume(&probe, dir)
}

fn push_unique_reason(reasons: &mut Vec<String>, reason: &str) {
    if !reasons.iter().any(|r| r == reason) {
        reasons.push(reason.to_string());
    }
}

/// Compute a detailed diff between the desired `DeployPlan` and what is actually deployed on disk
/// in `install_dir` + recorded in `deploy_state.json`.
///
/// Detects config changes, on-disk source edits (mtime/size), hardlink inode breaks
/// (`same_file::is_same_file`), missing game files, copy-mode destination existence & size drift
/// (O(1) metadata check without hashing multi-GB archives), mode switches, and install-dir changes.
pub fn compute_diff(
    paths: &AppPaths,
    install_dir: Option<&Path>,
    deploy_mode: &str,
    plan: &DeployPlan,
) -> DeployDiffSummary {
    let loaded_state = load_deploy_state(paths);
    let last_deployed_at = loaded_state
        .as_ref()
        .and_then(|s| (s.updated_at > 0.0).then_some(s.updated_at));

    let Some(dir) = install_dir else {
        return DeployDiffSummary {
            state: "unconfigured".to_string(),
            reasons: vec!["unconfigured".to_string()],
            last_deployed_at,
            ..Default::default()
        };
    };
    if !dir.is_dir() {
        return DeployDiffSummary {
            state: "unconfigured".to_string(),
            reasons: vec!["install_dir_missing".to_string()],
            last_deployed_at,
            ..Default::default()
        };
    }

    let desired_names: HashSet<&str> = plan.files.iter().map(|f| f.target_name.as_str()).collect();
    let canon_dir = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    let dir_prefix = canon_dir.components().next();

    let Some(prev_state) = loaded_state else {
        let legacy = collect_legacy_managed_targets(paths);
        let removed = legacy
            .iter()
            .filter(|name| {
                safety::is_safe_patch_filename(name)
                    && !desired_names.contains(name.as_str())
                    && (dir.join(name).exists() || dir.join(name).is_symlink())
            })
            .count();
        let added_or_updated = plan.files.len();
        let mut reasons = Vec::new();
        if added_or_updated > 0 || !legacy.is_empty() {
            push_unique_reason(&mut reasons, "never_deployed");
        }
        if removed > 0 {
            push_unique_reason(&mut reasons, "files_added_or_removed");
        }
        let is_dirty = added_or_updated > 0 || !legacy.is_empty();
        return DeployDiffSummary {
            state: if is_dirty { "dirty" } else { "synced" }.to_string(),
            added_or_updated,
            removed,
            disk_modified: 0,
            mode_changed: 0,
            game_dir_drifted: 0,
            reasons,
            last_deployed_at: None,
        };
    };

    let prev_canon = std::fs::canonicalize(&prev_state.install_dir)
        .unwrap_or_else(|_| PathBuf::from(&prev_state.install_dir));
    if prev_state.install_dir.is_empty() || canon_dir != prev_canon {
        return DeployDiffSummary {
            state: "dirty".to_string(),
            added_or_updated: plan.files.len(),
            removed: 0,
            disk_modified: 0,
            mode_changed: 0,
            game_dir_drifted: 0,
            reasons: vec!["install_dir_changed".to_string()],
            last_deployed_at,
        };
    }

    let mut added_or_updated = 0usize;
    let mut disk_modified = 0usize;
    let mut mode_changed = 0usize;
    let mut game_dir_drifted = 0usize;
    let mut reasons = Vec::new();

    // Align managed stale-target counting with `deploy()`: count `removed` strictly as existing
    // safe target files in `install_dir` that `deploy()` will unlink, while still marking dirty
    // if `deploy_state.json` contains extra stale keys that need reconciliation.
    let mut stale_state_keys = 0usize;
    let mut removable_files: HashSet<String> = HashSet::new();
    for name in prev_state.files.keys() {
        if !desired_names.contains(name.as_str()) {
            stale_state_keys += 1;
            if safety::is_safe_patch_filename(name) {
                let target = dir.join(name);
                if target.exists() || target.is_symlink() {
                    removable_files.insert(name.clone());
                }
            }
        }
    }
    for leg in collect_legacy_managed_targets(paths) {
        if safety::is_safe_patch_filename(&leg) && !desired_names.contains(leg.as_str()) {
            let target = dir.join(&leg);
            if target.exists() || target.is_symlink() {
                removable_files.insert(leg);
            }
        }
    }
    let removed = removable_files.len();
    if removed > 0 || stale_state_keys > 0 {
        push_unique_reason(&mut reasons, "files_added_or_removed");
    }

    let prefer_hardlink = matches!(deploy_mode, "auto" | "hardlink");

    for pf in &plan.files {
        let dst = dir.join(&pf.target_name);
        // `pf.source_path` is already canonicalized by `build_plan`, so avoid redundant `canonicalize`.
        let same_vol = same_volume_prefix(pf.source_path.components().next(), dir_prefix);
        let expected_mode = if prefer_hardlink && same_vol {
            "hardlink"
        } else {
            "copy"
        };

        let Some(prev) = prev_state.files.get(&pf.target_name) else {
            added_or_updated += 1;
            push_unique_reason(&mut reasons, "files_added_or_removed");
            continue;
        };

        let prev_matches_src = prev.source == pf.source_path.to_string_lossy()
            || std::fs::canonicalize(&prev.source)
                .map(|c| c == pf.source_path)
                .unwrap_or(false);
        if !prev_matches_src {
            added_or_updated += 1;
            push_unique_reason(&mut reasons, "files_added_or_removed");
            continue;
        }

        if prev.size != pf.size || prev.mtime_ns != pf.mtime_ns {
            disk_modified += 1;
            added_or_updated += 1;
            push_unique_reason(&mut reasons, "disk_modified");
            continue;
        }

        if !dst.is_file() {
            game_dir_drifted += 1;
            added_or_updated += 1;
            push_unique_reason(&mut reasons, "game_dir_drifted");
            continue;
        }

        // Must match the mode `deploy()` would actually produce for THIS file, so that
        // switching `auto`/`hardlink` -> `copy` (or vice versa, or crossing a volume)
        // is always reported as dirty and therefore re-synced.
        if prev.mode != expected_mode {
            mode_changed += 1;
            added_or_updated += 1;
            push_unique_reason(&mut reasons, "mode_changed");
            continue;
        }

        let linked_same = same_file::is_same_file(&pf.source_path, &dst).unwrap_or(false);
        if expected_mode == "hardlink" {
            // Source was atomically replaced with a new inode (same size/mtime) or game file
            // was overwritten with an independent copy.
            if !linked_same {
                disk_modified += 1;
                added_or_updated += 1;
                push_unique_reason(&mut reasons, "disk_modified");
            }
        } else if linked_same {
            // Copy mode requested, but dst is still hardlinked to source.
            mode_changed += 1;
            added_or_updated += 1;
            push_unique_reason(&mut reasons, "mode_changed");
        } else {
            let (dst_size, _) = file_mtime_ns(&dst);
            if dst_size != pf.size {
                game_dir_drifted += 1;
                added_or_updated += 1;
                push_unique_reason(&mut reasons, "game_dir_drifted");
            }
        }
    }

    let is_dirty = added_or_updated > 0
        || removed > 0
        || stale_state_keys > 0
        || disk_modified > 0
        || mode_changed > 0
        || game_dir_drifted > 0;

    DeployDiffSummary {
        state: if is_dirty { "dirty" } else { "synced" }.to_string(),
        added_or_updated,
        removed,
        disk_modified,
        mode_changed,
        game_dir_drifted,
        reasons,
        last_deployed_at,
    }
}

pub fn is_dirty(
    paths: &AppPaths,
    install_dir: Option<&Path>,
    deploy_mode: &str,
    plan: &DeployPlan,
) -> bool {
    compute_diff(paths, install_dir, deploy_mode, plan).state == "dirty"
}

pub fn deploy(
    paths: &AppPaths,
    install_dir: &Path,
    deploy_mode: &str,
) -> Result<DeployResult, String> {
    let t0 = Instant::now();
    if !install_dir.is_dir() {
        return Err(format!("游戏 data 目录不存在：{}", install_dir.display()));
    }

    let plan = build_plan(paths, None);
    let desired_names: HashSet<&str> = plan.files.iter().map(|f| f.target_name.as_str()).collect();

    let loaded_state = load_deploy_state(paths);
    let has_state = loaded_state.is_some();
    let prev_state = loaded_state.unwrap_or_default();

    // Stale-file cleanup is only safe against the directory the previous deploy actually
    // wrote into: a stale `patch_0` recorded for game dir A must never be deleted from a
    // freshly selected game dir B (those files were never ours).
    let canon_install = std::fs::canonicalize(install_dir).unwrap_or_else(|_| install_dir.to_path_buf());
    let prev_canon_install = std::fs::canonicalize(&prev_state.install_dir)
        .unwrap_or_else(|_| PathBuf::from(&prev_state.install_dir));
    let same_install_dir = !prev_state.install_dir.is_empty() && canon_install == prev_canon_install;

    let mut prev_managed: HashSet<String> = if same_install_dir {
        prev_state.files.keys().cloned().collect()
    } else {
        HashSet::new()
    };
    // Legacy `mods/mod_name.json` + `mods/mod_list.json` are the pre-`deploy_state.json`
    // manifest format and are not tied to a directory. They stay in scope for backward
    // compatibility, but only when there is no deploy_state pointing at a *different* dir.
    if same_install_dir || !has_state {
        prev_managed.extend(collect_legacy_managed_targets(paths));
    }

    let mut removed_count = 0usize;
    for old_name in prev_managed {
        if !safety::is_safe_patch_filename(&old_name) {
            continue;
        }
        if !desired_names.contains(old_name.as_str()) {
            let target = install_dir.join(&old_name);
            if target.exists() || target.is_symlink() {
                let _ = std::fs::remove_file(&target);
                removed_count += 1;
            }
        }
    }

    let mut linked_count = 0usize;
    let mut copied_count = 0usize;
    let mut kept_count = 0usize;
    let mut upgraded_count = 0usize;
    let mut written_bytes = 0u64;
    let mut used_modes: HashSet<&str> = HashSet::new();

    // Seed the new state with the entries we just left in place so a later hard failure
    // can still persist an accurate manifest (files already written are never orphaned).
    let mut new_state_files: HashMap<String, DeployStateEntry> = HashMap::new();
    if same_install_dir {
        for (name, entry) in &prev_state.files {
            if desired_names.contains(name.as_str()) {
                new_state_files.insert(name.clone(), entry.clone());
            }
        }
    }

    let install_prefix = canon_install.components().next();
    let prefer_hardlink = matches!(deploy_mode, "auto" | "hardlink");

    for pf in &plan.files {
        let dst = install_dir.join(&pf.target_name);
        let expected_mode = if prefer_hardlink
            && same_volume_prefix(pf.source_path.components().next(), install_prefix)
        {
            "hardlink"
        } else {
            "copy"
        };
        // Drop any seeded (previous-deploy) entry for this target: it is rewritten below only
        // once the file is actually in place, so a mid-loop failure leaves an exact manifest.
        new_state_files.remove(&pf.target_name);

        let mode_for_file = if expected_mode == "hardlink" {
            let already_linked =
                dst.exists() && same_file::is_same_file(&pf.source_path, &dst).unwrap_or(false);
            if already_linked {
                kept_count += 1;
            } else {
                let was_copy = dst.is_file() && {
                    let (dst_size, dst_mtime) = file_mtime_ns(&dst);
                    dst_size == pf.size && (dst_mtime - pf.mtime_ns).abs() < 10_000_000
                };
                if dst.exists() || dst.is_symlink() {
                    if let Err(e) = std::fs::remove_file(&dst) {
                        let _ = save_deploy_state(paths, install_dir, new_state_files);
                        return Err(format!("清理旧文件失败 ({}): {e}", dst.display()));
                    }
                }
                if let Err(e) = std::fs::hard_link(&pf.source_path, &dst) {
                    // Persist everything written so far BEFORE bailing out.
                    let _ = save_deploy_state(paths, install_dir, new_state_files);
                    return Err(format!(
                        "创建硬链接失败 ({} -> {}): {e}",
                        pf.source_path.display(),
                        dst.display()
                    ));
                }
                if was_copy {
                    upgraded_count += 1;
                } else {
                    linked_count += 1;
                }
            }
            "hardlink"
        } else {
            let already_valid = dst.is_file()
                && prev_state
                    .files
                    .get(&pf.target_name)
                    .map(|p| {
                        let (dst_size, _) = file_mtime_ns(&dst);
                        let src_matches = p.source == pf.source_path.to_string_lossy()
                            || std::fs::canonicalize(&p.source)
                                .map(|c| c == pf.source_path)
                                .unwrap_or(false);
                        p.size == pf.size
                            && p.mtime_ns == pf.mtime_ns
                            && dst_size == pf.size
                            && src_matches
                            && p.mode == "copy"
                    })
                    .unwrap_or(false)
                // A leftover hardlink must be replaced by an independent physical copy.
                && !same_file::is_same_file(&pf.source_path, &dst).unwrap_or(false);
            if already_valid {
                kept_count += 1;
            } else {
                if dst.exists() || dst.is_symlink() {
                    if let Err(e) = std::fs::remove_file(&dst) {
                        let _ = save_deploy_state(paths, install_dir, new_state_files);
                        return Err(format!("清理旧文件失败 ({}): {e}", dst.display()));
                    }
                }
                if let Err(e) = std::fs::copy(&pf.source_path, &dst) {
                    let _ = save_deploy_state(paths, install_dir, new_state_files);
                    return Err(format!(
                        "复制文件失败 ({} -> {}): {e}",
                        pf.source_path.display(),
                        dst.display()
                    ));
                }
                copied_count += 1;
                written_bytes += pf.size;
            }
            "copy"
        };

        used_modes.insert(mode_for_file);
        new_state_files.insert(
            pf.target_name.clone(),
            DeployStateEntry {
                source: pf.source_path.to_string_lossy().to_string(),
                mod_id: pf.mod_id.clone(),
                archive_hash: pf.archive_hash.clone(),
                patch_number: pf.patch_number,
                size: pf.size,
                mtime_ns: pf.mtime_ns,
                mode: mode_for_file.to_string(),
            },
        );
    }

    save_deploy_state(paths, install_dir, new_state_files)?;
    save_legacy_manifests(paths, &plan)?;

    let mode_used = if used_modes.is_empty() {
        if can_hardlink(paths, Some(install_dir)) {
            "hardlink".to_string()
        } else {
            "copy".to_string()
        }
    } else if used_modes.len() == 1 {
        used_modes.into_iter().next().unwrap().to_string()
    } else {
        "mixed".to_string()
    };

    Ok(DeployResult {
        total_files: plan.files.len(),
        linked_count,
        copied_count,
        kept_count,
        upgraded_count,
        removed_count,
        total_bytes: plan.total_bytes,
        written_bytes,
        mode_used,
        elapsed_ms: t0.elapsed().as_secs_f64() * 1000.0,
        conflicts: plan.conflicts,
    })
}

pub fn purge_all(paths: &AppPaths, install_dir: &Path) -> Result<PurgeResult, String> {
    let t0 = Instant::now();
    let safe_dir = safety::validate_game_data_dir(install_dir)?;
    let mut removed = 0usize;
    let rd = std::fs::read_dir(&safe_dir).map_err(|e| e.to_string())?;
    for entry in rd.flatten() {
        let p = entry.path();
        if p.is_file() {
            let name = entry.file_name().to_string_lossy().to_string();
            if safety::is_safe_patch_filename(&name) && std::fs::remove_file(&p).is_ok() {
                removed += 1;
            }
        }
    }
    let _ = std::fs::remove_file(paths.deploy_state_file());
    let _ = std::fs::remove_file(paths.legacy_mod_name_file());
    let _ = std::fs::remove_file(paths.legacy_mod_list_file());

    Ok(PurgeResult {
        removed_count: removed,
        elapsed_ms: t0.elapsed().as_secs_f64() * 1000.0,
    })
}

fn load_deploy_state(paths: &AppPaths) -> Option<DeployStateFile> {
    let raw = std::fs::read_to_string(paths.deploy_state_file()).ok()?;
    serde_json::from_str(&raw).ok()
}

fn save_deploy_state(
    paths: &AppPaths,
    install_dir: &Path,
    files: HashMap<String, DeployStateEntry>,
) -> Result<(), String> {
    std::fs::create_dir_all(&paths.base_dir).map_err(|e| e.to_string())?;
    let canon = std::fs::canonicalize(install_dir).unwrap_or_else(|_| install_dir.to_path_buf());
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0);
    let state = DeployStateFile {
        version: 1,
        install_dir: canon.to_string_lossy().to_string(),
        updated_at: now,
        files,
    };
    let text = serde_json::to_string_pretty(&state).map_err(|e| e.to_string())?;
    store::atomic_write_text(&paths.deploy_state_file(), &text)
}

fn collect_legacy_managed_targets(paths: &AppPaths) -> HashSet<String> {
    let mut out = HashSet::new();
    let Ok(names_raw) = std::fs::read_to_string(paths.legacy_mod_name_file()) else {
        return out;
    };
    let Ok(nums_raw) = std::fs::read_to_string(paths.legacy_mod_list_file()) else {
        return out;
    };
    let Ok(names) = serde_json::from_str::<HashMap<String, String>>(&names_raw) else {
        return out;
    };
    let Ok(nums) = serde_json::from_str::<HashMap<String, usize>>(&nums_raw) else {
        return out;
    };
    for (k, archive) in names {
        if let Some(num) = nums.get(&k) {
            for suf in COMPANION_SUFFIXES {
                let candidate = format!("{archive}.patch_{num}{suf}");
                if safety::is_safe_patch_filename(&candidate) {
                    out.insert(candidate);
                }
            }
        }
    }
    out
}

fn save_legacy_manifests(paths: &AppPaths, plan: &DeployPlan) -> Result<(), String> {
    std::fs::create_dir_all(paths.mods_dir()).map_err(|e| e.to_string())?;
    let mut names: BTreeMap<String, String> = BTreeMap::new();
    let mut nums: BTreeMap<String, usize> = BTreeMap::new();
    for (i, pf) in plan.files.iter().enumerate() {
        let key = (i + 1).to_string();
        names.insert(key.clone(), pf.archive_hash.clone());
        nums.insert(key, pf.patch_number);
    }
    store::atomic_write_text(
        &paths.legacy_mod_name_file(),
        &serde_json::to_string_pretty(&names).map_err(|e| e.to_string())?,
    )?;
    store::atomic_write_text(
        &paths.legacy_mod_list_file(),
        &serde_json::to_string_pretty(&nums).map_err(|e| e.to_string())?,
    )?;
    Ok(())
}

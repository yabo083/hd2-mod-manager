use std::collections::HashMap;
use std::fs::File;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::{Deserialize, Serialize};
use sha1::{Digest, Sha1};
use uuid::Uuid;
use walkdir::WalkDir;

use crate::core::models::{ImportResult, ModMeta, OptionChoice, OptionGroup};
use crate::core::options;
use crate::core::paths::AppPaths;
use crate::core::repository::{self, sanitize_name};
use crate::core::safety;

const IMAGE_EXTS: [&str; 6] = ["png", "jpg", "jpeg", "webp", "gif", "bmp"];
pub const MAX_ARCHIVE_ENTRIES: usize = 4_096;
pub const MAX_ARCHIVE_FILE_BYTES: u64 = 2 * 1024 * 1024 * 1024;
pub const MAX_ARCHIVE_TOTAL_BYTES: u64 = 4 * 1024 * 1024 * 1024;
const MAX_MANIFEST_INSPECT_BYTES: u64 = 512 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DuplicateImportAction {
    /// Overwrite an existing same-name Mod transactionally (preserving order/enabled/group/options).
    Overwrite,
    /// Keep both Mods by creating a new suffixed ID (`Name_2`, etc.).
    KeepBoth,
    /// Abort with a conflict error (`CONFLICT_DUPLICATE:`) if any existing Mod collides by GUID or name.
    Fail,
}

impl DuplicateImportAction {
    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "overwrite" => Self::Overwrite,
            "fail" => Self::Fail,
            _ => Self::KeepBoth,
        }
    }
}

/// Prefix used when `DuplicateImportAction::Fail` rejects an incoming Mod collision so callers
/// (CLI / MCP) can map it reliably to exit code 4 (`CONFLICT`).
pub const DUPLICATE_CONFLICT_PREFIX: &str = "CONFLICT_DUPLICATE:";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImportConflictItem {
    pub source_path: String,
    pub incoming_name: String,
    pub existing_mod_id: String,
    pub existing_mod_name: String,
    pub existing_category: String,
    pub existing_bytes: u64,
}

struct TempDirGuard {
    path: Option<PathBuf>,
}

impl TempDirGuard {
    fn new(path: PathBuf) -> Self {
        Self { path: Some(path) }
    }

    fn path(&self) -> &Path {
        self.path.as_deref().expect("TempDirGuard already disarmed")
    }

    fn disarm(&mut self) {
        self.path = None;
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        if let Some(ref p) = self.path {
            let _ = std::fs::remove_dir_all(p);
        }
    }
}

struct SwapRollbackGuard {
    target: PathBuf,
    backup: PathBuf,
    had_original: bool,
    committed: bool,
}

impl SwapRollbackGuard {
    fn begin(target: PathBuf, backup: PathBuf) -> Result<Self, String> {
        let had_original = if target.exists() {
            std::fs::rename(&target, &backup).map_err(|e| e.to_string())?;
            true
        } else {
            false
        };
        Ok(Self {
            target,
            backup,
            had_original,
            committed: false,
        })
    }

    fn commit(mut self) {
        self.committed = true;
        if self.had_original {
            let _ = std::fs::remove_dir_all(&self.backup);
        }
    }
}

impl Drop for SwapRollbackGuard {
    fn drop(&mut self) {
        if !self.committed {
            let _ = std::fs::remove_dir_all(&self.target);
            if self.had_original && self.backup.exists() {
                let _ = std::fs::rename(&self.backup, &self.target);
            }
        }
    }
}

fn sweep_stale_backups(mod_dir: &Path) {
    let Ok(rd) = std::fs::read_dir(mod_dir) else {
        return;
    };
    for entry in rd.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with("payloads.bak.") || name.starts_with("images.bak.") {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

fn slug_id(name: &str, salt: &str) -> String {
    let safe: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect();
    let safe = safe.trim_matches('_');
    let mut h = Sha1::new();
    h.update(format!("{name}:{salt}").as_bytes());
    let digest = hex::encode(h.finalize());
    let short = &digest[..8];
    if safe.is_empty() {
        format!("opt_{short}")
    } else {
        format!("{safe}_{short}")
    }
}

fn is_patch_filename(name: &str) -> bool {
    safety::is_safe_patch_filename(name)
}

fn copy_bounded<R: Read + ?Sized>(
    reader: &mut R,
    outpath: &Path,
    total_extracted: &mut u64,
    max_file_bytes: u64,
    max_total_bytes: u64,
) -> Result<(), String> {
    let remaining_total = max_total_bytes.saturating_sub(*total_extracted);
    let cap = max_file_bytes.min(remaining_total);
    let mut outfile = File::create(outpath).map_err(|e| e.to_string())?;
    let copied = io::copy(&mut reader.take(cap.saturating_add(1)), &mut outfile)
        .map_err(|e| e.to_string())?;
    if copied > cap {
        drop(outfile);
        let _ = std::fs::remove_file(outpath);
        return Err("安全拦截：压缩包解压体积超出安全上限（疑似压缩炸弹）".to_string());
    }
    *total_extracted = total_extracted.saturating_add(copied);
    Ok(())
}

pub fn import_mod(
    paths: &AppPaths,
    source_path: &Path,
    category: &str,
) -> Result<ImportResult, String> {
    import_mod_with_options(
        paths,
        source_path,
        category,
        DuplicateImportAction::KeepBoth,
        None,
    )
}

pub fn import_mod_with_options(
    paths: &AppPaths,
    source_path: &Path,
    category: &str,
    on_duplicate: DuplicateImportAction,
    name_hint: Option<&str>,
) -> Result<ImportResult, String> {
    import_mod_with_limits_and_options(
        paths,
        source_path,
        category,
        MAX_ARCHIVE_ENTRIES,
        MAX_ARCHIVE_FILE_BYTES,
        MAX_ARCHIVE_TOTAL_BYTES,
        on_duplicate,
        name_hint,
    )
}

/// Fast read-only pre-flight check that inspects incoming folders and `.zip` manifests without
/// extracting large `.patch_*` payloads, returning Mods that would collide by name (without
/// matching GUID) against locally installed Mods.
pub fn inspect_import_conflicts(
    paths: &AppPaths,
    source_paths: &[PathBuf],
) -> Vec<ImportConflictItem> {
    inspect_import_conflicts_with_options(paths, source_paths, None, false)
}

/// Extended conflict inspector supporting explicit `name_hint` override and optional
/// `include_guid_matches` (used by `--on-duplicate fail` dry-run checks).
pub fn inspect_import_conflicts_with_options(
    paths: &AppPaths,
    source_paths: &[PathBuf],
    name_hint: Option<&str>,
    include_guid_matches: bool,
) -> Vec<ImportConflictItem> {
    let mut conflicts = Vec::new();
    for sp in source_paths {
        if !sp.exists() {
            continue;
        }
        let fallback_name = sp
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default();
        if fallback_name.trim().is_empty() && name_hint.is_none() {
            continue;
        }

        let (is_bundle, manifest_val) = peek_source_manifest(sp);
        if is_bundle {
            continue;
        }

        let (guid, mut incoming_name, _, _, _, _) =
            parse_manifest_meta(manifest_val.as_ref(), &fallback_name);
        if let Some(hint) = name_hint.map(str::trim).filter(|s| !s.is_empty()) {
            incoming_name = hint.to_string();
        }

        if !guid.is_empty() {
            if let Some(existing) = repository::find_by_guid(paths, &guid) {
                if include_guid_matches {
                    conflicts.push(ImportConflictItem {
                        source_path: sp.to_string_lossy().to_string(),
                        incoming_name,
                        existing_mod_id: existing.id,
                        existing_mod_name: existing.name,
                        existing_category: existing.category,
                        existing_bytes: existing.total_bytes,
                    });
                }
                continue;
            }
        }

        if let Some(existing) = repository::find_by_name(paths, &incoming_name) {
            conflicts.push(ImportConflictItem {
                source_path: sp.to_string_lossy().to_string(),
                incoming_name,
                existing_mod_id: existing.id,
                existing_mod_name: existing.name,
                existing_category: existing.category,
                existing_bytes: existing.total_bytes,
            });
        }
    }
    conflicts
}

/// Fast read-only probe returning `true` if `source` is an HD2MM batch bundle (`hd2mm_bundle.json`).
pub fn is_bundle_source(source: &Path) -> bool {
    peek_source_manifest(source).0
}

/// Peek `manifest.json` (and detect `hd2mm_bundle.json`) from a folder or `.zip` without
/// extracting payload files. Returns `(is_bundle, manifest_json)`.
fn peek_source_manifest(source: &Path) -> (bool, Option<serde_json::Value>) {
    if source.is_dir() {
        let root = unwrap_single_folder(source);
        if root.join(crate::core::exporter::BUNDLE_MANIFEST_FILE).is_file() {
            return (true, None);
        }
        return (false, load_manifest(&root));
    }

    let ext = source
        .extension()
        .map(|s| s.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    if ext != "zip" {
        return (false, None);
    }

    let Ok(file) = File::open(source) else {
        return (false, None);
    };
    let Ok(mut archive) = zip::ZipArchive::new(file) else {
        return (false, None);
    };

    let mut best_manifest_idx: Option<(usize, usize)> = None; // (depth, entry_index)
    for i in 0..archive.len().min(MAX_ARCHIVE_ENTRIES) {
        let Ok(entry) = archive.by_index(i) else {
            continue;
        };
        if entry.is_dir() {
            continue;
        }
        let norm = entry.name().replace('\\', "/");
        let trimmed = norm.trim_matches('/');
        if trimmed.starts_with("__MACOSX/") {
            continue;
        }
        let parts: Vec<&str> = trimmed.split('/').filter(|s| !s.is_empty()).collect();
        let Some(fname) = parts.last() else {
            continue;
        };
        if fname.eq_ignore_ascii_case(crate::core::exporter::BUNDLE_MANIFEST_FILE)
            && parts.len() <= 2
        {
            return (true, None);
        }
        if fname.eq_ignore_ascii_case("manifest.json") && parts.len() <= 5 {
            let depth = parts.len();
            if best_manifest_idx.map(|(d, _)| depth < d).unwrap_or(true) {
                best_manifest_idx = Some((depth, i));
            }
        }
    }

    let Some((_, idx)) = best_manifest_idx else {
        return (false, None);
    };
    let Ok(entry) = archive.by_index(idx) else {
        return (false, None);
    };
    if entry.size() > MAX_MANIFEST_INSPECT_BYTES {
        return (false, None);
    }
    let mut raw = Vec::new();
    if entry
        .take(MAX_MANIFEST_INSPECT_BYTES + 1)
        .read_to_end(&mut raw)
        .is_err()
        || raw.len() as u64 > MAX_MANIFEST_INSPECT_BYTES
    {
        return (false, None);
    }
    let Ok(text) = String::from_utf8(raw) else {
        return (false, None);
    };
    let parsed = serde_json::from_str::<serde_json::Value>(text.trim_start_matches('\u{feff}')).ok();
    (false, parsed)
}

/// Import either a standard single Mod archive/folder OR an HD2MM batch bundle archive/folder
/// containing `hd2mm_bundle.json` (importing every listed Mod subfolder in one shot).
pub fn import_mods_or_bundle(
    paths: &AppPaths,
    source_path: &Path,
    category: &str,
) -> Result<Vec<ImportResult>, String> {
    import_mods_or_bundle_with_policy(
        paths,
        source_path,
        category,
        DuplicateImportAction::KeepBoth,
    )
}

pub fn import_mods_or_bundle_with_policy(
    paths: &AppPaths,
    source_path: &Path,
    category: &str,
    on_duplicate: DuplicateImportAction,
) -> Result<Vec<ImportResult>, String> {
    import_mods_or_bundle_with_exclusions(paths, source_path, category, on_duplicate, None)
}

pub fn import_mods_or_bundle_with_exclusions(
    paths: &AppPaths,
    source_path: &Path,
    category: &str,
    on_duplicate: DuplicateImportAction,
    exclude_overwrite_ids: Option<&std::collections::HashSet<String>>,
) -> Result<Vec<ImportResult>, String> {
    if !source_path.exists() {
        return Err(format!("导入源不存在：{}", source_path.display()));
    }
    paths.ensure_runtime_dirs().map_err(|e| e.to_string())?;

    let (work_raw, _extract_guard) = prepare_source(
        paths,
        source_path,
        MAX_ARCHIVE_ENTRIES,
        MAX_ARCHIVE_FILE_BYTES,
        MAX_ARCHIVE_TOTAL_BYTES,
    )?;
    let work_root = unwrap_single_folder(&work_raw);
    let bundle_path = work_root.join(crate::core::exporter::BUNDLE_MANIFEST_FILE);

    if bundle_path.is_file() {
        const MAX_BUNDLE_MANIFEST_BYTES: u64 = 4 * 1024 * 1024;
        const MAX_BUNDLE_MODS: usize = 256;

        let mut f = File::open(&bundle_path)
            .map_err(|e| format!("读取合集清单失败：{e}"))?;
        let mut raw_bytes = Vec::new();
        f.by_ref()
            .take(MAX_BUNDLE_MANIFEST_BYTES + 1)
            .read_to_end(&mut raw_bytes)
            .map_err(|e| format!("读取合集清单失败：{e}"))?;
        if raw_bytes.len() as u64 > MAX_BUNDLE_MANIFEST_BYTES {
            return Err("安全拦截：合集清单体积超出安全上限（4 MB）".to_string());
        }
        let raw = String::from_utf8(raw_bytes)
            .map_err(|e| format!("合集清单不是有效 UTF-8：{e}"))?;
        let bundle: crate::core::exporter::BundleManifest =
            serde_json::from_str(raw.trim_start_matches('\u{feff}'))
                .map_err(|e| format!("解析合集清单失败：{e}"))?;
        if bundle.format != "hd2mm_bundle" || bundle.version != 1 || bundle.mods.is_empty() {
            return Err("无效或不受支持的 HD2MM 合集压缩包清单".to_string());
        }
        if bundle.mods.len() > MAX_BUNDLE_MODS {
            return Err(format!(
                "安全拦截：合集内 Mod 数量 ({}) 超过安全上限 ({MAX_BUNDLE_MODS})",
                bundle.mods.len()
            ));
        }

        let mut seen_folders: std::collections::HashSet<PathBuf> = std::collections::HashSet::new();
        let mut results = Vec::with_capacity(bundle.mods.len());
        for entry in &bundle.mods {
            let safe_folder = safety::safe_rel_path(&entry.folder)?;
            let mod_src = safety::resolve_within(&work_root, &safe_folder.to_string_lossy())?;
            if !mod_src.is_dir() {
                return Err(format!("合集内缺少 Mod 目录：{}", entry.folder));
            }
            if !seen_folders.insert(mod_src.clone()) {
                return Err(format!("安全拦截：合集清单包含重复引用的目录：{}", entry.folder));
            }
            let cat = if !category.is_empty() {
                category
            } else {
                entry.category.as_str()
            };
            results.push(import_mod_from_extracted(
                paths,
                &mod_src,
                &mod_src,
                cat,
                on_duplicate,
                None,
                exclude_overwrite_ids,
                None,
            )?);
        }
        return Ok(results);
    }

    // Standard single Mod (reuse already-extracted `work_root` when archive, or `source_path`
    // for original fallback filename stem).
    Ok(vec![import_mod_from_extracted(
        paths,
        source_path,
        &work_root,
        category,
        on_duplicate,
        None,
        exclude_overwrite_ids,
        None,
    )?])
}

/// Transactionally replace an existing installed Mod (`mod_id`) in place from a local archive
/// (`.zip`/`.7z`/`.rar`) or unpacked Mod folder, regardless of filename or version-string changes.
///
/// Preserves the target Mod's `id`, display `name`, `order`, `enabled`, `category`/group, lock
/// membership, `local_source`, selected option choices, and fallback metadata/cover images.
/// Automatically rolls back on extraction/validation/swap failure without damaging the existing Mod.
pub fn replace_mod_in_place(
    paths: &AppPaths,
    mod_id: &str,
    source_path: &Path,
) -> Result<ImportResult, String> {
    let valid_id = safety::validate_mod_id(mod_id)?;
    if repository::get_mod(paths, valid_id).is_none() {
        return Err(format!("未找到要替换的目标 Mod：{valid_id}"));
    }
    if !source_path.exists() {
        return Err(format!("替换源不存在：{}", source_path.display()));
    }
    if std::fs::symlink_metadata(source_path)
        .map(|m| m.file_type().is_symlink())
        .unwrap_or(false)
    {
        return Err("安全拦截：不支持使用符号链接作为替换源".to_string());
    }
    paths.ensure_runtime_dirs().map_err(|e| e.to_string())?;

    let (work_raw, _extract_guard) = prepare_source(
        paths,
        source_path,
        MAX_ARCHIVE_ENTRIES,
        MAX_ARCHIVE_FILE_BYTES,
        MAX_ARCHIVE_TOTAL_BYTES,
    )?;
    let work_root = unwrap_single_folder(&work_raw);
    if work_root
        .join(crate::core::exporter::BUNDLE_MANIFEST_FILE)
        .is_file()
    {
        return Err("合集压缩包（hd2mm_bundle.json）无法用于替换单个 Mod，请使用常规导入".to_string());
    }

    import_mod_from_extracted(
        paths,
        source_path,
        &work_root,
        "",
        DuplicateImportAction::Overwrite,
        None,
        None,
        Some(valid_id),
    )
}

#[allow(clippy::too_many_arguments)]
fn import_mod_from_extracted(
    paths: &AppPaths,
    source_path: &Path,
    work_root: &Path,
    category: &str,
    on_duplicate: DuplicateImportAction,
    name_hint: Option<&str>,
    exclude_overwrite_ids: Option<&std::collections::HashSet<String>>,
    explicit_target_id: Option<&str>,
) -> Result<ImportResult, String> {
    let manifest_val = load_manifest(work_root);
    let fallback_name = name_hint
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| {
            source_path
                .file_stem()
                .map(|s| s.to_string_lossy().to_string())
        })
        .unwrap_or_else(|| "未命名Mod".to_string());

    let (mut guid, mut raw_name, mut author, mut description, mut link, manifest_icon) =
        parse_manifest_meta(manifest_val.as_ref(), &fallback_name);

    // Explicit `name_hint` overrides both fallback filename and manifest `Name` when provided.
    if explicit_target_id.is_none() {
        if let Some(override_name) = name_hint.map(str::trim).filter(|s| !s.is_empty()) {
            raw_name = override_name.to_string();
        }
    }

    // Enforce `DuplicateImportAction::Fail` directly during resolution (covers GUID collisions,
    // display-name collisions, and every Mod inside a bundle).
    if explicit_target_id.is_none() && on_duplicate == DuplicateImportAction::Fail {
        if !guid.is_empty() {
            if let Some(ex) = repository::find_by_guid(paths, &guid) {
                return Err(format!(
                    "{DUPLICATE_CONFLICT_PREFIX} 已存在相同 GUID 的 Mod「{}」({})",
                    ex.name, ex.id
                ));
            }
        }
        if let Some(ex) = repository::find_by_name(paths, &raw_name) {
            return Err(format!(
                "{DUPLICATE_CONFLICT_PREFIX} 已存在同名 Mod「{}」({})",
                ex.name, ex.id
            ));
        }
    }

    let existing = if let Some(target_id) = explicit_target_id {
        let ex = repository::get_mod(paths, target_id)
            .ok_or_else(|| format!("未找到要替换的目标 Mod：{target_id}"))?;
        // Explicit in-place replacement preserves the installed Mod's display name so versioned
        // filenames like `IAS 2.3.2 引导包.zip` do not unexpectedly rename the Mod entry.
        raw_name = ex.name.clone();
        Some(ex)
    } else if !guid.is_empty() {
        repository::find_by_guid(paths, &guid)
    } else {
        None
    }
    .or_else(|| {
        if explicit_target_id.is_none() && on_duplicate == DuplicateImportAction::Overwrite {
            repository::find_by_name(paths, &raw_name).filter(|m| {
                // Never let two identically-named files in the SAME batch silently overwrite each other
                exclude_overwrite_ids
                    .map(|ex| !ex.contains(&m.id))
                    .unwrap_or(true)
            })
        } else {
            None
        }
    });

    let (
        mod_id,
        mod_dir,
        old_groups,
        old_preview,
        old_local_source,
        updated_existing,
        order,
        enabled,
        final_category,
    ) = if let Some(ex) = existing {
        let valid_id = safety::validate_mod_id(&ex.id)?.to_string();
        let dir = safety::resolve_within(&paths.mods_dir(), &valid_id)?;
        let og = options::load_groups(paths, &valid_id);
        let cat = if !category.is_empty() {
            category.to_string()
        } else {
            ex.category.clone()
        };
        // Preserve existing metadata fields when the replacement archive omits them
        // (e.g. overwriting a manifest-less `.patch_0` pack preserves user-edited author/link/desc).
        if guid.is_empty() {
            guid = ex.guid.clone();
        }
        if author.is_empty() {
            author = ex.author.clone();
        }
        if description.is_empty() {
            description = ex.description.clone();
        }
        if link.is_empty() {
            link = ex.link.clone();
        }
        (
            valid_id,
            dir,
            og,
            ex.preview.clone(),
            ex.local_source.clone(),
            true,
            ex.order,
            ex.enabled,
            cat,
        )
    } else {
        let id = unique_mod_id(paths, &sanitize_name(&raw_name));
        safety::validate_mod_id(&id)?;
        let dir = paths.mods_dir().join(&id);
        let max_order = repository::list_mods(paths)
            .iter()
            .map(|m| m.order)
            .max()
            .unwrap_or(-1);
        (
            id,
            dir,
            Vec::new(),
            None,
            None,
            false,
            max_order + 1,
            false,
            category.to_string(),
        )
    };

    let stage_path = paths
        .temp_dir()
        .join(format!("stage_{}", Uuid::new_v4().simple()));
    std::fs::create_dir_all(&stage_path).map_err(|e| e.to_string())?;
    let mut stage_guard = TempDirGuard::new(stage_path.clone());

    let mut groups = if let Some(ref mv) = manifest_val {
        let parsed = parse_manifest_options(mv);
        if !parsed.is_empty() {
            let mut gs = Vec::new();
            for (g, mappings) in parsed {
                for (cid, rel_inc) in mappings {
                    let safe_rel = safety::safe_rel_path(&rel_inc)?;
                    let raw_cand = work_root.join(&safe_rel);
                    if raw_cand.exists() || std::fs::symlink_metadata(&raw_cand).is_ok() {
                        let src_inc = safety::resolve_within(work_root, &rel_inc)?;
                        let dst_inc = stage_path.join("payloads").join(&cid);
                        copy_payload(&src_inc, &dst_inc)?;
                    }
                }
                gs.push(g);
            }
            gs
        } else {
            import_as_default_option(&stage_path, work_root)?
        }
    } else {
        let opt_dirs = find_option_directories(work_root);
        if opt_dirs.len() >= 2 {
            import_directory_options(&stage_path, &opt_dirs)?
        } else {
            import_as_default_option(&stage_path, work_root)?
        }
    };

    if !contains_patch_files(&stage_path.join("payloads")) {
        if let Some(sample) = find_external_tool_sample(work_root) {
            return Err(format!(
                "未检测到 Helldivers 2 补丁文件（*.patch_*）。检测到外部工具/插件文件（{sample}），此类独立程序需手动下载解压运行，无法作为补丁 Mod 导入。"
            ));
        }
        return Err(
            "未检测到任何有效的 Helldivers 2 补丁文件（*.patch_*），已取消入库以避免生成空壳目录。"
                .to_string(),
        );
    }

    if !old_groups.is_empty() {
        restore_option_selection(&mut groups, &old_groups);
    }
    copy_option_images(&stage_path, work_root, &mut groups);
    let mut preview_rel = copy_preview(&stage_path, work_root, &manifest_icon);
    let stage_imgs = stage_path.join("images");
    let preserve_existing_images = updated_existing && !stage_imgs.exists();
    if preserve_existing_images && preview_rel.is_none() {
        preview_rel = old_preview;
    }
    let opt_count = options::count_choices(&groups);

    let meta = ModMeta {
        id: mod_id.clone(),
        guid,
        name: raw_name,
        author,
        link,
        order,
        enabled,
        description,
        category: final_category,
        preview: preview_rel,
        mod_dir: mod_dir.to_string_lossy().to_string(),
        preview_abs: None,
        payload_mtime: 0.0,
        total_bytes: 0,
        is_locked: false,
        conflict_count: 0,
        option_count: opt_count,
        local_source: old_local_source,
        local_source_status: None,
    };

    if !updated_existing && !mod_dir.exists() {
        let mut fresh_dir_guard = TempDirGuard::new(mod_dir.clone());
        if std::fs::rename(&stage_path, &mod_dir).is_ok() {
            stage_guard.disarm();
        } else {
            std::fs::create_dir_all(&mod_dir).map_err(|e| e.to_string())?;
            copy_dir_tree(&stage_path, &mod_dir)?;
        }
        options::save_groups(paths, &mod_id, &groups)?;
        repository::save_meta(&meta)?;
        fresh_dir_guard.disarm();
    } else {
        std::fs::create_dir_all(&mod_dir).map_err(|e| e.to_string())?;
        sweep_stale_backups(&mod_dir);

        let swap_token = Uuid::new_v4().simple().to_string();
        let payloads_guard = SwapRollbackGuard::begin(
            mod_dir.join("payloads"),
            mod_dir.join(format!("payloads.bak.{swap_token}")),
        )?;
        // Only swap/replace `images/` when the incoming archive actually shipped replacement images;
        // otherwise preserve the existing cover & option thumbnails intact!
        let images_guard = if preserve_existing_images {
            None
        } else {
            Some(SwapRollbackGuard::begin(
                mod_dir.join("images"),
                mod_dir.join(format!("images.bak.{swap_token}")),
            )?)
        };

        let new_payloads = stage_path.join("payloads");
        if new_payloads.exists()
            && std::fs::rename(&new_payloads, mod_dir.join("payloads")).is_err()
        {
            copy_dir_tree(&new_payloads, &mod_dir.join("payloads"))?;
        }
        if !preserve_existing_images
            && stage_imgs.exists()
            && std::fs::rename(&stage_imgs, mod_dir.join("images")).is_err()
        {
            copy_dir_tree(&stage_imgs, &mod_dir.join("images"))?;
        }

        options::save_groups(paths, &mod_id, &groups)?;
        repository::save_meta(&meta)?;

        payloads_guard.commit();
        if let Some(ig) = images_guard {
            ig.commit();
        }
    }

    Ok(ImportResult {
        mod_id,
        mod_name: meta.name,
        updated_existing,
        option_count: opt_count,
    })
}

pub fn import_mod_with_limits(
    paths: &AppPaths,
    source_path: &Path,
    category: &str,
    max_entries: usize,
    max_file_bytes: u64,
    max_total_bytes: u64,
) -> Result<ImportResult, String> {
    import_mod_with_limits_and_options(
        paths,
        source_path,
        category,
        max_entries,
        max_file_bytes,
        max_total_bytes,
        DuplicateImportAction::KeepBoth,
        None,
    )
}

#[allow(clippy::too_many_arguments)]
fn import_mod_with_limits_and_options(
    paths: &AppPaths,
    source_path: &Path,
    category: &str,
    max_entries: usize,
    max_file_bytes: u64,
    max_total_bytes: u64,
    on_duplicate: DuplicateImportAction,
    name_hint: Option<&str>,
) -> Result<ImportResult, String> {
    if !source_path.exists() {
        return Err(format!("导入源不存在：{}", source_path.display()));
    }
    paths.ensure_runtime_dirs().map_err(|e| e.to_string())?;

    let (work_raw, _extract_guard) = prepare_source(
        paths,
        source_path,
        max_entries,
        max_file_bytes,
        max_total_bytes,
    )?;

    let work_root = unwrap_single_folder(&work_raw);
    import_mod_from_extracted(
        paths,
        source_path,
        &work_root,
        category,
        on_duplicate,
        name_hint,
        None,
        None,
    )
}

fn copy_dir_tree(src: &Path, dst: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dst).map_err(|e| e.to_string())?;
    for entry in WalkDir::new(src).follow_links(false).into_iter().flatten() {
        if entry.path_is_symlink() {
            continue;
        }
        let Ok(rel) = entry.path().strip_prefix(src) else {
            continue;
        };
        if rel.as_os_str().is_empty() {
            continue;
        }
        let target = dst.join(rel);
        if entry.file_type().is_dir() {
            std::fs::create_dir_all(&target).map_err(|e| e.to_string())?;
        } else if entry.file_type().is_file() {
            if let Some(p) = target.parent() {
                std::fs::create_dir_all(p).map_err(|e| e.to_string())?;
            }
            std::fs::copy(entry.path(), &target).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

fn prepare_source(
    paths: &AppPaths,
    source: &Path,
    max_entries: usize,
    max_file_bytes: u64,
    max_total_bytes: u64,
) -> Result<(PathBuf, Option<TempDirGuard>), String> {
    if source.is_dir() {
        return Ok((source.to_path_buf(), None));
    }
    let ext = source
        .extension()
        .map(|s| s.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let extract_dir = paths
        .temp_dir()
        .join(format!("extract_{}", Uuid::new_v4().simple()));
    std::fs::create_dir_all(&extract_dir).map_err(|e| e.to_string())?;
    let guard = TempDirGuard::new(extract_dir.clone());

    match ext.as_str() {
        "zip" => {
            let file = File::open(source).map_err(|e| format!("打开 ZIP 失败：{e}"))?;
            let mut archive =
                zip::ZipArchive::new(file).map_err(|e| format!("解析 ZIP 失败：{e}"))?;
            if archive.len() > max_entries {
                return Err(format!(
                    "安全拦截：ZIP 条目数 ({}) 超过安全上限 ({max_entries})",
                    archive.len()
                ));
            }
            let mut total_extracted: u64 = 0;
            for i in 0..archive.len() {
                let mut entry = archive.by_index(i).map_err(|e| e.to_string())?;
                if let Some(mode) = entry.unix_mode() {
                    if (mode & 0o170000) == 0o120000 {
                        return Err(format!(
                            "安全拦截：ZIP 包含符号链接条目 ({})",
                            entry.name()
                        ));
                    }
                }
                let raw_name = entry.name().to_string();
                if entry.enclosed_name().is_none() {
                    return Err(format!("安全拦截：ZIP 包含非法穿越路径 ({raw_name})"));
                }
                let safe_rel = safety::safe_rel_path(&raw_name)?;
                let outpath = guard.path().join(&safe_rel);
                if entry.is_dir() {
                    std::fs::create_dir_all(&outpath).map_err(|e| e.to_string())?;
                } else {
                    if let Some(p) = outpath.parent() {
                        std::fs::create_dir_all(p).map_err(|e| e.to_string())?;
                    }
                    copy_bounded(
                        &mut entry,
                        &outpath,
                        &mut total_extracted,
                        max_file_bytes,
                        max_total_bytes,
                    )?;
                }
            }
            Ok((extract_dir, Some(guard)))
        }
        "7z" => {
            let mut entry_count: usize = 0;
            let mut total_extracted: u64 = 0;
            let mut security_err: Option<String> = None;
            let base_extract = guard.path().to_path_buf();

            let decomp_res = sevenz_rust::decompress_file_with_extract_fn(
                source,
                &base_extract,
                |entry, reader, _| {
                    entry_count += 1;
                    if entry_count > max_entries {
                        security_err = Some(format!(
                            "安全拦截：7z 条目数超过安全上限 ({max_entries})"
                        ));
                        return Ok(false);
                    }
                    if entry.is_anti_item {
                        return Ok(true);
                    }
                    if entry.has_windows_attributes {
                        let win_reparse = (entry.windows_attributes & 0x0400) != 0;
                        let unix_symlink = ((entry.windows_attributes >> 16) & 0o170000) == 0o120000;
                        if win_reparse || unix_symlink {
                            security_err = Some(format!(
                                "安全拦截：7z 包含符号链接条目 ({})",
                                entry.name()
                            ));
                            return Ok(false);
                        }
                    }
                    let safe_rel = match safety::safe_rel_path(entry.name()) {
                        Ok(p) => p,
                        Err(e) => {
                            security_err = Some(format!("安全拦截：7z 路径非法 ({e})"));
                            return Ok(false);
                        }
                    };
                    let outpath = base_extract.join(&safe_rel);
                    if entry.is_directory() {
                        if let Err(e) = std::fs::create_dir_all(&outpath) {
                            security_err = Some(e.to_string());
                            return Ok(false);
                        }
                        return Ok(true);
                    }
                    if let Some(p) = outpath.parent() {
                        if let Err(e) = std::fs::create_dir_all(p) {
                            security_err = Some(e.to_string());
                            return Ok(false);
                        }
                    }
                    if !entry.has_stream() {
                        if let Err(e) = File::create(&outpath) {
                            security_err = Some(e.to_string());
                            return Ok(false);
                        }
                        return Ok(true);
                    }
                    if let Err(e) = copy_bounded(
                        reader,
                        &outpath,
                        &mut total_extracted,
                        max_file_bytes,
                        max_total_bytes,
                    ) {
                        security_err = Some(e);
                        return Ok(false);
                    }
                    Ok(true)
                },
            );

            if let Some(err) = security_err {
                return Err(err);
            }
            decomp_res.map_err(|e| format!("解压 7z 失败：{e}"))?;
            Ok((extract_dir, Some(guard)))
        }
        "rar" => {
            validate_rar_with_7z_cli(source, max_entries, max_file_bytes, max_total_bytes)?;
            let status = Command::new("7z")
                .args(["x", "-y", &format!("-o{}", guard.path().display()), "--"])
                .arg(source)
                .output()
                .map_err(|_| "未找到 7-Zip，请安装并将 7z.exe 加入 PATH 后重试".to_string())?;
            if !status.status.success() {
                return Err("7-Zip 解压 RAR 失败".to_string());
            }
            verify_extracted_tree(guard.path(), max_entries, max_total_bytes)?;
            Ok((extract_dir, Some(guard)))
        }
        _ => Err(format!("不支持的压缩包格式：.{ext}")),
    }
}

fn validate_rar_with_7z_cli(
    source: &Path,
    max_entries: usize,
    max_file_bytes: u64,
    max_total_bytes: u64,
) -> Result<(), String> {
    let out = Command::new("7z")
        .args(["l", "-slt", "--"])
        .arg(source)
        .output()
        .map_err(|_| "未找到 7-Zip，请安装并将 7z.exe 加入 PATH 后重试".to_string())?;
    if !out.status.success() {
        return Err("7-Zip 检查 RAR 目录结构失败".to_string());
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let mut in_entries = false;
    let mut count = 0usize;
    let mut total_bytes = 0u64;
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed == "----------" {
            in_entries = true;
            continue;
        }
        if !in_entries {
            continue;
        }
        if let Some(path) = trimmed.strip_prefix("Path = ") {
            count += 1;
            if count > max_entries {
                return Err(format!("安全拦截：RAR 条目数超过安全上限 ({max_entries})"));
            }
            safety::safe_rel_path(path)?;
        } else if let Some(sz) = trimmed.strip_prefix("Size = ") {
            if let Ok(n) = sz.trim().parse::<u64>() {
                if n > max_file_bytes {
                    return Err("安全拦截：RAR 单文件体积超出安全上限".to_string());
                }
                total_bytes = total_bytes.saturating_add(n);
                if total_bytes > max_total_bytes {
                    return Err("安全拦截：RAR 解压总体积超出安全上限".to_string());
                }
            }
        } else if let Some(attr) = trimmed.strip_prefix("Attributes = ") {
            if attr.contains('L') || attr.starts_with('l') {
                return Err("安全拦截：RAR 包含符号链接条目".to_string());
            }
        }
    }
    Ok(())
}

fn verify_extracted_tree(
    root: &Path,
    max_entries: usize,
    max_total_bytes: u64,
) -> Result<(), String> {
    let mut count = 0usize;
    let mut total = 0u64;
    for entry in WalkDir::new(root).follow_links(false).into_iter().flatten() {
        if entry.path_is_symlink() {
            return Err("安全拦截：解压产物包含符号链接".to_string());
        }
        count += 1;
        if count > max_entries {
            return Err(format!("安全拦截：解压文件数超过安全上限 ({max_entries})"));
        }
        if entry.file_type().is_file() {
            if let Ok(meta) = entry.metadata() {
                total = total.saturating_add(meta.len());
                if total > max_total_bytes {
                    return Err("安全拦截：解压总体积超出安全上限".to_string());
                }
            }
        }
    }
    Ok(())
}

fn unwrap_single_folder(root: &Path) -> PathBuf {
    let mut current = root.to_path_buf();
    for _ in 0..4 {
        let Ok(rd) = std::fs::read_dir(&current) else {
            break;
        };
        let entries: Vec<PathBuf> = rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.file_name().map(|n| n != "__MACOSX").unwrap_or(true))
            .collect();
        if entries.len() == 1
            && entries[0].is_dir()
            && !std::fs::symlink_metadata(&entries[0])
                .map(|m| m.file_type().is_symlink())
                .unwrap_or(false)
        {
            current = entries[0].clone();
        } else {
            break;
        }
    }
    current
}

fn unique_mod_id(paths: &AppPaths, base: &str) -> String {
    let mut candidate = base.to_string();
    let mut i = 2;
    while paths.mods_dir().join(&candidate).exists() {
        candidate = format!("{base}_{i}");
        i += 1;
    }
    candidate
}

fn load_manifest(dir: &Path) -> Option<serde_json::Value> {
    let raw = std::fs::read_to_string(dir.join("manifest.json")).ok()?;
    let trimmed = raw.trim_start_matches('\u{feff}');
    serde_json::from_str(trimmed).ok()
}

fn get_str_any(obj: &serde_json::Value, keys: &[&str]) -> String {
    for k in keys {
        if let Some(s) = obj.get(*k).and_then(|v| v.as_str()) {
            if !s.trim().is_empty() {
                return s.trim().to_string();
            }
        }
    }
    String::new()
}

fn parse_manifest_meta(
    manifest: Option<&serde_json::Value>,
    fallback_name: &str,
) -> (String, String, String, String, String, String) {
    let Some(m) = manifest else {
        return (
            String::new(),
            fallback_name.to_string(),
            String::new(),
            String::new(),
            String::new(),
            String::new(),
        );
    };
    let name = get_str_any(m, &["Name", "name"]);
    (
        get_str_any(m, &["Guid", "guid"]),
        if name.is_empty() {
            fallback_name.to_string()
        } else {
            name
        },
        get_str_any(m, &["Author", "author"]),
        get_str_any(m, &["Description", "description"]),
        get_str_any(m, &["Link", "link"]),
        get_str_any(m, &["IconPath", "icon_path", "preview"]),
    )
}

fn parse_manifest_options(
    manifest: &serde_json::Value,
) -> Vec<(OptionGroup, Vec<(String, String)>)> {
    let Some(raw_opts) = manifest
        .get("Options")
        .or_else(|| manifest.get("options"))
        .and_then(|v| v.as_array())
    else {
        return Vec::new();
    };

    let mut out = Vec::new();
    for (idx, item) in raw_opts.iter().enumerate() {
        if let Some(s) = item.as_str() {
            let cid = slug_id(s, &format!("root:{idx}"));
            let group = OptionGroup {
                id: cid.clone(),
                name: s.to_string(),
                description: String::new(),
                image: None,
                multiple: false,
                choices: vec![OptionChoice {
                    id: cid.clone(),
                    name: s.to_string(),
                    description: String::new(),
                    image: None,
                    payload: Some(format!("payloads\\{cid}")),
                    selected: idx == 0,
                    children: Vec::new(),
                }],
            };
            out.push((group, vec![(cid, s.to_string())]));
            continue;
        }
        if !item.is_object() {
            continue;
        }
        let gname = get_str_any(item, &["Name", "name"]);
        let gname = if gname.is_empty() {
            format!("选项 {}", idx + 1)
        } else {
            gname
        };
        let gdesc = get_str_any(item, &["Description", "description"]);
        let gimg = {
            let s = get_str_any(item, &["Image", "image"]);
            if s.is_empty() {
                None
            } else {
                Some(s)
            }
        };
        let gid = slug_id(&gname, &format!("root:g:{idx}"));
        let mut mappings = Vec::new();

        let subs = item
            .get("SubOptions")
            .or_else(|| item.get("sub_options"))
            .or_else(|| item.get("suboptions"))
            .and_then(|v| v.as_array());

        if let Some(sub_arr) = subs.filter(|a| !a.is_empty()) {
            let mut choices = Vec::new();
            for (sidx, sub) in sub_arr.iter().enumerate() {
                if let Some(ss) = sub.as_str() {
                    let scid = slug_id(ss, &format!("{gid}:{sidx}"));
                    choices.push(OptionChoice {
                        id: scid.clone(),
                        name: ss.to_string(),
                        description: String::new(),
                        image: None,
                        payload: Some(format!("payloads\\{scid}")),
                        selected: sidx == 0,
                        children: Vec::new(),
                    });
                    mappings.push((scid, ss.to_string()));
                } else if sub.is_object() {
                    let sname = get_str_any(sub, &["Name", "name"]);
                    let sname = if sname.is_empty() {
                        format!("子选项 {}", sidx + 1)
                    } else {
                        sname
                    };
                    let sdesc = get_str_any(sub, &["Description", "description"]);
                    let simg = {
                        let s = get_str_any(sub, &["Image", "image"]);
                        if s.is_empty() {
                            None
                        } else {
                            Some(s)
                        }
                    };
                    let scid = slug_id(&sname, &format!("{gid}:{sidx}"));
                    let inc = extract_include(sub);
                    let payload = if inc.is_empty() {
                        None
                    } else {
                        mappings.push((scid.clone(), inc));
                        Some(format!("payloads\\{scid}"))
                    };
                    choices.push(OptionChoice {
                        id: scid,
                        name: sname,
                        description: sdesc,
                        image: simg,
                        payload,
                        selected: sidx == 0,
                        children: Vec::new(),
                    });
                }
            }
            let multiple = item
                .get("Multiple")
                .or_else(|| item.get("multiple"))
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            out.push((
                OptionGroup {
                    id: gid,
                    name: gname,
                    description: gdesc,
                    image: gimg,
                    multiple,
                    choices,
                },
                mappings,
            ));
        } else {
            let inc = extract_include(item);
            let payload = if inc.is_empty() {
                None
            } else {
                mappings.push((gid.clone(), inc));
                Some(format!("payloads\\{gid}"))
            };
            out.push((
                OptionGroup {
                    id: gid.clone(),
                    name: gname.clone(),
                    description: gdesc.clone(),
                    image: gimg.clone(),
                    multiple: false,
                    choices: vec![OptionChoice {
                        id: gid,
                        name: gname,
                        description: gdesc,
                        image: gimg,
                        payload,
                        selected: true,
                        children: Vec::new(),
                    }],
                },
                mappings,
            ));
        }
    }
    out
}

fn extract_include(obj: &serde_json::Value) -> String {
    let val = obj.get("Include").or_else(|| obj.get("include"));
    if let Some(s) = val.and_then(|v| v.as_str()) {
        return s.trim().to_string();
    }
    if let Some(arr) = val.and_then(|v| v.as_array()) {
        if let Some(s) = arr.first().and_then(|v| v.as_str()) {
            return s.trim().to_string();
        }
    }
    String::new()
}

fn find_external_tool_sample(dir: &Path) -> Option<String> {
    const TOOL_EXTS: [&str; 8] = ["exe", "dll", "asi", "bat", "cmd", "ps1", "py", "lua"];
    for entry in WalkDir::new(dir).follow_links(false).into_iter().flatten() {
        if entry.path_is_symlink() || !entry.file_type().is_file() {
            continue;
        }
        let ext = entry
            .path()
            .extension()
            .and_then(|s| s.to_str())
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_default();
        if TOOL_EXTS.contains(&ext.as_str()) {
            return Some(entry.file_name().to_string_lossy().to_string());
        }
    }
    None
}

fn contains_patch_files(dir: &Path) -> bool {
    WalkDir::new(dir)
        .follow_links(false)
        .into_iter()
        .flatten()
        .any(|e| {
            !e.path_is_symlink()
                && e.file_type().is_file()
                && is_patch_filename(&e.file_name().to_string_lossy())
        })
}

fn find_option_directories(source: &Path) -> Vec<PathBuf> {
    let Ok(rd) = std::fs::read_dir(source) else {
        return Vec::new();
    };
    let entries: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
    if entries.iter().any(|p| {
        p.is_file()
            && p.file_name()
                .map(|n| is_patch_filename(&n.to_string_lossy()))
                .unwrap_or(false)
    }) {
        return Vec::new();
    }
    let mut dirs: Vec<PathBuf> = entries
        .into_iter()
        .filter(|p| {
            p.is_dir()
                && !std::fs::symlink_metadata(p)
                    .map(|m| m.file_type().is_symlink())
                    .unwrap_or(false)
                && p.file_name()
                    .map(|n| n.to_string_lossy().to_lowercase() != "images")
                    .unwrap_or(false)
                && contains_patch_files(p)
        })
        .collect();
    dirs.sort();
    dirs
}

fn import_as_default_option(mod_dir: &Path, source: &Path) -> Result<Vec<OptionGroup>, String> {
    let payload_dir = mod_dir.join("payloads").join("default");
    copy_payload(source, &payload_dir)?;
    Ok(vec![OptionGroup {
        id: "default_group".to_string(),
        name: "默认文件".to_string(),
        description: "没有 manifest 的 Mod 会作为默认选项导入".to_string(),
        image: None,
        multiple: false,
        choices: vec![OptionChoice {
            id: "default".to_string(),
            name: "默认".to_string(),
            description: String::new(),
            image: None,
            payload: Some("payloads\\default".to_string()),
            selected: true,
            children: Vec::new(),
        }],
    }])
}

fn import_directory_options(
    mod_dir: &Path,
    opt_dirs: &[PathBuf],
) -> Result<Vec<OptionGroup>, String> {
    let mut choices = Vec::new();
    for (idx, dir) in opt_dirs.iter().enumerate() {
        let raw_name = dir
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| format!("opt_{idx}"));
        let cid = sanitize_name(&raw_name);
        let dst = mod_dir.join("payloads").join(&cid);
        copy_payload(dir, &dst)?;
        choices.push(OptionChoice {
            id: cid.clone(),
            name: raw_name,
            description: String::new(),
            image: None,
            payload: Some(format!("payloads\\{cid}")),
            selected: idx == 0,
            children: Vec::new(),
        });
    }
    Ok(vec![OptionGroup {
        id: "directory_options".to_string(),
        name: "可选版本".to_string(),
        description: "按子目录自动识别的选项".to_string(),
        image: None,
        multiple: false,
        choices,
    }])
}

fn copy_payload(source: &Path, target: &Path) -> Result<(), String> {
    std::fs::create_dir_all(target).map_err(|e| e.to_string())?;
    if source.is_file() {
        if let Some(fname) = source.file_name().and_then(|s| s.to_str()) {
            if is_patch_filename(fname) {
                std::fs::copy(source, target.join(fname)).map_err(|e| e.to_string())?;
            }
        }
        return Ok(());
    }
    for entry in WalkDir::new(source).follow_links(false).into_iter().flatten() {
        if entry.path_is_symlink() || !entry.file_type().is_file() {
            continue;
        }
        if !is_patch_filename(&entry.file_name().to_string_lossy()) {
            continue;
        }
        let Ok(rel) = entry.path().strip_prefix(source) else {
            continue;
        };
        let dst = target.join(rel);
        if let Some(parent) = dst.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        std::fs::copy(entry.path(), &dst).map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn copy_preview(mod_dir: &Path, source: &Path, manifest_icon: &str) -> Option<String> {
    let mut found: Option<PathBuf> = None;
    if !manifest_icon.is_empty() {
        if let Ok(cand) = safety::resolve_within(source, manifest_icon) {
            if cand.is_file() {
                found = Some(cand);
            }
        }
    }
    if found.is_none() {
        for entry in WalkDir::new(source).follow_links(false).into_iter().flatten() {
            if entry.path_is_symlink() || !entry.file_type().is_file() {
                continue;
            }
            if let Some(ext) = entry.path().extension().and_then(|s| s.to_str()) {
                if IMAGE_EXTS.contains(&ext.to_lowercase().as_str()) {
                    found = Some(entry.into_path());
                    break;
                }
            }
        }
    }
    let src = found?;
    let ext = src
        .extension()
        .map(|s| s.to_string_lossy().to_lowercase())
        .filter(|e| IMAGE_EXTS.contains(&e.as_str()))
        .unwrap_or_else(|| "png".to_string());
    let img_dir = mod_dir.join("images");
    std::fs::create_dir_all(&img_dir).ok()?;
    let dst = img_dir.join(format!("preview.{ext}"));
    std::fs::copy(&src, &dst).ok()?;
    Some(format!("images/preview.{ext}"))
}

fn copy_option_images(mod_dir: &Path, source: &Path, groups: &mut [OptionGroup]) {
    let opt_dir = mod_dir.join("images").join("options");
    let copy_one = |rel: &Option<String>, tag: &str| -> Option<String> {
        let rel_str = rel.as_ref()?;
        let src = safety::resolve_within(source, rel_str).ok()?;
        if !src.is_file() {
            return None;
        }
        let ext = src
            .extension()
            .map(|s| s.to_string_lossy().to_lowercase())
            .filter(|e| IMAGE_EXTS.contains(&e.as_str()))
            .unwrap_or_else(|| "png".to_string());
        std::fs::create_dir_all(&opt_dir).ok()?;
        let fname = format!("{}.{ext}", sanitize_name(tag));
        std::fs::copy(&src, opt_dir.join(&fname)).ok()?;
        Some(format!("images/options/{fname}"))
    };

    for g in groups {
        if g.image.is_some() {
            g.image = copy_one(&g.image, &format!("g_{}", g.id));
        }
        for c in &mut g.choices {
            if c.image.is_some() {
                c.image = copy_one(&c.image, &format!("c_{}", c.id));
            }
            if !c.children.is_empty() {
                copy_option_images(mod_dir, source, &mut c.children);
            }
        }
    }
}

fn restore_option_selection(new_groups: &mut [OptionGroup], old_groups: &[OptionGroup]) {
    let old_map: HashMap<&str, &OptionGroup> =
        old_groups.iter().map(|g| (g.name.as_str(), g)).collect();
    for g in new_groups {
        if let Some(og) = old_map.get(g.name.as_str()) {
            let old_choices: HashMap<&str, &OptionChoice> =
                og.choices.iter().map(|c| (c.name.as_str(), c)).collect();
            for c in &mut g.choices {
                if let Some(oc) = old_choices.get(c.name.as_str()) {
                    c.selected = oc.selected;
                    if !c.children.is_empty() && !oc.children.is_empty() {
                        restore_option_selection(&mut c.children, &oc.children);
                    }
                }
            }
        }
    }
}

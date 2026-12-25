//! Cross-loader Mod export engine (single `.zip`, unpacked folder, batch separate `.zip`s,
//! and single bundle `.zip` with `hd2mm_bundle.json`).
//!
//! Exported packages emit standard HD2 Mod Manager v1 `manifest.json` (`Version`, RFC-4122 `Guid`,
//! `Name`, `Author`, `Description`, `Link`, `IconPath`, and `Options`/`SubOptions` with
//! `Include: [...]`) so they can be re-imported directly by HD2MM, original HD2 Mod Manager,
//! Arsenal, and other compatible Helldivers 2 mod loaders.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;

use chrono::Utc;
use serde::{Deserialize, Serialize};
use sha1::{Digest, Sha1};
use uuid::Uuid;
use walkdir::WalkDir;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

use crate::core::models::{ModMeta, OptionGroup};
use crate::core::options;
use crate::core::paths::AppPaths;
use crate::core::repository;
use crate::core::safety;

pub const BUNDLE_MANIFEST_FILE: &str = "hd2mm_bundle.json";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExportPayloadMode {
    /// Export the complete Mod package including all option groups, variants, and images.
    Full,
    /// Export only the currently active/selected option payload files.
    Selected,
}

impl ExportPayloadMode {
    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "" | "full" => Ok(Self::Full),
            "selected" => Ok(Self::Selected),
            other => Err(format!("不支持的导出内容模式：{other}（支持 full / selected）")),
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Full => "full",
            Self::Selected => "selected",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExportOutputMode {
    /// Single Mod -> standalone `.zip` archive at `dest_path`.
    Zip,
    /// Single Mod -> unpacked folder `<dest_dir>/<mod_name>/`.
    Folder,
    /// Batch -> one independent `<mod_name>.zip` per Mod inside `dest_dir`.
    SeparateZips,
    /// Batch -> one combined `.zip` at `dest_path` containing `hd2mm_bundle.json` + one
    /// loader-compatible `<mod_name>/` subfolder per Mod.
    BundleZip,
}

impl ExportOutputMode {
    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "zip" => Ok(Self::Zip),
            "folder" => Ok(Self::Folder),
            "separate_zips" => Ok(Self::SeparateZips),
            "bundle_zip" => Ok(Self::BundleZip),
            other => Err(format!(
                "不支持的导出输出模式：{other}（支持 zip / folder / separate_zips / bundle_zip）"
            )),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExportResult {
    pub exported_count: usize,
    pub output_paths: Vec<String>,
    pub primary_output: String,
    pub total_files: usize,
    pub total_bytes: u64,
    pub elapsed_ms: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct ExportProgressEvent {
    pub current: usize,
    pub total: usize,
    pub mod_name: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BundleModEntry {
    pub folder: String,
    pub name: String,
    pub guid: String,
    pub category: String,
    pub enabled: bool,
    pub order: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BundleManifest {
    pub format: String,
    pub version: u32,
    pub exported_at: String,
    pub payload_mode: String,
    pub mods: Vec<BundleModEntry>,
}

enum ExportSource {
    File(PathBuf),
    Bytes(Vec<u8>),
}

struct ExportEntry {
    /// Forward-slash relative path within the Mod root (never absolute, never `..`).
    rel_path: String,
    source: ExportSource,
}

struct ModExportPlan {
    guid: String,
    entries: Vec<ExportEntry>,
}

/// Ensure a valid RFC-4122 UUID string for `manifest.json` `"Guid"` so strict C# loaders
/// (`Guid.Parse`) never reject exported manifests, while keeping existing valid GUIDs intact.
pub fn resolve_manifest_guid(meta: &ModMeta) -> String {
    let trimmed = meta.guid.trim();
    if let Ok(parsed) = Uuid::parse_str(trimmed) {
        return parsed.to_string();
    }
    let mut h = Sha1::new();
    h.update(b"hd2mm-export-guid:v1:");
    h.update(meta.id.as_bytes());
    let digest = h.finalize();
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&digest[..16]);
    // Set RFC-4122 version 5 and variant bits
    bytes[6] = (bytes[6] & 0x0f) | 0x50;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    Uuid::from_bytes(bytes).to_string()
}

fn slug_segment(raw: &str, fallback: &str) -> String {
    let safe = safety::sanitize_windows_name(raw);
    let compact: String = safe
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let trimmed = compact.trim_matches('_');
    let shortened: String = trimmed.chars().take(40).collect();
    if shortened.is_empty() {
        fallback.to_string()
    } else {
        shortened
    }
}

/// Flatten any nested 3+ level `OptionChoice.children` into top-level `OptionGroup`s so
/// 2-level `manifest.json` (`Options -> SubOptions`) preserves every payload across loaders.
fn flatten_option_groups(groups: &[OptionGroup], prefix: &str, out: &mut Vec<OptionGroup>) {
    for g in groups {
        let label = if prefix.is_empty() {
            g.name.clone()
        } else {
            format!("{prefix} / {}", g.name)
        };
        let mut flat_choices = Vec::with_capacity(g.choices.len());
        let mut deferred_children: Vec<(String, Vec<OptionGroup>)> = Vec::new();
        for c in &g.choices {
            let mut stripped = c.clone();
            if !stripped.children.is_empty() {
                let child_prefix = format!("{label} / {}", c.name);
                deferred_children.push((child_prefix, std::mem::take(&mut stripped.children)));
            }
            flat_choices.push(stripped);
        }
        out.push(OptionGroup {
            id: g.id.clone(),
            name: label,
            description: g.description.clone(),
            image: g.image.clone(),
            multiple: g.multiple,
            choices: flat_choices,
        });
        for (cp, children) in deferred_children {
            flatten_option_groups(&children, &cp, out);
        }
    }
}

fn collect_files_under(path: &Path, mod_dir: &Path) -> Vec<(String, PathBuf)> {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return Vec::new();
    };
    if meta.file_type().is_symlink() {
        return Vec::new();
    }
    // Support payload roots that point directly to a single file (matching `deploy.rs`)
    if meta.is_file() {
        if let Some(name) = path.file_name().map(|s| s.to_string_lossy().to_string()) {
            if !name.is_empty() {
                return vec![(name, path.to_path_buf())];
            }
        }
        return Vec::new();
    }

    // If `path` is the `mod_dir` itself (last-resort legacy fallback without `payloads/`),
    // restrict to safe HD2 patch files so internal `mod.yml`/`options.yml`/`images/` never leak.
    let only_patches = path == mod_dir;
    let mut files = Vec::new();
    for entry in WalkDir::new(path).follow_links(false).into_iter().flatten() {
        if entry.path_is_symlink() || !entry.file_type().is_file() {
            continue;
        }
        if only_patches {
            let fname = entry.file_name().to_string_lossy();
            if !safety::is_safe_patch_filename(&fname) {
                continue;
            }
        }
        let Ok(rel) = entry.path().strip_prefix(path) else {
            continue;
        };
        let rel_str = rel
            .components()
            .filter_map(|c| match c {
                std::path::Component::Normal(s) => Some(s.to_string_lossy().to_string()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("/");
        if !rel_str.is_empty() {
            files.push((rel_str, entry.path().to_path_buf()));
        }
    }
    files.sort_by(|a, b| a.0.cmp(&b.0));
    files
}

fn is_trivial_default_options(groups: &[OptionGroup]) -> bool {
    if groups.is_empty() {
        return true;
    }
    if groups.len() == 1 && groups[0].choices.len() == 1 {
        let g = &groups[0];
        let c = &g.choices[0];
        if g.id == "default_group" || (c.id == "default" && g.image.is_none() && c.image.is_none()) {
            return true;
        }
    }
    false
}

fn build_mod_export_plan(
    paths: &AppPaths,
    meta: &ModMeta,
    payload_mode: ExportPayloadMode,
) -> Result<ModExportPlan, String> {
    let valid_id = safety::validate_mod_id(&meta.id)?;
    let mod_dir = safety::resolve_within(&paths.mods_dir(), valid_id)?;
    if !mod_dir.is_dir() {
        return Err(format!("Mod 目录不存在：{}", meta.name));
    }

    let guid = resolve_manifest_guid(meta);
    let mut entries: Vec<ExportEntry> = Vec::new();
    let mut seen_rel: HashSet<String> = HashSet::new();

    let push_file = |entries: &mut Vec<ExportEntry>,
                     seen: &mut HashSet<String>,
                     rel: String,
                     src: PathBuf| {
        let key = rel.to_ascii_lowercase();
        if seen.insert(key) {
            entries.push(ExportEntry {
                rel_path: rel,
                source: ExportSource::File(src),
            });
        }
    };

    // 1. Cover / icon image
    let mut icon_rel: Option<String> = None;
    if let Some(ref prev) = meta.preview {
        if !prev.trim().is_empty() {
            if let Ok(abs) = safety::resolve_within(&mod_dir, prev) {
                if abs.is_file()
                    && !std::fs::symlink_metadata(&abs)
                        .map(|m| m.file_type().is_symlink())
                        .unwrap_or(false)
                {
                    let ext = abs
                        .extension()
                        .and_then(|s| s.to_str())
                        .map(|s| s.to_ascii_lowercase())
                        .filter(|s| matches!(s.as_str(), "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp"))
                        .unwrap_or_else(|| "png".to_string());
                    let rel = format!("icon.{ext}");
                    push_file(&mut entries, &mut seen_rel, rel.clone(), abs);
                    icon_rel = Some(rel);
                }
            }
        }
    }

    let mut manifest_obj = serde_json::Map::new();
    manifest_obj.insert("Version".into(), serde_json::json!(1));
    manifest_obj.insert("Guid".into(), serde_json::json!(guid));
    manifest_obj.insert("Name".into(), serde_json::json!(meta.name));
    if !meta.author.trim().is_empty() {
        manifest_obj.insert("Author".into(), serde_json::json!(meta.author.trim()));
    }
    if !meta.description.trim().is_empty() {
        manifest_obj.insert(
            "Description".into(),
            serde_json::json!(meta.description.trim()),
        );
    }
    if !meta.link.trim().is_empty() {
        manifest_obj.insert("Link".into(), serde_json::json!(meta.link.trim()));
    }
    if let Some(ref icon) = icon_rel {
        manifest_obj.insert("IconPath".into(), serde_json::json!(icon));
    }

    let raw_groups = options::load_groups(paths, valid_id);
    let mut flat_groups = Vec::new();
    flatten_option_groups(&raw_groups, "", &mut flat_groups);

    // 2. Payloads & Options
    match payload_mode {
        ExportPayloadMode::Selected => {
            let roots = options::selected_payload_roots(paths, valid_id);
            let mut root_files: Vec<(usize, Vec<(String, PathBuf)>)> = Vec::new();
            let mut all_names: HashSet<String> = HashSet::new();
            let mut has_collision = false;

            for (idx, root) in roots.iter().enumerate() {
                let files = collect_files_under(root, &mod_dir);
                for (rel, _) in &files {
                    if !all_names.insert(rel.to_ascii_lowercase()) {
                        has_collision = true;
                    }
                }
                if !files.is_empty() {
                    root_files.push((idx, files));
                }
            }

            if !has_collision {
                for (_, files) in root_files {
                    for (rel, src) in files {
                        push_file(&mut entries, &mut seen_rel, rel, src);
                    }
                }
            } else {
                // Rare case: multiple active options inside the same Mod ship the same archive
                // filename — preserve separate `options/` folders under uniform `SubOptions`
                // so zero files are dropped across strict v1 loaders.
                let mut opts_json = Vec::new();
                for (idx, files) in root_files {
                    let folder = format!("options/active_{:02}", idx + 1);
                    for (rel, src) in files {
                        push_file(&mut entries, &mut seen_rel, format!("{folder}/{rel}"), src);
                    }
                    let opt_name = format!("Option {}", idx + 1);
                    opts_json.push(serde_json::json!({
                        "Name": opt_name,
                        "SubOptions": [
                            {
                                "Name": opt_name,
                                "Include": [folder]
                            }
                        ]
                    }));
                }
                if !opts_json.is_empty() {
                    manifest_obj.insert("Options".into(), serde_json::Value::Array(opts_json));
                }
            }
        }
        ExportPayloadMode::Full => {
            if is_trivial_default_options(&flat_groups) {
                let resolved = flat_groups
                    .first()
                    .and_then(|g| g.choices.first())
                    .and_then(|c| c.payload.as_deref())
                    .and_then(|p| safety::resolve_within(&mod_dir, p).ok());
                let roots = match resolved {
                    Some(p) => vec![p],
                    None => options::selected_payload_roots(paths, valid_id),
                };
                for root in roots {
                    for (rel, src) in collect_files_under(&root, &mod_dir) {
                        push_file(&mut entries, &mut seen_rel, rel, src);
                    }
                }
            } else {
                let mut image_map: HashMap<PathBuf, String> = HashMap::new();
                let mut image_counter: usize = 0;

                let mut register_image = |img_opt: &Option<String>,
                                          entries: &mut Vec<ExportEntry>,
                                          seen: &mut HashSet<String>|
                 -> Option<String> {
                    let raw = img_opt.as_deref()?.trim();
                    if raw.is_empty() {
                        return None;
                    }
                    let abs = safety::resolve_within(&mod_dir, raw).ok()?;
                    if !abs.is_file()
                        || std::fs::symlink_metadata(&abs)
                            .map(|m| m.file_type().is_symlink())
                            .unwrap_or(false)
                    {
                        return None;
                    }
                    if let Some(existing) = image_map.get(&abs) {
                        return Some(existing.clone());
                    }
                    image_counter += 1;
                    let fname = abs
                        .file_name()
                        .map(|s| safety::sanitize_windows_name(&s.to_string_lossy()))
                        .unwrap_or_else(|| format!("img_{image_counter}.png"));
                    let rel = format!("images/{image_counter:02}_{fname}");
                    push_file(entries, seen, rel.clone(), abs.clone());
                    image_map.insert(abs, rel.clone());
                    Some(rel)
                };

                let mut opts_json = Vec::new();
                for (g_idx, group) in flat_groups.iter().enumerate() {
                    if group.choices.is_empty() {
                        continue;
                    }
                    let g_img = register_image(&group.image, &mut entries, &mut seen_rel);
                    let mut subs_json = Vec::new();
                    for (c_idx, choice) in group.choices.iter().enumerate() {
                        let c_img = register_image(&choice.image, &mut entries, &mut seen_rel);
                        let mut sub_obj = serde_json::Map::new();
                        sub_obj.insert("Name".into(), serde_json::json!(choice.name));
                        if !choice.description.trim().is_empty() {
                            sub_obj.insert(
                                "Description".into(),
                                serde_json::json!(choice.description.trim()),
                            );
                        }
                        if let Some(img) = c_img {
                            sub_obj.insert("Image".into(), serde_json::json!(img));
                        }
                        if let Some(ref payload) = choice.payload {
                            if let Ok(pdir) = safety::resolve_within(&mod_dir, payload) {
                                let files = collect_files_under(&pdir, &mod_dir);
                                if !files.is_empty() {
                                    let folder = format!(
                                        "options/{:02}_{:02}_{}",
                                        g_idx + 1,
                                        c_idx + 1,
                                        slug_segment(&choice.name, "choice")
                                    );
                                    for (rel, src) in files {
                                        push_file(
                                            &mut entries,
                                            &mut seen_rel,
                                            format!("{folder}/{rel}"),
                                            src,
                                        );
                                    }
                                    sub_obj.insert("Include".into(), serde_json::json!([folder]));
                                }
                            }
                        }
                        subs_json.push(serde_json::Value::Object(sub_obj));
                    }

                    let mut g_obj = serde_json::Map::new();
                    g_obj.insert("Name".into(), serde_json::json!(group.name));
                    if !group.description.trim().is_empty() {
                        g_obj.insert(
                            "Description".into(),
                            serde_json::json!(group.description.trim()),
                        );
                    }
                    if let Some(img) = g_img {
                        g_obj.insert("Image".into(), serde_json::json!(img));
                    }
                    if group.multiple {
                        g_obj.insert("Multiple".into(), serde_json::json!(true));
                    }
                    g_obj.insert("SubOptions".into(), serde_json::Value::Array(subs_json));
                    opts_json.push(serde_json::Value::Object(g_obj));
                }
                if !opts_json.is_empty() {
                    manifest_obj.insert("Options".into(), serde_json::Value::Array(opts_json));
                }
            }
        }
    }

    let manifest_bytes = serde_json::to_vec_pretty(&serde_json::Value::Object(manifest_obj))
        .map_err(|e| format!("序列化 manifest.json 失败：{e}"))?;
    entries.insert(
        0,
        ExportEntry {
            rel_path: "manifest.json".to_string(),
            source: ExportSource::Bytes(manifest_bytes),
        },
    );

    Ok(ModExportPlan { guid, entries })
}

fn pick_compression(rel_path: &str) -> CompressionMethod {
    let lower = rel_path.to_ascii_lowercase();
    if lower.ends_with(".json")
        || lower.ends_with(".yml")
        || lower.ends_with(".yaml")
        || lower.ends_with(".txt")
        || lower.ends_with(".md")
    {
        CompressionMethod::Deflated
    } else {
        // Stingray `.patch_*`/`.stream`/`.gpu_resources` and images are already compressed;
        // `Stored` delivers 10x–30x faster export while remaining 100% standard ZIP.
        CompressionMethod::Stored
    }
}

fn write_zip_entries<W: Write + io::Seek>(
    zw: &mut ZipWriter<W>,
    prefix: &str,
    entries: &[ExportEntry],
    written_keys: &mut HashSet<String>,
) -> Result<(usize, u64), String> {
    let mut file_count = 0usize;
    let mut byte_count = 0u64;

    for entry in entries {
        let zip_name = if prefix.is_empty() {
            entry.rel_path.clone()
        } else {
            format!("{prefix}/{}", entry.rel_path)
        };
        let key = zip_name.to_ascii_lowercase();
        if !written_keys.insert(key) {
            continue;
        }
        let opts = SimpleFileOptions::default().compression_method(pick_compression(&zip_name));
        zw.start_file(&zip_name, opts)
            .map_err(|e| format!("创建 ZIP 条目失败 ({zip_name}): {e}"))?;
        match &entry.source {
            ExportSource::Bytes(bytes) => {
                zw.write_all(bytes)
                    .map_err(|e| format!("写入 ZIP 条目失败 ({zip_name}): {e}"))?;
                byte_count = byte_count.saturating_add(bytes.len() as u64);
            }
            ExportSource::File(path) => {
                let mut src = File::open(path)
                    .map_err(|e| format!("读取 Mod 文件失败 ({}): {e}", path.display()))?;
                let copied = io::copy(&mut src, zw)
                    .map_err(|e| format!("写入 ZIP 条目失败 ({zip_name}): {e}"))?;
                byte_count = byte_count.saturating_add(copied);
            }
        }
        file_count += 1;
    }

    Ok((file_count, byte_count))
}

fn persist_temp_zip(tmp: tempfile::NamedTempFile, dest_zip: &Path) -> Result<(), String> {
    match tmp.persist(dest_zip) {
        Ok(_file) => Ok(()),
        Err(pe) => {
            #[cfg(windows)]
            {
                let is_long_path_err = pe.error.raw_os_error() == Some(206)
                    || pe.error.kind() == io::ErrorKind::NotFound
                    || dest_zip.as_os_str().len() > 240;
                if is_long_path_err {
                    let tp = pe.file.into_temp_path();
                    if std::fs::rename(&tp, dest_zip).is_ok() {
                        return Ok(());
                    }
                    return Err(format!(
                        "保存导出压缩包失败 ({}): {}",
                        dest_zip.display(),
                        pe.error
                    ));
                }
            }
            Err(format!(
                "保存导出压缩包失败 ({}): {}",
                dest_zip.display(),
                pe.error
            ))
        }
    }
}

fn write_single_mod_zip(plan: &ModExportPlan, dest_zip: &Path) -> Result<(usize, u64), String> {
    let parent = dest_zip
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(parent)
        .map_err(|e| format!("创建目标目录失败 ({}): {e}", parent.display()))?;

    let tmp = tempfile::Builder::new()
        .prefix(".hd2mm-export-")
        .suffix(".zip.tmp")
        .tempfile_in(parent)
        .map_err(|e| format!("创建临时导出文件失败 ({}): {e}", parent.display()))?;

    let (file_count, byte_count) = {
        let mut zw = ZipWriter::new(BufWriter::new(tmp.as_file()));
        let mut keys = HashSet::new();
        let stats = write_zip_entries(&mut zw, "", &plan.entries, &mut keys)?;
        let mut writer = zw.finish().map_err(|e| format!("封装 ZIP 失败：{e}"))?;
        writer
            .flush()
            .map_err(|e| format!("刷新导出缓存失败：{e}"))?;
        stats
    };

    tmp.as_file()
        .sync_all()
        .map_err(|e| format!("同步导出文件到磁盘失败：{e}"))?;
    persist_temp_zip(tmp, dest_zip)?;
    Ok((file_count, byte_count))
}

fn unique_child_path(dir: &Path, stem: &str, ext: Option<&str>, used: &mut HashSet<String>) -> PathBuf {
    let safe_stem = {
        let s = safety::sanitize_windows_name(stem);
        if s.is_empty() {
            "mod".to_string()
        } else {
            s
        }
    };
    let mut n = 1usize;
    loop {
        let candidate_name = match (n, ext) {
            (1, Some(e)) => format!("{safe_stem}.{e}"),
            (1, None) => safe_stem.clone(),
            (k, Some(e)) => format!("{safe_stem}_{k}.{e}"),
            (k, None) => format!("{safe_stem}_{k}"),
        };
        let key = candidate_name.to_ascii_lowercase();
        let full = dir.join(&candidate_name);
        if !full.exists() && used.insert(key) {
            return full;
        }
        n += 1;
    }
}

fn unique_bundle_folder(name: &str, used: &mut HashSet<String>) -> String {
    let base = {
        let s = safety::sanitize_windows_name(name);
        if s.is_empty() {
            "mod".to_string()
        } else {
            s
        }
    };
    let mut n = 1usize;
    loop {
        let cand = if n == 1 {
            base.clone()
        } else {
            format!("{base}_{n}")
        };
        if used.insert(cand.to_ascii_lowercase()) {
            return cand;
        }
        n += 1;
    }
}

fn write_single_mod_folder(plan: &ModExportPlan, target_dir: &Path) -> Result<(usize, u64), String> {
    std::fs::create_dir_all(target_dir)
        .map_err(|e| format!("创建导出目录失败 ({}): {e}", target_dir.display()))?;

    let write_res = (|| -> Result<(usize, u64), String> {
        let mut file_count = 0usize;
        let mut byte_count = 0u64;
        let mut written_keys = HashSet::new();

        for entry in &plan.entries {
            if !written_keys.insert(entry.rel_path.to_ascii_lowercase()) {
                continue;
            }
            let safe_rel = safety::safe_rel_path(&entry.rel_path)?;
            let out_path = target_dir.join(safe_rel);
            if let Some(parent) = out_path.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|e| format!("创建子目录失败 ({}): {e}", parent.display()))?;
            }
            match &entry.source {
                ExportSource::Bytes(bytes) => {
                    std::fs::write(&out_path, bytes)
                        .map_err(|e| format!("写入文件失败 ({}): {e}", out_path.display()))?;
                    byte_count = byte_count.saturating_add(bytes.len() as u64);
                }
                ExportSource::File(src) => {
                    let copied = std::fs::copy(src, &out_path)
                        .map_err(|e| format!("复制文件失败 ({}): {e}", out_path.display()))?;
                    byte_count = byte_count.saturating_add(copied);
                }
            }
            file_count += 1;
        }
        Ok((file_count, byte_count))
    })();

    if write_res.is_err() {
        let _ = std::fs::remove_dir_all(target_dir);
    }
    write_res
}

/// Export one or more installed Mods in the requested output & payload mode.
pub fn export_mods<F>(
    paths: &AppPaths,
    mod_ids: &[String],
    dest_path: &Path,
    output_mode: ExportOutputMode,
    payload_mode: ExportPayloadMode,
    mut on_progress: F,
) -> Result<ExportResult, String>
where
    F: FnMut(ExportProgressEvent),
{
    if mod_ids.is_empty() {
        return Err("请至少选择一个要导出的 Mod".to_string());
    }
    if dest_path.as_os_str().is_empty() {
        return Err("请先选择导出目标路径".to_string());
    }

    let started = Instant::now();
    let all_mods = repository::list_mods(paths);
    let mod_map: HashMap<&str, &ModMeta> = all_mods.iter().map(|m| (m.id.as_str(), m)).collect();

    let mut target_mods: Vec<ModMeta> = Vec::with_capacity(mod_ids.len());
    let mut seen_ids: HashSet<&str> = HashSet::new();
    for raw_id in mod_ids {
        let valid_id = safety::validate_mod_id(raw_id)?;
        if !seen_ids.insert(valid_id) {
            continue;
        }
        let meta = mod_map
            .get(valid_id)
            .ok_or_else(|| format!("未找到要导出的 Mod：{valid_id}"))?;
        target_mods.push((*meta).clone());
    }

    if matches!(output_mode, ExportOutputMode::Zip | ExportOutputMode::Folder)
        && target_mods.len() != 1
    {
        return Err("单 Mod 导出模式仅支持选择 1 个 Mod，多选请使用批量压缩包模式".to_string());
    }

    let total = target_mods.len();
    let mut output_paths = Vec::new();
    let mut total_files = 0usize;
    let mut total_bytes = 0u64;

    match output_mode {
        ExportOutputMode::Zip => {
            let meta = &target_mods[0];
            on_progress(ExportProgressEvent {
                current: 1,
                total: 1,
                mod_name: meta.name.clone(),
                message: format!("正在打包「{}」...", meta.name),
            });
            let plan = build_mod_export_plan(paths, meta, payload_mode)?;
            let (fc, bc) = write_single_mod_zip(&plan, dest_path)?;
            total_files += fc;
            total_bytes += bc;
            output_paths.push(dest_path.to_string_lossy().to_string());
        }
        ExportOutputMode::Folder => {
            let meta = &target_mods[0];
            on_progress(ExportProgressEvent {
                current: 1,
                total: 1,
                mod_name: meta.name.clone(),
                message: format!("正在导出文件夹「{}」...", meta.name),
            });
            let plan = build_mod_export_plan(paths, meta, payload_mode)?;
            std::fs::create_dir_all(dest_path)
                .map_err(|e| format!("创建目标目录失败 ({}): {e}", dest_path.display()))?;
            let mut used = HashSet::new();
            let target_dir = unique_child_path(dest_path, &meta.name, None, &mut used);
            let (fc, bc) = write_single_mod_folder(&plan, &target_dir)?;
            total_files += fc;
            total_bytes += bc;
            output_paths.push(target_dir.to_string_lossy().to_string());
        }
        ExportOutputMode::SeparateZips => {
            std::fs::create_dir_all(dest_path)
                .map_err(|e| format!("创建目标目录失败 ({}): {e}", dest_path.display()))?;
            let mut used = HashSet::new();
            for (idx, meta) in target_mods.iter().enumerate() {
                on_progress(ExportProgressEvent {
                    current: idx + 1,
                    total,
                    mod_name: meta.name.clone(),
                    message: format!("正在导出 ({}/{})：{}...", idx + 1, total, meta.name),
                });
                let plan = build_mod_export_plan(paths, meta, payload_mode)?;
                let zip_path = unique_child_path(dest_path, &meta.name, Some("zip"), &mut used);
                let (fc, bc) = write_single_mod_zip(&plan, &zip_path)?;
                total_files += fc;
                total_bytes += bc;
                output_paths.push(zip_path.to_string_lossy().to_string());
            }
        }
        ExportOutputMode::BundleZip => {
            let parent = dest_path
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or_else(|| Path::new("."));
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("创建目标目录失败 ({}): {e}", parent.display()))?;

            let tmp = tempfile::Builder::new()
                .prefix(".hd2mm-bundle-")
                .suffix(".zip.tmp")
                .tempfile_in(parent)
                .map_err(|e| format!("创建临时合集包失败 ({}): {e}", parent.display()))?;

            {
                let mut zw = ZipWriter::new(BufWriter::new(tmp.as_file()));
                let mut written_keys = HashSet::new();
                let mut used_folders = HashSet::new();
                let mut bundle_entries = Vec::with_capacity(total);

                for (idx, meta) in target_mods.iter().enumerate() {
                    on_progress(ExportProgressEvent {
                        current: idx + 1,
                        total,
                        mod_name: meta.name.clone(),
                        message: format!("正在合集打包 ({}/{})：{}...", idx + 1, total, meta.name),
                    });
                    let plan = build_mod_export_plan(paths, meta, payload_mode)?;
                    let folder = unique_bundle_folder(&meta.name, &mut used_folders);
                    let (fc, bc) =
                        write_zip_entries(&mut zw, &folder, &plan.entries, &mut written_keys)?;
                    total_files += fc;
                    total_bytes += bc;
                    bundle_entries.push(BundleModEntry {
                        folder,
                        name: meta.name.clone(),
                        guid: plan.guid,
                        category: meta.category.clone(),
                        enabled: meta.enabled,
                        order: meta.order,
                    });
                }

                let bundle_manifest = BundleManifest {
                    format: "hd2mm_bundle".to_string(),
                    version: 1,
                    exported_at: Utc::now().to_rfc3339(),
                    payload_mode: payload_mode.as_str().to_string(),
                    mods: bundle_entries,
                };
                let manifest_bytes = serde_json::to_vec_pretty(&bundle_manifest)
                    .map_err(|e| format!("序列化 hd2mm_bundle.json 失败：{e}"))?;
                let meta_entry = [ExportEntry {
                    rel_path: BUNDLE_MANIFEST_FILE.to_string(),
                    source: ExportSource::Bytes(manifest_bytes),
                }];
                let (fc, bc) = write_zip_entries(&mut zw, "", &meta_entry, &mut written_keys)?;
                total_files += fc;
                total_bytes += bc;

                let mut writer = zw.finish().map_err(|e| format!("封装合集 ZIP 失败：{e}"))?;
                writer
                    .flush()
                    .map_err(|e| format!("刷新合集缓存失败：{e}"))?;
            }

            tmp.as_file()
                .sync_all()
                .map_err(|e| format!("同步合集压缩包到磁盘失败：{e}"))?;
            persist_temp_zip(tmp, dest_path)?;
            output_paths.push(dest_path.to_string_lossy().to_string());
        }
    }

    let primary_output = match output_mode {
        ExportOutputMode::SeparateZips => dest_path.to_string_lossy().to_string(),
        _ => output_paths
            .first()
            .cloned()
            .unwrap_or_else(|| dest_path.to_string_lossy().to_string()),
    };

    Ok(ExportResult {
        exported_count: total,
        output_paths,
        primary_output,
        total_files,
        total_bytes,
        elapsed_ms: started.elapsed().as_millis() as u64,
    })
}

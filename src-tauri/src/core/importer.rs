use std::collections::HashMap;
use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

use regex::Regex;
use sha1::{Digest, Sha1};
use uuid::Uuid;
use walkdir::WalkDir;

use crate::core::models::{ImportResult, ModMeta, OptionChoice, OptionGroup};
use crate::core::options;
use crate::core::paths::AppPaths;
use crate::core::repository::{self, sanitize_name};

const IMAGE_EXTS: [&str; 6] = ["png", "jpg", "jpeg", "webp", "gif", "bmp"];

fn slug_id(name: &str, salt: &str) -> String {
    let safe: String = name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '_' })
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
    let re = Regex::new(r"(?i)^.+\.patch_\d+(?:\..+)?$").unwrap();
    re.is_match(name)
}

pub fn import_mod(paths: &AppPaths, source_path: &Path, category: &str) -> Result<ImportResult, String> {
    if !source_path.exists() {
        return Err(format!("导入源不存在：{}", source_path.display()));
    }
    paths.ensure_runtime_dirs().map_err(|e| e.to_string())?;

    let (work_raw, temp_extract) = prepare_source(paths, source_path)?;
    let result = (|| -> Result<ImportResult, String> {
        let work_root = unwrap_single_folder(&work_raw);
        let manifest_val = load_manifest(&work_root);

        let fallback_name = source_path
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| "未命名Mod".to_string());

        let (guid, raw_name, author, description, link, manifest_icon) =
            parse_manifest_meta(manifest_val.as_ref(), &fallback_name);

        let existing = if !guid.is_empty() {
            repository::find_by_guid(paths, &guid)
        } else {
            None
        };

        let (mod_id, mod_dir, old_groups, updated_existing, order, enabled, final_category) =
            if let Some(ex) = existing {
                let og = options::load_groups(paths, &ex.id);
                let cat = if !category.is_empty() {
                    category.to_string()
                } else {
                    ex.category.clone()
                };
                (
                    ex.id.clone(),
                    PathBuf::from(&ex.mod_dir),
                    og,
                    true,
                    ex.order,
                    ex.enabled,
                    cat,
                )
            } else {
                let id = unique_mod_id(paths, &sanitize_name(&raw_name));
                let dir = paths.mods_dir().join(&id);
                let max_order = repository::list_mods(paths)
                    .iter()
                    .map(|m| m.order)
                    .max()
                    .unwrap_or(-1);
                (id, dir, Vec::new(), false, max_order + 1, false, category.to_string())
            };

        if mod_dir.exists() {
            let _ = std::fs::remove_dir_all(mod_dir.join("payloads"));
            let _ = std::fs::remove_file(mod_dir.join("options.yml"));
        }
        std::fs::create_dir_all(&mod_dir).map_err(|e| e.to_string())?;

        let mut groups = if let Some(ref mv) = manifest_val {
            let parsed = parse_manifest_options(mv);
            if !parsed.is_empty() {
                let mut gs = Vec::new();
                for (g, mappings) in parsed {
                    for (cid, rel_inc) in mappings {
                        let src_inc = work_root.join(&rel_inc);
                        let dst_inc = mod_dir.join("payloads").join(&cid);
                        if src_inc.exists() {
                            copy_payload(&src_inc, &dst_inc)?;
                        }
                    }
                    gs.push(g);
                }
                gs
            } else {
                import_as_default_option(&mod_dir, &work_root)?
            }
        } else {
            let opt_dirs = find_option_directories(&work_root);
            if opt_dirs.len() >= 2 {
                import_directory_options(&mod_dir, &opt_dirs)?
            } else {
                import_as_default_option(&mod_dir, &work_root)?
            }
        };

        if !old_groups.is_empty() {
            restore_option_selection(&mut groups, &old_groups);
        }
        copy_option_images(&mod_dir, &work_root, &mut groups);
        options::save_groups(paths, &mod_id, &groups)?;

        let preview_rel = copy_preview(&mod_dir, &work_root, &manifest_icon);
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
        };
        repository::save_meta(&meta)?;

        Ok(ImportResult {
            mod_id,
            mod_name: meta.name,
            updated_existing,
            option_count: opt_count,
        })
    })();

    if let Some(tmp) = temp_extract {
        let _ = std::fs::remove_dir_all(tmp);
    }
    result
}

fn prepare_source(paths: &AppPaths, source: &Path) -> Result<(PathBuf, Option<PathBuf>), String> {
    if source.is_dir() {
        return Ok((source.to_path_buf(), None));
    }
    let ext = source
        .extension()
        .map(|s| s.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let extract_dir = paths.temp_dir().join(format!("extract_{}", Uuid::new_v4().simple()));
    std::fs::create_dir_all(&extract_dir).map_err(|e| e.to_string())?;

    match ext.as_str() {
        "zip" => {
            let file = File::open(source).map_err(|e| format!("打开 ZIP 失败：{e}"))?;
            let mut archive = zip::ZipArchive::new(file).map_err(|e| format!("解析 ZIP 失败：{e}"))?;
            for i in 0..archive.len() {
                let mut entry = archive.by_index(i).map_err(|e| e.to_string())?;
                let Some(enclosed) = entry.enclosed_name().map(PathBuf::from) else {
                    continue;
                };
                let outpath = extract_dir.join(enclosed);
                if entry.is_dir() {
                    let _ = std::fs::create_dir_all(&outpath);
                } else {
                    if let Some(p) = outpath.parent() {
                        let _ = std::fs::create_dir_all(p);
                    }
                    let mut outfile = File::create(&outpath).map_err(|e| e.to_string())?;
                    io::copy(&mut entry, &mut outfile).map_err(|e| e.to_string())?;
                }
            }
            Ok((extract_dir.clone(), Some(extract_dir)))
        }
        "7z" => {
            sevenz_rust::decompress_file(source, &extract_dir)
                .map_err(|e| format!("解压 7z 失败：{e}"))?;
            Ok((extract_dir.clone(), Some(extract_dir)))
        }
        "rar" => {
            let status = Command::new("7z")
                .args(["x", "-y", &format!("-o{}", extract_dir.display()), "--"])
                .arg(source)
                .output()
                .map_err(|_| "未找到 7-Zip，请安装并将 7z.exe 加入 PATH 后重试".to_string())?;
            if !status.status.success() {
                let _ = std::fs::remove_dir_all(&extract_dir);
                return Err("7-Zip 解压 RAR 失败".to_string());
            }
            Ok((extract_dir.clone(), Some(extract_dir)))
        }
        _ => {
            let _ = std::fs::remove_dir_all(&extract_dir);
            Err(format!("不支持的压缩包格式：.{ext}"))
        }
    }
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
        if entries.len() == 1 && entries[0].is_dir() {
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
        if name.is_empty() { fallback_name.to_string() } else { name },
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
        let gname = if gname.is_empty() { format!("选项 {}", idx + 1) } else { gname };
        let gdesc = get_str_any(item, &["Description", "description"]);
        let gimg = {
            let s = get_str_any(item, &["Image", "image"]);
            if s.is_empty() { None } else { Some(s) }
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
                    let sname = if sname.is_empty() { format!("子选项 {}", sidx + 1) } else { sname };
                    let sdesc = get_str_any(sub, &["Description", "description"]);
                    let simg = {
                        let s = get_str_any(sub, &["Image", "image"]);
                        if s.is_empty() { None } else { Some(s) }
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

fn contains_patch_files(dir: &Path) -> bool {
    WalkDir::new(dir).into_iter().flatten().any(|e| {
        e.file_type().is_file() && is_patch_filename(&e.file_name().to_string_lossy())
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
        if let Some(fname) = source.file_name() {
            std::fs::copy(source, target.join(fname)).map_err(|e| e.to_string())?;
        }
        return Ok(());
    }
    for entry in WalkDir::new(source).into_iter().flatten() {
        if !entry.file_type().is_file() {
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
        let cand = source.join(manifest_icon);
        if cand.is_file() {
            found = Some(cand);
        }
    }
    if found.is_none() {
        for entry in WalkDir::new(source).into_iter().flatten() {
            if !entry.file_type().is_file() {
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
        let src = source.join(rel_str);
        if !src.is_file() {
            return None;
        }
        let ext = src
            .extension()
            .map(|s| s.to_string_lossy().to_lowercase())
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

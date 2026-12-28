use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use tempfile::TempPath;

use crate::core::safety;

pub const GITHUB_REPO: &str = "yabo083/hd2-mod-manager";
pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");
const GITHUB_RELEASE_HOSTS: [&str; 2] = ["github.com", "githubusercontent.com"];
const MAX_UPDATE_BYTES: u64 = 256 * 1024 * 1024;
const MIN_EXE_BYTES: u64 = 512 * 1024;
const MAX_REDIRECT_HOPS: usize = 10;
const MAX_UPDATE_RETRIES: usize = 3;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateCheckResult {
    pub current_version: String,
    pub latest_version: String,
    pub has_update: bool,
    pub release_url: String,
    pub download_url: Option<String>,
    pub sha256_url: Option<String>,
    pub asset_name: Option<String>,
    pub published_at: String,
    pub notes: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct UpdateProgressEvent {
    pub downloaded: u64,
    pub total: u64,
    pub stage: String, // "downloading" | "verifying" | "installing" | "restarting" | "error"
    pub message: String,
}

fn parse_version(raw: &str) -> Option<semver::Version> {
    let cleaned = raw.trim().trim_start_matches(['v', 'V']);
    semver::Version::parse(cleaned).ok()
}

/// Full SemVer 2.0 precedence comparison via the `semver` crate
/// (e.g. `2.0.0-beta.1 < 2.0.0-beta.2 < 2.0.0`, ignoring `+build` metadata).
pub fn is_newer_version(current: &str, latest: &str) -> bool {
    match (parse_version(current), parse_version(latest)) {
        (Some(cur), Some(lat)) => lat.cmp_precedence(&cur).is_gt(),
        _ => false,
    }
}

/// Parse a standard `sha256sum` file (`<64-hex>  <filename>`) into a lowercase 64-char hex string.
pub fn parse_sha256_file(raw: &str) -> Option<String> {
    let token = raw.split_whitespace().next()?.trim();
    if token.len() == 64 && token.bytes().all(|b| b.is_ascii_hexdigit()) {
        Some(token.to_ascii_lowercase())
    } else {
        None
    }
}

fn build_no_redirect_client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(12))
        .user_agent(format!("HD2MM/{CURRENT_VERSION}"))
        .build()
        .map_err(|e| e.to_string())
}

async fn safe_github_get(
    raw_url: &str,
    timeout: Duration,
    identity_encoding: bool,
) -> Result<reqwest::Response, String> {
    let mut current = safety::validate_https_host_allowlist(raw_url, &GITHUB_RELEASE_HOSTS)?;
    let client = build_no_redirect_client()?;

    for _ in 0..=MAX_REDIRECT_HOPS {
        let mut req = client.get(current.as_str()).timeout(timeout);
        if identity_encoding {
            req = req.header("Accept-Encoding", "identity");
        }
        let resp = req
            .send()
            .await
            .map_err(|e| format!("连接更新服务器失败：{e}"))?;
        let status = resp.status().as_u16();
        if matches!(status, 301 | 302 | 303 | 307 | 308) {
            let Some(loc) = resp
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|v| v.to_str().ok())
            else {
                return Ok(resp);
            };
            let next_raw = current
                .join(loc.trim())
                .map_err(|e| format!("更新重定向地址无效：{e}"))?;
            current = safety::validate_public_https_url(next_raw.as_str())?;
            continue;
        }
        return Ok(resp);
    }
    Err("更新下载重定向次数过多，已中止".to_string())
}

pub async fn check_github_release() -> Result<UpdateCheckResult, String> {
    // Hardcoded public API endpoint with no credentials attached -> standard client is safe.
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .user_agent(format!("HD2MM/{CURRENT_VERSION}"))
        .build()
        .map_err(|e| e.to_string())?;

    let url = format!("https://api.github.com/repos/{GITHUB_REPO}/releases/latest");
    let resp = client
        .get(&url)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .map_err(|e| e.to_string())?;

    if resp.status().as_u16() == 404 {
        return Ok(UpdateCheckResult {
            current_version: CURRENT_VERSION.to_string(),
            latest_version: CURRENT_VERSION.to_string(),
            has_update: false,
            release_url: format!("https://github.com/{GITHUB_REPO}/releases"),
            download_url: None,
            sha256_url: None,
            asset_name: None,
            published_at: String::new(),
            notes: "当前尚无已发布的 GitHub Release，你正在使用最新版本。".to_string(),
        });
    }

    let resp = resp.error_for_status().map_err(|e| e.to_string())?;
    let body: Value = resp.json().await.map_err(|e| e.to_string())?;

    let tag = body
        .get("tag_name")
        .and_then(|v| v.as_str())
        .unwrap_or(CURRENT_VERSION);
    let latest_clean = tag.trim().trim_start_matches(['v', 'V']).to_string();
    let default_release_url = format!("https://github.com/{GITHUB_REPO}/releases");
    let release_url = body
        .get("html_url")
        .and_then(|v| v.as_str())
        .filter(|u| safety::validate_https_host_allowlist(u, &GITHUB_RELEASE_HOSTS).is_ok())
        .map(str::to_string)
        .unwrap_or(default_release_url);
    let published_at = body
        .get("published_at")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .chars()
        .take(10)
        .collect();
    let notes = body
        .get("body")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();

    // Prefer exact `hd2mm-windows-x64.exe`, then any `.exe`, then `.zip`; also locate `.sha256`
    let mut download_url = None;
    let mut sha256_url = None;
    let mut asset_name = None;
    if let Some(assets) = body.get("assets").and_then(|v| v.as_array()) {
        let pick = |predicate: &dyn Fn(&str) -> bool| -> Option<(String, String)> {
            assets.iter().find_map(|a| {
                let name = a.get("name")?.as_str()?;
                let lower = name.to_lowercase();
                if predicate(&lower) {
                    let dl = a.get("browser_download_url")?.as_str()?;
                    if safety::validate_https_host_allowlist(dl, &GITHUB_RELEASE_HOSTS).is_ok() {
                        Some((name.to_string(), dl.to_string()))
                    } else {
                        None
                    }
                } else {
                    None
                }
            })
        };

        if let Some((n, u)) = pick(&|s| s == "hd2mm-windows-x64.exe")
            .or_else(|| pick(&|s| s.ends_with(".exe")))
            .or_else(|| pick(&|s| s.ends_with(".zip")))
        {
            asset_name = Some(n);
            download_url = Some(u);
        }

        if let Some((_, u)) = pick(&|s| s == "hd2mm-windows-x64.sha256")
            .or_else(|| pick(&|s| s.ends_with(".sha256")))
        {
            sha256_url = Some(u);
        }
    }

    Ok(UpdateCheckResult {
        current_version: CURRENT_VERSION.to_string(),
        latest_version: latest_clean.clone(),
        has_update: is_newer_version(CURRENT_VERSION, &latest_clean),
        release_url,
        download_url,
        sha256_url,
        asset_name,
        published_at,
        notes,
    })
}

/// Stream the updated Windows `.exe` into a sibling `tempfile::TempPath` beside `current_exe`,
/// verifying PE magic bytes, size bounds, and cryptographic SHA-256 digest when provided.
///
/// The returned `TempPath` has its write handle closed (ready for `self_replace::self_replace`)
/// and automatically removes the temporary file on drop.
pub async fn download_and_stage_update<F>(
    current_exe: &Path,
    download_url: &str,
    sha256_url: Option<&str>,
    mut on_progress: F,
) -> Result<TempPath, String>
where
    F: FnMut(UpdateProgressEvent),
{
    let validated_dl = safety::validate_https_host_allowlist(download_url, &GITHUB_RELEASE_HOSTS)?;
    if !validated_dl.path().to_ascii_lowercase().ends_with(".exe") {
        return Err(
            "该发布包不是可直接原位替换的 .exe 文件，请点击「查看 Release 页」手动下载"
                .to_string(),
        );
    }

    let exe_dir = current_exe
        .parent()
        .ok_or_else(|| "无法定位当前程序所在目录".to_string())?;
    let exe_name = current_exe
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "hd2mm.exe".to_string());

    // Quick writability check before spending bandwidth downloading ~16 MB
    let mut staged = tempfile::Builder::new()
        .prefix(&format!("{exe_name}.new."))
        .tempfile_in(exe_dir)
        .map_err(|e| {
            format!(
                "当前程序目录无写入权限（{}），请将 HD2MM 移至非受保护目录或点击「查看 Release 页」手动下载：{e}",
                exe_dir.display()
            )
        })?;

    on_progress(UpdateProgressEvent {
        downloaded: 0,
        total: 0,
        stage: "downloading".to_string(),
        message: "正在连接 GitHub Releases 下载新版程序...".to_string(),
    });

    let mut attempt: usize = 0;
    let (downloaded, total, computed_sha256) = loop {
        // Ensure staged file is truncated cleanly at byte 0 before each attempt.
        staged
            .as_file()
            .set_len(0)
            .map_err(|e| format!("重置更新临时文件失败：{e}"))?;
        staged
            .seek(SeekFrom::Start(0))
            .map_err(|e| format!("重置更新临时文件指针失败：{e}"))?;

        let resp_res = safe_github_get(validated_dl.as_str(), Duration::from_secs(600), true).await;
        let resp = match resp_res {
            Ok(r) => r,
            Err(err) => {
                if attempt < MAX_UPDATE_RETRIES {
                    attempt += 1;
                    let wait_secs = 1u64 << (attempt - 1);
                    on_progress(UpdateProgressEvent {
                        downloaded: 0,
                        total: 0,
                        stage: "downloading".to_string(),
                        message: format!(
                            "连接中断，{wait_secs}s 后自动重试 ({attempt}/{MAX_UPDATE_RETRIES})..."
                        ),
                    });
                    tokio::time::sleep(Duration::from_secs(wait_secs)).await;
                    continue;
                }
                return Err(err);
            }
        };

        let status = resp.status().as_u16();
        if matches!(status, 429 | 500 | 502 | 503 | 504) && attempt < MAX_UPDATE_RETRIES {
            attempt += 1;
            let wait_secs = 1u64 << (attempt - 1);
            on_progress(UpdateProgressEvent {
                downloaded: 0,
                total: 0,
                stage: "downloading".to_string(),
                message: format!(
                    "更新服务器暂时繁忙 (HTTP {status})，{wait_secs}s 后自动重试 ({attempt}/{MAX_UPDATE_RETRIES})..."
                ),
            });
            tokio::time::sleep(Duration::from_secs(wait_secs)).await;
            continue;
        }
        let resp = resp
            .error_for_status()
            .map_err(|e| format!("下载更新包失败：{e}"))?;

        let total = resp.content_length().unwrap_or(0);
        if total > MAX_UPDATE_BYTES {
            return Err("安全拦截：更新包体积超出安全上限（256 MB）".to_string());
        }

        let mut hasher = Sha256::new();
        let mut downloaded: u64 = 0;
        let mut header_buf: Vec<u8> = Vec::with_capacity(2);
        let mut last_emit = Instant::now();
        let mut stream = resp.bytes_stream();
        let mut stream_err: Option<String> = None;

        while let Some(chunk_res) = stream.next().await {
            match chunk_res {
                Ok(chunk) => {
                    if header_buf.len() < 2 {
                        let need = 2 - header_buf.len();
                        header_buf.extend_from_slice(&chunk[..need.min(chunk.len())]);
                    }
                    downloaded = downloaded.saturating_add(chunk.len() as u64);
                    if downloaded > MAX_UPDATE_BYTES {
                        return Err("安全拦截：更新包实际大小超出安全上限（256 MB）".to_string());
                    }
                    staged
                        .write_all(&chunk)
                        .map_err(|e| format!("写入更新临时文件失败：{e}"))?;
                    hasher.update(&chunk);

                    if last_emit.elapsed() >= Duration::from_millis(75)
                        || (total > 0 && downloaded >= total)
                    {
                        last_emit = Instant::now();
                        on_progress(UpdateProgressEvent {
                            downloaded,
                            total,
                            stage: "downloading".to_string(),
                            message: "正在下载新版 HD2MM...".to_string(),
                        });
                    }
                }
                Err(e) => {
                    stream_err = Some(format!("下载更新流中断：{e}"));
                    break;
                }
            }
        }

        if stream_err.is_none() && total > 0 && downloaded != total {
            stream_err = Some(format!(
                "下载更新包不完整（已接收 {downloaded} / {total} 字节）"
            ));
        }

        if let Some(err) = stream_err {
            if attempt < MAX_UPDATE_RETRIES {
                attempt += 1;
                let wait_secs = 1u64 << (attempt - 1);
                on_progress(UpdateProgressEvent {
                    downloaded: 0,
                    total,
                    stage: "downloading".to_string(),
                    message: format!(
                        "下载中断，{wait_secs}s 后自动重试 ({attempt}/{MAX_UPDATE_RETRIES})..."
                    ),
                });
                tokio::time::sleep(Duration::from_secs(wait_secs)).await;
                continue;
            }
            return Err(err);
        }

        staged
            .as_file()
            .sync_all()
            .map_err(|e| format!("刷新更新文件到磁盘失败：{e}"))?;

        if downloaded < MIN_EXE_BYTES || header_buf.as_slice() != b"MZ" {
            return Err("安全拦截：下载的文件不是有效的 Windows 可执行程序（PE 校验失败）".to_string());
        }

        break (downloaded, total, hex::encode(hasher.finalize()));
    };

    on_progress(UpdateProgressEvent {
        downloaded,
        total: total.max(downloaded),
        stage: "verifying".to_string(),
        message: "正在校验 SHA-256 完整性...".to_string(),
    });

    if let Some(hash_url) = sha256_url.filter(|s| !s.trim().is_empty()) {
        let mut sha_attempt: usize = 0;
        let text = loop {
            match safe_github_get(hash_url, Duration::from_secs(20), false).await {
                Ok(resp_sha) => {
                    let st = resp_sha.status().as_u16();
                    if matches!(st, 429 | 500 | 502 | 503 | 504) && sha_attempt < MAX_UPDATE_RETRIES
                    {
                        sha_attempt += 1;
                        tokio::time::sleep(Duration::from_secs(1u64 << (sha_attempt - 1))).await;
                        continue;
                    }
                    let resp_sha = resp_sha
                        .error_for_status()
                        .map_err(|e| format!("获取 SHA-256 校验文件失败：{e}"))?;
                    match resp_sha.text().await {
                        Ok(t) => break t,
                        Err(_) if sha_attempt < MAX_UPDATE_RETRIES => {
                            sha_attempt += 1;
                            tokio::time::sleep(Duration::from_secs(1u64 << (sha_attempt - 1)))
                                .await;
                            continue;
                        }
                        Err(e) => return Err(format!("读取 SHA-256 校验文件失败：{e}")),
                    }
                }
                Err(_) if sha_attempt < MAX_UPDATE_RETRIES => {
                    sha_attempt += 1;
                    tokio::time::sleep(Duration::from_secs(1u64 << (sha_attempt - 1))).await;
                    continue;
                }
                Err(err) => return Err(err),
            }
        };
        let expected = parse_sha256_file(&text)
            .ok_or_else(|| "SHA-256 校验文件格式无效，已中止安装".to_string())?;
        if computed_sha256 != expected {
            return Err(format!(
                "安全拦截：SHA-256 校验不匹配（期望 {}…，实际 {}…），已自动丢弃下载文件",
                &expected[..12],
                &computed_sha256[..12]
            ));
        }
    }

    // Close the write handle while retaining RAII cleanup on drop, and strip Windows
    // `FILE_ATTRIBUTE_TEMPORARY` set by `tempfile` so `self_replace` never copies it onto
    // the installed `hd2mm.exe`.
    let temp_path = staged.into_temp_path();
    clear_temporary_attribute(&temp_path);
    Ok(temp_path)
}

/// Strip `FILE_ATTRIBUTE_TEMPORARY` (`0x100`) on Windows so staged update binaries copied by
/// `self-replace` never leave the installed `hd2mm.exe` marked as a temporary file.
#[cfg(windows)]
pub fn clear_temporary_attribute(path: &Path) {
    use std::os::windows::ffi::OsStrExt;

    extern "system" {
        fn GetFileAttributesW(lp_file_name: *const u16) -> u32;
        fn SetFileAttributesW(lp_file_name: *const u16, dw_file_attributes: u32) -> i32;
    }
    const INVALID_FILE_ATTRIBUTES: u32 = u32::MAX;
    const FILE_ATTRIBUTE_NORMAL: u32 = 0x80;
    const FILE_ATTRIBUTE_TEMPORARY: u32 = 0x100;

    let wide: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    unsafe {
        let attrs = GetFileAttributesW(wide.as_ptr());
        if attrs != INVALID_FILE_ATTRIBUTES && (attrs & FILE_ATTRIBUTE_TEMPORARY) != 0 {
            let next = attrs & !FILE_ATTRIBUTE_TEMPORARY;
            let final_attrs = if next == 0 { FILE_ATTRIBUTE_NORMAL } else { next };
            let _ = SetFileAttributesW(wide.as_ptr(), final_attrs);
        }
    }
}

#[cfg(not(windows))]
pub fn clear_temporary_attribute(_path: &Path) {}

/// Attempt to restore `target_exe` from a `self-replace` relocated backup
/// (`.<stem>.*.__relocated__.exe`) if `self_replace::self_replace` failed mid-flight after
/// renaming the original binary away.
pub fn recover_relocated_exe(target_exe: &Path, search_dirs: &[PathBuf]) -> bool {
    if target_exe.is_file() {
        return true;
    }
    let Some(stem) = target_exe
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
    else {
        return false;
    };
    let prefix = format!(".{stem}.").to_ascii_lowercase();
    let suffix = ".__relocated__.exe";

    let mut newest: Option<(SystemTime, PathBuf)> = None;
    for dir in search_dirs {
        let Ok(rd) = std::fs::read_dir(dir) else {
            continue;
        };
        for entry in rd.flatten() {
            let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
            if !name.starts_with(&prefix) || !name.ends_with(suffix) {
                continue;
            }
            let path = entry.path();
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if !meta.is_file() {
                continue;
            }
            let mtime = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
            if newest.as_ref().map(|(t, _)| mtime > *t).unwrap_or(true) {
                newest = Some((mtime, path));
            }
        }
    }

    let Some((_, relocated)) = newest else {
        return false;
    };
    if std::fs::rename(&relocated, target_exe).is_ok() {
        return true;
    }
    if std::fs::copy(&relocated, target_exe).is_ok() {
        let _ = std::fs::remove_file(&relocated);
        return true;
    }
    false
}

/// Atomically replace the running executable in place via the `self-replace` crate.
/// Preserves the exact executable path so all user data, shortcuts, and `nxm://` registry
/// bindings remain intact, and schedules automatic deletion of the old binary on exit.
/// If `self_replace` fails after relocating the original binary (e.g. tight disk space or AV),
/// automatically restores the relocated binary so the installation is never left missing its `.exe`.
pub fn apply_staged_update(staged_new: &Path) -> Result<(), String> {
    let exe_before = std::env::current_exe()
        .ok()
        .and_then(|p| p.canonicalize().ok().or(Some(p)));

    match self_replace::self_replace(staged_new) {
        Ok(()) => {
            if let Some(ref exe) = exe_before {
                clear_temporary_attribute(exe);
            }
            Ok(())
        }
        Err(e) => {
            if let Some(ref exe) = exe_before {
                if !exe.exists() {
                    let mut dirs = Vec::new();
                    if let Some(parent) = exe.parent() {
                        dirs.push(parent.to_path_buf());
                    }
                    dirs.push(std::env::temp_dir());
                    if recover_relocated_exe(exe, &dirs) {
                        return Err(format!("原位替换当前程序失败，已自动恢复原版本：{e}"));
                    }
                }
            }
            Err(format!("原位替换当前程序失败：{e}"))
        }
    }
}

/// Sweep any legacy `<exe_name>.old` (from v2.2.0–v2.2.2) or stale `<exe_name>.new.*` staging
/// files beside `current_exe`. (`self-replace` manages its own hidden delete-on-close files.)
pub fn cleanup_old_exe_beside(current_exe: &Path) {
    let Some(dir) = current_exe.parent() else {
        return;
    };
    let Some(exe_name) = current_exe.file_name().map(|s| s.to_string_lossy().to_string()) else {
        return;
    };
    let old_name = format!("{exe_name}.old");
    let new_prefix = format!("{exe_name}.new.");
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in rd.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if name.eq_ignore_ascii_case(&old_name)
            || name
                .to_ascii_lowercase()
                .starts_with(&new_prefix.to_ascii_lowercase())
        {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

pub fn cleanup_old_exe_for_current() {
    if let Ok(exe) = std::env::current_exe() {
        cleanup_old_exe_beside(&exe);
    }
}

/// Wait up to 15 seconds for the previous HD2MM process (`pid`) to exit cleanly so
/// `tauri-plugin-single-instance` does not collide during an in-place update relaunch.
#[cfg(windows)]
pub fn wait_for_parent_pid(pid: u32) {
    if pid == 0 || pid == std::process::id() {
        return;
    }
    extern "system" {
        fn OpenProcess(dw_desired_access: u32, b_inherit_handle: i32, dw_process_id: u32) -> isize;
        fn WaitForSingleObject(h_handle: isize, dw_milliseconds: u32) -> u32;
        fn CloseHandle(h_object: isize) -> i32;
    }
    const SYNCHRONIZE: u32 = 0x0010_0000;
    unsafe {
        let handle = OpenProcess(SYNCHRONIZE, 0, pid);
        if handle != 0 {
            let _ = WaitForSingleObject(handle, 15_000);
            let _ = CloseHandle(handle);
        }
    }
}

#[cfg(not(windows))]
pub fn wait_for_parent_pid(_pid: u32) {
    std::thread::sleep(Duration::from_millis(500));
}

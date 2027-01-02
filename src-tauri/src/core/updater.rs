use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Duration, Instant, SystemTime};

use futures_util::StreamExt;
use regex::Regex;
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
const MAX_UPDATE_RETRIES: usize = 2;
const MAX_MIRROR_URL_LEN: usize = 256;
const MAX_HTML_PROBE_BYTES: u64 = 512 * 1024;
const MAX_SHA256_BYTES: usize = 4 * 1024;
const CHUNK_READ_IDLE_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, Copy)]
pub struct MirrorPreset {
    pub id: &'static str,
    pub base_url: &'static str,
}

/// Curated mainstream Chinese GitHub Release acceleration proxies.
/// Every mirrored binary download MUST pass cryptographic SHA-256 verification before install.
pub const CURATED_MIRRORS: [MirrorPreset; 4] = [
    MirrorPreset {
        id: "gh-proxy.com",
        base_url: "https://gh-proxy.com/",
    },
    MirrorPreset {
        id: "ghfast.top",
        base_url: "https://ghfast.top/",
    },
    MirrorPreset {
        id: "ghproxy.net",
        base_url: "https://ghproxy.net/",
    },
    MirrorPreset {
        id: "github.akams.cn",
        base_url: "https://github.akams.cn/",
    },
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DownloadRoute {
    pub label: String,
    pub mirror_base: Option<String>,
}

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

/// Normalize and validate a `github_mirror` setting value:
/// - `"auto"` (direct first + domestic mirror failover)
/// - `"direct"` (official GitHub only)
/// - Curated preset ID (`"gh-proxy.com"`, `"ghfast.top"`, `"ghproxy.net"`, `"github.akams.cn"`)
/// - Custom public `https://` mirror prefix (no credentials, no query/fragment, no private/IP host)
pub fn normalize_mirror_setting(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > MAX_MIRROR_URL_LEN {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    if matches!(lower.as_str(), "auto" | "direct") {
        return Some(lower);
    }
    if let Some(preset) = CURATED_MIRRORS.iter().find(|m| m.id == lower) {
        return Some(preset.id.to_string());
    }
    // Accept custom public HTTPS mirror prefix (matching curated base URLs normalizes to preset ID)
    let parsed = safety::validate_public_https_url(trimmed).ok()?;
    if parsed.query().is_some() || parsed.fragment().is_some() {
        return None;
    }
    let mut normalized = parsed.as_str().to_string();
    if !normalized.ends_with('/') {
        normalized.push('/');
    }
    if let Some(preset) = CURATED_MIRRORS
        .iter()
        .find(|m| m.base_url.eq_ignore_ascii_case(&normalized))
    {
        return Some(preset.id.to_string());
    }
    Some(normalized)
}

/// Wrap an official GitHub Release URL with a validated public HTTPS mirror prefix.
pub fn build_mirror_url(mirror_base: &str, github_url: &str) -> Result<String, String> {
    let validated_gh = safety::validate_https_host_allowlist(github_url, &GITHUB_RELEASE_HOSTS)?;
    let validated_base = safety::validate_public_https_url(mirror_base)?;
    if validated_base.query().is_some() || validated_base.fragment().is_some() {
        return Err("安全拦截：镜像地址不允许包含查询参数或锚点".to_string());
    }
    let mut prefix = validated_base.as_str().to_string();
    if !prefix.ends_with('/') {
        prefix.push('/');
    }
    Ok(format!("{prefix}{}", validated_gh.as_str()))
}

/// Build an ordered list of download routes according to `github_mirror`:
/// - `"direct"` -> `[GitHub Direct]`
/// - `"auto"` -> `[GitHub Direct, curated mirrors...]`
/// - Curated preset -> `[selected mirror, remaining curated mirrors..., GitHub Direct]`
/// - Custom HTTPS prefix -> `[custom mirror, GitHub Direct]` (respects user isolation choice)
pub fn resolve_route_plan(mirror_setting: &str) -> Vec<DownloadRoute> {
    let normalized =
        normalize_mirror_setting(mirror_setting).unwrap_or_else(|| "direct".to_string());
    let direct = DownloadRoute {
        label: "GitHub 官方源".to_string(),
        mirror_base: None,
    };

    if normalized == "direct" {
        return vec![direct];
    }

    let mut routes = Vec::with_capacity(CURATED_MIRRORS.len() + 1);
    if normalized == "auto" {
        routes.push(direct);
        for m in CURATED_MIRRORS {
            routes.push(DownloadRoute {
                label: m.id.to_string(),
                mirror_base: Some(m.base_url.to_string()),
            });
        }
        return routes;
    }

    if let Some(selected) = CURATED_MIRRORS.iter().find(|m| m.id == normalized) {
        routes.push(DownloadRoute {
            label: selected.id.to_string(),
            mirror_base: Some(selected.base_url.to_string()),
        });
        for m in CURATED_MIRRORS {
            if m.id != selected.id {
                routes.push(DownloadRoute {
                    label: m.id.to_string(),
                    mirror_base: Some(m.base_url.to_string()),
                });
            }
        }
        routes.push(direct);
        return routes;
    }

    // Custom validated HTTPS prefix: fail over ONLY to official GitHub Direct (never leak to
    // unrelated third-party public mirrors).
    let custom_label = url::Url::parse(&normalized)
        .ok()
        .and_then(|u| u.host_str().map(str::to_string))
        .unwrap_or_else(|| "自定义镜像".to_string());
    routes.push(DownloadRoute {
        label: custom_label,
        mirror_base: Some(normalized),
    });
    routes.push(direct);
    routes
}

/// Build the ordered list of independent origins allowed to vouch for the expected SHA-256 digest.
///
/// - When the binary came directly from official GitHub (`binary_route.mirror_base.is_none()`),
///   official GitHub itself is authoritative.
/// - When the binary came from a third-party mirror, **never trust that same mirror alone**:
///   prefer official GitHub first, then independent mirrors on distinct hosts (`mirror_base != binary_route.mirror_base`).
pub fn independent_hash_routes(
    binary_route: &DownloadRoute,
    all_routes: &[DownloadRoute],
) -> Vec<DownloadRoute> {
    let direct = DownloadRoute {
        label: "GitHub 官方源".to_string(),
        mirror_base: None,
    };
    if binary_route.mirror_base.is_none() {
        return vec![direct];
    }

    let mut out = vec![direct];
    for r in all_routes {
        if r.mirror_base.is_some()
            && r.mirror_base != binary_route.mirror_base
            && !out.iter().any(|existing| existing.mirror_base == r.mirror_base)
        {
            out.push(r.clone());
        }
    }
    // If the user configured a custom mirror (`[custom, direct]`), curated mirrors can still act
    // as independent secondary hash verifiers only if direct GitHub is blocked? No — honor custom
    // isolation strictly: only official GitHub Direct vouches for a custom mirror!
    out
}

fn release_tag_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        let escaped_repo = regex::escape(GITHUB_REPO);
        Regex::new(&format!(
            r"(?i)/{escaped_repo}/releases/tag/(v\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?)"
        ))
        .unwrap()
    })
}

/// Extract the highest valid SemVer release tag (`vX.Y.Z`) from a GitHub redirect URL or HTML body.
pub fn extract_release_tag_from_text(text: &str) -> Option<String> {
    let mut best: Option<(semver::Version, String)> = None;
    for cap in release_tag_regex().captures_iter(text) {
        let Some(tag_m) = cap.get(1) else {
            continue;
        };
        let clean = tag_m.as_str().trim_start_matches(['v', 'V']);
        let Some(ver) = parse_version(clean) else {
            continue;
        };
        let is_newer = best
            .as_ref()
            .map(|(cur, _)| ver.cmp_precedence(cur).is_gt())
            .unwrap_or(true);
        if is_newer {
            best = Some((ver, clean.to_string()));
        }
    }
    best.map(|(_, s)| s)
}

fn build_no_redirect_client(connect_timeout: Duration) -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(connect_timeout)
        .user_agent(format!("HD2MM/{CURRENT_VERSION}"))
        .build()
        .map_err(|e| e.to_string())
}

/// Perform a validated HTTPS GET with explicit per-hop redirect validation (anti-SSRF).
/// Returns `(final_url, response)`.
async fn safe_routed_get(
    raw_url: &str,
    require_github_initial_host: bool,
    connect_timeout: Duration,
    timeout: Duration,
    identity_encoding: bool,
) -> Result<(url::Url, reqwest::Response), String> {
    let mut current = if require_github_initial_host {
        safety::validate_https_host_allowlist(raw_url, &GITHUB_RELEASE_HOSTS)?
    } else {
        safety::validate_public_https_url(raw_url)?
    };
    let client = build_no_redirect_client(connect_timeout)?;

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
                return Ok((current, resp));
            };
            let next_raw = current
                .join(loc.trim())
                .map_err(|e| format!("更新重定向地址无效：{e}"))?;
            current = safety::validate_public_https_url(next_raw.as_str())?;
            continue;
        }
        return Ok((current, resp));
    }
    Err("更新下载重定向次数过多，已中止".to_string())
}

/// Check latest release on GitHub. Tries official `api.github.com` first for rich release notes,
/// and when `mirror_setting != "direct"` falls back through domestic mirrors querying
/// `releases/latest` so mainland China users can still discover updates reliably.
pub async fn check_github_release_with_mirror(
    mirror_setting: &str,
) -> Result<UpdateCheckResult, String> {
    let normalized =
        normalize_mirror_setting(mirror_setting).unwrap_or_else(|| "direct".to_string());
    let api_timeout = if normalized == "direct" {
        Duration::from_secs(10)
    } else {
        Duration::from_secs(6)
    };

    match check_github_api_direct(api_timeout).await {
        Ok(res) => Ok(res),
        Err(api_err) => {
            if normalized == "direct" {
                return Err(api_err);
            }
            // Fall back through mirror routes resolving `releases/latest` tag
            let latest_page = format!("https://github.com/{GITHUB_REPO}/releases/latest");
            let routes = resolve_route_plan(&normalized);
            let mut last_err = api_err;
            for route in routes {
                let Some(ref mirror_base) = route.mirror_base else {
                    continue;
                };
                let Ok(probe_url) = build_mirror_url(mirror_base, &latest_page) else {
                    continue;
                };
                match probe_release_via_mirror(&probe_url, &route.label).await {
                    Ok(res) => return Ok(res),
                    Err(e) => last_err = e,
                }
            }
            Err(last_err)
        }
    }
}

async fn check_github_api_direct(timeout: Duration) -> Result<UpdateCheckResult, String> {
    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(5))
        .timeout(timeout)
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

async fn probe_release_via_mirror(
    probe_url: &str,
    mirror_label: &str,
) -> Result<UpdateCheckResult, String> {
    let (final_url, resp) = safe_routed_get(
        probe_url,
        false,
        Duration::from_secs(6),
        Duration::from_secs(10),
        false,
    )
    .await?;

    let mut discovered_version = extract_release_tag_from_text(final_url.as_str());
    if discovered_version.is_none() && resp.status().is_success() {
        // Bounded read of HTML response to locate `/releases/tag/vX.Y.Z`
        let mut buf: Vec<u8> = Vec::new();
        let mut stream = resp.bytes_stream();
        while let Some(chunk_res) = stream.next().await {
            let chunk = chunk_res.map_err(|e| format!("读取镜像版本页失败：{e}"))?;
            let remaining = (MAX_HTML_PROBE_BYTES as usize).saturating_sub(buf.len());
            if remaining == 0 {
                break;
            }
            buf.extend_from_slice(&chunk[..chunk.len().min(remaining)]);
            if buf.len() >= MAX_HTML_PROBE_BYTES as usize {
                break;
            }
        }
        let html = String::from_utf8_lossy(&buf);
        discovered_version = extract_release_tag_from_text(&html);
    }

    let latest_clean = discovered_version
        .ok_or_else(|| format!("镜像 {mirror_label} 未返回有效的 Release 版本信息"))?;
    let tag = format!("v{latest_clean}");
    let release_url = format!("https://github.com/{GITHUB_REPO}/releases/tag/{tag}");
    let download_url =
        format!("https://github.com/{GITHUB_REPO}/releases/download/{tag}/hd2mm-windows-x64.exe");
    let sha256_url =
        format!("https://github.com/{GITHUB_REPO}/releases/download/{tag}/hd2mm-windows-x64.sha256");

    Ok(UpdateCheckResult {
        current_version: CURRENT_VERSION.to_string(),
        latest_version: latest_clean.clone(),
        has_update: is_newer_version(CURRENT_VERSION, &latest_clean),
        release_url,
        download_url: Some(download_url),
        sha256_url: Some(sha256_url),
        asset_name: Some("hd2mm-windows-x64.exe".to_string()),
        published_at: String::new(),
        // Leave `notes` empty so the frontend renders its localized default notes cleanly in both zh-CN & en-US.
        notes: String::new(),
    })
}

/// Read a bounded UTF-8 response body (capped at `max_bytes` to prevent gzip/stream OOM on
/// untrusted mirrors).
async fn read_bounded_response_text(
    resp: reqwest::Response,
    max_bytes: usize,
) -> Result<String, String> {
    if let Some(len) = resp.content_length() {
        if len > max_bytes as u64 {
            return Err(format!("安全拦截：校验响应体积超出上限（{max_bytes} 字节）"));
        }
    }
    let mut buf: Vec<u8> = Vec::new();
    let mut stream = resp.bytes_stream();
    while let Some(chunk_res) = tokio::time::timeout(CHUNK_READ_IDLE_TIMEOUT, stream.next())
        .await
        .map_err(|_| "读取校验文件超时".to_string())?
    {
        let chunk = chunk_res.map_err(|e| format!("读取校验文件失败：{e}"))?;
        if buf.len().saturating_add(chunk.len()) > max_bytes {
            return Err(format!("安全拦截：校验文件实际大小超出上限（{max_bytes} 字节）"));
        }
        buf.extend_from_slice(&chunk);
    }
    String::from_utf8(buf).map_err(|_| "校验文件不是有效 UTF-8 文本".to_string())
}

async fn fetch_expected_sha256(
    sha256_url: &str,
    binary_route: &DownloadRoute,
    all_routes: &[DownloadRoute],
) -> Result<String, String> {
    let candidates = independent_hash_routes(binary_route, all_routes);
    let mut last_err = "未能从独立校验源获取有效 SHA-256 校验值".to_string();

    for route in candidates {
        let req_url = match route.mirror_base {
            Some(ref base) => match build_mirror_url(base, sha256_url) {
                Ok(u) => u,
                Err(e) => {
                    last_err = e;
                    continue;
                }
            },
            None => sha256_url.to_string(),
        };
        let is_direct = route.mirror_base.is_none();
        let conn_timeout = if is_direct {
            Duration::from_secs(5)
        } else {
            Duration::from_secs(8)
        };
        // Pass `identity_encoding = true` + hard 4 KiB cap so untrusted mirrors cannot gzip-bomb.
        match safe_routed_get(&req_url, is_direct, conn_timeout, Duration::from_secs(15), true)
            .await
        {
            Ok((_, resp)) if resp.status().is_success() => {
                match read_bounded_response_text(resp, MAX_SHA256_BYTES).await {
                    Ok(text) => {
                        if let Some(hash) = parse_sha256_file(&text) {
                            return Ok(hash);
                        }
                        last_err = format!("{} 返回的 SHA-256 校验文件格式无效", route.label);
                    }
                    Err(e) => last_err = format!("{}：{e}", route.label),
                }
            }
            Ok((_, resp)) => {
                last_err = format!("{} 返回 HTTP {}", route.label, resp.status().as_u16());
            }
            Err(e) => last_err = e,
        }
    }
    Err(last_err)
}

/// Mirror-aware zero-trust updater download:
/// - Routes through `resolve_route_plan(mirror_setting)` with automatic failover and 30s chunk-idle guard.
/// - Enforces **independent-origin SHA-256 verification** on every mirrored `.exe` (stripping all
///   mirror routes if `sha256_url` is absent, and requiring the expected digest to come from either
///   official GitHub Direct or a distinct independent mirror host rather than the binary's own mirror).
pub async fn download_and_stage_update_with_mirror<F>(
    current_exe: &Path,
    download_url: &str,
    sha256_url: Option<&str>,
    mirror_setting: &str,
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

    let clean_sha_url = sha256_url
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|u| safety::validate_https_host_allowlist(u, &GITHUB_RELEASE_HOSTS))
        .transpose()?;

    let exe_dir = current_exe
        .parent()
        .ok_or_else(|| "无法定位当前程序所在目录".to_string())?;
    let exe_name = current_exe
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "hd2mm.exe".to_string());

    let mut staged = tempfile::Builder::new()
        .prefix(&format!("{exe_name}.new."))
        .tempfile_in(exe_dir)
        .map_err(|e| {
            format!(
                "当前程序目录无写入权限（{}），请将 HD2MM 移至非受保护目录或点击「查看 Release 页」手动下载：{e}",
                exe_dir.display()
            )
        })?;

    let mut routes = resolve_route_plan(mirror_setting);
    // Zero-trust gate: when a release lacks a `.sha256` file, strip every third-party mirror route
    // so only official GitHub Direct (HTTPS) is ever used without an independent digest.
    if clean_sha_url.is_none() {
        routes.retain(|r| r.mirror_base.is_none());
    }

    let mut last_error = "下载更新包失败".to_string();
    let total_routes = routes.len();

    for (route_idx, route) in routes.iter().enumerate() {
        let req_url = match route.mirror_base {
            Some(ref base) => match build_mirror_url(base, validated_dl.as_str()) {
                Ok(u) => u,
                Err(e) => {
                    last_error = e;
                    continue;
                }
            },
            None => validated_dl.as_str().to_string(),
        };
        let is_direct = route.mirror_base.is_none();
        let conn_timeout = if total_routes > 1 {
            Duration::from_secs(8)
        } else {
            Duration::from_secs(12)
        };

        on_progress(UpdateProgressEvent {
            downloaded: 0,
            total: 0,
            stage: "downloading".to_string(),
            message: format!("正在连接 {} 下载新版程序...", route.label),
        });

        let mut attempt: usize = 0;
        let route_dl = loop {
            staged
                .as_file()
                .set_len(0)
                .map_err(|e| format!("重置更新临时文件失败：{e}"))?;
            staged
                .seek(SeekFrom::Start(0))
                .map_err(|e| format!("重置更新临时文件指针失败：{e}"))?;

            let resp_res = safe_routed_get(
                &req_url,
                is_direct,
                conn_timeout,
                Duration::from_secs(600),
                true,
            )
            .await;
            let resp = match resp_res {
                Ok((_, r)) => r,
                Err(err) => {
                    if attempt < MAX_UPDATE_RETRIES && total_routes == 1 {
                        attempt += 1;
                        let wait_secs = 1u64 << (attempt - 1);
                        on_progress(UpdateProgressEvent {
                            downloaded: 0,
                            total: 0,
                            stage: "downloading".to_string(),
                            message: format!(
                                "{} 连接中断，{wait_secs}s 后重试 ({attempt}/{MAX_UPDATE_RETRIES})...",
                                route.label
                            ),
                        });
                        tokio::time::sleep(Duration::from_secs(wait_secs)).await;
                        continue;
                    }
                    break Err(format!("{}：{err}", route.label));
                }
            };

            let status = resp.status().as_u16();
            if matches!(status, 429 | 500 | 502 | 503 | 504) {
                if attempt < MAX_UPDATE_RETRIES && total_routes == 1 {
                    attempt += 1;
                    let wait_secs = 1u64 << (attempt - 1);
                    tokio::time::sleep(Duration::from_secs(wait_secs)).await;
                    continue;
                }
                break Err(format!("{} 返回 HTTP {status}", route.label));
            }
            let resp = match resp.error_for_status() {
                Ok(r) => r,
                Err(e) => break Err(format!("{} 下载失败：{e}", route.label)),
            };

            let total = resp.content_length().unwrap_or(0);
            if total > MAX_UPDATE_BYTES {
                break Err(format!("安全拦截：{} 响应体积超出上限（256 MB）", route.label));
            }

            let mut hasher = Sha256::new();
            let mut downloaded: u64 = 0;
            let mut header_buf: Vec<u8> = Vec::with_capacity(2);
            let mut last_emit = Instant::now();
            let mut stream = resp.bytes_stream();
            let mut stream_err: Option<String> = None;

            loop {
                let next_chunk = match tokio::time::timeout(CHUNK_READ_IDLE_TIMEOUT, stream.next())
                    .await
                {
                    Ok(item) => item,
                    Err(_) => {
                        stream_err = Some(format!("{} 下载无响应（30s 超时）", route.label));
                        break;
                    }
                };
                let Some(chunk_res) = next_chunk else {
                    break;
                };
                match chunk_res {
                    Ok(chunk) => {
                        if header_buf.len() < 2 {
                            let need = 2 - header_buf.len();
                            header_buf.extend_from_slice(&chunk[..need.min(chunk.len())]);
                        }
                        downloaded = downloaded.saturating_add(chunk.len() as u64);
                        if downloaded > MAX_UPDATE_BYTES {
                            stream_err = Some(format!(
                                "安全拦截：{} 实际下载体积超出上限（256 MB）",
                                route.label
                            ));
                            break;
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
                                message: format!("正在通过 {} 下载新版 HD2MM...", route.label),
                            });
                        }
                    }
                    Err(e) => {
                        stream_err = Some(format!("{} 下载流中断：{e}", route.label));
                        break;
                    }
                }
            }

            if stream_err.is_none() && total > 0 && downloaded != total {
                stream_err = Some(format!(
                    "{} 下载不完整（已接收 {downloaded} / {total} 字节）",
                    route.label
                ));
            }

            if let Some(err) = stream_err {
                if attempt < MAX_UPDATE_RETRIES && total_routes == 1 {
                    attempt += 1;
                    let wait_secs = 1u64 << (attempt - 1);
                    tokio::time::sleep(Duration::from_secs(wait_secs)).await;
                    continue;
                }
                break Err(err);
            }

            staged
                .as_file()
                .sync_all()
                .map_err(|e| format!("刷新更新文件到磁盘失败：{e}"))?;

            if downloaded < MIN_EXE_BYTES || header_buf.as_slice() != b"MZ" {
                break Err(format!(
                    "安全拦截：{} 返回的不是有效 Windows 可执行程序（PE 校验失败）",
                    route.label
                ));
            }

            break Ok((downloaded, total, hex::encode(hasher.finalize())));
        };

        let (downloaded, total, computed_sha256) = match route_dl {
            Ok(tuple) => tuple,
            Err(err) => {
                last_error = err;
                if route_idx + 1 < total_routes {
                    on_progress(UpdateProgressEvent {
                        downloaded: 0,
                        total: 0,
                        stage: "downloading".to_string(),
                        message: format!(
                            "{} 不可用，正在自动切换至 {}...",
                            route.label,
                            routes[route_idx + 1].label
                        ),
                    });
                }
                continue;
            }
        };

        on_progress(UpdateProgressEvent {
            downloaded,
            total: total.max(downloaded),
            stage: "verifying".to_string(),
            message: format!("正在校验 SHA-256 完整性（来源：{}）...", route.label),
        });

        if let Some(ref hash_url) = clean_sha_url {
            match fetch_expected_sha256(hash_url.as_str(), route, &routes).await {
                Ok(expected) => {
                    if computed_sha256 != expected {
                        last_error = format!(
                            "安全拦截：{} 的 SHA-256 校验不匹配（期望 {}…，实际 {}…）",
                            route.label,
                            &expected[..12],
                            &computed_sha256[..12]
                        );
                        if route_idx + 1 < total_routes {
                            on_progress(UpdateProgressEvent {
                                downloaded: 0,
                                total: 0,
                                stage: "downloading".to_string(),
                                message: format!(
                                    "{} 校验不匹配，自动切换至 {}...",
                                    route.label,
                                    routes[route_idx + 1].label
                                ),
                            });
                        }
                        continue;
                    }
                }
                Err(err) => {
                    last_error = err;
                    if route_idx + 1 < total_routes {
                        continue;
                    }
                    return Err(last_error);
                }
            }
        }

        // All integrity checks passed — finalize staged temp binary and clear TEMP attribute.
        let temp_path = staged.into_temp_path();
        clear_temporary_attribute(&temp_path);
        return Ok(temp_path);
    }

    Err(last_error)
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

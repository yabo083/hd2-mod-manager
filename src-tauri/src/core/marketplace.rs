use std::collections::HashSet;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use futures_util::StreamExt;
use regex::Regex;
use scraper::{Html, Selector};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha1::{Digest, Sha1};
use url::Url;
use uuid::Uuid;

use crate::core::auth::{extract_cookie_smart, AyakaAuth, NexusAuth};
use crate::core::image_cache::ImageCacheService;
use crate::core::importer;
use crate::core::models::ImportResult;
use crate::core::paths::AppPaths;
use crate::core::repository::{self, sanitize_name};
use crate::core::safety;
use crate::core::store;

const AYAKA_HOSTS: [&str; 1] = ["ayakamods.com"];
const COVER_HOSTS: [&str; 2] = ["nexusmods.com", "ayakamods.com"];
const MAX_REDIRECT_HOPS: usize = 10;

pub struct NexusSearchQuery<'a> {
    pub query: &'a str,
    pub category: &'a str,
    pub sort: &'a str,
    pub page: usize,
    pub page_size: usize,
    pub include_adult: bool,
}

pub const NEXUS_GRAPHQL_URL: &str = "https://api.nexusmods.com/v2/graphql";
pub const NEXUS_REST_BASE: &str = "https://api.nexusmods.com/v1";
pub const NEXUS_GAME_DOMAIN: &str = "helldivers2";
pub const NEXUS_GAME_ID: i64 = 6119;

pub const AYAKA_BASE: &str = "https://ayakamods.com";
pub const AYAKA_HD2_PATH: &str = "/games/helldivers-2.119/";

pub const USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RemoteFile {
    pub file_id: String,
    pub name: String,
    pub version: String,
    pub size_bytes: u64,
    pub category: String,
    pub download_url: String,
    pub description: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RemoteMod {
    pub source: String,
    pub remote_id: String,
    pub name: String,
    pub author: String,
    pub summary: String,
    pub version: String,
    pub picture_url: String,
    pub cached_cover_path: Option<String>,
    pub page_url: String,
    pub downloads: u64,
    pub endorsements: u64,
    pub updated_at: String,
    pub category: String,
    pub adult_content: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchPage {
    pub source: String,
    pub items: Vec<RemoteMod>,
    pub page: usize,
    pub total_count: usize,
    pub has_next: bool,
}

/// Shared HTTP/2 connection-pooled client with automatic redirects DISABLED (`Policy::none()`).
/// All API calls (`api.nexusmods.com`, `ayakamods.com/api`) never follow unvalidated redirects
/// (preventing custom `apikey`/`XF-Api-Key`/`Cookie` header leaks), and GET endpoints that may
/// legitimately redirect route through [`send_safe_get_with_redirects`].
fn shared_http_client() -> Result<&'static reqwest::Client, String> {
    static CLIENT: OnceLock<Result<reqwest::Client, String>> = OnceLock::new();
    CLIENT
        .get_or_init(|| {
            reqwest::Client::builder()
                .user_agent(USER_AGENT)
                .redirect(reqwest::redirect::Policy::none())
                .connect_timeout(Duration::from_secs(10))
                .pool_idle_timeout(Duration::from_secs(90))
                .pool_max_idle_per_host(12)
                .tcp_keepalive(Duration::from_secs(30))
                .build()
                .map_err(|e| e.to_string())
        })
        .as_ref()
        .map_err(|e| e.clone())
}

/// Perform an HTTPS GET with manual redirect handling so that:
/// 1. Every hop is validated as a public `https://` domain (blocking SSRF & HTTP downgrades).
/// 2. `Cookie` and `XF-Api-Key` are attached ONLY when the current hop's host matches
///    `auth_allowed_hosts` — cross-host redirects automatically strip all credentials.
async fn send_safe_get_with_redirects(
    initial_url: Url,
    timeout: Duration,
    cookie: Option<&str>,
    api_key: Option<&str>,
    auth_allowed_hosts: &[&str],
) -> Result<reqwest::Response, String> {
    send_safe_get_with_redirects_headers(
        initial_url,
        timeout,
        cookie,
        api_key,
        auth_allowed_hosts,
        &[],
    )
    .await
}

async fn send_safe_get_with_redirects_headers(
    initial_url: Url,
    timeout: Duration,
    cookie: Option<&str>,
    api_key: Option<&str>,
    auth_allowed_hosts: &[&str],
    extra_headers: &[(&str, &str)],
) -> Result<reqwest::Response, String> {
    let client = shared_http_client()?;
    let mut current = initial_url;
    for _ in 0..=MAX_REDIRECT_HOPS {
        let mut req = client.get(current.as_str()).timeout(timeout);
        if !auth_allowed_hosts.is_empty()
            && safety::host_matches_allowlist(&current, auth_allowed_hosts)
        {
            if let Some(ck) = cookie.filter(|s| !s.trim().is_empty()) {
                req = req.header("Cookie", ck.trim());
            }
            if let Some(ak) = api_key.filter(|s| !s.trim().is_empty()) {
                req = req.header("XF-Api-Key", ak.trim());
            }
        }
        for (k, v) in extra_headers {
            req = req.header(*k, *v);
        }

        let resp = req.send().await.map_err(|e| e.to_string())?;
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
                .map_err(|e| format!("无效的重定向地址：{e}"))?;
            current = safety::validate_public_https_url(next_raw.as_str())?;
            continue;
        }
        return Ok(resp);
    }
    Err("重定向次数过多，已中止请求".to_string())
}

/// Derive the official Nexus Mods CDN thumbnail URL from a full-size cover image URL.
/// Returns `None` for non-Nexus URLs or URLs that are already thumbnails.
pub fn nexus_thumbnail_candidate(url: &str) -> Option<String> {
    let mut parsed = Url::parse(url).ok()?;
    let host = parsed.host_str()?.to_ascii_lowercase();
    if host != "staticdelivery.nexusmods.com" {
        return None;
    }
    let path = parsed.path().to_string();
    if path.contains("/thumbnails/") {
        return None;
    }
    // Standard Nexus cover path: /mods/<gameId>/images/<modId>/<file>
    let marker = "/images/";
    let idx = path.find(marker)?;
    if !path.starts_with("/mods/") {
        return None;
    }
    let next_path = format!(
        "{}/images/thumbnails/{}",
        &path[..idx],
        &path[idx + marker.len()..]
    );
    parsed.set_path(&next_path);
    Some(parsed.to_string())
}

// ============================================================================
// Nexus Mods
// ============================================================================

pub async fn validate_nexus_key(api_key: &str) -> Result<NexusAuth, String> {
    let key = api_key.trim();
    if key.is_empty() {
        return Err("请输入 Nexus Mods Personal API Key".to_string());
    }
    let client = shared_http_client()?;
    let resp = client
        .get(format!("{NEXUS_REST_BASE}/users/validate.json"))
        .timeout(Duration::from_secs(15))
        .header("apikey", key)
        .header("Accept", "application/json")
        .send()
        .await
        .map_err(|e| e.to_string())?;

    if resp.status().as_u16() == 401 {
        return Err("API Key 无效或已过期，请重新复制验证".to_string());
    }
    let resp = resp.error_for_status().map_err(|e| e.to_string())?;
    let data: Value = resp.json().await.map_err(|e| e.to_string())?;

    Ok(NexusAuth {
        api_key: key.to_string(),
        username: data.get("name").and_then(|v| v.as_str()).unwrap_or("").to_string(),
        user_id: data.get("user_id").and_then(|v| v.as_i64()).unwrap_or(0),
        is_premium: data.get("is_premium").and_then(|v| v.as_bool()).unwrap_or(false),
        avatar_url: data.get("profile_url").and_then(|v| v.as_str()).unwrap_or("").to_string(),
    })
}

pub async fn search_nexus(
    auth: &NexusAuth,
    cache: &ImageCacheService,
    params: &NexusSearchQuery<'_>,
) -> Result<SearchPage, String> {
    let query = params.query;
    let category = params.category;
    let sort = params.sort;
    let page = params.page.max(1);
    let page_size = params.page_size;
    let include_adult = params.include_adult;
    let sort_json = match sort {
        "downloads" => json!([{ "downloads": { "direction": "DESC" } }]),
        "endorsements" => json!([{ "endorsements": { "direction": "DESC" } }]),
        _ => json!([{ "updatedAt": { "direction": "DESC" } }]),
    };

    let mut filter = serde_json::Map::new();
    filter.insert(
        "gameDomainName".to_string(),
        json!([{ "value": NEXUS_GAME_DOMAIN, "op": "EQUALS" }]),
    );
    if !include_adult {
        filter.insert("adultContent".to_string(), json!([{ "value": false, "op": "EQUALS" }]));
    }
    let cat = category.trim();
    if !cat.is_empty() && cat != "__ALL__" {
        filter.insert("categoryName".to_string(), json!([{ "value": cat, "op": "EQUALS" }]));
    }
    let q = query.trim();
    if !q.is_empty() {
        filter.insert("name".to_string(), json!([{ "value": q, "op": "WILDCARD" }]));
    }

    let gql = r#"
        query SearchHD2Mods($filter: ModsFilter, $sort: [ModsSort!], $count: Int, $offset: Int) {
          mods(filter: $filter, sort: $sort, count: $count, offset: $offset) {
            totalCount
            nodes {
              modId
              name
              author
              summary
              version
              pictureUrl
              endorsements
              downloads
              updatedAt
              adultContent
              modCategory { name }
            }
          }
        }
    "#;

    let offset = page.saturating_sub(1) * page_size;
    let client = shared_http_client()?;
    let mut req = client
        .post(NEXUS_GRAPHQL_URL)
        .timeout(Duration::from_secs(18))
        .header("Accept", "application/json")
        .header("Application-Name", "HD2MM")
        .header("Application-Version", "1.0.0")
        .json(&json!({
            "query": gql,
            "variables": {
                "filter": Value::Object(filter),
                "sort": sort_json,
                "count": page_size,
                "offset": offset
            }
        }));
    if auth.is_logged_in() {
        req = req.header("apikey", auth.api_key.trim());
    }

    let body: Value = req
        .send()
        .await
        .map_err(|e| e.to_string())?
        .error_for_status()
        .map_err(|e| e.to_string())?
        .json()
        .await
        .map_err(|e| e.to_string())?;

    if let Some(errs) = body.get("errors").and_then(|v| v.as_array()) {
        if let Some(first) = errs.first() {
            return Err(first
                .get("message")
                .and_then(|m| m.as_str())
                .unwrap_or("Nexus GraphQL 查询失败")
                .to_string());
        }
    }

    let mods_block = body.get("data").and_then(|d| d.get("mods"));
    let total_count = mods_block
        .and_then(|m| m.get("totalCount"))
        .and_then(|v| v.as_u64())
        .unwrap_or(0) as usize;
    let nodes = mods_block
        .and_then(|m| m.get("nodes"))
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();

    let mut items = Vec::with_capacity(nodes.len());
    for n in nodes {
        let mod_id = n
            .get("modId")
            .and_then(|v| v.as_i64())
            .map(|id| id.to_string())
            .unwrap_or_default();
        let picture_url = n
            .get("pictureUrl")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let cached_cover_path = if !picture_url.is_empty() {
            cache
                .get_cached_path(&picture_url)
                .map(|p| p.to_string_lossy().to_string())
        } else {
            None
        };
        let updated_at = n
            .get("updatedAt")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .chars()
            .take(10)
            .collect();

        items.push(RemoteMod {
            source: "nexus".to_string(),
            remote_id: mod_id.clone(),
            name: n
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or("未命名")
                .to_string(),
            author: n.get("author").and_then(|v| v.as_str()).unwrap_or("").to_string(),
            summary: n.get("summary").and_then(|v| v.as_str()).unwrap_or("").to_string(),
            version: n.get("version").and_then(|v| v.as_str()).unwrap_or("").to_string(),
            picture_url,
            cached_cover_path,
            page_url: format!("https://www.nexusmods.com/{NEXUS_GAME_DOMAIN}/mods/{mod_id}"),
            downloads: n.get("downloads").and_then(|v| v.as_u64()).unwrap_or(0),
            endorsements: n.get("endorsements").and_then(|v| v.as_u64()).unwrap_or(0),
            updated_at,
            category: n
                .get("modCategory")
                .and_then(|c| c.get("name"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            adult_content: n
                .get("adultContent")
                .and_then(|v| v.as_bool())
                .unwrap_or(false),
        });
    }

    let has_next = (offset + items.len()) < total_count;
    Ok(SearchPage {
        source: "nexus".to_string(),
        items,
        page,
        total_count,
        has_next,
    })
}

pub async fn get_nexus_mod_files(auth: &NexusAuth, mod_id: &str) -> Result<Vec<RemoteFile>, String> {
    let mid: i64 = mod_id.parse().map_err(|_| "无效的 Mod ID".to_string())?;
    let gql = r#"
        query ModFiles($modId: ID!, $gameId: ID!) {
          modFiles(modId: $modId, gameId: $gameId) {
            fileId
            name
            version
            sizeInBytes
            category
            description
          }
        }
    "#;
    let client = shared_http_client()?;
    let mut req = client
        .post(NEXUS_GRAPHQL_URL)
        .timeout(Duration::from_secs(18))
        .json(&json!({
        "query": gql,
        "variables": { "modId": mid, "gameId": NEXUS_GAME_ID }
    }));
    if auth.is_logged_in() {
        req = req.header("apikey", auth.api_key.trim());
    }
    let body: Value = req
        .send()
        .await
        .map_err(|e| e.to_string())?
        .error_for_status()
        .map_err(|e| e.to_string())?
        .json()
        .await
        .map_err(|e| e.to_string())?;

    let raw = body
        .get("data")
        .and_then(|d| d.get("modFiles"))
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();

    let mut files = Vec::new();
    for f in &raw {
        let cat = f.get("category").and_then(|v| v.as_str()).unwrap_or("");
        if matches!(
            cat.to_uppercase().as_str(),
            "OLD_VERSION" | "ARCHIVED" | "REMOVED" | "DELETED"
        ) {
            continue;
        }
        files.push(parse_nexus_file(f));
    }
    if files.is_empty() && !raw.is_empty() {
        for f in raw.iter().rev().take(5).rev() {
            files.push(parse_nexus_file(f));
        }
    }
    files.sort_by(|a, b| {
        let pa = if a.category.eq_ignore_ascii_case("MAIN") { 0 } else { 1 };
        let pb = if b.category.eq_ignore_ascii_case("MAIN") { 0 } else { 1 };
        pa.cmp(&pb).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    Ok(files)
}

fn parse_nexus_file(f: &Value) -> RemoteFile {
    let fid = f
        .get("fileId")
        .map(|v| match v {
            Value::Number(n) => n.to_string(),
            Value::String(s) => s.clone(),
            _ => String::new(),
        })
        .unwrap_or_default();
    let size_bytes = f
        .get("sizeInBytes")
        .map(|v| match v {
            Value::Number(n) => n.as_u64().unwrap_or(0),
            Value::String(s) => s.parse::<u64>().unwrap_or(0),
            _ => 0,
        })
        .unwrap_or(0);
    RemoteFile {
        file_id: fid.clone(),
        name: f
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or(&fid)
            .to_string(),
        version: f.get("version").and_then(|v| v.as_str()).unwrap_or("").to_string(),
        size_bytes,
        category: f.get("category").and_then(|v| v.as_str()).unwrap_or("").to_string(),
        download_url: String::new(),
        description: f
            .get("description")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string(),
    }
}

pub async fn get_nexus_mod_info(auth: &NexusAuth, mod_id: &str) -> Option<RemoteMod> {
    if !auth.is_logged_in() {
        return None;
    }
    let client = shared_http_client().ok()?;
    let resp = client
        .get(format!("{NEXUS_REST_BASE}/games/{NEXUS_GAME_DOMAIN}/mods/{mod_id}.json"))
        .timeout(Duration::from_secs(12))
        .header("apikey", auth.api_key.trim())
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let d: Value = resp.json().await.ok()?;
    Some(RemoteMod {
        source: "nexus".to_string(),
        remote_id: mod_id.to_string(),
        name: d
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or("Nexus Mod")
            .to_string(),
        author: d.get("author").and_then(|v| v.as_str()).unwrap_or("").to_string(),
        summary: d.get("summary").and_then(|v| v.as_str()).unwrap_or("").to_string(),
        version: d.get("version").and_then(|v| v.as_str()).unwrap_or("").to_string(),
        picture_url: d.get("picture_url").and_then(|v| v.as_str()).unwrap_or("").to_string(),
        cached_cover_path: None,
        page_url: format!("https://www.nexusmods.com/{NEXUS_GAME_DOMAIN}/mods/{mod_id}"),
        downloads: 0,
        endorsements: 0,
        updated_at: String::new(),
        category: String::new(),
        adult_content: false,
    })
}

pub async fn resolve_nexus_download_url(
    auth: &NexusAuth,
    mod_id: &str,
    file_id: &str,
    nxm_key: Option<&str>,
    nxm_expires: Option<&str>,
) -> Result<String, String> {
    if !auth.is_logged_in() {
        return Err("请先在「账号与设置」中授权登录 Nexus Mods".to_string());
    }
    let client = shared_http_client()?;
    let mut req = client
        .get(format!(
            "{NEXUS_REST_BASE}/games/{NEXUS_GAME_DOMAIN}/mods/{mod_id}/files/{file_id}/download_link.json"
        ))
        .timeout(Duration::from_secs(15))
        .header("apikey", auth.api_key.trim())
        .header("Accept", "application/json");
    if let (Some(k), Some(exp)) = (nxm_key, nxm_expires) {
        req = req.query(&[("key", k), ("expires", exp)]);
    }

    let resp = req.send().await.map_err(|e| e.to_string())?;
    if resp.status().as_u16() == 403 {
        return Err("FREE_ACCOUNT_NEEDS_NXM".to_string());
    }
    if resp.status().as_u16() == 401 {
        return Err("Nexus API Key 认证失效，请重新登录".to_string());
    }
    let resp = resp.error_for_status().map_err(|e| e.to_string())?;
    let links: Value = resp.json().await.map_err(|e| e.to_string())?;
    if let Some(uri) = links
        .as_array()
        .and_then(|a| a.first())
        .and_then(|o| o.get("URI"))
        .and_then(|u| u.as_str())
    {
        if !uri.is_empty() {
            return Ok(uri.to_string());
        }
    }
    Err("未能从 Nexus Mods 获取有效下载链接".to_string())
}

// ============================================================================
// AyakaMods
// ============================================================================

pub async fn validate_ayaka_auth(api_key: &str, raw_cookie: &str) -> Result<AyakaAuth, String> {
    let key = api_key.trim().to_string();
    let cookie = extract_cookie_smart(raw_cookie);
    if key.is_empty() && cookie.is_empty() {
        return Err("请输入 AyakaMods Cookie / cURL 或官方 XF-Api-Key".to_string());
    }

    if !key.is_empty() {
        let me_url =
            safety::validate_https_host_allowlist(&format!("{AYAKA_BASE}/api/me/"), &AYAKA_HOSTS)?;
        let r = send_safe_get_with_redirects(
            me_url,
            Duration::from_secs(20),
            None,
            Some(&key),
            &AYAKA_HOSTS,
        )
        .await?;
        if r.status().is_success() {
            let v: Value = r.json().await.unwrap_or_default();
            let username = v
                .get("me")
                .and_then(|m| m.get("username"))
                .and_then(|u| u.as_str())
                .unwrap_or("API User")
                .to_string();
            return Ok(AyakaAuth {
                api_key: key,
                cookie,
                username,
            });
        }
        let games_url = safety::validate_https_host_allowlist(
            &format!("{AYAKA_BASE}/api/mod-games/"),
            &AYAKA_HOSTS,
        )?;
        let r2 = send_safe_get_with_redirects(
            games_url,
            Duration::from_secs(20),
            None,
            Some(&key),
            &AYAKA_HOSTS,
        )
        .await?;
        if r2.status().is_success() {
            return Ok(AyakaAuth {
                api_key: key,
                cookie,
                username: "API Key 已验证".to_string(),
            });
        }
        return Err(format!("AyakaMods API Key 验证失败（HTTP {}）", r.status().as_u16()));
    }

    let account_url = safety::validate_https_host_allowlist(
        &format!("{AYAKA_BASE}/account/account-details"),
        &AYAKA_HOSTS,
    )?;
    let resp = send_safe_get_with_redirects(
        account_url,
        Duration::from_secs(20),
        Some(&cookie),
        None,
        &AYAKA_HOSTS,
    )
    .await?;

    if resp.url().path().contains("/login") || matches!(resp.status().as_u16(), 401 | 403) {
        return Err("Cookie 已失效或未包含登录会话，请先在系统浏览器登录 ayakamods.com".to_string());
    }
    let html = resp.text().await.map_err(|e| e.to_string())?;
    let doc = Html::parse_document(&html);
    let logged_in = doc
        .select(&Selector::parse("html").unwrap())
        .next()
        .and_then(|el| el.value().attr("data-logged-in"))
        == Some("true");
    let username = doc
        .select(&Selector::parse(".p-navgroup-link--user .p-navgroup-linkText").unwrap())
        .next()
        .map(|el| el.text().collect::<String>().trim().to_string())
        .unwrap_or_default();

    if !logged_in && username.is_empty() {
        return Err("未检测到登录状态，请确保 Cookie 包含 xf_user 或 xf_session".to_string());
    }

    Ok(AyakaAuth {
        api_key: key,
        cookie,
        username: if username.is_empty() {
            "已登录用户".to_string()
        } else {
            username
        },
    })
}

pub async fn search_ayaka(
    auth: &AyakaAuth,
    cache: &ImageCacheService,
    query: &str,
    category: &str,
    sort: &str,
    page: usize,
) -> Result<SearchPage, String> {
    let order = match sort {
        "downloads" => Some("download_count"),
        "endorsements" => Some("rating_weighted"),
        _ => None,
    };
    let cookie = (!auth.cookie.trim().is_empty()).then_some(auth.cookie.trim());
    let api_key = (!auth.api_key.trim().is_empty()).then_some(auth.api_key.trim());

    let build_page_url = |pg: usize| -> Result<Url, String> {
        let mut u = safety::validate_https_host_allowlist(
            &format!("{AYAKA_BASE}{AYAKA_HD2_PATH}"),
            &AYAKA_HOSTS,
        )?;
        {
            let mut pairs = u.query_pairs_mut();
            pairs.append_pair("page", &pg.max(1).to_string());
            if let Some(o) = order {
                pairs.append_pair("order", o);
            }
        }
        Ok(u)
    };

    let html = send_safe_get_with_redirects(
        build_page_url(page)?,
        Duration::from_secs(25),
        cookie,
        api_key,
        &AYAKA_HOSTS,
    )
    .await?
    .error_for_status()
    .map_err(|e| e.to_string())?
    .text()
    .await
    .map_err(|e| e.to_string())?;

    let (mut items, max_page) = parse_ayaka_listing(&html, cache);
    let q = query.trim().to_lowercase();
    let cat_keywords: &[&str] = match category.trim() {
        "Armour" => &["armor", "armour", "护甲", "披风", "cape", "helmet", "头盔", "套装", "skin"],
        "Weapons" => &["weapon", "rifle", "pistol", "gun", "laser", "炮", "枪", "武器", "las-", "sg-", "ar-", "br-", "r-"],
        "Audio" => &["audio", "voice", "sound", "music", "sfx", "语音", "音效", "配音", "bgm"],
        "User Interface" => &["hud", "ui", "interface", "icon", "marker", "界面", "标记", "高亮"],
        "Gameplay" => &["mdl", "lua", "loader", "gameplay", "camera", "第一人称", "前置", "脚本", "插件"],
        _ => &[],
    };

    let matches_filter = |m: &RemoteMod| -> bool {
        let hay = format!("{} {} {}", m.name, m.summary, m.author).to_lowercase();
        if !q.is_empty() && !hay.contains(&q) {
            return false;
        }
        if !cat_keywords.is_empty() && !cat_keywords.iter().any(|k| hay.contains(k)) {
            return false;
        }
        true
    };

    if !q.is_empty() || !cat_keywords.is_empty() {
        items.retain(&matches_filter);
        let mut extra = page + 1;
        while items.len() < 8 && extra <= (page + 3).min(max_page) {
            if let Ok(extra_url) = build_page_url(extra) {
                if let Ok(resp) = send_safe_get_with_redirects(
                    extra_url,
                    Duration::from_secs(25),
                    cookie,
                    api_key,
                    &AYAKA_HOSTS,
                )
                .await
                {
                    if let Ok(h2) = resp.text().await {
                        let (more, _) = parse_ayaka_listing(&h2, cache);
                        items.extend(more.into_iter().filter(&matches_filter));
                    }
                }
            }
            extra += 1;
        }
    }

    Ok(SearchPage {
        source: "ayaka".to_string(),
        items,
        page,
        total_count: max_page * 20,
        has_next: page < max_page,
    })
}

pub fn parse_ayaka_listing(html: &str, cache: &ImageCacheService) -> (Vec<RemoteMod>, usize) {
    let doc = Html::parse_document(html);
    let card_sel = Selector::parse("div.cardModMainWrapperLink").unwrap();
    let link_sel = Selector::parse("a.modCardLink").unwrap();
    let title_sel = Selector::parse(".cMMBodyTitle").unwrap();
    let text_sel = Selector::parse(".cMMBodyText").unwrap();
    let img_sel = Selector::parse(".cMMPictureWrapper img").unwrap();
    let label_sel = Selector::parse(".content-label").unwrap();
    let page_sel = Selector::parse("a[href*='page=']").unwrap();

    let id_re = Regex::new(r"\.(\d+)/?$").unwrap();
    let page_re = Regex::new(r"page=(\d+)").unwrap();
    let base_url = Url::parse(AYAKA_BASE).unwrap();

    let mut items = Vec::new();
    for card in doc.select(&card_sel) {
        let author = card.value().attr("data-author").unwrap_or("").trim().to_string();
        let Some(link_el) = card.select(&link_sel).next() else {
            continue;
        };
        let Some(href) = link_el.value().attr("href") else {
            continue;
        };
        let page_url = base_url
            .join(href)
            .map(|u| u.to_string())
            .unwrap_or_else(|_| format!("{AYAKA_BASE}{href}"));
        let remote_id = id_re
            .captures(href)
            .map(|c| c[1].to_string())
            .unwrap_or_else(|| href.to_string());
        let name = card
            .select(&title_sel)
            .next()
            .map(|e| e.text().collect::<String>().trim().to_string())
            .unwrap_or_else(|| remote_id.clone());
        let summary = card
            .select(&text_sel)
            .next()
            .map(|e| e.text().collect::<String>().trim().to_string())
            .unwrap_or_default();
        let picture_url = card
            .select(&img_sel)
            .next()
            .and_then(|e| e.value().attr("src"))
            .and_then(|src| base_url.join(src).ok())
            .map(|u| u.to_string())
            .unwrap_or_default();
        let cached_cover_path = if !picture_url.is_empty() {
            cache
                .get_cached_path(&picture_url)
                .map(|p| p.to_string_lossy().to_string())
        } else {
            None
        };
        let adult_content = card
            .select(&label_sel)
            .next()
            .map(|e| e.text().collect::<String>().to_lowercase().contains("nsfw"))
            .unwrap_or(false);

        items.push(RemoteMod {
            source: "ayaka".to_string(),
            remote_id,
            name,
            author,
            summary,
            version: String::new(),
            picture_url,
            cached_cover_path,
            page_url,
            downloads: 0,
            endorsements: 0,
            updated_at: String::new(),
            category: "Helldivers 2".to_string(),
            adult_content,
        });
    }

    let mut max_page = 1usize;
    for a in doc.select(&page_sel) {
        if let Some(href) = a.value().attr("href") {
            if let Some(cap) = page_re.captures(href) {
                if let Ok(p) = cap[1].parse::<usize>() {
                    max_page = max_page.max(p);
                }
            }
        }
    }

    (items, max_page)
}

pub async fn get_ayaka_mod_files(auth: &AyakaAuth, mod_item: &RemoteMod) -> Result<Vec<RemoteFile>, String> {
    if mod_item.page_url.is_empty() {
        return Ok(Vec::new());
    }
    let validated_page = safety::validate_https_host_allowlist(&mod_item.page_url, &AYAKA_HOSTS)?;
    let cookie = (!auth.cookie.trim().is_empty()).then_some(auth.cookie.trim());
    let api_key = (!auth.api_key.trim().is_empty()).then_some(auth.api_key.trim());

    let base_url = Url::parse(AYAKA_BASE).unwrap();
    let mut files: Vec<RemoteFile> = Vec::new();
    let dl_sel = Selector::parse("a[href*='/download']").unwrap();

    let html = send_safe_get_with_redirects(
        validated_page.clone(),
        Duration::from_secs(20),
        cookie,
        api_key,
        &AYAKA_HOSTS,
    )
    .await?
    .error_for_status()
    .map_err(|e| e.to_string())?
    .text()
    .await
    .map_err(|e| e.to_string())?;

    {
        let doc = Html::parse_document(&html);
        for a in doc.select(&dl_sel) {
            let Some(href) = a.value().attr("href") else { continue };
            if href.contains("svg") {
                continue;
            }
            let Ok(full) = base_url.join(href) else { continue };
            if !safety::host_matches_allowlist(&full, &AYAKA_HOSTS) {
                continue;
            }
            let full_str = full.to_string();
            if files.iter().any(|f| f.download_url == full_str) {
                continue;
            }
            let label = a.text().collect::<String>().trim().to_string();
            files.push(RemoteFile {
                file_id: full_str.trim_end_matches('/').rsplit('/').next().unwrap_or("latest").to_string(),
                name: if label.is_empty() { format!("{} (最新版)", mod_item.name) } else { label },
                version: if mod_item.version.is_empty() { "latest".to_string() } else { mod_item.version.clone() },
                size_bytes: 0,
                category: "MAIN".to_string(),
                download_url: full_str,
                description: String::new(),
            });
        }
    }

    let hist_raw = format!("{}/history", validated_page.as_str().trim_end_matches('/'));
    if let Ok(hist_url) = safety::validate_https_host_allowlist(&hist_raw, &AYAKA_HOSTS) {
        if let Ok(rh) = send_safe_get_with_redirects(
            hist_url,
            Duration::from_secs(20),
            cookie,
            api_key,
            &AYAKA_HOSTS,
        )
        .await
        {
            if rh.status().is_success() {
                if let Ok(hhtml) = rh.text().await {
                    let hdoc = Html::parse_document(&hhtml);
                    for a in hdoc.select(&dl_sel) {
                        let Some(href) = a.value().attr("href") else { continue };
                        if href.contains("svg") {
                            continue;
                        }
                        let Ok(full) = base_url.join(href) else { continue };
                        if !safety::host_matches_allowlist(&full, &AYAKA_HOSTS) {
                            continue;
                        }
                        let full_str = full.to_string();
                        if files.iter().any(|f| f.download_url == full_str) {
                            continue;
                        }
                        files.push(RemoteFile {
                            file_id: full_str.trim_end_matches('/').rsplit('/').next().unwrap_or("ver").to_string(),
                            name: format!("{} 历史版本", mod_item.name),
                            version: "archive".to_string(),
                            size_bytes: 0,
                            category: "VERSION".to_string(),
                            download_url: full_str,
                            description: String::new(),
                        });
                    }
                }
            }
        }
    }

    Ok(files)
}

// ============================================================================
// Cover Fetch & Download+Import
// ============================================================================

pub async fn fetch_and_cache_cover(
    cache: Arc<ImageCacheService>,
    url: &str,
) -> Result<PathBuf, String> {
    let validated = safety::validate_https_host_allowlist(url, &COVER_HOSTS)?;
    if let Some(hit) = cache.get_cached_path(validated.as_str()) {
        return Ok(hit);
    }

    // Fast path: try official Nexus Mods CDN thumbnail first (typically 10-30x smaller than raw cover).
    if let Some(thumb_url) = nexus_thumbnail_candidate(validated.as_str()) {
        if let Ok(thumb_parsed) = safety::validate_https_host_allowlist(&thumb_url, &COVER_HOSTS) {
            if let Ok(resp) = send_safe_get_with_redirects(
                thumb_parsed,
                Duration::from_secs(7),
                None,
                None,
                &[],
            )
            .await
            {
                if resp.status().is_success() {
                    if let Ok(bytes) = resp.bytes().await {
                        let cache_bg = Arc::clone(&cache);
                        let key_url = validated.to_string();
                        if let Ok(Ok(saved)) = tokio::task::spawn_blocking(move || {
                            cache_bg.put_bytes(&key_url, &bytes)
                        })
                        .await
                        {
                            return Ok(saved);
                        }
                    }
                }
            }
        }
    }

    let resp = send_safe_get_with_redirects(
        validated.clone(),
        Duration::from_secs(14),
        None,
        None,
        &[],
    )
    .await?
    .error_for_status()
    .map_err(|e| e.to_string())?;
    let bytes = resp.bytes().await.map_err(|e| e.to_string())?;
    let key_url = validated.to_string();
    tokio::task::spawn_blocking(move || cache.put_bytes(&key_url, &bytes))
        .await
        .map_err(|e| e.to_string())?
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct PartialDownloadMeta {
    #[serde(default)]
    filename: String,
    #[serde(default)]
    etag: Option<String>,
    #[serde(default)]
    last_modified: Option<String>,
    #[serde(default)]
    total_bytes: u64,
    #[serde(default)]
    updated_at: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContentRangeInfo {
    pub start: Option<u64>,
    pub end: Option<u64>,
    pub total: Option<u64>,
}

/// Parse an HTTP `Content-Range` header:
/// - `bytes <start>-<end>/<total|*>`
/// - `bytes */<total>`
pub fn parse_content_range(raw: &str) -> Option<ContentRangeInfo> {
    let trimmed = raw.trim();
    let rest = trimmed
        .strip_prefix("bytes ")
        .or_else(|| trimmed.strip_prefix("BYTES "))?
        .trim();
    let (range_part, total_part) = rest.split_once('/')?;
    let total = if total_part.trim() == "*" {
        None
    } else {
        Some(total_part.trim().parse::<u64>().ok()?)
    };
    if range_part.trim() == "*" {
        return Some(ContentRangeInfo {
            start: None,
            end: None,
            total,
        });
    }
    let (s, e) = range_part.split_once('-')?;
    let start = s.trim().parse::<u64>().ok()?;
    let end = e.trim().parse::<u64>().ok()?;
    if end < start {
        return None;
    }
    Some(ContentRangeInfo {
        start: Some(start),
        end: Some(end),
        total,
    })
}

/// Deterministic partial-download key so retries and refreshed `nxm://` links for the same
/// `(source, mod_id, file_id)` automatically resume from the existing `.part` file.
pub fn partial_download_key(source: &str, mod_id: &str, file_id: &str) -> String {
    let mut h = Sha1::new();
    h.update(source.trim().to_ascii_lowercase().as_bytes());
    h.update(b":");
    h.update(mod_id.trim().as_bytes());
    h.update(b":");
    h.update(file_id.trim().as_bytes());
    let digest = hex::encode(h.finalize());
    format!("dl_{}", &digest[..20])
}

fn active_download_keys() -> &'static Mutex<HashSet<String>> {
    static ACTIVE: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    ACTIVE.get_or_init(|| Mutex::new(HashSet::new()))
}

pub fn is_partial_key_active(key: &str) -> bool {
    active_download_keys()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .contains(key)
}

struct ActiveDownloadGuard {
    key: String,
}

impl ActiveDownloadGuard {
    fn acquire(key: &str) -> Result<Self, String> {
        let mut set = active_download_keys()
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        if !set.insert(key.to_string()) {
            return Err("该 Mod 文件正在下载中，请勿重复启动".to_string());
        }
        Ok(Self {
            key: key.to_string(),
        })
    }
}

impl Drop for ActiveDownloadGuard {
    fn drop(&mut self) {
        active_download_keys()
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(&self.key);
    }
}

fn partial_paths(paths: &AppPaths, key: &str) -> (PathBuf, PathBuf) {
    let dir = paths.downloads_dir();
    (dir.join(format!("{key}.part")), dir.join(format!("{key}.part.json")))
}

fn load_partial_meta(meta_path: &Path) -> PartialDownloadMeta {
    std::fs::read_to_string(meta_path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn save_partial_meta(meta_path: &Path, meta: &PartialDownloadMeta) {
    if let Ok(json) = serde_json::to_string(meta) {
        let _ = store::atomic_write_text(meta_path, &json);
    }
}

fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Remove the `.part` and `.part.json` files for a paused/failed download.
pub fn discard_partial_download(
    paths: &AppPaths,
    source: &str,
    mod_id: &str,
    file_id: &str,
) -> Result<bool, String> {
    let key = partial_download_key(source, mod_id, file_id);
    if is_partial_key_active(&key) {
        return Err("该下载任务仍在进行中，请稍后再清理".to_string());
    }
    let (part_path, meta_path) = partial_paths(paths, &key);
    let mut removed = false;
    if part_path.exists() {
        std::fs::remove_file(&part_path).map_err(|e| format!("删除未完成分片失败：{e}"))?;
        removed = true;
    }
    if meta_path.exists() {
        let _ = std::fs::remove_file(&meta_path);
        removed = true;
    }
    Ok(removed)
}

const MAX_TRANSIENT_RETRIES: usize = 3;

/// Phase 1 of a remote install: stream the archive with HTTP `Range` resumable download into
/// `temp/downloads/<key>.part` (preserving partial progress across transient drops, proxy
/// switches, or expired `nxm://` links) and finalize into a uniquely named archive once complete.
/// Enforces HTTPS host validation and strips credentials on cross-host redirects.
/// Performs NO workspace mutation, so it runs WITHOUT the write lock.
pub async fn download_archive_to_temp<F>(
    paths: &AppPaths,
    download_url: &str,
    remote_mod: &RemoteMod,
    file_id: &str,
    cookie_header: Option<&str>,
    api_key_header: Option<&str>,
    on_progress: F,
) -> Result<(PathBuf, String), String>
where
    F: FnMut(u64, u64, &str),
{
    let has_ayaka_creds = cookie_header.is_some_and(|s| !s.trim().is_empty())
        || api_key_header.is_some_and(|s| !s.trim().is_empty());
    let validated_url = if has_ayaka_creds || remote_mod.source == "ayaka" {
        safety::validate_https_host_allowlist(download_url, &AYAKA_HOSTS)?
    } else {
        safety::validate_public_https_url(download_url)?
    };
    let auth_hosts: &[&str] = if has_ayaka_creds { &AYAKA_HOSTS } else { &[] };

    download_archive_resumable_core(
        paths,
        validated_url,
        download_url,
        remote_mod,
        file_id,
        cookie_header,
        api_key_header,
        auth_hosts,
        true,
        on_progress,
    )
    .await
}

#[cfg(test)]
#[allow(clippy::too_many_arguments)]
pub(crate) async fn download_archive_resumable_for_test<F>(
    paths: &AppPaths,
    local_url: Url,
    remote_mod: &RemoteMod,
    file_id: &str,
    on_progress: F,
) -> Result<(PathBuf, String), String>
where
    F: FnMut(u64, u64, &str),
{
    let raw = local_url.to_string();
    download_archive_resumable_core(
        paths,
        local_url,
        &raw,
        remote_mod,
        file_id,
        None,
        None,
        &[],
        false,
        on_progress,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
async fn download_archive_resumable_core<F>(
    paths: &AppPaths,
    validated_url: Url,
    raw_download_url: &str,
    remote_mod: &RemoteMod,
    file_id: &str,
    cookie_header: Option<&str>,
    api_key_header: Option<&str>,
    auth_hosts: &[&str],
    enforce_https_redirects: bool,
    mut on_progress: F,
) -> Result<(PathBuf, String), String>
where
    F: FnMut(u64, u64, &str),
{
    std::fs::create_dir_all(paths.downloads_dir()).map_err(|e| e.to_string())?;
    let key = partial_download_key(&remote_mod.source, &remote_mod.remote_id, file_id);
    let _active_guard = ActiveDownloadGuard::acquire(&key)?;
    let (part_path, meta_path) = partial_paths(paths, &key);

    let mut meta = load_partial_meta(&meta_path);
    let mut attempt: usize = 0;

    loop {
        let existing_len = std::fs::metadata(&part_path)
            .map(|m| m.len())
            .unwrap_or(0);
        if existing_len > 0 {
            on_progress(
                existing_len,
                meta.total_bytes,
                &format!(
                    "检测到本地未完成分片，正在尝试断点续传 ({})...",
                    if meta.filename.is_empty() {
                        remote_mod.name.as_str()
                    } else {
                        meta.filename.as_str()
                    }
                ),
            );
        }

        let range_val = format!("bytes={existing_len}-");
        // RFC 9110 §13.1.5: weak ETags (`W/...`) are invalid in `If-Range`; fall back to Last-Modified.
        let strong_etag = meta
            .etag
            .as_deref()
            .filter(|e| !e.starts_with("W/") && !e.starts_with("w/"));
        let if_range_val = strong_etag
            .or(meta.last_modified.as_deref())
            .map(str::to_string);

        let mut headers: Vec<(&str, &str)> = vec![("Accept-Encoding", "identity")];
        if existing_len > 0 {
            headers.push(("Range", range_val.as_str()));
            if let Some(ref ir) = if_range_val {
                headers.push(("If-Range", ir.as_str()));
            }
        }

        let resp_res = if enforce_https_redirects {
            send_safe_get_with_redirects_headers(
                validated_url.clone(),
                Duration::from_secs(1800),
                cookie_header,
                api_key_header,
                auth_hosts,
                &headers,
            )
            .await
        } else {
            let mut req = shared_http_client()?
                .get(validated_url.as_str())
                .timeout(Duration::from_secs(30));
            for (k, v) in &headers {
                req = req.header(*k, *v);
            }
            req.send().await.map_err(|e| e.to_string())
        };

        let resp = match resp_res {
            Ok(r) => r,
            Err(err) => {
                if attempt < MAX_TRANSIENT_RETRIES {
                    attempt += 1;
                    let wait_secs = 1u64 << (attempt - 1);
                    on_progress(
                        existing_len,
                        meta.total_bytes,
                        &format!("连接中断，{wait_secs}s 后自动续传重试 ({attempt}/{MAX_TRANSIENT_RETRIES})..."),
                    );
                    tokio::time::sleep(Duration::from_secs(wait_secs)).await;
                    continue;
                }
                return Err(format_download_failure(&remote_mod.source, &err, existing_len));
            }
        };

        let status = resp.status().as_u16();
        if matches!(status, 401 | 403 | 410) {
            if remote_mod.source == "nexus" {
                let tail = if existing_len > 0 {
                    "（已保留本地断点分片，请回 Nexus 页面重新点一次 Slow Download 即可自动续传）"
                } else {
                    "（Nexus 签名下载链接可能已过期，请回 Nexus 页面重新点一次 Slow Download）"
                };
                return Err(format!("下载链接被拒绝或已过期 (HTTP {status}){tail}"));
            }
            return Err(format!(
                "下载被站点拒绝 (HTTP {status})，请检查账号授权或登录状态"
            ));
        }

        // Handle 416 Range Not Satisfiable (either already 100% downloaded or stale local part)
        if status == 416 {
            let cr = resp
                .headers()
                .get(reqwest::header::CONTENT_RANGE)
                .and_then(|v| v.to_str().ok())
                .and_then(parse_content_range);
            if existing_len > 0 && cr.and_then(|c| c.total) == Some(existing_len) {
                let fname = if meta.filename.is_empty() {
                    infer_filename(&resp, raw_download_url, &remote_mod.name)
                } else {
                    meta.filename.clone()
                };
                return finalize_partial_file(paths, &part_path, &meta_path, &fname, &mut on_progress);
            }
            // Local partial file length exceeds remote length: reset cleanly and retry from byte 0
            let _ = std::fs::remove_file(&part_path);
            let _ = std::fs::remove_file(&meta_path);
            meta = PartialDownloadMeta::default();
            if attempt < MAX_TRANSIENT_RETRIES {
                attempt += 1;
                continue;
            }
            return Err("远端文件大小已变更，请重试下载".to_string());
        }

        if status != 200 && status != 206 {
            let err_msg = format!("下载服务器返回异常状态码 HTTP {status}");
            if matches!(status, 429 | 500 | 502 | 503 | 504) && attempt < MAX_TRANSIENT_RETRIES {
                attempt += 1;
                let wait_secs = 1u64 << (attempt - 1);
                on_progress(
                    existing_len,
                    meta.total_bytes,
                    &format!("服务器暂时繁忙 (HTTP {status})，{wait_secs}s 后重试 ({attempt}/{MAX_TRANSIENT_RETRIES})..."),
                );
                tokio::time::sleep(Duration::from_secs(wait_secs)).await;
                continue;
            }
            return Err(format_download_failure(&remote_mod.source, &err_msg, existing_len));
        }

        let ct = resp
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_lowercase();
        if ct.contains("text/html") {
            return Err(
                "站点返回了网页而非压缩包（可能需要先在系统浏览器完成登录或验证）".to_string(),
            );
        }

        let resp_etag = resp
            .headers()
            .get(reqwest::header::ETAG)
            .and_then(|v| v.to_str().ok())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let resp_last_mod = resp
            .headers()
            .get(reqwest::header::LAST_MODIFIED)
            .and_then(|v| v.to_str().ok())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());

        let (append_mode, start_offset, total) = if status == 206 {
            let cr = resp
                .headers()
                .get(reqwest::header::CONTENT_RANGE)
                .and_then(|v| v.to_str().ok())
                .and_then(parse_content_range);
            let start_ok = existing_len > 0 && cr.and_then(|c| c.start) == Some(existing_len);
            let tot = cr
                .and_then(|c| c.total)
                .or_else(|| resp.content_length().map(|cl| existing_len.saturating_add(cl)))
                .unwrap_or(meta.total_bytes);
            let size_ok = meta.total_bytes == 0 || tot == 0 || tot == meta.total_bytes;
            let etag_ok = match (&meta.etag, &resp_etag) {
                (Some(a), Some(b)) => a == b,
                _ => true,
            };
            let lm_ok = match (&meta.last_modified, &resp_last_mod) {
                (Some(a), Some(b)) => a == b,
                _ => true,
            };

            if start_ok && size_ok && etag_ok && lm_ok {
                (true, existing_len, tot)
            } else {
                // Mismatched range, changed remote file validator/size, or unexpected 206 on byte 0:
                // reset local partial cleanly and restart from byte 0 to prevent archive corruption.
                let _ = std::fs::remove_file(&part_path);
                let _ = std::fs::remove_file(&meta_path);
                meta = PartialDownloadMeta::default();
                if attempt < MAX_TRANSIENT_RETRIES {
                    attempt += 1;
                    continue;
                }
                return Err("远端文件已变更或断点区间不匹配，已重置分片，请重试下载".to_string());
            }
        } else {
            // 200 OK (fresh download, server lacks Range support, or remote file changed):
            // truncate cleanly and write from byte 0.
            let tot = resp.content_length().unwrap_or(0);
            (false, 0u64, tot)
        };

        // Preserve original filename (including `.7z`/`.rar` extension) on resumed 206 responses
        // where CDN replies may omit Content-Disposition.
        let filename = if append_mode && !meta.filename.is_empty() {
            meta.filename.clone()
        } else {
            infer_filename(&resp, raw_download_url, &remote_mod.name)
        };

        meta = PartialDownloadMeta {
            filename: filename.clone(),
            etag: resp_etag.or(meta.etag),
            last_modified: resp_last_mod.or(meta.last_modified),
            total_bytes: total,
            updated_at: now_unix_secs(),
        };
        save_partial_meta(&meta_path, &meta);

        let mut downloaded = start_offset;
        let mut last_emit = Instant::now();
        let start_msg = if append_mode {
            format!("断点续传中：{filename}")
        } else {
            format!("下载中：{filename}")
        };
        on_progress(downloaded, total, &start_msg);

        let stream_res: Result<(), String> = async {
            let mut out = if append_mode {
                OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(&part_path)
                    .map_err(|e| e.to_string())?
            } else {
                std::fs::File::create(&part_path).map_err(|e| e.to_string())?
            };
            let mut stream = resp.bytes_stream();
            while let Some(chunk_res) = stream.next().await {
                let chunk = chunk_res.map_err(|e| e.to_string())?;
                out.write_all(&chunk).map_err(|e| e.to_string())?;
                downloaded = downloaded.saturating_add(chunk.len() as u64);
                if last_emit.elapsed() >= Duration::from_millis(80)
                    || (total > 0 && downloaded >= total)
                {
                    last_emit = Instant::now();
                    on_progress(downloaded, total, &format!("下载中：{filename}"));
                }
            }
            out.flush().map_err(|e| e.to_string())?;
            Ok(())
        }
        .await;

        meta.updated_at = now_unix_secs();
        save_partial_meta(&meta_path, &meta);

        // Reset transient retry budget whenever forward byte progress was made.
        if downloaded > start_offset {
            attempt = 0;
        }

        match stream_res {
            Ok(()) => {
                if total > 0 && downloaded > total {
                    // Server delivered more bytes than expected total -> reset corrupt part.
                    let _ = std::fs::remove_file(&part_path);
                    let _ = std::fs::remove_file(&meta_path);
                    return Err(format!(
                        "下载校验失败：接收字节 ({downloaded}) 超过预期总大小 ({total})，已清理分片，请重试"
                    ));
                }
                if total > 0 && downloaded < total {
                    // Server closed TCP early without sending remaining bytes
                    if attempt < MAX_TRANSIENT_RETRIES {
                        attempt += 1;
                        let wait_secs = 1u64 << (attempt - 1);
                        on_progress(
                            downloaded,
                            total,
                            &format!("下载流提前断开，{wait_secs}s 后自动断点续传 ({attempt}/{MAX_TRANSIENT_RETRIES})..."),
                        );
                        tokio::time::sleep(Duration::from_secs(wait_secs)).await;
                        continue;
                    }
                    return Err(format_download_failure(
                        &remote_mod.source,
                        &format!("下载未完成（已接收 {downloaded} / {total} 字节）"),
                        downloaded,
                    ));
                }
                return finalize_partial_file(
                    paths,
                    &part_path,
                    &meta_path,
                    &filename,
                    &mut on_progress,
                );
            }
            Err(err) => {
                // Keep `.part` + `.part.json` intact and retry automatically with Range!
                if attempt < MAX_TRANSIENT_RETRIES {
                    attempt += 1;
                    let wait_secs = 1u64 << (attempt - 1);
                    on_progress(
                        downloaded,
                        total,
                        &format!("传输中断，{wait_secs}s 后自动断点续传 ({attempt}/{MAX_TRANSIENT_RETRIES})..."),
                    );
                    tokio::time::sleep(Duration::from_secs(wait_secs)).await;
                    continue;
                }
                return Err(format_download_failure(&remote_mod.source, &err, downloaded));
            }
        }
    }
}

fn finalize_partial_file<F>(
    paths: &AppPaths,
    part_path: &Path,
    meta_path: &Path,
    filename: &str,
    on_progress: &mut F,
) -> Result<(PathBuf, String), String>
where
    F: FnMut(u64, u64, &str),
{
    let dl_name = format!("{}_{}", Uuid::new_v4().simple(), filename);
    let final_dest = paths.downloads_dir().join(dl_name);
    std::fs::rename(part_path, &final_dest)
        .map_err(|e| format!("封装已下载压缩包失败：{e}"))?;
    let _ = std::fs::remove_file(meta_path);
    on_progress(1, 1, "下载完成，正在解压并复制到本地 Mod 库...");
    Ok((final_dest, filename.to_string()))
}

fn format_download_failure(source: &str, raw_err: &str, saved_bytes: u64) -> String {
    if saved_bytes > 0 {
        if source == "nexus" {
            format!(
                "{raw_err}（已保留本地断点分片，恢复网络/代理后点「继续下载」，若链接过期则重点一次 Slow Download 即可自动续传）"
            )
        } else {
            format!("{raw_err}（已保留本地断点分片，恢复网络/代理后点击「继续下载」即可断点续传）")
        }
    } else {
        raw_err.to_string()
    }
}

/// Phase 2: import an already downloaded archive into the local mod library and enrich its
/// metadata from the marketplace record. This mutates the workspace, so callers must hold
/// the HD2MM write lock. The temp archive is always removed.
pub fn import_downloaded_archive(
    paths: &AppPaths,
    archive_path: &Path,
    remote_mod: &RemoteMod,
) -> Result<ImportResult, String> {
    let settings = crate::core::config::load_settings(paths);
    let dup_action = importer::DuplicateImportAction::parse(&settings.duplicate_import_policy);
    let name_hint = if remote_mod.name.trim().is_empty() {
        None
    } else {
        Some(remote_mod.name.as_str())
    };
    let imp_res =
        importer::import_mod_with_options(paths, archive_path, "", dup_action, name_hint);
    let _ = std::fs::remove_file(archive_path);
    let imp = imp_res?;

    if let Some(mut meta) = repository::get_mod(paths, &imp.mod_id) {
        if !remote_mod.name.is_empty() && (meta.name == imp.mod_id || meta.name.ends_with(".zip")) {
            meta.name = remote_mod.name.clone();
        }
        if !remote_mod.author.is_empty() && meta.author.is_empty() {
            meta.author = remote_mod.author.clone();
        }
        if !remote_mod.page_url.is_empty() && meta.link.is_empty() {
            meta.link = remote_mod.page_url.clone();
        }
        if !remote_mod.summary.is_empty() && meta.description.is_empty() {
            meta.description = remote_mod.summary.clone();
        }
        let _ = repository::save_meta(&meta);
    }

    Ok(imp)
}

/// Full remote install used by CLI/embedded callers: download (no lock) then import (under the
/// workspace write lock). The GUI command drives the two phases itself so it can emit
/// progress events and keep the lock off the network path.
pub async fn download_and_import<F>(
    paths: &AppPaths,
    download_url: &str,
    remote_mod: &RemoteMod,
    cookie_header: Option<&str>,
    api_key_header: Option<&str>,
    on_progress: F,
) -> Result<ImportResult, String>
where
    F: FnMut(u64, u64, &str),
{
    let (archive_path, _filename) = download_archive_to_temp(
        paths,
        download_url,
        remote_mod,
        download_url,
        cookie_header,
        api_key_header,
        on_progress,
    )
    .await?;

    let paths_owned = paths.clone();
    let mod_owned = remote_mod.clone();
    let archive_for_lock = archive_path.clone();
    let res = tokio::task::spawn_blocking(move || {
        let guard = store::acquire_workspace_lock(&paths_owned, store::WORKSPACE_LOCK_TIMEOUT)?;
        let out = import_downloaded_archive(&paths_owned, &archive_for_lock, &mod_owned);
        drop(guard);
        out
    })
    .await
    .map_err(|e| e.to_string())?;
    if res.is_err() {
        // Clean the temp archive if the lock could not even be acquired.
        let _ = std::fs::remove_file(&archive_path);
    }
    res
}

fn infer_filename(resp: &reqwest::Response, url: &str, fallback: &str) -> String {
    if let Some(cd) = resp.headers().get("content-disposition").and_then(|v| v.to_str().ok()) {
        if let Ok(re) = Regex::new(r#"(?i)filename\*?=(?:UTF-8'')?"?([^";\r\n]+)"?"#) {
            if let Some(cap) = re.captures(cd) {
                let p = Path::new(cap[1].trim());
                if let Some(stem) = p.file_stem().and_then(|s| s.to_str()) {
                    let ext = p.extension().and_then(|s| s.to_str()).unwrap_or("zip");
                    return format!("{}.{ext}", sanitize_name(stem));
                }
            }
        }
    }
    if let Ok(u) = Url::parse(resp.url().as_str()).or_else(|_| Url::parse(url)) {
        if let Some(seg) = u.path_segments().and_then(|mut s| s.next_back()) {
            let p = Path::new(seg);
            if let Some(ext) = p.extension().and_then(|s| s.to_str()) {
                let low = ext.to_lowercase();
                if matches!(low.as_str(), "zip" | "7z" | "rar") {
                    let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or(fallback);
                    return format!("{}.{low}", sanitize_name(stem));
                }
            }
        }
    }
    format!("{}.zip", sanitize_name(fallback))
}

/// Network-only phase of remote cover fetching: returns `(extension, bytes)`.
/// Performs NO workspace mutation, so it must be called WITHOUT the write lock.
pub async fn download_cover_bytes(picture_url: &str) -> Result<(String, Vec<u8>), String> {
    let validated = safety::validate_https_host_allowlist(picture_url, &COVER_HOSTS)?;
    let resp = send_safe_get_with_redirects(
        validated.clone(),
        Duration::from_secs(10),
        None,
        None,
        &[],
    )
    .await?
    .error_for_status()
    .map_err(|e| e.to_string())?;
    let bytes = resp.bytes().await.map_err(|e| e.to_string())?;
    let ext = Path::new(validated.path())
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .filter(|e| matches!(e.as_str(), "png" | "jpg" | "jpeg" | "webp" | "gif"))
        .unwrap_or_else(|| "jpg".to_string());
    Ok((ext, bytes.to_vec()))
}

/// Persist a downloaded cover into `mods/<id>/images/preview.<ext>` and record it in `mod.yml`.
/// Mutates the workspace — callers must hold the HD2MM write lock.
pub fn apply_remote_cover(
    paths: &AppPaths,
    mod_id: &str,
    ext: &str,
    bytes: &[u8],
) -> Result<(), String> {
    let Some(mut meta) = repository::get_mod(paths, mod_id) else {
        return Ok(());
    };
    if meta.preview.is_some() {
        return Ok(());
    }
    let fname = format!("preview.{ext}");
    store::atomic_write_bytes(&PathBuf::from(&meta.mod_dir).join("images").join(&fname), bytes)?;
    meta.preview = Some(format!("images/{fname}"));
    repository::save_meta(&meta)
}

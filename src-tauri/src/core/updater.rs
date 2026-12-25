use std::cmp::Ordering;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::core::safety;

const GITHUB_RELEASE_HOSTS: [&str; 2] = ["github.com", "githubusercontent.com"];

pub const GITHUB_REPO: &str = "yabo083/hd2-mod-manager";
pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateCheckResult {
    pub current_version: String,
    pub latest_version: String,
    pub has_update: bool,
    pub release_url: String,
    pub download_url: Option<String>,
    pub asset_name: Option<String>,
    pub published_at: String,
    pub notes: String,
}

#[derive(Debug, PartialEq, Eq)]
struct SemVer<'a> {
    major: u64,
    minor: u64,
    patch: u64,
    pre: Option<&'a str>,
}

fn parse_semver(raw: &str) -> Option<SemVer<'_>> {
    let cleaned = raw.trim().trim_start_matches(['v', 'V']);
    let without_build = cleaned.split('+').next()?;
    let (core, pre) = match without_build.split_once('-') {
        Some((c, p)) if !p.is_empty() => (c, Some(p)),
        Some((c, _)) => (c, None),
        None => (without_build, None),
    };
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    let patch = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some(SemVer {
        major,
        minor,
        patch,
        pre,
    })
}

fn cmp_prerelease(a: &str, b: &str) -> Ordering {
    let mut ia = a.split('.');
    let mut ib = b.split('.');
    loop {
        match (ia.next(), ib.next()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(sa), Some(sb)) => {
                let ord = match (sa.parse::<u64>(), sb.parse::<u64>()) {
                    (Ok(na), Ok(nb)) => na.cmp(&nb),
                    (Ok(_), Err(_)) => Ordering::Less,
                    (Err(_), Ok(_)) => Ordering::Greater,
                    (Err(_), Err(_)) => sa.cmp(sb),
                };
                if ord != Ordering::Equal {
                    return ord;
                }
            }
        }
    }
}

/// Full SemVer 2.0 comparison supporting pre-releases (e.g. `2.0.0-beta.1 < 2.0.0-beta.2 < 2.0.0`).
pub fn is_newer_version(current: &str, latest: &str) -> bool {
    let (Some(cur), Some(lat)) = (parse_semver(current), parse_semver(latest)) else {
        return false;
    };
    let core_ord = (lat.major, lat.minor, lat.patch).cmp(&(cur.major, cur.minor, cur.patch));
    if core_ord != Ordering::Equal {
        return core_ord == Ordering::Greater;
    }
    match (cur.pre, lat.pre) {
        (None, None) => false,
        (Some(_), None) => true,  // Pre-release -> stable is an upgrade
        (None, Some(_)) => false, // Stable -> pre-release is NOT an upgrade
        (Some(cp), Some(lp)) => cmp_prerelease(lp, cp) == Ordering::Greater,
    }
}

pub async fn check_github_release() -> Result<UpdateCheckResult, String> {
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

    // Prefer exact `hd2mm-windows-x64.exe`, then any `.exe`, then `.zip`
    let mut download_url = None;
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
    }

    Ok(UpdateCheckResult {
        current_version: CURRENT_VERSION.to_string(),
        latest_version: latest_clean.clone(),
        has_update: is_newer_version(CURRENT_VERSION, &latest_clean),
        release_url,
        download_url,
        asset_name,
        published_at,
        notes,
    })
}

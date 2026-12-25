use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::core::paths::AppPaths;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct NexusAuth {
    #[serde(default)]
    pub api_key: String,
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub user_id: i64,
    #[serde(default)]
    pub is_premium: bool,
    #[serde(default)]
    pub avatar_url: String,
}

impl NexusAuth {
    pub fn is_logged_in(&self) -> bool {
        !self.api_key.trim().is_empty()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct AyakaAuth {
    #[serde(default)]
    pub api_key: String,
    #[serde(default)]
    pub cookie: String,
    #[serde(default)]
    pub username: String,
}

impl AyakaAuth {
    pub fn is_logged_in(&self) -> bool {
        !self.api_key.trim().is_empty() || !self.cookie.trim().is_empty()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct AuthBundle {
    #[serde(default)]
    pub nexus: NexusAuth,
    #[serde(default)]
    pub ayaka: AyakaAuth,
}

pub fn load_auth(paths: &AppPaths) -> AuthBundle {
    let Ok(raw) = std::fs::read_to_string(paths.auth_file()) else {
        return AuthBundle::default();
    };
    serde_json::from_str(&raw).unwrap_or_default()
}

pub fn save_auth(paths: &AppPaths, bundle: &AuthBundle) -> Result<(), String> {
    std::fs::create_dir_all(&paths.base_dir).map_err(|e| e.to_string())?;
    let json = serde_json::to_string_pretty(bundle).map_err(|e| e.to_string())?;
    std::fs::write(paths.auth_file(), json).map_err(|e| e.to_string())
}

/// Smartly extract a Cookie string from raw input, HTTP header (`Cookie: ...`),
/// or a full browser `Copy as cURL` command (`-b '...'` / `-H 'cookie: ...'`).
pub fn extract_cookie_smart(raw: &str) -> String {
    let text = raw.trim();
    if text.is_empty() {
        return String::new();
    }

    // Check cURL `-b '...'` or `-b "..."`
    if let Ok(re_b) = Regex::new(r#"(?i)(?:^|\s)(?:-b|--cookie)\s+['"]([^'"]+)['"]"#) {
        if let Some(cap) = re_b.captures(text) {
            return cap[1].trim().to_string();
        }
    }
    // Check cURL `-H 'cookie: ...'` or `-H "Cookie: ..."`
    if let Ok(re_h) = Regex::new(r#"(?i)(?:-H|--header)\s+['"]cookie:\s*([^'"]+)['"]"#) {
        if let Some(cap) = re_h.captures(text) {
            return cap[1].trim().to_string();
        }
    }
    // Check raw `Cookie: ...` header line
    if let Some(rest) = text
        .strip_prefix("Cookie:")
        .or_else(|| text.strip_prefix("cookie:"))
    {
        return rest.trim().to_string();
    }

    text.to_string()
}

/// Heuristic check if clipboard text looks like a Nexus Personal API Key (64+ base64/url chars, no spaces).
pub fn looks_like_nexus_api_key(raw: &str) -> Option<String> {
    let s = raw.trim();
    if s.len() >= 40
        && s.len() <= 200
        && !s.contains(char::is_whitespace)
        && s.contains("--")
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '=' | '+' | '/'))
    {
        return Some(s.to_string());
    }
    None
}

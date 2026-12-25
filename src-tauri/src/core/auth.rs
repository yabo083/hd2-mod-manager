use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::core::paths::AppPaths;
use crate::core::store;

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

/// Redacted Nexus auth view safe to send across IPC into the WebView (never carries `api_key`).
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct NexusAuthPublic {
    pub logged_in: bool,
    pub username: String,
    pub user_id: i64,
    pub is_premium: bool,
    pub avatar_url: String,
}

/// Redacted AyakaMods auth view safe to send across IPC into the WebView (never carries secrets).
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct AyakaAuthPublic {
    pub logged_in: bool,
    pub has_api_key: bool,
    pub has_cookie: bool,
    pub username: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct AuthStatusBundle {
    pub nexus: NexusAuthPublic,
    pub ayaka: AyakaAuthPublic,
}

impl AuthBundle {
    pub fn to_public(&self) -> AuthStatusBundle {
        AuthStatusBundle {
            nexus: NexusAuthPublic {
                logged_in: self.nexus.is_logged_in(),
                username: self.nexus.username.clone(),
                user_id: self.nexus.user_id,
                is_premium: self.nexus.is_premium,
                avatar_url: self.nexus.avatar_url.clone(),
            },
            ayaka: AyakaAuthPublic {
                logged_in: self.ayaka.is_logged_in(),
                has_api_key: !self.ayaka.api_key.trim().is_empty(),
                has_cookie: !self.ayaka.cookie.trim().is_empty(),
                username: self.ayaka.username.clone(),
            },
        }
    }
}

pub fn load_auth(paths: &AppPaths) -> AuthBundle {
    let Ok(raw) = std::fs::read_to_string(paths.auth_file()) else {
        return AuthBundle::default();
    };
    serde_json::from_str(&raw).unwrap_or_default()
}

pub fn save_auth(paths: &AppPaths, bundle: &AuthBundle) -> Result<(), String> {
    let json = serde_json::to_string_pretty(bundle).map_err(|e| e.to_string())?;
    store::atomic_write_text(&paths.auth_file(), &json)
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

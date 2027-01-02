use std::path::{Path, PathBuf};

use crate::core::models::AppSettings;
use crate::core::paths::{discover_hd2_data_dir, AppPaths};
use crate::core::store;

pub fn load_install_dir(paths: &AppPaths) -> Option<PathBuf> {
    let cfg = paths.config_file();
    let Ok(raw) = std::fs::read_to_string(cfg) else {
        return discover_hd2_data_dir();
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return discover_hd2_data_dir();
    }

    if let Ok(val) = serde_yaml::from_str::<serde_yaml::Value>(trimmed) {
        if let Some(map) = val.as_mapping() {
            for key in ["install_dir", "game_data_dir", "path"] {
                if let Some(s) = map.get(key).and_then(|v| v.as_str()) {
                    let s = s.trim();
                    if !s.is_empty() {
                        return Some(PathBuf::from(s));
                    }
                }
            }
            return None;
        }
        if let Some(s) = val.as_str() {
            let s = s.trim();
            if !s.is_empty() {
                return Some(PathBuf::from(s));
            }
        }
    }

    trimmed.lines().next().map(|l| PathBuf::from(l.trim()))
}

pub fn save_install_dir(paths: &AppPaths, dir: &Path) -> Result<(), String> {
    // Preserve exact legacy single-line format
    store::atomic_write_text(&paths.config_file(), &format!("{}\n", dir.display()))
}

pub fn normalize_hex_color(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    let hex = trimmed.strip_prefix('#')?;
    if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    Some(format!("#{}", hex.to_ascii_lowercase()))
}

const MAX_STAR_SNOOZE_SECS: u64 = 365 * 86_400;

pub fn clamp_star_snooze_until(raw: u64) -> u64 {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    raw.min(now.saturating_add(MAX_STAR_SNOOZE_SECS))
}

pub fn load_settings(paths: &AppPaths) -> AppSettings {
    let mut settings = AppSettings::default();
    let Ok(raw) = std::fs::read_to_string(paths.settings_file()) else {
        return settings;
    };
    let Ok(parsed) = serde_yaml::from_str::<AppSettings>(&raw) else {
        return settings;
    };
    if matches!(parsed.theme.as_str(), "system" | "dark" | "light") {
        settings.theme = parsed.theme;
    }
    if matches!(parsed.deploy_mode.as_str(), "auto" | "hardlink" | "copy") {
        settings.deploy_mode = parsed.deploy_mode;
    }
    if matches!(
        parsed.window_material.as_str(),
        "mica" | "mica_alt" | "acrylic" | "solid"
    ) {
        settings.window_material = parsed.window_material;
    }
    settings.surface_opacity = parsed.surface_opacity.clamp(55, 100);
    if matches!(parsed.library_view.as_str(), "list" | "grid") {
        settings.library_view = parsed.library_view;
    }
    if let Some(accent) = normalize_hex_color(&parsed.accent_color) {
        settings.accent_color = accent;
    }
    if matches!(parsed.language.as_str(), "system" | "zh-CN" | "en-US") {
        settings.language = parsed.language;
    }
    if matches!(
        parsed.duplicate_import_policy.as_str(),
        "ask" | "overwrite" | "keep_both"
    ) {
        settings.duplicate_import_policy = parsed.duplicate_import_policy;
    }
    if let Some(mirror) = crate::core::updater::normalize_mirror_setting(&parsed.github_mirror) {
        settings.github_mirror = mirror;
    } else if !parsed.github_mirror.trim().is_empty() {
        // Fail closed to official GitHub Direct if a hand-edited/corrupted settings.yml contains
        // an invalid mirror value (missing key still defaults to "auto" via serde default).
        settings.github_mirror = "direct".to_string();
    }
    if matches!(
        parsed.star_prompt_status.as_str(),
        "pending" | "snoozed" | "dismissed" | "starred"
    ) {
        settings.star_prompt_status = parsed.star_prompt_status;
    }
    settings.star_prompt_snooze_until = if settings.star_prompt_status == "snoozed" {
        clamp_star_snooze_until(parsed.star_prompt_snooze_until)
    } else {
        0
    };
    if parsed.window_width >= 800 && parsed.window_height >= 520 {
        settings.window_width = parsed.window_width;
        settings.window_height = parsed.window_height;
    }
    settings
}

pub fn save_settings(paths: &AppPaths, settings: &AppSettings) -> Result<(), String> {
    let yaml = serde_yaml::to_string(settings).map_err(|e| e.to_string())?;
    store::atomic_write_text(&paths.settings_file(), &yaml)
}

/// Authoritative OS light/dark app preference from Windows Registry (`AppsUseLightTheme`).
/// Immune to WebView2's `matchMedia(prefers-color-scheme)` being overridden by `win.set_theme(...)`.
#[cfg(windows)]
pub fn is_os_dark_mode() -> bool {
    use winreg::enums::HKEY_CURRENT_USER;
    use winreg::RegKey;

    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    hkcu.open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize")
        .ok()
        .and_then(|k| k.get_value::<u32, _>("AppsUseLightTheme").ok())
        .map(|val| val == 0)
        .unwrap_or(false)
}

#[cfg(not(windows))]
pub fn is_os_dark_mode() -> bool {
    false
}

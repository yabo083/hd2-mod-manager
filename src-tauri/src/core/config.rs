use std::path::{Path, PathBuf};

use crate::core::models::AppSettings;
use crate::core::paths::{discover_hd2_data_dir, AppPaths};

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

pub fn save_install_dir(paths: &AppPaths, dir: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(&paths.base_dir)?;
    // Preserve exact legacy single-line format
    std::fs::write(paths.config_file(), format!("{}\n", dir.display()))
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
    if parsed.window_width >= 800 && parsed.window_height >= 520 {
        settings.window_width = parsed.window_width;
        settings.window_height = parsed.window_height;
    }
    settings
}

pub fn save_settings(paths: &AppPaths, settings: &AppSettings) -> Result<(), String> {
    std::fs::create_dir_all(&paths.base_dir).map_err(|e| e.to_string())?;
    let yaml = serde_yaml::to_string(settings).map_err(|e| e.to_string())?;
    std::fs::write(paths.settings_file(), yaml).map_err(|e| e.to_string())
}

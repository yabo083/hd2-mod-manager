use std::path::{Path, PathBuf};

use regex::Regex;

pub const STEAM_APP_ID: &str = "553850";

#[derive(Debug, Clone)]
pub struct AppPaths {
    pub base_dir: PathBuf,
}

impl AppPaths {
    pub fn new(base_dir: PathBuf) -> Self {
        Self { base_dir }
    }

    /// Resolve the active HD2MM data directory with clean, portable precedence:
    /// 1. `HD2MM_DATA_DIR` environment variable
    /// 2. Executable's own directory if it already looks like an HD2MM root
    /// 3. Current working directory if it already looks like an HD2MM root
    /// 4. Auto-discovered Steam library `<library>/steamapps/common/HD2MM`
    /// 5. Executable's own directory fallback
    pub fn resolve_default() -> Self {
        if let Ok(env_dir) = std::env::var("HD2MM_DATA_DIR") {
            let trimmed = env_dir.trim();
            if !trimmed.is_empty() {
                return Self::new(PathBuf::from(trimmed));
            }
        }

        if let Ok(exe_path) = std::env::current_exe() {
            if let Some(exe_dir) = exe_path.parent() {
                if exe_dir.join("config.yml").is_file() || exe_dir.join("mods").is_dir() {
                    return Self::new(exe_dir.to_path_buf());
                }
            }
        }

        if let Ok(cwd) = std::env::current_dir() {
            if cwd.join("config.yml").is_file() || cwd.join("mods").is_dir() {
                return Self::new(cwd);
            }
        }

        for lib in discover_steam_libraries() {
            let candidate = lib.join("steamapps").join("common").join("HD2MM");
            if candidate.join("config.yml").is_file() || candidate.join("mods").is_dir() {
                return Self::new(candidate);
            }
        }

        let fallback = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(Path::to_path_buf))
            .unwrap_or_else(|| PathBuf::from("."));
        Self::new(fallback)
    }

    pub fn mods_dir(&self) -> PathBuf {
        self.base_dir.join("mods")
    }

    pub fn temp_dir(&self) -> PathBuf {
        self.base_dir.join("temp")
    }

    pub fn downloads_dir(&self) -> PathBuf {
        self.temp_dir().join("downloads")
    }

    pub fn cover_cache_dir(&self) -> PathBuf {
        self.base_dir.join("cache").join("covers")
    }

    pub fn config_file(&self) -> PathBuf {
        self.base_dir.join("config.yml")
    }

    pub fn settings_file(&self) -> PathBuf {
        self.base_dir.join("settings.yml")
    }

    pub fn auth_file(&self) -> PathBuf {
        self.base_dir.join("auth.json")
    }

    pub fn mod_locks_file(&self) -> PathBuf {
        self.base_dir.join("mod_locks.yml")
    }

    pub fn war_status_cache_file(&self) -> PathBuf {
        self.base_dir.join("war_status_cache.json")
    }

    pub fn deploy_state_file(&self) -> PathBuf {
        self.base_dir.join("deploy_state.json")
    }

    pub fn favorites_file(&self) -> PathBuf {
        self.base_dir.join("favorites.json")
    }

    pub fn profiles_file(&self) -> PathBuf {
        self.base_dir.join("profiles.json")
    }

    pub fn groups_file(&self) -> PathBuf {
        self.base_dir.join("mod_groups.json")
    }

    pub fn legacy_mod_name_file(&self) -> PathBuf {
        self.mods_dir().join("mod_name.json")
    }

    pub fn legacy_mod_list_file(&self) -> PathBuf {
        self.mods_dir().join("mod_list.json")
    }

    pub fn ensure_runtime_dirs(&self) -> std::io::Result<()> {
        std::fs::create_dir_all(&self.base_dir)?;
        std::fs::create_dir_all(self.mods_dir())?;
        std::fs::create_dir_all(self.temp_dir())?;
        std::fs::create_dir_all(self.cover_cache_dir())?;
        Ok(())
    }

    /// Sweep orphaned `temp/extract_*` & `temp/stage_*` directories older than `extract_max_age`
    /// and stale partial/orphaned download files in `temp/downloads` older than `partial_max_age`.
    /// Returns `(removed_dirs, removed_files)`.
    pub fn sweep_stale_temp(
        &self,
        extract_max_age: std::time::Duration,
        partial_max_age: std::time::Duration,
    ) -> (usize, usize) {
        let now = std::time::SystemTime::now();
        let mut removed_dirs = 0usize;
        let mut removed_files = 0usize;

        if let Ok(rd) = std::fs::read_dir(self.temp_dir()) {
            for entry in rd.flatten() {
                let path = entry.path();
                let Ok(meta) = std::fs::symlink_metadata(&path) else {
                    continue;
                };
                if meta.file_type().is_symlink() || !meta.is_dir() {
                    continue;
                }
                let name = entry.file_name().to_string_lossy().to_string();
                if !(name.starts_with("extract_") || name.starts_with("stage_")) {
                    continue;
                }
                let age = meta
                    .modified()
                    .ok()
                    .and_then(|m| now.duration_since(m).ok())
                    .unwrap_or_default();
                if age >= extract_max_age && std::fs::remove_dir_all(&path).is_ok() {
                    removed_dirs += 1;
                }
            }
        }

        if let Ok(rd) = std::fs::read_dir(self.downloads_dir()) {
            for entry in rd.flatten() {
                let path = entry.path();
                let Ok(meta) = std::fs::symlink_metadata(&path) else {
                    continue;
                };
                if meta.file_type().is_symlink() || !meta.is_file() {
                    continue;
                }
                let name = entry.file_name().to_string_lossy().to_string();
                let key_opt = name
                    .strip_suffix(".part.json")
                    .or_else(|| name.strip_suffix(".part"));
                if let Some(key) = key_opt {
                    if crate::core::marketplace::is_partial_key_active(key) {
                        continue;
                    }
                }
                let age = meta
                    .modified()
                    .ok()
                    .and_then(|m| now.duration_since(m).ok())
                    .unwrap_or_default();
                if age >= partial_max_age && std::fs::remove_file(&path).is_ok() {
                    removed_files += 1;
                }
            }
        }

        (removed_dirs, removed_files)
    }
}

/// Auto-discover local Steam library roots via Windows Registry + `libraryfolders.vdf`.
pub fn discover_steam_libraries() -> Vec<PathBuf> {
    let mut libs = Vec::new();
    let Some(steam_root) = steam_install_path() else {
        return libs;
    };
    libs.push(steam_root.clone());

    let vdf_path = steam_root.join("steamapps").join("libraryfolders.vdf");
    if let Ok(raw) = std::fs::read_to_string(vdf_path) {
        if let Ok(re) = Regex::new(r#""path"\s+"([^"]+)""#) {
            for cap in re.captures_iter(&raw) {
                let unescaped = cap[1].replace("\\\\", "\\");
                let p = PathBuf::from(unescaped);
                if p.is_dir() && !libs.iter().any(|existing| existing == &p) {
                    libs.push(p);
                }
            }
        }
    }
    libs
}

/// Auto-detect `Helldivers 2/data` from installed Steam libraries if `config.yml` is unset.
pub fn discover_hd2_data_dir() -> Option<PathBuf> {
    for lib in discover_steam_libraries() {
        let data_dir = lib
            .join("steamapps")
            .join("common")
            .join("Helldivers 2")
            .join("data");
        if data_dir.is_dir() {
            return Some(data_dir);
        }
    }
    None
}

#[cfg(windows)]
fn steam_install_path() -> Option<PathBuf> {
    use winreg::enums::HKEY_CURRENT_USER;
    use winreg::RegKey;

    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let key = hkcu.open_subkey(r"Software\Valve\Steam").ok()?;
    let val: String = key.get_value("SteamPath").ok()?;
    let p = PathBuf::from(val.replace('/', "\\"));
    if p.is_dir() {
        Some(p)
    } else {
        None
    }
}

#[cfg(not(windows))]
fn steam_install_path() -> Option<PathBuf> {
    None
}

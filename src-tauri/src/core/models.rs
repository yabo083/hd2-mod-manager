use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct OptionChoice {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub image: Option<String>,
    #[serde(default)]
    pub payload: Option<String>,
    #[serde(default)]
    pub selected: bool,
    #[serde(default)]
    pub children: Vec<OptionGroup>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct OptionGroup {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub image: Option<String>,
    #[serde(default)]
    pub multiple: bool,
    #[serde(default)]
    pub choices: Vec<OptionChoice>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModMeta {
    pub id: String,
    #[serde(default)]
    pub guid: String,
    pub name: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub link: String,
    #[serde(default)]
    pub order: i64,
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub category: String,
    #[serde(default)]
    pub preview: Option<String>,
    pub mod_dir: String,
    pub preview_abs: Option<String>,
    pub payload_mtime: f64,
    pub total_bytes: u64,
    pub is_locked: bool,
    pub conflict_count: usize,
    pub option_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppSettings {
    #[serde(default = "default_theme")]
    pub theme: String,
    #[serde(default = "default_deploy_mode")]
    pub deploy_mode: String,
    #[serde(default = "default_material")]
    pub window_material: String,
    #[serde(default = "default_opacity")]
    pub surface_opacity: u8,
    #[serde(default = "default_library_view")]
    pub library_view: String,
    #[serde(default = "default_accent_color")]
    pub accent_color: String,
    #[serde(default = "default_language")]
    pub language: String,
    #[serde(default = "default_duplicate_import_policy")]
    pub duplicate_import_policy: String,
    #[serde(default = "default_width")]
    pub window_width: u32,
    #[serde(default = "default_height")]
    pub window_height: u32,
}

fn default_theme() -> String {
    "system".to_string()
}
fn default_deploy_mode() -> String {
    "auto".to_string()
}
fn default_material() -> String {
    "mica".to_string()
}
fn default_opacity() -> u8 {
    88
}
fn default_library_view() -> String {
    "list".to_string()
}
fn default_accent_color() -> String {
    "#f5c518".to_string()
}
fn default_language() -> String {
    "system".to_string()
}
fn default_duplicate_import_policy() -> String {
    "ask".to_string()
}
fn default_width() -> u32 {
    1340
}
fn default_height() -> u32 {
    840
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            theme: default_theme(),
            deploy_mode: default_deploy_mode(),
            window_material: default_material(),
            surface_opacity: default_opacity(),
            library_view: default_library_view(),
            accent_color: default_accent_color(),
            language: default_language(),
            duplicate_import_policy: default_duplicate_import_policy(),
            window_width: default_width(),
            window_height: default_height(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ArchiveConflictEntry {
    pub mod_id: String,
    pub mod_name: String,
    pub patch_number: usize,
    pub preview_abs: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ArchiveConflict {
    pub archive_hash: String,
    pub entries: Vec<ArchiveConflictEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct DeployDiffSummary {
    /// `"unconfigured"` | `"synced"` | `"dirty"`
    pub state: String,
    pub added_or_updated: usize,
    pub removed: usize,
    pub disk_modified: usize,
    pub mode_changed: usize,
    pub game_dir_drifted: usize,
    pub reasons: Vec<String>,
    pub last_deployed_at: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeployStatusSummary {
    pub install_dir: Option<String>,
    pub base_dir: String,
    pub can_hardlink: bool,
    pub is_dirty: bool,
    pub diff: DeployDiffSummary,
    pub enabled_mod_count: usize,
    pub total_mod_count: usize,
    pub total_patch_files: usize,
    pub total_bytes: u64,
    pub conflicts: Vec<ArchiveConflict>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeployResult {
    pub total_files: usize,
    pub linked_count: usize,
    pub copied_count: usize,
    pub kept_count: usize,
    pub upgraded_count: usize,
    pub removed_count: usize,
    pub total_bytes: u64,
    pub written_bytes: u64,
    pub mode_used: String,
    pub elapsed_ms: f64,
    pub conflicts: Vec<ArchiveConflict>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PurgeResult {
    pub removed_count: usize,
    pub elapsed_ms: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImportResult {
    pub mod_id: String,
    pub mod_name: String,
    pub updated_existing: bool,
    pub option_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CacheStats {
    pub file_count: usize,
    pub total_bytes: u64,
    pub max_bytes: u64,
    pub ttl_days: u64,
}

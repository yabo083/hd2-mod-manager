use std::path::Path;

use serde::{Deserialize, Serialize};
use url::Url;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NxmLink {
    pub game_domain: String,
    pub mod_id: i64,
    pub file_id: i64,
    pub key: Option<String>,
    pub expires: Option<String>,
    pub user_id: Option<String>,
    pub raw_uri: String,
}

pub fn parse_nxm_uri(uri: &str) -> Option<NxmLink> {
    let text = uri.trim();
    if !text.to_lowercase().starts_with("nxm://") {
        return None;
    }
    let parsed = Url::parse(text).ok()?;
    let game_domain = parsed.host_str()?.trim().to_lowercase();
    if game_domain.is_empty()
        || !game_domain
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return None;
    }
    let parts: Vec<&str> = parsed.path().split('/').filter(|p| !p.is_empty()).collect();
    if parts.len() < 4
        || !parts[0].eq_ignore_ascii_case("mods")
        || !parts[2].eq_ignore_ascii_case("files")
    {
        return None;
    }
    let mod_id = parts[1].parse::<i64>().ok()?;
    let file_id = parts[3].parse::<i64>().ok()?;
    if mod_id <= 0 || file_id <= 0 {
        return None;
    }

    let mut key = None;
    let mut expires = None;
    let mut user_id = None;
    for (k, v) in parsed.query_pairs() {
        match k.as_ref() {
            "key" => key = Some(v.into_owned()),
            "expires" => expires = Some(v.into_owned()),
            "user_id" => user_id = Some(v.into_owned()),
            _ => {}
        }
    }

    Some(NxmLink {
        game_domain,
        mod_id,
        file_id,
        key,
        expires,
        user_id,
        raw_uri: text.to_string(),
    })
}

/// Extract the executable path from a Windows shell command line such as
/// `"C:\Program Files\HD2MM\hd2mm.exe" "%1"` or `C:\Tools\hd2mm.exe "%1"`.
pub fn extract_registered_exe(cmd: &str) -> Option<String> {
    let trimmed = cmd.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(rest) = trimmed.strip_prefix('"') {
        let end = rest.find('"')?;
        let exe = rest[..end].trim();
        if exe.is_empty() {
            None
        } else {
            Some(exe.to_string())
        }
    } else {
        let exe = trimmed.split_whitespace().next()?;
        if exe.is_empty() {
            None
        } else {
            Some(exe.to_string())
        }
    }
}

fn normalize_exe_path_for_cmp(path: &Path) -> String {
    let resolved = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let s = resolved.to_string_lossy().replace('/', "\\");
    let stripped = s.strip_prefix(r"\\?\").unwrap_or(&s);
    stripped.to_ascii_lowercase()
}

/// Exact normalized path comparison between a registry `nxm://` command and `current_exe`.
pub fn command_matches_exe(cmd: &str, current_exe: &Path) -> bool {
    let Some(reg_exe) = extract_registered_exe(cmd) else {
        return false;
    };
    normalize_exe_path_for_cmp(Path::new(&reg_exe)) == normalize_exe_path_for_cmp(current_exe)
}

/// Decide whether an existing `nxm://` registry command should be silently auto-repaired:
/// ONLY when the registered executable's exact filename is `hd2mm.exe` AND that old binary
/// no longer exists on disk (never hijacks Vortex, MO2, `hd2mm-custom.exe`, or an existing copy).
pub fn should_auto_repair_command(cmd: &str, current_exe: &Path) -> bool {
    if command_matches_exe(cmd, current_exe) {
        return false;
    }
    let Some(reg_exe) = extract_registered_exe(cmd) else {
        return false;
    };
    let reg_path = Path::new(&reg_exe);
    let is_hd2mm_binary = reg_path
        .file_name()
        .map(|n| n.to_string_lossy().eq_ignore_ascii_case("hd2mm.exe"))
        .unwrap_or(false);
    is_hd2mm_binary && !reg_path.is_file()
}

#[cfg(windows)]
pub fn register_nxm_protocol() -> Result<String, String> {
    use winreg::enums::HKEY_CURRENT_USER;
    use winreg::RegKey;

    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let cmd = format!("\"{}\" \"%1\"", exe.display());

    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let (base, _) = hkcu
        .create_subkey(r"Software\Classes\nxm")
        .map_err(|e| e.to_string())?;
    base.set_value("", &"URL:Nexus Mod Manager Protocol")
        .map_err(|e| e.to_string())?;
    base.set_value("URL Protocol", &"").map_err(|e| e.to_string())?;

    let (cmd_key, _) = hkcu
        .create_subkey(r"Software\Classes\nxm\shell\open\command")
        .map_err(|e| e.to_string())?;
    cmd_key.set_value("", &cmd).map_err(|e| e.to_string())?;
    Ok(cmd)
}

#[cfg(not(windows))]
pub fn register_nxm_protocol() -> Result<String, String> {
    Err("仅支持 Windows 平台注册 nxm:// 协议".to_string())
}

#[cfg(windows)]
pub fn is_nxm_registered_to_self() -> bool {
    use winreg::enums::HKEY_CURRENT_USER;
    use winreg::RegKey;

    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let Ok(key) = hkcu.open_subkey(r"Software\Classes\nxm\shell\open\command") else {
        return false;
    };
    let Ok(val): Result<String, _> = key.get_value("") else {
        return false;
    };
    command_matches_exe(&val, &exe)
}

/// If `nxm://` currently points to an older/deleted `hd2mm.exe`, silently update it to current exe.
#[cfg(windows)]
pub fn auto_repair_stale_hd2mm_nxm() {
    use winreg::enums::HKEY_CURRENT_USER;
    use winreg::RegKey;

    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    if let Ok(key) = hkcu.open_subkey(r"Software\Classes\nxm\shell\open\command") {
        if let Ok(val) = key.get_value::<String, _>("") {
            if should_auto_repair_command(&val, &exe) {
                let _ = register_nxm_protocol();
            }
        }
    }
}

#[cfg(not(windows))]
pub fn auto_repair_stale_hd2mm_nxm() {}

#[cfg(not(windows))]
pub fn is_nxm_registered_to_self() -> bool {
    false
}

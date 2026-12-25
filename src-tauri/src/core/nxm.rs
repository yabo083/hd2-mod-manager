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
    let parts: Vec<&str> = parsed.path().split('/').filter(|p| !p.is_empty()).collect();
    if parts.len() < 4 || !parts[0].eq_ignore_ascii_case("mods") || !parts[2].eq_ignore_ascii_case("files") {
        return None;
    }
    let mod_id = parts[1].parse::<i64>().ok()?;
    let file_id = parts[3].parse::<i64>().ok()?;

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
    let expected = exe.to_string_lossy().to_lowercase();
    val.to_lowercase().contains(&expected)
}

/// If `nxm://` currently points to an older/deleted HD2MM binary, silently update it to current exe.
#[cfg(windows)]
pub fn auto_repair_stale_hd2mm_nxm() {
    use winreg::enums::HKEY_CURRENT_USER;
    use winreg::RegKey;

    if is_nxm_registered_to_self() {
        return;
    }
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    if let Ok(key) = hkcu.open_subkey(r"Software\Classes\nxm\shell\open\command") {
        if let Ok(val) = key.get_value::<String, _>("") {
            if val.to_lowercase().contains("hd2mm") {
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

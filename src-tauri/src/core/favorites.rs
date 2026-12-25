use crate::core::marketplace::RemoteMod;
use crate::core::paths::AppPaths;
use crate::core::store;

pub fn load_favorites(paths: &AppPaths) -> Vec<RemoteMod> {
    let Ok(raw) = std::fs::read_to_string(paths.favorites_file()) else {
        return Vec::new();
    };
    serde_json::from_str(&raw).unwrap_or_default()
}

pub fn save_favorites(paths: &AppPaths, items: &[RemoteMod]) -> Result<(), String> {
    let json = serde_json::to_string_pretty(items).map_err(|e| e.to_string())?;
    store::atomic_write_text(&paths.favorites_file(), &json)
}

pub fn toggle_favorite(paths: &AppPaths, item: RemoteMod) -> Result<(bool, Vec<RemoteMod>), String> {
    let mut list = load_favorites(paths);
    if let Some(pos) = list
        .iter()
        .position(|x| x.source == item.source && x.remote_id == item.remote_id)
    {
        list.remove(pos);
        save_favorites(paths, &list)?;
        Ok((false, list))
    } else {
        list.insert(0, item);
        save_favorites(paths, &list)?;
        Ok((true, list))
    }
}

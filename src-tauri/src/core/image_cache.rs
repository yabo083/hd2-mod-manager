use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::{Duration, SystemTime};

use image::imageops::FilterType;
use image::ImageReader;
use sha2::{Digest, Sha256};

use crate::core::models::CacheStats;
use crate::core::store;

pub const DEFAULT_MAX_BYTES: u64 = 120 * 1024 * 1024;
pub const DEFAULT_TTL_DAYS: u64 = 14;
const MAX_WIDTH: u32 = 480;
const MAX_PIXELS: u64 = 40_000_000;

pub struct ImageCacheService {
    cache_dir: PathBuf,
    max_bytes: u64,
    ttl_days: u64,
    write_counter: AtomicUsize,
    prune_lock: Mutex<()>,
}

impl ImageCacheService {
    pub fn new(cache_dir: PathBuf, max_bytes: u64, ttl_days: u64) -> Self {
        let _ = std::fs::create_dir_all(&cache_dir);
        Self {
            cache_dir,
            max_bytes,
            ttl_days,
            write_counter: AtomicUsize::new(0),
            prune_lock: Mutex::new(()),
        }
    }

    pub fn default_at(cache_dir: PathBuf) -> Self {
        Self::new(cache_dir, DEFAULT_MAX_BYTES, DEFAULT_TTL_DAYS)
    }

    fn key_hash(url: &str) -> String {
        let mut h = Sha256::new();
        h.update(url.as_bytes());
        hex::encode(h.finalize())
    }

    pub fn get_cached_path(&self, url: &str) -> Option<PathBuf> {
        let hash = Self::key_hash(url);
        let ttl = Duration::from_secs(self.ttl_days * 86400);
        for ext in ["webp", "jpg", "png"] {
            let p = self.cache_dir.join(format!("{hash}.{ext}"));
            if !p.is_file() {
                continue;
            }
            if let Ok(meta) = std::fs::metadata(&p) {
                if let Ok(modified) = meta.modified() {
                    if let Ok(age) = SystemTime::now().duration_since(modified) {
                        if age > ttl {
                            let _ = std::fs::remove_file(&p);
                            return None;
                        }
                    }
                }
            }
            return Some(p);
        }
        None
    }

    pub fn put_bytes(&self, url: &str, raw: &[u8]) -> Result<PathBuf, String> {
        if raw.is_empty() || raw.len() > 16 * 1024 * 1024 {
            return Err("图片数据无效或超过 16MB 限制".to_string());
        }
        std::fs::create_dir_all(&self.cache_dir).map_err(|e| e.to_string())?;

        // Pre-check dimensions before full decode (decompression-bomb protection)
        let reader = ImageReader::new(Cursor::new(raw))
            .with_guessed_format()
            .map_err(|e| e.to_string())?;
        if let Ok((w, h)) = reader.into_dimensions() {
            if (w as u64) * (h as u64) > MAX_PIXELS {
                return Err("图片分辨率超出安全限制".to_string());
            }
        }

        let img = ImageReader::new(Cursor::new(raw))
            .with_guessed_format()
            .map_err(|e| e.to_string())?
            .decode()
            .map_err(|e| e.to_string())?;

        let resized = if img.width() > MAX_WIDTH {
            let new_h = ((img.height() as f64) * (MAX_WIDTH as f64 / img.width() as f64))
                .round()
                .max(1.0) as u32;
            img.resize_exact(MAX_WIDTH, new_h, FilterType::Triangle)
        } else {
            img
        };

        let hash = Self::key_hash(url);
        let final_path = self.cache_dir.join(format!("{hash}.jpg"));

        let rgb = resized.to_rgb8();
        let mut out_buf = Vec::new();
        let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out_buf, 82);
        enc.encode_image(&rgb).map_err(|e| e.to_string())?;

        // Unique sibling temp file (`.hd2mm-<rand>.tmp`) inside `atomic_write_bytes`, so concurrent
        // `put_bytes` for the same URL never collide or delete each other's temp file.
        store::atomic_write_bytes(&final_path, &out_buf)?;

        // `get_cached_path` probes webp -> jpg -> png in that order, so stale siblings at
        // other extensions must go once a fresh `.jpg` exists.
        for stale_ext in ["webp", "png"] {
            let stale = self.cache_dir.join(format!("{hash}.{stale_ext}"));
            if stale.is_file() {
                let _ = std::fs::remove_file(&stale);
            }
        }

        if self.write_counter.fetch_add(1, Ordering::Relaxed) % 16 == 15 {
            let _ = self.prune();
        }
        Ok(final_path)
    }

    pub fn prune(&self) -> (usize, u64) {
        let Ok(_guard) = self.prune_lock.lock() else {
            return (0, 0);
        };
        let Ok(rd) = std::fs::read_dir(&self.cache_dir) else {
            return (0, 0);
        };

        let ttl = Duration::from_secs(self.ttl_days * 86400);
        let now = SystemTime::now();
        let mut evicted = 0usize;
        let mut freed = 0u64;
        let mut entries: Vec<(PathBuf, u64, SystemTime)> = Vec::new();

        for item in rd.flatten() {
            let p = item.path();
            if !p.is_file() {
                continue;
            }
            if p.extension().and_then(|s| s.to_str()) == Some("tmp") {
                let _ = std::fs::remove_file(&p);
                continue;
            }
            let Ok(meta) = item.metadata() else {
                continue;
            };
            let len = meta.len();
            let modified = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
            if now.duration_since(modified).unwrap_or_default() > ttl {
                if std::fs::remove_file(&p).is_ok() {
                    evicted += 1;
                    freed += len;
                }
            } else {
                entries.push((p, len, modified));
            }
        }

        let mut total: u64 = entries.iter().map(|e| e.1).sum();
        if total > self.max_bytes {
            let target = (self.max_bytes as f64 * 0.85) as u64;
            entries.sort_by_key(|e| e.2);
            for (p, len, _) in entries {
                if total <= target {
                    break;
                }
                if std::fs::remove_file(&p).is_ok() {
                    total = total.saturating_sub(len);
                    evicted += 1;
                    freed += len;
                }
            }
        }

        (evicted, freed)
    }

    pub fn stats(&self) -> CacheStats {
        let mut file_count = 0usize;
        let mut total_bytes = 0u64;
        if let Ok(rd) = std::fs::read_dir(&self.cache_dir) {
            for item in rd.flatten() {
                let p = item.path();
                if p.is_file() && p.extension().and_then(|s| s.to_str()) != Some("tmp") {
                    if let Ok(m) = item.metadata() {
                        file_count += 1;
                        total_bytes += m.len();
                    }
                }
            }
        }
        CacheStats {
            file_count,
            total_bytes,
            max_bytes: self.max_bytes,
            ttl_days: self.ttl_days,
        }
    }

    pub fn clear(&self) -> usize {
        let Ok(_guard) = self.prune_lock.lock() else {
            return 0;
        };
        let mut removed = 0usize;
        if let Ok(rd) = std::fs::read_dir(&self.cache_dir) {
            for item in rd.flatten() {
                if item.path().is_file() && std::fs::remove_file(item.path()).is_ok() {
                    removed += 1;
                }
            }
        }
        removed
    }

    pub fn cache_dir(&self) -> &Path {
        &self.cache_dir
    }
}

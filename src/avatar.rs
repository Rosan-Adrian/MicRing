// Gets the Discord avatar from cdn.discordapp.com once and keeps it in %APPDATA%\MicRing\avatars.

use std::path::PathBuf;

use crate::gdip::Bitmap;
use crate::http;
use crate::util;

pub fn folder() -> PathBuf {
    util::folder().join("avatars")
}

pub fn url(user_id: &str, hash: &str, discriminator: &str) -> String {
    if !hash.is_empty() {
        return format!("https://cdn.discordapp.com/avatars/{}/{}.png?size=128", user_id, hash);
    }
    format!("https://cdn.discordapp.com/embed/avatars/{}.png", default_index(user_id, discriminator))
}

fn default_index(user_id: &str, discriminator: &str) -> u64 {
    if !discriminator.is_empty() && discriminator != "0" {
        if let Ok(d) = discriminator.parse::<u64>() {
            return d % 5;
        }
    }
    user_id.parse::<u64>().map(|id| (id >> 22) % 6).unwrap_or(0)
}

fn safe(text: &str) -> String {
    text.chars().map(|c| if r#"<>:"/\|?*"#.contains(c) || (c as u32) < 32 { '_' } else { c }).collect()
}

fn cache_path(user_id: &str, hash: &str, discriminator: &str) -> PathBuf {
    let tag = if hash.is_empty() { format!("default{}", default_index(user_id, discriminator)) } else { hash.to_string() };
    folder().join(format!("{}-{}.png", safe(user_id), safe(&tag)))
}

/// The cached picture if there is one; never goes to the network.
pub fn load_cached(user_id: &str, hash: &str, discriminator: &str) -> Option<Bitmap> {
    if user_id.is_empty() {
        return None;
    }
    let path = cache_path(user_id, hash, discriminator);
    if path.exists() { Bitmap::load(&path) } else { None }
}

/// Path of the cached picture, downloading it first if needed. None when that fails.
pub fn fetch(user_id: &str, hash: &str, discriminator: &str) -> Option<PathBuf> {
    if user_id.is_empty() {
        return None;
    }
    let path = cache_path(user_id, hash, discriminator);
    if path.exists() {
        return Some(path);
    }
    if let Err(e) = download(&url(user_id, hash, discriminator), &path) {
        util::log(&format!("Avatar download failed: {}", e));
        return None;
    }
    // Drop older pictures of the same user.
    let prefix = format!("{}-", safe(user_id));
    if let Ok(entries) = std::fs::read_dir(folder()) {
        for entry in entries.flatten() {
            let p = entry.path();
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with(&prefix) && name.ends_with(".png") && p != path {
                let _ = std::fs::remove_file(&p);
            }
        }
    }
    Some(path)
}

pub fn download(url: &str, path: &PathBuf) -> Result<(), String> {
    std::fs::create_dir_all(path.parent().unwrap()).map_err(|e| e.to_string())?;
    let response = http::request("GET", url, "", &[])?;
    if response.status != 200 {
        return Err(format!("HTTP {} for {}", response.status, url));
    }
    let temp = path.with_extension("png.part");
    std::fs::write(&temp, &response.body).map_err(|e| e.to_string())?;
    // Make sure it is a picture before keeping it.
    if Bitmap::load(&temp).is_none() {
        let _ = std::fs::remove_file(&temp);
        return Err(format!("not a picture: {}", url));
    }
    std::fs::rename(&temp, path).map_err(|e| e.to_string())
}

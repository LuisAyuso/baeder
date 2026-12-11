//! The server address and the last answer to each request, kept on disk.

use std::path::PathBuf;
use std::sync::{OnceLock, RwLock};

static DIR: OnceLock<PathBuf> = OnceLock::new();
static SERVER: RwLock<Option<String>> = RwLock::new(None);

/// Keeps files in `dir`; Android passes the app's internal storage before the UI starts.
#[cfg(any(target_os = "android", test))]
pub fn init(dir: PathBuf) {
    let _ = DIR.set(dir);
}

fn dir() -> &'static PathBuf {
    DIR.get_or_init(|| {
        std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
            .unwrap_or_default()
            .join("baeder")
    })
}

/// The saved server address, or the built-in one.
pub fn server() -> String {
    if let Some(s) = SERVER.read().unwrap().clone() {
        return s;
    }
    let s = std::fs::read_to_string(dir().join("server"))
        .ok()
        .and_then(|s| normalize(&s).ok())
        .unwrap_or_else(|| crate::API.into());
    *SERVER.write().unwrap() = Some(s.clone());
    s
}

/// Saves `url` as the server and returns it as it will be used.
pub fn set_server(url: &str) -> Result<String, String> {
    let url = normalize(url)?;
    std::fs::create_dir_all(dir())
        .and_then(|_| std::fs::write(dir().join("server"), &url))
        .map_err(|e| format!("Konnte nicht gespeichert werden: {e}"))?;
    *SERVER.write().unwrap() = Some(url.clone());
    Ok(url)
}

/// `url` with a scheme (`http://` if it has none) and no trailing slash.
pub fn normalize(url: &str) -> Result<String, String> {
    let url = url.trim().trim_end_matches('/');
    if url.is_empty() || url.contains(char::is_whitespace) {
        return Err("Keine gültige Adresse".into());
    }
    if url.starts_with("http://") || url.starts_with("https://") {
        Ok(url.into())
    } else {
        Ok(format!("http://{url}"))
    }
}

fn cache_file(path: &str) -> PathBuf {
    let name: String = path
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    dir().join("cache").join(name + ".json")
}

/// Keeps `body` as the answer to `path`; a failure only costs the offline copy.
pub fn save(path: &str, body: &str) {
    let file = cache_file(path);
    let written = file
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|_| std::fs::write(&file, body));
    if let Err(e) = written {
        eprintln!("can't cache {path}: {e}");
    }
}

/// The last answer saved for `path`.
pub fn cached(path: &str) -> Option<String> {
    std::fs::read_to_string(cache_file(path)).ok()
}

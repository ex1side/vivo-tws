//! Cache of per-device RFCOMM channel and firmware version
//! (`~/.cache/vivo-tws/cache.json`). Errors are ignored: it is only a hint.

use std::collections::HashMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Default, Debug, Clone, PartialEq, Eq)]
pub struct Cache {
    #[serde(default)]
    pub channels: HashMap<String, u8>,
    #[serde(default)]
    pub firmware: HashMap<String, String>,
}

fn cache_home() -> Option<PathBuf> {
    std::env::var_os("XDG_CACHE_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))
}

fn path() -> Option<PathBuf> {
    Some(cache_home()?.join("vivo-tws").join("cache.json"))
}

/// Same schema, written by the Noctalia plugin 1.x helper.
fn legacy_path() -> Option<PathBuf> {
    Some(cache_home()?.join("vivo-tws.json"))
}

fn read(p: Option<PathBuf>) -> Option<Cache> {
    serde_json::from_slice(&std::fs::read(p?).ok()?).ok()
}

impl Cache {
    pub fn load() -> Cache {
        read(path()).or_else(|| read(legacy_path())).unwrap_or_default()
    }

    pub fn save(&self) {
        let Some(p) = path() else { return };
        if let Some(dir) = p.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Ok(json) = serde_json::to_vec(self) {
            let _ = std::fs::write(p, json);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn falls_back_to_plugin_1x_cache() {
        let dir = tempfile::tempdir().unwrap();
        // SAFETY: the only test in this binary that touches XDG_CACHE_HOME.
        unsafe { std::env::set_var("XDG_CACHE_HOME", dir.path()) };
        std::fs::write(
            dir.path().join("vivo-tws.json"),
            r#"{"channels":{"AA":11},"firmware":{"AA":"2.60.1"}}"#,
        )
        .unwrap();
        assert_eq!(Cache::load().firmware.get("AA").map(String::as_str), Some("2.60.1"));
        let mut c = Cache::load();
        c.firmware.insert("AA".into(), "2.61.0".into());
        c.save();
        assert_eq!(Cache::load().firmware.get("AA").map(String::as_str), Some("2.61.0"));
    }
}

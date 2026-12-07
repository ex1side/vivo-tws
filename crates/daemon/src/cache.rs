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

fn path() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CACHE_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))?;
    Some(base.join("vivo-tws").join("cache.json"))
}

impl Cache {
    pub fn load() -> Cache {
        path()
            .and_then(|p| std::fs::read(p).ok())
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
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

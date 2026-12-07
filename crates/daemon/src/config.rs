//! Service configuration (`~/.config/vivo-tws/config.toml`).

use std::path::{Path, PathBuf};

use serde::Deserialize;
use vivo_proto::Mode;

#[derive(Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(default)]
pub struct Config {
    /// Earbuds to use; `None` picks the paired "vivo"/"iQOO" device.
    pub mac: Option<String>,
    pub tray: bool,
    pub toggle_modes: Vec<Mode>,
    /// Low-battery warning threshold in percent; 0 disables it.
    pub low_battery: u8,
    pub notify_mode: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            mac: None,
            tray: true,
            toggle_modes: vec![Mode::Anc, Mode::Transparency, Mode::Off],
            low_battery: 15,
            notify_mode: false,
        }
    }
}

/// `$XDG_CONFIG_HOME/vivo-tws/config.toml` (default `~/.config/...`).
pub fn path() -> PathBuf {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".config"));
    base.join("vivo-tws").join("config.toml")
}

impl Config {
    /// Missing file → defaults; unreadable or invalid file → defaults plus a warning.
    pub fn load(path: &Path) -> Config {
        let text = match std::fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Config::default(),
            Err(e) => {
                eprintln!("vivo-tws: cannot read {}: {e}; using defaults", path.display());
                return Config::default();
            }
        };
        let mut cfg = match toml::from_str::<Config>(&text) {
            Ok(c) => c,
            Err(e) => {
                eprintln!("vivo-tws: invalid {}: {e}; using defaults", path.display());
                return Config::default();
            }
        };
        if cfg.toggle_modes.is_empty() {
            cfg.toggle_modes = Config::default().toggle_modes;
        }
        cfg
    }
}

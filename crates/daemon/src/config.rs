//! Service configuration (`~/.config/vivo-tws/config.toml`).

use vivo_proto::Mode;

#[derive(Clone, Debug, PartialEq, Eq)]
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

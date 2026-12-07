//! Settings, set-command builders and the fixed session frames.

use crate::frame::{Frame, GAIA, VIVO};
use crate::state::{Mode, State};

const ANC_LEVELS: [(u8, &str); 7] = [
    (3, "adaptive"),
    (1, "mild"),
    (0, "standard"),
    (2, "deep"),
    (5, "plane"),
    (6, "metro"),
    (7, "bus"),
];
const TRANSPARENCY: [(u8, &str); 2] = [(1, "standard"), (2, "voice")];
const EQ: [(u8, &str); 5] = [
    (0, "standard"),
    (1, "vocal"),
    (2, "bass"),
    (3, "treble"),
    (5, "audiobook"),
];
const CYCLE: [(u8, &str); 4] = [
    (11, "all"),
    (10, "anc_transparency"),
    (8, "anc_off"),
    (9, "transparency_off"),
];

const DEFAULT_ANC_LEVEL: u8 = 3;
const DEFAULT_TRANSPARENCY: u8 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Setting {
    Mode(Mode),
    AncLevel(u8),
    Transparency(u8),
    Eq(u8),
    Game(bool),
    WearDetection(bool),
    Cycle(u8),
    Find(bool),
}

impl Setting {
    /// The IPC key this setting is set through (also used for `State.pending`).
    pub fn key(&self) -> &'static str {
        match self {
            Setting::Mode(_) => "mode",
            Setting::AncLevel(_) => "anc-level",
            Setting::Transparency(_) => "transparency",
            Setting::Eq(_) => "eq",
            Setting::Game(_) => "game",
            Setting::WearDetection(_) => "wear-detection",
            Setting::Cycle(_) => "cycle",
            Setting::Find(_) => "find",
        }
    }
}

pub fn parse_mode(value: &str) -> Option<Mode> {
    match value.trim().to_ascii_lowercase().as_str() {
        "anc" | "on" | "nc" => Some(Mode::Anc),
        "off" | "normal" => Some(Mode::Off),
        "transparency" | "tr" | "aware" => Some(Mode::Transparency),
        _ => None,
    }
}

fn lookup(table: &[(u8, &str)], value: &str) -> Option<u8> {
    let v = value.trim().to_ascii_lowercase();
    match v.parse::<u8>() {
        Ok(n) => table.iter().any(|&(c, _)| c == n).then_some(n),
        Err(_) => table.iter().find(|&&(_, name)| name == v).map(|&(c, _)| c),
    }
}

fn parse_bool(value: &str) -> Option<bool> {
    match value.trim().to_ascii_lowercase().as_str() {
        "1" | "on" | "true" | "yes" => Some(true),
        "0" | "off" | "false" | "no" => Some(false),
        _ => None,
    }
}

pub fn parse_setting(key: &str, value: &str) -> Result<Setting, String> {
    let unknown = |what: &str| format!("unknown {what} {value}");
    match key {
        "mode" => parse_mode(value).map(Setting::Mode).ok_or_else(|| unknown("mode")),
        "anc-level" => lookup(&ANC_LEVELS, value)
            .map(Setting::AncLevel)
            .ok_or_else(|| unknown("ANC level")),
        "transparency" => lookup(&TRANSPARENCY, value)
            .map(Setting::Transparency)
            .ok_or_else(|| unknown("transparency type")),
        "eq" => lookup(&EQ, value).map(Setting::Eq).ok_or_else(|| unknown("EQ preset")),
        "cycle" => lookup(&CYCLE, value)
            .map(Setting::Cycle)
            .ok_or_else(|| unknown("long-press cycle")),
        "game" => parse_bool(value)
            .map(Setting::Game)
            .ok_or_else(|| unknown("on/off value")),
        "wear-detection" => parse_bool(value)
            .map(Setting::WearDetection)
            .ok_or_else(|| unknown("on/off value")),
        "find" => parse_bool(value)
            .map(Setting::Find)
            .ok_or_else(|| unknown("on/off value")),
        _ => Err(format!("unknown setting {key}")),
    }
}

fn current_levels(state: &State) -> (u8, u8) {
    let lvl = state
        .anc_level
        .filter(|l| ANC_LEVELS.iter().any(|&(c, _)| c == *l))
        .unwrap_or(DEFAULT_ANC_LEVEL);
    let tr = state
        .transparency
        .filter(|t| TRANSPARENCY.iter().any(|&(c, _)| c == *t))
        .unwrap_or(DEFAULT_TRANSPARENCY);
    (lvl, tr)
}

fn v3(cmd: u16, payload: impl Into<Vec<u8>>) -> Frame {
    Frame::new(3, VIVO, cmd, payload)
}

/// Build the set frame. Noise changes keep the current ANC level / transparency type.
pub fn build_set(setting: &Setting, state: &State) -> Frame {
    let (lvl, tr) = current_levels(state);
    match *setting {
        Setting::Mode(m) => v3(0x0130, [m as u8, lvl, tr]),
        Setting::AncLevel(l) => v3(0x0130, [Mode::Anc as u8, l, tr]),
        Setting::Transparency(t) => v3(0x0130, [Mode::Transparency as u8, lvl, t]),
        Setting::Eq(e) => v3(0x0118, [e]),
        Setting::Game(on) => v3(0x0151, [on as u8]),
        Setting::WearDetection(on) => v3(0x0103, [on as u8]),
        Setting::Cycle(c) => v3(0x0131, [5, c, c]),
        Setting::Find(on) => v3(0x0120, [on as u8]),
    }
}

/// The acknowledgement command the earbuds answer a set with.
pub fn ack_cmd(setting: &Setting) -> u16 {
    build_set(setting, &State::default()).cmd | 0x8000
}

/// The query that re-reads the value a setting changed (None for `find`).
pub fn refresh_query(setting: &Setting) -> Option<Frame> {
    match setting {
        Setting::Mode(_) | Setting::AncLevel(_) | Setting::Transparency(_) => Some(v3(0x0230, [])),
        Setting::Eq(_) => Some(v3(0x0218, [])),
        Setting::Game(_) => Some(v3(0x0251, [])),
        Setting::WearDetection(_) => Some(v3(0x0203, [])),
        Setting::Cycle(_) => Some(v3(0x0231, [5])),
        Setting::Find(_) => None,
    }
}

pub fn next_mode(current: Option<Mode>, order: &[Mode]) -> Mode {
    let Some(&first) = order.first() else {
        return Mode::Anc;
    };
    match current.and_then(|c| order.iter().position(|&m| m == c)) {
        Some(i) => order[(i + 1) % order.len()],
        None => first,
    }
}

pub fn handshake() -> Frame {
    Frame::new(4, GAIA, 0x0300, [])
}

pub fn register_notifications() -> [Frame; 5] {
    [0x0202, 0x0203, 0x0204, 0x0205, 0x0206].map(|cmd| Frame::new(4, VIVO, cmd, []))
}

pub fn battery_query() -> Frame {
    Frame::new(4, VIVO, 0x0207, [])
}

pub fn initial_queries() -> Vec<Frame> {
    vec![
        v3(0x0230, []),
        battery_query(),
        v3(0x020D, []),
        v3(0x0218, []),
        v3(0x0251, []),
        v3(0x0203, []),
        v3(0x0231, [5]),
        v3(0x0202, []),
        v3(0x021B, []),
        v3(0x0249, []),
    ]
}

/// Answer to the earbuds' time request (`0x8509`): plain binary, not BCD.
pub fn time_reply(year: u16, month: u8, day: u8, hour: u8, minute: u8, second: u8) -> Frame {
    v3(
        0x0509,
        [(year / 100) as u8, (year % 100) as u8, month, day, hour, minute, second],
    )
}

fn name_of(table: &[(u8, &'static str)], code: u8) -> Option<&'static str> {
    table.iter().find(|&&(c, _)| c == code).map(|&(_, n)| n)
}

pub fn anc_level_name(code: u8) -> Option<&'static str> {
    name_of(&ANC_LEVELS, code)
}

pub fn transparency_name(code: u8) -> Option<&'static str> {
    name_of(&TRANSPARENCY, code)
}

pub fn eq_name(code: u8) -> Option<&'static str> {
    name_of(&EQ, code)
}

pub fn cycle_name(code: u8) -> Option<&'static str> {
    name_of(&CYCLE, code)
}

/// All `(code, name)` pairs per setting, in UI order.
pub fn anc_levels() -> &'static [(u8, &'static str)] {
    &ANC_LEVELS
}
pub fn transparency_types() -> &'static [(u8, &'static str)] {
    &TRANSPARENCY
}
pub fn eq_presets() -> &'static [(u8, &'static str)] {
    &EQ
}
pub fn cycle_options() -> &'static [(u8, &'static str)] {
    &CYCLE
}

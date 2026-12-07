//! Apply report / notification frames (`0x8xxx`) to [`State`].

use crate::frame::{Frame, VIVO};
use crate::state::*;

/// Update `state` from one frame; returns true when anything changed.
/// Frames with a non-zero status byte, other vendors and unknown commands are ignored.
pub fn apply_report(state: &mut State, frame: &Frame) -> bool {
    if frame.vendor != VIVO {
        return false;
    }
    let before = state.clone();
    let p = frame.payload.as_slice();
    match frame.cmd {
        0x8224 => apply_telemetry(state, p),
        0x8249 => {
            if let Some(devices) = parse_devices(p) {
                state.devices = Some(devices);
            }
        }
        _ if p.first() != Some(&0) => {}
        0x8230 | 0x8130 => {
            if let Some(mode) = p.get(1).copied().and_then(Mode::from_byte) {
                state.mode = Some(mode);
                if let Some(&lvl) = p.get(2) {
                    state.anc_level = Some(lvl);
                }
                if let Some(&tr) = p.get(3) {
                    state.transparency = Some(tr);
                }
            }
        }
        0x8207 if p.len() >= 4 => {
            let chg = p.get(4).copied().unwrap_or(0);
            let slot = |v: u8, bit: u8| Slot {
                level: (v <= 100).then_some(v),
                charging: chg & bit != 0,
            };
            state.battery = Some(Battery {
                left: slot(p[1], 1),
                right: slot(p[2], 2),
                case: slot(p[3], 4),
            });
        }
        0x820D if p.len() >= 2 => {
            let f = p[1];
            let ear = |case: u8, worn: u8| {
                if f & worn != 0 {
                    WearState::Worn
                } else if f & case != 0 {
                    WearState::Case
                } else {
                    WearState::Out
                }
            };
            state.wear = Some(Wear {
                left: ear(0x01, 0x04),
                right: ear(0x02, 0x08),
            });
        }
        0x8218 | 0x8118 if p.len() >= 2 => state.eq = Some(p[1]),
        0x8251 | 0x8151 if p.len() >= 2 && p[1] <= 1 => state.game = Some(p[1] == 1),
        0x8203 | 0x8103 if p.len() >= 2 => state.wear_detection = Some(p[1] != 0),
        0x8231 | 0x8131 if p.len() >= 4 && p[1] == 5 => state.cycle = Some(p[2]),
        0x8202 if p.len() >= 3 => {
            state.double_tap = Some(Tap {
                left: p[1],
                right: p[2] & 0x0F,
            })
        }
        0x821B => {
            if let Some((model, chip)) = parse_model(p) {
                state.model = Some(model);
                state.chip = Some(chip);
            }
        }
        _ => {}
    }
    *state != before
}

fn parse_model(p: &[u8]) -> Option<(String, String)> {
    let n1 = *p.get(1)? as usize;
    let model = p.get(2..2 + n1)?;
    let n2 = *p.get(2 + n1)? as usize;
    let chip = p.get(3 + n1..3 + n1 + n2)?;
    Some((
        String::from_utf8_lossy(model).into_owned(),
        String::from_utf8_lossy(chip).into_owned(),
    ))
}

/// `[global][count]{mac:6 unknown:3 state:1 nameLen:1 name}`.
fn parse_devices(p: &[u8]) -> Option<Vec<PairedDevice>> {
    let count = *p.get(1)? as usize;
    let mut out = Vec::with_capacity(count);
    let mut i = 2;
    for _ in 0..count {
        let head = p.get(i..i + 11)?;
        let mac = head[..6]
            .iter()
            .map(|b| format!("{b:02X}"))
            .collect::<Vec<_>>()
            .join(":");
        let nlen = head[10] as usize;
        let raw = p.get(i + 11..i + 11 + nlen)?;
        let name = raw.split(|&b| b == 0).next().unwrap_or_default();
        let state = match head[9] {
            2 => DeviceState::Active,
            1 => DeviceState::Connected,
            _ => DeviceState::Disconnected,
        };
        out.push(PairedDevice {
            mac,
            name: String::from_utf8_lossy(name).into_owned(),
            state,
        });
        i += 11 + nlen;
    }
    Some(out)
}

/// Telemetry carries JSON; field `V` (e.g. "2.60.1_2.60.1") is the firmware version.
fn apply_telemetry(state: &mut State, p: &[u8]) {
    let Some(start) = p.iter().position(|&b| b == b'{') else {
        return;
    };
    let mut end = p.len();
    while end > start && p[end - 1] == 0 {
        end -= 1;
    }
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(&p[start..end]) else {
        return;
    };
    if let Some(v) = value.get("V").and_then(|v| v.as_str()) {
        let fw = v.split('_').next().unwrap_or(v);
        if fw.contains('.') {
            state.firmware = Some(fw.to_string());
        }
    }
}

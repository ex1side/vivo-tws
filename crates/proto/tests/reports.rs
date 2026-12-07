use vivo_proto::*;

fn hex(s: &str) -> Vec<u8> {
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
        .collect()
}
fn f(cmd: u16, p: &str) -> Frame {
    Frame::new(3, VIVO, cmd, hex(p))
}

#[test]
fn noise() {
    let mut s = State::default();
    assert!(apply_report(&mut s, &f(0x8230, "00010101")));
    assert_eq!(
        (s.mode, s.anc_level, s.transparency),
        (Some(Mode::Off), Some(1), Some(1))
    );
}

#[test]
fn noise_ack_short_payload_keeps_levels() {
    let mut s = State {
        anc_level: Some(1),
        transparency: Some(1),
        ..Default::default()
    };
    apply_report(&mut s, &f(0x8130, "0002"));
    assert_eq!((s.mode, s.anc_level), (Some(Mode::Transparency), Some(1)));
}

#[test]
fn battery_unknown_case() {
    let mut s = State::default();
    apply_report(&mut s, &f(0x8207, "00645fff00"));
    let b = s.battery.unwrap();
    assert_eq!((b.left.level, b.right.level, b.case.level), (Some(100), Some(95), None));
}

#[test]
fn battery_charging_bits() {
    let mut s = State::default();
    apply_report(&mut s, &f(0x8207, "0050506406"));
    let b = s.battery.unwrap();
    assert_eq!(
        (b.left.charging, b.right.charging, b.case.charging),
        (false, true, true)
    );
}

#[test]
fn wear_right_worn_left_out() {
    let mut s = State::default();
    apply_report(&mut s, &f(0x820D, "0008"));
    assert_eq!(
        s.wear.unwrap(),
        Wear {
            left: WearState::Out,
            right: WearState::Worn
        }
    );
}

#[test]
fn eq_game_weardetect_cycle_tap() {
    let mut s = State::default();
    for (c, p) in [
        (0x8218, "0002"),
        (0x8251, "0001"),
        (0x8203, "0001"),
        (0x8231, "00050b0b"),
        (0x8202, "000313"),
    ] {
        apply_report(&mut s, &f(c, p));
    }
    assert_eq!(
        (s.eq, s.game, s.wear_detection, s.cycle),
        (Some(2), Some(true), Some(true), Some(11))
    );
    assert_eq!(s.double_tap.unwrap(), Tap { left: 3, right: 3 });
}

#[test]
fn model_and_chip() {
    let mut s = State::default();
    apply_report(&mut s, &f(0x821B, "000844504432333237410751434333303831"));
    assert_eq!(
        (s.model.as_deref(), s.chip.as_deref()),
        (Some("DPD2327A"), Some("QCC3081"))
    );
}

#[test]
fn devices() {
    let mut s = State::default();
    apply_report(
        &mut s,
        &f(
            0x8249,
            "0002a8934aefe41c6c010c01086964656170616400a0fbc553b7eb7a020c00086950686f6e650000",
        ),
    );
    let d = s.devices.unwrap();
    assert_eq!((d[0].name.as_str(), d[0].state), ("ideapad", DeviceState::Connected));
    assert_eq!(d[0].mac, "A8:93:4A:EF:E4:1C");
    assert_eq!((d[1].name.as_str(), d[1].state), ("iPhone", DeviceState::Disconnected));
}

#[test]
fn telemetry_firmware() {
    let mut s = State::default();
    let json = br#"{"eventId":"A102|10206","V":"2.60.1_2.60.1","C":"100_96"}"#;
    let mut p = vec![0, 0, json.len() as u8];
    p.extend_from_slice(json);
    p.push(0);
    apply_report(&mut s, &Frame::new(3, VIVO, 0x8224, p));
    assert_eq!(s.firmware.as_deref(), Some("2.60.1"));
}

#[test]
fn error_status_and_unknown_cmd_ignored() {
    let mut s = State::default();
    assert!(!apply_report(&mut s, &f(0x8218, "01")));
    assert!(!apply_report(&mut s, &f(0x8999, "00")));
    assert_eq!(s, State::default());
}

#[test]
fn json_shape_matches_plugin() {
    let mut s = State {
        connected: true,
        found: true,
        ..Default::default()
    };
    apply_report(&mut s, &f(0x8230, "00000301"));
    apply_report(&mut s, &f(0x8207, "00645fff00"));
    let v = serde_json::to_value(&s).unwrap();
    assert_eq!(v["mode"], "anc");
    assert_eq!(v["ancLevel"], 3);
    assert_eq!(v["battery"]["case"]["level"], serde_json::Value::Null);
    assert_eq!(v["battery"]["left"]["charging"], false);
}

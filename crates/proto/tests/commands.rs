use vivo_proto::*;

fn hex(s: &str) -> Vec<u8> {
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
        .collect()
}

#[test]
fn mode_keeps_current_levels() {
    let s = State {
        anc_level: Some(0),
        transparency: Some(2),
        ..Default::default()
    };
    assert_eq!(
        build_set(&Setting::Mode(Mode::Transparency), &s).encode(),
        hex("FF030003001B0130020002")
    );
}

#[test]
fn mode_defaults_levels_when_unknown() {
    assert_eq!(
        build_set(&Setting::Mode(Mode::Anc), &State::default()).payload,
        vec![0, 3, 1]
    );
}

#[test]
fn anc_level_switches_to_anc() {
    let s = State {
        transparency: Some(2),
        ..Default::default()
    };
    assert_eq!(build_set(&Setting::AncLevel(2), &s).payload, vec![0, 2, 2]);
}

#[test]
fn standard_level_zero_is_not_treated_as_missing() {
    let s = State {
        anc_level: Some(0),
        transparency: Some(1),
        ..Default::default()
    };
    assert_eq!(build_set(&Setting::Mode(Mode::Off), &s).payload, vec![1, 0, 1]);
}

#[test]
fn simple_sets() {
    let s = State::default();
    assert_eq!(build_set(&Setting::Eq(5), &s).encode(), hex("FF030001001B011805"));
    assert_eq!(build_set(&Setting::Cycle(10), &s).payload, vec![5, 10, 10]);
    assert_eq!(build_set(&Setting::Game(true), &s).cmd, 0x0151);
    assert_eq!(build_set(&Setting::Find(false), &s).payload, vec![0]);
}

#[test]
fn ack_commands() {
    assert_eq!(ack_cmd(&Setting::AncLevel(1)), 0x8130);
    assert_eq!(ack_cmd(&Setting::WearDetection(true)), 0x8103);
    assert_eq!(ack_cmd(&Setting::Find(true)), 0x8120);
}

#[test]
fn parse_vocabulary() {
    assert_eq!(
        parse_setting("mode", "aware").unwrap(),
        Setting::Mode(Mode::Transparency)
    );
    assert_eq!(parse_setting("anc-level", "deep").unwrap(), Setting::AncLevel(2));
    assert_eq!(parse_setting("eq", "bass").unwrap(), Setting::Eq(2));
    assert_eq!(parse_setting("game", "yes").unwrap(), Setting::Game(true));
    assert_eq!(parse_setting("cycle", "all").unwrap(), Setting::Cycle(11));
    assert!(parse_setting("eq", "9").unwrap_err().contains("unknown"));
    assert!(parse_setting("anc-level", "4").is_err());
    assert!(parse_setting("volume", "1").unwrap_err().contains("unknown setting"));
}

#[test]
fn toggle_order() {
    let all = [Mode::Anc, Mode::Transparency, Mode::Off];
    assert_eq!(next_mode(Some(Mode::Anc), &all), Mode::Transparency);
    assert_eq!(next_mode(Some(Mode::Off), &all), Mode::Anc);
    assert_eq!(next_mode(Some(Mode::Off), &[Mode::Anc, Mode::Transparency]), Mode::Anc);
    assert_eq!(next_mode(None, &all), Mode::Anc);
}

#[test]
fn session_frames() {
    assert_eq!(handshake().encode(), hex("FF040000000A0300"));
    assert_eq!(register_notifications()[0].encode(), hex("FF040000001B0202"));
    assert_eq!(battery_query().encode(), hex("FF040000001B0207"));
    assert_eq!(time_reply(2026, 8, 6, 11, 12, 29).payload, hex("141a08060b0c1d"));
    let q = initial_queries();
    assert!(q.iter().any(|f| f.cmd == 0x0231 && f.payload == vec![5]));
    assert!(q.iter().any(|f| f.cmd == 0x0207 && f.version == 4));
}

#[test]
fn names() {
    assert_eq!(anc_level_name(1), Some("mild"));
    assert_eq!(anc_level_name(4), None);
    assert_eq!(transparency_name(2), Some("voice"));
    assert_eq!(eq_name(5), Some("audiobook"));
    assert_eq!(cycle_name(11), Some("all"));
    assert_eq!(eq_presets().len(), 5);
}

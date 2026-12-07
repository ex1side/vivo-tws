use std::process::Command;

const BIN: &str = env!("CARGO_BIN_EXE_vivo-tws");

#[test]
fn no_service_message_and_exit_1() {
    let dir = tempfile::tempdir().unwrap();
    let out = Command::new(BIN).arg("status").env("XDG_RUNTIME_DIR", dir.path()).output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("systemctl --user enable --now vivo-tws"), "{err}");
}

#[test]
fn usage_error_exits_2() {
    let out = Command::new(BIN).arg("frobnicate").output().unwrap();
    assert_eq!(out.status.code(), Some(2));
}

#[test]
fn anc_alias_works_via_argv0() {
    let dir = tempfile::tempdir().unwrap();
    let link = dir.path().join("vivo-anc");
    std::os::unix::fs::symlink(BIN, &link).unwrap();
    let out = Command::new(&link).arg("--help").output().unwrap();
    assert!(out.status.success());
    let help = String::from_utf8_lossy(&out.stdout);
    for word in ["anc", "transparency", "off"] {
        assert!(help.contains(word), "{help}");
    }
}

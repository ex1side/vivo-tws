use std::process::Command;

const BIN: &str = env!("CARGO_BIN_EXE_vivo-tws");

#[test]
fn no_service_message_and_exit_1() {
    let dir = tempfile::tempdir().unwrap();
    let out = Command::new(BIN)
        .arg("status")
        .env("XDG_RUNTIME_DIR", dir.path())
        .output()
        .unwrap();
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

#[test]
fn watch_follow_reports_service_down_and_keeps_running() {
    use std::io::{BufRead, BufReader};
    let dir = tempfile::tempdir().unwrap();
    let mut child = Command::new(BIN)
        .args(["watch", "--follow"])
        .env("XDG_RUNTIME_DIR", dir.path())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut line = String::new();
    BufReader::new(child.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    assert_eq!(line.trim(), r#"{"serviceDown":true}"#);
    std::thread::sleep(std::time::Duration::from_millis(300));
    assert!(child.try_wait().unwrap().is_none(), "keeps retrying instead of exiting");
    child.kill().unwrap();
    let _ = child.wait();
}

#[test]
fn daemon_keeps_running_without_tray_or_bluetooth() {
    let dir = tempfile::tempdir().unwrap();
    let mut child = Command::new(BIN)
        .arg("daemon")
        .env("XDG_RUNTIME_DIR", dir.path())
        .env("XDG_CONFIG_HOME", dir.path())
        .env("XDG_CACHE_HOME", dir.path())
        .env("DBUS_SESSION_BUS_ADDRESS", "unix:path=/nonexistent/session")
        .env("DBUS_SYSTEM_BUS_ADDRESS", "unix:path=/nonexistent/system")
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(1500));
    let still_running = child.try_wait().unwrap().is_none();
    let status = Command::new(BIN)
        .arg("status")
        .env("XDG_RUNTIME_DIR", dir.path())
        .output()
        .unwrap();
    let _ = child.kill();
    let _ = child.wait();
    assert!(still_running, "daemon exited when the tray was unavailable");
    assert!(status.status.success(), "{}", String::from_utf8_lossy(&status.stderr));
}

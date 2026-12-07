//! The tray must appear even when the tray host (StatusNotifierWatcher) starts
//! after the service, as happens at login.

use std::process::{Child, Command, Stdio};
use std::time::Duration;

use tokio::sync::mpsc;

const BIN: &str = env!("CARGO_BIN_EXE_vivo-tws");

struct Kill(Child);
impl Drop for Kill {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

struct FakeWatcher(mpsc::UnboundedSender<String>);

#[zbus::interface(name = "org.kde.StatusNotifierWatcher")]
impl FakeWatcher {
    fn register_status_notifier_item(&self, service: String) {
        let _ = self.0.send(service);
    }
    fn register_status_notifier_host(&self, _service: String) {}
    #[zbus(property)]
    fn is_status_notifier_host_registered(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn protocol_version(&self) -> i32 {
        0
    }
    #[zbus(property)]
    fn registered_status_notifier_items(&self) -> Vec<String> {
        vec![]
    }
}

#[tokio::test]
async fn tray_registers_when_the_tray_host_starts_later() {
    if Command::new("dbus-daemon").arg("--version").output().is_err() {
        eprintln!("skipped: dbus-daemon not installed");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let address = format!("unix:path={}", dir.path().join("bus").display());
    let _bus = Kill(
        Command::new("dbus-daemon")
            .args(["--session", "--nofork", "--nopidfile", &format!("--address={address}")])
            .stdout(Stdio::null())
            .spawn()
            .unwrap(),
    );
    tokio::time::sleep(Duration::from_millis(300)).await;

    let _service = Kill(
        Command::new(BIN)
            .arg("daemon")
            .env("DBUS_SESSION_BUS_ADDRESS", &address)
            .env("DBUS_SYSTEM_BUS_ADDRESS", "unix:path=/nonexistent/system")
            .env("XDG_RUNTIME_DIR", dir.path())
            .env("XDG_CONFIG_HOME", dir.path())
            .env("XDG_CACHE_HOME", dir.path())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    // the service is up and has already looked for a tray host
    tokio::time::sleep(Duration::from_millis(1000)).await;

    let (tx, mut registered) = mpsc::unbounded_channel();
    let _host = zbus::connection::Builder::address(address.as_str())
        .unwrap()
        .serve_at("/StatusNotifierWatcher", FakeWatcher(tx))
        .unwrap()
        .name("org.kde.StatusNotifierWatcher")
        .unwrap()
        .build()
        .await
        .unwrap();

    let item = tokio::time::timeout(Duration::from_secs(5), registered.recv())
        .await
        .expect("the service never registered its tray icon with the late tray host")
        .unwrap();
    assert!(item.starts_with("org.kde.StatusNotifierItem-"), "{item}");
}

mod fake_buds;

use std::path::{Path, PathBuf};

use fake_buds::FakeBuds;
use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;
use tokio::sync::{mpsc, watch};
use vivo_proto::{Mode, State};
use vivo_tws::config::Config;
use vivo_tws::server::{Windows, bind, serve};
use vivo_tws::session::{Session, SessionHandle};

struct Rig {
    buds: FakeBuds,
    path: PathBuf,
    open_rx: mpsc::Receiver<()>,
    _dir: tempfile::TempDir,
}

async fn rig(with_buds: bool) -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("s.sock");
    let (buds, stream) = FakeBuds::tws4();
    let (state_tx, state_rx) = watch::channel(State::default());
    let handle: Option<SessionHandle> = if with_buds {
        Some(Session::start(stream, state_tx.clone()).await.unwrap())
    } else {
        None
    };
    let (_slot_tx, slot_rx) = watch::channel(handle);
    let (_cfg_tx, cfg_rx) = watch::channel(Config::default());
    let (open_tx, open_rx) = mpsc::channel(4);
    let listener = bind(&path).unwrap();
    tokio::spawn(async move {
        let _keep = (_slot_tx, _cfg_tx, state_tx);
        serve(listener, state_rx, slot_rx, cfg_rx, Windows::new(open_tx)).await
    });
    Rig {
        buds,
        path,
        open_rx,
        _dir: dir,
    }
}

struct Client {
    rd: BufReader<tokio::net::unix::OwnedReadHalf>,
    wr: tokio::net::unix::OwnedWriteHalf,
}

impl Client {
    async fn connect(path: &Path) -> Client {
        let (rd, wr) = UnixStream::connect(path).await.unwrap().into_split();
        Client {
            rd: BufReader::new(rd),
            wr,
        }
    }
    async fn send(&mut self, line: &str) {
        self.wr.write_all(format!("{line}\n").as_bytes()).await.unwrap();
    }
    async fn recv(&mut self) -> Value {
        let mut line = String::new();
        tokio::time::timeout(std::time::Duration::from_secs(3), self.rd.read_line(&mut line))
            .await
            .expect("no reply in time")
            .unwrap();
        serde_json::from_str(&line).unwrap()
    }
    async fn request(&mut self, line: &str) -> Value {
        self.send(line).await;
        self.recv().await
    }
}

async fn recv_until(c: &mut Client, pred: impl Fn(&Value) -> bool) -> Value {
    loop {
        let v = c.recv().await;
        if pred(&v) {
            return v;
        }
    }
}

#[tokio::test]
async fn status_and_set_round_trip() {
    let r = rig(true).await;
    let mut c = Client::connect(&r.path).await;
    let v = recv_until_status(&mut c).await;
    assert_eq!(v["ok"], true);
    assert_eq!(v["state"]["mode"], "off");
    let v = c.request(r#"{"cmd":"set","key":"eq","value":"bass"}"#).await;
    assert_eq!(v["ok"], true);
    assert_eq!(v["state"]["eq"], 2);
    let v = c.request(r#"{"cmd":"set","key":"eq","value":"standard"}"#).await;
    assert_eq!(v["state"]["eq"], 0);
    assert_eq!(r.buds.last_set(0x0118), Some(vec![0]));
}

/// Poll status until the initial queries have landed.
async fn recv_until_status(c: &mut Client) -> Value {
    for _ in 0..50 {
        let v = c.request(r#"{"cmd":"status"}"#).await;
        if v["state"]["mode"].is_string() {
            return v;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    panic!("state never populated");
}

#[tokio::test]
async fn toggle_uses_given_modes() {
    let r = rig(true).await;
    let mut c = Client::connect(&r.path).await;
    recv_until_status(&mut c).await;
    let v = c.request(r#"{"cmd":"toggle","modes":["anc","transparency"]}"#).await;
    assert_eq!(v["state"]["mode"], "anc");
    let v = c.request(r#"{"cmd":"toggle","modes":["anc","transparency"]}"#).await;
    assert_eq!(v["state"]["mode"], "transparency");
}

#[tokio::test]
async fn subscribe_streams_changes() {
    let r = rig(true).await;
    let mut c = Client::connect(&r.path).await;
    let first = c.request(r#"{"cmd":"subscribe"}"#).await;
    assert_eq!(first["ok"], true);
    assert!(first["state"].is_object());
    if !first["state"]["model"].is_string() {
        recv_until(&mut c, |v| v["state"]["model"].is_string()).await;
    }
    r.buds.push(0x8251, "0001");
    recv_until(&mut c, |v| v["state"]["game"] == true).await;
}

#[tokio::test]
async fn set_without_earbuds_errors() {
    let r = rig(false).await;
    let mut c = Client::connect(&r.path).await;
    let v = c.request(r#"{"cmd":"set","key":"eq","value":"bass"}"#).await;
    assert_eq!(v["ok"], false);
    assert_eq!(v["error"], "earbuds not connected");
}

#[tokio::test]
async fn invalid_setting_is_reported() {
    let r = rig(true).await;
    let mut c = Client::connect(&r.path).await;
    let v = c.request(r#"{"cmd":"set","key":"eq","value":"9"}"#).await;
    assert_eq!(v["ok"], false);
    assert!(v["error"].as_str().unwrap().contains("unknown EQ preset"));
}

#[tokio::test]
async fn disconnect_notifies_subscribers_and_fails_requests() {
    let r = rig(true).await;
    r.buds.silent_on(0x0118);
    let mut sub = Client::connect(&r.path).await;
    let first = sub.request(r#"{"cmd":"subscribe"}"#).await;
    assert_eq!(first["state"]["connected"], true);
    let mut c = Client::connect(&r.path).await;
    c.send(r#"{"cmd":"set","key":"eq","value":"treble"}"#).await;
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    r.buds.hang_up();
    let v = c.recv().await;
    assert_eq!(v["ok"], false);
    assert!(v["error"].as_str().unwrap().contains("disconnected"));
    recv_until(&mut sub, |v| v["state"]["connected"] == false).await;
}

#[tokio::test]
async fn bad_json_gets_error_line_and_connection_survives() {
    let r = rig(true).await;
    let mut c = Client::connect(&r.path).await;
    let v = c.request("{nope").await;
    assert_eq!(v["ok"], false);
    let v = c.request(r#"{"cmd":"status"}"#).await;
    assert_eq!(v["ok"], true);
}

#[tokio::test]
async fn open_window_is_forwarded() {
    let mut r = rig(true).await;
    let mut c = Client::connect(&r.path).await;
    let v = c.request(r#"{"cmd":"open-window"}"#).await;
    assert_eq!(v["ok"], true);
    assert!(r.open_rx.try_recv().is_ok());
}

#[tokio::test]
async fn stale_socket_is_replaced_live_one_refused() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("s.sock");
    std::fs::write(&path, b"").unwrap();
    let live = bind(&path).expect("stale file replaced");
    let err = bind(&path).unwrap_err();
    assert!(err.to_string().contains("already running"), "{err}");
    drop(live);
}

#[test]
fn config_defaults_and_partial_file() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("c.toml");
    assert_eq!(
        Config::load(&p).toggle_modes,
        vec![Mode::Anc, Mode::Transparency, Mode::Off]
    );
    std::fs::write(
        &p,
        "tray = false\nlow_battery = 20\ntoggle_modes = [\"anc\", \"off\"]\n",
    )
    .unwrap();
    let c = Config::load(&p);
    assert!(!c.tray);
    assert_eq!(c.low_battery, 20);
    assert!(!c.notify_mode);
    assert_eq!(c.toggle_modes, vec![Mode::Anc, Mode::Off]);
    std::fs::write(&p, "this is = = not toml").unwrap();
    assert_eq!(Config::load(&p), Config::default());
}

#[tokio::test]
async fn open_window_raises_existing_gui() {
    let mut r = rig(true).await;
    let mut gui = Client::connect(&r.path).await;
    let first = gui.request(r#"{"cmd":"subscribe","role":"gui"}"#).await;
    assert_eq!(first["ok"], true);
    let mut b = Client::connect(&r.path).await;
    let v = b.request(r#"{"cmd":"open-window"}"#).await;
    assert_eq!(v["ok"], true);
    assert_eq!(v["raised"], true);
    recv_until(&mut gui, |v| v["event"] == "raise").await;
    assert!(r.open_rx.try_recv().is_err(), "no second window launched");
}

#[tokio::test]
async fn open_window_without_gui_requests_launch() {
    let mut r = rig(true).await;
    let mut plain = Client::connect(&r.path).await;
    plain.request(r#"{"cmd":"subscribe"}"#).await; // CLI/Noctalia subscribers are not windows
    let mut c = Client::connect(&r.path).await;
    let v = c.request(r#"{"cmd":"open-window"}"#).await;
    assert_eq!(v["raised"], false);
    assert!(r.open_rx.try_recv().is_ok());
}

#[tokio::test]
async fn probe_never_launches_and_gui_leaving_is_noticed() {
    let mut r = rig(true).await;
    let mut c = Client::connect(&r.path).await;
    let v = c.request(r#"{"cmd":"open-window","launch":false}"#).await;
    assert_eq!(v["raised"], false);
    assert!(r.open_rx.try_recv().is_err());
    {
        let mut gui = Client::connect(&r.path).await;
        gui.request(r#"{"cmd":"subscribe","role":"gui"}"#).await;
        assert_eq!(
            c.request(r#"{"cmd":"open-window","launch":false}"#).await["raised"],
            true
        );
    }
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    assert_eq!(c.request(r#"{"cmd":"open-window"}"#).await["raised"], false);
    assert!(r.open_rx.try_recv().is_ok());
}

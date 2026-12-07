//! Connection to the vivo-tws service: live state subscription plus one-shot commands.

use std::io::{BufRead, BufReader as StdBufReader, Write};
use std::path::Path;
use std::sync::mpsc as std_mpsc;
use std::time::Duration;

use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::net::UnixStream;
use tokio::sync::mpsc;
use vivo_ipc::{ROLE_GUI, Request, Response, parse_line, send_line, socket_path};
use vivo_proto::State;

const RETRY: Duration = Duration::from_secs(2);

#[derive(Debug, Clone)]
pub enum ClientEvent {
    State(State),
    ServiceDown,
    /// A command failed (message for the user).
    Error(String),
    /// Another launch asked this window to come to the front.
    Raise,
}

/// Sends commands to the service; cheap to clone.
#[derive(Clone)]
pub struct CommandSender {
    tx: mpsc::UnboundedSender<Request>,
}

impl CommandSender {
    pub fn set(&self, key: &str, value: impl ToString) {
        let _ = self.tx.send(Request::Set {
            key: key.into(),
            value: value.to_string(),
        });
    }

    pub fn refresh(&self) {
        let _ = self.tx.send(Request::Status);
    }
}

/// Display names, identical to the Noctalia plugin's `translations/en.json`.
pub fn label_for(key: &str, value: u8) -> &'static str {
    let table: &[(u8, &'static str)] = match key {
        "anc_level" => &[
            (3, "Adaptive"),
            (1, "Mild"),
            (0, "Standard"),
            (2, "Deep"),
            (5, "Plane"),
            (6, "Metro"),
            (7, "Bus"),
        ],
        "transparency" => &[(1, "Standard"), (2, "Voice focus")],
        "eq" => &[
            (0, "Standard"),
            (1, "Clear vocals"),
            (2, "Super bass"),
            (3, "Bright treble"),
            (5, "Audiobook"),
        ],
        "cycle" => &[
            (11, "All three"),
            (10, "ANC ↔ Transparency"),
            (8, "ANC ↔ Normal"),
            (9, "Transparency ↔ Normal"),
        ],
        "tap" => &[
            (0, "Voice assistant"),
            (1, "Play / pause"),
            (2, "Previous"),
            (3, "Next"),
            (5, "Translate"),
            (6, "None"),
        ],
        _ => &[],
    };
    table
        .iter()
        .find(|&&(c, _)| c == value)
        .map(|&(_, l)| l)
        .unwrap_or("Unknown")
}

/// Start the background connection thread.
pub fn spawn_client() -> (std_mpsc::Receiver<ClientEvent>, CommandSender) {
    let (events_tx, events_rx) = std_mpsc::channel();
    let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
    std::thread::Builder::new()
        .name("vivo-tws-client".into())
        .spawn(move || {
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("tokio runtime");
            rt.block_on(run(events_tx, cmd_rx));
        })
        .expect("spawn client thread");
    (events_rx, CommandSender { tx: cmd_tx })
}

async fn run(events: std_mpsc::Sender<ClientEvent>, mut commands: mpsc::UnboundedReceiver<Request>) {
    let commands_events = events.clone();
    tokio::spawn(async move {
        while let Some(req) = commands.recv().await {
            let events = commands_events.clone();
            tokio::spawn(async move {
                match command(&req).await {
                    Ok(state) => {
                        let _ = events.send(ClientEvent::State(state));
                    }
                    Err(e) => {
                        let _ = events.send(ClientEvent::Error(e));
                    }
                }
            });
        }
    });
    loop {
        subscribe(&events).await;
        if events.send(ClientEvent::ServiceDown).is_err() {
            return; // window gone
        }
        tokio::time::sleep(RETRY).await;
    }
}

/// Stream states until the connection ends.
async fn subscribe(events: &std_mpsc::Sender<ClientEvent>) {
    let Ok(stream) = UnixStream::connect(socket_path()).await else {
        return;
    };
    let (rd, mut wr) = stream.into_split();
    if send_line(
        &mut wr,
        &Request::Subscribe {
            role: Some(ROLE_GUI.into()),
        },
    )
    .await
    .is_err()
    {
        return;
    }
    let mut lines = BufReader::new(rd).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        if let Some(event) = event_from_line(&line)
            && events.send(event).is_err()
        {
            return;
        }
    }
}

/// A subscription line: a state update or a `raise` event.
pub fn event_from_line(line: &str) -> Option<ClientEvent> {
    match parse_line::<Response>(line).ok()? {
        Response { event: Some(e), .. } if e == "raise" => Some(ClientEvent::Raise),
        Response { state: Some(state), .. } => Some(ClientEvent::State(state)),
        _ => None,
    }
}

/// Ask the service to raise an already open window (never to launch one).
/// True means another window took over and this process should exit.
pub fn window_already_open(socket: &Path) -> bool {
    let probe = || -> std::io::Result<bool> {
        let mut stream = std::os::unix::net::UnixStream::connect(socket)?;
        stream.set_read_timeout(Some(Duration::from_secs(1)))?;
        stream.set_write_timeout(Some(Duration::from_secs(1)))?;
        let mut line = serde_json::to_vec(&Request::OpenWindow { launch: Some(false) })?;
        line.push(b'\n');
        stream.write_all(&line)?;
        let mut reply = String::new();
        StdBufReader::new(&stream).read_line(&mut reply)?;
        Ok(parse_line::<Response>(&reply)
            .ok()
            .and_then(|r| r.raised)
            .unwrap_or(false))
    };
    probe().unwrap_or(false)
}

async fn command(req: &Request) -> Result<State, String> {
    let stream = UnixStream::connect(socket_path())
        .await
        .map_err(|_| "vivo-tws service is not running".to_string())?;
    let (rd, mut wr) = stream.into_split();
    send_line(&mut wr, req).await.map_err(|e| e.to_string())?;
    let line = BufReader::new(rd)
        .lines()
        .next_line()
        .await
        .map_err(|e| e.to_string())?
        .ok_or("the service closed the connection")?;
    match parse_line::<Response>(&line)? {
        Response { ok: true, state, .. } => Ok(state.unwrap_or_default()),
        Response { error, .. } => Err(error.unwrap_or_else(|| "request failed".into())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn labels_match_plugin() {
        assert_eq!(label_for("anc_level", 3), "Adaptive");
        assert_eq!(label_for("eq", 2), "Super bass");
        assert_eq!(label_for("cycle", 10), "ANC ↔ Transparency");
        assert_eq!(label_for("tap", 3), "Next");
        assert_eq!(label_for("transparency", 2), "Voice focus");
        assert_eq!(label_for("eq", 9), "Unknown");
    }

    #[test]
    fn probe_without_service_opens_a_window() {
        let dir = tempfile::tempdir().unwrap();
        assert!(!window_already_open(&dir.path().join("none.sock")));
    }

    #[test]
    fn probe_sees_raised_window_and_never_asks_for_launch() {
        use std::io::{BufRead, Write};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s.sock");
        let listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut line = String::new();
            std::io::BufReader::new(&stream).read_line(&mut line).unwrap();
            (&stream).write_all(b"{\"ok\":true,\"raised\":true}\n").unwrap();
            line
        });
        assert!(window_already_open(&path));
        let sent: serde_json::Value = serde_json::from_str(&server.join().unwrap()).unwrap();
        assert_eq!(sent["cmd"], "open-window");
        assert_eq!(sent["launch"], false);
    }

    #[test]
    fn raise_event_line_maps_to_raise() {
        assert!(matches!(
            event_from_line(r#"{"event":"raise"}"#),
            Some(ClientEvent::Raise)
        ));
        assert!(matches!(
            event_from_line(r#"{"ok":true,"state":{"connected":true}}"#),
            Some(ClientEvent::State(_))
        ));
        assert!(event_from_line("garbage").is_none());
    }

    #[test]
    fn client_reports_service_down_without_socket() {
        let dir = tempfile::tempdir().unwrap();
        // SAFETY: set before the client thread starts; no other test reads this variable.
        unsafe { std::env::set_var("XDG_RUNTIME_DIR", dir.path()) };
        let (rx, _tx) = spawn_client();
        assert!(matches!(
            rx.recv_timeout(Duration::from_secs(3)).unwrap(),
            ClientEvent::ServiceDown
        ));
    }
}

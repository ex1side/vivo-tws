//! Connection to the vivo-tws service: live state subscription plus one-shot commands.

use std::sync::mpsc as std_mpsc;
use std::time::Duration;

use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::net::UnixStream;
use tokio::sync::mpsc;
use vivo_ipc::{parse_line, send_line, socket_path, Request, Response};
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
        let _ = self.tx.send(Request::Set { key: key.into(), value: value.to_string() });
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
        "eq" => &[(0, "Standard"), (1, "Clear vocals"), (2, "Super bass"), (3, "Bright treble"), (5, "Audiobook")],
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
    table.iter().find(|&&(c, _)| c == value).map(|&(_, l)| l).unwrap_or("Unknown")
}

/// Start the background connection thread.
pub fn spawn_client() -> (std_mpsc::Receiver<ClientEvent>, CommandSender) {
    let (events_tx, events_rx) = std_mpsc::channel();
    let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
    std::thread::Builder::new()
        .name("vivo-tws-client".into())
        .spawn(move || {
            let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("tokio runtime");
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
    let Ok(stream) = UnixStream::connect(socket_path()).await else { return };
    let (rd, mut wr) = stream.into_split();
    if send_line(&mut wr, &Request::Subscribe).await.is_err() {
        return;
    }
    let mut lines = BufReader::new(rd).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        if let Ok(Response { state: Some(state), .. }) = parse_line::<Response>(&line) {
            if events.send(ClientEvent::State(state)).is_err() {
                return;
            }
        }
    }
}

async fn command(req: &Request) -> Result<State, String> {
    let stream = UnixStream::connect(socket_path()).await.map_err(|_| "vivo-tws service is not running".to_string())?;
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
    fn client_reports_service_down_without_socket() {
        let dir = tempfile::tempdir().unwrap();
        // SAFETY: set before the client thread starts; no other test reads this variable.
        unsafe { std::env::set_var("XDG_RUNTIME_DIR", dir.path()) };
        let (rx, _tx) = spawn_client();
        assert!(matches!(rx.recv_timeout(Duration::from_secs(3)).unwrap(), ClientEvent::ServiceDown));
    }
}

//! Command-line client of the service.

use std::io::Write;
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::net::UnixStream;
use vivo_ipc::{Request, Response, parse_line, send_line, socket_path};
use vivo_proto::{Mode, Slot, State, anc_level_name, transparency_name};

pub const NO_SERVICE: &str = "vivo-tws service is not running. Start it with: systemctl --user enable --now vivo-tws";

#[derive(Parser, Debug)]
#[command(version, about = "Control vivo TWS earbuds: noise modes, battery, sound settings")]
pub struct Cli {
    #[command(subcommand)]
    pub cmd: Option<Cmd>,
}

#[derive(Subcommand, Debug)]
pub enum Cmd {
    /// Run the background service (tray, socket, earbud connection)
    Daemon {
        /// Do not show the system tray icon
        #[arg(long)]
        no_tray: bool,
    },
    /// Show mode and battery (default)
    Status {
        /// Print the full state as JSON
        #[arg(long)]
        json: bool,
    },
    /// Show battery levels
    Battery,
    /// Active noise cancellation
    #[command(visible_aliases = ["on", "nc"])]
    Anc,
    /// Transparency (aware) mode
    #[command(visible_aliases = ["tr", "aware"])]
    Transparency,
    /// Noise control off
    #[command(visible_alias = "normal")]
    Off,
    /// Cycle noise modes (default order from config: anc transparency off)
    Toggle { modes: Vec<String> },
    /// Change a setting: mode, anc-level, transparency, eq, game, wear-detection, cycle, find
    Set { key: String, value: String },
    /// Print the state as one JSON line per change
    Watch {
        /// Keep running: print {"serviceDown":true} while the service is unavailable and reconnect
        #[arg(long)]
        follow: bool,
    },
    /// Open the settings window
    Open,
}

enum Failure {
    NoService,
    Earbuds(String),
}

impl From<std::io::Error> for Failure {
    fn from(e: std::io::Error) -> Self {
        use std::io::ErrorKind::*;
        match e.kind() {
            NotFound | ConnectionRefused => Failure::NoService,
            _ => Failure::Earbuds(e.to_string()),
        }
    }
}

type Lines = tokio::io::Lines<BufReader<tokio::net::unix::OwnedReadHalf>>;

async fn connect() -> Result<(Lines, tokio::net::unix::OwnedWriteHalf), Failure> {
    let (rd, wr) = UnixStream::connect(socket_path()).await?.into_split();
    Ok((BufReader::new(rd).lines(), wr))
}

async fn read_response(lines: &mut Lines) -> Result<Option<Response>, Failure> {
    match lines.next_line().await? {
        None => Ok(None),
        Some(line) => parse_line::<Response>(&line).map(Some).map_err(Failure::Earbuds),
    }
}

async fn request(req: &Request) -> Result<State, Failure> {
    let (mut lines, mut wr) = connect().await?;
    send_line(&mut wr, req).await?;
    let resp = read_response(&mut lines).await?.ok_or(Failure::NoService)?;
    match resp {
        Response { ok: true, state, .. } => Ok(state.unwrap_or_default()),
        Response { error, .. } => Err(Failure::Earbuds(error.unwrap_or_else(|| "request failed".into()))),
    }
}

fn slot(s: Slot) -> String {
    match s.level {
        Some(l) => format!("{l}%{}", if s.charging { "⚡" } else { "" }),
        None => "?".into(),
    }
}

fn battery_line(s: &State) -> String {
    let b = s.battery.unwrap_or_default();
    format!(
        "battery: left {}  right {}  case {}",
        slot(b.left),
        slot(b.right),
        slot(b.case)
    )
}

/// Two lines: noise mode (with its level / type) and battery.
pub fn human_status(s: &State) -> String {
    let mode = match s.mode {
        _ if !s.connected => "mode: ? (earbuds not connected)".to_string(),
        None => "mode: ?".to_string(),
        Some(Mode::Anc) => match s.anc_level.and_then(anc_level_name) {
            Some(n) => format!("mode: anc ({n})"),
            None => "mode: anc".into(),
        },
        Some(Mode::Transparency) => match s.transparency.and_then(transparency_name) {
            Some(n) => format!("mode: transparency ({n})"),
            None => "mode: transparency".into(),
        },
        Some(Mode::Off) => "mode: off".into(),
    };
    format!("{mode}\n{}", battery_line(s))
}

/// Print one line and flush; false when stdout is gone (e.g. piped into head).
fn emit(line: &str) -> bool {
    let mut out = std::io::stdout().lock();
    writeln!(out, "{line}").and_then(|_| out.flush()).is_ok()
}

enum WatchEnd {
    /// The service closed the stream (or could not be reached); true if any state was printed.
    Closed(Failure, bool),
    StdoutGone,
}

async fn watch_once() -> WatchEnd {
    let mut printed = false;
    let (mut lines, mut wr) = match connect().await {
        Ok(c) => c,
        Err(e) => return WatchEnd::Closed(e, false),
    };
    if let Err(e) = send_line(&mut wr, &Request::Subscribe { role: None }).await {
        return WatchEnd::Closed(e.into(), false);
    }
    loop {
        match read_response(&mut lines).await {
            Ok(Some(Response { state: Some(state), .. })) => {
                let line = serde_json::to_string(&state).unwrap_or_default();
                if !emit(&line) {
                    return WatchEnd::StdoutGone;
                }
                printed = true;
            }
            Ok(Some(_)) => {}
            Ok(None) => return WatchEnd::Closed(Failure::NoService, printed),
            Err(e) => return WatchEnd::Closed(e, printed),
        }
    }
}

async fn watch(follow: bool) -> Result<(), Failure> {
    if !follow {
        return match watch_once().await {
            WatchEnd::Closed(Failure::NoService, _) | WatchEnd::StdoutGone => Ok(()),
            WatchEnd::Closed(e, _) => Err(e),
        };
    }
    // Print the marker once per outage; the next state line after a reconnect ends it.
    let mut reported_down = false;
    loop {
        match watch_once().await {
            WatchEnd::StdoutGone => return Ok(()),
            WatchEnd::Closed(_, printed) => reported_down &= !printed,
        }
        if !reported_down {
            if !emit(r#"{"serviceDown":true}"#) {
                return Ok(());
            }
            reported_down = true;
        }
        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
    }
}

/// Run a client subcommand (everything except `daemon`).
pub async fn run(cmd: Cmd) -> ExitCode {
    let set = |key: &str, value: &str| Request::Set {
        key: key.into(),
        value: value.into(),
    };
    let result = match cmd {
        Cmd::Daemon { .. } => unreachable!("handled by main"),
        Cmd::Watch { follow } => watch(follow).await.map(|_| None),
        Cmd::Status { json: true } => request(&Request::Status)
            .await
            .map(|s| Some(serde_json::to_string_pretty(&s).unwrap_or_default())),
        Cmd::Status { json: false } => request(&Request::Status).await.map(|s| Some(human_status(&s))),
        Cmd::Battery => request(&Request::Status).await.map(|s| Some(battery_line(&s))),
        Cmd::Anc => request(&set("mode", "anc")).await.map(|s| Some(human_status(&s))),
        Cmd::Transparency => request(&set("mode", "transparency"))
            .await
            .map(|s| Some(human_status(&s))),
        Cmd::Off => request(&set("mode", "off")).await.map(|s| Some(human_status(&s))),
        Cmd::Toggle { modes } => {
            let modes = (!modes.is_empty()).then_some(modes);
            request(&Request::Toggle { modes })
                .await
                .map(|s| Some(human_status(&s)))
        }
        Cmd::Set { key, value } => request(&set(&key, &value)).await.map(|s| Some(human_status(&s))),
        Cmd::Open => request(&Request::OpenWindow { launch: None }).await.map(|_| None),
    };
    match result {
        Ok(text) => {
            if let Some(t) = text {
                println!("{t}");
            }
            ExitCode::SUCCESS
        }
        Err(Failure::NoService) => {
            eprintln!("{NO_SERVICE}");
            ExitCode::FAILURE
        }
        Err(Failure::Earbuds(e)) => {
            eprintln!("vivo-tws: {e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vivo_proto::State;

    #[test]
    fn human_status_lines() {
        let s: State = serde_json::from_str(
            r#"{"connected":true,"found":true,"mode":"anc","ancLevel":1,"transparency":1,
        "battery":{"left":{"level":98,"charging":false},"right":{"level":94,"charging":true},"case":{"level":null,"charging":false}}}"#,
        )
        .unwrap();
        assert_eq!(
            human_status(&s),
            "mode: anc (mild)\nbattery: left 98%  right 94%⚡  case ?"
        );
    }

    #[test]
    fn human_status_transparency_and_disconnected() {
        let s: State =
            serde_json::from_str(r#"{"connected":true,"found":true,"mode":"transparency","transparency":2}"#).unwrap();
        assert_eq!(
            human_status(&s),
            "mode: transparency (voice)\nbattery: left ?  right ?  case ?"
        );
        assert_eq!(
            human_status(&State::default()),
            "mode: ? (earbuds not connected)\nbattery: left ?  right ?  case ?"
        );
    }
}

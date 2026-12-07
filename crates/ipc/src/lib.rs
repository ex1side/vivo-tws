//! Messages exchanged with the vivo-tws service over its Unix socket
//! (newline-delimited JSON).

use std::io;
use std::path::PathBuf;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncWrite, AsyncWriteExt};

pub use vivo_proto::State;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(tag = "cmd", rename_all = "kebab-case")]
pub enum Request {
    Status,
    Set {
        key: String,
        value: String,
    },
    Toggle {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        modes: Option<Vec<String>>,
    },
    /// State now, then one line per change. `role: "gui"` marks the settings window,
    /// which also receives `{"event":"raise"}` lines.
    Subscribe {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        role: Option<String>,
    },
    /// Raise the settings window, or start one (unless `launch` is false).
    OpenWindow {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        launch: Option<bool>,
    },
}

pub const ROLE_GUI: &str = "gui";

/// Unsolicited line sent to subscribers, e.g. `{"event":"raise"}`.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Event {
    pub event: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Response {
    #[serde(default)]
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<State>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// `open-window`: true when an existing window was raised.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raised: Option<bool>,
    /// Set when the line is an [`Event`] rather than a reply.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event: Option<String>,
}

impl Response {
    pub fn state(state: State) -> Self {
        Self {
            ok: true,
            state: Some(state),
            error: None,
            raised: None,
            event: None,
        }
    }

    pub fn error(message: impl Into<String>) -> Self {
        Self {
            ok: false,
            state: None,
            error: Some(message.into()),
            raised: None,
            event: None,
        }
    }
}

/// `$XDG_RUNTIME_DIR/vivo-tws.sock`, else `/tmp/vivo-tws-<uid>.sock`.
pub fn socket_path() -> PathBuf {
    match std::env::var_os("XDG_RUNTIME_DIR") {
        Some(dir) if !dir.is_empty() => PathBuf::from(dir).join("vivo-tws.sock"),
        _ => PathBuf::from(format!("/tmp/vivo-tws-{}.sock", uid())),
    }
}

fn uid() -> u32 {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata("/proc/self").map(|m| m.uid()).unwrap_or(0)
}

/// Write `msg` as one JSON line and flush.
pub async fn send_line<W: AsyncWrite + Unpin, T: Serialize>(w: &mut W, msg: &T) -> io::Result<()> {
    let mut line = serde_json::to_vec(msg).map_err(io::Error::other)?;
    line.push(b'\n');
    w.write_all(&line).await?;
    w.flush().await
}

pub fn parse_line<T: DeserializeOwned>(line: &str) -> Result<T, String> {
    serde_json::from_str(line.trim()).map_err(|e| format!("invalid message: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_wire_format() {
        assert_eq!(
            serde_json::to_string(&Request::Set {
                key: "eq".into(),
                value: "bass".into()
            })
            .unwrap(),
            r#"{"cmd":"set","key":"eq","value":"bass"}"#
        );
        assert_eq!(
            parse_line::<Request>(r#"{"cmd":"open-window"}"#).unwrap(),
            Request::OpenWindow { launch: None }
        );
        assert_eq!(
            parse_line::<Request>(r#"{"cmd":"subscribe"}"#).unwrap(),
            Request::Subscribe { role: None }
        );
        assert_eq!(
            parse_line::<Request>(r#"{"cmd":"subscribe","role":"gui"}"#).unwrap(),
            Request::Subscribe {
                role: Some("gui".into())
            }
        );
        let ev = parse_line::<Response>(r#"{"event":"raise"}"#).unwrap();
        assert_eq!(ev.event.as_deref(), Some("raise"));
        assert_eq!(
            parse_line::<Request>(r#"{"cmd":"toggle"}"#).unwrap(),
            Request::Toggle { modes: None }
        );
    }

    #[test]
    fn bad_line_is_error_not_panic() {
        assert!(parse_line::<Request>("{nope").is_err());
    }

    #[test]
    fn error_response_has_no_state() {
        assert_eq!(
            serde_json::to_string(&Response::error("x")).unwrap(),
            r#"{"ok":false,"error":"x"}"#
        );
    }
}

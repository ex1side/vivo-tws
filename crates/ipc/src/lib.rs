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
    Set { key: String, value: String },
    Toggle {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        modes: Option<Vec<String>>,
    },
    Subscribe,
    OpenWindow,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Response {
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<State>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl Response {
    pub fn state(state: State) -> Self {
        Self { ok: true, state: Some(state), error: None }
    }

    pub fn error(message: impl Into<String>) -> Self {
        Self { ok: false, state: None, error: Some(message.into()) }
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
            serde_json::to_string(&Request::Set { key: "eq".into(), value: "bass".into() }).unwrap(),
            r#"{"cmd":"set","key":"eq","value":"bass"}"#
        );
        assert_eq!(parse_line::<Request>(r#"{"cmd":"open-window"}"#).unwrap(), Request::OpenWindow);
        assert_eq!(parse_line::<Request>(r#"{"cmd":"toggle"}"#).unwrap(), Request::Toggle { modes: None });
    }

    #[test]
    fn bad_line_is_error_not_panic() {
        assert!(parse_line::<Request>("{nope").is_err());
    }

    #[test]
    fn error_response_has_no_state() {
        assert_eq!(serde_json::to_string(&Response::error("x")).unwrap(), r#"{"ok":false,"error":"x"}"#);
    }
}

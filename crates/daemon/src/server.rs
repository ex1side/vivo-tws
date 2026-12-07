//! IPC server on the service's Unix socket (newline-delimited JSON).

use std::io;
use std::path::Path;

use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::net::unix::OwnedWriteHalf;
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::{mpsc, watch};
use vivo_ipc::{parse_line, send_line, Request, Response};
use vivo_proto::{parse_mode, parse_setting, Mode, State};

use crate::config::Config;
use crate::session::SessionHandle;

pub const ERR_NOT_CONNECTED: &str = "earbuds not connected";

/// Bind the socket, replacing a stale file but refusing when a service answers.
pub fn bind(path: &Path) -> io::Result<UnixListener> {
    if path.exists() {
        if std::os::unix::net::UnixStream::connect(path).is_ok() {
            return Err(io::Error::new(io::ErrorKind::AddrInUse, "vivo-tws is already running"));
        }
        std::fs::remove_file(path)?;
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    UnixListener::bind(path)
}

#[derive(Clone)]
struct Ctx {
    state: watch::Receiver<State>,
    handle: watch::Receiver<Option<SessionHandle>>,
    cfg: watch::Receiver<Config>,
    open_window: mpsc::Sender<()>,
}

pub async fn serve(
    listener: UnixListener,
    state: watch::Receiver<State>,
    handle: watch::Receiver<Option<SessionHandle>>,
    cfg: watch::Receiver<Config>,
    open_window: mpsc::Sender<()>,
) {
    let ctx = Ctx { state, handle, cfg, open_window };
    loop {
        match listener.accept().await {
            Ok((stream, _)) => {
                tokio::spawn(client(stream, ctx.clone()));
            }
            Err(e) => {
                eprintln!("vivo-tws: accept failed: {e}");
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            }
        }
    }
}

async fn client(stream: UnixStream, mut ctx: Ctx) {
    let (rd, mut wr) = stream.into_split();
    let mut lines = BufReader::new(rd).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        if line.trim().is_empty() {
            continue;
        }
        let request = match parse_line::<Request>(&line) {
            Ok(r) => r,
            Err(e) => {
                if send_line(&mut wr, &Response::error(e)).await.is_err() {
                    return;
                }
                continue;
            }
        };
        if request == Request::Subscribe {
            subscribe(&mut wr, &mut lines, &mut ctx.state).await;
            return;
        }
        let response = handle_request(request, &ctx).await;
        if send_line(&mut wr, &response).await.is_err() {
            return;
        }
    }
}

async fn handle_request(request: Request, ctx: &Ctx) -> Response {
    let result = match request {
        Request::Status => Ok(()),
        Request::Set { key, value } => match parse_setting(&key, &value) {
            Ok(setting) => with_handle(ctx, |h| async move { h.set(setting).await }).await,
            Err(e) => Err(e),
        },
        Request::Toggle { modes } => {
            let order = toggle_order(modes, &ctx.cfg.borrow());
            match order {
                Ok(order) => with_handle(ctx, |h| async move { h.toggle(order).await }).await,
                Err(e) => Err(e),
            }
        }
        Request::OpenWindow => {
            let _ = ctx.open_window.try_send(());
            Ok(())
        }
        Request::Subscribe => unreachable!("handled by the caller"),
    };
    match result {
        Ok(()) => Response::state(ctx.state.borrow().clone()),
        Err(e) => Response::error(e),
    }
}

async fn with_handle<F, Fut>(ctx: &Ctx, f: F) -> Result<(), String>
where
    F: FnOnce(SessionHandle) -> Fut,
    Fut: std::future::Future<Output = Result<(), String>>,
{
    let handle = ctx.handle.borrow().clone();
    match handle {
        Some(h) => f(h).await,
        None => Err(ERR_NOT_CONNECTED.to_string()),
    }
}

fn toggle_order(modes: Option<Vec<String>>, cfg: &Config) -> Result<Vec<Mode>, String> {
    match modes {
        None => Ok(cfg.toggle_modes.clone()),
        Some(list) if list.is_empty() => Ok(cfg.toggle_modes.clone()),
        Some(list) => list.iter().map(|m| parse_mode(m).ok_or_else(|| format!("unknown mode {m}"))).collect(),
    }
}

/// Full state now, then one line per change until the client goes away.
async fn subscribe(
    wr: &mut OwnedWriteHalf,
    lines: &mut tokio::io::Lines<BufReader<tokio::net::unix::OwnedReadHalf>>,
    state: &mut watch::Receiver<State>,
) {
    loop {
        let snapshot = state.borrow_and_update().clone();
        if send_line(wr, &Response::state(snapshot)).await.is_err() {
            return;
        }
        tokio::select! {
            changed = state.changed() => if changed.is_err() { return },
            line = lines.next_line() => match line {
                Ok(Some(_)) => continue, // further requests on a subscription are ignored
                _ => return,
            },
        }
    }
}

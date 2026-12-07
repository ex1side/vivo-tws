//! IPC server on the service's Unix socket (newline-delimited JSON).

use std::io;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::net::unix::OwnedWriteHalf;
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::{broadcast, mpsc, watch};
use vivo_ipc::{Event, ROLE_GUI, Request, Response, parse_line, send_line};
use vivo_proto::{Mode, State, parse_mode, parse_setting};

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

/// Settings-window bookkeeping shared by the socket server and the tray:
/// raise a running window, or ask for a new one to be launched.
#[derive(Clone)]
pub struct Windows {
    guis: Arc<AtomicUsize>,
    raise: broadcast::Sender<()>,
    launch: mpsc::Sender<()>,
}

impl Windows {
    /// `launch` receives one `()` per window that should be started.
    pub fn new(launch: mpsc::Sender<()>) -> Windows {
        Windows {
            guis: Arc::new(AtomicUsize::new(0)),
            raise: broadcast::channel(4).0,
            launch,
        }
    }

    /// Raise the open window (returns true), else request a launch when `launch` is set.
    pub fn open(&self, launch: bool) -> bool {
        if self.guis.load(Ordering::SeqCst) > 0 {
            let _ = self.raise.send(());
            return true;
        }
        if launch {
            let _ = self.launch.try_send(());
        }
        false
    }

    fn register(&self) -> GuiGuard {
        self.guis.fetch_add(1, Ordering::SeqCst);
        GuiGuard(self.guis.clone())
    }
}

/// Counts a connected settings window for as long as it lives.
struct GuiGuard(Arc<AtomicUsize>);

impl Drop for GuiGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

#[derive(Clone)]
struct Ctx {
    state: watch::Receiver<State>,
    handle: watch::Receiver<Option<SessionHandle>>,
    cfg: watch::Receiver<Config>,
    windows: Windows,
}

pub async fn serve(
    listener: UnixListener,
    state: watch::Receiver<State>,
    handle: watch::Receiver<Option<SessionHandle>>,
    cfg: watch::Receiver<Config>,
    windows: Windows,
) {
    let ctx = Ctx {
        state,
        handle,
        cfg,
        windows,
    };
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
        if let Request::Subscribe { role } = &request {
            let gui = role.as_deref() == Some(ROLE_GUI);
            let raise = gui.then(|| ctx.windows.raise.subscribe());
            let _guard = gui.then(|| ctx.windows.register());
            subscribe(&mut wr, &mut lines, &mut ctx.state, raise).await;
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
        Request::OpenWindow { launch } => {
            let raised = ctx.windows.open(launch.unwrap_or(true));
            return Response {
                raised: Some(raised),
                ..Response::state(ctx.state.borrow().clone())
            };
        }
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
        Request::Subscribe { .. } => unreachable!("handled by the caller"),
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
        Some(list) => list
            .iter()
            .map(|m| parse_mode(m).ok_or_else(|| format!("unknown mode {m}")))
            .collect(),
    }
}

/// Full state now, then one line per change until the client goes away.
async fn subscribe(
    wr: &mut OwnedWriteHalf,
    lines: &mut tokio::io::Lines<BufReader<tokio::net::unix::OwnedReadHalf>>,
    state: &mut watch::Receiver<State>,
    mut raise: Option<broadcast::Receiver<()>>,
) {
    let mut snapshot_due = true;
    loop {
        if snapshot_due {
            let snapshot = state.borrow_and_update().clone();
            if send_line(wr, &Response::state(snapshot)).await.is_err() {
                return;
            }
        }
        snapshot_due = true;
        let raised = async {
            match raise.as_mut() {
                // Ok or Lagged: a raise was requested. Closed: never fires again.
                Some(rx) => {
                    if let Err(broadcast::error::RecvError::Closed) = rx.recv().await {
                        std::future::pending().await
                    }
                }
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            changed = state.changed() => if changed.is_err() { return },
            _ = raised => {
                snapshot_due = false;
                if send_line(wr, &Event { event: "raise".into() }).await.is_err() {
                    return;
                }
            }
            line = lines.next_line() => match line {
                Ok(Some(_)) => continue, // further requests on a subscription are ignored
                _ => return,
            },
        }
    }
}

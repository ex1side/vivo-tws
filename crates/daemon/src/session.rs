//! Earbud session engine: drives the protocol over any byte stream.
//!
//! One task reads frames and applies them to the shared [`State`]; another owns
//! the write half and runs commands one at a time (the earbuds accept a single
//! client and answer in order).

use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::{Datelike, Local, Timelike};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, ReadHalf, WriteHalf};
use tokio::sync::{mpsc, oneshot, watch};
use vivo_proto::*;

const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(3);
const ACK_TIMEOUT: Duration = Duration::from_secs(2);
const REFRESH_TIMEOUT: Duration = Duration::from_secs(1);
const BATTERY_INTERVAL: Duration = Duration::from_secs(300);
const NOISE_ATTEMPTS: u32 = 3;
const NOISE_RETRY_DELAY: Duration = Duration::from_secs(1);

pub const ERR_DISCONNECTED: &str = "earbuds disconnected";

#[derive(Debug)]
pub enum SessionError {
    HandshakeTimeout,
    Io(std::io::Error),
}

impl std::fmt::Display for SessionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SessionError::HandshakeTimeout => write!(f, "earbuds did not answer the handshake"),
            SessionError::Io(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for SessionError {}

enum Job {
    Set(Setting, oneshot::Sender<Result<(), String>>),
}

/// Who is waiting for which reply command; receives the reply's status byte.
type Waiter = Arc<Mutex<Option<(u16, oneshot::Sender<u8>)>>>;

#[derive(Clone)]
pub struct SessionHandle {
    jobs: mpsc::Sender<Job>,
    closed: watch::Receiver<bool>,
    state: watch::Receiver<State>,
}

impl SessionHandle {
    pub async fn set(&self, setting: Setting) -> Result<(), String> {
        let (tx, rx) = oneshot::channel();
        self.jobs
            .send(Job::Set(setting, tx))
            .await
            .map_err(|_| ERR_DISCONNECTED.to_string())?;
        rx.await.unwrap_or_else(|_| Err(ERR_DISCONNECTED.to_string()))
    }

    pub async fn toggle(&self, order: Vec<Mode>) -> Result<(), String> {
        let current = self.state.borrow().mode;
        self.set(Setting::Mode(next_mode(current, &order))).await
    }

    /// Resolves once the connection to the earbuds is gone.
    pub async fn closed(&self) {
        wait_closed(&mut self.closed.clone()).await;
    }
}

pub struct Session;

impl Session {
    pub async fn start<S>(stream: S, events: watch::Sender<State>) -> Result<SessionHandle, SessionError>
    where
        S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    {
        let (mut rd, mut wr) = tokio::io::split(stream);
        let mut dec = Decoder::default();

        write(&mut wr, &handshake()).await?;
        tokio::time::timeout(HANDSHAKE_TIMEOUT, async {
            let mut buf = [0u8; 1024];
            loop {
                while let Some(f) = dec.next_frame() {
                    if f.vendor == GAIA && f.cmd == 0x8300 {
                        return Ok(());
                    }
                }
                let n = rd.read(&mut buf).await.map_err(SessionError::Io)?;
                if n == 0 {
                    return Err(SessionError::Io(std::io::ErrorKind::UnexpectedEof.into()));
                }
                dec.push(&buf[..n]);
            }
        })
        .await
        .map_err(|_| SessionError::HandshakeTimeout)??;

        events.send_modify(|s| {
            s.connected = true;
            s.pending = None;
            s.error = None;
        });

        let (closed_tx, closed_rx) = watch::channel(false);
        let (jobs_tx, jobs_rx) = mpsc::channel(32);
        let (raw_tx, raw_rx) = mpsc::unbounded_channel::<Frame>();
        let waiter: Waiter = Arc::new(Mutex::new(None));

        // Frames already buffered after the handshake reply are handled by the reader.
        tokio::spawn(reader(
            rd,
            dec,
            events.clone(),
            waiter.clone(),
            raw_tx.clone(),
            closed_tx,
        ));
        tokio::spawn(writer(wr, jobs_rx, raw_rx, events.clone(), waiter, closed_rx.clone()));

        for f in register_notifications().into_iter().chain(initial_queries()) {
            let _ = raw_tx.send(f);
        }

        Ok(SessionHandle {
            jobs: jobs_tx,
            closed: closed_rx,
            state: events.subscribe(),
        })
    }
}

/// Await the closed flag without holding its borrow guard across awaits.
async fn wait_closed(rx: &mut watch::Receiver<bool>) {
    let _ = rx.wait_for(|c| *c).await;
}

async fn write<W: AsyncWrite + Unpin>(wr: &mut W, f: &Frame) -> Result<(), SessionError> {
    wr.write_all(&f.encode()).await.map_err(SessionError::Io)?;
    wr.flush().await.map_err(SessionError::Io)
}

fn local_time_reply() -> Frame {
    let now = Local::now();
    time_reply(
        now.year() as u16,
        now.month() as u8,
        now.day() as u8,
        now.hour() as u8,
        now.minute() as u8,
        now.second() as u8,
    )
}

async fn reader<R: AsyncRead + Unpin>(
    mut rd: ReadHalf<R>,
    mut dec: Decoder,
    events: watch::Sender<State>,
    waiter: Waiter,
    raw: mpsc::UnboundedSender<Frame>,
    closed: watch::Sender<bool>,
) {
    let mut buf = [0u8; 4096];
    'outer: loop {
        while let Some(f) = dec.next_frame() {
            if f.vendor == VIVO && f.cmd == 0x8509 {
                let _ = raw.send(local_time_reply());
            }
            events.send_if_modified(|s| apply_report(s, &f));
            let mut w = waiter.lock().unwrap();
            if w.as_ref().is_some_and(|(cmd, _)| *cmd == f.cmd) {
                let (_, tx) = w.take().unwrap();
                let _ = tx.send(f.payload.first().copied().unwrap_or(0));
            }
        }
        match rd.read(&mut buf).await {
            Ok(0) | Err(_) => break 'outer,
            Ok(n) => dec.push(&buf[..n]),
        }
    }
    waiter.lock().unwrap().take();
    events.send_modify(|s| {
        s.connected = false;
        s.pending = None;
    });
    let _ = closed.send(true);
}

async fn writer<W: AsyncWrite + Unpin>(
    mut wr: WriteHalf<W>,
    mut jobs: mpsc::Receiver<Job>,
    mut raw: mpsc::UnboundedReceiver<Frame>,
    events: watch::Sender<State>,
    waiter: Waiter,
    mut closed: watch::Receiver<bool>,
) {
    let mut closed_signal = closed.clone();
    let mut battery = tokio::time::interval_at(tokio::time::Instant::now() + BATTERY_INTERVAL, BATTERY_INTERVAL);
    loop {
        tokio::select! {
            biased;
            _ = wait_closed(&mut closed_signal) => return,
            Some(f) = raw.recv() => {
                if write(&mut wr, &f).await.is_err() { return; }
            }
            Some(Job::Set(setting, reply)) = jobs.recv() => {
                let result = run_set(&mut wr, &setting, &events, &waiter, &mut closed).await;
                let _ = reply.send(result);
            }
            _ = battery.tick() => {
                if write(&mut wr, &battery_query()).await.is_err() { return; }
            }
        }
    }
}

/// Send `frame`, then wait for `reply_cmd` (or the connection closing / timeout);
/// returns the reply's status byte (0 = ok).
async fn exchange<W: AsyncWrite + Unpin>(
    wr: &mut WriteHalf<W>,
    frame: &Frame,
    reply_cmd: u16,
    timeout: Duration,
    waiter: &Waiter,
    closed: &mut watch::Receiver<bool>,
) -> Result<u8, String> {
    let (tx, rx) = oneshot::channel();
    *waiter.lock().unwrap() = Some((reply_cmd, tx));
    write(wr, frame).await.map_err(|_| ERR_DISCONNECTED.to_string())?;
    let result = tokio::select! {
        r = rx => r.map_err(|_| ERR_DISCONNECTED.to_string()),
        _ = wait_closed(closed) => Err(ERR_DISCONNECTED.to_string()),
        _ = tokio::time::sleep(timeout) => Err("earbuds did not answer (timed out)".to_string()),
    };
    waiter.lock().unwrap().take();
    result
}

/// For noise settings: whether `state` shows the requested mode (and level / type).
fn noise_applied(setting: &Setting, state: &State) -> Option<bool> {
    match *setting {
        Setting::Mode(m) => Some(state.mode == Some(m)),
        Setting::AncLevel(l) => Some(state.mode == Some(Mode::Anc) && state.anc_level == Some(l)),
        Setting::Transparency(t) => Some(state.mode == Some(Mode::Transparency) && state.transparency == Some(t)),
        _ => None,
    }
}

async fn run_set<W: AsyncWrite + Unpin>(
    wr: &mut WriteHalf<W>,
    setting: &Setting,
    events: &watch::Sender<State>,
    waiter: &Waiter,
    closed: &mut watch::Receiver<bool>,
) -> Result<(), String> {
    events.send_modify(|s| s.pending = Some(setting.key().to_string()));
    let result = set_with_retry(wr, setting, events, waiter, closed).await;
    events.send_modify(|s| s.pending = None);
    result
}

/// The earbuds ack but ignore a noise change while the previous one is still
/// switching (~1-2 s): re-read the mode after each set and resend if needed.
async fn set_with_retry<W: AsyncWrite + Unpin>(
    wr: &mut WriteHalf<W>,
    setting: &Setting,
    events: &watch::Sender<State>,
    waiter: &Waiter,
    closed: &mut watch::Receiver<bool>,
) -> Result<(), String> {
    for attempt in 1..=NOISE_ATTEMPTS {
        let frame = build_set(setting, &events.borrow());
        match exchange(wr, &frame, ack_cmd(setting), ACK_TIMEOUT, waiter, closed).await? {
            0 => {}
            status => {
                return Err(format!("the earbuds rejected the setting (status {status})"));
            }
        }
        if let Some(q) = refresh_query(setting) {
            // Best effort: the ack already carries the new value for most settings.
            let _ = exchange(wr, &q, q.cmd | 0x8000, REFRESH_TIMEOUT, waiter, closed).await;
        }
        if noise_applied(setting, &events.borrow()) != Some(false) {
            return Ok(());
        }
        if attempt < NOISE_ATTEMPTS {
            tokio::select! {
                _ = tokio::time::sleep(NOISE_RETRY_DELAY) => {}
                _ = wait_closed(closed) => return Err(ERR_DISCONNECTED.to_string()),
            }
        }
    }
    Err("the earbuds did not switch modes; try again in a moment".to_string())
}

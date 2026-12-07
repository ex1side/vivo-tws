//! Simulated vivo TWS 4 on the far end of an in-memory duplex stream.
#![allow(dead_code)]

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt, DuplexStream};
use tokio::sync::{mpsc, watch};
use vivo_proto::{Decoder, Frame, GAIA, State, VIVO};

pub fn hex(s: &str) -> Vec<u8> {
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
        .collect()
}

#[derive(Default)]
struct Inner {
    seen: Vec<u16>,
    sets: HashMap<u16, Vec<u8>>,
    silent: HashSet<u16>,
    reject: HashSet<u16>,
    /// Sets of a command that are acked but not applied (earbuds busy switching modes).
    ignore: HashMap<u16, u32>,
    noise: [u8; 3],
    eq: u8,
    game: u8,
    wear_detection: u8,
    cycle: u8,
}

enum Ctl {
    Push(Frame),
    HangUp,
}

#[derive(Clone)]
pub struct FakeBuds {
    inner: Arc<Mutex<Inner>>,
    ctl: mpsc::UnboundedSender<Ctl>,
}

impl FakeBuds {
    /// Earbuds in the state captured from a real TWS 4: normal mode, mild ANC, super bass.
    pub fn tws4() -> (FakeBuds, DuplexStream) {
        let (ours, theirs) = tokio::io::duplex(4096);
        let inner = Arc::new(Mutex::new(Inner {
            noise: [1, 1, 1],
            eq: 2,
            game: 0,
            wear_detection: 1,
            cycle: 0x0b,
            ..Default::default()
        }));
        let (ctl, rx) = mpsc::unbounded_channel();
        tokio::spawn(run(theirs, inner.clone(), rx));
        (FakeBuds { inner, ctl }, ours)
    }

    pub fn saw(&self, cmd: u16) -> bool {
        self.inner.lock().unwrap().seen.contains(&cmd)
    }
    pub fn last_set(&self, cmd: u16) -> Option<Vec<u8>> {
        self.inner.lock().unwrap().sets.get(&cmd).cloned()
    }
    /// Ack the next `n` sets of `cmd` without applying them.
    pub fn ignore_next(&self, cmd: u16, n: u32) {
        self.inner.lock().unwrap().ignore.insert(cmd, n);
    }
    pub fn sets_seen(&self, cmd: u16) -> usize {
        self.inner.lock().unwrap().seen.iter().filter(|&&c| c == cmd).count()
    }
    /// Answer this set command with a non-zero status byte.
    pub fn reject_on(&self, cmd: u16) {
        self.inner.lock().unwrap().reject.insert(cmd);
    }
    pub fn silent_on(&self, cmd: u16) {
        self.inner.lock().unwrap().silent.insert(cmd);
    }
    pub fn push(&self, cmd: u16, payload: &str) {
        let _ = self.ctl.send(Ctl::Push(Frame::new(3, VIVO, cmd, hex(payload))));
    }
    pub fn hang_up(&self) {
        let _ = self.ctl.send(Ctl::HangUp);
    }
}

fn reply(inner: &mut Inner, f: &Frame) -> Vec<Frame> {
    let v = |cmd: u16, p: Vec<u8>| Frame::new(3, VIVO, cmd, p);
    match f.cmd {
        0x0300 => vec![Frame::new(3, GAIA, 0x8300, vec![0, 3, 3, 1]), v(0x8509, vec![0])],
        0x0202 if f.version == 4 => vec![v(0x8202, vec![0, 3, 0x13])],
        0x0203..=0x0206 if f.version == 4 => vec![v(f.cmd | 0x8000, vec![0])],
        0x0230 => vec![v(0x8230, vec![0, inner.noise[0], inner.noise[1], inner.noise[2]])],
        0x0207 => vec![v(0x8207, hex("00645fff00"))],
        0x020D => vec![v(0x820D, vec![0, 0x08])],
        0x0218 => vec![v(0x8218, vec![0, inner.eq])],
        0x0251 => vec![v(0x8251, vec![0, inner.game])],
        0x0203 => vec![v(0x8203, vec![0, inner.wear_detection])],
        0x0231 => vec![v(0x8231, vec![0, 5, inner.cycle, inner.cycle])],
        0x0202 => vec![v(0x8202, vec![0, 3, 0x13])],
        0x021B => vec![v(0x821B, hex("000844504432333237410751434333303831"))],
        0x0249 => vec![v(0x8249, hex("0001a8934aefe41c6c010c01086964656170616400"))],
        0x0130 => {
            inner.noise = [f.payload[0], f.payload[1], f.payload[2]];
            vec![v(0x8130, vec![0, f.payload[0]])]
        }
        0x0118 => {
            inner.eq = f.payload[0];
            vec![v(0x8118, vec![0, f.payload[0]])]
        }
        0x0151 => {
            inner.game = f.payload[0];
            vec![v(0x8151, vec![0, f.payload[0]])]
        }
        0x0103 => {
            inner.wear_detection = f.payload[0];
            vec![v(0x8103, vec![0, f.payload[0]])]
        }
        0x0131 => {
            inner.cycle = f.payload[1];
            vec![v(0x8131, vec![0, 5, f.payload[1], f.payload[2]])]
        }
        0x0120 => vec![v(0x8120, vec![0, f.payload[0]])],
        _ => vec![],
    }
}

async fn run(mut io: DuplexStream, inner: Arc<Mutex<Inner>>, mut ctl: mpsc::UnboundedReceiver<Ctl>) {
    let mut dec = Decoder::default();
    let mut buf = [0u8; 1024];
    loop {
        tokio::select! {
            n = io.read(&mut buf) => {
                let Ok(n) = n else { return };
                if n == 0 { return; }
                dec.push(&buf[..n]);
                while let Some(f) = dec.next_frame() {
                    let out = {
                        let mut g = inner.lock().unwrap();
                        g.seen.push(f.cmd);
                        if f.cmd & 0xFF00 == 0x0100 { g.sets.insert(f.cmd, f.payload.clone()); }
                        if g.silent.contains(&f.cmd) {
                            vec![]
                        } else if g.reject.contains(&f.cmd) {
                            vec![Frame::new(3, VIVO, f.cmd | 0x8000, vec![1])]
                        } else if g.ignore.get(&f.cmd).is_some_and(|&n| n > 0) {
                            *g.ignore.get_mut(&f.cmd).unwrap() -= 1;
                            vec![Frame::new(3, VIVO, f.cmd | 0x8000, vec![0, f.payload[0]])]
                        } else {
                            reply(&mut g, &f)
                        }
                    };
                    for r in out {
                        if io.write_all(&r.encode()).await.is_err() { return; }
                    }
                }
            }
            c = ctl.recv() => match c {
                Some(Ctl::Push(f)) => { if io.write_all(&f.encode()).await.is_err() { return; } }
                Some(Ctl::HangUp) | None => return,
            }
        }
    }
}

/// Wait (up to 2 s per change) until `pred` holds for the published state.
pub async fn wait_until(rx: &watch::Receiver<State>, pred: impl Fn(&State) -> bool) {
    let mut rx = rx.clone();
    loop {
        if pred(&rx.borrow_and_update()) {
            return;
        }
        tokio::time::timeout(Duration::from_secs(2), rx.changed())
            .await
            .expect("state did not reach the expected value in time")
            .expect("state channel closed");
    }
}

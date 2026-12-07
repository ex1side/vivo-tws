use std::process::ExitCode;

use clap::Parser;

use tokio::signal::unix::{SignalKind, signal};
use tokio::sync::{mpsc, watch};
use vivo_proto::State;
use vivo_tws::cli::{self, Cli, Cmd};
use vivo_tws::config::{self, Config};
use vivo_tws::{link, notify, server, tray};

#[tokio::main]
async fn main() -> ExitCode {
    let cli = Cli::parse();
    match cli.cmd.unwrap_or(Cmd::Status { json: false }) {
        Cmd::Daemon { no_tray } => daemon(no_tray).await,
        cmd => cli::run(cmd).await,
    }
}

async fn daemon(no_tray: bool) -> ExitCode {
    let cfg_path = config::path();
    let (cfg_tx, cfg_rx) = watch::channel(Config::load(&cfg_path));
    let tray_enabled = cfg_rx.borrow().tray && !no_tray;
    let sock = vivo_ipc::socket_path();
    let listener = match server::bind(&sock) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("vivo-tws: {e}");
            return ExitCode::FAILURE;
        }
    };
    let (state_tx, state_rx) = watch::channel(State::default());
    let (slot_tx, slot_rx) = watch::channel(None);
    let (open_tx, mut open_rx) = mpsc::channel(4);
    let windows = server::Windows::new(open_tx);

    tokio::spawn(notify::run_notifier(state_rx.clone(), cfg_rx.clone()));
    let (quit_tx, mut quit_rx) = mpsc::channel(1);
    if tray_enabled {
        tokio::spawn(tray::run_tray(
            state_rx.clone(),
            slot_rx.clone(),
            cfg_rx.clone(),
            windows.clone(),
            quit_tx,
        ));
    }
    tokio::spawn(link::run_link(cfg_rx.clone(), state_tx, slot_tx));
    tokio::spawn(server::serve(listener, state_rx, slot_rx, cfg_rx, windows));
    tokio::spawn(async move {
        while open_rx.recv().await.is_some() {
            tray::launch_gui();
        }
    });

    let (mut hup, mut term, mut int) = match (
        signal(SignalKind::hangup()),
        signal(SignalKind::terminate()),
        signal(SignalKind::interrupt()),
    ) {
        (Ok(a), Ok(b), Ok(c)) => (a, b, c),
        _ => {
            eprintln!("vivo-tws: cannot install signal handlers");
            return ExitCode::FAILURE;
        }
    };
    loop {
        tokio::select! {
            _ = hup.recv() => { cfg_tx.send_replace(Config::load(&cfg_path)); }
            _ = term.recv() => break,
            _ = int.recv() => break,
            // None = the tray stopped (e.g. no tray host): keep running, only an explicit Quit exits
            Some(()) = quit_rx.recv() => break,
        }
    }
    let _ = std::fs::remove_file(&sock);
    ExitCode::SUCCESS
}

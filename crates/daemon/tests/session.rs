mod fake_buds;

use fake_buds::{FakeBuds, wait_until};
use tokio::sync::watch;
use vivo_proto::{Mode, Setting, State, WearState};
use vivo_tws::session::{Session, SessionError};

#[tokio::test]
async fn start_populates_state() {
    let (buds, stream) = FakeBuds::tws4();
    let (tx, rx) = watch::channel(State::default());
    let _h = Session::start(stream, tx).await.unwrap();
    wait_until(&rx, |s| s.model.is_some() && s.devices.is_some()).await;
    let s = rx.borrow().clone();
    assert!(s.connected);
    assert_eq!(
        (s.mode, s.eq, s.chip.as_deref()),
        (Some(Mode::Off), Some(2), Some("QCC3081"))
    );
    assert!(buds.saw(0x0509), "time request answered");
    assert!(buds.saw(0x0206), "notifications registered");
}

#[tokio::test]
async fn set_waits_for_ack_and_refreshes() {
    let (buds, stream) = FakeBuds::tws4();
    let (tx, rx) = watch::channel(State::default());
    let h = Session::start(stream, tx).await.unwrap();
    h.set(Setting::Eq(0)).await.unwrap();
    assert_eq!(rx.borrow().eq, Some(0));
    assert_eq!(rx.borrow().pending, None);
    assert_eq!(buds.last_set(0x0118), Some(vec![0]));
}

#[tokio::test]
async fn mode_set_keeps_levels() {
    let (buds, stream) = FakeBuds::tws4();
    let (tx, rx) = watch::channel(State::default());
    let h = Session::start(stream, tx).await.unwrap();
    wait_until(&rx, |s| s.anc_level.is_some()).await;
    h.set(Setting::Mode(Mode::Anc)).await.unwrap();
    assert_eq!(buds.last_set(0x0130), Some(vec![0, 1, 1]));
    assert_eq!(rx.borrow().mode, Some(Mode::Anc));
}

#[tokio::test(start_paused = true)]
async fn ack_timeout_reports_error_and_session_survives() {
    let (buds, stream) = FakeBuds::tws4();
    buds.silent_on(0x0151);
    let (tx, rx) = watch::channel(State::default());
    let h = Session::start(stream, tx).await.unwrap();
    let err = h.set(Setting::Game(true)).await.unwrap_err();
    assert!(err.contains("timed out"), "{err}");
    assert_eq!(rx.borrow().pending, None);
    h.set(Setting::Eq(1)).await.unwrap();
}

#[tokio::test]
async fn pushed_change_reaches_watchers() {
    let (buds, stream) = FakeBuds::tws4();
    let (tx, rx) = watch::channel(State::default());
    let _h = Session::start(stream, tx).await.unwrap();
    wait_until(&rx, |s| s.model.is_some()).await;
    buds.push(0x820D, "000c");
    wait_until(&rx, |s| s.wear.map(|w| w.left == WearState::Worn).unwrap_or(false)).await;
}

#[tokio::test]
async fn hang_up_fails_queued_commands_and_closes() {
    let (buds, stream) = FakeBuds::tws4();
    buds.silent_on(0x0118);
    let (tx, rx) = watch::channel(State::default());
    let h = Session::start(stream, tx).await.unwrap();
    let pending = {
        let h = h.clone();
        tokio::spawn(async move { h.set(Setting::Eq(3)).await })
    };
    tokio::task::yield_now().await;
    buds.hang_up();
    assert!(pending.await.unwrap().unwrap_err().contains("disconnected"));
    h.closed().await;
    assert!(!rx.borrow().connected);
    assert!(h.set(Setting::Eq(1)).await.unwrap_err().contains("disconnected"));
}

#[tokio::test(start_paused = true)]
async fn handshake_timeout() {
    let (buds, stream) = FakeBuds::tws4();
    buds.silent_on(0x0300);
    let (tx, _rx) = watch::channel(State::default());
    assert!(matches!(
        Session::start(stream, tx).await,
        Err(SessionError::HandshakeTimeout)
    ));
}

#[tokio::test]
async fn rejected_set_is_an_error() {
    let (buds, stream) = FakeBuds::tws4();
    buds.reject_on(0x0151);
    let (tx, rx) = watch::channel(State::default());
    let h = Session::start(stream, tx).await.unwrap();
    let err = h.set(Setting::Game(true)).await.unwrap_err();
    assert!(err.contains("rejected"), "{err}");
    assert_eq!(rx.borrow().pending, None);
    h.set(Setting::Eq(1)).await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn noise_change_ignored_mid_transition_is_retried() {
    let (buds, stream) = FakeBuds::tws4();
    let (tx, rx) = watch::channel(State::default());
    let h = Session::start(stream, tx).await.unwrap();
    wait_until(&rx, |s| s.mode.is_some()).await;
    buds.ignore_next(0x0130, 1);
    h.set(Setting::Mode(Mode::Anc)).await.unwrap();
    assert_eq!(rx.borrow().mode, Some(Mode::Anc));
    assert_eq!(buds.sets_seen(0x0130), 2);
}

#[tokio::test(start_paused = true)]
async fn noise_change_that_never_applies_is_an_error() {
    let (buds, stream) = FakeBuds::tws4();
    let (tx, rx) = watch::channel(State::default());
    let h = Session::start(stream, tx).await.unwrap();
    wait_until(&rx, |s| s.mode.is_some()).await;
    buds.ignore_next(0x0130, 100);
    let err = h.set(Setting::Mode(Mode::Transparency)).await.unwrap_err();
    assert!(err.contains("did not switch"), "{err}");
    assert_eq!(rx.borrow().mode, Some(Mode::Off));
    assert_eq!(rx.borrow().pending, None);
}

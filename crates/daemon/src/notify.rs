//! Desktop notifications: low battery and (optionally) noise-mode changes.

use tokio::sync::watch;
use vivo_proto::{Mode, Slot, State};

use crate::config::Config;

const TITLE: &str = "vivo TWS";
/// A warned earbud is re-armed once it is this many points above the threshold.
const HYSTERESIS: u8 = 5;

#[derive(Default, Debug)]
pub struct Notifier {
    warned: [bool; 2],
    last_mode: Option<Mode>,
}

fn mode_label(m: Mode) -> &'static str {
    match m {
        Mode::Anc => "Noise cancellation",
        Mode::Transparency => "Transparency",
        Mode::Off => "Off",
    }
}

impl Notifier {
    /// Notifications (title, body) caused by the transition `prev` → `next`.
    pub fn check(&mut self, prev: &State, next: &State, cfg: &Config) -> Vec<(String, String)> {
        let mut out = Vec::new();
        if !next.connected {
            self.warned = [false; 2];
            self.last_mode = None;
            return out;
        }
        if cfg.low_battery > 0
            && let Some(b) = next.battery
        {
            for (i, (side, slot)) in [("Left", b.left), ("Right", b.right)].into_iter().enumerate() {
                self.battery(i, side, slot, cfg.low_battery, &mut out);
            }
        }
        if cfg.notify_mode
            && prev.connected
            && let (Some(old), Some(new)) = (prev.mode.or(self.last_mode), next.mode)
            && old != new
        {
            out.push((TITLE.into(), format!("Noise control: {}", mode_label(new))));
        }
        if next.mode.is_some() {
            self.last_mode = next.mode;
        }
        out
    }

    fn battery(&mut self, i: usize, side: &str, slot: Slot, threshold: u8, out: &mut Vec<(String, String)>) {
        let Some(level) = slot.level else { return };
        if level > threshold.saturating_add(HYSTERESIS) {
            self.warned[i] = false;
        } else if !slot.charging && level <= threshold && !self.warned[i] {
            self.warned[i] = true;
            out.push((TITLE.into(), format!("{side} earbud battery is low: {level}%")));
        }
    }
}

/// Watch the state and show notifications; failures are logged, never fatal.
pub async fn run_notifier(mut state: watch::Receiver<State>, cfg: watch::Receiver<Config>) {
    let mut notifier = Notifier::default();
    let mut prev = state.borrow_and_update().clone();
    while state.changed().await.is_ok() {
        let next = state.borrow_and_update().clone();
        let notices = notifier.check(&prev, &next, &cfg.borrow());
        prev = next;
        for (title, body) in notices {
            let shown = notify_rust::Notification::new()
                .appname("vivo-tws")
                .summary(&title)
                .body(&body)
                .icon("audio-headphones")
                .show_async()
                .await;
            if let Err(e) = shown {
                eprintln!("vivo-tws: notification failed: {e}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vivo_proto::{Battery, Mode, Slot, State};

    fn with_battery(l: u8, r: u8) -> State {
        State {
            connected: true,
            found: true,
            battery: Some(Battery {
                left: Slot {
                    level: Some(l),
                    charging: false,
                },
                right: Slot {
                    level: Some(r),
                    charging: false,
                },
                case: Slot::default(),
            }),
            ..Default::default()
        }
    }

    #[test]
    fn low_battery_once_with_hysteresis() {
        let cfg = Config::default();
        let mut n = Notifier::default();
        let a = with_battery(20, 90);
        let b = with_battery(15, 90);
        let c = with_battery(14, 90);
        let d = with_battery(21, 90);
        assert!(n.check(&a, &b, &cfg)[0].1.contains("Left earbud battery is low: 15%"));
        assert!(n.check(&b, &c, &cfg).is_empty());
        assert!(n.check(&c, &d, &cfg).is_empty()); // 21 > 15+5 re-arms
        assert_eq!(n.check(&d, &b, &cfg).len(), 1);
    }

    #[test]
    fn right_earbud_and_disconnect_rearms() {
        let cfg = Config::default();
        let mut n = Notifier::default();
        let low = with_battery(90, 10);
        assert_eq!(
            n.check(&State::default(), &low, &cfg),
            vec![("vivo TWS".into(), "Right earbud battery is low: 10%".into())]
        );
        assert!(n.check(&low, &State::default(), &cfg).is_empty());
        assert_eq!(n.check(&State::default(), &low, &cfg).len(), 1);
    }

    #[test]
    fn charging_and_zero_threshold_silence() {
        let mut charging = with_battery(10, 90);
        charging.battery.as_mut().unwrap().left.charging = true;
        assert!(
            Notifier::default()
                .check(&State::default(), &charging, &Config::default())
                .is_empty()
        );
        let off = Config {
            low_battery: 0,
            ..Config::default()
        };
        assert!(
            Notifier::default()
                .check(&State::default(), &with_battery(1, 1), &off)
                .is_empty()
        );
    }

    #[test]
    fn mode_notice_only_when_enabled() {
        let prev = State {
            connected: true,
            mode: Some(Mode::Off),
            ..Default::default()
        };
        let next = State {
            mode: Some(Mode::Transparency),
            ..prev.clone()
        };
        assert!(Notifier::default().check(&prev, &next, &Config::default()).is_empty());
        let cfg = Config {
            notify_mode: true,
            ..Config::default()
        };
        assert_eq!(
            Notifier::default().check(&prev, &next, &cfg),
            vec![("vivo TWS".into(), "Noise control: Transparency".into())]
        );
        // first state after connecting is not a "change"
        let fresh = State {
            connected: true,
            mode: Some(Mode::Anc),
            ..Default::default()
        };
        assert!(Notifier::default().check(&State::default(), &fresh, &cfg).is_empty());
    }
}

//! System tray (StatusNotifierItem via ksni): icon by mode, battery tooltip, quick menu.

use std::process::{Command, Stdio};

use ksni::menu::{CheckmarkItem, RadioGroup, RadioItem, StandardItem};
use ksni::{MenuItem, ToolTip, Tray, TrayMethods};
use tokio::sync::{mpsc, watch};
use vivo_proto::{Mode, Setting, Slot, State, anc_level_name, transparency_name};

use crate::config::Config;
use crate::icons;
use crate::server::Windows;
use crate::session::SessionHandle;

const MODES: [(Mode, &str); 3] = [
    (Mode::Anc, "Noise cancellation"),
    (Mode::Transparency, "Transparency"),
    (Mode::Off, "Normal"),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayAction {
    OpenWindow,
    Toggle,
    SetMode(Mode),
    SetGame(bool),
    Quit,
}

pub struct VivoTray {
    pub state: State,
    cmd: mpsc::UnboundedSender<TrayAction>,
}

impl VivoTray {
    pub fn new(state: State) -> (VivoTray, mpsc::UnboundedReceiver<TrayAction>) {
        let (cmd, rx) = mpsc::unbounded_channel();
        (VivoTray { state, cmd }, rx)
    }

    #[cfg(test)]
    pub fn test(state: State) -> VivoTray {
        VivoTray::new(state).0
    }

    fn send(&self, action: TrayAction) {
        let _ = self.cmd.send(action);
    }
}

fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    c.next()
        .map(|f| f.to_uppercase().chain(c).collect())
        .unwrap_or_default()
}

fn slot(s: Slot) -> String {
    match s.level {
        Some(l) => format!("{l}%{}", if s.charging { "⚡" } else { "" }),
        None => "—".into(),
    }
}

fn battery_text(s: &State) -> String {
    let b = s.battery.unwrap_or_default();
    format!("L {} · R {} · Case {}", slot(b.left), slot(b.right), slot(b.case))
}

fn mode_text(s: &State) -> String {
    let with = |head: &str, detail: Option<&str>| match detail {
        Some(d) => format!("{head} · {}", capitalize(d)),
        None => head.to_string(),
    };
    match s.mode {
        Some(Mode::Anc) => with("ANC", s.anc_level.and_then(anc_level_name)),
        Some(Mode::Transparency) => with("Transparency", s.transparency.and_then(transparency_name)),
        Some(Mode::Off) => "Normal".into(),
        None => "Connected".into(),
    }
}

/// e.g. `"ANC · Mild\nL 98% · R 94% · Case —"`; `"Not connected"` when disconnected.
pub fn tooltip_text(s: &State) -> String {
    if !s.connected {
        return "Not connected".into();
    }
    format!("{}\n{}", mode_text(s), battery_text(s))
}

impl Tray for VivoTray {
    fn id(&self) -> String {
        "vivo-tws".into()
    }

    fn title(&self) -> String {
        "vivo TWS".into()
    }

    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        vec![icons::for_mode(if self.state.connected {
            self.state.mode.or(Some(Mode::Off))
        } else {
            None
        })]
    }

    fn tool_tip(&self) -> ToolTip {
        ToolTip {
            title: self.state.name.clone().unwrap_or_else(|| "vivo TWS".into()),
            description: tooltip_text(&self.state),
            ..Default::default()
        }
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        self.send(TrayAction::OpenWindow);
    }

    fn secondary_activate(&mut self, _x: i32, _y: i32) {
        self.send(TrayAction::Toggle);
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        let connected = self.state.connected;
        let selected = self
            .state
            .mode
            .and_then(|m| MODES.iter().position(|(x, _)| *x == m))
            .unwrap_or(usize::MAX);
        let game = self.state.game.unwrap_or(false);
        vec![
            StandardItem {
                label: if connected {
                    battery_text(&self.state)
                } else {
                    "Not connected".into()
                },
                enabled: false,
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            RadioGroup {
                selected,
                select: Box::new(|this: &mut Self, i| {
                    if let Some(&(m, _)) = MODES.get(i) {
                        this.send(TrayAction::SetMode(m));
                    }
                }),
                options: MODES
                    .iter()
                    .map(|(_, label)| RadioItem {
                        label: (*label).into(),
                        enabled: connected,
                        ..Default::default()
                    })
                    .collect(),
            }
            .into(),
            CheckmarkItem {
                label: "Game mode".into(),
                checked: game,
                enabled: connected && self.state.game.is_some(),
                activate: Box::new(move |this: &mut Self| this.send(TrayAction::SetGame(!game))),
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            StandardItem {
                label: "Open window".into(),
                icon_name: "preferences-system".into(),
                activate: Box::new(|this: &mut Self| this.send(TrayAction::OpenWindow)),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: "Quit".into(),
                icon_name: "application-exit".into(),
                activate: Box::new(|this: &mut Self| this.send(TrayAction::Quit)),
                ..Default::default()
            }
            .into(),
        ]
    }
}

/// Run the tray until the state channel closes. Without a tray host it logs once and returns.
pub async fn run_tray(
    mut state: watch::Receiver<State>,
    handle_slot: watch::Receiver<Option<SessionHandle>>,
    cfg: watch::Receiver<Config>,
    windows: Windows,
    quit: mpsc::Sender<()>,
) {
    let (tray, mut actions) = VivoTray::new(state.borrow_and_update().clone());
    // At login the service often starts before the panel's tray host: keep waiting
    // for it instead of giving up (the icon appears as soon as a host shows up).
    let tray_handle = match tray.assume_sni_available(true).spawn().await {
        Ok(h) => h,
        Err(e) => {
            eprintln!("vivo-tws: system tray unavailable ({e}); running without it");
            return;
        }
    };
    loop {
        tokio::select! {
            changed = state.changed() => {
                if changed.is_err() { break; }
                let s = state.borrow_and_update().clone();
                tray_handle.update(|t| t.state = s).await;
            }
            Some(action) = actions.recv() => {
                let setting = match action {
                    TrayAction::OpenWindow => { windows.open(true); continue; }
                    TrayAction::Quit => { let _ = quit.try_send(()); continue; }
                    TrayAction::Toggle => None,
                    TrayAction::SetMode(m) => Some(Setting::Mode(m)),
                    TrayAction::SetGame(on) => Some(Setting::Game(on)),
                };
                let Some(session) = handle_slot.borrow().clone() else { continue };
                let order = cfg.borrow().toggle_modes.clone();
                tokio::spawn(async move {
                    let result = match setting {
                        Some(s) => session.set(s).await,
                        None => session.toggle(order).await,
                    };
                    if let Err(e) = result {
                        eprintln!("vivo-tws: {e}");
                    }
                });
            }
        }
    }
    tray_handle.shutdown().await;
}

/// Start `vivo-tws-gui` (next to this executable if present, else from `$PATH`), detached.
pub fn launch_gui() {
    let sibling = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("vivo-tws-gui")))
        .filter(|p| p.is_file());
    let program = sibling
        .map(|p| p.into_os_string())
        .unwrap_or_else(|| "vivo-tws-gui".into());
    let spawned = {
        use std::os::unix::process::CommandExt;
        Command::new(&program)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0)
            .spawn()
    };
    match spawned {
        Ok(mut child) => {
            std::thread::spawn(move || child.wait()); // reap when it exits
        }
        Err(e) => {
            eprintln!("vivo-tws: could not start vivo-tws-gui: {e}");
            std::thread::spawn(|| {
                let _ = notify_rust::Notification::new()
                    .appname("vivo-tws")
                    .summary("vivo TWS")
                    .body("Could not start vivo-tws-gui")
                    .show();
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ksni::{MenuItem, Tray};
    use vivo_proto::{Battery, Mode, Slot, State};

    fn tws4_state() -> State {
        State {
            connected: true,
            found: true,
            name: Some("vivo TWS 4".into()),
            mode: Some(Mode::Off),
            anc_level: Some(1),
            transparency: Some(1),
            game: Some(false),
            battery: Some(Battery {
                left: Slot {
                    level: Some(98),
                    charging: false,
                },
                right: Slot {
                    level: Some(94),
                    charging: false,
                },
                case: Slot {
                    level: None,
                    charging: false,
                },
            }),
            ..Default::default()
        }
    }

    fn tws4_state_with_mode(m: Mode) -> State {
        State {
            mode: Some(m),
            ..tws4_state()
        }
    }

    fn radio_selected(menu: &[MenuItem<VivoTray>]) -> Option<usize> {
        menu.iter().find_map(|i| match i {
            MenuItem::RadioGroup(g) => Some(g.selected),
            _ => None,
        })
    }

    fn all_mode_items_disabled(menu: &[MenuItem<VivoTray>]) -> bool {
        menu.iter().all(|i| match i {
            MenuItem::RadioGroup(g) => g.options.iter().all(|o| !o.enabled),
            MenuItem::Checkmark(c) => !c.enabled,
            _ => true,
        })
    }

    #[test]
    fn tooltip_connected_and_disconnected() {
        assert_eq!(tooltip_text(&tws4_state()), "Normal\nL 98% · R 94% · Case —");
        assert_eq!(tooltip_text(&State::default()), "Not connected");
    }

    #[test]
    fn tooltip_levels_and_charging() {
        let mut s = tws4_state_with_mode(Mode::Anc);
        s.battery.as_mut().unwrap().case = Slot {
            level: Some(50),
            charging: true,
        };
        assert_eq!(tooltip_text(&s), "ANC · Mild\nL 98% · R 94% · Case 50%⚡");
        s.mode = Some(Mode::Transparency);
        s.transparency = Some(2);
        assert!(tooltip_text(&s).starts_with("Transparency · Voice\n"));
    }

    #[test]
    fn menu_reflects_mode_and_disables_when_disconnected() {
        let t = VivoTray::test(tws4_state_with_mode(Mode::Transparency));
        assert_eq!(radio_selected(&t.menu()), Some(1));
        assert!(!all_mode_items_disabled(&t.menu()));
        let t = VivoTray::test(State::default());
        assert!(all_mode_items_disabled(&t.menu()));
    }

    #[test]
    fn menu_actions_are_forwarded() {
        let (t, mut rx) = VivoTray::new(tws4_state());
        let mut t = t;
        let menu = t.menu();
        let MenuItem::RadioGroup(g) = menu.iter().find(|i| matches!(i, MenuItem::RadioGroup(_))).unwrap() else {
            unreachable!()
        };
        (g.select)(&mut t, 0);
        assert_eq!(rx.try_recv().unwrap(), TrayAction::SetMode(Mode::Anc));
        t.secondary_activate(0, 0);
        assert_eq!(rx.try_recv().unwrap(), TrayAction::Toggle);
        t.activate(0, 0);
        assert_eq!(rx.try_recv().unwrap(), TrayAction::OpenWindow);
    }

    #[test]
    fn icons_decode() {
        for m in [Some(Mode::Anc), Some(Mode::Transparency), Some(Mode::Off), None] {
            let i = &VivoTray::test(State {
                connected: m.is_some(),
                mode: m,
                ..Default::default()
            })
            .icon_pixmap()[0];
            assert_eq!((i.width, i.height, i.data.len()), (32, 32, 32 * 32 * 4));
        }
    }
}

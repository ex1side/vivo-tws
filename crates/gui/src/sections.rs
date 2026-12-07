//! The window's sections: header, battery, noise control, sound & controls, devices.

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::menu::{DropdownMenu, PopupMenuItem};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{ActiveTheme, Disableable, Icon, Sizable, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use vivo_proto::{DeviceState, Mode, Slot, State, WearState};

use crate::client::{CommandSender, label_for};
use crate::view::VivoView;

const ANC_LEVELS: [u8; 7] = [3, 1, 0, 2, 5, 6, 7];
const TRANSPARENCY: [u8; 2] = [1, 2];
const EQ: [u8; 5] = [0, 1, 2, 3, 5];
const CYCLE: [u8; 4] = [11, 10, 8, 9];

pub fn content(view: &VivoView, cx: &mut Context<VivoView>) -> AnyElement {
    let mut col = v_flex().gap_3().p_3().child(header(view, cx));
    match &view.state {
        _ if view.service_down => {
            col = col.child(notice(
                cx,
                "The vivo-tws service is not running.",
                Some("Start it with:  systemctl --user enable --now vivo-tws"),
            ))
        }
        None => col = col.child(notice(cx, "Reading earbuds…", None)),
        Some(s) if !s.found => {
            col = col.child(notice(
                cx,
                "No vivo earbuds paired",
                Some("Pair your vivo earbuds in Bluetooth settings first."),
            ))
        }
        Some(s) if !s.connected => {
            col = col.child(notice(
                cx,
                "Not connected",
                Some("Take the earbuds out of the case or connect them in Bluetooth settings."),
            ))
        }
        Some(s) => {
            if let Some(e) = &view.error {
                col = col.child(error_banner(cx, e));
            }
            col = col
                .child(battery(s, cx))
                .child(noise(s, &view.cmd, cx))
                .child(controls(s, &view.cmd, cx))
                .child(devices(s, cx));
        }
    }
    col.into_any_element()
}

fn muted(cx: &App, text: impl Into<SharedString>) -> Div {
    div()
        .text_xs()
        .text_color(cx.theme().muted_foreground)
        .child(text.into())
}

fn section(cx: &App, title: &str) -> Div {
    v_flex()
        .gap_2()
        .p_3()
        .rounded_lg()
        .border_1()
        .border_color(cx.theme().border)
        .child(div().font_weight(FontWeight::SEMIBOLD).child(title.to_string()))
}

fn row(cx: &App, label: &str, hint: Option<&str>, control: impl IntoElement) -> Div {
    let mut text = v_flex().flex_1().child(label.to_string());
    if let Some(h) = hint {
        text = text.child(muted(cx, h.to_string()));
    }
    h_flex()
        .gap_2()
        .items_center()
        .justify_between()
        .child(text)
        .child(control)
}

fn notice(cx: &App, title: &str, hint: Option<&str>) -> Div {
    let mut s = v_flex()
        .gap_1()
        .p_3()
        .rounded_lg()
        .border_1()
        .border_color(cx.theme().border)
        .child(title.to_string());
    if let Some(h) = hint {
        s = s.child(muted(cx, h.to_string()));
    }
    s
}

fn error_banner(cx: &App, message: &str) -> Div {
    h_flex()
        .gap_2()
        .p_2()
        .rounded_md()
        .bg(cx.theme().danger.opacity(0.15))
        .text_color(cx.theme().danger)
        .child(Icon::new(IconName::CircleAlert).small())
        .child(message.to_string())
}

fn header(view: &VivoView, cx: &mut Context<VivoView>) -> Div {
    let s = view.state.as_ref();
    let name = s.and_then(|s| s.name.clone()).unwrap_or_else(|| "vivo TWS".into());
    let subtitle = match s {
        _ if view.service_down => "Service not running".to_string(),
        None => "Reading earbuds…".into(),
        Some(s) if !s.found => "No vivo earbuds paired".into(),
        Some(s) if !s.connected => "Not connected".into(),
        Some(s) => {
            let mut parts = vec!["Connected".to_string()];
            parts.extend(s.model.clone());
            parts.extend(s.firmware.as_ref().map(|f| format!("v{f}")));
            parts.join(" · ")
        }
    };
    let connected = s.is_some_and(|s| s.connected);
    let busy = s.is_some_and(|s| s.pending.is_some());
    let mut bar = h_flex()
        .gap_2()
        .items_center()
        .child(Icon::new(IconName::Headphones))
        .child(
            v_flex()
                .flex_1()
                .child(div().font_weight(FontWeight::SEMIBOLD).child(name))
                .child(muted(cx, subtitle)),
        );
    if connected {
        let worn = s
            .and_then(|s| s.wear)
            .is_some_and(|w| w.left == WearState::Worn || w.right == WearState::Worn);
        let ringing = view.ringing;
        let tip = if ringing {
            "Stop".to_string()
        } else if worn {
            "Find earbuds: Take the earbuds out first: the tone is very loud".to_string()
        } else {
            "Find earbuds: Plays a loud tone on both earbuds".to_string()
        };
        let mut find = Button::new(if ringing { "find-stop" } else { "find-ring" })
            .icon(Icon::new(if ringing { IconName::BellOff } else { IconName::BellRing }))
            .small()
            .tooltip(tip)
            .on_click(cx.listener(|view, _, _, cx| {
                view.ringing = !view.ringing;
                view.cmd.set("find", if view.ringing { "on" } else { "off" });
                cx.notify();
            }));
        find = if ringing { find.danger() } else { find.ghost() };
        bar = bar.child(find);
    }
    let cmd = view.cmd.clone();
    bar.child(
        Button::new("refresh")
            .icon(Icon::new(IconName::RefreshCw))
            .small()
            .outline()
            .tooltip("Refresh")
            .disabled(busy)
            .on_click(move |_, _, _| cmd.refresh()),
    )
}

fn battery_cell(cx: &App, title: &str, slot: Slot, wear: Option<WearState>) -> Div {
    let level = slot.level;
    let color = match level {
        Some(l) if l <= 15 => cx.theme().danger,
        Some(l) if l <= 30 => cx.theme().warning,
        _ => cx.theme().success,
    };
    let text = match level {
        Some(l) => format!("{l}%"),
        None => "—".into(),
    };
    let mut head = h_flex()
        .gap_1()
        .items_center()
        .child(div().font_weight(FontWeight::SEMIBOLD).child(text));
    if slot.charging {
        head = head.child(Icon::new(IconName::Zap).xsmall().text_color(cx.theme().warning));
    }
    let wear_text = wear.map(|w| match w {
        WearState::Worn => "In ear",
        WearState::Case => "In case",
        WearState::Out => "Out",
    });
    v_flex()
        .flex_1()
        .gap_1()
        .child(muted(cx, title.to_string()))
        .child(head)
        .child(
            div().h(px(4.)).w_full().rounded_full().bg(cx.theme().muted).child(
                div()
                    .h_full()
                    .rounded_full()
                    .bg(color)
                    .w(relative(level.unwrap_or(0) as f32 / 100.)),
            ),
        )
        .child(muted(cx, wear_text.unwrap_or(" ").to_string()))
}

fn battery(s: &State, cx: &App) -> Div {
    let b = s.battery.unwrap_or_default();
    section(cx, "Battery").child(
        h_flex()
            .gap_4()
            .child(battery_cell(cx, "Left", b.left, s.wear.map(|w| w.left)))
            .child(battery_cell(cx, "Right", b.right, s.wear.map(|w| w.right)))
            .child(battery_cell(cx, "Case", b.case, None)),
    )
}

/// A button showing the current choice that opens a menu of all choices.
fn choice(
    id: &'static str,
    key: &'static str,
    group: &'static str,
    options: &'static [u8],
    current: Option<u8>,
    cmd: &CommandSender,
    busy: bool,
) -> impl IntoElement {
    let label = current.map(|c| label_for(group, c)).unwrap_or("—");
    let cmd = cmd.clone();
    Button::new(id)
        .label(label)
        .small()
        .outline()
        .disabled(busy)
        .dropdown_menu(move |menu, _, _| {
            options.iter().fold(menu, |m, &code| {
                let cmd = cmd.clone();
                m.item(
                    PopupMenuItem::new(label_for(group, code))
                        .checked(current == Some(code))
                        .on_click(move |_, _, _| cmd.set(key, code)),
                )
            })
        })
}

fn noise(s: &State, cmd: &CommandSender, cx: &App) -> Div {
    let busy = s.pending.is_some();
    let modes = [
        (Mode::Anc, "anc", "ANC"),
        (Mode::Transparency, "transparency", "Transparency"),
        (Mode::Off, "off", "Normal"),
    ];
    let buttons = modes.iter().fold(h_flex().gap_2(), |row, &(m, value, label)| {
        let cmd = cmd.clone();
        row.child(
            Button::new(value)
                .label(label)
                .flex_1()
                .when(s.mode == Some(m), |b| b.primary())
                .disabled(busy)
                .on_click(move |_, _, _| cmd.set("mode", value)),
        )
    });
    section(cx, "Noise control")
        .child(buttons)
        .child(row(
            cx,
            "ANC strength",
            Some("Choosing one switches to ANC"),
            choice(
                "anc-level",
                "anc-level",
                "anc_level",
                &ANC_LEVELS,
                s.anc_level,
                cmd,
                busy,
            ),
        ))
        .child(row(
            cx,
            "Transparency type",
            Some("Choosing one switches to transparency"),
            choice(
                "transparency",
                "transparency",
                "transparency",
                &TRANSPARENCY,
                s.transparency,
                cmd,
                busy,
            ),
        ))
}

fn switch(id: &'static str, key: &'static str, value: Option<bool>, cmd: &CommandSender, busy: bool) -> Switch {
    let cmd = cmd.clone();
    Switch::new(id)
        .checked(value.unwrap_or(false))
        .disabled(busy || value.is_none())
        .on_click(move |on, _, _| cmd.set(key, if *on { "on" } else { "off" }))
}

fn controls(s: &State, cmd: &CommandSender, cx: &App) -> Div {
    let busy = s.pending.is_some();
    let tap = s
        .double_tap
        .map(|t| format!("L: {} · R: {}", label_for("tap", t.left), label_for("tap", t.right)))
        .unwrap_or_else(|| "—".into());
    section(cx, "Sound & controls")
        .child(row(
            cx,
            "Equalizer",
            None,
            choice("eq", "eq", "eq", &EQ, s.eq, cmd, busy),
        ))
        .child(row(
            cx,
            "Game mode",
            Some("Lower audio latency"),
            switch("game", "game", s.game, cmd, busy),
        ))
        .child(row(
            cx,
            "Wear detection",
            Some("Pause playback when an earbud is taken out"),
            switch("wear-detection", "wear-detection", s.wear_detection, cmd, busy),
        ))
        .child(row(
            cx,
            "Long press cycles",
            Some("Modes a long press on the stem switches between"),
            choice("cycle", "cycle", "cycle", &CYCLE, s.cycle, cmd, busy),
        ))
        .child(row(cx, "Double tap", Some("Change it in the vivo app"), muted(cx, tap)))
}

fn devices(s: &State, cx: &App) -> Div {
    let list = s.devices.clone().unwrap_or_default();
    let active = list.iter().filter(|d| d.state != DeviceState::Disconnected).count();
    let tip = list
        .iter()
        .map(|d| {
            let st = match d.state {
                DeviceState::Active => "Active",
                DeviceState::Connected => "Connected",
                DeviceState::Disconnected => "Not connected",
            };
            format!("{} — {st}", d.name)
        })
        .collect::<Vec<_>>()
        .join("\n");
    let summary = if list.is_empty() {
        "—".to_string()
    } else {
        format!("{active} of {} connected", list.len())
    };
    row(
        cx,
        "Paired devices",
        None,
        Button::new("devices")
            .label(summary)
            .small()
            .ghost()
            .when(!tip.is_empty(), |b| b.tooltip(tip)),
    )
    .px_3()
}

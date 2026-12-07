//! Root view: holds the latest service state and polls the client thread.

use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::Duration;

use gpui_kit::component::{ActiveTheme, Theme};
use gpui_kit::*;
use vivo_proto::State;

use crate::client::{ClientEvent, CommandSender};
use crate::sections;

const POLL: Duration = Duration::from_millis(50);

pub struct VivoView {
    pub state: Option<State>,
    pub service_down: bool,
    pub error: Option<String>,
    /// Find-my-earbuds tone requested from this window.
    pub ringing: bool,
    pub cmd: CommandSender,
    _appearance: Subscription,
}

impl VivoView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>, events: Receiver<ClientEvent>, cmd: CommandSender) -> Self {
        Theme::sync_system_appearance(Some(window), cx);
        let appearance = cx.observe_window_appearance(window, |_, window, cx| {
            Theme::sync_system_appearance(Some(window), cx);
        });
        cx.spawn_in(window, async move |this, cx| {
            loop {
                let mut batch = Vec::new();
                let closed = loop {
                    match events.try_recv() {
                        Ok(e) => batch.push(e),
                        Err(TryRecvError::Empty) => break false,
                        Err(TryRecvError::Disconnected) => break true,
                    }
                };
                if !batch.is_empty() {
                    let alive = this.update_in(cx, |view, window, cx| {
                        for e in batch {
                            view.apply(e, window);
                        }
                        cx.notify();
                    });
                    if alive.is_err() {
                        return;
                    }
                }
                if closed {
                    return;
                }
                cx.background_executor().timer(POLL).await;
            }
        })
        .detach();
        VivoView {
            state: None,
            service_down: false,
            error: None,
            ringing: false,
            cmd,
            _appearance: appearance,
        }
    }

    fn apply(&mut self, event: ClientEvent, window: &mut Window) {
        match event {
            ClientEvent::State(s) => {
                self.service_down = false;
                if !s.connected {
                    self.ringing = false;
                }
                if s.pending.is_none() {
                    self.error = None;
                }
                self.state = Some(s);
            }
            ClientEvent::ServiceDown => {
                self.service_down = true;
                self.state = None;
            }
            ClientEvent::Error(e) => self.error = Some(e),
            ClientEvent::Raise => window.activate_window(),
        }
    }
}

impl Render for VivoView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        div()
            .id("root")
            .size_full()
            .overflow_y_scroll()
            .bg(theme.background)
            .text_color(theme.foreground)
            .text_sm()
            .child(sections::content(self, cx))
    }
}

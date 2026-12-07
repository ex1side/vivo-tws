mod client;
mod sections;
mod view;

use std::borrow::Cow;

use gpui_kit::assets::icon_assets;
use gpui_kit::*;

icon_assets!(ExtraIcons, [Headphones, BellRing, BellOff, RefreshCw, Zap, CircleAlert]);

/// The component library's default icons plus the few extra ones this window uses.
struct AppAssets;

impl AssetSource for AppAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        match ExtraIcons.load(path)? {
            Some(bytes) => Ok(Some(bytes)),
            None => gpui_kit::assets::Assets.load(path),
        }
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut all = ExtraIcons.list(path)?;
        all.extend(gpui_kit::assets::Assets.list(path)?);
        Ok(all)
    }
}

fn main() {
    if client::window_already_open(&vivo_ipc::socket_path()) {
        return; // the open window was raised instead
    }
    let (events, cmd) = client::spawn_client();
    gpui_kit::application().with_assets(AppAssets).run(move |cx| {
        gpui_kit::init(cx);
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                None,
                size(px(430.), px(720.)),
                cx,
            ))),
            titlebar: Some(TitlebarOptions {
                title: Some("vivo TWS".into()),
                ..Default::default()
            }),
            app_id: Some("vivo-tws-gui".into()),
            ..Default::default()
        };
        gpui_kit::open_window(options, cx, move |window, cx| {
            cx.new(|cx| view::VivoView::new(window, cx, events, cmd))
        })
        .detach_and_log_err(cx);
    });
}

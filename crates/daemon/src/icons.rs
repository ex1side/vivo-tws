//! Tray icons: embedded 32×32 PNGs, decoded once to ARGB32 for StatusNotifierItem.

use std::sync::OnceLock;

use ksni::Icon;
use vivo_proto::Mode;

const ANC: &[u8] = include_bytes!("../../../assets/icons/anc.png");
const TRANSPARENCY: &[u8] = include_bytes!("../../../assets/icons/transparency.png");
const OFF: &[u8] = include_bytes!("../../../assets/icons/off.png");
const DISCONNECTED: &[u8] = include_bytes!("../../../assets/icons/disconnected.png");

fn decode(png: &[u8]) -> Icon {
    let img = image::load_from_memory_with_format(png, image::ImageFormat::Png)
        .expect("embedded icon is a valid PNG")
        .to_rgba8();
    let (width, height) = img.dimensions();
    let data = img.pixels().flat_map(|p| [p[3], p[0], p[1], p[2]]).collect();
    Icon {
        width: width as i32,
        height: height as i32,
        data,
    }
}

/// Icon for the noise mode; `None` = not connected.
pub fn for_mode(mode: Option<Mode>) -> Icon {
    static ICONS: OnceLock<[Icon; 4]> = OnceLock::new();
    let icons = ICONS.get_or_init(|| [decode(ANC), decode(TRANSPARENCY), decode(OFF), decode(DISCONNECTED)]);
    let i = match mode {
        Some(Mode::Anc) => 0,
        Some(Mode::Transparency) => 1,
        Some(Mode::Off) => 2,
        None => 3,
    };
    icons[i].clone()
}

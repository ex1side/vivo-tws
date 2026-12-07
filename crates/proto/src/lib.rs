//! vivo TWS earbud protocol (vivo's GAIA-based framing over RFCOMM).

pub mod commands;
pub mod frame;
pub mod reports;
pub mod state;

pub use commands::*;
pub use frame::{Decoder, Frame, GAIA, VIVO};
pub use reports::apply_report;
pub use state::*;

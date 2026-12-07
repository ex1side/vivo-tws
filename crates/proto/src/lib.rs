//! vivo TWS earbud protocol (vivo's GAIA-based framing over RFCOMM).

pub mod frame;

pub use frame::{Decoder, Frame, GAIA, VIVO};

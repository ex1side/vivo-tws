//! Wire framing: `FF ver flags len vendor(2) cmd(2) payload`.
//!
//! `flags` bit 1 makes the length field 16-bit (header grows to 9 bytes);
//! bit 0 appends one checksum byte after the payload (skipped, not verified).

/// Generic GAIA vendor id (used for the handshake).
pub const GAIA: u16 = 0x000A;
/// vivo private vendor id (everything else).
pub const VIVO: u16 = 0x001B;

const SOF: u8 = 0xFF;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
    pub version: u8,
    pub vendor: u16,
    pub cmd: u16,
    pub payload: Vec<u8>,
}

impl Frame {
    pub fn new(version: u8, vendor: u16, cmd: u16, payload: impl Into<Vec<u8>>) -> Self {
        Self {
            version,
            vendor,
            cmd,
            payload: payload.into(),
        }
    }

    /// Encode with flags `00` and an 8-bit length; payloads must be <= 255 bytes.
    pub fn encode(&self) -> Vec<u8> {
        debug_assert!(self.payload.len() <= 255, "payload too long for an 8-bit length");
        let mut out = Vec::with_capacity(8 + self.payload.len());
        out.extend_from_slice(&[SOF, self.version, 0x00, self.payload.len() as u8]);
        out.extend_from_slice(&self.vendor.to_be_bytes());
        out.extend_from_slice(&self.cmd.to_be_bytes());
        out.extend_from_slice(&self.payload);
        out
    }
}

/// Incremental decoder: push bytes as they arrive, pull complete frames.
#[derive(Default, Debug)]
pub struct Decoder {
    buf: Vec<u8>,
}

impl Decoder {
    pub fn push(&mut self, bytes: &[u8]) {
        self.buf.extend_from_slice(bytes);
    }

    pub fn next_frame(&mut self) -> Option<Frame> {
        // Drop anything before the start-of-frame byte.
        match self.buf.iter().position(|&b| b == SOF) {
            Some(0) => {}
            Some(i) => {
                self.buf.drain(..i);
            }
            None => {
                self.buf.clear();
                return None;
            }
        }
        let b = &self.buf;
        if b.len() < 4 {
            return None;
        }
        let flags = b[2];
        let (len, header) = if flags & 0x02 != 0 {
            if b.len() < 5 {
                return None;
            }
            (u16::from_be_bytes([b[3], b[4]]) as usize, 9)
        } else {
            (b[3] as usize, 8)
        };
        let total = header + len + usize::from(flags & 0x01 != 0);
        if b.len() < total {
            return None;
        }
        let frame = Frame {
            version: b[1],
            vendor: u16::from_be_bytes([b[header - 4], b[header - 3]]),
            cmd: u16::from_be_bytes([b[header - 2], b[header - 1]]),
            payload: b[header..header + len].to_vec(),
        };
        self.buf.drain(..total);
        Some(frame)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(s: &str) -> Vec<u8> {
        (0..s.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
            .collect()
    }

    #[test]
    fn encodes_handshake() {
        assert_eq!(Frame::new(4, GAIA, 0x0300, []).encode(), hex("FF040000000A0300"));
    }

    #[test]
    fn encodes_tws4_anc_set() {
        assert_eq!(
            Frame::new(3, VIVO, 0x0130, [0x00, 0x03, 0x01]).encode(),
            hex("FF030003001B0130000301")
        );
    }

    #[test]
    fn decodes_reply_split_across_pushes() {
        let mut d = Decoder::default();
        d.push(&hex("FF03000400"));
        assert!(d.next_frame().is_none());
        d.push(&hex("1B823000010101"));
        let f = d.next_frame().unwrap();
        assert_eq!((f.cmd, f.payload.clone()), (0x8230, hex("00010101")));
    }

    #[test]
    fn skips_garbage_and_resyncs() {
        let mut d = Decoder::default();
        d.push(&hex("0012FF"));
        d.push(&hex("030000000A8300"));
        assert_eq!(d.next_frame().unwrap().cmd, 0x8300);
    }

    #[test]
    fn decodes_16bit_length_and_xor_flags() {
        let mut d = Decoder::default();
        d.push(&hex("FF03030002001B8224AABB55"));
        let f = d.next_frame().unwrap();
        assert_eq!((f.cmd, f.payload), (0x8224, hex("AABB")));
    }

    #[test]
    fn two_frames_in_one_push() {
        let mut d = Decoder::default();
        d.push(&hex("FF030002001B82180002FF030002001B82510000"));
        assert_eq!(d.next_frame().unwrap().cmd, 0x8218);
        assert_eq!(d.next_frame().unwrap().cmd, 0x8251);
        assert!(d.next_frame().is_none());
    }
}

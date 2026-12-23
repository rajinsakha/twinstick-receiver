//! Twinstick Wi-Fi protocol v1. Spec: protocol/README.md.

use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};
use hkdf::Hkdf;
use sha2::Sha256;

pub const MAGIC: [u8; 2] = *b"TW";
pub const VERSION: u8 = 1;
pub const HEADER: usize = 16;
pub const TAG: usize = 16;
pub const DEFAULT_PORT: u16 = 47321;
pub const REPLY_BIT: u32 = 0x8000_0000;

pub const T_HELLO: u8 = 0x01;
pub const T_PAD: u8 = 0x02;
pub const T_KEYS: u8 = 0x03;
pub const T_MOUSE: u8 = 0x04;
pub const T_MEDIA: u8 = 0x05;
pub const T_BYE: u8 = 0x06;
pub const T_WELCOME: u8 = 0x81;

pub const CAP_GAMEPAD: u8 = 1;
pub const CAP_KEYBOARD: u8 = 2;
pub const CAP_MOUSE: u8 = 4;

pub const CODE_ALPHABET: &[u8] = b"23456789ABCDEFGHJKMNPQRSTUVWXYZ";

/// Uppercase, dashes and spaces removed.
pub fn normalize_code(code: &str) -> String {
    code.chars().filter(|c| c.is_ascii_alphanumeric()).map(|c| c.to_ascii_uppercase()).collect()
}

pub fn format_code(code: &str) -> String {
    let c = normalize_code(code);
    c.as_bytes().chunks(4).map(|ch| std::str::from_utf8(ch).unwrap()).collect::<Vec<_>>().join("-")
}

pub fn new_code() -> String {
    use rand::Rng;
    let mut rng = rand::thread_rng();
    (0..16).map(|_| CODE_ALPHABET[rng.gen_range(0..CODE_ALPHABET.len())] as char).collect()
}

pub fn derive_key(code: &str) -> [u8; 32] {
    let hk = Hkdf::<Sha256>::new(Some(b"twinstick-pair-v1"), normalize_code(code).as_bytes());
    let mut out = [0u8; 32];
    hk.expand(b"udp-key", &mut out).expect("32 bytes is a valid HKDF length");
    out
}

pub struct Packet {
    pub kind: u8,
    pub session: u32,
    pub counter: u64,
    pub payload: Vec<u8>,
}

fn nonce(session: u32, counter: u64) -> [u8; 12] {
    let mut n = [0u8; 12];
    n[..4].copy_from_slice(&session.to_le_bytes());
    n[4..].copy_from_slice(&counter.to_le_bytes());
    n
}

pub struct Crypto(ChaCha20Poly1305);

impl Crypto {
    pub fn new(key: &[u8; 32]) -> Self {
        Self(ChaCha20Poly1305::new(Key::from_slice(key)))
    }

    pub fn seal(&self, kind: u8, session: u32, counter: u64, payload: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(HEADER + payload.len() + TAG);
        out.extend_from_slice(&MAGIC);
        out.push(VERSION);
        out.push(kind);
        out.extend_from_slice(&session.to_le_bytes());
        out.extend_from_slice(&counter.to_le_bytes());
        let n = nonce(session, counter);
        let ct = self
            .0
            .encrypt(Nonce::from_slice(&n), Payload { msg: payload, aad: &out[..HEADER] })
            .expect("encryption does not fail for small payloads");
        out.extend_from_slice(&ct);
        out
    }

    /// None if the packet is not ours or fails authentication.
    pub fn open(&self, buf: &[u8]) -> Option<Packet> {
        if buf.len() < HEADER + TAG || buf[..2] != MAGIC || buf[2] != VERSION {
            return None;
        }
        let kind = buf[3];
        let session = u32::from_le_bytes(buf[4..8].try_into().ok()?);
        let counter = u64::from_le_bytes(buf[8..16].try_into().ok()?);
        let n = nonce(session, counter);
        let payload = self
            .0
            .decrypt(Nonce::from_slice(&n), Payload { msg: &buf[HEADER..], aad: &buf[..HEADER] })
            .ok()?;
        Some(Packet { kind, session, counter, payload })
    }
}

/// Gamepad state, same meaning as the Bluetooth report.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Pad {
    pub buttons: u16,
    pub hat: u8,
    pub lx: i16,
    pub ly: i16,
    pub rx: i16,
    pub ry: i16,
    pub lt: u8,
    pub rt: u8,
}

impl Pad {
    pub const NEUTRAL: Pad = Pad { buttons: 0, hat: 8, lx: 0, ly: 0, rx: 0, ry: 0, lt: 0, rt: 0 };

    pub fn parse(p: &[u8]) -> Option<Pad> {
        if p.len() < 13 {
            return None;
        }
        let i = |o: usize| i16::from_le_bytes([p[o], p[o + 1]]);
        Some(Pad {
            buttons: u16::from_le_bytes([p[0], p[1]]),
            hat: p[2],
            lx: i(3),
            ly: i(5),
            rx: i(7),
            ry: i(9),
            lt: p[11],
            rt: p[12],
        })
    }
}

pub mod button {
    pub const A: u16 = 1 << 0;
    pub const B: u16 = 1 << 1;
    pub const X: u16 = 1 << 3;
    pub const Y: u16 = 1 << 4;
    pub const LB: u16 = 1 << 6;
    pub const RB: u16 = 1 << 7;
    pub const BACK: u16 = 1 << 10;
    pub const START: u16 = 1 << 11;
    pub const GUIDE: u16 = 1 << 12;
    pub const LS: u16 = 1 << 13;
    pub const RS: u16 = 1 << 14;
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MouseIn {
    pub buttons: u8,
    pub dx: i16,
    pub dy: i16,
    pub wheel: i8,
    pub pan: i8,
}

impl MouseIn {
    pub fn parse(p: &[u8]) -> Option<MouseIn> {
        if p.len() < 7 {
            return None;
        }
        Some(MouseIn {
            buttons: p[0],
            dx: i16::from_le_bytes([p[1], p[2]]),
            dy: i16::from_le_bytes([p[3], p[4]]),
            wheel: p[5] as i8,
            pan: p[6] as i8,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_and_tamper() {
        let c = Crypto::new(&derive_key("abcd-efgh-jkmn-pqrs"));
        let pkt = c.seal(T_HELLO, 0x01020304, 1, b"test");
        let p = c.open(&pkt).unwrap();
        assert_eq!((p.kind, p.session, p.counter, p.payload.as_slice()), (T_HELLO, 0x01020304, 1, &b"test"[..]));
        let mut bad = pkt.clone();
        bad[3] = T_PAD; // header is authenticated
        assert!(c.open(&bad).is_none());
        let other = Crypto::new(&derive_key("ABCD-EFGH-JKMN-PQRT"));
        assert!(other.open(&pkt).is_none());
    }

    #[test]
    fn code_format() {
        assert_eq!(format_code("abcdefghjkmnpqrs"), "ABCD-EFGH-JKMN-PQRS");
        assert_eq!(normalize_code(" ab-cd "), "ABCD");
        assert_eq!(new_code().len(), 16);
    }
}

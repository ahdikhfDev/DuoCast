//! DuoCast protocol, version 1.
//!
//! Three layers live here:
//! - [`control`]: length-prefixed MessagePack messages on one reliable stream.
//! - [`media`]: framed H.264 video and Opus audio with AEAD.
//! - [`crypto`]: X25519 → HKDF → ChaCha20-Poly1305, plus the short SAS.
//!
//! Relay transport is intentionally absent: the relay forwards opaque bytes and
//! never needs to understand these types.

pub mod control;
pub mod crypto;
pub mod media;
pub mod replay;

use thiserror::Error;

pub const PROTOCOL_VERSION: u16 = 2;
pub const ALPN: &str = "duocast/2";
pub const RELAY_ALPN: &str = "duocast-relay/1";
pub const MAX_CONTROL_MESSAGE: usize = 64 * 1024;

#[derive(Debug, Error)]
pub enum ProtocolError {
    #[error("pesan kontrol {actual} byte melebihi batas {max}")]
    OversizedMessage { actual: usize, max: usize },
    #[error("frame terpotong: butuh {needed} byte, tersedia {available}")]
    Truncated { needed: usize, available: usize },
    #[error("magic tidak dikenal: 0x{0:04X}")]
    InvalidMagic(u16),
    #[error("versi protokol {0} tidak didukung")]
    UnsupportedVersion(u16),
    #[error("payload {0} byte melebihi batas")]
    PayloadTooLarge(usize),
    #[error("format wire tidak valid: {0}")]
    Malformed(String),
    #[error("autentikasi pesan gagal")]
    AuthenticationFailed,
    #[error("nonce tidak cocok dengan urutan frame")]
    NonceMismatch,
    #[error("frame duplikat atau di luar jendela replay")]
    ReplayRejected,
    #[error("CRC/panic internal protokol: {0}")]
    Internal(String),
}

impl ProtocolError {
    pub fn malformed(detail: impl Into<String>) -> Self {
        Self::Malformed(detail.into())
    }
}

pub use control::{AudioConfig, ControlMessage, VideoConfig};
pub use crypto::{
    CipherState, Direction, KeyPair, SessionCipher, SessionKeys, derive_session_keys,
};
pub use media::{
    AUDIO_MAGIC, AudioFlags, AudioHeader, AudioPacket, VIDEO_MAGIC, VideoFlags, VideoFrame,
    VideoHeader,
};
pub use replay::ReplayWindow;

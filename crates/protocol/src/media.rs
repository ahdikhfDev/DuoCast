//! Framing for H.264 video (one QUIC uni stream per frame) and Opus audio
//! (QUIC datagrams).
//!
//! Every frame is self-describing and authenticated. The fixed header is the AEAD
//! additional data; the nonce is carried explicitly so a receiver can reject a
//! direction/counter mismatch before decrypting. Video and audio use separate
//! session keys because their counters are independent.

use crate::ProtocolError;
use crate::crypto::SessionCipher;

pub const VIDEO_MAGIC: u16 = 0xDC01;
pub const AUDIO_MAGIC: u16 = 0xDA01;
pub const MEDIA_VERSION: u8 = 1;
pub const VIDEO_HEADER_LEN: usize = 24;
pub const AUDIO_HEADER_LEN: usize = 18;
pub const NONCE_LEN: usize = 12;
pub const TAG_LEN: usize = 16;
pub const MAX_VIDEO_PAYLOAD: usize = 8 * 1024 * 1024;
pub const MAX_AUDIO_PACKET: usize = 1200;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct VideoFlags(pub u8);

impl VideoFlags {
    pub const KEYFRAME: u8 = 1 << 0;
    pub const CONFIG: u8 = 1 << 1;
    pub const END: u8 = 1 << 2;

    pub const fn empty() -> Self {
        Self(0)
    }

    pub const fn keyframe() -> Self {
        Self(Self::KEYFRAME)
    }

    pub const fn config() -> Self {
        Self(Self::CONFIG)
    }

    pub const fn has(self, flag: u8) -> bool {
        self.0 & flag != 0
    }

    pub const fn with(mut self, flag: u8) -> Self {
        self.0 |= flag;
        self
    }

    pub const fn is_keyframe(self) -> bool {
        self.has(Self::KEYFRAME)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AudioFlags(pub u8);

impl AudioFlags {
    pub const DISCONTINUITY: u8 = 1 << 0;
    pub const CONFIG: u8 = 1 << 1;

    pub const fn empty() -> Self {
        Self(0)
    }

    pub const fn discontinuity() -> Self {
        Self(Self::DISCONTINUITY)
    }

    pub const fn has(self, flag: u8) -> bool {
        self.0 & flag != 0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VideoHeader {
    pub flags: VideoFlags,
    pub frame_id: u32,
    pub timestamp_us: u64,
    pub width: u16,
    pub height: u16,
    pub payload_len: u32,
}

impl VideoHeader {
    pub fn new(
        flags: VideoFlags,
        frame_id: u32,
        timestamp_us: u64,
        width: u16,
        height: u16,
    ) -> Self {
        Self {
            flags,
            frame_id,
            timestamp_us,
            width,
            height,
            payload_len: 0,
        }
    }

    pub fn encode(self) -> [u8; VIDEO_HEADER_LEN] {
        let mut out = [0u8; VIDEO_HEADER_LEN];
        out[0..2].copy_from_slice(&VIDEO_MAGIC.to_be_bytes());
        out[2] = MEDIA_VERSION;
        out[3] = self.flags.0;
        out[4..8].copy_from_slice(&self.frame_id.to_be_bytes());
        out[8..16].copy_from_slice(&self.timestamp_us.to_be_bytes());
        out[16..18].copy_from_slice(&self.width.to_be_bytes());
        out[18..20].copy_from_slice(&self.height.to_be_bytes());
        out[20..24].copy_from_slice(&self.payload_len.to_be_bytes());
        out
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, ProtocolError> {
        if bytes.len() < VIDEO_HEADER_LEN {
            return Err(ProtocolError::Truncated {
                needed: VIDEO_HEADER_LEN,
                available: bytes.len(),
            });
        }
        let magic = u16::from_be_bytes([bytes[0], bytes[1]]);
        if magic != VIDEO_MAGIC {
            return Err(ProtocolError::InvalidMagic(magic));
        }
        if bytes[2] != MEDIA_VERSION {
            return Err(ProtocolError::UnsupportedVersion(bytes[2] as u16));
        }
        let payload_len = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
        if payload_len as usize > MAX_VIDEO_PAYLOAD {
            return Err(ProtocolError::PayloadTooLarge(payload_len as usize));
        }
        Ok(Self {
            flags: VideoFlags(bytes[3]),
            frame_id: u32::from_be_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]),
            timestamp_us: u64::from_be_bytes([
                bytes[8], bytes[9], bytes[10], bytes[11], bytes[12], bytes[13], bytes[14],
                bytes[15],
            ]),
            width: u16::from_be_bytes([bytes[16], bytes[17]]),
            height: u16::from_be_bytes([bytes[18], bytes[19]]),
            payload_len,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AudioHeader {
    pub flags: AudioFlags,
    pub seq: u32,
    pub timestamp_us: u64,
    pub payload_len: u16,
}

impl AudioHeader {
    pub fn new(flags: AudioFlags, seq: u32, timestamp_us: u64) -> Self {
        Self {
            flags,
            seq,
            timestamp_us,
            payload_len: 0,
        }
    }

    pub fn encode(self) -> [u8; AUDIO_HEADER_LEN] {
        let mut out = [0u8; AUDIO_HEADER_LEN];
        out[0..2].copy_from_slice(&AUDIO_MAGIC.to_be_bytes());
        out[2] = MEDIA_VERSION;
        out[3] = self.flags.0;
        out[4..8].copy_from_slice(&self.seq.to_be_bytes());
        out[8..16].copy_from_slice(&self.timestamp_us.to_be_bytes());
        out[16..18].copy_from_slice(&self.payload_len.to_be_bytes());
        out
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, ProtocolError> {
        if bytes.len() < AUDIO_HEADER_LEN {
            return Err(ProtocolError::Truncated {
                needed: AUDIO_HEADER_LEN,
                available: bytes.len(),
            });
        }
        let magic = u16::from_be_bytes([bytes[0], bytes[1]]);
        if magic != AUDIO_MAGIC {
            return Err(ProtocolError::InvalidMagic(magic));
        }
        if bytes[2] != MEDIA_VERSION {
            return Err(ProtocolError::UnsupportedVersion(bytes[2] as u16));
        }
        Ok(Self {
            flags: AudioFlags(bytes[3]),
            seq: u32::from_be_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]),
            timestamp_us: u64::from_be_bytes([
                bytes[8], bytes[9], bytes[10], bytes[11], bytes[12], bytes[13], bytes[14],
                bytes[15],
            ]),
            payload_len: u16::from_be_bytes([bytes[16], bytes[17]]),
        })
    }
}

/// A parsed but still-encrypted video frame.
#[derive(Debug)]
pub struct ParsedVideo<'a> {
    pub header: VideoHeader,
    pub nonce: [u8; NONCE_LEN],
    pub sealed_payload: &'a [u8],
}

pub struct VideoFrame;

impl VideoFrame {
    pub fn seal(
        cipher: &SessionCipher,
        mut header: VideoHeader,
        payload: &[u8],
    ) -> Result<Vec<u8>, ProtocolError> {
        if payload.len() > MAX_VIDEO_PAYLOAD {
            return Err(ProtocolError::PayloadTooLarge(payload.len()));
        }
        header.payload_len = payload.len() as u32;
        let aad = header.encode();
        let nonce = cipher.nonce(header.frame_id);
        let sealed = cipher.seal(header.frame_id, &aad, payload)?;
        let mut frame = Vec::with_capacity(VIDEO_HEADER_LEN + NONCE_LEN + sealed.len());
        frame.extend_from_slice(&aad);
        frame.extend_from_slice(&nonce);
        frame.extend_from_slice(&sealed);
        Ok(frame)
    }

    pub fn parse(bytes: &[u8]) -> Result<ParsedVideo<'_>, ProtocolError> {
        let header = VideoHeader::decode(bytes)?;
        let expected = VIDEO_HEADER_LEN + NONCE_LEN + header.payload_len as usize + TAG_LEN;
        if bytes.len() < expected {
            return Err(ProtocolError::Truncated {
                needed: expected,
                available: bytes.len(),
            });
        }
        if bytes.len() != expected {
            return Err(ProtocolError::malformed(format!(
                "frame video {} byte, diharapkan {expected}",
                bytes.len()
            )));
        }
        let mut nonce = [0u8; NONCE_LEN];
        nonce.copy_from_slice(&bytes[VIDEO_HEADER_LEN..VIDEO_HEADER_LEN + NONCE_LEN]);
        Ok(ParsedVideo {
            header,
            nonce,
            sealed_payload: &bytes[VIDEO_HEADER_LEN + NONCE_LEN..],
        })
    }

    pub fn open(
        cipher: &SessionCipher,
        bytes: &[u8],
    ) -> Result<(VideoHeader, Vec<u8>), ProtocolError> {
        let parsed = Self::parse(bytes)?;
        if parsed.nonce != cipher.nonce(parsed.header.frame_id) {
            return Err(ProtocolError::NonceMismatch);
        }
        let aad = parsed.header.encode();
        let payload = cipher.open(parsed.header.frame_id, &aad, parsed.sealed_payload)?;
        Ok((parsed.header, payload))
    }
}

pub struct AudioPacket;

impl AudioPacket {
    pub fn seal(
        cipher: &SessionCipher,
        mut header: AudioHeader,
        payload: &[u8],
    ) -> Result<Vec<u8>, ProtocolError> {
        if payload.len() > u16::MAX as usize {
            return Err(ProtocolError::PayloadTooLarge(payload.len()));
        }
        header.payload_len = payload.len() as u16;
        let total = AUDIO_HEADER_LEN + NONCE_LEN + payload.len() + TAG_LEN;
        if total > MAX_AUDIO_PACKET {
            return Err(ProtocolError::PayloadTooLarge(total));
        }
        let aad = header.encode();
        let nonce = cipher.nonce(header.seq);
        let sealed = cipher.seal(header.seq, &aad, payload)?;
        let mut packet = Vec::with_capacity(total);
        packet.extend_from_slice(&aad);
        packet.extend_from_slice(&nonce);
        packet.extend_from_slice(&sealed);
        Ok(packet)
    }

    pub fn parse(bytes: &[u8]) -> Result<(AudioHeader, [u8; NONCE_LEN], &[u8]), ProtocolError> {
        if bytes.len() > MAX_AUDIO_PACKET {
            return Err(ProtocolError::PayloadTooLarge(bytes.len()));
        }
        let header = AudioHeader::decode(bytes)?;
        let expected = AUDIO_HEADER_LEN + NONCE_LEN + header.payload_len as usize + TAG_LEN;
        if bytes.len() < expected {
            return Err(ProtocolError::Truncated {
                needed: expected,
                available: bytes.len(),
            });
        }
        if bytes.len() != expected {
            return Err(ProtocolError::malformed(format!(
                "paket audio {} byte, diharapkan {expected}",
                bytes.len()
            )));
        }
        let mut nonce = [0u8; NONCE_LEN];
        nonce.copy_from_slice(&bytes[AUDIO_HEADER_LEN..AUDIO_HEADER_LEN + NONCE_LEN]);
        Ok((header, nonce, &bytes[AUDIO_HEADER_LEN + NONCE_LEN..]))
    }

    pub fn open(
        cipher: &SessionCipher,
        bytes: &[u8],
    ) -> Result<(AudioHeader, Vec<u8>), ProtocolError> {
        let (header, nonce, sealed) = Self::parse(bytes)?;
        if nonce != cipher.nonce(header.seq) {
            return Err(ProtocolError::NonceMismatch);
        }
        let aad = header.encode();
        let payload = cipher.open(header.seq, &aad, sealed)?;
        Ok((header, payload))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crypto::{Direction, SessionKeys};

    fn cipher(direction: Direction) -> SessionCipher {
        let keys = SessionKeys::derive("ROOM", [1u8; 32], [2u8; 32], [3u8; 32]).unwrap();
        SessionCipher::new(keys.video_key(), direction).unwrap()
    }

    fn audio_cipher(direction: Direction) -> SessionCipher {
        let keys = SessionKeys::derive("ROOM", [1u8; 32], [2u8; 32], [3u8; 32]).unwrap();
        SessionCipher::new(keys.audio_key(), direction).unwrap()
    }

    #[test]
    fn video_header_round_trips_with_exact_wire_layout() {
        let header = VideoHeader {
            flags: VideoFlags::keyframe(),
            frame_id: 0x01020304,
            timestamp_us: 0x0102030405060708,
            width: 1920,
            height: 1080,
            payload_len: 1234,
        };
        let bytes = header.encode();
        assert_eq!(bytes.len(), 24);
        assert_eq!(&bytes[0..2], &[0xDC, 0x01]);
        assert_eq!(bytes[2], 1);
        assert_eq!(bytes[3], 1);
        assert_eq!(&bytes[4..8], &[1, 2, 3, 4]);
        assert_eq!(VideoHeader::decode(&bytes).unwrap(), header);
    }

    #[test]
    fn video_seal_open_round_trip() {
        let cipher = cipher(Direction::AgentToHost);
        let header = VideoHeader::new(VideoFlags::keyframe(), 10, 1_000_000, 1920, 1080);
        let frame = VideoFrame::seal(&cipher, header, b"annex-b-bytes").unwrap();
        let (decoded, payload) = VideoFrame::open(&cipher, &frame).unwrap();
        assert_eq!(decoded.frame_id, 10);
        assert_eq!(decoded.payload_len, 13);
        assert_eq!(payload, b"annex-b-bytes");
    }

    #[test]
    fn tampered_header_breaks_authentication() {
        let cipher = cipher(Direction::AgentToHost);
        let header = VideoHeader::new(VideoFlags::keyframe(), 1, 2, 640, 360);
        let mut frame = VideoFrame::seal(&cipher, header, b"hello").unwrap();
        frame[3] ^= VideoFlags::CONFIG;
        assert!(VideoFrame::open(&cipher, &frame).is_err());
    }

    #[test]
    fn direction_mismatch_breaks_nonce_and_auth() {
        let agent = cipher(Direction::AgentToHost);
        let host = cipher(Direction::HostToAgent);
        let header = VideoHeader::new(VideoFlags::keyframe(), 1, 2, 640, 360);
        let frame = VideoFrame::seal(&agent, header, b"hello").unwrap();
        assert!(VideoFrame::open(&host, &frame).is_err());
    }

    #[test]
    fn video_rejects_oversized_and_truncated_frames() {
        let cipher = cipher(Direction::AgentToHost);
        let header = VideoHeader::new(VideoFlags::empty(), 1, 2, 640, 360);
        let huge = vec![0u8; MAX_VIDEO_PAYLOAD + 1];
        assert!(VideoFrame::seal(&cipher, header, &huge).is_err());
        let frame = VideoFrame::seal(&cipher, header, b"hello").unwrap();
        assert!(VideoFrame::parse(&frame[..10]).is_err());
        assert!(VideoFrame::parse(&frame[..frame.len() - 1]).is_err());
    }

    #[test]
    fn audio_packet_round_trip_and_size_limit() {
        let cipher = audio_cipher(Direction::AgentToHost);
        let header = AudioHeader::new(AudioFlags(0), 33, 4_000_000);
        let packet = AudioPacket::seal(&cipher, header, &[0xAB; 320]).unwrap();
        assert!(packet.len() <= MAX_AUDIO_PACKET);
        let (decoded, payload) = AudioPacket::open(&cipher, &packet).unwrap();
        assert_eq!(decoded.seq, 33);
        assert_eq!(payload.len(), 320);

        let too_big = vec![0u8; 1200];
        assert!(AudioPacket::seal(&cipher, header, &too_big).is_err());
    }

    #[test]
    fn flags_are_preserved() {
        let flags = VideoFlags::keyframe().with(VideoFlags::CONFIG);
        assert!(flags.is_keyframe());
        assert!(flags.has(VideoFlags::CONFIG));
        assert!(!flags.has(VideoFlags::END));
        assert_eq!(flags.0, 0b11);
    }

    #[test]
    fn invalid_magic_and_version_are_distinct_errors() {
        let mut bytes = vec![0u8; VIDEO_HEADER_LEN];
        assert!(matches!(
            VideoHeader::decode(&bytes),
            Err(ProtocolError::InvalidMagic(0))
        ));
        bytes[0] = 0xDC;
        bytes[1] = 0x01;
        bytes[2] = 9;
        assert!(matches!(
            VideoHeader::decode(&bytes),
            Err(ProtocolError::UnsupportedVersion(9))
        ));
    }
}

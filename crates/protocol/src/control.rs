//! Control channel: `u32` big-endian length followed by a MessagePack payload.

use serde::{Deserialize, Serialize};

use crate::{MAX_CONTROL_MESSAGE, ProtocolError};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum ControlMessage {
    Hello {
        proto: u16,
        room_id: String,
        device_name: String,
        platform: String,
        /// Base64 X25519 public key.
        pubkey: String,
        /// Six-digit room code. Optional for older v1 peers; the Host must
        /// reject a missing/incorrect code on LAN pairing.
        #[serde(default)]
        pair_code: String,
        /// Opaque token issued after a previous approval. When it matches the
        /// Host's current token the Host can resume without a new approval.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        resume_token: Option<String>,
    },
    HelloAck {
        proto: u16,
        host_name: String,
        pubkey: String,
        sas: String,
        /// The Host's room id. A manual `IP + 6-digit code` join sends an empty
        /// room id in `Hello`; the Host returns its room here so both sides
        /// derive keys with the same salt.
        #[serde(default)]
        room_id: String,
    },
    Approve {
        approved: bool,
        /// Opaque token the Agent can present to resume without a new
        /// PairRequest. Only sent when `approved` is true.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        resume_token: Option<String>,
        /// True when the Host accepted this connection via its resume token.
        #[serde(default)]
        resumed: bool,
    },
    Reject {
        code: String,
        message: String,
    },
    StartMedia {
        video: VideoConfig,
        audio: AudioConfig,
    },
    StopMedia {
        reason: String,
    },
    RequestKeyframe {
        reason: String,
    },
    SetVideoBitrate {
        bitrate_kbps: u32,
        reason: String,
    },
    SourceState {
        state: SourceState,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        error: Option<String>,
    },
    Stats {
        rtt_ms: u32,
        loss_pct: f32,
        send_bitrate_kbps: u32,
        fps: f32,
        queue_ms: u32,
    },
    AudioConfig {
        codec: String,
        bitrate_kbps: u32,
        channels: u8,
    },
    Ping {
        t0: u64,
    },
    Pong {
        t0: u64,
        t1: u64,
        t2: u64,
    },
    Error {
        code: String,
        message: String,
        fatal: bool,
    },
    Bye {
        reason: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceState {
    Starting,
    Capturing,
    Stopped,
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VideoConfig {
    pub codec: String,
    pub width: u16,
    pub height: u16,
    pub fps: u8,
    pub bitrate_kbps: u32,
    pub keyframe_seconds: u8,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioConfig {
    pub codec: String,
    pub bitrate_kbps: u32,
    pub channels: u8,
    pub sample_rate: u32,
}

impl Default for VideoConfig {
    fn default() -> Self {
        Self {
            codec: "h264".to_owned(),
            width: 1920,
            height: 1080,
            fps: 30,
            bitrate_kbps: 6_000,
            keyframe_seconds: 2,
        }
    }
}

impl Default for AudioConfig {
    fn default() -> Self {
        Self {
            codec: "opus".to_owned(),
            bitrate_kbps: 128,
            channels: 2,
            sample_rate: 48_000,
        }
    }
}

impl ControlMessage {
    pub fn type_name(&self) -> &'static str {
        match self {
            Self::Hello { .. } => "hello",
            Self::HelloAck { .. } => "hello_ack",
            Self::Approve { .. } => "approve",
            Self::Reject { .. } => "reject",
            Self::StartMedia { .. } => "start_media",
            Self::StopMedia { .. } => "stop_media",
            Self::RequestKeyframe { .. } => "request_keyframe",
            Self::SetVideoBitrate { .. } => "set_video_bitrate",
            Self::SourceState { .. } => "source_state",
            Self::Stats { .. } => "stats",
            Self::AudioConfig { .. } => "audio_config",
            Self::Ping { .. } => "ping",
            Self::Pong { .. } => "pong",
            Self::Error { .. } => "error",
            Self::Bye { .. } => "bye",
        }
    }
}

/// Encode a message including the 4-byte length prefix.
pub fn encode_frame(message: &ControlMessage) -> Result<Vec<u8>, ProtocolError> {
    let payload = rmp_serde::to_vec_named(message)
        .map_err(|err| ProtocolError::Internal(format!("messagepack encode: {err}")))?;
    if payload.len() > MAX_CONTROL_MESSAGE {
        return Err(ProtocolError::OversizedMessage {
            actual: payload.len(),
            max: MAX_CONTROL_MESSAGE,
        });
    }
    let mut frame = Vec::with_capacity(4 + payload.len());
    frame.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    frame.extend_from_slice(&payload);
    Ok(frame)
}

/// Decode a complete frame produced by [`encode_frame`].
pub fn decode_frame(frame: &[u8]) -> Result<ControlMessage, ProtocolError> {
    if frame.len() < 4 {
        return Err(ProtocolError::Truncated {
            needed: 4,
            available: frame.len(),
        });
    }
    let declared = u32::from_be_bytes([frame[0], frame[1], frame[2], frame[3]]) as usize;
    if declared > MAX_CONTROL_MESSAGE {
        return Err(ProtocolError::OversizedMessage {
            actual: declared,
            max: MAX_CONTROL_MESSAGE,
        });
    }
    if frame.len() < 4 + declared {
        return Err(ProtocolError::Truncated {
            needed: 4 + declared,
            available: frame.len(),
        });
    }
    if frame.len() != 4 + declared {
        return Err(ProtocolError::malformed(format!(
            "frame memiliki {} byte tambahan",
            frame.len() - 4 - declared
        )));
    }
    decode_payload(&frame[4..])
}

/// Decode a MessagePack payload without a length prefix.
pub fn decode_payload(payload: &[u8]) -> Result<ControlMessage, ProtocolError> {
    if payload.len() > MAX_CONTROL_MESSAGE {
        return Err(ProtocolError::OversizedMessage {
            actual: payload.len(),
            max: MAX_CONTROL_MESSAGE,
        });
    }
    rmp_serde::from_slice(payload)
        .map_err(|err| ProtocolError::malformed(format!("messagepack decode: {err}")))
}

/// Pull one frame out of a buffer, returning the message and bytes consumed.
/// Useful for the transport layer's incremental reader.
pub fn take_frame(buf: &[u8]) -> Result<Option<(ControlMessage, usize)>, ProtocolError> {
    if buf.len() < 4 {
        return Ok(None);
    }
    let declared = u32::from_be_bytes([buf[0], buf[1], buf[2], buf[3]]) as usize;
    if declared > MAX_CONTROL_MESSAGE {
        return Err(ProtocolError::OversizedMessage {
            actual: declared,
            max: MAX_CONTROL_MESSAGE,
        });
    }
    let needed = 4 + declared;
    if buf.len() < needed {
        return Ok(None);
    }
    let message = decode_payload(&buf[4..needed])?;
    Ok(Some((message, needed)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn samples() -> Vec<ControlMessage> {
        vec![
            ControlMessage::Hello {
                proto: 1,
                room_id: "R7K2M9QX4A1B".into(),
                device_name: "Laptop-Andi".into(),
                platform: "windows".into(),
                pubkey: "BASE64".into(),
                pair_code: "123456".into(),
                resume_token: Some("resume-token".into()),
            },
            ControlMessage::HelloAck {
                proto: 1,
                host_name: "Studio-PC".into(),
                pubkey: "BASE64".into(),
                sas: "7K3M9Q".into(),
                room_id: "R7K2M9QX4A1B".into(),
            },
            ControlMessage::Approve {
                approved: true,
                resume_token: Some("resume-token".into()),
                resumed: false,
            },
            ControlMessage::Reject {
                code: "PAIR_REJECTED".into(),
                message: "Host menolak".into(),
            },
            ControlMessage::StartMedia {
                video: VideoConfig::default(),
                audio: AudioConfig::default(),
            },
            ControlMessage::StopMedia {
                reason: "user".into(),
            },
            ControlMessage::RequestKeyframe {
                reason: "reconnect".into(),
            },
            ControlMessage::SetVideoBitrate {
                bitrate_kbps: 1_500,
                reason: "congestion".into(),
            },
            ControlMessage::SourceState {
                state: SourceState::Capturing,
                error: None,
            },
            ControlMessage::Stats {
                rtt_ms: 18,
                loss_pct: 0.1,
                send_bitrate_kbps: 6_000,
                fps: 59.8,
                queue_ms: 12,
            },
            ControlMessage::AudioConfig {
                codec: "opus".into(),
                bitrate_kbps: 128,
                channels: 2,
            },
            ControlMessage::Ping { t0: 42 },
            ControlMessage::Pong {
                t0: 42,
                t1: 45,
                t2: 49,
            },
            ControlMessage::Error {
                code: "CAPTURE_DENIED".into(),
                message: "Izin layar dicabut".into(),
                fatal: true,
            },
            ControlMessage::Bye {
                reason: "shutdown".into(),
            },
        ]
    }

    #[test]
    fn every_message_round_trips_with_camel_case_fields() {
        for message in samples() {
            let frame = encode_frame(&message).unwrap();
            assert_eq!(&frame[..4], &(frame.len() as u32 - 4).to_be_bytes());
            let decoded = decode_frame(&frame).unwrap();
            assert_eq!(decoded, message, "{}", message.type_name());
        }
    }

    #[test]
    fn hello_payload_uses_camel_case_keys() {
        let frame = encode_frame(&samples()[0]).unwrap();
        let text = serde_json::to_string(&samples()[0]).unwrap();
        assert!(text.contains("\"roomId\""));
        assert!(text.contains("\"deviceName\""));
        assert!(text.contains("\"pairCode\""));
        assert!(!text.contains("room_id"));
        assert_eq!(take_frame(&frame).unwrap().unwrap().0, samples()[0]);
    }

    #[test]
    fn truncated_and_trailing_frames_are_rejected() {
        let frame = encode_frame(&ControlMessage::Ping { t0: 1 }).unwrap();
        assert!(matches!(
            decode_frame(&frame[..3]),
            Err(ProtocolError::Truncated { .. })
        ));
        let mut trailing = frame.clone();
        trailing.push(0);
        assert!(matches!(
            decode_frame(&trailing),
            Err(ProtocolError::Malformed(_))
        ));
    }

    #[test]
    fn oversized_length_is_rejected_before_allocation() {
        let mut frame = Vec::new();
        frame.extend_from_slice(&((MAX_CONTROL_MESSAGE + 1) as u32).to_be_bytes());
        assert!(matches!(
            decode_frame(&frame),
            Err(ProtocolError::OversizedMessage { .. })
        ));
    }

    #[test]
    fn incremental_take_frame_waits_for_complete_payload() {
        let approve = ControlMessage::Approve {
            approved: true,
            resume_token: None,
            resumed: false,
        };
        let frame = encode_frame(&approve).unwrap();
        assert!(take_frame(&frame[..2]).unwrap().is_none());
        let (message, used) = take_frame(&frame).unwrap().unwrap();
        assert_eq!(used, frame.len());
        assert_eq!(message, approve);
    }

    #[test]
    fn unknown_type_fails_cleanly() {
        let payload = rmp_serde::to_vec_named(&serde_json::json!({"type": "nope"})).unwrap();
        assert!(decode_payload(&payload).is_err());
    }

    proptest::proptest! {
        #[test]
        fn arbitrary_payload_never_panics(bytes in proptest::collection::vec(any::<u8>(), 0..2048)) {
            let _ = decode_frame(&bytes);
        }
    }
}

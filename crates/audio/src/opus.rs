//! Opus 48 kHz stereo, 20 ms frames, 128 kbps.
//!
//! Uses the pure-Rust `opus-pure` codec so the build has no native libopus or
//! pkg-config dependency. One [`OpusCodec`] owns both directions; use separate
//! instances for the Agent encoder and Host decoder.

use opus_pure::{Application, MAX_PACKET_BYTES, OpusDecoder, OpusEncoder};

use crate::{CHANNELS, SAMPLE_RATE};

/// Opus frame duration used by DuoCast.
pub const OPUS_FRAME_MS: u32 = 20;
/// 20 ms at 48 kHz.
pub const OPUS_FRAME_SAMPLES: usize = (SAMPLE_RATE * OPUS_FRAME_MS / 1_000) as usize;
/// Default target bitrate.
pub const OPUS_BITRATE_BPS: i32 = 128_000;

#[derive(Debug, thiserror::Error)]
pub enum OpusError {
    #[error("opus: {0}")]
    Codec(#[from] opus_pure::Error),
    #[error("frame audio harus {expected} sample stereo, dapat {actual}")]
    FrameSize { expected: usize, actual: usize },
}

/// Encoder + decoder pair for interleaved stereo f32.
pub struct OpusCodec {
    encoder: OpusEncoder,
    decoder: OpusDecoder,
    packet: Vec<u8>,
    decoded: Vec<f32>,
    bitrate_bps: i32,
}

impl OpusCodec {
    pub fn new() -> Result<Self, OpusError> {
        Self::with_bitrate(OPUS_BITRATE_BPS)
    }

    pub fn with_bitrate(bitrate_bps: i32) -> Result<Self, OpusError> {
        let mut encoder = OpusEncoder::new(SAMPLE_RATE as i32, CHANNELS, Application::Audio)?;
        encoder.bitrate_bps = bitrate_bps;
        let decoder = OpusDecoder::new(SAMPLE_RATE as i32, CHANNELS)?;
        Ok(Self {
            encoder,
            decoder,
            packet: vec![0u8; MAX_PACKET_BYTES],
            decoded: vec![0.0f32; OPUS_FRAME_SAMPLES * CHANNELS],
            bitrate_bps,
        })
    }

    pub fn bitrate_bps(&self) -> i32 {
        self.bitrate_bps
    }

    /// Encode exactly one 20 ms stereo frame. The returned slice is valid until
    /// the next call to [`encode`](Self::encode).
    pub fn encode(&mut self, pcm: &[f32]) -> Result<&[u8], OpusError> {
        let expected = OPUS_FRAME_SAMPLES * CHANNELS;
        if pcm.len() != expected {
            return Err(OpusError::FrameSize {
                expected,
                actual: pcm.len(),
            });
        }
        let written = self
            .encoder
            .encode(pcm, OPUS_FRAME_SAMPLES, &mut self.packet)?;
        Ok(&self.packet[..written])
    }

    /// Decode one packet. The returned slice is valid until the next call to
    /// [`decode`](Self::decode).
    pub fn decode(&mut self, packet: &[u8]) -> Result<&[f32], OpusError> {
        let frames = self
            .decoder
            .decode(packet, OPUS_FRAME_SAMPLES, &mut self.decoded)?;
        let samples = frames.min(OPUS_FRAME_SAMPLES) * CHANNELS;
        Ok(&self.decoded[..samples])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Levels, tone_stereo};

    fn levels(samples: &[f32]) -> Levels {
        if samples.is_empty() {
            return Levels::default();
        }
        let peak = samples
            .iter()
            .fold(0.0f32, |peak, sample| peak.max(sample.abs()));
        let rms = (samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32).sqrt();
        Levels { peak, rms }
    }

    #[test]
    fn opus_round_trip_keeps_the_tone_level() {
        let mut codec = OpusCodec::new().expect("codec");
        let mut phase = 0.0;
        let mut input = Vec::new();
        tone_stereo(1_000.0, 0.5, SAMPLE_RATE as usize, &mut input, &mut phase);
        let mut bytes = 0usize;
        let mut decoded = Vec::new();
        let mut packets = 0usize;
        for frame in input.as_chunks::<{ OPUS_FRAME_SAMPLES * CHANNELS }>().0 {
            let packet = codec.encode(frame).expect("encode").to_vec();
            bytes += packet.len();
            packets += 1;
            decoded.extend_from_slice(codec.decode(&packet).expect("decode"));
        }
        assert_eq!(packets, 50);
        assert!(decoded.len() >= input.len() - OPUS_FRAME_SAMPLES * CHANNELS);
        let levels = levels(&decoded);
        assert!((levels.rms - 0.353_553).abs() < 0.05, "rms={}", levels.rms);
        assert!((levels.peak - 0.5).abs() < 0.15, "peak={}", levels.peak);
        let kbps = bytes as f32 * 8.0 / 1_000.0;
        assert!((60.0..220.0).contains(&kbps), "kbps={kbps}");
    }

    #[test]
    fn opus_rejects_a_partial_frame() {
        let mut codec = OpusCodec::new().expect("codec");
        assert!(matches!(
            codec.encode(&[0.0; 10]),
            Err(OpusError::FrameSize { .. })
        ));
    }

    #[test]
    fn opus_plc_produces_a_frame_after_loss() {
        let mut codec = OpusCodec::new().expect("codec");
        let mut phase = 0.0;
        let mut input = Vec::new();
        tone_stereo(
            440.0,
            0.4,
            (crate::SAMPLE_RATE / 10) as usize,
            &mut input,
            &mut phase,
        );
        for frame in input.as_chunks::<{ OPUS_FRAME_SAMPLES * CHANNELS }>().0 {
            let packet = codec.encode(frame).expect("encode").to_vec();
            codec.decode(&packet).expect("decode");
        }
        let plc = codec.decode(&[]).expect("plc");
        assert_eq!(plc.len(), OPUS_FRAME_SAMPLES * CHANNELS);
        assert!(plc.iter().any(|sample| sample.abs() > 1e-6));
    }
}

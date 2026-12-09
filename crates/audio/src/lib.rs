//! Phase 5 audio mixing primitives.
//!
//! All channels are prepared by the caller as interleaved stereo f32 at
//! [`SAMPLE_RATE`]. The mixer applies per-channel gain with a short fade,
//! sums the three sources, applies a -1 dBFS ceiling limiter and reports
//! peak/RMS levels. Capture/Opus transport are wired in later slices.

pub mod jitter;
pub mod mix_clock;
pub mod opus;
pub mod resampler;

pub use jitter::{JITTER_MAX_FRAMES, JITTER_TARGET_FRAMES, JitterBuffer};
pub use mix_clock::{MIX_BLOCK_FRAMES, MixClock};
pub use opus::{OPUS_BITRATE_BPS, OPUS_FRAME_MS, OPUS_FRAME_SAMPLES, OpusCodec, OpusError};
pub use resampler::StereoResampler;

/// Internal sample rate for the mix.
pub const SAMPLE_RATE: u32 = 48_000;
/// Interleaved stereo.
pub const CHANNELS: usize = 2;
/// Fade applied when a gain or mute changes.
pub const FADE_MS: u32 = 20;
/// -1 dBFS ceiling.
pub const LIMIT: f32 = 0.891_250_9;

const MIN_GAIN_DB: f32 = -60.0;
const MAX_GAIN_DB: f32 = 12.0;

/// Convert decibels to a linear gain.
pub fn db_to_linear(db: f32) -> f32 {
    10f32.powf(db / 20.0)
}

/// Convert a linear gain to decibels, clamped at -120 dB for silence.
pub fn linear_to_db(linear: f32) -> f32 {
    20.0 * linear.max(1e-6).log10()
}

/// Per-channel gain and mute.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ChannelConfig {
    pub gain_db: f32,
    pub muted: bool,
}

impl Default for ChannelConfig {
    fn default() -> Self {
        Self {
            gain_db: 0.0,
            muted: false,
        }
    }
}

impl ChannelConfig {
    pub fn new(gain_db: f32, muted: bool) -> Self {
        Self {
            gain_db: gain_db.clamp(MIN_GAIN_DB, MAX_GAIN_DB),
            muted,
        }
    }

    pub fn linear_gain(&self) -> f32 {
        if self.muted {
            0.0
        } else {
            db_to_linear(self.gain_db)
        }
    }
}

/// Peak and RMS for one block.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Levels {
    pub peak: f32,
    pub rms: f32,
}

/// Peak and RMS for an interleaved sample block.
pub fn levels(samples: &[f32]) -> Levels {
    let mut stats = Stats::default();
    for sample in samples {
        stats.push(*sample);
    }
    stats.levels()
}

/// Levels for every channel plus the mixed output.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct MixLevels {
    pub mic: Levels,
    pub pc: Levels,
    pub laptop: Levels,
    pub mix: Levels,
}

#[derive(Debug, Clone, Copy)]
struct Channel {
    current: f32,
    target: f32,
    step: f32,
    remaining: usize,
}

impl Channel {
    fn new(gain: f32) -> Self {
        Self {
            current: gain,
            target: gain,
            step: 0.0,
            remaining: 0,
        }
    }

    fn configure(&mut self, gain: f32, fade_frames: usize) {
        if (gain - self.target).abs() < f32::EPSILON {
            return;
        }
        self.target = gain;
        if fade_frames == 0 || (gain - self.current).abs() < 1e-6 {
            self.current = gain;
            self.remaining = 0;
            self.step = 0.0;
            return;
        }
        self.remaining = fade_frames;
        self.step = (gain - self.current) / fade_frames as f32;
    }

    fn gain(&self) -> f32 {
        self.current
    }

    fn advance(&mut self) {
        if self.remaining == 0 {
            return;
        }
        self.current += self.step;
        self.remaining -= 1;
        if self.remaining == 0 {
            self.current = self.target;
        }
    }
}

#[derive(Debug, Default, Clone, Copy)]
struct Stats {
    peak: f32,
    sum_sq: f64,
    count: u64,
}

impl Stats {
    fn push(&mut self, sample: f32) {
        self.peak = self.peak.max(sample.abs());
        self.sum_sq += f64::from(sample) * f64::from(sample);
        self.count += 1;
    }

    fn levels(&self) -> Levels {
        if self.count == 0 {
            return Levels::default();
        }
        Levels {
            peak: self.peak,
            rms: (self.sum_sq / self.count as f64).sqrt() as f32,
        }
    }
}

/// Three-channel mixer. Inputs are interleaved stereo f32 at 48 kHz; the
/// caller duplicates a mono source into both channels first.
#[derive(Debug, Clone)]
pub struct Mixer {
    mic: Channel,
    pc: Channel,
    laptop: Channel,
    mic_config: ChannelConfig,
    pc_config: ChannelConfig,
    laptop_config: ChannelConfig,
    fade_frames: usize,
}

impl Default for Mixer {
    fn default() -> Self {
        Self::new()
    }
}

impl Mixer {
    pub fn new() -> Self {
        Self {
            mic: Channel::new(1.0),
            pc: Channel::new(1.0),
            laptop: Channel::new(1.0),
            mic_config: ChannelConfig::default(),
            pc_config: ChannelConfig::default(),
            laptop_config: ChannelConfig::default(),
            fade_frames: (SAMPLE_RATE * FADE_MS / 1_000) as usize,
        }
    }

    /// Update the three channel configurations. Changes ramp over 20 ms.
    pub fn set_configs(&mut self, mic: ChannelConfig, pc: ChannelConfig, laptop: ChannelConfig) {
        if mic != self.mic_config {
            self.mic.configure(mic.linear_gain(), self.fade_frames);
            self.mic_config = mic;
        }
        if pc != self.pc_config {
            self.pc.configure(pc.linear_gain(), self.fade_frames);
            self.pc_config = pc;
        }
        if laptop != self.laptop_config {
            self.laptop
                .configure(laptop.linear_gain(), self.fade_frames);
            self.laptop_config = laptop;
        }
    }

    pub fn configs(&self) -> (ChannelConfig, ChannelConfig, ChannelConfig) {
        (self.mic_config, self.pc_config, self.laptop_config)
    }

    /// Mix one stereo block. All inputs must contain at least `out.len()`
    /// samples; extra input samples are ignored.
    pub fn mix(&mut self, mic: &[f32], pc: &[f32], laptop: &[f32], out: &mut [f32]) -> MixLevels {
        assert!(
            mic.len() >= out.len() && pc.len() >= out.len() && laptop.len() >= out.len(),
            "audio inputs must cover the output block"
        );
        assert!(out.len().is_multiple_of(CHANNELS), "output must be stereo");
        let frames = out.len() / CHANNELS;
        let mut mic_stats = Stats::default();
        let mut pc_stats = Stats::default();
        let mut laptop_stats = Stats::default();
        let mut mix_stats = Stats::default();

        for frame in 0..frames {
            let mic_gain = self.mic.gain();
            let pc_gain = self.pc.gain();
            let laptop_gain = self.laptop.gain();
            for channel in 0..CHANNELS {
                let index = frame * CHANNELS + channel;
                let mic_sample = mic[index] * mic_gain;
                let pc_sample = pc[index] * pc_gain;
                let laptop_sample = laptop[index] * laptop_gain;
                mic_stats.push(mic_sample);
                pc_stats.push(pc_sample);
                laptop_stats.push(laptop_sample);
                let mixed = (mic_sample + pc_sample + laptop_sample).clamp(-LIMIT, LIMIT);
                mix_stats.push(mixed);
                out[index] = mixed;
            }
            self.mic.advance();
            self.pc.advance();
            self.laptop.advance();
        }

        MixLevels {
            mic: mic_stats.levels(),
            pc: pc_stats.levels(),
            laptop: laptop_stats.levels(),
            mix: mix_stats.levels(),
        }
    }
}

/// Append one interleaved stereo sine tone to `out`.
pub fn tone_stereo(freq: f32, amplitude: f32, frames: usize, out: &mut Vec<f32>, phase: &mut f32) {
    let step = std::f32::consts::TAU * freq / SAMPLE_RATE as f32;
    for _ in 0..frames {
        let sample = amplitude * phase.sin();
        out.push(sample);
        out.push(sample);
        *phase += step;
        if *phase >= std::f32::consts::TAU {
            *phase -= std::f32::consts::TAU;
        }
    }
}

/// Encode interleaved f32 stereo as a 16-bit PCM WAV for CLI evidence.
pub fn encode_pcm16_wav(samples: &[f32]) -> Vec<u8> {
    let data_len = samples.len() * 2;
    let mut wav = Vec::with_capacity(44 + data_len);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data_len as u32).to_le_bytes());
    wav.extend_from_slice(b"WAVE");
    wav.extend_from_slice(b"fmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&(CHANNELS as u16).to_le_bytes());
    wav.extend_from_slice(&SAMPLE_RATE.to_le_bytes());
    let block_align = CHANNELS as u16 * 2;
    wav.extend_from_slice(&(SAMPLE_RATE * u32::from(block_align)).to_le_bytes());
    wav.extend_from_slice(&block_align.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&(data_len as u32).to_le_bytes());
    for sample in samples {
        let pcm = (sample.clamp(-1.0, 1.0) * 32_767.0).round() as i16;
        wav.extend_from_slice(&pcm.to_le_bytes());
    }
    wav
}

#[cfg(test)]
mod tests {
    use super::*;

    fn configs(mixer: &mut Mixer, mic: ChannelConfig, pc: ChannelConfig, laptop: ChannelConfig) {
        mixer.set_configs(mic, pc, laptop);
    }

    #[test]
    fn gain_conversion_and_clamping() {
        assert!((db_to_linear(0.0) - 1.0).abs() < 1e-6);
        assert!((db_to_linear(-6.0) - 0.501_187).abs() < 1e-5);
        assert!((linear_to_db(1.0)).abs() < 1e-6);
        assert_eq!(ChannelConfig::new(-100.0, false).gain_db, MIN_GAIN_DB);
        assert_eq!(ChannelConfig::new(20.0, false).gain_db, MAX_GAIN_DB);
        assert_eq!(ChannelConfig::new(0.0, true).linear_gain(), 0.0);
    }

    #[test]
    fn mix_sums_channels_and_clamps_to_the_ceiling() {
        let mut mixer = Mixer::new();
        configs(
            &mut mixer,
            ChannelConfig::new(0.0, false),
            ChannelConfig::new(0.0, false),
            ChannelConfig::new(0.0, false),
        );
        let frames = 128;
        let ones = vec![0.6f32; frames * CHANNELS];
        let mut out = vec![0.0f32; frames * CHANNELS];
        let levels = mixer.mix(&ones, &ones, &ones, &mut out);
        assert!(out.iter().all(|sample| (*sample - LIMIT).abs() < 1e-6));
        assert!((levels.mix.peak - LIMIT).abs() < 1e-6);

        let mut quiet = vec![0.0f32; frames * CHANNELS];
        for (index, sample) in quiet.iter_mut().enumerate() {
            *sample = if index % 2 == 0 { 0.1 } else { 0.2 };
        }
        let zeros = vec![0.0f32; frames * CHANNELS];
        mixer.mix(&quiet, &zeros, &zeros, &mut out);
        assert!((out[0] - 0.1).abs() < 1e-6);
        assert!((out[1] - 0.2).abs() < 1e-6);
    }

    #[test]
    fn mute_fades_instead_of_cutting_abruptly() {
        let mut mixer = Mixer::new();
        configs(
            &mut mixer,
            ChannelConfig::new(0.0, false),
            ChannelConfig::new(0.0, true),
            ChannelConfig::new(0.0, true),
        );
        let frames = (SAMPLE_RATE * FADE_MS / 1_000) as usize;
        let ones = vec![0.5f32; frames * CHANNELS];
        let zeros = vec![0.0f32; frames * CHANNELS];
        let mut out = vec![0.0f32; frames * CHANNELS];
        mixer.mix(&ones, &zeros, &zeros, &mut out);
        assert!((out[0] - 0.5).abs() < 1e-6);

        configs(
            &mut mixer,
            ChannelConfig::new(0.0, true),
            ChannelConfig::new(0.0, true),
            ChannelConfig::new(0.0, true),
        );
        mixer.mix(&ones, &zeros, &zeros, &mut out);
        assert!(out[0] > 0.0, "the fade must not cut to zero immediately");
        let last = out.len() - 1;
        assert!(
            out[last].abs() < 0.01,
            "the fade should almost finish in 20 ms"
        );
        mixer.mix(&ones, &zeros, &zeros, &mut out);
        assert!(out.iter().all(|sample| sample.abs() < 1e-6));
    }

    #[test]
    fn rms_of_a_sine_matches_the_analytic_value() {
        let mut phase = 0.0;
        let mut tone = Vec::new();
        tone_stereo(1_000.0, 0.5, SAMPLE_RATE as usize, &mut tone, &mut phase);
        let zeros = vec![0.0f32; tone.len()];
        let mut mixer = Mixer::new();
        let mut out = vec![0.0f32; tone.len()];
        let levels = mixer.mix(&tone, &zeros, &zeros, &mut out);
        assert!((levels.mic.peak - 0.5).abs() < 1e-3);
        assert!((levels.mic.rms - 0.353_553).abs() < 1e-3);
        assert!((levels.mix.rms - levels.mic.rms).abs() < 1e-6);
    }

    #[test]
    fn wav_header_has_the_expected_shape() {
        let wav = encode_pcm16_wav(&[0.0, 0.5, -0.5, 0.0]);
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(&wav[8..12], b"WAVE");
        assert_eq!(&wav[36..40], b"data");
        assert_eq!(wav.len(), 44 + 8);
        assert_eq!(u16::from_le_bytes([wav[22], wav[23]]), 2);
        assert_eq!(
            u32::from_le_bytes([wav[24], wav[25], wav[26], wav[27]]),
            SAMPLE_RATE
        );
    }
}

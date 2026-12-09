//! Streaming linear stereo resampler to 48 kHz.
//!
//! Keeps the fractional phase and the previous frame across blocks, so a
//! non-48 kHz WASAPI mix format does not click at every buffer boundary.

use crate::{CHANNELS, SAMPLE_RATE};

/// Linear resampler for interleaved stereo f32.
pub struct StereoResampler {
    input_rate: u32,
    step: f64,
    position: f64,
    previous: [f32; 2],
    has_previous: bool,
}

impl StereoResampler {
    pub fn new(input_rate: u32) -> Self {
        let input_rate = input_rate.max(1);
        Self {
            input_rate,
            step: f64::from(input_rate) / f64::from(SAMPLE_RATE),
            position: 0.0,
            previous: [0.0; 2],
            has_previous: false,
        }
    }

    pub fn input_rate(&self) -> u32 {
        self.input_rate
    }

    /// Resample one interleaved stereo block to 48 kHz.
    pub fn process(&mut self, input: &[f32]) -> Vec<f32> {
        debug_assert!(input.len().is_multiple_of(CHANNELS));
        if self.input_rate == SAMPLE_RATE {
            return input.to_vec();
        }
        let frames = input.len() / CHANNELS;
        if frames == 0 {
            return Vec::new();
        }
        let previous = if self.has_previous {
            self.previous
        } else {
            [input[0], input[1]]
        };
        let at = |index: isize| -> [f32; 2] {
            if index < 0 {
                previous
            } else {
                let index = index as usize;
                [input[index * 2], input[index * 2 + 1]]
            }
        };

        let mut out = Vec::with_capacity((frames as f64 / self.step) as usize + 2);
        let mut position = self.position;
        while position < frames as f64 - 1.0 {
            let index = position.floor() as isize;
            let fraction = position - index as f64;
            let left = at(index);
            let right = at(index + 1);
            let mix = |a: f32, b: f32| a + (b - a) * fraction as f32;
            out.push(mix(left[0], right[0]));
            out.push(mix(left[1], right[1]));
            position += self.step;
        }
        self.position = position - frames as f64;
        self.previous = [input[(frames - 1) * 2], input[(frames - 1) * 2 + 1]];
        self.has_previous = true;
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(rate: u32, freq: f32, frames: usize, phase: &mut f32) -> Vec<f32> {
        let step = std::f32::consts::TAU * freq / rate as f32;
        let mut out = Vec::with_capacity(frames * 2);
        for _ in 0..frames {
            let sample = 0.5 * phase.sin();
            out.push(sample);
            out.push(sample);
            *phase += step;
            if *phase >= std::f32::consts::TAU {
                *phase -= std::f32::consts::TAU;
            }
        }
        out
    }

    #[test]
    fn resamples_44k1_to_48k_without_losing_level() {
        let mut resampler = StereoResampler::new(44_100);
        let mut phase = 0.0;
        let mut output = Vec::new();
        for _ in 0..100 {
            let block = tone(44_100, 1_000.0, 441, &mut phase);
            output.extend(resampler.process(&block));
        }
        let frames = output.len() / 2;
        assert!((frames as i64 - 48_000).abs() < 200, "frames={frames}");
        let peak = output
            .iter()
            .fold(0.0f32, |peak, sample| peak.max(sample.abs()));
        assert!((peak - 0.5).abs() < 0.02, "peak={peak}");
    }

    #[test]
    fn passes_48k_through_unchanged() {
        let mut resampler = StereoResampler::new(48_000);
        let mut phase = 0.0;
        let block = tone(48_000, 1_000.0, 480, &mut phase);
        assert_eq!(resampler.process(&block), block);
    }
}

//! Clock-paced 48 kHz mixer consumer.
//!
//! Capture and network threads push PCM into three queues. [`MixClock::tick`]
//! advances a monotonic clock and mixes exactly 10 ms blocks, so the output
//! cadence does not depend on the UI frame rate. Underruns are padded with
//! silence and counted.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use crate::{CHANNELS, ChannelConfig, Levels, Mixer, SAMPLE_RATE};

/// 10 ms at 48 kHz.
pub const MIX_BLOCK_FRAMES: usize = SAMPLE_RATE as usize / 100;
const BLOCK_SAMPLES: usize = MIX_BLOCK_FRAMES * CHANNELS;
const MAX_CATCHUP_BLOCKS: u32 = 5;
const MAX_QUEUE_SAMPLES: usize = SAMPLE_RATE as usize * CHANNELS * 2;
/// Handoff target for the remote laptop PCM: 20 ms.
const LAPTOP_TARGET_FRAMES: usize = SAMPLE_RATE as usize / 50;
/// Do not correct inside this 5 ms deadband.
const LAPTOP_DEADBAND_FRAMES: usize = SAMPLE_RATE as usize / 200;

/// Clock-paced three-channel mixer.
pub struct MixClock {
    mixer: Mixer,
    mic: VecDeque<f32>,
    pc: VecDeque<f32>,
    laptop: VecDeque<f32>,
    out: VecDeque<f32>,
    mic_block: Vec<f32>,
    pc_block: Vec<f32>,
    laptop_block: Vec<f32>,
    out_block: Vec<f32>,
    levels: Levels,
    last_tick: Instant,
    underruns: u64,
    dropped_samples: u64,
    drift_drops: u64,
    drift_inserts: u64,
}

impl MixClock {
    pub fn new(now: Instant) -> Self {
        Self {
            mixer: Mixer::new(),
            mic: VecDeque::with_capacity(MAX_QUEUE_SAMPLES),
            pc: VecDeque::with_capacity(MAX_QUEUE_SAMPLES),
            laptop: VecDeque::with_capacity(MAX_QUEUE_SAMPLES),
            out: VecDeque::with_capacity(BLOCK_SAMPLES * 4),
            mic_block: vec![0.0; BLOCK_SAMPLES],
            pc_block: vec![0.0; BLOCK_SAMPLES],
            laptop_block: vec![0.0; BLOCK_SAMPLES],
            out_block: vec![0.0; BLOCK_SAMPLES],
            levels: Levels::default(),
            last_tick: now,
            underruns: 0,
            dropped_samples: 0,
            drift_drops: 0,
            drift_inserts: 0,
        }
    }

    pub fn set_configs(&mut self, mic: ChannelConfig, pc: ChannelConfig, laptop: ChannelConfig) {
        self.mixer.set_configs(mic, pc, laptop);
    }

    pub fn push_mic(&mut self, samples: &[f32]) {
        push_ring(&mut self.mic, samples, &mut self.dropped_samples);
    }

    pub fn push_pc(&mut self, samples: &[f32]) {
        push_ring(&mut self.pc, samples, &mut self.dropped_samples);
    }

    pub fn push_laptop(&mut self, samples: &[f32]) {
        push_ring(&mut self.laptop, samples, &mut self.dropped_samples);
    }

    /// Mix every whole 10 ms block elapsed since the previous tick. Returns the
    /// number of blocks produced (bounded by 5 to avoid a catch-up spiral).
    pub fn tick(&mut self, now: Instant) -> usize {
        let block_ns = (MIX_BLOCK_FRAMES as u128 * 1_000_000_000) / SAMPLE_RATE as u128;
        let elapsed_ns = now.saturating_duration_since(self.last_tick).as_nanos();
        let blocks = (elapsed_ns / block_ns).min(u128::from(MAX_CATCHUP_BLOCKS)) as u32;
        if blocks == 0 {
            return 0;
        }
        self.last_tick += Duration::from_nanos((u128::from(blocks) * block_ns) as u64);
        for _ in 0..blocks {
            self.mix_block();
        }
        blocks as usize
    }

    fn mix_block(&mut self) {
        self.regulate_laptop();
        let mut underrun = false;
        underrun |= fill_from(&mut self.mic, &mut self.mic_block);
        underrun |= fill_from(&mut self.pc, &mut self.pc_block);
        underrun |= fill_from(&mut self.laptop, &mut self.laptop_block);
        if underrun {
            self.underruns += 1;
        }
        let levels = self.mixer.mix(
            &self.mic_block,
            &self.pc_block,
            &self.laptop_block,
            &mut self.out_block,
        );
        self.levels = levels.mix;
        self.out.extend(self.out_block.iter().copied());
    }

    /// Keep the decoded laptop handoff queue near 20 ms. A source clock that
    /// runs slightly fast/slow shows up as queue growth/shrink; one frame is
    /// dropped or repeated at a time so the correction is inaudible.
    fn regulate_laptop(&mut self) {
        let depth = self.laptop.len() / CHANNELS;
        if depth > LAPTOP_TARGET_FRAMES + LAPTOP_DEADBAND_FRAMES {
            let drop_frames = (depth - LAPTOP_TARGET_FRAMES).min(MIX_BLOCK_FRAMES);
            let _ = self.laptop.drain(..drop_frames * CHANNELS);
            self.drift_drops += drop_frames as u64;
        } else if depth + LAPTOP_DEADBAND_FRAMES < LAPTOP_TARGET_FRAMES
            && self.laptop.len() >= CHANNELS
        {
            let left = self.laptop[0];
            let right = self.laptop[1];
            self.laptop.push_front(right);
            self.laptop.push_front(left);
            self.drift_inserts += 1;
        }
    }

    pub fn levels(&self) -> Levels {
        self.levels
    }

    /// Drain mixed stereo PCM at 48 kHz.
    pub fn take_output(&mut self) -> Vec<f32> {
        let samples: Vec<f32> = self.out.iter().copied().collect();
        self.out.clear();
        samples
    }

    /// Blocks that had at least one short input queue.
    pub fn underruns(&self) -> u64 {
        self.underruns
    }

    /// Samples discarded because an input queue exceeded two seconds.
    pub fn dropped_samples(&self) -> u64 {
        self.dropped_samples
    }

    /// Frames dropped to keep the laptop handoff queue near its target.
    pub fn drift_drops(&self) -> u64 {
        self.drift_drops
    }

    /// Frames repeated to keep the laptop handoff queue near its target.
    pub fn drift_inserts(&self) -> u64 {
        self.drift_inserts
    }
}

fn push_ring(queue: &mut VecDeque<f32>, samples: &[f32], dropped: &mut u64) {
    if samples.is_empty() {
        return;
    }
    queue.extend(samples.iter().copied());
    let excess = queue.len().saturating_sub(MAX_QUEUE_SAMPLES);
    if excess > 0 {
        let _ = queue.drain(..excess);
        *dropped += excess as u64;
    }
}

/// Fill `block` from `queue`, zero-padding short queues. Returns true when the
/// block had to be padded.
fn fill_from(queue: &mut VecDeque<f32>, block: &mut [f32]) -> bool {
    block.fill(0.0);
    let take = queue.len().min(block.len());
    for (target, sample) in block.iter_mut().zip(queue.drain(..take)) {
        *target = sample;
    }
    take < block.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frames(value: f32, count: usize) -> Vec<f32> {
        vec![value; count * CHANNELS]
    }

    #[test]
    fn mixes_exact_blocks_on_the_clock() {
        let start = Instant::now();
        let mut clock = MixClock::new(start);
        clock.push_mic(&frames(0.5, MIX_BLOCK_FRAMES));
        assert_eq!(clock.tick(start + Duration::from_millis(5)), 0);
        assert_eq!(clock.tick(start + Duration::from_millis(10)), 1);
        let out = clock.take_output();
        assert_eq!(out.len(), MIX_BLOCK_FRAMES * CHANNELS);
        assert!(out.iter().all(|sample| (*sample - 0.5).abs() < 1e-6));
    }

    #[test]
    fn catches_up_and_pads_underruns() {
        let start = Instant::now();
        let mut clock = MixClock::new(start);
        clock.push_mic(&frames(0.25, MIX_BLOCK_FRAMES));
        let blocks = clock.tick(start + Duration::from_millis(50));
        assert_eq!(blocks, 5);
        let out = clock.take_output();
        assert_eq!(out.len(), MIX_BLOCK_FRAMES * CHANNELS * 5);
        assert!((out[0] - 0.25).abs() < 1e-6);
        assert!(clock.underruns() >= 1);
    }

    #[test]
    fn drops_excess_input_instead_of_growing_forever() {
        let start = Instant::now();
        let mut clock = MixClock::new(start);
        clock.push_mic(&frames(0.1, 3 * SAMPLE_RATE as usize));
        assert!(clock.dropped_samples() > 0);
    }

    #[test]
    fn drift_controller_drops_a_deep_laptop_queue() {
        let start = Instant::now();
        let mut clock = MixClock::new(start);
        clock.push_laptop(&frames(0.3, SAMPLE_RATE as usize / 10));
        assert_eq!(clock.tick(start + Duration::from_millis(10)), 1);
        assert!(clock.drift_drops() > 0);
    }

    #[test]
    fn drift_controller_repeats_a_shallow_laptop_queue() {
        let start = Instant::now();
        let mut clock = MixClock::new(start);
        clock.push_laptop(&frames(0.3, MIX_BLOCK_FRAMES));
        assert_eq!(clock.tick(start + Duration::from_millis(10)), 1);
        assert_eq!(clock.drift_inserts(), 1);
    }
}

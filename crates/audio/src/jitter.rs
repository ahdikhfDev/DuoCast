//! Sequence-ordered jitter buffer for decoded 20 ms Opus frames.

use std::collections::BTreeMap;

/// Default startup depth: 3 frames = 60 ms.
pub const JITTER_TARGET_FRAMES: usize = 3;
/// Never keep more than this many frames.
pub const JITTER_MAX_FRAMES: usize = 25;

/// Holds decoded stereo frames until they can be played in sequence order.
#[derive(Debug)]
pub struct JitterBuffer {
    frames: BTreeMap<u32, Vec<u8>>,
    next_seq: Option<u32>,
    target_frames: usize,
    max_frames: usize,
    started: bool,
    gaps: u64,
    dropped: u64,
}

impl Default for JitterBuffer {
    fn default() -> Self {
        Self::new(JITTER_TARGET_FRAMES)
    }
}

impl JitterBuffer {
    pub fn new(target_frames: usize) -> Self {
        Self {
            frames: BTreeMap::new(),
            next_seq: None,
            target_frames: target_frames.clamp(1, JITTER_MAX_FRAMES),
            max_frames: JITTER_MAX_FRAMES,
            started: false,
            gaps: 0,
            dropped: 0,
        }
    }

    pub fn push(&mut self, seq: u32, pcm: Vec<u8>) {
        if self.started && self.next_seq.is_some_and(|next| seq < next) {
            self.dropped += 1;
            return;
        }
        if self.frames.insert(seq, pcm).is_some() {
            self.dropped += 1;
        }
        while self.frames.len() > self.max_frames {
            if let Some(last) = self.frames.keys().next_back().copied() {
                self.frames.remove(&last);
                self.dropped += 1;
            } else {
                break;
            }
        }
    }

    /// Number of buffered frames.
    pub fn len(&self) -> usize {
        self.frames.len()
    }

    pub fn is_empty(&self) -> bool {
        self.frames.is_empty()
    }

    /// True once the startup depth has been reached.
    pub fn is_ready(&self) -> bool {
        self.started || self.frames.len() >= self.target_frames
    }

    /// Return the next frame in sequence order. A missing sequence number is
    /// skipped (counted in [`gaps`](Self::gaps)) so a single lost datagram
    /// cannot stall playback.
    pub fn pop(&mut self) -> Option<(u32, Vec<u8>)> {
        if !self.is_ready() {
            return None;
        }
        if !self.started {
            self.started = true;
            self.next_seq = self.frames.keys().next().copied();
        }
        let next = self.next_seq?;
        if let Some(frame) = self.frames.remove(&next) {
            self.next_seq = next.checked_add(1);
            return Some((next, frame));
        }
        // The expected packet is missing. Move to the oldest buffered frame
        // and count each skipped sequence number.
        let oldest = *self.frames.keys().next()?;
        self.gaps += u64::from(oldest.saturating_sub(next));
        self.next_seq = oldest.checked_add(1);
        self.frames.remove(&oldest).map(|frame| (oldest, frame))
    }

    /// Sequence gaps skipped because packets were lost.
    pub fn gaps(&self) -> u64 {
        self.gaps
    }

    /// Frames dropped as duplicates, late or over the memory cap.
    pub fn dropped(&self) -> u64 {
        self.dropped
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(value: u8) -> Vec<u8> {
        vec![value; 320]
    }

    #[test]
    fn waits_for_target_and_orders_out_of_order_frames() {
        let mut buffer = JitterBuffer::new(3);
        buffer.push(1, frame(1));
        buffer.push(0, frame(0));
        assert!(!buffer.is_ready());
        buffer.push(2, frame(2));
        assert!(buffer.is_ready());

        assert_eq!(buffer.pop().unwrap().1[0], 0u8);
        assert_eq!(buffer.pop().unwrap().1[0], 1u8);
        assert_eq!(buffer.pop().unwrap().1[0], 2u8);
        assert!(buffer.pop().is_none());
    }

    #[test]
    fn skips_a_lost_packet_instead_of_stalling() {
        let mut buffer = JitterBuffer::new(2);
        buffer.push(0, frame(0));
        buffer.push(2, frame(2));
        buffer.push(3, frame(3));
        assert_eq!(buffer.pop().unwrap().1[0], 0u8);
        assert_eq!(buffer.pop().unwrap().1[0], 2u8);
        assert_eq!(buffer.gaps(), 1);
        assert_eq!(buffer.pop().unwrap().1[0], 3u8);
    }

    #[test]
    fn drops_late_duplicate_and_excess_frames() {
        let mut buffer = JitterBuffer::new(2);
        buffer.push(0, frame(0));
        buffer.push(1, frame(1));
        assert_eq!(buffer.pop().unwrap().1[0], 0u8);

        buffer.push(0, frame(0));
        assert_eq!(buffer.dropped(), 1);

        let mut full = JitterBuffer::new(1);
        for seq in 0..100 {
            full.push(seq, frame(seq as u8));
        }
        assert!(full.len() <= JITTER_MAX_FRAMES);
        assert!(full.dropped() > 0);
    }
}

//! Sliding replay window for 32-bit media sequence numbers.
//!
//! The window holds 1024 sequence numbers behind the highest accepted value. It is
//! intentionally small: video frames are expensive, and a frame older than ~17
//! seconds at 60 fps has no business being decoded anyway.

pub const WINDOW: usize = 1024;
const WORDS: usize = WINDOW / 64;
const HALF_RANGE: u32 = 0x8000_0000;

#[derive(Debug, Clone)]
pub struct ReplayWindow {
    max: Option<u32>,
    bitmap: [u64; WORDS],
    rejected: u64,
}

impl Default for ReplayWindow {
    fn default() -> Self {
        Self::new()
    }
}

impl ReplayWindow {
    pub fn new() -> Self {
        Self {
            max: None,
            bitmap: [0; WORDS],
            rejected: 0,
        }
    }

    /// Start with `max` already accepted. Used on reconnect when the peer resumes
    /// mid-stream.
    pub fn with_max(max: u32) -> Self {
        let mut window = Self::new();
        window.max = Some(max);
        window.set(0);
        window
    }

    pub fn max(&self) -> Option<u32> {
        self.max
    }

    pub fn rejected(&self) -> u64 {
        self.rejected
    }

    /// Returns `true` exactly once for each sequence inside the window.
    pub fn check_and_update(&mut self, seq: u32) -> bool {
        let Some(max) = self.max else {
            self.max = Some(seq);
            self.set(0);
            return true;
        };

        if seq == max {
            self.rejected += 1;
            return false;
        }

        let forward = seq.wrapping_sub(max);
        if forward < HALF_RANGE {
            self.advance(forward as usize);
            self.max = Some(seq);
            self.set(0);
            true
        } else {
            let age = max.wrapping_sub(seq) as usize;
            if age >= WINDOW || self.get(age) {
                self.rejected += 1;
                false
            } else {
                self.set(age);
                true
            }
        }
    }

    fn advance(&mut self, delta: usize) {
        if delta >= WINDOW {
            self.bitmap = [0; WORDS];
            return;
        }
        for index in (delta..WINDOW).rev() {
            if self.get(index - delta) {
                self.set(index);
            } else {
                self.clear(index);
            }
        }
        for index in 0..delta {
            self.clear(index);
        }
    }

    fn get(&self, index: usize) -> bool {
        let word = index / 64;
        let bit = index % 64;
        self.bitmap[word] & (1u64 << bit) != 0
    }

    fn set(&mut self, index: usize) {
        let word = index / 64;
        let bit = index % 64;
        self.bitmap[word] |= 1u64 << bit;
    }

    fn clear(&mut self, index: usize) {
        let word = index / 64;
        let bit = index % 64;
        self.bitmap[word] &= !(1u64 << bit);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_new_sequences_once() {
        let mut window = ReplayWindow::new();
        assert!(window.check_and_update(1));
        assert!(!window.check_and_update(1));
        assert!(window.check_and_update(2));
        assert_eq!(window.max(), Some(2));
    }

    #[test]
    fn accepts_out_of_order_inside_the_window() {
        let mut window = ReplayWindow::new();
        assert!(window.check_and_update(100));
        assert!(window.check_and_update(98));
        assert!(window.check_and_update(99));
        assert!(!window.check_and_update(98));
    }

    #[test]
    fn rejects_frames_older_than_the_window() {
        let mut window = ReplayWindow::new();
        assert!(window.check_and_update(0));
        assert!(window.check_and_update(2000));
        assert!(!window.check_and_update(900));
        assert_eq!(window.rejected(), 1);
    }

    #[test]
    fn jump_clears_old_bits() {
        let mut window = ReplayWindow::new();
        assert!(window.check_and_update(10));
        assert!(window.check_and_update(1000));
        assert!(window.check_and_update(999));
        assert!(!window.check_and_update(10));
        assert!(window.check_and_update(1001));
    }

    #[test]
    fn handles_sequence_wraparound() {
        let mut window = ReplayWindow::with_max(u32::MAX - 2);
        assert!(window.check_and_update(u32::MAX - 1));
        assert!(window.check_and_update(u32::MAX));
        assert!(window.check_and_update(0));
        assert!(window.check_and_update(1));
        assert!(!window.check_and_update(u32::MAX));
        assert!(!window.check_and_update(0));
    }

    #[test]
    fn starting_at_a_resume_point_rejects_the_old_max() {
        let mut window = ReplayWindow::with_max(500);
        assert!(!window.check_and_update(500));
        assert!(window.check_and_update(501));
        assert!(window.check_and_update(499));
    }

    #[test]
    fn duplicates_never_consume_the_window() {
        let mut window = ReplayWindow::new();
        for seq in 0..100 {
            assert!(window.check_and_update(seq));
        }
        for seq in 0..100 {
            assert!(!window.check_and_update(seq));
        }
    }
}

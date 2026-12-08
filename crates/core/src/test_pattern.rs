//! Deterministic synthetic source used before platform capture exists.
//!
//! Color bars, a moving box, an A/V sync flash and a timecode make regressions
//! visible without a desktop. The same generator feeds snapshot tests, the headless
//! harnesses and the studio preview. Audio is a 1 kHz beep for 100 ms every second,
//! at -18 dBFS.

use std::time::Duration;

pub const TONE_HZ: f32 = 1_000.0;
pub const TONE_AMPLITUDE: f32 = 0.125;
pub const BEEP_DURATION_S: f32 = 0.1;

type Rgba = [u8; 4];

const WHITE: Rgba = [235, 235, 235, 255];
const BLACK: Rgba = [8, 10, 14, 255];
const DARK: Rgba = [18, 23, 34, 255];
const RED: Rgba = [255, 77, 79, 255];
const ACCENT: Rgba = [79, 140, 255, 255];

pub struct TestPattern {
    width: u32,
    height: u32,
    pixels: Vec<u8>,
}

impl TestPattern {
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            width: width.max(2),
            height: height.max(2),
            pixels: vec![0; width.max(2) as usize * height.max(2) as usize * 4],
        }
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn pixels(&self) -> &[u8] {
        &self.pixels
    }

    /// Render a frame at `t` and return the RGBA8 buffer.
    pub fn render(&mut self, t: Duration) -> &[u8] {
        self.pixels.fill(0);
        let w = self.width as i32;
        let h = self.height as i32;
        let seconds = t.as_secs_f32();

        let bars_bottom = (h as f32 * 0.60) as i32;
        let bar_w = (w as f32 / 7.0).ceil() as i32;
        let colors: [Rgba; 7] = [
            [235, 235, 235, 255],
            [235, 235, 16, 255],
            [16, 235, 235, 255],
            [16, 235, 16, 255],
            [235, 16, 235, 255],
            [235, 16, 16, 255],
            [16, 16, 235, 255],
        ];
        for (index, color) in colors.iter().enumerate() {
            let x = index as i32 * bar_w;
            self.fill_rect(x, 0, bar_w.min(w - x), bars_bottom, *color);
        }

        // Dark information strip.
        let strip_top = bars_bottom;
        let strip_bottom = (h as f32 * 0.71) as i32;
        self.fill_rect(0, strip_top, w, strip_bottom - strip_top, DARK);
        let scale = ((h as f32 / 270.0).round() as i32).clamp(2, 4);
        self.draw_text(
            "DUOCAST TEST PATTERN",
            (w as f32 * 0.03) as i32,
            strip_top + 18,
            scale,
            WHITE,
        );
        self.draw_text(
            &format!("{}X{} {}FPS", self.width, self.height, 60),
            (w as f32 * 0.03) as i32,
            strip_top + 18 + 7 * scale + 14,
            (scale - 1).max(2),
            [140, 151, 168, 255],
        );

        // Greyscale ramp.
        let ramp_top = strip_bottom;
        let ramp_bottom = (h as f32 * 0.82) as i32;
        let steps = 16;
        for step in 0..steps {
            let level = (step * 255 / (steps - 1)) as u8;
            let x = step * w / steps;
            self.fill_rect(
                x,
                ramp_top,
                w / steps + 1,
                ramp_bottom - ramp_top,
                [level, level, level, 255],
            );
        }

        // Moving box: 12% wide, bounces once every 5 seconds.
        let box_w = ((w as f32 * 0.12) as i32).max(24);
        let box_h = ((h as f32 * 0.10) as i32).max(14);
        let margin = (w as f32 * 0.03) as i32;
        let travel = (w - 2 * margin - box_w).max(1) as f32;
        let phase = (seconds / 5.0).fract();
        let triangle = if phase < 0.5 {
            phase * 2.0
        } else {
            (1.0 - phase) * 2.0
        };
        let box_x = margin + (triangle * travel) as i32;
        let box_y = (h as f32 * 0.85) as i32;
        self.fill_rect(box_x, box_y, box_w, box_h, BLACK);
        self.fill_rect(box_x + 4, box_y + 4, box_w - 8, box_h - 8, WHITE);
        self.fill_rect(box_x + box_w / 2 - 2, box_y + 6, 4, box_h - 12, RED);

        // Sync flash in the top-left corner for the first 100 ms of every second.
        if beep_envelope(seconds) > 0.5 {
            let flash = (h as f32 * 0.05) as i32;
            self.fill_rect(0, 0, flash.max(8), flash.max(8), RED);
        }

        // Center crosshair.
        let cx = w / 2;
        let cy = bars_bottom / 2;
        self.fill_rect(cx - 16, cy, 32, 2, BLACK);
        self.fill_rect(cx, cy - 16, 2, 32, BLACK);

        // Timecode + frame marker.
        let whole = seconds as u64;
        let millis = ((seconds.fract()) * 1_000.0) as u32;
        let time = format!(
            "T+{:02}:{:02}:{:02}.{:03}",
            whole / 3600,
            (whole % 3600) / 60,
            whole % 60,
            millis
        );
        let text_scale = ((h as f32 / 360.0).round() as i32).clamp(2, 4);
        let text_w = text_width(&time, text_scale);
        self.draw_text(
            &time,
            w - text_w - 24,
            h - 7 * text_scale - 20,
            text_scale,
            ACCENT,
        );
        let frame = (seconds * 60.0) as u64;
        self.draw_text(
            &format!("FRAME {frame:06}"),
            24,
            h - 7 * text_scale - 20,
            text_scale,
            [140, 151, 168, 255],
        );

        &self.pixels
    }

    fn fill_rect(&mut self, x: i32, y: i32, w: i32, h: i32, color: Rgba) {
        if w <= 0 || h <= 0 {
            return;
        }
        let x0 = x.clamp(0, self.width as i32);
        let y0 = y.clamp(0, self.height as i32);
        let x1 = (x + w).clamp(0, self.width as i32);
        let y1 = (y + h).clamp(0, self.height as i32);
        for py in y0..y1 {
            for px in x0..x1 {
                self.put(px, py, color);
            }
        }
    }

    fn put(&mut self, x: i32, y: i32, color: Rgba) {
        if x < 0 || y < 0 || x >= self.width as i32 || y >= self.height as i32 {
            return;
        }
        let index = ((y as usize * self.width as usize) + x as usize) * 4;
        self.pixels[index..index + 4].copy_from_slice(&color);
    }

    fn draw_text(&mut self, text: &str, x: i32, y: i32, scale: i32, color: Rgba) {
        let scale = scale.max(1);
        let mut cursor = x;
        for ch in text.chars() {
            if let Some(glyph) = glyph(ch) {
                for (row, bits) in glyph.iter().enumerate() {
                    for col in 0..5 {
                        if bits & (1 << (4 - col)) != 0 {
                            self.fill_rect(
                                cursor + col * scale,
                                y + row as i32 * scale,
                                scale,
                                scale,
                                color,
                            );
                        }
                    }
                }
            }
            cursor += 6 * scale;
        }
    }
}

fn text_width(text: &str, scale: i32) -> i32 {
    text.chars().count() as i32 * 6 * scale - scale
}

/// 5×7 bitmap glyphs, MSB = leftmost column.
fn glyph(ch: char) -> Option<[u8; 7]> {
    let upper = ch.to_ascii_uppercase();
    Some(match upper {
        '0' => [
            0b01110, 0b10001, 0b10011, 0b10101, 0b11001, 0b10001, 0b01110,
        ],
        '1' => [
            0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110,
        ],
        '2' => [
            0b01110, 0b10001, 0b00001, 0b00010, 0b00100, 0b01000, 0b11111,
        ],
        '3' => [
            0b11110, 0b00001, 0b00001, 0b01110, 0b00001, 0b00001, 0b11110,
        ],
        '4' => [
            0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010,
        ],
        '5' => [
            0b11111, 0b10000, 0b10000, 0b11110, 0b00001, 0b00001, 0b11110,
        ],
        '6' => [
            0b01110, 0b10000, 0b10000, 0b11110, 0b10001, 0b10001, 0b01110,
        ],
        '7' => [
            0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b01000, 0b01000,
        ],
        '8' => [
            0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110,
        ],
        '9' => [
            0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00001, 0b01110,
        ],
        'A' => [
            0b01110, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001,
        ],
        'C' => [
            0b01110, 0b10001, 0b10000, 0b10000, 0b10000, 0b10001, 0b01110,
        ],
        'D' => [
            0b11110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b11110,
        ],
        'E' => [
            0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b11111,
        ],
        'F' => [
            0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b10000,
        ],
        'G' => [
            0b01110, 0b10001, 0b10000, 0b10111, 0b10001, 0b10001, 0b01111,
        ],
        'H' => [
            0b10001, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001,
        ],
        'I' => [
            0b11111, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b11111,
        ],
        'L' => [
            0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b11111,
        ],
        'M' => [
            0b10001, 0b11011, 0b10101, 0b10101, 0b10001, 0b10001, 0b10001,
        ],
        'N' => [
            0b10001, 0b11001, 0b10101, 0b10011, 0b10001, 0b10001, 0b10001,
        ],
        'O' => [
            0b01110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110,
        ],
        'P' => [
            0b11110, 0b10001, 0b10001, 0b11110, 0b10000, 0b10000, 0b10000,
        ],
        'R' => [
            0b11110, 0b10001, 0b10001, 0b11110, 0b10100, 0b10010, 0b10001,
        ],
        'S' => [
            0b01111, 0b10000, 0b10000, 0b01110, 0b00001, 0b00001, 0b11110,
        ],
        'T' => [
            0b11111, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100,
        ],
        'U' => [
            0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110,
        ],
        'V' => [
            0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01010, 0b00100,
        ],
        'W' => [
            0b10001, 0b10001, 0b10001, 0b10101, 0b10101, 0b11011, 0b10001,
        ],
        'Y' => [
            0b10001, 0b10001, 0b01010, 0b00100, 0b00100, 0b00100, 0b00100,
        ],
        '+' => [
            0b00000, 0b00100, 0b00100, 0b11111, 0b00100, 0b00100, 0b00000,
        ],
        '-' => [
            0b00000, 0b00000, 0b00000, 0b11111, 0b00000, 0b00000, 0b00000,
        ],
        ':' => [
            0b00000, 0b00100, 0b00100, 0b00000, 0b00100, 0b00100, 0b00000,
        ],
        '.' => [
            0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b00110, 0b00110,
        ],
        '/' => [
            0b00001, 0b00010, 0b00010, 0b00100, 0b01000, 0b01000, 0b10000,
        ],
        ' ' => [0; 7],
        _ => return None,
    })
}

fn beep_envelope(seconds: f32) -> f32 {
    let within = seconds.fract();
    if within >= BEEP_DURATION_S {
        return 0.0;
    }
    let fade = 0.01;
    let attack = (within / fade).min(1.0);
    let release = ((BEEP_DURATION_S - within) / fade).min(1.0);
    attack.min(release).clamp(0.0, 1.0)
}

/// Stereo 1 kHz tone with a 100 ms beep per second, for sync tests.
pub struct TestTone {
    sample_rate: u32,
    sample_index: u64,
    phase: f32,
}

impl TestTone {
    pub fn new(sample_rate: u32) -> Self {
        Self {
            sample_rate: sample_rate.max(8_000),
            sample_index: 0,
            phase: 0.0,
        }
    }

    pub fn reset(&mut self) {
        self.sample_index = 0;
        self.phase = 0.0;
    }

    /// Fill interleaved stereo samples. Returns the number of frames written.
    pub fn fill_stereo(&mut self, out: &mut [f32]) -> usize {
        let frames = out.len() / 2;
        let step = std::f32::consts::TAU * TONE_HZ / self.sample_rate as f32;
        for frame in 0..frames {
            let t = (self.sample_index + frame as u64) as f32 / self.sample_rate as f32;
            let sample = self.phase.sin() * TONE_AMPLITUDE * beep_envelope(t);
            out[frame * 2] = sample;
            out[frame * 2 + 1] = sample;
            self.phase += step;
            if self.phase >= std::f32::consts::TAU {
                self.phase -= std::f32::consts::TAU;
            }
        }
        self.sample_index += frames as u64;
        frames
    }

    pub fn sample_index(&self) -> u64 {
        self.sample_index
    }
}

/// Peak absolute level in a block, for simple meters and tests.
pub fn peak_level(samples: &[f32]) -> f32 {
    samples
        .iter()
        .fold(0.0f32, |peak, sample| peak.max(sample.abs()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fnv1a(bytes: &[u8]) -> u64 {
        let mut hash = 0xcbf29ce484222325u64;
        for byte in bytes {
            hash ^= *byte as u64;
            hash = hash.wrapping_mul(0x100000001b3);
        }
        hash
    }

    #[test]
    fn frame_has_expected_size_and_is_not_empty() {
        let mut pattern = TestPattern::new(160, 90);
        let frame = pattern.render(Duration::from_millis(250));
        assert_eq!(frame.len(), 160 * 90 * 4);
        assert!(frame.iter().any(|b| *b != 0));
        assert_eq!(pattern.width(), 160);
        assert_eq!(pattern.height(), 90);
    }

    #[test]
    fn same_timestamp_renders_identically() {
        let mut a = TestPattern::new(320, 180);
        let mut b = TestPattern::new(320, 180);
        let ha = fnv1a(a.render(Duration::from_millis(1_234)));
        let hb = fnv1a(b.render(Duration::from_millis(1_234)));
        assert_eq!(ha, hb);
    }

    #[test]
    fn moving_box_changes_between_times() {
        let mut pattern = TestPattern::new(320, 180);
        let h1 = fnv1a(pattern.render(Duration::from_millis(100)));
        let h2 = fnv1a(pattern.render(Duration::from_millis(2_500)));
        assert_ne!(h1, h2);
    }

    #[test]
    fn tiny_pattern_does_not_panic() {
        let mut pattern = TestPattern::new(2, 2);
        assert_eq!(pattern.render(Duration::from_secs(1)).len(), 16);
    }

    #[test]
    fn tone_beeps_once_per_second_at_minus_eighteen_dbfs() {
        let mut tone = TestTone::new(48_000);
        let mut beep = vec![0.0f32; 48_000 / 10 * 2];
        let frames = tone.fill_stereo(&mut beep);
        assert_eq!(frames, 4_800);
        let peak = peak_level(&beep);
        assert!(peak > 0.11 && peak <= 0.126, "peak={peak}");

        let mut silence = vec![0.0f32; 48_000 / 10 * 2];
        tone.fill_stereo(&mut silence);
        assert_eq!(peak_level(&silence), 0.0);
    }

    #[test]
    fn tone_frequency_is_approximately_one_khz() {
        let mut tone = TestTone::new(48_000);
        let mut samples = vec![0.0f32; 4_800 * 2];
        tone.fill_stereo(&mut samples);
        let mono: Vec<f32> = samples
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| pair[0])
            .collect();
        let crossings = mono
            .windows(2)
            .filter(|window| window[0] <= 0.0 && window[1] > 0.0)
            .count();
        assert!((95..=105).contains(&crossings), "crossings={crossings}");
    }

    #[test]
    fn envelope_fades_in_and_out() {
        assert_eq!(beep_envelope(1.0), 0.0);
        assert_eq!(beep_envelope(1.2), 0.0);
        assert!(beep_envelope(1.005) > 0.0);
        assert!(beep_envelope(1.098) < 0.5);
    }
}

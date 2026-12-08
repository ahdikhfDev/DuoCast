//! Session statistics and bandwidth maths.
//!
//! The UI must be able to explain *why* a stream is degrading. These helpers keep
//! formatting and threshold rules out of the drawing code.

use serde::{Deserialize, Serialize};
use std::time::Duration;

pub const DROP_WARNING_PCT: f32 = 1.0;
pub const BANDWIDTH_WARN_RATIO: f32 = 0.8;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SessionStats {
    pub fps: f32,
    pub target_fps: f32,
    pub rtt_ms: f32,
    pub bitrate_kbps: u32,
    pub dropped_frames: u64,
    pub frames_received: u64,
    pub bytes_sent: u64,
    pub cpu_pct: f32,
    pub gpu_pct: f32,
    pub audio_xruns: u64,
    pub uptime: Duration,
}

impl SessionStats {
    pub fn drop_pct(&self) -> f32 {
        let total = self.frames_received + self.dropped_frames;
        if total == 0 {
            0.0
        } else {
            self.dropped_frames as f32 / total as f32 * 100.0
        }
    }

    pub fn drop_is_healthy(&self) -> bool {
        self.drop_pct() < DROP_WARNING_PCT
    }

    pub fn fps_is_on_target(&self) -> bool {
        self.target_fps <= 0.0 || self.fps >= self.target_fps * 0.95
    }
}

/// Total upload requirement, in kbps, for the user's selected outputs.
pub fn total_upload_kbps(bitrate_kbps: u32, outputs: usize) -> u32 {
    bitrate_kbps.saturating_mul(outputs as u32)
}

/// Warn when the selected outputs would consume more than 80% of measured upload.
pub fn bandwidth_warning(total_kbps: u32, measured_upload_kbps: Option<u32>) -> Option<String> {
    let measured = measured_upload_kbps?;
    if measured == 0 {
        return None;
    }
    let ratio = total_kbps as f32 / measured as f32;
    if ratio > BANDWIDTH_WARN_RATIO {
        Some(format!(
            "Total {} melebihi {}% dari upload terukur ({}). Turunkan bitrate atau kurangi tujuan.",
            format_kbps(total_kbps),
            (BANDWIDTH_WARN_RATIO * 100.0) as u32,
            format_kbps(measured)
        ))
    } else {
        None
    }
}

pub fn format_kbps(kbps: u32) -> String {
    if kbps >= 1_000 {
        let mbps = kbps as f32 / 1_000.0;
        format!("{mbps:.1} Mbps")
    } else {
        format!("{kbps} kbps")
    }
}

pub fn format_duration(duration: Duration) -> String {
    let total = duration.as_secs();
    let hours = total / 3600;
    let minutes = (total % 3600) / 60;
    let seconds = total % 60;
    if hours > 0 {
        format!("{hours:02}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes:02}:{seconds:02}")
    }
}

pub fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drop_percentage_handles_empty_session() {
        let stats = SessionStats::default();
        assert_eq!(stats.drop_pct(), 0.0);
        assert!(stats.drop_is_healthy());
        assert!(stats.fps_is_on_target());
    }

    #[test]
    fn drop_percentage_is_computed_from_received_and_dropped() {
        let stats = SessionStats {
            dropped_frames: 2,
            frames_received: 198,
            ..Default::default()
        };
        assert!((stats.drop_pct() - 1.0).abs() < 0.001);
        assert!(!stats.drop_is_healthy());
    }

    #[test]
    fn bitrate_totals_three_outputs() {
        assert_eq!(total_upload_kbps(6_000, 3), 18_000);
        assert_eq!(total_upload_kbps(12_000, 3), 36_000);
        assert_eq!(total_upload_kbps(6_000, 0), 0);
    }

    #[test]
    fn bandwidth_warning_triggers_above_eighty_percent() {
        assert!(bandwidth_warning(18_000, Some(30_000)).is_none());
        let warning = bandwidth_warning(18_000, Some(20_000)).expect("warning");
        assert!(warning.contains("18.0 Mbps"));
        assert!(warning.contains("20.0 Mbps"));
        assert!(bandwidth_warning(18_000, None).is_none());
    }

    #[test]
    fn human_formats_are_stable() {
        assert_eq!(format_kbps(6_000), "6.0 Mbps");
        assert_eq!(format_kbps(1_500), "1.5 Mbps");
        assert_eq!(format_kbps(900), "900 kbps");
        assert_eq!(format_duration(Duration::from_secs(3_725)), "01:02:05");
        assert_eq!(format_duration(Duration::from_secs(65)), "01:05");
        assert_eq!(format_bytes(1_536), "1.5 KB");
    }
}

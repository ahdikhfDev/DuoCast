//! Command line surface for the desktop binary.

use clap::{Parser, ValueEnum};
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum ModeArg {
    Host,
    Agent,
}

#[derive(Debug, Parser)]
#[command(
    name = "duocast",
    version,
    about = "DuoCast — dua layar, satu studio.",
    long_about = "Capture, compose and stream two computers from one desktop app. \
This build is the Phase 1 foundation: native UI, test pattern, protocol, crypto and local storage."
)]
pub struct Cli {
    /// Start directly in Host or Agent mode (default: role picker).
    #[arg(long, value_enum)]
    pub mode: Option<ModeArg>,

    /// Pre-fill a six-digit pairing code (Agent).
    #[arg(long)]
    pub code: Option<String>,

    /// Use the deterministic test pattern instead of screen capture.
    #[arg(long)]
    pub test_pattern: bool,

    /// Run startup checks without opening a window (test/CI only).
    #[arg(long)]
    pub no_ui: bool,

    /// Print a redacted diagnostics report and exit.
    #[arg(long)]
    pub diagnostics: bool,

    /// Allow Host and Agent on the same machine for testing.
    #[arg(long)]
    pub dev_instance: bool,

    /// Override the application data directory (tests/support).
    #[arg(long)]
    pub data_dir: Option<PathBuf>,

    /// Export a redacted diagnostics report to a file (implies --diagnostics).
    #[arg(long, value_name = "FILE")]
    pub export: Option<PathBuf>,

    /// Development helper: save the rendered window as PNG, then exit.
    #[arg(long, value_name = "PNG", hide = true)]
    pub screenshot: Option<PathBuf>,

    /// Development helper: frames to render before the screenshot.
    #[arg(long, value_name = "N", hide = true, default_value_t = 40)]
    pub screenshot_frames: u64,

    /// Development helper: open the settings dialog on launch.
    #[arg(long, hide = true)]
    pub open_settings: bool,

    /// Development helper: open the diagnostics dialog on launch.
    #[arg(long, hide = true)]
    pub open_diagnostics: bool,

    /// Phase 2 acceptance check: capture the primary monitor for a few seconds.
    #[arg(long)]
    pub capture_test: bool,

    /// Save a captured frame to a PNG while running --capture-test.
    #[arg(long, value_name = "PNG")]
    pub capture_save: Option<PathBuf>,

    /// Development helper: prove WGC → D3D11 shared texture → wgpu compositor.
    #[arg(long, hide = true)]
    pub shared_capture_test: bool,

    /// Save the composited shared-capture frame to a PNG.
    #[arg(long, value_name = "PNG", hide = true)]
    pub shared_capture_save: Option<PathBuf>,

    /// Development helper: pair Host + Agent over QUIC on loopback.
    #[arg(long, hide = true)]
    pub transport_test: bool,

    /// Development helper: browse mDNS for DuoCast Hosts for ~2 seconds.
    #[arg(long, hide = true)]
    pub discover_test: bool,

    /// Phase 5 mixer check: mix deterministic tones and report peak/RMS.
    #[arg(long)]
    pub audio_mix_test: bool,

    /// Save the mixed test tones to a 16-bit WAV.
    #[arg(long, value_name = "WAV")]
    pub audio_mix_save: Option<PathBuf>,

    /// Phase 5 capture check: record mic + system PCM, mix, report levels.
    #[arg(long)]
    pub audio_capture_test: bool,

    /// Seconds to record for --audio-capture-test.
    #[arg(long, value_name = "SECS", default_value_t = 2.0)]
    pub audio_capture_seconds: f32,

    /// Save the mixed mic + system capture to a 16-bit WAV.
    #[arg(long, value_name = "WAV")]
    pub audio_capture_save: Option<PathBuf>,

    /// Phase 5 Opus check: encode/decode one second of tone at 48 kHz stereo.
    #[arg(long)]
    pub audio_opus_test: bool,

    /// Save the decoded Opus tone to a 16-bit WAV.
    #[arg(long, value_name = "WAV")]
    pub audio_opus_save: Option<PathBuf>,

    /// Phase 5 link check: Opus over QUIC datagrams + jitter buffer.
    #[arg(long)]
    pub audio_link_test: bool,

    /// Save the decoded linked audio to a 16-bit WAV.
    #[arg(long, value_name = "WAV")]
    pub audio_link_save: Option<PathBuf>,

    /// Phase 5 check: restart audio capture while video keeps running.
    #[arg(long)]
    pub audio_restart_test: bool,

    /// Phase 6 check: hardware H.264 encode + FLV mux via FFmpeg.
    #[arg(long)]
    pub output_test: bool,

    /// Output file for --output-test.
    #[arg(long, value_name = "FLV", default_value = "./tmp/output-test.flv")]
    pub output_test_save: PathBuf,

    /// Phase 6 check: composed program + mixed audio + two-output fan-out.
    #[arg(long)]
    pub program_test: bool,

    /// Primary recording for --program-test.
    #[arg(long, value_name = "FLV", default_value = "./tmp/program-test.flv")]
    pub program_test_save: PathBuf,

    /// Second fan-out file for --program-test. Pass an empty value to disable.
    #[arg(
        long,
        value_name = "FLV",
        default_value = "./tmp/program-test-fanout.flv"
    )]
    pub program_test_fanout: PathBuf,

    /// Additional fan-out files for --program-test (repeatable).
    #[arg(long, value_name = "FLV")]
    pub program_test_extra: Vec<PathBuf>,

    /// Seconds to encode for --program-test.
    #[arg(long, value_name = "SECS", default_value_t = 2.0)]
    pub program_test_seconds: f64,

    /// Phase 6 check: publish over real RTMP to a local FFmpeg listener.
    #[arg(long)]
    pub rtmp_test: bool,

    /// Received file for --rtmp-test.
    #[arg(long, value_name = "FLV", default_value = "./tmp/rtmp-test.flv")]
    pub rtmp_test_save: PathBuf,

    /// Local recording written by the same encode during --rtmp-test.
    #[arg(long, value_name = "MKV", default_value = "./tmp/rtmp-test-record.mkv")]
    pub rtmp_test_record: PathBuf,

    /// Loopback RTMP port for --rtmp-test.
    #[arg(long, value_name = "PORT", default_value_t = 19350)]
    pub rtmp_test_port: u16,

    /// Seconds to publish for --rtmp-test.
    #[arg(long, value_name = "SECS", default_value_t = 2.0)]
    pub rtmp_test_seconds: f64,

    /// Phase 6 check: one encode to three loopback RTMP listeners.
    #[arg(long)]
    pub rtmp_fanout_test: bool,

    /// Directory for files received by --rtmp-fanout-test.
    #[arg(long, value_name = "DIR", default_value = "./tmp/rtmp-fanout")]
    pub rtmp_fanout_dir: PathBuf,

    /// Seconds to publish for --rtmp-fanout-test.
    #[arg(long, value_name = "SECS", default_value_t = 2.0)]
    pub rtmp_fanout_seconds: f64,

    /// Phase 6 check: a broken recording slave must not stop the healthy output.
    #[arg(long)]
    pub output_fail_test: bool,

    /// Phase 6 check: a late RTMP listener is recovered without restarting the
    /// healthy output.
    #[arg(long)]
    pub recovery_test: bool,

    /// Test TCP reachability of an RTMP URL without publishing.
    #[arg(long, value_name = "URL")]
    pub connection_test: Option<String>,

    /// Self-test: local listener reachable plus a closed port rejected.
    #[arg(long)]
    pub connection_self_test: bool,

    /// Development helper: start screen capture on launch (used for UI screenshots).
    #[arg(long, hide = true)]
    pub auto_capture: bool,

    /// Development helper: start Host pairing on launch.
    #[arg(long, hide = true)]
    pub host_pairing: bool,

    /// Development helper: approve pairing requests automatically.
    #[arg(long, hide = true)]
    pub auto_approve: bool,

    /// Development helper: connect the Agent to this Host address on launch.
    #[arg(long, value_name = "ADDR", hide = true)]
    pub join_host: Option<String>,

    /// Development helper: start mDNS discovery on launch.
    #[arg(long, hide = true)]
    pub discover: bool,

    /// Development helper: connect to the first discovered Host automatically.
    #[arg(long, hide = true)]
    pub auto_join: bool,

    /// Development helper: start Go Live with local recording on launch.
    #[arg(long, hide = true)]
    pub auto_live: bool,
}

impl Cli {
    pub fn instance_name(&self) -> String {
        let mode = match self.mode {
            Some(ModeArg::Host) => "host",
            Some(ModeArg::Agent) => "agent",
            None => "default",
        };
        if self.dev_instance {
            format!("{mode}-dev")
        } else {
            mode.to_owned()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_phase_one_flags() {
        let cli = Cli::try_parse_from([
            "duocast",
            "--mode",
            "agent",
            "--code",
            "123456",
            "--no-ui",
            "--dev-instance",
        ])
        .unwrap();
        assert_eq!(cli.mode, Some(ModeArg::Agent));
        assert_eq!(cli.code.as_deref(), Some("123456"));
        assert!(cli.no_ui);
        assert_eq!(cli.instance_name(), "agent-dev");
        assert!(cli.screenshot.is_none());
    }

    #[test]
    fn defaults_to_role_picker() {
        let cli = Cli::try_parse_from(["duocast"]).unwrap();
        assert!(cli.mode.is_none());
        assert_eq!(cli.instance_name(), "default");
    }

    #[test]
    fn rejects_unknown_mode() {
        assert!(Cli::try_parse_from(["duocast", "--mode", "relay"]).is_err());
    }
}

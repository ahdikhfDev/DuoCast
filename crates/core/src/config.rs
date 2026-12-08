//! Non-secret application configuration.
//!
//! Anything that can authenticate a stream or a relay belongs in the OS keychain,
//! never in this file. Loading is defensive: a damaged file is preserved next to
//! the original, defaults are used, and the UI receives a warning instead of a
//! crash.

use serde::{Deserialize, Serialize};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use crate::paths::AppPaths;

pub const CONFIG_VERSION: u32 = 1;
pub const MAX_OUTPUTS: usize = 3;
pub const MIN_UI_SCALE: f32 = 0.9;
pub const MAX_UI_SCALE: f32 = 1.3;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub version: u32,
    pub general: GeneralConfig,
    pub network: NetworkConfig,
    pub canvas: CanvasConfig,
    pub encoder: EncoderConfig,
    pub audio: AudioConfig,
    pub recording: RecordingConfig,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GeneralConfig {
    pub language: String,
    pub ui_scale: f32,
    pub reduced_motion: bool,
    pub start_minimized: bool,
    pub save_recovery_snapshot: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NetworkConfig {
    pub relay_url: String,
    pub lan_port: u16,
    pub prefer_lan: bool,
    pub max_outputs: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CanvasConfig {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    /// Upload bitrate for a single RTMP output, in kbps.
    pub bitrate_kbps: u32,
    pub keyframe_seconds: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct EncoderConfig {
    /// `auto` or one of `nvenc`, `amf`, `qsv`, `videotoolbox`, `openh264`.
    pub preference: String,
    pub profile: String,
    pub rate_control: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AudioConfig {
    pub mic_gain_db: f32,
    pub pc_gain_db: f32,
    pub laptop_gain_db: f32,
    pub master_limiter: bool,
    pub mic_muted: bool,
    pub pc_muted: bool,
    pub laptop_muted: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RecordingConfig {
    pub format: RecordingFormat,
    /// Empty means "use the platform Videos/DuoCast folder".
    pub directory: Option<PathBuf>,
    pub enabled: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RecordingFormat {
    Mkv,
    Mp4,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            version: CONFIG_VERSION,
            general: GeneralConfig::default(),
            network: NetworkConfig::default(),
            canvas: CanvasConfig::default(),
            encoder: EncoderConfig::default(),
            audio: AudioConfig::default(),
            recording: RecordingConfig::default(),
        }
    }
}

impl Default for GeneralConfig {
    fn default() -> Self {
        Self {
            language: "id".to_owned(),
            ui_scale: 1.0,
            reduced_motion: false,
            start_minimized: false,
            save_recovery_snapshot: true,
        }
    }
}

impl Default for NetworkConfig {
    fn default() -> Self {
        Self {
            relay_url: "https://relay.duocast.example".to_owned(),
            lan_port: 47800,
            prefer_lan: true,
            max_outputs: MAX_OUTPUTS,
        }
    }
}

impl Default for CanvasConfig {
    fn default() -> Self {
        Self {
            width: 1920,
            height: 1080,
            fps: 60,
            bitrate_kbps: 6000,
            keyframe_seconds: 2,
        }
    }
}

impl Default for EncoderConfig {
    fn default() -> Self {
        Self {
            preference: "auto".to_owned(),
            profile: "high".to_owned(),
            rate_control: "cbr".to_owned(),
        }
    }
}

impl Default for AudioConfig {
    fn default() -> Self {
        Self {
            mic_gain_db: 0.0,
            pc_gain_db: -6.0,
            laptop_gain_db: -6.0,
            master_limiter: true,
            mic_muted: false,
            pc_muted: false,
            laptop_muted: false,
        }
    }
}

impl Default for RecordingConfig {
    fn default() -> Self {
        Self {
            format: RecordingFormat::Mkv,
            directory: None,
            enabled: false,
        }
    }
}

/// Result of a defensive config load. `warning` is shown once in the UI.
#[derive(Debug, Clone)]
pub struct LoadOutcome {
    pub config: Config,
    pub warning: Option<String>,
    pub backup_path: Option<PathBuf>,
}

impl Config {
    pub fn load(path: &Path) -> LoadOutcome {
        let raw = match fs::read_to_string(path) {
            Ok(raw) => raw,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                return LoadOutcome {
                    config: Self::default(),
                    warning: None,
                    backup_path: None,
                };
            }
            Err(err) => {
                return LoadOutcome {
                    config: Self::default(),
                    warning: Some(format!(
                        "Pengaturan tidak bisa dibaca ({err}). Memakai nilai default."
                    )),
                    backup_path: None,
                };
            }
        };

        match toml::from_str::<Config>(&raw) {
            Ok(mut config) => {
                let repairs = config.sanitize();
                LoadOutcome {
                    config,
                    warning: (!repairs.is_empty()).then(|| {
                        format!(
                            "Beberapa nilai pengaturan disesuaikan: {}.",
                            repairs.join("; ")
                        )
                    }),
                    backup_path: None,
                }
            }
            Err(err) => {
                let backup = backup_invalid(path);
                LoadOutcome {
                    config: Self::default(),
                    warning: Some(format!(
                        "File pengaturan rusak ({err}). Default dipakai{}.",
                        backup
                            .as_ref()
                            .map(|p| format!("; salinan disimpan di {}", p.display()))
                            .unwrap_or_default()
                    )),
                    backup_path: backup,
                }
            }
        }
    }

    pub fn load_or_default(paths: &AppPaths) -> LoadOutcome {
        Self::load(&paths.config_file())
    }

    /// Returns a list of repairs applied. Keeps invalid values from reaching the
    /// pipeline while preserving the user's valid settings.
    pub fn sanitize(&mut self) -> Vec<String> {
        let mut repairs = Vec::new();

        if self.version > CONFIG_VERSION {
            repairs.push(format!("versi {} tidak dikenal", self.version));
            self.version = CONFIG_VERSION;
        }

        if !(MIN_UI_SCALE..=MAX_UI_SCALE).contains(&self.general.ui_scale) {
            repairs.push("skala UI di luar 0.9–1.3".to_owned());
            self.general.ui_scale = self.general.ui_scale.clamp(MIN_UI_SCALE, MAX_UI_SCALE);
        }

        if self.general.language != "id" && self.general.language != "en" {
            repairs.push("bahasa tidak didukung".to_owned());
            self.general.language = "id".to_owned();
        }

        if !matches!(
            (self.canvas.width, self.canvas.height),
            (1920, 1080) | (1280, 720)
        ) {
            repairs.push("resolusi kanvas tidak didukung".to_owned());
            (self.canvas.width, self.canvas.height) = (1920, 1080);
        }

        if !matches!(self.canvas.fps, 30 | 60) {
            repairs.push("FPS harus 30 atau 60".to_owned());
            self.canvas.fps = 60;
        }

        if !(1_500..=12_000).contains(&self.canvas.bitrate_kbps) {
            repairs.push("bitrate di luar 1500–12000 kbps".to_owned());
            self.canvas.bitrate_kbps = self.canvas.bitrate_kbps.clamp(1_500, 12_000);
        }

        if !(1..=4).contains(&self.canvas.keyframe_seconds) {
            repairs.push("interval keyframe di luar 1–4 detik".to_owned());
            self.canvas.keyframe_seconds = self.canvas.keyframe_seconds.clamp(1, 4);
        }

        if self.network.lan_port == 0 {
            repairs.push("port LAN tidak valid".to_owned());
            self.network.lan_port = 47800;
        }

        if self.network.max_outputs == 0 || self.network.max_outputs > MAX_OUTPUTS {
            repairs.push("jumlah output dibatasi 1–3".to_owned());
            self.network.max_outputs = self.network.max_outputs.clamp(1, MAX_OUTPUTS);
        }

        if !self.network.relay_url.starts_with("https://") {
            repairs.push("relay harus memakai HTTPS".to_owned());
            self.network.relay_url = "https://relay.duocast.example".to_owned();
        }

        let encoders = ["auto", "nvenc", "amf", "qsv", "videotoolbox", "openh264"];
        if !encoders.contains(&self.encoder.preference.as_str()) {
            repairs.push("encoder tidak dikenal".to_owned());
            self.encoder.preference = "auto".to_owned();
        }

        for (label, gain) in [
            ("mic", &mut self.audio.mic_gain_db),
            ("audio PC", &mut self.audio.pc_gain_db),
            ("audio laptop", &mut self.audio.laptop_gain_db),
        ] {
            if !(-60.0..=12.0).contains(gain) {
                repairs.push(format!("gain {label} di luar -60..+12 dB"));
                *gain = gain.clamp(-60.0, 12.0);
            }
        }

        repairs
    }

    pub fn to_toml(&self) -> Result<String, toml::ser::Error> {
        toml::to_string_pretty(self)
    }

    /// Atomic save: write a sibling temp file, fsync, then rename over the target.
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        AppPaths::ensure_parent(path)?;
        let tmp = path.with_extension("toml.tmp");
        {
            let mut options = fs::OpenOptions::new();
            options.write(true).create(true).truncate(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            let mut file = options.open(&tmp)?;
            let text = self
                .to_toml()
                .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidData, err))?;
            file.write_all(text.as_bytes())?;
            file.sync_all()?;
        }
        fs::rename(&tmp, path)?;
        Ok(())
    }

    pub fn total_upload_kbps(&self, outputs: usize) -> u32 {
        self.canvas
            .bitrate_kbps
            .saturating_mul(outputs.min(MAX_OUTPUTS) as u32)
    }
}

fn backup_invalid(path: &Path) -> Option<PathBuf> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let backup = path.with_file_name(format!("config.invalid-{stamp}.toml"));
    fs::copy(path, &backup).ok().map(|_| backup)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_config_is_valid_and_contains_no_secrets() {
        let mut config = Config::default();
        assert!(config.sanitize().is_empty());
        let text = config.to_toml().unwrap();
        assert!(!text.contains("stream_key"));
        assert!(!text.contains("token"));
        assert_eq!(config.canvas.width, 1920);
        assert_eq!(config.canvas.fps, 60);
        assert_eq!(config.total_upload_kbps(3), 18_000);
    }

    #[test]
    fn invalid_values_are_clamped_and_reported() {
        let mut config = Config::default();
        config.general.ui_scale = 4.0;
        config.canvas.fps = 144;
        config.canvas.bitrate_kbps = 90_000;
        config.network.max_outputs = 9;
        config.audio.mic_gain_db = 60.0;
        let repairs = config.sanitize();
        assert_eq!(config.general.ui_scale, 1.3);
        assert_eq!(config.canvas.fps, 60);
        assert_eq!(config.canvas.bitrate_kbps, 12_000);
        assert_eq!(config.network.max_outputs, 3);
        assert_eq!(config.audio.mic_gain_db, 12.0);
        assert!(repairs.len() >= 5);
    }

    #[test]
    fn missing_file_returns_defaults_without_warning() {
        let dir = tempfile::tempdir().unwrap();
        let outcome = Config::load(&dir.path().join("nope.toml"));
        assert!(outcome.warning.is_none());
        assert_eq!(outcome.config, Config::default());
    }

    #[test]
    fn damaged_file_is_backed_up_and_defaults_are_used() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        fs::write(&path, "this is not = toml [[[").unwrap();
        let outcome = Config::load(&path);
        assert!(outcome.warning.is_some());
        let backup = outcome.backup_path.expect("backup file");
        assert!(backup.exists());
        assert_eq!(
            fs::read_to_string(backup).unwrap(),
            "this is not = toml [[["
        );
        assert_eq!(outcome.config, Config::default());
    }

    #[test]
    fn round_trip_save_and_load() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let mut config = Config::default();
        config.canvas.bitrate_kbps = 4_500;
        config.recording.format = RecordingFormat::Mp4;
        config.save(&path).unwrap();

        let outcome = Config::load(&path);
        assert!(outcome.warning.is_none());
        assert_eq!(outcome.config.canvas.bitrate_kbps, 4_500);
        assert_eq!(outcome.config.recording.format, RecordingFormat::Mp4);
    }

    #[test]
    fn relay_must_be_https() {
        let mut c = Config::default();
        c.network.relay_url = "http://insecure.example".into();
        let repairs = c.sanitize();
        assert!(repairs.iter().any(|r| r.contains("HTTPS")));
        assert!(c.network.relay_url.starts_with("https://"));
    }
}

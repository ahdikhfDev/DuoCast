//! H.264 output pipeline used by Phase 6.
//!
//! The first slice runs FFmpeg as a sidecar: raw RGBA frames go to stdin, FFmpeg
//! encodes with a hardware H.264 encoder and muxes FLV (file or RTMP URL). No
//! GPL x264 path is selected. A later phase can replace the sidecar with linked
//! LGPL FFmpeg or Media Foundation.

use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

/// Preferred hardware encoders, in order.
pub const ENCODER_CANDIDATES: [&str; 3] = ["h264_mf", "h264_qsv", "h264_nvenc"];
const MAX_LOG_LINES: usize = 200;

#[derive(Debug, thiserror::Error)]
pub enum OutputError {
    #[error("FFmpeg tidak ditemukan: {0}")]
    FfmpegNotFound(String),
    #[error("encoder H.264 hardware tidak tersedia (h264_mf/qsv/nvenc)")]
    NoHardwareEncoder,
    #[error("ffmpeg: {0}")]
    Ffmpeg(String),
    #[error("frame: {0}")]
    Frame(String),
    #[error("output sudah ditutup")]
    Closed,
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VideoSettings {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub bitrate_kbps: u32,
}

impl Default for VideoSettings {
    fn default() -> Self {
        Self {
            width: 1920,
            height: 1080,
            fps: 30,
            bitrate_kbps: 6_000,
        }
    }
}

impl VideoSettings {
    fn frame_bytes(&self) -> usize {
        self.width as usize * self.height as usize * 4
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OutputTarget {
    File(PathBuf),
    Rtmp(String),
}

/// A running FFmpeg publisher. Push RGBA frames, then call [`finish`].
pub struct Publisher {
    child: Child,
    stdin: Option<ChildStdin>,
    encoder: &'static str,
    settings: VideoSettings,
    logs: Arc<Mutex<VecDeque<String>>>,
    log_thread: Option<JoinHandle<()>>,
}

impl Publisher {
    pub fn start(settings: VideoSettings, target: OutputTarget) -> Result<Self, OutputError> {
        let ffmpeg = ffmpeg_path();
        let encoders = list_encoders(&ffmpeg)?;
        let encoder = choose_encoder(&encoders).ok_or(OutputError::NoHardwareEncoder)?;
        let target_arg = match &target {
            OutputTarget::File(path) => {
                if let Some(parent) = path.parent()
                    && !parent.as_os_str().is_empty()
                {
                    std::fs::create_dir_all(parent)?;
                }
                path.to_string_lossy().into_owned()
            }
            OutputTarget::Rtmp(url) => url.clone(),
        };
        let size = format!("{}x{}", settings.width, settings.height);
        let fps = settings.fps.to_string();
        let bitrate = format!("{}k", settings.bitrate_kbps);
        let gop = (settings.fps * 2).to_string();
        let mut child = Command::new(&ffmpeg)
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-y",
                "-f",
                "rawvideo",
                "-pixel_format",
                "rgba",
                "-video_size",
                &size,
                "-framerate",
                &fps,
                "-i",
                "pipe:0",
                "-an",
                "-c:v",
                encoder,
                "-b:v",
                &bitrate,
                "-pix_fmt",
                "yuv420p",
                "-g",
                &gop,
                "-f",
                "flv",
                &target_arg,
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| {
                if error.kind() == std::io::ErrorKind::NotFound {
                    OutputError::FfmpegNotFound(ffmpeg.display().to_string())
                } else {
                    OutputError::Io(error)
                }
            })?;
        let stdin = child.stdin.take();
        let logs = Arc::new(Mutex::new(VecDeque::new()));
        let log_thread = child.stderr.take().map(|stderr| {
            let logs = Arc::clone(&logs);
            std::thread::spawn(move || {
                for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                    let mut logs = logs.lock().unwrap_or_else(|poison| poison.into_inner());
                    if logs.len() >= MAX_LOG_LINES {
                        logs.pop_front();
                    }
                    logs.push_back(line);
                }
            })
        });
        tracing::info!(encoder, target = %target_arg, "output pipeline started");
        Ok(Self {
            child,
            stdin,
            encoder,
            settings,
            logs,
            log_thread,
        })
    }

    pub fn encoder(&self) -> &'static str {
        self.encoder
    }

    pub fn settings(&self) -> &VideoSettings {
        &self.settings
    }

    /// Write one tightly packed RGBA frame.
    pub fn push_frame(&mut self, rgba: &[u8]) -> Result<(), OutputError> {
        if rgba.len() != self.settings.frame_bytes() {
            return Err(OutputError::Frame(format!(
                "butuh {} byte, dapat {}",
                self.settings.frame_bytes(),
                rgba.len()
            )));
        }
        let stdin = self.stdin.as_mut().ok_or(OutputError::Closed)?;
        stdin.write_all(rgba)?;
        Ok(())
    }

    pub fn logs_tail(&self) -> String {
        self.logs
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .iter()
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Close stdin, wait for FFmpeg and fail if it exited non-zero.
    pub fn finish(mut self) -> Result<(), OutputError> {
        self.stdin.take();
        let status = self.child.wait()?;
        if let Some(thread) = self.log_thread.take() {
            let _ = thread.join();
        }
        if !status.success() {
            let logs = self.logs_tail();
            return Err(OutputError::Ffmpeg(if logs.is_empty() {
                format!("ffmpeg keluar dengan {status}")
            } else {
                logs
            }));
        }
        tracing::info!(encoder = self.encoder, "output pipeline finished");
        Ok(())
    }
}

impl Drop for Publisher {
    fn drop(&mut self) {
        self.stdin.take();
        let _ = self.child.kill();
        let _ = self.child.wait();
        if let Some(thread) = self.log_thread.take() {
            let _ = thread.join();
        }
    }
}

fn ffmpeg_path() -> PathBuf {
    std::env::var_os("DUOCAST_FFMPEG")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("ffmpeg"))
}

fn list_encoders(ffmpeg: &Path) -> Result<String, OutputError> {
    let output = Command::new(ffmpeg)
        .args(["-hide_banner", "-encoders"])
        .output()
        .map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                OutputError::FfmpegNotFound(ffmpeg.display().to_string())
            } else {
                OutputError::Io(error)
            }
        })?;
    let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
    text.push_str(&String::from_utf8_lossy(&output.stderr));
    Ok(text)
}

fn choose_encoder(list: &str) -> Option<&'static str> {
    ENCODER_CANDIDATES
        .into_iter()
        .find(|candidate| list.contains(candidate))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefers_the_first_available_hardware_encoder() {
        let list = " V....D h264_nvenc ...\n V....D h264_qsv ...\n V....D h264_mf ...";
        assert_eq!(choose_encoder(list), Some("h264_mf"));
        assert_eq!(choose_encoder("h264_qsv h264_nvenc"), Some("h264_qsv"));
        assert_eq!(choose_encoder("h264_nvenc"), Some("h264_nvenc"));
    }

    #[test]
    fn refuses_software_only_encoders() {
        let list = " V..... libx264 ...\n V..... mpeg4 ...";
        assert_eq!(choose_encoder(list), None);
    }
}

//! H.264 output pipeline used by Phase 6.
//!
//! The first slice runs FFmpeg as a sidecar: raw RGBA frames go to stdin, FFmpeg
//! encodes with a hardware H.264 encoder and muxes FLV (file or RTMP URL). No
//! GPL x264 path is selected. A later phase can replace the sidecar with linked
//! LGPL FFmpeg or Media Foundation.

use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Write};
use std::net::{Shutdown, TcpListener, TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

mod broadcast;
mod flv;
pub mod live;

pub use live::{
    LiveEndpoint, LiveError, LiveOutputKind, LiveSession, LiveStatus, OutputStatus, SubmitResult,
    rtmp_url_with_key,
};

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
pub struct AudioSettings {
    pub sample_rate: u32,
    pub channels: u16,
    pub bitrate_kbps: u32,
}

impl Default for AudioSettings {
    fn default() -> Self {
        Self {
            sample_rate: 48_000,
            channels: 2,
            bitrate_kbps: 160,
        }
    }
}

/// Result of a non-publishing connectivity check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EndpointTest {
    pub url: String,
    pub address: String,
    pub secure: bool,
    pub latency_ms: u128,
}

/// Resolve and open a TCP connection to an RTMP/RTMPS ingest. This deliberately
/// stops before the RTMP handshake, so it never publishes and never proves a
/// stream key.
pub fn test_rtmp_endpoint(url: &str, timeout: Duration) -> Result<EndpointTest, String> {
    let (host, port, secure) = rtmp_host_port(url)?;
    let addrs = (host.as_str(), port)
        .to_socket_addrs()
        .map_err(|error| format!("DNS gagal untuk {host}: {error}"))?;
    let started = Instant::now();
    let mut last_error = String::from("tidak ada alamat dari DNS");
    for address in addrs {
        match TcpStream::connect_timeout(&address, timeout) {
            Ok(stream) => {
                let _ = stream.set_nodelay(true);
                return Ok(EndpointTest {
                    url: url.to_owned(),
                    address: address.to_string(),
                    secure,
                    latency_ms: started.elapsed().as_millis(),
                });
            }
            Err(error) => last_error = format!("{address}: {error}"),
        }
    }
    Err(format!("tidak bisa terhubung: {last_error}"))
}

/// Parse `rtmp://host[:port]`, `rtmps://host[:port]`, IPv6 in brackets and
/// userinfo. TLS is not negotiated here; `secure` only reflects the scheme.
fn rtmp_host_port(url: &str) -> Result<(String, u16, bool), String> {
    let trimmed = url.trim();
    let (rest, secure, default_port) = if let Some(rest) = trimmed.strip_prefix("rtmp://") {
        (rest, false, 1935)
    } else if let Some(rest) = trimmed.strip_prefix("rtmps://") {
        (rest, true, 443)
    } else {
        return Err("URL harus diawali rtmp:// atau rtmps://".into());
    };
    let authority = rest
        .split(['/', '?'])
        .next()
        .unwrap_or(rest)
        .rsplit('@')
        .next()
        .unwrap_or(rest);
    if authority.is_empty() {
        return Err("host kosong".into());
    }
    if let Some(inner) = authority.strip_prefix('[') {
        let end = inner.find(']').ok_or("alamat IPv6 tidak lengkap")?;
        let host = &inner[..end];
        let port_part = &inner[end + 1..];
        let port = match port_part.strip_prefix(':') {
            Some(value) => value
                .parse()
                .map_err(|_| format!("port tidak valid: {value}"))?,
            None => default_port,
        };
        return Ok((host.to_owned(), port, secure));
    }
    if let Some((host, port_value)) = authority.rsplit_once(':')
        && let Ok(port) = port_value.parse::<u16>()
    {
        return Ok((host.to_owned(), port, secure));
    }
    Ok((authority.to_owned(), default_port, secure))
}

struct AudioSink {
    receiver: Receiver<TcpStream>,
    stream: Option<TcpStream>,
    settings: AudioSettings,
}

impl AudioSink {
    fn stream(&mut self) -> Result<&mut TcpStream, OutputError> {
        if self.stream.is_none() {
            let stream = self
                .receiver
                .recv_timeout(Duration::from_secs(5))
                .map_err(|_| {
                    OutputError::Ffmpeg("FFmpeg tidak menyambung ke input audio TCP".into())
                })?;
            let _ = stream.set_nodelay(true);
            self.stream = Some(stream);
        }
        self.stream.as_mut().ok_or(OutputError::Closed)
    }

    fn write(&mut self, samples: &[f32]) -> Result<(), OutputError> {
        let expected_channels = usize::from(self.settings.channels);
        if !samples.len().is_multiple_of(expected_channels) {
            return Err(OutputError::Frame(format!(
                "audio harus kelipatan {expected_channels} sample"
            )));
        }
        let stream = self.stream()?;
        let mut bytes = Vec::with_capacity(samples.len() * 4);
        for sample in samples {
            bytes.extend_from_slice(&sample.to_le_bytes());
        }
        stream.write_all(&bytes)?;
        Ok(())
    }

    fn close(&mut self) {
        if let Some(stream) = self.stream.as_mut() {
            let _ = stream.shutdown(Shutdown::Write);
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OutputTarget {
    File(PathBuf),
    Rtmp(String),
}

enum OutputSpec {
    Single(OutputTarget),
    Tee(Vec<OutputTarget>),
}

/// A running FFmpeg publisher. Push RGBA frames, then call [`finish`].
pub struct Publisher {
    child: Child,
    stdin: Option<ChildStdin>,
    audio: Option<AudioSink>,
    encoder: &'static str,
    settings: VideoSettings,
    logs: Arc<Mutex<VecDeque<String>>>,
    log_thread: Option<JoinHandle<()>>,
}

impl Publisher {
    pub fn start(settings: VideoSettings, target: OutputTarget) -> Result<Self, OutputError> {
        Self::start_inner(settings, None, OutputSpec::Single(target))
    }

    /// Start with a 48 kHz stereo f32 audio input muxed as AAC.
    pub fn start_with_audio(
        settings: VideoSettings,
        audio: AudioSettings,
        target: OutputTarget,
    ) -> Result<Self, OutputError> {
        Self::start_inner(settings, Some(audio), OutputSpec::Single(target))
    }

    /// Encode once and mux the same packets to two to four targets with FFmpeg's
    /// tee muxer. RTMP slaves use `onfail=ignore` so one bad destination does not
    /// stop the others; all targets share the process lifetime and restart
    /// together.
    pub fn start_tee(
        settings: VideoSettings,
        audio: AudioSettings,
        targets: Vec<OutputTarget>,
    ) -> Result<Self, OutputError> {
        if !(2..=4).contains(&targets.len()) {
            return Err(OutputError::Frame(format!(
                "tee butuh 2-4 target, dapat {}",
                targets.len()
            )));
        }
        Self::start_inner(settings, Some(audio), OutputSpec::Tee(targets))
    }

    fn start_inner(
        settings: VideoSettings,
        audio_settings: Option<AudioSettings>,
        output: OutputSpec,
    ) -> Result<Self, OutputError> {
        let ffmpeg = ffmpeg_path();
        let encoders = list_encoders(&ffmpeg)?;
        let encoder = choose_encoder(&encoders).ok_or(OutputError::NoHardwareEncoder)?;
        let (target_arg, muxer, muxer_flags) = match &output {
            OutputSpec::Single(OutputTarget::File(path)) => {
                if let Some(parent) = path.parent()
                    && !parent.as_os_str().is_empty()
                {
                    std::fs::create_dir_all(parent)?;
                }
                let (muxer, flags) = muxer_for_path(path);
                (path.to_string_lossy().into_owned(), muxer, flags)
            }
            OutputSpec::Single(OutputTarget::Rtmp(url)) => (url.clone(), "flv", &[][..]),
            OutputSpec::Tee(targets) => {
                for target in targets {
                    if let OutputTarget::File(path) = target
                        && let Some(parent) = path.parent()
                        && !parent.as_os_str().is_empty()
                    {
                        std::fs::create_dir_all(parent)?;
                    }
                }
                (build_tee_spec(targets)?, "tee", &[][..])
            }
        };
        let (audio_port, audio_rx) = if audio_settings.is_some() {
            let listener = TcpListener::bind("127.0.0.1:0")?;
            let port = listener.local_addr()?.port();
            let (tx, rx) = mpsc::channel();
            std::thread::spawn(move || {
                if let Ok((stream, _)) = listener.accept() {
                    let _ = stream.set_nodelay(true);
                    let _ = tx.send(stream);
                }
            });
            (Some(port), Some(rx))
        } else {
            (None, None)
        };

        let size = format!("{}x{}", settings.width, settings.height);
        let fps = settings.fps.to_string();
        let bitrate = format!("{}k", settings.bitrate_kbps);
        let gop = (settings.fps * 2).to_string();
        let mut args: Vec<String> = vec![
            "-hide_banner".into(),
            "-loglevel".into(),
            "error".into(),
            "-y".into(),
            "-f".into(),
            "rawvideo".into(),
            "-pixel_format".into(),
            "rgba".into(),
            "-video_size".into(),
            size,
            "-framerate".into(),
            fps,
            "-i".into(),
            "pipe:0".into(),
        ];
        if let Some(audio) = &audio_settings {
            args.extend([
                "-f".into(),
                "f32le".into(),
                "-ar".into(),
                audio.sample_rate.to_string(),
                "-ac".into(),
                audio.channels.to_string(),
                "-i".into(),
                format!("tcp://127.0.0.1:{}", audio_port.expect("audio port")),
                "-map".into(),
                "0:v".into(),
                "-map".into(),
                "1:a".into(),
            ]);
        } else {
            args.push("-an".into());
        }
        args.extend([
            "-c:v".into(),
            encoder.into(),
            "-b:v".into(),
            bitrate,
            "-pix_fmt".into(),
            "yuv420p".into(),
            "-g".into(),
            gop,
        ]);
        if let Some(audio) = &audio_settings {
            args.extend([
                "-c:a".into(),
                "aac".into(),
                "-b:a".into(),
                format!("{}k", audio.bitrate_kbps),
                "-ar".into(),
                audio.sample_rate.to_string(),
                "-ac".into(),
                audio.channels.to_string(),
            ]);
        }
        args.extend(muxer_flags.iter().map(|flag| (*flag).to_owned()));
        args.extend(["-f".into(), muxer.into(), target_arg.clone()]);

        let mut child = Command::new(&ffmpeg)
            .args(&args)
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
        let audio = if let (Some(settings), Some(receiver)) = (audio_settings, audio_rx) {
            Some(AudioSink {
                receiver,
                stream: None,
                settings,
            })
        } else {
            None
        };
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
            audio,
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

    pub fn audio_settings(&self) -> Option<&AudioSettings> {
        self.audio.as_ref().map(|sink| &sink.settings)
    }

    /// Write interleaved f32 audio for the configured AAC input.
    pub fn push_audio(&mut self, samples: &[f32]) -> Result<(), OutputError> {
        let Some(sink) = self.audio.as_mut() else {
            return Err(OutputError::Frame("audio input tidak aktif".into()));
        };
        sink.write(samples)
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

    /// Detect an FFmpeg process that exited while it was supposed to keep
    /// publishing. Returns the tail of its log so RTMP/auth failures surface.
    pub fn poll(&mut self) -> Result<(), OutputError> {
        match self.child.try_wait()? {
            None => Ok(()),
            Some(status) if status.success() => Err(OutputError::Closed),
            Some(status) => {
                let logs = self.logs_tail();
                Err(OutputError::Ffmpeg(if logs.is_empty() {
                    format!("ffmpeg keluar dengan {status}")
                } else {
                    logs
                }))
            }
        }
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
        if let Some(mut audio) = self.audio.take() {
            audio.close();
        }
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
        if let Some(mut audio) = self.audio.take() {
            audio.close();
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
        if let Some(thread) = self.log_thread.take() {
            let _ = thread.join();
        }
    }
}

pub(crate) fn ffmpeg_path() -> PathBuf {
    std::env::var_os("DUOCAST_FFMPEG")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("ffmpeg"))
}

/// One hardware encode that writes a single live FLV stream to stdout.
///
/// The broadcast layer reads the FLV tags, keeps the codec headers and the
/// latest GOP, and feeds every output muxer with `-c copy`. This keeps the
/// encode count at one even when an output reconnects.
pub struct EncodedStream {
    child: Child,
    stdin: Option<ChildStdin>,
    audio: AudioSink,
    stdout: Option<ChildStdout>,
    encoder: &'static str,
    frame_bytes: usize,
    logs: Arc<Mutex<VecDeque<String>>>,
    log_thread: Option<JoinHandle<()>>,
}

impl EncodedStream {
    pub fn start(settings: VideoSettings, audio: AudioSettings) -> Result<Self, OutputError> {
        let ffmpeg = ffmpeg_path();
        let encoders = list_encoders(&ffmpeg)?;
        let encoder = choose_encoder(&encoders).ok_or(OutputError::NoHardwareEncoder)?;
        let frame_bytes = settings.frame_bytes();
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let port = listener.local_addr()?.port();
        let (audio_tx, audio_rx) = mpsc::channel();
        std::thread::spawn(move || {
            if let Ok((stream, _)) = listener.accept() {
                let _ = stream.set_nodelay(true);
                let _ = audio_tx.send(stream);
            }
        });

        let size = format!("{}x{}", settings.width, settings.height);
        let fps = settings.fps.to_string();
        let bitrate = format!("{}k", settings.bitrate_kbps);
        let gop = (settings.fps * 2).to_string();
        let args: Vec<String> = vec![
            "-hide_banner".into(),
            "-loglevel".into(),
            "error".into(),
            "-f".into(),
            "rawvideo".into(),
            "-pixel_format".into(),
            "rgba".into(),
            "-video_size".into(),
            size,
            "-framerate".into(),
            fps,
            "-i".into(),
            "pipe:0".into(),
            "-f".into(),
            "f32le".into(),
            "-ar".into(),
            audio.sample_rate.to_string(),
            "-ac".into(),
            audio.channels.to_string(),
            "-i".into(),
            format!("tcp://127.0.0.1:{port}"),
            "-map".into(),
            "0:v".into(),
            "-map".into(),
            "1:a".into(),
            "-c:v".into(),
            encoder.into(),
            "-b:v".into(),
            bitrate,
            "-pix_fmt".into(),
            "yuv420p".into(),
            "-g".into(),
            gop,
            "-c:a".into(),
            "aac".into(),
            "-b:a".into(),
            format!("{}k", audio.bitrate_kbps),
            "-ar".into(),
            audio.sample_rate.to_string(),
            "-ac".into(),
            audio.channels.to_string(),
            "-f".into(),
            "flv".into(),
            "pipe:1".into(),
        ];
        let mut child = Command::new(&ffmpeg)
            .args(&args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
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
        let stdout = child.stdout.take();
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
        tracing::info!(encoder, "broadcast encoder started");
        Ok(Self {
            child,
            stdin,
            audio: AudioSink {
                receiver: audio_rx,
                stream: None,
                settings: audio,
            },
            stdout,
            encoder,
            frame_bytes,
            logs,
            log_thread,
        })
    }

    pub fn encoder(&self) -> &'static str {
        self.encoder
    }

    pub fn take_stdout(&mut self) -> Option<ChildStdout> {
        self.stdout.take()
    }

    pub fn push_frame(&mut self, rgba: &[u8]) -> Result<(), OutputError> {
        if rgba.len() != self.frame_bytes {
            return Err(OutputError::Frame(format!(
                "butuh {} byte, dapat {}",
                self.frame_bytes,
                rgba.len()
            )));
        }
        let stdin = self.stdin.as_mut().ok_or(OutputError::Closed)?;
        stdin.write_all(rgba)?;
        Ok(())
    }

    pub fn push_audio(&mut self, samples: &[f32]) -> Result<(), OutputError> {
        self.audio.write(samples)
    }

    pub fn poll(&mut self) -> Result<(), OutputError> {
        match self.child.try_wait()? {
            None => Ok(()),
            Some(status) if status.success() => Err(OutputError::Closed),
            Some(status) => {
                let logs = self.logs_tail();
                Err(OutputError::Ffmpeg(if logs.is_empty() {
                    format!("ffmpeg keluar dengan {status}")
                } else {
                    logs
                }))
            }
        }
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

    pub fn finish(mut self) -> Result<(), OutputError> {
        self.stdin.take();
        self.audio.close();
        let status = self.child.wait()?;
        if let Some(thread) = self.log_thread.take() {
            let _ = thread.join();
        }
        if !status.success() {
            return Err(OutputError::Ffmpeg(self.logs_tail()));
        }
        Ok(())
    }
}

impl Drop for EncodedStream {
    fn drop(&mut self) {
        self.stdin.take();
        self.audio.close();
        let _ = self.child.kill();
        let _ = self.child.wait();
        if let Some(thread) = self.log_thread.take() {
            let _ = thread.join();
        }
    }
}

/// Pick the container from the recording file extension. RTMP always uses FLV.
pub(crate) fn muxer_for_path(path: &Path) -> (&'static str, &'static [&'static str]) {
    let extension = path
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    match extension.as_str() {
        "mkv" => ("matroska", &[]),
        "mp4" | "m4v" => ("mp4", &["-movflags", "+frag_keyframe+empty_moov"]),
        _ => ("flv", &[]),
    }
}

/// Build the FFmpeg tee slave list. `onfail=ignore` keeps the healthy RTMP
/// destinations alive when one ingest rejects the connection. Per-slave
/// `movflags` are skipped; tee finalizes MP4 without faststart.
fn build_tee_spec(targets: &[OutputTarget]) -> Result<String, OutputError> {
    if targets.len() < 2 {
        return Err(OutputError::Frame("tee butuh minimal dua target".into()));
    }
    let mut slaves = Vec::with_capacity(targets.len());
    for target in targets {
        match target {
            OutputTarget::File(path) => {
                let muxer = muxer_for_path(path).0;
                let options = if muxer == "mp4" {
                    "onfail=ignore:movflags=+frag_keyframe+empty_moov"
                } else {
                    "onfail=ignore"
                };
                slaves.push(format!("[f={muxer}:{options}]{}", escape_tee_url(path)));
            }
            OutputTarget::Rtmp(url) => {
                slaves.push(format!("[f=flv:onfail=ignore]{url}"));
            }
        }
    }
    Ok(slaves.join("|"))
}

/// The tee parser treats `:` inside a slave URL as an option separator, so a
/// Windows drive letter must be escaped (`C\:/path`). Backslashes are turned
/// into forward slashes for the URL form.
fn escape_tee_url(path: &Path) -> String {
    path.to_string_lossy()
        .replace('\\', "/")
        .replace(':', "\\:")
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

    #[test]
    fn picks_the_container_from_the_extension() {
        assert_eq!(muxer_for_path(Path::new("out.flv")).0, "flv");
        assert_eq!(muxer_for_path(Path::new("out.MKV")).0, "matroska");
        assert_eq!(
            muxer_for_path(Path::new("out.mp4")),
            ("mp4", &["-movflags", "+frag_keyframe+empty_moov"][..])
        );
        assert_eq!(muxer_for_path(Path::new("out.unknown")).0, "flv");
    }

    #[test]
    fn tee_spec_keeps_rtmp_and_escapes_windows_paths() {
        let spec = build_tee_spec(&[
            OutputTarget::Rtmp("rtmp://host/app/key".into()),
            OutputTarget::File(PathBuf::from(r"C:\Users\me\rec.mkv")),
            OutputTarget::File(PathBuf::from("./tmp/out.flv")),
            OutputTarget::File(PathBuf::from(r"C:\Users\me\rec.mp4")),
        ])
        .unwrap();
        assert_eq!(
            spec,
            "[f=flv:onfail=ignore]rtmp://host/app/key|[f=matroska:onfail=ignore]C\\:/Users/me/rec.mkv|[f=flv:onfail=ignore]./tmp/out.flv|[f=mp4:onfail=ignore:movflags=+frag_keyframe+empty_moov]C\\:/Users/me/rec.mp4"
        );
        assert!(build_tee_spec(&[OutputTarget::File("one.flv".into())]).is_err());
    }

    #[test]
    fn parses_rtmp_and_rtmps_endpoints() {
        assert_eq!(
            rtmp_host_port("rtmp://a.rtmp.youtube.com/live2").unwrap(),
            ("a.rtmp.youtube.com".to_owned(), 1935, false)
        );
        assert_eq!(
            rtmp_host_port("rtmps://live.twitch.tv/app").unwrap(),
            ("live.twitch.tv".to_owned(), 443, true)
        );
        assert_eq!(
            rtmp_host_port("rtmp://127.0.0.1:1936/live/test").unwrap(),
            ("127.0.0.1".to_owned(), 1936, false)
        );
        assert_eq!(
            rtmp_host_port("rtmp://user:secret@host/app").unwrap(),
            ("host".to_owned(), 1935, false)
        );
        assert_eq!(
            rtmp_host_port("rtmp://[::1]:1936/live").unwrap(),
            ("::1".to_owned(), 1936, false)
        );
        assert!(rtmp_host_port("https://example.com").is_err());
        assert!(rtmp_host_port("rtmp://").is_err());
    }

    #[test]
    fn tcp_probe_reports_a_reachable_listener_and_a_closed_port() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let ok = test_rtmp_endpoint(
            &format!("rtmp://127.0.0.1:{port}/live/test"),
            Duration::from_secs(2),
        )
        .unwrap();
        assert_eq!(ok.address, format!("127.0.0.1:{port}"));
        drop(listener);

        let closed = TcpListener::bind("127.0.0.1:0").unwrap();
        let closed_port = closed.local_addr().unwrap().port();
        drop(closed);
        assert!(
            test_rtmp_endpoint(
                &format!("rtmp://127.0.0.1:{closed_port}/live/test"),
                Duration::from_millis(300)
            )
            .is_err()
        );
    }
}

//! Live fan-out for Phase 6.
//!
//! The UI renders the program once and submits each frame here. A worker thread
//! owns one FFmpeg publisher per destination, so a slow or failed RTMP output
//! never blocks the compositor. The queue is intentionally shallow: when the
//! encoder falls behind we drop frames instead of growing latency.

use std::path::PathBuf;
use std::sync::mpsc::{Receiver, SyncSender, TrySendError, sync_channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::{AudioSettings, OutputError, OutputTarget, Publisher, VideoSettings};

/// Three RTMP destinations plus at most one local recording.
pub const MAX_LIVE_OUTPUTS: usize = 4;
const QUEUE_DEPTH: usize = 2;
const WORKER_TICK: Duration = Duration::from_millis(50);
const RETRY_INITIAL: Duration = Duration::from_secs(1);
const RETRY_MAX: Duration = Duration::from_secs(15);
/// A wrong key or an offline ingest should not loop forever.
const MAX_RESTARTS: u32 = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LiveOutputKind {
    Rtmp,
    Recording,
}

impl LiveOutputKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Rtmp => "RTMP",
            Self::Recording => "Rekaman",
        }
    }
}

/// One destination of the fan-out.
#[derive(Debug, Clone)]
pub struct LiveEndpoint {
    pub label: String,
    pub kind: LiveOutputKind,
    pub target: OutputTarget,
    /// Local recordings are never retried: a retry would overwrite the file.
    pub retry: bool,
}

impl LiveEndpoint {
    pub fn rtmp(label: impl Into<String>, url: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            kind: LiveOutputKind::Rtmp,
            target: OutputTarget::Rtmp(url.into()),
            retry: true,
        }
    }

    pub fn recording(label: impl Into<String>, path: PathBuf) -> Self {
        Self {
            label: label.into(),
            kind: LiveOutputKind::Recording,
            target: OutputTarget::File(path),
            retry: false,
        }
    }
}

/// Per-output state as shown in the UI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutputStatus {
    pub label: String,
    pub kind: LiveOutputKind,
    pub encoder: String,
    pub live: bool,
    pub fatal: bool,
    pub restarts: u32,
    /// This endpoint was taken over by its own recovery publisher after the
    /// shared tee slave failed.
    pub recovered: bool,
    pub frames: u64,
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct LiveStatus {
    pub running: bool,
    /// One encoder process shared by every output (FFmpeg tee).
    pub shared: bool,
    pub started_at: Option<Instant>,
    pub frames_submitted: u64,
    pub frames_dropped: u64,
    /// Interleaved stereo samples handed to the outputs.
    pub audio_samples: u64,
    pub outputs: Vec<OutputStatus>,
}

impl LiveStatus {
    pub fn live_outputs(&self) -> usize {
        self.outputs.iter().filter(|output| output.live).count()
    }

    pub fn elapsed(&self) -> Duration {
        self.started_at
            .map(|started| started.elapsed())
            .unwrap_or_default()
    }
}

#[derive(Debug, thiserror::Error)]
pub enum LiveError {
    #[error("tidak ada tujuan live")]
    NoOutputs,
    #[error("maksimal {MAX_LIVE_OUTPUTS} output live, dapat {0}")]
    TooManyOutputs(usize),
    #[error("gagal membuat thread output: {0}")]
    Spawn(#[from] std::io::Error),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubmitResult {
    Queued,
    Dropped,
    Closed,
}

enum LiveCommand {
    Frame { rgba: Arc<Vec<u8>>, audio: Vec<f32> },
    Stop,
}

enum SendFailure {
    Full,
    Disconnected,
}

struct Slot {
    endpoint: LiveEndpoint,
    publisher: Option<Publisher>,
    encoder: String,
    frames: u64,
    restarts: u32,
    retry_at: Option<Instant>,
    backoff: Duration,
    last_error: Option<String>,
    fatal: bool,
}

impl Slot {
    fn new(endpoint: LiveEndpoint) -> Self {
        Self {
            endpoint,
            publisher: None,
            encoder: String::new(),
            frames: 0,
            restarts: 0,
            retry_at: None,
            backoff: RETRY_INITIAL,
            last_error: None,
            fatal: false,
        }
    }

    fn try_start(&mut self, video: &VideoSettings, audio: &AudioSettings, now: Instant) {
        if self.publisher.is_some() || self.fatal {
            return;
        }
        self.retry_at = None;
        match Publisher::start_with_audio(
            video.clone(),
            audio.clone(),
            self.endpoint.target.clone(),
        ) {
            Ok(publisher) => {
                self.encoder = publisher.encoder().to_owned();
                self.publisher = Some(publisher);
                self.last_error = None;
                self.backoff = RETRY_INITIAL;
                self.frames = 0;
                tracing::info!(
                    output = %self.endpoint.label,
                    encoder = %self.encoder,
                    "live output connected"
                );
            }
            Err(error) => {
                self.fail(error, now);
            }
        }
    }

    fn fail(&mut self, error: OutputError, now: Instant) {
        let message = error.to_string();
        tracing::warn!(
            output = %self.endpoint.label,
            error = %message,
            "live output failed"
        );
        self.last_error = Some(message.clone());
        self.publisher = None;
        if is_fatal(&error) || !self.endpoint.retry {
            self.fatal = true;
            self.retry_at = None;
            return;
        }
        self.restarts += 1;
        if self.restarts >= MAX_RESTARTS {
            self.fatal = true;
            self.retry_at = None;
            self.last_error = Some(format!(
                "{message} (berhenti setelah {MAX_RESTARTS} percobaan)"
            ));
            return;
        }
        self.retry_at = Some(now + self.backoff);
        self.backoff = (self.backoff * 2).min(RETRY_MAX);
    }

    fn ensure_retry(&mut self, video: &VideoSettings, audio: &AudioSettings, now: Instant) {
        if self.publisher.is_none()
            && !self.fatal
            && self.retry_at.is_some_and(|deadline| now >= deadline)
        {
            self.try_start(video, audio, now);
        }
    }

    fn publish(&mut self, rgba: &[u8], audio: &[f32], now: Instant) {
        let Some(publisher) = self.publisher.as_mut() else {
            return;
        };
        let result = publisher
            .push_frame(rgba)
            .and_then(|()| publisher.push_audio(audio))
            .and_then(|()| publisher.poll());
        match result {
            Ok(()) => self.frames += 1,
            Err(error) => self.fail(error, now),
        }
    }

    fn finish(&mut self) {
        if let Some(publisher) = self.publisher.take()
            && let Err(error) = publisher.finish()
        {
            self.last_error = Some(error.to_string());
        }
    }

    fn status(&self) -> OutputStatus {
        OutputStatus {
            label: self.endpoint.label.clone(),
            kind: self.endpoint.kind,
            encoder: self.encoder.clone(),
            live: self.publisher.is_some(),
            fatal: self.fatal,
            restarts: self.restarts,
            recovered: false,
            frames: self.frames,
            last_error: self.last_error.clone(),
        }
    }
}

fn is_fatal(error: &OutputError) -> bool {
    match error {
        OutputError::FfmpegNotFound(_) | OutputError::NoHardwareEncoder => true,
        OutputError::Ffmpeg(message) => looks_like_auth_failure(message),
        _ => false,
    }
}

/// RTMP ingest rejections surface as FFmpeg log text. Treat explicit
/// 401/403/Unauthorized/Forbidden responses as fatal so a wrong key does not
/// spin through the reconnect backoff.
fn looks_like_auth_failure(message: &str) -> bool {
    let lower = message.to_ascii_lowercase();
    lower.contains("401")
        || lower.contains("403")
        || lower.contains("unauthorized")
        || lower.contains("forbidden")
        || lower.contains("authentication failed")
}

/// One FFmpeg process with the tee muxer. Used when more than one endpoint is
/// active: the program is encoded once and the same packets are muxed to every
/// destination.
struct SharedSlot {
    endpoints: Vec<LiveEndpoint>,
    video: VideoSettings,
    audio: AudioSettings,
    publisher: Option<Publisher>,
    encoder: String,
    frames: u64,
    restarts: u32,
    retry_at: Option<Instant>,
    backoff: Duration,
    last_error: Option<String>,
    endpoint_errors: Vec<Option<String>>,
    /// A failed tee slave gets its own publisher so it can reconnect without
    /// restarting the healthy outputs (at the cost of a second encode while it
    /// recovers).
    recoveries: Vec<Option<Slot>>,
    fatal: bool,
}

impl SharedSlot {
    fn new(endpoints: Vec<LiveEndpoint>, video: VideoSettings, audio: AudioSettings) -> Self {
        let count = endpoints.len();
        Self {
            endpoints,
            video,
            audio,
            publisher: None,
            encoder: String::new(),
            frames: 0,
            restarts: 0,
            retry_at: None,
            backoff: RETRY_INITIAL,
            last_error: None,
            endpoint_errors: vec![None; count],
            recoveries: (0..count).map(|_| None).collect(),
            fatal: false,
        }
    }

    fn try_start(&mut self, video: &VideoSettings, audio: &AudioSettings, now: Instant) {
        if self.publisher.is_some() || self.fatal {
            return;
        }
        self.retry_at = None;
        let targets = self
            .endpoints
            .iter()
            .map(|endpoint| endpoint.target.clone())
            .collect();
        match Publisher::start_tee(video.clone(), audio.clone(), targets) {
            Ok(publisher) => {
                self.encoder = publisher.encoder().to_owned();
                self.publisher = Some(publisher);
                self.last_error = None;
                self.endpoint_errors = vec![None; self.endpoints.len()];
                for slot in self.recoveries.iter_mut().flatten() {
                    slot.finish();
                }
                self.recoveries = (0..self.endpoints.len()).map(|_| None).collect();
                self.backoff = RETRY_INITIAL;
                tracing::info!(
                    outputs = self.endpoints.len(),
                    encoder = %self.encoder,
                    "shared live output connected"
                );
            }
            Err(error) => self.fail(error, now),
        }
    }

    fn fail(&mut self, error: OutputError, now: Instant) {
        let message = error.to_string();
        tracing::warn!(error = %message, "shared live output failed");
        self.last_error = Some(message.clone());
        self.publisher = None;
        self.endpoint_errors = vec![None; self.endpoints.len()];
        for slot in self.recoveries.iter_mut().flatten() {
            slot.finish();
        }
        self.recoveries = (0..self.endpoints.len()).map(|_| None).collect();
        // Restarting a tee session truncates local recordings, so only retry
        // when every endpoint is a network destination.
        let retryable = self.endpoints.iter().all(|endpoint| endpoint.retry);
        if is_fatal(&error) || !retryable {
            self.fatal = true;
            self.retry_at = None;
            return;
        }
        self.restarts += 1;
        if self.restarts >= MAX_RESTARTS {
            self.fatal = true;
            self.retry_at = None;
            self.last_error = Some(format!(
                "{message} (berhenti setelah {MAX_RESTARTS} percobaan)"
            ));
            return;
        }
        self.retry_at = Some(now + self.backoff);
        self.backoff = (self.backoff * 2).min(RETRY_MAX);
    }

    fn ensure_retry(&mut self, video: &VideoSettings, audio: &AudioSettings, now: Instant) {
        if self.publisher.is_none()
            && !self.fatal
            && self.retry_at.is_some_and(|deadline| now >= deadline)
        {
            self.try_start(video, audio, now);
        }
    }

    fn start_recovery(&mut self, index: usize, now: Instant) {
        if !self.endpoints[index].retry || self.recoveries[index].is_some() {
            return;
        }
        let mut slot = Slot::new(self.endpoints[index].clone());
        slot.try_start(&self.video, &self.audio, now);
        self.recoveries[index] = Some(slot);
        tracing::warn!(
            output = %self.endpoints[index].label,
            "starting recovery publisher"
        );
    }

    fn publish(&mut self, rgba: &[u8], audio: &[f32], now: Instant) {
        // Recovers keep running even if the tee process is between retries.
        for slot in self.recoveries.iter_mut().flatten() {
            slot.ensure_retry(&self.video, &self.audio, now);
            slot.publish(rgba, audio, now);
        }
        let Some(publisher) = self.publisher.as_mut() else {
            return;
        };
        let result = publisher
            .push_frame(rgba)
            .and_then(|()| publisher.push_audio(audio))
            .and_then(|()| publisher.poll());
        let logs = if result.is_ok() && (self.frames + 1).is_multiple_of(30) {
            Some(publisher.logs_tail())
        } else {
            None
        };
        match result {
            Ok(()) => {
                self.frames += 1;
                if let Some(logs) = logs {
                    if logs.contains("All tee outputs failed") {
                        self.fail(OutputError::Ffmpeg("semua output tee gagal".into()), now);
                        return;
                    }
                    let mut recover = Vec::new();
                    for line in logs.lines() {
                        if let Some(rest) = line.split("Slave muxer #").nth(1)
                            && let Some(digits) =
                                rest.split(|value: char| !value.is_ascii_digit()).next()
                            && let Ok(index) = digits.parse::<usize>()
                            && index < self.endpoints.len()
                            && self.endpoint_errors[index].is_none()
                        {
                            self.endpoint_errors[index] =
                                Some("tee slave gagal; mencoba publisher pemulihan".to_owned());
                            if self.endpoints[index].kind == LiveOutputKind::Rtmp {
                                recover.push(index);
                            }
                        }
                    }
                    for (index, endpoint) in self.endpoints.iter().enumerate() {
                        if self.endpoint_errors[index].is_some() {
                            continue;
                        }
                        let needle = match &endpoint.target {
                            OutputTarget::Rtmp(url) => url.clone(),
                            OutputTarget::File(path) => path
                                .file_name()
                                .map(|name| name.to_string_lossy().into_owned())
                                .unwrap_or_default(),
                        };
                        if needle.is_empty() {
                            continue;
                        }
                        if logs
                            .lines()
                            .any(|line| line.contains("error opening") && line.contains(&needle))
                        {
                            self.endpoint_errors[index] = Some(match endpoint.kind {
                                LiveOutputKind::Recording => {
                                    format!("rekaman gagal; stream tetap berjalan ({needle})")
                                }
                                LiveOutputKind::Rtmp => {
                                    format!(
                                        "tee slave gagal; mencoba publisher pemulihan ({needle})"
                                    )
                                }
                            });
                            if endpoint.kind == LiveOutputKind::Rtmp {
                                recover.push(index);
                            }
                        }
                    }
                    for index in recover {
                        self.start_recovery(index, now);
                    }
                }
            }
            Err(error) => self.fail(error, now),
        }
    }

    fn finish(&mut self) {
        for slot in self.recoveries.iter_mut().flatten() {
            slot.finish();
        }
        if let Some(publisher) = self.publisher.take()
            && let Err(error) = publisher.finish()
        {
            self.last_error = Some(error.to_string());
        }
    }

    fn statuses(&self) -> Vec<OutputStatus> {
        self.endpoints
            .iter()
            .enumerate()
            .map(|(index, endpoint)| {
                if let Some(recovery) = self.recoveries.get(index).and_then(Option::as_ref) {
                    let mut status = recovery.status();
                    status.recovered = true;
                    return status;
                }
                let endpoint_error = self.endpoint_errors.get(index).cloned().flatten();
                OutputStatus {
                    label: endpoint.label.clone(),
                    kind: endpoint.kind,
                    encoder: self.encoder.clone(),
                    live: self.publisher.is_some() && endpoint_error.is_none(),
                    fatal: self.fatal,
                    restarts: self.restarts,
                    recovered: false,
                    frames: self.frames,
                    last_error: endpoint_error.or_else(|| self.last_error.clone()),
                }
            })
            .collect()
    }
}

fn shared_worker_loop(
    receiver: Receiver<LiveCommand>,
    endpoints: Vec<LiveEndpoint>,
    video: VideoSettings,
    audio: AudioSettings,
    status: Arc<Mutex<LiveStatus>>,
) {
    let mut slot = SharedSlot::new(endpoints, video.clone(), audio.clone());
    slot.try_start(&video, &audio, Instant::now());
    publish_shared(&status, &slot);

    loop {
        match receiver.recv_timeout(WORKER_TICK) {
            Ok(LiveCommand::Frame { rgba, audio: pcm }) => {
                let now = Instant::now();
                slot.ensure_retry(&video, &audio, now);
                slot.publish(&rgba, &pcm, now);
                publish_shared(&status, &slot);
            }
            Ok(LiveCommand::Stop) => break,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                let now = Instant::now();
                slot.ensure_retry(&video, &audio, now);
                publish_shared(&status, &slot);
            }
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }

    slot.finish();
    let mut guard = lock_status(&status);
    guard.running = false;
    guard.outputs = slot.statuses();
}

fn publish_shared(status: &Arc<Mutex<LiveStatus>>, slot: &SharedSlot) {
    let mut guard = lock_status(status);
    guard.outputs = slot.statuses();
}

/// A running fan-out session. The worker owns every FFmpeg child; dropping the
/// session stops them and finalizes local recordings.
pub struct LiveSession {
    sender: SyncSender<LiveCommand>,
    worker: Option<JoinHandle<()>>,
    status: Arc<Mutex<LiveStatus>>,
}

impl LiveSession {
    pub fn start(
        endpoints: Vec<LiveEndpoint>,
        video: VideoSettings,
        audio: AudioSettings,
    ) -> Result<Self, LiveError> {
        if endpoints.is_empty() {
            return Err(LiveError::NoOutputs);
        }
        if endpoints.len() > MAX_LIVE_OUTPUTS {
            return Err(LiveError::TooManyOutputs(endpoints.len()));
        }
        let shared = endpoints.len() > 1;
        let status = Arc::new(Mutex::new(LiveStatus {
            running: true,
            shared,
            started_at: Some(Instant::now()),
            outputs: endpoints
                .iter()
                .map(|endpoint| OutputStatus {
                    label: endpoint.label.clone(),
                    kind: endpoint.kind,
                    encoder: String::new(),
                    live: false,
                    fatal: false,
                    restarts: 0,
                    recovered: false,
                    frames: 0,
                    last_error: None,
                })
                .collect(),
            ..LiveStatus::default()
        }));
        let worker_status = Arc::clone(&status);
        let (sender, receiver) = sync_channel(QUEUE_DEPTH);
        let worker = std::thread::Builder::new()
            .name("duocast-live-output".to_owned())
            .spawn(move || {
                if shared {
                    shared_worker_loop(receiver, endpoints, video, audio, worker_status);
                } else {
                    worker_loop(receiver, endpoints, video, audio, worker_status);
                }
            })?;
        Ok(Self {
            sender,
            worker: Some(worker),
            status,
        })
    }

    /// Queue one program frame and the audio that belongs to it. Never blocks.
    pub fn submit(&self, rgba: Vec<u8>, audio: Vec<f32>) -> SubmitResult {
        let audio_samples = audio.len() as u64;
        let outcome = self.sender.try_send(LiveCommand::Frame {
            rgba: Arc::new(rgba),
            audio,
        });
        self.record(
            outcome.map_err(|error| match error {
                TrySendError::Full(_) => SendFailure::Full,
                TrySendError::Disconnected(_) => SendFailure::Disconnected,
            }),
            audio_samples,
        )
    }

    /// Test/CLI variant that waits for room in the shallow queue.
    pub fn submit_wait(&self, rgba: Vec<u8>, audio: Vec<f32>, timeout: Duration) -> SubmitResult {
        let audio_samples = audio.len() as u64;
        let deadline = Instant::now() + timeout;
        let mut command = LiveCommand::Frame {
            rgba: Arc::new(rgba),
            audio,
        };
        loop {
            match self.sender.try_send(command) {
                Ok(()) => return self.record(Ok(()), audio_samples),
                Err(TrySendError::Full(returned)) => {
                    if Instant::now() >= deadline {
                        return self.record(Err(SendFailure::Full), audio_samples);
                    }
                    command = returned;
                    std::thread::sleep(Duration::from_millis(2));
                }
                Err(TrySendError::Disconnected(_)) => {
                    return self.record(Err(SendFailure::Disconnected), audio_samples);
                }
            }
        }
    }

    fn record(&self, outcome: Result<(), SendFailure>, audio_samples: u64) -> SubmitResult {
        let mut status = lock_status(&self.status);
        match outcome {
            Ok(()) => {
                status.frames_submitted += 1;
                status.audio_samples += audio_samples;
                SubmitResult::Queued
            }
            Err(SendFailure::Full) => {
                status.frames_dropped += 1;
                SubmitResult::Dropped
            }
            Err(SendFailure::Disconnected) => SubmitResult::Closed,
        }
    }

    pub fn status(&self) -> LiveStatus {
        lock_status(&self.status).clone()
    }

    pub fn stop(mut self) -> LiveStatus {
        let status = Arc::clone(&self.status);
        self.stop_inner();
        lock_status(&status).clone()
    }

    fn stop_inner(&mut self) {
        if let Some(worker) = self.worker.take() {
            let _ = self.sender.send(LiveCommand::Stop);
            let _ = worker.join();
        }
    }
}

impl Drop for LiveSession {
    fn drop(&mut self) {
        self.stop_inner();
    }
}

fn worker_loop(
    receiver: Receiver<LiveCommand>,
    endpoints: Vec<LiveEndpoint>,
    video: VideoSettings,
    audio: AudioSettings,
    status: Arc<Mutex<LiveStatus>>,
) {
    let mut slots: Vec<Slot> = endpoints.into_iter().map(Slot::new).collect();
    let now = Instant::now();
    for slot in &mut slots {
        slot.try_start(&video, &audio, now);
    }
    publish(&status, &slots);

    loop {
        match receiver.recv_timeout(WORKER_TICK) {
            Ok(LiveCommand::Frame { rgba, audio: pcm }) => {
                let now = Instant::now();
                for slot in &mut slots {
                    slot.ensure_retry(&video, &audio, now);
                    slot.publish(&rgba, &pcm, now);
                }
                publish(&status, &slots);
            }
            Ok(LiveCommand::Stop) => break,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                let now = Instant::now();
                for slot in &mut slots {
                    slot.ensure_retry(&video, &audio, now);
                }
                publish(&status, &slots);
            }
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }

    for slot in &mut slots {
        slot.finish();
    }
    let mut guard = lock_status(&status);
    guard.running = false;
    guard.outputs = slots.iter().map(Slot::status).collect();
}

fn publish(status: &Arc<Mutex<LiveStatus>>, slots: &[Slot]) {
    let mut guard = lock_status(status);
    guard.outputs = slots.iter().map(Slot::status).collect();
}

fn lock_status(status: &Arc<Mutex<LiveStatus>>) -> std::sync::MutexGuard<'_, LiveStatus> {
    status.lock().unwrap_or_else(|poison| poison.into_inner())
}

/// Join a destination URL with the keychain stream key.
pub fn rtmp_url_with_key(base: &str, key: &str) -> String {
    let base = base.trim().trim_end_matches('/');
    let key = key.trim();
    if key.is_empty() {
        base.to_owned()
    } else {
        format!("{base}/{key}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn joins_rtmp_url_and_key() {
        assert_eq!(
            rtmp_url_with_key("rtmp://a.rtmp.youtube.com/live2/", "abcd-1234"),
            "rtmp://a.rtmp.youtube.com/live2/abcd-1234"
        );
        assert_eq!(
            rtmp_url_with_key("rtmp://live.twitch.tv/app", "live_123"),
            "rtmp://live.twitch.tv/app/live_123"
        );
        assert_eq!(
            rtmp_url_with_key("rtmp://host/app", "  "),
            "rtmp://host/app"
        );
    }

    #[test]
    fn ffmpeg_missing_is_fatal_but_network_is_not() {
        assert!(is_fatal(&OutputError::FfmpegNotFound("ffmpeg".into())));
        assert!(is_fatal(&OutputError::NoHardwareEncoder));
        assert!(!is_fatal(&OutputError::Frame("x".into())));
        assert!(!is_fatal(&OutputError::Ffmpeg("Connection refused".into())));
        assert!(is_fatal(&OutputError::Ffmpeg(
            "Server error: 401 Unauthorized".into()
        )));
        assert!(is_fatal(&OutputError::Ffmpeg("403 Forbidden".into())));
    }

    #[test]
    fn stops_retrying_after_the_restart_cap() {
        let mut slot = Slot::new(LiveEndpoint::rtmp("uji", "rtmp://127.0.0.1/app"));
        for _ in 0..MAX_RESTARTS {
            slot.fail(OutputError::Frame("putus".into()), Instant::now());
        }
        assert!(slot.fatal);
        assert_eq!(slot.restarts, MAX_RESTARTS);
    }
}

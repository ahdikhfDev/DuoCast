//! Encoded-packet fan-out.
//!
//! One [`EncodedStream`] writes a single FLV stream to stdout. This module
//! parses the tags, caches the FLV header/codec sequence headers and the latest
//! GOP, and feeds each output a `-c copy` muxer. Every output can restart on its
//! own: the new muxer receives the cached prefix (which starts at a keyframe)
//! and then live tags, so no second encoder is needed.

use std::collections::VecDeque;
use std::io::{Read, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender, TrySendError};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::flv::{FlvParser, FlvTag, TagKind};
use crate::live::{LiveCommand, LiveEndpoint, LiveStatus, OutputStatus};
use crate::{
    AudioSettings, EncodedStream, OutputTarget, VideoSettings, ffmpeg_path, muxer_for_path,
};

const RETRY_INITIAL: Duration = Duration::from_secs(1);
const RETRY_MAX: Duration = Duration::from_secs(15);
const MAX_RESTARTS: u32 = 5;
const WRITER_QUEUE: usize = 256;
const MAX_GOP_BYTES: usize = 8 * 1024 * 1024;
const STATUS_EVERY_VIDEO_TAGS: u64 = 30;

pub(crate) fn broadcast_worker_loop(
    receiver: Receiver<LiveCommand>,
    endpoints: Vec<LiveEndpoint>,
    video: VideoSettings,
    audio: AudioSettings,
    status: Arc<Mutex<LiveStatus>>,
) {
    let mut stream = match EncodedStream::start(video, audio) {
        Ok(stream) => stream,
        Err(error) => {
            let mut guard = lock_status(&status);
            guard.running = false;
            for output in &mut guard.outputs {
                output.fatal = true;
                output.live = false;
                output.last_error = Some(error.to_string());
            }
            return;
        }
    };
    let encoder = stream.encoder().to_owned();
    let Some(stdout) = stream.take_stdout() else {
        let mut guard = lock_status(&status);
        guard.running = false;
        for output in &mut guard.outputs {
            output.fatal = true;
            output.last_error = Some("encoder tidak memberikan stdout".into());
        }
        return;
    };
    let done = Arc::new(AtomicBool::new(false));
    let reader_status = Arc::clone(&status);
    let reader_done = Arc::clone(&done);
    let reader = std::thread::Builder::new()
        .name("duocast-flv-broadcast".to_owned())
        .spawn(move || {
            broadcast_reader(stdout, endpoints, reader_status, encoder, reader_done);
        });
    let Ok(reader) = reader else {
        let mut guard = lock_status(&status);
        guard.running = false;
        for output in &mut guard.outputs {
            output.fatal = true;
            output.last_error = Some("thread broadcast gagal dibuat".into());
        }
        return;
    };

    loop {
        match receiver.recv_timeout(Duration::from_millis(50)) {
            Ok(LiveCommand::Frame { rgba, audio: pcm }) => {
                if done.load(Ordering::Relaxed) {
                    break;
                }
                let result = stream
                    .push_frame(&rgba)
                    .and_then(|()| stream.push_audio(&pcm))
                    .and_then(|()| stream.poll());
                if let Err(error) = result {
                    tracing::warn!(%error, "broadcast encoder stopped");
                    break;
                }
            }
            Ok(LiveCommand::Stop) => break,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                if done.load(Ordering::Relaxed) {
                    break;
                }
                if let Err(error) = stream.poll() {
                    tracing::warn!(%error, "broadcast encoder stopped");
                    break;
                }
            }
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }

    let _ = stream.finish();
    let _ = reader.join();
    lock_status(&status).running = false;
}

fn lock_status(status: &Arc<Mutex<LiveStatus>>) -> std::sync::MutexGuard<'_, LiveStatus> {
    status.lock().unwrap_or_else(|poison| poison.into_inner())
}

/// FLV header + codec headers + the tags since the last keyframe.
#[derive(Default)]
struct FlvCache {
    header: Vec<u8>,
    metadata: Vec<Arc<Vec<u8>>>,
    video_seq: Option<Arc<Vec<u8>>>,
    audio_seq: Option<Arc<Vec<u8>>>,
    gop: VecDeque<Arc<Vec<u8>>>,
    gop_bytes: usize,
    valid: bool,
}

impl FlvCache {
    fn update(&mut self, tag: &FlvTag, header: &[u8]) {
        if self.header.is_empty() && header.len() >= 13 {
            self.header = header.to_vec();
        }
        let bytes = Arc::new(tag.bytes.clone());
        if tag.sequence_header {
            match tag.kind {
                TagKind::Video => self.video_seq = Some(bytes),
                TagKind::Audio => self.audio_seq = Some(bytes),
                TagKind::Script => {}
            }
            return;
        }
        if tag.kind == TagKind::Script {
            if self.metadata.len() < 8 {
                self.metadata.push(bytes);
            }
            return;
        }
        if tag.keyframe {
            self.gop.clear();
            self.gop_bytes = 0;
            self.valid = true;
        }
        if !self.valid {
            return;
        }
        self.gop_bytes += bytes.len();
        self.gop.push_back(bytes);
        if self.gop_bytes > MAX_GOP_BYTES {
            self.gop.clear();
            self.gop_bytes = 0;
            self.valid = false;
        }
    }

    fn prefix(&self) -> Option<Arc<Vec<u8>>> {
        if self.header.is_empty() || !self.valid || self.gop.is_empty() {
            return None;
        }
        let mut bytes = Vec::with_capacity(
            self.header.len()
                + self
                    .metadata
                    .iter()
                    .chain(self.video_seq.iter())
                    .chain(self.audio_seq.iter())
                    .chain(self.gop.iter())
                    .map(|part| part.len())
                    .sum::<usize>(),
        );
        bytes.extend_from_slice(&self.header);
        for part in self
            .metadata
            .iter()
            .chain(self.video_seq.iter())
            .chain(self.audio_seq.iter())
            .chain(self.gop.iter())
        {
            bytes.extend_from_slice(part);
        }
        Some(Arc::new(bytes))
    }
}

enum WriterEvent {
    Failed(usize, String),
}

struct WriterHandle {
    sender: SyncSender<Arc<Vec<u8>>>,
    stop: Arc<AtomicBool>,
    thread: JoinHandle<()>,
}

struct WriterState {
    handle: Option<WriterHandle>,
    restarts: u32,
    retry_at: Option<Instant>,
    backoff: Duration,
    last_error: Option<String>,
    fatal: bool,
    recovered: bool,
}

impl WriterState {
    fn new() -> Self {
        Self {
            handle: None,
            restarts: 0,
            retry_at: None,
            backoff: RETRY_INITIAL,
            last_error: None,
            fatal: false,
            recovered: false,
        }
    }

    fn fail(&mut self, endpoint: &LiveEndpoint, error: String, now: Instant) {
        tracing::warn!(output = %endpoint.label, %error, "broadcast output failed");
        self.last_error = Some(error);
        if let Some(handle) = self.handle.take() {
            handle.stop.store(true, Ordering::Relaxed);
            drop(handle);
        }
        if !endpoint.retry {
            self.fatal = true;
            self.retry_at = None;
            return;
        }
        self.restarts += 1;
        self.recovered = true;
        if self.restarts >= MAX_RESTARTS {
            self.fatal = true;
            self.retry_at = None;
            return;
        }
        self.retry_at = Some(now + self.backoff);
        self.backoff = (self.backoff * 2).min(RETRY_MAX);
    }
}

fn broadcast_reader(
    mut stdout: impl Read,
    endpoints: Vec<LiveEndpoint>,
    status: Arc<Mutex<LiveStatus>>,
    encoder: String,
    done: Arc<AtomicBool>,
) {
    let (event_tx, event_rx) = mpsc::channel();
    let mut parser = FlvParser::new();
    let mut cache = FlvCache::default();
    let mut states: Vec<WriterState> = endpoints.iter().map(|_| WriterState::new()).collect();
    let mut video_count = 0u64;
    let mut buffer = [0u8; 64 * 1024];

    loop {
        let read = match stdout.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => read,
            Err(error) => {
                tracing::warn!(%error, "broadcast encoder read failed");
                break;
            }
        };
        let tags = match parser.push(&buffer[..read]) {
            Ok(tags) => tags,
            Err(error) => {
                tracing::error!(%error, "broadcast FLV parse failed");
                for (index, state) in states.iter_mut().enumerate() {
                    if state.handle.is_some() {
                        state.fail(&endpoints[index], error.clone(), Instant::now());
                    }
                }
                break;
            }
        };
        for tag in tags {
            cache.update(&tag, parser.header());
            if tag.kind == TagKind::Video {
                video_count += 1;
            }
            drain_events(&event_rx, &mut states, &endpoints);
            let tag_bytes = Arc::new(tag.bytes);
            for index in 0..states.len() {
                ensure_writer(index, &endpoints, &mut states, &cache, &event_tx);
                let Some(handle) = states[index].handle.as_ref() else {
                    continue;
                };
                match handle.sender.try_send(Arc::clone(&tag_bytes)) {
                    Ok(()) => {}
                    Err(TrySendError::Full(_)) | Err(TrySendError::Disconnected(_)) => {
                        if let Some(handle) = states[index].handle.take() {
                            handle.stop.store(true, Ordering::Relaxed);
                        }
                        states[index].fail(
                            &endpoints[index],
                            "muxer tertinggal atau berhenti".into(),
                            Instant::now(),
                        );
                    }
                }
            }
            if video_count.is_multiple_of(STATUS_EVERY_VIDEO_TAGS) {
                publish(&status, &endpoints, &states, &encoder, video_count);
            }
        }
    }

    for (index, state) in states.iter_mut().enumerate() {
        if let Some(handle) = state.handle.take() {
            handle.stop.store(true, Ordering::Relaxed);
            drop(handle.sender);
            if handle.thread.join().is_err() {
                state.fail(
                    &endpoints[index],
                    "muxer thread berhenti".into(),
                    Instant::now(),
                );
            }
        }
    }
    // A failure can arrive after the last tag, especially when an output fails
    // to open while the encoder is already at EOF.
    while let Ok(WriterEvent::Failed(index, error)) = event_rx.try_recv() {
        if let Some(state) = states.get_mut(index) {
            state.last_error = Some(error);
            if !endpoints[index].retry {
                state.fatal = true;
            }
        }
    }
    publish(&status, &endpoints, &states, &encoder, video_count);
    done.store(true, Ordering::Relaxed);
}

fn drain_events(
    events: &Receiver<WriterEvent>,
    states: &mut [WriterState],
    endpoints: &[LiveEndpoint],
) {
    while let Ok(WriterEvent::Failed(index, error)) = events.try_recv() {
        if let Some(state) = states.get_mut(index)
            && state.handle.is_some()
        {
            state.fail(&endpoints[index], error, Instant::now());
        }
    }
}

fn ensure_writer(
    index: usize,
    endpoints: &[LiveEndpoint],
    states: &mut [WriterState],
    cache: &FlvCache,
    events: &mpsc::Sender<WriterEvent>,
) {
    let Some(state) = states.get_mut(index) else {
        return;
    };
    if state.handle.is_some() || state.fatal {
        return;
    }
    let now = Instant::now();
    if state.retry_at.is_some_and(|deadline| now < deadline) {
        return;
    }
    let Some(prefix) = cache.prefix() else {
        return;
    };
    let endpoint = &endpoints[index];
    let Some(handle) = spawn_writer(index, endpoint, prefix, events) else {
        state.fail(endpoint, "muxer copy gagal dimulai".into(), Instant::now());
        return;
    };
    state.handle = Some(handle);
    state.retry_at = None;
    state.last_error = None;
    state.backoff = RETRY_INITIAL;
}

fn spawn_writer(
    index: usize,
    endpoint: &LiveEndpoint,
    prefix: Arc<Vec<u8>>,
    events: &mpsc::Sender<WriterEvent>,
) -> Option<WriterHandle> {
    let (sender, receiver) = mpsc::sync_channel(WRITER_QUEUE);
    let stop = Arc::new(AtomicBool::new(false));
    let thread_stop = Arc::clone(&stop);
    let target = endpoint.target.clone();
    let label = endpoint.label.clone();
    let event_tx = events.clone();
    let thread = std::thread::Builder::new()
        .name(format!("duocast-mux-{index}"))
        .spawn(move || {
            writer_loop(
                index,
                label,
                target,
                prefix,
                receiver,
                thread_stop,
                event_tx,
            );
        })
        .ok()?;
    Some(WriterHandle {
        sender,
        stop,
        thread,
    })
}

fn writer_loop(
    index: usize,
    label: String,
    target: OutputTarget,
    prefix: Arc<Vec<u8>>,
    receiver: Receiver<Arc<Vec<u8>>>,
    stop: Arc<AtomicBool>,
    events: mpsc::Sender<WriterEvent>,
) {
    let Some((mut child, mut stdin)) = spawn_copy(&target) else {
        tracing::warn!(index, %label, "broadcast copy could not start");
        let _ = events.send(WriterEvent::Failed(
            index,
            format!("{label}: ffmpeg copy gagal"),
        ));
        return;
    };
    let mut error = None;
    if let Err(write_error) = stdin.write_all(&prefix) {
        error = Some(format!("{label}: prefix gagal: {write_error}"));
    }
    while error.is_none() && !stop.load(Ordering::Relaxed) {
        match receiver.recv_timeout(Duration::from_millis(100)) {
            Ok(bytes) => {
                if let Err(write_error) = stdin.write_all(&bytes) {
                    error = Some(format!("{label}: tulis gagal: {write_error}"));
                }
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => match child.try_wait() {
                Ok(Some(status)) if !status.success() => {
                    error = Some(format!("{label}: muxer keluar dengan {status}"));
                }
                Ok(Some(_)) => {
                    error = Some(format!("{label}: muxer berhenti"));
                }
                _ => {}
            },
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    drop(stdin);
    if error.is_some() {
        let _ = child.kill();
    }
    match child.wait() {
        Ok(status) if !status.success() && !stop.load(Ordering::Relaxed) && error.is_none() => {
            error = Some(format!("{label}: muxer keluar dengan {status}"));
        }
        _ => {}
    }
    if let Some(error) = error
        && !stop.load(Ordering::Relaxed)
    {
        tracing::warn!(index, %error, "broadcast writer failed");
        let _ = events.send(WriterEvent::Failed(index, error));
    }
}

fn spawn_copy(target: &OutputTarget) -> Option<(Child, ChildStdin)> {
    let mut command = Command::new(ffmpeg_path());
    command.args([
        "-hide_banner",
        "-loglevel",
        "error",
        "-f",
        "flv",
        "-i",
        "pipe:0",
        "-c",
        "copy",
    ]);
    match target {
        OutputTarget::File(path) => {
            if let Some(parent) = path.parent()
                && !parent.as_os_str().is_empty()
            {
                std::fs::create_dir_all(parent).ok()?;
            }
            let (muxer, flags) = muxer_for_path(path);
            command.args(flags);
            command.args(["-y", "-f", muxer]).arg(path);
        }
        OutputTarget::Rtmp(url) => {
            command.args(["-f", "flv"]).arg(url);
        }
    }
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let stdin = child.stdin.take()?;
    Some((child, stdin))
}

fn publish(
    status: &Arc<Mutex<LiveStatus>>,
    endpoints: &[LiveEndpoint],
    states: &[WriterState],
    encoder: &str,
    video_count: u64,
) {
    let mut guard = lock_status(status);
    guard.outputs = endpoints
        .iter()
        .enumerate()
        .map(|(index, endpoint)| {
            let state = &states[index];
            OutputStatus {
                label: endpoint.label.clone(),
                kind: endpoint.kind,
                encoder: encoder.to_owned(),
                live: state.handle.is_some(),
                fatal: state.fatal,
                restarts: state.restarts,
                recovered: state.recovered,
                frames: video_count,
                last_error: state.last_error.clone(),
            }
        })
        .collect();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tag(kind: TagKind, keyframe: bool, sequence_header: bool, byte: u8) -> FlvTag {
        FlvTag {
            bytes: vec![byte; 16],
            kind,
            keyframe,
            sequence_header,
        }
    }

    #[test]
    fn cache_waits_for_a_keyframe_and_replays_headers() {
        let header = b"FLV\x01\x01\x00\x00\x00\x09\x00\x00\x00\x00";
        let mut cache = FlvCache::default();
        cache.update(&tag(TagKind::Video, false, true, 0x01), header);
        assert!(cache.prefix().is_none());
        cache.update(&tag(TagKind::Video, true, false, 0x02), header);
        cache.update(&tag(TagKind::Audio, false, false, 0x03), header);
        let prefix = cache.prefix().expect("prefix");
        assert!(prefix.starts_with(header));
        assert!(prefix.windows(16).any(|window| window == [0x01; 16]));
        assert!(prefix.windows(16).any(|window| window == [0x02; 16]));
        assert!(prefix.windows(16).any(|window| window == [0x03; 16]));
    }

    #[test]
    fn cache_invalidates_an_oversized_gop() {
        let header = b"FLV\x01\x01\x00\x00\x00\x09\x00\x00\x00\x00";
        let mut cache = FlvCache::default();
        cache.update(&tag(TagKind::Video, true, false, 0x02), header);
        let big = FlvTag {
            bytes: vec![0x04; MAX_GOP_BYTES + 1],
            kind: TagKind::Video,
            keyframe: false,
            sequence_header: false,
        };
        cache.update(&big, header);
        assert!(!cache.valid);
        assert!(cache.prefix().is_none());
    }
}

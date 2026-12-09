//! Host/Agent session runtime used by the desktop UI.
//!
//! The transport crate exposes async QUIC sessions; this crate owns a small
//! dedicated runtime per link and turns it into pollable events plus a latest
//! remote frame. The video payload is H.264 Annex B, encoded and decoded
//! in-process with OpenH264; the QUIC frame envelope is unchanged.

use std::collections::VecDeque;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

mod discovery;
pub use discovery::{DiscoveredHost, Discovery};

use duocast_audio::{JitterBuffer, Levels, OPUS_FRAME_SAMPLES, OpusCodec, levels};
use duocast_core::ids::{new_pair_code, new_room_id};
use duocast_protocol::{AudioFlags, ControlMessage, VideoFlags};
pub use duocast_transport::PAIRING_TTL;
use duocast_transport::{
    AgentConnectOptions, AgentSession, HostRoom, HostServer, JoinRoom, MediaPacket, PairRequest,
    PairingApprover, TransportError,
};
use openh264::OpenH264API;
use openh264::decoder::Decoder;
use openh264::encoder::{
    BitRate, Encoder, EncoderConfig, FrameRate, FrameType, IntraFramePeriod, RateControlMode,
    SpsPpsStrategy, UsageType,
};
use openh264::formats::{RgbaSliceU8, YUVBuffer, YUVSource};

pub const DEFAULT_BIND: &str = "0.0.0.0:47800";
pub const TARGET_FPS: u32 = 15;
pub const VIDEO_BITRATE_BPS: u32 = 4_000_000;
/// Video is held this long so it lines up with the audio jitter buffer.
pub const VIDEO_PRESENT_DELAY: Duration = Duration::from_millis(60);
pub const MIN_VIDEO_KBPS: u32 = 800;
pub const MAX_VIDEO_KBPS: u32 = VIDEO_BITRATE_BPS / 1_000;
const MAX_AUDIO_SAMPLES: usize = 48_000 * 2 * 2;
const LATENCY_UNSET: i64 = i64::MIN;

/// Small RTT/fps-driven bitrate controller for the Agent preview. It is
/// intentionally conservative: drop fast, recover slowly, and never below
/// [`MIN_VIDEO_KBPS`] or above [`MAX_VIDEO_KBPS`].
#[derive(Debug, Clone)]
struct AdaptiveBitrate {
    target_kbps: u32,
    stable_samples: u8,
    last_change: Instant,
}

impl AdaptiveBitrate {
    fn new(now: Instant) -> Self {
        Self {
            target_kbps: MAX_VIDEO_KBPS,
            stable_samples: 0,
            last_change: now,
        }
    }

    fn set_target(&mut self, kbps: u32, now: Instant) {
        self.target_kbps = kbps.clamp(MIN_VIDEO_KBPS, MAX_VIDEO_KBPS);
        self.stable_samples = 0;
        self.last_change = now;
    }

    fn observe(&mut self, now: Instant, rtt_ms: u32, fps: f32, actual_kbps: u32) -> Option<u32> {
        let overloaded = actual_kbps > 0 && actual_kbps > self.target_kbps * 115 / 100;
        let congested = rtt_ms > 120 || (fps > 0.0 && fps < 12.0) || overloaded;
        if congested {
            self.stable_samples = 0;
            if self.target_kbps > MIN_VIDEO_KBPS
                && now.duration_since(self.last_change) >= Duration::from_secs(2)
            {
                self.target_kbps = (self.target_kbps * 80 / 100).max(MIN_VIDEO_KBPS);
                self.last_change = now;
                return Some(self.target_kbps);
            }
            return None;
        }
        if rtt_ms < 60 && fps >= 14.0 {
            self.stable_samples = self.stable_samples.saturating_add(1);
            if self.stable_samples >= 5
                && self.target_kbps < MAX_VIDEO_KBPS
                && now.duration_since(self.last_change) >= Duration::from_secs(5)
            {
                self.target_kbps = (self.target_kbps * 110 / 100).min(MAX_VIDEO_KBPS);
                self.last_change = now;
                self.stable_samples = 0;
                return Some(self.target_kbps);
            }
        } else {
            self.stable_samples = 0;
        }
        None
    }
}

#[derive(Debug, thiserror::Error)]
pub enum SessionError {
    #[error("transport: {0}")]
    Transport(#[from] TransportError),
    #[error("h264: {0}")]
    H264(String),
    #[error("frame: {0}")]
    Frame(String),
    #[error("thread: {0}")]
    Thread(String),
}

#[derive(Debug, Clone)]
pub struct RemoteFrame {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    pub sequence: u64,
    pub bytes: usize,
    pub present_at: Instant,
}

#[derive(Debug, Clone)]
pub enum HostEvent {
    Listening {
        addr: SocketAddr,
    },
    PairRequest {
        id: u64,
        device: String,
        platform: String,
        remote: String,
        sas: String,
    },
    Ready {
        device: String,
        sas: String,
        resumed: bool,
    },
    Frame {
        sequence: u64,
        width: u32,
        height: u32,
        bytes: usize,
    },
    Latency {
        rtt_ms: u32,
    },
    PeerStats {
        bitrate_kbps: u32,
        fps: f32,
    },
    TargetBitrate {
        bitrate_kbps: u32,
    },
    Disconnected {
        reason: String,
    },
    Error(String),
}

#[derive(Debug, Clone)]
pub enum AgentEvent {
    Connected {
        sas: String,
        remote: String,
        host_name: String,
        resumed: bool,
        fingerprint: Option<String>,
        tls_pinned: bool,
    },
    FrameSent {
        frame_id: u32,
        width: u32,
        height: u32,
        bytes: usize,
        keyframe: bool,
    },
    KeyframeRequested {
        reason: String,
    },
    CertificateChanged,
    BitrateChanged {
        bitrate_kbps: u32,
    },
    Latency {
        rtt_ms: u32,
    },
    Reconnecting {
        attempt: usize,
        delay_ms: u64,
    },
    Disconnected {
        reason: String,
    },
    Error(String),
}

enum HostCommand {
    Approve(u64, bool),
    Stop,
}

struct UiApprover {
    events: Sender<HostEvent>,
    commands: Mutex<Receiver<HostCommand>>,
    next_id: AtomicU64,
}

impl PairingApprover for UiApprover {
    fn approve(&self, request: &PairRequest) -> bool {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        if self
            .events
            .send(HostEvent::PairRequest {
                id,
                device: request.device_name.clone(),
                platform: request.platform.clone(),
                remote: request.remote_addr.to_string(),
                sas: request.sas.clone(),
            })
            .is_err()
        {
            return false;
        }
        let commands = self
            .commands
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        loop {
            match commands.recv_timeout(Duration::from_secs(30)) {
                Ok(HostCommand::Approve(got, approved)) if got == id => return approved,
                Ok(HostCommand::Stop) => return false,
                Ok(_) => continue,
                Err(_) => return false,
            }
        }
    }
}

pub struct HostLink {
    pub room_id: String,
    pub pair_code: String,
    events: Receiver<HostEvent>,
    commands: Sender<HostCommand>,
    latest: Arc<Mutex<VecDeque<RemoteFrame>>>,
    audio_pcm: Arc<Mutex<VecDeque<f32>>>,
    audio_level: Arc<Mutex<Levels>>,
    audio_plc: Arc<AtomicU64>,
    clock_offset: Arc<AtomicI64>,
    video_latency: Arc<AtomicI64>,
    audio_latency: Arc<AtomicI64>,
    stop: Arc<AtomicBool>,
    keyframe_request: Arc<AtomicBool>,
    kick_peer: Arc<AtomicBool>,
    force_bitrate: Arc<AtomicU32>,
    thread: Option<JoinHandle<()>>,
}

impl HostLink {
    pub fn start(bind: SocketAddr) -> Result<Self, SessionError> {
        // Dev/automation override; production rooms use a random code.
        let pair_code = std::env::var("DUOCAST_PAIR_CODE")
            .ok()
            .filter(|code| code.len() == 6 && code.bytes().all(|byte| byte.is_ascii_digit()))
            .unwrap_or_else(new_pair_code);
        let room = HostRoom {
            room_id: new_room_id(),
            pair_code,
            host_name: host_name(),
        };
        Self::start_with_room(bind, room)
    }

    pub fn start_with_room(bind: SocketAddr, room: HostRoom) -> Result<Self, SessionError> {
        let (event_tx, event_rx) = mpsc::channel();
        let (command_tx, command_rx) = mpsc::channel();
        let latest = Arc::new(Mutex::new(VecDeque::new()));
        let audio_pcm = Arc::new(Mutex::new(VecDeque::with_capacity(MAX_AUDIO_SAMPLES)));
        let audio_level = Arc::new(Mutex::new(Levels::default()));
        let audio_plc = Arc::new(AtomicU64::new(0));
        let clock_offset = Arc::new(AtomicI64::new(0));
        let video_latency = Arc::new(AtomicI64::new(LATENCY_UNSET));
        let audio_latency = Arc::new(AtomicI64::new(LATENCY_UNSET));
        let stop = Arc::new(AtomicBool::new(false));
        let keyframe_request = Arc::new(AtomicBool::new(false));
        let kick_peer = Arc::new(AtomicBool::new(false));
        let force_bitrate = Arc::new(AtomicU32::new(0));
        let approver = Arc::new(UiApprover {
            events: event_tx.clone(),
            commands: Mutex::new(command_rx),
            next_id: AtomicU64::new(1),
        });
        let room_for_thread = room.clone();
        let latest_for_thread = Arc::clone(&latest);
        let audio_for_thread = Arc::clone(&audio_pcm);
        let audio_level_for_thread = Arc::clone(&audio_level);
        let audio_plc_for_thread = Arc::clone(&audio_plc);
        let clock_for_thread = Arc::clone(&clock_offset);
        let video_latency_for_thread = Arc::clone(&video_latency);
        let audio_latency_for_thread = Arc::clone(&audio_latency);
        let stop_for_thread = Arc::clone(&stop);
        let keyframe_for_thread = Arc::clone(&keyframe_request);
        let kick_for_thread = Arc::clone(&kick_peer);
        let bitrate_for_thread = Arc::clone(&force_bitrate);
        let thread = std::thread::Builder::new()
            .name("duocast-host-link".into())
            .spawn(move || {
                let runtime = match tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                {
                    Ok(runtime) => runtime,
                    Err(error) => {
                        let _ = event_tx.send(HostEvent::Error(error.to_string()));
                        return;
                    }
                };
                runtime.block_on(host_loop(
                    bind,
                    room_for_thread,
                    approver,
                    event_tx,
                    latest_for_thread,
                    audio_for_thread,
                    audio_level_for_thread,
                    audio_plc_for_thread,
                    clock_for_thread,
                    video_latency_for_thread,
                    audio_latency_for_thread,
                    stop_for_thread,
                    keyframe_for_thread,
                    kick_for_thread,
                    bitrate_for_thread,
                ));
            })
            .map_err(|error| SessionError::Thread(error.to_string()))?;

        Ok(Self {
            room_id: room.room_id,
            pair_code: room.pair_code,
            events: event_rx,
            commands: command_tx,
            latest,
            audio_pcm,
            audio_level,
            audio_plc,
            clock_offset,
            video_latency,
            audio_latency,
            stop,
            keyframe_request,
            kick_peer,
            force_bitrate,
            thread: Some(thread),
        })
    }

    pub fn request_keyframe(&self) {
        self.keyframe_request.store(true, Ordering::Release);
    }

    /// Force the Agent to a specific bitrate (kbps). `0` disables forcing.
    pub fn force_bitrate(&self, bitrate_kbps: u32) {
        self.force_bitrate.store(bitrate_kbps, Ordering::Release);
    }

    /// Drop the current Agent connection while the Host keeps listening. The
    /// Agent reconnects with its trusted-session token.
    pub fn kick_peer(&self) {
        self.kick_peer.store(true, Ordering::Release);
    }

    pub fn try_event(&self) -> Option<HostEvent> {
        self.events.try_recv().ok()
    }

    pub fn approve(&self, id: u64, approved: bool) {
        let _ = self.commands.send(HostCommand::Approve(id, approved));
    }

    pub fn take_frame(&self) -> Option<RemoteFrame> {
        self.take_frame_at(Instant::now())
    }

    /// Pop the oldest frame whose 60 ms presentation delay has elapsed.
    pub fn take_frame_at(&self, now: Instant) -> Option<RemoteFrame> {
        let mut queue = self
            .latest
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if queue.front().is_some_and(|frame| frame.present_at <= now) {
            queue.pop_front()
        } else {
            None
        }
    }

    /// Latest remote audio peak/RMS.
    pub fn audio_level(&self) -> Levels {
        *self
            .audio_level
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    /// Number of 20 ms frames concealed after packet loss.
    pub fn audio_plc_frames(&self) -> u64 {
        self.audio_plc.load(Ordering::Relaxed)
    }

    /// Estimated Agent-clock minus Host-clock offset in microseconds.
    pub fn clock_offset_us(&self) -> i64 {
        self.clock_offset.load(Ordering::Acquire)
    }

    /// Video arrival latency minus audio arrival latency, in microseconds.
    /// Positive means video arrived later than audio.
    pub fn av_skew_us(&self) -> Option<i64> {
        let video = self.video_latency.load(Ordering::Acquire);
        let audio = self.audio_latency.load(Ordering::Acquire);
        if video == LATENCY_UNSET || audio == LATENCY_UNSET {
            None
        } else {
            Some(video + VIDEO_PRESENT_DELAY.as_micros() as i64 - audio)
        }
    }

    /// Drain decoded remote audio: interleaved stereo f32 at 48 kHz.
    pub fn take_audio_pcm(&self) -> Vec<f32> {
        let mut ring = self
            .audio_pcm
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let samples: Vec<f32> = ring.iter().copied().collect();
        ring.clear();
        samples
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::Release);
        let _ = self.commands.send(HostCommand::Stop);
    }
}

impl Drop for HostLink {
    fn drop(&mut self) {
        self.stop();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn host_loop(
    bind: SocketAddr,
    room: HostRoom,
    approver: Arc<UiApprover>,
    events: Sender<HostEvent>,
    latest: Arc<Mutex<VecDeque<RemoteFrame>>>,
    audio_pcm: Arc<Mutex<VecDeque<f32>>>,
    audio_level: Arc<Mutex<Levels>>,
    audio_plc: Arc<AtomicU64>,
    clock_offset: Arc<AtomicI64>,
    video_latency: Arc<AtomicI64>,
    audio_latency: Arc<AtomicI64>,
    stop: Arc<AtomicBool>,
    keyframe_request: Arc<AtomicBool>,
    kick_peer: Arc<AtomicBool>,
    force_bitrate: Arc<AtomicU32>,
) {
    let advertise_room = room.clone();
    let server = match HostServer::bind(bind, room, approver) {
        Ok(server) => server,
        Err(error) => {
            let _ = events.send(HostEvent::Error(error.to_string()));
            return;
        }
    };
    let addr = match server.local_addr() {
        Ok(addr) => addr,
        Err(error) => {
            let _ = events.send(HostEvent::Error(error.to_string()));
            return;
        }
    };
    // Loopback test sessions do not advertise on the LAN.
    let mdns = if addr.ip().is_loopback() {
        None
    } else {
        discovery::advertise(
            &advertise_room.room_id,
            &advertise_room.host_name,
            addr.port(),
        )
    };
    if events.send(HostEvent::Listening { addr }).is_err() {
        return;
    }

    let mut sequence = 0u64;
    while !stop.load(Ordering::Acquire) {
        let accepted = tokio::select! {
            result = server.accept() => Some(result),
            _ = tokio::time::sleep(Duration::from_millis(500)) => None,
        };
        let Some(result) = accepted else {
            continue;
        };
        let Ok(mut session) = result else {
            if let Err(error) = result {
                let _ = events.send(HostEvent::Error(error.to_string()));
            }
            continue;
        };

        let _ = events.send(HostEvent::Ready {
            device: session.peer().device_name.clone(),
            sas: session.sas().to_owned(),
            resumed: session.is_resumed(),
        });
        let _ = session
            .send_control(&ControlMessage::RequestKeyframe {
                reason: "session_start".into(),
            })
            .await;
        let host_clock = Instant::now();
        if let Some((mut control_sender, mut control_receiver)) = session.split_control() {
            let events = events.clone();
            let stop = Arc::clone(&stop);
            let keyframe_request = Arc::clone(&keyframe_request);
            let force_bitrate = Arc::clone(&force_bitrate);
            let clock_offset = Arc::clone(&clock_offset);
            tokio::spawn(async move {
                let mut ticker = tokio::time::interval(Duration::from_secs(1));
                ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
                let mut adaptive = AdaptiveBitrate::new(Instant::now());
                let mut last_rtt_ms = 0u32;
                // (sent-at micros, wall clock) for the outstanding ping.
                let mut pending_ping: Option<(u64, Instant)> = None;
                loop {
                    tokio::select! {
                        _ = ticker.tick() => {
                            if stop.load(Ordering::Acquire) {
                                break;
                            }
                            if keyframe_request.swap(false, Ordering::AcqRel)
                                && control_sender
                                    .send(&ControlMessage::RequestKeyframe {
                                        reason: "host".into(),
                                    })
                                    .await
                                    .is_err()
                            {
                                break;
                            }
                            let forced = force_bitrate.swap(0, Ordering::AcqRel);
                            if forced > 0 {
                                let target = forced.clamp(MIN_VIDEO_KBPS, MAX_VIDEO_KBPS);
                                adaptive.set_target(target, Instant::now());
                                if control_sender
                                    .send(&ControlMessage::SetVideoBitrate {
                                        bitrate_kbps: target,
                                        reason: "host".into(),
                                    })
                                    .await
                                    .is_err()
                                {
                                    break;
                                }
                                let _ = events.send(HostEvent::TargetBitrate {
                                    bitrate_kbps: target,
                                });
                            }
                            let stale = pending_ping
                                .is_none_or(|(_, at)| at.elapsed() > Duration::from_secs(5));
                            if stale {
                                let t0 = host_clock.elapsed().as_micros() as u64;
                                if control_sender.send(&ControlMessage::Ping { t0 }).await.is_err() {
                                    break;
                                }
                                pending_ping = Some((t0, Instant::now()));
                            }
                        }
                        message = control_receiver.recv() => {
                            match message {
                                Ok(ControlMessage::Pong { t0, t1, t2 }) => {
                                    let now = host_clock.elapsed().as_micros() as u64;
                                    if pending_ping.is_some_and(|(sent, _)| sent == t0) {
                                        pending_ping = None;
                                    }
                                    let rtt_us = now
                                        .saturating_sub(t0)
                                        .saturating_sub(t2.saturating_sub(t1));
                                    let rtt_ms =
                                        u32::try_from(rtt_us / 1_000).unwrap_or(u32::MAX);
                                    last_rtt_ms = rtt_ms;
                                    clock_offset.store(
                                        clock_offset_us(t0, t1, t2, now),
                                        Ordering::Release,
                                    );
                                    let _ = events.send(HostEvent::Latency { rtt_ms });
                                    let _ = control_sender
                                        .send(&ControlMessage::Stats {
                                            rtt_ms,
                                            loss_pct: 0.0,
                                            send_bitrate_kbps: 0,
                                            fps: 0.0,
                                            queue_ms: 0,
                                        })
                                        .await;
                                }
                                Ok(ControlMessage::Ping { t0 }) => {
                                    let now = host_clock.elapsed().as_micros() as u64;
                                    if control_sender
                                        .send(&ControlMessage::Pong {
                                            t0,
                                            t1: now,
                                            t2: now,
                                        })
                                        .await
                                        .is_err()
                                    {
                                        break;
                                    }
                                }
                                Ok(ControlMessage::Stats {
                                    send_bitrate_kbps,
                                    fps,
                                    ..
                                }) => {
                                    if let Some(target) = adaptive.observe(
                                        Instant::now(),
                                        last_rtt_ms,
                                        fps,
                                        send_bitrate_kbps,
                                    ) {
                                        if control_sender
                                            .send(&ControlMessage::SetVideoBitrate {
                                                bitrate_kbps: target,
                                                reason: "adaptive".into(),
                                            })
                                            .await
                                            .is_err()
                                        {
                                            break;
                                        }
                                        let _ = events.send(HostEvent::TargetBitrate {
                                            bitrate_kbps: target,
                                        });
                                    }
                                    let _ = events.send(HostEvent::PeerStats {
                                        bitrate_kbps: send_bitrate_kbps,
                                        fps,
                                    });
                                }
                                Ok(_) => {}
                                Err(_) => break,
                            }
                        }
                    }
                }
            });
        }
        let mut decoder = match Decoder::new() {
            Ok(decoder) => decoder,
            Err(error) => {
                let _ = events.send(HostEvent::Error(format!("decoder H.264: {error}")));
                break;
            }
        };
        let mut audio_decoder = match OpusCodec::new() {
            Ok(codec) => Some(codec),
            Err(error) => {
                tracing::warn!(%error, "Opus decoder unavailable; remote audio disabled");
                None
            }
        };
        let mut audio_jitter = JitterBuffer::new(3);
        let media_clock = Instant::now();
        video_latency.store(LATENCY_UNSET, Ordering::Release);
        audio_latency.store(LATENCY_UNSET, Ordering::Release);
        let mut next_audio_seq: Option<u32> = None;
        if let Ok(mut ring) = audio_pcm.lock() {
            ring.clear();
        }
        audio_plc.store(0, Ordering::Relaxed);
        *audio_level
            .lock()
            .unwrap_or_else(|poison| poison.into_inner()) = Levels::default();
        let push_pcm = |pcm: &[f32]| {
            let level = levels(pcm);
            *audio_level
                .lock()
                .unwrap_or_else(|poison| poison.into_inner()) = level;
            let mut ring = audio_pcm
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            ring.extend(pcm.iter().copied());
            let excess = ring.len().saturating_sub(MAX_AUDIO_SAMPLES);
            if excess > 0 {
                let _ = ring.drain(..excess);
            }
        };
        loop {
            if stop.load(Ordering::Acquire) {
                session.close();
                break;
            }
            if kick_peer.swap(false, Ordering::AcqRel) {
                session.close();
                break;
            }
            let media = tokio::select! {
                result = session.recv_media() => Some(result),
                _ = tokio::time::sleep(Duration::from_millis(500)) => None,
            };
            match media {
                Some(Ok(MediaPacket::Video(header, payload))) => {
                    let actual_us = media_clock.elapsed().as_micros() as i64;
                    let mapped_us =
                        header.timestamp_us as i64 - clock_offset.load(Ordering::Acquire);
                    video_latency.store(actual_us - mapped_us, Ordering::Release);
                    match decoder.decode(&payload) {
                        Ok(Some(yuv)) => {
                            let (width, height) = yuv.dimensions();
                            let (Ok(width), Ok(height)) =
                                (u32::try_from(width), u32::try_from(height))
                            else {
                                let _ = events
                                    .send(HostEvent::Error("dimensi H.264 di luar batas".into()));
                                continue;
                            };
                            let mut rgba = vec![0u8; width as usize * height as usize * 4];
                            yuv.write_rgba8(&mut rgba);
                            sequence += 1;
                            let bytes = payload.len();
                            {
                                let mut queue =
                                    latest.lock().unwrap_or_else(|poison| poison.into_inner());
                                queue.push_back(RemoteFrame {
                                    width,
                                    height,
                                    rgba,
                                    sequence,
                                    bytes,
                                    present_at: Instant::now() + VIDEO_PRESENT_DELAY,
                                });
                                while queue.len() > 4 {
                                    queue.pop_front();
                                }
                            }
                            let _ = events.send(HostEvent::Frame {
                                sequence,
                                width,
                                height,
                                bytes,
                            });
                            tracing::debug!(
                                frame = header.frame_id,
                                width,
                                height,
                                bytes,
                                "remote H.264 frame decoded"
                            );
                        }
                        Ok(None) => {
                            tracing::trace!(
                                frame = header.frame_id,
                                "H.264 decoder needs more data"
                            );
                        }
                        Err(error) => {
                            let _ = events.send(HostEvent::Error(format!("decode H.264: {error}")));
                            keyframe_request.store(true, Ordering::Release);
                        }
                    }
                }
                Some(Ok(MediaPacket::Audio(header, payload))) => {
                    let actual_us = media_clock.elapsed().as_micros() as i64;
                    let mapped_us =
                        header.timestamp_us as i64 - clock_offset.load(Ordering::Acquire);
                    audio_latency.store(actual_us - mapped_us, Ordering::Release);
                    audio_jitter.push(header.seq, payload);
                    while let Some((seq, packet)) = audio_jitter.pop() {
                        let Some(codec) = audio_decoder.as_mut() else {
                            break;
                        };
                        if let Some(next) = next_audio_seq {
                            let missing = seq.saturating_sub(next).min(5);
                            for _ in 0..missing {
                                if let Ok(pcm) = codec.decode(&[]) {
                                    audio_plc.fetch_add(1, Ordering::Relaxed);
                                    push_pcm(pcm);
                                }
                            }
                        }
                        if next_audio_seq.is_none_or(|next| seq >= next) {
                            next_audio_seq = seq.checked_add(1);
                        }
                        match codec.decode(&packet) {
                            Ok(pcm) => push_pcm(pcm),
                            Err(error) => {
                                tracing::warn!(%error, "Opus decode failed");
                            }
                        }
                    }
                    tracing::trace!(seq = header.seq, "remote audio packet");
                }
                Some(Err(error)) => {
                    let _ = events.send(HostEvent::Disconnected {
                        reason: error.to_string(),
                    });
                    break;
                }
                None => {}
            }
        }
    }
    server.close();
    // Let the endpoint driver flush the CONNECTION_CLOSE before the runtime
    // and its UDP socket are torn down.
    tokio::time::sleep(Duration::from_millis(100)).await;
    if let Some(daemon) = &mdns {
        let _ = daemon.shutdown();
    }
}

struct InputFrame {
    width: u32,
    height: u32,
    rgba: Vec<u8>,
}

pub struct AgentLink {
    events: Receiver<AgentEvent>,
    input: Arc<Mutex<Option<InputFrame>>>,
    audio_input: Arc<Mutex<VecDeque<f32>>>,
    sas: Arc<Mutex<Option<String>>>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl AgentLink {
    pub fn connect(
        addr: SocketAddr,
        room_id: String,
        pair_code: String,
        device_name: impl Into<String>,
    ) -> Result<Self, SessionError> {
        Self::connect_with_pin(addr, room_id, pair_code, device_name, None)
    }

    /// Connect with a certificate fingerprint loaded from the trusted-device
    /// store. `None` starts trust-on-first-use.
    pub fn connect_with_pin(
        addr: SocketAddr,
        room_id: String,
        pair_code: String,
        device_name: impl Into<String>,
        pinned_cert: Option<String>,
    ) -> Result<Self, SessionError> {
        let (event_tx, event_rx) = mpsc::channel();
        let input = Arc::new(Mutex::new(None));
        let audio_input = Arc::new(Mutex::new(VecDeque::with_capacity(MAX_AUDIO_SAMPLES)));
        let sas = Arc::new(Mutex::new(None));
        let stop = Arc::new(AtomicBool::new(false));
        let input_for_thread = Arc::clone(&input);
        let audio_for_thread = Arc::clone(&audio_input);
        let sas_for_thread = Arc::clone(&sas);
        let stop_for_thread = Arc::clone(&stop);
        let device_name = device_name.into();
        let thread = std::thread::Builder::new()
            .name("duocast-agent-link".into())
            .spawn(move || {
                let runtime = match tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                {
                    Ok(runtime) => runtime,
                    Err(error) => {
                        let _ = event_tx.send(AgentEvent::Error(error.to_string()));
                        return;
                    }
                };
                runtime.block_on(agent_loop(
                    addr,
                    room_id,
                    pair_code,
                    device_name,
                    pinned_cert,
                    event_tx,
                    input_for_thread,
                    audio_for_thread,
                    sas_for_thread,
                    stop_for_thread,
                ));
            })
            .map_err(|error| SessionError::Thread(error.to_string()))?;

        Ok(Self {
            events: event_rx,
            input,
            audio_input,
            sas,
            stop,
            thread: Some(thread),
        })
    }

    pub fn try_event(&self) -> Option<AgentEvent> {
        self.events.try_recv().ok()
    }

    pub fn sas(&self) -> Option<String> {
        self.sas
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .clone()
    }

    /// Replace the latest frame to send. Calling this at capture cadence is
    /// fine; the link keeps only the newest frame and sends at [`TARGET_FPS`].
    pub fn submit_frame(&self, width: u32, height: u32, rgba: Vec<u8>) {
        *self
            .input
            .lock()
            .unwrap_or_else(|poison| poison.into_inner()) = Some(InputFrame {
            width,
            height,
            rgba,
        });
    }

    /// Queue interleaved stereo f32 at 48 kHz for the 20 ms Opus sender.
    pub fn submit_audio(&self, samples: Vec<f32>) {
        if samples.is_empty() {
            return;
        }
        let mut audio = self
            .audio_input
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        audio.extend(samples);
        let excess = audio.len().saturating_sub(MAX_AUDIO_SAMPLES);
        if excess > 0 {
            let _ = audio.drain(..excess);
        }
    }

    /// Drop queued audio without sending it.
    pub fn clear_audio(&self) {
        self.audio_input
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .clear();
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::Release);
    }
}

impl Drop for AgentLink {
    fn drop(&mut self) {
        self.stop();
        // Do not join: a send_video call can be blocked on the network. The
        // thread exits at its next interval tick and the process owns it.
        self.thread.take();
    }
}

#[allow(clippy::too_many_arguments)]
async fn agent_loop(
    addr: SocketAddr,
    room_id: String,
    pair_code: String,
    device_name: String,
    mut pinned_cert: Option<String>,
    events: Sender<AgentEvent>,
    input: Arc<Mutex<Option<InputFrame>>>,
    audio_input: Arc<Mutex<VecDeque<f32>>>,
    sas_slot: Arc<Mutex<Option<String>>>,
    stop: Arc<AtomicBool>,
) {
    let mut attempt = 0usize;
    let mut resume_token: Option<String> = None;
    loop {
        if stop.load(Ordering::Acquire) {
            return;
        }
        let connect = AgentSession::connect_with_options(
            addr,
            JoinRoom {
                room_id: room_id.clone(),
                pair_code: pair_code.clone(),
            },
            device_name.clone(),
            std::env::consts::OS,
            AgentConnectOptions {
                resume_token: resume_token.clone(),
                pinned_cert: pinned_cert.clone(),
            },
        )
        .await;
        match connect {
            Ok(mut session) => {
                attempt = 0;
                resume_token = session.resume_token().map(str::to_owned);
                if pinned_cert.is_none() {
                    pinned_cert = session.server_fingerprint().map(str::to_owned);
                }
                let resumed = session.is_resumed();
                let fingerprint = session.server_fingerprint().map(str::to_owned);
                let tls_pinned = session.is_tls_pinned();
                let host_name = session.host_name().to_owned();
                let sas = session.sas().to_owned();
                *sas_slot.lock().unwrap_or_else(|poison| poison.into_inner()) = Some(sas.clone());
                if events
                    .send(AgentEvent::Connected {
                        sas,
                        remote: addr.to_string(),
                        host_name,
                        resumed,
                        fingerprint,
                        tls_pinned,
                    })
                    .is_err()
                {
                    return;
                }
                let keyframe = Arc::new(AtomicBool::new(false));
                let video_bitrate = Arc::new(AtomicU32::new(MAX_VIDEO_KBPS));
                let (control_tx, mut control_rx) = tokio::sync::mpsc::unbounded_channel();
                if let Some(mut control) = session.take_control_receiver() {
                    let keyframe = Arc::clone(&keyframe);
                    let video_bitrate = Arc::clone(&video_bitrate);
                    let events = events.clone();
                    tokio::spawn(async move {
                        while let Ok(message) = control.recv().await {
                            match &message {
                                ControlMessage::RequestKeyframe { reason } => {
                                    keyframe.store(true, Ordering::Release);
                                    let _ = events.send(AgentEvent::KeyframeRequested {
                                        reason: reason.clone(),
                                    });
                                }
                                ControlMessage::Stats { rtt_ms, .. } if *rtt_ms > 0 => {
                                    let _ = events.send(AgentEvent::Latency { rtt_ms: *rtt_ms });
                                }
                                ControlMessage::SetVideoBitrate { bitrate_kbps, .. } => {
                                    video_bitrate.store(
                                        (*bitrate_kbps).clamp(MIN_VIDEO_KBPS, MAX_VIDEO_KBPS),
                                        Ordering::Release,
                                    );
                                }
                                _ => {}
                            }
                            if control_tx.send(message).is_err() {
                                break;
                            }
                        }
                    });
                }
                let session_result = run_agent_session(
                    &mut session,
                    &events,
                    &input,
                    &audio_input,
                    &stop,
                    &keyframe,
                    &video_bitrate,
                    &mut control_rx,
                )
                .await;
                if let Err(error) = session_result {
                    let _ = events.send(AgentEvent::Disconnected {
                        reason: error.to_string(),
                    });
                }
            }
            Err(TransportError::Rejected { code, message }) => {
                // The Host rejected the room/code or the user pressed Tolak;
                // retrying would hammer the approval gate.
                let _ = events.send(AgentEvent::Error(format!("{code}: {message}")));
                return;
            }
            Err(TransportError::CertificatePinMismatch) => {
                // The Host restarted with a new certificate or something is
                // impersonating it. Drop the pin and old resume token, warn,
                // then retry as a fresh pairing: the user must approve again.
                let _ = events.send(AgentEvent::CertificateChanged);
                pinned_cert = None;
                resume_token = None;
                // Fall through to the reconnect backoff.
            }
            Err(_) => {
                // Network/timeout: fall through to the reconnect backoff.
            }
        }
        if stop.load(Ordering::Acquire) {
            return;
        }
        let delay = reconnect_delay(attempt);
        attempt = (attempt + 1).min(4);
        if events
            .send(AgentEvent::Reconnecting {
                attempt,
                delay_ms: delay.as_millis() as u64,
            })
            .is_err()
        {
            return;
        }
        tokio::time::sleep(delay).await;
    }
}

#[allow(clippy::too_many_arguments)]
async fn run_agent_session(
    session: &mut AgentSession,
    events: &Sender<AgentEvent>,
    input: &Arc<Mutex<Option<InputFrame>>>,
    audio_input: &Arc<Mutex<VecDeque<f32>>>,
    stop: &Arc<AtomicBool>,
    keyframe: &Arc<AtomicBool>,
    video_bitrate: &Arc<AtomicU32>,
    control_rx: &mut tokio::sync::mpsc::UnboundedReceiver<ControlMessage>,
) -> Result<(), TransportError> {
    let started = Instant::now();
    let mut ticker = tokio::time::interval(Duration::from_millis(1_000 / u64::from(TARGET_FPS)));
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut audio_ticker = tokio::time::interval(Duration::from_millis(20));
    audio_ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut encoder = match new_h264_encoder(MAX_VIDEO_KBPS * 1_000) {
        Ok(encoder) => encoder,
        Err(error) => {
            let _ = events.send(AgentEvent::Error(error.to_string()));
            return Ok(());
        }
    };
    let mut opus = match OpusCodec::new() {
        Ok(codec) => Some(codec),
        Err(error) => {
            tracing::warn!(%error, "Opus encoder unavailable; audio disabled");
            None
        }
    };
    let mut audio_frames_sent: u64 = 0;
    let mut applied_bitrate_kbps = MAX_VIDEO_KBPS;
    let closed = session.closed();
    tokio::pin!(closed);
    let mut stats_window = Instant::now();
    let mut stats_frames = 0u32;
    let mut stats_bytes = 0u64;
    let mut control_open = true;
    loop {
        let mut video_due = false;
        let mut audio_due = false;
        tokio::select! {
            error = &mut closed => {
                return Err(error);
            }
            message = control_rx.recv(), if control_open => {
                match message {
                    Some(ControlMessage::Ping { t0 }) => {
                        let now = started.elapsed().as_micros() as u64;
                        let _ = session
                            .send_control(&ControlMessage::Pong { t0, t1: now, t2: now })
                            .await;
                    }
                    Some(_) => {}
                    None => control_open = false,
                }
                continue;
            }
            _ = ticker.tick() => {
                video_due = true;
            }
            _ = audio_ticker.tick() => {
                audio_due = true;
            }
        }
        if stop.load(Ordering::Acquire) {
            return Ok(());
        }
        if audio_due && let Some(codec) = opus.as_mut() {
            let mut pcm = vec![0.0f32; OPUS_FRAME_SAMPLES * 2];
            let mut queue = audio_input
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            let take = queue.len().min(pcm.len());
            for (target, sample) in pcm.iter_mut().zip(queue.drain(..take)) {
                *target = sample;
            }
            drop(queue);
            match codec.encode(&pcm) {
                Ok(packet) => {
                    let timestamp_us = audio_frames_sent * 1_000_000 / 48_000;
                    session.send_audio(AudioFlags::empty(), timestamp_us, packet)?;
                    audio_frames_sent += OPUS_FRAME_SAMPLES as u64;
                }
                Err(error) => {
                    tracing::warn!(%error, "Opus encode failed");
                }
            }
        }
        if !video_due {
            continue;
        }
        let target_kbps = video_bitrate
            .load(Ordering::Acquire)
            .clamp(MIN_VIDEO_KBPS, MAX_VIDEO_KBPS);
        if target_kbps != applied_bitrate_kbps {
            match new_h264_encoder(target_kbps * 1_000) {
                Ok(mut replacement) => {
                    replacement.force_intra_frame();
                    encoder = replacement;
                    let _ = events.send(AgentEvent::BitrateChanged {
                        bitrate_kbps: target_kbps,
                    });
                }
                Err(error) => {
                    tracing::warn!(%error, kbps = target_kbps, "encoder bitrate change failed");
                }
            }
            applied_bitrate_kbps = target_kbps;
        }
        let Some(frame) = input
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .take()
        else {
            continue;
        };
        let (Ok(width), Ok(height)) = (u16::try_from(frame.width), u16::try_from(frame.height))
        else {
            let _ = events.send(AgentEvent::Error("frame terlalu besar".into()));
            continue;
        };
        let (Ok(usize_width), Ok(usize_height)) =
            (usize::try_from(frame.width), usize::try_from(frame.height))
        else {
            let _ = events.send(AgentEvent::Error("dimensi frame tidak valid".into()));
            continue;
        };
        if usize_width % 2 != 0
            || usize_height % 2 != 0
            || frame.rgba.len() != usize_width * usize_height * 4
        {
            let _ = events.send(AgentEvent::Error(
                "frame H.264 harus genap dan ukuran RGBA harus cocok".into(),
            ));
            continue;
        }
        if keyframe.swap(false, Ordering::AcqRel) {
            encoder.force_intra_frame();
        }
        let source = RgbaSliceU8::new(&frame.rgba, (usize_width, usize_height));
        let yuv = YUVBuffer::from_rgb_source(source);
        let encoded = match encoder.encode(&yuv) {
            Ok(encoded) => encoded,
            Err(error) => {
                let _ = events.send(AgentEvent::Error(format!("encode H.264: {error}")));
                continue;
            }
        };
        let keyframe_frame = matches!(encoded.frame_type(), FrameType::IDR | FrameType::I);
        let flags = if keyframe_frame {
            VideoFlags::keyframe()
        } else {
            VideoFlags::empty()
        };
        let payload = encoded.to_vec();
        if payload.is_empty() {
            continue;
        }
        let timestamp_us = started.elapsed().as_micros() as u64;
        match session
            .send_video(flags, width, height, timestamp_us, &payload)
            .await
        {
            Ok(frame_id) => {
                let _ = events.send(AgentEvent::FrameSent {
                    frame_id,
                    width: frame.width,
                    height: frame.height,
                    bytes: payload.len(),
                    keyframe: keyframe_frame,
                });
                stats_frames += 1;
                stats_bytes += payload.len() as u64;
                if stats_window.elapsed() >= Duration::from_secs(1) {
                    let secs = stats_window.elapsed().as_secs_f64().max(0.001);
                    let bitrate_kbps = (stats_bytes as f64 * 8.0 / secs / 1_000.0) as u32;
                    let fps = stats_frames as f32 / secs as f32;
                    let _ = session
                        .send_control(&ControlMessage::Stats {
                            rtt_ms: 0,
                            loss_pct: 0.0,
                            send_bitrate_kbps: bitrate_kbps,
                            fps,
                            queue_ms: 0,
                        })
                        .await;
                    stats_window = Instant::now();
                    stats_frames = 0;
                    stats_bytes = 0;
                }
            }
            Err(error) => return Err(error),
        }
    }
}

fn clock_offset_us(t0: u64, t1: u64, t2: u64, t3: u64) -> i64 {
    let offset = ((i128::from(t1) - i128::from(t0)) + (i128::from(t2) - i128::from(t3))) / 2;
    offset.clamp(i128::from(i64::MIN), i128::from(i64::MAX)) as i64
}

fn reconnect_delay(attempt: usize) -> Duration {
    match attempt {
        0 => Duration::from_secs(1),
        1 => Duration::from_secs(2),
        2 => Duration::from_secs(4),
        _ => Duration::from_secs(8),
    }
}

fn host_name() -> String {
    std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .unwrap_or_else(|_| "DuoCast Host".to_owned())
}

fn new_h264_encoder(bitrate_bps: u32) -> Result<Encoder, SessionError> {
    let config = EncoderConfig::new()
        .usage_type(UsageType::ScreenContentRealTime)
        .bitrate(BitRate::from_bps(bitrate_bps))
        .max_frame_rate(FrameRate::from_hz(TARGET_FPS as f32))
        .rate_control_mode(RateControlMode::Bitrate)
        .skip_frames(true)
        .intra_frame_period(IntraFramePeriod::from_num_frames(TARGET_FPS * 2))
        .sps_pps_strategy(SpsPpsStrategy::ConstantId)
        .num_threads(2);
    Encoder::with_api_config(OpenH264API::from_source(), config)
        .map_err(|error| SessionError::H264(error.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wait_host(
        link: &HostLink,
        timeout: Duration,
        mut predicate: impl FnMut(&HostEvent) -> bool,
    ) -> HostEvent {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(event) = link.try_event()
                && predicate(&event)
            {
                return event;
            }
            assert!(Instant::now() < deadline, "host event timeout");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn wait_agent(
        link: &AgentLink,
        timeout: Duration,
        mut predicate: impl FnMut(&AgentEvent) -> bool,
    ) -> AgentEvent {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(event) = link.try_event()
                && predicate(&event)
            {
                return event;
            }
            assert!(Instant::now() < deadline, "agent event timeout");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn gradient(width: u32, height: u32) -> Vec<u8> {
        let mut rgba = Vec::with_capacity((width * height * 4) as usize);
        for y in 0..height {
            for x in 0..width {
                rgba.extend_from_slice(&[
                    (x * 255 / width.max(1)) as u8,
                    (y * 255 / height.max(1)) as u8,
                    160,
                    255,
                ]);
            }
        }
        rgba
    }

    #[test]
    fn host_and_agent_send_an_h264_frame() {
        let host = HostLink::start("127.0.0.1:0".parse().unwrap()).expect("host");
        let listening = wait_host(&host, Duration::from_secs(3), |event| {
            matches!(event, HostEvent::Listening { .. })
        });
        let HostEvent::Listening { addr } = listening else {
            unreachable!()
        };
        let agent = AgentLink::connect(
            addr,
            host.room_id.clone(),
            host.pair_code.clone(),
            "Laptop-Test",
        )
        .expect("agent");
        let request = wait_host(&host, Duration::from_secs(3), |event| {
            matches!(event, HostEvent::PairRequest { .. })
        });
        let HostEvent::PairRequest { id, sas, .. } = &request else {
            unreachable!()
        };
        assert_eq!(sas.len(), 6);
        host.approve(*id, true);
        wait_host(&host, Duration::from_secs(3), |event| {
            matches!(event, HostEvent::Ready { .. })
        });
        let connected = wait_agent(&agent, Duration::from_secs(3), |event| {
            matches!(event, AgentEvent::Connected { .. })
        });
        let AgentEvent::Connected { sas: agent_sas, .. } = connected else {
            unreachable!()
        };
        assert_eq!(&agent_sas, sas);

        agent.submit_frame(96, 54, gradient(96, 54));
        let frame_event = wait_host(&host, Duration::from_secs(3), |event| {
            matches!(event, HostEvent::Frame { .. })
        });
        let HostEvent::Frame {
            width,
            height,
            bytes,
            ..
        } = frame_event
        else {
            unreachable!()
        };
        assert_eq!((width, height), (96, 54));
        assert!(bytes > 0);
        let deadline = Instant::now() + Duration::from_secs(2);
        let frame = loop {
            if let Some(frame) = host.take_frame() {
                break frame;
            }
            assert!(
                Instant::now() < deadline,
                "frame did not leave the presentation delay"
            );
            std::thread::sleep(Duration::from_millis(10));
        };
        assert_eq!((frame.width, frame.height), (96, 54));
        assert_eq!(frame.rgba.len(), 96 * 54 * 4);

        // Drain the initial frame/request events, then ask for a fresh IDR.
        while agent.try_event().is_some() {}
        host.request_keyframe();
        let requested = wait_agent(&agent, Duration::from_secs(3), |event| {
            matches!(event, AgentEvent::KeyframeRequested { .. })
        });
        assert!(matches!(requested, AgentEvent::KeyframeRequested { .. }));
        agent.submit_frame(96, 54, gradient(96, 54));
        let sent = wait_agent(&agent, Duration::from_secs(3), |event| {
            matches!(
                event,
                AgentEvent::FrameSent {
                    keyframe: true,
                    frame_id,
                    ..
                } if *frame_id >= 1
            )
        });
        assert!(matches!(sent, AgentEvent::FrameSent { keyframe: true, .. }));

        // The Host pings once a second; the Agent answers and the Host turns
        // the round trip into a latency event.
        let latency = wait_host(&host, Duration::from_secs(4), |event| {
            matches!(event, HostEvent::Latency { .. })
        });
        let HostEvent::Latency { rtt_ms } = latency else {
            unreachable!()
        };
        assert!(rtt_ms < 1_000);

        // The Agent reports its send bitrate/fps about once a second.
        agent.submit_frame(96, 54, gradient(96, 54));
        let peer = wait_host(&host, Duration::from_secs(4), |event| {
            matches!(event, HostEvent::PeerStats { .. })
        });
        let HostEvent::PeerStats { bitrate_kbps, fps } = peer else {
            unreachable!()
        };
        assert!(bitrate_kbps > 0);
        assert!(fps > 0.0);
    }

    #[test]
    fn agent_resumes_without_a_second_approval() {
        let host = HostLink::start("127.0.0.1:0".parse().unwrap()).expect("host");
        let listening = wait_host(&host, Duration::from_secs(3), |event| {
            matches!(event, HostEvent::Listening { .. })
        });
        let HostEvent::Listening { addr } = listening else {
            unreachable!()
        };
        let agent = AgentLink::connect(
            addr,
            host.room_id.clone(),
            host.pair_code.clone(),
            "Laptop-Test",
        )
        .expect("agent");
        let request = wait_host(&host, Duration::from_secs(3), |event| {
            matches!(event, HostEvent::PairRequest { .. })
        });
        let HostEvent::PairRequest { id, .. } = request else {
            unreachable!()
        };
        host.approve(id, true);
        let ready = wait_host(&host, Duration::from_secs(3), |event| {
            matches!(event, HostEvent::Ready { .. })
        });
        assert!(matches!(ready, HostEvent::Ready { resumed: false, .. }));
        let connected = wait_agent(&agent, Duration::from_secs(3), |event| {
            matches!(event, AgentEvent::Connected { .. })
        });
        let AgentEvent::Connected {
            resumed,
            fingerprint,
            tls_pinned,
            ..
        } = connected
        else {
            unreachable!()
        };
        assert!(!resumed);
        assert!(!tls_pinned, "the first connection is TOFU");
        let fingerprint = fingerprint.expect("server fingerprint");

        // Drop the connection on the Host side without stopping the server.
        // The Agent reconnects with the token from the first approval, so the
        // Host must not ask for approval again.
        host.kick_peer();
        let resumed = wait_host(&host, Duration::from_secs(6), |event| {
            matches!(event, HostEvent::Ready { resumed: true, .. })
        });
        assert!(matches!(resumed, HostEvent::Ready { resumed: true, .. }));
        let reconnected = wait_agent(&agent, Duration::from_secs(6), |event| {
            matches!(event, AgentEvent::Connected { resumed: true, .. })
        });
        let AgentEvent::Connected {
            resumed,
            fingerprint: reconnected_fingerprint,
            tls_pinned,
            ..
        } = reconnected
        else {
            unreachable!()
        };
        assert!(resumed);
        assert!(
            tls_pinned,
            "the reconnect must verify the pinned certificate"
        );
        assert_eq!(
            reconnected_fingerprint.as_deref(),
            Some(fingerprint.as_str())
        );
    }

    #[test]
    fn wrong_saved_pin_falls_back_to_approval() {
        let host = HostLink::start("127.0.0.1:0".parse().unwrap()).expect("host");
        let listening = wait_host(&host, Duration::from_secs(3), |event| {
            matches!(event, HostEvent::Listening { .. })
        });
        let HostEvent::Listening { addr } = listening else {
            unreachable!()
        };
        let agent = AgentLink::connect_with_pin(
            addr,
            host.room_id.clone(),
            host.pair_code.clone(),
            "Laptop-Test",
            Some("00".repeat(32)),
        )
        .expect("agent");

        // The stale pin fails the TLS handshake. The Agent warns, drops the
        // pin and retries as trust-on-first-use, which reaches approval.
        wait_agent(&agent, Duration::from_secs(4), |event| {
            matches!(event, AgentEvent::CertificateChanged)
        });
        let request = wait_host(&host, Duration::from_secs(6), |event| {
            matches!(event, HostEvent::PairRequest { .. })
        });
        let HostEvent::PairRequest { id, .. } = request else {
            unreachable!()
        };
        host.approve(id, true);
        let connected = wait_agent(&agent, Duration::from_secs(4), |event| {
            matches!(event, AgentEvent::Connected { .. })
        });
        let AgentEvent::Connected {
            fingerprint,
            tls_pinned,
            ..
        } = connected
        else {
            unreachable!()
        };
        assert!(!tls_pinned);
        assert!(fingerprint.is_some());
    }

    #[test]
    fn clock_offset_maps_agent_timestamps_to_host() {
        let offset = clock_offset_us(1_000, 5_000, 5_000, 2_000);
        assert_eq!(offset, 3_500);
        assert_eq!(5_000 - offset, 1_500);
        assert_eq!(clock_offset_us(1_000, 1_000, 1_000, 1_000), 0);
    }

    #[test]
    fn adaptive_bitrate_drops_then_recovers() {
        let start = Instant::now();
        let mut adaptive = AdaptiveBitrate::new(start);
        assert_eq!(adaptive.target_kbps, MAX_VIDEO_KBPS);

        // The two-second cooldown blocks an immediate reaction.
        assert_eq!(
            adaptive.observe(start + Duration::from_secs(1), 200, 15.0, 3_900),
            None
        );
        assert_eq!(
            adaptive.observe(start + Duration::from_secs(3), 200, 15.0, 3_900),
            Some(3_200)
        );

        // Five stable samples after the cooldown raise the target by 10%.
        let mut now = start + Duration::from_secs(8);
        let mut result = None;
        for _ in 0..5 {
            now += Duration::from_millis(100);
            result = adaptive.observe(now, 10, 15.0, 3_000);
        }
        assert_eq!(result, Some(3_520));
    }

    #[test]
    fn host_forces_agent_bitrate() {
        let host = HostLink::start("127.0.0.1:0".parse().unwrap()).expect("host");
        let listening = wait_host(&host, Duration::from_secs(3), |event| {
            matches!(event, HostEvent::Listening { .. })
        });
        let HostEvent::Listening { addr } = listening else {
            unreachable!()
        };
        let agent = AgentLink::connect(
            addr,
            host.room_id.clone(),
            host.pair_code.clone(),
            "Laptop-Test",
        )
        .expect("agent");
        let request = wait_host(&host, Duration::from_secs(3), |event| {
            matches!(event, HostEvent::PairRequest { .. })
        });
        let HostEvent::PairRequest { id, .. } = request else {
            unreachable!()
        };
        host.approve(id, true);
        wait_agent(&agent, Duration::from_secs(3), |event| {
            matches!(event, AgentEvent::Connected { .. })
        });

        host.force_bitrate(1_200);
        let changed = wait_agent(&agent, Duration::from_secs(4), |event| {
            matches!(
                event,
                AgentEvent::BitrateChanged {
                    bitrate_kbps: 1_200
                }
            )
        });
        assert!(matches!(
            changed,
            AgentEvent::BitrateChanged {
                bitrate_kbps: 1_200
            }
        ));

        // The recreated encoder must still produce a decodable frame.
        agent.submit_frame(96, 54, gradient(96, 54));
        wait_host(&host, Duration::from_secs(3), |event| {
            matches!(event, HostEvent::Frame { .. })
        });
    }

    #[test]
    fn agent_sends_opus_audio_to_host() {
        use duocast_audio::{CHANNELS, SAMPLE_RATE, levels, tone_stereo};

        let host = HostLink::start("127.0.0.1:0".parse().unwrap()).expect("host");
        let listening = wait_host(&host, Duration::from_secs(3), |event| {
            matches!(event, HostEvent::Listening { .. })
        });
        let HostEvent::Listening { addr } = listening else {
            unreachable!()
        };
        let agent = AgentLink::connect(
            addr,
            host.room_id.clone(),
            host.pair_code.clone(),
            "Laptop-Test",
        )
        .expect("agent");
        let request = wait_host(&host, Duration::from_secs(3), |event| {
            matches!(event, HostEvent::PairRequest { .. })
        });
        let HostEvent::PairRequest { id, .. } = request else {
            unreachable!()
        };
        host.approve(id, true);
        wait_agent(&agent, Duration::from_secs(3), |event| {
            matches!(event, AgentEvent::Connected { .. })
        });

        let mut phase = 0.0;
        let mut tone = Vec::new();
        tone_stereo(440.0, 0.5, SAMPLE_RATE as usize, &mut tone, &mut phase);
        assert_eq!(tone.len(), SAMPLE_RATE as usize * CHANNELS);
        agent.submit_audio(tone);

        let deadline = Instant::now() + Duration::from_secs(5);
        let mut pcm = Vec::new();
        while pcm.len() < SAMPLE_RATE as usize * CHANNELS {
            pcm.extend(host.take_audio_pcm());
            assert!(Instant::now() < deadline, "remote audio timeout");
            std::thread::sleep(Duration::from_millis(10));
        }
        let received = levels(&pcm);
        assert!(received.rms > 0.2, "decoded RMS too low: {received:?}");
        assert!(host.audio_level().rms > 0.1);
    }

    #[test]
    fn agent_reconnects_after_host_restart() {
        let room = HostRoom {
            room_id: "RECONNECT123".into(),
            pair_code: "654321".into(),
            host_name: "Studio-PC".into(),
        };
        let host =
            HostLink::start_with_room("127.0.0.1:0".parse().unwrap(), room.clone()).expect("host");
        let listening = wait_host(&host, Duration::from_secs(5), |event| {
            matches!(event, HostEvent::Listening { .. })
        });
        let HostEvent::Listening { addr } = listening else {
            unreachable!()
        };
        let agent = AgentLink::connect(
            addr,
            room.room_id.clone(),
            room.pair_code.clone(),
            "Laptop-Test",
        )
        .expect("agent");
        let request = wait_host(&host, Duration::from_secs(5), |event| {
            matches!(event, HostEvent::PairRequest { .. })
        });
        let HostEvent::PairRequest { id, .. } = &request else {
            unreachable!()
        };
        host.approve(*id, true);
        wait_host(&host, Duration::from_secs(5), |event| {
            matches!(event, HostEvent::Ready { .. })
        });
        wait_agent(&agent, Duration::from_secs(5), |event| {
            matches!(event, AgentEvent::Connected { .. })
        });
        agent.submit_frame(96, 54, gradient(96, 54));
        wait_host(&host, Duration::from_secs(5), |event| {
            matches!(event, HostEvent::Frame { .. })
        });

        // Kill the Host; the Agent should enter its backoff loop.
        drop(host);
        wait_agent(&agent, Duration::from_secs(8), |event| {
            matches!(
                event,
                AgentEvent::Disconnected { .. } | AgentEvent::Reconnecting { .. }
            )
        });

        // Restart the same room on the same UDP address.
        let restart_started = Instant::now();
        let host2 = loop {
            match HostLink::start_with_room(addr, room.clone()) {
                Ok(host) => break host,
                Err(error) => {
                    assert!(
                        restart_started.elapsed() < Duration::from_secs(4),
                        "host restart bind: {error}"
                    );
                    std::thread::sleep(Duration::from_millis(50));
                }
            }
        };
        let request = wait_host(&host2, Duration::from_secs(10), |event| {
            matches!(event, HostEvent::PairRequest { .. })
        });
        let HostEvent::PairRequest { id, .. } = &request else {
            unreachable!()
        };
        host2.approve(*id, true);
        wait_host(&host2, Duration::from_secs(8), |event| {
            matches!(event, HostEvent::Ready { .. })
        });
        wait_agent(&agent, Duration::from_secs(8), |event| {
            matches!(event, AgentEvent::Connected { .. })
        });
        agent.submit_frame(96, 54, gradient(96, 54));
        let frame = wait_host(&host2, Duration::from_secs(8), |event| {
            matches!(event, HostEvent::Frame { .. })
        });
        let HostEvent::Frame { width, height, .. } = frame else {
            unreachable!()
        };
        assert_eq!((width, height), (96, 54));
    }

    #[test]
    fn host_rejects_pairing() {
        let host = HostLink::start("127.0.0.1:0".parse().unwrap()).expect("host");
        let listening = wait_host(&host, Duration::from_secs(3), |event| {
            matches!(event, HostEvent::Listening { .. })
        });
        let HostEvent::Listening { addr } = listening else {
            unreachable!()
        };
        let agent = AgentLink::connect(
            addr,
            host.room_id.clone(),
            host.pair_code.clone(),
            "Laptop-Test",
        )
        .expect("agent");
        let request = wait_host(&host, Duration::from_secs(3), |event| {
            matches!(event, HostEvent::PairRequest { .. })
        });
        let HostEvent::PairRequest { id, .. } = &request else {
            unreachable!()
        };
        host.approve(*id, false);
        let error = wait_agent(&agent, Duration::from_secs(3), |event| {
            matches!(event, AgentEvent::Error(_))
        });
        let AgentEvent::Error(message) = error else {
            unreachable!()
        };
        assert!(message.contains("PAIR_REJECTED"), "message={message}");
    }
}

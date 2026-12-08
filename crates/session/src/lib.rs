//! Host/Agent session runtime used by the desktop UI.
//!
//! The transport crate exposes async QUIC sessions; this crate owns a small
//! dedicated runtime per link and turns it into pollable events plus a latest
//! remote frame. The current video payload is JPEG (preview), not H.264: it
//! keeps the end-to-end screen path usable while the encoder lands.

use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use duocast_core::ids::{new_pair_code, new_room_id};
use duocast_protocol::VideoFlags;
use duocast_transport::{
    AgentSession, HostRoom, HostServer, JoinRoom, PairRequest, PairingApprover, TransportError,
};

pub const DEFAULT_BIND: &str = "0.0.0.0:47800";
pub const TARGET_FPS: u32 = 15;
pub const JPEG_QUALITY: u8 = 75;

#[derive(Debug, thiserror::Error)]
pub enum SessionError {
    #[error("transport: {0}")]
    Transport(#[from] TransportError),
    #[error("image: {0}")]
    Image(#[from] image::ImageError),
    #[error("thread: {0}")]
    Thread(String),
}

#[derive(Debug, Clone)]
pub struct RemoteFrame {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    pub sequence: u64,
    pub jpeg_bytes: usize,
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
    },
    Frame {
        sequence: u64,
        width: u32,
        height: u32,
        jpeg_bytes: usize,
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
    },
    FrameSent {
        frame_id: u32,
        width: u32,
        height: u32,
        jpeg_bytes: usize,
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
    latest: Arc<Mutex<Option<RemoteFrame>>>,
    stop: Arc<AtomicBool>,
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
        let (event_tx, event_rx) = mpsc::channel();
        let (command_tx, command_rx) = mpsc::channel();
        let latest = Arc::new(Mutex::new(None));
        let stop = Arc::new(AtomicBool::new(false));
        let approver = Arc::new(UiApprover {
            events: event_tx.clone(),
            commands: Mutex::new(command_rx),
            next_id: AtomicU64::new(1),
        });
        let room_for_thread = room.clone();
        let latest_for_thread = Arc::clone(&latest);
        let stop_for_thread = Arc::clone(&stop);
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
                    stop_for_thread,
                ));
            })
            .map_err(|error| SessionError::Thread(error.to_string()))?;

        Ok(Self {
            room_id: room.room_id,
            pair_code: room.pair_code,
            events: event_rx,
            commands: command_tx,
            latest,
            stop,
            thread: Some(thread),
        })
    }

    pub fn try_event(&self) -> Option<HostEvent> {
        self.events.try_recv().ok()
    }

    pub fn approve(&self, id: u64, approved: bool) {
        let _ = self.commands.send(HostCommand::Approve(id, approved));
    }

    pub fn take_frame(&self) -> Option<RemoteFrame> {
        self.latest
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .take()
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
    latest: Arc<Mutex<Option<RemoteFrame>>>,
    stop: Arc<AtomicBool>,
) {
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
        });
        loop {
            if stop.load(Ordering::Acquire) {
                break;
            }
            let video = tokio::select! {
                result = session.recv_video() => Some(result),
                _ = tokio::time::sleep(Duration::from_millis(500)) => None,
            };
            match video {
                Some(Ok((header, payload))) => match decode_jpeg(&payload) {
                    Ok((width, height, rgba)) => {
                        sequence += 1;
                        let bytes = payload.len();
                        *latest.lock().unwrap_or_else(|poison| poison.into_inner()) =
                            Some(RemoteFrame {
                                width,
                                height,
                                rgba,
                                sequence,
                                jpeg_bytes: bytes,
                            });
                        let _ = events.send(HostEvent::Frame {
                            sequence,
                            width,
                            height,
                            jpeg_bytes: bytes,
                        });
                        tracing::debug!(
                            frame = header.frame_id,
                            width,
                            height,
                            bytes,
                            "remote frame decoded"
                        );
                    }
                    Err(error) => {
                        let _ = events.send(HostEvent::Error(error.to_string()));
                    }
                },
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
}

struct InputFrame {
    width: u32,
    height: u32,
    rgba: Vec<u8>,
}

pub struct AgentLink {
    events: Receiver<AgentEvent>,
    input: Arc<Mutex<Option<InputFrame>>>,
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
        let (event_tx, event_rx) = mpsc::channel();
        let input = Arc::new(Mutex::new(None));
        let sas = Arc::new(Mutex::new(None));
        let stop = Arc::new(AtomicBool::new(false));
        let input_for_thread = Arc::clone(&input);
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
                    event_tx,
                    input_for_thread,
                    sas_for_thread,
                    stop_for_thread,
                ));
            })
            .map_err(|error| SessionError::Thread(error.to_string()))?;

        Ok(Self {
            events: event_rx,
            input,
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
    events: Sender<AgentEvent>,
    input: Arc<Mutex<Option<InputFrame>>>,
    sas_slot: Arc<Mutex<Option<String>>>,
    stop: Arc<AtomicBool>,
) {
    let session = AgentSession::connect(
        addr,
        JoinRoom { room_id, pair_code },
        device_name,
        std::env::consts::OS,
    )
    .await;
    let mut session = match session {
        Ok(session) => session,
        Err(error) => {
            let _ = events.send(AgentEvent::Error(error.to_string()));
            return;
        }
    };
    let sas = session.sas().to_owned();
    *sas_slot.lock().unwrap_or_else(|poison| poison.into_inner()) = Some(sas.clone());
    if events
        .send(AgentEvent::Connected {
            sas,
            remote: addr.to_string(),
        })
        .is_err()
    {
        return;
    }

    let started = Instant::now();
    let mut ticker = tokio::time::interval(Duration::from_millis(1_000 / u64::from(TARGET_FPS)));
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        ticker.tick().await;
        if stop.load(Ordering::Acquire) {
            break;
        }
        let Some(frame) = input
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .take()
        else {
            continue;
        };
        let jpeg = match encode_jpeg(&frame.rgba, frame.width, frame.height) {
            Ok(jpeg) => jpeg,
            Err(error) => {
                let _ = events.send(AgentEvent::Error(error.to_string()));
                continue;
            }
        };
        let (Ok(width), Ok(height)) = (u16::try_from(frame.width), u16::try_from(frame.height))
        else {
            let _ = events.send(AgentEvent::Error("frame terlalu besar".into()));
            continue;
        };
        let timestamp_us = started.elapsed().as_micros() as u64;
        match session
            .send_video(VideoFlags::keyframe(), width, height, timestamp_us, &jpeg)
            .await
        {
            Ok(frame_id) => {
                let _ = events.send(AgentEvent::FrameSent {
                    frame_id,
                    width: frame.width,
                    height: frame.height,
                    jpeg_bytes: jpeg.len(),
                });
            }
            Err(error) => {
                let _ = events.send(AgentEvent::Disconnected {
                    reason: error.to_string(),
                });
                break;
            }
        }
    }
}

fn host_name() -> String {
    std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .unwrap_or_else(|_| "DuoCast Host".to_owned())
}

fn encode_jpeg(rgba: &[u8], width: u32, height: u32) -> Result<Vec<u8>, SessionError> {
    if rgba.len() != width as usize * height as usize * 4 {
        return Err(SessionError::Thread("ukuran RGBA tidak cocok".into()));
    }
    let rgb: Vec<u8> = rgba
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|pixel| [pixel[0], pixel[1], pixel[2]])
        .collect();
    let mut out = Vec::new();
    let mut encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, JPEG_QUALITY);
    encoder.encode(&rgb, width, height, image::ExtendedColorType::Rgb8)?;
    Ok(out)
}

fn decode_jpeg(bytes: &[u8]) -> Result<(u32, u32, Vec<u8>), SessionError> {
    let image = image::load_from_memory_with_format(bytes, image::ImageFormat::Jpeg)?;
    let rgba = image.to_rgba8();
    Ok((rgba.width(), rgba.height(), rgba.into_raw()))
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
    fn host_and_agent_send_a_jpeg_frame() {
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
            jpeg_bytes,
            ..
        } = frame_event
        else {
            unreachable!()
        };
        assert_eq!((width, height), (96, 54));
        assert!(jpeg_bytes > 0);
        let frame = host.take_frame().expect("frame");
        assert_eq!((frame.width, frame.height), (96, 54));
        assert_eq!(frame.rgba.len(), 96 * 54 * 4);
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

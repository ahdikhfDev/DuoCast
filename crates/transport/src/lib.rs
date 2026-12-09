//! QUIC transport, pairing and encrypted session for DuoCast.
//!
//! This is the Phase 4 transport core:
//! - one QUIC connection per session (`quinn`, TLS 1.3, ALPN `duocast/1`);
//! - a six-digit room code gate before the Host approval;
//! - X25519 → HKDF → ChaCha20-Poly1305 for control and media;
//! - encrypted control messages and one uni stream per video frame.
//!
//! The video payload is currently a test payload. H.264 encoding/decoding and
//! the UI wiring are the next Phase 4 tasks; the framing and encryption are
//! already the final protocol shape.
//!
//! TLS uses a self-signed certificate. The first connection is
//! trust-on-first-use, authenticated end-to-end by the code + SAS + Host
//! approval; later connections must present the pinned leaf certificate.

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use duocast_protocol::control::{ControlMessage, decode_frame, encode_frame};
use duocast_protocol::crypto::{CipherState, Direction, KeyPair, SessionCipher, SessionKeys};
use duocast_protocol::media::{
    AudioFlags, AudioHeader, AudioPacket, MAX_VIDEO_PAYLOAD, NONCE_LEN, TAG_LEN, VIDEO_HEADER_LEN,
    VideoFlags, VideoFrame, VideoHeader,
};
use duocast_protocol::{MAX_CONTROL_MESSAGE, PROTOCOL_VERSION, ReplayWindow};
use quinn::crypto::rustls::{QuicClientConfig, QuicServerConfig};
use quinn::rustls;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use sha2::{Digest, Sha256};
use tokio::time::timeout;
use tracing::{info, warn};

pub const DEFAULT_LAN_PORT: u16 = 47_800;
pub const PAIRING_TTL: Duration = Duration::from_secs(10 * 60);
pub const RATE_LIMIT_WINDOW: Duration = Duration::from_secs(10 * 60);
pub const MAX_PAIR_ATTEMPTS: usize = 5;
pub const PAIR_BLOCK_DURATION: Duration = Duration::from_secs(10 * 60);
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);
const CONTROL_AAD: &[u8] = b"duocast/control/v1";
const TLS_SERVER_NAME: &str = "duocast.local";

#[derive(Debug, thiserror::Error)]
pub enum TransportError {
    #[error("endpoint: {0}")]
    Endpoint(String),
    #[error("TLS: {0}")]
    Tls(String),
    #[error("QUIC: {0}")]
    Quic(#[from] quinn::ConnectionError),
    #[error("QUIC connect: {0}")]
    Connect(#[from] quinn::ConnectError),
    #[error("sertifikat Host tidak cocok dengan pin")]
    CertificatePinMismatch,
    #[error("stream: {0}")]
    Stream(String),
    #[error("datagram: {0}")]
    Datagram(String),
    #[error("protocol: {0}")]
    Protocol(#[from] duocast_protocol::ProtocolError),
    #[error("handshake timeout: {0}")]
    Timeout(&'static str),
    #[error("handshake ditolak: {code}: {message}")]
    Rejected { code: String, message: String },
    #[error("pairing: {0}")]
    Pairing(String),
    #[error("frame video replay/duplikat: {0}")]
    Replay(u32),
    #[error("sesi ditutup")]
    Closed,
    #[error("base64: {0}")]
    Base64(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostRoom {
    pub room_id: String,
    pub pair_code: String,
    pub host_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JoinRoom {
    pub room_id: String,
    pub pair_code: String,
}

/// Optional trust state for an Agent connection.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AgentConnectOptions {
    /// Token from a previous approval; lets the Host skip the approval dialog.
    pub resume_token: Option<String>,
    /// SHA-256 hex fingerprint of the Host leaf certificate. When set, the
    /// TLS handshake fails unless the Host presents exactly this certificate.
    /// When empty, the first certificate is accepted trust-on-first-use and
    /// the caller can pin its fingerprint for later reconnects.
    pub pinned_cert: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairRequest {
    pub device_name: String,
    pub platform: String,
    pub remote_addr: SocketAddr,
    pub sas: String,
    pub agent_public: String,
}

/// Approval is the security gate. The UI supplies a channel-backed approver;
/// tests use [`AutoApprover`].
pub trait PairingApprover: Send + Sync {
    fn approve(&self, request: &PairRequest) -> bool;
}

#[derive(Debug, Clone, Copy)]
pub struct AutoApprover {
    pub approved: bool,
}

impl PairingApprover for AutoApprover {
    fn approve(&self, _request: &PairRequest) -> bool {
        self.approved
    }
}

#[derive(Default)]
struct AttemptState {
    failures: Vec<Instant>,
    blocked_until: Option<Instant>,
}

pub struct HostServer {
    endpoint: quinn::Endpoint,
    room: HostRoom,
    approver: Arc<dyn PairingApprover>,
    expires_at: Instant,
    attempts: Mutex<HashMap<IpAddr, AttemptState>>,
    resume_token: String,
}

impl HostServer {
    pub fn bind(
        addr: SocketAddr,
        room: HostRoom,
        approver: Arc<dyn PairingApprover>,
    ) -> Result<Self, TransportError> {
        Self::bind_with_ttl(addr, room, approver, PAIRING_TTL)
    }

    /// Test/embedding hook for a shorter room lifetime.
    pub fn bind_with_ttl(
        addr: SocketAddr,
        room: HostRoom,
        approver: Arc<dyn PairingApprover>,
        ttl: Duration,
    ) -> Result<Self, TransportError> {
        let certified = rcgen::generate_simple_self_signed(vec![TLS_SERVER_NAME.to_owned()])
            .map_err(|error| TransportError::Tls(error.to_string()))?;
        let cert = CertificateDer::from(certified.cert.der().to_vec());
        let key =
            PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(certified.key_pair.serialize_der()));

        let provider = crypto_provider();
        let mut crypto = rustls::ServerConfig::builder_with_provider(provider)
            .with_protocol_versions(&[&rustls::version::TLS13])
            .map_err(|error| TransportError::Tls(error.to_string()))?
            .with_no_client_auth()
            .with_single_cert(vec![cert], key)
            .map_err(|error| TransportError::Tls(error.to_string()))?;
        crypto.alpn_protocols = vec![duocast_protocol::ALPN.as_bytes().to_vec()];

        let mut server_config = quinn::ServerConfig::with_crypto(Arc::new(
            QuicServerConfig::try_from(crypto)
                .map_err(|error| TransportError::Tls(error.to_string()))?,
        ));
        server_config.transport = transport_config();

        let endpoint = quinn::Endpoint::server(server_config, addr)
            .map_err(|error| TransportError::Endpoint(error.to_string()))?;
        info!(
            room = %room.room_id,
            addr = %endpoint.local_addr().map_err(|error| TransportError::Endpoint(error.to_string()))?,
            "pairing server listening"
        );
        Ok(Self {
            endpoint,
            room,
            approver,
            expires_at: Instant::now() + ttl,
            attempts: Mutex::new(HashMap::new()),
            resume_token: new_resume_token(),
        })
    }

    pub fn local_addr(&self) -> Result<SocketAddr, TransportError> {
        self.endpoint
            .local_addr()
            .map_err(|error| TransportError::Endpoint(error.to_string()))
    }

    pub fn room(&self) -> &HostRoom {
        &self.room
    }

    pub fn close(&self) {
        self.endpoint.close(0u32.into(), b"shutdown");
    }

    /// The token a previously approved Agent can use to skip the approval
    /// dialog while this Host process is alive.
    pub fn resume_token(&self) -> &str {
        &self.resume_token
    }

    fn is_blocked(&self, ip: IpAddr) -> bool {
        let now = Instant::now();
        let mut attempts = self
            .attempts
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if let Some(state) = attempts.get_mut(&ip)
            && let Some(until) = state.blocked_until
        {
            if now < until {
                return true;
            }
            state.blocked_until = None;
        }
        false
    }

    fn record_failure(&self, ip: IpAddr) -> bool {
        let now = Instant::now();
        let mut attempts = self
            .attempts
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let state = attempts.entry(ip).or_default();
        state
            .failures
            .retain(|attempt| now.duration_since(*attempt) < RATE_LIMIT_WINDOW);
        state.failures.push(now);
        if state.failures.len() >= MAX_PAIR_ATTEMPTS {
            state.blocked_until = Some(now + PAIR_BLOCK_DURATION);
            state.failures.clear();
            true
        } else {
            false
        }
    }

    fn clear_failures(&self, ip: IpAddr) {
        self.attempts
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .remove(&ip);
    }

    pub async fn accept(&self) -> Result<HostSession, TransportError> {
        let Some(incoming) = self.endpoint.accept().await else {
            return Err(TransportError::Closed);
        };
        let connection = timeout(HANDSHAKE_TIMEOUT, incoming)
            .await
            .map_err(|_| TransportError::Timeout("quic connect"))?
            .map_err(|error| TransportError::Endpoint(error.to_string()))?;
        info!(remote = %connection.remote_address(), "agent connected");

        let (mut send, mut recv) = timeout(HANDSHAKE_TIMEOUT, connection.accept_bi())
            .await
            .map_err(|_| TransportError::Timeout("control stream"))?
            .map_err(|error| TransportError::Stream(error.to_string()))?;

        let hello = timeout(HANDSHAKE_TIMEOUT, read_plain(&mut recv))
            .await
            .map_err(|_| TransportError::Timeout("hello"))??;
        let ControlMessage::Hello {
            proto,
            room_id,
            device_name,
            platform,
            pubkey,
            pair_code,
            resume_token,
        } = hello
        else {
            let error = reject(&mut send, "PROTOCOL_MISMATCH", "hello tidak valid").await;
            return Err(error);
        };

        if proto != PROTOCOL_VERSION {
            return Err(reject(
                &mut send,
                "PROTOCOL_MISMATCH",
                &format!("versi {proto}, Host memakai {PROTOCOL_VERSION}"),
            )
            .await);
        }
        let remote_ip = connection.remote_address().ip();
        if self.is_blocked(remote_ip) {
            return Err(reject(
                &mut send,
                "RATE_LIMITED",
                "Terlalu banyak percobaan. Coba lagi dalam 10 menit.",
            )
            .await);
        }
        if !room_id.is_empty() && room_id != self.room.room_id {
            self.record_failure(remote_ip);
            return Err(reject(&mut send, "ROOM_NOT_FOUND", "room tidak cocok").await);
        }
        // A trusted resume bypasses both the pairing-code window and the
        // approval dialog; the token is only issued after a manual approval
        // and dies with this Host process.
        let resumed = resume_token_matches(&self.resume_token, resume_token.as_deref());
        if !resumed {
            if Instant::now() >= self.expires_at {
                return Err(reject(
                    &mut send,
                    "ROOM_EXPIRED",
                    "Kode pairing sudah kedaluwarsa; buat kode baru di Host.",
                )
                .await);
            }
            if pair_code != self.room.pair_code {
                warn!(room = %room_id, "wrong pairing code");
                let blocked = self.record_failure(remote_ip);
                return Err(if blocked {
                    reject(
                        &mut send,
                        "RATE_LIMITED",
                        "Terlalu banyak percobaan. Coba lagi dalam 10 menit.",
                    )
                    .await
                } else {
                    reject(&mut send, "UNAUTHORIZED", "kode pairing salah").await
                });
            }
        }
        self.clear_failures(remote_ip);
        // A manual IP + code join has no room id yet; the Host supplies it in
        // HelloAck so both sides use the same HKDF salt.
        let effective_room = self.room.room_id.clone();

        let agent_public = decode_public_key(&pubkey)?;
        let host_key = KeyPair::generate();
        let shared = host_key.diffie_hellman(agent_public);
        let keys = SessionKeys::derive(
            &effective_room,
            host_key.public_bytes(),
            agent_public,
            shared,
        )?;
        let sas = keys.sas();

        let hello_ack = ControlMessage::HelloAck {
            proto: PROTOCOL_VERSION,
            host_name: self.room.host_name.clone(),
            pubkey: host_key.public_base64(),
            sas: sas.clone(),
            room_id: effective_room,
        };
        timeout(HANDSHAKE_TIMEOUT, write_plain(&mut send, &hello_ack))
            .await
            .map_err(|_| TransportError::Timeout("hello_ack"))??;

        let request = PairRequest {
            device_name: device_name.clone(),
            platform: platform.clone(),
            remote_addr: connection.remote_address(),
            sas: sas.clone(),
            agent_public: agent_public_base64(&agent_public),
        };
        if !resumed {
            if !self.approver.approve(&request) {
                return Err(reject(&mut send, "PAIR_REJECTED", "Host menolak pairing").await);
            }
        } else {
            info!(device = %device_name, "resumed trusted session");
        }

        timeout(
            HANDSHAKE_TIMEOUT,
            write_plain(
                &mut send,
                &ControlMessage::Approve {
                    approved: true,
                    resume_token: Some(self.resume_token.clone()),
                    resumed,
                },
            ),
        )
        .await
        .map_err(|_| TransportError::Timeout("approve"))??;

        let control = ControlChannel::new(
            send,
            recv,
            CipherState::new(SessionCipher::new(
                keys.control_key(),
                Direction::HostToAgent,
            )?),
            SessionCipher::new(keys.control_key(), Direction::AgentToHost)?,
        );
        let video = SessionCipher::new(keys.video_key(), Direction::AgentToHost)?;
        let audio = SessionCipher::new(keys.audio_key(), Direction::AgentToHost)?;
        info!(device = %device_name, sas = %sas, "pairing approved");

        Ok(HostSession {
            connection,
            control,
            video,
            audio,
            replay: ReplayWindow::new(),
            audio_replay: ReplayWindow::new(),
            peer: request,
            sas,
            resumed,
        })
    }
}

pub struct AgentSession {
    connection: quinn::Connection,
    control: ControlChannel,
    video: SessionCipher,
    audio: SessionCipher,
    next_frame_id: u32,
    next_audio_seq: u32,
    sas: String,
    host_name: String,
    resume_token: Option<String>,
    resumed: bool,
    server_fingerprint: Option<String>,
    tls_pinned: bool,
}

impl AgentSession {
    pub async fn connect(
        addr: SocketAddr,
        room: JoinRoom,
        device_name: impl Into<String>,
        platform: impl Into<String>,
    ) -> Result<Self, TransportError> {
        Self::connect_with_options(
            addr,
            room,
            device_name,
            platform,
            AgentConnectOptions::default(),
        )
        .await
    }

    /// Connect with the resume token issued by a previous approval. When the
    /// Host still knows the token, it skips the approval dialog.
    pub async fn connect_with_resume(
        addr: SocketAddr,
        room: JoinRoom,
        device_name: impl Into<String>,
        platform: impl Into<String>,
        resume_token: Option<String>,
    ) -> Result<Self, TransportError> {
        Self::connect_with_options(
            addr,
            room,
            device_name,
            platform,
            AgentConnectOptions {
                resume_token,
                pinned_cert: None,
            },
        )
        .await
    }

    /// Connect with a resume token and/or a pinned Host certificate.
    pub async fn connect_with_options(
        addr: SocketAddr,
        room: JoinRoom,
        device_name: impl Into<String>,
        platform: impl Into<String>,
        options: AgentConnectOptions,
    ) -> Result<Self, TransportError> {
        let tls_pinned = options.pinned_cert.is_some();
        let mut endpoint = quinn::Endpoint::client("0.0.0.0:0".parse().expect("client bind addr"))
            .map_err(|error| TransportError::Endpoint(error.to_string()))?;
        let (client_config, pin_mismatch) = client_config(options.pinned_cert.as_deref())?;
        endpoint.set_default_client_config(client_config);

        let connecting = endpoint
            .connect(addr, TLS_SERVER_NAME)
            .map_err(TransportError::Connect)?;
        let connection = match timeout(HANDSHAKE_TIMEOUT, connecting).await {
            Err(_) => return Err(TransportError::Timeout("quic connect")),
            Ok(Err(error)) => {
                if pin_mismatch.load(Ordering::Acquire) {
                    return Err(TransportError::CertificatePinMismatch);
                }
                return Err(TransportError::Quic(error));
            }
            Ok(Ok(connection)) => connection,
        };
        let server_fingerprint = peer_certificate_fingerprint(&connection);

        let (mut send, mut recv) = timeout(HANDSHAKE_TIMEOUT, connection.open_bi())
            .await
            .map_err(|_| TransportError::Timeout("control stream"))?
            .map_err(|error| TransportError::Stream(error.to_string()))?;

        let agent_key = KeyPair::generate();
        let hello = ControlMessage::Hello {
            proto: PROTOCOL_VERSION,
            room_id: room.room_id.clone(),
            device_name: device_name.into(),
            platform: platform.into(),
            pubkey: agent_key.public_base64(),
            pair_code: room.pair_code,
            resume_token: options.resume_token,
        };
        timeout(HANDSHAKE_TIMEOUT, write_plain(&mut send, &hello))
            .await
            .map_err(|_| TransportError::Timeout("hello"))??;

        let hello_ack = timeout(HANDSHAKE_TIMEOUT, read_plain(&mut recv))
            .await
            .map_err(|_| TransportError::Timeout("hello_ack"))??;
        let (host_public, sas, effective_room, host_name) = match hello_ack {
            ControlMessage::HelloAck {
                proto,
                host_name,
                pubkey,
                sas,
                room_id,
            } => {
                if proto != PROTOCOL_VERSION {
                    return Err(TransportError::Pairing(format!(
                        "versi Host {proto}, Agent memakai {PROTOCOL_VERSION}"
                    )));
                }
                let room = if room_id.is_empty() {
                    room.room_id.clone()
                } else {
                    room_id
                };
                if room.is_empty() {
                    return Err(TransportError::Pairing("Host tidak memberi room".into()));
                }
                (decode_public_key(&pubkey)?, sas, room, host_name)
            }
            ControlMessage::Reject { code, message } => {
                return Err(TransportError::Rejected { code, message });
            }
            other => {
                return Err(TransportError::Pairing(format!(
                    "Host tidak mengirim hello_ack: {}",
                    other.type_name()
                )));
            }
        };
        let shared = agent_key.diffie_hellman(host_public);
        let keys = SessionKeys::derive(
            &effective_room,
            host_public,
            agent_key.public_bytes(),
            shared,
        )?;
        let computed_sas = keys.sas();
        if computed_sas != sas {
            return Err(TransportError::Pairing("SAS Host tidak cocok".into()));
        }

        let approval = timeout(HANDSHAKE_TIMEOUT, read_plain(&mut recv))
            .await
            .map_err(|_| TransportError::Timeout("approval"))??;
        let (issued_token, resumed) = match approval {
            ControlMessage::Approve {
                approved: true,
                resume_token,
                resumed,
            } => (resume_token, resumed),
            ControlMessage::Reject { code, message } => {
                return Err(TransportError::Rejected { code, message });
            }
            ControlMessage::Approve {
                approved: false, ..
            } => {
                return Err(TransportError::Rejected {
                    code: "PAIR_REJECTED".into(),
                    message: "Host menolak pairing".into(),
                });
            }
            other => {
                return Err(TransportError::Pairing(format!(
                    "pesan approval tidak dikenal: {}",
                    other.type_name()
                )));
            }
        };

        let control = ControlChannel::new(
            send,
            recv,
            CipherState::new(SessionCipher::new(
                keys.control_key(),
                Direction::AgentToHost,
            )?),
            SessionCipher::new(keys.control_key(), Direction::HostToAgent)?,
        );
        let video = SessionCipher::new(keys.video_key(), Direction::AgentToHost)?;
        let audio = SessionCipher::new(keys.audio_key(), Direction::AgentToHost)?;
        info!(sas = %computed_sas, "pairing accepted");

        Ok(Self {
            connection,
            control,
            video,
            audio,
            next_frame_id: 0,
            next_audio_seq: 0,
            sas: computed_sas,
            host_name,
            resume_token: issued_token,
            resumed,
            server_fingerprint,
            tls_pinned,
        })
    }

    pub fn sas(&self) -> &str {
        &self.sas
    }

    pub fn host_name(&self) -> &str {
        &self.host_name
    }

    /// SHA-256 hex of the Host's leaf certificate, observed in this session.
    pub fn server_fingerprint(&self) -> Option<&str> {
        self.server_fingerprint.as_deref()
    }

    /// True when this connection was verified against a pinned certificate.
    pub fn is_tls_pinned(&self) -> bool {
        self.tls_pinned
    }

    /// Token to present on a later reconnect, issued by the Host approval.
    pub fn resume_token(&self) -> Option<&str> {
        self.resume_token.as_deref()
    }

    /// True when this connection skipped the approval dialog.
    pub fn is_resumed(&self) -> bool {
        self.resumed
    }

    pub fn close(&self) {
        self.connection.close(0u32.into(), b"agent stop");
    }

    pub fn remote_addr(&self) -> SocketAddr {
        self.connection.remote_address()
    }

    pub async fn send_control(&mut self, message: &ControlMessage) -> Result<(), TransportError> {
        self.control.send(message).await
    }

    pub async fn recv_control(&mut self) -> Result<ControlMessage, TransportError> {
        self.control.recv().await
    }

    /// Split the control channel so a background task can send pings and
    /// keyframe requests while the session keeps receiving video.
    pub fn split_control(&mut self) -> Option<(ControlSender, ControlReceiver)> {
        let sender = self.control.take_sender()?;
        let receiver = self.control.take_receiver()?;
        Some((sender, receiver))
    }

    pub fn take_control_receiver(&mut self) -> Option<ControlReceiver> {
        self.control.take_receiver()
    }

    /// A `'static` future that resolves when the QUIC connection closes. It
    /// owns a cloned connection so it can be selected while the session sends.
    pub fn closed(&self) -> impl std::future::Future<Output = TransportError> + 'static {
        let connection = self.connection.clone();
        async move { TransportError::Quic(connection.closed().await) }
    }

    /// Send one encrypted video payload on a new uni stream. The header uses
    /// the protocol's H.264 framing even while the payload is still a test
    /// payload; the next encoder step only replaces the bytes.
    pub async fn send_video(
        &mut self,
        flags: VideoFlags,
        width: u16,
        height: u16,
        timestamp_us: u64,
        payload: &[u8],
    ) -> Result<u32, TransportError> {
        let frame_id = self.next_frame_id;
        let header = VideoHeader::new(flags, frame_id, timestamp_us, width, height);
        let sealed = VideoFrame::seal(&self.video, header, payload)?;
        let mut send = self
            .connection
            .open_uni()
            .await
            .map_err(|error| TransportError::Stream(error.to_string()))?;
        send.write_all(&sealed)
            .await
            .map_err(|error| TransportError::Stream(error.to_string()))?;
        send.finish()
            .map_err(|error| TransportError::Stream(error.to_string()))?;
        self.next_frame_id = self
            .next_frame_id
            .checked_add(1)
            .ok_or_else(|| TransportError::Pairing("frame id habis".into()))?;
        Ok(frame_id)
    }

    /// Send one encrypted Opus packet as a QUIC datagram. Audio is unreliable
    /// by design; the Host jitter buffer handles loss and reordering.
    pub fn send_audio(
        &mut self,
        flags: AudioFlags,
        timestamp_us: u64,
        payload: &[u8],
    ) -> Result<u32, TransportError> {
        let seq = self.next_audio_seq;
        let header = AudioHeader::new(flags, seq, timestamp_us);
        let packet = AudioPacket::seal(&self.audio, header, payload)?;
        self.connection
            .send_datagram(packet.into())
            .map_err(|error| TransportError::Datagram(error.to_string()))?;
        self.next_audio_seq = self
            .next_audio_seq
            .checked_add(1)
            .ok_or_else(|| TransportError::Pairing("audio seq habis".into()))?;
        Ok(seq)
    }
}

pub struct HostSession {
    connection: quinn::Connection,
    control: ControlChannel,
    video: SessionCipher,
    audio: SessionCipher,
    replay: ReplayWindow,
    audio_replay: ReplayWindow,
    peer: PairRequest,
    sas: String,
    resumed: bool,
}

impl HostSession {
    pub fn peer(&self) -> &PairRequest {
        &self.peer
    }

    pub fn is_resumed(&self) -> bool {
        self.resumed
    }

    pub fn sas(&self) -> &str {
        &self.sas
    }

    pub fn remote_addr(&self) -> SocketAddr {
        self.connection.remote_address()
    }

    /// Gracefully close the session so the Agent reconnects immediately
    /// instead of waiting for the 10 s QUIC idle timeout.
    pub fn close(&self) {
        self.connection.close(0u32.into(), b"host stop");
    }

    pub async fn send_control(&mut self, message: &ControlMessage) -> Result<(), TransportError> {
        self.control.send(message).await
    }

    pub async fn recv_control(&mut self) -> Result<ControlMessage, TransportError> {
        self.control.recv().await
    }

    /// Split the control channel so a background task can send pings and
    /// keyframe requests while the session keeps receiving video.
    pub fn split_control(&mut self) -> Option<(ControlSender, ControlReceiver)> {
        let sender = self.control.take_sender()?;
        let receiver = self.control.take_receiver()?;
        Some((sender, receiver))
    }

    pub fn take_control_receiver(&mut self) -> Option<ControlReceiver> {
        self.control.take_receiver()
    }

    /// Receive one video frame. Frames outside the replay window (or repeated
    /// frame ids) are rejected.
    pub async fn recv_video(&mut self) -> Result<(VideoHeader, Vec<u8>), TransportError> {
        let mut recv = self
            .connection
            .accept_uni()
            .await
            .map_err(|error| TransportError::Stream(error.to_string()))?;
        let limit = MAX_VIDEO_PAYLOAD + VIDEO_HEADER_LEN + NONCE_LEN + TAG_LEN;
        let bytes = recv
            .read_to_end(limit)
            .await
            .map_err(|error| TransportError::Stream(error.to_string()))?;
        let (header, payload) = VideoFrame::open(&self.video, &bytes)?;
        if !self.replay.check_and_update(header.frame_id) {
            return Err(TransportError::Replay(header.frame_id));
        }
        Ok((header, payload))
    }

    /// Receive one encrypted Opus packet from a QUIC datagram. Duplicates and
    /// packets older than the replay window are rejected.
    pub async fn recv_audio(&mut self) -> Result<(AudioHeader, Vec<u8>), TransportError> {
        let bytes = self
            .connection
            .read_datagram()
            .await
            .map_err(|error| TransportError::Datagram(error.to_string()))?;
        let (header, payload) = AudioPacket::open(&self.audio, &bytes)?;
        if !self.audio_replay.check_and_update(header.seq) {
            return Err(TransportError::Replay(header.seq));
        }
        Ok((header, payload))
    }

    /// Receive whichever media packet arrives first. Video uses a uni stream,
    /// audio uses a datagram, and both are decrypted with the same media key.
    pub async fn recv_media(&mut self) -> Result<MediaPacket, TransportError> {
        let connection = self.connection.clone();
        let limit = MAX_VIDEO_PAYLOAD + VIDEO_HEADER_LEN + NONCE_LEN + TAG_LEN;
        tokio::select! {
            video = connection.accept_uni() => {
                let mut recv = video.map_err(|error| TransportError::Stream(error.to_string()))?;
                let bytes = recv
                    .read_to_end(limit)
                    .await
                    .map_err(|error| TransportError::Stream(error.to_string()))?;
                let (header, payload) = VideoFrame::open(&self.video, &bytes)?;
                if !self.replay.check_and_update(header.frame_id) {
                    return Err(TransportError::Replay(header.frame_id));
                }
                Ok(MediaPacket::Video(header, payload))
            }
            datagram = connection.read_datagram() => {
                let bytes = datagram.map_err(|error| TransportError::Datagram(error.to_string()))?;
                let (header, payload) = AudioPacket::open(&self.audio, &bytes)?;
                if !self.audio_replay.check_and_update(header.seq) {
                    return Err(TransportError::Replay(header.seq));
                }
                Ok(MediaPacket::Audio(header, payload))
            }
        }
    }
}

#[derive(Debug, Clone)]
pub enum MediaPacket {
    Video(VideoHeader, Vec<u8>),
    Audio(AudioHeader, Vec<u8>),
}

pub struct ControlSender {
    send: quinn::SendStream,
    cipher: CipherState,
}

impl ControlSender {
    pub async fn send(&mut self, message: &ControlMessage) -> Result<(), TransportError> {
        let frame = encode_frame(message)?;
        let (_, sealed) = self.cipher.seal_next(CONTROL_AAD, &frame)?;
        let len = u32::try_from(sealed.len())
            .map_err(|_| TransportError::Pairing("control frame terlalu besar".into()))?;
        self.send
            .write_all(&len.to_be_bytes())
            .await
            .map_err(|error| TransportError::Stream(error.to_string()))?;
        self.send
            .write_all(&sealed)
            .await
            .map_err(|error| TransportError::Stream(error.to_string()))?;
        Ok(())
    }
}

pub struct ControlReceiver {
    recv: quinn::RecvStream,
    cipher: SessionCipher,
    counter: u32,
}

impl ControlReceiver {
    pub async fn recv(&mut self) -> Result<ControlMessage, TransportError> {
        let mut len = [0u8; 4];
        self.recv
            .read_exact(&mut len)
            .await
            .map_err(|error| TransportError::Stream(error.to_string()))?;
        let len = u32::from_be_bytes(len) as usize;
        if len > MAX_CONTROL_MESSAGE + 4 + TAG_LEN {
            return Err(TransportError::Pairing(
                "control frame terlalu besar".into(),
            ));
        }
        let mut sealed = vec![0u8; len];
        self.recv
            .read_exact(&mut sealed)
            .await
            .map_err(|error| TransportError::Stream(error.to_string()))?;
        let frame = self.cipher.open(self.counter, CONTROL_AAD, &sealed)?;
        self.counter = self
            .counter
            .checked_add(1)
            .ok_or_else(|| TransportError::Pairing("control counter habis".into()))?;
        Ok(decode_frame(&frame)?)
    }
}

struct ControlChannel {
    sender: Option<ControlSender>,
    receiver: Option<ControlReceiver>,
}

impl ControlChannel {
    fn new(
        send: quinn::SendStream,
        recv: quinn::RecvStream,
        send_cipher: CipherState,
        recv_cipher: SessionCipher,
    ) -> Self {
        Self {
            sender: Some(ControlSender {
                send,
                cipher: send_cipher,
            }),
            receiver: Some(ControlReceiver {
                recv,
                cipher: recv_cipher,
                counter: 0,
            }),
        }
    }

    async fn send(&mut self, message: &ControlMessage) -> Result<(), TransportError> {
        self.sender
            .as_mut()
            .ok_or(TransportError::Closed)?
            .send(message)
            .await
    }

    async fn recv(&mut self) -> Result<ControlMessage, TransportError> {
        self.receiver
            .as_mut()
            .ok_or(TransportError::Closed)?
            .recv()
            .await
    }

    fn take_sender(&mut self) -> Option<ControlSender> {
        self.sender.take()
    }

    fn take_receiver(&mut self) -> Option<ControlReceiver> {
        self.receiver.take()
    }
}

async fn write_plain(
    send: &mut quinn::SendStream,
    message: &ControlMessage,
) -> Result<(), TransportError> {
    let frame = encode_frame(message)?;
    send.write_all(&frame)
        .await
        .map_err(|error| TransportError::Stream(error.to_string()))
}

async fn read_plain(recv: &mut quinn::RecvStream) -> Result<ControlMessage, TransportError> {
    let mut len = [0u8; 4];
    recv.read_exact(&mut len)
        .await
        .map_err(|error| TransportError::Stream(error.to_string()))?;
    let len = u32::from_be_bytes(len) as usize;
    if len > MAX_CONTROL_MESSAGE {
        return Err(TransportError::Pairing(
            "pesan kontrol terlalu besar".into(),
        ));
    }
    let mut frame = vec![0u8; 4 + len];
    frame[..4].copy_from_slice(&(len as u32).to_be_bytes());
    recv.read_exact(&mut frame[4..])
        .await
        .map_err(|error| TransportError::Stream(error.to_string()))?;
    Ok(decode_frame(&frame)?)
}

async fn reject(send: &mut quinn::SendStream, code: &str, message: &str) -> TransportError {
    let _ = write_plain(
        send,
        &ControlMessage::Reject {
            code: code.to_owned(),
            message: message.to_owned(),
        },
    )
    .await;
    let _ = send.finish();
    // Give QUIC a moment to flush the rejection before the connection is
    // dropped by the caller. A rejected handshake has no media to protect.
    tokio::time::sleep(Duration::from_millis(100)).await;
    TransportError::Rejected {
        code: code.to_owned(),
        message: message.to_owned(),
    }
}

fn decode_public_key(encoded: &str) -> Result<[u8; 32], TransportError> {
    let bytes = BASE64
        .decode(encoded)
        .map_err(|error| TransportError::Base64(error.to_string()))?;
    bytes
        .try_into()
        .map_err(|_| TransportError::Pairing("public key bukan 32 byte".into()))
}

fn agent_public_base64(public: &[u8; 32]) -> String {
    BASE64.encode(public)
}

fn transport_config() -> Arc<quinn::TransportConfig> {
    let mut config = quinn::TransportConfig::default();
    config.max_idle_timeout(Some(
        quinn::IdleTimeout::try_from(Duration::from_secs(10)).expect("idle timeout"),
    ));
    config.keep_alive_interval(Some(Duration::from_secs(2)));
    config.max_concurrent_uni_streams(1024u32.into());
    config.max_concurrent_bidi_streams(256u32.into());
    config.datagram_receive_buffer_size(Some(256 * 1024));
    config.datagram_send_buffer_size(256 * 1024);
    Arc::new(config)
}

fn client_config(
    pinned: Option<&str>,
) -> Result<(quinn::ClientConfig, Arc<AtomicBool>), TransportError> {
    let provider = crypto_provider();
    let expected = pinned.map(str::to_ascii_lowercase);
    let pin_mismatch = Arc::new(AtomicBool::new(false));
    let mut crypto = rustls::ClientConfig::builder_with_provider(provider.clone())
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(|error| TransportError::Tls(error.to_string()))?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(PinnedCert {
            provider,
            expected,
            mismatch: Arc::clone(&pin_mismatch),
        }))
        .with_no_client_auth();
    crypto.alpn_protocols = vec![duocast_protocol::ALPN.as_bytes().to_vec()];

    let mut config = quinn::ClientConfig::new(Arc::new(
        QuicClientConfig::try_from(crypto)
            .map_err(|error| TransportError::Tls(error.to_string()))?,
    ));
    config.transport_config(transport_config());
    Ok((config, pin_mismatch))
}

#[allow(deprecated)]
fn crypto_provider() -> Arc<rustls::crypto::CryptoProvider> {
    // rustls warns that ring lacks post-quantum support; that is acceptable
    // for the LAN MVP and avoids the native aws-lc build.
    Arc::new(rustls::crypto::ring::default_provider())
}

#[derive(Debug)]
struct PinnedCert {
    provider: Arc<rustls::crypto::CryptoProvider>,
    /// Lowercase SHA-256 hex; `None` accepts the first certificate (TOFU).
    expected: Option<String>,
    mismatch: Arc<AtomicBool>,
}

impl rustls::client::danger::ServerCertVerifier for PinnedCert {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &rustls::pki_types::ServerName<'_>,
        _ocsp_response: &[u8],
        _now: rustls::pki_types::UnixTime,
    ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        // The first connection is authenticated by the code + SAS + Host
        // approval; later connections must present the same certificate.
        if let Some(expected) = &self.expected {
            let actual = sha256_hex(end_entity.as_ref());
            if !fingerprint_matches(expected, &actual) {
                self.mismatch.store(true, Ordering::Release);
                return Err(rustls::Error::General(format!(
                    "sertifikat Host tidak cocok dengan pin (dapat {actual})"
                )));
            }
        }
        Ok(rustls::client::danger::ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _cert: &CertificateDer<'_>,
        _dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        Ok(rustls::client::danger::HandshakeSignatureValid::assertion())
    }

    fn verify_tls13_signature(
        &self,
        _message: &[u8],
        _cert: &CertificateDer<'_>,
        _dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        Ok(rustls::client::danger::HandshakeSignatureValid::assertion())
    }

    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }
}

fn peer_certificate_fingerprint(connection: &quinn::Connection) -> Option<String> {
    let identity = connection.peer_identity()?;
    let certificates = identity.downcast_ref::<Vec<CertificateDer<'static>>>()?;
    let leaf = certificates.first()?;
    Some(sha256_hex(leaf.as_ref()))
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut hex = String::with_capacity(digest.len() * 2);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(hex, "{byte:02x}");
    }
    hex
}

fn fingerprint_matches(expected: &str, actual: &str) -> bool {
    let (expected, actual) = (expected.as_bytes(), actual.as_bytes());
    if expected.len() != actual.len() {
        return false;
    }
    let mut difference = 0u8;
    for (a, b) in expected.iter().zip(actual) {
        difference |= a ^ b;
    }
    difference == 0
}

fn new_resume_token() -> String {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).expect("OS random source unavailable");
    let mut token = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        use std::fmt::Write as _;
        let _ = write!(token, "{byte:02x}");
    }
    token
}

fn resume_token_matches(expected: &str, provided: Option<&str>) -> bool {
    let Some(provided) = provided else {
        return false;
    };
    let (expected, provided) = (expected.as_bytes(), provided.as_bytes());
    if expected.len() != provided.len() {
        return false;
    }
    let mut difference = 0u8;
    for (a, b) in expected.iter().zip(provided) {
        difference |= a ^ b;
    }
    difference == 0
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[derive(Default)]
    struct CountingApprover {
        calls: AtomicUsize,
    }

    impl PairingApprover for CountingApprover {
        fn approve(&self, _request: &PairRequest) -> bool {
            self.calls.fetch_add(1, Ordering::SeqCst);
            true
        }
    }

    fn room() -> (HostRoom, JoinRoom) {
        (
            HostRoom {
                room_id: "R7K2M9QX4A1B".into(),
                pair_code: "123456".into(),
                host_name: "Studio-PC".into(),
            },
            JoinRoom {
                room_id: "R7K2M9QX4A1B".into(),
                pair_code: "123456".into(),
            },
        )
    }

    fn server(approved: bool) -> (HostServer, JoinRoom) {
        let (host_room, join) = room();
        let server = HostServer::bind(
            "127.0.0.1:0".parse().unwrap(),
            host_room,
            Arc::new(AutoApprover { approved }),
        )
        .expect("bind");
        (server, join)
    }

    #[tokio::test]
    async fn approve_pair_and_exchange_encrypted_control_and_video() {
        let (server, room) = server(true);
        let addr = server.local_addr().expect("addr");
        let accept = server.accept();
        let connect = AgentSession::connect(addr, room, "Laptop-Test", "windows");
        let (mut host, mut agent) = tokio::try_join!(accept, connect).expect("pair");
        assert_eq!(host.sas(), agent.sas());
        assert_eq!(host.peer().device_name, "Laptop-Test");

        agent
            .send_control(&ControlMessage::Ping { t0: 42 })
            .await
            .expect("send ping");
        let ping = timeout(Duration::from_secs(2), host.recv_control())
            .await
            .expect("ping timeout")
            .expect("ping");
        assert_eq!(ping, ControlMessage::Ping { t0: 42 });

        let payload = vec![0xAB; 2048];
        agent
            .send_video(VideoFlags::keyframe(), 960, 540, 1_234, &payload)
            .await
            .expect("send video");
        let (header, received) = timeout(Duration::from_secs(2), host.recv_video())
            .await
            .expect("video timeout")
            .expect("video");
        assert_eq!(header.width, 960);
        assert_eq!(header.height, 540);
        assert!(header.flags.is_keyframe());
        assert_eq!(received, payload);

        let audio = vec![0xCD; 320];
        let seq = agent
            .send_audio(AudioFlags::empty(), 1_234_567, &audio)
            .expect("send audio");
        let (audio_header, audio_payload) = timeout(Duration::from_secs(2), host.recv_audio())
            .await
            .expect("audio timeout")
            .expect("audio");
        assert_eq!(audio_header.seq, seq);
        assert_eq!(audio_header.timestamp_us, 1_234_567);
        assert_eq!(audio_payload, audio);

        agent
            .send_control(&ControlMessage::Bye {
                reason: "test".into(),
            })
            .await
            .expect("bye");
        let bye = timeout(Duration::from_secs(2), host.recv_control())
            .await
            .expect("bye timeout")
            .expect("bye");
        assert!(matches!(bye, ControlMessage::Bye { .. }));
        server.close();
    }

    #[test]
    fn resume_token_comparison_is_exact() {
        assert!(resume_token_matches("abc", Some("abc")));
        assert!(!resume_token_matches("abc", Some("abd")));
        assert!(!resume_token_matches("abc", Some("ab")));
        assert!(!resume_token_matches("abc", None));
    }

    #[tokio::test]
    async fn resume_token_skips_a_second_approval() {
        let (host_room, room) = room();
        let approver = Arc::new(CountingApprover::default());
        let server = HostServer::bind("127.0.0.1:0".parse().unwrap(), host_room, approver.clone())
            .expect("bind");
        let addr = server.local_addr().expect("addr");

        let (host, agent) = tokio::join!(
            server.accept(),
            AgentSession::connect(addr, room.clone(), "Laptop-Test", "windows")
        );
        let host = host.expect("first host");
        let agent = agent.expect("first agent");
        assert!(!host.is_resumed());
        assert!(!agent.is_resumed());
        let token = agent.resume_token().expect("token").to_owned();
        assert_eq!(approver.calls.load(Ordering::SeqCst), 1);
        host.close();
        agent.close();

        let (host, agent) = tokio::join!(
            server.accept(),
            AgentSession::connect_with_resume(
                addr,
                room,
                "Laptop-Test",
                "windows",
                Some(token.clone())
            )
        );
        let host = host.expect("resumed host");
        let agent = agent.expect("resumed agent");
        assert!(host.is_resumed());
        assert!(agent.is_resumed());
        assert_eq!(agent.resume_token(), Some(token.as_str()));
        assert_eq!(
            approver.calls.load(Ordering::SeqCst),
            1,
            "resume must not call the approver"
        );
        host.close();
        server.close();
    }

    #[tokio::test]
    async fn certificate_pin_blocks_a_different_host() {
        let (server_a, room_a) = server(true);
        let (server_b, room_b) = server(true);
        let addr_a = server_a.local_addr().expect("addr a");
        let addr_b = server_b.local_addr().expect("addr b");

        let (host, agent) = tokio::join!(
            server_a.accept(),
            AgentSession::connect(addr_a, room_a.clone(), "Laptop-Test", "windows")
        );
        host.expect("host a");
        let agent = agent.expect("agent a");
        let fingerprint = agent.server_fingerprint().expect("fingerprint").to_owned();
        assert_eq!(fingerprint.len(), 64);
        assert!(
            fingerprint
                .bytes()
                .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
        );
        assert!(!agent.is_tls_pinned());
        agent.close();
        tokio::time::sleep(Duration::from_millis(50)).await;

        let (host, agent) = tokio::join!(
            server_a.accept(),
            AgentSession::connect_with_options(
                addr_a,
                room_a,
                "Laptop-Test",
                "windows",
                AgentConnectOptions {
                    pinned_cert: Some(fingerprint.clone()),
                    ..Default::default()
                }
            )
        );
        host.expect("host pinned");
        let agent = agent.expect("pinned agent");
        assert!(agent.is_tls_pinned());
        assert_eq!(agent.server_fingerprint(), Some(fingerprint.as_str()));
        agent.close();

        let (_, agent_result) = tokio::time::timeout(Duration::from_secs(6), async {
            tokio::join!(
                server_b.accept(),
                AgentSession::connect_with_options(
                    addr_b,
                    room_b,
                    "Laptop-Test",
                    "windows",
                    AgentConnectOptions {
                        pinned_cert: Some(fingerprint),
                        ..Default::default()
                    }
                )
            )
        })
        .await
        .expect("pin mismatch timeout");
        assert!(matches!(
            agent_result,
            Err(TransportError::CertificatePinMismatch)
        ));
        server_a.close();
        server_b.close();
    }

    #[tokio::test]
    async fn room_expires_after_ttl() {
        let (host_room, room) = room();
        let server = HostServer::bind_with_ttl(
            "127.0.0.1:0".parse().unwrap(),
            host_room,
            Arc::new(AutoApprover { approved: true }),
            Duration::from_millis(50),
        )
        .expect("bind");
        tokio::time::sleep(Duration::from_millis(100)).await;
        let addr = server.local_addr().expect("addr");
        let (host_result, agent_result) = tokio::join!(
            server.accept(),
            AgentSession::connect(addr, room, "Laptop-Test", "windows")
        );
        assert!(matches!(
            agent_result,
            Err(TransportError::Rejected { ref code, .. }) if code == "ROOM_EXPIRED"
        ));
        assert!(matches!(
            host_result,
            Err(TransportError::Rejected { ref code, .. }) if code == "ROOM_EXPIRED"
        ));
        server.close();
    }

    #[tokio::test]
    async fn five_wrong_codes_block_the_ip() {
        let (server, room) = server(true);
        let addr = server.local_addr().expect("addr");
        let mut wrong = room.clone();
        wrong.pair_code = "000000".into();
        for _ in 0..4 {
            let (host_result, agent_result) = tokio::join!(
                server.accept(),
                AgentSession::connect(addr, wrong.clone(), "Laptop-Test", "windows")
            );
            assert!(matches!(
                agent_result,
                Err(TransportError::Rejected { ref code, .. }) if code == "UNAUTHORIZED"
            ));
            assert!(matches!(
                host_result,
                Err(TransportError::Rejected { ref code, .. }) if code == "UNAUTHORIZED"
            ));
        }
        // The fifth failure trips the block.
        let (host_result, agent_result) = tokio::join!(
            server.accept(),
            AgentSession::connect(addr, wrong, "Laptop-Test", "windows")
        );
        assert!(matches!(
            agent_result,
            Err(TransportError::Rejected { ref code, .. }) if code == "RATE_LIMITED"
        ));
        assert!(matches!(
            host_result,
            Err(TransportError::Rejected { ref code, .. }) if code == "RATE_LIMITED"
        ));
        // Even the correct code is refused while the IP is blocked.
        let (_, agent_result) = tokio::join!(
            server.accept(),
            AgentSession::connect(addr, room, "Laptop-Test", "windows")
        );
        assert!(matches!(
            agent_result,
            Err(TransportError::Rejected { ref code, .. }) if code == "RATE_LIMITED"
        ));
        server.close();
    }

    #[tokio::test]
    async fn code_only_join_uses_host_room() {
        let (server, mut room) = server(true);
        room.room_id.clear();
        let addr = server.local_addr().expect("addr");
        let (host, agent) = tokio::try_join!(
            server.accept(),
            AgentSession::connect(addr, room, "Laptop-Test", "windows")
        )
        .expect("pair");
        assert_eq!(host.sas(), agent.sas());
        server.close();
    }

    #[tokio::test]
    async fn host_rejection_reaches_agent() {
        let (server, room) = server(false);
        let addr = server.local_addr().expect("addr");
        let (host_result, agent_result) = tokio::join!(
            server.accept(),
            AgentSession::connect(addr, room, "Laptop-Test", "windows")
        );
        assert!(
            matches!(agent_result, Err(TransportError::Rejected { ref code, .. }) if code == "PAIR_REJECTED"),
            "agent={:?}",
            agent_result.as_ref().err()
        );
        assert!(matches!(
            host_result,
            Err(TransportError::Rejected { ref code, .. }) if code == "PAIR_REJECTED"
        ));
        server.close();
    }

    #[tokio::test]
    async fn wrong_pair_code_is_unauthorized() {
        let (server, mut room) = server(true);
        room.pair_code = "000000".into();
        let addr = server.local_addr().expect("addr");
        let (host_result, agent_result) = tokio::join!(
            server.accept(),
            AgentSession::connect(addr, room, "Laptop-Test", "windows")
        );
        assert!(
            matches!(agent_result, Err(TransportError::Rejected { ref code, .. }) if code == "UNAUTHORIZED"),
            "agent={:?}",
            agent_result.as_ref().err()
        );
        assert!(matches!(
            host_result,
            Err(TransportError::Rejected { ref code, .. }) if code == "UNAUTHORIZED"
        ));
        server.close();
    }

    #[tokio::test]
    async fn wrong_room_is_not_found() {
        let (server, mut room) = server(true);
        room.room_id = "WRONGROOM123".into();
        let addr = server.local_addr().expect("addr");
        let (host_result, agent_result) = tokio::join!(
            server.accept(),
            AgentSession::connect(addr, room, "Laptop-Test", "windows")
        );
        assert!(
            matches!(agent_result, Err(TransportError::Rejected { ref code, .. }) if code == "ROOM_NOT_FOUND"),
            "agent={:?}",
            agent_result.as_ref().err()
        );
        assert!(matches!(
            host_result,
            Err(TransportError::Rejected { ref code, .. }) if code == "ROOM_NOT_FOUND"
        ));
        server.close();
    }
}

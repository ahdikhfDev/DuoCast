//! Pairing handshake and message encryption.
//!
//! TLS 1.3 protects each QUIC hop. On top of that, the two peers derive an
//! application-level key from ephemeral X25519 keys so a relay only forwards
//! ciphertext. The relay never receives these keys.

use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};
use hkdf::Hkdf;
use hmac::{Hmac, Mac};
use sha2::Sha256;
use std::fmt;
use x25519_dalek::{PublicKey, StaticSecret};
use zeroize::{Zeroize, ZeroizeOnDrop};

use crate::ProtocolError;

type HmacSha256 = Hmac<Sha256>;

const CROCKFORD: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
const SAS_LEN: usize = 6;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Direction {
    HostToAgent = 0,
    AgentToHost = 1,
}

impl Direction {
    pub const fn as_u8(self) -> u8 {
        self as u8
    }
}

/// Ephemeral X25519 keypair. The secret is zeroized on drop.
pub struct KeyPair {
    secret: StaticSecret,
    public: PublicKey,
}

impl KeyPair {
    pub fn generate() -> Self {
        let mut bytes = [0u8; 32];
        getrandom::fill(&mut bytes).expect("OS random source unavailable");
        Self::from_secret_bytes(bytes)
    }

    /// Deterministic constructor for tests and test vectors.
    pub fn from_secret_bytes(mut bytes: [u8; 32]) -> Self {
        let secret = StaticSecret::from(bytes);
        let public = PublicKey::from(&secret);
        bytes.zeroize();
        Self { secret, public }
    }

    pub fn public_bytes(&self) -> [u8; 32] {
        self.public.to_bytes()
    }

    pub fn public_base64(&self) -> String {
        use base64::Engine;
        base64::engine::general_purpose::STANDARD.encode(self.public_bytes())
    }

    pub fn diffie_hellman(&self, peer: [u8; 32]) -> [u8; 32] {
        self.secret
            .diffie_hellman(&PublicKey::from(peer))
            .to_bytes()
    }
}

impl fmt::Debug for KeyPair {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("KeyPair")
            .field("public", &self.public_base64())
            .field("secret", &"<redacted>")
            .finish()
    }
}

/// Directional keys derived from the X25519 shared secret.
#[derive(Zeroize, ZeroizeOnDrop)]
pub struct SessionKeys {
    control: [u8; 32],
    video: [u8; 32],
    audio: [u8; 32],
    sas_key: [u8; 32],
}

impl SessionKeys {
    pub fn derive(
        room_id: &str,
        host_public: [u8; 32],
        agent_public: [u8; 32],
        shared_secret: [u8; 32],
    ) -> Result<Self, ProtocolError> {
        let mut salt = Vec::with_capacity(room_id.len() + 64);
        salt.extend_from_slice(room_id.as_bytes());
        salt.extend_from_slice(&host_public);
        salt.extend_from_slice(&agent_public);

        let hkdf = Hkdf::<Sha256>::new(Some(&salt), &shared_secret);
        let mut control = [0u8; 32];
        let mut video = [0u8; 32];
        let mut audio = [0u8; 32];
        let mut sas_key = [0u8; 32];
        hkdf.expand(b"duocast/control/v1", &mut control)
            .map_err(|_| ProtocolError::Internal("HKDF control expand".into()))?;
        hkdf.expand(b"duocast/video/v1", &mut video)
            .map_err(|_| ProtocolError::Internal("HKDF video expand".into()))?;
        hkdf.expand(b"duocast/audio/v1", &mut audio)
            .map_err(|_| ProtocolError::Internal("HKDF audio expand".into()))?;
        hkdf.expand(b"duocast/sas/v1", &mut sas_key)
            .map_err(|_| ProtocolError::Internal("HKDF SAS expand".into()))?;

        Ok(Self {
            control,
            video,
            audio,
            sas_key,
        })
    }

    pub fn control_key(&self) -> &[u8; 32] {
        &self.control
    }

    /// Video frames use a separate AEAD key from audio so their independent
    /// counters can never reuse a nonce.
    pub fn video_key(&self) -> &[u8; 32] {
        &self.video
    }

    /// Audio datagrams use a separate AEAD key from video.
    pub fn audio_key(&self) -> &[u8; 32] {
        &self.audio
    }

    /// Six-character Crockford base32 verification code.
    pub fn sas(&self) -> String {
        let mut mac = <HmacSha256 as Mac>::new_from_slice(&self.sas_key)
            .expect("HMAC accepts any key length");
        mac.update(b"duocast-sas");
        let digest = mac.finalize().into_bytes();
        let mut out = String::with_capacity(SAS_LEN);
        for byte in digest.iter().take(SAS_LEN) {
            out.push(CROCKFORD[(byte & 0x1f) as usize] as char);
        }
        out
    }
}

impl fmt::Debug for SessionKeys {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SessionKeys")
            .field("control", &"<redacted>")
            .field("video", &"<redacted>")
            .field("audio", &"<redacted>")
            .field("sas", &self.sas())
            .finish()
    }
}

/// AEAD cipher bound to one direction and one key.
pub struct SessionCipher {
    aead: ChaCha20Poly1305,
    direction: Direction,
}

impl SessionCipher {
    pub fn new(key: &[u8; 32], direction: Direction) -> Result<Self, ProtocolError> {
        let aead = ChaCha20Poly1305::new(Key::from_slice(key));
        Ok(Self { aead, direction })
    }

    pub fn direction(&self) -> Direction {
        self.direction
    }

    /// 96-bit nonce: direction (1) || counter (4, big-endian) || zero (7).
    pub fn nonce(&self, counter: u32) -> [u8; 12] {
        media_nonce(self.direction, counter)
    }

    pub fn seal(
        &self,
        counter: u32,
        aad: &[u8],
        plaintext: &[u8],
    ) -> Result<Vec<u8>, ProtocolError> {
        let nonce = self.nonce(counter);
        self.seal_with_nonce(&nonce, aad, plaintext)
    }

    pub fn open(
        &self,
        counter: u32,
        aad: &[u8],
        ciphertext_and_tag: &[u8],
    ) -> Result<Vec<u8>, ProtocolError> {
        let nonce = self.nonce(counter);
        self.open_with_nonce(&nonce, aad, ciphertext_and_tag)
    }

    pub fn seal_with_nonce(
        &self,
        nonce: &[u8; 12],
        aad: &[u8],
        plaintext: &[u8],
    ) -> Result<Vec<u8>, ProtocolError> {
        self.aead
            .encrypt(
                Nonce::from_slice(nonce),
                Payload {
                    msg: plaintext,
                    aad,
                },
            )
            .map_err(|_| ProtocolError::Internal("AEAD seal failed".into()))
    }

    pub fn open_with_nonce(
        &self,
        nonce: &[u8; 12],
        aad: &[u8],
        ciphertext_and_tag: &[u8],
    ) -> Result<Vec<u8>, ProtocolError> {
        self.aead
            .decrypt(
                Nonce::from_slice(nonce),
                Payload {
                    msg: ciphertext_and_tag,
                    aad,
                },
            )
            .map_err(|_| ProtocolError::AuthenticationFailed)
    }
}

/// Free-function form of [`SessionKeys::derive`], matching the protocol document.
pub fn derive_session_keys(
    room_id: &str,
    host_public: [u8; 32],
    agent_public: [u8; 32],
    shared_secret: [u8; 32],
) -> Result<SessionKeys, ProtocolError> {
    SessionKeys::derive(room_id, host_public, agent_public, shared_secret)
}

pub fn media_nonce(direction: Direction, counter: u32) -> [u8; 12] {
    let mut nonce = [0u8; 12];
    nonce[0] = direction.as_u8();
    nonce[1..5].copy_from_slice(&counter.to_be_bytes());
    nonce
}

/// Outbound counter with overflow protection. A nonce must never repeat.
pub struct CipherState {
    cipher: SessionCipher,
    next_counter: u32,
    exhausted: bool,
}

impl CipherState {
    pub fn new(cipher: SessionCipher) -> Self {
        Self {
            cipher,
            next_counter: 0,
            exhausted: false,
        }
    }

    pub fn cipher(&self) -> &SessionCipher {
        &self.cipher
    }

    pub fn next_counter(&self) -> u32 {
        self.next_counter
    }

    pub fn seal_next(
        &mut self,
        aad: &[u8],
        plaintext: &[u8],
    ) -> Result<(u32, Vec<u8>), ProtocolError> {
        if self.exhausted {
            return Err(ProtocolError::Internal("nonce counter habis".into()));
        }
        let counter = self.next_counter;
        let sealed = self.cipher.seal(counter, aad, plaintext)?;
        if counter == u32::MAX {
            self.exhausted = true;
        } else {
            self.next_counter = counter + 1;
        }
        Ok((counter, sealed))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixed_pair() -> (KeyPair, KeyPair, [u8; 32]) {
        let host = KeyPair::from_secret_bytes([0x11; 32]);
        let agent = KeyPair::from_secret_bytes([0x22; 32]);
        let shared = host.diffie_hellman(agent.public_bytes());
        assert_eq!(shared, agent.diffie_hellman(host.public_bytes()));
        (host, agent, shared)
    }

    #[test]
    fn x25519_shared_secret_is_symmetric() {
        let (host, agent, shared) = fixed_pair();
        assert_ne!(host.public_bytes(), agent.public_bytes());
        assert_ne!(shared, [0u8; 32]);
    }

    #[test]
    fn both_sides_derive_identical_keys_and_sas() {
        let (host, agent, shared) = fixed_pair();
        let host_keys = SessionKeys::derive(
            "R7K2M9QX4A1B",
            host.public_bytes(),
            agent.public_bytes(),
            shared,
        )
        .unwrap();
        let agent_keys = SessionKeys::derive(
            "R7K2M9QX4A1B",
            host.public_bytes(),
            agent.public_bytes(),
            shared,
        )
        .unwrap();
        assert_eq!(host_keys.control_key(), agent_keys.control_key());
        assert_eq!(host_keys.video_key(), agent_keys.video_key());
        assert_eq!(host_keys.audio_key(), agent_keys.audio_key());
        assert_eq!(host_keys.sas(), agent_keys.sas());
        assert_eq!(host_keys.sas().len(), 6);
        assert!(host_keys.sas().bytes().all(|b| CROCKFORD.contains(&b)));
        assert_ne!(host_keys.control_key(), host_keys.video_key());
        assert_ne!(host_keys.video_key(), host_keys.audio_key());
    }

    #[test]
    fn room_and_peers_bind_the_derived_keys() {
        let (host, agent, shared) = fixed_pair();
        let base = SessionKeys::derive("ROOM-A", host.public_bytes(), agent.public_bytes(), shared)
            .unwrap();
        let other_room =
            SessionKeys::derive("ROOM-B", host.public_bytes(), agent.public_bytes(), shared)
                .unwrap();
        let other_shared = SessionKeys::derive(
            "ROOM-A",
            host.public_bytes(),
            agent.public_bytes(),
            [0x33; 32],
        )
        .unwrap();
        assert_ne!(base.sas(), other_room.sas());
        assert_ne!(base.sas(), other_shared.sas());
    }

    #[test]
    fn aead_round_trip_and_tamper_detection() {
        let (host, agent, shared) = fixed_pair();
        let keys =
            SessionKeys::derive("ROOM", host.public_bytes(), agent.public_bytes(), shared).unwrap();
        let cipher = SessionCipher::new(keys.video_key(), Direction::HostToAgent).unwrap();
        let aad = b"header";
        let sealed = cipher.seal(7, aad, b"payload").unwrap();
        assert_eq!(cipher.open(7, aad, &sealed).unwrap(), b"payload");
        assert!(cipher.open(8, aad, &sealed).is_err());
        let mut tampered = sealed.clone();
        tampered[0] ^= 1;
        assert!(cipher.open(7, aad, &tampered).is_err());
        let bad_aad = b"headex";
        assert!(cipher.open(7, bad_aad, &sealed).is_err());
    }

    #[test]
    fn nonces_differ_by_direction_and_counter() {
        let key = [7u8; 32];
        let a = SessionCipher::new(&key, Direction::HostToAgent).unwrap();
        let b = SessionCipher::new(&key, Direction::AgentToHost).unwrap();
        assert_ne!(a.nonce(1), b.nonce(1));
        assert_ne!(a.nonce(1), a.nonce(2));
        assert_eq!(&a.nonce(0x01020304)[1..5], &[1, 2, 3, 4]);
        assert_eq!(a.nonce(1)[5..], [0u8; 7]);
    }

    #[test]
    fn cipher_state_increments_and_never_reuses_a_nonce() {
        let key = [9u8; 32];
        let cipher = SessionCipher::new(&key, Direction::AgentToHost).unwrap();
        let mut state = CipherState::new(cipher);
        let (c1, s1) = state.seal_next(b"a", b"one").unwrap();
        let (c2, s2) = state.seal_next(b"a", b"two").unwrap();
        assert_eq!((c1, c2), (0, 1));
        assert_ne!(s1, s2);
        assert_eq!(state.next_counter(), 2);
    }

    #[test]
    fn counter_exhaustion_is_an_error() {
        let key = [9u8; 32];
        let cipher = SessionCipher::new(&key, Direction::AgentToHost).unwrap();
        let mut state = CipherState::new(cipher);
        state.next_counter = u32::MAX;
        assert!(state.seal_next(b"a", b"last").is_ok());
        assert!(state.seal_next(b"a", b"overflow").is_err());
    }

    #[test]
    fn generated_keys_are_unique_and_secret_is_not_in_debug() {
        let a = KeyPair::generate();
        let b = KeyPair::generate();
        assert_ne!(a.public_bytes(), b.public_bytes());
        let debug = format!("{a:?}");
        assert!(debug.contains("redacted"));
        assert!(!debug.contains(&format!("{:?}", a.public_bytes())));
    }
}

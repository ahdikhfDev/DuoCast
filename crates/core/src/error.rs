//! Stable error codes and user-facing copy.
//!
//! Codes are part of the support surface: they may appear in logs, diagnostics
//! exports and issue reports. Messages are deliberately in Indonesian, matching
//! the product's UI language, and every code carries a next step.

use serde::{Deserialize, Serialize};
use std::fmt;

/// Stable error catalogue from `13-ERROR-HANDLING.md`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ErrorCode {
    ConfigInvalid,
    PermissionDenied,
    CaptureSourceLost,
    CaptureProtected,
    CaptureUnsupported,
    AudioDeviceLost,
    AudioPermissionDenied,
    NetworkTimeout,
    UdpBlocked,
    RelayUnreachable,
    RoomNotFound,
    RoomFull,
    PairRejected,
    PairTimeout,
    SasMismatch,
    ProtocolMismatch,
    CryptoFailed,
    EncoderInitFailed,
    EncoderRuntimeFailed,
    OutputAuthFailed,
    OutputDisconnected,
    OutputRateLimited,
    DiskFull,
    RecordingFailed,
    GpuDeviceLost,
    UpdateInvalid,
    Internal,
}

impl ErrorCode {
    pub const ALL: [Self; 27] = [
        Self::ConfigInvalid,
        Self::PermissionDenied,
        Self::CaptureSourceLost,
        Self::CaptureProtected,
        Self::CaptureUnsupported,
        Self::AudioDeviceLost,
        Self::AudioPermissionDenied,
        Self::NetworkTimeout,
        Self::UdpBlocked,
        Self::RelayUnreachable,
        Self::RoomNotFound,
        Self::RoomFull,
        Self::PairRejected,
        Self::PairTimeout,
        Self::SasMismatch,
        Self::ProtocolMismatch,
        Self::CryptoFailed,
        Self::EncoderInitFailed,
        Self::EncoderRuntimeFailed,
        Self::OutputAuthFailed,
        Self::OutputDisconnected,
        Self::OutputRateLimited,
        Self::DiskFull,
        Self::RecordingFailed,
        Self::GpuDeviceLost,
        Self::UpdateInvalid,
        Self::Internal,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ConfigInvalid => "CONFIG_INVALID",
            Self::PermissionDenied => "PERMISSION_DENIED",
            Self::CaptureSourceLost => "CAPTURE_SOURCE_LOST",
            Self::CaptureProtected => "CAPTURE_PROTECTED",
            Self::CaptureUnsupported => "CAPTURE_UNSUPPORTED",
            Self::AudioDeviceLost => "AUDIO_DEVICE_LOST",
            Self::AudioPermissionDenied => "AUDIO_PERMISSION_DENIED",
            Self::NetworkTimeout => "NETWORK_TIMEOUT",
            Self::UdpBlocked => "UDP_BLOCKED",
            Self::RelayUnreachable => "RELAY_UNREACHABLE",
            Self::RoomNotFound => "ROOM_NOT_FOUND",
            Self::RoomFull => "ROOM_FULL",
            Self::PairRejected => "PAIR_REJECTED",
            Self::PairTimeout => "PAIR_TIMEOUT",
            Self::SasMismatch => "SAS_MISMATCH",
            Self::ProtocolMismatch => "PROTOCOL_MISMATCH",
            Self::CryptoFailed => "CRYPTO_FAILED",
            Self::EncoderInitFailed => "ENCODER_INIT_FAILED",
            Self::EncoderRuntimeFailed => "ENCODER_RUNTIME_FAILED",
            Self::OutputAuthFailed => "OUTPUT_AUTH_FAILED",
            Self::OutputDisconnected => "OUTPUT_DISCONNECTED",
            Self::OutputRateLimited => "OUTPUT_RATE_LIMITED",
            Self::DiskFull => "DISK_FULL",
            Self::RecordingFailed => "RECORDING_FAILED",
            Self::GpuDeviceLost => "GPU_DEVICE_LOST",
            Self::UpdateInvalid => "UPDATE_INVALID",
            Self::Internal => "INTERNAL",
        }
    }

    /// Short title shown in a banner or dialog.
    pub const fn title(self) -> &'static str {
        match self {
            Self::ConfigInvalid => "Pengaturan tidak valid",
            Self::PermissionDenied => "Izin sistem belum aktif",
            Self::CaptureSourceLost => "Sumber layar tidak tersedia",
            Self::CaptureProtected => "Konten dilindungi sistem",
            Self::CaptureUnsupported => "Capture tidak didukung",
            Self::AudioDeviceLost => "Perangkat audio terputus",
            Self::AudioPermissionDenied => "Izin mikrofon belum aktif",
            Self::NetworkTimeout => "Koneksi terputus",
            Self::UdpBlocked => "Jaringan memblokir UDP",
            Self::RelayUnreachable => "Relay tidak terjangkau",
            Self::RoomNotFound => "Kode room tidak ditemukan",
            Self::RoomFull => "Room sudah dipakai",
            Self::PairRejected => "Permintaan ditolak",
            Self::PairTimeout => "Persetujuan habis waktu",
            Self::SasMismatch => "Kode verifikasi tidak sama",
            Self::ProtocolMismatch => "Versi aplikasi berbeda",
            Self::CryptoFailed => "Handshake aman gagal",
            Self::EncoderInitFailed => "Encoder gagal dimulai",
            Self::EncoderRuntimeFailed => "Encoder berhenti",
            Self::OutputAuthFailed => "Stream key ditolak",
            Self::OutputDisconnected => "Output terputus",
            Self::OutputRateLimited => "Platform membatasi koneksi",
            Self::DiskFull => "Ruang disk hampir penuh",
            Self::RecordingFailed => "Rekaman gagal",
            Self::GpuDeviceLost => "GPU bermasalah",
            Self::UpdateInvalid => "Update tidak valid",
            Self::Internal => "Terjadi kesalahan internal",
        }
    }

    /// Concrete next action. Never blame the user.
    pub const fn next_step(self) -> &'static str {
        match self {
            Self::ConfigInvalid => "Pulihkan pengaturan; file lama akan dicadangkan.",
            Self::PermissionDenied => "Buka pengaturan izin sistem, lalu coba lagi.",
            Self::CaptureSourceLost => "Pilih monitor atau jendela lain.",
            Self::CaptureProtected => "Matikan proteksi konten atau pilih sumber lain.",
            Self::CaptureUnsupported => "Periksa versi sistem minimum yang didukung.",
            Self::AudioDeviceLost => "Pilih perangkat audio pengganti.",
            Self::AudioPermissionDenied => "Aktifkan izin mikrofon di pengaturan sistem.",
            Self::NetworkTimeout => "Periksa jaringan; koneksi akan dicoba ulang.",
            Self::UdpBlocked => "Gunakan LAN, izinkan UDP, atau sambung lewat relay.",
            Self::RelayUnreachable => "Coba lagi, atau gunakan koneksi LAN.",
            Self::RoomNotFound => "Minta kode pairing baru dari Host.",
            Self::RoomFull => "Buat room baru dari Host.",
            Self::PairRejected => "Minta Host menyetujui, lalu ulangi pairing.",
            Self::PairTimeout => "Minta Host menyetujui lebih cepat, lalu ulangi.",
            Self::SasMismatch => "Hentikan sesi dan ulangi pairing.",
            Self::ProtocolMismatch => "Perbarui Host dan Agent ke versi yang sama.",
            Self::CryptoFailed => "Ulangi pairing dari awal.",
            Self::EncoderInitFailed => "Pilih encoder lain di pengaturan stream.",
            Self::EncoderRuntimeFailed => "Hentikan stream lalu mulai ulang encoder.",
            Self::OutputAuthFailed => "Periksa stream key dan URL di Output Settings.",
            Self::OutputDisconnected => "Tunggu reconnect otomatis; cek jaringan.",
            Self::OutputRateLimited => "Tunggu beberapa menit sebelum mencoba lagi.",
            Self::DiskFull => "Pilih folder rekaman lain atau kosongkan disk.",
            Self::RecordingFailed => "Periksa folder dan format rekaman.",
            Self::GpuDeviceLost => "Mulai ulang aplikasi; perbarui driver GPU.",
            Self::UpdateInvalid => "Unduh ulang update dari sumber resmi.",
            Self::Internal => "Ekspor diagnostik lalu laporkan masalah.",
        }
    }

    pub const fn is_fatal(self) -> bool {
        matches!(
            self,
            Self::ConfigInvalid
                | Self::CaptureUnsupported
                | Self::ProtocolMismatch
                | Self::SasMismatch
                | Self::UpdateInvalid
        )
    }
}

impl fmt::Display for ErrorCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// An error that is safe to surface in the UI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiError {
    pub code: ErrorCode,
    pub detail: String,
}

impl UiError {
    pub fn new(code: ErrorCode, detail: impl Into<String>) -> Self {
        Self {
            code,
            detail: detail.into(),
        }
    }

    pub fn title(&self) -> &'static str {
        self.code.title()
    }

    pub fn next_step(&self) -> &'static str {
        self.code.next_step()
    }
}

impl fmt::Display for UiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code, self.detail)
    }
}

impl std::error::Error for UiError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_code_has_copy_and_unique_wire_name() {
        let mut seen = std::collections::HashSet::new();
        for code in ErrorCode::ALL {
            assert!(seen.insert(code.as_str()), "duplicate code {code}");
            assert!(!code.title().is_empty(), "{code} has no title");
            assert!(!code.next_step().is_empty(), "{code} has no next step");
            assert!(
                code.next_step().len() > 8,
                "{code} next step is not actionable"
            );
        }
    }

    #[test]
    fn wire_names_match_serde() {
        for code in ErrorCode::ALL {
            let json = serde_json::to_string(&code).unwrap();
            assert_eq!(json, format!("\"{}\"", code.as_str()));
        }
    }

    #[test]
    fn ui_error_is_actionable() {
        let err = UiError::new(ErrorCode::OutputAuthFailed, "YouTube menolak key");
        assert_eq!(err.title(), "Stream key ditolak");
        assert!(err.next_step().contains("stream key"));
        assert!(!err.to_string().is_empty());
    }
}

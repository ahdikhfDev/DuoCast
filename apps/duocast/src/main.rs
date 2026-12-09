//! DuoCast desktop entry point.
//!
//! Phase 1 starts the native shell, loads configuration/database defensively and
//! proves the protocol/test-pattern foundation in `--no-ui` mode. Later phases add
//! capture, transport and output.

mod cli;

use std::fs::File;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::Context;
use clap::Parser;
use fs2::FileExt;
use tracing_subscriber::EnvFilter;
use tracing_subscriber::prelude::*;

use duocast_audio::{
    CHANNELS, ChannelConfig, JitterBuffer, LIMIT, MixClock, Mixer, OPUS_FRAME_SAMPLES, OpusCodec,
    SAMPLE_RATE as AUDIO_SAMPLE_RATE, encode_pcm16_wav, tone_stereo,
};
use duocast_capture::{AudioKind, CaptureEngine, CaptureStatus};
use duocast_compositor::{Compositor, SharedHostTexture};
use duocast_core::config::Config;
use duocast_core::ids::normalize_pair_code;
use duocast_core::layout::{CanvasSize, LayoutPreset};
use duocast_core::paths::AppPaths;
use duocast_core::scene::Scene;
use duocast_core::state::AppMode;
use duocast_core::test_pattern::{TestPattern, TestTone, peak_level};
use duocast_output::{
    AudioSettings, LiveEndpoint, LiveSession, OutputTarget, Publisher, VideoSettings,
};
use duocast_protocol::{
    ReplayWindow,
    control::{ControlMessage, decode_frame, encode_frame},
    crypto::{Direction, KeyPair, SessionCipher, SessionKeys},
    media::{AudioFlags, VideoFlags, VideoFrame, VideoHeader},
};
use duocast_session::Discovery;
use duocast_storage::Database;
use duocast_transport::{AgentSession, AutoApprover, HostRoom, HostServer, JoinRoom};
use duocast_ui::{Bootstrap, DuoCastApp, Screen};

use crate::cli::{Cli, ModeArg};

fn main() {
    if let Err(error) = run() {
        eprintln!("DuoCast fatal: {error:#}");
        std::process::exit(1);
    }
}

fn run() -> anyhow::Result<()> {
    let cli = Cli::parse();
    let paths = cli
        .data_dir
        .clone()
        .map(AppPaths::with_root)
        .unwrap_or_else(AppPaths::discover);
    paths.ensure().context("membuat folder aplikasi")?;

    let _log_guard = init_logging(&paths)?;
    tracing::info!(
        version = env!("CARGO_PKG_VERSION"),
        os = std::env::consts::OS,
        arch = std::env::consts::ARCH,
        "DuoCast starting"
    );

    let _lock = InstanceLock::acquire(&paths.lock_file(&cli.instance_name()))?;

    let load = Config::load_or_default(&paths);
    if let Some(warning) = &load.warning {
        tracing::warn!(%warning, "configuration repaired");
    }
    let config = load.config;

    let db = match Database::open(&paths.database_file()) {
        Ok(db) => Some(db),
        Err(error) => {
            tracing::error!(%error, "database unavailable");
            None
        }
    };

    if cli.diagnostics || cli.export.is_some() {
        let report = diagnostics_text(&paths, &config, db.as_ref());
        if let Some(path) = &cli.export {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::write(path, &report)?;
            println!("Diagnostik ditulis ke {}", path.display());
        } else {
            println!("{report}");
        }
        return Ok(());
    }

    if cli.discover_test {
        let report = discover_test()?;
        println!("{}", serde_json::to_string_pretty(&report)?);
        if !report
            .get("ok")
            .and_then(|value| value.as_bool())
            .unwrap_or(false)
        {
            anyhow::bail!("tidak ada Host DuoCast ditemukan di LAN");
        }
        return Ok(());
    }

    if let Some(url) = &cli.connection_test {
        let report = connection_test(url);
        println!("{}", serde_json::to_string_pretty(&report)?);
        if !report
            .get("ok")
            .and_then(|value| value.as_bool())
            .unwrap_or(false)
        {
            anyhow::bail!("connection test gagal: endpoint tidak bisa dihubungi");
        }
        return Ok(());
    }

    if cli.connection_self_test {
        let report = connection_self_test()?;
        println!("{}", serde_json::to_string_pretty(&report)?);
        if !report
            .get("ok")
            .and_then(|value| value.as_bool())
            .unwrap_or(false)
        {
            anyhow::bail!("connection self-test gagal");
        }
        return Ok(());
    }

    if cli.output_test {
        let report = output_test(&cli)?;
        println!("{}", serde_json::to_string_pretty(&report)?);
        if !report
            .get("ok")
            .and_then(|value| value.as_bool())
            .unwrap_or(false)
        {
            anyhow::bail!("output test gagal: FLV/H.264 tidak valid");
        }
        return Ok(());
    }

    if cli.program_test {
        let report = program_test(&cli)?;
        println!("{}", serde_json::to_string_pretty(&report)?);
        if !report
            .get("ok")
            .and_then(|value| value.as_bool())
            .unwrap_or(false)
        {
            anyhow::bail!("program test gagal: program/audio/fan-out tidak valid");
        }
        return Ok(());
    }

    if cli.rtmp_test {
        let report = rtmp_test(&cli)?;
        println!("{}", serde_json::to_string_pretty(&report)?);
        if !report
            .get("ok")
            .and_then(|value| value.as_bool())
            .unwrap_or(false)
        {
            anyhow::bail!("RTMP test gagal: stream loopback tidak valid");
        }
        return Ok(());
    }

    if cli.rtmp_fanout_test {
        let report = rtmp_fanout_test(&cli)?;
        println!("{}", serde_json::to_string_pretty(&report)?);
        if !report
            .get("ok")
            .and_then(|value| value.as_bool())
            .unwrap_or(false)
        {
            anyhow::bail!("RTMP fan-out test gagal: tiga listener tidak menerima stream");
        }
        return Ok(());
    }

    if cli.output_fail_test {
        let report = output_fail_test(&cli)?;
        println!("{}", serde_json::to_string_pretty(&report)?);
        if !report
            .get("ok")
            .and_then(|value| value.as_bool())
            .unwrap_or(false)
        {
            anyhow::bail!("output failure test gagal: slave rusak menghentikan output sehat");
        }
        return Ok(());
    }

    if cli.recovery_test {
        let report = recovery_test(&cli)?;
        println!("{}", serde_json::to_string_pretty(&report)?);
        if !report
            .get("ok")
            .and_then(|value| value.as_bool())
            .unwrap_or(false)
        {
            anyhow::bail!("recovery test gagal: output telat tidak pulih");
        }
        return Ok(());
    }

    if cli.audio_restart_test {
        let report = audio_restart_test()?;
        println!("{}", serde_json::to_string_pretty(&report)?);
        if !report
            .get("ok")
            .and_then(|value| value.as_bool())
            .unwrap_or(false)
        {
            anyhow::bail!("audio restart test gagal: video berhenti atau audio tidak aktif");
        }
        return Ok(());
    }

    if cli.audio_link_test || cli.audio_link_save.is_some() {
        let report = audio_link_test(&cli)?;
        println!("{}", serde_json::to_string_pretty(&report)?);
        if !report
            .get("ok")
            .and_then(|value| value.as_bool())
            .unwrap_or(false)
        {
            anyhow::bail!("audio link test gagal: paket hilang atau decode di luar batas");
        }
        return Ok(());
    }

    if cli.audio_opus_test || cli.audio_opus_save.is_some() {
        let report = audio_opus_test(&cli)?;
        println!("{}", serde_json::to_string_pretty(&report)?);
        if !report
            .get("ok")
            .and_then(|value| value.as_bool())
            .unwrap_or(false)
        {
            anyhow::bail!("audio Opus test gagal: round-trip atau bitrate di luar batas");
        }
        return Ok(());
    }

    if cli.audio_capture_test || cli.audio_capture_save.is_some() {
        let report = audio_capture_test(&cli)?;
        println!("{}", serde_json::to_string_pretty(&report)?);
        if !report
            .get("ok")
            .and_then(|value| value.as_bool())
            .unwrap_or(false)
        {
            anyhow::bail!("audio capture test tidak menerima PCM 48 kHz");
        }
        return Ok(());
    }

    if cli.audio_mix_test || cli.audio_mix_save.is_some() {
        let report = audio_mix_test(&cli)?;
        println!("{}", serde_json::to_string_pretty(&report)?);
        if !report
            .get("ok")
            .and_then(|value| value.as_bool())
            .unwrap_or(false)
        {
            anyhow::bail!("audio mix test gagal: peak/rms di luar batas");
        }
        return Ok(());
    }

    if cli.transport_test {
        let report = transport_test()?;
        println!("{}", serde_json::to_string_pretty(&report)?);
        if !report
            .get("ok")
            .and_then(|value| value.as_bool())
            .unwrap_or(false)
        {
            anyhow::bail!("transport test gagal: pairing atau frame tidak valid");
        }
        return Ok(());
    }

    if cli.shared_capture_test || cli.shared_capture_save.is_some() {
        let report = shared_capture_test(&cli)?;
        println!("{}", serde_json::to_string_pretty(&report)?);
        if !report
            .get("ok")
            .and_then(|value| value.as_bool())
            .unwrap_or(false)
        {
            anyhow::bail!("shared capture test gagal: frame tidak terbaca dari GPU");
        }
        return Ok(());
    }

    if cli.capture_test || cli.capture_save.is_some() {
        let report = capture_test(&cli)?;
        println!("{}", serde_json::to_string_pretty(&report)?);
        if !report
            .get("ok")
            .and_then(|value| value.as_bool())
            .unwrap_or(false)
        {
            anyhow::bail!("capture test tidak menerima frame/audio");
        }
        return Ok(());
    }

    if cli.no_ui {
        let report = headless_report(&paths, &config, db.as_ref())?;
        let json = serde_json::to_string_pretty(&report)?;
        if let Some(path) = &cli.export {
            std::fs::write(path, &json)?;
        }
        println!("{json}");
        return Ok(());
    }

    let code = cli.code.as_deref().and_then(normalize_pair_code);
    if cli.code.is_some() && code.is_none() {
        tracing::warn!("kode pairing diabaikan: harus 6 digit");
    }

    let (mode, screen) = match cli.mode {
        Some(ModeArg::Host) => (AppMode::Host, Some(Screen::Host)),
        Some(ModeArg::Agent) => (AppMode::Agent, Some(Screen::Agent)),
        None => (AppMode::Host, None),
    };
    let bootstrap = Bootstrap {
        mode,
        screen,
        agent_code: code,
        screenshot: cli.screenshot.clone(),
        screenshot_frames: cli.screenshot_frames,
        open_settings: cli.open_settings,
        open_diagnostics: cli.open_diagnostics,
        auto_capture: cli.auto_capture,
        host_pairing: cli.host_pairing,
        auto_approve: cli.auto_approve,
        join_host: cli.join_host.clone(),
        discover: cli.discover,
        auto_join: cli.auto_join,
        auto_live: cli.auto_live,
    };

    let viewport = egui::ViewportBuilder::default()
        .with_app_id("duocast")
        .with_title("DuoCast")
        .with_inner_size([1100.0, 660.0])
        .with_min_inner_size([1024.0, 640.0])
        .with_icon(Arc::new(app_icon()));

    let options = eframe::NativeOptions {
        viewport,
        renderer: eframe::Renderer::Wgpu,
        wgpu_options: wgpu_options(),
        centered: true,
        multisampling: 0,
        depth_buffer: 0,
        stencil_buffer: 0,
        ..Default::default()
    };

    let warning = load.warning.clone();
    eframe::run_native(
        "DuoCast",
        options,
        Box::new(move |cc| {
            Ok(Box::new(DuoCastApp::new(
                cc, paths, config, warning, db, bootstrap,
            )))
        }),
    )
    .map_err(|error| anyhow::anyhow!("eframe: {error}"))?;
    Ok(())
}

/// Request the Vulkan external-memory feature when the adapter offers it.
///
/// eframe creates the device, so the extra feature has to be injected through
/// its device descriptor. If the adapter cannot import D3D11 handles, the
/// compositor keeps the CPU upload fallback and the app still runs.
fn wgpu_options() -> eframe::egui_wgpu::WgpuConfiguration {
    use eframe::egui_wgpu::{SurfaceConfig, WgpuConfiguration, WgpuSetup};

    let mut config = WgpuConfiguration::default().with_surface_config(SurfaceConfig::LOW_LATENCY);
    if let WgpuSetup::CreateNew(setup) = &mut config.wgpu_setup {
        // Prefer the display adapter. On hybrid laptops the WGC capture device
        // is created on the integrated GPU, so a discrete-only wgpu adapter
        // cannot import its shared textures.
        setup.power_preference = eframe::wgpu::PowerPreference::LowPower;
        let base = Arc::clone(&setup.device_descriptor);
        setup.device_descriptor = Arc::new(move |adapter| {
            let mut descriptor = base(adapter);
            if adapter
                .features()
                .contains(eframe::wgpu::Features::VULKAN_EXTERNAL_MEMORY_WIN32)
            {
                descriptor.required_features |=
                    eframe::wgpu::Features::VULKAN_EXTERNAL_MEMORY_WIN32;
            }
            descriptor
        });
    }
    config
}

struct InstanceLock {
    _file: File,
}

impl InstanceLock {
    fn acquire(path: &Path) -> anyhow::Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)
            .with_context(|| format!("membuka lock {}", path.display()))?;
        file.try_lock_exclusive().map_err(|_| {
            anyhow::anyhow!(
                "DuoCast sudah berjalan untuk mode ini. Tutup instance lain atau gunakan --dev-instance."
            )
        })?;
        Ok(Self { _file: file })
    }
}

fn init_logging(paths: &AppPaths) -> anyhow::Result<tracing_appender::non_blocking::WorkerGuard> {
    let file_appender = tracing_appender::rolling::daily(paths.logs_dir(), "duocast.log");
    let (non_blocking, guard) = tracing_appender::non_blocking(file_appender);

    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| {
        EnvFilter::new(
            "info,eframe=warn,egui=warn,wgpu=warn,naga=warn,winit=warn,duocast_core=info,duocast_protocol=info,duocast_storage=info,duocast_ui=info",
        )
    });

    let file_layer = tracing_subscriber::fmt::layer()
        .json()
        .with_ansi(false)
        .with_writer(non_blocking)
        .with_target(true);

    let console_layer = tracing_subscriber::fmt::layer()
        .with_ansi(false)
        .with_writer(std::io::stderr)
        .with_target(false);

    tracing_subscriber::registry()
        .with(filter)
        .with(file_layer)
        .with(console_layer)
        .try_init()
        .map_err(|error| anyhow::anyhow!("tracing: {error}"))?;
    Ok(guard)
}

fn headless_report(
    paths: &AppPaths,
    config: &Config,
    db: Option<&Database>,
) -> anyhow::Result<serde_json::Value> {
    let mut checks = serde_json::Map::new();

    let mut pattern = TestPattern::new(320, 180);
    let frame = pattern.render(std::time::Duration::from_millis(250));
    let pattern_hash = fnv1a(frame);
    checks.insert(
        "test_pattern".into(),
        serde_json::json!({ "ok": frame.len() == 320 * 180 * 4 && frame.iter().any(|b| *b != 0), "hash": format!("{pattern_hash:016x}") }),
    );

    let mut tone = TestTone::new(48_000);
    let mut audio = vec![0.0f32; 4_800 * 2];
    tone.fill_stereo(&mut audio);
    let peak = peak_level(&audio);
    checks.insert(
        "test_tone".into(),
        serde_json::json!({ "ok": peak > 0.11 && peak < 0.13, "peak": peak }),
    );

    let host = KeyPair::from_secret_bytes([0x11; 32]);
    let agent = KeyPair::from_secret_bytes([0x22; 32]);
    let shared = host.diffie_hellman(agent.public_bytes());
    let keys = SessionKeys::derive(
        "HEADLESS-ROOM",
        host.public_bytes(),
        agent.public_bytes(),
        shared,
    )?;
    let sas_a = keys.sas();
    let sas_b = SessionKeys::derive(
        "HEADLESS-ROOM",
        host.public_bytes(),
        agent.public_bytes(),
        shared,
    )?
    .sas();
    checks.insert(
        "x25519_hkdf_sas".into(),
        serde_json::json!({ "ok": sas_a == sas_b && sas_a.len() == 6, "sas": sas_a }),
    );

    let cipher = SessionCipher::new(keys.video_key(), Direction::AgentToHost)?;
    let header = VideoHeader::new(VideoFlags::keyframe(), 1, 0, 320, 180);
    let sealed = VideoFrame::seal(&cipher, header, b"headless-h264")?;
    let (decoded_header, payload) = VideoFrame::open(&cipher, &sealed)?;
    checks.insert(
        "media_aead".into(),
        serde_json::json!({ "ok": decoded_header.frame_id == 1 && payload == b"headless-h264", "bytes": sealed.len() }),
    );

    let hello = ControlMessage::Hello {
        proto: duocast_protocol::PROTOCOL_VERSION,
        room_id: "HEADLESSROOM".into(),
        device_name: "headless".into(),
        platform: std::env::consts::OS.into(),
        pubkey: "test".into(),
        pair_code: "123456".into(),
        resume_token: None,
    };
    let encoded = encode_frame(&hello)?;
    let decoded = decode_frame(&encoded)?;
    checks.insert(
        "control_roundtrip".into(),
        serde_json::json!({ "ok": decoded == hello, "bytes": encoded.len() }),
    );

    let mut replay = ReplayWindow::new();
    let replay_ok = replay.check_and_update(1) && !replay.check_and_update(1);
    checks.insert(
        "replay_window".into(),
        serde_json::json!({ "ok": replay_ok }),
    );

    let scene = Scene::default();
    let layout_ok = scene
        .items
        .iter()
        .all(|item| item.rect().is_inside(scene.canvas.rect()));
    checks.insert(
        "layout".into(),
        serde_json::json!({ "ok": layout_ok, "items": scene.items.len(), "canvas": format!("{}x{}", scene.canvas.width, scene.canvas.height) }),
    );

    let mut config_check = config.clone();
    let config_ok = config_check.sanitize().is_empty();
    checks.insert(
        "config".into(),
        serde_json::json!({ "ok": config_ok, "path": paths.config_file().to_string_lossy() }),
    );

    if let Some(db) = db {
        let schema = db.schema_version().ok();
        let integrity = db.check_integrity().unwrap_or(false);
        let scenes = db.list_scenes("default").map(|s| s.len()).ok();
        let destinations = db.list_destinations("default").map(|d| d.len()).ok();
        checks.insert(
            "database".into(),
            serde_json::json!({ "ok": integrity, "schema": schema, "scenes": scenes, "destinations": destinations }),
        );
    } else {
        checks.insert(
            "database".into(),
            serde_json::json!({ "ok": false, "error": "unavailable" }),
        );
    }

    let all_ok = checks
        .values()
        .all(|value| value.get("ok").and_then(|v| v.as_bool()).unwrap_or(false));

    Ok(serde_json::json!({
        "ok": all_ok,
        "version": env!("CARGO_PKG_VERSION"),
        "protocol": duocast_protocol::PROTOCOL_VERSION,
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "data_dir": paths.config_dir.to_string_lossy(),
        "checks": checks,
    }))
}

fn capture_test(cli: &Cli) -> anyhow::Result<serde_json::Value> {
    let monitors = CaptureEngine::list_monitors();
    let mut engine = CaptureEngine::start(0, true, true)
        .map_err(|error| anyhow::anyhow!("capture start: {error}"))?;
    let started = std::time::Instant::now();
    let mut frame = None;
    while started.elapsed() < std::time::Duration::from_secs(5) {
        frame = engine.latest_frame();
        if frame.is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    // Let the frame loop settle so the report shows a later sequence and the
    // audio meters have enough samples.
    std::thread::sleep(std::time::Duration::from_millis(1_500));
    let levels = engine.audio_levels();
    let status = engine.status();
    let frame = engine.latest_frame().or(frame);

    if let (Some(path), Some(frame)) = (&cli.capture_save, frame.as_ref()) {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        image::save_buffer(
            path,
            &frame.rgba,
            frame.width,
            frame.height,
            image::ColorType::Rgba8,
        )?;
    }

    let frame_ok = frame
        .as_ref()
        .map(|frame| {
            frame.width > 0
                && frame.height > 0
                && frame.rgba.len() == (frame.width * frame.height * 4) as usize
        })
        .unwrap_or(false);
    let audio_ok = levels.mic_active || levels.system_active;
    let status_ok = matches!(status, CaptureStatus::Running | CaptureStatus::Stalled);
    let report = serde_json::json!({
        "ok": frame_ok && audio_ok && status_ok,
        "platform": std::env::consts::OS,
        "monitors": monitors.iter().map(|m| serde_json::json!({
            "index": m.index,
            "name": m.name,
            "width": m.width,
            "height": m.height,
            "primary": m.primary,
        })).collect::<Vec<_>>(),
        "status": format!("{status:?}"),
        "frame": frame.as_ref().map(|frame| serde_json::json!({
            "width": frame.width,
            "height": frame.height,
            "sequence": frame.sequence,
            "bytes": frame.rgba.len(),
        })),
        "audio": {
            "mic": levels.mic,
            "system": levels.system,
            "mic_active": levels.mic_active,
            "system_active": levels.system_active,
        },
        "saved": cli.capture_save.as_ref().map(|path| path.display().to_string()),
    });
    engine.stop();
    Ok(report)
}

/// TCP reachability check for an ingest URL; it never sends the RTMP handshake
/// or publishes media.
fn connection_test(url: &str) -> serde_json::Value {
    match duocast_output::test_rtmp_endpoint(url, Duration::from_secs(3)) {
        Ok(test) => serde_json::json!({
            "ok": true,
            "url": test.url,
            "address": test.address,
            "secure": test.secure,
            "latency_ms": test.latency_ms,
            "note": "TCP only; the RTMP handshake is not sent and the stream key is not verified",
        }),
        Err(error) => serde_json::json!({
            "ok": false,
            "url": url,
            "error": error,
        }),
    }
}

fn connection_self_test() -> anyhow::Result<serde_json::Value> {
    let listener = std::net::TcpListener::bind("127.0.0.1:0")?;
    let port = listener.local_addr()?.port();
    let reachable = connection_test(&format!("rtmp://127.0.0.1:{port}/live/test"));
    drop(listener);

    let closed = std::net::TcpListener::bind("127.0.0.1:0")?;
    let closed_port = closed.local_addr()?.port();
    drop(closed);
    let blocked = connection_test(&format!("rtmp://127.0.0.1:{closed_port}/live/test"));

    Ok(serde_json::json!({
        "ok": reachable["ok"] == true && blocked["ok"] == false,
        "reachable": reachable,
        "closed": blocked,
    }))
}

/// Encode a deterministic pattern with the selected hardware encoder and verify
/// the resulting H.264/AAC file with ffprobe.
fn output_test(cli: &Cli) -> anyhow::Result<serde_json::Value> {
    let path = cli.output_test_save.clone();
    if path.exists() {
        std::fs::remove_file(&path)?;
    }
    let settings = VideoSettings {
        width: 1920,
        height: 1080,
        fps: 30,
        bitrate_kbps: 6_000,
    };
    let mut publisher = Publisher::start_with_audio(
        settings.clone(),
        AudioSettings::default(),
        OutputTarget::File(path.clone()),
    )?;
    let encoder = publisher.encoder().to_owned();
    let mut pattern = TestPattern::new(settings.width, settings.height);
    let frames = settings.fps * 2;
    let audio_frames = AUDIO_SAMPLE_RATE / settings.fps;
    let mut phase = 0.0;
    for index in 0..frames {
        let time = Duration::from_secs_f64(f64::from(index) / f64::from(settings.fps));
        let rgba = pattern.render(time);
        publisher.push_frame(rgba)?;
        let mut audio = Vec::with_capacity((audio_frames * 2) as usize);
        tone_stereo(440.0, 0.2, audio_frames as usize, &mut audio, &mut phase);
        publisher.push_audio(&audio)?;
    }
    publisher.finish()?;

    let probe = std::process::Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-count_frames",
            "-show_entries",
            "stream=codec_type,codec_name,width,height,nb_read_frames",
            "-of",
            "json",
        ])
        .arg(&path)
        .output()?;
    if !probe.status.success() {
        anyhow::bail!(
            "ffprobe gagal: {}",
            String::from_utf8_lossy(&probe.stderr).trim()
        );
    }
    let report: serde_json::Value = serde_json::from_slice(&probe.stdout)?;
    let streams = report["streams"].as_array().cloned().unwrap_or_default();
    let video = streams
        .iter()
        .find(|stream| stream["codec_type"] == "video")
        .cloned()
        .unwrap_or_default();
    let audio = streams
        .iter()
        .find(|stream| stream["codec_type"] == "audio")
        .cloned()
        .unwrap_or_default();
    let codec = video["codec_name"].as_str().unwrap_or("");
    let audio_codec = audio["codec_name"].as_str().unwrap_or("");
    let width = video["width"].as_u64().unwrap_or(0);
    let height = video["height"].as_u64().unwrap_or(0);
    let read_frames = video["nb_read_frames"]
        .as_str()
        .and_then(|value| value.parse::<u64>().ok())
        .unwrap_or(0);
    let size = std::fs::metadata(&path).map(|meta| meta.len()).unwrap_or(0);

    Ok(serde_json::json!({
        "ok": codec == "h264"
            && audio_codec == "aac"
            && width == u64::from(settings.width)
            && height == u64::from(settings.height)
            && read_frames >= u64::from(frames) - 5,
        "encoder": encoder,
        "codec": codec,
        "audio_codec": audio_codec,
        "width": width,
        "height": height,
        "frames": read_frames,
        "bytes": size,
        "file": path.display().to_string(),
    }))
}

struct ProgramRun {
    adapter: String,
    backend: String,
    frames: u64,
    submitted: u64,
    dropped: u64,
    readback_bytes: usize,
    target: usize,
    mixer_underruns: u64,
    mixer_dropped_samples: u64,
    mixer_drift_drops: u64,
    mixer_drift_inserts: u64,
    status: duocast_output::LiveStatus,
}

/// Render the composed program and feed it to a live session for `seconds`,
/// mimicking the UI cadence: 10 ms mixer blocks and one video frame per tick.
fn run_program(
    endpoints: Vec<LiveEndpoint>,
    settings: &VideoSettings,
    seconds: f64,
) -> anyhow::Result<ProgramRun> {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::LowPower,
        compatible_surface: None,
        force_fallback_adapter: false,
        ..Default::default()
    }))
    .map_err(|error| anyhow::anyhow!("wgpu adapter: {error}"))?;
    let adapter_info = adapter.get_info();
    let canvas = CanvasSize::new(settings.width, settings.height);
    let (device, queue) =
        pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
            .map_err(|error| anyhow::anyhow!("wgpu device: {error}"))?;
    let mut compositor = Compositor::new(&device, &queue, canvas)
        .map_err(|error| anyhow::anyhow!("compositor: {error}"))?;
    let scene = Scene::from_preset(
        "program-test",
        "program-test",
        LayoutPreset::SideBySide,
        canvas,
    );
    compositor.render(&scene);

    let session = LiveSession::start(endpoints, settings.clone(), AudioSettings::default())?;
    let frames = (f64::from(settings.fps) * seconds).round().max(1.0) as u64;
    let block_frames = (AUDIO_SAMPLE_RATE / settings.fps) as usize;
    let target = block_frames * CHANNELS;
    let mix_block_frames = duocast_audio::MIX_BLOCK_FRAMES;
    let mut clock = MixClock::new(Instant::now());
    let (mut mic_phase, mut pc_phase, mut laptop_phase) = (0.0, 0.0, 0.0);
    let mut pending: Vec<f32> = Vec::with_capacity(target * 4);
    let mut submitted = 0u64;
    let mut dropped = 0u64;
    let mut readback_bytes = 0usize;
    let started = Instant::now();
    let frame_period = Duration::from_secs_f64(1.0 / f64::from(settings.fps));

    for index in 0..frames {
        let deadline = started + frame_period * index as u32;
        // Feed the mixer in 10 ms blocks, like the WASAPI capture callbacks do.
        loop {
            let now = Instant::now();
            if now >= deadline {
                break;
            }
            let mut mic = Vec::with_capacity(mix_block_frames * CHANNELS);
            let mut pc = Vec::with_capacity(mix_block_frames * CHANNELS);
            let mut laptop = Vec::with_capacity(mix_block_frames * CHANNELS);
            tone_stereo(440.0, 0.16, mix_block_frames, &mut mic, &mut mic_phase);
            tone_stereo(660.0, 0.12, mix_block_frames, &mut pc, &mut pc_phase);
            tone_stereo(
                880.0,
                0.08,
                mix_block_frames,
                &mut laptop,
                &mut laptop_phase,
            );
            clock.push_mic(&mic);
            clock.push_pc(&pc);
            clock.push_laptop(&laptop);
            clock.tick(now);
            pending.extend(clock.take_output());
            let next = (now + Duration::from_millis(10)).min(deadline);
            if let Some(wait) = next.checked_duration_since(Instant::now()) {
                std::thread::sleep(wait);
            }
        }
        let mut audio = Vec::with_capacity(target);
        let take = pending.len().min(target);
        audio.extend(pending.drain(..take));
        audio.resize(target, 0.0);

        compositor.update_test_pattern(Duration::from_secs_f64(
            index as f64 / f64::from(settings.fps),
        ));
        compositor.render(&scene);
        let rgba = compositor.read_program_rgba()?;
        readback_bytes += rgba.len();
        match session.submit_wait(rgba, audio, Duration::from_secs(10)) {
            duocast_output::SubmitResult::Queued => submitted += 1,
            duocast_output::SubmitResult::Dropped => dropped += 1,
            duocast_output::SubmitResult::Closed => {
                anyhow::bail!("worker output berhenti saat program test")
            }
        }
    }

    let drain_deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let status = session.status();
        if status
            .outputs
            .iter()
            .all(|output| output.frames >= submitted || output.recovered)
            || status.outputs.iter().all(|output| output.fatal)
            || Instant::now() >= drain_deadline
        {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let status = session.stop();

    Ok(ProgramRun {
        adapter: adapter_info.name,
        backend: format!("{:?}", adapter_info.backend),
        frames,
        submitted,
        dropped,
        readback_bytes,
        target,
        mixer_underruns: clock.underruns(),
        mixer_dropped_samples: clock.dropped_samples(),
        mixer_drift_drops: clock.drift_drops(),
        mixer_drift_inserts: clock.drift_inserts(),
        status,
    })
}

struct MediaProbe {
    codec: String,
    audio_codec: String,
    width: u64,
    height: u64,
    frames: u64,
    audio_rate: u64,
    audio_channels: u64,
    bytes: u64,
}

fn probe_media(path: &Path) -> anyhow::Result<MediaProbe> {
    let probe = std::process::Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-count_frames",
            "-show_entries",
            "stream=codec_type,codec_name,width,height,nb_read_frames,sample_rate,channels,duration",
            "-of",
            "json",
        ])
        .arg(path)
        .output()?;
    if !probe.status.success() {
        anyhow::bail!(
            "ffprobe gagal untuk {}: {}",
            path.display(),
            String::from_utf8_lossy(&probe.stderr).trim()
        );
    }
    let report: serde_json::Value = serde_json::from_slice(&probe.stdout)?;
    let streams = report["streams"].as_array().cloned().unwrap_or_default();
    let video = streams
        .iter()
        .find(|stream| stream["codec_type"] == "video")
        .cloned()
        .unwrap_or_default();
    let audio = streams
        .iter()
        .find(|stream| stream["codec_type"] == "audio")
        .cloned()
        .unwrap_or_default();
    Ok(MediaProbe {
        codec: video["codec_name"].as_str().unwrap_or("").to_owned(),
        audio_codec: audio["codec_name"].as_str().unwrap_or("").to_owned(),
        width: video["width"].as_u64().unwrap_or(0),
        height: video["height"].as_u64().unwrap_or(0),
        frames: video["nb_read_frames"]
            .as_str()
            .and_then(|value| value.parse::<u64>().ok())
            .unwrap_or(0),
        audio_rate: audio["sample_rate"]
            .as_str()
            .and_then(|value| value.parse::<u64>().ok())
            .unwrap_or(0),
        audio_channels: audio["channels"].as_u64().unwrap_or(0),
        bytes: std::fs::metadata(path).map(|meta| meta.len()).unwrap_or(0),
    })
}

fn probe_ok(probe: &MediaProbe, settings: &VideoSettings, frames: u64) -> bool {
    probe.codec == "h264"
        && probe.audio_codec == "aac"
        && probe.width == u64::from(settings.width)
        && probe.height == u64::from(settings.height)
        && probe.frames >= frames.saturating_sub(5)
        && probe.audio_rate == u64::from(AUDIO_SAMPLE_RATE)
        && probe.audio_channels == 2
}

fn outputs_json(status: &duocast_output::LiveStatus) -> Vec<serde_json::Value> {
    status
        .outputs
        .iter()
        .map(|output| {
            serde_json::json!({
                "label": output.label,
                "kind": format!("{:?}", output.kind),
                "encoder": output.encoder,
                "frames": output.frames,
                "restarts": output.restarts,
                "recovered": output.recovered,
                "fatal": output.fatal,
                "last_error": output.last_error,
            })
        })
        .collect()
}

fn program_test(cli: &Cli) -> anyhow::Result<serde_json::Value> {
    let seconds = cli.program_test_seconds.clamp(1.0, 10.0);
    let settings = VideoSettings {
        width: 1920,
        height: 1080,
        fps: 30,
        bitrate_kbps: 6_000,
    };
    let primary = cli.program_test_save.clone();
    if primary.exists() {
        std::fs::remove_file(&primary)?;
    }
    let mut output_paths = vec![primary];
    if !cli.program_test_fanout.as_os_str().is_empty() {
        let path = cli.program_test_fanout.clone();
        if path.exists() {
            std::fs::remove_file(&path)?;
        }
        output_paths.push(path);
    }
    for path in &cli.program_test_extra {
        if path.exists() {
            std::fs::remove_file(path)?;
        }
        output_paths.push(path.clone());
    }
    let endpoints: Vec<LiveEndpoint> = output_paths
        .iter()
        .enumerate()
        .map(|(index, path)| {
            let label = if index == 0 {
                "Utama".to_owned()
            } else {
                format!("Fan-out {index}")
            };
            LiveEndpoint::recording(label, path.clone())
        })
        .collect();
    let run = run_program(endpoints, &settings, seconds)?;

    let mut files = Vec::new();
    let mut all_ok = true;
    for path in &output_paths {
        let probe = probe_media(path)?;
        let file_ok = probe_ok(&probe, &settings, run.frames);
        all_ok &= file_ok;
        files.push(serde_json::json!({
            "ok": file_ok,
            "file": path.display().to_string(),
            "codec": probe.codec,
            "audio_codec": probe.audio_codec,
            "width": probe.width,
            "height": probe.height,
            "frames": probe.frames,
            "audio_rate": probe.audio_rate,
            "audio_channels": probe.audio_channels,
            "bytes": probe.bytes,
        }));
    }
    let same_container = output_paths
        .first()
        .and_then(|path| path.extension())
        .is_some_and(|extension| {
            output_paths
                .iter()
                .all(|path| path.extension() == Some(extension))
        });
    let identical_bytes = if output_paths.len() > 1 && same_container {
        let first = std::fs::read(&output_paths[0])?;
        output_paths[1..].iter().all(|path| {
            std::fs::read(path)
                .map(|bytes| bytes == first)
                .unwrap_or(false)
        })
    } else {
        true
    };

    let frames_ok =
        run.submitted == run.frames && run.dropped == 0 && run.status.frames_dropped == 0;
    let audio_ok = run.status.audio_samples == run.frames * run.target as u64;

    Ok(serde_json::json!({
        "ok": all_ok && frames_ok && audio_ok && identical_bytes
            && run.status.outputs.iter().all(|output| !output.fatal && output.frames >= run.frames),
        "shared": run.status.shared,
        "identical_bytes": identical_bytes,
        "adapter": run.adapter,
        "backend": run.backend,
        "seconds": seconds,
        "frames": run.frames,
        "submitted": run.submitted,
        "dropped": run.dropped,
        "queue_dropped": run.status.frames_dropped,
        "audio_samples": run.status.audio_samples,
        "audio_ok": audio_ok,
        "readback_bytes": run.readback_bytes,
        "mixer": {
            "underruns": run.mixer_underruns,
            "dropped_samples": run.mixer_dropped_samples,
            "drift_drops": run.mixer_drift_drops,
            "drift_inserts": run.mixer_drift_inserts,
        },
        "outputs": outputs_json(&run.status),
        "files": files,
    }))
}

/// Publish over real RTMP to an FFmpeg listener on loopback, then verify the
/// received FLV. This exercises the network mux path without a platform key.
fn rtmp_test(cli: &Cli) -> anyhow::Result<serde_json::Value> {
    let seconds = cli.rtmp_test_seconds.clamp(1.0, 10.0);
    let path = cli.rtmp_test_save.clone();
    if path.exists() {
        std::fs::remove_file(&path)?;
    }
    let record_path = cli.rtmp_test_record.clone();
    if record_path.exists() {
        std::fs::remove_file(&record_path)?;
    }
    let settings = VideoSettings {
        width: 1920,
        height: 1080,
        fps: 30,
        bitrate_kbps: 6_000,
    };
    let url = format!("rtmp://127.0.0.1:{}/live/duocast", cli.rtmp_test_port);
    let ffmpeg = std::env::var_os("DUOCAST_FFMPEG")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from("ffmpeg"));
    let mut server = std::process::Command::new(&ffmpeg)
        .args([
            "-hide_banner",
            "-loglevel",
            "warning",
            "-listen",
            "1",
            "-i",
            &url,
            "-c",
            "copy",
            "-y",
        ])
        .arg(&path)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|error| anyhow::anyhow!("RTMP listener gagal start: {error}"))?;
    // Give the listener time to bind before the publisher connects.
    std::thread::sleep(Duration::from_millis(1_000));
    let run = run_program(
        vec![
            LiveEndpoint::rtmp("RTMP loopback", url.clone()),
            LiveEndpoint::rtmp(
                "RTMP sengaja gagal",
                "rtmp://127.0.0.1:1/live/bad".to_owned(),
            ),
            LiveEndpoint::recording("Rekaman", record_path.clone()),
        ],
        &settings,
        seconds,
    )?;

    let wait_deadline = Instant::now() + Duration::from_secs(15);
    let mut server_exited = false;
    while Instant::now() < wait_deadline {
        if server.try_wait()?.is_some() {
            server_exited = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    if !server_exited {
        let _ = server.kill();
        let _ = server.wait();
    }
    let mut listener_log = String::new();
    if let Some(mut stderr) = server.stderr.take() {
        use std::io::Read;
        let _ = stderr.read_to_string(&mut listener_log);
    }

    let probe = probe_media(&path)?;
    let file_ok = probe_ok(&probe, &settings, run.frames);
    let record_probe = probe_media(&record_path)?;
    let record_ok = probe_ok(&record_probe, &settings, run.frames);
    let bad = run
        .status
        .outputs
        .iter()
        .find(|output| output.label == "RTMP sengaja gagal");
    let bad_failed = bad.is_some_and(|output| output.last_error.is_some());
    let healthy_ok = run
        .status
        .outputs
        .iter()
        .filter(|output| output.label != "RTMP sengaja gagal")
        .all(|output| !output.fatal && output.last_error.is_none() && output.frames >= run.frames);

    Ok(serde_json::json!({
        "ok": file_ok && record_ok && bad_failed && healthy_ok
            && run.submitted == run.frames
            && run.dropped == 0,
        "url": url,
        "shared": run.status.shared,
        "adapter": run.adapter,
        "backend": run.backend,
        "seconds": seconds,
        "frames": run.frames,
        "submitted": run.submitted,
        "dropped": run.dropped,
        "listener_exited": server_exited,
        "listener_log": listener_log.lines().filter(|line| !line.is_empty()).collect::<Vec<_>>(),
        "outputs": outputs_json(&run.status),
        "failed_output": {
            "ok": bad_failed,
            "label": bad.map(|output| output.label.clone()),
            "error": bad.and_then(|output| output.last_error.clone()),
        },
        "recording": {
            "path": record_path.display().to_string(),
            "ok": record_ok,
            "codec": record_probe.codec,
            "audio_codec": record_probe.audio_codec,
            "width": record_probe.width,
            "height": record_probe.height,
            "frames": record_probe.frames,
            "bytes": record_probe.bytes,
        },
        "file": {
            "path": path.display().to_string(),
            "ok": file_ok,
            "codec": probe.codec,
            "audio_codec": probe.audio_codec,
            "width": probe.width,
            "height": probe.height,
            "frames": probe.frames,
            "audio_rate": probe.audio_rate,
            "audio_channels": probe.audio_channels,
            "bytes": probe.bytes,
        },
    }))
}

fn spawn_rtmp_listener(
    ffmpeg: &Path,
    url: &str,
    path: &Path,
) -> anyhow::Result<std::process::Child> {
    std::process::Command::new(ffmpeg)
        .args([
            "-hide_banner",
            "-loglevel",
            "warning",
            "-listen",
            "1",
            "-i",
            url,
            "-c",
            "copy",
            "-y",
        ])
        .arg(path)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|error| anyhow::anyhow!("RTMP listener gagal start: {error}"))
}

fn wait_rtmp_listener(server: &mut std::process::Child, timeout: Duration) -> (bool, Vec<String>) {
    let deadline = Instant::now() + timeout;
    let mut exited = false;
    while Instant::now() < deadline {
        match server.try_wait() {
            Ok(Some(_)) => {
                exited = true;
                break;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(100)),
            Err(_) => break,
        }
    }
    if !exited {
        let _ = server.kill();
        let _ = server.wait();
    }
    let mut log = String::new();
    if let Some(mut stderr) = server.stderr.take() {
        use std::io::Read;
        let _ = stderr.read_to_string(&mut log);
    }
    let lines = log
        .lines()
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect();
    (exited, lines)
}

/// One shared encode to three real RTMP listeners; proves the Phase 6
/// three-output requirement without a platform key.
fn rtmp_fanout_test(cli: &Cli) -> anyhow::Result<serde_json::Value> {
    let seconds = cli.rtmp_fanout_seconds.clamp(1.0, 10.0);
    let directory = cli.rtmp_fanout_dir.clone();
    std::fs::create_dir_all(&directory)?;
    let settings = VideoSettings {
        width: 1920,
        height: 1080,
        fps: 30,
        bitrate_kbps: 6_000,
    };
    let ffmpeg = std::env::var_os("DUOCAST_FFMPEG")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from("ffmpeg"));
    let mut listeners = Vec::new();
    let mut endpoints = Vec::new();
    for index in 0..3u16 {
        let port = 19_400 + index;
        let url = format!("rtmp://127.0.0.1:{port}/live/fanout{index}");
        let path = directory.join(format!("listener-{index}.flv"));
        if path.exists() {
            std::fs::remove_file(&path)?;
        }
        let server = spawn_rtmp_listener(&ffmpeg, &url, &path)?;
        endpoints.push(LiveEndpoint::rtmp(
            format!("RTMP {}", index + 1),
            url.clone(),
        ));
        listeners.push((url, path, server));
    }
    std::thread::sleep(Duration::from_millis(1_000));
    let run = run_program(endpoints, &settings, seconds)?;

    let mut reports = Vec::new();
    let mut all_ok = true;
    for (url, path, mut server) in listeners {
        let (exited, log) = wait_rtmp_listener(&mut server, Duration::from_secs(15));
        let probe = probe_media(&path)?;
        let ok = probe_ok(&probe, &settings, run.frames);
        all_ok &= ok && exited;
        reports.push(serde_json::json!({
            "url": url,
            "path": path.display().to_string(),
            "ok": ok,
            "exited": exited,
            "codec": probe.codec,
            "audio_codec": probe.audio_codec,
            "width": probe.width,
            "height": probe.height,
            "frames": probe.frames,
            "bytes": probe.bytes,
            "log": log,
        }));
    }

    Ok(serde_json::json!({
        "ok": all_ok
            && run.status.shared
            && run.submitted == run.frames
            && run.dropped == 0
            && run.status.outputs.iter().all(|output| !output.fatal && output.frames >= run.frames),
        "shared": run.status.shared,
        "adapter": run.adapter,
        "backend": run.backend,
        "seconds": seconds,
        "frames": run.frames,
        "submitted": run.submitted,
        "dropped": run.dropped,
        "listeners": reports,
        "outputs": outputs_json(&run.status),
    }))
}

/// A tee slave that cannot open its recording must be isolated: the healthy
/// output keeps receiving frames and the broken one is flagged.
fn output_fail_test(_cli: &Cli) -> anyhow::Result<serde_json::Value> {
    let settings = VideoSettings {
        width: 1280,
        height: 720,
        fps: 30,
        bitrate_kbps: 3_000,
    };
    let good_path = std::path::PathBuf::from("./tmp/tee-fail-ok.flv");
    if good_path.exists() {
        std::fs::remove_file(&good_path)?;
    }
    let run = run_program(
        vec![
            LiveEndpoint::recording("Rekaman rusak", std::path::PathBuf::from("./tmp")),
            LiveEndpoint::recording("Rekaman valid", good_path.clone()),
        ],
        &settings,
        3.0,
    )?;
    let bad = run
        .status
        .outputs
        .iter()
        .find(|output| output.label == "Rekaman rusak");
    let good = run
        .status
        .outputs
        .iter()
        .find(|output| output.label == "Rekaman valid");
    let probe = probe_media(&good_path)?;
    let bad_flagged = bad.is_some_and(|output| output.last_error.is_some());
    let good_ok = good.is_some_and(|output| {
        output.last_error.is_none() && output.frames >= run.frames && !output.fatal
    }) && probe_ok(&probe, &settings, run.frames);

    Ok(serde_json::json!({
        "ok": run.status.shared && bad_flagged && good_ok,
        "shared": run.status.shared,
        "frames": run.frames,
        "submitted": run.submitted,
        "dropped": run.dropped,
        "bad_output": {
            "flagged": bad_flagged,
            "error": bad.and_then(|output| output.last_error.clone()),
        },
        "good_output": {
            "ok": good_ok,
            "frames": good.map(|output| output.frames),
            "bytes": probe.bytes,
            "codec": probe.codec,
            "audio_codec": probe.audio_codec,
        },
        "outputs": outputs_json(&run.status),
    }))
}

/// A late RTMP listener must recover while the healthy output keeps going.
/// Depending on timing FFmpeg's tee waits for the listener, or the per-slave
/// recovery publisher reconnects it; both are acceptable.
fn recovery_test(_cli: &Cli) -> anyhow::Result<serde_json::Value> {
    let directory = std::path::PathBuf::from("./tmp/recovery");
    std::fs::create_dir_all(&directory)?;
    let ffmpeg = std::env::var_os("DUOCAST_FFMPEG")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from("ffmpeg"));
    let healthy_url = "rtmp://127.0.0.1:19451/live/healthy";
    let late_url = "rtmp://127.0.0.1:19450/live/late";
    let healthy_path = directory.join("healthy.flv");
    let late_a_path = directory.join("late-a.flv");
    let late_b_path = directory.join("late-b.flv");
    for path in [&healthy_path, &late_a_path, &late_b_path] {
        if path.exists() {
            std::fs::remove_file(path)?;
        }
    }
    let mut healthy = spawn_rtmp_listener(&ffmpeg, healthy_url, &healthy_path)?;
    let mut late_a = spawn_rtmp_listener(&ffmpeg, late_url, &late_a_path)?;
    let ffmpeg_late = ffmpeg.clone();
    let late_b_thread = late_b_path.clone();
    let late_thread = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(1_500));
        let _ = late_a.kill();
        let _ = late_a.wait();
        std::thread::sleep(Duration::from_millis(2_000));
        spawn_rtmp_listener(
            &ffmpeg_late,
            "rtmp://127.0.0.1:19450/live/late",
            &late_b_thread,
        )
    });

    let settings = VideoSettings {
        width: 1280,
        height: 720,
        fps: 30,
        bitrate_kbps: 3_000,
    };
    let run = run_program(
        vec![
            LiveEndpoint::rtmp("RTMP sehat", healthy_url),
            LiveEndpoint::rtmp("RTMP telat", late_url),
        ],
        &settings,
        7.0,
    )?;
    let mut late = late_thread
        .join()
        .map_err(|_| anyhow::anyhow!("late listener thread gagal"))??;
    let (healthy_exited, _) = wait_rtmp_listener(&mut healthy, Duration::from_secs(15));
    let (late_exited, _) = wait_rtmp_listener(&mut late, Duration::from_secs(15));
    let healthy_probe = probe_media(&healthy_path)?;
    let late_probe = probe_media(&late_b_path)?;
    let late_status = run
        .status
        .outputs
        .iter()
        .find(|output| output.label == "RTMP telat");
    let late_recovered =
        late_status.is_some_and(|output| output.frames > 10 && output.last_error.is_none());
    let recovery_used = late_status.is_some_and(|output| output.recovered);
    let healthy_ok = healthy_exited && probe_ok(&healthy_probe, &settings, run.frames);
    let late_ok = late_exited && probe_ok(&late_probe, &settings, 15);
    let late_json = late_status.map(|output| {
        serde_json::json!({
            "frames": output.frames,
            "restarts": output.restarts,
            "last_error": output.last_error,
        })
    });

    Ok(serde_json::json!({
        "ok": run.status.shared && late_recovered && healthy_ok && late_ok,
        "shared": run.status.shared,
        "frames": run.frames,
        "submitted": run.submitted,
        "dropped": run.dropped,
        "healthy": {
            "ok": healthy_ok,
            "exited": healthy_exited,
            "frames": healthy_probe.frames,
            "bytes": healthy_probe.bytes,
        },
        "late": {
            "ok": late_ok,
            "exited": late_exited,
            "frames": late_probe.frames,
            "bytes": late_probe.bytes,
            "recovery_used": recovery_used,
            "status": late_json,
        },
        "outputs": outputs_json(&run.status),
    }))
}

fn audio_restart_test() -> anyhow::Result<serde_json::Value> {
    let mut engine = CaptureEngine::start(0, true, true)
        .map_err(|error| anyhow::anyhow!("capture start: {error}"))?;
    std::thread::sleep(Duration::from_millis(600));
    let before = engine
        .latest_frame()
        .map(|frame| frame.sequence)
        .unwrap_or(0);
    let ids = CaptureEngine::audio_device_ids();
    engine.restart_audio(true, true);
    std::thread::sleep(Duration::from_millis(800));
    let after = engine
        .latest_frame()
        .map(|frame| frame.sequence)
        .unwrap_or(0);
    let levels = engine.audio_levels();
    let video_running = engine.video_running();
    engine.stop();
    Ok(serde_json::json!({
        "ok": video_running && after >= before && (levels.mic_active || levels.system_active),
        "seq_before": before,
        "seq_after": after,
        "video_running": video_running,
        "mic_active": levels.mic_active,
        "system_active": levels.system_active,
        "mic_id": ids.0.is_some(),
        "render_id": ids.1.is_some(),
    }))
}

fn audio_link_test(cli: &Cli) -> anyhow::Result<serde_json::Value> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    runtime.block_on(async {
        let room = HostRoom {
            room_id: "AUDIOLINK1".into(),
            pair_code: "123456".into(),
            host_name: "Studio-PC".into(),
        };
        let join = JoinRoom {
            room_id: room.room_id.clone(),
            pair_code: room.pair_code.clone(),
        };
        let server = HostServer::bind(
            "127.0.0.1:0".parse()?,
            room,
            Arc::new(AutoApprover { approved: true }),
        )?;
        let addr = server.local_addr()?;
        let (mut host, mut agent) = tokio::try_join!(
            server.accept(),
            AgentSession::connect(addr, join, "Laptop-Test", "windows")
        )?;

        let mut codec = OpusCodec::new()?;
        let mut phase = 0.0;
        let mut tone = Vec::new();
        tone_stereo(
            440.0,
            0.5,
            AUDIO_SAMPLE_RATE as usize,
            &mut tone,
            &mut phase,
        );
        let mut encoded_bytes = 0usize;
        let mut sent = 0usize;
        for (index, frame) in tone
            .as_chunks::<{ OPUS_FRAME_SAMPLES * CHANNELS }>()
            .0
            .iter()
            .enumerate()
        {
            let packet = codec.encode(frame)?.to_vec();
            encoded_bytes += packet.len();
            agent.send_audio(AudioFlags::empty(), index as u64 * 20_000, &packet)?;
            sent += 1;
        }

        let mut jitter = JitterBuffer::new(3);
        let mut received = 0usize;
        let mut decoded = Vec::new();
        for _ in 0..sent {
            let (header, packet) =
                tokio::time::timeout(Duration::from_secs(2), host.recv_audio()).await??;
            jitter.push(header.seq, packet);
            received += 1;
            while let Some((_seq, packet)) = jitter.pop() {
                decoded.extend_from_slice(codec.decode(&packet)?);
            }
        }
        while let Some((_seq, packet)) = jitter.pop() {
            decoded.extend_from_slice(codec.decode(&packet)?);
        }
        let peak = peak_level(&decoded);
        let rms = rms(&decoded);
        let kbps = encoded_bytes as f32 * 8.0 / 1_000.0;
        let gaps = jitter.gaps();
        let wav_path = cli.audio_link_save.as_ref().map(|path| {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).ok();
            }
            std::fs::write(path, encode_pcm16_wav(&decoded)).ok();
            path.display().to_string()
        });
        server.close();

        Ok(serde_json::json!({
            "ok": received == sent && rms > 0.2 && (60.0..220.0).contains(&kbps),
            "listen": addr.to_string(),
            "sent": sent,
            "received": received,
            "gaps": gaps,
            "bytes": encoded_bytes,
            "kbps": kbps,
            "decoded_frames": decoded.len() / CHANNELS,
            "peak": peak,
            "rms": rms,
            "wav": wav_path,
        }))
    })
}

fn audio_opus_test(cli: &Cli) -> anyhow::Result<serde_json::Value> {
    let mut codec = OpusCodec::new()?;
    let mut phase = 0.0;
    let mut input = Vec::new();
    tone_stereo(
        1_000.0,
        0.5,
        AUDIO_SAMPLE_RATE as usize,
        &mut input,
        &mut phase,
    );
    let mut packets = 0usize;
    let mut bytes = 0usize;
    let mut decoded = Vec::new();
    for frame in input.as_chunks::<{ OPUS_FRAME_SAMPLES * CHANNELS }>().0 {
        let packet = codec.encode(frame)?.to_vec();
        bytes += packet.len();
        packets += 1;
        decoded.extend_from_slice(codec.decode(&packet)?);
    }
    let peak = peak_level(&decoded);
    let rms = rms(&decoded);
    let kbps = bytes as f32 * 8.0 / 1_000.0;
    let wav_path = cli.audio_opus_save.as_ref().map(|path| {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).ok();
        }
        std::fs::write(path, encode_pcm16_wav(&decoded)).ok();
        path.display().to_string()
    });

    Ok(serde_json::json!({
        "ok": packets == 50 && (60.0..220.0).contains(&kbps) && rms > 0.2,
        "packets": packets,
        "bytes": bytes,
        "kbps": kbps,
        "decoded_frames": decoded.len() / CHANNELS,
        "peak": peak,
        "rms": rms,
        "wav": wav_path,
    }))
}

fn audio_capture_test(cli: &Cli) -> anyhow::Result<serde_json::Value> {
    let seconds = cli.audio_capture_seconds.clamp(0.5, 10.0);
    let mut engine = CaptureEngine::start(0, true, true)
        .map_err(|error| anyhow::anyhow!("capture start: {error}"))?;
    let mut mixer = Mixer::new();
    mixer.set_configs(
        ChannelConfig::new(-3.0, false),
        ChannelConfig::new(-6.0, false),
        ChannelConfig::new(0.0, true),
    );
    let mut mic_all = Vec::new();
    let mut system_all = Vec::new();
    let mut mixed = Vec::new();
    let started = Instant::now();
    while started.elapsed() < Duration::from_secs_f32(seconds) {
        let mic = engine.take_audio_pcm(AudioKind::Mic);
        let system = engine.take_audio_pcm(AudioKind::System);
        let frames = mic.len().max(system.len()) / 2;
        if frames > 0 {
            let mut mic_block = vec![0.0f32; frames * 2];
            let mut system_block = vec![0.0f32; frames * 2];
            let laptop_block = vec![0.0f32; frames * 2];
            mic_block[..mic.len()].copy_from_slice(&mic);
            system_block[..system.len()].copy_from_slice(&system);
            let mut out = vec![0.0f32; frames * 2];
            mixer.mix(&mic_block, &system_block, &laptop_block, &mut out);
            mixed.extend_from_slice(&out);
            mic_all.extend_from_slice(&mic);
            system_all.extend_from_slice(&system);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    engine.stop();

    let mic_frames = mic_all.len() / 2;
    let system_frames = system_all.len() / 2;
    let mixed_peak = peak_level(&mixed);
    let mixed_rms = rms(&mixed);
    let wav_path = cli.audio_capture_save.as_ref().map(|path| {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).ok();
        }
        std::fs::write(path, encode_pcm16_wav(&mixed)).ok();
        path.display().to_string()
    });

    Ok(serde_json::json!({
        "ok": mic_frames > 0 || system_frames > 0,
        "seconds": seconds,
        "sample_rate": AUDIO_SAMPLE_RATE,
        "mic_frames": mic_frames,
        "system_frames": system_frames,
        "mic_peak": peak_level(&mic_all),
        "system_peak": peak_level(&system_all),
        "mixed_peak": mixed_peak,
        "mixed_rms": mixed_rms,
        "wav": wav_path,
    }))
}

fn rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    (samples.iter().map(|sample| sample * sample).sum::<f32>() / samples.len() as f32).sqrt()
}

fn audio_mix_test(cli: &Cli) -> anyhow::Result<serde_json::Value> {
    let frames = AUDIO_SAMPLE_RATE as usize / 2;
    let mut mic = Vec::with_capacity(frames * 2);
    let mut pc = Vec::with_capacity(frames * 2);
    let mut mic_phase = 0.0;
    let mut pc_phase = 0.0;
    tone_stereo(440.0, 0.5, frames, &mut mic, &mut mic_phase);
    tone_stereo(880.0, 0.25, frames, &mut pc, &mut pc_phase);
    let laptop = vec![0.0f32; frames * 2];

    let mut mixer = Mixer::new();
    mixer.set_configs(
        ChannelConfig::new(-6.0, false),
        ChannelConfig::new(-6.0, false),
        ChannelConfig::new(-6.0, false),
    );
    let mut out = vec![0.0f32; frames * 2];
    let levels = mixer.mix(&mic, &pc, &laptop, &mut out);

    let wav_path = cli.audio_mix_save.as_ref().map(|path| {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).ok();
        }
        std::fs::write(path, encode_pcm16_wav(&out)).ok();
        path.display().to_string()
    });

    Ok(serde_json::json!({
        "ok": levels.mix.peak <= LIMIT + 1e-6 && levels.mix.rms > 0.1,
        "frames": frames,
        "sample_rate": AUDIO_SAMPLE_RATE,
        "peak": levels.mix.peak,
        "rms": levels.mix.rms,
        "mic_rms": levels.mic.rms,
        "pc_rms": levels.pc.rms,
        "wav": wav_path,
    }))
}

fn discover_test() -> anyhow::Result<serde_json::Value> {
    let discovery = Discovery::start(Duration::from_secs(2))?;
    let started = Instant::now();
    let hosts = loop {
        if let Some(hosts) = discovery.try_results() {
            break hosts;
        }
        if started.elapsed() >= Duration::from_secs(4) {
            break Vec::new();
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    Ok(serde_json::json!({
        "ok": !hosts.is_empty(),
        "count": hosts.len(),
        "hosts": hosts.iter().map(|host| serde_json::json!({
            "name": host.host,
            "instance": host.instance,
            "addr": host.addr.to_string(),
            "room": host.room_id,
            "proto": host.protocol,
        })).collect::<Vec<_>>(),
    }))
}

fn transport_test() -> anyhow::Result<serde_json::Value> {
    use std::sync::Arc;

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    runtime.block_on(async {
        let room = HostRoom {
            room_id: "R7K2M9QX4A1B".into(),
            pair_code: "123456".into(),
            host_name: "Studio-PC".into(),
        };
        let join = JoinRoom {
            room_id: room.room_id.clone(),
            pair_code: room.pair_code.clone(),
        };
        let server = HostServer::bind(
            "127.0.0.1:0".parse()?,
            room.clone(),
            Arc::new(AutoApprover { approved: true }),
        )?;
        let addr = server.local_addr()?;
        let started = Instant::now();
        let (mut host, mut agent) = tokio::try_join!(
            server.accept(),
            AgentSession::connect(addr, join, "Laptop-Test", "windows")
        )?;
        let sas_match = host.sas() == agent.sas();

        let payload = vec![0x5A; 4096];
        let frame_id = agent
            .send_video(VideoFlags::keyframe(), 960, 540, 1_000, &payload)
            .await?;
        let (header, received) = host.recv_video().await?;
        let bytes_match = received == payload;

        agent.send_control(&ControlMessage::Ping { t0: 7 }).await?;
        let ping = host.recv_control().await?;
        let control_ok = matches!(ping, ControlMessage::Ping { t0: 7 });

        server.close();
        Ok(serde_json::json!({
            "ok": sas_match && bytes_match && control_ok,
            "listen": addr.to_string(),
            "sas": host.sas(),
            "sas_match": sas_match,
            "frame_id": frame_id,
            "width": header.width,
            "height": header.height,
            "keyframe": header.flags.is_keyframe(),
            "bytes": received.len(),
            "bytes_match": bytes_match,
            "control_ok": control_ok,
            "elapsed_ms": started.elapsed().as_millis() as u64,
        }))
    })
}

fn shared_capture_test(cli: &Cli) -> anyhow::Result<serde_json::Value> {
    const WIDTH: u32 = 1920;
    const HEIGHT: u32 = 1080;
    const BYTES_PER_ROW: u32 = WIDTH * 4;

    let monitors = CaptureEngine::list_monitors();
    let mut engine = CaptureEngine::start_shared(0, false, false)
        .map_err(|error| anyhow::anyhow!("shared capture start: {error}"))?;

    let deadline = Instant::now() + Duration::from_secs(3);
    let (shared_textures, first_frame) = loop {
        let textures = engine.shared_textures();
        let frame = engine.latest_shared_frame();
        if !textures.is_empty()
            && let Some(frame) = frame
        {
            break (textures, frame);
        }
        if Instant::now() >= deadline {
            engine.stop();
            anyhow::bail!("shared capture tidak menghasilkan frame dalam 3 detik");
        }
        std::thread::sleep(Duration::from_millis(20));
    };

    // Sample the publish rate instead of stopping at the first frame. This is
    // the capture-side benchmark; the UI compositor runs separately. No wgpu
    // import happens yet, so every slot can be released immediately.
    let sample_start = Instant::now();
    let sample_duration = Duration::from_millis(1_500);
    let slot_flags = engine.shared_slot_flags();
    let mut last = first_frame;
    while sample_start.elapsed() < sample_duration {
        if let Some(frame) = engine.latest_shared_frame()
            && frame.sequence != last.sequence
        {
            for flag in slot_flags.iter() {
                flag.store(true, std::sync::atomic::Ordering::Release);
            }
            last = frame;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    let shared_frame = last;
    let capture_fps = shared_frame.sequence.saturating_sub(first_frame.sequence) as f64
        / sample_start.elapsed().as_secs_f64();

    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::LowPower,
        compatible_surface: None,
        force_fallback_adapter: false,
        ..Default::default()
    }))
    .map_err(|error| anyhow::anyhow!("wgpu adapter: {error}"))?;
    let info = adapter.get_info();
    if info.backend != wgpu::Backend::Vulkan {
        engine.stop();
        anyhow::bail!(
            "shared capture test butuh backend Vulkan, dapat {:?}",
            info.backend
        );
    }
    if !adapter
        .features()
        .contains(wgpu::Features::VULKAN_EXTERNAL_MEMORY_WIN32)
    {
        engine.stop();
        anyhow::bail!("adapter Vulkan tidak mendukung VK_KHR_external_memory_win32");
    }
    let descriptor = wgpu::DeviceDescriptor {
        required_features: wgpu::Features::VULKAN_EXTERNAL_MEMORY_WIN32,
        ..Default::default()
    };
    let (device, queue) = pollster::block_on(adapter.request_device(&descriptor))
        .map_err(|error| anyhow::anyhow!("wgpu device: {error}"))?;

    let mut compositor = Compositor::new(&device, &queue, CanvasSize::HD1080)
        .map_err(|error| anyhow::anyhow!("compositor: {error}"))?;
    let gpu_textures: Vec<SharedHostTexture> = shared_textures
        .iter()
        .map(|texture| SharedHostTexture {
            handle: texture.handle,
            width: texture.width,
            height: texture.height,
        })
        .collect();
    compositor
        .import_shared_host(&gpu_textures)
        .map_err(|error| anyhow::anyhow!("import shared texture: {error}"))?;
    compositor.select_shared_host(shared_frame.slot);

    let scene = Scene::from_preset(
        "shared-test",
        "shared-test",
        LayoutPreset::SideBySide,
        CanvasSize::HD1080,
    );
    compositor.render(&scene);

    let readback = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("duocast-shared-readback"),
        size: u64::from(BYTES_PER_ROW) * u64::from(HEIGHT),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("duocast-shared-readback-encoder"),
    });
    encoder.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture: compositor.program_texture(),
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &readback,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(BYTES_PER_ROW),
                rows_per_image: Some(HEIGHT),
            },
        },
        wgpu::Extent3d {
            width: WIDTH,
            height: HEIGHT,
            depth_or_array_layers: 1,
        },
    );
    queue.submit(Some(encoder.finish()));

    let slice = readback.slice(..);
    let (sender, receiver) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |result| {
        let _ = sender.send(result);
    });
    device
        .poll(wgpu::PollType::wait_indefinitely())
        .map_err(|error| anyhow::anyhow!("poll: {error}"))?;
    receiver
        .recv()
        .map_err(|error| anyhow::anyhow!("map callback: {error}"))?
        .map_err(|error| anyhow::anyhow!("map readback: {error}"))?;
    let data = slice
        .get_mapped_range()
        .map_err(|error| anyhow::anyhow!("mapped range: {error}"))?
        .to_vec();
    readback.unmap();

    let total = u64::from(WIDTH) * u64::from(HEIGHT);
    let mut lit = 0u64;
    let mut sums = [0u64; 3];
    for pixel in data.as_chunks::<4>().0 {
        let brightness = u32::from(pixel[0]) + u32::from(pixel[1]) + u32::from(pixel[2]);
        if brightness > 24 {
            lit += 1;
        }
        sums[0] += u64::from(pixel[0]);
        sums[1] += u64::from(pixel[1]);
        sums[2] += u64::from(pixel[2]);
    }
    let lit_ratio = lit as f64 / total as f64;
    let avg_rgb = [sums[0] / total, sums[1] / total, sums[2] / total];

    if let Some(path) = &cli.shared_capture_save {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        image::save_buffer(path, &data, WIDTH, HEIGHT, image::ColorType::Rgba8)?;
    }

    engine.stop();
    Ok(serde_json::json!({
        "ok": lit_ratio > 0.05,
        "platform": std::env::consts::OS,
        "monitors": monitors.iter().map(|m| serde_json::json!({
            "index": m.index,
            "name": m.name,
            "width": m.width,
            "height": m.height,
        })).collect::<Vec<_>>(),
        "adapter": info.name,
        "backend": format!("{:?}", info.backend),
        "shared_textures": shared_textures.len(),
        "slot": shared_frame.slot,
        "sequence": shared_frame.sequence,
        "capture_fps": capture_fps,
        "width": WIDTH,
        "height": HEIGHT,
        "lit_ratio": lit_ratio,
        "avg_rgb": avg_rgb,
        "saved": cli.shared_capture_save.as_ref().map(|path| path.display().to_string()),
    }))
}

fn diagnostics_text(paths: &AppPaths, config: &Config, db: Option<&Database>) -> String {
    let mut out = String::new();
    out.push_str("DuoCast diagnostics\n");
    out.push_str(&format!("version: {}\n", env!("CARGO_PKG_VERSION")));
    out.push_str(&format!(
        "protocol: {}\n",
        duocast_protocol::PROTOCOL_VERSION
    ));
    out.push_str(&format!(
        "os: {} / {}\n",
        std::env::consts::OS,
        std::env::consts::ARCH
    ));
    out.push_str("renderer: wgpu (eframe)\n");
    out.push_str(&format!("config: {}\n", paths.config_file().display()));
    out.push_str(&format!("database: {}\n", paths.database_file().display()));
    out.push_str(&format!("logs: {}\n", paths.logs_dir().display()));
    out.push_str(&format!("relay: {}\n", config.network.relay_url));
    out.push_str(&format!(
        "canvas: {}x{} @ {} fps, {} kbps\n",
        config.canvas.width, config.canvas.height, config.canvas.fps, config.canvas.bitrate_kbps
    ));
    out.push_str(&format!("encoder: {}\n", config.encoder.preference));
    out.push_str("stream_keys: <keychain, not reported>\n");
    if let Some(db) = db {
        out.push_str(&format!("db_schema: {:?}\n", db.schema_version().ok()));
        out.push_str(&format!("db_integrity: {:?}\n", db.check_integrity().ok()));
        out.push_str(&format!(
            "scenes: {:?}\ndestinations: {:?}\n",
            db.list_scenes("default").map(|s| s.len()).ok(),
            db.list_destinations("default").map(|d| d.len()).ok()
        ));
    } else {
        out.push_str("database: unavailable\n");
    }
    out
}

fn fnv1a(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf29ce484222325u64;
    for byte in bytes {
        hash ^= *byte as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

fn app_icon() -> egui::IconData {
    let size = 64u32;
    let mut rgba = vec![0u8; (size * size * 4) as usize];
    let mut put = |x: u32, y: u32, color: [u8; 4]| {
        let index = ((y * size + x) * 4) as usize;
        rgba[index..index + 4].copy_from_slice(&color);
    };
    for y in 0..size {
        for x in 0..size {
            let dx = if x < 14 { 14 - x } else { x.saturating_sub(50) };
            let dy = if y < 14 { 14 - y } else { y.saturating_sub(50) };
            if dx * dx + dy * dy <= 196 {
                put(x, y, [0x4F, 0x8C, 0xFF, 255]);
            }
        }
    }
    for (x0, y0, x1, y1) in [(14, 19, 30, 35), (32, 24, 48, 40)] {
        for y in y0..y1 {
            for x in x0..x1 {
                put(x, y, [255, 255, 255, 255]);
            }
        }
    }
    for y in 12..19 {
        for x in 49..56 {
            let dx = x as i32 - 52;
            let dy = y as i32 - 15;
            if dx * dx + dy * dy <= 12 {
                put(x, y, [0xFF, 0x4D, 0x4F, 255]);
            }
        }
    }
    egui::IconData {
        rgba,
        width: size,
        height: size,
    }
}

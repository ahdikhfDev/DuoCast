//! Relay entry point.
//!
//! Phase 7 owns the QUIC room matching, opaque forwarding, rate limiting and
//! metrics. This binary exists now so the workspace, deployment unit and CLI shape
//! are fixed early; it refuses to pretend a socket is serving production traffic.

use clap::Parser;
use tracing_subscriber::EnvFilter;

#[derive(Debug, Parser)]
#[command(
    name = "duocast-relay",
    version,
    about = "DuoCast relay (Phase 7 skeleton)"
)]
struct Cli {
    /// UDP address the relay will bind once forwarding is implemented.
    #[arg(long, default_value = "0.0.0.0:443")]
    bind: String,

    /// Development mode: in-memory rooms, verbose logs, no TLS pinning.
    #[arg(long)]
    dev: bool,

    /// Print the planned health endpoint and exit.
    #[arg(long)]
    health_check: bool,
}

fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .with_target(false)
        .init();

    tracing::info!(
        version = env!("CARGO_PKG_VERSION"),
        bind = %cli.bind,
        dev = cli.dev,
        "duocast-relay starting (Phase 7 skeleton)"
    );

    if cli.health_check {
        println!(
            "duocast-relay {} · bind {} · dev={} · forwarding not implemented yet",
            env!("CARGO_PKG_VERSION"),
            cli.bind,
            cli.dev
        );
        return Ok(());
    }

    anyhow::bail!(
        "duocast-relay belum mengimplementasikan room/QUIC forwarding (Fase 7). \
Gunakan --health-check untuk memeriksa build, atau jalankan aplikasi desktop untuk mode Phase 1."
    );
}

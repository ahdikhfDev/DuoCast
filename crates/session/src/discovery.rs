//! mDNS advertisement and LAN discovery for DuoCast.
//!
//! Hosts publish `_duocast._udp.local.` with the room id and protocol version.
//! The six-digit pairing code is deliberately **not** published; the user still
//! has to read it from the Host UI and the Host must approve the SAS.

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use if_addrs::IfAddr;
use mdns_sd::{ServiceDaemon, ServiceEvent, ServiceInfo};

use crate::SessionError;

pub const SERVICE_TYPE: &str = "_duocast._udp.local.";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscoveredHost {
    pub instance: String,
    pub host: String,
    pub addr: SocketAddr,
    pub room_id: String,
    pub protocol: u16,
}

/// Publish the Host on the LAN. The daemon must stay alive while the Host is
/// listening; dropping it unregisters the service.
pub fn advertise(room_id: &str, host_name: &str, port: u16) -> Option<ServiceDaemon> {
    let daemon = match ServiceDaemon::new() {
        Ok(daemon) => daemon,
        Err(error) => {
            tracing::warn!(%error, "mDNS daemon unavailable");
            return None;
        }
    };
    let instance = format!("DuoCast-{room_id}");
    let host = format!("duocast-{}.local.", room_id.to_ascii_lowercase());
    let info = match ServiceInfo::new(
        SERVICE_TYPE,
        &instance,
        &host,
        IpAddr::V4(Ipv4Addr::UNSPECIFIED),
        port,
        &[("room", room_id), ("proto", "1"), ("host", host_name)][..],
    ) {
        Ok(info) => info.enable_addr_auto(),
        Err(error) => {
            tracing::warn!(%error, "mDNS service info invalid");
            return None;
        }
    };
    if let Err(error) = daemon.register(info) {
        tracing::warn!(%error, "mDNS registration failed");
        return None;
    }
    tracing::info!(room = %room_id, port, "mDNS Host advertised");
    Some(daemon)
}

pub struct Discovery {
    results: Receiver<Vec<DiscoveredHost>>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Discovery {
    /// Browse for `timeout`, then deliver one snapshot of resolved Hosts.
    pub fn start(timeout: Duration) -> Result<Self, SessionError> {
        let (sender, results) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_thread = Arc::clone(&stop);
        let thread = std::thread::Builder::new()
            .name("duocast-discovery".into())
            .spawn(move || {
                let daemon = match ServiceDaemon::new() {
                    Ok(daemon) => daemon,
                    Err(error) => {
                        tracing::warn!(%error, "mDNS discovery unavailable");
                        let _ = sender.send(Vec::new());
                        return;
                    }
                };
                let events = match daemon.browse(SERVICE_TYPE) {
                    Ok(events) => events,
                    Err(error) => {
                        tracing::warn!(%error, "mDNS browse failed");
                        let _ = sender.send(Vec::new());
                        let _ = daemon.shutdown();
                        return;
                    }
                };
                let started = Instant::now();
                let locals = local_ipv4_subnets();
                let mut best: HashMap<(String, u16), (u8, DiscoveredHost)> = HashMap::new();
                while !stop_thread.load(Ordering::Acquire) && started.elapsed() < timeout {
                    match events.recv_timeout(Duration::from_millis(200)) {
                        Ok(ServiceEvent::ServiceResolved(info)) => {
                            let room_id = info
                                .get_property_val_str("room")
                                .unwrap_or_default()
                                .to_owned();
                            if room_id.is_empty() {
                                continue;
                            }
                            let protocol = info
                                .get_property_val_str("proto")
                                .and_then(|value| value.parse::<u16>().ok())
                                .unwrap_or(1);
                            let host = info
                                .get_property_val_str("host")
                                .unwrap_or_else(|| info.get_hostname())
                                .to_owned();
                            let port = info.get_port();
                            for ip in info.get_addresses_v4() {
                                let score = address_score(ip, &locals);
                                let candidate = DiscoveredHost {
                                    instance: info.get_fullname().to_owned(),
                                    host: host.clone(),
                                    addr: SocketAddr::new(IpAddr::V4(ip), port),
                                    room_id: room_id.clone(),
                                    protocol,
                                };
                                let key = (room_id.clone(), port);
                                match best.get(&key) {
                                    Some((best_score, _)) if *best_score >= score => {}
                                    _ => {
                                        best.insert(key, (score, candidate));
                                    }
                                }
                            }
                        }
                        Ok(_) => {}
                        Err(_) => {}
                    }
                }
                let _ = sender.send(best.into_values().map(|(_, host)| host).collect());
                let _ = daemon.shutdown();
            })
            .map_err(|error| SessionError::Thread(error.to_string()))?;

        Ok(Self {
            results,
            stop,
            thread: Some(thread),
        })
    }

    pub fn try_results(&self) -> Option<Vec<DiscoveredHost>> {
        self.results.try_recv().ok()
    }
}

impl Drop for Discovery {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn local_ipv4_subnets() -> Vec<(u32, u32)> {
    if_addrs::get_if_addrs()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|interface| match interface.addr {
            IfAddr::V4(v4) if !v4.ip.is_loopback() => {
                Some((u32::from(v4.ip), u32::from(v4.netmask)))
            }
            _ => None,
        })
        .collect()
}

/// Prefer an address on the same subnet as one of the Agent's interfaces;
/// fall back to any private address, then link-local/loopback.
fn address_score(ip: Ipv4Addr, locals: &[(u32, u32)]) -> u8 {
    if ip.is_loopback() {
        0
    } else if ip.is_link_local() {
        1
    } else if locals
        .iter()
        .any(|(network, mask)| (u32::from(ip) & mask) == (network & mask))
    {
        4
    } else if ip.is_private() {
        3
    } else {
        2
    }
}

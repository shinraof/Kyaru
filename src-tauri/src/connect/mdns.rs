use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use chrono::Utc;
use mdns_sd::{ServiceDaemon, ServiceEvent, ServiceInfo};

use super::config::DiscoveredLanHost;
use super::routes::{format_https_host_url, normalize_ip};
use super::tls::short_fingerprint;

pub const MDNS_SERVICE_TYPE: &str = "_kyaru-connect._tcp.local.";

struct RunningAdvertiser {
    daemon: ServiceDaemon,
    fullname: String,
}

#[derive(Clone, Default)]
pub struct MdnsAdvertiser {
    inner: Arc<Mutex<Option<RunningAdvertiser>>>,
}

impl MdnsAdvertiser {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn start(
        &self,
        host_id: &str,
        device_name: &str,
        cert_fingerprint: &str,
        port: u16,
    ) -> Result<(), String> {
        self.stop();

        let daemon = ServiceDaemon::new()
            .map_err(|e| format!("Failed starting mDNS daemon: {e}"))?;

        let short_fp = short_fingerprint(cert_fingerprint);
        let safe_instance: String = format!(
            "kyaru-{}",
            host_id
                .chars()
                .filter(|c| c.is_ascii_alphanumeric())
                .take(12)
                .collect::<String>()
        );
        let host_label = format!("{safe_instance}.local.");

        let mut props = HashMap::new();
        props.insert("h".to_string(), host_id.to_string());
        props.insert("n".to_string(), device_name.to_string());
        props.insert("v".to_string(), "1".to_string());
        props.insert("fp".to_string(), short_fp);

        let info = ServiceInfo::new(
            MDNS_SERVICE_TYPE,
            &safe_instance,
            &host_label,
            "",
            port,
            Some(props),
        )
        .map_err(|e| format!("Failed creating mDNS service info: {e}"))?
        .enable_addr_auto();

        let fullname = info.get_fullname().to_string();
        daemon
            .register(info)
            .map_err(|e| format!("Failed registering mDNS service: {e}"))?;

        if let Ok(mut guard) = self.inner.lock() {
            *guard = Some(RunningAdvertiser { daemon, fullname });
        }
        Ok(())
    }

    pub fn stop(&self) {
        let prev = self.inner.lock().ok().and_then(|mut g| g.take());
        if let Some(running) = prev {
            let _ = running.daemon.unregister(&running.fullname);
            let _ = running.daemon.shutdown();
        }
    }
}

impl Drop for MdnsAdvertiser {
    fn drop(&mut self) {
        // Only stop if this is the last strong reference.
        if Arc::strong_count(&self.inner) == 1 {
            self.stop();
        }
    }
}

/// Discovers Kyaru Connect hosts advertising `_kyaru-connect._tcp.local.` on the LAN.
/// Gracefully returns an empty list if multicast is unavailable in the runtime environment.
pub async fn discover_lan_hosts(
    timeout: Duration,
    own_host_id: &str,
) -> Result<Vec<DiscoveredLanHost>, String> {
    let own = own_host_id.to_string();
    tokio::task::spawn_blocking(move || discover_lan_hosts_blocking(timeout, &own))
        .await
        .map_err(|e| format!("mDNS discovery task failed: {e}"))?
}

fn discover_lan_hosts_blocking(
    timeout: Duration,
    own_host_id: &str,
) -> Result<Vec<DiscoveredLanHost>, String> {
    let daemon = match ServiceDaemon::new() {
        Ok(d) => d,
        Err(_) => return Ok(Vec::new()),
    };
    let receiver = match daemon.browse(MDNS_SERVICE_TYPE) {
        Ok(r) => r,
        Err(_) => {
            let _ = daemon.shutdown();
            return Ok(Vec::new());
        }
    };

    let deadline = Instant::now() + timeout;
    let mut by_host_id: HashMap<String, DiscoveredLanHost> = HashMap::new();

    while Instant::now() < deadline {
        let rem = deadline.saturating_duration_since(Instant::now());
        if rem.is_zero() {
            break;
        }
        let wait = rem.min(Duration::from_millis(150));
        match receiver.recv_timeout(wait) {
            Ok(ServiceEvent::ServiceResolved(info)) => {
                let props = info.get_properties();
                let host_id = props
                    .get_property_val_str("h")
                    .unwrap_or("")
                    .trim()
                    .to_string();
                if host_id.is_empty() || host_id == own_host_id {
                    continue;
                }
                let device_name = props
                    .get_property_val_str("n")
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("Kyaru Host")
                    .to_string();
                let short_fp = props
                    .get_property_val_str("fp")
                    .unwrap_or("")
                    .trim()
                    .to_string();
                let port = info.get_port();
                let best_ip = pick_best_mdns_ip(info.get_addresses().iter().copied());
                let Some(ip) = best_ip else {
                    continue;
                };
                let url = format_https_host_url(ip, port);
                by_host_id.insert(
                    host_id.clone(),
                    DiscoveredLanHost {
                        host_id,
                        device_name,
                        short_fingerprint: short_fp,
                        url,
                        port,
                        discovered_at_ms: Utc::now().timestamp_millis(),
                    },
                );
            }
            Ok(_) => {}
            Err(_) => {}
        }
    }

    let _ = daemon.stop_browse(MDNS_SERVICE_TYPE);
    let _ = daemon.shutdown();

    let mut hosts: Vec<DiscoveredLanHost> = by_host_id.into_values().collect();
    hosts.sort_by(|a, b| a.device_name.cmp(&b.device_name));
    Ok(hosts)
}

fn pick_best_mdns_ip<I>(addrs: I) -> Option<IpAddr>
where
    I: IntoIterator<Item = IpAddr>,
{
    let mut ipv4_lan: Option<IpAddr> = None;
    let mut ipv4_any: Option<IpAddr> = None;
    let mut ipv6_any: Option<IpAddr> = None;
    for raw in addrs {
        let ip = normalize_ip(raw);
        match ip {
            IpAddr::V4(v4) => {
                if v4.is_loopback() || v4.is_unspecified() {
                    continue;
                }
                if v4.is_private() && ipv4_lan.is_none() {
                    ipv4_lan = Some(IpAddr::V4(v4));
                } else if ipv4_any.is_none() {
                    ipv4_any = Some(IpAddr::V4(v4));
                }
            }
            IpAddr::V6(v6) => {
                if v6.is_loopback() || v6.is_unspecified() {
                    continue;
                }
                let seg0 = v6.segments()[0];
                if (seg0 & 0xffc0) == 0xfe80 {
                    continue;
                }
                if ipv6_any.is_none() {
                    ipv6_any = Some(IpAddr::V6(v6));
                }
            }
        }
    }
    ipv4_lan.or(ipv4_any).or(ipv6_any)
}

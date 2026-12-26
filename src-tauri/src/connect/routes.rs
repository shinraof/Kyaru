use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures_util::stream::{FuturesUnordered, StreamExt};
use network_interface::{NetworkInterface, NetworkInterfaceConfig};
use serde::Deserialize;

use super::config::{
    normalize_public_url, ConnectAddressCandidate, ConnectRouteTier,
};
use super::tls::build_pinned_http_client;

pub const ROUTE_PROBE_TIMEOUT: Duration = Duration::from_secs(6);
pub const ROUTE_PRIORITY_GRACE: Duration = Duration::from_millis(300);
pub const ROUTE_CACHE_TTL: Duration = Duration::from_secs(30);

/// Normalizes IPv4-mapped IPv6 addresses (`::ffff:a.b.c.d`) back into plain `IpAddr::V4(a.b.c.d)`.
pub fn normalize_ip(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V4(v4) => IpAddr::V4(v4),
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => IpAddr::V4(v4),
            None => IpAddr::V6(v6),
        },
    }
}

pub fn is_tailscale_ipv4(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    // 100.64.0.0/10 (Tailscale CGNAT space)
    o[0] == 100 && (o[1] & 0b1100_0000) == 64
}

pub fn is_tailscale_ipv6(ip: Ipv6Addr) -> bool {
    let s = ip.segments();
    // fd7a:115c:a1e0::/48 (Tailscale ULA prefix)
    s[0] == 0xfd7a && s[1] == 0x115c && s[2] == 0xa1e0
}

pub fn classify_ip_tier(ip: IpAddr) -> Option<ConnectRouteTier> {
    let ip = normalize_ip(ip);
    match ip {
        IpAddr::V4(v4) => {
            if v4.is_loopback()
                || v4.is_unspecified()
                || v4.is_multicast()
                || v4.is_broadcast()
                || v4.is_link_local()
            {
                return None;
            }
            if is_tailscale_ipv4(v4) {
                return Some(ConnectRouteTier::Overlay);
            }
            if v4.is_private() {
                return Some(ConnectRouteTier::Lan);
            }
            Some(ConnectRouteTier::Public)
        }
        IpAddr::V6(v6) => {
            if v6.is_loopback() || v6.is_unspecified() || v6.is_multicast() {
                return None;
            }
            let seg0 = v6.segments()[0];
            // Skip fe80::/10 link-local IPv6 (requires zone IDs unsupported in standard URLs).
            if (seg0 & 0xffc0) == 0xfe80 {
                return None;
            }
            if is_tailscale_ipv6(v6) {
                return Some(ConnectRouteTier::Overlay);
            }
            // fc00::/7 Unique Local Address (local LAN)
            if (seg0 & 0xfe00) == 0xfc00 {
                return Some(ConnectRouteTier::Lan);
            }
            Some(ConnectRouteTier::Public)
        }
    }
}

fn is_overlay_interface_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.starts_with("tailscale")
        || lower.starts_with("ts")
        || lower.starts_with("wg")
        || lower.starts_with("wireguard")
        || lower.starts_with("utun")
        || lower.starts_with("zt")
        || lower.starts_with("nebula")
}

/// Returns true for local container/VM bridge interfaces whose private IPs are not
/// reachable from other devices on the LAN (e.g. `docker0`, `br-*`, `virbr0`, `veth*`).
pub fn is_virtual_bridge_interface_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.starts_with("docker")
        || lower.starts_with("br-")
        || lower.starts_with("veth")
        || lower.starts_with("virbr")
        || lower.starts_with("podman")
        || lower.starts_with("cni")
        || lower.starts_with("flannel")
        || lower.starts_with("cali")
        || lower.starts_with("lxc")
        || lower.starts_with("lxdbr")
        || lower.starts_with("incusbr")
        || lower.starts_with("vboxnet")
        || lower.starts_with("vmnet")
        || lower.starts_with("kube")
        || lower.starts_with("waydroid")
        || lower.starts_with("anbox")
}

pub fn format_https_host_url(ip: IpAddr, port: u16) -> String {
    match normalize_ip(ip) {
        IpAddr::V4(v4) => format!("https://{v4}:{port}"),
        IpAddr::V6(v6) => format!("https://[{v6}]:{port}"),
    }
}

/// Enumerates local LAN, overlay (Tailscale/WireGuard), and user-supplied Public URLs,
/// sorted in priority order: `Lan` -> `Overlay` -> `Public`.
pub fn enumerate_host_addresses(port: u16, public_urls: &[String]) -> Vec<ConnectAddressCandidate> {
    let mut candidates: Vec<ConnectAddressCandidate> = Vec::new();
    let mut seen_urls: std::collections::HashSet<String> = std::collections::HashSet::new();

    if let Ok(ifaces) = NetworkInterface::show() {
        for iface in ifaces {
            if is_virtual_bridge_interface_name(&iface.name) {
                continue;
            }
            let iface_overlay = is_overlay_interface_name(&iface.name);
            for addr in iface.addr {
                let raw_ip = normalize_ip(addr.ip());
                let Some(mut tier) = classify_ip_tier(raw_ip) else {
                    continue;
                };
                if iface_overlay && tier == ConnectRouteTier::Lan {
                    tier = ConnectRouteTier::Overlay;
                }
                let url = format_https_host_url(raw_ip, port);
                if !seen_urls.insert(url.clone()) {
                    continue;
                }
                let label = match tier {
                    ConnectRouteTier::Lan => format!("LAN · {raw_ip} ({})", iface.name),
                    ConnectRouteTier::Overlay => format!("Overlay · {raw_ip} ({})", iface.name),
                    ConnectRouteTier::Public => format!("Public · {raw_ip} ({})", iface.name),
                };
                candidates.push(ConnectAddressCandidate { url, tier, label });
            }
        }
    }

    for raw in public_urls {
        if let Ok(norm) = normalize_public_url(raw) {
            if seen_urls.insert(norm.clone()) {
                candidates.push(ConnectAddressCandidate {
                    label: format!("Public · {norm}"),
                    url: norm,
                    tier: ConnectRouteTier::Public,
                });
            }
        }
    }

    // Stable priority order: LAN IPv4 before LAN IPv6, then Overlay, then Public.
    candidates.sort_by(|a, b| {
        a.tier
            .cmp(&b.tier)
            .then_with(|| {
                let a_v6 = a.url.contains('[');
                let b_v6 = b.url.contains('[');
                a_v6.cmp(&b_v6)
            })
            .then_with(|| a.url.cmp(&b.url))
    });

    candidates
}

fn summarize_probe_error(err: &reqwest::Error) -> String {
    if err.is_timeout() {
        return "timed out".to_string();
    }
    let mut cur: Option<&(dyn std::error::Error + 'static)> = Some(err);
    let mut parts: Vec<String> = Vec::new();
    while let Some(e) = cur {
        let s = e.to_string();
        if !s.is_empty() && !parts.iter().any(|p| p == &s) {
            parts.push(s);
        }
        cur = e.source();
    }
    let joined = parts.join(": ");
    let lower = joined.to_ascii_lowercase();
    if lower.contains("fingerprint mismatch") {
        return "TLS certificate fingerprint mismatch (Host cert changed — re-pair)".to_string();
    }
    if lower.contains("connection refused") {
        return "connection refused".to_string();
    }
    if lower.contains("network is unreachable") || lower.contains("no route to host") {
        return "network unreachable".to_string();
    }
    if lower.contains("timed out") || lower.contains("deadline has elapsed") {
        return "timed out".to_string();
    }
    if let Some(last) = parts.last() {
        last.chars().take(120).collect()
    } else {
        "connection error".to_string()
    }
}

#[derive(Debug, Clone)]
struct CachedRoute {
    candidate: ConnectAddressCandidate,
    cached_at: Instant,
}

#[derive(Clone, Default)]
pub struct RouteRacer {
    cache: Arc<Mutex<HashMap<String, CachedRoute>>>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PingResponse {
    ok: bool,
    host_id: String,
}

impl RouteRacer {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cached_route(&self, host_id: &str) -> Option<ConnectAddressCandidate> {
        let guard = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        guard.get(host_id).and_then(|entry| {
            if entry.cached_at.elapsed() < ROUTE_CACHE_TTL {
                Some(entry.candidate.clone())
            } else {
                None
            }
        })
    }

    pub fn set_cached_route(&self, host_id: &str, candidate: ConnectAddressCandidate) {
        let mut guard = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        guard.insert(
            host_id.to_string(),
            CachedRoute {
                candidate,
                cached_at: Instant::now(),
            },
        );
    }

    pub fn invalidate(&self, host_id: &str) {
        let mut guard = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        guard.remove(host_id);
    }

    /// Concurrently probes all candidate URLs for `host_id` over cert-pinned TLS.
    /// - `Lan` winner returns immediately.
    /// - Lower-priority (`Overlay` / `Public`) winners wait up to `grace` (default 300ms)
    ///   while higher-priority probes are still in flight.
    /// - Caches winning candidate for 30 seconds.
    pub async fn resolve_best_route(
        &self,
        host_id: &str,
        cert_fingerprint: &str,
        candidates: &[ConnectAddressCandidate],
    ) -> Result<ConnectAddressCandidate, String> {
        if let Some(hit) = self.cached_route(host_id) {
            return Ok(hit);
        }
        let winner = self
            .race_candidates_with_config(
                host_id,
                cert_fingerprint,
                candidates,
                ROUTE_PROBE_TIMEOUT,
                ROUTE_PRIORITY_GRACE,
            )
            .await?;
        self.set_cached_route(host_id, winner.clone());
        Ok(winner)
    }

    pub async fn race_candidates_with_config(
        &self,
        host_id: &str,
        cert_fingerprint: &str,
        candidates: &[ConnectAddressCandidate],
        probe_timeout: Duration,
        priority_grace: Duration,
    ) -> Result<ConnectAddressCandidate, String> {
        if candidates.is_empty() {
            return Err("No candidate host addresses available".into());
        }
        let client = build_pinned_http_client(cert_fingerprint, probe_timeout)?;

        let mut remaining_lan = candidates
            .iter()
            .filter(|c| c.tier == ConnectRouteTier::Lan)
            .count();
        let mut remaining_overlay = candidates
            .iter()
            .filter(|c| c.tier == ConnectRouteTier::Overlay)
            .count();

        let mut futs = FuturesUnordered::new();
        for cand in candidates.iter().cloned() {
            let cli = client.clone();
            let expected_host_id = host_id.to_string();
            futs.push(async move {
                let tier = cand.tier;
                let url = format!("{}/connect/v1/ping", cand.url.trim_end_matches('/'));
                let probe_result: Result<(), String> = tokio::time::timeout(probe_timeout, async {
                    let resp = cli
                        .get(&url)
                        .send()
                        .await
                        .map_err(|e| summarize_probe_error(&e))?;
                    if !resp.status().is_success() {
                        return Err(format!("HTTP {}", resp.status().as_u16()));
                    }
                    let bytes = resp
                        .bytes()
                        .await
                        .map_err(|e| summarize_probe_error(&e))?;
                    let ping = serde_json::from_slice::<PingResponse>(&bytes)
                        .map_err(|_| "invalid ping response".to_string())?;
                    if !ping.ok {
                        return Err("host ping returned ok=false".to_string());
                    }
                    if ping.host_id != expected_host_id {
                        return Err("different Kyaru Host ID".to_string());
                    }
                    Ok(())
                })
                .await
                .unwrap_or_else(|_| Err("timed out".to_string()));
                (cand, tier, probe_result)
            });
        }

        let mut best: Option<ConnectAddressCandidate> = None;
        let mut grace_deadline: Option<tokio::time::Instant> = None;
        let mut failure_details: Vec<String> = Vec::new();

        loop {
            let next_item = if let Some(deadline) = grace_deadline {
                match tokio::time::timeout_at(deadline, futs.next()).await {
                    Ok(item) => item,
                    Err(_) => break, // Grace window expired — return current best.
                }
            } else {
                futs.next().await
            };

            let Some((cand, tier, probe_res)) = next_item else {
                break;
            };

            match tier {
                ConnectRouteTier::Lan => remaining_lan = remaining_lan.saturating_sub(1),
                ConnectRouteTier::Overlay => {
                    remaining_overlay = remaining_overlay.saturating_sub(1)
                }
                ConnectRouteTier::Public => {}
            }

            if probe_res.is_ok() {
                let is_better = match &best {
                    None => true,
                    Some(cur) => cand.tier < cur.tier,
                };
                if is_better {
                    best = Some(cand);
                }
                if let Some(ref winner) = best {
                    let higher_in_flight = match winner.tier {
                        ConnectRouteTier::Lan => false,
                        ConnectRouteTier::Overlay => remaining_lan > 0,
                        ConnectRouteTier::Public => remaining_lan > 0 || remaining_overlay > 0,
                    };
                    if !higher_in_flight {
                        break;
                    }
                    if grace_deadline.is_none() {
                        grace_deadline = Some(tokio::time::Instant::now() + priority_grace);
                    }
                }
            } else {
                if let Err(reason) = probe_res {
                    failure_details.push(format!("{} ({reason})", cand.url));
                }
                if let Some(ref winner) = best {
                    // If all higher-priority probes failed while waiting in grace window, finish early!
                    let higher_in_flight = match winner.tier {
                        ConnectRouteTier::Lan => false,
                        ConnectRouteTier::Overlay => remaining_lan > 0,
                        ConnectRouteTier::Public => remaining_lan > 0 || remaining_overlay > 0,
                    };
                    if !higher_in_flight {
                        break;
                    }
                }
            }
        }

        best.ok_or_else(|| {
            let detail_str = if failure_details.is_empty() {
                String::new()
            } else {
                format!(": {}", failure_details.join("; "))
            };
            format!(
                "Unable to reach paired Kyaru Host across {} candidate route(s){detail_str}. Ensure the Host is running in 'Host This Device' mode and its firewall allows incoming TCP traffic on the Connect port.",
                candidates.len()
            )
        })
    }
}

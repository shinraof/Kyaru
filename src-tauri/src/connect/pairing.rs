use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Arc, Mutex};

use axum::http::HeaderMap;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use chrono::Utc;
use ring::hmac;
use ring::rand::{SecureRandom, SystemRandom};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use url::Url;
use uuid::Uuid;

use super::config::{
    normalize_public_url, ConnectAddressCandidate, ConnectPairRequestStatus, ConnectRouteTier,
    PendingPairingRequest, CONNECT_PROTOCOL_VERSION,
};
use super::routes::{classify_ip_tier, normalize_ip};
use super::tls::normalize_fingerprint;

pub const TICKET_TTL_MS: i64 = 5 * 60 * 1000;
pub const PAIR_REQUEST_TTL_MS: i64 = 5 * 60 * 1000;
pub const MAX_PIN_ATTEMPTS: u32 = 5;
pub const BEARER_PREFIX: &str = "kyc_";

fn sys_random() -> &'static SystemRandom {
    static RNG: std::sync::OnceLock<SystemRandom> = std::sync::OnceLock::new();
    RNG.get_or_init(SystemRandom::new)
}

pub fn random_bytes<const N: usize>() -> Result<[u8; N], String> {
    let mut buf = [0u8; N];
    sys_random()
        .fill(&mut buf)
        .map_err(|_| "System CSPRNG failure".to_string())?;
    Ok(buf)
}

pub fn generate_nonce() -> Result<String, String> {
    let bytes = random_bytes::<16>()?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

pub fn generate_ticket_secret() -> Result<(String, Vec<u8>), String> {
    // 24 bytes = 192 bits of entropy.
    let bytes = random_bytes::<24>()?;
    Ok((URL_SAFE_NO_PAD.encode(bytes), bytes.to_vec()))
}

pub fn generate_bearer_token() -> Result<String, String> {
    // 32 bytes = 256 bits of entropy.
    let bytes = random_bytes::<32>()?;
    Ok(format!("{BEARER_PREFIX}{}", URL_SAFE_NO_PAD.encode(bytes)))
}

pub fn hash_bearer_token(token: &str) -> String {
    hex::encode(Sha256::digest(token.as_bytes()))
}

pub fn generate_six_digit_pin() -> Result<String, String> {
    // Rejection sampling to avoid modulo bias over 0..1_000_000.
    const RANGE: u32 = 1_000_000;
    const MAX_UNBIASED: u32 = (u32::MAX / RANGE) * RANGE;
    loop {
        let bytes = random_bytes::<4>()?;
        let val = u32::from_be_bytes(bytes);
        if val < MAX_UNBIASED {
            return Ok(format!("{:06}", val % RANGE));
        }
    }
}

/// Computes `HMAC-SHA256(key, client_nonce || host_nonce)` as lowercase hex.
pub fn compute_pairing_hmac(key: &[u8], client_nonce: &str, host_nonce: &str) -> String {
    let signing_key = hmac::Key::new(hmac::HMAC_SHA256, key);
    let mut ctx = hmac::Context::with_key(&signing_key);
    ctx.update(client_nonce.as_bytes());
    ctx.update(host_nonce.as_bytes());
    hex::encode(ctx.sign().as_ref())
}

/// Constant-time verification of `HMAC-SHA256(key, client_nonce || host_nonce)`.
pub fn verify_pairing_hmac(
    key: &[u8],
    client_nonce: &str,
    host_nonce: &str,
    proof_hex: &str,
) -> bool {
    let Ok(provided) = hex::decode(proof_hex.trim()) else {
        return false;
    };
    let signing_key = hmac::Key::new(hmac::HMAC_SHA256, key);
    let mut msg = Vec::with_capacity(client_nonce.len() + host_nonce.len());
    msg.extend_from_slice(client_nonce.as_bytes());
    msg.extend_from_slice(host_nonce.as_bytes());
    hmac::verify(&signing_key, &msg, &provided).is_ok()
}

/// Returns true ONLY when the peer connected directly over RFC1918 / local LAN / loopback
/// WITHOUT reverse-proxy forwarding headers (`BUG-4390` mitigation).
/// Tailscale / WireGuard overlay addresses (`100.64.0.0/10`, `fd7a:115c:a1e0::/48`) and public IPs
/// return `false` so remote connections require the 6-digit PIN.
pub fn is_direct_lan_request(remote_ip: IpAddr, headers: &HeaderMap) -> bool {
    for hdr in [
        "x-forwarded-for",
        "forwarded",
        "x-real-ip",
        "cf-connecting-ip",
        "true-client-ip",
        "via",
    ] {
        if headers.contains_key(hdr) {
            return false;
        }
    }
    let ip = normalize_ip(remote_ip);
    match ip {
        IpAddr::V4(v4) => {
            if v4.is_loopback() || v4.is_link_local() {
                return true;
            }
            classify_ip_tier(IpAddr::V4(v4)) == Some(ConnectRouteTier::Lan)
        }
        IpAddr::V6(v6) => {
            if v6.is_loopback() {
                return true;
            }
            let seg0 = v6.segments()[0];
            // fe80::/10 link-local
            if (seg0 & 0xffc0) == 0xfe80 {
                return true;
            }
            classify_ip_tier(IpAddr::V6(v6)) == Some(ConnectRouteTier::Lan)
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedPairingUri {
    pub version: u32,
    pub host_id: String,
    pub device_name: String,
    pub cert_fingerprint: String,
    pub ticket_id: String,
    pub secret_bytes: Vec<u8>,
    pub addresses: Vec<ConnectAddressCandidate>,
}

pub fn build_pairing_uri(
    host_id: &str,
    device_name: &str,
    cert_fingerprint: &str,
    ticket_id: &str,
    secret_b64: &str,
    addresses: &[ConnectAddressCandidate],
) -> Result<String, String> {
    let mut url = Url::parse("kyaru://pair").map_err(|e| e.to_string())?;
    {
        let mut pairs = url.query_pairs_mut();
        pairs.append_pair("v", &CONNECT_PROTOCOL_VERSION.to_string());
        pairs.append_pair("h", host_id);
        pairs.append_pair("n", device_name);
        pairs.append_pair("fp", cert_fingerprint);
        pairs.append_pair("k", &format!("{ticket_id}.{secret_b64}"));
        for addr in addresses {
            pairs.append_pair("a", &addr.url);
        }
    }
    Ok(url.to_string())
}

pub fn parse_pairing_uri(raw: &str) -> Result<ParsedPairingUri, String> {
    let trimmed = raw.trim();
    let parsed = Url::parse(trimmed).map_err(|e| format!("Invalid pairing URI: {e}"))?;
    if parsed.scheme() != "kyaru" || parsed.host_str() != Some("pair") {
        return Err("Pairing URI must start with kyaru://pair?".into());
    }

    let mut version: Option<u32> = None;
    let mut host_id: Option<String> = None;
    let mut device_name: Option<String> = None;
    let mut fp: Option<String> = None;
    let mut key_pair: Option<String> = None;
    let mut raw_addrs: Vec<String> = Vec::new();

    for (k, v) in parsed.query_pairs() {
        match k.as_ref() {
            "v" => version = v.parse::<u32>().ok(),
            "h" => host_id = Some(v.into_owned()),
            "n" => device_name = Some(v.into_owned()),
            "fp" => fp = Some(v.into_owned()),
            "k" => key_pair = Some(v.into_owned()),
            "a" => raw_addrs.push(v.into_owned()),
            _ => {}
        }
    }

    let ver = version.ok_or_else(|| "Pairing URI missing version 'v'".to_string())?;
    if ver != CONNECT_PROTOCOL_VERSION {
        return Err(format!(
            "Unsupported Kyaru Connect pairing URI version {ver}"
        ));
    }
    let host_id = host_id
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "Pairing URI missing host ID 'h'".to_string())?;
    let device_name = device_name
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Kyaru Host".to_string());
    let cert_fingerprint =
        normalize_fingerprint(&fp.ok_or_else(|| "Pairing URI missing fingerprint 'fp'".to_string())?)?;
    let kp = key_pair.ok_or_else(|| "Pairing URI missing ticket 'k'".to_string())?;
    let (ticket_id, secret_b64) = kp
        .split_once('.')
        .ok_or_else(|| "Invalid ticket format in pairing URI".to_string())?;
    if ticket_id.trim().is_empty() {
        return Err("Pairing URI ticket ID is empty".into());
    }
    let secret_bytes = URL_SAFE_NO_PAD
        .decode(secret_b64.trim())
        .map_err(|e| format!("Invalid pairing ticket secret encoding: {e}"))?;
    if secret_bytes.len() < 16 {
        return Err("Pairing ticket secret is too short".into());
    }

    let mut addresses = Vec::new();
    for raw_url in raw_addrs {
        if let Ok(norm) = normalize_public_url(&raw_url) {
            let tier = infer_candidate_tier_from_url(&norm);
            let label = match tier {
                ConnectRouteTier::Lan => format!("LAN · {norm}"),
                ConnectRouteTier::Overlay => format!("Overlay · {norm}"),
                ConnectRouteTier::Public => format!("Public · {norm}"),
            };
            if !addresses
                .iter()
                .any(|c: &ConnectAddressCandidate| c.url == norm)
            {
                addresses.push(ConnectAddressCandidate {
                    url: norm,
                    tier,
                    label,
                });
            }
        }
    }
    if addresses.is_empty() {
        return Err("Pairing URI contains no valid https:// host addresses".into());
    }

    Ok(ParsedPairingUri {
        version: ver,
        host_id,
        device_name,
        cert_fingerprint,
        ticket_id: ticket_id.trim().to_string(),
        secret_bytes,
        addresses,
    })
}

pub fn infer_candidate_tier_from_url(url_str: &str) -> ConnectRouteTier {
    if let Ok(parsed) = Url::parse(url_str) {
        if let Some(host) = parsed.host() {
            match host {
                url::Host::Ipv4(v4) => {
                    if v4.is_loopback() {
                        return ConnectRouteTier::Lan;
                    }
                    return classify_ip_tier(IpAddr::V4(v4)).unwrap_or(ConnectRouteTier::Public);
                }
                url::Host::Ipv6(v6) => {
                    if v6.is_loopback() {
                        return ConnectRouteTier::Lan;
                    }
                    return classify_ip_tier(IpAddr::V6(v6)).unwrap_or(ConnectRouteTier::Public);
                }
                url::Host::Domain(d) => {
                    if d.eq_ignore_ascii_case("localhost") || d.ends_with(".local") {
                        return ConnectRouteTier::Lan;
                    }
                    if d.ends_with(".ts.net") {
                        return ConnectRouteTier::Overlay;
                    }
                }
            }
        }
    }
    ConnectRouteTier::Public
}

// =========================================================================
// Wire DTOs for Pairing Endpoints
// =========================================================================

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TicketChallengeReq {
    pub ticket_id: String,
    pub client_device_id: String,
    pub client_device_name: String,
    pub client_platform: String,
    pub client_nonce: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TicketChallengeResp {
    pub host_nonce: String,
    pub host_id: String,
    pub device_name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TicketRedeemReq {
    pub ticket_id: String,
    pub client_device_id: String,
    pub client_device_name: String,
    pub client_platform: String,
    pub client_nonce: String,
    pub proof: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PairingCompleteResp {
    pub bearer_token: String,
    pub host_id: String,
    pub device_name: String,
    pub cert_fingerprint: String,
    pub addresses: Vec<ConnectAddressCandidate>,
    pub ffmpeg_available: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PairRequestWireReq {
    pub client_device_id: String,
    pub client_device_name: String,
    pub client_platform: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PairRequestWireResp {
    pub request_id: String,
    pub host_id: String,
    pub host_name: String,
    pub is_lan: bool,
    pub requires_pin: bool,
    pub status: ConnectPairRequestStatus,
    pub expires_at_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PairPollWireReq {
    pub request_id: String,
    pub client_device_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PairPollWireResp {
    pub request_id: String,
    pub status: ConnectPairRequestStatus,
    pub requires_pin: bool,
    pub host_nonce: Option<String>,
    pub completed: Option<PairingCompleteResp>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PairPinWireReq {
    pub request_id: String,
    pub client_device_id: String,
    pub client_nonce: String,
    pub proof: String,
}

// =========================================================================
// Host-Side Pairing Manager (Single-use QR Tickets + Per-Session PIN Queue)
// =========================================================================

struct ActiveTicket {
    ticket_id: String,
    secret_bytes: Vec<u8>,
    expires_at_ms: i64,
    used: bool,
    /// Map `(client_device_id, client_nonce) -> host_nonce` to bind each challenge to one proof.
    challenges: HashMap<(String, String), String>,
}

struct InternalPairingRequest {
    request_id: String,
    client_device_id: String,
    client_device_name: String,
    client_platform: String,
    remote_ip: String,
    is_lan: bool,
    requires_pin: bool,
    pin_code: Option<String>,
    host_nonce: String,
    attempts: u32,
    used_nonces: Vec<String>,
    issued_completion: Option<PairingCompleteResp>,
    status: ConnectPairRequestStatus,
    created_at_ms: i64,
    expires_at_ms: i64,
}

impl InternalPairingRequest {
    fn to_public(&self) -> PendingPairingRequest {
        PendingPairingRequest {
            request_id: self.request_id.clone(),
            client_device_id: self.client_device_id.clone(),
            client_device_name: self.client_device_name.clone(),
            client_platform: self.client_platform.clone(),
            remote_ip: self.remote_ip.clone(),
            is_lan: self.is_lan,
            requires_pin: self.requires_pin,
            pin_code: self.pin_code.clone(),
            status: self.status,
            created_at_ms: self.created_at_ms,
            expires_at_ms: self.expires_at_ms,
        }
    }
}

#[derive(Default)]
struct PairingState {
    active_ticket: Option<ActiveTicket>,
    requests: HashMap<String, InternalPairingRequest>,
}

#[derive(Clone, Default)]
pub struct PairingManager {
    inner: Arc<Mutex<PairingState>>,
}

impl PairingManager {
    pub fn new() -> Self {
        Self::default()
    }

    fn prune_locked(state: &mut PairingState, now_ms: i64) {
        if let Some(ref ticket) = state.active_ticket {
            if ticket.used || ticket.expires_at_ms <= now_ms {
                state.active_ticket = None;
            }
        }
        for req in state.requests.values_mut() {
            if matches!(
                req.status,
                ConnectPairRequestStatus::Pending
                    | ConnectPairRequestStatus::Approved
                    | ConnectPairRequestStatus::PinRequired
            ) && req.expires_at_ms <= now_ms
            {
                req.status = ConnectPairRequestStatus::Expired;
                req.pin_code = None;
                req.issued_completion = None;
            }
        }
        // Keep terminal requests briefly (10 minutes) for polling, then drop.
        state
            .requests
            .retain(|_, r| now_ms.saturating_sub(r.created_at_ms) < 10 * 60 * 1000);
    }

    pub fn create_ticket(&self) -> Result<(String, String, i64), String> {
        let ticket_id = Uuid::new_v4().simple().to_string();
        let (secret_b64, secret_bytes) = generate_ticket_secret()?;
        let now = Utc::now().timestamp_millis();
        let expires_at_ms = now + TICKET_TTL_MS;

        let mut state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        Self::prune_locked(&mut state, now);
        state.active_ticket = Some(ActiveTicket {
            ticket_id: ticket_id.clone(),
            secret_bytes,
            expires_at_ms,
            used: false,
            challenges: HashMap::new(),
        });
        Ok((ticket_id, secret_b64, expires_at_ms))
    }

    pub fn issue_ticket_challenge(
        &self,
        ticket_id: &str,
        client_device_id: &str,
        client_nonce: &str,
    ) -> Result<String, String> {
        if client_device_id.trim().is_empty() || client_nonce.trim().len() < 8 {
            return Err("Invalid client device ID or nonce".into());
        }
        let now = Utc::now().timestamp_millis();
        let mut state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        Self::prune_locked(&mut state, now);

        let ticket = state
            .active_ticket
            .as_mut()
            .ok_or_else(|| "Pairing ticket not found or expired".to_string())?;
        if ticket.used || ticket.ticket_id != ticket_id || ticket.expires_at_ms <= now {
            return Err("Pairing ticket not found or expired".into());
        }
        let host_nonce = generate_nonce()?;
        if ticket.challenges.len() >= 32 {
            ticket.challenges.clear();
        }
        ticket.challenges.insert(
            (client_device_id.to_string(), client_nonce.to_string()),
            host_nonce.clone(),
        );
        Ok(host_nonce)
    }

    pub fn verify_and_consume_ticket(
        &self,
        ticket_id: &str,
        client_device_id: &str,
        client_nonce: &str,
        proof_hex: &str,
    ) -> Result<(), String> {
        let now = Utc::now().timestamp_millis();
        let mut state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        Self::prune_locked(&mut state, now);

        let ticket = state
            .active_ticket
            .as_mut()
            .ok_or_else(|| "Pairing ticket not found or expired".to_string())?;
        if ticket.used || ticket.ticket_id != ticket_id || ticket.expires_at_ms <= now {
            return Err("Pairing ticket already used or expired".into());
        }
        let host_nonce = ticket
            .challenges
            .remove(&(client_device_id.to_string(), client_nonce.to_string()))
            .ok_or_else(|| "Pairing challenge missing or already consumed".to_string())?;

        if !verify_pairing_hmac(&ticket.secret_bytes, client_nonce, &host_nonce, proof_hex) {
            return Err("Invalid pairing ticket cryptographic proof".into());
        }
        // Single-use: immediately consume and clear ticket.
        ticket.used = true;
        state.active_ticket = None;
        Ok(())
    }

    pub fn create_pair_request(
        &self,
        client_device_id: String,
        client_device_name: String,
        client_platform: String,
        remote_ip: String,
        is_lan: bool,
    ) -> Result<PendingPairingRequest, String> {
        if client_device_id.trim().is_empty() {
            return Err("Client device ID cannot be empty".into());
        }
        let now = Utc::now().timestamp_millis();
        let mut state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        Self::prune_locked(&mut state, now);

        let request_id = Uuid::new_v4().to_string();
        let host_nonce = generate_nonce()?;
        let requires_pin = !is_lan;
        let internal = InternalPairingRequest {
            request_id: request_id.clone(),
            client_device_id: client_device_id.trim().to_string(),
            client_device_name: if client_device_name.trim().is_empty() {
                "Kyaru Client".to_string()
            } else {
                client_device_name.trim().to_string()
            },
            client_platform: if client_platform.trim().is_empty() {
                "unknown".to_string()
            } else {
                client_platform.trim().to_string()
            },
            remote_ip,
            is_lan,
            requires_pin,
            pin_code: None,
            host_nonce,
            attempts: 0,
            used_nonces: Vec::new(),
            issued_completion: None,
            status: ConnectPairRequestStatus::Pending,
            created_at_ms: now,
            expires_at_ms: now + PAIR_REQUEST_TTL_MS,
        };
        let public = internal.to_public();
        state.requests.insert(request_id, internal);
        Ok(public)
    }

    pub fn list_pending_requests(&self) -> Vec<PendingPairingRequest> {
        let now = Utc::now().timestamp_millis();
        let mut state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        Self::prune_locked(&mut state, now);
        let mut items: Vec<PendingPairingRequest> = state
            .requests
            .values()
            .filter(|r| {
                matches!(
                    r.status,
                    ConnectPairRequestStatus::Pending
                        | ConnectPairRequestStatus::Approved
                        | ConnectPairRequestStatus::PinRequired
                )
            })
            .map(InternalPairingRequest::to_public)
            .collect();
        items.sort_by_key(|r| r.created_at_ms);
        items
    }

    /// Host approves or denies a pending pairing request.
    /// Returns `(updated_public_request, needs_immediate_token_issue)`.
    pub fn respond_to_request(
        &self,
        request_id: &str,
        approve: bool,
    ) -> Result<(PendingPairingRequest, bool), String> {
        let now = Utc::now().timestamp_millis();
        let mut state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        Self::prune_locked(&mut state, now);

        let req = state
            .requests
            .get_mut(request_id)
            .ok_or_else(|| format!("Pairing request '{request_id}' not found"))?;
        if req.status != ConnectPairRequestStatus::Pending {
            return Err(format!(
                "Pairing request '{request_id}' is no longer pending"
            ));
        }
        if !approve {
            req.status = ConnectPairRequestStatus::Denied;
            req.pin_code = None;
            return Ok((req.to_public(), false));
        }

        if req.requires_pin {
            req.pin_code = Some(generate_six_digit_pin()?);
            req.status = ConnectPairRequestStatus::PinRequired;
            Ok((req.to_public(), false))
        } else {
            req.status = ConnectPairRequestStatus::Approved;
            Ok((req.to_public(), true))
        }
    }

    pub fn attach_lan_completion(
        &self,
        request_id: &str,
        completion: PairingCompleteResp,
    ) -> Result<(), String> {
        let mut state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let req = state
            .requests
            .get_mut(request_id)
            .ok_or_else(|| format!("Pairing request '{request_id}' not found"))?;
        req.issued_completion = Some(completion);
        Ok(())
    }

    pub fn poll_request(
        &self,
        request_id: &str,
        client_device_id: &str,
    ) -> Result<PairPollWireResp, String> {
        let now = Utc::now().timestamp_millis();
        let mut state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        Self::prune_locked(&mut state, now);

        let req = state
            .requests
            .get_mut(request_id)
            .ok_or_else(|| format!("Pairing request '{request_id}' not found"))?;
        if req.client_device_id != client_device_id {
            return Err("Pairing request does not belong to this device".into());
        }

        if req.status == ConnectPairRequestStatus::Approved {
            if let Some(comp) = req.issued_completion.take() {
                req.status = ConnectPairRequestStatus::Completed;
                return Ok(PairPollWireResp {
                    request_id: req.request_id.clone(),
                    status: ConnectPairRequestStatus::Completed,
                    requires_pin: false,
                    host_nonce: None,
                    completed: Some(comp),
                });
            }
        }

        let host_nonce = if req.status == ConnectPairRequestStatus::PinRequired {
            Some(req.host_nonce.clone())
        } else {
            None
        };

        Ok(PairPollWireResp {
            request_id: req.request_id.clone(),
            status: req.status,
            requires_pin: req.requires_pin,
            host_nonce,
            completed: None,
        })
    }

    /// Verifies the client's HMAC-SHA256 PIN proof and consumes the pairing request on success.
    /// Enforces `MAX_PIN_ATTEMPTS = 5` and rejects replayed `client_nonce` values.
    pub fn verify_and_consume_pin(
        &self,
        request_id: &str,
        client_device_id: &str,
        client_nonce: &str,
        proof_hex: &str,
    ) -> Result<(String, String, String, String), String> {
        let now = Utc::now().timestamp_millis();
        let mut state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        Self::prune_locked(&mut state, now);

        let req = state
            .requests
            .get_mut(request_id)
            .ok_or_else(|| format!("Pairing request '{request_id}' not found"))?;
        if req.client_device_id != client_device_id {
            return Err("Pairing request does not belong to this device".into());
        }
        if req.status != ConnectPairRequestStatus::PinRequired {
            return Err(format!(
                "Pairing request is not awaiting PIN (status: {:?})",
                req.status
            ));
        }
        if client_nonce.trim().len() < 8 {
            return Err("Client nonce too short".into());
        }
        if req.used_nonces.iter().any(|n| n == client_nonce) {
            return Err("Replay detected: client nonce already used".into());
        }
        req.used_nonces.push(client_nonce.to_string());

        if req.attempts >= MAX_PIN_ATTEMPTS {
            req.status = ConnectPairRequestStatus::Expired;
            req.pin_code = None;
            return Err("Maximum PIN attempts exceeded; request expired".into());
        }
        req.attempts += 1;

        let Some(ref pin) = req.pin_code else {
            req.status = ConnectPairRequestStatus::Expired;
            return Err("PIN no longer active".into());
        };

        if !verify_pairing_hmac(pin.as_bytes(), client_nonce, &req.host_nonce, proof_hex) {
            if req.attempts >= MAX_PIN_ATTEMPTS {
                req.status = ConnectPairRequestStatus::Expired;
                req.pin_code = None;
                return Err("Invalid PIN — maximum attempts (5) exceeded".into());
            }
            return Err(format!(
                "Invalid PIN ({} attempts remaining)",
                MAX_PIN_ATTEMPTS.saturating_sub(req.attempts)
            ));
        }

        // Success: consume PIN and mark completed so it cannot be replayed.
        req.status = ConnectPairRequestStatus::Completed;
        req.pin_code = None;
        Ok((
            req.client_device_id.clone(),
            req.client_device_name.clone(),
            req.client_platform.clone(),
            req.remote_ip.clone(),
        ))
    }

    pub fn clear_all(&self) {
        let mut state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        state.active_ticket = None;
        state.requests.clear();
    }
}

use std::path::{Path, PathBuf};
use std::process::Command as StdCommand;
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::dictionary::DictionaryLookupResponse;
use crate::sync::SyncMediaPolicy;

pub const DEFAULT_CONNECT_PORT: u16 = 19640;
pub const DEFAULT_HEARTBEAT_SECONDS: u32 = 120;
pub const CONNECT_PROTOCOL_VERSION: u32 = 1;
pub const CONNECT_WATCH_CATALOG_SETTING_KEY: &str = "connect_watch_catalog_v1";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ConnectRole {
    #[default]
    Off,
    Host,
    Client,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConnectRouteTier {
    Lan,
    Overlay,
    Public,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ConnectDictionaryMode {
    #[default]
    AutoFallback,
    PreferHost,
    Off,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ConnectVideoQuality {
    #[default]
    Original,
    #[serde(rename = "720p")]
    P720,
    #[serde(rename = "480p")]
    P480,
}

impl ConnectVideoQuality {
    pub fn as_query_str(self) -> &'static str {
        match self {
            Self::Original => "original",
            Self::P720 => "720p",
            Self::P480 => "480p",
        }
    }

    pub fn from_query_str(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "720p" | "p720" => Self::P720,
            "480p" | "p480" => Self::P480,
            _ => Self::Original,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConnectPairRequestStatus {
    Pending,
    Approved,
    PinRequired,
    Denied,
    Completed,
    Expired,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectAddressCandidate {
    pub url: String,
    pub tier: ConnectRouteTier,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PairedClientSummary {
    pub device_id: String,
    pub device_name: String,
    pub platform: String,
    pub paired_at_ms: i64,
    pub last_seen_at_ms: Option<i64>,
    pub last_ip: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PairedHostSummary {
    pub host_id: String,
    pub device_name: String,
    pub cert_fingerprint: String,
    pub addresses: Vec<ConnectAddressCandidate>,
    pub active_route_url: Option<String>,
    pub active_route_tier: Option<ConnectRouteTier>,
    pub paired_at_ms: i64,
    pub last_synced_at_ms: Option<i64>,
    pub ffmpeg_available: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscoveredLanHost {
    pub host_id: String,
    pub device_name: String,
    pub short_fingerprint: String,
    pub url: String,
    pub port: u16,
    pub discovered_at_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PairingTicketInfo {
    pub ticket_id: String,
    pub pairing_uri: String,
    pub expires_at_ms: i64,
    pub host_id: String,
    pub device_name: String,
    pub cert_fingerprint: String,
    pub addresses: Vec<ConnectAddressCandidate>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingPairingRequest {
    pub request_id: String,
    pub client_device_id: String,
    pub client_device_name: String,
    pub client_platform: String,
    pub remote_ip: String,
    pub is_lan: bool,
    pub requires_pin: bool,
    pub pin_code: Option<String>,
    pub status: ConnectPairRequestStatus,
    pub created_at_ms: i64,
    pub expires_at_ms: i64,
}

fn default_host_port() -> u16 {
    DEFAULT_CONNECT_PORT
}

fn default_heartbeat_seconds() -> u32 {
    DEFAULT_HEARTBEAT_SECONDS
}

fn default_true() -> bool {
    true
}

pub fn default_device_name() -> String {
    if let Ok(name) = std::env::var("HOSTNAME") {
        let trimmed = name.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    if let Ok(name) = std::env::var("COMPUTERNAME") {
        let trimmed = name.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    #[cfg(target_os = "linux")]
    if let Ok(raw) = std::fs::read_to_string("/etc/hostname") {
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    "Kyaru Device".to_string()
}

pub fn current_platform() -> &'static str {
    #[cfg(target_os = "android")]
    {
        "android"
    }
    #[cfg(target_os = "ios")]
    {
        "ios"
    }
    #[cfg(target_os = "linux")]
    {
        "linux"
    }
    #[cfg(target_os = "macos")]
    {
        "macos"
    }
    #[cfg(target_os = "windows")]
    {
        "windows"
    }
    #[cfg(not(any(
        target_os = "android",
        target_os = "ios",
        target_os = "linux",
        target_os = "macos",
        target_os = "windows"
    )))]
    {
        "unknown"
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectConfig {
    #[serde(default)]
    pub role: ConnectRole,
    #[serde(default = "default_device_name")]
    pub device_name: String,
    #[serde(default = "default_host_port")]
    pub host_port: u16,
    #[serde(default)]
    pub public_urls: Vec<String>,
    #[serde(default)]
    pub active_host_id: Option<String>,
    #[serde(default)]
    pub media_policy: SyncMediaPolicy,
    #[serde(default)]
    pub dictionary_mode: ConnectDictionaryMode,
    #[serde(default)]
    pub video_quality: ConnectVideoQuality,
    #[serde(default = "default_heartbeat_seconds")]
    pub heartbeat_seconds: u32,
    #[serde(default = "default_true")]
    pub sync_preferences: bool,
    #[serde(default)]
    pub sync_media_servers: bool,
    #[serde(default)]
    pub sync_jimaku: bool,
}

impl Default for ConnectConfig {
    fn default() -> Self {
        Self {
            role: ConnectRole::Off,
            device_name: default_device_name(),
            host_port: DEFAULT_CONNECT_PORT,
            public_urls: Vec::new(),
            active_host_id: None,
            media_policy: SyncMediaPolicy::AutoNovelsOndemandManga,
            dictionary_mode: ConnectDictionaryMode::AutoFallback,
            video_quality: ConnectVideoQuality::Original,
            heartbeat_seconds: DEFAULT_HEARTBEAT_SECONDS,
            sync_preferences: true,
            sync_media_servers: false,
            sync_jimaku: false,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectConfigUpdate {
    #[serde(default)]
    pub role: Option<ConnectRole>,
    #[serde(default)]
    pub device_name: Option<String>,
    #[serde(default)]
    pub host_port: Option<u16>,
    #[serde(default)]
    pub public_urls: Option<Vec<String>>,
    #[serde(default)]
    pub active_host_id: Option<String>,
    #[serde(default)]
    pub media_policy: Option<SyncMediaPolicy>,
    #[serde(default)]
    pub dictionary_mode: Option<ConnectDictionaryMode>,
    #[serde(default)]
    pub video_quality: Option<ConnectVideoQuality>,
    #[serde(default)]
    pub heartbeat_seconds: Option<u32>,
    #[serde(default)]
    pub sync_preferences: Option<bool>,
    #[serde(default)]
    pub sync_media_servers: Option<bool>,
    #[serde(default)]
    pub sync_jimaku: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectStatus {
    pub config: ConnectConfig,
    pub device_id: String,
    pub host_running: bool,
    pub host_id: String,
    pub host_cert_fingerprint: String,
    pub host_bind_addr: Option<String>,
    pub host_addresses: Vec<ConnectAddressCandidate>,
    pub ffmpeg_available: bool,
    pub paired_clients: Vec<PairedClientSummary>,
    pub pending_pairing_requests: Vec<PendingPairingRequest>,
    pub saved_hosts: Vec<PairedHostSummary>,
    pub active_host: Option<PairedHostSummary>,
    pub active_route_url: Option<String>,
    pub active_route_tier: Option<ConnectRouteTier>,
    pub host_reachable: bool,
    pub sync_in_progress: bool,
    pub last_sync_at_ms: Option<i64>,
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectPairRequestInput {
    pub host_url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectPairRequestResult {
    pub request_id: String,
    pub host_id: String,
    pub host_name: String,
    pub cert_fingerprint: String,
    pub cert_changed: bool,
    pub status: ConnectPairRequestStatus,
    pub requires_pin: bool,
    pub host: Option<PairedHostSummary>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectCompletePinInput {
    pub host_url: String,
    pub request_id: String,
    pub pin: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectPairingUriInput {
    pub pairing_uri: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectApprovePairingInput {
    pub request_id: String,
    pub approve: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectDictLookupRequestEvent {
    pub request_id: String,
    pub text: String,
    pub scan_length: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectDictLookupResponseInput {
    pub request_id: String,
    pub response: Option<DictionaryLookupResponse>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectAck {
    pub ok: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadConnectVideoResult {
    pub unit_uid: String,
    pub media_asset_uri: String,
    pub subtitle_asset_uri: Option<String>,
    pub bytes_downloaded: u64,
}

// =========================================================================
// Device-Local Persistence (Never synced via WHITELISTED_SYNC_SETTINGS)
// =========================================================================

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredPairedClient {
    pub device_id: String,
    pub device_name: String,
    pub platform: String,
    /// SHA-256 hex of the issued `kyc_<token>` bearer token.
    pub token_sha256: String,
    pub paired_at_ms: i64,
    pub last_seen_at_ms: Option<i64>,
    pub last_ip: Option<String>,
}

impl StoredPairedClient {
    pub fn to_summary(&self) -> PairedClientSummary {
        PairedClientSummary {
            device_id: self.device_id.clone(),
            device_name: self.device_name.clone(),
            platform: self.platform.clone(),
            paired_at_ms: self.paired_at_ms,
            last_seen_at_ms: self.last_seen_at_ms,
            last_ip: self.last_ip.clone(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredPairedHost {
    pub host_id: String,
    pub device_name: String,
    pub cert_fingerprint: String,
    pub bearer_token: String,
    #[serde(default)]
    pub addresses: Vec<ConnectAddressCandidate>,
    pub paired_at_ms: i64,
    #[serde(default)]
    pub last_synced_at_ms: Option<i64>,
    #[serde(default)]
    pub ffmpeg_available: bool,
}

impl StoredPairedHost {
    pub fn to_summary(
        &self,
        active_route: Option<(&str, ConnectRouteTier)>,
    ) -> PairedHostSummary {
        PairedHostSummary {
            host_id: self.host_id.clone(),
            device_name: self.device_name.clone(),
            cert_fingerprint: self.cert_fingerprint.clone(),
            addresses: self.addresses.clone(),
            active_route_url: active_route.map(|(u, _)| u.to_string()),
            active_route_tier: active_route.map(|(_, t)| t),
            paired_at_ms: self.paired_at_ms,
            last_synced_at_ms: self.last_synced_at_ms,
            ffmpeg_available: self.ffmpeg_available,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredConnectState {
    #[serde(default)]
    pub config: ConnectConfig,
    #[serde(default)]
    pub paired_clients: Vec<StoredPairedClient>,
    #[serde(default)]
    pub saved_hosts: Vec<StoredPairedHost>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostIdentity {
    pub host_id: String,
    pub cert_pem: String,
    pub key_pem: String,
    pub cert_sha256_hex: String,
    pub created_at_ms: i64,
}

pub fn connect_dir(app_data_dir: &Path) -> PathBuf {
    app_data_dir.join("connect")
}

pub fn config_path(app_data_dir: &Path) -> PathBuf {
    connect_dir(app_data_dir).join("config.json")
}

pub fn host_identity_path(app_data_dir: &Path) -> PathBuf {
    connect_dir(app_data_dir).join("host_identity.json")
}

pub fn peer_sync_state_path(app_data_dir: &Path, host_id: &str) -> PathBuf {
    let safe_id: String = host_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
        .take(64)
        .collect();
    let id = if safe_id.is_empty() {
        "peer".to_string()
    } else {
        safe_id
    };
    connect_dir(app_data_dir).join(format!("sync_state_{id}.json"))
}

pub fn peer_base_snapshot_path(app_data_dir: &Path, host_id: &str) -> PathBuf {
    let safe_id: String = host_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
        .take(64)
        .collect();
    let id = if safe_id.is_empty() {
        "peer".to_string()
    } else {
        safe_id
    };
    connect_dir(app_data_dir).join(format!("base_snapshot_{id}.json.gz"))
}

pub fn write_private_json<T: Serialize>(path: &Path, value: &T) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("Failed creating connect dir: {e}"))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700));
        }
    }
    let bytes =
        serde_json::to_vec_pretty(value).map_err(|e| format!("Serialize connect JSON: {e}"))?;
    let tmp = path.with_extension(format!("tmp-{}", Uuid::new_v4().simple()));
    {
        use std::io::Write;
        let mut f = std::fs::File::create(&tmp)
            .map_err(|e| format!("Failed creating temp connect file: {e}"))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = f.set_permissions(std::fs::Permissions::from_mode(0o600));
        }
        f.write_all(&bytes)
            .map_err(|e| format!("Failed writing connect file: {e}"))?;
        f.sync_all()
            .map_err(|e| format!("Failed syncing connect file: {e}"))?;
    }
    std::fs::rename(&tmp, path).map_err(|e| format!("Failed committing connect file: {e}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

pub fn load_connect_state(app_data_dir: &Path) -> StoredConnectState {
    let path = config_path(app_data_dir);
    let mut state = std::fs::read(&path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<StoredConnectState>(&bytes).ok())
        .unwrap_or_default();
    if state.config.host_port == 0 {
        state.config.host_port = DEFAULT_CONNECT_PORT;
    }
    if state.config.device_name.trim().is_empty() {
        state.config.device_name = default_device_name();
    }
    state
}

pub fn save_connect_state(app_data_dir: &Path, state: &StoredConnectState) -> Result<(), String> {
    write_private_json(&config_path(app_data_dir), state)
}

pub fn load_host_identity(app_data_dir: &Path) -> Option<HostIdentity> {
    let path = host_identity_path(app_data_dir);
    std::fs::read(&path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<HostIdentity>(&bytes).ok())
}

pub fn save_host_identity(app_data_dir: &Path, identity: &HostIdentity) -> Result<(), String> {
    write_private_json(&host_identity_path(app_data_dir), identity)
}

pub fn normalize_public_url(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return Err("URL cannot be empty".into());
    }
    let parsed = url::Url::parse(trimmed).map_err(|e| format!("Invalid URL '{trimmed}': {e}"))?;
    if parsed.scheme() != "https" {
        return Err(format!(
            "Kyaru Connect URL '{trimmed}' must use https://"
        ));
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err("Kyaru Connect URL must not contain embedded credentials".into());
    }
    if parsed.host_str().is_none() {
        return Err(format!("Kyaru Connect URL '{trimmed}' must include a host"));
    }
    if parsed.query().is_some() || parsed.fragment().is_some() {
        return Err("Kyaru Connect URL must not include a query or fragment".into());
    }
    Ok(parsed.as_str().trim_end_matches('/').to_string())
}

pub fn detect_ffmpeg_available() -> bool {
    static AVAILABLE: OnceLock<bool> = OnceLock::new();
    *AVAILABLE.get_or_init(|| {
        StdCommand::new("ffmpeg")
            .arg("-version")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    })
}

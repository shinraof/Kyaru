pub mod config;
pub mod dictionary_bridge;
pub mod mdns;
pub mod media_client;
pub mod media_host;
pub mod pairing;
pub mod routes;
pub mod server;
pub mod sync_client;
pub mod sync_host;
pub mod tls;

use std::collections::HashMap;
use std::net::IpAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::Utc;
use reqwest::header::AUTHORIZATION;
use tokio::sync::Notify;

use crate::covers::CoverStore;
use crate::db::error::DbError;
use crate::db::{DbHandle, DbPriority};
use crate::dictionary::{DictionaryConfig, DictionaryLookupRequest, DictionaryLookupResponse};
use crate::media_assets::{
    MediaAssetInfo, MediaAssetKind, MediaAssetSourceKind, MediaAssetStore,
};
use crate::sync::orchestrator::{PeerSyncOptions, SyncRunResult};
use crate::sync::snapshot::SyncSettingsOptions;
use crate::sync::{DownloadSyncedMediaResult, SyncController, SyncError, SyncTransferProgress};
use crate::telemetry::TelemetryRuntime;
use crate::video::{list_watch_shelf, VideoSubtitleTrack, WatchShelfWork};

pub use config::{
    ConnectAck, ConnectAddressCandidate, ConnectApprovePairingInput, ConnectCompletePinInput,
    ConnectConfig, ConnectConfigUpdate, ConnectDictLookupRequestEvent,
    ConnectDictLookupResponseInput, ConnectDictionaryMode, ConnectPairRequestInput,
    ConnectPairRequestResult, ConnectPairRequestStatus, ConnectPairingUriInput, ConnectRole,
    ConnectRouteTier, ConnectStatus, ConnectVideoQuality, DiscoveredLanHost,
    DownloadConnectVideoResult, HostIdentity, PairedClientSummary, PairedHostSummary,
    PairingTicketInfo, PendingPairingRequest, StoredConnectState, StoredPairedClient,
    StoredPairedHost, CONNECT_PROTOCOL_VERSION, CONNECT_WATCH_CATALOG_SETTING_KEY,
    DEFAULT_CONNECT_PORT, DEFAULT_HEARTBEAT_SECONDS,
};
use dictionary_bridge::{ConnectDictionaryLookupWireReq, DictionaryBridge};
use mdns::{discover_lan_hosts, MdnsAdvertiser};
use media_client::{
    download_connect_video_offline, fetch_remote_unit_subtitles, fetch_remote_watch_shelf,
    is_connect_host_unit_in_catalog, load_cached_watch_catalog_conn,
    merge_watch_shelf_with_connect, save_cached_watch_catalog_conn,
};
use media_host::ActiveTranscodeRegistry;
use pairing::{
    build_pairing_uri, compute_pairing_hmac, generate_bearer_token, generate_nonce,
    hash_bearer_token, infer_candidate_tier_from_url, parse_pairing_uri, PairPinWireReq,
    PairPollWireReq, PairPollWireResp, PairRequestWireReq, PairRequestWireResp,
    PairingCompleteResp, PairingManager, TicketChallengeReq, TicketChallengeResp, TicketRedeemReq,
};
use routes::{enumerate_host_addresses, normalize_ip, RouteRacer};
use server::{start_connect_tls_server, CapabilitiesWireResp, RunningConnectServer};
use sync_client::PeerSyncTransport;
use sync_host::HostSyncStore;
use tls::{
    build_pinned_http_client, build_tofu_http_client, load_or_create_host_identity,
    regenerate_host_identity,
};

#[derive(Debug, Clone)]
struct ClientPendingPair {
    host_id: String,
    host_name: String,
    cert_fingerprint: String,
    cert_changed: bool,
    host_nonce: Option<String>,
}

struct ConnectRuntime {
    app_data_dir: PathBuf,
    db: DbHandle,
    media_assets: MediaAssetStore,
    sync: SyncController,
    state: Mutex<StoredConnectState>,
    identity: Mutex<HostIdentity>,
    pairing: PairingManager,
    racer: RouteRacer,
    transcodes: ActiveTranscodeRegistry,
    dict_bridge: DictionaryBridge,
    host_sync: HostSyncStore,
    mdns: MdnsAdvertiser,
    server: tokio::sync::Mutex<Option<RunningConnectServer>>,
    server_bind_addr: Mutex<Option<String>>,
    pending_client_pairs: Mutex<HashMap<String, ClientPendingPair>>,
    app_handle: Mutex<Option<tauri::AppHandle>>,
    sync_in_progress: AtomicBool,
    host_reachable: AtomicBool,
    last_error: Mutex<Option<String>>,
    heartbeat_started: AtomicBool,
    heartbeat_notify: Notify,
    /// Optional test override: bind loopback only and skip mDNS daemon.
    test_loopback_mode: AtomicBool,
}

#[derive(Clone)]
pub struct ConnectController {
    inner: Arc<ConnectRuntime>,
}

impl ConnectController {
    pub fn new(
        app_data_dir: PathBuf,
        db: DbHandle,
        covers: CoverStore,
        media_assets: MediaAssetStore,
        telemetry: TelemetryRuntime,
        sync: SyncController,
    ) -> Self {
        tls::ensure_rustls_crypto_provider();
        let state = config::load_connect_state(&app_data_dir);
        let identity = load_or_create_host_identity(&app_data_dir).unwrap_or_else(|_| {
            tls::generate_self_signed_identity(None, &[])
                .expect("fallback self-signed connect identity")
        });
        let host_sync = HostSyncStore::new(
            app_data_dir.clone(),
            db.clone(),
            covers,
            media_assets.clone(),
            telemetry,
            sync.clone(),
        );
        Self {
            inner: Arc::new(ConnectRuntime {
                app_data_dir,
                db,
                media_assets,
                sync,
                state: Mutex::new(state),
                identity: Mutex::new(identity),
                pairing: PairingManager::new(),
                racer: RouteRacer::new(),
                transcodes: ActiveTranscodeRegistry::new(),
                dict_bridge: DictionaryBridge::new(),
                host_sync,
                mdns: MdnsAdvertiser::new(),
                server: tokio::sync::Mutex::new(None),
                server_bind_addr: Mutex::new(None),
                pending_client_pairs: Mutex::new(HashMap::new()),
                app_handle: Mutex::new(None),
                sync_in_progress: AtomicBool::new(false),
                host_reachable: AtomicBool::new(false),
                last_error: Mutex::new(None),
                heartbeat_started: AtomicBool::new(false),
                heartbeat_notify: Notify::new(),
                test_loopback_mode: AtomicBool::new(false),
            }),
        }
    }

    pub fn set_app_handle(&self, handle: tauri::AppHandle) {
        if let Ok(mut g) = self.inner.app_handle.lock() {
            *g = Some(handle.clone());
        }
        self.inner.dict_bridge.set_app_handle(handle);
    }

    pub(crate) fn db(&self) -> &DbHandle {
        &self.inner.db
    }

    pub(crate) fn media_assets(&self) -> &MediaAssetStore {
        &self.inner.media_assets
    }

    pub(crate) fn pairing(&self) -> &PairingManager {
        &self.inner.pairing
    }

    pub(crate) fn transcodes(&self) -> &ActiveTranscodeRegistry {
        &self.inner.transcodes
    }

    pub(crate) fn dictionary_bridge(&self) -> &DictionaryBridge {
        &self.inner.dict_bridge
    }

    pub(crate) fn host_sync(&self) -> &HostSyncStore {
        &self.inner.host_sync
    }

    pub fn host_identity(&self) -> HostIdentity {
        self.inner
            .identity
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub fn current_config(&self) -> ConnectConfig {
        self.inner
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .config
            .clone()
    }

    pub(crate) fn host_sync_settings_options(&self) -> SyncSettingsOptions {
        let cfg = self.current_config();
        self.inner.host_sync.settings_opts(
            cfg.sync_preferences,
            cfg.sync_media_servers,
            cfg.sync_jimaku,
        )
    }

    pub fn host_addresses(&self) -> Vec<ConnectAddressCandidate> {
        let cfg = self.current_config();
        let bind_port = self
            .inner
            .server_bind_addr
            .lock()
            .ok()
            .and_then(|g| g.as_ref().and_then(|s| s.parse::<std::net::SocketAddr>().ok()))
            .map(|sa| sa.port())
            .unwrap_or(cfg.host_port);
        let mut addrs = enumerate_host_addresses(bind_port, &cfg.public_urls);
        if self.inner.test_loopback_mode.load(Ordering::Relaxed) || addrs.is_empty() {
            let url = format!("https://127.0.0.1:{bind_port}");
            if !addrs.iter().any(|c| c.url == url) {
                addrs.insert(
                    0,
                    ConnectAddressCandidate {
                        url,
                        tier: ConnectRouteTier::Lan,
                        label: format!("LAN · 127.0.0.1:{bind_port}"),
                    },
                );
            }
        }
        addrs
    }

    fn set_last_error(&self, err: Option<String>) {
        if let Ok(mut g) = self.inner.last_error.lock() {
            *g = err;
        }
    }

    pub(crate) fn emit_pair_request(&self, req: &PendingPairingRequest) {
        if let Some(app) = self.inner.app_handle.lock().ok().and_then(|g| g.clone()) {
            use tauri::Emitter;
            let _ = app.emit("kyaru://connect-pair-request", req);
        }
    }

    pub(crate) fn emit_status_changed(&self) {
        let status = self.get_status_sync();
        if let Some(app) = self.inner.app_handle.lock().ok().and_then(|g| g.clone()) {
            use tauri::Emitter;
            let _ = app.emit("kyaru://connect-status-changed", &status);
        }
    }

    pub(crate) fn emit_media_download_progress(&self, progress: &SyncTransferProgress) {
        if let Some(app) = self.inner.app_handle.lock().ok().and_then(|g| g.clone()) {
            use tauri::Emitter;
            let _ = app.emit("kyaru://media-download-progress", progress);
        }
    }

    fn save_state_locked(&self, state: &StoredConnectState) -> Result<(), String> {
        config::save_connect_state(&self.inner.app_data_dir, state)
    }

    pub fn get_status_sync(&self) -> ConnectStatus {
        let state = self
            .inner
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let identity = self.host_identity();
        let bind_addr = self
            .inner
            .server_bind_addr
            .lock()
            .ok()
            .and_then(|g| g.clone());
        let host_running = bind_addr.is_some();
        let host_addresses = self.host_addresses();
        let ffmpeg_available = config::detect_ffmpeg_available();

        let saved_hosts: Vec<PairedHostSummary> = state
            .saved_hosts
            .iter()
            .map(|h| {
                let cached = self.inner.racer.cached_route(&h.host_id);
                let active_tuple = cached.as_ref().map(|c| (c.url.as_str(), c.tier));
                h.to_summary(active_tuple)
            })
            .collect();

        let active_host = state
            .config
            .active_host_id
            .as_deref()
            .and_then(|id| saved_hosts.iter().find(|h| h.host_id == id).cloned())
            .or_else(|| {
                if state.config.role == ConnectRole::Client {
                    saved_hosts.first().cloned()
                } else {
                    None
                }
            });

        let active_route_url = active_host
            .as_ref()
            .and_then(|h| h.active_route_url.clone());
        let active_route_tier = active_host.as_ref().and_then(|h| h.active_route_tier);
        let last_sync_at_ms = active_host.as_ref().and_then(|h| h.last_synced_at_ms);

        ConnectStatus {
            config: state.config,
            device_id: self.inner.db.device_id().to_string(),
            host_running,
            host_id: identity.host_id,
            host_cert_fingerprint: identity.cert_sha256_hex,
            host_bind_addr: bind_addr,
            host_addresses,
            ffmpeg_available,
            paired_clients: state
                .paired_clients
                .iter()
                .map(StoredPairedClient::to_summary)
                .collect(),
            pending_pairing_requests: self.inner.pairing.list_pending_requests(),
            saved_hosts,
            active_host,
            active_route_url,
            active_route_tier,
            host_reachable: self.inner.host_reachable.load(Ordering::Relaxed),
            sync_in_progress: self.inner.sync_in_progress.load(Ordering::Relaxed),
            last_sync_at_ms,
            last_error: self.inner.last_error.lock().ok().and_then(|g| g.clone()),
        }
    }

    pub async fn get_status(&self) -> ConnectStatus {
        self.get_status_sync()
    }

    pub async fn start_on_boot(&self) {
        let cfg = self.current_config();
        if cfg.role == ConnectRole::Host {
            if let Err(e) = self.ensure_host_running().await {
                self.set_last_error(Some(e));
            }
        }
        self.spawn_background_heartbeat();
    }

    pub async fn shutdown(&self) {
        self.stop_host_server().await;
        self.inner.transcodes.cancel_all();
    }

    async fn stop_host_server(&self) {
        self.inner.mdns.stop();
        self.inner.transcodes.cancel_all();
        let prev = self.inner.server.lock().await.take();
        if let Ok(mut b) = self.inner.server_bind_addr.lock() {
            *b = None;
        }
        if let Some(srv) = prev {
            let _ = srv.shutdown_tx.send(());
            let _ = srv.join_handle.await;
        }
    }

    async fn ensure_host_running(&self) -> Result<(), String> {
        self.stop_host_server().await;
        let cfg = self.current_config();
        let loopback_only = self.inner.test_loopback_mode.load(Ordering::Relaxed);
        let port = if loopback_only && cfg.host_port == DEFAULT_CONNECT_PORT {
            0
        } else {
            cfg.host_port
        };
        let running = start_connect_tls_server(self.clone(), port, loopback_only)?;
        let actual_addr = running.bind_addr;
        let actual_port = actual_addr.port();

        if let Ok(mut b) = self.inner.server_bind_addr.lock() {
            *b = Some(actual_addr.to_string());
        }
        *self.inner.server.lock().await = Some(running);

        if !loopback_only {
            let identity = self.host_identity();
            if let Err(e) = self.inner.mdns.start(
                &identity.host_id,
                &cfg.device_name,
                &identity.cert_sha256_hex,
                actual_port,
            ) {
                eprintln!("[kyaru-connect] mDNS advertise skipped: {e}");
            }
        }
        self.set_last_error(None);
        Ok(())
    }

    pub async fn update_config(&self, update: ConnectConfigUpdate) -> Result<ConnectStatus, DbError> {
        let mut restart_host = false;
        let mut stop_host = false;

        {
            let mut state = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
            let prev_role = state.config.role;
            let prev_port = state.config.host_port;
            let prev_name = state.config.device_name.clone();

            if let Some(role) = update.role {
                state.config.role = role;
            }
            if let Some(name) = update.device_name {
                let trimmed = name.trim();
                if !trimmed.is_empty() {
                    state.config.device_name = trimmed.to_string();
                }
            }
            if let Some(port) = update.host_port {
                if port != 0 && port < 1024 {
                    return Err(DbError::Validation(
                        "Connect host port must be >= 1024".into(),
                    ));
                }
                if port > 0 {
                    state.config.host_port = port;
                }
            }
            if let Some(public_urls) = update.public_urls {
                let mut clean = Vec::new();
                for raw in public_urls {
                    let t = raw.trim();
                    if t.is_empty() {
                        continue;
                    }
                    let norm = config::normalize_public_url(t).map_err(DbError::Validation)?;
                    if !clean.contains(&norm) {
                        clean.push(norm);
                    }
                }
                state.config.public_urls = clean;
            }
            if let Some(active_id) = update.active_host_id {
                let trimmed = active_id.trim();
                if trimmed.is_empty() {
                    state.config.active_host_id = None;
                } else {
                    state.config.active_host_id = Some(trimmed.to_string());
                }
            }
            if let Some(policy) = update.media_policy {
                state.config.media_policy = policy;
            }
            if let Some(dict_mode) = update.dictionary_mode {
                state.config.dictionary_mode = dict_mode;
            }
            if let Some(quality) = update.video_quality {
                state.config.video_quality = quality;
            }
            if let Some(hb) = update.heartbeat_seconds {
                state.config.heartbeat_seconds = hb.clamp(0, 3600);
            }
            if let Some(v) = update.sync_preferences {
                state.config.sync_preferences = v;
            }
            if let Some(v) = update.sync_media_servers {
                state.config.sync_media_servers = v;
            }
            if let Some(v) = update.sync_jimaku {
                state.config.sync_jimaku = v;
            }

            self.save_state_locked(&state).map_err(DbError::Validation)?;

            if state.config.role == ConnectRole::Host {
                if prev_role != ConnectRole::Host
                    || prev_port != state.config.host_port
                    || prev_name != state.config.device_name
                    || self.inner.server_bind_addr.lock().ok().and_then(|g| g.clone()).is_none()
                {
                    restart_host = true;
                }
            } else if prev_role == ConnectRole::Host || self.inner.server_bind_addr.lock().ok().and_then(|g| g.clone()).is_some() {
                stop_host = true;
            }
        }

        if stop_host {
            self.stop_host_server().await;
            self.inner.pairing.clear_all();
        } else if restart_host {
            if let Err(e) = self.ensure_host_running().await {
                self.set_last_error(Some(e.clone()));
                return Err(DbError::Validation(e));
            }
        }

        self.inner.heartbeat_notify.notify_one();
        let status = self.get_status_sync();
        self.emit_status_changed();
        Ok(status)
    }

    // =========================================================================
    // Host Pairing & Client Management
    // =========================================================================

    pub async fn create_pairing_ticket(&self) -> Result<PairingTicketInfo, DbError> {
        let cfg = self.current_config();
        if cfg.role != ConnectRole::Host {
            return Err(DbError::Validation(
                "Enable 'Host This Device' before generating a pairing QR code".into(),
            ));
        }
        if self
            .inner
            .server_bind_addr
            .lock()
            .ok()
            .and_then(|g| g.clone())
            .is_none()
        {
            self.ensure_host_running()
                .await
                .map_err(DbError::Validation)?;
        }

        let (ticket_id, secret_b64, expires_at_ms) = self
            .inner
            .pairing
            .create_ticket()
            .map_err(DbError::Validation)?;
        let identity = self.host_identity();
        let addresses = self.host_addresses();
        let pairing_uri = build_pairing_uri(
            &identity.host_id,
            &cfg.device_name,
            &identity.cert_sha256_hex,
            &ticket_id,
            &secret_b64,
            &addresses,
        )
        .map_err(DbError::Validation)?;

        Ok(PairingTicketInfo {
            ticket_id,
            pairing_uri,
            expires_at_ms,
            host_id: identity.host_id,
            device_name: cfg.device_name,
            cert_fingerprint: identity.cert_sha256_hex,
            addresses,
        })
    }

    pub(crate) fn register_paired_client(
        &self,
        device_id: String,
        device_name: String,
        platform: String,
        remote_ip: Option<String>,
    ) -> Result<PairingCompleteResp, String> {
        let bearer_token = generate_bearer_token()?;
        let token_sha256 = hash_bearer_token(&bearer_token);
        let now = Utc::now().timestamp_millis();

        {
            let mut state = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
            state.paired_clients.retain(|c| c.device_id != device_id);
            state.paired_clients.push(StoredPairedClient {
                device_id,
                device_name,
                platform,
                token_sha256,
                paired_at_ms: now,
                last_seen_at_ms: Some(now),
                last_ip: remote_ip,
            });
            self.save_state_locked(&state)?;
        }

        self.emit_status_changed();
        let identity = self.host_identity();
        let cfg = self.current_config();
        Ok(PairingCompleteResp {
            bearer_token,
            host_id: identity.host_id,
            device_name: cfg.device_name,
            cert_fingerprint: identity.cert_sha256_hex,
            addresses: self.host_addresses(),
            ffmpeg_available: config::detect_ffmpeg_available(),
        })
    }

    pub(crate) fn authenticate_client_token(&self, token: &str, peer_ip: IpAddr) -> Option<String> {
        let token_hash = hash_bearer_token(token);
        let ip_str = normalize_ip(peer_ip).to_string();
        let now = Utc::now().timestamp_millis();

        let mut state = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
        let client = state.paired_clients.iter_mut().find(|c| {
            tls::constant_time_eq_bytes(c.token_sha256.as_bytes(), token_hash.as_bytes())
        })?;
        let dev_id = client.device_id.clone();
        let should_persist = client
            .last_seen_at_ms
            .map(|prev| now.saturating_sub(prev) > 60_000)
            .unwrap_or(true)
            || client.last_ip.as_deref() != Some(ip_str.as_str());
        client.last_seen_at_ms = Some(now);
        client.last_ip = Some(ip_str);
        if should_persist {
            let _ = self.save_state_locked(&state);
        }
        Some(dev_id)
    }

    pub async fn respond_pairing_request(
        &self,
        input: ConnectApprovePairingInput,
    ) -> Result<PendingPairingRequest, DbError> {
        let (updated, issue_lan_token) = self
            .inner
            .pairing
            .respond_to_request(&input.request_id, input.approve)
            .map_err(DbError::Validation)?;

        if issue_lan_token {
            let comp = self
                .register_paired_client(
                    updated.client_device_id.clone(),
                    updated.client_device_name.clone(),
                    updated.client_platform.clone(),
                    Some(updated.remote_ip.clone()),
                )
                .map_err(DbError::Validation)?;
            self.inner
                .pairing
                .attach_lan_completion(&input.request_id, comp)
                .map_err(DbError::Validation)?;
        }

        self.emit_pair_request(&updated);
        self.emit_status_changed();
        Ok(updated)
    }

    pub async fn revoke_client(&self, device_id: &str) -> Result<ConnectStatus, DbError> {
        let target = device_id.trim();
        {
            let mut state = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
            let before = state.paired_clients.len();
            state.paired_clients.retain(|c| c.device_id != target);
            if state.paired_clients.len() == before {
                return Err(DbError::NotFound(format!(
                    "Paired client '{target}' not found"
                )));
            }
            self.save_state_locked(&state).map_err(DbError::Validation)?;
        }
        let status = self.get_status_sync();
        self.emit_status_changed();
        Ok(status)
    }

    pub async fn regenerate_host_cert(&self) -> Result<ConnectStatus, DbError> {
        let host_id = self.host_identity().host_id;
        let new_id = regenerate_host_identity(&self.inner.app_data_dir, Some(&host_id))
            .map_err(DbError::Validation)?;
        {
            let mut guard = self.inner.identity.lock().unwrap_or_else(|e| e.into_inner());
            *guard = new_id;
        }
        self.inner.pairing.clear_all();
        if self.current_config().role == ConnectRole::Host {
            self.ensure_host_running()
                .await
                .map_err(DbError::Validation)?;
        }
        let status = self.get_status_sync();
        self.emit_status_changed();
        Ok(status)
    }

    // =========================================================================
    // Client Discovery, Pairing & Host Management
    // =========================================================================

    pub async fn discover_lan_hosts(&self) -> Result<Vec<DiscoveredLanHost>, DbError> {
        let own_host_id = self.host_identity().host_id;
        discover_lan_hosts(Duration::from_millis(1500), &own_host_id)
            .await
            .map_err(DbError::Validation)
    }

    fn save_paired_host(
        &self,
        comp: PairingCompleteResp,
        fallback_url: Option<&str>,
    ) -> Result<PairedHostSummary, DbError> {
        let mut addresses = comp.addresses;
        if let Some(url) = fallback_url {
            if let Ok(norm) = config::normalize_public_url(url) {
                if !addresses.iter().any(|a| a.url == norm) {
                    let tier = infer_candidate_tier_from_url(&norm);
                    addresses.push(ConnectAddressCandidate {
                        label: format!("Host · {norm}"),
                        url: norm,
                        tier,
                    });
                }
            }
        }
        let now = Utc::now().timestamp_millis();
        let stored = StoredPairedHost {
            host_id: comp.host_id.clone(),
            device_name: comp.device_name,
            cert_fingerprint: comp.cert_fingerprint,
            bearer_token: comp.bearer_token,
            addresses,
            paired_at_ms: now,
            last_synced_at_ms: None,
            ffmpeg_available: comp.ffmpeg_available,
        };
        let summary = stored.to_summary(None);

        {
            let mut state = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
            state.saved_hosts.retain(|h| h.host_id != stored.host_id);
            state.saved_hosts.push(stored);
            state.config.active_host_id = Some(comp.host_id.clone());
            if state.config.role == ConnectRole::Off {
                state.config.role = ConnectRole::Client;
            }
            self.save_state_locked(&state).map_err(DbError::Validation)?;
        }

        self.inner.racer.invalidate(&comp.host_id);
        self.inner.host_reachable.store(true, Ordering::Relaxed);
        self.set_last_error(None);
        self.inner.heartbeat_notify.notify_one();
        self.emit_status_changed();
        Ok(summary)
    }

    pub async fn pair_with_uri(
        &self,
        input: ConnectPairingUriInput,
    ) -> Result<PairedHostSummary, DbError> {
        let parsed = parse_pairing_uri(&input.pairing_uri).map_err(DbError::Validation)?;
        let winner = self
            .inner
            .racer
            .resolve_best_route(
                &parsed.host_id,
                &parsed.cert_fingerprint,
                &parsed.addresses,
            )
            .await
            .map_err(DbError::Validation)?;

        let client = build_pinned_http_client(&parsed.cert_fingerprint, Duration::from_secs(15))
            .map_err(DbError::Validation)?;
        let client_nonce = generate_nonce().map_err(DbError::Validation)?;
        let cfg = self.current_config();
        let dev_id = self.inner.db.device_id().to_string();
        let platform = config::current_platform().to_string();

        let chal_url = format!(
            "{}/connect/v1/pair/ticket/challenge",
            winner.url.trim_end_matches('/')
        );
        let chal_body = serde_json::to_vec(&TicketChallengeReq {
            ticket_id: parsed.ticket_id.clone(),
            client_device_id: dev_id.clone(),
            client_device_name: cfg.device_name.clone(),
            client_platform: platform.clone(),
            client_nonce: client_nonce.clone(),
        })
        .map_err(|e| DbError::Validation(e.to_string()))?;
        let chal_resp = client
            .post(&chal_url)
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .body(chal_body)
            .send()
            .await
            .map_err(|e| DbError::Validation(format!("Ticket challenge failed: {e}")))?;
        if !chal_resp.status().is_success() {
            let txt = chal_resp.text().await.unwrap_or_default();
            return Err(DbError::Validation(format!(
                "Pairing ticket rejected: {txt}"
            )));
        }
        let chal_bytes = chal_resp
            .bytes()
            .await
            .map_err(|e| DbError::Validation(format!("Read ticket challenge: {e}")))?;
        let chal: TicketChallengeResp = serde_json::from_slice(&chal_bytes)
            .map_err(|e| DbError::Validation(format!("Invalid ticket challenge JSON: {e}")))?;

        let proof = compute_pairing_hmac(&parsed.secret_bytes, &client_nonce, &chal.host_nonce);
        let redeem_url = format!(
            "{}/connect/v1/pair/ticket/redeem",
            winner.url.trim_end_matches('/')
        );
        let redeem_body = serde_json::to_vec(&TicketRedeemReq {
            ticket_id: parsed.ticket_id,
            client_device_id: dev_id,
            client_device_name: cfg.device_name,
            client_platform: platform,
            client_nonce,
            proof,
        })
        .map_err(|e| DbError::Validation(e.to_string()))?;
        let redeem_resp = client
            .post(&redeem_url)
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .body(redeem_body)
            .send()
            .await
            .map_err(|e| DbError::Validation(format!("Ticket redeem failed: {e}")))?;
        if !redeem_resp.status().is_success() {
            let txt = redeem_resp.text().await.unwrap_or_default();
            return Err(DbError::Validation(format!(
                "Pairing ticket redeem rejected: {txt}"
            )));
        }
        let comp_bytes = redeem_resp
            .bytes()
            .await
            .map_err(|e| DbError::Validation(format!("Read ticket redeem body: {e}")))?;
        let comp: PairingCompleteResp = serde_json::from_slice(&comp_bytes)
            .map_err(|e| DbError::Validation(format!("Invalid ticket redeem JSON: {e}")))?;

        if comp.cert_fingerprint != parsed.cert_fingerprint {
            return Err(DbError::Validation(
                "Host certificate fingerprint does not match QR pairing URI".into(),
            ));
        }

        let summary = self.save_paired_host(comp, Some(&winner.url))?;
        self.inner.racer.set_cached_route(&summary.host_id, winner);
        Ok(summary)
    }

    pub async fn request_pairing(
        &self,
        input: ConnectPairRequestInput,
    ) -> Result<ConnectPairRequestResult, DbError> {
        let host_url = config::normalize_public_url(&input.host_url).map_err(DbError::Validation)?;
        let (client, captured_fp) =
            build_tofu_http_client(Duration::from_secs(15)).map_err(DbError::Validation)?;

        let cfg = self.current_config();
        let req_url = format!("{host_url}/connect/v1/pair/request");
        let req_body = serde_json::to_vec(&PairRequestWireReq {
            client_device_id: self.inner.db.device_id().to_string(),
            client_device_name: cfg.device_name,
            client_platform: config::current_platform().to_string(),
        })
        .map_err(|e| DbError::Validation(e.to_string()))?;
        let resp = client
            .post(&req_url)
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .body(req_body)
            .send()
            .await
            .map_err(|e| DbError::Validation(format!("Failed connecting to Host: {e}")))?;
        if !resp.status().is_success() {
            let txt = resp.text().await.unwrap_or_default();
            return Err(DbError::Validation(format!(
                "Host rejected pairing request: {txt}"
            )));
        }
        let body = resp
            .bytes()
            .await
            .map_err(|e| DbError::Validation(format!("Read pair request body: {e}")))?;
        let wire: PairRequestWireResp = serde_json::from_slice(&body)
            .map_err(|e| DbError::Validation(format!("Invalid pair request JSON: {e}")))?;

        let cert_fp = captured_fp
            .lock()
            .ok()
            .and_then(|g| g.clone())
            .ok_or_else(|| DbError::Validation("Failed capturing Host TLS fingerprint".into()))?;

        let cert_changed = {
            let state = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
            state
                .saved_hosts
                .iter()
                .find(|h| h.host_id == wire.host_id)
                .is_some_and(|existing| existing.cert_fingerprint != cert_fp)
        };

        {
            let mut map = self
                .inner
                .pending_client_pairs
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            map.insert(
                wire.request_id.clone(),
                ClientPendingPair {
                    host_id: wire.host_id.clone(),
                    host_name: wire.host_name.clone(),
                    cert_fingerprint: cert_fp.clone(),
                    cert_changed,
                    host_nonce: None,
                },
            );
        }

        Ok(ConnectPairRequestResult {
            request_id: wire.request_id,
            host_id: wire.host_id,
            host_name: wire.host_name,
            cert_fingerprint: cert_fp,
            cert_changed,
            status: wire.status,
            requires_pin: wire.requires_pin,
            host: None,
        })
    }

    pub async fn poll_pairing(
        &self,
        host_url: &str,
        request_id: &str,
    ) -> Result<ConnectPairRequestResult, DbError> {
        let norm_url = config::normalize_public_url(host_url).map_err(DbError::Validation)?;
        let pending = self
            .inner
            .pending_client_pairs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(request_id)
            .cloned()
            .ok_or_else(|| {
                DbError::Validation(format!("Unknown pending pairing request '{request_id}'"))
            })?;

        let client = build_pinned_http_client(&pending.cert_fingerprint, Duration::from_secs(15))
            .map_err(DbError::Validation)?;
        let poll_url = format!("{norm_url}/connect/v1/pair/poll");
        let poll_body = serde_json::to_vec(&PairPollWireReq {
            request_id: request_id.to_string(),
            client_device_id: self.inner.db.device_id().to_string(),
        })
        .map_err(|e| DbError::Validation(e.to_string()))?;
        let resp = client
            .post(&poll_url)
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .body(poll_body)
            .send()
            .await
            .map_err(|e| DbError::Validation(format!("Failed polling Host pairing status: {e}")))?;
        if !resp.status().is_success() {
            let txt = resp.text().await.unwrap_or_default();
            return Err(DbError::Validation(format!("Poll failed: {txt}")));
        }
        let body = resp
            .bytes()
            .await
            .map_err(|e| DbError::Validation(format!("Read poll body: {e}")))?;
        let wire: PairPollWireResp = serde_json::from_slice(&body)
            .map_err(|e| DbError::Validation(format!("Invalid poll JSON: {e}")))?;

        if let Some(ref nonce) = wire.host_nonce {
            if let Ok(mut map) = self.inner.pending_client_pairs.lock() {
                if let Some(entry) = map.get_mut(request_id) {
                    entry.host_nonce = Some(nonce.clone());
                }
            }
        }

        let mut paired_host = None;
        if let Some(comp) = wire.completed {
            if comp.cert_fingerprint != pending.cert_fingerprint {
                return Err(DbError::Validation(
                    "Host certificate fingerprint changed during pairing".into(),
                ));
            }
            let summary = self.save_paired_host(comp, Some(&norm_url))?;
            self.inner.racer.set_cached_route(
                &summary.host_id,
                ConnectAddressCandidate {
                    url: norm_url.clone(),
                    tier: infer_candidate_tier_from_url(&norm_url),
                    label: format!("Host · {norm_url}"),
                },
            );
            paired_host = Some(summary);
            if let Ok(mut map) = self.inner.pending_client_pairs.lock() {
                map.remove(request_id);
            }
        }

        Ok(ConnectPairRequestResult {
            request_id: wire.request_id,
            host_id: pending.host_id,
            host_name: pending.host_name,
            cert_fingerprint: pending.cert_fingerprint,
            cert_changed: pending.cert_changed,
            status: wire.status,
            requires_pin: wire.requires_pin,
            host: paired_host,
        })
    }

    pub async fn complete_pin_pairing(
        &self,
        input: ConnectCompletePinInput,
    ) -> Result<PairedHostSummary, DbError> {
        let norm_url = config::normalize_public_url(&input.host_url).map_err(DbError::Validation)?;
        let pin = input.pin.trim();
        if pin.len() != 6 || !pin.bytes().all(|b| b.is_ascii_digit()) {
            return Err(DbError::Validation("PIN must be a 6-digit number".into()));
        }

        // Ensure we have the host_nonce (poll once if not yet cached).
        let mut pending = self
            .inner
            .pending_client_pairs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&input.request_id)
            .cloned()
            .ok_or_else(|| {
                DbError::Validation(format!(
                    "Unknown pending pairing request '{}'",
                    input.request_id
                ))
            })?;

        if pending.host_nonce.is_none() {
            let _ = self.poll_pairing(&norm_url, &input.request_id).await?;
            pending = self
                .inner
                .pending_client_pairs
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(&input.request_id)
                .cloned()
                .ok_or_else(|| DbError::Validation("Pairing request expired".into()))?;
        }
        let host_nonce = pending.host_nonce.ok_or_else(|| {
            DbError::Validation("Host has not yet approved this pairing request for PIN entry".into())
        })?;

        let client_nonce = generate_nonce().map_err(DbError::Validation)?;
        let proof = compute_pairing_hmac(pin.as_bytes(), &client_nonce, &host_nonce);
        let client = build_pinned_http_client(&pending.cert_fingerprint, Duration::from_secs(15))
            .map_err(DbError::Validation)?;
        let pin_url = format!("{norm_url}/connect/v1/pair/pin");
        let pin_body = serde_json::to_vec(&PairPinWireReq {
            request_id: input.request_id.clone(),
            client_device_id: self.inner.db.device_id().to_string(),
            client_nonce,
            proof,
        })
        .map_err(|e| DbError::Validation(e.to_string()))?;
        let resp = client
            .post(&pin_url)
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .body(pin_body)
            .send()
            .await
            .map_err(|e| DbError::Validation(format!("Failed submitting PIN: {e}")))?;

        if !resp.status().is_success() {
            let txt = resp.text().await.unwrap_or_default();
            return Err(DbError::Validation(format!("PIN verification failed: {txt}")));
        }

        let body = resp
            .bytes()
            .await
            .map_err(|e| DbError::Validation(format!("Read PIN response body: {e}")))?;
        let comp: PairingCompleteResp = serde_json::from_slice(&body)
            .map_err(|e| DbError::Validation(format!("Invalid PIN response JSON: {e}")))?;

        if comp.cert_fingerprint != pending.cert_fingerprint {
            return Err(DbError::Validation(
                "Host certificate fingerprint changed during PIN pairing".into(),
            ));
        }

        if let Ok(mut map) = self.inner.pending_client_pairs.lock() {
            map.remove(&input.request_id);
        }

        let summary = self.save_paired_host(comp, Some(&norm_url))?;
        self.inner.racer.set_cached_route(
            &summary.host_id,
            ConnectAddressCandidate {
                url: norm_url.clone(),
                tier: infer_candidate_tier_from_url(&norm_url),
                label: format!("Host · {norm_url}"),
            },
        );
        Ok(summary)
    }

    pub async fn switch_host(&self, host_id: Option<String>) -> Result<ConnectStatus, DbError> {
        {
            let mut state = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(ref id) = host_id {
                if !state.saved_hosts.iter().any(|h| h.host_id == *id) {
                    return Err(DbError::NotFound(format!("Saved host '{id}' not found")));
                }
                state.config.active_host_id = Some(id.clone());
                state.config.role = ConnectRole::Client;
            } else {
                state.config.active_host_id = None;
            }
            self.save_state_locked(&state).map_err(DbError::Validation)?;
        }
        if host_id.is_none() {
            let _ = self
                .inner
                .db
                .write_internal(DbPriority::Normal, |conn| {
                    save_cached_watch_catalog_conn(conn, None)
                })
                .await;
        }
        self.inner.host_reachable.store(false, Ordering::Relaxed);
        self.inner.heartbeat_notify.notify_one();
        let status = self.get_status_sync();
        self.emit_status_changed();
        Ok(status)
    }

    pub async fn remove_host(&self, host_id: &str) -> Result<ConnectStatus, DbError> {
        let target = host_id.trim().to_string();
        {
            let mut state = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
            let before = state.saved_hosts.len();
            state.saved_hosts.retain(|h| h.host_id != target);
            if state.saved_hosts.len() == before {
                return Err(DbError::NotFound(format!("Saved host '{target}' not found")));
            }
            if state.config.active_host_id.as_deref() == Some(target.as_str()) {
                state.config.active_host_id = state.saved_hosts.first().map(|h| h.host_id.clone());
            }
            self.save_state_locked(&state).map_err(DbError::Validation)?;
        }
        self.inner.racer.invalidate(&target);
        let _ = std::fs::remove_file(config::peer_sync_state_path(&self.inner.app_data_dir, &target));
        let _ = std::fs::remove_file(config::peer_base_snapshot_path(&self.inner.app_data_dir, &target));
        let _ = self
            .inner
            .db
            .write_internal(DbPriority::Normal, |conn| {
                save_cached_watch_catalog_conn(conn, None)
            })
            .await;

        let status = self.get_status_sync();
        self.emit_status_changed();
        Ok(status)
    }

    // =========================================================================
    // Active Host Resolution & Capabilities Refresh
    // =========================================================================

    pub fn active_paired_host(&self) -> Option<StoredPairedHost> {
        let state = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
        if state.config.role != ConnectRole::Client {
            return None;
        }
        state
            .config
            .active_host_id
            .as_deref()
            .and_then(|id| state.saved_hosts.iter().find(|h| h.host_id == id).cloned())
            .or_else(|| state.saved_hosts.first().cloned())
    }

    pub async fn resolve_active_host_connection(
        &self,
    ) -> Result<(StoredPairedHost, ConnectAddressCandidate), DbError> {
        let host = self.active_paired_host().ok_or_else(|| {
            DbError::Validation("No active Kyaru Connect Host is configured".into())
        })?;
        match self
            .inner
            .racer
            .resolve_best_route(&host.host_id, &host.cert_fingerprint, &host.addresses)
            .await
        {
            Ok(route) => {
                self.inner.host_reachable.store(true, Ordering::Relaxed);
                self.set_last_error(None);
                Ok((host, route))
            }
            Err(e) => {
                self.inner.host_reachable.store(false, Ordering::Relaxed);
                self.set_last_error(Some(e.clone()));
                Err(DbError::Validation(e))
            }
        }
    }

    async fn refresh_host_capabilities(
        &self,
        host: &StoredPairedHost,
        route: &ConnectAddressCandidate,
    ) {
        let Ok(client) = build_pinned_http_client(&host.cert_fingerprint, Duration::from_secs(8))
        else {
            return;
        };
        let url = format!("{}/connect/v1/capabilities", route.url.trim_end_matches('/'));
        let Ok(resp) = client
            .get(&url)
            .header(AUTHORIZATION, format!("Bearer {}", host.bearer_token))
            .send()
            .await
        else {
            return;
        };
        if !resp.status().is_success() {
            return;
        }
        let Ok(bytes) = resp.bytes().await else {
            return;
        };
        let Ok(caps) = serde_json::from_slice::<CapabilitiesWireResp>(&bytes) else {
            return;
        };
        let mut state = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(saved) = state
            .saved_hosts
            .iter_mut()
            .find(|h| h.host_id == host.host_id)
        {
            saved.device_name = caps.device_name;
            saved.ffmpeg_available = caps.ffmpeg_available;
            for addr in caps.addresses {
                if !saved.addresses.iter().any(|a| a.url == addr.url) {
                    saved.addresses.push(addr);
                }
            }
            let _ = self.save_state_locked(&state);
        }
    }

    // =========================================================================
    // Client Sync, Watch Shelf, Streaming, Offline Media & Dictionary
    // =========================================================================

    pub async fn run_sync_now(&self, _reason: Option<String>) -> Result<SyncRunResult, SyncError> {
        let (host, route) = self
            .resolve_active_host_connection()
            .await
            .map_err(|e| SyncError::Transport(e.to_string()))?;

        self.inner.sync_in_progress.store(true, Ordering::SeqCst);
        self.emit_status_changed();

        let cfg = self.current_config();
        let transport =
            PeerSyncTransport::new(&route.url, &host.cert_fingerprint, &host.bearer_token)?;
        let res = self
            .inner
            .sync
            .run_peer_sync(
                &transport,
                PeerSyncOptions {
                    peer_id: host.host_id.clone(),
                    sync_covers: true,
                    sync_media_policy: cfg.media_policy,
                    sync_preferences: cfg.sync_preferences,
                    sync_media_servers: cfg.sync_media_servers,
                    sync_jimaku: cfg.sync_jimaku,
                },
            )
            .await;

        self.inner.sync_in_progress.store(false, Ordering::SeqCst);

        match res {
            Ok(run_res) => {
                let now = Utc::now().timestamp_millis();
                {
                    let mut state = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
                    if let Some(saved) = state
                        .saved_hosts
                        .iter_mut()
                        .find(|h| h.host_id == host.host_id)
                    {
                        saved.last_synced_at_ms = Some(now);
                    }
                    let _ = self.save_state_locked(&state);
                }
                self.set_last_error(None);
                // Best-effort refresh host addresses/capabilities and Watch shelf cache.
                self.refresh_host_capabilities(&host, &route).await;
                let _ = self.refresh_watch_shelf_with_route(&host, &route).await;
                self.emit_status_changed();
                Ok(run_res)
            }
            Err(err) => {
                self.inner.racer.invalidate(&host.host_id);
                self.set_last_error(Some(err.to_string()));
                self.emit_status_changed();
                Err(err)
            }
        }
    }

    async fn refresh_watch_shelf_with_route(
        &self,
        host: &StoredPairedHost,
        route: &ConnectAddressCandidate,
    ) -> Result<(), DbError> {
        let payload =
            fetch_remote_watch_shelf(&route.url, &host.cert_fingerprint, &host.bearer_token)
                .await
                .map_err(DbError::Validation)?;
        self.inner
            .db
            .write_internal(DbPriority::Normal, move |conn| {
                save_cached_watch_catalog_conn(conn, Some(&payload))
            })
            .await?;
        Ok(())
    }

    pub async fn refresh_watch_shelf(
        &self,
        redact_lan: bool,
    ) -> Result<Vec<WatchShelfWork>, DbError> {
        if let Ok((host, route)) = self.resolve_active_host_connection().await {
            if let Err(e) = self.refresh_watch_shelf_with_route(&host, &route).await {
                self.inner.racer.invalidate(&host.host_id);
                self.set_last_error(Some(e.to_string()));
            }
        }
        self.list_merged_watch_shelf(redact_lan).await
    }

    pub async fn list_merged_watch_shelf(
        &self,
        redact_lan: bool,
    ) -> Result<Vec<WatchShelfWork>, DbError> {
        let active_host_id = self.active_paired_host().map(|h| h.host_id);
        let (local, catalog) = self
            .inner
            .db
            .read(move |conn| {
                let works = list_watch_shelf(conn, redact_lan)?;
                let cat = load_cached_watch_catalog_conn(conn);
                Ok((works, cat))
            })
            .await?;
        Ok(merge_watch_shelf_with_connect(
            local,
            catalog,
            active_host_id.as_deref(),
        ))
    }

    /// Synthesizes a `MediaAssetInfo` for a remote Kyaru Connect Host Watch episode when
    /// the unit is not locally bound on the Client so `ReaderShell` mounts `<VideoPlayer>`.
    pub async fn inspect_remote_video_asset(
        &self,
        unit_uid: &str,
    ) -> Result<Option<MediaAssetInfo>, DbError> {
        let Some(host) = self.active_paired_host() else {
            return Ok(None);
        };
        let host_id = host.host_id.clone();
        let uid = unit_uid.to_string();
        let found = self
            .inner
            .db
            .read(move |conn| Ok(is_connect_host_unit_in_catalog(conn, &host_id, &uid)))
            .await?;
        let Some((work, unit)) = found else {
            return Ok(None);
        };
        let file_name = if !unit.title.trim().is_empty() {
            Some(unit.title)
        } else if !unit.number_label.trim().is_empty() {
            Some(unit.number_label)
        } else {
            Some("Remote Video".to_string())
        };
        Ok(Some(MediaAssetInfo {
            unit_uid: unit.uid.clone(),
            work_uid: work.uid,
            source_kind: MediaAssetSourceKind::RemoteStream,
            media_asset_uri: Some(format!("kyaru-connect://{}/unit/{}", host.host_id, unit.uid)),
            media_asset_sha256: None,
            asset_kind: Some(MediaAssetKind::Video),
            mime_type: Some("video/mp4".to_string()),
            file_name,
            size_bytes: unit.remote_file_size_bytes,
            exists: true,
        }))
    }

    pub async fn fetch_unit_subtitles_fallback(
        &self,
        unit_uid: &str,
    ) -> Result<Option<VideoSubtitleTrack>, DbError> {
        let Some((host, route)) = self.resolve_active_host_connection().await.ok() else {
            return Ok(None);
        };
        match fetch_remote_unit_subtitles(
            &route.url,
            &host.cert_fingerprint,
            &host.bearer_token,
            unit_uid,
        )
        .await
        {
            Ok(track) => Ok(Some(track)),
            Err(_) => Ok(None),
        }
    }

    pub async fn download_connect_video(
        &self,
        unit_uid: &str,
    ) -> Result<DownloadConnectVideoResult, DbError> {
        let (host, route) = self.resolve_active_host_connection().await?;
        let ctrl_cb = self.clone();
        download_connect_video_offline(
            &self.inner.db,
            &self.inner.media_assets,
            &route.url,
            &host.cert_fingerprint,
            &host.bearer_token,
            &host.host_id,
            unit_uid,
            move |progress| ctrl_cb.emit_media_download_progress(&progress),
        )
        .await
    }

    /// Tries downloading a synced EPUB/Manga/Mokuro unit from the active Kyaru Connect Host first
    /// (faster LAN speed) before callers fall back to Cloud Sync.
    pub async fn try_download_synced_unit_media(
        &self,
        unit_uid: &str,
    ) -> Option<Result<DownloadSyncedMediaResult, SyncError>> {
        let host = self.active_paired_host()?;
        let route = self
            .inner
            .racer
            .resolve_best_route(&host.host_id, &host.cert_fingerprint, &host.addresses)
            .await
            .ok()?;
        let transport =
            PeerSyncTransport::new(&route.url, &host.cert_fingerprint, &host.bearer_token).ok()?;
        Some(
            self.inner
                .sync
                .download_synced_unit_media_with_transport(unit_uid, &transport)
                .await,
        )
    }

    pub async fn lookup_host_dictionary(
        &self,
        text: &str,
        scan_length: Option<usize>,
    ) -> Result<DictionaryLookupResponse, DbError> {
        let (host, route) = self.resolve_active_host_connection().await?;
        let client = build_pinned_http_client(&host.cert_fingerprint, Duration::from_secs(10))
            .map_err(DbError::Validation)?;
        let url = format!(
            "{}/connect/v1/dictionary/lookup",
            route.url.trim_end_matches('/')
        );
        let body = serde_json::to_vec(&ConnectDictionaryLookupWireReq {
            text: text.to_string(),
            scan_length,
        })
        .map_err(|e| DbError::Validation(e.to_string()))?;
        let resp = client
            .post(&url)
            .header(AUTHORIZATION, format!("Bearer {}", host.bearer_token))
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .body(body)
            .send()
            .await
            .map_err(|e| {
                self.inner.racer.invalidate(&host.host_id);
                DbError::Validation(format!("Host dictionary lookup failed: {e}"))
            })?;
        if !resp.status().is_success() {
            let status = resp.status();
            let txt = resp.text().await.unwrap_or_default();
            return Err(DbError::Validation(format!(
                "Host dictionary lookup returned HTTP {status}: {txt}"
            )));
        }
        let bytes = resp
            .bytes()
            .await
            .map_err(|e| DbError::Validation(format!("Read host dictionary body: {e}")))?;
        serde_json::from_slice::<DictionaryLookupResponse>(&bytes)
            .map_err(|e| DbError::Validation(format!("Invalid host dictionary JSON: {e}")))
    }

    /// Unified Client dictionary lookup applying `ConnectDictionaryMode`:
    /// - `Off`: local only
    /// - `AutoFallback`: local first; if local fails or returns 0 entries, queries paired Host
    /// - `PreferHost`: paired Host first; falls back to local if Host is offline/errors
    pub async fn lookup_dictionary_with_policy(
        &self,
        req: &DictionaryLookupRequest,
    ) -> Result<DictionaryLookupResponse, DbError> {
        let dict_cfg = self.inner.db.read(DictionaryConfig::load).await?;
        let endpoint = req
            .endpoint
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&dict_cfg.endpoint);
        let scan_length = req.scan_length.unwrap_or(dict_cfg.scan_length);

        let connect_cfg = self.current_config();
        let has_host = self.active_paired_host().is_some();
        if !has_host || connect_cfg.dictionary_mode == ConnectDictionaryMode::Off {
            return crate::dictionary::lookup_dictionary_terms(endpoint, &req.text, scan_length)
                .await;
        }

        match connect_cfg.dictionary_mode {
            ConnectDictionaryMode::PreferHost => {
                match self
                    .lookup_host_dictionary(&req.text, Some(scan_length))
                    .await
                {
                    Ok(resp) => Ok(resp),
                    Err(_) => {
                        crate::dictionary::lookup_dictionary_terms(endpoint, &req.text, scan_length)
                            .await
                    }
                }
            }
            ConnectDictionaryMode::AutoFallback => {
                match crate::dictionary::lookup_dictionary_terms(endpoint, &req.text, scan_length)
                    .await
                {
                    Ok(resp) if !resp.entries.is_empty() => Ok(resp),
                    local_res => {
                        match self
                            .lookup_host_dictionary(&req.text, Some(scan_length))
                            .await
                        {
                            Ok(host_resp) => Ok(host_resp),
                            Err(_) => local_res,
                        }
                    }
                }
            }
            ConnectDictionaryMode::Off => unreachable!(),
        }
    }

    pub fn respond_dictionary_lookup(
        &self,
        input: ConnectDictLookupResponseInput,
    ) -> Result<(), DbError> {
        self.inner.dict_bridge.respond(input)
    }

    /// Resolves upstream Host URL, pinned cert fingerprint, bearer token, and stream mode
    /// for `LocalMediaStreamServer`'s `/stream/{token}/connect-video/{unit_uid}` proxy.
    pub async fn resolve_video_proxy_target(
        &self,
        unit_uid: &str,
        quality_override: Option<ConnectVideoQuality>,
        mode_override: Option<&str>,
        start_seconds: Option<f64>,
    ) -> Result<(String, String, String), DbError> {
        let (host, route) = self.resolve_active_host_connection().await?;
        let cfg = self.current_config();
        let quality = quality_override.unwrap_or(cfg.video_quality);
        let start = start_seconds.unwrap_or(0.0).max(0.0);

        let mode = if quality != ConnectVideoQuality::Original {
            "transcode"
        } else if let Some(m) = mode_override {
            m
        } else if start > 0.05 && host.ffmpeg_available {
            "remux"
        } else {
            "direct"
        };

        let mut url = format!(
            "{}/connect/v1/video/{unit_uid}/stream?mode={mode}&quality={}",
            route.url.trim_end_matches('/'),
            quality.as_query_str()
        );
        if start > 0.05 {
            url.push_str(&format!("&start={start:.3}"));
        }
        Ok((url, host.cert_fingerprint, host.bearer_token))
    }

    pub fn spawn_background_heartbeat(&self) {
        if self
            .inner
            .heartbeat_started
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return;
        }
        let ctrl = self.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(4)).await;
            loop {
                let cfg = ctrl.current_config();
                let wait_secs = if cfg.role == ConnectRole::Client
                    && cfg.heartbeat_seconds > 0
                    && ctrl.active_paired_host().is_some()
                {
                    let _ = ctrl.run_sync_now(Some("heartbeat".to_string())).await;
                    u64::from(cfg.heartbeat_seconds.max(15))
                } else {
                    60
                };
                tokio::select! {
                    _ = tokio::time::sleep(Duration::from_secs(wait_secs)) => {}
                    _ = ctrl.inner.heartbeat_notify.notified() => {}
                }
            }
        });
    }

    #[cfg(test)]
    pub fn enable_test_loopback_mode(&self) {
        self.inner.test_loopback_mode.store(true, Ordering::SeqCst);
    }

    #[cfg(test)]
    pub fn racer(&self) -> &RouteRacer {
        &self.inner.racer
    }

    #[cfg(test)]
    pub fn host_loopback_url(&self) -> Option<String> {
        let bind = self
            .inner
            .server_bind_addr
            .lock()
            .ok()
            .and_then(|g| g.clone())?;
        let sa: std::net::SocketAddr = bind.parse().ok()?;
        Some(format!("https://127.0.0.1:{}", sa.port()))
    }
}

#[cfg(test)]
mod tests;

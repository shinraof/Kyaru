use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use chrono::Utc;
use rusqlite::params;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::sync::Mutex;
use uuid::Uuid;

use crate::backup::create_emergency_zip_backup;
use crate::covers::CoverStore;
use crate::db::schema::CURRENT_SCHEMA_VERSION;
use crate::db::{DbError, DbHandle, DbPriority};
use crate::telemetry::rollups::rebuild_stale_rollups;
use crate::telemetry::runtime::TelemetryRuntime;

use super::google_drive::{
    self, GoogleDriveAuthRuntime, GoogleDriveAuthStartResult, GoogleDriveAuthStatus,
    GoogleDriveEndpoints, GoogleDriveOAuthConfigUpdate, GoogleDriveTransport,
};
use super::local_folder::LocalFolderTransport;
use super::merge::{
    apply_conflict_resolutions, remap_event_payload, three_way_merge_with_options, EntityUidRemap,
    MergeOutcome, SyncConflict, SyncConflictResolution,
};
use super::snapshot::{
    allowed_sync_setting_keys, build_incremental_event_chunks,
    capture_aggregate_snapshot_conn_with_options, compress_json_gzip, decompress_json_gzip,
    load_local_events_conn, materialize_snapshot_to_db_conn_with_options, AggregateSnapshot,
    EventChunkPayload, SyncManifest, SyncSettingsOptions, SYNC_PROTOCOL_VERSION,
};
use super::transport::{RemoteFileMeta, SyncError, SyncTransport};

const SETTINGS_SYNC_CONFIG: &str = "__sync_config";
const SETTINGS_SYNC_COMMIT_MARKER: &str = "__sync_apply_commit_marker";
const MAX_CAS_RETRIES: usize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SyncTransportKind {
    #[default]
    Disabled,
    LocalFolder,
    GoogleDrive,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredSyncConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub transport_kind: SyncTransportKind,
    #[serde(default = "default_profile_id")]
    pub profile_id: String,
    #[serde(default)]
    pub local_folder_path: String,
    #[serde(default = "default_true")]
    pub sync_covers: bool,
    #[serde(default)]
    pub auto_sync_interval_minutes: u32,
    #[serde(default)]
    pub sync_media_servers: bool,
    #[serde(default)]
    pub sync_jimaku: bool,
}

impl StoredSyncConfig {
    fn settings_options(&self) -> SyncSettingsOptions {
        SyncSettingsOptions {
            sync_media_servers: self.sync_media_servers,
            sync_jimaku: self.sync_jimaku,
        }
    }
}

fn default_profile_id() -> String {
    "default".to_string()
}

fn default_true() -> bool {
    true
}

impl Default for StoredSyncConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            transport_kind: SyncTransportKind::Disabled,
            profile_id: default_profile_id(),
            local_folder_path: String::new(),
            sync_covers: true,
            auto_sync_interval_minutes: 0,
            sync_media_servers: false,
            sync_jimaku: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncConfig {
    pub enabled: bool,
    pub transport_kind: SyncTransportKind,
    pub profile_id: String,
    pub local_folder_path: String,
    pub sync_covers: bool,
    pub auto_sync_interval_minutes: u32,
    #[serde(default)]
    pub sync_media_servers: bool,
    #[serde(default)]
    pub sync_jimaku: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncConfigUpdate {
    pub enabled: bool,
    pub transport_kind: SyncTransportKind,
    #[serde(default = "default_profile_id")]
    pub profile_id: String,
    #[serde(default)]
    pub local_folder_path: String,
    #[serde(default = "default_true")]
    pub sync_covers: bool,
    #[serde(default)]
    pub auto_sync_interval_minutes: u32,
    #[serde(default)]
    pub sync_media_servers: bool,
    #[serde(default)]
    pub sync_jimaku: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SyncLifecycleState {
    Unconfigured,
    Clean,
    Dirty,
    Syncing,
    Conflict,
    IncompatibleRemote,
    Error,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncStatus {
    pub config: SyncConfig,
    pub state: SyncLifecycleState,
    pub dirty: bool,
    pub pending_conflicts_count: usize,
    pub last_sync_at_ms: Option<i64>,
    pub last_sync_device_id: Option<String>,
    pub remote_generation: Option<u64>,
    pub last_error: Option<String>,
    pub google_drive: GoogleDriveAuthStatus,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncConnectionTestResult {
    pub ok: bool,
    pub message: String,
    pub remote_manifest_found: bool,
    pub remote_generation: Option<u64>,
    pub remote_files_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncRunResult {
    pub status: SyncStatus,
    pub conflicts: Vec<SyncConflict>,
    pub pushed_generation: Option<u64>,
    pub pulled_chunks: usize,
    pub pushed_chunks: usize,
    pub invalidated_dates: Vec<String>,
    #[serde(default)]
    pub local_changed: bool,
    #[serde(default)]
    pub pulled_works: usize,
    #[serde(default)]
    pub pulled_sessions: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncConflictResolveRequest {
    pub conflict_id: String,
    pub resolution: SyncConflictResolution,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum PendingSyncPhase {
    AwaitingConflictResolution,
    ApplyingLocal,
    PublishingRemote,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PendingSyncState {
    operation_id: String,
    profile_id: String,
    phase: PendingSyncPhase,
    local_baseline: AggregateSnapshot,
    remote_snapshot: Option<AggregateSnapshot>,
    remote_manifest: Option<SyncManifest>,
    remote_manifest_etag: Option<String>,
    merged_snapshot: AggregateSnapshot,
    conflicts: Vec<SyncConflict>,
    resolutions: BTreeMap<String, SyncConflictResolution>,
    uid_remap: EntityUidRemap,
    original_conflicts: Vec<SyncConflict>,
    base_merged_snapshot: AggregateSnapshot,
    base_uid_remap: EntityUidRemap,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredBaseSnapshot {
    profile_id: String,
    remote_generation: u64,
    snapshot_sha256: Option<String>,
    snapshot: AggregateSnapshot,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SyncRuntimeMeta {
    profile_id: String,
    last_sync_at_ms: Option<i64>,
    last_sync_device_id: Option<String>,
    remote_generation: Option<u64>,
    last_snapshot_sha256: Option<String>,
    incompatible_remote: bool,
    last_error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SyncApplyCommitMarker {
    operation_id: String,
    cover_hashes: Vec<String>,
}

#[derive(Clone)]
pub struct SyncController {
    app_data_dir: PathBuf,
    db: DbHandle,
    covers: CoverStore,
    telemetry: TelemetryRuntime,
    coord: Arc<SharedSyncCoord>,
    gdrive_endpoints: Option<GoogleDriveEndpoints>,
}

fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn is_valid_sha256_hex(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn validate_profile_id(raw: &str) -> Result<String, SyncError> {
    let trimmed = raw.trim();
    let p = if trimmed.is_empty() {
        "default"
    } else {
        trimmed
    };
    if p.len() > 64
        || !p
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    {
        return Err(SyncError::Validation(
            "Sync profile ID must use 1-64 ASCII letters, digits, '-' or '_'".into(),
        ));
    }
    Ok(p.to_string())
}

fn normalize_stored_config(update: &SyncConfigUpdate) -> Result<StoredSyncConfig, SyncError> {
    let profile_id = validate_profile_id(&update.profile_id)?;
    Ok(StoredSyncConfig {
        enabled: update.enabled,
        transport_kind: update.transport_kind,
        profile_id,
        local_folder_path: update.local_folder_path.trim().to_string(),
        sync_covers: update.sync_covers,
        auto_sync_interval_minutes: update.auto_sync_interval_minutes,
        sync_media_servers: update.sync_media_servers,
        sync_jimaku: update.sync_jimaku,
    })
}

fn count_pulled_works_and_sessions(
    local: &AggregateSnapshot,
    merged: &AggregateSnapshot,
) -> (usize, usize) {
    let mut pulled_works = 0usize;
    let mut pulled_sessions = 0usize;
    for (w_uid, m_work) in &merged.works {
        match local.works.get(w_uid) {
            None => {
                pulled_works += 1;
                pulled_sessions += m_work.sessions.len();
            }
            Some(l_work) => {
                if l_work != m_work {
                    pulled_works += 1;
                }
                for (s_uid, m_sess) in &m_work.sessions {
                    match l_work.sessions.get(s_uid) {
                        None => pulled_sessions += 1,
                        Some(l_sess) if l_sess != m_sess => pulled_sessions += 1,
                        Some(_) => {}
                    }
                }
            }
        }
    }
    (pulled_works, pulled_sessions)
}

fn manifest_key(profile_id: &str) -> String {
    format!("kyaru-manifest-{profile_id}.json")
}

fn snapshot_key(snapshot_id: &str) -> String {
    format!("kyaru-snapshot-{snapshot_id}.json.gz")
}

fn blob_key(sha256: &str) -> String {
    format!("kyaru-blob-{sha256}")
}

fn event_chunk_key(sha256: &str) -> String {
    format!("kyaru-events-{sha256}.json.gz")
}

fn atomic_write_file(path: &Path, bytes: &[u8]) -> Result<(), SyncError> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension(format!("tmp-{}", Uuid::new_v4().simple()));
    {
        let mut f = std::fs::File::create(&tmp)?;
        use std::io::Write;
        f.write_all(bytes)?;
        f.sync_all()?;
    }
    std::fs::rename(&tmp, path)?;
    Ok(())
}

struct SharedSyncCoord {
    lock: Mutex<()>,
    auto_notify: tokio::sync::Notify,
    auto_started: std::sync::atomic::AtomicBool,
    gdrive_auth_runtime: Arc<Mutex<GoogleDriveAuthRuntime>>,
    app_handle: std::sync::Mutex<Option<tauri::AppHandle>>,
}

fn shared_sync_coord(app_data_dir: &Path) -> Arc<SharedSyncCoord> {
    use std::sync::{Mutex as StdMutex, OnceLock};

    static COORDS: OnceLock<StdMutex<HashMap<PathBuf, Arc<SharedSyncCoord>>>> = OnceLock::new();
    let canonical = std::fs::canonicalize(app_data_dir).unwrap_or_else(|_| app_data_dir.to_path_buf());
    let map_lock = COORDS.get_or_init(|| StdMutex::new(HashMap::new()));
    let mut map = map_lock.lock().unwrap_or_else(|e| e.into_inner());
    map.entry(canonical)
        .or_insert_with(|| {
            Arc::new(SharedSyncCoord {
                lock: Mutex::new(()),
                auto_notify: tokio::sync::Notify::new(),
                auto_started: std::sync::atomic::AtomicBool::new(false),
                gdrive_auth_runtime: Arc::new(Mutex::new(GoogleDriveAuthRuntime::default())),
                app_handle: StdMutex::new(None),
            })
        })
        .clone()
}

impl SyncController {
    pub fn new(
        app_data_dir: PathBuf,
        db: DbHandle,
        covers: CoverStore,
        telemetry: TelemetryRuntime,
    ) -> Self {
        let coord = shared_sync_coord(&app_data_dir);
        Self {
            app_data_dir,
            db,
            covers,
            telemetry,
            coord,
            gdrive_endpoints: None,
        }
    }

    pub fn set_app_handle(&self, handle: tauri::AppHandle) {
        if let Ok(mut guard) = self.coord.app_handle.lock() {
            *guard = Some(handle);
        }
    }

    fn app_handle(&self) -> Option<tauri::AppHandle> {
        self.coord
            .app_handle
            .lock()
            .ok()
            .and_then(|g| g.clone())
    }

    fn emit_sync_completed(&self) {
        if let Some(app) = self.app_handle() {
            use tauri::Emitter;
            let _ = app.emit("kyaru://sync-completed", ());
        }
    }

    #[cfg(test)]
    pub(crate) fn with_google_drive_endpoints(mut self, endpoints: GoogleDriveEndpoints) -> Self {
        self.gdrive_endpoints = Some(endpoints);
        self
    }

    pub fn app_data_dir(&self) -> &Path {
        &self.app_data_dir
    }

    fn sync_dir(&self) -> PathBuf {
        self.app_data_dir.join("sync")
    }

    fn google_drive_auth_path(&self) -> PathBuf {
        self.sync_dir().join("google_drive_auth.json")
    }

    fn google_drive_endpoints(&self) -> GoogleDriveEndpoints {
        self.gdrive_endpoints.clone().unwrap_or_default()
    }

    pub fn google_drive_transport(&self) -> Result<GoogleDriveTransport, SyncError> {
        GoogleDriveTransport::from_auth_path(
            self.google_drive_auth_path(),
            self.google_drive_endpoints(),
        )
    }

    fn build_transport(&self, cfg: &StoredSyncConfig) -> Result<Box<dyn SyncTransport>, SyncError> {
        match cfg.transport_kind {
            SyncTransportKind::Disabled => Err(SyncError::Validation(
                "Multi-device sync transport is currently disabled".into(),
            )),
            SyncTransportKind::LocalFolder => {
                Ok(Box::new(LocalFolderTransport::new(&cfg.local_folder_path)?))
            }
            SyncTransportKind::GoogleDrive => Ok(Box::new(self.google_drive_transport()?)),
        }
    }

    fn base_snapshot_path(&self) -> PathBuf {
        self.sync_dir().join("base_snapshot.json.gz")
    }

    fn pending_state_path(&self) -> PathBuf {
        self.sync_dir().join("pending_sync_state.json.gz")
    }

    fn runtime_meta_path(&self) -> PathBuf {
        self.sync_dir().join("sync_state_meta.json")
    }

    fn blobs_dir(&self) -> PathBuf {
        self.sync_dir().join("blobs")
    }

    fn chunks_dir(&self) -> PathBuf {
        self.sync_dir().join("chunks")
    }

    fn read_runtime_meta(&self) -> SyncRuntimeMeta {
        std::fs::read(self.runtime_meta_path())
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    fn write_runtime_meta(&self, meta: &SyncRuntimeMeta) -> Result<(), SyncError> {
        let json = serde_json::to_vec_pretty(meta)
            .map_err(|e| SyncError::Transport(format!("Serialize sync meta failed: {e}")))?;
        atomic_write_file(&self.runtime_meta_path(), &json)
    }

    fn load_base_snapshot(&self, profile_id: &str) -> Option<StoredBaseSnapshot> {
        let gz = std::fs::read(self.base_snapshot_path()).ok()?;
        let stored: StoredBaseSnapshot = decompress_json_gzip(&gz, None).ok()?;
        if stored.profile_id == profile_id {
            Some(stored)
        } else {
            None
        }
    }

    fn save_base_snapshot(&self, stored: &StoredBaseSnapshot) -> Result<(), SyncError> {
        let (gz, _) = compress_json_gzip(stored)?;
        atomic_write_file(&self.base_snapshot_path(), &gz)
    }

    fn load_pending_state(&self) -> Result<Option<PendingSyncState>, SyncError> {
        let path = self.pending_state_path();
        if !path.exists() {
            return Ok(None);
        }
        let gz = std::fs::read(&path)?;
        let pending = decompress_json_gzip(&gz, None)?;
        Ok(Some(pending))
    }

    fn save_pending_state(&self, pending: &PendingSyncState) -> Result<(), SyncError> {
        let (gz, _) = compress_json_gzip(pending)?;
        atomic_write_file(&self.pending_state_path(), &gz)
    }

    fn remove_pending_state(&self) {
        let p = self.pending_state_path();
        if p.exists() {
            let _ = std::fs::remove_file(p);
        }
    }

    pub async fn clear_local_sync_state_after_restore(&self) {
        let _guard = self.coord.lock.lock().await;
        self.clear_local_sync_files_locked();
        self.coord.auto_notify.notify_one();
    }

    fn clear_local_sync_files_locked(&self) {
        self.remove_pending_state();
        let base_p = self.base_snapshot_path();
        if base_p.exists() {
            let _ = std::fs::remove_file(base_p);
        }
        let meta_p = self.runtime_meta_path();
        if meta_p.exists() {
            let _ = std::fs::remove_file(meta_p);
        }
        let blobs_d = self.blobs_dir();
        if blobs_d.exists() {
            let _ = std::fs::remove_dir_all(blobs_d);
        }
        let chunks_d = self.chunks_dir();
        if chunks_d.exists() {
            let _ = std::fs::remove_dir_all(chunks_d);
        }
    }

    pub async fn restore_full_backup_base64(
        &self,
        zip_base64: &str,
    ) -> Result<crate::backup::FullBackupRestoreResult, DbError> {
        let _guard = self.coord.lock.lock().await;
        let res = crate::backup::import_full_backup_base64(
            &self.db,
            &self.covers,
            &self.telemetry,
            &self.app_data_dir,
            zip_base64,
        )
        .await?;
        self.clear_local_sync_files_locked();
        self.coord.auto_notify.notify_one();
        Ok(res)
    }

    async fn prune_unreferenced_covers(&self) {
        if let Ok(referenced) = self
            .db
            .read(crate::db::library::referenced_cover_hashes)
            .await
        {
            let covers = self.covers.clone();
            let _ = tokio::task::spawn_blocking(move || covers.prune_unreferenced(&referenced)).await;
        }
    }

    async fn load_config(&self) -> Result<(StoredSyncConfig, String), SyncError> {
        self.db
            .read(|conn| {
                let raw_cfg: Option<String> = conn
                    .query_row(
                        "SELECT value FROM settings WHERE key = ?1",
                        params![SETTINGS_SYNC_CONFIG],
                        |r| r.get(0),
                    )
                    .ok();
                let cfg = raw_cfg
                    .and_then(|s| serde_json::from_str::<StoredSyncConfig>(&s).ok())
                    .unwrap_or_default();
                let device_id: String = conn
                    .query_row(
                        "SELECT value FROM settings WHERE key = 'device_id'",
                        [],
                        |r| r.get(0),
                    )
                    .unwrap_or_else(|_| "local".to_string());
                Ok((cfg, device_id))
            })
            .await
            .map_err(SyncError::from)
    }

    async fn compute_status(&self) -> Result<SyncStatus, SyncError> {
        let (cfg, _) = self.load_config().await?;
        let meta = self.read_runtime_meta();
        let pending = self.load_pending_state()?;
        let dirty = self.db.is_sync_dirty();
        let pending_count = pending.as_ref().map(|p| p.conflicts.len()).unwrap_or(0);
        let google_drive = {
            let rt = self.coord.gdrive_auth_runtime.lock().await;
            google_drive::build_auth_status(&self.google_drive_auth_path(), &rt)
        };

        let unconfigured = !cfg.enabled
            || cfg.transport_kind == SyncTransportKind::Disabled
            || (cfg.transport_kind == SyncTransportKind::GoogleDrive && !google_drive.connected);

        let state = if unconfigured {
            SyncLifecycleState::Unconfigured
        } else if meta.incompatible_remote {
            SyncLifecycleState::IncompatibleRemote
        } else if pending_count > 0 {
            SyncLifecycleState::Conflict
        } else if meta.last_error.is_some() {
            SyncLifecycleState::Error
        } else if dirty {
            SyncLifecycleState::Dirty
        } else {
            SyncLifecycleState::Clean
        };

        Ok(SyncStatus {
            config: SyncConfig {
                enabled: cfg.enabled,
                transport_kind: cfg.transport_kind,
                profile_id: cfg.profile_id,
                local_folder_path: cfg.local_folder_path,
                sync_covers: cfg.sync_covers,
                auto_sync_interval_minutes: cfg.auto_sync_interval_minutes,
                sync_media_servers: cfg.sync_media_servers,
                sync_jimaku: cfg.sync_jimaku,
            },
            state,
            dirty,
            pending_conflicts_count: pending_count,
            last_sync_at_ms: meta.last_sync_at_ms,
            last_sync_device_id: meta.last_sync_device_id,
            remote_generation: meta.remote_generation,
            last_error: meta.last_error,
            google_drive,
        })
    }

    pub async fn get_status(&self) -> Result<SyncStatus, SyncError> {
        self.compute_status().await
    }

    pub async fn mark_dirty_if_opt_in(&self, media_servers: bool, jimaku: bool) {
        if let Ok((cfg, _)) = self.load_config().await {
            if (media_servers && cfg.sync_media_servers) || (jimaku && cfg.sync_jimaku) {
                let _ = self.db.set_sync_dirty_persisted().await;
            }
        }
    }

    pub async fn update_google_drive_oauth_config(
        &self,
        update: GoogleDriveOAuthConfigUpdate,
    ) -> Result<SyncStatus, SyncError> {
        let _guard = self.coord.lock.lock().await;
        google_drive::update_oauth_config(&self.google_drive_auth_path(), &update)?;
        self.compute_status().await
    }

    async fn auto_enable_google_drive_after_oauth(&self) -> Result<(), SyncError> {
        let _guard = self.coord.lock.lock().await;
        let (mut cfg, _) = self.load_config().await?;
        if cfg.transport_kind == SyncTransportKind::Disabled || !cfg.enabled {
            cfg.transport_kind = SyncTransportKind::GoogleDrive;
            cfg.enabled = true;
            let cfg_json = serde_json::to_string(&cfg)
                .map_err(|e| SyncError::Validation(format!("Serialize config failed: {e}")))?;
            self.db
                .write_internal(DbPriority::High, move |conn| {
                    let tx = conn.transaction()?;
                    let now = Utc::now().timestamp_millis();
                    let device_id: String = tx
                        .query_row(
                            "SELECT value FROM settings WHERE key = 'device_id'",
                            [],
                            |r| r.get(0),
                        )
                        .unwrap_or_else(|_| "local".to_string());
                    tx.execute(
                        "INSERT INTO settings (key, value, updated_at, updated_by_device_id)
                         VALUES (?1, ?2, ?3, ?4)
                         ON CONFLICT(key) DO UPDATE SET
                           value = excluded.value,
                           updated_at = excluded.updated_at,
                           updated_by_device_id = excluded.updated_by_device_id",
                        params![SETTINGS_SYNC_CONFIG, cfg_json, now, device_id],
                    )?;
                    tx.commit()?;
                    Ok(())
                })
                .await?;
            let mut meta = self.read_runtime_meta();
            meta.last_error = None;
            meta.incompatible_remote = false;
            let _ = self.write_runtime_meta(&meta);
            self.coord.auto_notify.notify_one();
        }
        Ok(())
    }

    pub async fn start_google_drive_auth(
        &self,
        open_browser: bool,
    ) -> Result<GoogleDriveAuthStartResult, SyncError> {
        let ctrl_for_cb = self.clone();
        let on_connected: google_drive::OnConnectedCallback = Arc::new(move || {
            let ctrl = ctrl_for_cb.clone();
            Box::pin(async move {
                if let Err(e) = ctrl.auto_enable_google_drive_after_oauth().await {
                    eprintln!("[kyaru-sync] auto-enable Google Drive after OAuth failed: {e}");
                }
            })
        });
        google_drive::start_auth_flow_with_hooks(
            self.google_drive_auth_path(),
            self.coord.gdrive_auth_runtime.clone(),
            self.google_drive_endpoints(),
            open_browser,
            self.app_handle(),
            Some(on_connected),
        )
        .await
    }

    pub async fn cancel_google_drive_auth(&self) -> Result<SyncStatus, SyncError> {
        google_drive::cancel_auth_flow(&self.coord.gdrive_auth_runtime).await;
        self.compute_status().await
    }

    pub async fn disconnect_google_drive(&self) -> Result<SyncStatus, SyncError> {
        let _guard = self.coord.lock.lock().await;
        google_drive::disconnect(
            &self.google_drive_auth_path(),
            &self.coord.gdrive_auth_runtime,
            &self.google_drive_endpoints(),
        )
        .await?;
        self.coord.auto_notify.notify_one();
        self.compute_status().await
    }

    pub async fn update_config(&self, update: SyncConfigUpdate) -> Result<SyncStatus, SyncError> {
        let _guard = self.coord.lock.lock().await;
        let (prev_cfg, _) = self.load_config().await?;
        let normalized = normalize_stored_config(&update)?;
        if normalized.enabled
            && normalized.transport_kind == SyncTransportKind::LocalFolder
            && normalized.local_folder_path.is_empty()
        {
            return Err(SyncError::Validation(
                "Local folder path is required for folder sync".into(),
            ));
        }

        let opt_in_changed = prev_cfg.sync_media_servers != normalized.sync_media_servers
            || prev_cfg.sync_jimaku != normalized.sync_jimaku;
        let opt_in_enabled = (!prev_cfg.sync_media_servers && normalized.sync_media_servers)
            || (!prev_cfg.sync_jimaku && normalized.sync_jimaku);

        let cfg_json = serde_json::to_string(&normalized)
            .map_err(|e| SyncError::Validation(format!("Serialize config failed: {e}")))?;

        self.db
            .write_internal(DbPriority::High, move |conn| {
                let tx = conn.transaction()?;
                let now = Utc::now().timestamp_millis();
                let device_id: String = tx
                    .query_row(
                        "SELECT value FROM settings WHERE key = 'device_id'",
                        [],
                        |r| r.get(0),
                    )
                    .unwrap_or_else(|_| "local".to_string());
                tx.execute(
                    "INSERT INTO settings (key, value, updated_at, updated_by_device_id)
                     VALUES (?1, ?2, ?3, ?4)
                     ON CONFLICT(key) DO UPDATE SET
                       value = excluded.value,
                       updated_at = excluded.updated_at,
                       updated_by_device_id = excluded.updated_by_device_id",
                    params![SETTINGS_SYNC_CONFIG, cfg_json, now, device_id],
                )?;
                tx.commit()?;
                Ok(())
            })
            .await?;

        if opt_in_enabled {
            let _ = self.db.set_sync_dirty_persisted().await;
        }

        let mut meta = self.read_runtime_meta();
        meta.last_error = None;
        meta.incompatible_remote = false;
        if meta.profile_id != normalized.profile_id {
            meta.profile_id = normalized.profile_id.clone();
            meta.remote_generation = None;
            meta.last_snapshot_sha256 = None;
        } else if opt_in_changed {
            meta.last_snapshot_sha256 = None;
        }
        let _ = self.write_runtime_meta(&meta);
        self.coord.auto_notify.notify_one();

        self.compute_status().await
    }

    pub async fn test_connection(
        &self,
        draft: Option<SyncConfigUpdate>,
    ) -> Result<SyncConnectionTestResult, SyncError> {
        let (stored_cfg, _) = self.load_config().await?;
        let cfg = if let Some(upd) = draft {
            normalize_stored_config(&upd)?
        } else {
            stored_cfg
        };

        let transport = self.build_transport(&cfg)?;
        let files: Vec<RemoteFileMeta> = transport.list_files("kyaru-").await?;
        let m_key = manifest_key(&cfg.profile_id);
        let manifest_opt = transport.get_bytes(&m_key).await?;

        if let Some((bytes, _etag)) = manifest_opt {
            let manifest: SyncManifest = serde_json::from_slice(&bytes).map_err(|e| {
                SyncError::CorruptPayload(format!("Invalid remote sync manifest JSON: {e}"))
            })?;
            if manifest.sync_protocol_version > SYNC_PROTOCOL_VERSION {
                return Err(SyncError::IncompatibleVersion {
                    found: manifest.sync_protocol_version,
                    supported: SYNC_PROTOCOL_VERSION,
                });
            }
            if manifest.db_schema_version > CURRENT_SCHEMA_VERSION {
                return Err(SyncError::IncompatibleDbSchema {
                    found: manifest.db_schema_version,
                    supported: CURRENT_SCHEMA_VERSION,
                });
            }
            Ok(SyncConnectionTestResult {
                ok: true,
                message: format!(
                    "Connected to remote profile '{}' at generation {}",
                    cfg.profile_id, manifest.remote_generation
                ),
                remote_manifest_found: true,
                remote_generation: Some(manifest.remote_generation),
                remote_files_count: files.len(),
            })
        } else {
            Ok(SyncConnectionTestResult {
                ok: true,
                message: format!(
                    "Connected cleanly. Remote profile '{}' has no published snapshot yet.",
                    cfg.profile_id
                ),
                remote_manifest_found: false,
                remote_generation: None,
                remote_files_count: files.len(),
            })
        }
    }

    pub async fn recover_on_startup(&self) -> Result<(), SyncError> {
        let _guard = self.coord.lock.lock().await;
        let marker_raw: Option<String> = self
            .db
            .read(|conn| {
                Ok(conn
                    .query_row(
                        "SELECT value FROM settings WHERE key = ?1",
                        params![SETTINGS_SYNC_COMMIT_MARKER],
                        |r| r.get(0),
                    )
                    .ok())
            })
            .await?;

        if let Some(raw) = marker_raw {
            if let Ok(marker) = serde_json::from_str::<SyncApplyCommitMarker>(&raw) {
                self.materialize_staged_covers(&marker.cover_hashes).await?;
                if let Some(pending) = self.load_pending_state()? {
                    if pending.phase == PendingSyncPhase::ApplyingLocal {
                        if let Some(rem_snap) = pending.remote_snapshot.clone() {
                            let stored_base = StoredBaseSnapshot {
                                profile_id: pending.profile_id.clone(),
                                remote_generation: pending
                                    .remote_manifest
                                    .as_ref()
                                    .map(|m| m.remote_generation)
                                    .unwrap_or(0),
                                snapshot_sha256: pending
                                    .remote_manifest
                                    .as_ref()
                                    .map(|m| m.snapshot_sha256.clone()),
                                snapshot: rem_snap,
                            };
                            self.save_base_snapshot(&stored_base)?;
                        }
                        let _ = self.db.set_sync_dirty_persisted().await;
                        self.remove_pending_state();
                    }
                }
            }
            self.db
                .write_internal(DbPriority::High, |conn| {
                    conn.execute(
                        "DELETE FROM settings WHERE key = ?1",
                        params![SETTINGS_SYNC_COMMIT_MARKER],
                    )?;
                    Ok(())
                })
                .await?;
            self.prune_unreferenced_covers().await;
            self.telemetry.reset_cache();
            let db_bg = self.db.clone();
            tokio::spawn(async move {
                let _ = rebuild_stale_rollups(&db_bg).await;
            });
            if let Some(worker) = self.telemetry.nlp_worker() {
                worker.spawn_drain_untokenized();
            }
        }
        Ok(())
    }

    pub async fn get_conflicts(&self) -> Result<Vec<SyncConflict>, SyncError> {
        let _guard = self.coord.lock.lock().await;
        Ok(self
            .load_pending_state()?
            .map(|p| p.conflicts)
            .unwrap_or_default())
    }

    pub async fn run_sync(&self) -> Result<SyncRunResult, SyncError> {
        let _guard = self.coord.lock.lock().await;
        match self.run_sync_locked().await {
            Ok(res) => Ok(res),
            Err(err) => {
                let mut meta = self.read_runtime_meta();
                match &err {
                    SyncError::IncompatibleVersion { .. }
                    | SyncError::IncompatibleDbSchema { .. } => {
                        meta.incompatible_remote = true;
                        meta.last_error = Some(err.to_string());
                    }
                    _ => {
                        meta.last_error = Some(err.to_string());
                    }
                }
                let _ = self.write_runtime_meta(&meta);
                Err(err)
            }
        }
    }

    async fn run_sync_locked(&self) -> Result<SyncRunResult, SyncError> {
        if let Some(pending) = self.load_pending_state()? {
            if !pending.conflicts.is_empty() {
                let status = self.compute_status().await?;
                return Ok(SyncRunResult {
                    status,
                    conflicts: pending.conflicts,
                    pushed_generation: None,
                    pulled_chunks: 0,
                    pushed_chunks: 0,
                    invalidated_dates: Vec::new(),
                    local_changed: false,
                    pulled_works: 0,
                    pulled_sessions: 0,
                });
            }
            if pending.phase == PendingSyncPhase::ApplyingLocal {
                return self.finish_resolved_pending_locked(pending).await;
            }
        }

        let (cfg, device_id) = self.load_config().await?;
        if !cfg.enabled || cfg.transport_kind == SyncTransportKind::Disabled {
            return Err(SyncError::Validation("Sync is disabled".into()));
        }
        let settings_opts = cfg.settings_options();
        let transport = self.build_transport(&cfg)?;

        for attempt in 0..MAX_CAS_RETRIES {
            let dirty = self.db.is_sync_dirty();
            let (remote_manifest, remote_etag, remote_snapshot) =
                self.fetch_remote_state(&*transport, &cfg.profile_id).await?;

            let meta = self.read_runtime_meta();
            if !dirty {
                if let (Some(rem_m), Some(last_sha)) = (&remote_manifest, &meta.last_snapshot_sha256)
                {
                    if rem_m.snapshot_sha256 == *last_sha {
                        self.remove_pending_state();
                        let mut clean_meta = meta;
                        clean_meta.last_error = None;
                        clean_meta.incompatible_remote = false;
                        let _ = self.write_runtime_meta(&clean_meta);
                        let status = self.compute_status().await?;
                        return Ok(SyncRunResult {
                            status,
                            conflicts: Vec::new(),
                            pushed_generation: None,
                            pulled_chunks: 0,
                            pushed_chunks: 0,
                            invalidated_dates: Vec::new(),
                            local_changed: false,
                            pulled_works: 0,
                            pulled_sessions: 0,
                        });
                    }
                }
            }

            let base_opt = self.load_base_snapshot(&cfg.profile_id);
            let existing_chunk_index = base_opt
                .as_ref()
                .map(|b| b.snapshot.event_chunk_index.clone())
                .unwrap_or_default();

            let captured_gen = self.db.write_generation();
            let (local_snapshot, local_events) = self
                .db
                .read(move |conn| {
                    let snap = capture_aggregate_snapshot_conn_with_options(
                        conn,
                        existing_chunk_index,
                        settings_opts,
                    )
                    .map_err(|e| DbError::Validation(e.to_string()))?;
                    let evs = load_local_events_conn(conn)
                        .map_err(|e| DbError::Validation(e.to_string()))?;
                    Ok((snap, evs))
                })
                .await?;

            let outcome = if let Some(ref rem_snap) = remote_snapshot {
                three_way_merge_with_options(
                    base_opt.as_ref().map(|b| &b.snapshot),
                    &local_snapshot,
                    rem_snap,
                    settings_opts,
                )
            } else {
                MergeOutcome {
                    merged: local_snapshot.clone(),
                    conflicts: Vec::new(),
                    uid_remap: EntityUidRemap::default(),
                }
            };

            if !outcome.conflicts.is_empty() {
                let pending = PendingSyncState {
                    operation_id: Uuid::new_v4().to_string(),
                    profile_id: cfg.profile_id.clone(),
                    phase: PendingSyncPhase::AwaitingConflictResolution,
                    local_baseline: local_snapshot,
                    remote_snapshot,
                    remote_manifest,
                    remote_manifest_etag: remote_etag,
                    merged_snapshot: outcome.merged.clone(),
                    conflicts: outcome.conflicts.clone(),
                    resolutions: BTreeMap::new(),
                    uid_remap: outcome.uid_remap,
                    original_conflicts: outcome.conflicts.clone(),
                    base_merged_snapshot: outcome.merged,
                    base_uid_remap: EntityUidRemap::default(),
                };
                self.save_pending_state(&pending)?;
                let mut m = self.read_runtime_meta();
                m.last_error = None;
                m.incompatible_remote = false;
                let _ = self.write_runtime_meta(&m);
                let status = self.compute_status().await?;
                return Ok(SyncRunResult {
                    status,
                    conflicts: pending.conflicts,
                    pushed_generation: None,
                    pulled_chunks: 0,
                    pushed_chunks: 0,
                    invalidated_dates: Vec::new(),
                    local_changed: false,
                    pulled_works: 0,
                    pulled_sessions: 0,
                });
            }

            match self
                .finalize_apply_and_publish(
                    &*transport,
                    &cfg.profile_id,
                    &device_id,
                    outcome,
                    &local_snapshot,
                    &local_events,
                    remote_manifest.as_ref(),
                    remote_etag.as_deref(),
                    remote_snapshot.as_ref(),
                    captured_gen,
                    cfg.sync_covers,
                    settings_opts,
                )
                .await
            {
                Ok(res) => return Ok(res),
                Err(SyncError::LostRace) if attempt + 1 < MAX_CAS_RETRIES => continue,
                Err(err) => return Err(err),
            }
        }

        Err(SyncError::LostRace)
    }

    pub async fn resolve_conflict(
        &self,
        req: SyncConflictResolveRequest,
    ) -> Result<SyncRunResult, SyncError> {
        let _guard = self.coord.lock.lock().await;
        let mut pending = self.load_pending_state()?.ok_or_else(|| {
            SyncError::Validation("There are no pending sync conflicts to resolve".into())
        })?;

        if !pending.conflicts.iter().any(|c| c.id == req.conflict_id) {
            return Err(SyncError::Validation(format!(
                "Unknown pending conflict ID '{}'",
                req.conflict_id
            )));
        }

        pending
            .resolutions
            .insert(req.conflict_id.clone(), req.resolution.clone());

        let base_outcome = MergeOutcome {
            merged: pending.base_merged_snapshot.clone(),
            conflicts: pending.original_conflicts.clone(),
            uid_remap: pending.base_uid_remap.clone(),
        };
        let remote_for_resolve = pending
            .remote_snapshot
            .as_ref()
            .unwrap_or(&pending.local_baseline);
        let (resolved_outcome, remaining) = apply_conflict_resolutions(
            &base_outcome,
            &pending.local_baseline,
            remote_for_resolve,
            &pending.resolutions,
        )?;

        if !remaining.is_empty() {
            pending.merged_snapshot = resolved_outcome.merged;
            pending.conflicts = remaining.clone();
            pending.uid_remap = resolved_outcome.uid_remap;
            self.save_pending_state(&pending)?;
            let status = self.compute_status().await?;
            return Ok(SyncRunResult {
                status,
                conflicts: remaining,
                pushed_generation: None,
                pulled_chunks: 0,
                pushed_chunks: 0,
                invalidated_dates: Vec::new(),
                local_changed: false,
                pulled_works: 0,
                pulled_sessions: 0,
            });
        }

        pending.phase = PendingSyncPhase::ApplyingLocal;
        pending.merged_snapshot = resolved_outcome.merged;
        pending.conflicts.clear();
        pending.uid_remap = resolved_outcome.uid_remap;
        self.save_pending_state(&pending)?;

        self.finish_resolved_pending_locked(pending).await
    }

    async fn finish_resolved_pending_locked(
        &self,
        mut pending: PendingSyncState,
    ) -> Result<SyncRunResult, SyncError> {
        let (cfg, device_id) = self.load_config().await?;
        if !cfg.enabled || cfg.transport_kind == SyncTransportKind::Disabled {
            return Err(SyncError::Validation("Sync is disabled".into()));
        }
        let settings_opts = cfg.settings_options();
        let transport = self.build_transport(&cfg)?;

        for attempt in 0..MAX_CAS_RETRIES {
            let captured_gen = self.db.write_generation();
            let (live_local_snapshot, live_events) = self
                .db
                .read(move |conn| {
                    let snap = capture_aggregate_snapshot_conn_with_options(
                        conn,
                        BTreeMap::new(),
                        settings_opts,
                    )
                    .map_err(|e| DbError::Validation(e.to_string()))?;
                    let evs = load_local_events_conn(conn)
                        .map_err(|e| DbError::Validation(e.to_string()))?;
                    Ok((snap, evs))
                })
                .await?;

            let resolved_outcome = MergeOutcome {
                merged: pending.merged_snapshot.clone(),
                conflicts: Vec::new(),
                uid_remap: pending.uid_remap.clone(),
            };

            let mut combined_remap = resolved_outcome.uid_remap.clone();
            let final_outcome = if live_local_snapshot != pending.local_baseline {
                let rebased = three_way_merge_with_options(
                    Some(&pending.local_baseline),
                    &live_local_snapshot,
                    &resolved_outcome.merged,
                    settings_opts,
                );
                if !rebased.conflicts.is_empty() {
                    let next_pending = PendingSyncState {
                        operation_id: Uuid::new_v4().to_string(),
                        profile_id: cfg.profile_id.clone(),
                        phase: PendingSyncPhase::AwaitingConflictResolution,
                        local_baseline: live_local_snapshot,
                        remote_snapshot: Some(resolved_outcome.merged),
                        remote_manifest: pending.remote_manifest.clone(),
                        remote_manifest_etag: pending.remote_manifest_etag.clone(),
                        merged_snapshot: rebased.merged.clone(),
                        conflicts: rebased.conflicts.clone(),
                        resolutions: BTreeMap::new(),
                        uid_remap: combined_remap.clone(),
                        original_conflicts: rebased.conflicts.clone(),
                        base_merged_snapshot: rebased.merged,
                        base_uid_remap: combined_remap,
                    };
                    self.save_pending_state(&next_pending)?;
                    let status = self.compute_status().await?;
                    return Ok(SyncRunResult {
                        status,
                        conflicts: next_pending.conflicts,
                        pushed_generation: None,
                        pulled_chunks: 0,
                        pushed_chunks: 0,
                        invalidated_dates: Vec::new(),
                        local_changed: false,
                        pulled_works: 0,
                        pulled_sessions: 0,
                    });
                }
                for (k, v) in rebased.uid_remap.work_uid_map {
                    combined_remap.work_uid_map.insert(k, v);
                }
                for (k, v) in rebased.uid_remap.unit_uid_map {
                    combined_remap.unit_uid_map.insert(k, v);
                }
                MergeOutcome {
                    merged: rebased.merged,
                    conflicts: Vec::new(),
                    uid_remap: combined_remap,
                }
            } else {
                resolved_outcome
            };

            let (latest_manifest, latest_etag, latest_remote_snap) =
                self.fetch_remote_state(&*transport, &cfg.profile_id).await?;
            let remote_changed_during_resolve =
                match (&pending.remote_manifest, &latest_manifest) {
                    (Some(old_m), Some(new_m)) => old_m.snapshot_sha256 != new_m.snapshot_sha256,
                    (None, Some(_)) => true,
                    _ => false,
                };

            let (publish_outcome, publish_remote_snap, publish_manifest, publish_etag) =
                if remote_changed_during_resolve {
                    if let Some(ref new_rem_snap) = latest_remote_snap {
                        let remerged = three_way_merge_with_options(
                            pending.remote_snapshot.as_ref(),
                            &final_outcome.merged,
                            new_rem_snap,
                            settings_opts,
                        );
                        if !remerged.conflicts.is_empty() {
                            let next_pending = PendingSyncState {
                                operation_id: Uuid::new_v4().to_string(),
                                profile_id: cfg.profile_id.clone(),
                                phase: PendingSyncPhase::AwaitingConflictResolution,
                                local_baseline: final_outcome.merged.clone(),
                                remote_snapshot: latest_remote_snap,
                                remote_manifest: latest_manifest,
                                remote_manifest_etag: latest_etag,
                                merged_snapshot: remerged.merged.clone(),
                                conflicts: remerged.conflicts.clone(),
                                resolutions: BTreeMap::new(),
                                uid_remap: final_outcome.uid_remap.clone(),
                                original_conflicts: remerged.conflicts.clone(),
                                base_merged_snapshot: remerged.merged,
                                base_uid_remap: final_outcome.uid_remap,
                            };
                            self.save_pending_state(&next_pending)?;
                            let status = self.compute_status().await?;
                            return Ok(SyncRunResult {
                                status,
                                conflicts: next_pending.conflicts,
                                pushed_generation: None,
                                pulled_chunks: 0,
                                pushed_chunks: 0,
                                invalidated_dates: Vec::new(),
                                local_changed: false,
                                pulled_works: 0,
                                pulled_sessions: 0,
                            });
                        }
                        let mut remap_merged = final_outcome.uid_remap;
                        for (k, v) in remerged.uid_remap.work_uid_map {
                            remap_merged.work_uid_map.insert(k, v);
                        }
                        for (k, v) in remerged.uid_remap.unit_uid_map {
                            remap_merged.unit_uid_map.insert(k, v);
                        }
                        (
                            MergeOutcome {
                                merged: remerged.merged,
                                conflicts: Vec::new(),
                                uid_remap: remap_merged,
                            },
                            latest_remote_snap,
                            latest_manifest,
                            latest_etag,
                        )
                    } else {
                        (
                            final_outcome,
                            latest_remote_snap,
                            latest_manifest,
                            latest_etag,
                        )
                    }
                } else {
                    (
                        final_outcome,
                        pending.remote_snapshot.clone(),
                        pending.remote_manifest.clone(),
                        pending.remote_manifest_etag.clone(),
                    )
                };

            pending.phase = PendingSyncPhase::ApplyingLocal;
            pending.conflicts.clear();
            pending.local_baseline = live_local_snapshot.clone();
            pending.remote_snapshot = publish_remote_snap.clone();
            pending.remote_manifest = publish_manifest.clone();
            pending.remote_manifest_etag = publish_etag.clone();
            pending.merged_snapshot = publish_outcome.merged.clone();
            pending.uid_remap = publish_outcome.uid_remap.clone();
            let _ = self.save_pending_state(&pending);

            match self
                .finalize_apply_and_publish(
                    &*transport,
                    &cfg.profile_id,
                    &device_id,
                    publish_outcome,
                    &live_local_snapshot,
                    &live_events,
                    publish_manifest.as_ref(),
                    publish_etag.as_deref(),
                    publish_remote_snap.as_ref(),
                    captured_gen,
                    cfg.sync_covers,
                    settings_opts,
                )
                .await
            {
                Ok(res) => return Ok(res),
                Err(SyncError::LostRace) if attempt + 1 < MAX_CAS_RETRIES => {
                    if self.load_pending_state()?.is_none() {
                        return Box::pin(self.run_sync_locked()).await;
                    }
                    continue;
                }
                Err(err) => return Err(err),
            }
        }

        Err(SyncError::LostRace)
    }

    pub async fn replace_local_from_remote(&self) -> Result<SyncRunResult, SyncError> {
        let _guard = self.coord.lock.lock().await;
        let (cfg, device_id) = self.load_config().await?;
        let settings_opts = cfg.settings_options();
        let transport = self.build_transport(&cfg)?;

        let (remote_manifest, _remote_etag, remote_snapshot) =
            self.fetch_remote_state(&*transport, &cfg.profile_id).await?;
        let (manifest, snapshot) = match (remote_manifest, remote_snapshot) {
            (Some(m), Some(s)) => (m, s),
            _ => {
                return Err(SyncError::Validation(
                    "No remote snapshot exists on the configured target".into(),
                ));
            }
        };

        // Always create an atomic emergency ZIP backup before replacing local state.
        let _backup_file = create_emergency_zip_backup(
            &self.db,
            &self.covers,
            &self.app_data_dir,
            "pre-sync-replace-local",
        )
        .await?;

        let empty_covers = BTreeSet::new();
        let cover_set = if cfg.sync_covers {
            &snapshot.cover_blobs
        } else {
            &empty_covers
        };
        self.stage_missing_covers(&*transport, cover_set).await?;
        let (pulled_chunks, chunk_events) = self
            .stage_and_load_remote_chunks(&*transport, &snapshot.event_chunk_index)
            .await?;

        let op_id = Uuid::new_v4().to_string();
        let marker_json = serde_json::to_string(&SyncApplyCommitMarker {
            operation_id: op_id,
            cover_hashes: cover_set.iter().cloned().collect(),
        })
        .map_err(|e| SyncError::Transport(format!("Commit marker serialize failed: {e}")))?;

        let pulled_works = snapshot.works.len();
        let pulled_sessions: usize = snapshot.works.values().map(|w| w.sessions.len()).sum();

        let snap_clone = snapshot.clone();
        let db_for_gen = self.db.clone();
        let (invalidated_dates, captured_gen) = self
            .db
            .write_internal(DbPriority::High, move |conn| {
                let dates = materialize_snapshot_to_db_conn_with_options(
                    conn,
                    &snap_clone,
                    &chunk_events,
                    Some(&marker_json),
                    true,
                    settings_opts,
                )
                .map_err(|e| DbError::Validation(e.to_string()))?;
                Ok((dates, db_for_gen.write_generation()))
            })
            .await?;

        let cover_hashes: Vec<String> = cover_set.iter().cloned().collect();
        if !cover_hashes.is_empty() {
            self.materialize_staged_covers(&cover_hashes).await?;
        }
        self.db
            .write_internal(DbPriority::High, |conn| {
                conn.execute(
                    "DELETE FROM settings WHERE key = ?1",
                    params![SETTINGS_SYNC_COMMIT_MARKER],
                )?;
                Ok(())
            })
            .await?;

        self.prune_unreferenced_covers().await;
        self.telemetry.reset_cache();
        let _ = rebuild_stale_rollups(&self.db).await;
        if let Some(worker) = self.telemetry.nlp_worker() {
            worker.spawn_drain_untokenized();
        }

        self.save_base_snapshot(&StoredBaseSnapshot {
            profile_id: cfg.profile_id.clone(),
            remote_generation: manifest.remote_generation,
            snapshot_sha256: Some(manifest.snapshot_sha256.clone()),
            snapshot: snapshot.clone(),
        })?;
        self.remove_pending_state();
        let _ = self.db.clear_sync_dirty_if_generation(captured_gen).await;
        self.write_runtime_meta(&SyncRuntimeMeta {
            profile_id: cfg.profile_id,
            last_sync_at_ms: Some(Utc::now().timestamp_millis()),
            last_sync_device_id: Some(device_id),
            remote_generation: Some(manifest.remote_generation),
            last_snapshot_sha256: Some(manifest.snapshot_sha256),
            incompatible_remote: false,
            last_error: None,
        })?;

        self.emit_sync_completed();

        let status = self.compute_status().await?;
        Ok(SyncRunResult {
            status,
            conflicts: Vec::new(),
            pushed_generation: None,
            pulled_chunks,
            pushed_chunks: 0,
            invalidated_dates,
            local_changed: true,
            pulled_works,
            pulled_sessions,
        })
    }

    pub async fn force_publish_local(&self) -> Result<SyncRunResult, SyncError> {
        let _guard = self.coord.lock.lock().await;
        let (cfg, device_id) = self.load_config().await?;
        let settings_opts = cfg.settings_options();
        let transport = self.build_transport(&cfg)?;

        // Always create an atomic emergency ZIP backup before force-overwriting remote state.
        let _backup_file = create_emergency_zip_backup(
            &self.db,
            &self.covers,
            &self.app_data_dir,
            "pre-sync-force-publish",
        )
        .await?;

        let remote_manifest_raw = transport.get_bytes(&manifest_key(&cfg.profile_id)).await?;
        let (prev_gen, prev_etag) = match remote_manifest_raw {
            Some((bytes, etag)) => {
                let m: SyncManifest = serde_json::from_slice(&bytes).map_err(|e| {
                    SyncError::CorruptPayload(format!("Invalid remote manifest JSON: {e}"))
                })?;
                if m.sync_protocol_version > SYNC_PROTOCOL_VERSION {
                    return Err(SyncError::IncompatibleVersion {
                        found: m.sync_protocol_version,
                        supported: SYNC_PROTOCOL_VERSION,
                    });
                }
                if m.db_schema_version > CURRENT_SCHEMA_VERSION {
                    return Err(SyncError::IncompatibleDbSchema {
                        found: m.db_schema_version,
                        supported: CURRENT_SCHEMA_VERSION,
                    });
                }
                (m.remote_generation, Some(etag))
            }
            None => (0, None),
        };

        let captured_gen = self.db.write_generation();
        let (mut local_snapshot, local_events) = self
            .db
            .read(move |conn| {
                let snap = capture_aggregate_snapshot_conn_with_options(
                    conn,
                    BTreeMap::new(),
                    settings_opts,
                )
                .map_err(|e| DbError::Validation(e.to_string()))?;
                let evs = load_local_events_conn(conn)
                    .map_err(|e| DbError::Validation(e.to_string()))?;
                Ok((snap, evs))
            })
            .await?;

        let (chunk_index, new_chunks) =
            build_incremental_event_chunks(&local_events, &self.chunks_dir(), &BTreeMap::new())?;
        local_snapshot.event_chunk_index = chunk_index;

        let empty_covers = BTreeSet::new();
        let cover_set = if cfg.sync_covers {
            &local_snapshot.cover_blobs
        } else {
            &empty_covers
        };
        let pushed_chunks = self
            .upload_missing_blobs_and_chunks(&*transport, cover_set, &new_chunks)
            .await?;

        let (snap_gz, snap_sha256) = compress_json_gzip(&local_snapshot)?;
        let snapshot_id = Uuid::new_v4().simple().to_string();
        transport
            .put_bytes_cas(&snapshot_key(&snapshot_id), &snap_gz, None)
            .await?;

        let next_gen = prev_gen.saturating_add(1);
        let now = Utc::now().timestamp_millis();
        let manifest = SyncManifest {
            sync_protocol_version: SYNC_PROTOCOL_VERSION,
            profile_id: cfg.profile_id.clone(),
            db_schema_version: CURRENT_SCHEMA_VERSION,
            snapshot_id,
            snapshot_sha256: snap_sha256.clone(),
            remote_generation: next_gen,
            last_writer_device_id: device_id.clone(),
            updated_at_ms: now,
        };
        let manifest_bytes = serde_json::to_vec_pretty(&manifest)
            .map_err(|e| SyncError::Transport(format!("Serialize manifest failed: {e}")))?;
        transport
            .put_bytes_cas(
                &manifest_key(&cfg.profile_id),
                &manifest_bytes,
                prev_etag.as_deref(),
            )
            .await?;

        self.save_base_snapshot(&StoredBaseSnapshot {
            profile_id: cfg.profile_id.clone(),
            remote_generation: next_gen,
            snapshot_sha256: Some(snap_sha256.clone()),
            snapshot: local_snapshot,
        })?;
        self.remove_pending_state();
        let _ = self.db.clear_sync_dirty_if_generation(captured_gen).await;
        self.write_runtime_meta(&SyncRuntimeMeta {
            profile_id: cfg.profile_id,
            last_sync_at_ms: Some(now),
            last_sync_device_id: Some(device_id),
            remote_generation: Some(next_gen),
            last_snapshot_sha256: Some(snap_sha256),
            incompatible_remote: false,
            last_error: None,
        })?;

        let status = self.compute_status().await?;
        Ok(SyncRunResult {
            status,
            conflicts: Vec::new(),
            pushed_generation: Some(next_gen),
            pulled_chunks: 0,
            pushed_chunks,
            invalidated_dates: Vec::new(),
            local_changed: false,
            pulled_works: 0,
            pulled_sessions: 0,
        })
    }

    async fn fetch_remote_state(
        &self,
        transport: &dyn SyncTransport,
        profile_id: &str,
    ) -> Result<(Option<SyncManifest>, Option<String>, Option<AggregateSnapshot>), SyncError> {
        let m_key = manifest_key(profile_id);
        let Some((manifest_bytes, manifest_etag)) = transport.get_bytes(&m_key).await? else {
            return Ok((None, None, None));
        };
        let manifest: SyncManifest = serde_json::from_slice(&manifest_bytes).map_err(|e| {
            SyncError::CorruptPayload(format!("Invalid remote sync manifest JSON: {e}"))
        })?;
        if manifest.sync_protocol_version > SYNC_PROTOCOL_VERSION {
            return Err(SyncError::IncompatibleVersion {
                found: manifest.sync_protocol_version,
                supported: SYNC_PROTOCOL_VERSION,
            });
        }
        if manifest.db_schema_version > CURRENT_SCHEMA_VERSION {
            return Err(SyncError::IncompatibleDbSchema {
                found: manifest.db_schema_version,
                supported: CURRENT_SCHEMA_VERSION,
            });
        }

        let s_key = snapshot_key(&manifest.snapshot_id);
        let Some((snap_gz, _)) = transport.get_bytes(&s_key).await? else {
            return Err(SyncError::CorruptPayload(format!(
                "Remote manifest references missing snapshot '{}'",
                manifest.snapshot_id
            )));
        };
        let snapshot: AggregateSnapshot =
            decompress_json_gzip(&snap_gz, Some(&manifest.snapshot_sha256))?;
        if snapshot.protocol_version > SYNC_PROTOCOL_VERSION {
            return Err(SyncError::IncompatibleVersion {
                found: snapshot.protocol_version,
                supported: SYNC_PROTOCOL_VERSION,
            });
        }
        if snapshot.db_schema_version > CURRENT_SCHEMA_VERSION {
            return Err(SyncError::IncompatibleDbSchema {
                found: snapshot.db_schema_version,
                supported: CURRENT_SCHEMA_VERSION,
            });
        }

        Ok((Some(manifest), Some(manifest_etag), Some(snapshot)))
    }

    async fn stage_missing_covers(
        &self,
        transport: &dyn SyncTransport,
        cover_hashes: &BTreeSet<String>,
    ) -> Result<(), SyncError> {
        if cover_hashes.is_empty() {
            return Ok(());
        }
        let covers = self.covers.clone();
        let existing_hashes: BTreeSet<String> = tokio::task::spawn_blocking(move || {
            covers
                .list_all_covers()
                .map(|list| list.into_iter().map(|(sha, _, _)| sha).collect())
        })
        .await
        .map_err(|e| SyncError::Transport(format!("Cover scan task failed: {e}")))?
        .map_err(|e| SyncError::Transport(format!("Cover scan failed: {e}")))?;

        let blobs_dir = self.blobs_dir();
        std::fs::create_dir_all(&blobs_dir)?;
        for sha in cover_hashes {
            if !is_valid_sha256_hex(sha) {
                return Err(SyncError::CorruptPayload(format!(
                    "Invalid cover sha256 '{sha}' in sync snapshot"
                )));
            }
            if existing_hashes.contains(sha) {
                continue;
            }
            let staged_path = blobs_dir.join(sha);
            if staged_path.exists() {
                if let Ok(bytes) = std::fs::read(&staged_path) {
                    if sha256_hex(&bytes) == *sha && CoverStore::validate_image_bytes(&bytes).is_ok()
                    {
                        continue;
                    }
                }
            }
            let Some((bytes, _)) = transport.get_bytes(&blob_key(sha)).await? else {
                continue;
            };
            if sha256_hex(&bytes) != *sha {
                return Err(SyncError::CorruptPayload(format!(
                    "Remote cover blob '{sha}' failed SHA-256 verification"
                )));
            }
            CoverStore::validate_image_bytes(&bytes).map_err(|e| {
                SyncError::CorruptPayload(format!(
                    "Remote cover blob '{sha}' failed image validation: {e}"
                ))
            })?;
            atomic_write_file(&staged_path, &bytes)?;
        }
        Ok(())
    }

    async fn materialize_staged_covers(&self, hashes: &[String]) -> Result<(), SyncError> {
        let blobs_dir = self.blobs_dir();
        let covers = self.covers.clone();
        let owned_hashes = hashes.to_vec();
        tokio::task::spawn_blocking(move || -> Result<(), SyncError> {
            for sha in owned_hashes {
                if !is_valid_sha256_hex(&sha) {
                    continue;
                }
                let staged_path = blobs_dir.join(&sha);
                if !staged_path.exists() {
                    continue;
                }
                let bytes = std::fs::read(&staged_path)?;
                if sha256_hex(&bytes) != sha {
                    return Err(SyncError::CorruptPayload(format!(
                        "Staged cover blob '{sha}' SHA-256 mismatch"
                    )));
                }
                CoverStore::validate_image_bytes(&bytes).map_err(|e| {
                    SyncError::CorruptPayload(format!(
                        "Staged cover blob '{sha}' invalid image: {e}"
                    ))
                })?;
                covers.store_bytes(&bytes).map_err(|e| {
                    SyncError::Transport(format!("Failed writing cover '{sha}': {e}"))
                })?;
                let _ = std::fs::remove_file(staged_path);
            }
            Ok(())
        })
        .await
        .map_err(|e| SyncError::Transport(format!("Cover materialization task failed: {e}")))?
    }

    async fn stage_and_load_remote_chunks(
        &self,
        transport: &dyn SyncTransport,
        chunk_index: &BTreeMap<String, super::snapshot::EventChunkMeta>,
    ) -> Result<(usize, EventChunkPayload), SyncError> {
        let chunks_dir = self.chunks_dir();
        std::fs::create_dir_all(&chunks_dir)?;

        let mut pulled_chunks = 0usize;
        let mut combined = EventChunkPayload::default();
        let mut seen_re: HashMap<String, usize> = HashMap::new();
        let mut seen_rb: std::collections::HashSet<String> = std::collections::HashSet::new();
        let mut seen_le: std::collections::HashSet<String> = std::collections::HashSet::new();
        let mut seen_me: std::collections::HashSet<String> = std::collections::HashSet::new();

        for sha in chunk_index.keys() {
            if !is_valid_sha256_hex(sha) {
                return Err(SyncError::CorruptPayload(format!(
                    "Invalid event chunk sha256 '{sha}'"
                )));
            }
            let local_chunk = chunks_dir.join(event_chunk_key(sha));
            let payload: EventChunkPayload = if local_chunk.exists() {
                let gz = std::fs::read(&local_chunk)?;
                match decompress_json_gzip(&gz, Some(sha)) {
                    Ok(p) => p,
                    Err(_) => {
                        let Some((remote_gz, _)) =
                            transport.get_bytes(&event_chunk_key(sha)).await?
                        else {
                            return Err(SyncError::CorruptPayload(format!(
                                "Missing remote event chunk '{sha}'"
                            )));
                        };
                        let p = decompress_json_gzip(&remote_gz, Some(sha))?;
                        atomic_write_file(&local_chunk, &remote_gz)?;
                        pulled_chunks += 1;
                        p
                    }
                }
            } else {
                let Some((remote_gz, _)) = transport.get_bytes(&event_chunk_key(sha)).await? else {
                    return Err(SyncError::CorruptPayload(format!(
                        "Missing remote event chunk '{sha}'"
                    )));
                };
                let p = decompress_json_gzip(&remote_gz, Some(sha))?;
                atomic_write_file(&local_chunk, &remote_gz)?;
                pulled_chunks += 1;
                p
            };

            for ev in payload.reading_events {
                if let Some(&idx) = seen_re.get(&ev.uid) {
                    if ev.revision > combined.reading_events[idx].revision {
                        combined.reading_events[idx] = ev;
                    }
                } else {
                    seen_re.insert(ev.uid.clone(), combined.reading_events.len());
                    combined.reading_events.push(ev);
                }
            }
            for br in payload.reading_breaks {
                if seen_rb.insert(br.uid.clone()) {
                    combined.reading_breaks.push(br);
                }
            }
            for lk in payload.lookup_events {
                if seen_le.insert(lk.uid.clone()) {
                    combined.lookup_events.push(lk);
                }
            }
            for mn in payload.mining_events {
                if seen_me.insert(mn.uid.clone()) {
                    combined.mining_events.push(mn);
                }
            }
        }

        Ok((pulled_chunks, combined))
    }

    async fn upload_missing_blobs_and_chunks(
        &self,
        transport: &dyn SyncTransport,
        cover_hashes: &BTreeSet<String>,
        new_chunks: &[(super::snapshot::EventChunkMeta, Vec<u8>)],
    ) -> Result<usize, SyncError> {
        // Upload missing cover blobs (content-addressed, immutable).
        if !cover_hashes.is_empty() {
            let remote_blobs: std::collections::HashSet<String> = transport
                .list_files("kyaru-blob-")
                .await?
                .into_iter()
                .map(|m| m.key)
                .collect();
            let covers = self.covers.clone();
            let existing_local = tokio::task::spawn_blocking(move || covers.list_all_covers())
                .await
                .map_err(|e| SyncError::Transport(format!("Cover scan task failed: {e}")))?
                .map_err(|e| SyncError::Transport(format!("Cover scan failed: {e}")))?;
            let mut by_sha: HashMap<String, Vec<u8>> = existing_local
                .into_iter()
                .map(|(sha, _, bytes)| (sha, bytes))
                .collect();
            for sha in cover_hashes {
                let k = blob_key(sha);
                if remote_blobs.contains(&k) {
                    continue;
                }
                let bytes = if let Some(b) = by_sha.remove(sha) {
                    Some(b)
                } else {
                    let staged = self.blobs_dir().join(sha);
                    std::fs::read(staged).ok()
                };
                if let Some(b) = bytes {
                    match transport.put_bytes_cas(&k, &b, None).await {
                        Ok(_) | Err(SyncError::LostRace) => {}
                        Err(e) => return Err(e),
                    }
                }
            }
        }

        let mut pushed_chunks = 0usize;
        if !new_chunks.is_empty() {
            let remote_chunks: std::collections::HashSet<String> = transport
                .list_files("kyaru-events-")
                .await?
                .into_iter()
                .map(|m| m.key)
                .collect();
            for (meta, gz_bytes) in new_chunks {
                let k = event_chunk_key(&meta.chunk_sha256);
                if remote_chunks.contains(&k) {
                    continue;
                }
                match transport.put_bytes_cas(&k, gz_bytes, None).await {
                    Ok(_) => pushed_chunks += 1,
                    Err(SyncError::LostRace) => {}
                    Err(e) => return Err(e),
                }
            }
        }

        Ok(pushed_chunks)
    }

    #[allow(clippy::too_many_arguments)]
    async fn finalize_apply_and_publish(
        &self,
        transport: &dyn SyncTransport,
        profile_id: &str,
        device_id: &str,
        outcome: MergeOutcome,
        local_snapshot: &AggregateSnapshot,
        local_events: &EventChunkPayload,
        remote_manifest: Option<&SyncManifest>,
        remote_etag: Option<&str>,
        remote_snapshot: Option<&AggregateSnapshot>,
        captured_gen: u64,
        sync_covers: bool,
        settings_opts: SyncSettingsOptions,
    ) -> Result<SyncRunResult, SyncError> {
        let mut merged_snapshot = outcome.merged;
        let uid_remap = outcome.uid_remap;
        let empty_covers = BTreeSet::new();
        let cover_set = if sync_covers {
            &merged_snapshot.cover_blobs
        } else {
            &empty_covers
        };

        // 1. Download missing remote covers & missing remote event chunks.
        self.stage_missing_covers(transport, cover_set).await?;
        let (pulled_chunks, remote_chunk_events) = self
            .stage_and_load_remote_chunks(transport, &merged_snapshot.event_chunk_index)
            .await?;

        // 2. Combine local + downloaded events cleanly and apply any UID remaps from MergeHistories.
        let mut combined_events =
            merge_event_payloads(local_events, &remote_chunk_events, &merged_snapshot.works);
        let remapped = remap_event_payload(&mut combined_events, &uid_remap);

        // 3. Build incremental event chunks for any new/remapped events.
        let (next_chunk_index, chunks_to_upload) = build_incremental_event_chunks(
            &combined_events,
            &self.chunks_dir(),
            &merged_snapshot.event_chunk_index,
        )?;
        merged_snapshot.event_chunk_index = next_chunk_index;

        // 4. Materialize merged snapshot + newly pulled/remapped events into SQLite atomically if changed.
        let allowed_keys = allowed_sync_setting_keys(settings_opts);
        let settings_changed = allowed_keys
            .iter()
            .any(|k| local_snapshot.settings.get(*k) != merged_snapshot.settings.get(*k));
        let snapshot_data_changed = local_snapshot.works != merged_snapshot.works
            || local_snapshot.tags != merged_snapshot.tags
            || local_snapshot.goals != merged_snapshot.goals
            || settings_changed
            || local_snapshot.sync_tombstones != merged_snapshot.sync_tombstones
            || local_snapshot.cover_blobs != merged_snapshot.cover_blobs;
        let local_changed = remote_snapshot.is_some()
            && (snapshot_data_changed
                || pulled_chunks > 0
                || combined_events != *local_events
                || remapped
                || !uid_remap.is_empty());

        let (pulled_works, pulled_sessions) = if local_changed {
            count_pulled_works_and_sessions(local_snapshot, &merged_snapshot)
        } else {
            (0, 0)
        };

        let mut invalidated_dates = Vec::new();
        if local_changed {
            let op_id = Uuid::new_v4().to_string();
            let marker_covers: Vec<String> = if sync_covers {
                merged_snapshot.cover_blobs.iter().cloned().collect()
            } else {
                Vec::new()
            };
            let marker_json = serde_json::to_string(&SyncApplyCommitMarker {
                operation_id: op_id,
                cover_hashes: marker_covers.clone(),
            })
            .map_err(|e| SyncError::Transport(format!("Commit marker serialize failed: {e}")))?;

            let snap_for_db = merged_snapshot.clone();
            let events_for_db = combined_events.clone();
            let db_for_gen = self.db.clone();
            let write_res = self
                .db
                .write_internal(DbPriority::High, move |conn| {
                    if db_for_gen.write_generation() != captured_gen {
                        return Err(DbError::Conflict(
                            "Local database changed during sync; retrying merge".into(),
                        ));
                    }
                    materialize_snapshot_to_db_conn_with_options(
                        conn,
                        &snap_for_db,
                        &events_for_db,
                        Some(&marker_json),
                        false,
                        settings_opts,
                    )
                    .map_err(|e| DbError::Validation(e.to_string()))
                })
                .await;
            invalidated_dates = match write_res {
                Ok(dates) => dates,
                Err(DbError::Conflict(_)) => return Err(SyncError::LostRace),
                Err(e) => return Err(SyncError::from(e)),
            };

            if !marker_covers.is_empty() {
                self.materialize_staged_covers(&marker_covers).await?;
            }

            // SQLite now contains both local edits and the fetched remote state. Update the 3-way
            // base snapshot to `remote_snapshot` and mark dirty before deleting the commit marker so
            // any subsequent remote CAS race or offline publish still merges cleanly on retry.
            if let Some(rem_snap) = remote_snapshot {
                let _ = self.save_base_snapshot(&StoredBaseSnapshot {
                    profile_id: profile_id.to_string(),
                    remote_generation: remote_manifest.map(|m| m.remote_generation).unwrap_or(0),
                    snapshot_sha256: remote_manifest.map(|m| m.snapshot_sha256.clone()),
                    snapshot: rem_snap.clone(),
                });
                let _ = self.db.set_sync_dirty_persisted().await;
            }
            self.remove_pending_state();

            self.db
                .write_internal(DbPriority::High, |conn| {
                    conn.execute(
                        "DELETE FROM settings WHERE key = ?1",
                        params![SETTINGS_SYNC_COMMIT_MARKER],
                    )?;
                    Ok(())
                })
                .await?;

            self.prune_unreferenced_covers().await;
            self.telemetry.reset_cache();
            let _ = rebuild_stale_rollups(&self.db).await;
            if let Some(worker) = self.telemetry.nlp_worker() {
                worker.spawn_drain_untokenized();
            }
        }

        // 5. Clean pull optimization: skip remote snapshot & manifest upload when remote already equals merged!
        let clean_pull = remote_snapshot.is_some_and(|rem| *rem == merged_snapshot)
            && chunks_to_upload.is_empty()
            && !remapped;

        let now = Utc::now().timestamp_millis();
        let (pushed_generation, pushed_chunks, final_sha, final_gen) = if clean_pull {
            let rm = remote_manifest.expect("remote_manifest present when remote_snapshot is Some");
            (
                None,
                0usize,
                Some(rm.snapshot_sha256.clone()),
                rm.remote_generation,
            )
        } else {
            let upload_covers = if sync_covers {
                &merged_snapshot.cover_blobs
            } else {
                &empty_covers
            };
            let pushed_chunks = self
                .upload_missing_blobs_and_chunks(transport, upload_covers, &chunks_to_upload)
                .await?;

            let (snap_gz, snap_sha256) = compress_json_gzip(&merged_snapshot)?;
            let snapshot_id = Uuid::new_v4().simple().to_string();
            transport
                .put_bytes_cas(&snapshot_key(&snapshot_id), &snap_gz, None)
                .await?;

            let prev_gen = remote_manifest.map(|m| m.remote_generation).unwrap_or(0);
            let next_gen = prev_gen.saturating_add(1);
            let manifest = SyncManifest {
                sync_protocol_version: SYNC_PROTOCOL_VERSION,
                profile_id: profile_id.to_string(),
                db_schema_version: CURRENT_SCHEMA_VERSION,
                snapshot_id,
                snapshot_sha256: snap_sha256.clone(),
                remote_generation: next_gen,
                last_writer_device_id: device_id.to_string(),
                updated_at_ms: now,
            };
            let manifest_bytes = serde_json::to_vec_pretty(&manifest)
                .map_err(|e| SyncError::Transport(format!("Serialize manifest failed: {e}")))?;
            transport
                .put_bytes_cas(&manifest_key(profile_id), &manifest_bytes, remote_etag)
                .await?;

            (Some(next_gen), pushed_chunks, Some(snap_sha256), next_gen)
        };

        self.save_base_snapshot(&StoredBaseSnapshot {
            profile_id: profile_id.to_string(),
            remote_generation: final_gen,
            snapshot_sha256: final_sha.clone(),
            snapshot: merged_snapshot,
        })?;
        self.remove_pending_state();
        let _ = self.db.clear_sync_dirty_if_generation(captured_gen).await;
        self.write_runtime_meta(&SyncRuntimeMeta {
            profile_id: profile_id.to_string(),
            last_sync_at_ms: Some(now),
            last_sync_device_id: Some(device_id.to_string()),
            remote_generation: Some(final_gen),
            last_snapshot_sha256: final_sha,
            incompatible_remote: false,
            last_error: None,
        })?;

        if local_changed {
            self.emit_sync_completed();
        }

        let status = self.compute_status().await?;
        Ok(SyncRunResult {
            status,
            conflicts: Vec::new(),
            pushed_generation,
            pulled_chunks,
            pushed_chunks,
            invalidated_dates,
            local_changed,
            pulled_works,
            pulled_sessions,
        })
    }

    pub async fn run_auto_sync_tick(
        &self,
        now_ms: i64,
        last_attempt_ms: &mut i64,
    ) -> Result<bool, SyncError> {
        let (cfg, _) = self.load_config().await?;
        if !cfg.enabled
            || cfg.transport_kind == SyncTransportKind::Disabled
            || cfg.auto_sync_interval_minutes == 0
            || (cfg.transport_kind == SyncTransportKind::GoogleDrive
                && !google_drive::is_connected(&self.google_drive_auth_path()))
        {
            return Ok(false);
        }
        if let Some(pending) = self.load_pending_state()? {
            if !pending.conflicts.is_empty() {
                return Ok(false);
            }
        }
        let interval_ms = i64::from(cfg.auto_sync_interval_minutes) * 60_000;
        if *last_attempt_ms > 0 && now_ms.saturating_sub(*last_attempt_ms) < interval_ms {
            return Ok(false);
        }
        if *last_attempt_ms == 0 && !self.db.is_sync_dirty() {
            let meta = self.read_runtime_meta();
            if let Some(last_sync) = meta.last_sync_at_ms {
                if now_ms.saturating_sub(last_sync) < interval_ms {
                    *last_attempt_ms = last_sync;
                    return Ok(false);
                }
            }
        }
        *last_attempt_ms = now_ms;
        let _ = self.run_sync().await?;
        Ok(true)
    }

    pub fn spawn_auto_sync(&self) {
        use std::sync::atomic::Ordering;
        if self
            .coord
            .auto_started
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return;
        }
        let ctrl = self.clone();
        tokio::spawn(async move {
            let mut last_attempt_ms = 0i64;
            tokio::time::sleep(std::time::Duration::from_secs(5)).await;
            loop {
                let now_ms = Utc::now().timestamp_millis();
                if let Err(err) = ctrl.run_auto_sync_tick(now_ms, &mut last_attempt_ms).await {
                    eprintln!("[kyaru-sync] auto-sync tick failed: {err}");
                }
                let wait_dur = match ctrl.load_config().await {
                    Ok((cfg, _))
                        if cfg.enabled
                            && cfg.transport_kind != SyncTransportKind::Disabled
                            && cfg.auto_sync_interval_minutes > 0
                            && (cfg.transport_kind != SyncTransportKind::GoogleDrive
                                || google_drive::is_connected(&ctrl.google_drive_auth_path())) =>
                    {
                        let interval_ms = i64::from(cfg.auto_sync_interval_minutes) * 60_000;
                        let elapsed = Utc::now()
                            .timestamp_millis()
                            .saturating_sub(last_attempt_ms);
                        let rem_ms = if last_attempt_ms == 0 {
                            60_000
                        } else {
                            (interval_ms - elapsed).clamp(5_000, 60_000)
                        };
                        std::time::Duration::from_millis(rem_ms as u64)
                    }
                    _ => std::time::Duration::from_secs(60),
                };
                tokio::select! {
                    _ = tokio::time::sleep(wait_dur) => {}
                    _ = ctrl.coord.auto_notify.notified() => {
                        last_attempt_ms = 0;
                    }
                }
            }
        });
    }
}

fn merge_event_payloads(
    a: &EventChunkPayload,
    b: &EventChunkPayload,
    surviving_works: &BTreeMap<String, super::snapshot::WorkSnapshot>,
) -> EventChunkPayload {
    let mut out = EventChunkPayload::default();
    let mut seen_re: HashMap<String, usize> = HashMap::new();
    let mut seen_rb: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut seen_le: HashMap<String, usize> = HashMap::new();
    let mut seen_me: HashMap<String, usize> = HashMap::new();

    for ev in a.reading_events.iter().chain(b.reading_events.iter()) {
        if let Some(&idx) = seen_re.get(&ev.uid) {
            let cur = &out.reading_events[idx];
            if ev.revision > cur.revision
                || (ev.revision == cur.revision
                    && !surviving_works.contains_key(&cur.work_uid)
                    && surviving_works.contains_key(&ev.work_uid))
            {
                out.reading_events[idx] = ev.clone();
            }
        } else {
            seen_re.insert(ev.uid.clone(), out.reading_events.len());
            out.reading_events.push(ev.clone());
        }
    }
    for br in a.reading_breaks.iter().chain(b.reading_breaks.iter()) {
        if seen_rb.insert(br.uid.clone()) {
            out.reading_breaks.push(br.clone());
        }
    }
    for lk in a.lookup_events.iter().chain(b.lookup_events.iter()) {
        if let Some(&idx) = seen_le.get(&lk.uid) {
            let cur = &out.lookup_events[idx];
            if !surviving_works.contains_key(&cur.work_uid)
                && surviving_works.contains_key(&lk.work_uid)
            {
                out.lookup_events[idx] = lk.clone();
            }
        } else {
            seen_le.insert(lk.uid.clone(), out.lookup_events.len());
            out.lookup_events.push(lk.clone());
        }
    }
    for mn in a.mining_events.iter().chain(b.mining_events.iter()) {
        if let Some(&idx) = seen_me.get(&mn.uid) {
            let cur = &out.mining_events[idx];
            if !surviving_works.contains_key(&cur.work_uid)
                && surviving_works.contains_key(&mn.work_uid)
            {
                out.mining_events[idx] = mn.clone();
            }
        } else {
            seen_me.insert(mn.uid.clone(), out.mining_events.len());
            out.mining_events.push(mn.clone());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use image::{ImageBuffer, ImageFormat, Rgba};
    use tempfile::tempdir;

    use super::super::snapshot::capture_aggregate_snapshot_conn;
    use super::*;
    use crate::db::library::{create_work, get_library_snapshot, get_work_detail, update_work};
    use crate::db::models::{
        CreateWorkInput, LibrarySnapshotRequest, MediaCategory, TrackingStatus, UpdateWorkInput,
        WorkStatus,
    };

    fn make_png(rgba: [u8; 4]) -> Vec<u8> {
        let img: ImageBuffer<Rgba<u8>, Vec<u8>> = ImageBuffer::from_pixel(4, 4, Rgba(rgba));
        let mut buf = Cursor::new(Vec::new());
        img.write_to(&mut buf, ImageFormat::Png).unwrap();
        buf.into_inner()
    }

    struct TestDevice {
        _dir: tempfile::TempDir,
        app_data_dir: PathBuf,
        db: DbHandle,
        covers: CoverStore,
        ctrl: SyncController,
    }

    impl TestDevice {
        async fn new(sync_folder: &Path) -> Self {
            let dir = tempdir().unwrap();
            let app_data_dir = dir.path().to_path_buf();
            let db = DbHandle::open(app_data_dir.join("kyaru.db")).unwrap();
            let covers = CoverStore::new(app_data_dir.join("covers")).unwrap();
            let telemetry = TelemetryRuntime::new(db.clone());
            let ctrl = SyncController::new(app_data_dir.clone(), db.clone(), covers.clone(), telemetry);
            ctrl.update_config(SyncConfigUpdate {
                enabled: true,
                transport_kind: SyncTransportKind::LocalFolder,
                profile_id: "default".into(),
                local_folder_path: sync_folder.to_string_lossy().to_string(),
                sync_covers: true,
                auto_sync_interval_minutes: 0,
                sync_media_servers: false,
                sync_jimaku: false,
            })
            .await
            .unwrap();
            Self {
                _dir: dir,
                app_data_dir,
                db,
                covers,
                ctrl,
            }
        }
    }

    async fn create_sample_work_with_event(
        dev: &TestDevice,
        title: &str,
        variant: &str,
        cover_hash: Option<String>,
        text: &str,
    ) -> String {
        let cover_for_db = cover_hash.clone();
        let t = title.to_string();
        let v = variant.to_string();
        let txt = text.to_string();
        let dev_id = dev.db.device_id().to_string();
        dev.db
            .write(DbPriority::High, move |conn| {
                let detail = create_work(
                    conn,
                    &dev_id,
                    CreateWorkInput {
                        title: t,
                        variant: v,
                        category: MediaCategory::Reading,
                        subcategory: "Light Novel".into(),
                        status: WorkStatus::Active,
                        tracking_status: TrackingStatus::Ongoing,
                        language: "Japanese".into(),
                        description: "Original desc".into(),
                        cover_blob_sha256: cover_for_db,
                        character_count_target: 100_000,
                        unit_count_target: 1,
                        extra_data: BTreeMap::new(),
                        tag_uids: Vec::new(),
                    },
                )?;
                let sess_uid = Uuid::new_v4().to_string();
                let now = Utc::now().timestamp_millis();
                conn.execute(
                    "INSERT INTO sessions (
                        uid, work_id, work_uid, unit_id, unit_uid, source, source_external_id,
                        category, started_at_ms, ended_at_ms, anchor_date, date_precision,
                        active_reading_seconds, lookup_seconds, raw_seconds, media_duration_seconds,
                        characters_read, pages_read, lines_count, lookups_count, cards_mined,
                        notes, is_event_backed, updated_at, updated_by_device_id
                     ) VALUES (
                        ?1, ?2, ?3, NULL, NULL, 'manual', '', 'Reading',
                        1700000000000, 1700000600000, '2026-01-10', 'day',
                        600.0, 20.0, 620.0, 0.0, ?4, 0, 1, 0, 0, 'Synced note', 1, ?5, ?6
                     )",
                    params![
                        sess_uid,
                        detail.work.id,
                        detail.work.uid,
                        txt.chars().count() as i64,
                        now,
                        dev_id
                    ],
                )?;
                let re_uid = Uuid::new_v4().to_string();
                conn.execute(
                    "INSERT INTO reading_events (
                        uid, session_uid, work_id, unit_id, timestamp_ms, logical_date,
                        raw_text, cleaned_char_count, pages_delta, revision, tokenized,
                        source, normalized_hash
                     ) VALUES (?1, ?2, ?3, NULL, 1700000005000, '2026-01-10', ?4, ?5, 0, 1, 0, 'manual', 'h1')",
                    params![
                        re_uid,
                        sess_uid,
                        detail.work.id,
                        txt,
                        txt.chars().count() as i64
                    ],
                )?;
                Ok(detail.work.uid)
            })
            .await
            .unwrap()
    }

    async fn update_work_fields(
        dev: &TestDevice,
        work_uid: &str,
        desc: Option<&str>,
        target_chars: Option<i64>,
    ) {
        let uid = work_uid.to_string();
        let desc_owned = desc.map(str::to_string);
        let dev_id = dev.db.device_id().to_string();
        dev.db
            .write(DbPriority::High, move |conn| {
                let cur = get_work_detail(conn, &uid)?.work;
                update_work(
                    conn,
                    &dev_id,
                    UpdateWorkInput {
                        uid: cur.uid,
                        title: cur.title,
                        variant: cur.variant,
                        category: cur.category,
                        subcategory: cur.subcategory,
                        status: cur.status,
                        tracking_status: cur.tracking_status,
                        language: cur.language,
                        description: desc_owned.unwrap_or(cur.description),
                        cover_blob_sha256: cur.cover_blob_sha256,
                        character_count_target: target_chars.unwrap_or(cur.character_count_target),
                        unit_count_target: cur.unit_count_target,
                        extra_data: cur.extra_data,
                        tag_uids: None,
                        expected_updated_at: None,
                    },
                )?;
                Ok(())
            })
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn two_device_bidirectional_sync_clean_pull_skips_upload_and_converges() {
        let sync_dir = tempdir().unwrap();
        let dev_a = TestDevice::new(sync_dir.path()).await;
        let dev_b = TestDevice::new(sync_dir.path()).await;

        let png = make_png([10, 120, 200, 255]);
        let cover_hash = dev_a.covers.store_bytes(&png).unwrap();
        let w_uid = create_sample_work_with_event(
            &dev_a,
            "Honzuki",
            "",
            Some(cover_hash.clone()),
            "本が好きです。",
        )
        .await;

        let pub_a = dev_a.ctrl.run_sync().await.unwrap();
        assert_eq!(pub_a.pushed_generation, Some(1));
        assert!(pub_a.conflicts.is_empty());

        // Device B pulls cleanly and MUST skip uploading duplicate snapshot/manifest.
        let pull_b = dev_b.ctrl.run_sync().await.unwrap();
        assert_eq!(pull_b.pushed_generation, None);
        assert_eq!(pull_b.status.remote_generation, Some(1));
        assert_eq!(pull_b.pulled_chunks, 1);
        assert!(dev_b.covers.read_cover(&cover_hash).unwrap().is_some());

        // Offline edits on disjoint fields converge cleanly.
        update_work_fields(&dev_a, &w_uid, Some("Desc from A"), None).await;
        update_work_fields(&dev_b, &w_uid, None, Some(250_000)).await;

        let r_a = dev_a.ctrl.run_sync().await.unwrap();
        assert_eq!(r_a.pushed_generation, Some(2));
        let r_b = dev_b.ctrl.run_sync().await.unwrap();
        assert_eq!(r_b.pushed_generation, Some(3));
        let r_a2 = dev_a.ctrl.run_sync().await.unwrap();
        assert_eq!(r_a2.pushed_generation, None);

        let snap_a = dev_a
            .db
            .read(|c| get_library_snapshot(c, &LibrarySnapshotRequest::default()))
            .await
            .unwrap();
        let snap_b = dev_b
            .db
            .read(|c| get_library_snapshot(c, &LibrarySnapshotRequest::default()))
            .await
            .unwrap();
        assert_eq!(snap_a.works.len(), 1);
        assert_eq!(snap_b.works.len(), 1);

        let w_a_detail = dev_a
            .db
            .read({
                let u = w_uid.clone();
                move |c| get_work_detail(c, &u)
            })
            .await
            .unwrap();
        let w_b_detail = dev_b
            .db
            .read({
                let u = w_uid.clone();
                move |c| get_work_detail(c, &u)
            })
            .await
            .unwrap();
        assert_eq!(w_a_detail.work.description, "Desc from A");
        assert_eq!(w_b_detail.work.description, "Desc from A");
        assert_eq!(w_a_detail.work.character_count_target, 250_000);
        assert_eq!(w_b_detail.work.character_count_target, 250_000);
    }

    #[tokio::test]
    async fn duplicate_work_identity_pauses_before_sqlite_and_merges_histories_or_renames() {
        let sync_dir = tempdir().unwrap();
        let dev_a = TestDevice::new(sync_dir.path()).await;
        let dev_b = TestDevice::new(sync_dir.path()).await;

        let wa = create_sample_work_with_event(&dev_a, "Yotsuba", "", None, "よつば第一巻").await;
        dev_a.ctrl.run_sync().await.unwrap();

        let wb = create_sample_work_with_event(&dev_b, "Yotsuba", "", None, "よつば第二章").await;

        // Device B syncs -> pauses on DuplicateWorkIdentity without touching SQLite!
        let sync_b = dev_b.ctrl.run_sync().await.unwrap();
        assert_eq!(sync_b.status.state, SyncLifecycleState::Conflict);
        assert_eq!(sync_b.conflicts.len(), 1);
        assert_eq!(
            sync_b.conflicts[0].kind,
            super::super::merge::SyncConflictKind::DuplicateWorkIdentity
        );
        let b_works_before = dev_b
            .db
            .read(|c| Ok(c.query_row("SELECT COUNT(*) FROM works", [], |r| r.get::<_, i64>(0))?))
            .await
            .unwrap();
        assert_eq!(b_works_before, 1);

        // Resolve via MergeHistories keeping wb canonical.
        let resolved = dev_b
            .ctrl
            .resolve_conflict(SyncConflictResolveRequest {
                conflict_id: sync_b.conflicts[0].id.clone(),
                resolution: SyncConflictResolution::MergeHistories {
                    canonical_work_uid: wb.clone(),
                },
            })
            .await
            .unwrap();
        assert_eq!(resolved.status.state, SyncLifecycleState::Clean);
        assert_eq!(resolved.pushed_generation, Some(2));

        // Device A pulls generation 2 -> has 1 work (wb) with BOTH sessions and BOTH reading events!
        let pull_a = dev_a.ctrl.run_sync().await.unwrap();
        assert_eq!(pull_a.status.state, SyncLifecycleState::Clean);

        let (a_work_uid, a_sessions, a_events) = dev_a
            .db
            .read(|c| {
                let uid: String = c.query_row("SELECT uid FROM works", [], |r| r.get(0))?;
                let sc: i64 = c.query_row("SELECT COUNT(*) FROM sessions", [], |r| r.get(0))?;
                let rc: i64 = c.query_row("SELECT COUNT(*) FROM reading_events", [], |r| r.get(0))?;
                Ok((uid, sc, rc))
            })
            .await
            .unwrap();
        assert_ne!(a_work_uid, wa);
        assert_eq!(a_work_uid, wb);
        assert_eq!(a_sessions, 2);
        assert_eq!(a_events, 2);

        // Now verify RenameVariant path on a second offline collision:
        create_sample_work_with_event(&dev_a, "Monogatari", "", None, "化物語上").await;
        dev_a.ctrl.run_sync().await.unwrap();
        let wb2 = create_sample_work_with_event(&dev_b, "Monogatari", "", None, "化物語下").await;
        let c2 = dev_b.ctrl.run_sync().await.unwrap();
        assert_eq!(c2.conflicts.len(), 1);
        let r2 = dev_b
            .ctrl
            .resolve_conflict(SyncConflictResolveRequest {
                conflict_id: c2.conflicts[0].id.clone(),
                resolution: SyncConflictResolution::RenameVariant {
                    target_work_uid: wb2,
                    new_variant: "Audiobook".into(),
                },
            })
            .await
            .unwrap();
        assert_eq!(r2.status.state, SyncLifecycleState::Clean);
        let b_works_after = dev_b
            .db
            .read(|c| Ok(c.query_row("SELECT COUNT(*) FROM works", [], |r| r.get::<_, i64>(0))?))
            .await
            .unwrap();
        assert_eq!(b_works_after, 3);
    }

    #[tokio::test]
    async fn live_edit_rebase_and_crash_recovery_and_emergency_backup() {
        let sync_dir = tempdir().unwrap();
        let dev_a = TestDevice::new(sync_dir.path()).await;
        let dev_b = TestDevice::new(sync_dir.path()).await;

        let png = make_png([240, 20, 80, 255]);
        let cover_hash = dev_a.covers.store_bytes(&png).unwrap();
        let w_uid = create_sample_work_with_event(
            &dev_a,
            "Kino",
            "",
            Some(cover_hash.clone()),
            "旅に出る。",
        )
        .await;
        dev_a.ctrl.run_sync().await.unwrap();
        dev_b.ctrl.run_sync().await.unwrap();

        // Trigger a MediaField conflict on description
        update_work_fields(&dev_a, &w_uid, Some("Conflict A"), None).await;
        dev_a.ctrl.run_sync().await.unwrap();
        update_work_fields(&dev_b, &w_uid, Some("Conflict B"), None).await;

        let conf = dev_b.ctrl.run_sync().await.unwrap();
        assert_eq!(conf.conflicts.len(), 1);

        // Live edit on a NEW work while conflict dialog is open:
        create_sample_work_with_event(&dev_b, "LiveCreatedWhilePaused", "", None, "途中追加").await;

        let resolved = dev_b
            .ctrl
            .resolve_conflict(SyncConflictResolveRequest {
                conflict_id: conf.conflicts[0].id.clone(),
                resolution: SyncConflictResolution::KeepLocal,
            })
            .await
            .unwrap();
        assert_eq!(resolved.status.state, SyncLifecycleState::Clean);

        // Verify live edit survived rebase!
        let b_titles: Vec<String> = dev_b
            .db
            .read(|c| {
                let mut stmt = c.prepare("SELECT title FROM works ORDER BY title ASC")?;
                let rows = stmt.query_map([], |r| r.get(0))?;
                rows.collect::<Result<Vec<_>, _>>().map_err(DbError::Sqlite)
            })
            .await
            .unwrap();
        assert!(b_titles.contains(&"LiveCreatedWhilePaused".to_string()));

        // Verify replace_local_from_remote creates an emergency ZIP backup in backups/
        let replaced = dev_b.ctrl.replace_local_from_remote().await.unwrap();
        assert_eq!(replaced.status.state, SyncLifecycleState::Clean);
        let backup_files: Vec<_> = std::fs::read_dir(dev_b.app_data_dir.join("backups"))
            .unwrap()
            .filter_map(|e| e.ok())
            .collect();
        assert!(!backup_files.is_empty());

        // Simulate crash recovery with __sync_apply_commit_marker + staged blob
        let new_png = make_png([0, 255, 128, 255]);
        let new_hash = sha256_hex(&new_png);
        let staged_blob_path = dev_b.app_data_dir.join("sync").join("blobs").join(&new_hash);
        atomic_write_file(&staged_blob_path, &new_png).unwrap();
        let marker = serde_json::to_string(&SyncApplyCommitMarker {
            operation_id: "crash-op-1".into(),
            cover_hashes: vec![new_hash.clone()],
        })
        .unwrap();
        let new_hash_for_db = new_hash.clone();
        dev_b
            .db
            .write_internal(DbPriority::High, move |c| {
                c.execute(
                    "UPDATE works SET cover_blob_sha256 = ?1",
                    params![new_hash_for_db],
                )?;
                c.execute(
                    "INSERT INTO settings (key, value, updated_at, updated_by_device_id)
                     VALUES (?1, ?2, 1000, 'sync')",
                    params![SETTINGS_SYNC_COMMIT_MARKER, marker],
                )?;
                Ok(())
            })
            .await
            .unwrap();

        dev_b.ctrl.recover_on_startup().await.unwrap();
        assert!(dev_b.covers.read_cover(&new_hash).unwrap().is_some());
        let marker_still_there: i64 = dev_b
            .db
            .read(|c| {
                Ok(c.query_row(
                    "SELECT COUNT(*) FROM settings WHERE key = ?1",
                    params![SETTINGS_SYNC_COMMIT_MARKER],
                    |r| r.get(0),
                )?)
            })
            .await
            .unwrap();
        assert_eq!(marker_still_there, 0);
    }

    #[tokio::test]
    async fn merge_histories_remaps_words_and_strict_replace_prunes_orphans() {
        use crate::db::library::upsert_unit;
        use crate::db::models::{UnitKind, UpsertUnitInput};

        let sync_dir = tempdir().unwrap();
        let dev_a = TestDevice::new(sync_dir.path()).await;
        let dev_b = TestDevice::new(sync_dir.path()).await;

        let cover_a = dev_a.covers.store_bytes(&make_png([12, 34, 56, 255])).unwrap();
        let uid_a = create_sample_work_with_event(&dev_a, "DupWork", "", Some(cover_a.clone()), "猫が走る").await;
        dev_a.ctrl.run_sync().await.unwrap();

        let uid_b = create_sample_work_with_event(&dev_b, "DupWork", "", None, "犬が眠る").await;
        let uid_b_clone = uid_b.clone();
        dev_b
            .db
            .write(DbPriority::High, move |conn| {
                let (id_b, re_uid): (i64, String) = conn.query_row(
                    "SELECT w.id, re.uid
                     FROM works w
                     JOIN reading_events re ON re.work_id = w.id
                     WHERE w.uid = ?1
                     LIMIT 1",
                    params![uid_b_clone],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )?;
                conn.execute(
                    "INSERT INTO words (headword, reading, pos, first_seen_ms, first_seen_event_uid, first_seen_work_id, last_seen_ms)
                     VALUES ('狐', 'きつね', '名詞', 1700000005000, ?1, ?2, 1700000005000)",
                    params![re_uid, id_b],
                )?;
                let word_id = conn.last_insert_rowid();
                conn.execute(
                    "INSERT INTO word_occurrences (word_id, reading_event_uid, occurrence_count)
                     VALUES (?1, ?2, 1)",
                    params![word_id, re_uid],
                )?;
                Ok(())
            })
            .await
            .unwrap();

        let paused = dev_b.ctrl.run_sync().await.unwrap();
        assert_eq!(paused.conflicts.len(), 1);
        assert_eq!(
            paused.conflicts[0].kind,
            crate::sync::merge::SyncConflictKind::DuplicateWorkIdentity
        );

        let resolved = dev_b
            .ctrl
            .resolve_conflict(SyncConflictResolveRequest {
                conflict_id: paused.conflicts[0].id.clone(),
                resolution: SyncConflictResolution::MergeHistories {
                    canonical_work_uid: uid_a.clone(),
                },
            })
            .await
            .unwrap();
        assert_eq!(resolved.status.state, SyncLifecycleState::Clean);

        let (remapped_work_uid, canonical_events_count): (String, i64) = dev_b
            .db
            .read({
                let canonical = uid_a.clone();
                move |conn| {
                    let w_uid: String = conn.query_row(
                        "SELECT w.uid
                         FROM words wd
                         JOIN works w ON w.id = wd.first_seen_work_id
                         WHERE wd.headword = '狐'",
                        [],
                        |r| r.get(0),
                    )?;
                    let cnt: i64 = conn.query_row(
                        "SELECT COUNT(*)
                         FROM reading_events re
                         JOIN works w ON w.id = re.work_id
                         WHERE w.uid = ?1",
                        params![canonical],
                        |r| r.get(0),
                    )?;
                    Ok((w_uid, cnt))
                }
            })
            .await
            .unwrap();
        assert_eq!(remapped_work_uid, uid_a);
        assert_eq!(canonical_events_count, 2);

        // Now add an orphan local cover + local-only work/unit/event on dev_b, then strict-replace from remote.
        let orphan_cover = dev_b.covers.store_bytes(&make_png([99, 88, 77, 255])).unwrap();
        let orphan_uid = create_sample_work_with_event(&dev_b, "LocalOnlyOrphan", "", None, "孤立文").await;
        dev_b
            .db
            .write(DbPriority::High, move |conn| {
                let _ = upsert_unit(
                    conn,
                    "dev_b",
                    UpsertUnitInput {
                        uid: None,
                        work_uid: orphan_uid,
                        unit_kind: UnitKind::Volume,
                        sort_index: 1,
                        number_label: "1".into(),
                        title: "Orphan Vol".into(),
                        character_count: 1000,
                        page_count: 0,
                        duration_seconds: 0,
                        cover_blob_sha256: None,
                        tracking_status: TrackingStatus::NotStarted,
                    },
                )?;
                Ok(())
            })
            .await
            .unwrap();

        let replaced = dev_b.ctrl.replace_local_from_remote().await.unwrap();
        assert_eq!(replaced.status.state, SyncLifecycleState::Clean);

        let (works_cnt, events_cnt): (i64, i64) = dev_b
            .db
            .read(|c| {
                Ok((
                    c.query_row("SELECT COUNT(*) FROM works", [], |r| r.get(0))?,
                    c.query_row("SELECT COUNT(*) FROM reading_events", [], |r| r.get(0))?,
                ))
            })
            .await
            .unwrap();
        assert_eq!(works_cnt, 1);
        assert_eq!(events_cnt, 2);
        assert!(dev_b.covers.read_cover(&cover_a).unwrap().is_some());
        assert!(dev_b.covers.read_cover(&orphan_cover).unwrap().is_none());
    }

    #[tokio::test]
    async fn post_commit_crash_recovery_preserves_local_edits_and_pushes_on_next_sync() {
        let sync_dir = tempdir().unwrap();
        let dev_a = TestDevice::new(sync_dir.path()).await;
        let shared_uid = create_sample_work_with_event(&dev_a, "CrashBook", "", None, "初期文").await;
        dev_a.ctrl.run_sync().await.unwrap();

        let dir_b = tempdir().unwrap();
        let app_b = dir_b.path().to_path_buf();
        {
            let db_b = DbHandle::open(app_b.join("kyaru.db")).unwrap();
            let covers_b = CoverStore::new(app_b.join("covers")).unwrap();
            let tel_b = TelemetryRuntime::new(db_b.clone());
            let ctrl_b = SyncController::new(app_b.clone(), db_b.clone(), covers_b, tel_b);
            ctrl_b
                .update_config(SyncConfigUpdate {
                    enabled: true,
                    transport_kind: SyncTransportKind::LocalFolder,
                    profile_id: "default".into(),
                    local_folder_path: sync_dir.path().to_string_lossy().to_string(),
                    sync_covers: true,
                    auto_sync_interval_minutes: 0,
                    sync_media_servers: false,
                    sync_jimaku: false,
                })
                .await
                .unwrap();
            ctrl_b.run_sync().await.unwrap();

            let base_stored = ctrl_b.load_base_snapshot("default").unwrap();
            let rem_manifest = {
                let (cfg, _) = ctrl_b.load_config().await.unwrap();
                let tr = ctrl_b.build_transport(&cfg).unwrap();
                let (m, _, _) = ctrl_b.fetch_remote_state(&*tr, "default").await.unwrap();
                m
            };

            let shared_uid_edit = shared_uid.clone();
            db_b.write(DbPriority::High, move |conn| {
                let d = get_work_detail(conn, &shared_uid_edit)?;
                update_work(
                    conn,
                    "b",
                    UpdateWorkInput {
                        uid: d.work.uid,
                        title: d.work.title,
                        variant: d.work.variant,
                        category: d.work.category,
                        subcategory: d.work.subcategory,
                        status: d.work.status,
                        tracking_status: d.work.tracking_status,
                        language: d.work.language,
                        description: "Recovered Local Merged Edit".into(),
                        cover_blob_sha256: d.work.cover_blob_sha256,
                        character_count_target: d.work.character_count_target,
                        unit_count_target: d.work.unit_count_target,
                        extra_data: d.work.extra_data,
                        tag_uids: None,
                        expected_updated_at: Some(d.work.updated_at),
                    },
                )?;
                create_work(
                    conn,
                    "b",
                    CreateWorkInput {
                        title: "SurvivedCrashWork".into(),
                        variant: String::new(),
                        category: MediaCategory::Reading,
                        subcategory: "Novel".into(),
                        status: WorkStatus::Active,
                        tracking_status: TrackingStatus::Ongoing,
                        language: "Japanese".into(),
                        description: "Created locally before crash".into(),
                        cover_blob_sha256: None,
                        character_count_target: 10_000,
                        unit_count_target: 0,
                        extra_data: BTreeMap::new(),
                        tag_uids: Vec::new(),
                    },
                )?;
                Ok(())
            })
            .await
            .unwrap();

            let merged_snap = db_b
                .read(|conn| {
                    capture_aggregate_snapshot_conn(conn, BTreeMap::new())
                        .map_err(|e| DbError::Validation(e.to_string()))
                })
                .await
                .unwrap();

            let pending = PendingSyncState {
                operation_id: Uuid::new_v4().to_string(),
                profile_id: "default".into(),
                phase: PendingSyncPhase::ApplyingLocal,
                local_baseline: base_stored.snapshot.clone(),
                remote_snapshot: Some(base_stored.snapshot.clone()),
                remote_manifest: rem_manifest,
                remote_manifest_etag: None,
                merged_snapshot: merged_snap,
                conflicts: Vec::new(),
                resolutions: BTreeMap::new(),
                uid_remap: EntityUidRemap::default(),
                original_conflicts: Vec::new(),
                base_merged_snapshot: base_stored.snapshot,
                base_uid_remap: EntityUidRemap::default(),
            };
            ctrl_b.save_pending_state(&pending).unwrap();

            let marker = serde_json::to_string(&SyncApplyCommitMarker {
                operation_id: pending.operation_id,
                cover_hashes: Vec::new(),
            })
            .unwrap();
            db_b.write_internal(DbPriority::High, move |conn| {
                conn.execute(
                    "INSERT INTO settings (key, value, updated_at, updated_by_device_id)
                     VALUES (?1, ?2, 1000, 'sync')",
                    params![SETTINGS_SYNC_COMMIT_MARKER, marker],
                )?;
                conn.execute("DELETE FROM settings WHERE key = '__sync_dirty'", [])?;
                Ok(())
            })
            .await
            .unwrap();
        }

        // Reopen device B after crash: recovery must retain local edits & mark dirty so next sync pushes.
        let db_b2 = DbHandle::open(app_b.join("kyaru.db")).unwrap();
        let covers_b2 = CoverStore::new(app_b.join("covers")).unwrap();
        let tel_b2 = TelemetryRuntime::new(db_b2.clone());
        let ctrl_b2 = SyncController::new(app_b, db_b2.clone(), covers_b2, tel_b2);
        ctrl_b2.recover_on_startup().await.unwrap();
        assert!(db_b2.is_sync_dirty());

        let pushed = ctrl_b2.run_sync().await.unwrap();
        assert_eq!(pushed.pushed_generation, Some(2));
        assert_eq!(pushed.status.state, SyncLifecycleState::Clean);

        dev_a.ctrl.run_sync().await.unwrap();
        let (a_desc, a_has_new): (String, bool) = dev_a
            .db
            .read(move |conn| {
                let d = get_work_detail(conn, &shared_uid)?;
                let has_new: bool = conn.query_row(
                    "SELECT EXISTS(SELECT 1 FROM works WHERE title = 'SurvivedCrashWork')",
                    [],
                    |r| r.get(0),
                )?;
                Ok((d.work.description, has_new))
            })
            .await
            .unwrap();
        assert_eq!(a_desc, "Recovered Local Merged Edit");
        assert!(a_has_new);
    }

    #[tokio::test]
    async fn run_auto_sync_tick_respects_enablement_conflicts_and_interval() {
        let sync_dir = tempdir().unwrap();
        let dev = TestDevice::new(sync_dir.path()).await;
        let mut last_attempt_ms = 0i64;
        let now = 1_768_000_000_000i64;

        // Interval = 0 disables auto-sync ticks
        assert!(!dev
            .ctrl
            .run_auto_sync_tick(now, &mut last_attempt_ms)
            .await
            .unwrap());

        dev.ctrl
            .update_config(SyncConfigUpdate {
                enabled: true,
                transport_kind: SyncTransportKind::LocalFolder,
                profile_id: "default".into(),
                local_folder_path: sync_dir.path().to_string_lossy().to_string(),
                sync_covers: true,
                auto_sync_interval_minutes: 5,
                sync_media_servers: false,
                sync_jimaku: false,
            })
            .await
            .unwrap();

        create_sample_work_with_event(&dev, "AutoSyncBook", "", None, "自動同期").await;
        assert!(dev
            .ctrl
            .run_auto_sync_tick(now, &mut last_attempt_ms)
            .await
            .unwrap());
        assert_eq!(dev.ctrl.get_status().await.unwrap().remote_generation, Some(1));

        // Edit within cooldown interval does not trigger early
        create_sample_work_with_event(&dev, "AutoSyncBook2", "", None, "間隔内").await;
        assert!(!dev
            .ctrl
            .run_auto_sync_tick(now + 10_000, &mut last_attempt_ms)
            .await
            .unwrap());
        assert_eq!(dev.ctrl.get_status().await.unwrap().remote_generation, Some(1));

        // Elapsed past 5 minutes triggers sync
        assert!(dev
            .ctrl
            .run_auto_sync_tick(now + 5 * 60_000 + 1, &mut last_attempt_ms)
            .await
            .unwrap());
        assert_eq!(dev.ctrl.get_status().await.unwrap().remote_generation, Some(2));
    }

    #[tokio::test]
    async fn phase2_unit_sha_and_progress_sync_while_local_uri_stays_device_local() {
        use crate::db::library::upsert_unit;
        use crate::db::models::{UnitKind, UpsertUnitInput};

        let sync_dir = tempdir().unwrap();
        let dev_a = TestDevice::new(sync_dir.path()).await;
        let dev_b = TestDevice::new(sync_dir.path()).await;

        let work_uid = create_sample_work_with_event(&dev_a, "EpubNovel", "", None, "第一章").await;
        let unit_uid = dev_a
            .db
            .write(DbPriority::High, move |conn| {
                let u = upsert_unit(
                    conn,
                    "a",
                    UpsertUnitInput {
                        uid: None,
                        work_uid,
                        unit_kind: UnitKind::Volume,
                        sort_index: 1,
                        number_label: "1".into(),
                        title: "Vol 1".into(),
                        character_count: 50_000,
                        page_count: 0,
                        duration_seconds: 0,
                        cover_blob_sha256: None,
                        tracking_status: TrackingStatus::Ongoing,
                    },
                )?;
                conn.execute(
                    "UPDATE units
                     SET media_asset_uri = '/Users/alice/Books/vol1.epub',
                         media_asset_sha256 = 'sha-epub-001',
                         reader_progress_json = '{\"cfi\":\"epubcfi(/6/4)\",\"pct\":0.42}'
                     WHERE id = ?1",
                    params![u.id],
                )?;
                Ok(u.uid)
            })
            .await
            .unwrap();

        dev_a.ctrl.run_sync().await.unwrap();
        dev_b.ctrl.run_sync().await.unwrap();

        let (a_uri, b_uri, b_sha, b_prog): (
            Option<String>,
            Option<String>,
            Option<String>,
            String,
        ) = {
            let u1 = unit_uid.clone();
            let a_uri: Option<String> = dev_a
                .db
                .read(move |c| {
                    Ok(c.query_row(
                        "SELECT media_asset_uri FROM units WHERE uid = ?1",
                        params![u1],
                        |r| r.get(0),
                    )?)
                })
                .await
                .unwrap();
            let u2 = unit_uid.clone();
            let (b_uri, b_sha, b_prog) = dev_b
                .db
                .read(move |c| {
                    Ok(c.query_row(
                        "SELECT media_asset_uri, media_asset_sha256, reader_progress_json
                         FROM units WHERE uid = ?1",
                        params![u2],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                    )?)
                })
                .await
                .unwrap();
            (a_uri, b_uri, b_sha, b_prog)
        };
        assert_eq!(a_uri.as_deref(), Some("/Users/alice/Books/vol1.epub"));
        assert_eq!(b_uri, None);
        assert_eq!(b_sha.as_deref(), Some("sha-epub-001"));
        assert_eq!(b_prog, "{\"cfi\":\"epubcfi(/6/4)\",\"pct\":0.42}");

        // Set device B's local path, advance progress on device A, sync A -> B, and confirm B keeps local path.
        let u_b = unit_uid.clone();
        dev_b
            .db
            .write(DbPriority::High, move |c| {
                c.execute(
                    "UPDATE units SET media_asset_uri = '/home/bob/library/vol1.epub' WHERE uid = ?1",
                    params![u_b],
                )?;
                Ok(())
            })
            .await
            .unwrap();
        let u_a = unit_uid.clone();
        dev_a
            .db
            .write(DbPriority::High, move |c| {
                let now = Utc::now().timestamp_millis();
                c.execute(
                    "UPDATE units
                     SET reader_progress_json = '{\"cfi\":\"epubcfi(/6/8)\",\"pct\":0.75}',
                         updated_at = ?2,
                         updated_by_device_id = 'a'
                     WHERE uid = ?1",
                    params![u_a, now],
                )?;
                Ok(())
            })
            .await
            .unwrap();

        dev_a.ctrl.run_sync().await.unwrap();
        dev_b.ctrl.run_sync().await.unwrap();

        let (b_uri_after, b_prog_after): (Option<String>, String) = dev_b
            .db
            .read(move |c| {
                Ok(c.query_row(
                    "SELECT media_asset_uri, reader_progress_json FROM units WHERE uid = ?1",
                    params![unit_uid],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )?)
            })
            .await
            .unwrap();
        assert_eq!(b_uri_after.as_deref(), Some("/home/bob/library/vol1.epub"));
        assert_eq!(b_prog_after, "{\"cfi\":\"epubcfi(/6/8)\",\"pct\":0.75}");
    }

    #[tokio::test]
    async fn load_config_handles_legacy_extra_fields_and_unknown_transport() {
        let sync_dir = tempdir().unwrap();
        let dev = TestDevice::new(sync_dir.path()).await;

        let legacy_local = serde_json::json!({
            "enabled": true,
            "transportKind": "local_folder",
            "profileId": "custom-prof",
            "localFolderPath": "/tmp/legacy-sync",
            "legacyExtraField": "ignored",
            "legacyFlag": false,
            "autoSyncIntervalMinutes": 30
        })
        .to_string();
        dev.db
            .write_internal(DbPriority::High, move |conn| {
                conn.execute(
                    "INSERT INTO settings (key, value, updated_at, updated_by_device_id)
                     VALUES (?1, ?2, 1000, 'test')
                     ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                    params![SETTINGS_SYNC_CONFIG, legacy_local],
                )?;
                Ok(())
            })
            .await
            .unwrap();

        let (cfg, _) = dev.ctrl.load_config().await.unwrap();
        assert!(cfg.enabled);
        assert_eq!(cfg.transport_kind, SyncTransportKind::LocalFolder);
        assert_eq!(cfg.profile_id, "custom-prof");
        assert_eq!(cfg.local_folder_path, "/tmp/legacy-sync");
        assert_eq!(cfg.auto_sync_interval_minutes, 30);

        let legacy_removed = serde_json::json!({
            "enabled": true,
            "transportKind": "removed_legacy_transport",
            "profileId": "default",
            "localFolderPath": ""
        })
        .to_string();
        dev.db
            .write_internal(DbPriority::High, move |conn| {
                conn.execute(
                    "UPDATE settings SET value = ?2 WHERE key = ?1",
                    params![SETTINGS_SYNC_CONFIG, legacy_removed],
                )?;
                Ok(())
            })
            .await
            .unwrap();

        let (fallback, _) = dev.ctrl.load_config().await.unwrap();
        assert!(!fallback.enabled);
        assert_eq!(fallback.transport_kind, SyncTransportKind::Disabled);
    }

    #[tokio::test]
    async fn two_device_sync_converges_over_google_drive_and_respects_sync_covers() {
        let server = super::super::google_drive::test_support::FakeDriveServer::start().await;
        let future_exp = Utc::now().timestamp_millis() + 3_600_000;

        let dir_a = tempdir().unwrap();
        let db_a = DbHandle::open(dir_a.path().join("kyaru.db")).unwrap();
        let covers_a = CoverStore::new(dir_a.path().join("covers")).unwrap();
        let tel_a = TelemetryRuntime::new(db_a.clone());
        let ctrl_a = SyncController::new(dir_a.path().to_path_buf(), db_a.clone(), covers_a.clone(), tel_a)
            .with_google_drive_endpoints(server.endpoints.clone());
        server
            .seed_auth_file(&ctrl_a.google_drive_auth_path(), future_exp)
            .await;

        let dir_b = tempdir().unwrap();
        let db_b = DbHandle::open(dir_b.path().join("kyaru.db")).unwrap();
        let covers_b = CoverStore::new(dir_b.path().join("covers")).unwrap();
        let tel_b = TelemetryRuntime::new(db_b.clone());
        let ctrl_b = SyncController::new(dir_b.path().to_path_buf(), db_b.clone(), covers_b.clone(), tel_b)
            .with_google_drive_endpoints(server.endpoints.clone());
        server
            .seed_auth_file(&ctrl_b.google_drive_auth_path(), future_exp)
            .await;

        // Disconnected status returns Unconfigured when Drive auth file is absent.
        let dir_unauth = tempdir().unwrap();
        let db_u = DbHandle::open(dir_unauth.path().join("kyaru.db")).unwrap();
        let covers_u = CoverStore::new(dir_unauth.path().join("covers")).unwrap();
        let tel_u = TelemetryRuntime::new(db_u.clone());
        let ctrl_u = SyncController::new(dir_unauth.path().to_path_buf(), db_u, covers_u, tel_u)
            .with_google_drive_endpoints(server.endpoints.clone());
        let st_u = ctrl_u
            .update_config(SyncConfigUpdate {
                enabled: true,
                transport_kind: SyncTransportKind::GoogleDrive,
                profile_id: "default".into(),
                local_folder_path: String::new(),
                sync_covers: true,
                auto_sync_interval_minutes: 0,
                sync_media_servers: false,
                sync_jimaku: false,
            })
            .await
            .unwrap();
        assert_eq!(st_u.state, SyncLifecycleState::Unconfigured);
        assert!(!st_u.google_drive.connected);

        // Device A pushes work + cover with sync_covers = false (no cover blob uploaded).
        ctrl_a
            .update_config(SyncConfigUpdate {
                enabled: true,
                transport_kind: SyncTransportKind::GoogleDrive,
                profile_id: "gdrive-prof".into(),
                local_folder_path: String::new(),
                sync_covers: false,
                auto_sync_interval_minutes: 0,
                sync_media_servers: false,
                sync_jimaku: false,
            })
            .await
            .unwrap();
        ctrl_b
            .update_config(SyncConfigUpdate {
                enabled: true,
                transport_kind: SyncTransportKind::GoogleDrive,
                profile_id: "gdrive-prof".into(),
                local_folder_path: String::new(),
                sync_covers: false,
                auto_sync_interval_minutes: 0,
                sync_media_servers: false,
                sync_jimaku: false,
            })
            .await
            .unwrap();

        let cover_sha = covers_a.store_bytes(&make_png([42, 120, 200, 255])).unwrap();
        let dev_a_wrap = TestDevice {
            _dir: dir_a,
            app_data_dir: ctrl_a.app_data_dir().to_path_buf(),
            db: db_a.clone(),
            covers: covers_a.clone(),
            ctrl: ctrl_a.clone(),
        };
        create_sample_work_with_event(
            &dev_a_wrap,
            "DriveSyncedBook",
            "",
            Some(cover_sha.clone()),
            "ドライブ同期テスト",
        )
        .await;

        let run1 = ctrl_a.run_sync().await.unwrap();
        assert_eq!(run1.pushed_generation, Some(1));
        assert!(
            server
                .list_file_names()
                .await
                .iter()
                .all(|n| !n.starts_with("kyaru-blob-")),
            "cover blobs must not upload when sync_covers = false"
        );

        let pull1 = ctrl_b.run_sync().await.unwrap();
        assert_eq!(pull1.pushed_generation, None);
        assert_eq!(pull1.pulled_chunks, 1);
        assert!(pull1.local_changed);
        assert_eq!(pull1.pulled_works, 1);
        assert_eq!(pull1.pulled_sessions, 1);
        assert!(covers_b.list_all_covers().unwrap().is_empty());

        let has_work_b: bool = db_b
            .read(|c| {
                Ok(c.query_row(
                    "SELECT EXISTS(SELECT 1 FROM works WHERE title = 'DriveSyncedBook')",
                    [],
                    |r| r.get(0),
                )?)
            })
            .await
            .unwrap();
        assert!(has_work_b);

        // Enable sync_covers = true on both devices, trigger a change, and verify cover transfers.
        ctrl_a
            .update_config(SyncConfigUpdate {
                enabled: true,
                transport_kind: SyncTransportKind::GoogleDrive,
                profile_id: "gdrive-prof".into(),
                local_folder_path: String::new(),
                sync_covers: true,
                auto_sync_interval_minutes: 0,
                sync_media_servers: false,
                sync_jimaku: false,
            })
            .await
            .unwrap();
        ctrl_b
            .update_config(SyncConfigUpdate {
                enabled: true,
                transport_kind: SyncTransportKind::GoogleDrive,
                profile_id: "gdrive-prof".into(),
                local_folder_path: String::new(),
                sync_covers: true,
                auto_sync_interval_minutes: 0,
                sync_media_servers: false,
                sync_jimaku: false,
            })
            .await
            .unwrap();

        create_sample_work_with_event(
            &dev_a_wrap,
            "DriveSyncedBook2",
            "",
            None,
            "カバー同期確認",
        )
        .await;
        let run2 = ctrl_a.run_sync().await.unwrap();
        assert_eq!(run2.pushed_generation, Some(2));
        assert!(server
            .list_file_names()
            .await
            .iter()
            .any(|n| n == &format!("kyaru-blob-{cover_sha}")));

        ctrl_b.run_sync().await.unwrap();
        let covers_after = covers_b.list_all_covers().unwrap();
        assert!(covers_after.iter().any(|(sha, _, _)| sha == &cover_sha));
    }

    #[tokio::test]
    async fn syncs_all_portable_preferences_across_two_devices() {
        let sync_dir = tempdir().unwrap();
        let dev_a = TestDevice::new(sync_dir.path()).await;
        let dev_b = TestDevice::new(sync_dir.path()).await;

        let portable_settings: &[(&str, &str)] = &[
            ("epub_strip_publisher_tags", "false"),
            ("epub_custom_strip_patterns", "[\"【限定版】\"]"),
            (
                "library_ui_prefs",
                r#"{"viewMode":"list","gridZoom":125,"includeArchived":true,"groupByCategory":false,"sortConfig":null}"#,
            ),
            ("goal_custom_meta_v1", r#"{"g-1":{"notes":"JLPT N1"}}"#),
            ("watch_mining.audio_pad_start_ms", "250"),
            ("watch_mining.audio_pad_end_ms", "300"),
            ("watch_mining.audio_format", "opus"),
            ("watch_mining.screenshot_mode", "animated_avif"),
            ("watch_mining.animated_avif_fps", "12"),
            ("watch_mining.animated_avif_max_width", "640"),
            ("watch_mining.animated_avif_max_duration_sec", "6"),
            ("watch_mining.picture_field", "Picture"),
            ("watch_mining.sentence_audio_field", "SentenceAudio"),
            ("watch_mining.sentence_field", "Sentence"),
            ("watch_mining.update_last_card_overwrite", "true"),
            (
                "ui_portable_prefs_v1",
                r#"{"bookshelfPrefs":{"zoom":115},"themeMode":"dark"}"#,
            ),
        ];

        dev_a
            .db
            .write(DbPriority::High, move |conn| {
                for (k, v) in portable_settings {
                    conn.execute(
                        "INSERT INTO settings (key, value, updated_at, updated_by_device_id)
                         VALUES (?1, ?2, 5000, 'dev-a')
                         ON CONFLICT(key) DO UPDATE SET
                           value = excluded.value,
                           updated_at = excluded.updated_at,
                           updated_by_device_id = excluded.updated_by_device_id",
                        params![k, v],
                    )?;
                }
                Ok(())
            })
            .await
            .unwrap();

        let push = dev_a.ctrl.run_sync().await.unwrap();
        assert_eq!(push.pushed_generation, Some(1));
        assert!(!push.local_changed);

        let pull = dev_b.ctrl.run_sync().await.unwrap();
        assert!(pull.local_changed);
        assert_eq!(pull.pulled_works, 0);
        assert_eq!(pull.pulled_sessions, 0);

        let b_map: HashMap<String, String> = dev_b
            .db
            .read(|conn| {
                let mut stmt = conn.prepare("SELECT key, value FROM settings")?;
                let rows = stmt.query_map([], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
                })?;
                let mut out = HashMap::new();
                for r in rows {
                    let (k, v) = r?;
                    out.insert(k, v);
                }
                Ok(out)
            })
            .await
            .unwrap();

        for (k, expected) in portable_settings {
            assert_eq!(
                b_map.get(*k).map(String::as_str),
                Some(*expected),
                "portable setting '{k}' did not sync"
            );
        }
    }

    #[tokio::test]
    async fn media_servers_and_jimaku_are_opt_in_only_and_never_clobber_local_when_disabled() {
        let sync_dir = tempdir().unwrap();
        let dev_a = TestDevice::new(sync_dir.path()).await;
        let dev_b = TestDevice::new(sync_dir.path()).await;

        let a_media = r#"[{"uid":"srv-a","name":"Home Jellyfin","token":"secret-a"}]"#;
        let a_jimaku = r#"{"apiKey":"jmk_secret_a"}"#;
        let b_media = r#"[{"uid":"srv-b","name":"Local Plex","token":"secret-b"}]"#;
        let b_jimaku = r#"{"apiKey":"jmk_secret_b"}"#;

        dev_a
            .db
            .write(DbPriority::High, move |conn| {
                conn.execute(
                    "INSERT INTO settings (key, value, updated_at, updated_by_device_id)
                     VALUES ('media_servers_config_v1', ?1, 2000, 'dev-a'),
                            ('jimaku_config_v1', ?2, 2000, 'dev-a')",
                    params![a_media, a_jimaku],
                )?;
                Ok(())
            })
            .await
            .unwrap();

        dev_b
            .db
            .write(DbPriority::High, move |conn| {
                conn.execute(
                    "INSERT INTO settings (key, value, updated_at, updated_by_device_id)
                     VALUES ('media_servers_config_v1', ?1, 1000, 'dev-b'),
                            ('jimaku_config_v1', ?2, 1000, 'dev-b')",
                    params![b_media, b_jimaku],
                )?;
                Ok(())
            })
            .await
            .unwrap();

        // 1. Default (both opt-ins false): neither key is exported or overwritten on B.
        dev_a.ctrl.run_sync().await.unwrap();
        dev_b.ctrl.run_sync().await.unwrap();

        let (b_media_after_off, b_jimaku_after_off): (String, String) = dev_b
            .db
            .read(|conn| {
                let m: String = conn.query_row(
                    "SELECT value FROM settings WHERE key = 'media_servers_config_v1'",
                    [],
                    |r| r.get(0),
                )?;
                let j: String = conn.query_row(
                    "SELECT value FROM settings WHERE key = 'jimaku_config_v1'",
                    [],
                    |r| r.get(0),
                )?;
                Ok((m, j))
            })
            .await
            .unwrap();
        assert_eq!(b_media_after_off, b_media);
        assert_eq!(b_jimaku_after_off, b_jimaku);

        // 2. Device A opts in and pushes, while Device B remains opted out:
        //    B must NOT push (preserving remote opt-in credentials!), must report !local_changed,
        //    and B's local credentials must stay untouched.
        dev_a
            .ctrl
            .update_config(SyncConfigUpdate {
                enabled: true,
                transport_kind: SyncTransportKind::LocalFolder,
                profile_id: "default".into(),
                local_folder_path: sync_dir.path().to_string_lossy().to_string(),
                sync_covers: true,
                auto_sync_interval_minutes: 0,
                sync_media_servers: true,
                sync_jimaku: true,
            })
            .await
            .unwrap();
        let push_a_opt_in = dev_a.ctrl.run_sync().await.unwrap();
        assert!(push_a_opt_in.pushed_generation.is_some());

        let pull_b_off = dev_b.ctrl.run_sync().await.unwrap();
        assert_eq!(pull_b_off.pushed_generation, None);
        assert!(!pull_b_off.local_changed);

        let (b_media_still_local, b_jimaku_still_local): (String, String) = dev_b
            .db
            .read(|conn| {
                let m: String = conn.query_row(
                    "SELECT value FROM settings WHERE key = 'media_servers_config_v1'",
                    [],
                    |r| r.get(0),
                )?;
                let j: String = conn.query_row(
                    "SELECT value FROM settings WHERE key = 'jimaku_config_v1'",
                    [],
                    |r| r.get(0),
                )?;
                Ok((m, j))
            })
            .await
            .unwrap();
        assert_eq!(b_media_still_local, b_media);
        assert_eq!(b_jimaku_still_local, b_jimaku);

        // 3. Opt in on B WITHOUT A re-publishing: B pulls A's preserved remote credentials cleanly!
        dev_b
            .ctrl
            .update_config(SyncConfigUpdate {
                enabled: true,
                transport_kind: SyncTransportKind::LocalFolder,
                profile_id: "default".into(),
                local_folder_path: sync_dir.path().to_string_lossy().to_string(),
                sync_covers: true,
                auto_sync_interval_minutes: 0,
                sync_media_servers: true,
                sync_jimaku: true,
            })
            .await
            .unwrap();
        let pull_opt_in = dev_b.ctrl.run_sync().await.unwrap();
        assert!(pull_opt_in.local_changed);

        let (b_media_synced, b_jimaku_synced): (String, String) = dev_b
            .db
            .read(|conn| {
                let m: String = conn.query_row(
                    "SELECT value FROM settings WHERE key = 'media_servers_config_v1'",
                    [],
                    |r| r.get(0),
                )?;
                let j: String = conn.query_row(
                    "SELECT value FROM settings WHERE key = 'jimaku_config_v1'",
                    [],
                    |r| r.get(0),
                )?;
                Ok((m, j))
            })
            .await
            .unwrap();
        assert_eq!(b_media_synced, a_media);
        assert_eq!(b_jimaku_synced, a_jimaku);

        // 4. Subsequent write_internal edit to Jimaku on clean opted-in Device A marks dirty via mark_dirty_if_opt_in and syncs to B.
        assert!(!dev_a.db.is_sync_dirty());
        let a_jimaku_v2 = r#"{"apiKey":"jmk_secret_a_v2"}"#;
        dev_a
            .db
            .write_internal(DbPriority::High, move |conn| {
                conn.execute(
                    "UPDATE settings SET value = ?1, updated_at = 9500 WHERE key = 'jimaku_config_v1'",
                    params![a_jimaku_v2],
                )?;
                Ok(())
            })
            .await
            .unwrap();
        dev_a.ctrl.mark_dirty_if_opt_in(false, true).await;
        assert!(dev_a.db.is_sync_dirty());

        let push_a_v2 = dev_a.ctrl.run_sync().await.unwrap();
        assert!(push_a_v2.pushed_generation.is_some());
        let pull_b_v2 = dev_b.ctrl.run_sync().await.unwrap();
        assert!(pull_b_v2.local_changed);
        let b_jimaku_v2: String = dev_b
            .db
            .read(|conn| {
                Ok(conn.query_row(
                    "SELECT value FROM settings WHERE key = 'jimaku_config_v1'",
                    [],
                    |r| r.get(0),
                )?)
            })
            .await
            .unwrap();
        assert_eq!(b_jimaku_v2, a_jimaku_v2);
    }

    #[tokio::test]
    async fn run_sync_rebuilds_rollups_synchronously_and_reports_pulled_counts() {
        let sync_dir = tempdir().unwrap();
        let dev_a = TestDevice::new(sync_dir.path()).await;
        let dev_b = TestDevice::new(sync_dir.path()).await;

        // Log a historical day session (strictly < today) on Device A so daily_rollups must materialize it.
        let work_uid = create_sample_work_with_event(
            &dev_a,
            "HistoricalRollupBook",
            "",
            None,
            "昨日の読書記録",
        )
        .await;
        dev_a
            .db
            .write(DbPriority::High, move |conn| {
                let work_id: i64 = conn.query_row(
                    "SELECT id FROM works WHERE uid = ?1",
                    params![work_uid],
                    |r| r.get(0),
                )?;
                conn.execute(
                    "INSERT INTO sessions (
                        uid, work_id, work_uid, source, source_external_id, category,
                        started_at_ms, ended_at_ms, anchor_date, date_precision,
                        active_reading_seconds, lookup_seconds, raw_seconds, media_duration_seconds,
                        characters_read, pages_read, lines_count, lookups_count, cards_mined,
                        notes, is_event_backed, updated_at, updated_by_device_id
                     ) VALUES (
                        'hist-sess-1', ?1, ?2, 'manual', '', 'Reading',
                        NULL, NULL, '2025-01-15', 'day',
                        1800.0, 0.0, 1800.0, 0.0,
                        12000, 0, 0, 0, 0,
                        '', 0, 5000, 'dev-a'
                     )",
                    params![work_id, work_uid],
                )?;
                Ok(())
            })
            .await
            .unwrap();

        let push = dev_a.ctrl.run_sync().await.unwrap();
        assert_eq!(push.pushed_generation, Some(1));
        assert!(!push.local_changed);
        assert_eq!(push.pulled_works, 0);
        assert_eq!(push.pulled_sessions, 0);

        let pull = dev_b.ctrl.run_sync().await.unwrap();
        assert!(pull.local_changed);
        assert_eq!(pull.pulled_works, 1);
        assert_eq!(pull.pulled_sessions, 2);

        // Immediately upon run_sync returning (no sleep!), daily_rollups for 2025-01-15 must already be populated.
        let rollup_chars: i64 = dev_b
            .db
            .read(|conn| {
                Ok(conn.query_row(
                    "SELECT reading_prose_chars FROM daily_rollups WHERE logical_date = '2025-01-15'",
                    [],
                    |r| r.get(0),
                )?)
            })
            .await
            .unwrap();
        assert_eq!(rollup_chars, 12000);
    }

    #[tokio::test]
    async fn google_drive_oauth_completion_auto_enables_google_drive_sync() {
        let server = crate::sync::google_drive::test_support::FakeDriveServer::start().await;
        let dir = tempdir().unwrap();
        let db = DbHandle::open(dir.path().join("kyaru.db")).unwrap();
        let covers = CoverStore::new(dir.path().join("covers")).unwrap();
        let tel = TelemetryRuntime::new(db.clone());
        let ctrl = SyncController::new(dir.path().to_path_buf(), db, covers, tel)
            .with_google_drive_endpoints(server.endpoints.clone());

        ctrl.update_google_drive_oauth_config(GoogleDriveOAuthConfigUpdate {
            client_id: "123456789012-android.apps.googleusercontent.com".into(),
            client_secret: Some("secret".into()),
        })
        .await
        .unwrap();

        let before = ctrl.get_status().await.unwrap();
        assert!(!before.config.enabled);
        assert_eq!(before.config.transport_kind, SyncTransportKind::Disabled);
        assert_eq!(
            before.google_drive.oauth_project_id.as_deref(),
            Some("123456789012")
        );

        let started = ctrl.start_google_drive_auth(false).await.unwrap();
        let parsed = url::Url::parse(&started.auth_url).unwrap();
        let state = parsed
            .query_pairs()
            .find(|(k, _)| k == "state")
            .unwrap()
            .1
            .to_string();

        let cb_client = reqwest::Client::builder().no_proxy().build().unwrap();
        let resp = cb_client
            .get(format!("{}?code=auth-ok&state={state}", started.redirect_uri))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), reqwest::StatusCode::OK);

        let after = ctrl.get_status().await.unwrap();
        assert!(after.google_drive.connected);
        assert!(after.config.enabled);
        assert_eq!(after.config.transport_kind, SyncTransportKind::GoogleDrive);
        assert_ne!(after.state, SyncLifecycleState::Unconfigured);
    }
}

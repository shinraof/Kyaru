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
use crate::db::models::MediaCategory;
use crate::db::schema::CURRENT_SCHEMA_VERSION;
use crate::db::{DbError, DbHandle, DbPriority};
use crate::media_assets::{
    compute_file_sha256_sync, is_remote_stream_uri, parse_managed_uri, parse_unit_progress,
    MangaReaderProgress, MediaAssetStore, MANAGED_URI_PREFIX, MAX_MANAGED_UPLOAD_BYTES,
};
use crate::telemetry::rollups::rebuild_stale_rollups;
use crate::telemetry::runtime::TelemetryRuntime;

use super::google_drive::{
    self, GoogleDriveAuthRuntime, GoogleDriveAuthStartResult, GoogleDriveAuthStatus,
    GoogleDriveEndpoints, GoogleDriveOAuthConfigUpdate, GoogleDriveTransport,
};
use super::local_folder::LocalFolderTransport;
use super::merge::{
    recompute_media_blobs, remap_event_payload, three_way_merge_with_options, EntityUidRemap,
    MergeOutcome,
};
use super::snapshot::{
    allowed_sync_setting_keys, build_incremental_event_chunks, build_synced_media_catalog,
    capture_aggregate_snapshot_conn_with_options, compress_json_gzip, decompress_json_gzip,
    load_local_events_conn, load_synced_media_catalog_conn,
    materialize_snapshot_to_db_conn_with_options, save_synced_media_catalog_conn,
    AggregateSnapshot, EventChunkPayload, MediaBlobMeta, SyncManifest, SyncMediaBlobKind,
    SyncSettingsOptions, SyncedUnitMediaEntry, SYNC_PROTOCOL_VERSION,
};
use super::transport::{
    ProgressCallback, RemoteFileMeta, SyncError, SyncNamespace, SyncProviderKind,
    SyncTransferProgress, SyncTransport,
};

pub use super::transport::SyncTransportKind;

const SETTINGS_SYNC_CONFIG: &str = "__sync_config";
const SETTINGS_SYNC_COMMIT_MARKER: &str = "__sync_apply_commit_marker";
const MAX_CAS_RETRIES: usize = 3;
const MANIFEST_KEY: &str = "manifest.json";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SyncMediaPolicy {
    ProgressOnly,
    #[default]
    AutoNovelsOndemandManga,
    AutoAll,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredSyncConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub transport_kind: SyncProviderKind,
    #[serde(default = "default_profile_id")]
    pub profile_id: String,
    #[serde(default)]
    pub local_folder_path: String,
    #[serde(default = "default_true")]
    pub sync_covers: bool,
    #[serde(default)]
    pub sync_media_policy: SyncMediaPolicy,
    #[serde(default = "default_true")]
    pub sync_preferences: bool,
    #[serde(default)]
    pub sync_media_servers: bool,
    #[serde(default)]
    pub sync_jimaku: bool,
    #[serde(default = "default_auto_sync_interval")]
    pub auto_sync_interval_minutes: u32,
}

impl StoredSyncConfig {
    fn settings_options(&self) -> SyncSettingsOptions {
        SyncSettingsOptions {
            sync_preferences: self.sync_preferences,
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

fn default_auto_sync_interval() -> u32 {
    15
}

impl Default for StoredSyncConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            transport_kind: SyncProviderKind::Disabled,
            profile_id: default_profile_id(),
            local_folder_path: String::new(),
            sync_covers: true,
            sync_media_policy: SyncMediaPolicy::AutoNovelsOndemandManga,
            sync_preferences: true,
            sync_media_servers: false,
            sync_jimaku: false,
            auto_sync_interval_minutes: default_auto_sync_interval(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncConfig {
    pub enabled: bool,
    pub transport_kind: SyncProviderKind,
    pub profile_id: String,
    pub local_folder_path: String,
    pub sync_covers: bool,
    #[serde(default)]
    pub sync_media_policy: SyncMediaPolicy,
    #[serde(default = "default_true")]
    pub sync_preferences: bool,
    #[serde(default)]
    pub sync_media_servers: bool,
    #[serde(default)]
    pub sync_jimaku: bool,
    #[serde(default = "default_auto_sync_interval")]
    pub auto_sync_interval_minutes: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncConfigUpdate {
    pub enabled: bool,
    pub transport_kind: SyncProviderKind,
    #[serde(default = "default_profile_id")]
    pub profile_id: String,
    #[serde(default)]
    pub local_folder_path: String,
    #[serde(default = "default_true")]
    pub sync_covers: bool,
    #[serde(default)]
    pub sync_media_policy: SyncMediaPolicy,
    #[serde(default = "default_true")]
    pub sync_preferences: bool,
    #[serde(default)]
    pub sync_media_servers: bool,
    #[serde(default)]
    pub sync_jimaku: bool,
    #[serde(default = "default_auto_sync_interval")]
    pub auto_sync_interval_minutes: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SyncLifecycleState {
    Unconfigured,
    Clean,
    Dirty,
    Syncing,
    IncompatibleRemote,
    Error,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncStatus {
    pub config: SyncConfig,
    pub state: SyncLifecycleState,
    pub dirty: bool,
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
    #[serde(default)]
    pub auto_merged_duplicates: usize,
    #[serde(default)]
    pub uploaded_media_blobs: usize,
    #[serde(default)]
    pub downloaded_media_blobs: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadSyncedMediaResult {
    pub unit_uid: String,
    pub media_asset_uri: String,
    pub media_asset_sha256: String,
    pub mokuro_asset_uri: Option<String>,
    pub bytes_downloaded: u64,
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
    media_assets: MediaAssetStore,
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
        sync_media_policy: update.sync_media_policy,
        sync_preferences: update.sync_preferences,
        sync_media_servers: update.sync_media_servers,
        sync_jimaku: update.sync_jimaku,
        auto_sync_interval_minutes: update.auto_sync_interval_minutes,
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

fn snapshot_key(snapshot_id: &str) -> String {
    format!("snapshot-{snapshot_id}.json.gz")
}

fn event_chunk_key(sha256: &str) -> String {
    format!("{sha256}.json.gz")
}

fn local_chunk_cache_filename(sha256: &str) -> String {
    format!("kyaru-events-{sha256}.json.gz")
}

fn media_blob_key(sha256: &str, ext: &str) -> String {
    format!("{sha256}.{ext}")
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

fn classify_syncable_primary_media(
    category: MediaCategory,
    path: &Path,
) -> Option<(SyncMediaBlobKind, &'static str)> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.trim().to_ascii_lowercase())?;
    match ext.as_str() {
        "epub" => Some((SyncMediaBlobKind::Epub, "epub")),
        "cbz" if category == MediaCategory::Reading => Some((SyncMediaBlobKind::MangaArchive, "cbz")),
        "zip" if category == MediaCategory::Reading => Some((SyncMediaBlobKind::MangaArchive, "zip")),
        _ => None,
    }
}

fn resolve_local_uri_path(uri: &str, media_assets: &MediaAssetStore) -> Option<PathBuf> {
    let trimmed = uri.trim();
    if trimmed.is_empty() || is_remote_stream_uri(trimmed) || trimmed.starts_with("local:///") {
        return None;
    }
    if trimmed.starts_with(MANAGED_URI_PREFIX) {
        return media_assets.resolve_managed_path(trimmed).ok();
    }
    Some(PathBuf::from(trimmed))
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
    let canonical =
        std::fs::canonicalize(app_data_dir).unwrap_or_else(|_| app_data_dir.to_path_buf());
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

struct LocalUnitMediaRow {
    unit_uid: String,
    work_uid: String,
    category: MediaCategory,
    media_asset_uri: Option<String>,
    media_asset_sha256: Option<String>,
    reader_progress_json: String,
}

type UploadSourceMap = HashMap<String, (PathBuf, MediaBlobMeta)>;

impl SyncController {
    pub fn new(
        app_data_dir: PathBuf,
        db: DbHandle,
        covers: CoverStore,
        telemetry: TelemetryRuntime,
    ) -> Self {
        let media_assets = MediaAssetStore::new(app_data_dir.join("media"))
            .expect("initialize sync MediaAssetStore");
        let coord = shared_sync_coord(&app_data_dir);
        Self {
            app_data_dir,
            db,
            covers,
            media_assets,
            telemetry,
            coord,
            gdrive_endpoints: None,
        }
    }

    pub fn with_media_assets(mut self, media_assets: MediaAssetStore) -> Self {
        self.media_assets = media_assets;
        self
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

    fn emit_media_download_progress(&self, progress: &SyncTransferProgress) {
        if let Some(app) = self.app_handle() {
            use tauri::Emitter;
            let _ = app.emit("kyaru://media-download-progress", progress);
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
        self.google_drive_transport_for_profile("default")
    }

    pub fn google_drive_transport_for_profile(
        &self,
        profile_id: &str,
    ) -> Result<GoogleDriveTransport, SyncError> {
        GoogleDriveTransport::from_auth_path_for_profile(
            self.google_drive_auth_path(),
            self.google_drive_endpoints(),
            profile_id,
        )
    }

    fn build_transport(&self, cfg: &StoredSyncConfig) -> Result<Box<dyn SyncTransport>, SyncError> {
        match cfg.transport_kind {
            SyncProviderKind::Disabled => Err(SyncError::Validation(
                "Multi-device sync transport is currently disabled".into(),
            )),
            SyncProviderKind::LocalFolder => Ok(Box::new(LocalFolderTransport::new(
                &cfg.local_folder_path,
                &cfg.profile_id,
            )?)),
            SyncProviderKind::GoogleDrive => {
                Ok(Box::new(self.google_drive_transport_for_profile(&cfg.profile_id)?))
            }
        }
    }

    fn base_snapshot_path(&self) -> PathBuf {
        self.sync_dir().join("base_snapshot.json.gz")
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

    pub async fn clear_local_sync_state_after_restore(&self) {
        let _guard = self.coord.lock.lock().await;
        self.clear_local_sync_files_locked();
        self.coord.auto_notify.notify_one();
    }

    fn clear_local_sync_files_locked(&self) {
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
            let _ =
                tokio::task::spawn_blocking(move || covers.prune_unreferenced(&referenced)).await;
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
        let dirty = self.db.is_sync_dirty();
        let google_drive = {
            let rt = self.coord.gdrive_auth_runtime.lock().await;
            google_drive::build_auth_status(&self.google_drive_auth_path(), &rt)
        };

        let unconfigured = !cfg.enabled
            || cfg.transport_kind == SyncProviderKind::Disabled
            || (cfg.transport_kind == SyncProviderKind::GoogleDrive && !google_drive.connected);

        let state = if unconfigured {
            SyncLifecycleState::Unconfigured
        } else if meta.incompatible_remote {
            SyncLifecycleState::IncompatibleRemote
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
                sync_media_policy: cfg.sync_media_policy,
                sync_preferences: cfg.sync_preferences,
                sync_media_servers: cfg.sync_media_servers,
                sync_jimaku: cfg.sync_jimaku,
                auto_sync_interval_minutes: cfg.auto_sync_interval_minutes,
            },
            state,
            dirty,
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
        if cfg.transport_kind == SyncProviderKind::Disabled || !cfg.enabled {
            cfg.transport_kind = SyncProviderKind::GoogleDrive;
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
            && normalized.transport_kind == SyncProviderKind::LocalFolder
            && normalized.local_folder_path.is_empty()
        {
            return Err(SyncError::Validation(
                "Local folder path is required for folder sync".into(),
            ));
        }

        let opt_in_changed = prev_cfg.sync_preferences != normalized.sync_preferences
            || prev_cfg.sync_media_servers != normalized.sync_media_servers
            || prev_cfg.sync_jimaku != normalized.sync_jimaku
            || prev_cfg.sync_media_policy != normalized.sync_media_policy;
        let opt_in_enabled = (!prev_cfg.sync_preferences && normalized.sync_preferences)
            || (!prev_cfg.sync_media_servers && normalized.sync_media_servers)
            || (!prev_cfg.sync_jimaku && normalized.sync_jimaku)
            || (prev_cfg.sync_media_policy != normalized.sync_media_policy
                && normalized.sync_media_policy != SyncMediaPolicy::ProgressOnly);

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
        let files: Vec<RemoteFileMeta> = transport.list_objects(SyncNamespace::State).await?;
        let manifest_opt = transport
            .get_bytes(SyncNamespace::State, MANIFEST_KEY)
            .await?;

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

    async fn enrich_snapshot_with_local_media(
        &self,
        snapshot: &mut AggregateSnapshot,
        policy: SyncMediaPolicy,
    ) -> Result<UploadSourceMap, SyncError> {
        if policy == SyncMediaPolicy::ProgressOnly {
            return Ok(HashMap::new());
        }
        let rows: Vec<LocalUnitMediaRow> = self
            .db
            .read(|conn| {
                let mut stmt = conn.prepare(
                    "SELECT u.uid, u.work_uid, w.category, u.media_asset_uri, u.media_asset_sha256, u.reader_progress_json
                     FROM units u
                     JOIN works w ON w.id = u.work_id",
                )?;
                let mapped = stmt.query_map([], |r| {
                    let cat_s: String = r.get(2)?;
                    let category = MediaCategory::from_db(&cat_s).unwrap_or(MediaCategory::Reading);
                    Ok(LocalUnitMediaRow {
                        unit_uid: r.get(0)?,
                        work_uid: r.get(1)?,
                        category,
                        media_asset_uri: r.get(3)?,
                        media_asset_sha256: r.get(4)?,
                        reader_progress_json: r.get(5)?,
                    })
                })?;
                let mut out = Vec::new();
                for row in mapped {
                    out.push(row?);
                }
                Ok(out)
            })
            .await?;

        let media_assets = self.media_assets.clone();
        struct DiscoveredUnitMedia {
            work_uid: String,
            unit_uid: String,
            primary_meta: MediaBlobMeta,
            primary_path: PathBuf,
            mokuro: Option<(MediaBlobMeta, PathBuf)>,
        }

        let discovered: Vec<DiscoveredUnitMedia> = tokio::task::spawn_blocking(move || {
            let mut out = Vec::new();
            for row in rows {
                let Some(ref raw_uri) = row.media_asset_uri else {
                    continue;
                };
                let Some(primary_path) = resolve_local_uri_path(raw_uri, &media_assets) else {
                    continue;
                };
                if !primary_path.is_file() {
                    continue;
                }
                let Some((kind, ext)) =
                    classify_syncable_primary_media(row.category, &primary_path)
                else {
                    continue;
                };
                let Ok(file_meta) = std::fs::metadata(&primary_path) else {
                    continue;
                };
                let size_bytes = file_meta.len();
                if size_bytes == 0 || size_bytes > MAX_MANAGED_UPLOAD_BYTES as u64 {
                    continue;
                }

                let sha = if let Some((managed_sha, _)) = parse_managed_uri(raw_uri) {
                    managed_sha
                } else if let Some(existing_sha) = row
                    .media_asset_sha256
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| is_valid_sha256_hex(s))
                {
                    existing_sha.to_string()
                } else {
                    match compute_file_sha256_sync(&primary_path) {
                        Ok((computed_sha, _)) => computed_sha,
                        Err(_) => continue,
                    }
                };

                let primary_meta = MediaBlobMeta {
                    sha256: sha,
                    ext: ext.to_string(),
                    size_bytes,
                    kind,
                };

                // Discover optional `.mokuro` sidecar (managed URI, local URI, or sibling `<stem>.mokuro`).
                let mut mokuro = None;
                if kind == SyncMediaBlobKind::MangaArchive {
                    let progress = parse_unit_progress(&row.reader_progress_json);
                    let mokuro_candidate = progress
                        .manga
                        .as_ref()
                        .and_then(|m| m.mokuro_asset_uri.as_deref())
                        .and_then(|u| resolve_local_uri_path(u, &media_assets))
                        .filter(|p| p.is_file())
                        .or_else(|| {
                            if !raw_uri.trim().starts_with(MANAGED_URI_PREFIX) {
                                let sib = primary_path.with_extension("mokuro");
                                if sib.is_file() {
                                    return Some(sib);
                                }
                            }
                            None
                        });
                    if let Some(m_path) = mokuro_candidate {
                        if let Ok(m_meta) = std::fs::metadata(&m_path) {
                            let m_size = m_meta.len();
                            if m_size > 0 && m_size <= MAX_MANAGED_UPLOAD_BYTES as u64 {
                                let m_sha_opt = progress
                                    .manga
                                    .as_ref()
                                    .and_then(|m| m.mokuro_asset_uri.as_deref())
                                    .and_then(parse_managed_uri)
                                    .map(|(s, _)| s)
                                    .or_else(|| {
                                        compute_file_sha256_sync(&m_path).ok().map(|(s, _)| s)
                                    });
                                if let Some(m_sha) = m_sha_opt {
                                    mokuro = Some((
                                        MediaBlobMeta {
                                            sha256: m_sha,
                                            ext: "mokuro".to_string(),
                                            size_bytes: m_size,
                                            kind: SyncMediaBlobKind::MokuroSidecar,
                                        },
                                        m_path,
                                    ));
                                }
                            }
                        }
                    }
                }

                out.push(DiscoveredUnitMedia {
                    work_uid: row.work_uid,
                    unit_uid: row.unit_uid,
                    primary_meta,
                    primary_path,
                    mokuro,
                });
            }
            out
        })
        .await
        .map_err(|e| SyncError::Transport(format!("Media scan task failed: {e}")))?;

        let mut upload_sources: UploadSourceMap = HashMap::new();
        for item in discovered {
            if let Some(work) = snapshot.works.get_mut(&item.work_uid) {
                if let Some(unit) = work.units.get_mut(&item.unit_uid) {
                    unit.media_asset_sha256 = Some(item.primary_meta.sha256.clone());
                    unit.media_asset_ext = Some(item.primary_meta.ext.clone());
                    unit.media_asset_size_bytes = Some(item.primary_meta.size_bytes);
                    let primary_key =
                        media_blob_key(&item.primary_meta.sha256, &item.primary_meta.ext);
                    snapshot
                        .media_blobs
                        .insert(item.primary_meta.sha256.clone(), item.primary_meta.clone());
                    upload_sources
                        .entry(primary_key)
                        .or_insert((item.primary_path, item.primary_meta));

                    if let Some((m_meta, m_path)) = item.mokuro {
                        unit.mokuro_asset_sha256 = Some(m_meta.sha256.clone());
                        unit.mokuro_asset_size_bytes = Some(m_meta.size_bytes);
                        let m_key = media_blob_key(&m_meta.sha256, &m_meta.ext);
                        snapshot
                            .media_blobs
                            .insert(m_meta.sha256.clone(), m_meta.clone());
                        upload_sources.entry(m_key).or_insert((m_path, m_meta));
                    }
                }
            }
        }
        recompute_media_blobs(snapshot);
        Ok(upload_sources)
    }

    async fn upload_missing_media_blobs(
        &self,
        transport: &dyn SyncTransport,
        policy: SyncMediaPolicy,
        merged_snapshot: &AggregateSnapshot,
        upload_sources: &UploadSourceMap,
    ) -> Result<usize, SyncError> {
        if policy == SyncMediaPolicy::ProgressOnly || upload_sources.is_empty() {
            return Ok(0);
        }
        let remote_keys: std::collections::HashSet<String> = transport
            .list_objects(SyncNamespace::Media)
            .await?
            .into_iter()
            .map(|m| m.key)
            .collect();

        let mut uploaded = 0usize;
        let mut sorted_keys: Vec<&String> = upload_sources.keys().collect();
        sorted_keys.sort();
        for key in sorted_keys {
            let (local_path, meta) = &upload_sources[key];
            if !merged_snapshot.media_blobs.contains_key(&meta.sha256) {
                continue;
            }
            if remote_keys.contains(key) {
                continue;
            }
            transport
                .upload_file(SyncNamespace::Media, key, local_path, None)
                .await?;
            uploaded += 1;
        }
        Ok(uploaded)
    }

    async fn reconcile_synced_media_after_apply(
        &self,
        transport: &dyn SyncTransport,
        policy: SyncMediaPolicy,
        merged_snapshot: &AggregateSnapshot,
    ) -> Result<usize, SyncError> {
        let catalog = build_synced_media_catalog(merged_snapshot);
        let catalog_for_save = catalog.clone();
        self.db
            .write_internal(DbPriority::High, move |conn| {
                save_synced_media_catalog_conn(conn, &catalog_for_save)
                    .map_err(|e| DbError::Validation(e.to_string()))
            })
            .await?;

        if catalog.by_unit_uid.is_empty() {
            return Ok(0);
        }

        let local_units: HashMap<String, (Option<String>, String)> = self
            .db
            .read(|conn| {
                let mut stmt =
                    conn.prepare("SELECT uid, media_asset_uri, reader_progress_json FROM units")?;
                let rows = stmt.query_map([], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, Option<String>>(1)?,
                        r.get::<_, String>(2)?,
                    ))
                })?;
                let mut map = HashMap::new();
                for r in rows {
                    let (uid, uri, prog) = r?;
                    map.insert(uid, (uri, prog));
                }
                Ok(map)
            })
            .await?;

        struct PendingUnitMediaBinding {
            unit_uid: String,
            primary: Option<(String, String)>,
            mokuro_uri: Option<String>,
        }

        let mut downloaded = 0usize;
        let mut unit_bindings: Vec<PendingUnitMediaBinding> = Vec::new();

        for (unit_uid, entry) in &catalog.by_unit_uid {
            let Some((existing_uri, existing_prog_json)) = local_units.get(unit_uid) else {
                continue;
            };
            let has_valid_local_primary = existing_uri.as_deref().is_some_and(|u| {
                let trimmed = u.trim();
                if trimmed.is_empty() || trimmed.starts_with("local:///") {
                    false
                } else if is_remote_stream_uri(trimmed) {
                    true
                } else {
                    resolve_local_uri_path(trimmed, &self.media_assets)
                        .is_some_and(|p| p.is_file())
                }
            });

            let existing_prog = parse_unit_progress(existing_prog_json);
            let has_valid_local_mokuro = existing_prog
                .manga
                .as_ref()
                .and_then(|m| m.mokuro_asset_uri.as_deref())
                .is_some_and(|u| {
                    let trimmed = u.trim();
                    if trimmed.is_empty() || trimmed.starts_with("local:///") {
                        false
                    } else if is_remote_stream_uri(trimmed) {
                        true
                    } else {
                        resolve_local_uri_path(trimmed, &self.media_assets)
                            .is_some_and(|p| p.is_file())
                    }
                });

            let primary_key = media_blob_key(&entry.media_asset_sha256, &entry.media_asset_ext);
            let managed_primary_uri = format!("{MANAGED_URI_PREFIX}{primary_key}");
            let managed_primary_path = self
                .media_assets
                .resolve_managed_path(&managed_primary_uri)
                .ok();

            let mut bind_primary: Option<(String, String)> = None;
            let mut primary_now_present = has_valid_local_primary;
            let mut primary_downloaded = false;

            if !has_valid_local_primary {
                if managed_primary_path.as_ref().is_some_and(|p| p.is_file()) {
                    bind_primary = Some((
                        managed_primary_uri.clone(),
                        entry.media_asset_sha256.clone(),
                    ));
                    primary_now_present = true;
                } else {
                    let should_auto_download = match policy {
                        SyncMediaPolicy::ProgressOnly => false,
                        SyncMediaPolicy::AutoNovelsOndemandManga => {
                            entry.kind == SyncMediaBlobKind::Epub
                        }
                        SyncMediaPolicy::AutoAll => true,
                    };
                    if should_auto_download {
                        let tmp = self.media_assets.temp_staging_path(&entry.media_asset_ext);
                        match transport
                            .download_file(
                                SyncNamespace::Media,
                                &primary_key,
                                &tmp,
                                Some(&entry.media_asset_sha256),
                                None,
                            )
                            .await
                        {
                            Ok(bytes) => {
                                let (uri, sha, _, _) = self.media_assets.commit_staged_file(
                                    &primary_key,
                                    &tmp,
                                    &entry.media_asset_sha256,
                                    bytes,
                                )?;
                                downloaded += 1;
                                primary_downloaded = true;
                                primary_now_present = true;
                                bind_primary = Some((uri, sha));
                            }
                            Err(SyncError::CorruptPayload(msg)) => {
                                return Err(SyncError::CorruptPayload(msg));
                            }
                            Err(_) => {
                                let _ = std::fs::remove_file(&tmp);
                            }
                        }
                    }
                }
            }

            let mut bind_mokuro: Option<String> = None;
            if !has_valid_local_mokuro {
                if let Some(ref msha) = entry.mokuro_asset_sha256 {
                    let m_key = media_blob_key(msha, "mokuro");
                    let managed_m_uri = format!("{MANAGED_URI_PREFIX}{m_key}");
                    let managed_m_path = self.media_assets.resolve_managed_path(&managed_m_uri).ok();
                    if managed_m_path.as_ref().is_some_and(|p| p.is_file()) {
                        bind_mokuro = Some(managed_m_uri);
                    } else if primary_downloaded
                        || (policy == SyncMediaPolicy::AutoAll && primary_now_present)
                    {
                        let tmp_m = self.media_assets.temp_staging_path("mokuro");
                        match transport
                            .download_file(
                                SyncNamespace::Media,
                                &m_key,
                                &tmp_m,
                                Some(msha),
                                None,
                            )
                            .await
                        {
                            Ok(bytes) => {
                                let (m_uri, _, _, _) = self
                                    .media_assets
                                    .commit_staged_file(&m_key, &tmp_m, msha, bytes)?;
                                downloaded += 1;
                                bind_mokuro = Some(m_uri);
                            }
                            Err(SyncError::CorruptPayload(msg)) => {
                                return Err(SyncError::CorruptPayload(msg));
                            }
                            Err(_) => {
                                let _ = std::fs::remove_file(&tmp_m);
                            }
                        }
                    }
                }
            }

            if bind_primary.is_some() || bind_mokuro.is_some() {
                unit_bindings.push(PendingUnitMediaBinding {
                    unit_uid: unit_uid.clone(),
                    primary: bind_primary,
                    mokuro_uri: bind_mokuro,
                });
            }
        }

        if !unit_bindings.is_empty() {
            self.db
                .write_internal(DbPriority::High, move |conn| {
                    let tx = conn.transaction()?;
                    for binding in unit_bindings {
                        let unit_uid = binding.unit_uid;
                        if let Some((uri, sha)) = binding.primary {
                            tx.execute(
                                "UPDATE units
                                 SET media_asset_uri = ?1, media_asset_sha256 = ?2
                                 WHERE uid = ?3",
                                params![uri, sha, unit_uid],
                            )?;
                        }
                        if let Some(m_uri) = binding.mokuro_uri {
                            let existing_raw: String = tx
                                .query_row(
                                    "SELECT reader_progress_json FROM units WHERE uid = ?1",
                                    params![unit_uid],
                                    |r| r.get(0),
                                )
                                .unwrap_or_else(|_| "{}".to_string());
                            let mut prog = parse_unit_progress(&existing_raw);
                            if let Some(ref mut manga) = prog.manga {
                                manga.mokuro_asset_uri = Some(m_uri);
                            } else {
                                prog.manga = Some(MangaReaderProgress {
                                    current_page: 0,
                                    total_pages: 0,
                                    page_mode: None,
                                    reading_direction: None,
                                    zoom_mode: None,
                                    first_page_single: None,
                                    mokuro_visible: None,
                                    mokuro_display_mode: None,
                                    mokuro_font_scale: None,
                                    reader_theme: None,
                                    mokuro_asset_uri: Some(m_uri),
                                });
                            }
                            let updated_json =
                                serde_json::to_string(&prog).unwrap_or(existing_raw);
                            tx.execute(
                                "UPDATE units SET reader_progress_json = ?1 WHERE uid = ?2",
                                params![updated_json, unit_uid],
                            )?;
                        }
                    }
                    tx.commit()?;
                    Ok(())
                })
                .await?;
        }

        Ok(downloaded)
    }

    pub async fn download_synced_unit_media(
        &self,
        unit_uid: &str,
    ) -> Result<DownloadSyncedMediaResult, SyncError> {
        let uid = unit_uid.trim();
        if uid.is_empty() {
            return Err(SyncError::Validation("Unit UID cannot be empty".into()));
        }
        let (cfg, _) = self.load_config().await?;
        if !cfg.enabled || cfg.transport_kind == SyncProviderKind::Disabled {
            return Err(SyncError::Validation("Sync is disabled".into()));
        }

        let uid_owned = uid.to_string();
        let entry_opt: Option<SyncedUnitMediaEntry> = self
            .db
            .read(move |conn| {
                let unit_sha: Option<String> = conn
                    .query_row(
                        "SELECT media_asset_sha256 FROM units WHERE uid = ?1",
                        params![uid_owned],
                        |r| r.get(0),
                    )
                    .map_err(|e| match e {
                        rusqlite::Error::QueryReturnedNoRows => {
                            DbError::NotFound(format!("Unit '{uid_owned}' not found"))
                        }
                        other => DbError::Sqlite(other),
                    })?;
                let catalog = load_synced_media_catalog_conn(conn);
                if let Some(entry) = catalog.by_unit_uid.get(&uid_owned) {
                    return Ok(Some(entry.clone()));
                }
                if let Some(sha) = unit_sha {
                    if let Some(blob) = catalog.blobs.get(&sha) {
                        return Ok(Some(SyncedUnitMediaEntry {
                            media_asset_sha256: blob.sha256.clone(),
                            media_asset_ext: blob.ext.clone(),
                            media_asset_size_bytes: blob.size_bytes,
                            kind: blob.kind,
                            mokuro_asset_sha256: None,
                            mokuro_asset_size_bytes: None,
                        }));
                    }
                }
                Ok(None)
            })
            .await?;

        let entry = entry_opt.ok_or_else(|| {
            SyncError::Validation(format!(
                "No synced cloud media file is available for unit '{uid}'"
            ))
        })?;

        let transport = self.build_transport(&cfg)?;
        let mut total_downloaded = 0u64;

        let primary_key = media_blob_key(&entry.media_asset_sha256, &entry.media_asset_ext);
        let primary_uri = format!("{MANAGED_URI_PREFIX}{primary_key}");
        let primary_path = self.media_assets.resolve_managed_path(&primary_uri)?;
        let (bound_primary_uri, bound_primary_sha) = if primary_path.is_file() {
            (primary_uri, entry.media_asset_sha256.clone())
        } else {
            let tmp = self.media_assets.temp_staging_path(&entry.media_asset_ext);
            let ctrl_cb = self.clone();
            let unit_uid_cb = uid.to_string();
            let sha_cb = entry.media_asset_sha256.clone();
            let progress_cb: ProgressCallback = Arc::new(move |transferred, total| {
                ctrl_cb.emit_media_download_progress(&SyncTransferProgress {
                    unit_uid: Some(unit_uid_cb.clone()),
                    sha256: sha_cb.clone(),
                    bytes_transferred: transferred,
                    total_bytes: total,
                });
            });
            let bytes = transport
                .download_file(
                    SyncNamespace::Media,
                    &primary_key,
                    &tmp,
                    Some(&entry.media_asset_sha256),
                    Some(progress_cb),
                )
                .await?;
            total_downloaded += bytes;
            let (uri, sha, _, _) = self.media_assets.commit_staged_file(
                &primary_key,
                &tmp,
                &entry.media_asset_sha256,
                bytes,
            )?;
            (uri, sha)
        };

        let mut bound_mokuro_uri: Option<String> = None;
        if let Some(ref msha) = entry.mokuro_asset_sha256 {
            let m_key = media_blob_key(msha, "mokuro");
            let m_uri = format!("{MANAGED_URI_PREFIX}{m_key}");
            let m_path = self.media_assets.resolve_managed_path(&m_uri)?;
            if m_path.is_file() {
                bound_mokuro_uri = Some(m_uri);
            } else {
                let tmp_m = self.media_assets.temp_staging_path("mokuro");
                let ctrl_cb = self.clone();
                let unit_uid_cb = uid.to_string();
                let sha_cb = msha.clone();
                let progress_cb: ProgressCallback = Arc::new(move |transferred, total| {
                    ctrl_cb.emit_media_download_progress(&SyncTransferProgress {
                        unit_uid: Some(unit_uid_cb.clone()),
                        sha256: sha_cb.clone(),
                        bytes_transferred: transferred,
                        total_bytes: total,
                    });
                });
                let bytes = transport
                    .download_file(
                        SyncNamespace::Media,
                        &m_key,
                        &tmp_m,
                        Some(msha),
                        Some(progress_cb),
                    )
                    .await?;
                total_downloaded += bytes;
                let (committed_m_uri, _, _, _) = self
                    .media_assets
                    .commit_staged_file(&m_key, &tmp_m, msha, bytes)?;
                bound_mokuro_uri = Some(committed_m_uri);
            }
        }

        let uid_db = uid.to_string();
        let primary_uri_db = bound_primary_uri.clone();
        let primary_sha_db = bound_primary_sha.clone();
        let mokuro_uri_db = bound_mokuro_uri.clone();
        self.db
            .write_internal(DbPriority::High, move |conn| {
                let tx = conn.transaction()?;
                tx.execute(
                    "UPDATE units
                     SET media_asset_uri = ?1, media_asset_sha256 = ?2
                     WHERE uid = ?3",
                    params![primary_uri_db, primary_sha_db, uid_db],
                )?;
                if let Some(m_uri) = mokuro_uri_db {
                    let existing_raw: String = tx
                        .query_row(
                            "SELECT reader_progress_json FROM units WHERE uid = ?1",
                            params![uid_db],
                            |r| r.get(0),
                        )
                        .unwrap_or_else(|_| "{}".to_string());
                    let mut prog = parse_unit_progress(&existing_raw);
                    if let Some(ref mut manga) = prog.manga {
                        manga.mokuro_asset_uri = Some(m_uri);
                    } else {
                        prog.manga = Some(MangaReaderProgress {
                            current_page: 0,
                            total_pages: 0,
                            page_mode: None,
                            reading_direction: None,
                            zoom_mode: None,
                            first_page_single: None,
                            mokuro_visible: None,
                            mokuro_display_mode: None,
                            mokuro_font_scale: None,
                            reader_theme: None,
                            mokuro_asset_uri: Some(m_uri),
                        });
                    }
                    let updated_json = serde_json::to_string(&prog).unwrap_or(existing_raw);
                    tx.execute(
                        "UPDATE units SET reader_progress_json = ?1 WHERE uid = ?2",
                        params![updated_json, uid_db],
                    )?;
                }
                tx.commit()?;
                Ok(())
            })
            .await?;

        Ok(DownloadSyncedMediaResult {
            unit_uid: uid.to_string(),
            media_asset_uri: bound_primary_uri,
            media_asset_sha256: bound_primary_sha,
            mokuro_asset_uri: bound_mokuro_uri,
            bytes_downloaded: total_downloaded,
        })
    }

    async fn run_sync_locked(&self) -> Result<SyncRunResult, SyncError> {
        let (cfg, device_id) = self.load_config().await?;
        if !cfg.enabled || cfg.transport_kind == SyncProviderKind::Disabled {
            return Err(SyncError::Validation("Sync is disabled".into()));
        }
        let settings_opts = cfg.settings_options();
        let transport = self.build_transport(&cfg)?;

        for attempt in 0..MAX_CAS_RETRIES {
            let dirty = self.db.is_sync_dirty();
            let (remote_manifest, remote_etag, remote_snapshot) =
                self.fetch_remote_state(&*transport).await?;

            let meta = self.read_runtime_meta();
            if !dirty {
                if let (Some(rem_m), Some(last_sha)) = (&remote_manifest, &meta.last_snapshot_sha256)
                {
                    if rem_m.snapshot_sha256 == *last_sha {
                        let mut clean_meta = meta;
                        clean_meta.last_error = None;
                        clean_meta.incompatible_remote = false;
                        let _ = self.write_runtime_meta(&clean_meta);
                        let status = self.compute_status().await?;
                        return Ok(SyncRunResult {
                            status,
                            pushed_generation: None,
                            pulled_chunks: 0,
                            pushed_chunks: 0,
                            invalidated_dates: Vec::new(),
                            local_changed: false,
                            pulled_works: 0,
                            pulled_sessions: 0,
                            auto_merged_duplicates: 0,
                            uploaded_media_blobs: 0,
                            downloaded_media_blobs: 0,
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
            let (mut local_snapshot, local_events) = self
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

            let upload_sources = self
                .enrich_snapshot_with_local_media(&mut local_snapshot, cfg.sync_media_policy)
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
                    uid_remap: EntityUidRemap::default(),
                    auto_merged_duplicates: 0,
                }
            };

            match self
                .finalize_apply_and_publish(
                    &*transport,
                    &cfg,
                    &device_id,
                    outcome,
                    &local_snapshot,
                    &local_events,
                    &upload_sources,
                    remote_manifest.as_ref(),
                    remote_etag.as_deref(),
                    remote_snapshot.as_ref(),
                    captured_gen,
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

    pub async fn replace_local_from_remote(&self) -> Result<SyncRunResult, SyncError> {
        let _guard = self.coord.lock.lock().await;
        let (cfg, device_id) = self.load_config().await?;
        let settings_opts = cfg.settings_options();
        let transport = self.build_transport(&cfg)?;

        let (remote_manifest, _remote_etag, remote_snapshot) =
            self.fetch_remote_state(&*transport).await?;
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

        let downloaded_media_blobs = self
            .reconcile_synced_media_after_apply(&*transport, cfg.sync_media_policy, &snapshot)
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
            pushed_generation: None,
            pulled_chunks,
            pushed_chunks: 0,
            invalidated_dates,
            local_changed: true,
            pulled_works,
            pulled_sessions,
            auto_merged_duplicates: 0,
            uploaded_media_blobs: 0,
            downloaded_media_blobs,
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

        let remote_manifest_raw = transport
            .get_bytes(SyncNamespace::State, MANIFEST_KEY)
            .await?;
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

        let upload_sources = self
            .enrich_snapshot_with_local_media(&mut local_snapshot, cfg.sync_media_policy)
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
        let uploaded_media_blobs = self
            .upload_missing_media_blobs(
                &*transport,
                cfg.sync_media_policy,
                &local_snapshot,
                &upload_sources,
            )
            .await?;

        let (snap_gz, snap_sha256) = compress_json_gzip(&local_snapshot)?;
        let snapshot_id = Uuid::new_v4().simple().to_string();
        transport
            .put_bytes_cas(SyncNamespace::State, &snapshot_key(&snapshot_id), &snap_gz, None)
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
                SyncNamespace::State,
                MANIFEST_KEY,
                &manifest_bytes,
                prev_etag.as_deref(),
            )
            .await?;

        let catalog = build_synced_media_catalog(&local_snapshot);
        self.db
            .write_internal(DbPriority::High, move |conn| {
                save_synced_media_catalog_conn(conn, &catalog)
                    .map_err(|e| DbError::Validation(e.to_string()))
            })
            .await?;

        self.save_base_snapshot(&StoredBaseSnapshot {
            profile_id: cfg.profile_id.clone(),
            remote_generation: next_gen,
            snapshot_sha256: Some(snap_sha256.clone()),
            snapshot: local_snapshot,
        })?;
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
            pushed_generation: Some(next_gen),
            pulled_chunks: 0,
            pushed_chunks,
            invalidated_dates: Vec::new(),
            local_changed: false,
            pulled_works: 0,
            pulled_sessions: 0,
            auto_merged_duplicates: 0,
            uploaded_media_blobs,
            downloaded_media_blobs: 0,
        })
    }

    async fn fetch_remote_state(
        &self,
        transport: &dyn SyncTransport,
    ) -> Result<(Option<SyncManifest>, Option<String>, Option<AggregateSnapshot>), SyncError> {
        let Some((manifest_bytes, manifest_etag)) = transport
            .get_bytes(SyncNamespace::State, MANIFEST_KEY)
            .await?
        else {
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
        let Some((snap_gz, _)) = transport.get_bytes(SyncNamespace::State, &s_key).await? else {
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
            let Some((bytes, _)) = transport.get_bytes(SyncNamespace::Covers, sha).await? else {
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
            let local_chunk = chunks_dir.join(local_chunk_cache_filename(sha));
            let remote_key = event_chunk_key(sha);
            let payload: EventChunkPayload = if local_chunk.exists() {
                let gz = std::fs::read(&local_chunk)?;
                match decompress_json_gzip(&gz, Some(sha)) {
                    Ok(p) => p,
                    Err(_) => {
                        let Some((remote_gz, _)) =
                            transport.get_bytes(SyncNamespace::Events, &remote_key).await?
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
                let Some((remote_gz, _)) =
                    transport.get_bytes(SyncNamespace::Events, &remote_key).await?
                else {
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
        if !cover_hashes.is_empty() {
            let remote_blobs: std::collections::HashSet<String> = transport
                .list_objects(SyncNamespace::Covers)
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
                if remote_blobs.contains(sha) {
                    continue;
                }
                let bytes = if let Some(b) = by_sha.remove(sha) {
                    Some(b)
                } else {
                    let staged = self.blobs_dir().join(sha);
                    std::fs::read(staged).ok()
                };
                if let Some(b) = bytes {
                    match transport.put_bytes_cas(SyncNamespace::Covers, sha, &b, None).await {
                        Ok(_) | Err(SyncError::LostRace) => {}
                        Err(e) => return Err(e),
                    }
                }
            }
        }

        let mut pushed_chunks = 0usize;
        if !new_chunks.is_empty() {
            let remote_chunks: std::collections::HashSet<String> = transport
                .list_objects(SyncNamespace::Events)
                .await?
                .into_iter()
                .map(|m| m.key)
                .collect();
            for (meta, gz_bytes) in new_chunks {
                let k = event_chunk_key(&meta.chunk_sha256);
                if remote_chunks.contains(&k) {
                    continue;
                }
                match transport
                    .put_bytes_cas(SyncNamespace::Events, &k, gz_bytes, None)
                    .await
                {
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
        cfg: &StoredSyncConfig,
        device_id: &str,
        outcome: MergeOutcome,
        local_snapshot: &AggregateSnapshot,
        local_events: &EventChunkPayload,
        upload_sources: &UploadSourceMap,
        remote_manifest: Option<&SyncManifest>,
        remote_etag: Option<&str>,
        remote_snapshot: Option<&AggregateSnapshot>,
        captured_gen: u64,
        settings_opts: SyncSettingsOptions,
    ) -> Result<SyncRunResult, SyncError> {
        let mut merged_snapshot = outcome.merged;
        let uid_remap = outcome.uid_remap;
        let auto_merged_duplicates = outcome.auto_merged_duplicates;
        let empty_covers = BTreeSet::new();
        let cover_set = if cfg.sync_covers {
            &merged_snapshot.cover_blobs
        } else {
            &empty_covers
        };

        // 1. Download missing remote covers & missing remote event chunks.
        self.stage_missing_covers(transport, cover_set).await?;
        let (pulled_chunks, remote_chunk_events) = self
            .stage_and_load_remote_chunks(transport, &merged_snapshot.event_chunk_index)
            .await?;

        // 2. Combine local + downloaded events cleanly and apply any UID remaps from auto-merged duplicates.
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
            || local_snapshot.cover_blobs != merged_snapshot.cover_blobs
            || local_snapshot.media_blobs != merged_snapshot.media_blobs;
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
            let marker_covers: Vec<String> = if cfg.sync_covers {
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

            if let Some(rem_snap) = remote_snapshot {
                let _ = self.save_base_snapshot(&StoredBaseSnapshot {
                    profile_id: cfg.profile_id.clone(),
                    remote_generation: remote_manifest.map(|m| m.remote_generation).unwrap_or(0),
                    snapshot_sha256: remote_manifest.map(|m| m.snapshot_sha256.clone()),
                    snapshot: rem_snap.clone(),
                });
                let _ = self.db.set_sync_dirty_persisted().await;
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
        }

        // 5. Persist synced media catalog and auto-download / auto-bind media per policy.
        let downloaded_media_blobs = self
            .reconcile_synced_media_after_apply(transport, cfg.sync_media_policy, &merged_snapshot)
            .await?;

        // 6. Clean pull optimization: skip remote snapshot & manifest upload when remote already equals merged!
        let clean_pull = remote_snapshot.is_some_and(|rem| *rem == merged_snapshot)
            && chunks_to_upload.is_empty()
            && !remapped;

        let now = Utc::now().timestamp_millis();
        let (pushed_generation, pushed_chunks, uploaded_media_blobs, final_sha, final_gen) =
            if clean_pull {
                let rm =
                    remote_manifest.expect("remote_manifest present when remote_snapshot is Some");
                (
                    None,
                    0usize,
                    0usize,
                    Some(rm.snapshot_sha256.clone()),
                    rm.remote_generation,
                )
            } else {
                let upload_covers = if cfg.sync_covers {
                    &merged_snapshot.cover_blobs
                } else {
                    &empty_covers
                };
                let pushed_chunks = self
                    .upload_missing_blobs_and_chunks(transport, upload_covers, &chunks_to_upload)
                    .await?;
                let uploaded_media_blobs = self
                    .upload_missing_media_blobs(
                        transport,
                        cfg.sync_media_policy,
                        &merged_snapshot,
                        upload_sources,
                    )
                    .await?;

                let (snap_gz, snap_sha256) = compress_json_gzip(&merged_snapshot)?;
                let snapshot_id = Uuid::new_v4().simple().to_string();
                transport
                    .put_bytes_cas(
                        SyncNamespace::State,
                        &snapshot_key(&snapshot_id),
                        &snap_gz,
                        None,
                    )
                    .await?;

                let prev_gen = remote_manifest.map(|m| m.remote_generation).unwrap_or(0);
                let next_gen = prev_gen.saturating_add(1);
                let manifest = SyncManifest {
                    sync_protocol_version: SYNC_PROTOCOL_VERSION,
                    profile_id: cfg.profile_id.clone(),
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
                    .put_bytes_cas(
                        SyncNamespace::State,
                        MANIFEST_KEY,
                        &manifest_bytes,
                        remote_etag,
                    )
                    .await?;

                (
                    Some(next_gen),
                    pushed_chunks,
                    uploaded_media_blobs,
                    Some(snap_sha256),
                    next_gen,
                )
            };

        self.save_base_snapshot(&StoredBaseSnapshot {
            profile_id: cfg.profile_id.clone(),
            remote_generation: final_gen,
            snapshot_sha256: final_sha.clone(),
            snapshot: merged_snapshot,
        })?;
        let _ = self.db.clear_sync_dirty_if_generation(captured_gen).await;
        self.write_runtime_meta(&SyncRuntimeMeta {
            profile_id: cfg.profile_id.clone(),
            last_sync_at_ms: Some(now),
            last_sync_device_id: Some(device_id.to_string()),
            remote_generation: Some(final_gen),
            last_snapshot_sha256: final_sha,
            incompatible_remote: false,
            last_error: None,
        })?;

        if local_changed || downloaded_media_blobs > 0 {
            self.emit_sync_completed();
        }

        let status = self.compute_status().await?;
        Ok(SyncRunResult {
            status,
            pushed_generation,
            pulled_chunks,
            pushed_chunks,
            invalidated_dates,
            local_changed: local_changed || downloaded_media_blobs > 0,
            pulled_works,
            pulled_sessions,
            auto_merged_duplicates,
            uploaded_media_blobs,
            downloaded_media_blobs,
        })
    }

    pub async fn run_auto_sync_tick(
        &self,
        now_ms: i64,
        last_attempt_ms: &mut i64,
    ) -> Result<bool, SyncError> {
        let (cfg, _) = self.load_config().await?;
        if !cfg.enabled
            || cfg.transport_kind == SyncProviderKind::Disabled
            || cfg.auto_sync_interval_minutes == 0
            || (cfg.transport_kind == SyncProviderKind::GoogleDrive
                && !google_drive::is_connected(&self.google_drive_auth_path()))
        {
            return Ok(false);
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
                            && cfg.transport_kind != SyncProviderKind::Disabled
                            && cfg.auto_sync_interval_minutes > 0
                            && (cfg.transport_kind != SyncProviderKind::GoogleDrive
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

    pub async fn lock_sync_run(&self) -> tokio::sync::MutexGuard<'_, ()> {
        self.coord.lock.lock().await
    }

    pub(crate) fn emit_sync_completed_public(&self) {
        self.emit_sync_completed();
    }

    pub(crate) async fn enrich_snapshot_with_local_media_public(
        &self,
        snapshot: &mut AggregateSnapshot,
        policy: SyncMediaPolicy,
    ) -> Result<HashMap<String, (PathBuf, MediaBlobMeta)>, SyncError> {
        self.enrich_snapshot_with_local_media(snapshot, policy).await
    }

    /// Binds already-present managed media blobs in `MediaAssetStore` onto Host units
    /// after a Client pushes new synced EPUB/Manga/Mokuro files to the Host.
    pub(crate) async fn bind_already_present_managed_media(
        &self,
        snapshot: &AggregateSnapshot,
    ) -> Result<usize, SyncError> {
        let catalog = build_synced_media_catalog(snapshot);
        if catalog.by_unit_uid.is_empty() {
            return Ok(0);
        }
        let local_units: HashMap<String, (Option<String>, String)> = self
            .db
            .read(|conn| {
                let mut stmt =
                    conn.prepare("SELECT uid, media_asset_uri, reader_progress_json FROM units")?;
                let rows = stmt.query_map([], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, Option<String>>(1)?,
                        r.get::<_, String>(2)?,
                    ))
                })?;
                let mut map = HashMap::new();
                for r in rows {
                    let (uid, uri, prog) = r?;
                    map.insert(uid, (uri, prog));
                }
                Ok(map)
            })
            .await?;

        struct HostMediaBinding {
            unit_uid: String,
            primary: Option<(String, String)>,
            mokuro: Option<String>,
        }
        let mut bindings: Vec<HostMediaBinding> = Vec::new();
        for (unit_uid, entry) in &catalog.by_unit_uid {
            let Some((existing_uri, existing_prog_json)) = local_units.get(unit_uid) else {
                continue;
            };
            let has_local = existing_uri.as_deref().is_some_and(|u| {
                let t = u.trim();
                !t.is_empty()
                    && !t.starts_with("local:///")
                    && (is_remote_stream_uri(t)
                        || resolve_local_uri_path(t, &self.media_assets)
                            .is_some_and(|p| p.is_file()))
            });
            let mut primary = None;
            if !has_local {
                let key = media_blob_key(&entry.media_asset_sha256, &entry.media_asset_ext);
                let managed_uri = format!("{MANAGED_URI_PREFIX}{key}");
                if self
                    .media_assets
                    .resolve_managed_path(&managed_uri)
                    .is_ok_and(|p| p.is_file())
                {
                    primary = Some((managed_uri, entry.media_asset_sha256.clone()));
                }
            }
            let existing_prog = parse_unit_progress(existing_prog_json);
            let has_mokuro = existing_prog
                .manga
                .as_ref()
                .and_then(|m| m.mokuro_asset_uri.as_deref())
                .is_some_and(|u| {
                    resolve_local_uri_path(u.trim(), &self.media_assets)
                        .is_some_and(|p| p.is_file())
                });
            let mut mokuro = None;
            if !has_mokuro {
                if let Some(ref msha) = entry.mokuro_asset_sha256 {
                    let m_uri = format!("{MANAGED_URI_PREFIX}{}", media_blob_key(msha, "mokuro"));
                    if self
                        .media_assets
                        .resolve_managed_path(&m_uri)
                        .is_ok_and(|p| p.is_file())
                    {
                        mokuro = Some(m_uri);
                    }
                }
            }
            if primary.is_some() || mokuro.is_some() {
                bindings.push(HostMediaBinding {
                    unit_uid: unit_uid.clone(),
                    primary,
                    mokuro,
                });
            }
        }
        let count = bindings.len();
        if !bindings.is_empty() {
            self.db
                .write_internal(DbPriority::High, move |conn| {
                    let tx = conn.transaction()?;
                    for HostMediaBinding {
                        unit_uid: uid,
                        primary,
                        mokuro,
                    } in bindings
                    {
                        if let Some((uri, sha)) = primary {
                            tx.execute(
                                "UPDATE units SET media_asset_uri = ?1, media_asset_sha256 = ?2 WHERE uid = ?3",
                                params![uri, sha, uid],
                            )?;
                        }
                        if let Some(m_uri) = mokuro {
                            let existing_raw: String = tx
                                .query_row(
                                    "SELECT reader_progress_json FROM units WHERE uid = ?1",
                                    params![uid],
                                    |r| r.get(0),
                                )
                                .unwrap_or_else(|_| "{}".to_string());
                            let mut prog = parse_unit_progress(&existing_raw);
                            if let Some(ref mut manga) = prog.manga {
                                manga.mokuro_asset_uri = Some(m_uri);
                            } else {
                                prog.manga = Some(MangaReaderProgress {
                                    current_page: 0,
                                    total_pages: 0,
                                    page_mode: None,
                                    reading_direction: None,
                                    zoom_mode: None,
                                    first_page_single: None,
                                    mokuro_visible: None,
                                    mokuro_display_mode: None,
                                    mokuro_font_scale: None,
                                    reader_theme: None,
                                    mokuro_asset_uri: Some(m_uri),
                                });
                            }
                            let updated = serde_json::to_string(&prog).unwrap_or(existing_raw);
                            tx.execute(
                                "UPDATE units SET reader_progress_json = ?1 WHERE uid = ?2",
                                params![updated, uid],
                            )?;
                        }
                    }
                    tx.commit()?;
                    Ok(())
                })
                .await?;
        }
        Ok(count)
    }

    pub async fn download_synced_unit_media_with_transport(
        &self,
        unit_uid: &str,
        transport: &dyn SyncTransport,
    ) -> Result<DownloadSyncedMediaResult, SyncError> {
        let uid = unit_uid.trim();
        if uid.is_empty() {
            return Err(SyncError::Validation("Unit UID cannot be empty".into()));
        }

        let uid_owned = uid.to_string();
        let entry_opt: Option<SyncedUnitMediaEntry> = self
            .db
            .read(move |conn| {
                let unit_sha: Option<String> = conn
                    .query_row(
                        "SELECT media_asset_sha256 FROM units WHERE uid = ?1",
                        params![uid_owned],
                        |r| r.get(0),
                    )
                    .map_err(|e| match e {
                        rusqlite::Error::QueryReturnedNoRows => {
                            DbError::NotFound(format!("Unit '{uid_owned}' not found"))
                        }
                        other => DbError::Sqlite(other),
                    })?;
                let catalog = load_synced_media_catalog_conn(conn);
                if let Some(entry) = catalog.by_unit_uid.get(&uid_owned) {
                    return Ok(Some(entry.clone()));
                }
                if let Some(sha) = unit_sha {
                    if let Some(blob) = catalog.blobs.get(&sha) {
                        return Ok(Some(SyncedUnitMediaEntry {
                            media_asset_sha256: blob.sha256.clone(),
                            media_asset_ext: blob.ext.clone(),
                            media_asset_size_bytes: blob.size_bytes,
                            kind: blob.kind,
                            mokuro_asset_sha256: None,
                            mokuro_asset_size_bytes: None,
                        }));
                    }
                }
                Ok(None)
            })
            .await?;

        let entry = entry_opt.ok_or_else(|| {
            SyncError::Validation(format!(
                "No synced media file is available for unit '{uid}'"
            ))
        })?;

        let mut total_downloaded = 0u64;
        let primary_key = media_blob_key(&entry.media_asset_sha256, &entry.media_asset_ext);
        let primary_uri = format!("{MANAGED_URI_PREFIX}{primary_key}");
        let primary_path = self.media_assets.resolve_managed_path(&primary_uri)?;
        let (bound_primary_uri, bound_primary_sha) = if primary_path.is_file() {
            (primary_uri, entry.media_asset_sha256.clone())
        } else {
            let tmp = self.media_assets.temp_staging_path(&entry.media_asset_ext);
            let ctrl_cb = self.clone();
            let unit_uid_cb = uid.to_string();
            let sha_cb = entry.media_asset_sha256.clone();
            let progress_cb: ProgressCallback = Arc::new(move |transferred, total| {
                ctrl_cb.emit_media_download_progress(&SyncTransferProgress {
                    unit_uid: Some(unit_uid_cb.clone()),
                    sha256: sha_cb.clone(),
                    bytes_transferred: transferred,
                    total_bytes: total,
                });
            });
            let bytes = transport
                .download_file(
                    SyncNamespace::Media,
                    &primary_key,
                    &tmp,
                    Some(&entry.media_asset_sha256),
                    Some(progress_cb),
                )
                .await?;
            total_downloaded += bytes;
            let (uri, sha, _, _) = self.media_assets.commit_staged_file(
                &primary_key,
                &tmp,
                &entry.media_asset_sha256,
                bytes,
            )?;
            (uri, sha)
        };

        let mut bound_mokuro_uri: Option<String> = None;
        if let Some(ref msha) = entry.mokuro_asset_sha256 {
            let m_key = media_blob_key(msha, "mokuro");
            let m_uri = format!("{MANAGED_URI_PREFIX}{m_key}");
            let m_path = self.media_assets.resolve_managed_path(&m_uri)?;
            if m_path.is_file() {
                bound_mokuro_uri = Some(m_uri);
            } else {
                let tmp_m = self.media_assets.temp_staging_path("mokuro");
                let ctrl_cb = self.clone();
                let unit_uid_cb = uid.to_string();
                let sha_cb = msha.clone();
                let progress_cb: ProgressCallback = Arc::new(move |transferred, total| {
                    ctrl_cb.emit_media_download_progress(&SyncTransferProgress {
                        unit_uid: Some(unit_uid_cb.clone()),
                        sha256: sha_cb.clone(),
                        bytes_transferred: transferred,
                        total_bytes: total,
                    });
                });
                let bytes = transport
                    .download_file(
                        SyncNamespace::Media,
                        &m_key,
                        &tmp_m,
                        Some(msha),
                        Some(progress_cb),
                    )
                    .await?;
                total_downloaded += bytes;
                let (committed_m_uri, _, _, _) = self
                    .media_assets
                    .commit_staged_file(&m_key, &tmp_m, msha, bytes)?;
                bound_mokuro_uri = Some(committed_m_uri);
            }
        }

        let uid_db = uid.to_string();
        let primary_uri_db = bound_primary_uri.clone();
        let primary_sha_db = bound_primary_sha.clone();
        let mokuro_uri_db = bound_mokuro_uri.clone();
        self.db
            .write_internal(DbPriority::High, move |conn| {
                let tx = conn.transaction()?;
                tx.execute(
                    "UPDATE units
                     SET media_asset_uri = ?1, media_asset_sha256 = ?2
                     WHERE uid = ?3",
                    params![primary_uri_db, primary_sha_db, uid_db],
                )?;
                if let Some(m_uri) = mokuro_uri_db {
                    let existing_raw: String = tx
                        .query_row(
                            "SELECT reader_progress_json FROM units WHERE uid = ?1",
                            params![uid_db],
                            |r| r.get(0),
                        )
                        .unwrap_or_else(|_| "{}".to_string());
                    let mut prog = parse_unit_progress(&existing_raw);
                    if let Some(ref mut manga) = prog.manga {
                        manga.mokuro_asset_uri = Some(m_uri);
                    } else {
                        prog.manga = Some(MangaReaderProgress {
                            current_page: 0,
                            total_pages: 0,
                            page_mode: None,
                            reading_direction: None,
                            zoom_mode: None,
                            first_page_single: None,
                            mokuro_visible: None,
                            mokuro_display_mode: None,
                            mokuro_font_scale: None,
                            reader_theme: None,
                            mokuro_asset_uri: Some(m_uri),
                        });
                    }
                    let updated_json = serde_json::to_string(&prog).unwrap_or(existing_raw);
                    tx.execute(
                        "UPDATE units SET reader_progress_json = ?1 WHERE uid = ?2",
                        params![updated_json, uid_db],
                    )?;
                }
                tx.commit()?;
                Ok(())
            })
            .await?;

        Ok(DownloadSyncedMediaResult {
            unit_uid: uid.to_string(),
            media_asset_uri: bound_primary_uri,
            media_asset_sha256: bound_primary_sha,
            mokuro_asset_uri: bound_mokuro_uri,
            bytes_downloaded: total_downloaded,
        })
    }

    /// Runs a full 3-way peer sync over a Kyaru Connect `SyncTransport` using an isolated
    /// per-host baseline (`connect/sync_state_<peerId>.json` & `connect/base_snapshot_<peerId>.json.gz`)
    /// serialized behind `SyncController`'s single `run_lock` so Cloud Sync and Connect coexist safely.
    pub async fn run_peer_sync(
        &self,
        transport: &dyn SyncTransport,
        opts: PeerSyncOptions,
    ) -> Result<SyncRunResult, SyncError> {
        let _guard = self.coord.lock.lock().await;
        let (cloud_cfg, device_id) = self.load_config().await?;
        let cloud_enabled =
            cloud_cfg.enabled && cloud_cfg.transport_kind != SyncProviderKind::Disabled;
        let settings_opts = SyncSettingsOptions {
            sync_preferences: opts.sync_preferences,
            sync_media_servers: opts.sync_media_servers,
            sync_jimaku: opts.sync_jimaku,
        };

        let meta_path = crate::connect::config::peer_sync_state_path(&self.app_data_dir, &opts.peer_id);
        let base_path = crate::connect::config::peer_base_snapshot_path(&self.app_data_dir, &opts.peer_id);

        let read_peer_meta = || -> PeerSyncRuntimeMeta {
            std::fs::read(&meta_path)
                .ok()
                .and_then(|b| serde_json::from_slice(&b).ok())
                .unwrap_or_default()
        };
        let write_peer_meta = |meta: &PeerSyncRuntimeMeta| -> Result<(), SyncError> {
            let json = serde_json::to_vec_pretty(meta)
                .map_err(|e| SyncError::Transport(format!("Serialize peer sync meta: {e}")))?;
            atomic_write_file(&meta_path, &json)
        };
        let load_peer_base = || -> Option<StoredBaseSnapshot> {
            let gz = std::fs::read(&base_path).ok()?;
            decompress_json_gzip(&gz, None).ok()
        };
        let save_peer_base = |stored: &StoredBaseSnapshot| -> Result<(), SyncError> {
            let (gz, _) = compress_json_gzip(stored)?;
            atomic_write_file(&base_path, &gz)
        };

        for attempt in 0..MAX_CAS_RETRIES {
            let meta = read_peer_meta();
            let cur_write_gen = self.db.write_generation();
            let cur_epoch = self.db.analytics_epoch();
            let peer_dirty = meta.last_synced_db_write_gen != Some(cur_write_gen)
                || meta.last_synced_analytics_epoch != Some(cur_epoch)
                || meta.last_snapshot_sha256.is_none();

            let (remote_manifest, remote_etag, remote_snapshot) =
                self.fetch_remote_state(transport).await?;

            if !peer_dirty {
                if let (Some(rem_m), Some(last_sha)) =
                    (&remote_manifest, &meta.last_snapshot_sha256)
                {
                    if rem_m.snapshot_sha256 == *last_sha {
                        let status = self.compute_status().await?;
                        return Ok(SyncRunResult {
                            status,
                            pushed_generation: None,
                            pulled_chunks: 0,
                            pushed_chunks: 0,
                            invalidated_dates: Vec::new(),
                            local_changed: false,
                            pulled_works: 0,
                            pulled_sessions: 0,
                            auto_merged_duplicates: 0,
                            uploaded_media_blobs: 0,
                            downloaded_media_blobs: 0,
                        });
                    }
                }
            }

            let base_opt = load_peer_base();
            let existing_chunk_index = base_opt
                .as_ref()
                .map(|b| b.snapshot.event_chunk_index.clone())
                .unwrap_or_default();

            let captured_gen = self.db.write_generation();
            let (mut local_snapshot, local_events) = self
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

            let upload_sources = self
                .enrich_snapshot_with_local_media(&mut local_snapshot, opts.sync_media_policy)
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
                    uid_remap: EntityUidRemap::default(),
                    auto_merged_duplicates: 0,
                }
            };

            let mut merged_snapshot = outcome.merged;
            let uid_remap = outcome.uid_remap;
            let auto_merged_duplicates = outcome.auto_merged_duplicates;
            let empty_covers = BTreeSet::new();
            let cover_set = if opts.sync_covers {
                &merged_snapshot.cover_blobs
            } else {
                &empty_covers
            };

            self.stage_missing_covers(transport, cover_set).await?;
            let (pulled_chunks, remote_chunk_events) = self
                .stage_and_load_remote_chunks(transport, &merged_snapshot.event_chunk_index)
                .await?;

            let mut combined_events =
                merge_event_payloads(&local_events, &remote_chunk_events, &merged_snapshot.works);
            let remapped = remap_event_payload(&mut combined_events, &uid_remap);

            let (next_chunk_index, chunks_to_upload) = build_incremental_event_chunks(
                &combined_events,
                &self.chunks_dir(),
                &merged_snapshot.event_chunk_index,
            )?;
            merged_snapshot.event_chunk_index = next_chunk_index;

            let allowed_keys = allowed_sync_setting_keys(settings_opts);
            let settings_changed = allowed_keys
                .iter()
                .any(|k| local_snapshot.settings.get(*k) != merged_snapshot.settings.get(*k));
            let snapshot_data_changed = local_snapshot.works != merged_snapshot.works
                || local_snapshot.tags != merged_snapshot.tags
                || local_snapshot.goals != merged_snapshot.goals
                || settings_changed
                || local_snapshot.sync_tombstones != merged_snapshot.sync_tombstones
                || local_snapshot.cover_blobs != merged_snapshot.cover_blobs
                || local_snapshot.media_blobs != merged_snapshot.media_blobs;
            let local_changed = remote_snapshot.is_some()
                && (snapshot_data_changed
                    || pulled_chunks > 0
                    || combined_events != local_events
                    || remapped
                    || !uid_remap.is_empty());

            let (pulled_works, pulled_sessions) = if local_changed {
                count_pulled_works_and_sessions(&local_snapshot, &merged_snapshot)
            } else {
                (0, 0)
            };

            let mut invalidated_dates = Vec::new();
            if local_changed {
                let op_id = Uuid::new_v4().to_string();
                let marker_covers: Vec<String> = if opts.sync_covers {
                    merged_snapshot.cover_blobs.iter().cloned().collect()
                } else {
                    Vec::new()
                };
                let marker_json = serde_json::to_string(&SyncApplyCommitMarker {
                    operation_id: op_id,
                    cover_hashes: marker_covers.clone(),
                })
                .map_err(|e| SyncError::Transport(format!("Commit marker serialize: {e}")))?;

                let snap_for_db = merged_snapshot.clone();
                let events_for_db = combined_events.clone();
                let db_for_gen = self.db.clone();
                let write_res = self
                    .db
                    .write_internal(DbPriority::High, move |conn| {
                        if db_for_gen.write_generation() != captured_gen {
                            return Err(DbError::Conflict(
                                "Local database changed during peer sync; retrying".into(),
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
                    Err(DbError::Conflict(_)) if attempt + 1 < MAX_CAS_RETRIES => continue,
                    Err(DbError::Conflict(_)) => return Err(SyncError::LostRace),
                    Err(e) => return Err(SyncError::from(e)),
                };

                if !marker_covers.is_empty() {
                    self.materialize_staged_covers(&marker_covers).await?;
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

                // If Cloud Sync is enabled on this Client, mark Cloud dirty so peer changes propagate to Cloud too.
                if cloud_enabled {
                    let _ = self.db.set_sync_dirty_persisted().await;
                }

                self.prune_unreferenced_covers().await;
                self.telemetry.reset_cache();
                let _ = rebuild_stale_rollups(&self.db).await;
                if let Some(worker) = self.telemetry.nlp_worker() {
                    worker.spawn_drain_untokenized();
                }
            }

            let downloaded_media_blobs = self
                .reconcile_synced_media_after_apply(
                    transport,
                    opts.sync_media_policy,
                    &merged_snapshot,
                )
                .await?;

            let clean_pull = remote_snapshot.is_some_and(|rem| rem == merged_snapshot)
                && chunks_to_upload.is_empty()
                && !remapped;

            let now = Utc::now().timestamp_millis();
            type PeerPublishOutcome = (Option<u64>, usize, usize, Option<String>, u64);
            let publish_res: Result<PeerPublishOutcome, SyncError> =
                if clean_pull {
                    let rm = remote_manifest.expect("remote_manifest present on clean pull");
                    Ok((
                        None,
                        0usize,
                        0usize,
                        Some(rm.snapshot_sha256.clone()),
                        rm.remote_generation,
                    ))
                } else {
                    let upload_covers = if opts.sync_covers {
                        &merged_snapshot.cover_blobs
                    } else {
                        &empty_covers
                    };
                    let pushed_chunks = self
                        .upload_missing_blobs_and_chunks(transport, upload_covers, &chunks_to_upload)
                        .await?;
                    let uploaded_media_blobs = self
                        .upload_missing_media_blobs(
                            transport,
                            opts.sync_media_policy,
                            &merged_snapshot,
                            &upload_sources,
                        )
                        .await?;

                    let (snap_gz, snap_sha256) = compress_json_gzip(&merged_snapshot)?;
                    let snapshot_id = Uuid::new_v4().simple().to_string();
                    transport
                        .put_bytes_cas(
                            SyncNamespace::State,
                            &snapshot_key(&snapshot_id),
                            &snap_gz,
                            None,
                        )
                        .await?;

                    let prev_gen = remote_manifest.as_ref().map(|m| m.remote_generation).unwrap_or(0);
                    let next_gen = prev_gen.saturating_add(1);
                    let manifest = SyncManifest {
                        sync_protocol_version: SYNC_PROTOCOL_VERSION,
                        profile_id: format!("peer-{}", opts.peer_id),
                        db_schema_version: CURRENT_SCHEMA_VERSION,
                        snapshot_id,
                        snapshot_sha256: snap_sha256.clone(),
                        remote_generation: next_gen,
                        last_writer_device_id: device_id.clone(),
                        updated_at_ms: now,
                    };
                    let manifest_bytes = serde_json::to_vec_pretty(&manifest)
                        .map_err(|e| SyncError::Transport(format!("Serialize manifest: {e}")))?;
                    let put_res = transport
                        .put_bytes_cas(
                            SyncNamespace::State,
                            MANIFEST_KEY,
                            &manifest_bytes,
                            remote_etag.as_deref(),
                        )
                        .await;
                    match put_res {
                        Ok(returned_etag) => {
                            let effective_sha = if is_valid_sha256_hex(&returned_etag) {
                                returned_etag
                            } else {
                                snap_sha256
                            };
                            Ok((
                                Some(next_gen),
                                pushed_chunks,
                                uploaded_media_blobs,
                                Some(effective_sha),
                                next_gen,
                            ))
                        }
                        Err(e) => Err(e),
                    }
                };

            let (pushed_generation, pushed_chunks, uploaded_media_blobs, final_sha, final_gen) =
                match publish_res {
                    Ok(v) => v,
                    Err(SyncError::LostRace) if attempt + 1 < MAX_CAS_RETRIES => continue,
                    Err(e) => return Err(e),
                };

            save_peer_base(&StoredBaseSnapshot {
                profile_id: format!("peer-{}", opts.peer_id),
                remote_generation: final_gen,
                snapshot_sha256: final_sha.clone(),
                snapshot: merged_snapshot,
            })?;

            // Only clear global db.sync_dirty if Cloud Sync is disabled; otherwise Cloud Sync keeps tracking its own dirty state.
            if !cloud_enabled {
                let _ = self.db.clear_sync_dirty_if_generation(captured_gen).await;
            }

            let post_write_gen = self.db.write_generation();
            let post_epoch = self.db.analytics_epoch();
            write_peer_meta(&PeerSyncRuntimeMeta {
                host_id: opts.peer_id.clone(),
                last_sync_at_ms: Some(now),
                last_sync_device_id: Some(device_id),
                remote_generation: Some(final_gen),
                last_snapshot_sha256: final_sha,
                last_synced_db_write_gen: Some(post_write_gen),
                last_synced_analytics_epoch: Some(post_epoch),
                last_error: None,
            })?;

            if local_changed || downloaded_media_blobs > 0 {
                self.emit_sync_completed();
            }

            let status = self.compute_status().await?;
            return Ok(SyncRunResult {
                status,
                pushed_generation,
                pulled_chunks,
                pushed_chunks,
                invalidated_dates,
                local_changed: local_changed || downloaded_media_blobs > 0,
                pulled_works,
                pulled_sessions,
                auto_merged_duplicates,
                uploaded_media_blobs,
                downloaded_media_blobs,
            });
        }

        Err(SyncError::LostRace)
    }
}

#[derive(Debug, Clone)]
pub struct PeerSyncOptions {
    pub peer_id: String,
    pub sync_covers: bool,
    pub sync_media_policy: SyncMediaPolicy,
    pub sync_preferences: bool,
    pub sync_media_servers: bool,
    pub sync_jimaku: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PeerSyncRuntimeMeta {
    host_id: String,
    last_sync_at_ms: Option<i64>,
    last_sync_device_id: Option<String>,
    remote_generation: Option<u64>,
    last_snapshot_sha256: Option<String>,
    last_synced_db_write_gen: Option<u64>,
    last_synced_analytics_epoch: Option<u64>,
    last_error: Option<String>,
}

pub(crate) fn merge_event_payloads_public(
    a: &EventChunkPayload,
    b: &EventChunkPayload,
    surviving_works: &BTreeMap<String, super::snapshot::WorkSnapshot>,
) -> EventChunkPayload {
    merge_event_payloads(a, b, surviving_works)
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

    use super::*;
    use crate::db::library::{create_work, get_library_snapshot, get_work_detail, upsert_unit};
    use crate::db::models::{
        CreateWorkInput, LibrarySnapshotRequest, TrackingStatus, UnitKind, UpsertUnitInput,
        WorkStatus,
    };
    use crate::media_assets::{
        bind_unit_local_path_conn, list_reading_bookshelf, save_unit_reader_progress_conn,
        SaveUnitReaderProgressInput, UnitReaderProgress,
    };

    fn make_png(rgba: [u8; 4]) -> Vec<u8> {
        let img: ImageBuffer<Rgba<u8>, Vec<u8>> = ImageBuffer::from_pixel(4, 4, Rgba(rgba));
        let mut buf = Cursor::new(Vec::new());
        img.write_to(&mut buf, ImageFormat::Png).unwrap();
        buf.into_inner()
    }

    fn make_work_input(
        title: &str,
        category: MediaCategory,
        subcategory: &str,
        cover_blob_sha256: Option<String>,
    ) -> CreateWorkInput {
        CreateWorkInput {
            title: title.to_string(),
            variant: String::new(),
            category,
            subcategory: subcategory.to_string(),
            status: WorkStatus::Active,
            tracking_status: TrackingStatus::Ongoing,
            language: "Japanese".to_string(),
            description: String::new(),
            cover_blob_sha256,
            character_count_target: 0,
            unit_count_target: 0,
            extra_data: BTreeMap::new(),
            tag_uids: Vec::new(),
        }
    }

    struct TestDevice {
        _dir: tempfile::TempDir,
        app_data_dir: PathBuf,
        db: DbHandle,
        covers: CoverStore,
        media_assets: MediaAssetStore,
        ctrl: SyncController,
    }

    impl TestDevice {
        async fn new_with_policy(
            sync_folder: &Path,
            media_policy: SyncMediaPolicy,
            sync_preferences: bool,
        ) -> Self {
            let dir = tempdir().unwrap();
            let app_data_dir = dir.path().to_path_buf();
            let db = DbHandle::open(app_data_dir.join("kyaru.db")).unwrap();
            let covers = CoverStore::new(app_data_dir.join("covers")).unwrap();
            let media_assets = MediaAssetStore::new(app_data_dir.join("media")).unwrap();
            let telemetry = TelemetryRuntime::new(db.clone());
            let ctrl =
                SyncController::new(app_data_dir.clone(), db.clone(), covers.clone(), telemetry)
                    .with_media_assets(media_assets.clone());
            ctrl.update_config(SyncConfigUpdate {
                enabled: true,
                transport_kind: SyncProviderKind::LocalFolder,
                profile_id: "default".into(),
                local_folder_path: sync_folder.to_string_lossy().to_string(),
                sync_covers: true,
                sync_media_policy: media_policy,
                sync_preferences,
                sync_media_servers: false,
                sync_jimaku: false,
                auto_sync_interval_minutes: 0,
            })
            .await
            .unwrap();
            Self {
                _dir: dir,
                app_data_dir,
                db,
                covers,
                media_assets,
                ctrl,
            }
        }

        async fn new(sync_folder: &Path) -> Self {
            Self::new_with_policy(sync_folder, SyncMediaPolicy::AutoNovelsOndemandManga, true).await
        }
    }

    #[tokio::test]
    async fn two_device_epub_and_manga_mokuro_sync_auto_downloads_novels_and_downloads_manga_on_demand()
    {
        let sync_dir = tempdir().unwrap();
        let src_files_dir = tempdir().unwrap();
        let dev_a = TestDevice::new(sync_dir.path()).await;
        let dev_b = TestDevice::new(sync_dir.path()).await;

        // Device A creates a Light Novel with an in-place .epub and a Manga with .cbz + .mokuro.
        let epub_bytes = b"PK\x03\x04fake-epub-content-for-sync-test";
        let epub_path = src_files_dir.path().join("honzuki_v1.epub");
        std::fs::write(&epub_path, epub_bytes).unwrap();
        let expected_epub_sha = sha256_hex(epub_bytes);

        let cbz_bytes = b"PK\x03\x04fake-cbz-manga-archive-content";
        let cbz_path = src_files_dir.path().join("yotsuba_v1.cbz");
        std::fs::write(&cbz_path, cbz_bytes).unwrap();
        let expected_cbz_sha = sha256_hex(cbz_bytes);

        let mokuro_bytes = br#"{"version":"0.2.0","title":"Yotsuba","pages":[]}"#;
        let mokuro_path = src_files_dir.path().join("yotsuba_v1.mokuro");
        std::fs::write(&mokuro_path, mokuro_bytes).unwrap();
        let expected_mokuro_sha = sha256_hex(mokuro_bytes);

        let cover_png = make_png([20, 120, 220, 255]);
        let cover_sha = dev_a.covers.store_bytes(&cover_png).unwrap();

        let (novel_unit_uid, manga_unit_uid) = dev_a
            .db
            .write(DbPriority::High, {
                let epub_path = epub_path.clone();
                let cbz_path = cbz_path.clone();
                let mokuro_path_str = mokuro_path.to_string_lossy().to_string();
                let cover_sha = cover_sha.clone();
                move |conn| {
                    let novel = create_work(
                        conn,
                        "devA",
                        make_work_input(
                            "Honzuki",
                            MediaCategory::Reading,
                            "Light Novel",
                            Some(cover_sha),
                        ),
                    )?;
                    let novel_u = upsert_unit(
                        conn,
                        "devA",
                        UpsertUnitInput {
                            uid: None,
                            work_uid: novel.work.uid.clone(),
                            unit_kind: UnitKind::Volume,
                            sort_index: 1,
                            number_label: "Vol 1".into(),
                            title: "Vol 1".into(),
                            character_count: 80_000,
                            page_count: 0,
                            duration_seconds: 0,
                            cover_blob_sha256: None,
                            tracking_status: TrackingStatus::Ongoing,
                        },
                    )?;
                    bind_unit_local_path_conn(conn, "devA", &novel_u.uid, &epub_path, None)?;

                    let manga = create_work(
                        conn,
                        "devA",
                        make_work_input("Yotsuba", MediaCategory::Reading, "Manga", None),
                    )?;
                    let manga_u = upsert_unit(
                        conn,
                        "devA",
                        UpsertUnitInput {
                            uid: None,
                            work_uid: manga.work.uid.clone(),
                            unit_kind: UnitKind::Volume,
                            sort_index: 1,
                            number_label: "Vol 1".into(),
                            title: "Vol 1".into(),
                            character_count: 0,
                            page_count: 180,
                            duration_seconds: 0,
                            cover_blob_sha256: None,
                            tracking_status: TrackingStatus::Ongoing,
                        },
                    )?;
                    bind_unit_local_path_conn(conn, "devA", &manga_u.uid, &cbz_path, None)?;
                    let prog = UnitReaderProgress {
                        active_surface: Some("manga".into()),
                        percent_complete: 10.0,
                        manga: Some(MangaReaderProgress {
                            current_page: 18,
                            total_pages: 180,
                            page_mode: None,
                            reading_direction: None,
                            zoom_mode: None,
                            first_page_single: None,
                            mokuro_visible: Some(true),
                            mokuro_display_mode: None,
                            mokuro_font_scale: None,
                            reader_theme: None,
                            mokuro_asset_uri: Some(mokuro_path_str),
                        }),
                        updated_at: 1000,
                        ..Default::default()
                    };
                    save_unit_reader_progress_conn(
                        conn,
                        "devA",
                        SaveUnitReaderProgressInput {
                            unit_uid: manga_u.uid.clone(),
                            progress: prog,
                            mark_opened: true,
                            auto_set_ongoing: false,
                        },
                    )?;
                    Ok((novel_u.uid, manga_u.uid))
                }
            })
            .await
            .unwrap();

        // Device A syncs: uploads .epub, .cbz, .mokuro (3 media blobs) + cover!
        let res_a = dev_a.ctrl.run_sync().await.unwrap();
        assert_eq!(res_a.pushed_generation, Some(1));
        assert_eq!(res_a.uploaded_media_blobs, 3);
        assert!(sync_dir
            .path()
            .join("default")
            .join("media")
            .join(format!("{expected_epub_sha}.epub"))
            .is_file());
        assert!(sync_dir
            .path()
            .join("default")
            .join("media")
            .join(format!("{expected_cbz_sha}.cbz"))
            .is_file());
        assert!(sync_dir
            .path()
            .join("default")
            .join("media")
            .join(format!("{expected_mokuro_sha}.mokuro"))
            .is_file());

        // Device B (AutoNovelsOndemandManga) syncs:
        // - Novel .epub is auto-downloaded & bound as managed://<sha>.epub!
        // - Manga .cbz is NOT auto-downloaded; Bookshelf shows cloud_available = true + cloud_mokuro_sha256!
        let res_b = dev_b.ctrl.run_sync().await.unwrap();
        assert_eq!(res_b.downloaded_media_blobs, 1);
        assert!(dev_b
            .media_assets
            .dir()
            .join(format!("{expected_epub_sha}.epub"))
            .is_file());
        assert!(!dev_b
            .media_assets
            .dir()
            .join(format!("{expected_cbz_sha}.cbz"))
            .is_file());

        let shelf_b = dev_b.db.read(list_reading_bookshelf).await.unwrap();
        let novel_shelf = shelf_b.iter().find(|w| w.title == "Honzuki").unwrap();
        assert!(novel_shelf.units[0].is_bound);
        assert!(!novel_shelf.units[0].cloud_available);
        assert_eq!(
            novel_shelf.units[0].media_asset_uri.as_deref(),
            Some(format!("managed://{expected_epub_sha}.epub").as_str())
        );

        let manga_shelf = shelf_b.iter().find(|w| w.title == "Yotsuba").unwrap();
        assert!(!manga_shelf.units[0].is_bound);
        assert!(manga_shelf.units[0].cloud_available);
        assert_eq!(
            manga_shelf.units[0].cloud_size_bytes,
            Some(cbz_bytes.len() as u64)
        );
        assert_eq!(
            manga_shelf.units[0].cloud_mokuro_sha256.as_deref(),
            Some(expected_mokuro_sha.as_str())
        );

        // Device B triggers on-demand download for manga unit -> downloads BOTH .cbz AND .mokuro and binds them!
        let dl = dev_b
            .ctrl
            .download_synced_unit_media(&manga_unit_uid)
            .await
            .unwrap();
        assert_eq!(dl.unit_uid, manga_unit_uid);
        assert_eq!(
            dl.media_asset_uri,
            format!("managed://{expected_cbz_sha}.cbz")
        );
        assert_eq!(
            dl.mokuro_asset_uri.as_deref(),
            Some(format!("managed://{expected_mokuro_sha}.mokuro").as_str())
        );
        assert_eq!(
            dl.bytes_downloaded,
            (cbz_bytes.len() + mokuro_bytes.len()) as u64
        );
        assert_eq!(
            std::fs::read(
                dev_b
                    .media_assets
                    .dir()
                    .join(format!("{expected_cbz_sha}.cbz"))
            )
            .unwrap(),
            cbz_bytes
        );
        assert_eq!(
            std::fs::read(
                dev_b
                    .media_assets
                    .dir()
                    .join(format!("{expected_mokuro_sha}.mokuro"))
            )
            .unwrap(),
            mokuro_bytes
        );

        let shelf_after = dev_b.db.read(list_reading_bookshelf).await.unwrap();
        let manga_after = shelf_after.iter().find(|w| w.title == "Yotsuba").unwrap();
        assert!(manga_after.units[0].is_bound);
        assert!(!manga_after.units[0].cloud_available);

        // Verify Device B's manga reader progress preserved page 18 and now has managed mokuro URI.
        let manga_prog_raw: String = dev_b
            .db
            .read({
                let uid = manga_unit_uid.clone();
                move |conn| {
                    Ok(conn.query_row(
                        "SELECT reader_progress_json FROM units WHERE uid = ?1",
                        params![uid],
                        |r| r.get(0),
                    )?)
                }
            })
            .await
            .unwrap();
        let manga_prog = parse_unit_progress(&manga_prog_raw);
        assert_eq!(manga_prog.manga.as_ref().unwrap().current_page, 18);
        assert_eq!(
            manga_prog
                .manga
                .as_ref()
                .unwrap()
                .mokuro_asset_uri
                .as_deref(),
            Some(format!("managed://{expected_mokuro_sha}.mokuro").as_str())
        );

        // Verify novel unit UID was also preserved cleanly.
        assert_eq!(novel_shelf.units[0].uid, novel_unit_uid);
    }

    #[tokio::test]
    async fn sync_preferences_false_isolates_local_preferences_and_preserves_remote() {
        let sync_dir = tempdir().unwrap();
        let dev_a = TestDevice::new_with_policy(
            sync_dir.path(),
            SyncMediaPolicy::ProgressOnly,
            true,
        )
        .await;
        let dev_b = TestDevice::new_with_policy(
            sync_dir.path(),
            SyncMediaPolicy::ProgressOnly,
            false,
        )
        .await;

        // Device A sets day_rollover_hour = "6" and pushes.
        dev_a
            .db
            .write(DbPriority::High, |conn| {
                conn.execute(
                    "INSERT INTO settings (key, value, updated_at, updated_by_device_id)
                     VALUES ('day_rollover_hour', '6', 5000, 'devA')
                     ON CONFLICT(key) DO UPDATE SET value = '6', updated_at = 5000, updated_by_device_id = 'devA'",
                    [],
                )?;
                Ok(())
            })
            .await
            .unwrap();
        dev_a.ctrl.run_sync().await.unwrap();

        // Device B has day_rollover_hour = "2" locally with sync_preferences = false, and adds a work.
        dev_b
            .db
            .write(DbPriority::High, |conn| {
                conn.execute(
                    "INSERT INTO settings (key, value, updated_at, updated_by_device_id)
                     VALUES ('day_rollover_hour', '2', 9000, 'devB')
                     ON CONFLICT(key) DO UPDATE SET value = '2', updated_at = 9000, updated_by_device_id = 'devB'",
                    [],
                )?;
                create_work(
                    conn,
                    "devB",
                    make_work_input("IsolatedPrefWork", MediaCategory::Reading, "Light Novel", None),
                )?;
                Ok(())
            })
            .await
            .unwrap();
        dev_b.ctrl.run_sync().await.unwrap();

        // Device B's local preference stayed "2"!
        let pref_b: String = dev_b
            .db
            .read(|conn| {
                Ok(conn.query_row(
                    "SELECT value FROM settings WHERE key = 'day_rollover_hour'",
                    [],
                    |r| r.get(0),
                )?)
            })
            .await
            .unwrap();
        assert_eq!(pref_b, "2");

        // Device A syncs again: gets B's work AND remote preference remained "6" (not wiped by B!).
        dev_a.ctrl.run_sync().await.unwrap();
        let pref_a: String = dev_a
            .db
            .read(|conn| {
                Ok(conn.query_row(
                    "SELECT value FROM settings WHERE key = 'day_rollover_hour'",
                    [],
                    |r| r.get(0),
                )?)
            })
            .await
            .unwrap();
        assert_eq!(pref_a, "6");
        let snap_a = dev_a
            .db
            .read(|c| get_library_snapshot(c, &LibrarySnapshotRequest::default()))
            .await
            .unwrap();
        assert!(snap_a.works.iter().any(|w| w.title == "IsolatedPrefWork"));
    }

    #[tokio::test]
    async fn destructive_replace_and_force_publish_create_emergency_zip_backups() {
        let sync_dir = tempdir().unwrap();
        let dev_a = TestDevice::new(sync_dir.path()).await;
        let dev_b = TestDevice::new(sync_dir.path()).await;

        let work_a = dev_a
            .db
            .write(DbPriority::High, |conn| {
                create_work(
                    conn,
                    "devA",
                    make_work_input("RemoteWork", MediaCategory::Reading, "Manga", None),
                )
            })
            .await
            .unwrap();

        // Force publish creates pre-sync-force-publish emergency ZIP backup.
        let fp = dev_a.ctrl.force_publish_local().await.unwrap();
        assert_eq!(fp.pushed_generation, Some(1));
        let backups_a: Vec<_> = std::fs::read_dir(dev_a.app_data_dir.join("backups"))
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| {
                e.file_name()
                    .to_string_lossy()
                    .contains("pre-sync-force-publish")
            })
            .collect();
        assert_eq!(backups_a.len(), 1);

        // Replace local from remote creates pre-sync-replace-local emergency ZIP backup.
        let rl = dev_b.ctrl.replace_local_from_remote().await.unwrap();
        assert!(rl.local_changed);
        let backups_b: Vec<_> = std::fs::read_dir(dev_b.app_data_dir.join("backups"))
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| {
                e.file_name()
                    .to_string_lossy()
                    .contains("pre-sync-replace-local")
            })
            .collect();
        assert_eq!(backups_b.len(), 1);

        let detail_b = dev_b
            .db
            .read({
                let uid = work_a.work.uid.clone();
                move |c| get_work_detail(c, &uid)
            })
            .await
            .unwrap();
        assert_eq!(detail_b.work.title, "RemoteWork");
    }

    #[tokio::test]
    async fn google_drive_two_device_sync_works_end_to_end_via_provider_factory() {
        let server = google_drive::test_support::FakeDriveServer::start().await;
        server.set_reject_appdata_403(true).await;

        let dir_a = tempdir().unwrap();
        let dir_b = tempdir().unwrap();

        let make_gdrive_dev = |root: PathBuf| {
            let db = DbHandle::open(root.join("kyaru.db")).unwrap();
            let covers = CoverStore::new(root.join("covers")).unwrap();
            let media_assets = MediaAssetStore::new(root.join("media")).unwrap();
            let telemetry = TelemetryRuntime::new(db.clone());
            let ctrl = SyncController::new(root.clone(), db.clone(), covers, telemetry)
                .with_media_assets(media_assets)
                .with_google_drive_endpoints(server.endpoints.clone());
            (db, ctrl)
        };

        let (db_a, ctrl_a) = make_gdrive_dev(dir_a.path().to_path_buf());
        let (db_b, ctrl_b) = make_gdrive_dev(dir_b.path().to_path_buf());

        let exp = Utc::now().timestamp_millis() + 3_600_000;
        server
            .seed_auth_file(&dir_a.path().join("sync").join("google_drive_auth.json"), exp)
            .await;
        server
            .seed_auth_file(&dir_b.path().join("sync").join("google_drive_auth.json"), exp)
            .await;

        for ctrl in [&ctrl_a, &ctrl_b] {
            ctrl.update_config(SyncConfigUpdate {
                enabled: true,
                transport_kind: SyncProviderKind::GoogleDrive,
                profile_id: "default".into(),
                local_folder_path: String::new(),
                sync_covers: true,
                sync_media_policy: SyncMediaPolicy::AutoNovelsOndemandManga,
                sync_preferences: true,
                sync_media_servers: false,
                sync_jimaku: false,
                auto_sync_interval_minutes: 0,
            })
            .await
            .unwrap();
        }

        // Device A and Device B independently create the same work title -> auto-merged without conflicts!
        db_a.write(DbPriority::High, |conn| {
            create_work(
                conn,
                "devA",
                make_work_input("Steins;Gate", MediaCategory::Playing, "Visual Novel", None),
            )?;
            Ok(())
        })
        .await
        .unwrap();
        let res_a = ctrl_a.run_sync().await.unwrap();
        assert_eq!(res_a.pushed_generation, Some(1));

        db_b.write(DbPriority::High, |conn| {
            create_work(
                conn,
                "devB",
                make_work_input("Steins;Gate", MediaCategory::Playing, "Visual Novel", None),
            )?;
            Ok(())
        })
        .await
        .unwrap();
        let res_b = ctrl_b.run_sync().await.unwrap();
        assert_eq!(res_b.auto_merged_duplicates, 1);
        assert_eq!(res_b.pushed_generation, Some(2));

        let snap_b = db_b
            .read(|c| get_library_snapshot(c, &LibrarySnapshotRequest::default()))
            .await
            .unwrap();
        assert_eq!(snap_b.works.len(), 1);
    }
}

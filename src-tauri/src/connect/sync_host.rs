use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::Arc;

use axum::body::{Body, Bytes};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use chrono::Utc;
use futures_util::stream::{self, StreamExt};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::Mutex;
use uuid::Uuid;

use crate::covers::CoverStore;
use crate::db::{DbError, DbHandle, DbPriority};
use crate::media_assets::{MediaAssetStore, MAX_MANAGED_UPLOAD_BYTES};
use crate::sync::merge::three_way_merge_with_options;
use crate::sync::snapshot::{
    build_incremental_event_chunks, capture_aggregate_snapshot_conn_with_options,
    compress_json_gzip, decompress_json_gzip, load_local_events_conn,
    materialize_snapshot_to_db_conn_with_options, AggregateSnapshot, EventChunkPayload,
    MediaBlobMeta, SyncManifest, SyncSettingsOptions, SYNC_PROTOCOL_VERSION,
};
use crate::sync::transport::{
    normalize_etag, validate_object_key, RemoteFileMeta, SyncError, SyncNamespace,
};
use crate::sync::{SyncController, SyncMediaPolicy};
use crate::telemetry::rollups::rebuild_stale_rollups;
use crate::telemetry::TelemetryRuntime;
use crate::db::schema::CURRENT_SCHEMA_VERSION;

const MANIFEST_KEY: &str = "manifest.json";
const STREAM_CHUNK_BYTES: usize = 64 * 1024;

#[derive(Clone)]
struct CachedHostState {
    db_write_gen: u64,
    db_analytics_epoch: u64,
    manifest: SyncManifest,
    manifest_bytes: Vec<u8>,
    manifest_etag: String,
    snapshot_key: String,
    snapshot_gz: Vec<u8>,
    snapshot: AggregateSnapshot,
    media_sources: HashMap<String, (PathBuf, MediaBlobMeta)>,
}

#[derive(Default)]
struct HostSyncInner {
    cached: Option<CachedHostState>,
    generation: u64,
    pending_snapshots: HashMap<String, (Vec<u8>, AggregateSnapshot)>,
}

/// Host-side backing store for `/connect/v1/sync/{ns}` and `/connect/v1/sync/{ns}/{key}`.
///
/// Materializes snapshots directly from the Host's live SQLite + `CoverStore` + `MediaAssetStore`
/// on demand (keyed by DB write generation + analytics epoch) and applies incoming Client pushes
/// via `SyncController`'s shared `run_lock` + `three_way_merge_with_options` + `write_internal`.
#[derive(Clone)]
pub struct HostSyncStore {
    app_data_dir: PathBuf,
    db: DbHandle,
    covers: CoverStore,
    media_assets: MediaAssetStore,
    telemetry: TelemetryRuntime,
    sync: SyncController,
    inner: Arc<Mutex<HostSyncInner>>,
}

impl HostSyncStore {
    pub fn new(
        app_data_dir: PathBuf,
        db: DbHandle,
        covers: CoverStore,
        media_assets: MediaAssetStore,
        telemetry: TelemetryRuntime,
        sync: SyncController,
    ) -> Self {
        Self {
            app_data_dir,
            db,
            covers,
            media_assets,
            telemetry,
            sync,
            inner: Arc::new(Mutex::new(HostSyncInner::default())),
        }
    }

    fn host_chunks_dir(&self) -> PathBuf {
        self.app_data_dir.join("connect").join("host_chunks")
    }

    fn sync_settings_opts(&self, sync_preferences: bool, sync_media_servers: bool, sync_jimaku: bool) -> SyncSettingsOptions {
        SyncSettingsOptions {
            sync_preferences,
            sync_media_servers,
            sync_jimaku,
        }
    }

    /// Ensures the cached materialized Host state reflects the latest SQLite writes.
    async fn ensure_fresh_state(
        &self,
        settings_opts: SyncSettingsOptions,
    ) -> Result<CachedHostState, SyncError> {
        let cur_write_gen = self.db.write_generation();
        let cur_epoch = self.db.analytics_epoch();

        {
            let guard = self.inner.lock().await;
            if let Some(ref cached) = guard.cached {
                if cached.db_write_gen == cur_write_gen && cached.db_analytics_epoch == cur_epoch {
                    return Ok(cached.clone());
                }
            }
        }

        let chunks_dir = self.host_chunks_dir();
        let _ = std::fs::create_dir_all(&chunks_dir);

        let existing_index = {
            let guard = self.inner.lock().await;
            guard
                .cached
                .as_ref()
                .map(|c| c.snapshot.event_chunk_index.clone())
                .unwrap_or_default()
        };

        let (mut snapshot, local_events) = self
            .db
            .read(move |conn| {
                let snap = capture_aggregate_snapshot_conn_with_options(
                    conn,
                    existing_index,
                    settings_opts,
                )
                .map_err(|e| DbError::Validation(e.to_string()))?;
                let evs = load_local_events_conn(conn)
                    .map_err(|e| DbError::Validation(e.to_string()))?;
                Ok((snap, evs))
            })
            .await?;

        let media_sources = self
            .sync
            .enrich_snapshot_with_local_media_public(&mut snapshot, SyncMediaPolicy::AutoAll)
            .await?;

        let (chunk_index, new_chunks) = build_incremental_event_chunks(
            &local_events,
            &chunks_dir,
            &snapshot.event_chunk_index,
        )?;
        for (meta, gz_bytes) in new_chunks {
            let chunk_path = chunks_dir.join(format!("{}.json.gz", meta.chunk_sha256));
            if !chunk_path.exists() {
                let _ = std::fs::write(&chunk_path, &gz_bytes);
            }
        }
        snapshot.event_chunk_index = chunk_index;

        let (snapshot_gz, snapshot_sha256) = compress_json_gzip(&snapshot)?;
        let now = Utc::now().timestamp_millis();
        let device_id = self.db.device_id().to_string();

        let mut guard = self.inner.lock().await;
        // If the snapshot hash did not actually change, keep existing generation & snapshot_id!
        if let Some(ref prev) = guard.cached {
            if prev.manifest.snapshot_sha256 == snapshot_sha256 {
                let mut updated = prev.clone();
                updated.db_write_gen = cur_write_gen;
                updated.db_analytics_epoch = cur_epoch;
                updated.media_sources = media_sources;
                guard.cached = Some(updated.clone());
                return Ok(updated);
            }
        }

        guard.generation = guard.generation.saturating_add(1);
        let gen = guard.generation;
        let snapshot_id = Uuid::new_v4().simple().to_string();
        let snap_key = format!("snapshot-{snapshot_id}.json.gz");
        let manifest = SyncManifest {
            sync_protocol_version: SYNC_PROTOCOL_VERSION,
            profile_id: "connect-host".to_string(),
            db_schema_version: CURRENT_SCHEMA_VERSION,
            snapshot_id,
            snapshot_sha256: snapshot_sha256.clone(),
            remote_generation: gen,
            last_writer_device_id: device_id,
            updated_at_ms: now,
        };
        let manifest_bytes = serde_json::to_vec_pretty(&manifest)
            .map_err(|e| SyncError::Transport(format!("Serialize host manifest: {e}")))?;

        let fresh = CachedHostState {
            db_write_gen: cur_write_gen,
            db_analytics_epoch: cur_epoch,
            manifest,
            manifest_bytes,
            manifest_etag: snapshot_sha256,
            snapshot_key: snap_key,
            snapshot_gz,
            snapshot,
            media_sources,
        };
        guard.cached = Some(fresh.clone());
        Ok(fresh)
    }

    pub async fn list_objects(
        &self,
        ns: SyncNamespace,
        settings_opts: SyncSettingsOptions,
    ) -> Result<Vec<RemoteFileMeta>, SyncError> {
        match ns {
            SyncNamespace::State => {
                let state = self.ensure_fresh_state(settings_opts).await?;
                Ok(vec![
                    RemoteFileMeta {
                        key: MANIFEST_KEY.to_string(),
                        size_bytes: state.manifest_bytes.len() as u64,
                        etag: Some(state.manifest_etag.clone()),
                    },
                    RemoteFileMeta {
                        key: state.snapshot_key.clone(),
                        size_bytes: state.snapshot_gz.len() as u64,
                        etag: Some(state.manifest.snapshot_sha256.clone()),
                    },
                ])
            }
            SyncNamespace::Events => {
                let _ = self.ensure_fresh_state(settings_opts).await?;
                let dir = self.host_chunks_dir();
                let mut out = Vec::new();
                if let Ok(entries) = std::fs::read_dir(&dir) {
                    for entry in entries.flatten() {
                        if let Some(name) = entry.file_name().to_str() {
                            if name.ends_with(".json.gz") {
                                let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
                                out.push(RemoteFileMeta {
                                    key: name.to_string(),
                                    size_bytes: size,
                                    etag: Some(name.trim_end_matches(".json.gz").to_string()),
                                });
                            }
                        }
                    }
                }
                Ok(out)
            }
            SyncNamespace::Covers => {
                let covers = self.covers.clone();
                let list = tokio::task::spawn_blocking(move || covers.list_all_covers())
                    .await
                    .map_err(|e| SyncError::Transport(format!("Cover scan failed: {e}")))?
                    .map_err(|e| SyncError::Transport(format!("Cover scan failed: {e}")))?;
                Ok(list
                    .into_iter()
                    .map(|(sha, _, bytes)| RemoteFileMeta {
                        key: sha.clone(),
                        size_bytes: bytes.len() as u64,
                        etag: Some(sha),
                    })
                    .collect())
            }
            SyncNamespace::Media => {
                let state = self.ensure_fresh_state(settings_opts).await?;
                let mut by_key: BTreeMap<String, RemoteFileMeta> = BTreeMap::new();
                for (key, (_, meta)) in &state.media_sources {
                    by_key.insert(
                        key.clone(),
                        RemoteFileMeta {
                            key: key.clone(),
                            size_bytes: meta.size_bytes,
                            etag: Some(meta.sha256.clone()),
                        },
                    );
                }
                // Also include managed blobs directly present in MediaAssetStore.
                if let Ok(entries) = std::fs::read_dir(self.media_assets.dir()) {
                    for entry in entries.flatten() {
                        if let Some(name) = entry.file_name().to_str() {
                            if name.starts_with('.') {
                                continue;
                            }
                            if let Some((sha, ext)) = name.split_once('.') {
                                if sha.len() == 64
                                    && matches!(ext, "epub" | "cbz" | "zip" | "mokuro")
                                {
                                    let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
                                    by_key.entry(name.to_string()).or_insert(RemoteFileMeta {
                                        key: name.to_string(),
                                        size_bytes: size,
                                        etag: Some(sha.to_string()),
                                    });
                                }
                            }
                        }
                    }
                }
                Ok(by_key.into_values().collect())
            }
        }
    }

    pub async fn get_object_response(
        &self,
        ns: SyncNamespace,
        raw_key: &str,
        settings_opts: SyncSettingsOptions,
    ) -> Response {
        let key = match validate_object_key(raw_key) {
            Ok(k) => k.to_string(),
            Err(e) => return (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
        };

        match ns {
            SyncNamespace::State => {
                let state = match self.ensure_fresh_state(settings_opts).await {
                    Ok(s) => s,
                    Err(e) => {
                        return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response();
                    }
                };
                if key == MANIFEST_KEY {
                    return Response::builder()
                        .status(StatusCode::OK)
                        .header(header::CONTENT_TYPE, "application/json")
                        .header(header::ETAG, format!("\"{}\"", state.manifest_etag))
                        .body(Body::from(state.manifest_bytes))
                        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response());
                }
                if key == state.snapshot_key {
                    return Response::builder()
                        .status(StatusCode::OK)
                        .header(header::CONTENT_TYPE, "application/gzip")
                        .header(
                            header::ETAG,
                            format!("\"{}\"", state.manifest.snapshot_sha256),
                        )
                        .body(Body::from(state.snapshot_gz))
                        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response());
                }
                let guard = self.inner.lock().await;
                if let Some((gz, _)) = guard.pending_snapshots.get(&key) {
                    return Response::builder()
                        .status(StatusCode::OK)
                        .header(header::CONTENT_TYPE, "application/gzip")
                        .body(Body::from(gz.clone()))
                        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response());
                }
                StatusCode::NOT_FOUND.into_response()
            }
            SyncNamespace::Events => {
                let path = self.host_chunks_dir().join(&key);
                let alt_path = self
                    .app_data_dir
                    .join("sync")
                    .join("chunks")
                    .join(format!("kyaru-events-{key}"));
                let target = if path.is_file() {
                    path
                } else if alt_path.is_file() {
                    alt_path
                } else {
                    return StatusCode::NOT_FOUND.into_response();
                };
                match tokio::fs::read(&target).await {
                    Ok(bytes) => Response::builder()
                        .status(StatusCode::OK)
                        .header(header::CONTENT_TYPE, "application/gzip")
                        .header(
                            header::ETAG,
                            format!("\"{}\"", key.trim_end_matches(".json.gz")),
                        )
                        .body(Body::from(bytes))
                        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response()),
                    Err(_) => StatusCode::NOT_FOUND.into_response(),
                }
            }
            SyncNamespace::Covers => {
                let covers = self.covers.clone();
                let sha = key.clone();
                let found = tokio::task::spawn_blocking(move || covers.read_cover(&sha))
                    .await
                    .ok()
                    .and_then(|r| r.ok())
                    .flatten();
                match found {
                    Some((bytes, mime)) => Response::builder()
                        .status(StatusCode::OK)
                        .header(header::CONTENT_TYPE, mime)
                        .header(header::ETAG, format!("\"{key}\""))
                        .body(Body::from(bytes))
                        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response()),
                    None => StatusCode::NOT_FOUND.into_response(),
                }
            }
            SyncNamespace::Media => {
                let state = match self.ensure_fresh_state(settings_opts).await {
                    Ok(s) => s,
                    Err(e) => {
                        return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response();
                    }
                };
                let target_path = state
                    .media_sources
                    .get(&key)
                    .map(|(p, _)| p.clone())
                    .or_else(|| {
                        let managed = self.media_assets.dir().join(&key);
                        managed.is_file().then_some(managed)
                    });
                let Some(path) = target_path else {
                    return StatusCode::NOT_FOUND.into_response();
                };
                let file = match tokio::fs::File::open(&path).await {
                    Ok(f) => f,
                    Err(_) => return StatusCode::NOT_FOUND.into_response(),
                };
                let len = file.metadata().await.map(|m| m.len()).unwrap_or(0);
                let body_stream = stream::try_unfold(file, |mut f| async move {
                    let mut buf = vec![0u8; STREAM_CHUNK_BYTES];
                    let n = f.read(&mut buf).await?;
                    if n == 0 {
                        Ok::<_, std::io::Error>(None)
                    } else {
                        buf.truncate(n);
                        Ok(Some((Bytes::from(buf), f)))
                    }
                });
                Response::builder()
                    .status(StatusCode::OK)
                    .header(header::CONTENT_TYPE, "application/octet-stream")
                    .header(header::CONTENT_LENGTH, len.to_string())
                    .header(header::ETAG, format!("\"{key}\""))
                    .body(Body::from_stream(body_stream))
                    .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
            }
        }
    }

    pub async fn put_object_response(
        &self,
        ns: SyncNamespace,
        raw_key: &str,
        headers: &HeaderMap,
        body: Body,
        settings_opts: SyncSettingsOptions,
    ) -> Response {
        let key = match validate_object_key(raw_key) {
            Ok(k) => k.to_string(),
            Err(e) => return (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
        };

        // Stream media uploads directly to a staged file on disk to avoid buffering large manga CBZs in RAM.
        if ns == SyncNamespace::Media {
            return self.handle_media_upload(&key, body).await;
        }

        let bytes = match axum::body::to_bytes(body, 64 * 1024 * 1024).await {
            Ok(b) => b.to_vec(),
            Err(e) => {
                return (
                    StatusCode::PAYLOAD_TOO_LARGE,
                    format!("Sync upload body too large or unreadable: {e}"),
                )
                    .into_response();
            }
        };

        match ns {
            SyncNamespace::Covers => {
                if key.len() != 64 {
                    return (StatusCode::BAD_REQUEST, "Invalid cover sha256 key").into_response();
                }
                let actual = hex::encode(Sha256::digest(&bytes));
                if actual != key {
                    return (StatusCode::BAD_REQUEST, "Cover SHA-256 mismatch").into_response();
                }
                if let Err(e) = CoverStore::validate_image_bytes(&bytes) {
                    return (StatusCode::BAD_REQUEST, format!("Invalid cover image: {e}"))
                        .into_response();
                }
                let covers = self.covers.clone();
                let res = tokio::task::spawn_blocking(move || covers.store_bytes(&bytes)).await;
                match res {
                    Ok(Ok(_)) => Response::builder()
                        .status(StatusCode::OK)
                        .header(header::ETAG, format!("\"{key}\""))
                        .body(Body::empty())
                        .unwrap_or_else(|_| StatusCode::OK.into_response()),
                    Ok(Err(e)) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
                    Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
                }
            }
            SyncNamespace::Events => {
                let expected_sha = key.trim_end_matches(".json.gz");
                if let Err(e) =
                    decompress_json_gzip::<EventChunkPayload>(&bytes, Some(expected_sha))
                {
                    return (StatusCode::BAD_REQUEST, format!("Invalid event chunk: {e}"))
                        .into_response();
                }
                let dir = self.host_chunks_dir();
                if let Err(e) = std::fs::create_dir_all(&dir) {
                    return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response();
                }
                let path = dir.join(&key);
                let tmp = dir.join(format!(".tmp-{}-{key}", Uuid::new_v4().simple()));
                if let Err(e) = std::fs::write(&tmp, &bytes).and_then(|_| std::fs::rename(&tmp, &path))
                {
                    let _ = std::fs::remove_file(&tmp);
                    return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response();
                }
                Response::builder()
                    .status(StatusCode::OK)
                    .header(header::ETAG, format!("\"{expected_sha}\""))
                    .body(Body::empty())
                    .unwrap_or_else(|_| StatusCode::OK.into_response())
            }
            SyncNamespace::State => {
                if key == MANIFEST_KEY {
                    let expected_etag = headers
                        .get(header::IF_MATCH)
                        .and_then(|v| v.to_str().ok())
                        .map(normalize_etag);
                    return self
                        .handle_manifest_commit(&bytes, expected_etag.as_deref(), settings_opts)
                        .await;
                }
                if key.starts_with("snapshot-") && key.ends_with(".json.gz") {
                    let snap: AggregateSnapshot = match decompress_json_gzip(&bytes, None) {
                        Ok(s) => s,
                        Err(e) => {
                            return (
                                StatusCode::BAD_REQUEST,
                                format!("Invalid snapshot payload: {e}"),
                            )
                                .into_response();
                        }
                    };
                    if snap.protocol_version > SYNC_PROTOCOL_VERSION
                        || snap.db_schema_version > CURRENT_SCHEMA_VERSION
                    {
                        return (
                            StatusCode::CONFLICT,
                            "Snapshot protocol or schema version too new for Host",
                        )
                            .into_response();
                    }
                    let etag = hex::encode(Sha256::digest(&bytes));
                    let mut guard = self.inner.lock().await;
                    if guard.pending_snapshots.len() >= 8 {
                        guard.pending_snapshots.clear();
                    }
                    guard.pending_snapshots.insert(key, (bytes, snap));
                    return Response::builder()
                        .status(StatusCode::OK)
                        .header(header::ETAG, format!("\"{etag}\""))
                        .body(Body::empty())
                        .unwrap_or_else(|_| StatusCode::OK.into_response());
                }
                (StatusCode::BAD_REQUEST, "Unsupported state key").into_response()
            }
            SyncNamespace::Media => unreachable!(),
        }
    }

    async fn handle_media_upload(&self, key: &str, body: Body) -> Response {
        let Some((sha_part, ext)) = key.split_once('.') else {
            return (StatusCode::BAD_REQUEST, "Media key must be <sha256>.<ext>").into_response();
        };
        if sha_part.len() != 64
            || !sha_part
                .bytes()
                .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
            || !matches!(ext, "epub" | "cbz" | "zip" | "mokuro")
        {
            return (StatusCode::BAD_REQUEST, "Invalid media blob key").into_response();
        }

        let tmp = self.media_assets.temp_staging_path(ext);
        let mut file = match tokio::fs::File::create(&tmp).await {
            Ok(f) => f,
            Err(e) => {
                return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response();
            }
        };
        let mut hasher = Sha256::new();
        let mut total = 0u64;
        let mut data_stream = body.into_data_stream();

        while let Some(chunk_res) = data_stream.next().await {
            let chunk = match chunk_res {
                Ok(c) => c,
                Err(e) => {
                    let _ = tokio::fs::remove_file(&tmp).await;
                    return (StatusCode::BAD_REQUEST, format!("Upload stream error: {e}"))
                        .into_response();
                }
            };
            total = total.saturating_add(chunk.len() as u64);
            if total > MAX_MANAGED_UPLOAD_BYTES as u64 {
                let _ = tokio::fs::remove_file(&tmp).await;
                return (StatusCode::PAYLOAD_TOO_LARGE, "Media blob exceeds size cap")
                    .into_response();
            }
            hasher.update(&chunk);
            if let Err(e) = file.write_all(&chunk).await {
                let _ = tokio::fs::remove_file(&tmp).await;
                return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response();
            }
        }
        if let Err(e) = file.flush().await {
            let _ = tokio::fs::remove_file(&tmp).await;
            return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response();
        }
        drop(file);

        let actual_sha = hex::encode(hasher.finalize());
        if actual_sha != sha_part {
            let _ = tokio::fs::remove_file(&tmp).await;
            return (StatusCode::BAD_REQUEST, "Media blob SHA-256 mismatch").into_response();
        }
        if let Err(e) = self
            .media_assets
            .commit_staged_file(key, &tmp, &actual_sha, total)
        {
            let _ = tokio::fs::remove_file(&tmp).await;
            return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response();
        }

        Response::builder()
            .status(StatusCode::OK)
            .header(header::ETAG, format!("\"{actual_sha}\""))
            .body(Body::empty())
            .unwrap_or_else(|_| StatusCode::OK.into_response())
    }

    async fn handle_manifest_commit(
        &self,
        bytes: &[u8],
        expected_etag: Option<&str>,
        settings_opts: SyncSettingsOptions,
    ) -> Response {
        // Serialize against Host's own Cloud Sync using the shared SyncController run_lock!
        let _sync_guard = self.sync.lock_sync_run().await;

        let incoming_manifest: SyncManifest = match serde_json::from_slice(bytes) {
            Ok(m) => m,
            Err(e) => {
                return (StatusCode::BAD_REQUEST, format!("Invalid manifest JSON: {e}"))
                    .into_response();
            }
        };
        if incoming_manifest.sync_protocol_version > SYNC_PROTOCOL_VERSION
            || incoming_manifest.db_schema_version > CURRENT_SCHEMA_VERSION
        {
            return (
                StatusCode::CONFLICT,
                "Manifest protocol or schema version too new for Host",
            )
                .into_response();
        }

        let current_state = match self.ensure_fresh_state(settings_opts).await {
            Ok(s) => s,
            Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
        };

        if let Some(exp) = expected_etag {
            if exp != current_state.manifest_etag {
                return (
                    StatusCode::PRECONDITION_FAILED,
                    "Host state changed concurrently (CAS race lost)",
                )
                    .into_response();
            }
        }

        let snap_key = format!("snapshot-{}.json.gz", incoming_manifest.snapshot_id);
        let staged = {
            let mut guard = self.inner.lock().await;
            guard.pending_snapshots.remove(&snap_key)
        };
        let Some((incoming_gz, incoming_snap)) = staged else {
            return (
                StatusCode::BAD_REQUEST,
                format!("Referenced snapshot '{snap_key}' was not uploaded before manifest commit"),
            )
                .into_response();
        };

        // Load all events from referenced chunks + local DB so Host DB receives newly pushed client events.
        let mut combined_events = match self
            .db
            .read(|conn| {
                load_local_events_conn(conn).map_err(|e| DbError::Validation(e.to_string()))
            })
            .await
        {
            Ok(e) => e,
            Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
        };

        let chunks_dir = self.host_chunks_dir();
        let mut chunk_events = EventChunkPayload::default();
        for sha in incoming_snap.event_chunk_index.keys() {
            let p = chunks_dir.join(format!("{sha}.json.gz"));
            if let Ok(gz) = std::fs::read(&p) {
                if let Ok(payload) = decompress_json_gzip::<EventChunkPayload>(&gz, Some(sha)) {
                    chunk_events.reading_events.extend(payload.reading_events);
                    chunk_events.reading_breaks.extend(payload.reading_breaks);
                    chunk_events.lookup_events.extend(payload.lookup_events);
                    chunk_events.mining_events.extend(payload.mining_events);
                }
            }
        }

        // Merge Host's live state with incoming snapshot cleanly using three_way_merge_with_options.
        let outcome = three_way_merge_with_options(
            Some(&current_state.snapshot),
            &current_state.snapshot,
            &incoming_snap,
            settings_opts,
        );
        let final_snap = outcome.merged;
        combined_events = crate::sync::orchestrator::merge_event_payloads_public(
            &combined_events,
            &chunk_events,
            &final_snap.works,
        );

        let host_changed = final_snap != current_state.snapshot
            || !chunk_events.reading_events.is_empty()
            || !chunk_events.reading_breaks.is_empty()
            || !chunk_events.lookup_events.is_empty()
            || !chunk_events.mining_events.is_empty();

        if host_changed {
            let snap_for_db = final_snap.clone();
            let ev_for_db = combined_events.clone();
            if let Err(e) = self
                .db
                .write_internal(DbPriority::High, move |conn| {
                    materialize_snapshot_to_db_conn_with_options(
                        conn,
                        &snap_for_db,
                        &ev_for_db,
                        None,
                        false,
                        settings_opts,
                    )
                    .map_err(|err| DbError::Validation(err.to_string()))?;
                    Ok(())
                })
                .await
            {
                return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response();
            }

            // Reconcile any newly uploaded EPUB/Manga/Mokuro blobs already in Host's MediaAssetStore.
            let _ = self
                .sync
                .bind_already_present_managed_media(&final_snap)
                .await;

            // Mark Cloud Sync dirty on Host so Host pushes Client's changes up to Cloud on next Cloud Sync!
            let _ = self.db.set_sync_dirty_persisted().await;

            self.telemetry.reset_cache();
            let _ = rebuild_stale_rollups(&self.db).await;
            if let Some(worker) = self.telemetry.nlp_worker() {
                worker.spawn_drain_untokenized();
            }
            self.sync.emit_sync_completed_public();
        }

        // Update HostStateCache with the exact applied snapshot and post-apply DB generation
        // so the Client's next sync sees identical snapshot_sha256 -> zero infinite push loop!
        let post_write_gen = self.db.write_generation();
        let post_epoch = self.db.analytics_epoch();
        let mut refreshed_snap = final_snap;
        let media_sources = self
            .sync
            .enrich_snapshot_with_local_media_public(&mut refreshed_snap, SyncMediaPolicy::AutoAll)
            .await
            .unwrap_or_default();

        let (final_gz, final_sha) = if refreshed_snap == incoming_snap {
            (incoming_gz, incoming_manifest.snapshot_sha256.clone())
        } else {
            compress_json_gzip(&refreshed_snap).unwrap_or((incoming_gz, incoming_manifest.snapshot_sha256.clone()))
        };

        let mut guard = self.inner.lock().await;
        guard.generation = guard
            .generation
            .max(incoming_manifest.remote_generation)
            .saturating_add(0);
        let mut stored_manifest = incoming_manifest.clone();
        stored_manifest.snapshot_sha256 = final_sha.clone();
        let stored_manifest_bytes =
            serde_json::to_vec_pretty(&stored_manifest).unwrap_or_else(|_| bytes.to_vec());

        guard.cached = Some(CachedHostState {
            db_write_gen: post_write_gen,
            db_analytics_epoch: post_epoch,
            manifest: stored_manifest,
            manifest_bytes: stored_manifest_bytes,
            manifest_etag: final_sha.clone(),
            snapshot_key: snap_key,
            snapshot_gz: final_gz,
            snapshot: refreshed_snap,
            media_sources,
        });

        Response::builder()
            .status(StatusCode::OK)
            .header(header::ETAG, format!("\"{final_sha}\""))
            .body(Body::empty())
            .unwrap_or_else(|_| StatusCode::OK.into_response())
    }

    pub fn build_list_json_response(items: Vec<RemoteFileMeta>) -> Response {
        (StatusCode::OK, Json(items)).into_response()
    }

    pub fn settings_opts(&self, sync_preferences: bool, sync_media_servers: bool, sync_jimaku: bool) -> SyncSettingsOptions {
        self.sync_settings_opts(sync_preferences, sync_media_servers, sync_jimaku)
    }
}

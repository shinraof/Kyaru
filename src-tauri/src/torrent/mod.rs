//! Desktop-only BitTorrent downloads for the Watch tab, powered by the pure-Rust
//! `librqbit` engine.
//!
//! Design notes (clean-room; behaviours inspired by Fushi's audit, no code reused):
//! * One lazily started `librqbit::Session` per app process with fast-resume +
//!   JSON session persistence under `<app_data>/torrents/session`.
//! * Uploading is compiled out (`disable-upload`) and torrents are paused as soon
//!   as they finish, so Kyaru never seeds.
//! * Kyaru-side job metadata (which torrent file feeds which unit) lives in a
//!   device-local `jobs.json`, never in `kyaru.db`, so it is excluded from sync.
//! * Units are bound to the final on-disk path at import time; while a file is
//!   still incomplete the `kyaru-media://` handler streams it through
//!   `librqbit::FileStream`, which prioritises the pieces under the playhead.

pub mod episodes;
pub mod nyaa;
#[cfg(test)]
mod e2e_tests;

use std::collections::{HashMap, HashSet};
use std::net::Ipv6Addr;
use std::num::NonZeroU32;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use base64::Engine;
use librqbit::api::TorrentIdOrHash;
use librqbit::dht::{DhtPersistenceConfig, Id20};
use librqbit::limits::LimitsConfig;
use librqbit::{
    AddTorrent, AddTorrentOptions, AddTorrentResponse, DhtSessionConfig, ListenerOptions,
    ManagedTorrent, Session, SessionOptions, SessionPersistenceConfig,
};
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use tokio::sync::{broadcast, Mutex as AsyncMutex};

use crate::db::error::DbError;
use crate::db::library::{create_work, get_work_detail, upsert_unit};
use crate::db::models::{
    CreateWorkInput, MediaCategory, TrackingStatus, UnitKind, UpsertUnitInput, WorkStatus,
};
use crate::db::priority_writer::{DbHandle, DbPriority};
use crate::media_assets::{
    bind_unit_local_path, bind_unit_local_path_conn, unbind_unit_media_asset_conn, MediaAssetStore,
};
use crate::remote_fetch::{fetch_public_bytes, FetchMethod};

use episodes::{
    classify_file, clean_release_title, detect_episode_number, episode_label, pair_subtitles,
    TorrentFileKind,
};

const METADATA_TIMEOUT_SECS: u64 = 120;
const STREAM_READ_TIMEOUT_SECS: u64 = 90;
const MAX_TORRENT_FILE_BYTES: usize = 10 * 1024 * 1024;
const MAX_SUBTITLE_BYTES: u64 = 20 * 1024 * 1024;
const MAX_PENDING_INSPECTIONS: usize = 16;
const TICK_INTERVAL_MS: u64 = 2000;

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

fn engine_err(e: impl std::fmt::Display) -> DbError {
    DbError::Validation(format!("Torrent engine: {e:#}"))
}

// =========================================================================
// Public DTOs
// =========================================================================

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TorrentSettings {
    /// Absolute download folder. `None` = `<app_data>/torrents/downloads`.
    #[serde(default)]
    pub download_dir: Option<String>,
    /// Session download cap in KiB/s (0 = unlimited).
    #[serde(default)]
    pub download_limit_kbps: u32,
    /// Max connected peers per torrent (0 = engine default).
    #[serde(default)]
    pub max_peers: u32,
    /// TCP listen port (0 = random).
    #[serde(default)]
    pub listen_port: u16,
    #[serde(default = "default_true")]
    pub dht_enabled: bool,
}

fn default_true() -> bool {
    true
}

impl Default for TorrentSettings {
    fn default() -> Self {
        Self {
            download_dir: None,
            download_limit_kbps: 0,
            max_peers: 0,
            listen_port: 0,
            dht_enabled: true,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum TorrentMode {
    Stream,
    Download,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct InspectTorrentInput {
    #[serde(default)]
    pub magnet: Option<String>,
    #[serde(default)]
    pub torrent_url: Option<String>,
    #[serde(default)]
    pub torrent_base64: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TorrentInspectFile {
    pub index: usize,
    pub path: String,
    pub size: u64,
    pub kind: TorrentFileKind,
    pub episode: Option<f64>,
    pub paired_subtitle_index: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TorrentInspectResult {
    pub info_hash: String,
    pub name: String,
    pub suggested_title: String,
    pub total_bytes: u64,
    pub files: Vec<TorrentInspectFile>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportTorrentInput {
    pub info_hash: String,
    pub mode: TorrentMode,
    #[serde(default)]
    pub work_title: Option<String>,
    #[serde(default)]
    pub work_uid: Option<String>,
    pub selected_file_indices: Vec<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportTorrentResult {
    pub info_hash: String,
    pub work_uid: String,
    pub unit_uids: Vec<String>,
    pub first_unit_uid: Option<String>,
    pub mode: TorrentMode,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TorrentFileSnapshot {
    pub file_index: usize,
    pub rel_path: String,
    pub kind: TorrentFileKind,
    pub unit_uid: Option<String>,
    pub size: u64,
    pub downloaded: u64,
    pub complete: bool,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum TorrentJobState {
    Offline,
    Initializing,
    Downloading,
    Paused,
    Completed,
    Error,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TorrentJobSnapshot {
    pub info_hash: String,
    pub name: String,
    pub work_uid: String,
    pub work_title: String,
    pub mode: TorrentMode,
    pub state: TorrentJobState,
    pub progress: f64,
    pub downloaded_bytes: u64,
    pub total_bytes: u64,
    pub download_speed_bps: u64,
    pub eta_seconds: Option<u64>,
    pub error: Option<String>,
    pub added_at: i64,
    pub completed_at: Option<i64>,
    pub files: Vec<TorrentFileSnapshot>,
}

// =========================================================================
// Device-local persistence
// =========================================================================

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
struct TorrentJobFile {
    file_index: usize,
    rel_path: String,
    abs_path: String,
    size: u64,
    kind: TorrentFileKind,
    #[serde(default)]
    unit_uid: Option<String>,
    #[serde(default)]
    finalized: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
struct TorrentJob {
    info_hash: String,
    name: String,
    work_uid: String,
    work_title: String,
    mode: TorrentMode,
    added_at: i64,
    #[serde(default)]
    completed_at: Option<i64>,
    #[serde(default)]
    user_paused: bool,
    files: Vec<TorrentJobFile>,
}

fn read_json<T: for<'de> Deserialize<'de> + Default>(path: &Path) -> T {
    std::fs::read(path)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

fn write_json_atomic<T: Serialize>(path: &Path, value: &T) -> Result<(), DbError> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("json.tmp");
    let bytes = serde_json::to_vec_pretty(value)
        .map_err(|e| DbError::Validation(format!("serialize: {e}")))?;
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

/// Joins a torrent-relative path onto `root`, rejecting traversal components.
pub fn safe_join(root: &Path, rel: &Path) -> Option<PathBuf> {
    let mut out = root.to_path_buf();
    let mut any = false;
    for c in rel.components() {
        match c {
            Component::Normal(seg) => {
                out.push(seg);
                any = true;
            }
            Component::CurDir => {}
            _ => return None,
        }
    }
    any.then_some(out)
}

pub fn normalize_magnet(raw: &str) -> Result<String, DbError> {
    let t = raw.trim();
    if t.len() == 40 && t.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Ok(format!("magnet:?xt=urn:btih:{}", t.to_ascii_lowercase()));
    }
    if !t.starts_with("magnet:?") {
        return Err(DbError::Validation(
            "Expected a magnet link (magnet:?xt=urn:btih:…) or a 40-character info hash".into(),
        ));
    }
    if !t.contains("xt=urn:btih:") && !t.contains("xt=urn:btmh:") {
        return Err(DbError::Validation("Magnet link is missing its info hash".into()));
    }
    Ok(t.to_string())
}

// =========================================================================
// Controller
// =========================================================================

struct PendingTorrent {
    torrent_bytes: Vec<u8>,
    name: String,
    /// `(relative_path, len, is_padding)` — 1:1 indexed with `librqbit`'s `file_id`.
    files: Vec<(String, u64, bool)>,
    seen_peers: Vec<std::net::SocketAddr>,
    inserted_at: i64,
}

struct Inner {
    root: PathBuf,
    db: DbHandle,
    media: MediaAssetStore,
    session: AsyncMutex<Option<Arc<Session>>>,
    jobs: StdMutex<Vec<TorrentJob>>,
    pending: StdMutex<HashMap<String, PendingTorrent>>,
    settings: StdMutex<TorrentSettings>,
    events: broadcast::Sender<Vec<TorrentJobSnapshot>>,
    ticker_running: std::sync::atomic::AtomicBool,
}

#[derive(Clone)]
pub struct TorrentController {
    inner: Arc<Inner>,
}

impl TorrentController {
    pub fn new(root: PathBuf, db: DbHandle, media: MediaAssetStore) -> Self {
        let jobs: Vec<TorrentJob> = read_json(&root.join("jobs.json"));
        let settings: TorrentSettings = read_json(&root.join("settings.json"));
        let (events, _) = broadcast::channel(16);
        Self {
            inner: Arc::new(Inner {
                root,
                db,
                media,
                session: AsyncMutex::new(None),
                jobs: StdMutex::new(jobs),
                pending: StdMutex::new(HashMap::new()),
                settings: StdMutex::new(settings),
                events,
                ticker_running: std::sync::atomic::AtomicBool::new(false),
            }),
        }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Vec<TorrentJobSnapshot>> {
        self.inner.events.subscribe()
    }

    /// Resumes the engine at startup only when unfinished, unpaused jobs exist.
    pub async fn resume_on_startup(&self) {
        let needs_engine = self
            .inner
            .jobs
            .lock()
            .map(|j| j.iter().any(|job| job.completed_at.is_none() && !job.user_paused))
            .unwrap_or(false);
        if needs_engine {
            let _ = self.ensure_session().await;
        }
    }

    fn download_dir(&self) -> PathBuf {
        let settings = self.settings();
        settings
            .download_dir
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| self.inner.root.join("downloads"))
    }

    pub fn settings(&self) -> TorrentSettings {
        self.inner.settings.lock().map(|s| s.clone()).unwrap_or_default()
    }

    pub async fn update_settings(&self, next: TorrentSettings) -> Result<TorrentSettings, DbError> {
        if let Some(dir) = next.download_dir.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            let p = Path::new(dir);
            if !p.is_absolute() {
                return Err(DbError::Validation("Download folder must be an absolute path".into()));
            }
        }
        let prev = self.settings();
        write_json_atomic(&self.inner.root.join("settings.json"), &next)?;
        if let Ok(mut s) = self.inner.settings.lock() {
            *s = next.clone();
        }
        let restart_needed = prev.download_dir != next.download_dir
            || prev.listen_port != next.listen_port
            || prev.dht_enabled != next.dht_enabled
            || prev.max_peers != next.max_peers;
        let mut guard = self.inner.session.lock().await;
        if let Some(session) = guard.as_ref() {
            session
                .ratelimits
                .set_download_bps(NonZeroU32::new(next.download_limit_kbps.saturating_mul(1024)));
            if restart_needed {
                session.stop().await;
                *guard = None;
            }
        }
        drop(guard);
        if restart_needed {
            self.resume_on_startup().await;
        }
        Ok(next)
    }

    async fn ensure_session(&self) -> Result<Arc<Session>, DbError> {
        let mut guard = self.inner.session.lock().await;
        if let Some(s) = guard.as_ref() {
            return Ok(s.clone());
        }
        let settings = self.settings();
        let download_dir = self.download_dir();
        std::fs::create_dir_all(&download_dir)?;
        let download_dir = std::fs::canonicalize(&download_dir)?;
        let session_dir = self.inner.root.join("session");
        std::fs::create_dir_all(&session_dir)?;

        let opts = SessionOptions {
            dht: settings.dht_enabled.then(|| DhtSessionConfig {
                bootstrap_addrs: None,
                port: None,
                persistence: Some(DhtPersistenceConfig {
                    dump_interval: None,
                    config_filename: Some(self.inner.root.join("dht.json")),
                }),
            }),
            fastresume: true,
            persistence: Some(SessionPersistenceConfig::Json {
                folder: Some(session_dir),
            }),
            listen: Some(ListenerOptions {
                listen_addr: (Ipv6Addr::UNSPECIFIED, settings.listen_port).into(),
                ..Default::default()
            }),
            ratelimits: LimitsConfig {
                upload_bps: None,
                download_bps: NonZeroU32::new(settings.download_limit_kbps.saturating_mul(1024)),
            },
            peer_limit: (settings.max_peers > 0).then_some(settings.max_peers as usize),
            disable_upload: true,
            ..Default::default()
        };
        let session = Session::new_with_opts(download_dir, opts)
            .await
            .map_err(engine_err)?;
        *guard = Some(session.clone());
        drop(guard);
        self.spawn_ticker();
        Ok(session)
    }

    async fn current_session(&self) -> Option<Arc<Session>> {
        self.inner.session.lock().await.clone()
    }

    fn find_handle(session: &Session, info_hash: &str) -> Option<Arc<ManagedTorrent>> {
        let target = info_hash.to_ascii_lowercase();
        session.with_torrents(|iter| {
            for (_, t) in iter {
                if t.info_hash().as_string() == target {
                    return Some(t.clone());
                }
            }
            None
        })
    }

    fn persist_jobs(&self) {
        if let Ok(jobs) = self.inner.jobs.lock() {
            let _ = write_json_atomic(&self.inner.root.join("jobs.json"), &*jobs);
        }
    }

    // ---------------------------------------------------------------------
    // Inspect
    // ---------------------------------------------------------------------

    pub async fn inspect(&self, input: InspectTorrentInput) -> Result<TorrentInspectResult, DbError> {
        let add: AddTorrent<'static> = if let Some(b64) =
            input.torrent_base64.as_deref().filter(|s| !s.trim().is_empty())
        {
            let bytes = base64::engine::general_purpose::STANDARD
                .decode(b64.trim())
                .map_err(|e| DbError::Validation(format!("Invalid .torrent payload: {e}")))?;
            if bytes.len() > MAX_TORRENT_FILE_BYTES {
                return Err(DbError::Validation(".torrent file is too large".into()));
            }
            AddTorrent::from_bytes(bytes)
        } else if let Some(url) = input.torrent_url.as_deref().filter(|s| !s.trim().is_empty()) {
            let bytes = fetch_public_bytes(url.trim(), FetchMethod::Get, None, None, MAX_TORRENT_FILE_BYTES)
                .await
                .map_err(|e| DbError::Validation(format!("Failed to download .torrent: {e}")))?;
            AddTorrent::from_bytes(bytes)
        } else if let Some(m) = input.magnet.as_deref().filter(|s| !s.trim().is_empty()) {
            AddTorrent::from_url(normalize_magnet(m)?)
        } else {
            return Err(DbError::Validation("Provide a magnet link or a .torrent file".into()));
        };

        let session = self.ensure_session().await?;
        let resp = tokio::time::timeout(
            Duration::from_secs(METADATA_TIMEOUT_SECS),
            session.add_torrent(
                add,
                Some(AddTorrentOptions {
                    list_only: true,
                    ..Default::default()
                }),
            ),
        )
        .await
        .map_err(|_| DbError::Validation("Timed out fetching torrent metadata from peers".into()))?
        .map_err(engine_err)?;

        let (info_hash, pending) = match resp {
            AddTorrentResponse::ListOnly(r) => {
                let name = r
                    .info
                    .name()
                    .map(|n| n.into_owned())
                    .unwrap_or_else(|| r.info_hash.as_string());
                let files = r
                    .info
                    .iter_file_details()
                    .map(|fd| {
                        (
                            fd.filename.to_pathbuf().to_string_lossy().replace('\\', "/"),
                            fd.len,
                            fd.attrs().padding,
                        )
                    })
                    .collect::<Vec<_>>();
                (
                    r.info_hash.as_string(),
                    PendingTorrent {
                        torrent_bytes: r.torrent_bytes.to_vec(),
                        name,
                        files,
                        seen_peers: r.seen_peers,
                        inserted_at: now_ms(),
                    },
                )
            }
            AddTorrentResponse::AlreadyManaged(_, h) | AddTorrentResponse::Added(_, h) => {
                let (bytes, name, files) = h
                    .with_metadata(|m| {
                        let name = m.info.name().map(|n| n.into_owned()).unwrap_or_default();
                        let files = m
                            .file_infos
                            .iter()
                            .map(|f| {
                                (
                                    f.relative_filename.to_string_lossy().replace('\\', "/"),
                                    f.len,
                                    f.attrs.padding,
                                )
                            })
                            .collect::<Vec<_>>();
                        (m.torrent_bytes.to_vec(), name, files)
                    })
                    .map_err(engine_err)?;
                (
                    h.info_hash().as_string(),
                    PendingTorrent {
                        torrent_bytes: bytes,
                        name,
                        files,
                        seen_peers: Vec::new(),
                        inserted_at: now_ms(),
                    },
                )
            }
        };

        let result = build_inspect_result(&info_hash, &pending.name, &pending.files);
        if let Ok(mut map) = self.inner.pending.lock() {
            if map.len() >= MAX_PENDING_INSPECTIONS {
                if let Some(oldest) = map
                    .iter()
                    .min_by_key(|(_, p)| p.inserted_at)
                    .map(|(k, _)| k.clone())
                {
                    map.remove(&oldest);
                }
            }
            map.insert(info_hash, pending);
        }
        Ok(result)
    }

    // ---------------------------------------------------------------------
    // Import
    // ---------------------------------------------------------------------

    pub async fn import(&self, input: ImportTorrentInput) -> Result<ImportTorrentResult, DbError> {
        let info_hash = input.info_hash.trim().to_ascii_lowercase();
        let (torrent_bytes, name, files, seen_peers) = {
            let map = self
                .inner
                .pending
                .lock()
                .map_err(|_| DbError::Validation("Torrent state poisoned".into()))?;
            let p = map.get(&info_hash).ok_or_else(|| {
                DbError::Validation("Torrent not inspected yet (inspect it again)".into())
            })?;
            (
                p.torrent_bytes.clone(),
                p.name.clone(),
                p.files.clone(),
                p.seen_peers.clone(),
            )
        };

        // Mask padding entries with empty paths so episode heuristics ignore them
        // while keeping indices 1:1 with librqbit.
        let paths: Vec<String> = files
            .iter()
            .map(|(p, _, pad)| if *pad { String::new() } else { p.clone() })
            .collect();
        let mut videos: Vec<usize> = input
            .selected_file_indices
            .iter()
            .copied()
            .filter(|&i| {
                i < files.len()
                    && !files[i].2
                    && classify_file(&paths[i]) == TorrentFileKind::Video
            })
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        if videos.is_empty() {
            return Err(DbError::Validation("Select at least one video file".into()));
        }
        videos.sort_by(|&a, &b| {
            let ea = detect_episode_number(&paths[a]).unwrap_or(f64::MAX);
            let eb = detect_episode_number(&paths[b]).unwrap_or(f64::MAX);
            ea.partial_cmp(&eb)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| paths[a].cmp(&paths[b]))
        });
        let pairs: HashMap<usize, usize> = pair_subtitles(&paths).into_iter().collect();

        // Partition against any existing job for this torrent so re-importing
        // already-added episodes never creates duplicate DB units.
        let (existing_work_uid, existing_video_units): (Option<String>, HashMap<usize, String>) = {
            let jobs = self
                .inner
                .jobs
                .lock()
                .map_err(|_| DbError::Validation("Torrent state poisoned".into()))?;
            if let Some(existing) = jobs.iter().find(|j| j.info_hash == info_hash) {
                let map = existing
                    .files
                    .iter()
                    .filter(|f| f.kind == TorrentFileKind::Video)
                    .filter_map(|f| f.unit_uid.clone().map(|u| (f.file_index, u)))
                    .collect();
                (Some(existing.work_uid.clone()), map)
            } else {
                (None, HashMap::new())
            }
        };

        let new_videos: Vec<usize> = videos
            .iter()
            .copied()
            .filter(|v| !existing_video_units.contains_key(v))
            .collect();

        // If every selected video is already tracked, just resume if needed and return.
        if new_videos.is_empty() {
            let work_uid = existing_work_uid.unwrap_or_default();
            let unit_uids: Vec<String> = videos
                .iter()
                .filter_map(|v| existing_video_units.get(v).cloned())
                .collect();
            let _ = self.resume(&info_hash).await;
            return Ok(ImportTorrentResult {
                info_hash,
                work_uid,
                first_unit_uid: unit_uids.first().cloned(),
                unit_uids,
                mode: input.mode,
            });
        }

        // Validate relative paths before touching librqbit or SQLite.
        let mut requested_indices: Vec<usize> = Vec::new();
        for &v in &new_videos {
            if safe_join(Path::new("/"), Path::new(&paths[v])).is_none() {
                return Err(DbError::Validation(format!("Unsafe path in torrent: {}", paths[v])));
            }
            requested_indices.push(v);
            if let Some(&s) = pairs.get(&v) {
                if !files[s].2 && safe_join(Path::new("/"), Path::new(&paths[s])).is_some() {
                    requested_indices.push(s);
                }
            }
        }

        // Start/update the torrent in librqbit first so DB units are never orphaned
        // on engine errors and `abs_path` uses the live `output_folder`.
        let session = self.ensure_session().await?;
        let resp = session
            .add_torrent(
                AddTorrent::from_bytes(torrent_bytes),
                Some(AddTorrentOptions {
                    only_files: Some(requested_indices.clone()),
                    overwrite: true,
                    initial_peers: (!seen_peers.is_empty()).then_some(seen_peers),
                    ..Default::default()
                }),
            )
            .await
            .map_err(engine_err)?;
        let handle = match resp {
            AddTorrentResponse::Added(_, h) => h,
            AddTorrentResponse::AlreadyManaged(_, h) => {
                let mut set: HashSet<usize> =
                    h.only_files().unwrap_or_default().into_iter().collect();
                set.extend(requested_indices.iter().copied());
                session.update_only_files(&h, &set).await.map_err(engine_err)?;
                if h.is_paused() {
                    let _ = session.unpause(&h).await;
                }
                h
            }
            AddTorrentResponse::ListOnly(_) => {
                return Err(DbError::Validation("Unexpected list-only torrent response".into()));
            }
        };
        let output_folder = handle.output_folder().to_path_buf();

        let abs_for = |i: usize| -> Result<String, DbError> {
            safe_join(&output_folder, Path::new(&paths[i]))
                .map(|p| p.to_string_lossy().to_string())
                .ok_or_else(|| DbError::Validation(format!("Unsafe path in torrent: {}", paths[i])))
        };

        let mut job_files: Vec<TorrentJobFile> = Vec::new();
        for &v in &new_videos {
            job_files.push(TorrentJobFile {
                file_index: v,
                rel_path: paths[v].clone(),
                abs_path: abs_for(v)?,
                size: files[v].1,
                kind: TorrentFileKind::Video,
                unit_uid: None,
                finalized: false,
            });
        }

        // Create / extend the work and its episode units.
        let work_title = input
            .work_title
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .unwrap_or_else(|| clean_release_title(&name));
        let device_id = self.inner.db.device_id().to_string();
        let existing_work = input.work_uid.clone().or(existing_work_uid);
        let unit_specs: Vec<(String, String, String)> = job_files
            .iter()
            .enumerate()
            .map(|(i, f)| {
                let stem = Path::new(&f.rel_path)
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("Episode")
                    .to_string();
                (episode_label(detect_episode_number(&f.rel_path), i), stem, f.abs_path.clone())
            })
            .collect();
        let title_for_db = work_title.clone();
        let (work_uid, work_title_final, new_unit_uids) = self
            .inner
            .db
            .write(DbPriority::High, move |conn| {
                let work_uid = if let Some(uid) = existing_work {
                    get_work_detail(conn, &uid)?.work.uid
                } else {
                    create_work(
                        conn,
                        &device_id,
                        CreateWorkInput {
                            title: title_for_db.clone(),
                            variant: String::new(),
                            category: MediaCategory::Watching,
                            subcategory: "Anime".to_string(),
                            status: WorkStatus::Active,
                            tracking_status: TrackingStatus::Ongoing,
                            language: "ja".to_string(),
                            description: String::new(),
                            cover_blob_sha256: None,
                            character_count_target: 0,
                            unit_count_target: 0,
                            extra_data: std::collections::BTreeMap::new(),
                            tag_uids: Vec::new(),
                        },
                    )?
                    .work
                    .uid
                };
                let detail = get_work_detail(conn, &work_uid)?;
                let base = detail.units.len() as i64;
                let mut uids = Vec::new();
                for (i, (label, title, abs)) in unit_specs.iter().enumerate() {
                    let unit = upsert_unit(
                        conn,
                        &device_id,
                        UpsertUnitInput {
                            uid: None,
                            work_uid: work_uid.clone(),
                            unit_kind: UnitKind::Episode,
                            sort_index: base + i as i64,
                            number_label: label.clone(),
                            title: title.clone(),
                            character_count: 0,
                            page_count: 0,
                            duration_seconds: 0,
                            cover_blob_sha256: None,
                            tracking_status: TrackingStatus::Ongoing,
                        },
                    )?;
                    bind_unit_local_path_conn(conn, &device_id, &unit.uid, Path::new(abs), None)?;
                    uids.push(unit.uid);
                }
                Ok((work_uid, detail.work.title, uids))
            })
            .await?;

        for (f, uid) in job_files.iter_mut().zip(new_unit_uids.iter()) {
            f.unit_uid = Some(uid.clone());
        }
        // Paired subtitles ride along, attached to their video's unit once complete.
        let video_units: Vec<(usize, String)> = job_files
            .iter()
            .filter_map(|f| f.unit_uid.clone().map(|u| (f.file_index, u)))
            .collect();
        for (v, unit_uid) in video_units {
            if let Some(&s) = pairs.get(&v) {
                if !files[s].2 {
                    job_files.push(TorrentJobFile {
                        file_index: s,
                        rel_path: paths[s].clone(),
                        abs_path: abs_for(s)?,
                        size: files[s].1,
                        kind: TorrentFileKind::Subtitle,
                        unit_uid: Some(unit_uid),
                        finalized: false,
                    });
                }
            }
        }

        {
            let mut jobs = self
                .inner
                .jobs
                .lock()
                .map_err(|_| DbError::Validation("Torrent state poisoned".into()))?;
            if let Some(existing) = jobs.iter_mut().find(|j| j.info_hash == info_hash) {
                for f in job_files {
                    if !existing.files.iter().any(|e| e.file_index == f.file_index) {
                        existing.files.push(f);
                    }
                }
                existing.completed_at = None;
                existing.user_paused = false;
                existing.mode = input.mode;
            } else {
                jobs.push(TorrentJob {
                    info_hash: info_hash.clone(),
                    name,
                    work_uid: work_uid.clone(),
                    work_title: work_title_final,
                    mode: input.mode,
                    added_at: now_ms(),
                    completed_at: None,
                    user_paused: false,
                    files: job_files,
                });
            }
        }
        self.persist_jobs();
        if let Ok(mut map) = self.inner.pending.lock() {
            map.remove(&info_hash);
        }
        self.broadcast().await;

        Ok(ImportTorrentResult {
            info_hash,
            work_uid,
            first_unit_uid: new_unit_uids.first().cloned(),
            unit_uids: new_unit_uids,
            mode: input.mode,
        })
    }

    // ---------------------------------------------------------------------
    // Job control
    // ---------------------------------------------------------------------

    pub async fn pause(&self, info_hash: &str) -> Result<(), DbError> {
        self.set_user_paused(info_hash, true)?;
        if let Some(session) = self.current_session().await {
            if let Some(h) = Self::find_handle(&session, info_hash) {
                if !h.is_paused() {
                    session.pause(&h).await.map_err(engine_err)?;
                }
            }
        }
        self.broadcast().await;
        Ok(())
    }

    pub async fn resume(&self, info_hash: &str) -> Result<(), DbError> {
        self.set_user_paused(info_hash, false)?;
        let session = self.ensure_session().await?;
        if let Some(h) = Self::find_handle(&session, info_hash) {
            if h.is_paused() {
                session.unpause(&h).await.map_err(engine_err)?;
            }
        }
        self.broadcast().await;
        Ok(())
    }

    fn set_user_paused(&self, info_hash: &str, paused: bool) -> Result<(), DbError> {
        let hash = info_hash.trim().to_ascii_lowercase();
        {
            let mut jobs = self
                .inner
                .jobs
                .lock()
                .map_err(|_| DbError::Validation("Torrent state poisoned".into()))?;
            let job = jobs
                .iter_mut()
                .find(|j| j.info_hash == hash)
                .ok_or_else(|| DbError::NotFound(format!("Torrent {hash} not found")))?;
            job.user_paused = paused;
        }
        self.persist_jobs();
        Ok(())
    }

    pub async fn remove(&self, info_hash: &str, delete_files: bool) -> Result<(), DbError> {
        let hash = info_hash.trim().to_ascii_lowercase();
        let job = {
            let mut jobs = self
                .inner
                .jobs
                .lock()
                .map_err(|_| DbError::Validation("Torrent state poisoned".into()))?;
            let pos = jobs
                .iter()
                .position(|j| j.info_hash == hash)
                .ok_or_else(|| DbError::NotFound(format!("Torrent {hash} not found")))?;
            jobs.remove(pos)
        };
        self.persist_jobs();
        // Capture canonical paths before `session.delete(..., true)` deletes the files.
        let bound: Vec<(String, String, Option<String>)> = if delete_files {
            job.files
                .iter()
                .filter(|f| f.kind == TorrentFileKind::Video)
                .filter_map(|f| {
                    f.unit_uid.clone().map(|u| {
                        let canon = std::fs::canonicalize(&f.abs_path)
                            .ok()
                            .map(|c| c.to_string_lossy().to_string());
                        (u, f.abs_path.clone(), canon)
                    })
                })
                .collect()
        } else {
            Vec::new()
        };
        // Always ensure the session is loaded so librqbit removes the torrent from
        // its persisted session state too (avoiding untracked ghost torrents).
        let session = self.ensure_session().await?;
        if let Ok(id) = hash.parse::<Id20>() {
            if session.get(TorrentIdOrHash::Hash(id)).is_some() {
                session
                    .delete(TorrentIdOrHash::Hash(id), delete_files)
                    .await
                    .map_err(engine_err)?;
            }
        }
        if delete_files && !bound.is_empty() {
            let device_id = self.inner.db.device_id().to_string();
            let _ = self
                .inner
                .db
                .write(DbPriority::High, move |conn| {
                    for (unit_uid, abs, canon) in &bound {
                        let still_bound: Option<String> = conn
                            .query_row(
                                "SELECT media_asset_uri FROM units WHERE uid = ?1",
                                [unit_uid],
                                |r| r.get(0),
                            )
                            .ok()
                            .flatten();
                        if still_bound
                            .as_deref()
                            .is_some_and(|uri| uri_matches_deleted_path(uri, abs, canon.as_deref()))
                        {
                            let _ = unbind_unit_media_asset_conn(conn, &device_id, unit_uid);
                        }
                    }
                    Ok(())
                })
                .await;
        }
        self.broadcast().await;
        Ok(())
    }

    // ---------------------------------------------------------------------
    // Snapshots, ticker & finalization
    // ---------------------------------------------------------------------

    pub async fn list(&self) -> Vec<TorrentJobSnapshot> {
        let session = self.current_session().await;
        let jobs = self.inner.jobs.lock().map(|j| j.clone()).unwrap_or_default();
        jobs.iter().map(|j| snapshot_job(j, session.as_deref())).collect()
    }

    async fn broadcast(&self) {
        let list = self.list().await;
        let _ = self.inner.events.send(list);
    }

    fn spawn_ticker(&self) {
        use std::sync::atomic::Ordering;
        if self.inner.ticker_running.swap(true, Ordering::SeqCst) {
            return;
        }
        let this = self.clone();
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_millis(TICK_INTERVAL_MS));
            loop {
                interval.tick().await;
                this.tick().await;
            }
        });
    }

    async fn tick(&self) {
        let Some(session) = self.current_session().await else {
            return;
        };
        let jobs = self.inner.jobs.lock().map(|j| j.clone()).unwrap_or_default();
        let mut changed = false;
        for job in &jobs {
            let Some(handle) = Self::find_handle(&session, &job.info_hash) else {
                continue;
            };
            let stats = handle.stats();
            for f in &job.files {
                if f.finalized {
                    continue;
                }
                let done = stats.file_progress.get(f.file_index).copied().unwrap_or(0) >= f.size;
                if !done {
                    continue;
                }
                if self.finalize_file(f).await {
                    self.mark_finalized(&job.info_hash, f.file_index);
                    changed = true;
                }
            }
            if stats.finished && job.completed_at.is_none() {
                // Never seed: stop the torrent as soon as every selected file is on disk.
                if !handle.is_paused() {
                    let _ = session.pause(&handle).await;
                }
                if let Ok(mut all) = self.inner.jobs.lock() {
                    if let Some(j) = all.iter_mut().find(|j| j.info_hash == job.info_hash) {
                        j.completed_at = Some(now_ms());
                    }
                }
                changed = true;
            }
        }
        if changed {
            self.persist_jobs();
        }
        if !jobs.is_empty() {
            self.broadcast().await;
        }
    }

    fn mark_finalized(&self, info_hash: &str, file_index: usize) {
        if let Ok(mut all) = self.inner.jobs.lock() {
            if let Some(j) = all.iter_mut().find(|j| j.info_hash == info_hash) {
                if let Some(f) = j.files.iter_mut().find(|f| f.file_index == file_index) {
                    f.finalized = true;
                }
            }
        }
    }

    async fn finalize_file(&self, f: &TorrentJobFile) -> bool {
        let Some(unit_uid) = f.unit_uid.clone() else {
            return true;
        };
        match f.kind {
            TorrentFileKind::Video => {
                // Re-bind through the canonicalizing path so the unit gets a SHA-256.
                bind_unit_local_path(&self.inner.db, &self.inner.media, &unit_uid, &f.abs_path)
                    .await
                    .is_ok()
            }
            TorrentFileKind::Subtitle => {
                let path = PathBuf::from(&f.abs_path);
                let Ok(meta) = std::fs::metadata(&path) else {
                    return false;
                };
                if meta.len() > MAX_SUBTITLE_BYTES {
                    return true;
                }
                let Ok(bytes) = tokio::fs::read(&path).await else {
                    return false;
                };
                let name = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("subtitles.ass")
                    .to_string();
                let store = self.inner.media.clone();
                let device_id = self.inner.db.device_id().to_string();
                self.inner
                    .db
                    .write(DbPriority::High, move |conn| {
                        crate::video::attach_unit_subtitle_bytes(
                            conn, &store, &device_id, &unit_uid, &name, &bytes,
                        )
                    })
                    .await
                    .is_ok()
            }
            TorrentFileKind::Other => true,
        }
    }

    // ---------------------------------------------------------------------
    // Streaming
    // ---------------------------------------------------------------------

    /// If `path` is a still-incomplete file of an active job, returns
    /// `(info_hash, file_index, total_len)`.
    pub fn incomplete_stream_target(&self, path: &Path) -> Option<(String, usize, u64)> {
        let path_str = path.to_string_lossy();
        let jobs = self.inner.jobs.lock().ok()?;
        for job in jobs.iter() {
            for f in &job.files {
                if f.kind == TorrentFileKind::Video && !f.finalized && f.abs_path == path_str {
                    return Some((job.info_hash.clone(), f.file_index, f.size));
                }
            }
        }
        None
    }

    /// Reads `[start, start+len)` of a torrent file, blocking until the pieces
    /// arrive (the engine prioritises them).
    pub async fn read_stream_range(
        &self,
        info_hash: &str,
        file_index: usize,
        start: u64,
        len: usize,
    ) -> Result<Vec<u8>, DbError> {
        let session = self.ensure_session().await?;
        let handle = Self::find_handle(&session, info_hash)
            .ok_or_else(|| DbError::NotFound("Torrent is not active".into()))?;
        if handle.is_paused() {
            let _ = session.unpause(&handle).await;
            let _ = self.set_user_paused(info_hash, false);
            self.broadcast().await;
        }
        let mut stream = handle.stream(file_index).await.map_err(engine_err)?;
        stream
            .seek(std::io::SeekFrom::Start(start))
            .await
            .map_err(DbError::Io)?;
        let mut buf = vec![0u8; len];
        tokio::time::timeout(Duration::from_secs(STREAM_READ_TIMEOUT_SECS), stream.read_exact(&mut buf))
            .await
            .map_err(|_| DbError::Validation("Timed out waiting for torrent pieces".into()))?
            .map_err(DbError::Io)?;
        Ok(buf)
    }

    /// Opens a persistent `librqbit` file stream for `mpv_stream_cb`, unpausing
    /// the torrent if needed and returning `(stream, total_size_bytes)`.
    pub async fn open_file_stream(
        &self,
        info_hash: &str,
        file_index: usize,
    ) -> Result<(Box<dyn AsyncReadSeek>, u64), DbError> {
        let session = self.ensure_session().await?;
        let handle = Self::find_handle(&session, info_hash)
            .ok_or_else(|| DbError::NotFound("Torrent is not active".into()))?;
        if handle.is_paused() {
            let _ = session.unpause(&handle).await;
            let _ = self.set_user_paused(info_hash, false);
            self.broadcast().await;
        }
        let size = handle
            .with_metadata(|m| m.file_infos.get(file_index).map(|fi| fi.len))
            .map_err(engine_err)?
            .ok_or_else(|| DbError::NotFound("Torrent file index out of range".into()))?;
        let stream = handle.stream(file_index).await.map_err(engine_err)?;
        Ok((Box::new(stream), size))
    }
}

/// Type-erased seekable async stream used by `mpv_stream_cb`.
pub trait AsyncReadSeek: tokio::io::AsyncRead + tokio::io::AsyncSeek + Unpin + Send + 'static {}
impl<T: tokio::io::AsyncRead + tokio::io::AsyncSeek + Unpin + Send + 'static> AsyncReadSeek for T {}

fn uri_matches_deleted_path(uri: &str, abs: &str, canonical_abs: Option<&str>) -> bool {
    uri == abs || canonical_abs.is_some_and(|c| c == uri)
}

fn build_inspect_result(
    info_hash: &str,
    name: &str,
    files: &[(String, u64, bool)],
) -> TorrentInspectResult {
    let paths: Vec<String> = files
        .iter()
        .map(|(p, _, pad)| if *pad { String::new() } else { p.clone() })
        .collect();
    let pairs: HashMap<usize, usize> = pair_subtitles(&paths).into_iter().collect();
    let out_files = files
        .iter()
        .enumerate()
        .map(|(i, (p, size, is_padding))| {
            let kind = if *is_padding {
                TorrentFileKind::Other
            } else {
                classify_file(p)
            };
            TorrentInspectFile {
                index: i,
                path: p.clone(),
                size: if *is_padding { 0 } else { *size },
                kind,
                episode: (kind != TorrentFileKind::Other)
                    .then(|| detect_episode_number(p))
                    .flatten(),
                paired_subtitle_index: pairs.get(&i).copied(),
            }
        })
        .collect();
    TorrentInspectResult {
        info_hash: info_hash.to_string(),
        name: name.to_string(),
        suggested_title: clean_release_title(name),
        total_bytes: files.iter().filter(|(_, _, pad)| !*pad).map(|(_, s, _)| *s).sum(),
        files: out_files,
    }
}

fn snapshot_job(job: &TorrentJob, session: Option<&Session>) -> TorrentJobSnapshot {
    let handle = session.and_then(|s| TorrentController::find_handle(s, &job.info_hash));
    let stats = handle.as_ref().map(|h| h.stats());
    let file_progress = |idx: usize| -> u64 {
        stats
            .as_ref()
            .and_then(|s| s.file_progress.get(idx).copied())
            .unwrap_or(0)
    };
    let files: Vec<TorrentFileSnapshot> = job
        .files
        .iter()
        .map(|f| {
            let downloaded = if f.finalized { f.size } else { file_progress(f.file_index).min(f.size) };
            TorrentFileSnapshot {
                file_index: f.file_index,
                rel_path: f.rel_path.clone(),
                kind: f.kind,
                unit_uid: f.unit_uid.clone(),
                size: f.size,
                downloaded,
                complete: f.finalized || downloaded >= f.size,
            }
        })
        .collect();
    let total_bytes: u64 = files.iter().map(|f| f.size).sum();
    let downloaded_bytes: u64 = files.iter().map(|f| f.downloaded).sum();
    let speed = stats
        .as_ref()
        .and_then(|s| s.live.as_ref())
        .map(|l| l.download_speed.as_bytes())
        .unwrap_or(0);
    let error = stats.as_ref().and_then(|s| s.error.clone());
    let state = if job.completed_at.is_some() {
        TorrentJobState::Completed
    } else if error.is_some() {
        TorrentJobState::Error
    } else if job.user_paused {
        TorrentJobState::Paused
    } else {
        match stats.as_ref().map(|s| s.state) {
            None => TorrentJobState::Offline,
            Some(librqbit::TorrentStatsState::Initializing { .. }) => TorrentJobState::Initializing,
            Some(librqbit::TorrentStatsState::Live) => TorrentJobState::Downloading,
            Some(librqbit::TorrentStatsState::Paused) => TorrentJobState::Paused,
            Some(librqbit::TorrentStatsState::Error) => TorrentJobState::Error,
        }
    };
    let remaining = total_bytes.saturating_sub(downloaded_bytes);
    TorrentJobSnapshot {
        info_hash: job.info_hash.clone(),
        name: job.name.clone(),
        work_uid: job.work_uid.clone(),
        work_title: job.work_title.clone(),
        mode: job.mode,
        state,
        progress: if total_bytes == 0 {
            0.0
        } else {
            downloaded_bytes as f64 / total_bytes as f64
        },
        downloaded_bytes,
        total_bytes,
        download_speed_bps: speed,
        eta_seconds: (state == TorrentJobState::Downloading && speed > 0).then(|| remaining / speed),
        error,
        added_at: job.added_at,
        completed_at: job.completed_at,
        files,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn safe_join_rejects_traversal() {
        let root = Path::new("/data/torrents");
        assert_eq!(
            safe_join(root, Path::new("Show/Ep01.mkv")),
            Some(PathBuf::from("/data/torrents/Show/Ep01.mkv"))
        );
        assert_eq!(safe_join(root, Path::new("../etc/passwd")), None);
        assert_eq!(safe_join(root, Path::new("/etc/passwd")), None);
        assert_eq!(safe_join(root, Path::new("")), None);
    }

    #[test]
    fn normalizes_magnets() {
        assert!(normalize_magnet("magnet:?xt=urn:btih:abc&dn=x").is_ok());
        assert_eq!(
            normalize_magnet("0123456789ABCDEF0123456789abcdef01234567").unwrap(),
            "magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567"
        );
        assert!(normalize_magnet("https://example.com/x.torrent").is_err());
        assert!(normalize_magnet("magnet:?dn=only-name").is_err());
    }

    #[test]
    fn inspect_result_classifies_pairs_and_preserves_padding_indices() {
        let files = vec![
            ("Show/.pad/4096".to_string(), 4096, true),
            ("Show/Show - 01.mkv".to_string(), 100, false),
            ("Show/Show - 01.ja.ass".to_string(), 10, false),
            ("Show/readme.txt".to_string(), 1, false),
        ];
        let r = build_inspect_result("ab", "[Grp] Show - 01 [1080p]", &files);
        assert_eq!(r.total_bytes, 111);
        assert_eq!(r.suggested_title, "Show");
        assert_eq!(r.files[0].index, 0);
        assert_eq!(r.files[0].kind, TorrentFileKind::Other);
        assert_eq!(r.files[0].size, 0);
        assert_eq!(r.files[1].index, 1);
        assert_eq!(r.files[1].kind, TorrentFileKind::Video);
        assert_eq!(r.files[1].episode, Some(1.0));
        assert_eq!(r.files[1].paired_subtitle_index, Some(2));
        assert_eq!(r.files[3].kind, TorrentFileKind::Other);
        assert_eq!(r.files[3].episode, None);
    }

    #[test]
    fn deleted_path_matcher_ignores_managed_and_remote_uris() {
        assert!(uri_matches_deleted_path(
            "/data/torrents/Ep01.mkv",
            "/data/torrents/Ep01.mkv",
            None
        ));
        assert!(uri_matches_deleted_path(
            "/real/torrents/Ep01.mkv",
            "/symlink/torrents/Ep01.mkv",
            Some("/real/torrents/Ep01.mkv")
        ));
        assert!(!uri_matches_deleted_path(
            "managed://abcdef.mp4",
            "/data/torrents/Ep01.mkv",
            None
        ));
        assert!(!uri_matches_deleted_path(
            "https://www.youtube.com/watch?v=abc",
            "/data/torrents/Ep01.mkv",
            None
        ));
    }

    #[test]
    fn snapshot_without_session_is_offline_and_uses_finalized_sizes() {
        let job = TorrentJob {
            info_hash: "ab".into(),
            name: "Show".into(),
            work_uid: "w".into(),
            work_title: "Show".into(),
            mode: TorrentMode::Download,
            added_at: 1,
            completed_at: None,
            user_paused: false,
            files: vec![
                TorrentJobFile {
                    file_index: 0,
                    rel_path: "a.mkv".into(),
                    abs_path: "/x/a.mkv".into(),
                    size: 100,
                    kind: TorrentFileKind::Video,
                    unit_uid: Some("u1".into()),
                    finalized: true,
                },
                TorrentJobFile {
                    file_index: 1,
                    rel_path: "b.mkv".into(),
                    abs_path: "/x/b.mkv".into(),
                    size: 300,
                    kind: TorrentFileKind::Video,
                    unit_uid: Some("u2".into()),
                    finalized: false,
                },
            ],
        };
        let s = snapshot_job(&job, None);
        assert_eq!(s.state, TorrentJobState::Offline);
        assert_eq!(s.downloaded_bytes, 100);
        assert_eq!(s.total_bytes, 400);
        assert!((s.progress - 0.25).abs() < 1e-9);
        assert!(s.files[0].complete);
        assert!(!s.files[1].complete);
        assert_eq!(s.eta_seconds, None);
    }

    #[test]
    fn settings_roundtrip_with_defaults() {
        let s: TorrentSettings = serde_json::from_str("{}").unwrap();
        assert_eq!(s, TorrentSettings::default());
        assert!(s.dht_enabled);
        let json = serde_json::to_string(&s).unwrap();
        assert!(json.contains("downloadLimitKbps"));
    }
}

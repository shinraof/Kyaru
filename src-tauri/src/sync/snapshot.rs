use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io::{Read, Write};
use std::path::Path;

use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use flate2::Compression;
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::db::models::{MediaCategory, TagNamespace, TrackingStatus, UnitKind, WorkStatus};
use crate::db::schema::CURRENT_SCHEMA_VERSION;
use crate::telemetry::time::DatePrecision;

use super::transport::SyncError;

pub const SYNC_PROTOCOL_VERSION: u32 = 1;
pub const EVENT_CHUNK_MAX_EVENTS: usize = 2000;

pub const WHITELISTED_SYNC_SETTINGS: [&str; 23] = [
    "day_rollover_hour",
    "timezone_id",
    "session_gap_seconds",
    "adaptive_tolerance",
    "max_lookup_credit_seconds",
    "clamp_repetitions",
    "extra_punctuation_regex",
    "epub_strip_publisher_tags",
    "epub_custom_strip_patterns",
    "library_ui_prefs",
    "goal_custom_meta_v1",
    "watch_mining.audio_pad_start_ms",
    "watch_mining.audio_pad_end_ms",
    "watch_mining.audio_format",
    "watch_mining.screenshot_mode",
    "watch_mining.animated_avif_fps",
    "watch_mining.animated_avif_max_width",
    "watch_mining.animated_avif_max_duration_sec",
    "watch_mining.picture_field",
    "watch_mining.sentence_audio_field",
    "watch_mining.sentence_field",
    "watch_mining.update_last_card_overwrite",
    "ui_portable_prefs_v1",
];

pub const OPT_IN_MEDIA_SERVERS_SETTING_KEY: &str = "media_servers_config_v1";
pub const OPT_IN_JIMAKU_SETTING_KEY: &str = "jimaku_config_v1";
pub const SETTINGS_SYNC_MEDIA_CATALOG: &str = "sync_media_catalog_v1";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SyncSettingsOptions {
    pub sync_preferences: bool,
    pub sync_media_servers: bool,
    pub sync_jimaku: bool,
}

impl Default for SyncSettingsOptions {
    fn default() -> Self {
        Self {
            sync_preferences: true,
            sync_media_servers: false,
            sync_jimaku: false,
        }
    }
}

pub fn allowed_sync_setting_keys(opts: SyncSettingsOptions) -> Vec<&'static str> {
    let mut keys = Vec::with_capacity(WHITELISTED_SYNC_SETTINGS.len() + 2);
    if opts.sync_preferences {
        keys.extend_from_slice(&WHITELISTED_SYNC_SETTINGS);
    }
    if opts.sync_media_servers {
        keys.push(OPT_IN_MEDIA_SERVERS_SETTING_KEY);
    }
    if opts.sync_jimaku {
        keys.push(OPT_IN_JIMAKU_SETTING_KEY);
    }
    keys
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SyncMediaBlobKind {
    Epub,
    MangaArchive,
    MokuroSidecar,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaBlobMeta {
    pub sha256: String,
    pub ext: String,
    pub size_bytes: u64,
    pub kind: SyncMediaBlobKind,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncedUnitMediaEntry {
    pub media_asset_sha256: String,
    pub media_asset_ext: String,
    pub media_asset_size_bytes: u64,
    pub kind: SyncMediaBlobKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mokuro_asset_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mokuro_asset_size_bytes: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncedMediaCatalog {
    #[serde(default)]
    pub by_unit_uid: BTreeMap<String, SyncedUnitMediaEntry>,
    #[serde(default)]
    pub blobs: BTreeMap<String, MediaBlobMeta>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SyncManifest {
    pub sync_protocol_version: u32,
    pub profile_id: String,
    pub db_schema_version: u32,
    pub snapshot_id: String,
    pub snapshot_sha256: String,
    pub remote_generation: u64,
    pub last_writer_device_id: String,
    pub updated_at_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct UnitSnapshot {
    pub uid: String,
    pub work_uid: String,
    pub unit_kind: UnitKind,
    pub sort_index: i64,
    pub number_label: String,
    pub title: String,
    pub character_count: i64,
    pub page_count: i64,
    pub duration_seconds: i64,
    pub cover_blob_sha256: Option<String>,
    pub tracking_status: TrackingStatus,
    pub media_asset_uri: Option<String>,
    pub media_asset_sha256: Option<String>,
    #[serde(default)]
    pub media_asset_ext: Option<String>,
    #[serde(default)]
    pub media_asset_size_bytes: Option<u64>,
    #[serde(default)]
    pub mokuro_asset_sha256: Option<String>,
    #[serde(default)]
    pub mokuro_asset_size_bytes: Option<u64>,
    pub reader_progress_json: String,
    pub created_at: i64,
    pub updated_at: i64,
    pub updated_by_device_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct MilestoneSnapshot {
    pub uid: String,
    pub work_uid: String,
    pub unit_uid: Option<String>,
    pub name: String,
    pub duration_minutes: i64,
    pub characters: i64,
    pub date: Option<String>,
    pub updated_at: i64,
    pub updated_by_device_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SessionSnapshot {
    pub uid: String,
    pub work_uid: String,
    pub unit_uid: Option<String>,
    pub source: String,
    pub source_external_id: String,
    pub category: MediaCategory,
    pub started_at_ms: Option<i64>,
    pub ended_at_ms: Option<i64>,
    pub anchor_date: String,
    pub date_precision: DatePrecision,
    pub active_reading_seconds: f64,
    pub lookup_seconds: f64,
    pub raw_seconds: f64,
    pub media_duration_seconds: f64,
    pub characters_read: i64,
    pub pages_read: i64,
    pub lines_count: i64,
    pub lookups_count: i64,
    pub cards_mined: i64,
    pub notes: String,
    pub is_event_backed: bool,
    pub updated_at: i64,
    pub updated_by_device_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct WorkSnapshot {
    pub uid: String,
    pub title: String,
    pub variant: String,
    pub category: MediaCategory,
    pub subcategory: String,
    pub status: WorkStatus,
    pub tracking_status: TrackingStatus,
    pub language: String,
    pub description: String,
    pub cover_blob_sha256: Option<String>,
    pub character_count_target: i64,
    pub unit_count_target: i64,
    pub extra_data: BTreeMap<String, String>,
    pub tag_uids: BTreeSet<String>,
    pub units: BTreeMap<String, UnitSnapshot>,
    pub sessions: BTreeMap<String, SessionSnapshot>,
    pub milestones: BTreeMap<String, MilestoneSnapshot>,
    pub created_at: i64,
    pub updated_at: i64,
    pub updated_by_device_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TagSnapshot {
    pub uid: String,
    pub namespace: TagNamespace,
    pub name: String,
    pub color: String,
    pub updated_at: i64,
    pub updated_by_device_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct GoalSnapshot {
    pub uid: String,
    pub name: String,
    pub metric_type: String,
    pub target_value: f64,
    pub start_date: String,
    pub end_date: Option<String>,
    pub easy_days_json: String,
    pub updated_at: i64,
    pub updated_by_device_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SettingSnapshot {
    pub key: String,
    pub value: String,
    pub updated_at: i64,
    pub updated_by_device_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TombstoneSnapshot {
    pub entity_kind: String,
    pub entity_uid: String,
    pub deleted_at: i64,
    pub deleted_by_device_id: String,
}

pub fn tombstone_key(entity_kind: &str, entity_uid: &str) -> String {
    format!("{entity_kind}:{entity_uid}")
}

pub fn is_portable_stream_uri(uri: &str) -> bool {
    let lower = uri.trim().to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://")
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct EventChunkMeta {
    pub chunk_sha256: String,
    pub events_count: usize,
    pub min_timestamp_ms: i64,
    pub max_timestamp_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AggregateSnapshot {
    pub protocol_version: u32,
    pub db_schema_version: u32,
    pub works: BTreeMap<String, WorkSnapshot>,
    pub tags: BTreeMap<String, TagSnapshot>,
    pub goals: BTreeMap<String, GoalSnapshot>,
    pub settings: BTreeMap<String, SettingSnapshot>,
    pub sync_tombstones: BTreeMap<String, TombstoneSnapshot>,
    pub cover_blobs: BTreeSet<String>,
    #[serde(default)]
    pub media_blobs: BTreeMap<String, MediaBlobMeta>,
    pub event_chunk_index: BTreeMap<String, EventChunkMeta>,
}

impl Default for AggregateSnapshot {
    fn default() -> Self {
        Self {
            protocol_version: SYNC_PROTOCOL_VERSION,
            db_schema_version: CURRENT_SCHEMA_VERSION,
            works: BTreeMap::new(),
            tags: BTreeMap::new(),
            goals: BTreeMap::new(),
            settings: BTreeMap::new(),
            sync_tombstones: BTreeMap::new(),
            cover_blobs: BTreeSet::new(),
            media_blobs: BTreeMap::new(),
            event_chunk_index: BTreeMap::new(),
        }
    }
}

pub fn build_synced_media_catalog(snapshot: &AggregateSnapshot) -> SyncedMediaCatalog {
    let mut catalog = SyncedMediaCatalog {
        by_unit_uid: BTreeMap::new(),
        blobs: snapshot.media_blobs.clone(),
    };
    for work in snapshot.works.values() {
        for unit in work.units.values() {
            let Some(ref sha) = unit.media_asset_sha256 else {
                continue;
            };
            let Some(blob) = snapshot.media_blobs.get(sha) else {
                continue;
            };
            let mokuro_sha = unit
                .mokuro_asset_sha256
                .as_ref()
                .filter(|m| snapshot.media_blobs.contains_key(*m))
                .cloned();
            let mokuro_size = mokuro_sha.as_ref().and_then(|m| {
                unit.mokuro_asset_size_bytes
                    .or_else(|| snapshot.media_blobs.get(m).map(|b| b.size_bytes))
            });
            catalog.by_unit_uid.insert(
                unit.uid.clone(),
                SyncedUnitMediaEntry {
                    media_asset_sha256: sha.clone(),
                    media_asset_ext: unit
                        .media_asset_ext
                        .clone()
                        .unwrap_or_else(|| blob.ext.clone()),
                    media_asset_size_bytes: unit
                        .media_asset_size_bytes
                        .unwrap_or(blob.size_bytes),
                    kind: blob.kind,
                    mokuro_asset_sha256: mokuro_sha,
                    mokuro_asset_size_bytes: mokuro_size,
                },
            );
        }
    }
    catalog
}

pub fn load_synced_media_catalog_conn(conn: &Connection) -> SyncedMediaCatalog {
    let raw: Option<String> = conn
        .query_row(
            "SELECT value FROM settings WHERE key = ?1",
            params![SETTINGS_SYNC_MEDIA_CATALOG],
            |r| r.get(0),
        )
        .ok();
    raw.and_then(|s| serde_json::from_str::<SyncedMediaCatalog>(&s).ok())
        .unwrap_or_default()
}

pub fn save_synced_media_catalog_conn(
    conn: &Connection,
    catalog: &SyncedMediaCatalog,
) -> Result<(), SyncError> {
    let json = serde_json::to_string(catalog)
        .map_err(|e| SyncError::Validation(format!("Serialize media catalog failed: {e}")))?;
    let now = chrono::Utc::now().timestamp_millis();
    conn.execute(
        "INSERT INTO settings (key, value, updated_at, updated_by_device_id)
         VALUES (?1, ?2, ?3, 'sync')
         ON CONFLICT(key) DO UPDATE SET
           value = excluded.value,
           updated_at = excluded.updated_at,
           updated_by_device_id = excluded.updated_by_device_id",
        params![SETTINGS_SYNC_MEDIA_CATALOG, json, now],
    )
    .map_err(crate::db::DbError::Sqlite)?;
    Ok(())
}

/// Strips non-portable device-local paths (`mokuroAssetUri`, `subtitleAssetUri`) from
/// `reader_progress_json` before exporting into a cross-device sync snapshot.
pub fn sanitize_reader_progress_for_sync(raw_json: &str) -> String {
    if !raw_json.contains("mokuroAssetUri") && !raw_json.contains("subtitleAssetUri") {
        return raw_json.to_string();
    }
    let mut progress = crate::media_assets::parse_unit_progress(raw_json);
    let mut changed = false;
    if let Some(ref mut manga) = progress.manga {
        if let Some(ref uri) = manga.mokuro_asset_uri {
            if !is_portable_stream_uri(uri) {
                manga.mokuro_asset_uri = None;
                changed = true;
            }
        }
    }
    if let Some(ref mut playback) = progress.playback {
        if let Some(ref uri) = playback.subtitle_asset_uri {
            if !is_portable_stream_uri(uri) {
                playback.subtitle_asset_uri = None;
                changed = true;
            }
        }
    }
    if changed {
        serde_json::to_string(&progress).unwrap_or_else(|_| raw_json.to_string())
    } else {
        raw_json.to_string()
    }
}

/// Preserves existing local `mokuroAssetUri` / `subtitleAssetUri` bindings when materializing
/// synced `reader_progress_json` onto a unit that already has local sidecar bindings.
fn preserve_local_sidecar_uris(existing_json: Option<&str>, incoming_json: &str) -> String {
    let Some(existing) = existing_json else {
        return incoming_json.to_string();
    };
    if !existing.contains("mokuroAssetUri") && !existing.contains("subtitleAssetUri") {
        return incoming_json.to_string();
    }
    let existing_prog = crate::media_assets::parse_unit_progress(existing);
    let existing_mokuro = existing_prog
        .manga
        .as_ref()
        .and_then(|m| m.mokuro_asset_uri.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let existing_sub = existing_prog
        .playback
        .as_ref()
        .and_then(|p| p.subtitle_asset_uri.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    if existing_mokuro.is_none() && existing_sub.is_none() {
        return incoming_json.to_string();
    }

    let mut incoming_prog = crate::media_assets::parse_unit_progress(incoming_json);
    let mut changed = false;
    if let Some(mokuro_uri) = existing_mokuro {
        if let Some(ref mut manga) = incoming_prog.manga {
            if manga
                .mokuro_asset_uri
                .as_deref()
                .map(str::trim)
                .is_none_or(|s| s.is_empty())
            {
                manga.mokuro_asset_uri = Some(mokuro_uri);
                changed = true;
            }
        } else {
            incoming_prog.manga = Some(crate::media_assets::MangaReaderProgress {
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
                mokuro_asset_uri: Some(mokuro_uri),
            });
            changed = true;
        }
    }
    if let Some(sub_uri) = existing_sub {
        if let Some(ref mut playback) = incoming_prog.playback {
            if playback
                .subtitle_asset_uri
                .as_deref()
                .map(str::trim)
                .is_none_or(|s| s.is_empty())
            {
                playback.subtitle_asset_uri = Some(sub_uri);
                changed = true;
            }
        }
    }
    if changed {
        serde_json::to_string(&incoming_prog).unwrap_or_else(|_| incoming_json.to_string())
    } else {
        incoming_json.to_string()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ReadingEventSnapshot {
    pub uid: String,
    pub session_uid: String,
    pub work_uid: String,
    pub unit_uid: Option<String>,
    pub timestamp_ms: i64,
    pub logical_date: String,
    pub raw_text: String,
    pub cleaned_char_count: i64,
    pub pages_delta: i64,
    pub media_position_ms: Option<i64>,
    pub revision: i64,
    pub source: String,
    pub external_line_id: Option<String>,
    pub normalized_hash: String,
    pub anki_note_id: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ReadingBreakSnapshot {
    pub uid: String,
    pub session_uid: String,
    pub timestamp_ms: i64,
    pub kind: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct LookupEventSnapshot {
    pub uid: String,
    pub session_uid: String,
    pub work_uid: String,
    pub unit_uid: Option<String>,
    pub reading_event_uid: Option<String>,
    pub headword: String,
    pub reading: String,
    pub surface: String,
    pub context_sentence: String,
    pub timestamp_ms: i64,
    pub logical_date: String,
    pub dwell_ms: i64,
    pub mined_event_uid: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct MiningEventSnapshot {
    pub uid: String,
    pub session_uid: String,
    pub work_uid: String,
    pub unit_uid: Option<String>,
    pub reading_event_uid: Option<String>,
    pub lookup_event_uid: Option<String>,
    pub anki_note_id: Option<i64>,
    pub headword: String,
    pub has_audio: bool,
    pub has_screenshot: bool,
    pub timestamp_ms: i64,
    pub logical_date: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct EventChunkPayload {
    pub reading_events: Vec<ReadingEventSnapshot>,
    pub reading_breaks: Vec<ReadingBreakSnapshot>,
    pub lookup_events: Vec<LookupEventSnapshot>,
    pub mining_events: Vec<MiningEventSnapshot>,
}

impl EventChunkPayload {
    pub fn total_events(&self) -> usize {
        self.reading_events.len()
            + self.reading_breaks.len()
            + self.lookup_events.len()
            + self.mining_events.len()
    }
}

#[derive(Debug, Clone)]
pub struct LocalSyncExport {
    pub snapshot: AggregateSnapshot,
    pub new_chunks: Vec<(EventChunkMeta, Vec<u8>)>,
}

pub fn compress_json_gzip<T: Serialize>(value: &T) -> Result<(Vec<u8>, String), SyncError> {
    let json = serde_json::to_vec(value)
        .map_err(|e| SyncError::Validation(format!("JSON serialization failed: {e}")))?;
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(&json)?;
    let gz = encoder.finish()?;
    let sha = hex::encode(Sha256::digest(&gz));
    Ok((gz, sha))
}

pub fn decompress_json_gzip<T: for<'de> Deserialize<'de>>(
    gz_bytes: &[u8],
    expected_sha256: Option<&str>,
) -> Result<T, SyncError> {
    if let Some(exp) = expected_sha256 {
        let actual = hex::encode(Sha256::digest(gz_bytes));
        if !actual.eq_ignore_ascii_case(exp) {
            return Err(SyncError::CorruptPayload(format!(
                "SHA-256 mismatch: expected {exp}, got {actual}"
            )));
        }
    }
    let mut decoder = GzDecoder::new(gz_bytes);
    let mut json = Vec::new();
    const MAX_DECOMPRESSED_BYTES: u64 = 256 * 1024 * 1024;
    (&mut decoder)
        .take(MAX_DECOMPRESSED_BYTES + 1)
        .read_to_end(&mut json)
        .map_err(|e| SyncError::CorruptPayload(format!("Invalid gzip payload: {e}")))?;
    if json.len() as u64 > MAX_DECOMPRESSED_BYTES {
        return Err(SyncError::CorruptPayload(
            "Decompressed sync payload exceeds safety limit".into(),
        ));
    }
    serde_json::from_slice(&json)
        .map_err(|e| SyncError::CorruptPayload(format!("Invalid JSON payload: {e}")))
}

pub fn capture_aggregate_snapshot_conn(
    conn: &Connection,
    existing_chunk_index: BTreeMap<String, EventChunkMeta>,
) -> Result<AggregateSnapshot, SyncError> {
    capture_aggregate_snapshot_conn_with_options(
        conn,
        existing_chunk_index,
        SyncSettingsOptions::default(),
    )
}

pub fn capture_aggregate_snapshot_conn_with_options(
    conn: &Connection,
    existing_chunk_index: BTreeMap<String, EventChunkMeta>,
    settings_opts: SyncSettingsOptions,
) -> Result<AggregateSnapshot, SyncError> {
    let db_schema_version: u32 = conn
        .query_row("PRAGMA user_version;", [], |r| r.get(0))
        .map_err(crate::db::DbError::Sqlite)?;

    let mut tags = BTreeMap::new();
    let mut tag_id_to_uid: HashMap<i64, String> = HashMap::new();
    {
        let mut stmt = conn
            .prepare(
                "SELECT id, uid, namespace, name, color, updated_at, updated_by_device_id
                 FROM tags ORDER BY uid ASC",
            )
            .map_err(crate::db::DbError::Sqlite)?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, i64>(5)?,
                    r.get::<_, String>(6)?,
                ))
            })
            .map_err(crate::db::DbError::Sqlite)?;
        for r in rows {
            let (id, uid, ns_s, name, color, updated_at, dev) =
                r.map_err(crate::db::DbError::Sqlite)?;
            let namespace = TagNamespace::from_db(&ns_s).map_err(SyncError::Validation)?;
            tag_id_to_uid.insert(id, uid.clone());
            tags.insert(
                uid.clone(),
                TagSnapshot {
                    uid,
                    namespace,
                    name,
                    color,
                    updated_at,
                    updated_by_device_id: dev,
                },
            );
        }
    }

    let mut work_tags_by_id: HashMap<i64, BTreeSet<String>> = HashMap::new();
    {
        let mut stmt = conn
            .prepare("SELECT work_id, tag_id FROM work_tags")
            .map_err(crate::db::DbError::Sqlite)?;
        let rows = stmt
            .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))
            .map_err(crate::db::DbError::Sqlite)?;
        for r in rows {
            let (wid, tid) = r.map_err(crate::db::DbError::Sqlite)?;
            if let Some(t_uid) = tag_id_to_uid.get(&tid) {
                work_tags_by_id.entry(wid).or_default().insert(t_uid.clone());
            }
        }
    }

    let mut cover_blobs = BTreeSet::new();
    let mut works_by_id: HashMap<i64, WorkSnapshot> = HashMap::new();
    {
        let mut stmt = conn
            .prepare(
                "SELECT id, uid, title, variant, category, subcategory, status, tracking_status,
                        language, description, cover_blob_sha256, character_count_target, unit_count_target,
                        extra_data, created_at, updated_at, updated_by_device_id
                 FROM works ORDER BY uid ASC",
            )
            .map_err(crate::db::DbError::Sqlite)?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, String>(5)?,
                    r.get::<_, String>(6)?,
                    r.get::<_, String>(7)?,
                    r.get::<_, String>(8)?,
                    r.get::<_, String>(9)?,
                    r.get::<_, Option<String>>(10)?,
                    r.get::<_, i64>(11)?,
                    r.get::<_, i64>(12)?,
                    r.get::<_, String>(13)?,
                    r.get::<_, i64>(14)?,
                    r.get::<_, i64>(15)?,
                    r.get::<_, String>(16)?,
                ))
            })
            .map_err(crate::db::DbError::Sqlite)?;
        for r in rows {
            let (
                id,
                uid,
                title,
                variant,
                cat_s,
                subcategory,
                status_s,
                tracking_s,
                language,
                description,
                cover_blob_sha256,
                character_count_target,
                unit_count_target,
                extra_raw,
                created_at,
                updated_at,
                updated_by_device_id,
            ) = r.map_err(crate::db::DbError::Sqlite)?;
            if let Some(ref sha) = cover_blob_sha256 {
                if !sha.trim().is_empty() {
                    cover_blobs.insert(sha.clone());
                }
            }
            let extra_data: BTreeMap<String, String> =
                serde_json::from_str(&extra_raw).unwrap_or_default();
            works_by_id.insert(
                id,
                WorkSnapshot {
                    uid,
                    title,
                    variant,
                    category: MediaCategory::from_db(&cat_s).map_err(SyncError::Validation)?,
                    subcategory,
                    status: WorkStatus::from_db(&status_s).map_err(SyncError::Validation)?,
                    tracking_status: TrackingStatus::from_db(&tracking_s)
                        .map_err(SyncError::Validation)?,
                    language,
                    description,
                    cover_blob_sha256,
                    character_count_target,
                    unit_count_target,
                    extra_data,
                    tag_uids: work_tags_by_id.remove(&id).unwrap_or_default(),
                    units: BTreeMap::new(),
                    sessions: BTreeMap::new(),
                    milestones: BTreeMap::new(),
                    created_at,
                    updated_at,
                    updated_by_device_id,
                },
            );
        }
    }

    // Units
    {
        let mut stmt = conn
            .prepare(
                "SELECT work_id, uid, work_uid, unit_kind, sort_index, number_label, title,
                        character_count, page_count, duration_seconds, cover_blob_sha256,
                        tracking_status, media_asset_uri, media_asset_sha256, reader_progress_json,
                        created_at, updated_at, updated_by_device_id
                 FROM units ORDER BY uid ASC",
            )
            .map_err(crate::db::DbError::Sqlite)?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, i64>(4)?,
                    r.get::<_, String>(5)?,
                    r.get::<_, String>(6)?,
                    r.get::<_, i64>(7)?,
                    r.get::<_, i64>(8)?,
                    r.get::<_, i64>(9)?,
                    r.get::<_, Option<String>>(10)?,
                    r.get::<_, String>(11)?,
                    r.get::<_, Option<String>>(12)?,
                    r.get::<_, Option<String>>(13)?,
                    r.get::<_, String>(14)?,
                    r.get::<_, i64>(15)?,
                    r.get::<_, i64>(16)?,
                    r.get::<_, String>(17)?,
                ))
            })
            .map_err(crate::db::DbError::Sqlite)?;
        for r in rows {
            let (
                work_id,
                uid,
                work_uid,
                kind_s,
                sort_index,
                number_label,
                title,
                character_count,
                page_count,
                duration_seconds,
                cover_blob_sha256,
                tracking_s,
                media_asset_uri,
                media_asset_sha256,
                reader_progress_json,
                created_at,
                updated_at,
                updated_by_device_id,
            ) = r.map_err(crate::db::DbError::Sqlite)?;
            if let Some(ref sha) = cover_blob_sha256 {
                if !sha.trim().is_empty() {
                    cover_blobs.insert(sha.clone());
                }
            }
            if let Some(work) = works_by_id.get_mut(&work_id) {
                work.units.insert(
                    uid.clone(),
                    UnitSnapshot {
                        uid,
                        work_uid,
                        unit_kind: UnitKind::from_db(&kind_s).map_err(SyncError::Validation)?,
                        sort_index,
                        number_label,
                        title,
                        character_count,
                        page_count,
                        duration_seconds,
                        cover_blob_sha256,
                        tracking_status: TrackingStatus::from_db(&tracking_s)
                            .map_err(SyncError::Validation)?,
                        media_asset_uri: media_asset_uri.filter(|u| is_portable_stream_uri(u)),
                        media_asset_sha256,
                        media_asset_ext: None,
                        media_asset_size_bytes: None,
                        mokuro_asset_sha256: None,
                        mokuro_asset_size_bytes: None,
                        reader_progress_json: sanitize_reader_progress_for_sync(&reader_progress_json),
                        created_at,
                        updated_at,
                        updated_by_device_id,
                    },
                );
            }
        }
    }

    // Milestones
    {
        let mut stmt = conn
            .prepare(
                "SELECT work_id, uid, work_uid, unit_uid, name, duration_minutes, characters, date,
                        updated_at, updated_by_device_id
                 FROM milestones ORDER BY uid ASC",
            )
            .map_err(crate::db::DbError::Sqlite)?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, Option<String>>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, i64>(5)?,
                    r.get::<_, i64>(6)?,
                    r.get::<_, Option<String>>(7)?,
                    r.get::<_, i64>(8)?,
                    r.get::<_, String>(9)?,
                ))
            })
            .map_err(crate::db::DbError::Sqlite)?;
        for r in rows {
            let (
                work_id,
                uid,
                work_uid,
                unit_uid,
                name,
                duration_minutes,
                characters,
                date,
                updated_at,
                updated_by_device_id,
            ) = r.map_err(crate::db::DbError::Sqlite)?;
            if let Some(work) = works_by_id.get_mut(&work_id) {
                work.milestones.insert(
                    uid.clone(),
                    MilestoneSnapshot {
                        uid,
                        work_uid,
                        unit_uid,
                        name,
                        duration_minutes,
                        characters,
                        date,
                        updated_at,
                        updated_by_device_id,
                    },
                );
            }
        }
    }

    // Sessions
    {
        let mut stmt = conn
            .prepare(
                "SELECT work_id, uid, work_uid, unit_uid, source, source_external_id, category,
                        started_at_ms, ended_at_ms, anchor_date, date_precision,
                        active_reading_seconds, lookup_seconds, raw_seconds, media_duration_seconds,
                        characters_read, pages_read, lines_count, lookups_count, cards_mined,
                        notes, is_event_backed, updated_at, updated_by_device_id
                 FROM sessions ORDER BY uid ASC",
            )
            .map_err(crate::db::DbError::Sqlite)?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, Option<String>>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, String>(5)?,
                    r.get::<_, String>(6)?,
                    r.get::<_, Option<i64>>(7)?,
                    r.get::<_, Option<i64>>(8)?,
                    r.get::<_, String>(9)?,
                    r.get::<_, String>(10)?,
                    r.get::<_, f64>(11)?,
                    r.get::<_, f64>(12)?,
                    r.get::<_, f64>(13)?,
                    r.get::<_, f64>(14)?,
                    r.get::<_, i64>(15)?,
                    r.get::<_, i64>(16)?,
                    r.get::<_, i64>(17)?,
                    r.get::<_, i64>(18)?,
                    r.get::<_, i64>(19)?,
                    r.get::<_, String>(20)?,
                    r.get::<_, i64>(21)?,
                    r.get::<_, i64>(22)?,
                    r.get::<_, String>(23)?,
                ))
            })
            .map_err(crate::db::DbError::Sqlite)?;
        for r in rows {
            let (
                work_id,
                uid,
                work_uid,
                unit_uid,
                source,
                source_external_id,
                cat_s,
                started_at_ms,
                ended_at_ms,
                anchor_date,
                prec_s,
                active_reading_seconds,
                lookup_seconds,
                raw_seconds,
                media_duration_seconds,
                characters_read,
                pages_read,
                lines_count,
                lookups_count,
                cards_mined,
                notes,
                is_event_backed,
                updated_at,
                updated_by_device_id,
            ) = r.map_err(crate::db::DbError::Sqlite)?;
            if let Some(work) = works_by_id.get_mut(&work_id) {
                work.sessions.insert(
                    uid.clone(),
                    SessionSnapshot {
                        uid,
                        work_uid,
                        unit_uid,
                        source,
                        source_external_id,
                        category: MediaCategory::from_db(&cat_s).map_err(SyncError::Validation)?,
                        started_at_ms,
                        ended_at_ms,
                        anchor_date,
                        date_precision: DatePrecision::from_db(&prec_s)
                            .map_err(SyncError::Validation)?,
                        active_reading_seconds,
                        lookup_seconds,
                        raw_seconds,
                        media_duration_seconds,
                        characters_read,
                        pages_read,
                        lines_count,
                        lookups_count,
                        cards_mined,
                        notes,
                        is_event_backed: is_event_backed == 1,
                        updated_at,
                        updated_by_device_id,
                    },
                );
            }
        }
    }

    let works: BTreeMap<String, WorkSnapshot> = works_by_id
        .into_values()
        .map(|w| (w.uid.clone(), w))
        .collect();

    // Goals
    let mut goals = BTreeMap::new();
    {
        let mut stmt = conn
            .prepare(
                "SELECT uid, name, metric_type, target_value, start_date, end_date,
                        easy_days_json, updated_at, updated_by_device_id
                 FROM goals ORDER BY uid ASC",
            )
            .map_err(crate::db::DbError::Sqlite)?;
        let rows = stmt
            .query_map([], |r| {
                Ok(GoalSnapshot {
                    uid: r.get(0)?,
                    name: r.get(1)?,
                    metric_type: r.get(2)?,
                    target_value: r.get(3)?,
                    start_date: r.get(4)?,
                    end_date: r.get(5)?,
                    easy_days_json: r.get(6)?,
                    updated_at: r.get(7)?,
                    updated_by_device_id: r.get(8)?,
                })
            })
            .map_err(crate::db::DbError::Sqlite)?;
        for r in rows {
            let g = r.map_err(crate::db::DbError::Sqlite)?;
            goals.insert(g.uid.clone(), g);
        }
    }

    // Strictly allowed settings (whitelisted portable prefs + opt-in media servers / Jimaku)
    let allowed_setting_keys = allowed_sync_setting_keys(settings_opts);
    let mut settings = BTreeMap::new();
    {
        let mut stmt = conn
            .prepare(
                "SELECT key, value, updated_at, updated_by_device_id
                 FROM settings
                 ORDER BY key ASC",
            )
            .map_err(crate::db::DbError::Sqlite)?;
        let rows = stmt
            .query_map([], |r| {
                Ok(SettingSnapshot {
                    key: r.get(0)?,
                    value: r.get(1)?,
                    updated_at: r.get(2)?,
                    updated_by_device_id: r.get(3)?,
                })
            })
            .map_err(crate::db::DbError::Sqlite)?;
        for r in rows {
            let s = r.map_err(crate::db::DbError::Sqlite)?;
            if allowed_setting_keys.contains(&s.key.as_str()) {
                settings.insert(s.key.clone(), s);
            }
        }
    }

    // Tombstones
    let mut sync_tombstones = BTreeMap::new();
    {
        let mut stmt = conn
            .prepare(
                "SELECT entity_kind, entity_uid, deleted_at, deleted_by_device_id
                 FROM sync_tombstones ORDER BY entity_kind ASC, entity_uid ASC",
            )
            .map_err(crate::db::DbError::Sqlite)?;
        let rows = stmt
            .query_map([], |r| {
                Ok(TombstoneSnapshot {
                    entity_kind: r.get(0)?,
                    entity_uid: r.get(1)?,
                    deleted_at: r.get(2)?,
                    deleted_by_device_id: r.get(3)?,
                })
            })
            .map_err(crate::db::DbError::Sqlite)?;
        for r in rows {
            let t = r.map_err(crate::db::DbError::Sqlite)?;
            let k = tombstone_key(&t.entity_kind, &t.entity_uid);
            sync_tombstones.insert(k, t);
        }
    }

    Ok(AggregateSnapshot {
        protocol_version: SYNC_PROTOCOL_VERSION,
        db_schema_version,
        works,
        tags,
        goals,
        settings,
        sync_tombstones,
        cover_blobs,
        media_blobs: BTreeMap::new(),
        event_chunk_index: existing_chunk_index,
    })
}

pub fn load_local_events_conn(conn: &Connection) -> Result<EventChunkPayload, SyncError> {
    let mut reading_events = Vec::new();
    {
        let mut stmt = conn
            .prepare(
                "SELECT re.uid, re.session_uid, w.uid, u.uid, re.timestamp_ms, re.logical_date,
                        re.raw_text, re.cleaned_char_count, re.pages_delta, re.media_position_ms,
                        re.revision, re.source, re.external_line_id, re.normalized_hash, re.anki_note_id
                 FROM reading_events re
                 JOIN works w ON w.id = re.work_id
                 LEFT JOIN units u ON u.id = re.unit_id
                 ORDER BY re.timestamp_ms ASC, re.uid ASC",
            )
            .map_err(crate::db::DbError::Sqlite)?;
        let rows = stmt
            .query_map([], |r| {
                Ok(ReadingEventSnapshot {
                    uid: r.get(0)?,
                    session_uid: r.get(1)?,
                    work_uid: r.get(2)?,
                    unit_uid: r.get(3)?,
                    timestamp_ms: r.get(4)?,
                    logical_date: r.get(5)?,
                    raw_text: r.get(6)?,
                    cleaned_char_count: r.get(7)?,
                    pages_delta: r.get(8)?,
                    media_position_ms: r.get(9)?,
                    revision: r.get(10)?,
                    source: r.get(11)?,
                    external_line_id: r.get(12)?,
                    normalized_hash: r.get(13)?,
                    anki_note_id: r.get(14)?,
                })
            })
            .map_err(crate::db::DbError::Sqlite)?;
        for r in rows {
            reading_events.push(r.map_err(crate::db::DbError::Sqlite)?);
        }
    }

    let mut reading_breaks = Vec::new();
    {
        let mut stmt = conn
            .prepare(
                "SELECT uid, session_uid, timestamp_ms, kind
                 FROM reading_breaks ORDER BY timestamp_ms ASC, uid ASC",
            )
            .map_err(crate::db::DbError::Sqlite)?;
        let rows = stmt
            .query_map([], |r| {
                Ok(ReadingBreakSnapshot {
                    uid: r.get(0)?,
                    session_uid: r.get(1)?,
                    timestamp_ms: r.get(2)?,
                    kind: r.get(3)?,
                })
            })
            .map_err(crate::db::DbError::Sqlite)?;
        for r in rows {
            reading_breaks.push(r.map_err(crate::db::DbError::Sqlite)?);
        }
    }

    let mut lookup_events = Vec::new();
    {
        let mut stmt = conn
            .prepare(
                "SELECT le.uid, le.session_uid, w.uid, u.uid, le.reading_event_uid,
                        le.headword, le.reading, le.surface, le.context_sentence,
                        le.timestamp_ms, le.logical_date, le.dwell_ms, le.mined_event_uid
                 FROM lookup_events le
                 JOIN works w ON w.id = le.work_id
                 LEFT JOIN units u ON u.id = le.unit_id
                 ORDER BY le.timestamp_ms ASC, le.uid ASC",
            )
            .map_err(crate::db::DbError::Sqlite)?;
        let rows = stmt
            .query_map([], |r| {
                Ok(LookupEventSnapshot {
                    uid: r.get(0)?,
                    session_uid: r.get(1)?,
                    work_uid: r.get(2)?,
                    unit_uid: r.get(3)?,
                    reading_event_uid: r.get(4)?,
                    headword: r.get(5)?,
                    reading: r.get(6)?,
                    surface: r.get(7)?,
                    context_sentence: r.get(8)?,
                    timestamp_ms: r.get(9)?,
                    logical_date: r.get(10)?,
                    dwell_ms: r.get(11)?,
                    mined_event_uid: r.get(12)?,
                })
            })
            .map_err(crate::db::DbError::Sqlite)?;
        for r in rows {
            lookup_events.push(r.map_err(crate::db::DbError::Sqlite)?);
        }
    }

    let mut mining_events = Vec::new();
    {
        let mut stmt = conn
            .prepare(
                "SELECT me.uid, me.session_uid, w.uid, u.uid, me.reading_event_uid,
                        me.lookup_event_uid, me.anki_note_id, me.headword,
                        me.has_audio, me.has_screenshot, me.timestamp_ms, me.logical_date
                 FROM mining_events me
                 JOIN works w ON w.id = me.work_id
                 LEFT JOIN units u ON u.id = me.unit_id
                 ORDER BY me.timestamp_ms ASC, me.uid ASC",
            )
            .map_err(crate::db::DbError::Sqlite)?;
        let rows = stmt
            .query_map([], |r| {
                Ok(MiningEventSnapshot {
                    uid: r.get(0)?,
                    session_uid: r.get(1)?,
                    work_uid: r.get(2)?,
                    unit_uid: r.get(3)?,
                    reading_event_uid: r.get(4)?,
                    lookup_event_uid: r.get(5)?,
                    anki_note_id: r.get(6)?,
                    headword: r.get(7)?,
                    has_audio: r.get::<_, i64>(8)? == 1,
                    has_screenshot: r.get::<_, i64>(9)? == 1,
                    timestamp_ms: r.get(10)?,
                    logical_date: r.get(11)?,
                })
            })
            .map_err(crate::db::DbError::Sqlite)?;
        for r in rows {
            mining_events.push(r.map_err(crate::db::DbError::Sqlite)?);
        }
    }

    Ok(EventChunkPayload {
        reading_events,
        reading_breaks,
        lookup_events,
        mining_events,
    })
}

fn reading_event_fingerprint(ev: &ReadingEventSnapshot) -> String {
    format!(
        "re:{}:{}:{}:{}:{}",
        ev.uid,
        ev.revision,
        ev.work_uid,
        ev.unit_uid.as_deref().unwrap_or(""),
        ev.anki_note_id.unwrap_or(0)
    )
}

fn lookup_event_fingerprint(ev: &LookupEventSnapshot) -> String {
    format!(
        "le:{}:{}:{}:{}:{}",
        ev.uid,
        ev.work_uid,
        ev.unit_uid.as_deref().unwrap_or(""),
        ev.mined_event_uid.as_deref().unwrap_or(""),
        ev.dwell_ms
    )
}

fn mining_event_fingerprint(ev: &MiningEventSnapshot) -> String {
    format!(
        "me:{}:{}:{}:{}",
        ev.uid,
        ev.work_uid,
        ev.unit_uid.as_deref().unwrap_or(""),
        ev.anki_note_id.unwrap_or(0)
    )
}

fn break_event_fingerprint(ev: &ReadingBreakSnapshot) -> String {
    format!("rb:{}:{}", ev.uid, ev.kind)
}

pub type IncrementalChunkBuildResult = (
    BTreeMap<String, EventChunkMeta>,
    Vec<(EventChunkMeta, Vec<u8>)>,
);

pub fn build_incremental_event_chunks(
    events: &EventChunkPayload,
    cached_chunks_dir: &Path,
    known_chunk_index: &BTreeMap<String, EventChunkMeta>,
) -> Result<IncrementalChunkBuildResult, SyncError> {
    std::fs::create_dir_all(cached_chunks_dir)?;

    let mut current_re_fps: HashMap<&str, String> = HashMap::new();
    for ev in &events.reading_events {
        current_re_fps.insert(&ev.uid, reading_event_fingerprint(ev));
    }
    let mut current_rb_fps: HashMap<&str, String> = HashMap::new();
    for ev in &events.reading_breaks {
        current_rb_fps.insert(&ev.uid, break_event_fingerprint(ev));
    }
    let mut current_le_fps: HashMap<&str, String> = HashMap::new();
    for ev in &events.lookup_events {
        current_le_fps.insert(&ev.uid, lookup_event_fingerprint(ev));
    }
    let mut current_me_fps: HashMap<&str, String> = HashMap::new();
    for ev in &events.mining_events {
        current_me_fps.insert(&ev.uid, mining_event_fingerprint(ev));
    }

    let mut next_index = BTreeMap::new();
    let mut covered_re = HashSet::new();
    let mut covered_rb = HashSet::new();
    let mut covered_le = HashSet::new();
    let mut covered_me = HashSet::new();

    for (sha, meta) in known_chunk_index {
        let chunk_path = cached_chunks_dir.join(format!("kyaru-events-{sha}.json.gz"));
        let Ok(gz) = std::fs::read(&chunk_path) else {
            continue;
        };
        let Ok(payload) = decompress_json_gzip::<EventChunkPayload>(&gz, Some(sha)) else {
            continue;
        };

        let mut chunk_has_active = false;
        let mut all_matched_or_tombstoned = true;
        for ev in &payload.reading_events {
            if let Some(cur_fp) = current_re_fps.get(ev.uid.as_str()) {
                if *cur_fp == reading_event_fingerprint(ev) {
                    chunk_has_active = true;
                } else {
                    all_matched_or_tombstoned = false;
                    break;
                }
            }
        }
        if all_matched_or_tombstoned {
            for ev in &payload.reading_breaks {
                if let Some(cur_fp) = current_rb_fps.get(ev.uid.as_str()) {
                    if *cur_fp == break_event_fingerprint(ev) {
                        chunk_has_active = true;
                    } else {
                        all_matched_or_tombstoned = false;
                        break;
                    }
                }
            }
        }
        if all_matched_or_tombstoned {
            for ev in &payload.lookup_events {
                if let Some(cur_fp) = current_le_fps.get(ev.uid.as_str()) {
                    if *cur_fp == lookup_event_fingerprint(ev) {
                        chunk_has_active = true;
                    } else {
                        all_matched_or_tombstoned = false;
                        break;
                    }
                }
            }
        }
        if all_matched_or_tombstoned {
            for ev in &payload.mining_events {
                if let Some(cur_fp) = current_me_fps.get(ev.uid.as_str()) {
                    if *cur_fp == mining_event_fingerprint(ev) {
                        chunk_has_active = true;
                    } else {
                        all_matched_or_tombstoned = false;
                        break;
                    }
                }
            }
        }

        if chunk_has_active && all_matched_or_tombstoned {
            for ev in &payload.reading_events {
                if current_re_fps.contains_key(ev.uid.as_str()) {
                    covered_re.insert(ev.uid.clone());
                }
            }
            for ev in &payload.reading_breaks {
                if current_rb_fps.contains_key(ev.uid.as_str()) {
                    covered_rb.insert(ev.uid.clone());
                }
            }
            for ev in &payload.lookup_events {
                if current_le_fps.contains_key(ev.uid.as_str()) {
                    covered_le.insert(ev.uid.clone());
                }
            }
            for ev in &payload.mining_events {
                if current_me_fps.contains_key(ev.uid.as_str()) {
                    covered_me.insert(ev.uid.clone());
                }
            }
            next_index.insert(sha.clone(), meta.clone());
        }
    }

    // Collect uncovered events sorted deterministically by (timestamp_ms, uid).
    enum UncoveredItem<'a> {
        Reading(&'a ReadingEventSnapshot),
        Break(&'a ReadingBreakSnapshot),
        Lookup(&'a LookupEventSnapshot),
        Mining(&'a MiningEventSnapshot),
    }
    impl<'a> UncoveredItem<'a> {
        fn sort_key(&self) -> (i64, u8, &'a str) {
            match self {
                Self::Reading(e) => (e.timestamp_ms, 0, &e.uid),
                Self::Break(e) => (e.timestamp_ms, 1, &e.uid),
                Self::Lookup(e) => (e.timestamp_ms, 2, &e.uid),
                Self::Mining(e) => (e.timestamp_ms, 3, &e.uid),
            }
        }
        fn ts(&self) -> i64 {
            match self {
                Self::Reading(e) => e.timestamp_ms,
                Self::Break(e) => e.timestamp_ms,
                Self::Lookup(e) => e.timestamp_ms,
                Self::Mining(e) => e.timestamp_ms,
            }
        }
    }

    let mut uncovered = Vec::new();
    for ev in &events.reading_events {
        if !covered_re.contains(&ev.uid) {
            uncovered.push(UncoveredItem::Reading(ev));
        }
    }
    for ev in &events.reading_breaks {
        if !covered_rb.contains(&ev.uid) {
            uncovered.push(UncoveredItem::Break(ev));
        }
    }
    for ev in &events.lookup_events {
        if !covered_le.contains(&ev.uid) {
            uncovered.push(UncoveredItem::Lookup(ev));
        }
    }
    for ev in &events.mining_events {
        if !covered_me.contains(&ev.uid) {
            uncovered.push(UncoveredItem::Mining(ev));
        }
    }
    uncovered.sort_by(|a, b| a.sort_key().cmp(&b.sort_key()));

    let mut newly_built = Vec::new();
    for slice in uncovered.chunks(EVENT_CHUNK_MAX_EVENTS) {
        let mut payload = EventChunkPayload::default();
        let mut min_ts = i64::MAX;
        let mut max_ts = i64::MIN;
        for item in slice {
            let ts = item.ts();
            min_ts = min_ts.min(ts);
            max_ts = max_ts.max(ts);
            match item {
                UncoveredItem::Reading(e) => payload.reading_events.push((*e).clone()),
                UncoveredItem::Break(e) => payload.reading_breaks.push((*e).clone()),
                UncoveredItem::Lookup(e) => payload.lookup_events.push((*e).clone()),
                UncoveredItem::Mining(e) => payload.mining_events.push((*e).clone()),
            }
        }
        let (gz, sha) = compress_json_gzip(&payload)?;
        let chunk_path = cached_chunks_dir.join(format!("kyaru-events-{sha}.json.gz"));
        if !chunk_path.exists() {
            std::fs::write(&chunk_path, &gz)?;
        }
        let meta = EventChunkMeta {
            chunk_sha256: sha.clone(),
            events_count: payload.total_events(),
            min_timestamp_ms: min_ts,
            max_timestamp_ms: max_ts,
        };
        next_index.insert(sha, meta.clone());
        newly_built.push((meta, gz));
    }

    Ok((next_index, newly_built))
}

pub fn materialize_snapshot_to_db_conn(
    conn: &mut Connection,
    snapshot: &AggregateSnapshot,
    events: &EventChunkPayload,
    commit_marker_json: Option<&str>,
    strict_replace: bool,
) -> Result<Vec<String>, SyncError> {
    materialize_snapshot_to_db_conn_with_options(
        conn,
        snapshot,
        events,
        commit_marker_json,
        strict_replace,
        SyncSettingsOptions::default(),
    )
}

pub fn materialize_snapshot_to_db_conn_with_options(
    conn: &mut Connection,
    snapshot: &AggregateSnapshot,
    events: &EventChunkPayload,
    commit_marker_json: Option<&str>,
    strict_replace: bool,
    settings_opts: SyncSettingsOptions,
) -> Result<Vec<String>, SyncError> {
    let tx = conn.transaction().map_err(crate::db::DbError::Sqlite)?;
    let now = chrono::Utc::now().timestamp_millis();

    // Suppress automatic tombstone triggers while reconciling remote/merged state.
    tx.execute(
        "INSERT INTO settings (key, value, updated_at, updated_by_device_id)
         VALUES ('__sync_suppress_tombstones', '1', ?1, 'sync')
         ON CONFLICT(key) DO UPDATE SET value = '1', updated_at = excluded.updated_at",
        params![now],
    )
    .map_err(crate::db::DbError::Sqlite)?;

    // Capture local device_id so non-synced settings stay intact.
    let local_device_id: String = tx
        .query_row(
            "SELECT value FROM settings WHERE key = 'device_id'",
            [],
            |r| r.get(0),
        )
        .unwrap_or_else(|_| "local".to_string());

    let mut invalidated_dates: BTreeSet<String> = BTreeSet::new();
    {
        let mut stmt = tx
            .prepare("SELECT DISTINCT anchor_date FROM sessions WHERE date_precision = 'day'")
            .map_err(crate::db::DbError::Sqlite)?;
        let rows = stmt
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(crate::db::DbError::Sqlite)?;
        for r in rows {
            invalidated_dates.insert(r.map_err(crate::db::DbError::Sqlite)?);
        }
    }

    // 1. Reconcile sync_tombstones first.
    tx.execute("DELETE FROM sync_tombstones", [])
        .map_err(crate::db::DbError::Sqlite)?;
    {
        let mut ins = tx
            .prepare(
                "INSERT INTO sync_tombstones (entity_kind, entity_uid, deleted_at, deleted_by_device_id)
                 VALUES (?1, ?2, ?3, ?4)",
            )
            .map_err(crate::db::DbError::Sqlite)?;
        for t in snapshot.sync_tombstones.values() {
            ins.execute(params![
                t.entity_kind,
                t.entity_uid,
                t.deleted_at,
                t.deleted_by_device_id
            ])
            .map_err(crate::db::DbError::Sqlite)?;
        }
    }

    // 2. Reconcile tags (preserving integer IDs where uid already exists).
    let mut existing_tag_uids = Vec::new();
    {
        let mut stmt = tx
            .prepare("SELECT uid FROM tags")
            .map_err(crate::db::DbError::Sqlite)?;
        let rows = stmt
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(crate::db::DbError::Sqlite)?;
        for r in rows {
            existing_tag_uids.push(r.map_err(crate::db::DbError::Sqlite)?);
        }
    }
    for uid in existing_tag_uids {
        if !snapshot.tags.contains_key(&uid) {
            tx.execute("DELETE FROM tags WHERE uid = ?1", params![uid])
                .map_err(crate::db::DbError::Sqlite)?;
        }
    }
    tx.execute(
        "UPDATE tags SET name = '__sync_swap_' || uid",
        [],
    )
    .map_err(crate::db::DbError::Sqlite)?;
    let mut tag_uid_to_id: HashMap<String, i64> = HashMap::new();
    for tag in snapshot.tags.values() {
        tx.execute(
            "INSERT INTO tags (uid, namespace, name, color, updated_at, updated_by_device_id)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(uid) DO UPDATE SET
               namespace = excluded.namespace,
               name = excluded.name,
               color = excluded.color,
               updated_at = excluded.updated_at,
               updated_by_device_id = excluded.updated_by_device_id",
            params![
                tag.uid,
                tag.namespace.as_str(),
                tag.name,
                tag.color,
                tag.updated_at,
                tag.updated_by_device_id
            ],
        )
        .map_err(crate::db::DbError::Sqlite)?;
        let tid: i64 = tx
            .query_row(
                "SELECT id FROM tags WHERE uid = ?1",
                params![tag.uid],
                |r| r.get(0),
            )
            .map_err(crate::db::DbError::Sqlite)?;
        tag_uid_to_id.insert(tag.uid.clone(), tid);
    }

    // 3. Reconcile works, units, milestones, work_tags, sessions.
    let mut existing_work_uids = Vec::new();
    {
        let mut stmt = tx
            .prepare("SELECT uid FROM works")
            .map_err(crate::db::DbError::Sqlite)?;
        let rows = stmt
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(crate::db::DbError::Sqlite)?;
        for r in rows {
            existing_work_uids.push(r.map_err(crate::db::DbError::Sqlite)?);
        }
    }
    let mut retired_work_uids = Vec::new();
    for uid in existing_work_uids {
        if !snapshot.works.contains_key(&uid) {
            retired_work_uids.push(uid);
        }
    }
    tx.execute(
        "UPDATE works SET variant = '__sync_swap_' || uid",
        [],
    )
    .map_err(crate::db::DbError::Sqlite)?;

    let mut work_uid_to_id: HashMap<String, i64> = HashMap::new();
    let mut unit_uid_to_id: HashMap<String, i64> = HashMap::new();
    let mut valid_session_uids: HashSet<String> = HashSet::new();

    for work in snapshot.works.values() {
        let extra_json = serde_json::to_string(&work.extra_data).unwrap_or_else(|_| "{}".into());
        tx.execute(
            "INSERT INTO works (
                uid, title, variant, category, subcategory, status, tracking_status,
                language, description, cover_blob_sha256, character_count_target,
                unit_count_target, extra_data, created_at, updated_at, updated_by_device_id
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)
             ON CONFLICT(uid) DO UPDATE SET
               title = excluded.title,
               variant = excluded.variant,
               category = excluded.category,
               subcategory = excluded.subcategory,
               status = excluded.status,
               tracking_status = excluded.tracking_status,
               language = excluded.language,
               description = excluded.description,
               cover_blob_sha256 = excluded.cover_blob_sha256,
               character_count_target = excluded.character_count_target,
               unit_count_target = excluded.unit_count_target,
               extra_data = excluded.extra_data,
               created_at = excluded.created_at,
               updated_at = excluded.updated_at,
               updated_by_device_id = excluded.updated_by_device_id",
            params![
                work.uid,
                work.title,
                work.variant,
                work.category.as_str(),
                work.subcategory,
                work.status.as_str(),
                work.tracking_status.as_str(),
                work.language,
                work.description,
                work.cover_blob_sha256,
                work.character_count_target,
                work.unit_count_target,
                extra_json,
                work.created_at,
                work.updated_at,
                work.updated_by_device_id
            ],
        )
        .map_err(crate::db::DbError::Sqlite)?;
        let work_id: i64 = tx
            .query_row(
                "SELECT id FROM works WHERE uid = ?1",
                params![work.uid],
                |r| r.get(0),
            )
            .map_err(crate::db::DbError::Sqlite)?;
        work_uid_to_id.insert(work.uid.clone(), work_id);

        // Work tags
        tx.execute("DELETE FROM work_tags WHERE work_id = ?1", params![work_id])
            .map_err(crate::db::DbError::Sqlite)?;
        for t_uid in &work.tag_uids {
            if let Some(&tid) = tag_uid_to_id.get(t_uid) {
                tx.execute(
                    "INSERT OR IGNORE INTO work_tags (work_id, tag_id, updated_at) VALUES (?1, ?2, ?3)",
                    params![work_id, tid, work.updated_at],
                )
                .map_err(crate::db::DbError::Sqlite)?;
            }
        }

        // Units: delete removed units first so unique (work_id, unit_kind, number_label, title) won't collide.
        let mut cur_unit_uids = Vec::new();
        {
            let mut stmt = tx
                .prepare("SELECT uid FROM units WHERE work_id = ?1")
                .map_err(crate::db::DbError::Sqlite)?;
            let rows = stmt
                .query_map(params![work_id], |r| r.get::<_, String>(0))
                .map_err(crate::db::DbError::Sqlite)?;
            for r in rows {
                cur_unit_uids.push(r.map_err(crate::db::DbError::Sqlite)?);
            }
        }
        for u_uid in cur_unit_uids {
            if !work.units.contains_key(&u_uid) {
                tx.execute("DELETE FROM units WHERE uid = ?1", params![u_uid])
                    .map_err(crate::db::DbError::Sqlite)?;
            }
        }
        tx.execute(
            "UPDATE units SET number_label = '__sync_swap_' || uid WHERE work_id = ?1",
            params![work_id],
        )
        .map_err(crate::db::DbError::Sqlite)?;
        for unit in work.units.values() {
            let existing_prog: Option<String> = tx
                .query_row(
                    "SELECT reader_progress_json FROM units WHERE uid = ?1",
                    params![unit.uid],
                    |r| r.get(0),
                )
                .ok();
            let merged_progress_json =
                preserve_local_sidecar_uris(existing_prog.as_deref(), &unit.reader_progress_json);
            tx.execute(
                "INSERT INTO units (
                    uid, work_id, work_uid, unit_kind, sort_index, number_label, title,
                    character_count, page_count, duration_seconds, cover_blob_sha256,
                    tracking_status, media_asset_uri, media_asset_sha256, reader_progress_json,
                    created_at, updated_at, updated_by_device_id
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18)
                 ON CONFLICT(uid) DO UPDATE SET
                   work_id = excluded.work_id,
                   work_uid = excluded.work_uid,
                   unit_kind = excluded.unit_kind,
                   sort_index = excluded.sort_index,
                   number_label = excluded.number_label,
                   title = excluded.title,
                   character_count = excluded.character_count,
                   page_count = excluded.page_count,
                   duration_seconds = excluded.duration_seconds,
                   cover_blob_sha256 = excluded.cover_blob_sha256,
                   tracking_status = excluded.tracking_status,
                   media_asset_uri = CASE
                       WHEN units.media_asset_uri IS NOT NULL AND trim(units.media_asset_uri) != '' THEN units.media_asset_uri
                       ELSE excluded.media_asset_uri
                   END,
                   media_asset_sha256 = excluded.media_asset_sha256,
                   reader_progress_json = excluded.reader_progress_json,
                   created_at = excluded.created_at,
                   updated_at = excluded.updated_at,
                   updated_by_device_id = excluded.updated_by_device_id",
                params![
                    unit.uid,
                    work_id,
                    work.uid,
                    unit.unit_kind.as_str(),
                    unit.sort_index,
                    unit.number_label,
                    unit.title,
                    unit.character_count,
                    unit.page_count,
                    unit.duration_seconds,
                    unit.cover_blob_sha256,
                    unit.tracking_status.as_str(),
                    unit.media_asset_uri,
                    unit.media_asset_sha256,
                    merged_progress_json,
                    unit.created_at,
                    unit.updated_at,
                    unit.updated_by_device_id
                ],
            )
            .map_err(crate::db::DbError::Sqlite)?;
            let unit_id: i64 = tx
                .query_row(
                    "SELECT id FROM units WHERE uid = ?1",
                    params![unit.uid],
                    |r| r.get(0),
                )
                .map_err(crate::db::DbError::Sqlite)?;
            unit_uid_to_id.insert(unit.uid.clone(), unit_id);
        }

        // Milestones
        let mut cur_ms_uids = Vec::new();
        {
            let mut stmt = tx
                .prepare("SELECT uid FROM milestones WHERE work_id = ?1")
                .map_err(crate::db::DbError::Sqlite)?;
            let rows = stmt
                .query_map(params![work_id], |r| r.get::<_, String>(0))
                .map_err(crate::db::DbError::Sqlite)?;
            for r in rows {
                cur_ms_uids.push(r.map_err(crate::db::DbError::Sqlite)?);
            }
        }
        for m_uid in cur_ms_uids {
            if !work.milestones.contains_key(&m_uid) {
                tx.execute("DELETE FROM milestones WHERE uid = ?1", params![m_uid])
                    .map_err(crate::db::DbError::Sqlite)?;
            }
        }
        for ms in work.milestones.values() {
            tx.execute(
                "INSERT INTO milestones (
                    uid, work_id, work_uid, unit_uid, name, duration_minutes, characters,
                    date, updated_at, updated_by_device_id
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
                 ON CONFLICT(uid) DO UPDATE SET
                   work_id = excluded.work_id,
                   work_uid = excluded.work_uid,
                   unit_uid = excluded.unit_uid,
                   name = excluded.name,
                   duration_minutes = excluded.duration_minutes,
                   characters = excluded.characters,
                   date = excluded.date,
                   updated_at = excluded.updated_at,
                   updated_by_device_id = excluded.updated_by_device_id",
                params![
                    ms.uid,
                    work_id,
                    work.uid,
                    ms.unit_uid,
                    ms.name,
                    ms.duration_minutes,
                    ms.characters,
                    ms.date,
                    ms.updated_at,
                    ms.updated_by_device_id
                ],
            )
            .map_err(crate::db::DbError::Sqlite)?;
        }
    }

    // Sessions: handle sessions globally so work reassignments across works don't lose events via CASCADE.
    let mut existing_session_uids = Vec::new();
    {
        let mut stmt = tx
            .prepare("SELECT uid FROM sessions")
            .map_err(crate::db::DbError::Sqlite)?;
        let rows = stmt
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(crate::db::DbError::Sqlite)?;
        for r in rows {
            existing_session_uids.push(r.map_err(crate::db::DbError::Sqlite)?);
        }
    }
    for work in snapshot.works.values() {
        let work_id = work_uid_to_id[&work.uid];
        for sess in work.sessions.values() {
            valid_session_uids.insert(sess.uid.clone());
            if sess.date_precision == DatePrecision::Day {
                invalidated_dates.insert(sess.anchor_date.clone());
            }
            let unit_id = sess
                .unit_uid
                .as_deref()
                .and_then(|u| unit_uid_to_id.get(u).copied());
            let unit_uid = unit_id.and(sess.unit_uid.as_ref());
            tx.execute(
                "INSERT INTO sessions (
                    uid, work_id, work_uid, unit_id, unit_uid, source, source_external_id,
                    category, started_at_ms, ended_at_ms, anchor_date, date_precision,
                    active_reading_seconds, lookup_seconds, raw_seconds, media_duration_seconds,
                    characters_read, pages_read, lines_count, lookups_count, cards_mined,
                    notes, is_event_backed, updated_at, updated_by_device_id
                 ) VALUES (
                    ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12,
                    ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24, ?25
                 )
                 ON CONFLICT(uid) DO UPDATE SET
                   work_id = excluded.work_id,
                   work_uid = excluded.work_uid,
                   unit_id = excluded.unit_id,
                   unit_uid = excluded.unit_uid,
                   source = excluded.source,
                   source_external_id = excluded.source_external_id,
                   category = excluded.category,
                   started_at_ms = excluded.started_at_ms,
                   ended_at_ms = excluded.ended_at_ms,
                   anchor_date = excluded.anchor_date,
                   date_precision = excluded.date_precision,
                   active_reading_seconds = excluded.active_reading_seconds,
                   lookup_seconds = excluded.lookup_seconds,
                   raw_seconds = excluded.raw_seconds,
                   media_duration_seconds = excluded.media_duration_seconds,
                   characters_read = excluded.characters_read,
                   pages_read = excluded.pages_read,
                   lines_count = excluded.lines_count,
                   lookups_count = excluded.lookups_count,
                   cards_mined = excluded.cards_mined,
                   notes = excluded.notes,
                   is_event_backed = excluded.is_event_backed,
                   updated_at = excluded.updated_at,
                   updated_by_device_id = excluded.updated_by_device_id",
                params![
                    sess.uid,
                    work_id,
                    work.uid,
                    unit_id,
                    unit_uid,
                    sess.source,
                    sess.source_external_id,
                    sess.category.as_str(),
                    sess.started_at_ms,
                    sess.ended_at_ms,
                    sess.anchor_date,
                    sess.date_precision.as_str(),
                    sess.active_reading_seconds,
                    sess.lookup_seconds,
                    sess.raw_seconds,
                    sess.media_duration_seconds,
                    sess.characters_read,
                    sess.pages_read,
                    sess.lines_count,
                    sess.lookups_count,
                    sess.cards_mined,
                    sess.notes,
                    if sess.is_event_backed { 1 } else { 0 },
                    sess.updated_at,
                    sess.updated_by_device_id
                ],
            )
            .map_err(crate::db::DbError::Sqlite)?;
        }
    }

    // 4. Reconcile goals
    let mut existing_goal_uids = Vec::new();
    {
        let mut stmt = tx
            .prepare("SELECT uid FROM goals")
            .map_err(crate::db::DbError::Sqlite)?;
        let rows = stmt
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(crate::db::DbError::Sqlite)?;
        for r in rows {
            existing_goal_uids.push(r.map_err(crate::db::DbError::Sqlite)?);
        }
    }
    for uid in existing_goal_uids {
        if !snapshot.goals.contains_key(&uid) {
            tx.execute("DELETE FROM goals WHERE uid = ?1", params![uid])
                .map_err(crate::db::DbError::Sqlite)?;
        }
    }
    for goal in snapshot.goals.values() {
        tx.execute(
            "INSERT INTO goals (
                uid, name, metric_type, target_value, start_date, end_date,
                easy_days_json, updated_at, updated_by_device_id
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
             ON CONFLICT(uid) DO UPDATE SET
               name = excluded.name,
               metric_type = excluded.metric_type,
               target_value = excluded.target_value,
               start_date = excluded.start_date,
               end_date = excluded.end_date,
               easy_days_json = excluded.easy_days_json,
               updated_at = excluded.updated_at,
               updated_by_device_id = excluded.updated_by_device_id",
            params![
                goal.uid,
                goal.name,
                goal.metric_type,
                goal.target_value,
                goal.start_date,
                goal.end_date,
                goal.easy_days_json,
                goal.updated_at,
                goal.updated_by_device_id
            ],
        )
        .map_err(crate::db::DbError::Sqlite)?;
    }

    // 5. Reconcile allowed settings (never deleting/overwriting un-opted-in local credentials)
    let allowed_setting_keys = allowed_sync_setting_keys(settings_opts);
    for setting in snapshot.settings.values() {
        if allowed_setting_keys.contains(&setting.key.as_str()) {
            tx.execute(
                "INSERT INTO settings (key, value, updated_at, updated_by_device_id)
                 VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(key) DO UPDATE SET
                   value = excluded.value,
                   updated_at = excluded.updated_at,
                   updated_by_device_id = excluded.updated_by_device_id",
                params![
                    setting.key,
                    setting.value,
                    setting.updated_at,
                    setting.updated_by_device_id
                ],
            )
            .map_err(crate::db::DbError::Sqlite)?;
        }
    }

    // 6. Delete locally present events that are now tombstoned.
    for t in snapshot.sync_tombstones.values() {
        match t.entity_kind.as_str() {
            "reading_event" => {
                tx.execute("DELETE FROM reading_events WHERE uid = ?1", params![t.entity_uid])
                    .map_err(crate::db::DbError::Sqlite)?;
            }
            "lookup_event" => {
                tx.execute("DELETE FROM lookup_events WHERE uid = ?1", params![t.entity_uid])
                    .map_err(crate::db::DbError::Sqlite)?;
            }
            "mining_event" => {
                tx.execute("DELETE FROM mining_events WHERE uid = ?1", params![t.entity_uid])
                    .map_err(crate::db::DbError::Sqlite)?;
            }
            _ => {}
        }
    }

    // 7. Upsert downloaded event chunks minus tombstones.
    let is_tombstoned = |kind: &str, uid: &str| -> bool {
        snapshot
            .sync_tombstones
            .contains_key(&tombstone_key(kind, uid))
    };

    let mut kept_re_uids: HashSet<&str> = HashSet::new();
    let mut kept_rb_uids: HashSet<&str> = HashSet::new();
    let mut kept_le_uids: HashSet<&str> = HashSet::new();
    let mut kept_me_uids: HashSet<&str> = HashSet::new();

    for ev in &events.reading_events {
        if is_tombstoned("reading_event", &ev.uid) || !valid_session_uids.contains(&ev.session_uid) {
            continue;
        }
        let Some(&work_id) = work_uid_to_id.get(&ev.work_uid) else {
            continue;
        };
        kept_re_uids.insert(ev.uid.as_str());
        let unit_id = ev
            .unit_uid
            .as_deref()
            .and_then(|u| unit_uid_to_id.get(u).copied());

        // Skip if existing event has higher or equal revision AND same work_id/unit_id/session_uid.
        let existing_meta: Option<(i64, String, i64, Option<i64>, String)> = tx
            .query_row(
                "SELECT revision, session_uid, work_id, unit_id, raw_text FROM reading_events WHERE uid = ?1",
                params![ev.uid],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )
            .map_err(crate::db::DbError::Sqlite)
            .ok();

        if let Some((cur_rev, cur_sess, cur_wid, cur_uid, cur_text)) = existing_meta {
            if (!strict_replace && cur_rev > ev.revision)
                || (cur_rev == ev.revision
                    && cur_sess == ev.session_uid
                    && cur_wid == work_id
                    && cur_uid == unit_id
                    && cur_text == ev.raw_text)
            {
                continue;
            }
            if cur_text != ev.raw_text {
                tx.execute(
                    "DELETE FROM word_occurrences WHERE reading_event_uid = ?1",
                    params![ev.uid],
                )
                .map_err(crate::db::DbError::Sqlite)?;
                tx.execute(
                    "DELETE FROM kanji_occurrences WHERE reading_event_uid = ?1",
                    params![ev.uid],
                )
                .map_err(crate::db::DbError::Sqlite)?;
            }
        }

        // Guard against external_line_id collision across distinct UIDs.
        if let Some(ref ext_id) = ev.external_line_id {
            let clash: Option<String> = tx
                .query_row(
                    "SELECT uid FROM reading_events WHERE source = ?1 AND external_line_id = ?2",
                    params![ev.source, ext_id],
                    |r| r.get(0),
                )
                .map_err(crate::db::DbError::Sqlite)
                .ok();
            if clash.as_deref().is_some_and(|existing_uid| existing_uid != ev.uid) {
                continue;
            }
        }

        let tokenized_flag = if ev.cleaned_char_count == 0 { 1 } else { 0 };
        tx.execute(
            "INSERT INTO reading_events (
                uid, session_uid, work_id, unit_id, timestamp_ms, logical_date,
                raw_text, cleaned_char_count, pages_delta, media_position_ms,
                revision, tokenized, source, external_line_id, normalized_hash, anki_note_id
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)
             ON CONFLICT(uid) DO UPDATE SET
               session_uid = excluded.session_uid,
               work_id = excluded.work_id,
               unit_id = excluded.unit_id,
               timestamp_ms = excluded.timestamp_ms,
               logical_date = excluded.logical_date,
               raw_text = excluded.raw_text,
               cleaned_char_count = excluded.cleaned_char_count,
               pages_delta = excluded.pages_delta,
               media_position_ms = excluded.media_position_ms,
               revision = excluded.revision,
               source = excluded.source,
               external_line_id = excluded.external_line_id,
               normalized_hash = excluded.normalized_hash,
               anki_note_id = COALESCE(excluded.anki_note_id, reading_events.anki_note_id),
               tokenized = CASE WHEN reading_events.raw_text = excluded.raw_text THEN reading_events.tokenized ELSE excluded.tokenized END",
            params![
                ev.uid,
                ev.session_uid,
                work_id,
                unit_id,
                ev.timestamp_ms,
                ev.logical_date,
                ev.raw_text,
                ev.cleaned_char_count,
                ev.pages_delta,
                ev.media_position_ms,
                ev.revision,
                tokenized_flag,
                ev.source,
                ev.external_line_id,
                ev.normalized_hash,
                ev.anki_note_id
            ],
        )
        .map_err(crate::db::DbError::Sqlite)?;
        invalidated_dates.insert(ev.logical_date.clone());
    }

    for br in &events.reading_breaks {
        if !valid_session_uids.contains(&br.session_uid) {
            continue;
        }
        kept_rb_uids.insert(br.uid.as_str());
        tx.execute(
            "INSERT OR IGNORE INTO reading_breaks (uid, session_uid, timestamp_ms, kind)
             VALUES (?1, ?2, ?3, ?4)",
            params![br.uid, br.session_uid, br.timestamp_ms, br.kind],
        )
        .map_err(crate::db::DbError::Sqlite)?;
    }

    for lk in &events.lookup_events {
        if is_tombstoned("lookup_event", &lk.uid) || !valid_session_uids.contains(&lk.session_uid) {
            continue;
        }
        let Some(&work_id) = work_uid_to_id.get(&lk.work_uid) else {
            continue;
        };
        kept_le_uids.insert(lk.uid.as_str());
        let unit_id = lk
            .unit_uid
            .as_deref()
            .and_then(|u| unit_uid_to_id.get(u).copied());
        let word_id = resolve_or_upsert_word_sync(
            &tx,
            &lk.headword,
            &lk.reading,
            lk.timestamp_ms,
            work_id,
            lk.reading_event_uid.as_deref(),
        )?;
        let valid_re_uid = lk.reading_event_uid.as_deref().filter(|u| {
            tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM reading_events WHERE uid = ?1)",
                params![u],
                |r| r.get::<_, i64>(0),
            )
            .unwrap_or(0)
                == 1
        });
        tx.execute(
            "INSERT INTO lookup_events (
                uid, session_uid, work_id, unit_id, reading_event_uid, word_id,
                headword, reading, surface, context_sentence, timestamp_ms, logical_date,
                dwell_ms, mined_event_uid
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)
             ON CONFLICT(uid) DO UPDATE SET
               session_uid = excluded.session_uid,
               work_id = excluded.work_id,
               unit_id = excluded.unit_id,
               reading_event_uid = COALESCE(excluded.reading_event_uid, lookup_events.reading_event_uid),
               dwell_ms = excluded.dwell_ms,
               mined_event_uid = COALESCE(excluded.mined_event_uid, lookup_events.mined_event_uid)",
            params![
                lk.uid,
                lk.session_uid,
                work_id,
                unit_id,
                valid_re_uid,
                word_id,
                lk.headword,
                lk.reading,
                lk.surface,
                lk.context_sentence,
                lk.timestamp_ms,
                lk.logical_date,
                lk.dwell_ms,
                lk.mined_event_uid
            ],
        )
        .map_err(crate::db::DbError::Sqlite)?;
        invalidated_dates.insert(lk.logical_date.clone());
    }

    for mn in &events.mining_events {
        if is_tombstoned("mining_event", &mn.uid) || !valid_session_uids.contains(&mn.session_uid) {
            continue;
        }
        let Some(&work_id) = work_uid_to_id.get(&mn.work_uid) else {
            continue;
        };
        kept_me_uids.insert(mn.uid.as_str());
        let unit_id = mn
            .unit_uid
            .as_deref()
            .and_then(|u| unit_uid_to_id.get(u).copied());
        let word_id = if !mn.headword.trim().is_empty() {
            Some(resolve_or_upsert_word_sync(
                &tx,
                &mn.headword,
                "",
                mn.timestamp_ms,
                work_id,
                mn.reading_event_uid.as_deref(),
            )?)
        } else {
            None
        };
        let valid_re_uid = mn.reading_event_uid.as_deref().filter(|u| {
            tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM reading_events WHERE uid = ?1)",
                params![u],
                |r| r.get::<_, i64>(0),
            )
            .unwrap_or(0)
                == 1
        });
        let valid_lk_uid = mn.lookup_event_uid.as_deref().filter(|u| {
            tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM lookup_events WHERE uid = ?1)",
                params![u],
                |r| r.get::<_, i64>(0),
            )
            .unwrap_or(0)
                == 1
        });
        tx.execute(
            "INSERT INTO mining_events (
                uid, session_uid, work_id, unit_id, reading_event_uid, lookup_event_uid,
                word_id, anki_note_id, headword, has_audio, has_screenshot, timestamp_ms, logical_date
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
             ON CONFLICT(uid) DO UPDATE SET
               session_uid = excluded.session_uid,
               work_id = excluded.work_id,
               unit_id = excluded.unit_id,
               reading_event_uid = COALESCE(excluded.reading_event_uid, mining_events.reading_event_uid),
               lookup_event_uid = COALESCE(excluded.lookup_event_uid, mining_events.lookup_event_uid),
               anki_note_id = COALESCE(excluded.anki_note_id, mining_events.anki_note_id)",
            params![
                mn.uid,
                mn.session_uid,
                work_id,
                unit_id,
                valid_re_uid,
                valid_lk_uid,
                word_id,
                mn.anki_note_id,
                mn.headword,
                if mn.has_audio { 1 } else { 0 },
                if mn.has_screenshot { 1 } else { 0 },
                mn.timestamp_ms,
                mn.logical_date
            ],
        )
        .map_err(crate::db::DbError::Sqlite)?;
        invalidated_dates.insert(mn.logical_date.clone());
    }

    if strict_replace {
        let mut stale_mining = Vec::new();
        {
            let mut stmt = tx
                .prepare("SELECT uid, logical_date FROM mining_events")
                .map_err(crate::db::DbError::Sqlite)?;
            let rows = stmt
                .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
                .map_err(crate::db::DbError::Sqlite)?;
            for r in rows {
                let (uid, d) = r.map_err(crate::db::DbError::Sqlite)?;
                if !kept_me_uids.contains(uid.as_str()) {
                    stale_mining.push((uid, d));
                }
            }
        }
        for (uid, d) in stale_mining {
            tx.execute("DELETE FROM mining_events WHERE uid = ?1", params![uid])
                .map_err(crate::db::DbError::Sqlite)?;
            invalidated_dates.insert(d);
        }

        let mut stale_lookups = Vec::new();
        {
            let mut stmt = tx
                .prepare("SELECT uid, logical_date FROM lookup_events")
                .map_err(crate::db::DbError::Sqlite)?;
            let rows = stmt
                .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
                .map_err(crate::db::DbError::Sqlite)?;
            for r in rows {
                let (uid, d) = r.map_err(crate::db::DbError::Sqlite)?;
                if !kept_le_uids.contains(uid.as_str()) {
                    stale_lookups.push((uid, d));
                }
            }
        }
        for (uid, d) in stale_lookups {
            tx.execute("DELETE FROM lookup_events WHERE uid = ?1", params![uid])
                .map_err(crate::db::DbError::Sqlite)?;
            invalidated_dates.insert(d);
        }

        let mut stale_breaks = Vec::new();
        {
            let mut stmt = tx
                .prepare("SELECT uid FROM reading_breaks")
                .map_err(crate::db::DbError::Sqlite)?;
            let rows = stmt
                .query_map([], |r| r.get::<_, String>(0))
                .map_err(crate::db::DbError::Sqlite)?;
            for r in rows {
                let uid = r.map_err(crate::db::DbError::Sqlite)?;
                if !kept_rb_uids.contains(uid.as_str()) {
                    stale_breaks.push(uid);
                }
            }
        }
        for uid in stale_breaks {
            tx.execute("DELETE FROM reading_breaks WHERE uid = ?1", params![uid])
                .map_err(crate::db::DbError::Sqlite)?;
        }

        let mut stale_reading = Vec::new();
        {
            let mut stmt = tx
                .prepare("SELECT uid, logical_date FROM reading_events")
                .map_err(crate::db::DbError::Sqlite)?;
            let rows = stmt
                .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
                .map_err(crate::db::DbError::Sqlite)?;
            for r in rows {
                let (uid, d) = r.map_err(crate::db::DbError::Sqlite)?;
                if !kept_re_uids.contains(uid.as_str()) {
                    stale_reading.push((uid, d));
                }
            }
        }
        for (uid, d) in stale_reading {
            tx.execute("DELETE FROM reading_events WHERE uid = ?1", params![uid])
                .map_err(crate::db::DbError::Sqlite)?;
            invalidated_dates.insert(d);
        }
    }

    // 8. Remap words.first_seen_work_id before deleting retired sessions/works so
    //    MergeHistories preserves vocabulary novelty attribution and tokenized caches.
    tx.execute(
        "UPDATE words
         SET first_seen_work_id = (
             SELECT re.work_id FROM reading_events re WHERE re.uid = words.first_seen_event_uid
         )
         WHERE first_seen_event_uid IS NOT NULL
           AND EXISTS (SELECT 1 FROM reading_events re WHERE re.uid = words.first_seen_event_uid)",
        [],
    )
    .map_err(crate::db::DbError::Sqlite)?;
    for r_uid in &retired_work_uids {
        if let Ok(retired_id) = tx.query_row(
            "SELECT id FROM works WHERE uid = ?1",
            params![r_uid],
            |r| r.get::<_, i64>(0),
        ) {
            tx.execute(
                "UPDATE words
                 SET first_seen_work_id = COALESCE(
                     (SELECT re.work_id
                      FROM word_occurrences wo
                      JOIN reading_events re ON re.uid = wo.reading_event_uid
                      WHERE wo.word_id = words.id AND re.work_id != ?1
                      ORDER BY re.timestamp_ms ASC LIMIT 1),
                     (SELECT le.work_id FROM lookup_events le WHERE le.word_id = words.id AND le.work_id != ?1 ORDER BY le.timestamp_ms ASC LIMIT 1),
                     (SELECT me.work_id FROM mining_events me WHERE me.word_id = words.id AND me.work_id != ?1 ORDER BY me.timestamp_ms ASC LIMIT 1)
                 )
                 WHERE first_seen_work_id = ?1",
                params![retired_id],
            )
            .map_err(crate::db::DbError::Sqlite)?;
        }
    }

    // 9. Delete retired sessions and works now that surviving children/events are reassigned.
    for s_uid in existing_session_uids {
        if !valid_session_uids.contains(&s_uid) {
            tx.execute("DELETE FROM sessions WHERE uid = ?1", params![s_uid])
                .map_err(crate::db::DbError::Sqlite)?;
        }
    }
    for w_uid in retired_work_uids {
        tx.execute("DELETE FROM works WHERE uid = ?1", params![w_uid])
            .map_err(crate::db::DbError::Sqlite)?;
    }

    // Invalidate rollups for all touched logical dates.
    let mut dates_out: Vec<String> = invalidated_dates.into_iter().collect();
    dates_out.sort();
    for d in &dates_out {
        crate::telemetry::rollups::invalidate_rollup_date(&tx, d)?;
    }

    // Write crash-recovery commit marker inside the DB transaction.
    if let Some(marker) = commit_marker_json {
        tx.execute(
            "INSERT INTO settings (key, value, updated_at, updated_by_device_id)
             VALUES ('__sync_apply_commit_marker', ?1, ?2, ?3)
             ON CONFLICT(key) DO UPDATE SET
               value = excluded.value,
               updated_at = excluded.updated_at,
               updated_by_device_id = excluded.updated_by_device_id",
            params![marker, now, local_device_id],
        )
        .map_err(crate::db::DbError::Sqlite)?;
    }

    // Re-enable tombstone triggers before commit.
    tx.execute(
        "DELETE FROM settings WHERE key = '__sync_suppress_tombstones'",
        [],
    )
    .map_err(crate::db::DbError::Sqlite)?;

    tx.commit().map_err(crate::db::DbError::Sqlite)?;
    Ok(dates_out)
}

fn resolve_or_upsert_word_sync(
    tx: &Connection,
    headword: &str,
    reading: &str,
    ts: i64,
    work_id: i64,
    reading_event_uid: Option<&str>,
) -> Result<i64, SyncError> {
    let hw = headword.trim();
    let rd = crate::nlp::katakana_to_hiragana(reading.trim());
    let valid_ev: Option<String> = reading_event_uid.and_then(|u| {
        tx.query_row(
            "SELECT uid FROM reading_events WHERE uid = ?1",
            params![u],
            |r| r.get(0),
        )
        .ok()
    });
    tx.execute(
        "INSERT INTO words (headword, reading, first_seen_ms, first_seen_event_uid, first_seen_work_id, last_seen_ms)
         VALUES (?1, ?2, ?3, ?4, ?5, ?3)
         ON CONFLICT(headword, reading) DO UPDATE SET
           last_seen_ms = MAX(COALESCE(words.last_seen_ms, 0), excluded.last_seen_ms)",
        params![hw, rd, ts, valid_ev, work_id],
    )
    .map_err(crate::db::DbError::Sqlite)?;
    let id: i64 = tx
        .query_row(
            "SELECT id FROM words WHERE headword = ?1 AND reading = ?2",
            params![hw, rd],
            |r| r.get(0),
        )
        .map_err(crate::db::DbError::Sqlite)?;
    Ok(id)
}

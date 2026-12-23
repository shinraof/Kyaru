//! Android target adapters for Hoshi EPUB progress (`Hoshi-Reader-Android`).
//!
//! Translates bidirectionally between Kyaru's `units.reader_progress_json`
//! (`HoshiEpubProgress`) + `sessions` and Hoshi-Reader-Android's exact formats:
//! 1. Google Drive sync (`Hoshi Reader/state/<syncKey>.json`, `formatVersion: 1`, `drive.file`)
//! 2. Local / Syncthing folder (`state/<syncKey>.json` OR `Books/<folder>/` sidecars)
//! 3. Backup archives (`.hoshi` / `.zip` import + Kyaru progress `.zip` export)

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs::{self, File};
use std::io::{Cursor, Read, Write};
use std::path::{Component, Path, PathBuf};

use base64::engine::general_purpose::STANDARD as BASE64_STD;
use base64::Engine as _;
use chrono::{NaiveDate, NaiveTime, TimeZone, Utc};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use unicode_normalization::UnicodeNormalization;
use uuid::Uuid;
use zip::write::SimpleFileOptions;
use zip::{ZipArchive, ZipWriter};

use crate::db::library::get_unit_by_uid;
use crate::db::models::TrackingStatus;
use crate::db::{DbError, DbHandle, DbPriority};
use crate::epub::{self, EpubCache, EpubStripOptions};
use crate::media_assets::{
    self, HoshiEpubBookmark, HoshiEpubProgress, HoshiHighlight, HoshiHighlightColor,
    HoshiSasayakiProgress, MediaAssetKind, MediaAssetStore, SaveUnitReaderProgressInput,
    UnitReaderProgress,
};
use crate::sync::google_drive::{DriveItemMeta, GoogleDriveTransport};
use crate::sync::SyncController;
use crate::telemetry::config::load_telemetry_config;
use crate::telemetry::rollups::{invalidate_rollup_date, rebuild_stale_rollups_conn};
use crate::telemetry::time::{logical_stats_date_str, parse_tz};

const SETTINGS_HOSHI_ANDROID_CONFIG: &str = "__hoshi_android_config";
const SESSION_SOURCE_HOSHI_ANDROID: &str = "hoshi:android";

/// Apple Core Foundation reference date offset (`2001-01-01T00:00:00Z`) in seconds.
pub const APPLE_EPOCH_OFFSET_SECS: f64 = 978_307_200.0;

const MAX_PATH_COMPONENT_UTF8_BYTES: usize = 255;
const MAX_BOOK_STORAGE_BASENAME_UTF8_BYTES: usize = MAX_PATH_COMPONENT_UTF8_BYTES - ".epub".len();
const STATISTICS_ARCHIVE_DIR: &str = "statistics_archive";
const HASH_HEX_LENGTH: usize = 16;
const HASH_SUFFIX_UTF8_BYTES: usize = HASH_HEX_LENGTH + 1;

const MAX_ARCHIVE_BASE64_BYTES: usize = 96 * 1024 * 1024;
const MAX_ARCHIVE_ZIP_BYTES: usize = 64 * 1024 * 1024;
const MAX_ARCHIVE_ENTRIES: usize = 8192;
const MAX_ARCHIVE_JSON_BYTES: usize = 16 * 1024 * 1024;
const MAX_EPUB_HASH_BYTES: u64 = 256 * 1024 * 1024;

// =========================================================================
// Normalization & Epoch Helpers (exact port of Hoshi BookStorageName.kt)
// =========================================================================

pub fn apple_seconds_to_unix_ms(apple_secs: f64) -> i64 {
    ((apple_secs + APPLE_EPOCH_OFFSET_SECS) * 1000.0).round() as i64
}

pub fn unix_ms_to_apple_seconds(unix_ms: i64) -> f64 {
    (unix_ms as f64) / 1000.0 - APPLE_EPOCH_OFFSET_SECS
}

fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn sanitize_imported_book_title(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        let code = ch as u32;
        if matches!(
            ch,
            '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '\n' | '\r'
        ) || code <= 0x1F
        {
            out.push('_');
        } else {
            out.push(ch);
        }
    }
    out.trim().to_string()
}

fn take_utf8_prefix(s: &str, max_utf8_bytes: usize) -> &str {
    let mut used = 0usize;
    let mut end = 0usize;
    for (idx, ch) in s.char_indices() {
        let len = ch.len_utf8();
        if used + len > max_utf8_bytes {
            break;
        }
        used += len;
        end = idx + len;
    }
    &s[..end]
}

fn fit_utf8_path_component(s: &str, max_utf8_bytes: usize) -> String {
    if s.len() <= max_utf8_bytes {
        return s.to_string();
    }
    let budget = max_utf8_bytes.saturating_sub(HASH_SUFFIX_UTF8_BYTES);
    let suffix = format!("-{}", &sha256_hex(s.as_bytes())[..HASH_HEX_LENGTH]);
    let prefix = take_utf8_prefix(s, budget).trim_end();
    format!("{prefix}{suffix}")
}

/// Port of Hoshi-Reader-Android `String.toImportedBookStorageName()` / `fitBookStorageName()`.
pub fn hoshi_storage_name(raw: &str) -> String {
    let sanitized = sanitize_imported_book_title(raw);
    let nfc: String = sanitized.nfc().collect();
    let adjusted = if nfc == STATISTICS_ARCHIVE_DIR {
        format!("{nfc}-{}", &sha256_hex(nfc.as_bytes())[..HASH_HEX_LENGTH])
    } else {
        nfc
    };
    fit_utf8_path_component(&adjusted, MAX_BOOK_STORAGE_BASENAME_UTF8_BYTES)
}

pub fn nfc_key(raw: &str) -> String {
    raw.nfc().collect()
}

pub fn normalize_match_title(raw: &str) -> String {
    let nfc: String = raw.nfc().collect();
    nfc.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

// =========================================================================
// Hoshi-Reader-Android Exact Wire Format (`formatVersion: 1`)
// =========================================================================

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HoshiTimestamped<T> {
    pub modified: i64,
    pub value: T,
}

impl<T> HoshiTimestamped<T> {
    pub fn newest(
        first: Option<HoshiTimestamped<T>>,
        second: Option<HoshiTimestamped<T>>,
    ) -> Option<HoshiTimestamped<T>> {
        match (first, second) {
            (None, b) => b,
            (a, None) => a,
            (Some(a), Some(b)) => {
                if a.modified >= b.modified {
                    Some(a)
                } else {
                    Some(b)
                }
            }
        }
    }

    pub fn merge_map<K: Ord + Clone>(
        first: BTreeMap<K, HoshiTimestamped<T>>,
        second: BTreeMap<K, HoshiTimestamped<T>>,
    ) -> BTreeMap<K, HoshiTimestamped<T>> {
        let mut out = first;
        for (k, v) in second {
            let merged = Self::newest(out.remove(&k), Some(v));
            if let Some(m) = merged {
                out.insert(k, m);
            }
        }
        out
    }
}

/// Merges nullable record maps using Hoshi's `SyncBook.mergeRecords` rule:
/// deletion tombstone (`None`) wins over live (`Some`).
pub fn merge_timestamped_records<K: Ord + Clone, V>(
    first: BTreeMap<K, HoshiTimestamped<Option<V>>>,
    second: BTreeMap<K, HoshiTimestamped<Option<V>>>,
) -> BTreeMap<K, HoshiTimestamped<Option<V>>> {
    let mut out = first;
    for (k, incoming) in second {
        match out.remove(&k) {
            None => {
                out.insert(k, incoming);
            }
            Some(held) => {
                let chosen = match (held.value.is_none(), incoming.value.is_none()) {
                    (true, false) => held,
                    (false, true) => incoming,
                    _ => {
                        if held.modified >= incoming.modified {
                            held
                        } else {
                            incoming
                        }
                    }
                };
                out.insert(k, chosen);
            }
        }
    }
    out
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HoshiSyncMetadata {
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HoshiSyncBookmark {
    #[serde(rename = "characterCount")]
    pub character_count: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HoshiSyncPlayback {
    pub last_position: f64,
    #[serde(default)]
    pub delay: f64,
    #[serde(default = "default_rate")]
    pub rate: f64,
}

fn default_rate() -> f64 {
    1.0
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HoshiSyncHighlight {
    pub character: i64,
    pub offset: i64,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_furigana: Option<String>,
    pub color: String,
    pub created_at: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HoshiSyncReadingSession {
    pub started_at: i64,
    pub ended_at: i64,
    #[serde(default)]
    pub characters_read: i64,
    #[serde(default)]
    pub reading_time: f64,
}

fn default_format_version() -> i64 {
    1
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HoshiSyncBook {
    #[serde(default = "default_format_version")]
    pub format_version: i64,
    pub generation: i64,
    pub deleted: bool,
    pub metadata: HoshiTimestamped<HoshiSyncMetadata>,
    #[serde(default)]
    pub character_count: i64,
    #[serde(default)]
    pub files: BTreeMap<String, HoshiTimestamped<Option<String>>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bookmark: Option<HoshiTimestamped<HoshiSyncBookmark>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audiobook: Option<HoshiTimestamped<HoshiSyncPlayback>>,
    #[serde(default)]
    pub highlights: BTreeMap<String, HoshiTimestamped<Option<HoshiSyncHighlight>>>,
    #[serde(default)]
    pub sessions: BTreeMap<String, HoshiTimestamped<Option<HoshiSyncReadingSession>>>,
    #[serde(default)]
    pub shelves: BTreeMap<String, HoshiTimestamped<bool>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub completed: Option<HoshiTimestamped<Option<i64>>>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

impl HoshiSyncBook {
    pub fn mark_deleted(mut self) -> Self {
        self.deleted = true;
        self.files.remove("epub");
        self.files.remove("sasayaki");
        self.bookmark = None;
        self.audiobook = None;
        self.highlights.clear();
        self.shelves.clear();
        self
    }

    /// Exact port of `SyncBook.merge` in Hoshi-Reader-Android `HoshiSyncModels.kt`.
    pub fn merge(first: HoshiSyncBook, second: HoshiSyncBook) -> HoshiSyncBook {
        let sessions = merge_timestamped_records(first.sessions.clone(), second.sessions.clone());
        let mut result = if first.generation != second.generation {
            if first.generation > second.generation {
                first
            } else {
                second
            }
        } else {
            let mut extra = first.extra;
            for (k, v) in second.extra {
                extra.entry(k).or_insert(v);
            }
            let metadata = HoshiTimestamped::newest(Some(first.metadata), Some(second.metadata))
                .expect("two metadata values always produce Some");
            let deleted = first.deleted || second.deleted;
            let base = HoshiSyncBook {
                format_version: 1,
                generation: first.generation,
                deleted,
                metadata,
                character_count: first.character_count.max(second.character_count),
                files: HoshiTimestamped::merge_map(first.files, second.files),
                bookmark: HoshiTimestamped::newest(first.bookmark, second.bookmark),
                audiobook: HoshiTimestamped::newest(first.audiobook, second.audiobook),
                highlights: merge_timestamped_records(first.highlights, second.highlights),
                sessions: BTreeMap::new(),
                shelves: HoshiTimestamped::merge_map(first.shelves, second.shelves),
                completed: HoshiTimestamped::newest(first.completed, second.completed),
                extra,
            };
            if deleted {
                base.mark_deleted()
            } else {
                base
            }
        };
        result.format_version = 1;
        result.sessions = sessions;
        result
    }
}

pub fn decode_sync_book(bytes: &[u8]) -> Result<HoshiSyncBook, DbError> {
    let doc: Value = serde_json::from_slice(bytes)
        .map_err(|e| DbError::Validation(format!("Invalid Hoshi sync JSON: {e}")))?;
    let obj = doc
        .as_object()
        .ok_or_else(|| DbError::Validation("Hoshi sync JSON must be an object".into()))?;
    let version = obj.get("formatVersion").ok_or_else(|| {
        DbError::Validation("Hoshi sync JSON is missing formatVersion".into())
    })?;
    if version.is_string() || version.is_null() {
        return Err(DbError::Validation(
            "Invalid Hoshi formatVersion type (expected integer 1)".into(),
        ));
    }
    let ver_num = version.as_i64().or_else(|| {
        version.as_f64().and_then(|f| {
            if f.fract() == 0.0 {
                Some(f as i64)
            } else {
                None
            }
        })
    });
    if ver_num != Some(1) {
        return Err(DbError::Validation(format!(
            "Unsupported Hoshi sync formatVersion: {version}"
        )));
    }
    serde_json::from_value::<HoshiSyncBook>(doc)
        .map_err(|e| DbError::Validation(format!("Invalid Hoshi SyncBook payload: {e}")))
}

pub fn encode_sync_book(book: &HoshiSyncBook) -> Result<Vec<u8>, DbError> {
    let mut normalized = book.clone();
    normalized.format_version = 1;
    let mut val = serde_json::to_value(&normalized)
        .map_err(|e| DbError::Validation(format!("Failed to serialize Hoshi SyncBook: {e}")))?;
    if let Some(obj) = val.as_object_mut() {
        obj.insert("formatVersion".to_string(), json!(1));
    }
    serde_json::to_vec(&val)
        .map_err(|e| DbError::Validation(format!("Failed to encode Hoshi SyncBook JSON: {e}")))
}

// =========================================================================
// Local `Books/<folder>/` Sidecar Wire Structs
// =========================================================================

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HoshiLocalMetadata {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    #[serde(default)]
    pub last_access: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub renamed_title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub epub: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modified: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub character_count: Option<i64>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HoshiLocalBookmark {
    pub chapter_index: i64,
    pub progress: f64,
    #[serde(default)]
    pub character_count: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_modified: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HoshiLocalReaderHighlight {
    pub id: String,
    #[serde(default)]
    pub character: i64,
    #[serde(default)]
    pub offset: i64,
    pub text: String,
    pub color: String,
    pub created_at: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_furigana: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HoshiLocalReadingStatistic {
    #[serde(default)]
    pub title: String,
    pub date_key: String,
    #[serde(default)]
    pub characters_read: i64,
    #[serde(default)]
    pub reading_time: f64,
    #[serde(default)]
    pub last_statistic_modified: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HoshiLocalSasayakiPlayback {
    #[serde(default)]
    pub last_position: f64,
    #[serde(default)]
    pub delay: f64,
    #[serde(default = "default_rate")]
    pub rate: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modified: Option<i64>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct HoshiLocalBookInfo {
    #[serde(default)]
    character_count: i64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TtuProgress {
    #[serde(default)]
    explored_char_count: i64,
    #[serde(default)]
    last_bookmark_modified: i64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TtuAudioBook {
    #[serde(default)]
    playback_position: f64,
    #[serde(default)]
    last_audio_book_modified: i64,
}

fn parse_highlight_color(raw: &str) -> HoshiHighlightColor {
    match raw.trim().to_ascii_lowercase().as_str() {
        "green" => HoshiHighlightColor::Green,
        "blue" => HoshiHighlightColor::Blue,
        "pink" => HoshiHighlightColor::Pink,
        "purple" => HoshiHighlightColor::Purple,
        _ => HoshiHighlightColor::Yellow,
    }
}

fn highlight_color_str(color: HoshiHighlightColor) -> &'static str {
    match color {
        HoshiHighlightColor::Yellow => "yellow",
        HoshiHighlightColor::Green => "green",
        HoshiHighlightColor::Blue => "blue",
        HoshiHighlightColor::Pink => "pink",
        HoshiHighlightColor::Purple => "purple",
    }
}

fn parse_local_highlights(
    bytes: &[u8],
) -> Result<BTreeMap<String, HoshiTimestamped<Option<HoshiSyncHighlight>>>, DbError> {
    let val: Value = serde_json::from_slice(bytes)
        .map_err(|e| DbError::Validation(format!("Invalid highlights.json: {e}")))?;
    if val.is_array() {
        let items: Vec<HoshiLocalReaderHighlight> = serde_json::from_value(val)
            .map_err(|e| DbError::Validation(format!("Invalid legacy highlights array: {e}")))?;
        let mut map = BTreeMap::new();
        for h in items {
            let id = h.id.to_ascii_uppercase();
            let modified = apple_seconds_to_unix_ms(h.created_at);
            map.insert(
                id,
                HoshiTimestamped {
                    modified,
                    value: Some(HoshiSyncHighlight {
                        character: h.character,
                        offset: h.offset,
                        text: h.text,
                        text_furigana: h.text_furigana,
                        color: h.color,
                        created_at: modified,
                    }),
                },
            );
        }
        Ok(map)
    } else {
        let raw_map: BTreeMap<String, HoshiTimestamped<Option<HoshiLocalReaderHighlight>>> =
            serde_json::from_value(val)
                .map_err(|e| DbError::Validation(format!("Invalid highlights map: {e}")))?;
        let mut out = BTreeMap::new();
        for (id, rec) in raw_map {
            let upper = id.to_ascii_uppercase();
            let mapped = rec.value.map(|h| HoshiSyncHighlight {
                character: h.character,
                offset: h.offset,
                text: h.text,
                text_furigana: h.text_furigana,
                color: h.color,
                created_at: apple_seconds_to_unix_ms(h.created_at),
            });
            out.insert(
                upper,
                HoshiTimestamped {
                    modified: rec.modified,
                    value: mapped,
                },
            );
        }
        Ok(out)
    }
}

fn encode_local_highlights(
    records: &BTreeMap<String, HoshiTimestamped<Option<HoshiSyncHighlight>>>,
) -> Result<Vec<u8>, DbError> {
    let mut out: BTreeMap<String, HoshiTimestamped<Option<HoshiLocalReaderHighlight>>> =
        BTreeMap::new();
    for (id, rec) in records {
        let upper = id.to_ascii_uppercase();
        let val = rec.value.as_ref().map(|h| HoshiLocalReaderHighlight {
            id: upper.clone(),
            character: h.character,
            offset: h.offset,
            text: h.text.clone(),
            color: h.color.clone(),
            created_at: unix_ms_to_apple_seconds(h.created_at),
            text_furigana: h.text_furigana.clone(),
        });
        out.insert(
            upper,
            HoshiTimestamped {
                modified: rec.modified,
                value: val,
            },
        );
    }
    serde_json::to_vec_pretty(&out)
        .map_err(|e| DbError::Validation(format!("Failed to encode highlights.json: {e}")))
}

fn date_key_to_noon_ms(date_key: &str, tz: chrono_tz::Tz) -> i64 {
    if let Ok(date) = NaiveDate::parse_from_str(date_key.trim(), "%Y-%m-%d") {
        let naive = date.and_time(NaiveTime::from_hms_opt(12, 0, 0).expect("valid noon"));
        if let Some(dt) = tz.from_local_datetime(&naive).earliest() {
            return dt.timestamp_millis();
        }
        return naive.and_utc().timestamp_millis();
    }
    Utc::now().timestamp_millis()
}

fn parse_local_sessions(
    bytes: &[u8],
    book_key: &str,
    tz: chrono_tz::Tz,
) -> Result<BTreeMap<String, HoshiTimestamped<Option<HoshiSyncReadingSession>>>, DbError> {
    let val: Value = serde_json::from_slice(bytes)
        .map_err(|e| DbError::Validation(format!("Invalid statistics.json: {e}")))?;
    if val.is_array() {
        let items: Vec<HoshiLocalReadingStatistic> = serde_json::from_value(val)
            .map_err(|e| DbError::Validation(format!("Invalid legacy statistics array: {e}")))?;
        let mut out = BTreeMap::new();
        for stat in items {
            if stat.characters_read <= 0 && stat.reading_time <= 0.0 {
                continue;
            }
            let start_ms = date_key_to_noon_ms(&stat.date_key, tz);
            let dur_ms = (stat.reading_time.max(0.0) * 1000.0).round() as i64;
            let key = format!("legacy-{}-{}", book_key, stat.date_key.trim());
            let modified = if stat.last_statistic_modified > 0 {
                stat.last_statistic_modified
            } else {
                start_ms + dur_ms
            };
            out.insert(
                key,
                HoshiTimestamped {
                    modified,
                    value: Some(HoshiSyncReadingSession {
                        started_at: start_ms,
                        ended_at: start_ms + dur_ms,
                        characters_read: stat.characters_read.max(0),
                        reading_time: stat.reading_time.max(0.0),
                    }),
                },
            );
        }
        Ok(out)
    } else {
        serde_json::from_value(val)
            .map_err(|e| DbError::Validation(format!("Invalid statistics sessions map: {e}")))
    }
}

// =========================================================================
// Public Settings & Report Types
// =========================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum HoshiAndroidTargetKind {
    #[default]
    GoogleDrive,
    LocalFolder,
    BackupArchive,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum HoshiSyncDirection {
    #[default]
    Bidirectional,
    PullFromHoshi,
    PushToHoshi,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HoshiAndroidConfig {
    #[serde(default)]
    pub target_kind: HoshiAndroidTargetKind,
    #[serde(default)]
    pub direction: HoshiSyncDirection,
    #[serde(default)]
    pub local_folder_path: String,
    #[serde(default = "default_true")]
    pub import_sessions: bool,
    #[serde(default = "default_true")]
    pub export_sessions: bool,
    #[serde(default)]
    pub last_sync_at_ms: Option<i64>,
}

impl Default for HoshiAndroidConfig {
    fn default() -> Self {
        Self {
            target_kind: HoshiAndroidTargetKind::GoogleDrive,
            direction: HoshiSyncDirection::Bidirectional,
            local_folder_path: String::new(),
            import_sessions: true,
            export_sessions: true,
            last_sync_at_ms: None,
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HoshiAndroidConfigUpdate {
    pub target_kind: Option<HoshiAndroidTargetKind>,
    pub direction: Option<HoshiSyncDirection>,
    pub local_folder_path: Option<String>,
    pub import_sessions: Option<bool>,
    pub export_sessions: Option<bool>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HoshiAndroidRunRequest {
    pub target_kind: Option<HoshiAndroidTargetKind>,
    pub direction: Option<HoshiSyncDirection>,
    pub local_folder_path: Option<String>,
    pub import_sessions: Option<bool>,
    pub export_sessions: Option<bool>,
    #[serde(default)]
    pub dry_run: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportHoshiArchiveInput {
    #[allow(dead_code)]
    pub file_name: String,
    pub base64_bytes: String,
    #[serde(default)]
    pub dry_run: Option<bool>,
    #[serde(default)]
    pub import_sessions: Option<bool>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportHoshiArchiveInput {
    #[serde(default)]
    pub include_sessions: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportHoshiArchiveResult {
    pub filename: String,
    pub size_bytes: u64,
    pub book_count: usize,
    pub base64_zip: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct HoshiAndroidBookSyncItem {
    pub sync_key: String,
    pub hoshi_title: String,
    pub matched: bool,
    pub work_uid: Option<String>,
    pub work_title: Option<String>,
    pub unit_uid: Option<String>,
    pub unit_label: Option<String>,
    pub match_method: Option<String>,
    pub bookmark_action: String,
    pub local_char_count: Option<i64>,
    pub remote_char_count: Option<i64>,
    pub merged_char_count: Option<i64>,
    pub highlights_pulled: usize,
    pub highlights_pushed: usize,
    pub sasayaki_action: String,
    pub sessions_imported: usize,
    pub sessions_exported: usize,
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HoshiAndroidSyncReport {
    pub target_kind: HoshiAndroidTargetKind,
    pub direction: HoshiSyncDirection,
    pub dry_run: bool,
    pub detected_layout: String,
    pub scanned_hoshi_books: usize,
    pub matched_books: usize,
    pub unmatched_hoshi_books: usize,
    pub units_updated: usize,
    pub remote_books_written: usize,
    pub bookmarks_pulled: usize,
    pub bookmarks_pushed: usize,
    pub highlights_merged: usize,
    pub sasayaki_synced: usize,
    pub sessions_imported: usize,
    pub sessions_exported: usize,
    pub synced_at_ms: i64,
    pub items: Vec<HoshiAndroidBookSyncItem>,
    pub warnings: Vec<String>,
}

// =========================================================================
// Config Persistence
// =========================================================================

pub fn load_config_conn(conn: &Connection) -> Result<HoshiAndroidConfig, DbError> {
    let raw: Option<String> = conn
        .query_row(
            "SELECT value FROM settings WHERE key = ?1",
            params![SETTINGS_HOSHI_ANDROID_CONFIG],
            |r| r.get(0),
        )
        .optional()?;
    Ok(raw
        .and_then(|s| serde_json::from_str::<HoshiAndroidConfig>(&s).ok())
        .unwrap_or_default())
}

pub fn save_config_conn(
    conn: &Connection,
    device_id: &str,
    cfg: &HoshiAndroidConfig,
) -> Result<(), DbError> {
    let serialized = serde_json::to_string(cfg).map_err(|e| {
        DbError::Validation(format!("Failed to serialize Hoshi Android config: {e}"))
    })?;
    let now_ms = Utc::now().timestamp_millis();
    conn.execute(
        "INSERT INTO settings (key, value, updated_at, updated_by_device_id)
         VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(key) DO UPDATE SET
           value = excluded.value,
           updated_at = excluded.updated_at,
           updated_by_device_id = excluded.updated_by_device_id",
        params![SETTINGS_HOSHI_ANDROID_CONFIG, serialized, now_ms, device_id],
    )?;
    Ok(())
}

pub async fn get_config(db: &DbHandle) -> Result<HoshiAndroidConfig, DbError> {
    db.read(load_config_conn).await
}

pub async fn update_config(
    db: &DbHandle,
    update: HoshiAndroidConfigUpdate,
) -> Result<HoshiAndroidConfig, DbError> {
    let device_id = db.device_id().to_string();
    db.write(DbPriority::Normal, move |conn| {
        let mut cfg = load_config_conn(conn)?;
        if let Some(t) = update.target_kind {
            cfg.target_kind = t;
        }
        if let Some(d) = update.direction {
            cfg.direction = d;
        }
        if let Some(p) = update.local_folder_path {
            cfg.local_folder_path = p.trim().to_string();
        }
        if let Some(v) = update.import_sessions {
            cfg.import_sessions = v;
        }
        if let Some(v) = update.export_sessions {
            cfg.export_sessions = v;
        }
        save_config_conn(conn, &device_id, &cfg)?;
        Ok(cfg)
    })
    .await
}

// =========================================================================
// Internal Candidate & Book Record Models
// =========================================================================

#[derive(Debug, Clone)]
struct KyaruEpubCandidate {
    work_id: i64,
    work_uid: String,
    work_title: String,
    unit_id: i64,
    unit_uid: String,
    unit_title: String,
    unit_number_label: String,
    media_asset_sha256: Option<String>,
    character_count: i64,
    progress: UnitReaderProgress,
    raw_progress_json: String,
}

impl KyaruEpubCandidate {
    fn preferred_title(&self) -> String {
        if !self.unit_title.trim().is_empty() {
            self.unit_title.trim().to_string()
        } else if !self.unit_number_label.trim().is_empty() {
            format!("{} {}", self.work_title.trim(), self.unit_number_label.trim())
        } else {
            self.work_title.trim().to_string()
        }
    }

    fn epub(&self) -> HoshiEpubProgress {
        self.progress.epub.clone().unwrap_or_default()
    }

    fn unit_label(&self) -> String {
        if !self.unit_number_label.trim().is_empty() {
            self.unit_number_label.clone()
        } else {
            self.unit_title.clone()
        }
    }
}

#[derive(Debug, Clone)]
struct IncomingHoshiBook {
    sync_key: String,
    metadata_id: Option<String>,
    epub_sha256: Option<String>,
    sync_book: HoshiSyncBook,
    /// Original sidecar extras preserved on LocalFolder Books/ writeback.
    local_sasayaki_extra: BTreeMap<String, Value>,
    drive_file_id: Option<String>,
    local_book_dir: Option<PathBuf>,
    local_state_file: Option<PathBuf>,
}

fn load_kyaru_epub_candidates_conn(conn: &Connection) -> Result<Vec<KyaruEpubCandidate>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT w.id, w.uid, w.title,
                u.id, u.uid, u.title, u.number_label,
                u.media_asset_uri, u.media_asset_sha256, u.character_count,
                u.reader_progress_json
         FROM units u
         JOIN works w ON w.id = u.work_id
         WHERE u.media_asset_uri IS NOT NULL
            OR json_extract(u.reader_progress_json, '$.epub') IS NOT NULL
         ORDER BY w.title ASC, u.sort_index ASC, u.id ASC",
    )?;
    let rows = stmt.query_map([], |r| {
        let media_asset_uri: Option<String> = r.get(7)?;
        let raw_progress: String = r.get(10)?;
        let progress = media_assets::parse_unit_progress(&raw_progress);
        Ok((
            media_asset_uri,
            KyaruEpubCandidate {
                work_id: r.get(0)?,
                work_uid: r.get(1)?,
                work_title: r.get(2)?,
                unit_id: r.get(3)?,
                unit_uid: r.get(4)?,
                unit_title: r.get(5)?,
                unit_number_label: r.get(6)?,
                media_asset_sha256: r.get(8)?,
                character_count: r.get(9)?,
                progress,
                raw_progress_json: raw_progress,
            },
        ))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (uri, candidate) = row?;
        let is_epub_asset = uri
            .as_deref()
            .and_then(media_assets::infer_asset_kind_and_mime)
            .is_some_and(|(kind, _, _)| kind == MediaAssetKind::Epub);
        if is_epub_asset || candidate.progress.epub.is_some() {
            out.push(candidate);
        }
    }
    Ok(out)
}

fn load_unit_export_sessions_conn(
    conn: &Connection,
    unit_id: i64,
) -> Result<BTreeMap<String, HoshiTimestamped<Option<HoshiSyncReadingSession>>>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT uid, started_at_ms, ended_at_ms, anchor_date, active_reading_seconds,
                lookup_seconds, characters_read, updated_at
         FROM sessions
         WHERE unit_id = ?1 AND source != ?2",
    )?;
    let rows = stmt.query_map(params![unit_id, SESSION_SOURCE_HOSHI_ANDROID], |r| {
        let uid: String = r.get(0)?;
        let started_ms: Option<i64> = r.get(1)?;
        let ended_ms: Option<i64> = r.get(2)?;
        let anchor_date: String = r.get(3)?;
        let active_secs: f64 = r.get(4)?;
        let lookup_secs: f64 = r.get(5)?;
        let chars_read: i64 = r.get(6)?;
        let updated_at: i64 = r.get(7)?;
        Ok((
            uid,
            started_ms,
            ended_ms,
            anchor_date,
            active_secs,
            lookup_secs,
            chars_read,
            updated_at,
        ))
    })?;

    let mut out = BTreeMap::new();
    for row in rows {
        let (uid, started_ms, ended_ms, anchor_date, active_secs, lookup_secs, chars, updated_at) =
            row?;
        let total_secs = (active_secs + lookup_secs).max(0.0);
        if chars <= 0 && total_secs <= 0.0 {
            continue;
        }
        let start = started_ms.unwrap_or_else(|| {
            NaiveDate::parse_from_str(&anchor_date, "%Y-%m-%d")
                .map(|d| {
                    d.and_time(NaiveTime::from_hms_opt(12, 0, 0).expect("noon"))
                        .and_utc()
                        .timestamp_millis()
                })
                .unwrap_or(updated_at)
        });
        let end = ended_ms.unwrap_or(start + (total_secs * 1000.0).round() as i64);
        out.insert(
            format!("kyaru-{uid}"),
            HoshiTimestamped {
                modified: updated_at,
                value: Some(HoshiSyncReadingSession {
                    started_at: start,
                    ended_at: end.max(start),
                    characters_read: chars.max(0),
                    reading_time: total_secs,
                }),
            },
        );
    }
    Ok(out)
}

fn match_candidate(
    book: &IncomingHoshiBook,
    candidates: &[KyaruEpubCandidate],
    strip_opts: &EpubStripOptions,
) -> Result<(usize, &'static str), Option<String>> {
    // 1. Exact epub.book_id match against sync_key or metadata_id
    let key_nfc = nfc_key(&book.sync_key);
    let meta_id = book.metadata_id.as_deref().map(nfc_key);
    for (idx, c) in candidates.iter().enumerate() {
        if let Some(bid) = c.progress.epub.as_ref().and_then(|e| e.book_id.as_deref()) {
            let bid_nfc = nfc_key(bid);
            if bid_nfc == key_nfc || meta_id.as_deref() == Some(bid_nfc.as_str()) {
                return Ok((idx, "book_id"));
            }
        }
    }

    // 2. Exact media_asset_sha256 match
    if let Some(ref sha) = book.epub_sha256 {
        let lower = sha.to_ascii_lowercase();
        let matches: Vec<usize> = candidates
            .iter()
            .enumerate()
            .filter(|(_, c)| {
                c.media_asset_sha256
                    .as_deref()
                    .is_some_and(|s| s.eq_ignore_ascii_case(&lower))
            })
            .map(|(i, _)| i)
            .collect();
        if matches.len() == 1 {
            return Ok((matches[0], "sha256"));
        } else if matches.len() > 1 {
            return Err(Some(
                "Multiple Kyaru EPUB units share this exact SHA-256 hash".into(),
            ));
        }
    }

    // 3. Unambiguous Hoshi storage name / normalized title match (including stripped tags)
    let mut remote_keys = BTreeSet::new();
    remote_keys.insert(hoshi_storage_name(&book.sync_key));
    remote_keys.insert(hoshi_storage_name(&book.sync_book.metadata.value.title));
    let cleaned_remote =
        epub::clean_epub_title(&book.sync_book.metadata.value.title, None, strip_opts).cleaned;
    if !cleaned_remote.is_empty() {
        remote_keys.insert(hoshi_storage_name(&cleaned_remote));
    }

    let remote_norm = normalize_match_title(&cleaned_remote);
    let mut title_hits = Vec::new();
    for (idx, c) in candidates.iter().enumerate() {
        let mut local_keys = BTreeSet::new();
        let pref = c.preferred_title();
        local_keys.insert(hoshi_storage_name(&pref));
        let cleaned_pref = epub::clean_epub_title(&pref, None, strip_opts).cleaned;
        if !cleaned_pref.is_empty() {
            local_keys.insert(hoshi_storage_name(&cleaned_pref));
        }
        if !c.unit_title.trim().is_empty() {
            local_keys.insert(hoshi_storage_name(&c.unit_title));
        }
        if !c.work_title.trim().is_empty() && c.unit_number_label.trim().is_empty() {
            local_keys.insert(hoshi_storage_name(&c.work_title));
        }
        let local_norm = normalize_match_title(&cleaned_pref);
        if !local_keys.is_disjoint(&remote_keys)
            || (!remote_norm.is_empty() && local_norm == remote_norm)
        {
            title_hits.push(idx);
        }
    }

    match title_hits.len() {
        1 => Ok((title_hits[0], "title")),
        0 => Err(None),
        _ => Err(Some(
            "Multiple Kyaru EPUB units match this title — bind epub.bookId to disambiguate".into(),
        )),
    }
}

fn candidate_to_sync_book(
    c: &KyaruEpubCandidate,
    export_sessions: BTreeMap<String, HoshiTimestamped<Option<HoshiSyncReadingSession>>>,
) -> HoshiSyncBook {
    let epub = c.epub();
    let updated_at = if c.progress.updated_at > 0 {
        c.progress.updated_at
    } else {
        Utc::now().timestamp_millis()
    };

    let bookmark = epub.bookmark.as_ref().map(|bm| {
        let char_count = bm.character_count.max(0);
        let synced_char = c
            .progress
            .extra
            .get("hoshiSyncedBookmarkChar")
            .and_then(Value::as_i64);
        let synced_mod = c
            .progress
            .extra
            .get("hoshiSyncedBookmarkModified")
            .and_then(Value::as_i64);
        let modified = if synced_char == Some(char_count) {
            synced_mod.unwrap_or(updated_at)
        } else {
            updated_at
        };
        HoshiTimestamped {
            modified,
            value: HoshiSyncBookmark { character_count: char_count },
        }
    });

    let audiobook = epub.sasayaki.as_ref().map(|sa| {
        let pos = sa.last_position.max(0.0);
        let synced_pos = c
            .progress
            .extra
            .get("hoshiSyncedAudiobookPos")
            .and_then(Value::as_f64);
        let synced_mod = c
            .progress
            .extra
            .get("hoshiSyncedAudiobookModified")
            .and_then(Value::as_i64);
        let modified = if synced_pos.is_some_and(|p| (p - pos).abs() < 0.01) {
            synced_mod.unwrap_or(updated_at)
        } else {
            updated_at
        };
        HoshiTimestamped {
            modified,
            value: HoshiSyncPlayback {
                last_position: pos,
                delay: sa.delay,
                rate: if sa.rate > 0.0 { sa.rate } else { 1.0 },
            },
        }
    });

    let mut highlights = BTreeMap::new();
    for h in &epub.highlights {
        let id = h.id.to_ascii_uppercase();
        highlights.insert(
            id,
            HoshiTimestamped {
                modified: h.created_at,
                value: Some(HoshiSyncHighlight {
                    character: h.character,
                    offset: h.offset,
                    text: h.text.clone(),
                    text_furigana: h.text_furigana.clone(),
                    color: highlight_color_str(h.color).to_string(),
                    created_at: h.created_at,
                }),
            },
        );
    }

    let char_count = c.character_count.max(
        epub.bookmark
            .as_ref()
            .map(|b| b.character_count)
            .unwrap_or(0),
    );

    HoshiSyncBook {
        format_version: 1,
        generation: 1,
        deleted: false,
        metadata: HoshiTimestamped {
            modified: updated_at,
            value: HoshiSyncMetadata {
                title: c.preferred_title(),
                author: None,
            },
        },
        character_count: char_count,
        files: BTreeMap::new(),
        bookmark,
        audiobook,
        highlights,
        sessions: export_sessions,
        shelves: BTreeMap::new(),
        completed: None,
        extra: BTreeMap::new(),
    }
}

fn resolve_chapter_from_manifest(
    manifest: &epub::EpubBookManifest,
    target_char_count: i64,
) -> (i64, f64, f64) {
    let total = manifest.total_chars.max(1) as f64;
    let clamped = target_char_count.max(0) as u64;
    let pct = ((clamped as f64 / total) * 100.0).clamp(0.0, 100.0);
    for ch in &manifest.spine {
        if clamped <= ch.cumulative_char_end || ch.index + 1 == manifest.spine.len() as u32 {
            let ch_len = ch.char_count.max(1) as f64;
            let rel = clamped.saturating_sub(ch.cumulative_char_start) as f64;
            let ch_prog = (rel / ch_len).clamp(0.0, 1.0);
            return (ch.index as i64, ch_prog, pct);
        }
    }
    (0, 0.0, pct)
}

#[derive(Debug, Clone)]
struct PlannedUnitUpdate {
    unit_uid: String,
    work_id: i64,
    unit_id: i64,
    next_progress: UnitReaderProgress,
    sessions_to_upsert: Vec<(String, HoshiSyncReadingSession, i64)>,
    sync_key: String,
}

#[allow(clippy::too_many_arguments)]
fn compute_merge_plan(
    sync_key: &str,
    candidate: &KyaruEpubCandidate,
    remote_book: &HoshiSyncBook,
    local_sessions: BTreeMap<String, HoshiTimestamped<Option<HoshiSyncReadingSession>>>,
    direction: HoshiSyncDirection,
    import_sessions: bool,
    export_sessions: bool,
    resolved_position: Option<(i64, f64, f64)>,
) -> (
    HoshiAndroidBookSyncItem,
    Option<PlannedUnitUpdate>,
    Option<HoshiSyncBook>,
) {
    let local_sync = candidate_to_sync_book(
        candidate,
        if export_sessions {
            local_sessions.clone()
        } else {
            BTreeMap::new()
        },
    );
    let mut local_for_merge = local_sync.clone();
    // Match remote generation when pulling/merging into an active book unless remote was deleted.
    if !remote_book.deleted && remote_book.generation > local_for_merge.generation {
        local_for_merge.generation = remote_book.generation;
    }

    let merged = match direction {
        HoshiSyncDirection::PullFromHoshi => {
            if remote_book.deleted {
                local_for_merge.clone()
            } else {
                HoshiSyncBook::merge(local_for_merge.clone(), remote_book.clone())
            }
        }
        HoshiSyncDirection::PushToHoshi => {
            if remote_book.deleted {
                local_for_merge.clone()
            } else {
                HoshiSyncBook::merge(remote_book.clone(), local_for_merge.clone())
            }
        }
        HoshiSyncDirection::Bidirectional => {
            HoshiSyncBook::merge(local_for_merge.clone(), remote_book.clone())
        }
    };

    let local_char = candidate.progress.epub.as_ref().and_then(|e| e.bookmark.as_ref()).map(|b| b.character_count);
    let remote_char = remote_book.bookmark.as_ref().map(|b| b.value.character_count);
    let merged_char = merged.bookmark.as_ref().map(|b| b.value.character_count);

    let mut next_progress = candidate.progress.clone();
    let mut next_epub = candidate.epub();
    let mut unit_dirty = false;
    let mut bookmark_action = "unchanged".to_string();
    let mut highlights_pulled = 0usize;
    let mut highlights_pushed = 0usize;
    let mut sasayaki_action = "unchanged".to_string();

    if next_epub.book_id.as_deref() != Some(sync_key) {
        next_epub.book_id = Some(sync_key.to_string());
        unit_dirty = true;
    }

    if direction != HoshiSyncDirection::PushToHoshi && !remote_book.deleted {
        // Bookmark pull
        if let Some(ref bm) = merged.bookmark {
            if local_char != Some(bm.value.character_count) {
                let (chapter_index, chapter_prog, pct) = if let Some(pos) = resolved_position {
                    pos
                } else {
                    let total = candidate
                        .character_count
                        .max(remote_book.character_count)
                        .max(bm.value.character_count)
                        .max(1) as f64;
                    let existing_bm = next_epub.bookmark.as_ref();
                    (
                        existing_bm.map(|b| b.chapter_index).unwrap_or(0),
                        existing_bm.map(|b| b.progress).unwrap_or(0.0),
                        ((bm.value.character_count.max(0) as f64 / total) * 100.0).clamp(0.0, 100.0),
                    )
                };
                next_epub.bookmark = Some(HoshiEpubBookmark {
                    chapter_index,
                    progress: chapter_prog,
                    character_count: bm.value.character_count.max(0),
                });
                next_progress
                    .extra
                    .insert("hoshiSyncedBookmarkChar".to_string(), json!(bm.value.character_count.max(0)));
                next_progress
                    .extra
                    .insert("hoshiSyncedBookmarkModified".to_string(), json!(bm.modified));
                next_progress.percent_complete = pct;
                next_progress.active_surface = Some("epub".to_string());
                next_progress.updated_at = next_progress.updated_at.max(bm.modified);
                unit_dirty = true;
                bookmark_action = "pulled".to_string();
            }
        }

        // Highlights pull (preserve Kyaru local `note`s and respect tombstones)
        let local_notes: HashMap<String, Option<String>> = next_epub
            .highlights
            .iter()
            .map(|h| (h.id.to_ascii_uppercase(), h.note.clone()))
            .collect();
        let prev_ids: BTreeSet<String> = next_epub
            .highlights
            .iter()
            .map(|h| h.id.to_ascii_uppercase())
            .collect();
        let mut next_highlights = Vec::new();
        for (id, rec) in &merged.highlights {
            let upper = id.to_ascii_uppercase();
            if let Some(ref h) = rec.value {
                let note = local_notes.get(&upper).cloned().flatten();
                next_highlights.push(HoshiHighlight {
                    id: upper.clone(),
                    character: h.character,
                    offset: h.offset,
                    text: h.text.clone(),
                    text_furigana: h.text_furigana.clone(),
                    note,
                    color: parse_highlight_color(&h.color),
                    created_at: h.created_at,
                });
                if !prev_ids.contains(&upper) {
                    highlights_pulled += 1;
                }
            } else if prev_ids.contains(&upper) {
                // Tombstone removed a local highlight
                unit_dirty = true;
            }
        }
        next_highlights.sort_by_key(|h| h.created_at);
        if next_highlights != next_epub.highlights {
            next_epub.highlights = next_highlights;
            unit_dirty = true;
        }

        // Sasayaki playback pull (preserve device-local audio_path & volume)
        if let Some(ref ab) = merged.audiobook {
            let mut sa = next_epub.sasayaki.clone().unwrap_or(HoshiSasayakiProgress {
                last_position: 0.0,
                delay: 0.0,
                rate: 1.0,
                volume: 1.0,
                audio_path: None,
            });
            let changed = (sa.last_position - ab.value.last_position).abs() > 0.01
                || (sa.delay - ab.value.delay).abs() > 0.001
                || (sa.rate - ab.value.rate).abs() > 0.001;
            if changed {
                sa.last_position = ab.value.last_position.max(0.0);
                sa.delay = ab.value.delay;
                sa.rate = if ab.value.rate > 0.0 {
                    ab.value.rate
                } else {
                    1.0
                };
                next_progress
                    .extra
                    .insert("hoshiSyncedAudiobookPos".to_string(), json!(sa.last_position));
                next_progress
                    .extra
                    .insert("hoshiSyncedAudiobookModified".to_string(), json!(ab.modified));
                next_epub.sasayaki = Some(sa);
                next_progress.updated_at = next_progress.updated_at.max(ab.modified);
                unit_dirty = true;
                sasayaki_action = "pulled".to_string();
            }
        }
    }

    // Sessions to import into Kyaru
    let mut sessions_to_upsert = Vec::new();
    if import_sessions && direction != HoshiSyncDirection::PushToHoshi {
        for (sid, rec) in &remote_book.sessions {
            if sid.starts_with("kyaru-") {
                continue;
            }
            if let Some(ref s) = rec.value {
                if s.characters_read > 0 || s.reading_time > 0.0 {
                    sessions_to_upsert.push((sid.clone(), s.clone(), rec.modified));
                }
            }
        }
    }

    // Count pushed highlights & sessions and determine if remote needs writeback
    let mut remote_writeback = None;
    let mut sessions_exported = 0usize;
    if direction != HoshiSyncDirection::PullFromHoshi {
        for (id, rec) in &local_sync.highlights {
            if rec.value.is_some()
                && !remote_book.highlights.contains_key(id)
                && merged
                    .highlights
                    .get(id)
                    .is_some_and(|m| m.value.is_some())
            {
                highlights_pushed += 1;
            }
        }
        if export_sessions {
            for sid in local_sessions.keys() {
                if !remote_book.sessions.contains_key(sid) {
                    sessions_exported += 1;
                }
            }
        }
        if bookmark_action == "unchanged"
            && merged.bookmark.as_ref().map(|b| b.value.character_count) != remote_char
            && merged.bookmark.is_some()
        {
            bookmark_action = "pushed".to_string();
        }
        if sasayaki_action == "unchanged"
            && local_sync.audiobook.is_some()
            && remote_book.audiobook.as_ref().map(|a| a.value.last_position)
                != merged.audiobook.as_ref().map(|a| a.value.last_position)
        {
            sasayaki_action = "pushed".to_string();
        }

        let mut push_book = merged.clone();
        if push_book.bookmark != remote_book.bookmark
            || push_book.audiobook != remote_book.audiobook
            || push_book.highlights != remote_book.highlights
            || push_book.sessions != remote_book.sessions
            || push_book.character_count != remote_book.character_count
        {
            push_book.format_version = 1;
            remote_writeback = Some(push_book);
        }
    }

    next_progress.epub = Some(next_epub);
    if unit_dirty && next_progress.updated_at <= candidate.progress.updated_at {
        next_progress.updated_at = Utc::now().timestamp_millis();
    }

    let unit_update = if unit_dirty || !sessions_to_upsert.is_empty() {
        Some(PlannedUnitUpdate {
            unit_uid: candidate.unit_uid.clone(),
            work_id: candidate.work_id,
            unit_id: candidate.unit_id,
            next_progress,
            sessions_to_upsert,
            sync_key: sync_key.to_string(),
        })
    } else {
        None
    };

    let item = HoshiAndroidBookSyncItem {
        sync_key: sync_key.to_string(),
        hoshi_title: remote_book.metadata.value.title.clone(),
        matched: true,
        work_uid: Some(candidate.work_uid.clone()),
        work_title: Some(candidate.work_title.clone()),
        unit_uid: Some(candidate.unit_uid.clone()),
        unit_label: Some(candidate.unit_label()),
        match_method: None,
        bookmark_action,
        local_char_count: local_char,
        remote_char_count: remote_char,
        merged_char_count: merged_char,
        highlights_pulled,
        highlights_pushed,
        sasayaki_action,
        sessions_imported: 0,
        sessions_exported,
        note: None,
    };

    (item, unit_update, remote_writeback)
}

fn apply_planned_updates_conn(
    conn: &mut Connection,
    device_id: &str,
    updates: &[PlannedUnitUpdate],
    now_ms: i64,
) -> Result<(usize, usize, BTreeSet<String>), DbError> {
    let tel_cfg = load_telemetry_config(conn)?;
    let tz = parse_tz(&tel_cfg.timezone_id);
    let mut units_updated = 0usize;
    let mut sessions_imported = 0usize;
    let mut dirty_dates = BTreeSet::new();

    for upd in updates {
        let unit = get_unit_by_uid(conn, &upd.unit_uid)?;
        let current_prog = media_assets::parse_unit_progress(&unit.reader_progress_json);
        if current_prog != upd.next_progress {
            let input = SaveUnitReaderProgressInput {
                unit_uid: upd.unit_uid.clone(),
                progress: upd.next_progress.clone(),
                mark_opened: false,
                auto_set_ongoing: unit.tracking_status == TrackingStatus::NotStarted
                    && upd.next_progress.percent_complete > 0.0,
            };
            let _ = media_assets::save_unit_reader_progress_conn(conn, device_id, input)?;
            units_updated += 1;
        }

        for (sid, s, modified_ms) in &upd.sessions_to_upsert {
            let ext_id = format!("{}:{sid}", upd.sync_key);
            let det_uid = Uuid::new_v5(
                &Uuid::NAMESPACE_URL,
                format!("kyaru:hoshi-android-session:{}:{sid}", upd.unit_uid).as_bytes(),
            )
            .to_string();

            // Skip sessions the user intentionally deleted locally.
            let tombstoned: bool = conn
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM sync_tombstones WHERE entity_kind = 'session' AND entity_uid = ?1)",
                    params![det_uid],
                    |r| r.get(0),
                )?;
            if tombstoned {
                continue;
            }

            let work_uid: String = conn.query_row(
                "SELECT uid FROM works WHERE id = ?1",
                params![upd.work_id],
                |r| r.get(0),
            )?;
            let anchor_date = logical_stats_date_str(s.started_at, tz, tel_cfg.day_rollover_hour);
            let secs = s.reading_time.max(0.0);
            let chars = s.characters_read.max(0);
            let updated_at = if *modified_ms > 0 { *modified_ms } else { now_ms };

            let existing: Option<(i64, f64, i64, String)> = conn
                .query_row(
                    "SELECT characters_read, active_reading_seconds, updated_at, anchor_date
                     FROM sessions WHERE uid = ?1",
                    params![det_uid],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                )
                .optional()?;

            match existing {
                None => {
                    conn.execute(
                        "INSERT INTO sessions(
                            uid, work_id, work_uid, unit_id, unit_uid, source, source_external_id,
                            category, started_at_ms, ended_at_ms, anchor_date, date_precision,
                            active_reading_seconds, lookup_seconds, raw_seconds,
                            media_duration_seconds, characters_read, pages_read, lines_count,
                            lookups_count, cards_mined, notes, is_event_backed,
                            updated_at, updated_by_device_id
                         ) VALUES (
                            ?1, ?2, ?3, ?4, ?5, ?6, ?7,
                            'Reading', ?8, ?9, ?10, 'day',
                            ?11, 0.0, ?11,
                            0.0, ?12, 0, 0,
                            0, 0, 'Synced from Hoshi-Reader-Android', 0,
                            ?13, ?14
                         )",
                        params![
                            det_uid,
                            upd.work_id,
                            work_uid,
                            upd.unit_id,
                            upd.unit_uid,
                            SESSION_SOURCE_HOSHI_ANDROID,
                            ext_id,
                            s.started_at,
                            s.ended_at.max(s.started_at),
                            anchor_date,
                            secs,
                            chars,
                            updated_at,
                            device_id,
                        ],
                    )?;
                    dirty_dates.insert(anchor_date);
                    sessions_imported += 1;
                }
                Some((prev_chars, prev_secs, prev_upd, prev_date)) => {
                    if prev_chars != chars || (prev_secs - secs).abs() > 0.01 || prev_upd < updated_at {
                        conn.execute(
                            "UPDATE sessions
                             SET started_at_ms = ?2,
                                 ended_at_ms = ?3,
                                 anchor_date = ?4,
                                 active_reading_seconds = ?5,
                                 raw_seconds = ?5,
                                 characters_read = ?6,
                                 updated_at = ?7,
                                 updated_by_device_id = ?8
                             WHERE uid = ?1",
                            params![
                                det_uid,
                                s.started_at,
                                s.ended_at.max(s.started_at),
                                anchor_date,
                                secs,
                                chars,
                                updated_at,
                                device_id,
                            ],
                        )?;
                        dirty_dates.insert(prev_date);
                        dirty_dates.insert(anchor_date);
                        sessions_imported += 1;
                    }
                }
            }
        }
    }

    for date in &dirty_dates {
        invalidate_rollup_date(conn, date)?;
    }

    Ok((units_updated, sessions_imported, dirty_dates))
}

async fn resolve_unit_chapter_position(
    db: &DbHandle,
    media_assets: &MediaAssetStore,
    epub_cache: &EpubCache,
    unit_uid: &str,
    target_chars: i64,
) -> Option<(i64, f64, f64)> {
    let uid = unit_uid.to_string();
    let unit = db
        .read(move |conn| get_unit_by_uid(conn, &uid))
        .await
        .ok()?;
    let path = media_assets::resolve_unit_backing_file(&unit, media_assets)
        .ok()
        .flatten()?;
    if !path.is_file() {
        return None;
    }
    let manifest = epub::open_unit_epub(
        epub_cache,
        unit_uid,
        &path,
        "kyaru-media://localhost/epub",
        &EpubStripOptions::default(),
    )
    .await
    .ok()?;
    Some(resolve_chapter_from_manifest(&manifest, target_chars))
}

// =========================================================================
// Local Folder Scanner & Sidecar Writer
// =========================================================================

fn read_hoshi_book_dir(
    book_dir: &Path,
    tz: chrono_tz::Tz,
) -> Result<Option<IncomingHoshiBook>, DbError> {
    let meta_path = book_dir.join("metadata.json");
    if !meta_path.is_file() {
        return Ok(None);
    }
    let meta_bytes = fs::read(&meta_path)?;
    let meta: HoshiLocalMetadata = serde_json::from_slice(&meta_bytes).map_err(|e| {
        DbError::Validation(format!("Invalid metadata.json in {}: {e}", book_dir.display()))
    })?;
    let folder_name = book_dir
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(&meta.id);
    let sync_key = nfc_key(folder_name);
    let title = meta
        .renamed_title
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .or(meta.title.as_deref())
        .unwrap_or(folder_name)
        .to_string();

    let bm_path = book_dir.join("bookmark.json");
    let bookmark = if bm_path.is_file() {
        let bytes = fs::read(&bm_path)?;
        let bm: HoshiLocalBookmark = serde_json::from_slice(&bytes)
            .map_err(|e| DbError::Validation(format!("Invalid bookmark.json: {e}")))?;
        let modified = bm
            .last_modified
            .map(apple_seconds_to_unix_ms)
            .unwrap_or_else(|| apple_seconds_to_unix_ms(meta.last_access));
        Some(HoshiTimestamped {
            modified,
            value: HoshiSyncBookmark {
                character_count: bm.character_count,
            },
        })
    } else {
        None
    };

    let hl_path = book_dir.join("highlights.json");
    let highlights = if hl_path.is_file() {
        parse_local_highlights(&fs::read(&hl_path)?)?
    } else {
        BTreeMap::new()
    };

    let stats_path = book_dir.join("statistics.json");
    let sessions = if stats_path.is_file() {
        parse_local_sessions(&fs::read(&stats_path)?, &sync_key, tz)?
    } else {
        BTreeMap::new()
    };

    let mut local_sasayaki_extra = BTreeMap::new();
    let sa_path = book_dir.join("sasayaki_playback.json");
    let audiobook = if sa_path.is_file() {
        let sa: HoshiLocalSasayakiPlayback = serde_json::from_slice(&fs::read(&sa_path)?)
            .map_err(|e| DbError::Validation(format!("Invalid sasayaki_playback.json: {e}")))?;
        local_sasayaki_extra = sa.extra;
        let modified = sa
            .modified
            .unwrap_or_else(|| apple_seconds_to_unix_ms(meta.last_access));
        Some(HoshiTimestamped {
            modified,
            value: HoshiSyncPlayback {
                last_position: sa.last_position,
                delay: sa.delay,
                rate: if sa.rate > 0.0 { sa.rate } else { 1.0 },
            },
        })
    } else {
        None
    };

    let info_path = book_dir.join("bookinfo.json");
    let info_chars = if info_path.is_file() {
        fs::read(&info_path)
            .ok()
            .and_then(|b| serde_json::from_slice::<HoshiLocalBookInfo>(&b).ok())
            .map(|i| i.character_count)
            .unwrap_or(0)
    } else {
        0
    };

    let epub_sha256 = meta.epub.as_deref().and_then(|rel| {
        if rel.contains('/') || rel.contains('\\') || rel.contains("..") {
            return None;
        }
        let epub_path = book_dir.join(rel);
        let len = fs::metadata(&epub_path).ok()?.len();
        if !epub_path.is_file() || len > MAX_EPUB_HASH_BYTES {
            return None;
        }
        media_assets::compute_file_sha256_sync(&epub_path)
            .ok()
            .map(|(h, _)| h)
    });

    let mod_ms = meta
        .modified
        .unwrap_or_else(|| apple_seconds_to_unix_ms(meta.last_access));

    let sync_book = HoshiSyncBook {
        format_version: 1,
        generation: 1,
        deleted: false,
        metadata: HoshiTimestamped {
            modified: mod_ms,
            value: HoshiSyncMetadata {
                title,
                author: meta.author,
            },
        },
        character_count: meta.character_count.unwrap_or(0).max(info_chars),
        files: BTreeMap::new(),
        bookmark,
        audiobook,
        highlights,
        sessions,
        shelves: BTreeMap::new(),
        completed: None,
        extra: BTreeMap::new(),
    };

    Ok(Some(IncomingHoshiBook {
        sync_key,
        metadata_id: Some(meta.id),
        epub_sha256,
        sync_book,
        local_sasayaki_extra,
        drive_file_id: None,
        local_book_dir: Some(book_dir.to_path_buf()),
        local_state_file: None,
    }))
}

fn atomic_write_file(path: &Path, bytes: &[u8]) -> Result<(), DbError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension(format!("tmp-{}", Uuid::new_v4().simple()));
    {
        let mut f = File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
    }
    fs::rename(&tmp, path)?;
    Ok(())
}

fn write_local_book_dir(
    book_dir: &Path,
    merged: &HoshiSyncBook,
    sasayaki_extra: &BTreeMap<String, Value>,
    chapter_pos: Option<(i64, f64)>,
    write_sessions: bool,
) -> Result<(), DbError> {
    if let Some(ref bm) = merged.bookmark {
        let existing_bm = fs::read(book_dir.join("bookmark.json"))
            .ok()
            .and_then(|b| serde_json::from_slice::<HoshiLocalBookmark>(&b).ok());
        let (ch_idx, ch_prog) = chapter_pos
            .or_else(|| existing_bm.map(|e| (e.chapter_index, e.progress)))
            .unwrap_or((0, 0.0));
        let local_bm = HoshiLocalBookmark {
            chapter_index: ch_idx,
            progress: ch_prog,
            character_count: bm.value.character_count,
            last_modified: Some(unix_ms_to_apple_seconds(bm.modified)),
        };
        let bytes = serde_json::to_vec_pretty(&local_bm)
            .map_err(|e| DbError::Validation(format!("Failed to serialize bookmark.json: {e}")))?;
        atomic_write_file(&book_dir.join("bookmark.json"), &bytes)?;
    }

    if !merged.highlights.is_empty() {
        let bytes = encode_local_highlights(&merged.highlights)?;
        atomic_write_file(&book_dir.join("highlights.json"), &bytes)?;
    }

    if let Some(ref ab) = merged.audiobook {
        let local_sa = HoshiLocalSasayakiPlayback {
            last_position: ab.value.last_position,
            delay: ab.value.delay,
            rate: ab.value.rate,
            modified: Some(ab.modified),
            extra: sasayaki_extra.clone(),
        };
        let bytes = serde_json::to_vec_pretty(&local_sa).map_err(|e| {
            DbError::Validation(format!("Failed to serialize sasayaki_playback.json: {e}"))
        })?;
        atomic_write_file(&book_dir.join("sasayaki_playback.json"), &bytes)?;
    }

    if write_sessions && !merged.sessions.is_empty() {
        let bytes = serde_json::to_vec_pretty(&merged.sessions)
            .map_err(|e| DbError::Validation(format!("Failed to serialize statistics.json: {e}")))?;
        atomic_write_file(&book_dir.join("statistics.json"), &bytes)?;
    }

    Ok(())
}

// =========================================================================
// Unified Reconciliation Core
// =========================================================================

struct ReconciliationOutcome {
    report: HoshiAndroidSyncReport,
    remote_updates: Vec<(IncomingHoshiBook, HoshiSyncBook)>,
    new_remote_books: Vec<(String, HoshiSyncBook)>,
}

#[allow(clippy::too_many_arguments)]
async fn reconcile_books(
    db: &DbHandle,
    media_assets: &MediaAssetStore,
    epub_cache: &EpubCache,
    target_kind: HoshiAndroidTargetKind,
    direction: HoshiSyncDirection,
    detected_layout: &str,
    incoming_books: Vec<IncomingHoshiBook>,
    import_sessions: bool,
    export_sessions: bool,
    dry_run: bool,
    allow_new_remote: bool,
    mut warnings: Vec<String>,
) -> Result<ReconciliationOutcome, DbError> {
    let (candidates, strip_opts, local_sessions_map) = db
        .read(move |conn| {
            let candidates = load_kyaru_epub_candidates_conn(conn)?;
            let tel = load_telemetry_config(conn)?;
            let strip = EpubStripOptions {
                enabled: tel.epub_strip_publisher_tags,
                custom_patterns: tel.epub_custom_strip_patterns,
            };
            let mut sess_map = HashMap::new();
            if export_sessions {
                for c in &candidates {
                    sess_map.insert(c.unit_id, load_unit_export_sessions_conn(conn, c.unit_id)?);
                }
            }
            Ok((candidates, strip, sess_map))
        })
        .await?;

    let scanned = incoming_books.len();
    let mut matched_unit_indices = BTreeSet::new();
    let mut items = Vec::new();
    let mut updates = Vec::new();
    let mut remote_updates = Vec::new();
    let mut new_remote_books = Vec::new();
    let mut matched_books = 0usize;
    let mut unmatched_hoshi_books = 0usize;
    let mut bookmarks_pulled = 0usize;
    let mut bookmarks_pushed = 0usize;
    let mut highlights_merged = 0usize;
    let mut sasayaki_synced = 0usize;
    let mut sessions_exported = 0usize;

    for incoming in incoming_books {
        match match_candidate(&incoming, &candidates, &strip_opts) {
            Err(note) => {
                unmatched_hoshi_books += 1;
                items.push(HoshiAndroidBookSyncItem {
                    sync_key: incoming.sync_key,
                    hoshi_title: incoming.sync_book.metadata.value.title,
                    matched: false,
                    work_uid: None,
                    work_title: None,
                    unit_uid: None,
                    unit_label: None,
                    match_method: None,
                    bookmark_action: "none".to_string(),
                    local_char_count: None,
                    remote_char_count: incoming.sync_book.bookmark.as_ref().map(|b| b.value.character_count),
                    merged_char_count: None,
                    highlights_pulled: 0,
                    highlights_pushed: 0,
                    sasayaki_action: "none".to_string(),
                    sessions_imported: 0,
                    sessions_exported: 0,
                    note: note.or_else(|| Some("No matching Kyaru EPUB unit found".into())),
                });
            }
            Ok((idx, method)) => {
                let candidate = &candidates[idx];
                matched_unit_indices.insert(idx);
                matched_books += 1;

                let local_char = candidate
                    .progress
                    .epub
                    .as_ref()
                    .and_then(|e| e.bookmark.as_ref())
                    .map(|b| b.character_count);
                let remote_char = incoming
                    .sync_book
                    .bookmark
                    .as_ref()
                    .map(|b| b.value.character_count);
                let resolved_pos = if direction != HoshiSyncDirection::PushToHoshi {
                    if let Some(rc) = remote_char {
                        if local_char != Some(rc) {
                            resolve_unit_chapter_position(
                                db,
                                media_assets,
                                epub_cache,
                                &candidate.unit_uid,
                                rc,
                            )
                            .await
                        } else {
                            None
                        }
                    } else {
                        None
                    }
                } else {
                    None
                };

                let ls = local_sessions_map
                    .get(&candidate.unit_id)
                    .cloned()
                    .unwrap_or_default();
                let (mut item, upd, wb) = compute_merge_plan(
                    &incoming.sync_key,
                    candidate,
                    &incoming.sync_book,
                    ls,
                    direction,
                    import_sessions,
                    export_sessions,
                    resolved_pos,
                );
                item.match_method = Some(method.to_string());
                if item.bookmark_action == "pulled" {
                    bookmarks_pulled += 1;
                } else if item.bookmark_action == "pushed" {
                    bookmarks_pushed += 1;
                }
                highlights_merged += item.highlights_pulled + item.highlights_pushed;
                if item.sasayaki_action != "unchanged" {
                    sasayaki_synced += 1;
                }
                sessions_exported += item.sessions_exported;
                if let Some(ref u) = upd {
                    item.sessions_imported = u.sessions_to_upsert.len();
                    updates.push(u.clone());
                }
                if let Some(push_book) = wb {
                    remote_updates.push((incoming, push_book));
                }
                items.push(item);
            }
        }
    }

    // For unmatched Kyaru EPUB units with progress/highlights, synthesize new remote SyncBook files
    // when pushing (or bidirectional) on targets that support creating new books.
    if allow_new_remote && direction != HoshiSyncDirection::PullFromHoshi {
        for (idx, c) in candidates.iter().enumerate() {
            if matched_unit_indices.contains(&idx) {
                continue;
            }
            let epub = c.epub();
            if epub.bookmark.is_none() && epub.highlights.is_empty() && epub.sasayaki.is_none() {
                continue;
            }
            let sync_key = epub
                .book_id
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .map(nfc_key)
                .unwrap_or_else(|| hoshi_storage_name(&c.preferred_title()));
            let ls = local_sessions_map
                .get(&c.unit_id)
                .cloned()
                .unwrap_or_default();
            let sess_count = if export_sessions { ls.len() } else { 0 };
            let hl_count = epub.highlights.len();
            let local_char = epub.bookmark.as_ref().map(|b| b.character_count);
            let sync_book = candidate_to_sync_book(c, if export_sessions { ls } else { BTreeMap::new() });

            if epub.book_id.as_deref() != Some(&sync_key) {
                let mut next_prog = c.progress.clone();
                let mut next_epub = epub.clone();
                next_epub.book_id = Some(sync_key.clone());
                next_prog.epub = Some(next_epub);
                updates.push(PlannedUnitUpdate {
                    unit_uid: c.unit_uid.clone(),
                    work_id: c.work_id,
                    unit_id: c.unit_id,
                    next_progress: next_prog,
                    sessions_to_upsert: Vec::new(),
                    sync_key: sync_key.clone(),
                });
            }

            if local_char.is_some() {
                bookmarks_pushed += 1;
            }
            highlights_merged += hl_count;
            sessions_exported += sess_count;
            if epub.sasayaki.is_some() {
                sasayaki_synced += 1;
            }

            items.push(HoshiAndroidBookSyncItem {
                sync_key: sync_key.clone(),
                hoshi_title: c.preferred_title(),
                matched: true,
                work_uid: Some(c.work_uid.clone()),
                work_title: Some(c.work_title.clone()),
                unit_uid: Some(c.unit_uid.clone()),
                unit_label: Some(c.unit_label()),
                match_method: Some("new_export".to_string()),
                bookmark_action: if local_char.is_some() {
                    "pushed".to_string()
                } else {
                    "unchanged".to_string()
                },
                local_char_count: local_char,
                remote_char_count: None,
                merged_char_count: local_char,
                highlights_pulled: 0,
                highlights_pushed: hl_count,
                sasayaki_action: if epub.sasayaki.is_some() {
                    "pushed".to_string()
                } else {
                    "unchanged".to_string()
                },
                sessions_imported: 0,
                sessions_exported: sess_count,
                note: Some("Will create new Hoshi sync entry".into()),
            });
            new_remote_books.push((sync_key, sync_book));
        }
    }

    let now_ms = Utc::now().timestamp_millis();
    let mut units_updated = 0usize;
    let mut sessions_imported = 0usize;
    let mut dirty_dates = BTreeSet::new();

    if !dry_run && !updates.is_empty() {
        let device_id = db.device_id().to_string();
        let upd_cloned = updates.clone();
        let (u_cnt, s_cnt, dates) = db
            .write(DbPriority::Normal, move |conn| {
                apply_planned_updates_conn(conn, &device_id, &upd_cloned, now_ms)
            })
            .await?;
        units_updated = u_cnt;
        sessions_imported = s_cnt;
        dirty_dates = dates;
    } else if dry_run {
        units_updated = updates
            .iter()
            .filter(|u| {
                candidates
                    .iter()
                    .find(|c| c.unit_uid == u.unit_uid)
                    .is_some_and(|c| c.raw_progress_json != serde_json::to_string(&u.next_progress).unwrap_or_default())
            })
            .count();
        sessions_imported = updates.iter().map(|u| u.sessions_to_upsert.len()).sum();
    }

    if !dry_run && !dirty_dates.is_empty() {
        let _ = db
            .write_internal(DbPriority::Low, move |conn| {
                rebuild_stale_rollups_conn(conn, now_ms)
            })
            .await;
    }

    if !dry_run && target_kind != HoshiAndroidTargetKind::BackupArchive {
        let device_id = db.device_id().to_string();
        let _ = db
            .write(DbPriority::Normal, move |conn| {
                let mut cfg = load_config_conn(conn)?;
                cfg.last_sync_at_ms = Some(now_ms);
                save_config_conn(conn, &device_id, &cfg)?;
                Ok(())
            })
            .await;
    }

    if scanned == 0 && new_remote_books.is_empty() {
        warnings.push("No Hoshi EPUB books or progress entries were found.".to_string());
    }

    let report = HoshiAndroidSyncReport {
        target_kind,
        direction,
        dry_run,
        detected_layout: detected_layout.to_string(),
        scanned_hoshi_books: scanned,
        matched_books,
        unmatched_hoshi_books,
        units_updated,
        remote_books_written: remote_updates.len() + new_remote_books.len(),
        bookmarks_pulled,
        bookmarks_pushed,
        highlights_merged,
        sasayaki_synced,
        sessions_imported,
        sessions_exported,
        synced_at_ms: now_ms,
        items,
        warnings,
    };

    Ok(ReconciliationOutcome {
        report,
        remote_updates,
        new_remote_books,
    })
}

// =========================================================================
// Runner 1: Google Drive (`Hoshi Reader/state/<syncKey>.json`)
// =========================================================================

#[derive(Debug, Clone, Copy)]
pub struct HoshiSyncOptions {
    pub direction: HoshiSyncDirection,
    pub import_sessions: bool,
    pub export_sessions: bool,
    pub dry_run: bool,
}

pub async fn run_google_drive_sync(
    db: &DbHandle,
    media_assets: &MediaAssetStore,
    epub_cache: &EpubCache,
    transport: &GoogleDriveTransport,
    opts: HoshiSyncOptions,
) -> Result<HoshiAndroidSyncReport, DbError> {
    let HoshiSyncOptions {
        direction,
        import_sessions,
        export_sessions,
        dry_run,
    } = opts;
    let create_folders = !dry_run && direction != HoshiSyncDirection::PullFromHoshi;
    let root_folder = transport
        .drive_find_or_create_folder("root", "Hoshi Reader", create_folders)
        .await
        .map_err(|e| DbError::Validation(e.to_string()))?;
    let state_folder = match root_folder {
        Some(ref r) => transport
            .drive_find_or_create_folder(r, "state", create_folders)
            .await
            .map_err(|e| DbError::Validation(e.to_string()))?,
        None => None,
    };

    let mut incoming = Vec::new();
    let mut warnings = Vec::new();
    if let Some(ref sid) = state_folder {
        let children = transport
            .drive_list_folder_children(sid, None)
            .await
            .map_err(|e| DbError::Validation(e.to_string()))?;
        let mut by_key: BTreeMap<String, Vec<DriveItemMeta>> = BTreeMap::new();
        for f in children {
            if f.mime_type == "application/vnd.google-apps.folder" {
                continue;
            }
            if !f.name.ends_with(".json")
                || f.name == ".shelves.json"
                || f.name.starts_with(".format-")
            {
                if f.name.starts_with(".format-") {
                    if let Ok(v) = f.name.trim_start_matches(".format-").parse::<i64>() {
                        if v > 1 {
                            return Err(DbError::Validation(format!(
                                "Unsupported newer Hoshi Drive sync format ({}).",
                                f.name
                            )));
                        }
                    }
                }
                continue;
            }
            let key = nfc_key(&f.name[..f.name.len() - 5]);
            by_key.entry(key).or_default().push(f);
        }

        for (key, files) in by_key {
            let mut merged_remote: Option<HoshiSyncBook> = None;
            let primary_id = files.first().map(|f| f.id.clone());
            for f in files {
                match transport.drive_download_media(&f.id).await {
                    Ok(bytes) => match decode_sync_book(&bytes) {
                        Ok(book) => {
                            merged_remote = Some(match merged_remote {
                                Some(prev) => HoshiSyncBook::merge(prev, book),
                                None => book,
                            });
                        }
                        Err(err) => warnings.push(format!("Skipped {}: {err}", f.name)),
                    },
                    Err(err) => warnings.push(format!("Failed downloading {}: {err}", f.name)),
                }
            }
            if let Some(sb) = merged_remote {
                incoming.push(IncomingHoshiBook {
                    sync_key: key,
                    metadata_id: None,
                    epub_sha256: None,
                    sync_book: sb,
                    local_sasayaki_extra: BTreeMap::new(),
                    drive_file_id: primary_id,
                    local_book_dir: None,
                    local_state_file: None,
                });
            }
        }
    } else {
        warnings.push(
            "Google Drive folder 'Hoshi Reader/state' does not exist yet.".to_string(),
        );
    }

    let mut outcome = reconcile_books(
        db,
        media_assets,
        epub_cache,
        HoshiAndroidTargetKind::GoogleDrive,
        direction,
        "google_drive_hoshi_state",
        incoming,
        import_sessions,
        export_sessions,
        dry_run,
        true,
        warnings,
    )
    .await?;

    if !dry_run && direction != HoshiSyncDirection::PullFromHoshi {
        if let Some(ref sid) = state_folder {
            let mut written = 0usize;
            for (inc, book) in outcome.remote_updates {
                let bytes = encode_sync_book(&book)?;
                let name = format!("{}.json", inc.sync_key);
                transport
                    .drive_upsert_json(sid, &name, inc.drive_file_id.as_deref(), &bytes)
                    .await
                    .map_err(|e| DbError::Validation(e.to_string()))?;
                written += 1;
            }
            for (sync_key, book) in outcome.new_remote_books {
                let bytes = encode_sync_book(&book)?;
                let name = format!("{sync_key}.json");
                transport
                    .drive_upsert_json(sid, &name, None, &bytes)
                    .await
                    .map_err(|e| DbError::Validation(e.to_string()))?;
                written += 1;
            }
            outcome.report.remote_books_written = written;
        }
    }

    Ok(outcome.report)
}

// =========================================================================
// Runner 2: Local / Syncthing Folder (`state/` OR `Books/`)
// =========================================================================

pub async fn run_local_folder_sync(
    db: &DbHandle,
    media_assets: &MediaAssetStore,
    epub_cache: &EpubCache,
    raw_folder: &str,
    opts: HoshiSyncOptions,
) -> Result<HoshiAndroidSyncReport, DbError> {
    let HoshiSyncOptions {
        direction,
        import_sessions,
        export_sessions,
        dry_run,
    } = opts;
    let trimmed = raw_folder.trim();
    if trimmed.is_empty() {
        return Err(DbError::Validation(
            "Enter a local Hoshi Reader / Syncthing folder path first.".into(),
        ));
    }
    let root = PathBuf::from(trimmed);
    if !root.is_dir() {
        return Err(DbError::Validation(format!(
            "Hoshi folder does not exist or is not a directory: {}",
            root.display()
        )));
    }

    let tz = db
        .read(|conn| Ok(parse_tz(&load_telemetry_config(conn)?.timezone_id)))
        .await?;

    let state_subdir = root.join("state");
    let books_subdir = root.join("Books");
    let root_has_state_json = fs::read_dir(&root)
        .ok()
        .into_iter()
        .flatten()
        .flatten()
        .any(|e| {
            let p = e.path();
            p.is_file()
                && p.extension().is_some_and(|x| x == "json")
                && fs::read(&p)
                    .ok()
                    .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
                    .is_some_and(|v| v.get("formatVersion").is_some())
        });

    let mut warnings = Vec::new();
    let (layout, state_dir_opt, incoming) = if state_subdir.is_dir() || root_has_state_json {
        let dir = if state_subdir.is_dir() {
            state_subdir
        } else {
            root.clone()
        };
        let mut books = Vec::new();
        for entry in fs::read_dir(&dir)? {
            let entry = entry?;
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
                continue;
            };
            if !name.ends_with(".json") || name == ".shelves.json" || name.starts_with('.') {
                continue;
            }
            let bytes = fs::read(&path)?;
            match decode_sync_book(&bytes) {
                Ok(sb) => books.push(IncomingHoshiBook {
                    sync_key: nfc_key(&name[..name.len() - 5]),
                    metadata_id: None,
                    epub_sha256: None,
                    sync_book: sb,
                    local_sasayaki_extra: BTreeMap::new(),
                    drive_file_id: None,
                    local_book_dir: None,
                    local_state_file: Some(path),
                }),
                Err(err) => warnings.push(format!("Skipped {name}: {err}")),
            }
        }
        ("hoshi_state_dir", Some(dir), books)
    } else {
        let books_root = if books_subdir.is_dir() {
            books_subdir
        } else {
            root.clone()
        };
        let mut books = Vec::new();
        for entry in fs::read_dir(&books_root)? {
            let entry = entry?;
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            if path.file_name().and_then(|s| s.to_str()) == Some(STATISTICS_ARCHIVE_DIR) {
                continue;
            }
            match read_hoshi_book_dir(&path, tz) {
                Ok(Some(b)) => books.push(b),
                Ok(None) => {}
                Err(err) => warnings.push(format!("Skipped {}: {err}", path.display())),
            }
        }
        ("hoshi_books_dir", None, books)
    };

    let mut outcome = reconcile_books(
        db,
        media_assets,
        epub_cache,
        HoshiAndroidTargetKind::LocalFolder,
        direction,
        layout,
        incoming,
        import_sessions,
        export_sessions,
        dry_run,
        state_dir_opt.is_some(),
        warnings,
    )
    .await?;

    if !dry_run && direction != HoshiSyncDirection::PullFromHoshi {
        let mut written = 0usize;
        for (inc, book) in outcome.remote_updates {
            if let Some(ref state_path) = inc.local_state_file {
                atomic_write_file(state_path, &encode_sync_book(&book)?)?;
                written += 1;
            } else if let Some(ref book_dir) = inc.local_book_dir {
                write_local_book_dir(
                    book_dir,
                    &book,
                    &inc.local_sasayaki_extra,
                    None,
                    export_sessions,
                )?;
                written += 1;
            }
        }
        if let Some(ref state_dir) = state_dir_opt {
            for (sync_key, book) in outcome.new_remote_books {
                let safe_name = format!("{}.json", hoshi_storage_name(&sync_key));
                atomic_write_file(&state_dir.join(safe_name), &encode_sync_book(&book)?)?;
                written += 1;
            }
        }
        outcome.report.remote_books_written = written;
    }

    Ok(outcome.report)
}

// =========================================================================
// Runner 3: Backup Archive Import & Export (`.hoshi` / `.zip`)
// =========================================================================

fn validate_zip_rel_path(raw: &str) -> Result<PathBuf, DbError> {
    if raw.contains('\0') {
        return Err(DbError::Validation("Archive entry contains NUL byte".into()));
    }
    let normalized = raw.replace('\\', "/");
    let p = Path::new(&normalized);
    if p.is_absolute() {
        return Err(DbError::Validation(format!(
            "Archive entry uses absolute path: {raw}"
        )));
    }
    let mut clean = PathBuf::new();
    for comp in p.components() {
        match comp {
            Component::Normal(part) => clean.push(part),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(DbError::Validation(format!(
                    "Archive entry attempts path traversal: {raw}"
                )));
            }
        }
    }
    Ok(clean)
}

fn read_zip_entry_capped<R: Read>(mut reader: R) -> Result<Vec<u8>, DbError> {
    let mut buf = Vec::new();
    let mut limited = reader.by_ref().take((MAX_ARCHIVE_JSON_BYTES + 1) as u64);
    limited.read_to_end(&mut buf)?;
    if buf.len() > MAX_ARCHIVE_JSON_BYTES {
        return Err(DbError::Validation(
            "Archive JSON entry exceeds 16 MiB cap".into(),
        ));
    }
    Ok(buf)
}

pub async fn import_hoshi_android_archive(
    db: &DbHandle,
    media_assets: &MediaAssetStore,
    epub_cache: &EpubCache,
    input: ImportHoshiArchiveInput,
) -> Result<HoshiAndroidSyncReport, DbError> {
    if input.base64_bytes.len() > MAX_ARCHIVE_BASE64_BYTES {
        return Err(DbError::Validation(
            "Archive upload exceeds maximum allowed size".into(),
        ));
    }
    let trimmed_b64 = input.base64_bytes.trim();
    let payload_b64 = trimmed_b64
        .split_once(";base64,")
        .map(|(_, rest)| rest)
        .unwrap_or(trimmed_b64);
    let zip_bytes = BASE64_STD
        .decode(payload_b64)
        .map_err(|e| DbError::Validation(format!("Invalid archive base64 payload: {e}")))?;
    if zip_bytes.len() > MAX_ARCHIVE_ZIP_BYTES {
        return Err(DbError::Validation(
            "Archive exceeds 64 MiB ZIP size cap".into(),
        ));
    }

    let cfg = get_config(db).await?;
    let dry_run = input.dry_run.unwrap_or(false);
    let import_sessions = input.import_sessions.unwrap_or(cfg.import_sessions);
    let tz = db
        .read(|conn| Ok(parse_tz(&load_telemetry_config(conn)?.timezone_id)))
        .await?;

    let mut archive = ZipArchive::new(Cursor::new(&zip_bytes))
        .map_err(|e| DbError::Validation(format!("Invalid .hoshi/.zip archive: {e}")))?;
    if archive.is_empty() || archive.len() > MAX_ARCHIVE_ENTRIES {
        return Err(DbError::Validation(format!(
            "Archive entry count {} out of allowed range (1..={MAX_ARCHIVE_ENTRIES})",
            archive.len()
        )));
    }

    let mut state_entries: Vec<(String, Vec<u8>)> = Vec::new();
    let mut folder_files: BTreeMap<String, BTreeMap<String, Vec<u8>>> = BTreeMap::new();
    let mut warnings = Vec::new();

    for i in 0..archive.len() {
        let entry = archive
            .by_index(i)
            .map_err(|e| DbError::Validation(format!("ZIP read error: {e}")))?;
        let is_unix_symlink = entry
            .unix_mode()
            .is_some_and(|m| (m & 0o170000) == 0o120000);
        let entry_name = entry
            .name()
            .map_err(|e| DbError::Validation(format!("Invalid archive entry name: {e}")))?
            .to_string();
        if entry.is_symlink() || is_unix_symlink {
            return Err(DbError::Validation(format!(
                "Archive contains disallowed symlink entry: {entry_name}"
            )));
        }
        let rel = validate_zip_rel_path(&entry_name)?;
        if entry.is_dir() || rel.as_os_str().is_empty() {
            continue;
        }
        let comps: Vec<String> = rel
            .components()
            .map(|c| c.as_os_str().to_string_lossy().to_string())
            .collect();

        let Some(file_name) = comps.last().cloned() else {
            continue;
        };
        if !file_name.to_ascii_lowercase().ends_with(".json") {
            continue;
        }

        // State JSON entries: `state/<key>.json` or root `<key>.json`
        if (comps.len() == 2 && comps[0] == "state") || comps.len() == 1 {
            if !file_name.starts_with('.') {
                let bytes = read_zip_entry_capped(entry)?;
                state_entries.push((nfc_key(&file_name[..file_name.len() - 5]), bytes));
            }
            continue;
        }

        // Book folder sidecars: `Books/<folder>/<file>.json` or `<folder>/<file>.json`
        let (folder_opt, is_archive) = if comps.len() == 3 && comps[0] == "Books" {
            (Some(comps[1].clone()), false)
        } else if comps.len() == 4 && comps[0] == "Books" && comps[1] == STATISTICS_ARCHIVE_DIR {
            (Some(comps[2].clone()), true)
        } else if comps.len() == 2 {
            (Some(comps[0].clone()), false)
        } else {
            (None, false)
        };
        if let Some(folder) = folder_opt {
            if !is_archive {
                let bytes = read_zip_entry_capped(entry)?;
                folder_files
                    .entry(folder)
                    .or_default()
                    .insert(file_name, bytes);
            }
        }
    }

    let mut incoming = Vec::new();
    let mut detected_layout = "hoshi_books_archive";

    if !state_entries.is_empty() {
        detected_layout = "hoshi_state_archive";
        for (key, bytes) in state_entries {
            match decode_sync_book(&bytes) {
                Ok(sb) => incoming.push(IncomingHoshiBook {
                    sync_key: key,
                    metadata_id: None,
                    epub_sha256: None,
                    sync_book: sb,
                    local_sasayaki_extra: BTreeMap::new(),
                    drive_file_id: None,
                    local_book_dir: None,
                    local_state_file: None,
                }),
                Err(err) => warnings.push(format!("Skipped state/{key}.json: {err}")),
            }
        }
    }

    for (folder, files) in folder_files {
        let sync_key = nfc_key(&folder);
        // Case A: Hoshi Books/ sidecar folder
        if let Some(meta_bytes) = files.get("metadata.json") {
            let meta: HoshiLocalMetadata = match serde_json::from_slice(meta_bytes) {
                Ok(m) => m,
                Err(e) => {
                    warnings.push(format!("Skipped {folder}/metadata.json: {e}"));
                    continue;
                }
            };
            let title = meta
                .renamed_title
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .or(meta.title.as_deref())
                .unwrap_or(&folder)
                .to_string();
            let bookmark = files
                .get("bookmark.json")
                .and_then(|b| serde_json::from_slice::<HoshiLocalBookmark>(b).ok())
                .map(|bm| HoshiTimestamped {
                    modified: bm
                        .last_modified
                        .map(apple_seconds_to_unix_ms)
                        .unwrap_or_else(|| apple_seconds_to_unix_ms(meta.last_access)),
                    value: HoshiSyncBookmark {
                        character_count: bm.character_count,
                    },
                });
            let highlights = files
                .get("highlights.json")
                .and_then(|b| parse_local_highlights(b).ok())
                .unwrap_or_default();
            let sessions = files
                .get("statistics.json")
                .and_then(|b| parse_local_sessions(b, &sync_key, tz).ok())
                .unwrap_or_default();
            let audiobook = files
                .get("sasayaki_playback.json")
                .and_then(|b| serde_json::from_slice::<HoshiLocalSasayakiPlayback>(b).ok())
                .map(|sa| HoshiTimestamped {
                    modified: sa
                        .modified
                        .unwrap_or_else(|| apple_seconds_to_unix_ms(meta.last_access)),
                    value: HoshiSyncPlayback {
                        last_position: sa.last_position,
                        delay: sa.delay,
                        rate: if sa.rate > 0.0 { sa.rate } else { 1.0 },
                    },
                });
            let info_chars = files
                .get("bookinfo.json")
                .and_then(|b| serde_json::from_slice::<HoshiLocalBookInfo>(b).ok())
                .map(|i| i.character_count)
                .unwrap_or(0);
            incoming.push(IncomingHoshiBook {
                sync_key,
                metadata_id: Some(meta.id),
                epub_sha256: None,
                sync_book: HoshiSyncBook {
                    format_version: 1,
                    generation: 1,
                    deleted: false,
                    metadata: HoshiTimestamped {
                        modified: meta
                            .modified
                            .unwrap_or_else(|| apple_seconds_to_unix_ms(meta.last_access)),
                        value: HoshiSyncMetadata {
                            title,
                            author: meta.author,
                        },
                    },
                    character_count: meta.character_count.unwrap_or(0).max(info_chars),
                    files: BTreeMap::new(),
                    bookmark,
                    audiobook,
                    highlights,
                    sessions,
                    shelves: BTreeMap::new(),
                    completed: None,
                    extra: BTreeMap::new(),
                },
                local_sasayaki_extra: BTreeMap::new(),
                drive_file_id: None,
                local_book_dir: None,
                local_state_file: None,
            });
            continue;
        }

        // Case B: ttu-style folder (`progress_*.json` / `statistics_*.json` / `audioBook_*.json`)
        let ttu_prog = files
            .iter()
            .find(|(n, _)| n.starts_with("progress_"))
            .and_then(|(_, b)| serde_json::from_slice::<TtuProgress>(b).ok());
        let ttu_stats = files
            .iter()
            .find(|(n, _)| n.starts_with("statistics_"))
            .and_then(|(_, b)| parse_local_sessions(b, &sync_key, tz).ok())
            .unwrap_or_default();
        let ttu_audio = files
            .iter()
            .find(|(n, _)| n.starts_with("audioBook_"))
            .and_then(|(_, b)| serde_json::from_slice::<TtuAudioBook>(b).ok());

        if ttu_prog.is_some() || !ttu_stats.is_empty() || ttu_audio.is_some() {
            if detected_layout == "hoshi_books_archive" {
                detected_layout = "ttu_backup_archive";
            }
            let now_ms = Utc::now().timestamp_millis();
            incoming.push(IncomingHoshiBook {
                sync_key,
                metadata_id: None,
                epub_sha256: None,
                sync_book: HoshiSyncBook {
                    format_version: 1,
                    generation: 1,
                    deleted: false,
                    metadata: HoshiTimestamped {
                        modified: ttu_prog
                            .as_ref()
                            .map(|p| p.last_bookmark_modified)
                            .unwrap_or(now_ms),
                        value: HoshiSyncMetadata {
                            title: folder,
                            author: None,
                        },
                    },
                    character_count: 0,
                    files: BTreeMap::new(),
                    bookmark: ttu_prog.map(|p| HoshiTimestamped {
                        modified: p.last_bookmark_modified,
                        value: HoshiSyncBookmark {
                            character_count: p.explored_char_count,
                        },
                    }),
                    audiobook: ttu_audio.map(|a| HoshiTimestamped {
                        modified: a.last_audio_book_modified,
                        value: HoshiSyncPlayback {
                            last_position: a.playback_position,
                            delay: 0.0,
                            rate: 1.0,
                        },
                    }),
                    highlights: BTreeMap::new(),
                    sessions: ttu_stats,
                    shelves: BTreeMap::new(),
                    completed: None,
                    extra: BTreeMap::new(),
                },
                local_sasayaki_extra: BTreeMap::new(),
                drive_file_id: None,
                local_book_dir: None,
                local_state_file: None,
            });
        }
    }

    let outcome = reconcile_books(
        db,
        media_assets,
        epub_cache,
        HoshiAndroidTargetKind::BackupArchive,
        HoshiSyncDirection::PullFromHoshi,
        detected_layout,
        incoming,
        import_sessions,
        false,
        dry_run,
        false,
        warnings,
    )
    .await?;
    Ok(outcome.report)
}

pub async fn export_hoshi_android_archive(
    db: &DbHandle,
    input: ExportHoshiArchiveInput,
) -> Result<ExportHoshiArchiveResult, DbError> {
    let include_sessions = input.include_sessions.unwrap_or(true);
    let (candidates, sessions_map) = db
        .read(move |conn| {
            let candidates = load_kyaru_epub_candidates_conn(conn)?;
            let mut sm = HashMap::new();
            if include_sessions {
                for c in &candidates {
                    sm.insert(c.unit_id, load_unit_export_sessions_conn(conn, c.unit_id)?);
                }
            }
            Ok((candidates, sm))
        })
        .await?;

    let mut cursor = Cursor::new(Vec::<u8>::new());
    let mut book_count = 0usize;
    {
        let mut zw = ZipWriter::new(&mut cursor);
        let opts = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);

        for c in &candidates {
            let epub = c.epub();
            let sess = sessions_map.get(&c.unit_id).cloned().unwrap_or_default();
            if epub.bookmark.is_none()
                && epub.highlights.is_empty()
                && epub.sasayaki.is_none()
                && sess.is_empty()
            {
                continue;
            }
            let sync_key = epub
                .book_id
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .map(hoshi_storage_name)
                .unwrap_or_else(|| hoshi_storage_name(&c.preferred_title()));
            let sync_book = candidate_to_sync_book(c, sess);
            let state_bytes = encode_sync_book(&sync_book)?;

            zw.start_file(format!("state/{sync_key}.json"), opts)
                .map_err(|e| DbError::Validation(format!("ZIP write error: {e}")))?;
            zw.write_all(&state_bytes)?;

            let meta = HoshiLocalMetadata {
                id: c.unit_uid.clone(),
                title: Some(c.preferred_title()),
                folder: Some(sync_key.clone()),
                last_access: unix_ms_to_apple_seconds(c.progress.updated_at.max(0)),
                modified: Some(c.progress.updated_at.max(0)),
                character_count: Some(sync_book.character_count),
                ..HoshiLocalMetadata::default()
            };
            zw.start_file(format!("Books/{sync_key}/metadata.json"), opts)
                .map_err(|e| DbError::Validation(format!("ZIP write error: {e}")))?;
            zw.write_all(&serde_json::to_vec_pretty(&meta).unwrap_or_default())?;

            if let Some(ref bm) = epub.bookmark {
                let local_bm = HoshiLocalBookmark {
                    chapter_index: bm.chapter_index,
                    progress: bm.progress,
                    character_count: bm.character_count,
                    last_modified: Some(unix_ms_to_apple_seconds(c.progress.updated_at.max(0))),
                };
                zw.start_file(format!("Books/{sync_key}/bookmark.json"), opts)
                    .map_err(|e| DbError::Validation(format!("ZIP write error: {e}")))?;
                zw.write_all(&serde_json::to_vec_pretty(&local_bm).unwrap_or_default())?;
            }

            if !sync_book.highlights.is_empty() {
                let hl_bytes = encode_local_highlights(&sync_book.highlights)?;
                zw.start_file(format!("Books/{sync_key}/highlights.json"), opts)
                    .map_err(|e| DbError::Validation(format!("ZIP write error: {e}")))?;
                zw.write_all(&hl_bytes)?;
            }

            if let Some(ref ab) = sync_book.audiobook {
                let local_sa = HoshiLocalSasayakiPlayback {
                    last_position: ab.value.last_position,
                    delay: ab.value.delay,
                    rate: ab.value.rate,
                    modified: Some(ab.modified),
                    extra: BTreeMap::new(),
                };
                zw.start_file(format!("Books/{sync_key}/sasayaki_playback.json"), opts)
                    .map_err(|e| DbError::Validation(format!("ZIP write error: {e}")))?;
                zw.write_all(&serde_json::to_vec_pretty(&local_sa).unwrap_or_default())?;
            }

            if !sync_book.sessions.is_empty() {
                zw.start_file(format!("Books/{sync_key}/statistics.json"), opts)
                    .map_err(|e| DbError::Validation(format!("ZIP write error: {e}")))?;
                zw.write_all(&serde_json::to_vec_pretty(&sync_book.sessions).unwrap_or_default())?;
            }

            book_count += 1;
        }
        zw.finish()
            .map_err(|e| DbError::Validation(format!("ZIP finalize error: {e}")))?;
    }

    let bytes = cursor.into_inner();
    let date_tag = Utc::now().format("%Y%m%d-%H%M%S");
    Ok(ExportHoshiArchiveResult {
        filename: format!("kyaru-hoshi-progress-{date_tag}.zip"),
        size_bytes: bytes.len() as u64,
        book_count,
        base64_zip: BASE64_STD.encode(&bytes),
    })
}

pub async fn run_configured_sync(
    db: &DbHandle,
    media_assets: &MediaAssetStore,
    epub_cache: &EpubCache,
    sync_ctrl: &SyncController,
    req: HoshiAndroidRunRequest,
) -> Result<HoshiAndroidSyncReport, DbError> {
    let cfg = get_config(db).await?;
    let target = req.target_kind.unwrap_or(cfg.target_kind);
    let direction = req.direction.unwrap_or(cfg.direction);
    let import_sessions = req.import_sessions.unwrap_or(cfg.import_sessions);
    let export_sessions = req.export_sessions.unwrap_or(cfg.export_sessions);
    let folder = req
        .local_folder_path
        .unwrap_or(cfg.local_folder_path);

    let opts = HoshiSyncOptions {
        direction,
        import_sessions,
        export_sessions,
        dry_run: req.dry_run,
    };

    match target {
        HoshiAndroidTargetKind::GoogleDrive => {
            let transport = sync_ctrl
                .google_drive_transport()
                .map_err(|e| DbError::Validation(e.to_string()))?;
            run_google_drive_sync(db, media_assets, epub_cache, &transport, opts).await
        }
        HoshiAndroidTargetKind::LocalFolder => {
            run_local_folder_sync(db, media_assets, epub_cache, &folder, opts).await
        }
        HoshiAndroidTargetKind::BackupArchive => Err(DbError::Validation(
            "Use import_hoshi_android_archive or export_hoshi_android_archive for Backup Archive targets."
                .into(),
        )),
    }
}

// =========================================================================
// Tests
// =========================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::library::{create_work, upsert_unit};
    use crate::db::models::{CreateWorkInput, MediaCategory, UnitKind, UpsertUnitInput, WorkStatus};
    use crate::sync::google_drive::{
        save_stored_auth, GoogleDriveEndpoints, StoredGoogleDriveAuth, DRIVE_COMBINED_SCOPES,
    };
    use axum::body::Bytes;
    use axum::extract::{Path as AxumPath, Query, State};
    use axum::http::{HeaderMap, StatusCode};
    use axum::response::{IntoResponse, Response};
    use axum::routing::{get, patch, post};
    use axum::{Json, Router};
    use std::sync::Arc;
    use tokio::net::TcpListener;
    use tokio::sync::Mutex;

    fn seed_epub_unit(
        conn: &mut Connection,
        title: &str,
        unit_title: &str,
        char_count: i64,
        progress: UnitReaderProgress,
    ) -> (String, String) {
        let work = create_work(
            conn,
            "dev-test",
            CreateWorkInput {
                title: title.to_string(),
                variant: String::new(),
                category: MediaCategory::Reading,
                subcategory: "Light Novel".to_string(),
                status: WorkStatus::Active,
                tracking_status: TrackingStatus::Ongoing,
                language: "ja".to_string(),
                description: String::new(),
                character_count_target: char_count,
                unit_count_target: 1,
                cover_blob_sha256: None,
                tag_uids: Vec::new(),
                extra_data: BTreeMap::new(),
            },
        )
        .unwrap();
        let unit = upsert_unit(
            conn,
            "dev-test",
            UpsertUnitInput {
                uid: None,
                work_uid: work.work.uid.clone(),
                unit_kind: UnitKind::Volume,
                number_label: "1".to_string(),
                title: unit_title.to_string(),
                sort_index: 1,
                tracking_status: TrackingStatus::Ongoing,
                character_count: char_count,
                page_count: 0,
                duration_seconds: 0,
                cover_blob_sha256: None,
            },
        )
        .unwrap();
        conn.execute(
            "UPDATE units SET media_asset_uri = 'managed://0000000000000000000000000000000000000000000000000000000000000000.epub', reader_progress_json = ?2 WHERE uid = ?1",
            params![unit.uid, serde_json::to_string(&progress).unwrap()],
        )
        .unwrap();
        (work.work.uid, unit.uid)
    }

    #[test]
    fn hoshi_storage_name_and_apple_epoch_match_android_rules() {
        assert_eq!(hoshi_storage_name("本好き:の下剋上/1?"), "本好き_の下剋上_1_");
        // NFD decomposed が -> NFC が
        let nfd = "か\u{3099}";
        assert_eq!(hoshi_storage_name(nfd), "が");
        // Reserved directory gets 16-hex SHA suffix
        let reserved = hoshi_storage_name("statistics_archive");
        assert!(reserved.starts_with("statistics_archive-"));
        assert_eq!(reserved.len(), "statistics_archive-".len() + 16);
        // Oversized UTF-8 name truncates to <= 250 bytes with -<16 hex> suffix
        let long = "あ".repeat(120); // 360 bytes
        let fitted = hoshi_storage_name(&long);
        assert!(fitted.len() <= MAX_BOOK_STORAGE_BASENAME_UTF8_BYTES);
        assert!(fitted.contains('-'));
        // Apple epoch round-trip
        let ms = 1_760_000_000_000i64;
        let apple = unix_ms_to_apple_seconds(ms);
        assert!((apple_seconds_to_unix_ms(apple) - ms).abs() <= 1);
    }

    #[test]
    fn sync_book_merge_matches_hoshi_crdt_and_preserves_unknown_fields() {
        let raw_a = json!({
            "formatVersion": 1,
            "generation": 1,
            "deleted": false,
            "metadata": { "modified": 100, "value": { "title": "Book A" } },
            "characterCount": 10000,
            "bookmark": { "modified": 200, "value": { "characterCount": 1200 } },
            "highlights": {
                "HL1": { "modified": 150, "value": { "character": 10, "offset": 2, "text": "水", "color": "yellow", "createdAt": 150 } },
                "HL2": { "modified": 300, "value": null }
            },
            "sessions": {
                "s1": { "modified": 100, "value": { "startedAt": 1000, "endedAt": 2000, "charactersRead": 50, "readingTime": 10.0 } }
            },
            "futureField": "keep-me"
        });
        let raw_b = json!({
            "formatVersion": 1,
            "generation": 1,
            "deleted": false,
            "metadata": { "modified": 120, "value": { "title": "Book A New" } },
            "characterCount": 12000,
            "bookmark": { "modified": 250, "value": { "characterCount": 2400 } },
            "highlights": {
                "HL2": { "modified": 999, "value": { "character": 20, "offset": 3, "text": "火", "color": "blue", "createdAt": 200 } }
            },
            "sessions": {
                "s2": { "modified": 200, "value": { "startedAt": 3000, "endedAt": 4000, "charactersRead": 90, "readingTime": 20.0 } }
            }
        });
        let a = decode_sync_book(&serde_json::to_vec(&raw_a).unwrap()).unwrap();
        let b = decode_sync_book(&serde_json::to_vec(&raw_b).unwrap()).unwrap();
        let merged = HoshiSyncBook::merge(a, b);
        assert_eq!(merged.character_count, 12000);
        assert_eq!(merged.bookmark.as_ref().unwrap().value.character_count, 2400);
        assert_eq!(merged.metadata.value.title, "Book A New");
        // Tombstone wins even with older timestamp
        assert!(merged.highlights["HL2"].value.is_none());
        assert!(merged.highlights["HL1"].value.is_some());
        assert_eq!(merged.sessions.len(), 2);
        assert_eq!(merged.extra.get("futureField"), Some(&json!("keep-me")));

        // Re-encode preserves formatVersion: 1 and futureField
        let encoded = encode_sync_book(&merged).unwrap();
        let decoded: Value = serde_json::from_slice(&encoded).unwrap();
        assert_eq!(decoded["formatVersion"], 1);
        assert_eq!(decoded["futureField"], "keep-me");
        // Reject unsupported formatVersion
        assert!(decode_sync_book(br#"{"formatVersion":2}"#).is_err());
        assert!(decode_sync_book(br#"{"formatVersion":"1"}"#).is_err());
    }

    #[tokio::test]
    async fn local_books_folder_bidirectional_sync_merges_bookmarks_highlights_and_sessions_idempotently() {
        let dir = tempfile::tempdir().unwrap();
        let db = DbHandle::open(dir.path().join("kyaru.db")).unwrap();
        let assets = MediaAssetStore::new(dir.path().join("media")).unwrap();
        let cache = EpubCache::new();

        let local_prog = UnitReaderProgress {
            active_surface: Some("epub".into()),
            percent_complete: 10.0,
            updated_at: 1_760_000_100_000,
            epub: Some(HoshiEpubProgress {
                bookmark: Some(HoshiEpubBookmark {
                    chapter_index: 0,
                    progress: 0.2,
                    character_count: 1000,
                }),
                highlights: vec![HoshiHighlight {
                    id: "HL-SHARED".into(),
                    character: 50,
                    offset: 4,
                    text: "製紙".into(),
                    text_furigana: None,
                    note: Some("local Kyaru note".into()),
                    color: HoshiHighlightColor::Yellow,
                    created_at: 1_760_000_050_000,
                }],
                sasayaki: Some(HoshiSasayakiProgress {
                    last_position: 10.0,
                    delay: 0.0,
                    rate: 1.0,
                    volume: 0.8,
                    audio_path: Some("/local/book.m4b".into()),
                }),
                ..HoshiEpubProgress::default()
            }),
            ..UnitReaderProgress::default()
        };
        let (_, unit_uid) = db
            .write(DbPriority::High, move |conn| {
                Ok(seed_epub_unit(conn, "本好きの下剋上", "本好きの下剋上 1", 10_000, local_prog))
            })
            .await
            .unwrap();

        let books_root = dir.path().join("Books").join("本好きの下剋上 1");
        fs::create_dir_all(&books_root).unwrap();
        fs::write(
            books_root.join("metadata.json"),
            serde_json::to_vec_pretty(&json!({
                "id": "hoshi-id-1",
                "title": "本好きの下剋上 1",
                "folder": "本好きの下剋上 1",
                "lastAccess": unix_ms_to_apple_seconds(1_760_000_500_000),
                "characterCount": 10000
            }))
            .unwrap(),
        )
        .unwrap();
        fs::write(
            books_root.join("bookmark.json"),
            serde_json::to_vec_pretty(&json!({
                "chapterIndex": 2,
                "progress": 0.5,
                "characterCount": 3500,
                "lastModified": unix_ms_to_apple_seconds(1_760_000_500_000)
            }))
            .unwrap(),
        )
        .unwrap();
        // Legacy highlights array format
        fs::write(
            books_root.join("highlights.json"),
            serde_json::to_vec_pretty(&json!([
                {
                    "id": "hl-shared",
                    "character": 50,
                    "offset": 4,
                    "text": "製紙",
                    "color": "yellow",
                    "createdAt": unix_ms_to_apple_seconds(1_760_000_050_000)
                },
                {
                    "id": "hl-android",
                    "character": 320,
                    "offset": 2,
                    "text": "羊皮紙",
                    "color": "purple",
                    "createdAt": unix_ms_to_apple_seconds(1_760_000_400_000)
                }
            ]))
            .unwrap(),
        )
        .unwrap();
        fs::write(
            books_root.join("sasayaki_playback.json"),
            serde_json::to_vec_pretty(&json!({
                "lastPosition": 420.5,
                "delay": 0.2,
                "rate": 1.25,
                "modified": 1_760_000_500_000i64,
                "audioUri": "content://com.android/book.m4b",
                "volumeGainDb": 3
            }))
            .unwrap(),
        )
        .unwrap();
        fs::write(
            books_root.join("statistics.json"),
            serde_json::to_vec_pretty(&json!({
                "sess-android-1": {
                    "modified": 1_760_000_500_000i64,
                    "value": {
                        "startedAt": 1_760_000_200_000i64,
                        "endedAt": 1_760_000_500_000i64,
                        "charactersRead": 2500,
                        "readingTime": 300.0
                    }
                }
            }))
            .unwrap(),
        )
        .unwrap();

        let report1 = run_local_folder_sync(
            &db,
            &assets,
            &cache,
            &dir.path().join("Books").to_string_lossy(),
            HoshiSyncOptions {
                direction: HoshiSyncDirection::Bidirectional,
                import_sessions: true,
                export_sessions: true,
                dry_run: false,
            },
        )
        .await
        .unwrap();
        assert_eq!(report1.detected_layout, "hoshi_books_dir");
        assert_eq!(report1.matched_books, 1);
        assert_eq!(report1.bookmarks_pulled, 1);
        assert_eq!(report1.sessions_imported, 1);

        let uid_check = unit_uid.clone();
        let (prog_after, sess_count) = db
            .read(move |conn| {
                let u = get_unit_by_uid(conn, &uid_check)?;
                let cnt: i64 = conn.query_row(
                    "SELECT COUNT(*) FROM sessions WHERE source = 'hoshi:android'",
                    [],
                    |r| r.get(0),
                )?;
                Ok((media_assets::parse_unit_progress(&u.reader_progress_json), cnt))
            })
            .await
            .unwrap();
        let ep = prog_after.epub.unwrap();
        assert_eq!(ep.bookmark.unwrap().character_count, 3500);
        assert_eq!(ep.highlights.len(), 2);
        let shared = ep.highlights.iter().find(|h| h.id == "HL-SHARED").unwrap();
        assert_eq!(shared.note.as_deref(), Some("local Kyaru note"));
        let sa = ep.sasayaki.unwrap();
        assert!((sa.last_position - 420.5).abs() < 0.01);
        assert_eq!(sa.audio_path.as_deref(), Some("/local/book.m4b"));
        assert!((sa.volume - 0.8).abs() < 0.001);
        assert_eq!(sess_count, 1);

        // Android sidecar extra fields preserved
        let sa_written: Value =
            serde_json::from_slice(&fs::read(books_root.join("sasayaki_playback.json")).unwrap())
                .unwrap();
        assert_eq!(sa_written["audioUri"], "content://com.android/book.m4b");
        assert_eq!(sa_written["volumeGainDb"], 3);

        // Second sync is completely idempotent (no duplicate sessions)
        let report2 = run_local_folder_sync(
            &db,
            &assets,
            &cache,
            &dir.path().join("Books").to_string_lossy(),
            HoshiSyncOptions {
                direction: HoshiSyncDirection::Bidirectional,
                import_sessions: true,
                export_sessions: true,
                dry_run: false,
            },
        )
        .await
        .unwrap();
        assert_eq!(report2.sessions_imported, 0);
        assert_eq!(report2.bookmarks_pulled, 0);
    }

    #[tokio::test]
    async fn archive_import_and_export_round_trip_and_rejects_traversal() {
        let dir = tempfile::tempdir().unwrap();
        let db = DbHandle::open(dir.path().join("kyaru.db")).unwrap();
        let assets = MediaAssetStore::new(dir.path().join("media")).unwrap();
        let cache = EpubCache::new();

        let prog = UnitReaderProgress {
            active_surface: Some("epub".into()),
            percent_complete: 40.0,
            updated_at: 1_760_000_900_000,
            epub: Some(HoshiEpubProgress {
                bookmark: Some(HoshiEpubBookmark {
                    chapter_index: 3,
                    progress: 0.4,
                    character_count: 4000,
                }),
                highlights: vec![HoshiHighlight {
                    id: "HL-EXP".into(),
                    character: 120,
                    offset: 3,
                    text: "魔力".into(),
                    text_furigana: None,
                    note: None,
                    color: HoshiHighlightColor::Green,
                    created_at: 1_760_000_800_000,
                }],
                ..HoshiEpubProgress::default()
            }),
            ..UnitReaderProgress::default()
        };
        let (_, unit_uid) = db
            .write(DbPriority::High, move |conn| {
                Ok(seed_epub_unit(conn, "テスト小説", "テスト小説 1", 10_000, prog))
            })
            .await
            .unwrap();

        // Export Kyaru -> ZIP
        let exported = export_hoshi_android_archive(
            &db,
            ExportHoshiArchiveInput {
                include_sessions: Some(true),
            },
        )
        .await
        .unwrap();
        assert_eq!(exported.book_count, 1);
        let zip_bytes = BASE64_STD.decode(&exported.base64_zip).unwrap();
        let mut za = ZipArchive::new(Cursor::new(&zip_bytes)).unwrap();
        let mut state_entry = za.by_name("state/テスト小説 1.json").unwrap();
        let mut state_buf = Vec::new();
        state_entry.read_to_end(&mut state_buf).unwrap();
        let decoded = decode_sync_book(&state_buf).unwrap();
        assert_eq!(decoded.bookmark.unwrap().value.character_count, 4000);
        assert!(decoded.highlights.contains_key("HL-EXP"));

        // Import ttu-style progress archive advancing bookmark
        let mut ttu_cur = Cursor::new(Vec::<u8>::new());
        {
            let mut zw = ZipWriter::new(&mut ttu_cur);
            zw.start_file("テスト小説 1/progress_1_6_1760001000000_0.65.json", SimpleFileOptions::default()).unwrap();
            zw.write_all(
                br#"{"dataId":1,"exploredCharCount":6500,"progress":0.65,"lastBookmarkModified":1760001000000}"#,
            )
            .unwrap();
            zw.finish().unwrap();
        }
        let imp_report = import_hoshi_android_archive(
            &db,
            &assets,
            &cache,
            ImportHoshiArchiveInput {
                file_name: "backup.zip".into(),
                base64_bytes: BASE64_STD.encode(ttu_cur.into_inner()),
                dry_run: Some(false),
                import_sessions: Some(true),
            },
        )
        .await
        .unwrap();
        assert_eq!(imp_report.detected_layout, "ttu_backup_archive");
        assert_eq!(imp_report.bookmarks_pulled, 1);
        let updated_bm = db
            .read(move |conn| {
                let u = get_unit_by_uid(conn, &unit_uid)?;
                Ok(media_assets::parse_unit_progress(&u.reader_progress_json)
                    .epub
                    .unwrap()
                    .bookmark
                    .unwrap()
                    .character_count)
            })
            .await
            .unwrap();
        assert_eq!(updated_bm, 6500);

        // Traversal entry rejected
        let mut bad_cur = Cursor::new(Vec::<u8>::new());
        {
            let mut zw = ZipWriter::new(&mut bad_cur);
            zw.start_file("../evil.json", SimpleFileOptions::default()).unwrap();
            zw.write_all(b"{}").unwrap();
            zw.finish().unwrap();
        }
        assert!(import_hoshi_android_archive(
            &db,
            &assets,
            &cache,
            ImportHoshiArchiveInput {
                file_name: "evil.zip".into(),
                base64_bytes: BASE64_STD.encode(bad_cur.into_inner()),
                dry_run: Some(false),
                import_sessions: Some(true),
            },
        )
        .await
        .is_err());
    }

    #[derive(Clone, Default)]
    struct FakeHoshiDrive {
        inner: Arc<Mutex<FakeHoshiDriveState>>,
    }

    #[derive(Default)]
    struct FakeHoshiDriveState {
        next_id: usize,
        items: HashMap<String, (String, String, String, Vec<u8>)>, // id -> (parent, name, mime, bytes)
    }

    impl FakeHoshiDrive {
        async fn start(self) -> (GoogleDriveEndpoints, Self) {
            async fn list(
                State(st): State<FakeHoshiDrive>,
                headers: HeaderMap,
                Query(q): Query<HashMap<String, String>>,
            ) -> Response {
                assert_eq!(q.get("spaces").map(String::as_str), Some("drive"));
                assert!(headers.get("authorization").is_some());
                let raw_q = q.get("q").map(String::as_str).unwrap_or("");
                let parent = raw_q
                    .split(" in parents")
                    .next()
                    .and_then(|s| s.trim_end_matches('\'').rsplit('\'').next());
                let name = raw_q.split("name = '").nth(1).and_then(|s| s.split('\'').next());
                let inner = st.inner.lock().await;
                let files: Vec<Value> = inner
                    .items
                    .iter()
                    .filter(|(_, (p, n, _, _))| {
                        parent.is_none_or(|want| p == want) && name.is_none_or(|want| n == want)
                    })
                    .map(|(id, (_, n, m, _))| json!({ "id": id, "name": n, "mimeType": m }))
                    .collect();
                (StatusCode::OK, Json(json!({ "files": files }))).into_response()
            }

            async fn create_folder(
                State(st): State<FakeHoshiDrive>,
                body: Bytes,
            ) -> Response {
                let v: Value = serde_json::from_slice(&body).unwrap();
                let mut inner = st.inner.lock().await;
                inner.next_id += 1;
                let id = format!("f{}", inner.next_id);
                let name = v["name"].as_str().unwrap().to_string();
                let parent = v["parents"][0].as_str().unwrap().to_string();
                let mime = v["mimeType"].as_str().unwrap().to_string();
                inner.items.insert(id.clone(), (parent, name.clone(), mime.clone(), Vec::new()));
                (StatusCode::OK, Json(json!({ "id": id, "name": name, "mimeType": mime }))).into_response()
            }

            async fn get_file(
                State(st): State<FakeHoshiDrive>,
                AxumPath(id): AxumPath<String>,
            ) -> Response {
                let inner = st.inner.lock().await;
                let Some((_, _, _, bytes)) = inner.items.get(&id) else {
                    return StatusCode::NOT_FOUND.into_response();
                };
                (StatusCode::OK, bytes.clone()).into_response()
            }

            fn parse_multipart(body: &[u8]) -> (Value, Vec<u8>) {
                let text = String::from_utf8_lossy(body);
                let first_line = text.lines().next().unwrap().as_bytes();
                let parts: Vec<&[u8]> = body
                    .windows(first_line.len())
                    .enumerate()
                    .filter(|(_, w)| *w == first_line)
                    .map(|(i, _)| &body[i..])
                    .collect();
                let extract = |slice: &[u8]| -> Vec<u8> {
                    let start = slice.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
                    let end = slice[start..]
                        .windows(2 + first_line.len())
                        .position(|w| w.starts_with(b"\r\n") && &w[2..] == first_line)
                        .map(|e| start + e)
                        .unwrap_or(slice.len());
                    slice[start..end].to_vec()
                };
                let meta: Value = serde_json::from_slice(&extract(parts[0])).unwrap();
                let payload = extract(parts[1]);
                (meta, payload)
            }

            async fn upload_post(State(st): State<FakeHoshiDrive>, body: Bytes) -> Response {
                let (meta, payload) = parse_multipart(&body);
                let mut inner = st.inner.lock().await;
                inner.next_id += 1;
                let id = format!("f{}", inner.next_id);
                let name = meta["name"].as_str().unwrap().to_string();
                let parent = meta["parents"][0].as_str().unwrap().to_string();
                inner.items.insert(id.clone(), (parent, name.clone(), "application/json".into(), payload));
                (StatusCode::OK, Json(json!({ "id": id, "name": name, "mimeType": "application/json" }))).into_response()
            }

            async fn upload_patch(
                State(st): State<FakeHoshiDrive>,
                AxumPath(id): AxumPath<String>,
                body: Bytes,
            ) -> Response {
                let (meta, payload) = parse_multipart(&body);
                let mut inner = st.inner.lock().await;
                let name = meta["name"].as_str().unwrap().to_string();
                let parent = inner.items.get(&id).map(|e| e.0.clone()).unwrap_or_default();
                inner.items.insert(id.clone(), (parent, name.clone(), "application/json".into(), payload));
                (StatusCode::OK, Json(json!({ "id": id, "name": name, "mimeType": "application/json" }))).into_response()
            }

            let app = Router::new()
                .route("/drive/v3/files", get(list).post(create_folder))
                .route("/drive/v3/files/{id}", get(get_file))
                .route("/upload/drive/v3/files", post(upload_post))
                .route("/upload/drive/v3/files/{id}", patch(upload_patch))
                .with_state(self.clone());
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let port = listener.local_addr().unwrap().port();
            tokio::spawn(async move {
                let _ = axum::serve(listener, app).await;
            });
            let endpoints = GoogleDriveEndpoints {
                auth_base_url: format!("http://127.0.0.1:{port}/auth"),
                token_url: format!("http://127.0.0.1:{port}/token"),
                revoke_url: format!("http://127.0.0.1:{port}/revoke"),
                drive_api_base: format!("http://127.0.0.1:{port}/drive/v3"),
                drive_upload_base: format!("http://127.0.0.1:{port}/upload/drive/v3"),
            };
            (endpoints, self)
        }
    }

    #[tokio::test]
    async fn google_drive_hoshi_sync_reads_and_upserts_state_files() {
        let dir = tempfile::tempdir().unwrap();
        let db = DbHandle::open(dir.path().join("kyaru.db")).unwrap();
        let assets = MediaAssetStore::new(dir.path().join("media")).unwrap();
        let cache = EpubCache::new();

        let prog = UnitReaderProgress {
            active_surface: Some("epub".into()),
            percent_complete: 15.0,
            updated_at: 1_760_000_200_000,
            epub: Some(HoshiEpubProgress {
                bookmark: Some(HoshiEpubBookmark {
                    chapter_index: 1,
                    progress: 0.15,
                    character_count: 1500,
                }),
                highlights: vec![HoshiHighlight {
                    id: "HL-KYARU".into(),
                    character: 80,
                    offset: 2,
                    text: "紙".into(),
                    text_furigana: None,
                    note: None,
                    color: HoshiHighlightColor::Blue,
                    created_at: 1_760_000_180_000,
                }],
                ..HoshiEpubProgress::default()
            }),
            ..UnitReaderProgress::default()
        };
        let (_, unit_uid) = db
            .write(DbPriority::High, move |conn| {
                Ok(seed_epub_unit(conn, "ドライブ小説", "ドライブ小説 1", 10_000, prog))
            })
            .await
            .unwrap();

        let (endpoints, fake) = FakeHoshiDrive::default().start().await;
        {
            let mut st = fake.inner.lock().await;
            st.items.insert(
                "hr-root".into(),
                ("root".into(), "Hoshi Reader".into(), "application/vnd.google-apps.folder".into(), Vec::new()),
            );
            st.items.insert(
                "hr-state".into(),
                ("hr-root".into(), "state".into(), "application/vnd.google-apps.folder".into(), Vec::new()),
            );
            let remote_book = serde_json::to_vec(&json!({
                "formatVersion": 1,
                "generation": 1,
                "deleted": false,
                "metadata": { "modified": 1_760_000_600_000i64, "value": { "title": "ドライブ小説 1" } },
                "characterCount": 10000,
                "bookmark": { "modified": 1_760_000_600_000i64, "value": { "characterCount": 5200 } }
            }))
            .unwrap();
            st.items.insert(
                "bk-1".into(),
                ("hr-state".into(), "ドライブ小説 1.json".into(), "application/json".into(), remote_book),
            );
        }

        let auth_path = dir.path().join("google_drive_auth.json");
        save_stored_auth(
            &auth_path,
            &StoredGoogleDriveAuth {
                access_token: "tok-1".into(),
                refresh_token: "ref-1".into(),
                expires_at_ms: Utc::now().timestamp_millis() + 3_600_000,
                granted_scopes: DRIVE_COMBINED_SCOPES
                    .split_whitespace()
                    .map(ToString::to_string)
                    .collect(),
                ..StoredGoogleDriveAuth::default()
            },
        )
        .unwrap();
        let transport = GoogleDriveTransport::from_auth_path(auth_path, endpoints).unwrap();

        let preview = run_google_drive_sync(
            &db,
            &assets,
            &cache,
            &transport,
            HoshiSyncOptions {
                direction: HoshiSyncDirection::Bidirectional,
                import_sessions: true,
                export_sessions: true,
                dry_run: true,
            },
        )
        .await
        .unwrap();
        assert_eq!(preview.matched_books, 1);
        assert_eq!(preview.bookmarks_pulled, 1);
        assert_eq!(preview.highlights_merged, 1);

        let report = run_google_drive_sync(
            &db,
            &assets,
            &cache,
            &transport,
            HoshiSyncOptions {
                direction: HoshiSyncDirection::Bidirectional,
                import_sessions: true,
                export_sessions: true,
                dry_run: false,
            },
        )
        .await
        .unwrap();
        assert_eq!(report.units_updated, 1);
        assert_eq!(report.remote_books_written, 1);

        // Local DB pulled 5200
        let local_bm = db
            .read(move |conn| {
                let u = get_unit_by_uid(conn, &unit_uid)?;
                Ok(media_assets::parse_unit_progress(&u.reader_progress_json)
                    .epub
                    .unwrap()
                    .bookmark
                    .unwrap()
                    .character_count)
            })
            .await
            .unwrap();
        assert_eq!(local_bm, 5200);

        // Remote Drive file updated with Kyaru's HL-KYARU highlight and 5200 bookmark
        let remote_bytes = fake.inner.lock().await.items["bk-1"].3.clone();
        let remote_after = decode_sync_book(&remote_bytes).unwrap();
        assert_eq!(remote_after.bookmark.unwrap().value.character_count, 5200);
        assert!(remote_after.highlights.contains_key("HL-KYARU"));
    }
}

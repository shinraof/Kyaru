use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use url::Url;
use uuid::Uuid;

use crate::db::error::DbError;
use crate::db::library::{get_unit_by_uid, unit_from_row};
use crate::db::models::{MediaCategory, TrackingStatus, Unit, UnitKind, WorkDetail};
use crate::db::priority_writer::{DbHandle, DbPriority};

pub const MANAGED_URI_PREFIX: &str = "managed://";
pub const MAX_MANAGED_UPLOAD_BYTES: usize = 512 * 1024 * 1024;
const INLINE_HASH_THRESHOLD_BYTES: u64 = 32 * 1024 * 1024;
const HASH_CHUNK_BYTES: usize = 64 * 1024;
const MAX_RELINK_SCAN_DEPTH: usize = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MediaAssetKind {
    Epub,
    Manga,
    Video,
    Audio,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MediaAssetSourceKind {
    None,
    Managed,
    LocalPath,
    RemoteStream,
}

/// Five highlight colors supported by Hoshi-Reader-Desktop / Hoshi-Reader-Android.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum HoshiHighlightColor {
    Yellow,
    Green,
    Blue,
    Pink,
    Purple,
}

/// Bookmark snapshot matching Hoshi-Reader-Desktop's `Bookmark` shape.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct HoshiEpubBookmark {
    pub chapter_index: i64,
    pub progress: f64,
    #[serde(default)]
    pub character_count: i64,
}

/// Highlight annotation matching Hoshi-Reader-Desktop's `Highlight` shape.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct HoshiHighlight {
    pub id: String,
    #[serde(default)]
    pub character: i64,
    #[serde(default)]
    pub offset: i64,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_furigana: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    pub color: HoshiHighlightColor,
    pub created_at: i64,
}

/// Synchronized audiobook playback state matching Hoshi's Sasayaki extension.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct HoshiSasayakiProgress {
    #[serde(default)]
    pub last_position: f64,
    #[serde(default)]
    pub delay: f64,
    #[serde(default = "default_playback_rate")]
    pub rate: f64,
    #[serde(default = "default_volume")]
    pub volume: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_path: Option<String>,
}

/// Hoshi-aligned EPUB reader progress stored in `units.reader_progress_json`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct HoshiEpubProgress {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bookmark: Option<HoshiEpubBookmark>,
    #[serde(default)]
    pub highlights: Vec<HoshiHighlight>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sasayaki: Option<HoshiSasayakiProgress>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub book_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_size: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layout_mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flow_mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line_height: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub furigana_mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reader_theme: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_family: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub horizontal_padding: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct MangaReaderProgress {
    pub current_page: i64,
    #[serde(default)]
    pub total_pages: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page_mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reading_direction: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zoom_mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_page_single: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mokuro_visible: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mokuro_display_mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mokuro_font_scale: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reader_theme: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mokuro_asset_uri: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct MediaPlaybackProgress {
    pub position_seconds: f64,
    #[serde(default)]
    pub duration_seconds: f64,
    #[serde(default = "default_playback_rate")]
    pub playback_rate: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtitle_track: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_track: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtitle_offset_seconds: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtitle_asset_uri: Option<String>,
}

/// Canonical envelope serialized into `units.reader_progress_json`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct UnitReaderProgress {
    #[serde(default = "default_progress_schema_version")]
    pub schema_version: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_surface: Option<String>,
    #[serde(default)]
    pub percent_complete: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub epub: Option<HoshiEpubProgress>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manga: Option<MangaReaderProgress>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub playback: Option<MediaPlaybackProgress>,
    #[serde(default)]
    pub updated_at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_opened_at: Option<i64>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

impl Default for UnitReaderProgress {
    fn default() -> Self {
        Self {
            schema_version: default_progress_schema_version(),
            active_surface: None,
            percent_complete: 0.0,
            epub: None,
            manga: None,
            playback: None,
            updated_at: 0,
            last_opened_at: None,
            extra: BTreeMap::new(),
        }
    }
}

fn default_progress_schema_version() -> u32 {
    1
}

fn default_playback_rate() -> f64 {
    1.0
}

fn default_volume() -> f64 {
    1.0
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaAssetInfo {
    pub unit_uid: String,
    pub work_uid: String,
    pub source_kind: MediaAssetSourceKind,
    pub media_asset_uri: Option<String>,
    pub media_asset_sha256: Option<String>,
    pub asset_kind: Option<MediaAssetKind>,
    pub mime_type: Option<String>,
    pub file_name: Option<String>,
    pub size_bytes: Option<u64>,
    pub exists: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveUnitReaderProgressInput {
    pub unit_uid: String,
    pub progress: UnitReaderProgress,
    #[serde(default)]
    pub mark_opened: bool,
    #[serde(default)]
    pub auto_set_ongoing: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RelinkedUnitMatch {
    pub unit_uid: String,
    pub matched_by: String,
    pub file_name: String,
    pub media_asset_uri: String,
    pub media_asset_sha256: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RelinkWorkAssetsResult {
    pub work_uid: String,
    pub folder_path: String,
    pub matched_count: usize,
    pub skipped_count: usize,
    pub unmatched_unit_uids: Vec<String>,
    pub matches: Vec<RelinkedUnitMatch>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContinueImmersionEntry {
    pub work_uid: String,
    pub work_title: String,
    pub work_variant: String,
    pub category: MediaCategory,
    pub subcategory: String,
    pub cover_blob_sha256: Option<String>,
    pub unit: Unit,
    pub progress: UnitReaderProgress,
    pub last_activity_at: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BookshelfSurface {
    Epub,
    Manga,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BookshelfUnit {
    pub uid: String,
    pub work_uid: String,
    pub unit_kind: UnitKind,
    pub sort_index: i64,
    pub number_label: String,
    pub title: String,
    pub cover_blob_sha256: Option<String>,
    pub media_asset_uri: Option<String>,
    pub media_asset_sha256: Option<String>,
    pub surface: BookshelfSurface,
    pub asset_badge: Option<String>,
    pub percent_complete: f64,
    pub progress_label: String,
    pub last_opened_at: Option<i64>,
    pub is_bound: bool,
    pub is_finished: bool,
    pub cloud_available: bool,
    pub cloud_size_bytes: Option<u64>,
    pub cloud_mokuro_sha256: Option<String>,
    #[serde(default)]
    pub connect_host_available: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connect_host_name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BookshelfWork {
    pub uid: String,
    pub title: String,
    pub variant: String,
    pub subcategory: String,
    pub description: String,
    pub cover_blob_sha256: Option<String>,
    pub updated_at: i64,
    pub last_read_at: i64,
    pub resume_unit_uid: String,
    pub resume_unit_label: String,
    pub overall_percent_complete: f64,
    pub bookmark_summary: String,
    pub is_finished: bool,
    pub bound_unit_count: usize,
    pub units: Vec<BookshelfUnit>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub webnovel_provider: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub webnovel_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub webnovel_chapters_count: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub webnovel_include_notes: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ByteRangeSpec {
    pub start: u64,
    pub end_inclusive: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ByteRangeError {
    Malformed,
    Unsatisfiable,
}

#[derive(Clone)]
pub struct MediaAssetStore {
    dir: PathBuf,
}

impl MediaAssetStore {
    pub fn new(dir: impl AsRef<Path>) -> Result<Self, DbError> {
        let dir = dir.as_ref().to_path_buf();
        std::fs::create_dir_all(&dir)?;
        Ok(Self { dir })
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn store_uploaded_bytes(
        &self,
        file_name: &str,
        bytes: &[u8],
    ) -> Result<(String, String, &'static str, u64), DbError> {
        if bytes.is_empty() {
            return Err(DbError::Validation(
                "Uploaded media file cannot be empty".to_string(),
            ));
        }
        if bytes.len() > MAX_MANAGED_UPLOAD_BYTES {
            return Err(DbError::Validation(format!(
                "Uploaded media file exceeds {} MiB limit",
                MAX_MANAGED_UPLOAD_BYTES / (1024 * 1024)
            )));
        }

        let (_, ext, mime) = infer_asset_kind_and_mime(file_name).ok_or_else(|| {
            DbError::Validation(format!(
                "Unsupported media file type for '{}'",
                file_name.trim()
            ))
        })?;

        let mut hasher = Sha256::new();
        hasher.update(bytes);
        let sha_hex = format!("{:x}", hasher.finalize());
        let target = self.dir.join(format!("{sha_hex}.{ext}"));

        if !target.exists() {
            let tmp = self
                .dir
                .join(format!(".tmp-{}-{}.{ext}", sha_hex, Uuid::new_v4()));
            std::fs::write(&tmp, bytes)?;
            std::fs::rename(&tmp, &target)?;
        }

        Ok((
            format!("{MANAGED_URI_PREFIX}{sha_hex}.{ext}"),
            sha_hex,
            mime,
            bytes.len() as u64,
        ))
    }

    pub fn temp_staging_path(&self, ext: &str) -> PathBuf {
        let clean_ext = ext
            .trim()
            .trim_start_matches('.')
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .collect::<String>();
        let safe_ext = if clean_ext.is_empty() {
            "bin".to_string()
        } else {
            clean_ext.to_ascii_lowercase()
        };
        self.dir
            .join(format!(".tmp-dl-{}.{safe_ext}", Uuid::new_v4()))
    }

    pub fn commit_staged_file(
        &self,
        file_name: &str,
        temp_path: &Path,
        sha_hex: &str,
        size_bytes: u64,
    ) -> Result<(String, String, &'static str, u64), DbError> {
        if size_bytes == 0 {
            let _ = std::fs::remove_file(temp_path);
            return Err(DbError::Validation(
                "Downloaded media file cannot be empty".to_string(),
            ));
        }
        if size_bytes > MAX_MANAGED_UPLOAD_BYTES as u64 {
            let _ = std::fs::remove_file(temp_path);
            return Err(DbError::Validation(format!(
                "Downloaded media file exceeds {} MiB limit",
                MAX_MANAGED_UPLOAD_BYTES / (1024 * 1024)
            )));
        }

        let (_, ext, mime) = infer_asset_kind_and_mime(file_name).ok_or_else(|| {
            let _ = std::fs::remove_file(temp_path);
            DbError::Validation(format!(
                "Unsupported media file type for '{}'",
                file_name.trim()
            ))
        })?;

        let target = self.dir.join(format!("{sha_hex}.{ext}"));
        if target.exists() {
            let _ = std::fs::remove_file(temp_path);
        } else {
            std::fs::rename(temp_path, &target)?;
        }

        Ok((
            format!("{MANAGED_URI_PREFIX}{sha_hex}.{ext}"),
            sha_hex.to_string(),
            mime,
            size_bytes,
        ))
    }

    pub fn resolve_managed_path(&self, uri: &str) -> Result<PathBuf, DbError> {
        let (sha, ext) = parse_managed_uri(uri).ok_or_else(|| {
            DbError::Validation("Invalid managed media asset URI".to_string())
        })?;
        Ok(self.dir.join(format!("{sha}.{ext}")))
    }

    pub fn prune_unreferenced_managed(
        &self,
        referenced_uris: &HashSet<String>,
    ) -> Result<usize, DbError> {
        let mut removed = 0usize;
        if !self.dir.exists() {
            return Ok(0);
        }
        for entry in std::fs::read_dir(&self.dir)? {
            let entry = entry?;
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let Some(file_name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if file_name.starts_with(".tmp-") {
                continue;
            }
            let candidate_uri = format!("{MANAGED_URI_PREFIX}{file_name}");
            if parse_managed_uri(&candidate_uri).is_some()
                && !referenced_uris.contains(&candidate_uri)
            {
                std::fs::remove_file(&path)?;
                removed += 1;
            }
        }
        Ok(removed)
    }

    pub fn prune_unreferenced_managed_from_db(&self, conn: &Connection) -> Result<usize, DbError> {
        let referenced = referenced_managed_asset_uris(conn)?;
        self.prune_unreferenced_managed(&referenced)
    }
}

pub fn referenced_managed_asset_uris(conn: &Connection) -> Result<HashSet<String>, DbError> {
    let mut out = HashSet::new();
    let mut stmt = conn.prepare_cached(
        "SELECT DISTINCT media_asset_uri
         FROM units
         WHERE media_asset_uri IS NOT NULL AND media_asset_uri LIKE 'managed://%'",
    )?;
    let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
    for row in rows {
        out.insert(row?);
    }

    let mut prog_stmt = conn.prepare_cached(
        "SELECT reader_progress_json
         FROM units
         WHERE reader_progress_json IS NOT NULL AND reader_progress_json LIKE '%managed://%'",
    )?;
    let prog_rows = prog_stmt.query_map([], |r| r.get::<_, String>(0))?;
    for row in prog_rows {
        let raw = row?;
        let progress = parse_unit_progress(&raw);
        if let Some(uri) = progress
            .manga
            .as_ref()
            .and_then(|m| m.mokuro_asset_uri.as_deref())
        {
            let trimmed = uri.trim();
            if trimmed.starts_with(MANAGED_URI_PREFIX) {
                out.insert(trimmed.to_string());
            }
        }
        if let Some(uri) = progress
            .playback
            .as_ref()
            .and_then(|p| p.subtitle_asset_uri.as_deref())
        {
            let trimmed = uri.trim();
            if trimmed.starts_with(MANAGED_URI_PREFIX) {
                out.insert(trimmed.to_string());
            }
        }
    }
    Ok(out)
}

pub fn is_valid_sha256_hex(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

pub fn parse_managed_uri(uri: &str) -> Option<(String, String)> {
    let rest = uri.strip_prefix(MANAGED_URI_PREFIX)?;
    if rest.contains('/') || rest.contains('\\') || rest.contains("..") {
        return None;
    }
    let (sha, ext) = rest.split_once('.')?;
    if !is_valid_sha256_hex(sha) {
        return None;
    }
    if ext.is_empty()
        || ext.len() > 12
        || !ext
            .bytes()
            .all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9'))
    {
        return None;
    }
    Some((sha.to_string(), ext.to_string()))
}

pub fn infer_asset_kind_and_mime(
    name_or_path_or_url: &str,
) -> Option<(MediaAssetKind, &'static str, &'static str)> {
    let cleaned = name_or_path_or_url
        .split('?')
        .next()
        .unwrap_or(name_or_path_or_url)
        .split('#')
        .next()
        .unwrap_or(name_or_path_or_url);
    let ext = Path::new(cleaned)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.trim().to_ascii_lowercase())?;

    match ext.as_str() {
        "epub" => Some((MediaAssetKind::Epub, "epub", "application/epub+zip")),
        "cbz" => Some((MediaAssetKind::Manga, "cbz", "application/vnd.comicbook+zip")),
        "cbr" => Some((MediaAssetKind::Manga, "cbr", "application/vnd.comicbook-rar")),
        "zip" => Some((MediaAssetKind::Manga, "zip", "application/zip")),
        "pdf" => Some((MediaAssetKind::Manga, "pdf", "application/pdf")),
        "mokuro" => Some((MediaAssetKind::Manga, "mokuro", "application/json")),
        "mp4" => Some((MediaAssetKind::Video, "mp4", "video/mp4")),
        "m4v" => Some((MediaAssetKind::Video, "m4v", "video/mp4")),
        "mkv" => Some((MediaAssetKind::Video, "mkv", "video/x-matroska")),
        "webm" => Some((MediaAssetKind::Video, "webm", "video/webm")),
        "avi" => Some((MediaAssetKind::Video, "avi", "video/x-msvideo")),
        "mov" => Some((MediaAssetKind::Video, "mov", "video/quicktime")),
        "mp3" => Some((MediaAssetKind::Audio, "mp3", "audio/mpeg")),
        "m4a" => Some((MediaAssetKind::Audio, "m4a", "audio/mp4")),
        "m4b" => Some((MediaAssetKind::Audio, "m4b", "audio/mp4")),
        "flac" => Some((MediaAssetKind::Audio, "flac", "audio/flac")),
        "ogg" => Some((MediaAssetKind::Audio, "ogg", "audio/ogg")),
        "opus" => Some((MediaAssetKind::Audio, "opus", "audio/opus")),
        "wav" => Some((MediaAssetKind::Audio, "wav", "audio/wav")),
        "aac" => Some((MediaAssetKind::Audio, "aac", "audio/aac")),
        _ => None,
    }
}

pub fn infer_mime_fallback(name_or_uri: &str) -> &'static str {
    infer_asset_kind_and_mime(name_or_uri)
        .map(|(_, _, mime)| mime)
        .unwrap_or("application/octet-stream")
}

pub fn compute_file_sha256_sync(path: &Path) -> Result<(String, u64), DbError> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; HASH_CHUNK_BYTES];
    let mut total_bytes = 0_u64;
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        total_bytes += n as u64;
    }
    Ok((format!("{:x}", hasher.finalize()), total_bytes))
}

pub async fn compute_file_sha256_async(path: PathBuf) -> Result<(String, u64), DbError> {
    tokio::task::spawn_blocking(move || compute_file_sha256_sync(&path))
        .await
        .map_err(|e| DbError::Io(std::io::Error::other(e.to_string())))?
}

pub fn is_remote_stream_uri(uri: &str) -> bool {
    let trimmed = uri.trim();
    trimmed.starts_with("http://") || trimmed.starts_with("https://")
}

pub fn is_local_filesystem_uri(uri: &str) -> bool {
    let trimmed = uri.trim();
    !trimmed.is_empty()
        && !trimmed.starts_with(MANAGED_URI_PREFIX)
        && !trimmed.starts_with("local:///")
        && !is_remote_stream_uri(trimmed)
}

pub fn redact_local_path(uri: &str) -> String {
    let normalized = uri.replace('\\', "/");
    let basename = normalized
        .rsplit('/')
        .next()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("media");
    format!("local:///{basename}")
}

pub fn sanitize_unit_for_lan(unit: &mut Unit) {
    if let Some(uri) = unit.media_asset_uri.as_mut() {
        if is_local_filesystem_uri(uri) {
            *uri = redact_local_path(uri);
        }
    }
    if unit.reader_progress_json.contains("mokuroAssetUri")
        || unit.reader_progress_json.contains("subtitleAssetUri")
    {
        let mut progress = parse_unit_progress(&unit.reader_progress_json);
        let mut changed = false;
        if let Some(uri) = progress
            .manga
            .as_mut()
            .and_then(|m| m.mokuro_asset_uri.as_mut())
        {
            if is_local_filesystem_uri(uri) {
                *uri = redact_local_path(uri);
                changed = true;
            }
        }
        if let Some(uri) = progress
            .playback
            .as_mut()
            .and_then(|p| p.subtitle_asset_uri.as_mut())
        {
            if is_local_filesystem_uri(uri) {
                *uri = redact_local_path(uri);
                changed = true;
            }
        }
        if changed {
            if let Ok(serialized) = serde_json::to_string(&progress) {
                unit.reader_progress_json = serialized;
            }
        }
    }
}

pub fn sanitize_work_detail_for_lan(detail: &mut WorkDetail) {
    for unit in &mut detail.units {
        sanitize_unit_for_lan(unit);
    }
}

pub fn sanitize_media_asset_info_for_lan(info: &mut MediaAssetInfo) {
    if info.source_kind == MediaAssetSourceKind::LocalPath {
        if let Some(uri) = info.media_asset_uri.as_mut() {
            *uri = redact_local_path(uri);
        }
    }
}

pub fn sanitize_bookshelf_for_lan(works: &mut [BookshelfWork]) {
    for work in works {
        for unit in &mut work.units {
            if let Some(uri) = unit.media_asset_uri.as_mut() {
                if is_local_filesystem_uri(uri) {
                    *uri = redact_local_path(uri);
                }
            }
        }
    }
}

fn asset_file_name(uri: &str) -> Option<String> {
    if let Ok(parsed) = Url::parse(uri) {
        if let Some(seg) = parsed
            .path_segments()
            .and_then(|mut s| s.next_back())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return Some(seg.to_string());
        }
    }
    let normalized = uri.replace('\\', "/");
    normalized
        .rsplit('/')
        .next()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
}

pub fn resolve_unit_backing_file(
    unit: &Unit,
    store: &MediaAssetStore,
) -> Result<Option<PathBuf>, DbError> {
    let Some(uri) = unit.media_asset_uri.as_deref() else {
        return Ok(None);
    };
    let trimmed = uri.trim();
    if trimmed.is_empty() || is_remote_stream_uri(trimmed) || trimmed.starts_with("local:///") {
        return Ok(None);
    }
    if trimmed.starts_with(MANAGED_URI_PREFIX) {
        return Ok(Some(store.resolve_managed_path(trimmed)?));
    }
    Ok(Some(PathBuf::from(trimmed)))
}

pub fn resolve_unit_mokuro_backing_file(
    unit: &Unit,
    store: &MediaAssetStore,
) -> Result<Option<PathBuf>, DbError> {
    let progress = parse_unit_progress(&unit.reader_progress_json);
    let Some(raw_uri) = progress
        .manga
        .as_ref()
        .and_then(|m| m.mokuro_asset_uri.as_deref())
    else {
        return Ok(None);
    };
    let trimmed = raw_uri.trim();
    if trimmed.is_empty() || is_remote_stream_uri(trimmed) || trimmed.starts_with("local:///") {
        return Ok(None);
    }
    if trimmed.starts_with(MANAGED_URI_PREFIX) {
        return Ok(Some(store.resolve_managed_path(trimmed)?));
    }
    Ok(Some(PathBuf::from(trimmed)))
}

pub fn inspect_unit_asset(
    conn: &Connection,
    store: &MediaAssetStore,
    unit_uid: &str,
) -> Result<MediaAssetInfo, DbError> {
    let unit = get_unit_by_uid(conn, unit_uid)?;
    Ok(build_media_asset_info(&unit, store))
}

pub fn build_media_asset_info(unit: &Unit, store: &MediaAssetStore) -> MediaAssetInfo {
    let Some(raw_uri) = unit
        .media_asset_uri
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return MediaAssetInfo {
            unit_uid: unit.uid.clone(),
            work_uid: unit.work_uid.clone(),
            source_kind: MediaAssetSourceKind::None,
            media_asset_uri: None,
            media_asset_sha256: unit.media_asset_sha256.clone(),
            asset_kind: None,
            mime_type: None,
            file_name: None,
            size_bytes: None,
            exists: false,
        };
    };

    let inferred = infer_asset_kind_and_mime(raw_uri);
    let asset_kind = inferred.map(|(k, _, _)| k);
    let mime_type = inferred.map(|(_, _, m)| m.to_string());
    let file_name = asset_file_name(raw_uri);

    if is_remote_stream_uri(raw_uri) {
        return MediaAssetInfo {
            unit_uid: unit.uid.clone(),
            work_uid: unit.work_uid.clone(),
            source_kind: MediaAssetSourceKind::RemoteStream,
            media_asset_uri: Some(raw_uri.to_string()),
            media_asset_sha256: unit.media_asset_sha256.clone(),
            asset_kind,
            mime_type: mime_type.or_else(|| Some("application/octet-stream".to_string())),
            file_name,
            size_bytes: None,
            exists: true,
        };
    }

    if raw_uri.starts_with(MANAGED_URI_PREFIX) {
        let resolved = store.resolve_managed_path(raw_uri).ok();
        let meta = resolved.as_deref().and_then(|p| std::fs::metadata(p).ok());
        let exists = meta.as_ref().is_some_and(|m| m.is_file());
        let size_bytes = meta.filter(|m| m.is_file()).map(|m| m.len());
        return MediaAssetInfo {
            unit_uid: unit.uid.clone(),
            work_uid: unit.work_uid.clone(),
            source_kind: MediaAssetSourceKind::Managed,
            media_asset_uri: Some(raw_uri.to_string()),
            media_asset_sha256: unit.media_asset_sha256.clone(),
            asset_kind,
            mime_type,
            file_name,
            size_bytes,
            exists,
        };
    }

    let local_path = Path::new(raw_uri);
    let meta = std::fs::metadata(local_path).ok();
    let exists = meta.as_ref().is_some_and(|m| m.is_file());
    let size_bytes = meta.filter(|m| m.is_file()).map(|m| m.len());

    MediaAssetInfo {
        unit_uid: unit.uid.clone(),
        work_uid: unit.work_uid.clone(),
        source_kind: MediaAssetSourceKind::LocalPath,
        media_asset_uri: Some(raw_uri.to_string()),
        media_asset_sha256: unit.media_asset_sha256.clone(),
        asset_kind,
        mime_type,
        file_name,
        size_bytes,
        exists,
    }
}

pub fn validate_local_media_file(raw_path: &str) -> Result<(PathBuf, u64), DbError> {
    let trimmed = raw_path.trim();
    if trimmed.is_empty() {
        return Err(DbError::Validation(
            "Local media file path cannot be empty".to_string(),
        ));
    }
    let path = Path::new(trimmed);
    let canonical = std::fs::canonicalize(path).map_err(|e| {
        DbError::Validation(format!(
            "Cannot access media file '{}': {e}",
            path.display()
        ))
    })?;
    let meta = std::fs::metadata(&canonical)?;
    if !meta.is_file() {
        return Err(DbError::Validation(format!(
            "Media path '{}' is not a regular file",
            canonical.display()
        )));
    }
    let path_str = canonical.to_string_lossy();
    if infer_asset_kind_and_mime(&path_str).is_none() {
        return Err(DbError::Validation(format!(
            "Unsupported media file extension for '{}'",
            canonical
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("file")
        )));
    }
    Ok((canonical, meta.len()))
}

pub fn validate_stream_url(raw_url: &str) -> Result<String, DbError> {
    let trimmed = raw_url.trim();
    if trimmed.is_empty() {
        return Err(DbError::Validation("Stream URL cannot be empty".to_string()));
    }
    let parsed = Url::parse(trimmed)
        .map_err(|e| DbError::Validation(format!("Invalid stream URL: {e}")))?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(DbError::Validation(
            "Stream URL must use http:// or https://".to_string(),
        ));
    }
    if parsed.host_str().is_none() {
        return Err(DbError::Validation(
            "Stream URL must include a host".to_string(),
        ));
    }
    Ok(parsed.to_string())
}

pub fn bind_unit_local_path_conn(
    conn: &mut Connection,
    device_id: &str,
    unit_uid: &str,
    canonical_path: &Path,
    sha256: Option<&str>,
) -> Result<Unit, DbError> {
    let path_str = canonical_path.to_string_lossy().to_string();
    let now = chrono::Utc::now().timestamp_millis();
    let updated = conn.execute(
        "UPDATE units
         SET media_asset_uri = ?2,
             media_asset_sha256 = ?3,
             updated_at = ?4,
             updated_by_device_id = ?5
         WHERE uid = ?1",
        params![unit_uid, path_str, sha256, now, device_id],
    )?;
    if updated == 0 {
        return Err(DbError::NotFound(format!("Unit {unit_uid} not found")));
    }
    get_unit_by_uid(conn, unit_uid)
}

pub fn bind_unit_stream_url_conn(
    conn: &mut Connection,
    device_id: &str,
    unit_uid: &str,
    stream_url: &str,
) -> Result<Unit, DbError> {
    let validated = validate_stream_url(stream_url)?;
    let now = chrono::Utc::now().timestamp_millis();
    let updated = conn.execute(
        "UPDATE units
         SET media_asset_uri = ?2,
             media_asset_sha256 = NULL,
             updated_at = ?3,
             updated_by_device_id = ?4
         WHERE uid = ?1",
        params![unit_uid, validated, now, device_id],
    )?;
    if updated == 0 {
        return Err(DbError::NotFound(format!("Unit {unit_uid} not found")));
    }
    get_unit_by_uid(conn, unit_uid)
}

pub fn bind_unit_managed_conn(
    conn: &mut Connection,
    device_id: &str,
    unit_uid: &str,
    managed_uri: &str,
    sha256: &str,
) -> Result<Unit, DbError> {
    if parse_managed_uri(managed_uri).is_none() || !is_valid_sha256_hex(sha256) {
        return Err(DbError::Validation(
            "Invalid managed URI or SHA-256 hash".to_string(),
        ));
    }
    let now = chrono::Utc::now().timestamp_millis();
    let updated = conn.execute(
        "UPDATE units
         SET media_asset_uri = ?2,
             media_asset_sha256 = ?3,
             updated_at = ?4,
             updated_by_device_id = ?5
         WHERE uid = ?1",
        params![unit_uid, managed_uri, sha256, now, device_id],
    )?;
    if updated == 0 {
        return Err(DbError::NotFound(format!("Unit {unit_uid} not found")));
    }
    get_unit_by_uid(conn, unit_uid)
}

pub fn unbind_unit_media_asset_conn(
    conn: &mut Connection,
    device_id: &str,
    unit_uid: &str,
) -> Result<Unit, DbError> {
    let now = chrono::Utc::now().timestamp_millis();
    let updated = conn.execute(
        "UPDATE units
         SET media_asset_uri = NULL,
             media_asset_sha256 = NULL,
             updated_at = ?2,
             updated_by_device_id = ?3
         WHERE uid = ?1",
        params![unit_uid, now, device_id],
    )?;
    if updated == 0 {
        return Err(DbError::NotFound(format!("Unit {unit_uid} not found")));
    }
    get_unit_by_uid(conn, unit_uid)
}

fn spawn_background_file_hash(db: DbHandle, unit_uid: String, canonical_path: PathBuf) {
    let expected_uri = canonical_path.to_string_lossy().to_string();
    let device_id = db.device_id().to_string();
    tokio::spawn(async move {
        let Ok((sha, _)) = compute_file_sha256_async(canonical_path).await else {
            return;
        };
        let _ = db
            .write(DbPriority::Low, move |conn| {
                let now = chrono::Utc::now().timestamp_millis();
                conn.execute(
                    "UPDATE units
                     SET media_asset_sha256 = ?1,
                         updated_at = ?4,
                         updated_by_device_id = ?5
                     WHERE uid = ?2
                       AND media_asset_uri = ?3
                       AND (media_asset_sha256 IS NULL OR media_asset_sha256 != ?1)",
                    params![sha, unit_uid, expected_uri, now, device_id],
                )?;
                Ok(())
            })
            .await;
    });
}

pub async fn bind_unit_local_path(
    db: &DbHandle,
    store: &MediaAssetStore,
    unit_uid: &str,
    raw_path: &str,
) -> Result<MediaAssetInfo, DbError> {
    let uid_check = unit_uid.to_string();
    db.read(move |conn| get_unit_by_uid(conn, &uid_check).map(|_| ()))
        .await?;

    let raw_owned = raw_path.to_string();
    let (canonical, file_size) = tokio::task::spawn_blocking(move || {
        validate_local_media_file(&raw_owned)
    })
    .await
    .map_err(|e| DbError::Io(std::io::Error::other(e.to_string())))??;

    let inline_sha = if file_size <= INLINE_HASH_THRESHOLD_BYTES {
        let (sha, _) = compute_file_sha256_async(canonical.clone()).await?;
        Some(sha)
    } else {
        None
    };

    let device_id = db.device_id().to_string();
    let uid_owned = unit_uid.to_string();
    let canonical_for_db = canonical.clone();
    let sha_for_db = inline_sha.clone();
    let store_clone = store.clone();
    let unit = db
        .write(DbPriority::High, move |conn| {
            let u = bind_unit_local_path_conn(
                conn,
                &device_id,
                &uid_owned,
                &canonical_for_db,
                sha_for_db.as_deref(),
            )?;
            let _ = store_clone.prune_unreferenced_managed_from_db(conn);
            Ok(u)
        })
        .await?;

    if inline_sha.is_none() {
        spawn_background_file_hash(db.clone(), unit.uid.clone(), canonical);
    }

    let updated = match maybe_backfill_unit_epub_metadata(db, store, &unit.uid).await {
        Some(u) => Some(u),
        None => maybe_backfill_unit_manga_metadata(db, store, &unit.uid).await,
    };
    Ok(build_media_asset_info(updated.as_ref().unwrap_or(&unit), store))
}

pub async fn maybe_backfill_unit_epub_metadata(
    db: &DbHandle,
    store: &MediaAssetStore,
    unit_uid: &str,
) -> Option<Unit> {
    let uid_owned = unit_uid.trim().to_string();
    if uid_owned.is_empty() {
        return None;
    }
    let store_clone = store.clone();
    let check = db
        .read(move |conn| {
            let unit = get_unit_by_uid(conn, &uid_owned)?;
            let needs_title = unit.title.trim().is_empty();
            let needs_chars = unit.character_count <= 0;
            if !needs_title && !needs_chars {
                return Ok(None);
            }
            let Some(path) = resolve_unit_backing_file(&unit, &store_clone)? else {
                return Ok(None);
            };
            let is_epub = infer_asset_kind_and_mime(&path.to_string_lossy())
                .map(|(k, _, _)| k == MediaAssetKind::Epub)
                .unwrap_or(false);
            if !is_epub {
                return Ok(None);
            }
            let strip_opts = crate::epub::epub_strip_options_from_conn(conn);
            Ok(Some((unit.uid, path, strip_opts)))
        })
        .await
        .ok()??;

    let (uid, path, strip_opts) = check;
    let (cleaned_title, total_chars) =
        crate::epub::parse_epub_summary_for_bind(&path, &uid, &strip_opts)
            .await
            .ok()?;

    let title_for_db = cleaned_title.trim().to_string();
    let chars_for_db = total_chars as i64;
    if title_for_db.is_empty() && chars_for_db <= 0 {
        return None;
    }

    let device_id = db.device_id().to_string();
    let uid_write = uid.clone();
    db.write(DbPriority::High, move |conn| {
        let now = chrono::Utc::now().timestamp_millis();
        conn.execute(
            "UPDATE units
             SET title = CASE WHEN TRIM(title) = '' AND ?2 != '' THEN ?2 ELSE title END,
                 character_count = CASE WHEN character_count <= 0 AND ?3 > 0 THEN ?3 ELSE character_count END,
                 updated_at = ?4,
                 updated_by_device_id = ?5
             WHERE uid = ?1
               AND ((TRIM(title) = '' AND ?2 != '') OR (character_count <= 0 AND ?3 > 0))",
            params![uid_write, title_for_db, chars_for_db, now, device_id],
        )?;
        get_unit_by_uid(conn, &uid_write)
    })
    .await
    .ok()
}

pub async fn maybe_backfill_unit_manga_metadata(
    db: &DbHandle,
    store: &MediaAssetStore,
    unit_uid: &str,
) -> Option<Unit> {
    let uid_owned = unit_uid.trim().to_string();
    if uid_owned.is_empty() {
        return None;
    }
    let store_clone = store.clone();
    let check = db
        .read(move |conn| {
            let unit = get_unit_by_uid(conn, &uid_owned)?;
            let needs_title = unit.title.trim().is_empty();
            let needs_pages = unit.page_count <= 0;
            let needs_chars = unit.character_count <= 0;
            if !needs_title && !needs_pages && !needs_chars {
                return Ok(None);
            }
            let Some(path) = resolve_unit_backing_file(&unit, &store_clone)? else {
                return Ok(None);
            };
            let is_supported_manga = infer_asset_kind_and_mime(&path.to_string_lossy())
                .map(|(k, ext, _)| {
                    k == MediaAssetKind::Manga && matches!(ext, "cbz" | "zip" | "mokuro")
                })
                .unwrap_or(false);
            if !is_supported_manga {
                return Ok(None);
            }
            let mokuro_path = resolve_unit_mokuro_backing_file(&unit, &store_clone)
                .ok()
                .flatten();
            let strip_opts = crate::epub::epub_strip_options_from_conn(conn);
            Ok(Some((unit.uid, path, mokuro_path, strip_opts)))
        })
        .await
        .ok()??;

    let (uid, path, mokuro_path, strip_opts) = check;
    let (cleaned_title, page_count, total_chars) =
        crate::manga::parse_manga_summary_for_bind(&path, mokuro_path.as_deref(), &strip_opts)
            .await
            .ok()?;

    let title_for_db = cleaned_title.trim().to_string();
    let pages_for_db = page_count as i64;
    let chars_for_db = total_chars as i64;
    if title_for_db.is_empty() && pages_for_db <= 0 && chars_for_db <= 0 {
        return None;
    }

    let device_id = db.device_id().to_string();
    let uid_write = uid.clone();
    db.write(DbPriority::High, move |conn| {
        let now = chrono::Utc::now().timestamp_millis();
        conn.execute(
            "UPDATE units
             SET title = CASE WHEN TRIM(title) = '' AND ?2 != '' THEN ?2 ELSE title END,
                 page_count = CASE WHEN page_count <= 0 AND ?3 > 0 THEN ?3 ELSE page_count END,
                 character_count = CASE WHEN character_count <= 0 AND ?4 > 0 THEN ?4 ELSE character_count END,
                 updated_at = ?5,
                 updated_by_device_id = ?6
             WHERE uid = ?1
               AND (
                    (TRIM(title) = '' AND ?2 != '')
                 OR (page_count <= 0 AND ?3 > 0)
                 OR (character_count <= 0 AND ?4 > 0)
               )",
            params![
                uid_write,
                title_for_db,
                pages_for_db,
                chars_for_db,
                now,
                device_id
            ],
        )?;
        get_unit_by_uid(conn, &uid_write)
    })
    .await
    .ok()
}

pub async fn bind_unit_stream_url(
    db: &DbHandle,
    store: &MediaAssetStore,
    unit_uid: &str,
    stream_url: &str,
) -> Result<MediaAssetInfo, DbError> {
    let validated = validate_stream_url(stream_url)?;
    let device_id = db.device_id().to_string();
    let uid_owned = unit_uid.to_string();
    let store_clone = store.clone();
    let unit = db
        .write(DbPriority::High, move |conn| {
            let u = bind_unit_stream_url_conn(conn, &device_id, &uid_owned, &validated)?;
            let _ = store_clone.prune_unreferenced_managed_from_db(conn);
            Ok(u)
        })
        .await?;
    Ok(build_media_asset_info(&unit, store))
}

pub async fn bind_unit_uploaded_bytes(
    db: &DbHandle,
    store: &MediaAssetStore,
    unit_uid: &str,
    file_name: &str,
    bytes: Vec<u8>,
) -> Result<MediaAssetInfo, DbError> {
    let uid_check = unit_uid.to_string();
    db.read(move |conn| get_unit_by_uid(conn, &uid_check).map(|_| ()))
        .await?;

    let store_for_write = store.clone();
    let file_name_owned = file_name.to_string();
    let (managed_uri, sha, _, _) = tokio::task::spawn_blocking(move || {
        store_for_write.store_uploaded_bytes(&file_name_owned, &bytes)
    })
    .await
    .map_err(|e| DbError::Io(std::io::Error::other(e.to_string())))??;

    let device_id = db.device_id().to_string();
    let uid_owned = unit_uid.to_string();
    let store_prune = store.clone();
    let unit = db
        .write(DbPriority::High, move |conn| {
            let u = bind_unit_managed_conn(conn, &device_id, &uid_owned, &managed_uri, &sha)?;
            let _ = store_prune.prune_unreferenced_managed_from_db(conn);
            Ok(u)
        })
        .await?;

    let updated = match maybe_backfill_unit_epub_metadata(db, store, &unit.uid).await {
        Some(u) => Some(u),
        None => maybe_backfill_unit_manga_metadata(db, store, &unit.uid).await,
    };
    Ok(build_media_asset_info(updated.as_ref().unwrap_or(&unit), store))
}

pub async fn unbind_unit_media_asset(
    db: &DbHandle,
    store: &MediaAssetStore,
    unit_uid: &str,
) -> Result<Unit, DbError> {
    let device_id = db.device_id().to_string();
    let uid_owned = unit_uid.to_string();
    let store_clone = store.clone();
    db.write(DbPriority::High, move |conn| {
        let u = unbind_unit_media_asset_conn(conn, &device_id, &uid_owned)?;
        let _ = store_clone.prune_unreferenced_managed_from_db(conn);
        Ok(u)
    })
    .await
}

#[derive(Debug, Clone)]
struct CandidateMediaFile {
    canonical_path: PathBuf,
    file_name: String,
    stem_lower: String,
    size_bytes: u64,
    sha256: Option<String>,
}

fn collect_candidate_files_recursive(
    root: &Path,
    depth: usize,
    out: &mut Vec<PathBuf>,
) -> Result<(), DbError> {
    let mut entries: Vec<PathBuf> = std::fs::read_dir(root)?
        .filter_map(|e| e.ok().map(|entry| entry.path()))
        .collect();
    entries.sort();

    for path in entries {
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if name.starts_with('.') {
            continue;
        }
        if path.is_dir() {
            if depth < MAX_RELINK_SCAN_DEPTH {
                collect_candidate_files_recursive(&path, depth + 1, out)?;
            }
            continue;
        }
        if path.is_file() && infer_asset_kind_and_mime(name).is_some() {
            out.push(path);
        }
    }
    Ok(())
}

fn extract_first_number_token(raw: &str) -> Option<u64> {
    let mut digits = String::new();
    for ch in raw.chars() {
        if ch.is_ascii_digit() {
            digits.push(ch);
        } else if !digits.is_empty() {
            break;
        }
    }
    if digits.is_empty() {
        None
    } else {
        digits.parse::<u64>().ok()
    }
}

fn stem_matches_unit_number(stem_lower: &str, number_label: &str) -> bool {
    let Some(target_num) = extract_first_number_token(number_label) else {
        return false;
    };
    let padded_2 = format!("{target_num:02}");
    let padded_3 = format!("{target_num:03}");
    let plain = target_num.to_string();

    // Check clean token boundaries so `1` doesn't spuriously match `10` or `21`.
    let tokens: Vec<&str> = stem_lower
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| !t.is_empty())
        .collect();

    tokens.iter().any(|tok| {
        if *tok == plain || *tok == padded_2 || *tok == padded_3 {
            return true;
        }
        for prefix in ["v", "vol", "ep", "e", "ch", "c", "part", "p"] {
            if let Some(rest) = tok.strip_prefix(prefix) {
                if rest == plain || rest == padded_2 || rest == padded_3 {
                    return true;
                }
            }
        }
        false
    }) || stem_lower.contains(&format!("第{plain}話"))
        || stem_lower.contains(&format!("第{padded_2}話"))
        || stem_lower.contains(&format!("第{plain}巻"))
        || stem_lower.contains(&format!("第{padded_2}巻"))
}

pub async fn relink_work_assets_in_folder(
    db: &DbHandle,
    store: &MediaAssetStore,
    work_uid: &str,
    folder_path: &str,
) -> Result<RelinkWorkAssetsResult, DbError> {
    let uid_owned = work_uid.to_string();
    let units: Vec<Unit> = db
        .read(move |conn| {
            let work_id: i64 = conn
                .query_row(
                    "SELECT id FROM works WHERE uid = ?1",
                    params![uid_owned],
                    |r| r.get(0),
                )
                .map_err(|_| DbError::NotFound(format!("Work {uid_owned} not found")))?;
            let mut stmt = conn.prepare_cached(
                "SELECT * FROM units WHERE work_id = ?1 ORDER BY sort_index ASC, id ASC",
            )?;
            let rows = stmt.query_map(params![work_id], unit_from_row)?;
            let out = rows.collect::<Result<Vec<_>, _>>()?;
            Ok(out)
        })
        .await?;

    let trimmed_folder = folder_path.trim().to_string();
    if trimmed_folder.is_empty() {
        return Err(DbError::Validation(
            "Folder path cannot be empty".to_string(),
        ));
    }

    let need_hashes = units.iter().any(|u| u.media_asset_sha256.is_some());
    let (canonical_folder, mut candidates) = tokio::task::spawn_blocking(move || {
        let folder = PathBuf::from(&trimmed_folder);
        let canonical = std::fs::canonicalize(&folder).map_err(|e| {
            DbError::Validation(format!("Cannot access folder '{}': {e}", folder.display()))
        })?;
        if !canonical.is_dir() {
            return Err(DbError::Validation(format!(
                "'{}' is not a directory",
                canonical.display()
            )));
        }

        let mut paths = Vec::new();
        collect_candidate_files_recursive(&canonical, 0, &mut paths)?;
        let mut out = Vec::with_capacity(paths.len());
        for p in paths {
            let canon = std::fs::canonicalize(&p)?;
            let meta = std::fs::metadata(&canon)?;
            let file_name = canon
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or_default()
                .to_string();
            let stem_lower = canon
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or_default()
                .to_ascii_lowercase();
            let sha256 = if need_hashes {
                Some(compute_file_sha256_sync(&canon)?.0)
            } else {
                None
            };
            out.push(CandidateMediaFile {
                canonical_path: canon,
                file_name,
                stem_lower,
                size_bytes: meta.len(),
                sha256,
            });
        }
        Ok((canonical.to_string_lossy().to_string(), out))
    })
    .await
    .map_err(|e| DbError::Io(std::io::Error::other(e.to_string())))??;

    // Build SHA-256 index if hashes were computed.
    let mut sha_index: HashMap<String, usize> = HashMap::new();
    for (idx, c) in candidates.iter().enumerate() {
        if let Some(sha) = &c.sha256 {
            sha_index.entry(sha.clone()).or_insert(idx);
        }
    }

    let mut used_candidate_indices: HashSet<usize> = HashSet::new();
    let mut planned_assignments: Vec<(String, usize, &'static str)> = Vec::new();
    let mut unmatched_unit_uids: Vec<String> = Vec::new();
    let mut skipped_count = 0usize;

    // Pass 1: exact SHA-256 match
    for unit in &units {
        if let Some(existing_uri) = unit.media_asset_uri.as_deref() {
            if is_remote_stream_uri(existing_uri) || existing_uri.starts_with(MANAGED_URI_PREFIX) {
                skipped_count += 1;
                continue;
            }
        }
        if let Some(expected_sha) = unit.media_asset_sha256.as_deref() {
            if let Some(&cand_idx) = sha_index.get(expected_sha) {
                if used_candidate_indices.insert(cand_idx) {
                    planned_assignments.push((unit.uid.clone(), cand_idx, "sha256"));
                }
            }
        }
    }

    let matched_in_pass1: HashSet<String> = planned_assignments
        .iter()
        .map(|(uid, _, _)| uid.clone())
        .collect();

    // Pass 2: basename / title / number heuristic for units still unmatched
    for unit in &units {
        if matched_in_pass1.contains(&unit.uid) {
            continue;
        }
        if let Some(existing_uri) = unit.media_asset_uri.as_deref() {
            if is_remote_stream_uri(existing_uri) || existing_uri.starts_with(MANAGED_URI_PREFIX) {
                continue;
            }
        }

        let old_name_lower = unit
            .media_asset_uri
            .as_deref()
            .and_then(asset_file_name)
            .map(|s| s.to_ascii_lowercase());
        let unit_title_lower = unit.title.trim().to_ascii_lowercase();

        let mut chosen: Option<(usize, &'static str)> = None;

        if let Some(old_name) = &old_name_lower {
            if let Some(idx) = candidates
                .iter()
                .enumerate()
                .position(|(i, c)| !used_candidate_indices.contains(&i) && c.file_name.to_ascii_lowercase() == *old_name)
            {
                chosen = Some((idx, "filename"));
            }
        }

        if chosen.is_none() && !unit_title_lower.is_empty() {
            let matching_indices: Vec<usize> = candidates
                .iter()
                .enumerate()
                .filter(|(i, c)| !used_candidate_indices.contains(i) && c.stem_lower == unit_title_lower)
                .map(|(i, _)| i)
                .collect();
            if matching_indices.len() == 1 {
                chosen = Some((matching_indices[0], "title"));
            }
        }

        if chosen.is_none() && !unit.number_label.trim().is_empty() {
            let matching_indices: Vec<usize> = candidates
                .iter()
                .enumerate()
                .filter(|(i, c)| {
                    !used_candidate_indices.contains(i)
                        && stem_matches_unit_number(&c.stem_lower, &unit.number_label)
                })
                .map(|(i, _)| i)
                .collect();
            if matching_indices.len() == 1 {
                chosen = Some((matching_indices[0], "number_label"));
            }
        }

        if let Some((idx, reason)) = chosen {
            used_candidate_indices.insert(idx);
            planned_assignments.push((unit.uid.clone(), idx, reason));
        } else {
            unmatched_unit_uids.push(unit.uid.clone());
        }
    }

    // Inline-hash small newly-matched files that didn't get hashed in initial pass
    let mut background_hash_jobs: Vec<(String, PathBuf)> = Vec::new();
    for (unit_uid, cand_idx, _) in &planned_assignments {
        let cand = &mut candidates[*cand_idx];
        if cand.sha256.is_none() {
            if cand.size_bytes <= INLINE_HASH_THRESHOLD_BYTES {
                let path = cand.canonical_path.clone();
                let (sha, _) = compute_file_sha256_async(path).await?;
                cand.sha256 = Some(sha);
            } else {
                background_hash_jobs.push((unit_uid.clone(), cand.canonical_path.clone()));
            }
        }
    }

    let db_updates: Vec<(String, String, Option<String>, &'static str, String)> =
        planned_assignments
            .iter()
            .map(|(unit_uid, cand_idx, reason)| {
                let cand = &candidates[*cand_idx];
                (
                    unit_uid.clone(),
                    cand.canonical_path.to_string_lossy().to_string(),
                    cand.sha256.clone(),
                    *reason,
                    cand.file_name.clone(),
                )
            })
            .collect();

    let device_id = db.device_id().to_string();
    let store_clone = store.clone();
    let db_updates_for_write = db_updates.clone();
    db.write(DbPriority::High, move |conn| {
        let now = chrono::Utc::now().timestamp_millis();
        let tx = conn.transaction()?;
        for (unit_uid, path_str, sha_opt, _, _) in &db_updates_for_write {
            tx.execute(
                "UPDATE units
                 SET media_asset_uri = ?2,
                     media_asset_sha256 = ?3,
                     updated_at = ?4,
                     updated_by_device_id = ?5
                 WHERE uid = ?1",
                params![unit_uid, path_str, sha_opt, now, device_id],
            )?;
        }
        tx.commit()?;
        let _ = store_clone.prune_unreferenced_managed_from_db(conn);
        Ok(())
    })
    .await?;

    for (unit_uid, path) in background_hash_jobs {
        spawn_background_file_hash(db.clone(), unit_uid, path);
    }

    let matches: Vec<RelinkedUnitMatch> = db_updates
        .into_iter()
        .map(
            |(unit_uid, media_asset_uri, media_asset_sha256, reason, file_name)| RelinkedUnitMatch {
                unit_uid,
                matched_by: reason.to_string(),
                file_name,
                media_asset_uri,
                media_asset_sha256,
            },
        )
        .collect();

    Ok(RelinkWorkAssetsResult {
        work_uid: work_uid.to_string(),
        folder_path: canonical_folder,
        matched_count: matches.len(),
        skipped_count,
        unmatched_unit_uids,
        matches,
    })
}

fn validate_unit_reader_progress(
    progress: &mut UnitReaderProgress,
    existing: Option<&UnitReaderProgress>,
    mark_opened: bool,
) -> Result<(), DbError> {
    if !progress.percent_complete.is_finite() {
        return Err(DbError::Validation(
            "percentComplete must be a finite number".to_string(),
        ));
    }

    if let Some(epub) = progress.epub.as_mut() {
        if let Some(bookmark) = epub.bookmark.as_mut() {
            if !bookmark.progress.is_finite() {
                return Err(DbError::Validation(
                    "EPUB bookmark progress must be a finite number".to_string(),
                ));
            }
            if bookmark.chapter_index < 0 || bookmark.character_count < 0 {
                return Err(DbError::Validation(
                    "EPUB bookmark counts cannot be negative".to_string(),
                ));
            }
            bookmark.progress = bookmark.progress.clamp(0.0, 1.0);
        }
        if let Some(sasayaki) = epub.sasayaki.as_mut() {
            if !sasayaki.last_position.is_finite()
                || !sasayaki.delay.is_finite()
                || !sasayaki.rate.is_finite()
                || !sasayaki.volume.is_finite()
            {
                return Err(DbError::Validation(
                    "Sasayaki numeric fields must be finite".to_string(),
                ));
            }
            sasayaki.last_position = sasayaki.last_position.max(0.0);
            sasayaki.rate = sasayaki.rate.clamp(0.25, 4.0);
            sasayaki.volume = sasayaki.volume.clamp(0.0, 1.0);
        }
        if let Some(font_size) = epub.font_size {
            if !font_size.is_finite() || font_size <= 0.0 {
                return Err(DbError::Validation(
                    "EPUB fontSize must be positive and finite".to_string(),
                ));
            }
        }
    }

    if let Some(manga) = progress.manga.as_mut() {
        if manga.current_page < 0 || manga.total_pages < 0 {
            return Err(DbError::Validation(
                "Manga page counters cannot be negative".to_string(),
            ));
        }
        if let Some(font_scale) = manga.mokuro_font_scale {
            if !font_scale.is_finite() {
                return Err(DbError::Validation(
                    "Manga mokuroFontScale must be a finite number".to_string(),
                ));
            }
            manga.mokuro_font_scale = Some(font_scale.clamp(0.5, 2.5));
        }
        // Security invariant: only dedicated attach/detach endpoints may modify mokuroAssetUri.
        manga.mokuro_asset_uri = existing
            .and_then(|e| e.manga.as_ref())
            .and_then(|m| m.mokuro_asset_uri.clone());
    }

    if let Some(playback) = progress.playback.as_mut() {
        if !playback.position_seconds.is_finite()
            || !playback.duration_seconds.is_finite()
            || !playback.playback_rate.is_finite()
        {
            return Err(DbError::Validation(
                "Playback timestamps and rate must be finite".to_string(),
            ));
        }
        playback.position_seconds = playback.position_seconds.max(0.0);
        playback.duration_seconds = playback.duration_seconds.max(0.0);
        playback.playback_rate = playback.playback_rate.clamp(0.25, 4.0);
        // Security invariant: only dedicated subtitle attach/import endpoints may modify subtitleAssetUri.
        playback.subtitle_asset_uri = existing
            .and_then(|e| e.playback.as_ref())
            .and_then(|p| p.subtitle_asset_uri.clone());
    }

    if progress.percent_complete <= 0.0 {
        progress.percent_complete = match progress.active_surface.as_deref() {
            Some("epub") => progress
                .epub
                .as_ref()
                .and_then(|e| e.bookmark.as_ref())
                .map(|b| b.progress * 100.0)
                .unwrap_or(0.0),
            Some("manga") => progress
                .manga
                .as_ref()
                .filter(|m| m.total_pages > 0)
                .map(|m| (m.current_page as f64 / m.total_pages as f64) * 100.0)
                .unwrap_or(0.0),
            Some("video") | Some("audio") => progress
                .playback
                .as_ref()
                .filter(|p| p.duration_seconds > 0.0)
                .map(|p| (p.position_seconds / p.duration_seconds) * 100.0)
                .unwrap_or(0.0),
            _ => progress.percent_complete,
        };
    }

    progress.percent_complete = progress.percent_complete.clamp(0.0, 100.0);
    progress.schema_version = default_progress_schema_version();

    let now = chrono::Utc::now().timestamp_millis();
    progress.updated_at = now;
    if mark_opened {
        progress.last_opened_at = Some(now);
    } else if progress.last_opened_at.is_none() {
        progress.last_opened_at = existing.and_then(|e| e.last_opened_at);
    }
    Ok(())
}

pub fn save_unit_reader_progress_conn(
    conn: &mut Connection,
    device_id: &str,
    mut input: SaveUnitReaderProgressInput,
) -> Result<Unit, DbError> {
    let unit = get_unit_by_uid(conn, &input.unit_uid)?;
    let existing = serde_json::from_str::<UnitReaderProgress>(&unit.reader_progress_json).ok();
    validate_unit_reader_progress(&mut input.progress, existing.as_ref(), input.mark_opened)?;

    let serialized = serde_json::to_string(&input.progress).map_err(|e| {
        DbError::Validation(format!("Failed to serialize unit reader progress: {e}"))
    })?;
    let now = input.progress.updated_at;

    let next_status = if input.auto_set_ongoing
        && unit.tracking_status == TrackingStatus::NotStarted
        && (input.progress.percent_complete > 0.0 || input.mark_opened)
    {
        TrackingStatus::Ongoing.as_str()
    } else {
        unit.tracking_status.as_str()
    };

    conn.execute(
        "UPDATE units
         SET reader_progress_json = ?2,
             tracking_status = ?3,
             updated_at = ?4,
             updated_by_device_id = ?5
         WHERE uid = ?1",
        params![unit.uid, serialized, next_status, now, device_id],
    )?;

    get_unit_by_uid(conn, &unit.uid)
}

pub fn parse_unit_progress(raw: &str) -> UnitReaderProgress {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed == "{}" {
        return UnitReaderProgress::default();
    }
    serde_json::from_str::<UnitReaderProgress>(trimmed).unwrap_or_default()
}

pub fn list_continue_immersion(
    conn: &Connection,
    limit: usize,
) -> Result<Vec<ContinueImmersionEntry>, DbError> {
    let mut stmt = conn.prepare_cached(
        "SELECT
            w.uid AS work_uid,
            w.title AS work_title,
            w.variant AS work_variant,
            w.category AS category,
            w.subcategory AS subcategory,
            w.cover_blob_sha256 AS work_cover_blob_sha256,
            u.id, u.uid, u.work_id, u.work_uid, u.unit_kind, u.sort_index,
            u.number_label, u.title, u.character_count, u.page_count,
            u.duration_seconds, u.cover_blob_sha256, u.tracking_status,
            u.media_asset_uri, u.media_asset_sha256, u.reader_progress_json,
            u.created_at, u.updated_at, u.updated_by_device_id
         FROM units u
         INNER JOIN works w ON w.id = u.work_id
         WHERE w.status = 'Active'
           AND u.tracking_status NOT IN ('Complete', 'Dropped')
           AND (
             (u.media_asset_uri IS NOT NULL AND trim(u.media_asset_uri) != '')
             OR (u.reader_progress_json IS NOT NULL AND trim(u.reader_progress_json) NOT IN ('', '{}'))
           )",
    )?;

    let rows = stmt.query_map([], |row| {
        let cat_s: String = row.get("category")?;
        let category = MediaCategory::from_db(&cat_s).map_err(|msg| {
            rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, msg.into())
        })?;
        let unit = unit_from_row(row)?;
        let progress = parse_unit_progress(&unit.reader_progress_json);
        let last_activity_at = progress
            .last_opened_at
            .unwrap_or(0)
            .max(progress.updated_at)
            .max(unit.updated_at);
        Ok(ContinueImmersionEntry {
            work_uid: row.get("work_uid")?,
            work_title: row.get("work_title")?,
            work_variant: row.get("work_variant")?,
            category,
            subcategory: row.get("subcategory")?,
            cover_blob_sha256: row.get("work_cover_blob_sha256")?,
            unit,
            progress,
            last_activity_at,
        })
    })?;

    let mut entries = rows.collect::<Result<Vec<_>, _>>()?;
    entries.sort_by(|a, b| {
        b.last_activity_at
            .cmp(&a.last_activity_at)
            .then_with(|| b.unit.updated_at.cmp(&a.unit.updated_at))
            .then_with(|| a.work_title.cmp(&b.work_title))
    });
    entries.truncate(limit.clamp(1, 32));
    Ok(entries)
}

fn format_bookshelf_unit_label(unit: &Unit) -> String {
    let kind_prefix = match unit.unit_kind {
        UnitKind::Volume => "Vol.",
        UnitKind::Chapter => "Ch.",
        UnitKind::Episode => "Ep.",
        UnitKind::Route => "Route",
        UnitKind::Part => "Part",
    };
    let num = unit.number_label.trim();
    if !num.is_empty() {
        format!("{kind_prefix} {num}")
    } else if !unit.title.trim().is_empty() {
        unit.title.trim().to_string()
    } else {
        kind_prefix.to_string()
    }
}

fn format_bookshelf_asset_badge(uri: &str, asset_kind: Option<MediaAssetKind>) -> String {
    let ext = Path::new(uri.split('?').next().unwrap_or(uri).split('#').next().unwrap_or(uri))
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.trim().to_ascii_uppercase())
        .filter(|s| !s.is_empty());
    let format_lbl = match (ext, asset_kind) {
        (Some(e), _) => e,
        (None, Some(MediaAssetKind::Epub)) => "EPUB".to_string(),
        (None, Some(MediaAssetKind::Manga)) => "MANGA".to_string(),
        _ => "FILE".to_string(),
    };
    let source_lbl = if uri.starts_with(MANAGED_URI_PREFIX) {
        "Managed"
    } else if is_remote_stream_uri(uri) {
        "Stream"
    } else {
        "In-Place"
    };
    format!("{format_lbl} · {source_lbl}")
}

fn is_manga_subcategory(subcategory: &str) -> bool {
    let lower = subcategory.trim().to_ascii_lowercase();
    lower.contains("manga")
        || lower.contains("comic")
        || lower.contains("manhwa")
        || lower.contains("webtoon")
}

pub fn list_reading_bookshelf(conn: &Connection) -> Result<Vec<BookshelfWork>, DbError> {
    struct RawRow {
        work_uid: String,
        work_title: String,
        work_variant: String,
        subcategory: String,
        description: String,
        work_cover_blob_sha256: Option<String>,
        work_extra_data_json: String,
        work_updated_at: i64,
        unit: Unit,
    }

    let mut stmt = conn.prepare_cached(
        "SELECT
            w.uid AS work_uid,
            w.title AS work_title,
            w.variant AS work_variant,
            w.subcategory AS subcategory,
            w.description AS description,
            w.cover_blob_sha256 AS work_cover_blob_sha256,
            w.extra_data AS work_extra_data_json,
            w.updated_at AS work_updated_at,
            u.id, u.uid, u.work_id, u.work_uid, u.unit_kind, u.sort_index,
            u.number_label, u.title, u.character_count, u.page_count,
            u.duration_seconds, u.cover_blob_sha256, u.tracking_status,
            u.media_asset_uri, u.media_asset_sha256, u.reader_progress_json,
            u.created_at, u.updated_at, u.updated_by_device_id
         FROM works w
         INNER JOIN units u ON u.work_id = w.id
         WHERE w.status = 'Active'
           AND w.category = ?1
         ORDER BY w.updated_at DESC, w.id DESC, u.sort_index ASC, u.id ASC",
    )?;

    let raw_rows = stmt
        .query_map(params![MediaCategory::Reading.as_str()], |row| {
            let unit = unit_from_row(row)?;
            Ok(RawRow {
                work_uid: row.get("work_uid")?,
                work_title: row.get("work_title")?,
                work_variant: row.get("work_variant")?,
                subcategory: row.get("subcategory")?,
                description: row.get("description")?,
                work_cover_blob_sha256: row.get("work_cover_blob_sha256")?,
                work_extra_data_json: row.get("work_extra_data_json")?,
                work_updated_at: row.get("work_updated_at")?,
                unit,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;

    struct WorkAcc {
        uid: String,
        title: String,
        variant: String,
        subcategory: String,
        description: String,
        cover_blob_sha256: Option<String>,
        extra_data_json: String,
        updated_at: i64,
        units: Vec<(BookshelfUnit, i64, String, bool)>, // (unit, recency_ts, short_label, is_synced_digital)
    }

    let cloud_catalog = crate::sync::snapshot::load_synced_media_catalog_conn(conn);

    let mut order: Vec<String> = Vec::new();
    let mut grouped: HashMap<String, WorkAcc> = HashMap::new();

    for raw in raw_rows {
        let trimmed_uri = raw
            .unit
            .media_asset_uri
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let asset_meta = trimmed_uri.and_then(infer_asset_kind_and_mime);
        if matches!(
            asset_meta,
            Some((MediaAssetKind::Video | MediaAssetKind::Audio, _, _))
        ) {
            continue;
        }

        let is_bound = trimmed_uri.is_some();
        let progress = parse_unit_progress(&raw.unit.reader_progress_json);
        let (cloud_available, cloud_size_bytes, cloud_mokuro_sha256) = if !is_bound {
            if let Some(entry) = cloud_catalog.by_unit_uid.get(&raw.unit.uid) {
                (
                    true,
                    Some(entry.media_asset_size_bytes),
                    entry.mokuro_asset_sha256.clone(),
                )
            } else if let Some(blob) = raw
                .unit
                .media_asset_sha256
                .as_deref()
                .and_then(|sha| cloud_catalog.blobs.get(sha))
            {
                (true, Some(blob.size_bytes), None)
            } else {
                (false, None, None)
            }
        } else {
            (false, None, None)
        };
        let has_asset_sha256 = raw
            .unit
            .media_asset_sha256
            .as_deref()
            .map(str::trim)
            .is_some_and(|s| !s.is_empty());
        let is_synced_digital = !is_bound
            && (cloud_available
                || has_asset_sha256
                || progress.epub.is_some()
                || progress.manga.is_some());
        let surface = if matches!(asset_meta, Some((MediaAssetKind::Manga, _, _)))
            || progress.active_surface.as_deref() == Some("manga")
            || progress.manga.is_some()
            || is_manga_subcategory(&raw.subcategory)
        {
            BookshelfSurface::Manga
        } else {
            BookshelfSurface::Epub
        };

        let mut pct = if progress.percent_complete.is_finite() {
            progress.percent_complete.clamp(0.0, 100.0)
        } else {
            0.0
        };
        if pct <= 0.0 {
            if let Some(bm) = progress.epub.as_ref().and_then(|e| e.bookmark.as_ref()) {
                if bm.progress.is_finite() && bm.progress > 0.0 {
                    pct = (bm.progress * 100.0).clamp(0.0, 100.0);
                }
            }
        }
        if pct <= 0.0 {
            if let Some(m) = progress.manga.as_ref() {
                if m.current_page > 0 && m.total_pages > 0 {
                    pct = ((m.current_page as f64 / m.total_pages as f64) * 100.0).clamp(0.0, 100.0);
                }
            }
        }
        let is_finished = raw.unit.tracking_status == TrackingStatus::Complete || pct >= 99.9;
        let percent_complete = if is_finished {
            100.0
        } else {
            pct.clamp(0.0, 100.0)
        };

        let rounded_pct = percent_complete.round() as i64;
        let progress_label = if is_finished {
            "Finished".to_string()
        } else if !is_bound && !is_synced_digital {
            "No file".to_string()
        } else if percent_complete > 0.0 || rounded_pct > 0 {
            format!("{}%", rounded_pct)
        } else if !is_bound {
            "No file".to_string()
        } else {
            "Unread".to_string()
        };

        let asset_badge = trimmed_uri
            .map(|u| format_bookshelf_asset_badge(u, asset_meta.map(|m| m.0)))
            .or_else(|| {
                if cloud_available {
                    Some("Cloud".to_string())
                } else if is_synced_digital {
                    Some("Bind file".to_string())
                } else {
                    None
                }
            });
        let recency = progress.last_opened_at.unwrap_or(0).max(progress.updated_at);
        let short_label = format_bookshelf_unit_label(&raw.unit);

        let bs_unit = BookshelfUnit {
            uid: raw.unit.uid,
            work_uid: raw.unit.work_uid,
            unit_kind: raw.unit.unit_kind,
            sort_index: raw.unit.sort_index,
            number_label: raw.unit.number_label,
            title: raw.unit.title,
            cover_blob_sha256: raw.unit.cover_blob_sha256,
            media_asset_uri: trimmed_uri.map(ToString::to_string),
            media_asset_sha256: raw.unit.media_asset_sha256,
            surface,
            asset_badge,
            percent_complete,
            progress_label,
            last_opened_at: progress.last_opened_at,
            is_bound,
            is_finished,
            cloud_available,
            cloud_size_bytes,
            cloud_mokuro_sha256,
            connect_host_available: false,
            connect_host_name: None,
        };

        let entry = grouped.entry(raw.work_uid.clone()).or_insert_with(|| {
            order.push(raw.work_uid.clone());
            WorkAcc {
                uid: raw.work_uid,
                title: raw.work_title,
                variant: raw.work_variant,
                subcategory: raw.subcategory,
                description: raw.description,
                cover_blob_sha256: raw.work_cover_blob_sha256,
                extra_data_json: raw.work_extra_data_json,
                updated_at: raw.work_updated_at,
                units: Vec::new(),
            }
        });
        entry
            .units
            .push((bs_unit, recency, short_label, is_synced_digital));
    }

    let mut result = Vec::new();
    for work_uid in order {
        let Some(acc) = grouped.remove(&work_uid) else {
            continue;
        };
        let bound_indices: Vec<usize> = acc
            .units
            .iter()
            .enumerate()
            .filter_map(|(idx, (u, _, _, _))| u.is_bound.then_some(idx))
            .collect();
        let synced_indices: Vec<usize> = acc
            .units
            .iter()
            .enumerate()
            .filter_map(|(idx, (_, _, _, is_synced))| (*is_synced).then_some(idx))
            .collect();
        if bound_indices.is_empty() && synced_indices.is_empty() {
            continue;
        }

        let bound_unit_count = bound_indices.len();
        let last_read_at = acc
            .units
            .iter()
            .filter(|(u, _, _, is_synced)| u.is_bound || *is_synced)
            .map(|(_, ts, _, _)| *ts)
            .max()
            .unwrap_or(0);

        let resume_idx = if !bound_indices.is_empty() {
            bound_indices
                .iter()
                .copied()
                .filter(|&i| !acc.units[i].0.is_finished)
                .max_by(|&a, &b| {
                    acc.units[a]
                        .1
                        .cmp(&acc.units[b].1)
                        .then_with(|| acc.units[b].0.sort_index.cmp(&acc.units[a].0.sort_index))
                })
                .or_else(|| {
                    bound_indices
                        .iter()
                        .copied()
                        .max_by(|&a, &b| {
                            acc.units[a].1.cmp(&acc.units[b].1).then_with(|| {
                                acc.units[a].0.sort_index.cmp(&acc.units[b].0.sort_index)
                            })
                        })
                })
                .unwrap_or(bound_indices[0])
        } else {
            synced_indices
                .iter()
                .copied()
                .filter(|&i| !acc.units[i].0.is_finished)
                .max_by(|&a, &b| {
                    acc.units[a]
                        .1
                        .cmp(&acc.units[b].1)
                        .then_with(|| {
                            acc.units[a]
                                .0
                                .percent_complete
                                .total_cmp(&acc.units[b].0.percent_complete)
                        })
                        .then_with(|| acc.units[b].0.sort_index.cmp(&acc.units[a].0.sort_index))
                })
                .or_else(|| {
                    synced_indices
                        .iter()
                        .copied()
                        .max_by(|&a, &b| {
                            acc.units[a]
                                .1
                                .cmp(&acc.units[b].1)
                                .then_with(|| {
                                    acc.units[a]
                                        .0
                                        .percent_complete
                                        .total_cmp(&acc.units[b].0.percent_complete)
                                })
                                .then_with(|| {
                                    acc.units[a].0.sort_index.cmp(&acc.units[b].0.sort_index)
                                })
                        })
                })
                .unwrap_or(0)
        };

        let resume_unit = &acc.units[resume_idx].0;
        let resume_unit_label = acc.units[resume_idx].2.clone();
        let all_finished = acc.units.iter().all(|(u, _, _, _)| u.is_finished);
        let overall_percent_complete = if acc.units.len() <= 1 {
            resume_unit.percent_complete
        } else {
            let sum: f64 = acc.units.iter().map(|(u, _, _, _)| u.percent_complete).sum();
            (sum / acc.units.len() as f64).clamp(0.0, 100.0)
        };

        let bookmark_summary = if all_finished {
            "Finished".to_string()
        } else if acc.units.len() <= 1 {
            if resume_unit.progress_label != "Unread" && resume_unit.progress_label != "No file" {
                resume_unit.progress_label.clone()
            } else {
                "Unread".to_string()
            }
        } else {
            format!("{resume_unit_label} · {}", resume_unit.progress_label)
        };

        let extra_map: BTreeMap<String, String> =
            serde_json::from_str(&acc.extra_data_json).unwrap_or_default();
        let webnovel_url = extra_map
            .get(crate::webnovel::EXTRA_KEY_URL)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let webnovel_provider = extra_map
            .get(crate::webnovel::EXTRA_KEY_PROVIDER)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let webnovel_chapters_count = extra_map
            .get(crate::webnovel::EXTRA_KEY_CHAPTERS_COUNT)
            .and_then(|s| s.trim().parse::<u32>().ok());
        let webnovel_include_notes = extra_map
            .get(crate::webnovel::EXTRA_KEY_INCLUDE_NOTES)
            .map(|s| s.trim() != "false");

        result.push(BookshelfWork {
            uid: acc.uid,
            title: acc.title,
            variant: acc.variant,
            subcategory: acc.subcategory,
            description: acc.description,
            cover_blob_sha256: acc.cover_blob_sha256,
            updated_at: acc.updated_at,
            last_read_at,
            resume_unit_uid: resume_unit.uid.clone(),
            resume_unit_label,
            overall_percent_complete,
            bookmark_summary,
            is_finished: all_finished,
            bound_unit_count,
            units: acc.units.into_iter().map(|(u, _, _, _)| u).collect(),
            webnovel_provider,
            webnovel_url,
            webnovel_chapters_count,
            webnovel_include_notes,
        });
    }

    result.sort_by(|a, b| {
        b.last_read_at
            .cmp(&a.last_read_at)
            .then_with(|| b.updated_at.cmp(&a.updated_at))
            .then_with(|| a.title.cmp(&b.title))
    });
    Ok(result)
}

pub fn annotate_bookshelf_with_connect_host(
    works: &mut [BookshelfWork],
    active_host_name: Option<&str>,
) {
    let Some(host_name) = active_host_name.map(str::trim).filter(|s| !s.is_empty()) else {
        return;
    };
    for work in works {
        for unit in &mut work.units {
            if !unit.is_bound && unit.cloud_available {
                unit.connect_host_available = true;
                unit.connect_host_name = Some(host_name.to_string());
                unit.asset_badge = Some(format!("Host · {host_name}"));
            }
        }
    }
}

/// Parses an RFC 7233 single byte range (`bytes=START-END`, `bytes=START-`, `bytes=-SUFFIX`).
pub fn parse_single_byte_range(
    header_val: &str,
    total_len: u64,
) -> Result<ByteRangeSpec, ByteRangeError> {
    let trimmed = header_val.trim();
    let spec = trimmed
        .strip_prefix("bytes=")
        .or_else(|| trimmed.strip_prefix("BYTES="))
        .ok_or(ByteRangeError::Malformed)?
        .trim();

    if spec.is_empty() || spec.contains(',') {
        return Err(ByteRangeError::Malformed);
    }

    if total_len == 0 {
        return Err(ByteRangeError::Unsatisfiable);
    }

    let (start_s, end_s) = spec.split_once('-').ok_or(ByteRangeError::Malformed)?;
    let start_s = start_s.trim();
    let end_s = end_s.trim();

    if start_s.is_empty() {
        // Suffix byte range: `-SUFFIX`
        let suffix: u64 = end_s.parse().map_err(|_| ByteRangeError::Malformed)?;
        if suffix == 0 {
            return Err(ByteRangeError::Unsatisfiable);
        }
        let start = total_len.saturating_sub(suffix);
        return Ok(ByteRangeSpec {
            start,
            end_inclusive: total_len - 1,
        });
    }

    let start: u64 = start_s.parse().map_err(|_| ByteRangeError::Malformed)?;
    if start >= total_len {
        return Err(ByteRangeError::Unsatisfiable);
    }

    if end_s.is_empty() {
        return Ok(ByteRangeSpec {
            start,
            end_inclusive: total_len - 1,
        });
    }

    let raw_end: u64 = end_s.parse().map_err(|_| ByteRangeError::Malformed)?;
    if raw_end < start {
        return Err(ByteRangeError::Unsatisfiable);
    }

    Ok(ByteRangeSpec {
        start,
        end_inclusive: raw_end.min(total_len - 1),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::library::{create_work, upsert_unit};
    use crate::db::models::{
        CreateWorkInput, UpsertUnitInput, WorkStatus,
    };
    use crate::db::schema::initialize_or_migrate;
    use tempfile::tempdir;

    fn setup_db_and_work() -> (DbHandle, String, String, tempfile::TempDir) {
        let dir = tempdir().expect("tempdir");
        let db = DbHandle::open(dir.path().join("kyaru.db")).expect("open db");
        let (work_uid, unit_uid) = {
            let mut conn = rusqlite::Connection::open(dir.path().join("kyaru.db")).expect("conn");
            initialize_or_migrate(&mut conn).expect("schema");
            let detail = create_work(
                &mut conn,
                db.device_id(),
                CreateWorkInput {
                    title: "涼宮ハルヒの憂鬱".to_string(),
                    variant: String::new(),
                    category: MediaCategory::Reading,
                    subcategory: "Light Novel".to_string(),
                    status: WorkStatus::Active,
                    tracking_status: TrackingStatus::Ongoing,
                    language: "Japanese".to_string(),
                    description: String::new(),
                    cover_blob_sha256: None,
                    character_count_target: 0,
                    unit_count_target: 0,
                    extra_data: BTreeMap::new(),
                    tag_uids: Vec::new(),
                },
            )
            .expect("create work");

            let unit = upsert_unit(
                &mut conn,
                db.device_id(),
                UpsertUnitInput {
                    uid: None,
                    work_uid: detail.work.uid.clone(),
                    unit_kind: UnitKind::Volume,
                    sort_index: 1,
                    number_label: "1".to_string(),
                    title: "第1巻".to_string(),
                    character_count: 100_000,
                    page_count: 0,
                    duration_seconds: 0,
                    cover_blob_sha256: None,
                    tracking_status: TrackingStatus::NotStarted,
                },
            )
            .expect("upsert unit");
            (detail.work.uid, unit.uid)
        };
        (db, work_uid, unit_uid, dir)
    }

    #[tokio::test]
    async fn bind_local_path_hashes_streamed_and_unbind_preserves_progress() {
        let (db, _work_uid, unit_uid, dir) = setup_db_and_work();
        let store = MediaAssetStore::new(dir.path().join("media")).expect("store");
        let epub_path = dir.path().join("haruhi_01.epub");
        std::fs::write(&epub_path, b"PK\x03\x04dummy epub payload").expect("write epub");

        let info = bind_unit_local_path(
            &db,
            &store,
            &unit_uid,
            &epub_path.to_string_lossy(),
        )
        .await
        .expect("bind local path");

        assert_eq!(info.source_kind, MediaAssetSourceKind::LocalPath);
        assert_eq!(info.asset_kind, Some(MediaAssetKind::Epub));
        assert_eq!(info.mime_type.as_deref(), Some("application/epub+zip"));
        assert!(info.exists);
        let expected_sha = compute_file_sha256_sync(&epub_path).expect("hash").0;
        assert_eq!(info.media_asset_sha256.as_deref(), Some(expected_sha.as_str()));

        // Persist Hoshi progress
        let progress = UnitReaderProgress {
            active_surface: Some("epub".to_string()),
            percent_complete: 0.0,
            epub: Some(HoshiEpubProgress {
                bookmark: Some(HoshiEpubBookmark {
                    chapter_index: 3,
                    progress: 0.45,
                    character_count: 45_000,
                }),
                highlights: vec![HoshiHighlight {
                    id: "hl-1".to_string(),
                    character: 120,
                    offset: 12,
                    text: "閉鎖空間".to_string(),
                    text_furigana: Some("へいさくうかん".to_string()),
                    note: Some("key concept".to_string()),
                    color: HoshiHighlightColor::Purple,
                    created_at: 1_700_000_000_000,
                }],
                sasayaki: Some(HoshiSasayakiProgress {
                    last_position: 184.2,
                    delay: -0.2,
                    rate: 1.15,
                    volume: 0.85,
                    audio_path: Some("haruhi_01.m4b".to_string()),
                }),
                book_id: Some("hoshi-book-1".to_string()),
                font_size: Some(22.0),
                layout_mode: Some("vertical".to_string()),
                ..HoshiEpubProgress::default()
            }),
            ..UnitReaderProgress::default()
        };

        let saved_unit = db
            .write(DbPriority::High, {
                let uid = unit_uid.clone();
                let dev = db.device_id().to_string();
                let p = progress.clone();
                move |conn| {
                    save_unit_reader_progress_conn(
                        conn,
                        &dev,
                        SaveUnitReaderProgressInput {
                            unit_uid: uid,
                            progress: p,
                            mark_opened: true,
                            auto_set_ongoing: true,
                        },
                    )
                }
            })
            .await
            .expect("save progress");

        assert_eq!(saved_unit.tracking_status, TrackingStatus::Ongoing);
        let parsed = parse_unit_progress(&saved_unit.reader_progress_json);
        assert!((parsed.percent_complete - 45.0).abs() < 1e-6);
        assert_eq!(parsed.epub.as_ref().expect("epub").highlights.len(), 1);
        assert_eq!(
            parsed.epub.as_ref().expect("epub").highlights[0].color,
            HoshiHighlightColor::Purple
        );

        // Unbind asset must clear URI + SHA while retaining progress
        let unbound = unbind_unit_media_asset(&db, &store, &unit_uid)
            .await
            .expect("unbind");
        assert!(unbound.media_asset_uri.is_none());
        assert!(unbound.media_asset_sha256.is_none());
        let after_unbind = parse_unit_progress(&unbound.reader_progress_json);
        assert!((after_unbind.percent_complete - 45.0).abs() < 1e-6);
        assert_eq!(
            after_unbind
                .epub
                .as_ref()
                .and_then(|e| e.bookmark.as_ref())
                .map(|b| b.chapter_index),
            Some(3)
        );
    }

    #[tokio::test]
    async fn managed_upload_deduplicates_and_prunes_orphans() {
        let (db, _work_uid, unit_uid, dir) = setup_db_and_work();
        let store = MediaAssetStore::new(dir.path().join("media")).expect("store");

        let first = bind_unit_uploaded_bytes(
            &db,
            &store,
            &unit_uid,
            "volume1.cbz",
            b"cbz archive bytes v1".to_vec(),
        )
        .await
        .expect("upload v1");
        assert_eq!(first.source_kind, MediaAssetSourceKind::Managed);
        assert_eq!(first.asset_kind, Some(MediaAssetKind::Manga));
        let first_path = store
            .resolve_managed_path(first.media_asset_uri.as_deref().expect("uri"))
            .expect("managed path");
        assert!(first_path.is_file());

        // Replacing with v2 must prune orphaned v1 file automatically.
        let second = bind_unit_uploaded_bytes(
            &db,
            &store,
            &unit_uid,
            "volume1_v2.cbz",
            b"cbz archive bytes v2".to_vec(),
        )
        .await
        .expect("upload v2");
        let second_path = store
            .resolve_managed_path(second.media_asset_uri.as_deref().expect("uri"))
            .expect("managed path v2");
        assert!(second_path.is_file());
        assert!(!first_path.exists());
    }

    #[tokio::test]
    async fn relink_folder_matches_by_sha256_then_number_label() {
        let (db, work_uid, unit1_uid, dir) = setup_db_and_work();
        let store = MediaAssetStore::new(dir.path().join("media")).expect("store");

        let unit2_uid = db
            .write(DbPriority::High, {
                let wuid = work_uid.clone();
                let dev = db.device_id().to_string();
                move |conn| {
                    let u = upsert_unit(
                        conn,
                        &dev,
                        UpsertUnitInput {
                            uid: None,
                            work_uid: wuid,
                            unit_kind: UnitKind::Volume,
                            sort_index: 2,
                            number_label: "2".to_string(),
                            title: "第2巻".to_string(),
                            character_count: 95_000,
                            page_count: 0,
                            duration_seconds: 0,
                            cover_blob_sha256: None,
                            tracking_status: TrackingStatus::NotStarted,
                        },
                    )?;
                    Ok(u.uid)
                }
            })
            .await
            .expect("unit2");

        let folder = dir.path().join("moved_library");
        std::fs::create_dir_all(&folder).expect("mkdir");
        let file1 = folder.join("renamed_by_user_v1.epub");
        let file2 = folder.join("Haruhi v02.epub");
        std::fs::write(&file1, b"exact bytes for volume 1").expect("write 1");
        std::fs::write(&file2, b"exact bytes for volume 2").expect("write 2");

        // Pre-populate unit1 SHA-256 while clearing its URI (simulating cross-device sync!)
        let sha1 = compute_file_sha256_sync(&file1).expect("sha1").0;
        db.write(DbPriority::High, {
            let u1 = unit1_uid.clone();
            move |conn| {
                conn.execute(
                    "UPDATE units SET media_asset_uri = NULL, media_asset_sha256 = ?2 WHERE uid = ?1",
                    params![u1, sha1],
                )?;
                Ok(())
            }
        })
        .await
        .expect("seed sha");

        let res = relink_work_assets_in_folder(&db, &store, &work_uid, &folder.to_string_lossy())
            .await
            .expect("relink");

        assert_eq!(res.matched_count, 2);
        assert!(res.unmatched_unit_uids.is_empty());

        let m1 = res.matches.iter().find(|m| m.unit_uid == unit1_uid).expect("m1");
        assert_eq!(m1.matched_by, "sha256");
        assert_eq!(m1.file_name, "renamed_by_user_v1.epub");

        let m2 = res.matches.iter().find(|m| m.unit_uid == unit2_uid).expect("m2");
        assert_eq!(m2.matched_by, "number_label");
        assert_eq!(m2.file_name, "Haruhi v02.epub");
    }

    #[test]
    fn parse_single_byte_range_covers_rfc_7233_cases() {
        assert_eq!(
            parse_single_byte_range("bytes=0-99", 1000),
            Ok(ByteRangeSpec {
                start: 0,
                end_inclusive: 99
            })
        );
        assert_eq!(
            parse_single_byte_range("bytes=500-", 1000),
            Ok(ByteRangeSpec {
                start: 500,
                end_inclusive: 999
            })
        );
        assert_eq!(
            parse_single_byte_range("bytes=500-9999", 1000),
            Ok(ByteRangeSpec {
                start: 500,
                end_inclusive: 999
            })
        );
        assert_eq!(
            parse_single_byte_range("bytes=-200", 1000),
            Ok(ByteRangeSpec {
                start: 800,
                end_inclusive: 999
            })
        );
        assert_eq!(
            parse_single_byte_range("bytes=-2000", 1000),
            Ok(ByteRangeSpec {
                start: 0,
                end_inclusive: 999
            })
        );
        assert_eq!(
            parse_single_byte_range("bytes=1000-", 1000),
            Err(ByteRangeError::Unsatisfiable)
        );
        assert_eq!(
            parse_single_byte_range("bytes=200-100", 1000),
            Err(ByteRangeError::Unsatisfiable)
        );
        assert_eq!(
            parse_single_byte_range("bytes=0-10, 20-30", 1000),
            Err(ByteRangeError::Malformed)
        );
        assert_eq!(
            parse_single_byte_range("items=0-10", 1000),
            Err(ByteRangeError::Malformed)
        );
    }

    #[test]
    fn lan_redaction_strips_filesystem_paths_only() {
        assert_eq!(
            redact_local_path("/home/alice/Books/novels/Volume 1.epub"),
            "local:///Volume 1.epub"
        );
        assert_eq!(
            redact_local_path(r"C:\Users\alice\Videos\ep01.mkv"),
            "local:///ep01.mkv"
        );
        assert!(!is_local_filesystem_uri("managed://aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa.epub"));
        assert!(!is_local_filesystem_uri("https://cdn.example.com/stream.mp4"));
        assert!(is_local_filesystem_uri("/home/alice/book.epub"));
    }

    #[test]
    fn managed_uri_rejects_traversal_and_invalid_hex() {
        assert!(parse_managed_uri(
            "managed://0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef.epub"
        )
        .is_some());
        assert!(parse_managed_uri("managed://../secret.epub").is_none());
        assert!(parse_managed_uri("managed://0123.epub").is_none());
        assert!(parse_managed_uri(
            "managed://0123456789ABCDEF0123456789ABCDEF0123456789ABCDEF0123456789ABCDEF.epub"
        )
        .is_none());
    }

    #[tokio::test]
    async fn reading_bookshelf_filters_and_redacts_lan_paths() {
        let (db, ln_work_uid, ln_u1_uid, dir) = setup_db_and_work();
        let store = MediaAssetStore::new(dir.path().join("media")).expect("store");

        // Bind Volume 1 EPUB locally and add unbound sibling Volume 2
        let epub_path = dir.path().join("haruhi_vol1.epub");
        std::fs::write(&epub_path, b"PK\x03\x04haruhi").expect("write epub");
        bind_unit_local_path(&db, &store, &ln_u1_uid, &epub_path.to_string_lossy())
            .await
            .expect("bind vol1");

        let dev = db.device_id().to_string();
        db.write(DbPriority::Normal, move |conn| {
            // Unbound sibling Volume 2 on the included Light Novel
            upsert_unit(
                conn,
                &dev,
                UpsertUnitInput {
                    uid: None,
                    work_uid: ln_work_uid.clone(),
                    unit_kind: UnitKind::Volume,
                    sort_index: 2,
                    number_label: "2".to_string(),
                    title: "第2巻".to_string(),
                    character_count: 90_000,
                    page_count: 0,
                    duration_seconds: 0,
                    cover_blob_sha256: None,
                    tracking_status: TrackingStatus::NotStarted,
                },
            )?;

            // Unbound-only Reading work (must be excluded)
            let unbound_work = create_work(
                conn,
                &dev,
                CreateWorkInput {
                    title: "Unbound Novel".to_string(),
                    variant: String::new(),
                    category: MediaCategory::Reading,
                    subcategory: "Light Novel".to_string(),
                    status: WorkStatus::Active,
                    tracking_status: TrackingStatus::NotStarted,
                    language: "Japanese".to_string(),
                    description: String::new(),
                    cover_blob_sha256: None,
                    character_count_target: 0,
                    unit_count_target: 0,
                    extra_data: BTreeMap::new(),
                    tag_uids: Vec::new(),
                },
            )?;
            upsert_unit(
                conn,
                &dev,
                UpsertUnitInput {
                    uid: None,
                    work_uid: unbound_work.work.uid,
                    unit_kind: UnitKind::Volume,
                    sort_index: 1,
                    number_label: "1".to_string(),
                    title: "Vol 1".to_string(),
                    character_count: 10_000,
                    page_count: 0,
                    duration_seconds: 0,
                    cover_blob_sha256: None,
                    tracking_status: TrackingStatus::NotStarted,
                },
            )?;

            // Watching work with bound MKV (must be excluded)
            let anime_work = create_work(
                conn,
                &dev,
                CreateWorkInput {
                    title: "Some Anime".to_string(),
                    variant: String::new(),
                    category: MediaCategory::Watching,
                    subcategory: "Anime".to_string(),
                    status: WorkStatus::Active,
                    tracking_status: TrackingStatus::Ongoing,
                    language: "Japanese".to_string(),
                    description: String::new(),
                    cover_blob_sha256: None,
                    character_count_target: 0,
                    unit_count_target: 0,
                    extra_data: BTreeMap::new(),
                    tag_uids: Vec::new(),
                },
            )?;
            let anime_ep = upsert_unit(
                conn,
                &dev,
                UpsertUnitInput {
                    uid: None,
                    work_uid: anime_work.work.uid,
                    unit_kind: UnitKind::Episode,
                    sort_index: 1,
                    number_label: "1".to_string(),
                    title: "Ep 1".to_string(),
                    character_count: 0,
                    page_count: 0,
                    duration_seconds: 1440,
                    cover_blob_sha256: None,
                    tracking_status: TrackingStatus::NotStarted,
                },
            )?;
            conn.execute(
                "UPDATE units SET media_asset_uri = 'https://cdn.example.com/ep1.mkv' WHERE uid = ?1",
                params![anime_ep.uid],
            )?;

            // Reading work with ONLY an audio file bound (must be excluded)
            let audio_reading = create_work(
                conn,
                &dev,
                CreateWorkInput {
                    title: "Audiobook Reading".to_string(),
                    variant: String::new(),
                    category: MediaCategory::Reading,
                    subcategory: "Light Novel".to_string(),
                    status: WorkStatus::Active,
                    tracking_status: TrackingStatus::Ongoing,
                    language: "Japanese".to_string(),
                    description: String::new(),
                    cover_blob_sha256: None,
                    character_count_target: 0,
                    unit_count_target: 0,
                    extra_data: BTreeMap::new(),
                    tag_uids: Vec::new(),
                },
            )?;
            let audio_unit = upsert_unit(
                conn,
                &dev,
                UpsertUnitInput {
                    uid: None,
                    work_uid: audio_reading.work.uid,
                    unit_kind: UnitKind::Volume,
                    sort_index: 1,
                    number_label: "1".to_string(),
                    title: "Audio 1".to_string(),
                    character_count: 0,
                    page_count: 0,
                    duration_seconds: 3600,
                    cover_blob_sha256: None,
                    tracking_status: TrackingStatus::NotStarted,
                },
            )?;
            conn.execute(
                "UPDATE units SET media_asset_uri = '/home/alice/book.mp3' WHERE uid = ?1",
                params![audio_unit.uid],
            )?;

            // Manga work with managed CBZ (must be included as surface=manga)
            let manga_work = create_work(
                conn,
                &dev,
                CreateWorkInput {
                    title: "Yotsuba Manga".to_string(),
                    variant: String::new(),
                    category: MediaCategory::Reading,
                    subcategory: "Manga".to_string(),
                    status: WorkStatus::Active,
                    tracking_status: TrackingStatus::Ongoing,
                    language: "Japanese".to_string(),
                    description: String::new(),
                    cover_blob_sha256: None,
                    character_count_target: 0,
                    unit_count_target: 0,
                    extra_data: BTreeMap::new(),
                    tag_uids: Vec::new(),
                },
            )?;
            let manga_unit = upsert_unit(
                conn,
                &dev,
                UpsertUnitInput {
                    uid: None,
                    work_uid: manga_work.work.uid,
                    unit_kind: UnitKind::Volume,
                    sort_index: 1,
                    number_label: "1".to_string(),
                    title: "Vol 1".to_string(),
                    character_count: 0,
                    page_count: 200,
                    duration_seconds: 0,
                    cover_blob_sha256: None,
                    tracking_status: TrackingStatus::Ongoing,
                },
            )?;
            Ok(manga_unit.uid)
        })
        .await
        .expect("seed bookshelf rows");

        let manga_uid: String = db
            .read(|conn| {
                Ok(conn.query_row(
                    "SELECT uid FROM units WHERE title = 'Vol 1' AND page_count = 200",
                    [],
                    |r| r.get(0),
                )?)
            })
            .await
            .expect("find manga uid");

        bind_unit_uploaded_bytes(
            &db,
            &store,
            &manga_uid,
            "yotsuba_1.cbz",
            b"PK\x03\x04cbz".to_vec(),
        )
        .await
        .expect("upload cbz");

        let mut shelf = db.read(list_reading_bookshelf).await.expect("list bookshelf");
        assert_eq!(shelf.len(), 2);
        let titles: Vec<&str> = shelf.iter().map(|w| w.title.as_str()).collect();
        assert!(titles.contains(&"Yotsuba Manga"));
        assert!(!titles.contains(&"Unbound Novel"));
        assert!(!titles.contains(&"Some Anime"));
        assert!(!titles.contains(&"Audiobook Reading"));

        let ln = shelf
            .iter()
            .find(|w| w.units.len() == 2)
            .expect("ln with unbound sibling");
        assert_eq!(ln.bound_unit_count, 1);
        assert!(ln.units[0].is_bound);
        assert!(!ln.units[1].is_bound);
        assert_eq!(ln.units[0].surface, BookshelfSurface::Epub);

        let manga = shelf
            .iter()
            .find(|w| w.title == "Yotsuba Manga")
            .expect("manga");
        assert_eq!(manga.units[0].surface, BookshelfSurface::Manga);
        let managed_uri = manga.units[0].media_asset_uri.clone().expect("managed uri");
        assert!(managed_uri.starts_with("managed://"));

        sanitize_bookshelf_for_lan(&mut shelf);
        let ln_after = shelf.iter().find(|w| w.units.len() == 2).expect("ln");
        assert_eq!(
            ln_after.units[0].media_asset_uri.as_deref(),
            Some("local:///haruhi_vol1.epub")
        );
        let manga_after = shelf
            .iter()
            .find(|w| w.title == "Yotsuba Manga")
            .expect("manga");
        assert_eq!(
            manga_after.units[0].media_asset_uri.as_deref(),
            Some(managed_uri.as_str())
        );

        // Verify zero telemetry or integer rowid fields leak over JSON
        let json = serde_json::to_value(&shelf).expect("serialize bookshelf");
        let serialized = serde_json::to_string(&json).expect("json str");
        assert!(!serialized.contains("loggedSeconds"));
        assert!(!serialized.contains("characterCount"));
        assert!(!serialized.contains("sessionCount"));
        assert!(!serialized.contains("\"workId\""));
    }

    #[tokio::test]
    async fn bookshelf_progress_labels_are_percentage_only_for_novels_and_manga() {
        let (db, _default_work_uid, _default_unit_uid, _dir) = setup_db_and_work();
        let dev = db.device_id().to_string();

        // Create EPUB & Manga works exercising single-volume, multi-volume, manga fallback pct,
        // unbound, unread, and finished states.
        db.write(DbPriority::High, move |conn| {
            // 1. Single-volume EPUB at chapter_index=3, 42% progress -> "42%" (no "Ch.")
            let epub_single = create_work(
                conn,
                &dev,
                CreateWorkInput {
                    title: "Single EPUB".to_string(),
                    variant: String::new(),
                    category: MediaCategory::Reading,
                    subcategory: "Light Novel".to_string(),
                    status: WorkStatus::Active,
                    tracking_status: TrackingStatus::Ongoing,
                    language: "Japanese".to_string(),
                    description: String::new(),
                    cover_blob_sha256: None,
                    character_count_target: 0,
                    unit_count_target: 0,
                    extra_data: BTreeMap::new(),
                    tag_uids: Vec::new(),
                },
            )?;
            let epub_single_u = upsert_unit(
                conn,
                &dev,
                UpsertUnitInput {
                    uid: None,
                    work_uid: epub_single.work.uid,
                    unit_kind: UnitKind::Volume,
                    sort_index: 1,
                    number_label: "1".to_string(),
                    title: "Vol 1".to_string(),
                    character_count: 100_000,
                    page_count: 0,
                    duration_seconds: 0,
                    cover_blob_sha256: None,
                    tracking_status: TrackingStatus::Ongoing,
                },
            )?;
            let epub_single_progress = serde_json::to_string(&UnitReaderProgress {
                active_surface: Some("epub".to_string()),
                percent_complete: 42.3,
                last_opened_at: Some(2_000),
                epub: Some(HoshiEpubProgress {
                    bookmark: Some(HoshiEpubBookmark {
                        chapter_index: 3,
                        progress: 0.423,
                        character_count: 42_300,
                    }),
                    ..HoshiEpubProgress::default()
                }),
                ..UnitReaderProgress::default()
            })
            .expect("json");
            conn.execute(
                "UPDATE units SET media_asset_uri = '/books/single.epub', reader_progress_json = ?2 WHERE uid = ?1",
                params![epub_single_u.uid, epub_single_progress],
            )?;

            // 2. Single-volume EPUB with non-zero chapter_index but 0% progress -> "Unread"
            let epub_unread = create_work(
                conn,
                &dev,
                CreateWorkInput {
                    title: "Unread Chapter EPUB".to_string(),
                    variant: String::new(),
                    category: MediaCategory::Reading,
                    subcategory: "Light Novel".to_string(),
                    status: WorkStatus::Active,
                    tracking_status: TrackingStatus::NotStarted,
                    language: "Japanese".to_string(),
                    description: String::new(),
                    cover_blob_sha256: None,
                    character_count_target: 0,
                    unit_count_target: 0,
                    extra_data: BTreeMap::new(),
                    tag_uids: Vec::new(),
                },
            )?;
            let epub_unread_u = upsert_unit(
                conn,
                &dev,
                UpsertUnitInput {
                    uid: None,
                    work_uid: epub_unread.work.uid,
                    unit_kind: UnitKind::Volume,
                    sort_index: 1,
                    number_label: "1".to_string(),
                    title: "Vol 1".to_string(),
                    character_count: 80_000,
                    page_count: 0,
                    duration_seconds: 0,
                    cover_blob_sha256: None,
                    tracking_status: TrackingStatus::NotStarted,
                },
            )?;
            let epub_unread_progress = serde_json::to_string(&UnitReaderProgress {
                active_surface: Some("epub".to_string()),
                percent_complete: 0.0,
                epub: Some(HoshiEpubProgress {
                    bookmark: Some(HoshiEpubBookmark {
                        chapter_index: 4,
                        progress: 0.0,
                        character_count: 0,
                    }),
                    ..HoshiEpubProgress::default()
                }),
                ..UnitReaderProgress::default()
            })
            .expect("json");
            conn.execute(
                "UPDATE units SET media_asset_uri = '/books/unread.epub', reader_progress_json = ?2 WHERE uid = ?1",
                params![epub_unread_u.uid, epub_unread_progress],
            )?;

            // 3. Multi-volume EPUB: Vol 1 Finished, Vol 2 bound @ 42%, Vol 3 unbound (with old progress)
            let epub_series = create_work(
                conn,
                &dev,
                CreateWorkInput {
                    title: "Series EPUB".to_string(),
                    variant: String::new(),
                    category: MediaCategory::Reading,
                    subcategory: "Light Novel".to_string(),
                    status: WorkStatus::Active,
                    tracking_status: TrackingStatus::Ongoing,
                    language: "Japanese".to_string(),
                    description: String::new(),
                    cover_blob_sha256: None,
                    character_count_target: 0,
                    unit_count_target: 0,
                    extra_data: BTreeMap::new(),
                    tag_uids: Vec::new(),
                },
            )?;
            let s_v1 = upsert_unit(
                conn,
                &dev,
                UpsertUnitInput {
                    uid: None,
                    work_uid: epub_series.work.uid.clone(),
                    unit_kind: UnitKind::Volume,
                    sort_index: 1,
                    number_label: "1".to_string(),
                    title: "Vol 1".to_string(),
                    character_count: 100_000,
                    page_count: 0,
                    duration_seconds: 0,
                    cover_blob_sha256: None,
                    tracking_status: TrackingStatus::Complete,
                },
            )?;
            let s_v2 = upsert_unit(
                conn,
                &dev,
                UpsertUnitInput {
                    uid: None,
                    work_uid: epub_series.work.uid.clone(),
                    unit_kind: UnitKind::Volume,
                    sort_index: 2,
                    number_label: "2".to_string(),
                    title: "Vol 2".to_string(),
                    character_count: 100_000,
                    page_count: 0,
                    duration_seconds: 0,
                    cover_blob_sha256: None,
                    tracking_status: TrackingStatus::Ongoing,
                },
            )?;
            let s_v3 = upsert_unit(
                conn,
                &dev,
                UpsertUnitInput {
                    uid: None,
                    work_uid: epub_series.work.uid,
                    unit_kind: UnitKind::Volume,
                    sort_index: 3,
                    number_label: "3".to_string(),
                    title: "Vol 3".to_string(),
                    character_count: 100_000,
                    page_count: 0,
                    duration_seconds: 0,
                    cover_blob_sha256: None,
                    tracking_status: TrackingStatus::NotStarted,
                },
            )?;
            let s_v2_progress = serde_json::to_string(&UnitReaderProgress {
                active_surface: Some("epub".to_string()),
                percent_complete: 0.0,
                last_opened_at: Some(5_000),
                epub: Some(HoshiEpubProgress {
                    bookmark: Some(HoshiEpubBookmark {
                        chapter_index: 6,
                        progress: 0.424,
                        character_count: 42_400,
                    }),
                    ..HoshiEpubProgress::default()
                }),
                ..UnitReaderProgress::default()
            })
            .expect("json");
            let s_v3_progress = serde_json::to_string(&UnitReaderProgress {
                active_surface: Some("epub".to_string()),
                percent_complete: 15.0,
                ..UnitReaderProgress::default()
            })
            .expect("json");
            conn.execute(
                "UPDATE units SET media_asset_uri = '/books/s_v1.epub' WHERE uid = ?1",
                params![s_v1.uid],
            )?;
            conn.execute(
                "UPDATE units SET media_asset_uri = '/books/s_v2.epub', reader_progress_json = ?2 WHERE uid = ?1",
                params![s_v2.uid, s_v2_progress],
            )?;
            conn.execute(
                "UPDATE units SET reader_progress_json = ?2 WHERE uid = ?1",
                params![s_v3.uid, s_v3_progress],
            )?;

            // 4. Single-volume Manga with percent_complete == 0.0 and current_page=12 / total_pages=180
            //    -> effective percentage ~6.67%, label "7%" (never "p. 12 / 180")
            let manga_single = create_work(
                conn,
                &dev,
                CreateWorkInput {
                    title: "Single Manga".to_string(),
                    variant: String::new(),
                    category: MediaCategory::Reading,
                    subcategory: "Manga".to_string(),
                    status: WorkStatus::Active,
                    tracking_status: TrackingStatus::Ongoing,
                    language: "Japanese".to_string(),
                    description: String::new(),
                    cover_blob_sha256: None,
                    character_count_target: 0,
                    unit_count_target: 0,
                    extra_data: BTreeMap::new(),
                    tag_uids: Vec::new(),
                },
            )?;
            let manga_single_u = upsert_unit(
                conn,
                &dev,
                UpsertUnitInput {
                    uid: None,
                    work_uid: manga_single.work.uid,
                    unit_kind: UnitKind::Volume,
                    sort_index: 1,
                    number_label: "1".to_string(),
                    title: "Vol 1".to_string(),
                    character_count: 0,
                    page_count: 180,
                    duration_seconds: 0,
                    cover_blob_sha256: None,
                    tracking_status: TrackingStatus::Ongoing,
                },
            )?;
            let manga_single_progress = serde_json::to_string(&UnitReaderProgress {
                active_surface: Some("manga".to_string()),
                percent_complete: 0.0,
                last_opened_at: Some(3_000),
                manga: Some(MangaReaderProgress {
                    current_page: 12,
                    total_pages: 180,
                    page_mode: None,
                    reading_direction: None,
                    zoom_mode: None,
                    first_page_single: None,
                    mokuro_visible: None,
                    mokuro_display_mode: None,
                    mokuro_font_scale: None,
                    reader_theme: None,
                    mokuro_asset_uri: None,
                }),
                ..UnitReaderProgress::default()
            })
            .expect("json");
            conn.execute(
                "UPDATE units SET media_asset_uri = '/manga/single.cbz', reader_progress_json = ?2 WHERE uid = ?1",
                params![manga_single_u.uid, manga_single_progress],
            )?;

            // 5. Multi-volume Manga: Vol 1 at p. 90/180 (percent_complete=0.0) and Vol 2 unread
            let manga_series = create_work(
                conn,
                &dev,
                CreateWorkInput {
                    title: "Series Manga".to_string(),
                    variant: String::new(),
                    category: MediaCategory::Reading,
                    subcategory: "Manga".to_string(),
                    status: WorkStatus::Active,
                    tracking_status: TrackingStatus::Ongoing,
                    language: "Japanese".to_string(),
                    description: String::new(),
                    cover_blob_sha256: None,
                    character_count_target: 0,
                    unit_count_target: 0,
                    extra_data: BTreeMap::new(),
                    tag_uids: Vec::new(),
                },
            )?;
            let m_v1 = upsert_unit(
                conn,
                &dev,
                UpsertUnitInput {
                    uid: None,
                    work_uid: manga_series.work.uid.clone(),
                    unit_kind: UnitKind::Volume,
                    sort_index: 1,
                    number_label: "1".to_string(),
                    title: "Vol 1".to_string(),
                    character_count: 0,
                    page_count: 180,
                    duration_seconds: 0,
                    cover_blob_sha256: None,
                    tracking_status: TrackingStatus::Ongoing,
                },
            )?;
            let m_v2 = upsert_unit(
                conn,
                &dev,
                UpsertUnitInput {
                    uid: None,
                    work_uid: manga_series.work.uid,
                    unit_kind: UnitKind::Volume,
                    sort_index: 2,
                    number_label: "2".to_string(),
                    title: "Vol 2".to_string(),
                    character_count: 0,
                    page_count: 200,
                    duration_seconds: 0,
                    cover_blob_sha256: None,
                    tracking_status: TrackingStatus::NotStarted,
                },
            )?;
            let m_v1_progress = serde_json::to_string(&UnitReaderProgress {
                active_surface: Some("manga".to_string()),
                percent_complete: 0.0,
                last_opened_at: Some(4_000),
                manga: Some(MangaReaderProgress {
                    current_page: 90,
                    total_pages: 180,
                    page_mode: None,
                    reading_direction: None,
                    zoom_mode: None,
                    first_page_single: None,
                    mokuro_visible: None,
                    mokuro_display_mode: None,
                    mokuro_font_scale: None,
                    reader_theme: None,
                    mokuro_asset_uri: None,
                }),
                ..UnitReaderProgress::default()
            })
            .expect("json");
            let m_v2_progress = serde_json::to_string(&UnitReaderProgress {
                active_surface: Some("manga".to_string()),
                percent_complete: 0.0,
                manga: Some(MangaReaderProgress {
                    current_page: 0,
                    total_pages: 200,
                    page_mode: None,
                    reading_direction: None,
                    zoom_mode: None,
                    first_page_single: None,
                    mokuro_visible: None,
                    mokuro_display_mode: None,
                    mokuro_font_scale: None,
                    reader_theme: None,
                    mokuro_asset_uri: None,
                }),
                ..UnitReaderProgress::default()
            })
            .expect("json");
            conn.execute(
                "UPDATE units SET media_asset_uri = '/manga/m_v1.cbz', reader_progress_json = ?2 WHERE uid = ?1",
                params![m_v1.uid, m_v1_progress],
            )?;
            conn.execute(
                "UPDATE units SET media_asset_uri = '/manga/m_v2.cbz', reader_progress_json = ?2 WHERE uid = ?1",
                params![m_v2.uid, m_v2_progress],
            )?;

            Ok(())
        })
        .await
        .expect("seed bookshelf progress works");

        let shelf = db.read(list_reading_bookshelf).await.expect("list bookshelf");

        // No progress_label or bookmark_summary may ever contain chapter ("Ch.") or page ("p.") markers.
        for work in &shelf {
            assert!(
                !work.bookmark_summary.contains("Ch.") && !work.bookmark_summary.contains("p."),
                "unexpected bookmark_summary for {}: {}",
                work.title,
                work.bookmark_summary
            );
            for u in &work.units {
                assert!(
                    !u.progress_label.contains("Ch.") && !u.progress_label.contains("p."),
                    "unexpected progress_label for {} / {}: {}",
                    work.title,
                    u.title,
                    u.progress_label
                );
            }
        }

        let single_epub = shelf
            .iter()
            .find(|w| w.title == "Single EPUB")
            .expect("Single EPUB");
        assert_eq!(single_epub.units[0].progress_label, "42%");
        assert_eq!(single_epub.bookmark_summary, "42%");

        let unread_epub = shelf
            .iter()
            .find(|w| w.title == "Unread Chapter EPUB")
            .expect("Unread Chapter EPUB");
        assert_eq!(unread_epub.units[0].progress_label, "Unread");
        assert_eq!(unread_epub.bookmark_summary, "Unread");

        let series_epub = shelf
            .iter()
            .find(|w| w.title == "Series EPUB")
            .expect("Series EPUB");
        assert_eq!(series_epub.units[0].progress_label, "Finished");
        assert_eq!(series_epub.units[1].progress_label, "42%");
        assert!((series_epub.units[1].percent_complete - 42.4).abs() < 1e-6);
        assert_eq!(series_epub.units[2].progress_label, "No file");
        assert_eq!(series_epub.bookmark_summary, "Vol. 2 · 42%");

        let single_manga = shelf
            .iter()
            .find(|w| w.title == "Single Manga")
            .expect("Single Manga");
        let expected_single_manga_pct = (12.0_f64 / 180.0_f64) * 100.0;
        assert!((single_manga.units[0].percent_complete - expected_single_manga_pct).abs() < 1e-6);
        assert_eq!(single_manga.units[0].progress_label, "7%");
        assert_eq!(single_manga.bookmark_summary, "7%");

        let series_manga = shelf
            .iter()
            .find(|w| w.title == "Series Manga")
            .expect("Series Manga");
        assert!((series_manga.units[0].percent_complete - 50.0).abs() < 1e-6);
        assert_eq!(series_manga.units[0].progress_label, "50%");
        assert_eq!(series_manga.units[1].progress_label, "Unread");
        assert_eq!(series_manga.bookmark_summary, "Vol. 1 · 50%");
    }

    #[tokio::test]
    async fn list_reading_bookshelf_includes_synced_digital_books_and_excludes_physical_books() {
        let (db, _default_work_uid, _default_unit_uid, _dir) = setup_db_and_work();
        let dev = db.device_id().to_string();
        let synced_sha = "a".repeat(64);
        let synced_sha_clone = synced_sha.clone();

        let (synced_series_v2_uid, mixed_bound_v1_uid) = db
            .write(DbPriority::High, move |conn| {
                // 1. Synced digital single-volume EPUB (local URI stripped on sync, SHA-256 + 42% EPUB progress present)
                let synced_epub = create_work(
                    conn,
                    &dev,
                    CreateWorkInput {
                        title: "Synced Digital EPUB".to_string(),
                        variant: String::new(),
                        category: MediaCategory::Reading,
                        subcategory: "Light Novel".to_string(),
                        status: WorkStatus::Active,
                        tracking_status: TrackingStatus::Ongoing,
                        language: "Japanese".to_string(),
                        description: String::new(),
                        cover_blob_sha256: None,
                        character_count_target: 0,
                        unit_count_target: 0,
                        extra_data: BTreeMap::new(),
                        tag_uids: Vec::new(),
                    },
                )?;
                let synced_epub_u = upsert_unit(
                    conn,
                    &dev,
                    UpsertUnitInput {
                        uid: None,
                        work_uid: synced_epub.work.uid,
                        unit_kind: UnitKind::Volume,
                        sort_index: 1,
                        number_label: "1".to_string(),
                        title: "Vol 1".to_string(),
                        character_count: 100_000,
                        page_count: 0,
                        duration_seconds: 0,
                        cover_blob_sha256: None,
                        tracking_status: TrackingStatus::Ongoing,
                    },
                )?;
                let synced_epub_progress = serde_json::to_string(&UnitReaderProgress {
                    active_surface: Some("epub".to_string()),
                    percent_complete: 42.0,
                    last_opened_at: Some(9_000),
                    epub: Some(HoshiEpubProgress {
                        bookmark: Some(HoshiEpubBookmark {
                            chapter_index: 5,
                            progress: 0.42,
                            character_count: 42_000,
                        }),
                        ..HoshiEpubProgress::default()
                    }),
                    ..UnitReaderProgress::default()
                })
                .expect("json");
                conn.execute(
                    "UPDATE units SET media_asset_uri = NULL, media_asset_sha256 = ?2, reader_progress_json = ?3 WHERE uid = ?1",
                    params![synced_epub_u.uid, synced_sha_clone, synced_epub_progress],
                )?;

                // 2. Manually tracked physical book (no URI, no SHA-256, empty {} progress -> MUST stay excluded)
                let physical_book = create_work(
                    conn,
                    &dev,
                    CreateWorkInput {
                        title: "Physical Paper Novel".to_string(),
                        variant: String::new(),
                        category: MediaCategory::Reading,
                        subcategory: "Novel".to_string(),
                        status: WorkStatus::Active,
                        tracking_status: TrackingStatus::Ongoing,
                        language: "Japanese".to_string(),
                        description: String::new(),
                        cover_blob_sha256: None,
                        character_count_target: 0,
                        unit_count_target: 0,
                        extra_data: BTreeMap::new(),
                        tag_uids: Vec::new(),
                    },
                )?;
                upsert_unit(
                    conn,
                    &dev,
                    UpsertUnitInput {
                        uid: None,
                        work_uid: physical_book.work.uid,
                        unit_kind: UnitKind::Volume,
                        sort_index: 1,
                        number_label: "1".to_string(),
                        title: "Vol 1".to_string(),
                        character_count: 90_000,
                        page_count: 250,
                        duration_seconds: 0,
                        cover_blob_sha256: None,
                        tracking_status: TrackingStatus::Ongoing,
                    },
                )?;

                // 3. Multi-volume synced digital series: Vol 1 unread with SHA-256, Vol 2 at 42% (no local files yet)
                let synced_series = create_work(
                    conn,
                    &dev,
                    CreateWorkInput {
                        title: "Synced Digital Series".to_string(),
                        variant: String::new(),
                        category: MediaCategory::Reading,
                        subcategory: "Light Novel".to_string(),
                        status: WorkStatus::Active,
                        tracking_status: TrackingStatus::Ongoing,
                        language: "Japanese".to_string(),
                        description: String::new(),
                        cover_blob_sha256: None,
                        character_count_target: 0,
                        unit_count_target: 0,
                        extra_data: BTreeMap::new(),
                        tag_uids: Vec::new(),
                    },
                )?;
                let ss_v1 = upsert_unit(
                    conn,
                    &dev,
                    UpsertUnitInput {
                        uid: None,
                        work_uid: synced_series.work.uid.clone(),
                        unit_kind: UnitKind::Volume,
                        sort_index: 1,
                        number_label: "1".to_string(),
                        title: "Vol 1".to_string(),
                        character_count: 100_000,
                        page_count: 0,
                        duration_seconds: 0,
                        cover_blob_sha256: None,
                        tracking_status: TrackingStatus::NotStarted,
                    },
                )?;
                let ss_v2 = upsert_unit(
                    conn,
                    &dev,
                    UpsertUnitInput {
                        uid: None,
                        work_uid: synced_series.work.uid,
                        unit_kind: UnitKind::Volume,
                        sort_index: 2,
                        number_label: "2".to_string(),
                        title: "Vol 2".to_string(),
                        character_count: 100_000,
                        page_count: 0,
                        duration_seconds: 0,
                        cover_blob_sha256: None,
                        tracking_status: TrackingStatus::Ongoing,
                    },
                )?;
                let ss_v2_progress = serde_json::to_string(&UnitReaderProgress {
                    active_surface: Some("epub".to_string()),
                    percent_complete: 42.0,
                    last_opened_at: Some(7_000),
                    epub: Some(HoshiEpubProgress {
                        bookmark: Some(HoshiEpubBookmark {
                            chapter_index: 4,
                            progress: 0.42,
                            character_count: 42_000,
                        }),
                        ..HoshiEpubProgress::default()
                    }),
                    ..UnitReaderProgress::default()
                })
                .expect("json");
                conn.execute(
                    "UPDATE units SET media_asset_sha256 = ?2 WHERE uid = ?1",
                    params![ss_v1.uid, "b".repeat(64)],
                )?;
                conn.execute(
                    "UPDATE units SET media_asset_sha256 = ?2, reader_progress_json = ?3 WHERE uid = ?1",
                    params![ss_v2.uid, "c".repeat(64), ss_v2_progress],
                )?;

                // 4. Mixed series: Vol 1 locally bound (10%), Vol 2 synced-unbound (50%, newer timestamp)
                //    resume_unit must still prefer the bound unit first.
                let mixed_series = create_work(
                    conn,
                    &dev,
                    CreateWorkInput {
                        title: "Mixed Bound And Synced".to_string(),
                        variant: String::new(),
                        category: MediaCategory::Reading,
                        subcategory: "Light Novel".to_string(),
                        status: WorkStatus::Active,
                        tracking_status: TrackingStatus::Ongoing,
                        language: "Japanese".to_string(),
                        description: String::new(),
                        cover_blob_sha256: None,
                        character_count_target: 0,
                        unit_count_target: 0,
                        extra_data: BTreeMap::new(),
                        tag_uids: Vec::new(),
                    },
                )?;
                let m_v1 = upsert_unit(
                    conn,
                    &dev,
                    UpsertUnitInput {
                        uid: None,
                        work_uid: mixed_series.work.uid.clone(),
                        unit_kind: UnitKind::Volume,
                        sort_index: 1,
                        number_label: "1".to_string(),
                        title: "Vol 1".to_string(),
                        character_count: 100_000,
                        page_count: 0,
                        duration_seconds: 0,
                        cover_blob_sha256: None,
                        tracking_status: TrackingStatus::Ongoing,
                    },
                )?;
                let m_v2 = upsert_unit(
                    conn,
                    &dev,
                    UpsertUnitInput {
                        uid: None,
                        work_uid: mixed_series.work.uid,
                        unit_kind: UnitKind::Volume,
                        sort_index: 2,
                        number_label: "2".to_string(),
                        title: "Vol 2".to_string(),
                        character_count: 100_000,
                        page_count: 0,
                        duration_seconds: 0,
                        cover_blob_sha256: None,
                        tracking_status: TrackingStatus::Ongoing,
                    },
                )?;
                let m_v1_progress = serde_json::to_string(&UnitReaderProgress {
                    active_surface: Some("epub".to_string()),
                    percent_complete: 10.0,
                    last_opened_at: Some(2_000),
                    epub: Some(HoshiEpubProgress::default()),
                    ..UnitReaderProgress::default()
                })
                .expect("json");
                let m_v2_progress = serde_json::to_string(&UnitReaderProgress {
                    active_surface: Some("epub".to_string()),
                    percent_complete: 50.0,
                    last_opened_at: Some(8_000),
                    epub: Some(HoshiEpubProgress::default()),
                    ..UnitReaderProgress::default()
                })
                .expect("json");
                conn.execute(
                    "UPDATE units SET media_asset_uri = '/books/mixed_v1.epub', reader_progress_json = ?2 WHERE uid = ?1",
                    params![m_v1.uid, m_v1_progress],
                )?;
                conn.execute(
                    "UPDATE units SET media_asset_uri = NULL, media_asset_sha256 = ?2, reader_progress_json = ?3 WHERE uid = ?1",
                    params![m_v2.uid, "d".repeat(64), m_v2_progress],
                )?;

                Ok((ss_v2.uid, m_v1.uid))
            })
            .await
            .expect("seed synced digital and physical books");

        let shelf = db.read(list_reading_bookshelf).await.expect("list bookshelf");
        let titles: Vec<&str> = shelf.iter().map(|w| w.title.as_str()).collect();
        assert!(titles.contains(&"Synced Digital EPUB"));
        assert!(titles.contains(&"Synced Digital Series"));
        assert!(titles.contains(&"Mixed Bound And Synced"));
        assert!(!titles.contains(&"Physical Paper Novel"));

        let synced = shelf
            .iter()
            .find(|w| w.title == "Synced Digital EPUB")
            .expect("Synced Digital EPUB");
        assert_eq!(synced.bound_unit_count, 0);
        assert_eq!(synced.last_read_at, 9_000);
        assert!((synced.overall_percent_complete - 42.0).abs() < 1e-6);
        assert_eq!(synced.bookmark_summary, "42%");
        assert!(!synced.units[0].is_bound);
        assert_eq!(synced.units[0].media_asset_uri, None);
        assert_eq!(
            synced.units[0].media_asset_sha256.as_deref(),
            Some(synced_sha.as_str())
        );
        assert_eq!(synced.units[0].asset_badge.as_deref(), Some("Bind file"));
        assert_eq!(synced.units[0].progress_label, "42%");

        let synced_series = shelf
            .iter()
            .find(|w| w.title == "Synced Digital Series")
            .expect("Synced Digital Series");
        assert_eq!(synced_series.bound_unit_count, 0);
        assert_eq!(synced_series.resume_unit_uid, synced_series_v2_uid);
        assert_eq!(synced_series.bookmark_summary, "Vol. 2 · 42%");
        assert!((synced_series.overall_percent_complete - 21.0).abs() < 1e-6);
        assert_eq!(
            synced_series.units[0].asset_badge.as_deref(),
            Some("Bind file")
        );
        assert_eq!(synced_series.units[0].progress_label, "No file");
        assert_eq!(
            synced_series.units[1].asset_badge.as_deref(),
            Some("Bind file")
        );
        assert_eq!(synced_series.units[1].progress_label, "42%");

        let mixed = shelf
            .iter()
            .find(|w| w.title == "Mixed Bound And Synced")
            .expect("Mixed Bound And Synced");
        assert_eq!(mixed.bound_unit_count, 1);
        assert_eq!(mixed.resume_unit_uid, mixed_bound_v1_uid);
        assert!(mixed.units[0].is_bound);
        assert!(!mixed.units[1].is_bound);
        assert_eq!(mixed.units[1].asset_badge.as_deref(), Some("Bind file"));
        assert_eq!(mixed.units[1].progress_label, "50%");
    }
}

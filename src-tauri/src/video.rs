use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command as StdCommand;
use std::time::Duration;

use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use url::Url;
use uuid::Uuid;

use crate::db::error::DbError;
use crate::db::library::{create_work, get_work_detail, unit_from_row, upsert_unit};
use crate::db::models::{
    CreateWorkInput, MediaCategory, TrackingStatus, Unit, UnitKind, UpsertUnitInput, WorkStatus,
};
use crate::db::priority_writer::{DbHandle, DbPriority};
use crate::media_assets::{
    bind_unit_local_path, bind_unit_stream_url, infer_asset_kind_and_mime,
    is_local_filesystem_uri, parse_managed_uri, parse_unit_progress, redact_local_path,
    MediaAssetSourceKind, MediaAssetStore, MediaPlaybackProgress, UnitReaderProgress,
    MANAGED_URI_PREFIX,
};

const MAX_SUBTITLE_BYTES: usize = 20 * 1024 * 1024; // 20 MiB cap for subtitle files
const YTDLP_INSPECT_TIMEOUT_SECS: u64 = 45;
const YTDLP_DOWNLOAD_TIMEOUT_SECS: u64 = 900;

async fn run_ytdlp(args: Vec<String>, timeout_secs: u64) -> Result<std::process::Output, DbError> {
    let join = tokio::time::timeout(
        Duration::from_secs(timeout_secs),
        tokio::task::spawn_blocking(move || StdCommand::new("yt-dlp").args(args).output()),
    )
    .await
    .map_err(|_| DbError::Validation("yt-dlp timed out".into()))?
    .map_err(|e| DbError::Validation(format!("yt-dlp task failed: {e}")))?;

    join.map_err(|e| {
        DbError::Validation(format!(
            "Failed to launch yt-dlp (is it installed on PATH?): {e}"
        ))
    })
}

// =========================================================================
// Public DTOs
// =========================================================================

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SubtitleCue {
    pub index: usize,
    pub start_seconds: f64,
    pub end_seconds: f64,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VideoSubtitleTrack {
    pub unit_uid: String,
    pub subtitle_asset_uri: Option<String>,
    pub file_name: Option<String>,
    pub format: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    pub cues: Vec<SubtitleCue>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WatchShelfUnit {
    pub uid: String,
    pub work_uid: String,
    pub number_label: String,
    pub title: String,
    pub sort_index: i64,
    pub duration_seconds: f64,
    pub position_seconds: f64,
    pub percent_complete: f64,
    pub last_opened_at: Option<i64>,
    pub has_subtitles: bool,
    pub subtitle_file_name: Option<String>,
    pub media_asset_uri: Option<String>,
    pub source_kind: MediaAssetSourceKind,
    pub is_youtube_stream: bool,
    #[serde(default)]
    pub is_media_server_stream: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WatchShelfWork {
    pub uid: String,
    pub title: String,
    pub variant: String,
    pub subcategory: String,
    pub description: String,
    pub cover_blob_sha256: Option<String>,
    pub updated_at: i64,
    pub episode_count: usize,
    pub subtitled_count: usize,
    pub resume_unit_uid: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media_server_uid: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media_server_kind: Option<String>,
    pub units: Vec<WatchShelfUnit>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct YtdlpStatus {
    pub available: bool,
    pub version: Option<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct YoutubeInspectResult {
    pub video_id: String,
    pub title: String,
    pub channel: String,
    pub duration_seconds: f64,
    pub thumbnail_url: Option<String>,
    pub webpage_url: String,
    pub manual_ja_subs: bool,
    pub auto_ja_subs: bool,
    pub available_ja_langs: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct YoutubeImportRequest {
    pub url: String,
    /// `"stream"` (fast stream via yt-dlp URL resolution) or `"download"` (local MP4 in managed store)
    pub mode: String,
    #[serde(default)]
    pub work_uid: Option<String>,
    #[serde(default)]
    pub work_title: Option<String>,
    #[serde(default)]
    pub subcategory: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct YoutubeImportResult {
    pub work_uid: String,
    pub unit_uid: String,
    pub title: String,
    pub mode: String,
    pub subtitle_count: usize,
    pub media_asset_uri: String,
    pub subtitle_asset_uri: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalVideoImportRequest {
    pub video_path: String,
    #[serde(default)]
    pub subtitle_path: Option<String>,
    #[serde(default)]
    pub work_uid: Option<String>,
    #[serde(default)]
    pub work_title: Option<String>,
    #[serde(default)]
    pub number_label: Option<String>,
    #[serde(default)]
    pub unit_title: Option<String>,
    #[serde(default)]
    pub subcategory: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolvedVideoStream {
    pub unit_uid: String,
    pub stream_url: String,
    pub is_external: bool,
}

// =========================================================================
// URL & Subtitle Helpers
// =========================================================================

pub fn validate_video_url(raw: &str) -> Result<String, DbError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(DbError::Validation("Video URL cannot be empty".into()));
    }
    if trimmed.starts_with('-') {
        return Err(DbError::Validation("Invalid video URL".into()));
    }
    let parsed = Url::parse(trimmed)
        .map_err(|e| DbError::Validation(format!("Invalid video URL: {e}")))?;
    if parsed.scheme() != "https" && parsed.scheme() != "http" {
        return Err(DbError::Validation(
            "Video URL must use http:// or https://".into(),
        ));
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(DbError::Validation(
            "Video URL must not contain embedded credentials".into(),
        ));
    }
    if parsed.host_str().is_none() {
        return Err(DbError::Validation("Video URL must include a host".into()));
    }
    Ok(parsed.to_string())
}

pub fn is_youtube_url(uri: &str) -> bool {
    if let Ok(u) = Url::parse(uri.trim()) {
        if let Some(host) = u.host_str() {
            let h = host.to_ascii_lowercase();
            return h == "youtube.com"
                || h.ends_with(".youtube.com")
                || h == "youtu.be"
                || h == "music.youtube.com";
        }
    }
    false
}

fn normalize_subtitle_ext(file_name: &str) -> Option<&'static str> {
    let ext = Path::new(file_name)
        .extension()
        .and_then(|e| e.to_str())?
        .to_ascii_lowercase();
    match ext.as_str() {
        "srt" => Some("srt"),
        "vtt" => Some("vtt"),
        "ass" => Some("ass"),
        "ssa" => Some("ssa"),
        _ => None,
    }
}

fn parse_hms_timestamp(raw: &str) -> Option<f64> {
    let clean = raw
        .split_whitespace()
        .next()?
        .replace(',', ".");
    let parts: Vec<&str> = clean.split(':').collect();
    match parts.as_slice() {
        [h, m, s] => {
            let hh: f64 = h.parse().ok()?;
            let mm: f64 = m.parse().ok()?;
            let ss: f64 = s.parse().ok()?;
            Some(hh * 3600.0 + mm * 60.0 + ss)
        }
        [m, s] => {
            let mm: f64 = m.parse().ok()?;
            let ss: f64 = s.parse().ok()?;
            Some(mm * 60.0 + ss)
        }
        _ => None,
    }
}

fn strip_html_and_vtt_tags(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut in_tag = false;
    for ch in raw.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out.replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
}

fn strip_ass_override_tags(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut in_brace = false;
    for ch in raw.chars() {
        match ch {
            '{' => in_brace = true,
            '}' => in_brace = false,
            _ if !in_brace => out.push(ch),
            _ => {}
        }
    }
    out.replace("\\N", " ")
        .replace("\\n", " ")
        .replace("\\h", " ")
}

fn collapse_whitespace(raw: &str) -> String {
    raw.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Deduplicates YouTube's rolling 2-line auto-caption overlaps where cue N+1
/// repeats the trailing line/phrase of cue N.
fn deduplicate_rolling_cues(raw_cues: Vec<SubtitleCue>) -> Vec<SubtitleCue> {
    let mut out: Vec<SubtitleCue> = Vec::with_capacity(raw_cues.len());
    for mut cue in raw_cues {
        let text = cue.text.trim().to_string();
        if text.is_empty() {
            continue;
        }
        if let Some(prev) = out.last_mut() {
            // Exact duplicate of previous cue (common in YouTube VTT)
            if prev.text == text {
                if cue.end_seconds > prev.end_seconds {
                    prev.end_seconds = cue.end_seconds;
                }
                continue;
            }
            // Rolling overlap: current cue starts with the entire previous cue text
            if let Some(stripped) = text.strip_prefix(&prev.text) {
                let remainder = stripped.trim();
                if remainder.is_empty() {
                    if cue.end_seconds > prev.end_seconds {
                        prev.end_seconds = cue.end_seconds;
                    }
                    continue;
                }
                // Very short rolling step (<0.15s) -> extend previous cue instead of spawning micro-cue
                if (cue.start_seconds - prev.start_seconds).abs() < 0.15 {
                    prev.text = text;
                    if cue.end_seconds > prev.end_seconds {
                        prev.end_seconds = cue.end_seconds;
                    }
                    continue;
                }
                cue.text = remainder.to_string();
            } else {
                cue.text = text;
            }
        } else {
            cue.text = text;
        }
        cue.index = out.len();
        out.push(cue);
    }
    out
}

pub fn parse_subtitle_content(raw: &str, format_hint: &str) -> Vec<SubtitleCue> {
    let normalized = raw.trim_start_matches('\u{feff}').replace("\r\n", "\n");
    let fmt = format_hint.trim().to_ascii_lowercase();

    if fmt == "ass" || fmt == "ssa" || normalized.contains("[Events]") {
        let mut cues = Vec::new();
        for line in normalized.lines() {
            let trimmed = line.trim();
            if let Some(rest) = trimmed.strip_prefix("Dialogue:") {
                let parts: Vec<&str> = rest.splitn(10, ',').collect();
                if parts.len() < 10 {
                    continue;
                }
                let Some(start) = parse_hms_timestamp(parts[1]) else {
                    continue;
                };
                let Some(end) = parse_hms_timestamp(parts[2]) else {
                    continue;
                };
                let text = collapse_whitespace(&strip_ass_override_tags(parts[9]));
                if !text.is_empty() && end >= start {
                    cues.push(SubtitleCue {
                        index: cues.len(),
                        start_seconds: start,
                        end_seconds: end,
                        text,
                    });
                }
            }
        }
        cues.sort_by(|a, b| {
            a.start_seconds
                .partial_cmp(&b.start_seconds)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        return deduplicate_rolling_cues(cues);
    }

    // SRT / WebVTT block parser
    let mut cues = Vec::new();
    for block in normalized.split("\n\n") {
        let lines: Vec<&str> = block
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .collect();
        if lines.is_empty() {
            continue;
        }
        if lines[0].starts_with("WEBVTT")
            || lines[0].starts_with("NOTE")
            || lines[0].starts_with("STYLE")
            || lines[0].starts_with("REGION")
        {
            continue;
        }
        let Some(time_idx) = lines.iter().position(|l| l.contains("-->")) else {
            continue;
        };
        let Some((start_raw, end_raw)) = lines[time_idx].split_once("-->") else {
            continue;
        };
        let Some(start) = parse_hms_timestamp(start_raw) else {
            continue;
        };
        let Some(end) = parse_hms_timestamp(end_raw) else {
            continue;
        };
        let body = lines[(time_idx + 1)..]
            .iter()
            .map(|l| strip_html_and_vtt_tags(l))
            .collect::<Vec<_>>()
            .join(" ");
        let text = collapse_whitespace(&body);
        if !text.is_empty() && end >= start {
            cues.push(SubtitleCue {
                index: cues.len(),
                start_seconds: start,
                end_seconds: end,
                text,
            });
        }
    }
    deduplicate_rolling_cues(cues)
}

fn store_managed_subtitle_bytes(
    media_store: &MediaAssetStore,
    file_name: &str,
    bytes: &[u8],
) -> Result<(String, &'static str), DbError> {
    if bytes.is_empty() {
        return Err(DbError::Validation(
            "Subtitle file cannot be empty".to_string(),
        ));
    }
    if bytes.len() > MAX_SUBTITLE_BYTES {
        return Err(DbError::Validation(format!(
            "Subtitle file exceeds {} MiB limit",
            MAX_SUBTITLE_BYTES / (1024 * 1024)
        )));
    }
    let ext = normalize_subtitle_ext(file_name).ok_or_else(|| {
        DbError::Validation(format!(
            "Unsupported subtitle format for '{}'. Expected .srt, .vtt, or .ass",
            file_name.trim()
        ))
    })?;
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let sha_hex = format!("{:x}", hasher.finalize());
    let target = media_store.dir().join(format!("{sha_hex}.{ext}"));
    if !target.exists() {
        let tmp = media_store
            .dir()
            .join(format!(".tmp-sub-{}-{}.{ext}", sha_hex, Uuid::new_v4()));
        std::fs::write(&tmp, bytes)?;
        std::fs::rename(&tmp, &target)?;
    }
    Ok((format!("{MANAGED_URI_PREFIX}{sha_hex}.{ext}"), ext))
}

fn find_sibling_subtitle_path(video_path: &Path) -> Option<PathBuf> {
    let parent = video_path.parent()?;
    let stem = video_path.file_stem()?.to_str()?;
    let candidates = [
        format!("{stem}.ja.srt"),
        format!("{stem}.ja.vtt"),
        format!("{stem}.ja.ass"),
        format!("{stem}.jp.srt"),
        format!("{stem}.jpn.srt"),
        format!("{stem}.srt"),
        format!("{stem}.vtt"),
        format!("{stem}.ass"),
    ];
    for name in candidates {
        let p = parent.join(name);
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

fn update_unit_subtitle_uri(
    conn: &Connection,
    device_id: &str,
    unit_uid: &str,
    subtitle_uri: Option<String>,
    subtitle_track_label: Option<String>,
) -> Result<(), DbError> {
    let existing_json: String = conn
        .query_row(
            "SELECT reader_progress_json FROM units WHERE uid = ?1",
            params![unit_uid],
            |r| r.get(0),
        )
        .map_err(|_| DbError::NotFound(format!("Unit '{unit_uid}' not found")))?;

    let mut progress: UnitReaderProgress = parse_unit_progress(&existing_json);
    let mut playback = progress.playback.unwrap_or(MediaPlaybackProgress {
        position_seconds: 0.0,
        duration_seconds: 0.0,
        playback_rate: 1.0,
        subtitle_track: None,
        audio_track: None,
        subtitle_offset_seconds: None,
        subtitle_asset_uri: None,
    });
    playback.subtitle_asset_uri = subtitle_uri;
    if let Some(label) = subtitle_track_label {
        playback.subtitle_track = Some(label);
    }
    progress.playback = Some(playback);
    if progress.active_surface.is_none() {
        progress.active_surface = Some("video".to_string());
    }
    let now = chrono::Utc::now().timestamp_millis();
    progress.updated_at = now;
    let serialized = serde_json::to_string(&progress)
        .map_err(|e| DbError::Validation(format!("Failed to serialize progress: {e}")))?;

    conn.execute(
        "UPDATE units
         SET reader_progress_json = ?1,
             updated_at = ?2,
             updated_by_device_id = ?3
         WHERE uid = ?4",
        params![serialized, now, device_id, unit_uid],
    )?;
    Ok(())
}

// =========================================================================
// Watch Shelf Query (Stat-Free)
// =========================================================================

pub fn list_watch_shelf(
    conn: &Connection,
    redact_lan: bool,
) -> Result<Vec<WatchShelfWork>, DbError> {
    struct RawRow {
        work_uid: String,
        work_title: String,
        work_variant: String,
        subcategory: String,
        description: String,
        work_cover_blob_sha256: Option<String>,
        work_updated_at: i64,
        work_extra_data_json: String,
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
            w.updated_at AS work_updated_at,
            w.extra_data_json AS work_extra_data_json,
            u.id, u.uid, u.work_id, u.work_uid, u.unit_kind, u.sort_index,
            u.number_label, u.title, u.character_count, u.page_count,
            u.duration_seconds, u.cover_blob_sha256, u.tracking_status,
            u.media_asset_uri, u.media_asset_sha256, u.reader_progress_json,
            u.created_at, u.updated_at, u.updated_by_device_id
         FROM works w
         INNER JOIN units u ON u.work_id = w.id
         WHERE w.status = 'Active'
           AND w.category = ?1
           AND u.media_asset_uri IS NOT NULL
           AND TRIM(u.media_asset_uri) != ''
         ORDER BY w.updated_at DESC, w.id DESC, u.sort_index ASC, u.id ASC",
    )?;

    let raw_rows = stmt
        .query_map(params![MediaCategory::Watching.as_str()], |row| {
            let unit = unit_from_row(row)?;
            Ok(RawRow {
                work_uid: row.get("work_uid")?,
                work_title: row.get("work_title")?,
                work_variant: row.get("work_variant")?,
                subcategory: row.get("subcategory")?,
                description: row.get("description")?,
                work_cover_blob_sha256: row.get("work_cover_blob_sha256")?,
                work_updated_at: row.get("work_updated_at")?,
                work_extra_data_json: row.get("work_extra_data_json")?,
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
        updated_at: i64,
        media_server_uid: Option<String>,
        media_server_kind: Option<String>,
        units: Vec<WatchShelfUnit>,
    }

    let mut order: Vec<String> = Vec::new();
    let mut grouped: HashMap<String, WorkAcc> = HashMap::new();

    for raw in raw_rows {
        let uri_raw = raw.unit.media_asset_uri.unwrap_or_default();
        let trimmed = uri_raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let is_ms = crate::media_server::is_media_server_uri(trimmed);
        let source_kind = if trimmed.starts_with(MANAGED_URI_PREFIX) {
            MediaAssetSourceKind::Managed
        } else if is_ms || trimmed.starts_with("http://") || trimmed.starts_with("https://") {
            MediaAssetSourceKind::RemoteStream
        } else {
            MediaAssetSourceKind::LocalPath
        };
        let is_yt = source_kind == MediaAssetSourceKind::RemoteStream && is_youtube_url(trimmed);
        let display_uri = if redact_lan && is_local_filesystem_uri(trimmed) {
            Some(redact_local_path(trimmed))
        } else {
            Some(trimmed.to_string())
        };

        let progress = parse_unit_progress(&raw.unit.reader_progress_json);
        let playback = progress.playback.as_ref();
        let position_seconds = playback.map(|p| p.position_seconds).unwrap_or(0.0);
        let duration_seconds = playback
            .map(|p| p.duration_seconds)
            .filter(|d| *d > 0.0)
            .or_else(|| (raw.unit.duration_seconds > 0).then_some(raw.unit.duration_seconds as f64))
            .unwrap_or(0.0);

        let sub_uri = playback
            .and_then(|p| p.subtitle_asset_uri.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let has_subtitles = sub_uri.is_some();
        let subtitle_file_name = playback
            .and_then(|p| p.subtitle_track.clone())
            .or_else(|| {
                sub_uri.and_then(|u| {
                    Path::new(u)
                        .file_name()
                        .and_then(|n| n.to_str())
                        .map(ToString::to_string)
                })
            });

        let shelf_unit = WatchShelfUnit {
            uid: raw.unit.uid,
            work_uid: raw.work_uid.clone(),
            number_label: raw.unit.number_label,
            title: raw.unit.title,
            sort_index: raw.unit.sort_index,
            duration_seconds,
            position_seconds,
            percent_complete: progress.percent_complete,
            last_opened_at: progress.last_opened_at,
            has_subtitles,
            subtitle_file_name,
            media_asset_uri: display_uri,
            source_kind,
            is_youtube_stream: is_yt,
            is_media_server_stream: is_ms,
        };

        let acc = grouped.entry(raw.work_uid.clone()).or_insert_with(|| {
            order.push(raw.work_uid.clone());
            let extra_map: HashMap<String, String> =
                serde_json::from_str(&raw.work_extra_data_json).unwrap_or_default();
            WorkAcc {
                uid: raw.work_uid,
                title: raw.work_title,
                variant: raw.work_variant,
                subcategory: raw.subcategory,
                description: raw.description,
                cover_blob_sha256: raw.work_cover_blob_sha256,
                updated_at: raw.work_updated_at,
                media_server_uid: extra_map.get("media_server_uid").cloned(),
                media_server_kind: extra_map.get("media_server_kind").cloned(),
                units: Vec::new(),
            }
        });
        acc.units.push(shelf_unit);
    }

    let mut result = Vec::with_capacity(order.len());
    for work_uid in order {
        if let Some(acc) = grouped.remove(&work_uid) {
            let episode_count = acc.units.len();
            let subtitled_count = acc.units.iter().filter(|u| u.has_subtitles).count();
            let resume_unit_uid = acc
                .units
                .iter()
                .max_by_key(|u| (u.last_opened_at.unwrap_or(0), if u.position_seconds > 0.0 { 1 } else { 0 }))
                .map(|u| u.uid.clone());
            result.push(WatchShelfWork {
                uid: acc.uid,
                title: acc.title,
                variant: acc.variant,
                subcategory: acc.subcategory,
                description: acc.description,
                cover_blob_sha256: acc.cover_blob_sha256,
                updated_at: acc.updated_at,
                episode_count,
                subtitled_count,
                resume_unit_uid,
                media_server_uid: acc.media_server_uid,
                media_server_kind: acc.media_server_kind,
                units: acc.units,
            });
        }
    }
    Ok(result)
}

// =========================================================================
// Subtitle Loading & Attachment
// =========================================================================

pub fn get_unit_subtitles(
    conn: &Connection,
    media_store: &MediaAssetStore,
    unit_uid: &str,
    redact_lan: bool,
) -> Result<VideoSubtitleTrack, DbError> {
    let (media_uri, progress_json): (Option<String>, String) = conn
        .query_row(
            "SELECT media_asset_uri, reader_progress_json FROM units WHERE uid = ?1",
            params![unit_uid],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .map_err(|_| DbError::NotFound(format!("Unit '{unit_uid}' not found")))?;

    let progress = parse_unit_progress(&progress_json);
    let playback = progress.playback.as_ref();
    let explicit_sub_uri = playback
        .and_then(|p| p.subtitle_asset_uri.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let resolved_path: Option<(PathBuf, String, String)> = if let Some(uri) = explicit_sub_uri {
        if uri.starts_with(MANAGED_URI_PREFIX) {
            let path = media_store.resolve_managed_path(uri)?;
            let ext = parse_managed_uri(uri)
                .map(|(_, e)| e)
                .unwrap_or_else(|| "srt".to_string());
            let name = playback
                .and_then(|p| p.subtitle_track.clone())
                .unwrap_or_else(|| format!("subtitles.{ext}"));
            Some((path, name, ext))
        } else {
            let p = PathBuf::from(uri);
            let ext = p
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("srt")
                .to_ascii_lowercase();
            let name = p
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("subtitles.srt")
                .to_string();
            Some((p, name, ext))
        }
    } else if let Some(video_uri) = media_uri
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && is_local_filesystem_uri(s))
    {
        find_sibling_subtitle_path(Path::new(video_uri)).map(|p| {
            let ext = p
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("srt")
                .to_ascii_lowercase();
            let name = p
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("subtitles.srt")
                .to_string();
            (p, name, ext)
        })
    } else {
        None
    };

    let Some((path, file_name, format)) = resolved_path else {
        return Ok(VideoSubtitleTrack {
            unit_uid: unit_uid.to_string(),
            subtitle_asset_uri: None,
            file_name: None,
            format: None,
            source: None,
            cues: Vec::new(),
        });
    };

    if !path.is_file() {
        return Ok(VideoSubtitleTrack {
            unit_uid: unit_uid.to_string(),
            subtitle_asset_uri: None,
            file_name: Some(file_name),
            format: Some(format),
            source: None,
            cues: Vec::new(),
        });
    }

    let bytes = std::fs::read(&path)?;
    if bytes.len() > MAX_SUBTITLE_BYTES {
        return Err(DbError::Validation(
            "Subtitle file exceeds 20 MiB limit".into(),
        ));
    }
    let raw_text = String::from_utf8_lossy(&bytes);
    let cues = parse_subtitle_content(&raw_text, &format);

    let exposed_uri = explicit_sub_uri.map(|u| {
        if redact_lan && is_local_filesystem_uri(u) {
            redact_local_path(u)
        } else {
            u.to_string()
        }
    });

    Ok(VideoSubtitleTrack {
        unit_uid: unit_uid.to_string(),
        subtitle_asset_uri: exposed_uri,
        file_name: Some(file_name),
        format: Some(format),
        source: None,
        cues,
    })
}

pub fn attach_unit_subtitle_bytes(
    conn: &Connection,
    media_store: &MediaAssetStore,
    device_id: &str,
    unit_uid: &str,
    file_name: &str,
    bytes: &[u8],
) -> Result<VideoSubtitleTrack, DbError> {
    let (managed_uri, ext) = store_managed_subtitle_bytes(media_store, file_name, bytes)?;
    let display_name = Path::new(file_name)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("subtitles.srt")
        .to_string();
    update_unit_subtitle_uri(
        conn,
        device_id,
        unit_uid,
        Some(managed_uri.clone()),
        Some(display_name.clone()),
    )?;

    let raw_text = String::from_utf8_lossy(bytes);
    let cues = parse_subtitle_content(&raw_text, ext);

    Ok(VideoSubtitleTrack {
        unit_uid: unit_uid.to_string(),
        subtitle_asset_uri: Some(managed_uri),
        file_name: Some(display_name),
        format: Some(ext.to_string()),
        source: None,
        cues,
    })
}

// =========================================================================
// Local Video Import
// =========================================================================

pub async fn import_local_video(
    db: &DbHandle,
    media_store: &MediaAssetStore,
    req: LocalVideoImportRequest,
) -> Result<YoutubeImportResult, DbError> {
    let video_path = PathBuf::from(req.video_path.trim());
    if !video_path.is_file() {
        return Err(DbError::Validation(format!(
            "Video file not found: {}",
            video_path.display()
        )));
    }
    let file_name = video_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("episode.mp4")
        .to_string();
    if infer_asset_kind_and_mime(&file_name).is_none() {
        return Err(DbError::Validation(format!(
            "Unsupported video file format: {file_name}"
        )));
    }

    let stem = video_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Episode")
        .trim()
        .to_string();

    let sub_path = req
        .subtitle_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .filter(|p| p.is_file())
        .or_else(|| find_sibling_subtitle_path(&video_path));

    let work_title = req
        .work_title
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&stem)
        .to_string();
    let subcategory = req
        .subcategory
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Anime")
        .to_string();

    let unit_title = req
        .unit_title
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&stem)
        .to_string();

    let device_id = db.device_id().to_string();
    let existing_work_uid = req.work_uid.clone();
    let number_label_opt = req.number_label.clone();

    let (work_uid, unit_uid) = db
        .write(DbPriority::High, move |conn| {
            let target_work_uid = if let Some(w_uid) = existing_work_uid {
                let _ = get_work_detail(conn, &w_uid)?;
                w_uid
            } else {
                let created = create_work(
                    conn,
                    &device_id,
                    CreateWorkInput {
                        title: work_title.clone(),
                        variant: String::new(),
                        category: MediaCategory::Watching,
                        subcategory: subcategory.clone(),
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
                )?;
                created.work.uid
            };

            let detail = get_work_detail(conn, &target_work_uid)?;
            let next_idx = detail.units.len() as i64;
            let num_label = number_label_opt
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
                .unwrap_or_else(|| format!("Ep. {}", next_idx + 1));

            let unit = upsert_unit(
                conn,
                &device_id,
                UpsertUnitInput {
                    uid: None,
                    work_uid: target_work_uid.clone(),
                    unit_kind: UnitKind::Episode,
                    sort_index: next_idx,
                    number_label: num_label,
                    title: unit_title.clone(),
                    character_count: 0,
                    page_count: 0,
                    duration_seconds: 0,
                    cover_blob_sha256: None,
                    tracking_status: TrackingStatus::Ongoing,
                },
            )?;

            Ok((target_work_uid, unit.uid))
        })
        .await?;

    let video_path_str = video_path.to_string_lossy().to_string();
    let _ = bind_unit_local_path(db, media_store, &unit_uid, &video_path_str).await?;

    let mut subtitle_count = 0usize;
    let mut subtitle_uri: Option<String> = None;
    if let Some(sp) = sub_path {
        if let Ok(sub_bytes) = std::fs::read(&sp) {
            let sname = sp
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("subtitles.srt")
                .to_string();
            let store_clone = media_store.clone();
            let u_uid = unit_uid.clone();
            let dev_id = db.device_id().to_string();
            if let Ok(track) = db
                .write(DbPriority::High, move |conn| {
                    attach_unit_subtitle_bytes(conn, &store_clone, &dev_id, &u_uid, &sname, &sub_bytes)
                })
                .await
            {
                subtitle_count = track.cues.len();
                subtitle_uri = track.subtitle_asset_uri;
            }
        }
    }

    Ok(YoutubeImportResult {
        work_uid,
        unit_uid,
        title: stem,
        mode: "local".to_string(),
        subtitle_count,
        media_asset_uri: video_path_str,
        subtitle_asset_uri: subtitle_uri,
    })
}

// =========================================================================
// yt-dlp Runner (Inspect, Stream URL Resolution, Stream/Download Import)
// =========================================================================

pub async fn check_ytdlp_status() -> YtdlpStatus {
    match run_ytdlp(vec!["--version".to_string()], 5).await {
        Ok(output) if output.status.success() => {
            let ver = String::from_utf8_lossy(&output.stdout).trim().to_string();
            YtdlpStatus {
                available: true,
                version: (!ver.is_empty()).then_some(ver),
                error: None,
            }
        }
        Ok(output) => YtdlpStatus {
            available: false,
            version: None,
            error: Some(format!("yt-dlp exited with status {}", output.status)),
        },
        Err(e) => YtdlpStatus {
            available: false,
            version: None,
            error: Some(e.to_string()),
        },
    }
}

pub async fn inspect_youtube_url(raw_url: &str) -> Result<YoutubeInspectResult, DbError> {
    let url = validate_video_url(raw_url)?;
    let output = run_ytdlp(
        vec![
            "--dump-single-json".to_string(),
            "--skip-download".to_string(),
            "--no-playlist".to_string(),
            "--no-warnings".to_string(),
            "--".to_string(),
            url.clone(),
        ],
        YTDLP_INSPECT_TIMEOUT_SECS,
    )
    .await?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(DbError::Validation(format!(
            "yt-dlp failed to inspect URL: {}",
            stderr.lines().last().unwrap_or("unknown error")
        )));
    }

    let val: serde_json::Value = serde_json::from_slice(&output.stdout)
        .map_err(|e| DbError::Validation(format!("Invalid JSON from yt-dlp: {e}")))?;

    let video_id = val
        .get("id")
        .and_then(|v| v.as_str())
        .unwrap_or("video")
        .to_string();
    let title = val
        .get("title")
        .and_then(|v| v.as_str())
        .unwrap_or("YouTube Video")
        .trim()
        .to_string();
    let channel = val
        .get("channel")
        .or_else(|| val.get("uploader"))
        .and_then(|v| v.as_str())
        .unwrap_or("YouTube")
        .trim()
        .to_string();
    let duration_seconds = val
        .get("duration")
        .and_then(|v| v.as_f64())
        .unwrap_or(0.0);
    let thumbnail_url = val
        .get("thumbnail")
        .and_then(|v| v.as_str())
        .map(ToString::to_string);
    let webpage_url = val
        .get("webpage_url")
        .and_then(|v| v.as_str())
        .unwrap_or(&url)
        .to_string();

    let mut available_ja_langs = Vec::new();
    let mut manual_ja_subs = false;
    if let Some(subs) = val.get("subtitles").and_then(|v| v.as_object()) {
        for lang in subs.keys() {
            if lang == "ja" || lang.starts_with("ja-") || lang.starts_with("ja_") {
                manual_ja_subs = true;
                available_ja_langs.push(format!("{lang} (manual)"));
            }
        }
    }
    let mut auto_ja_subs = false;
    if let Some(auto) = val.get("automatic_captions").and_then(|v| v.as_object()) {
        for lang in auto.keys() {
            if lang == "ja" || lang.starts_with("ja-") || lang.starts_with("ja_") {
                auto_ja_subs = true;
                available_ja_langs.push(format!("{lang} (auto)"));
            }
        }
    }

    Ok(YoutubeInspectResult {
        video_id,
        title,
        channel,
        duration_seconds,
        thumbnail_url,
        webpage_url,
        manual_ja_subs,
        auto_ja_subs,
        available_ja_langs,
    })
}

pub async fn resolve_youtube_stream_url(raw_url: &str) -> Result<String, DbError> {
    let url = validate_video_url(raw_url)?;
    let output = run_ytdlp(
        vec![
            "-f".to_string(),
            "best[ext=mp4][acodec!=none][vcodec!=none]/best[acodec!=none][vcodec!=none]/best"
                .to_string(),
            "-g".to_string(),
            "--no-playlist".to_string(),
            "--no-warnings".to_string(),
            "--".to_string(),
            url,
        ],
        YTDLP_INSPECT_TIMEOUT_SECS,
    )
    .await?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(DbError::Validation(format!(
            "yt-dlp failed to resolve stream URL: {}",
            stderr.lines().last().unwrap_or("unknown error")
        )));
    }

    let first_line = String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(str::trim)
        .find(|l| l.starts_with("http://") || l.starts_with("https://"))
        .map(ToString::to_string)
        .ok_or_else(|| {
            DbError::Validation("yt-dlp did not return a playable HTTP stream URL".into())
        })?;
    Ok(first_line)
}

pub async fn import_youtube_video(
    db: &DbHandle,
    media_store: &MediaAssetStore,
    req: YoutubeImportRequest,
) -> Result<YoutubeImportResult, DbError> {
    let url = validate_video_url(&req.url)?;
    let mode = if req.mode.eq_ignore_ascii_case("download") {
        "download"
    } else {
        "stream"
    };

    let info = inspect_youtube_url(&url).await?;
    let temp_dir = tempfile::tempdir()
        .map_err(|e| DbError::Validation(format!("Failed to create staging dir: {e}")))?;
    let out_tmpl = temp_dir
        .path()
        .join("%(id)s.%(ext)s")
        .to_string_lossy()
        .to_string();

    // Download Japanese subtitles (manual preferred, fallback to auto-generated)
    let _ = run_ytdlp(
        vec![
            "--skip-download".to_string(),
            "--no-playlist".to_string(),
            "--no-warnings".to_string(),
            "--write-subs".to_string(),
            "--write-auto-subs".to_string(),
            "--sub-langs".to_string(),
            "ja,ja-orig,ja.*".to_string(),
            "--sub-format".to_string(),
            "vtt/srt".to_string(),
            "-o".to_string(),
            out_tmpl,
            "--".to_string(),
            info.webpage_url.clone(),
        ],
        60,
    )
    .await;

    // Pick best downloaded subtitle file (prefer manual .ja.vtt/.srt over auto)
    let mut sub_files: Vec<PathBuf> = std::fs::read_dir(temp_dir.path())?
        .filter_map(|e| e.ok().map(|de| de.path()))
        .filter(|p| {
            p.is_file()
                && p.file_name()
                    .and_then(|n| n.to_str())
                    .and_then(normalize_subtitle_ext)
                    .is_some()
        })
        .collect();
    sub_files.sort_by_key(|p| {
        let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if name.contains(".ja.vtt") || name.contains(".ja.srt") {
            0
        } else {
            1
        }
    });

    let mut downloaded_sub_bytes: Option<(String, Vec<u8>)> = None;
    if let Some(sub_path) = sub_files.first() {
        if let Ok(bytes) = std::fs::read(sub_path) {
            let name = sub_path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("youtube.ja.vtt")
                .to_string();
            downloaded_sub_bytes = Some((name, bytes));
        }
    }

    // If Download mode, download MP4 into staging and commit to MediaAssetStore
    let mut managed_video_uri: Option<(String, String)> = None;
    if mode == "download" {
        let dl_tmpl = temp_dir
            .path()
            .join("video_%(id)s.%(ext)s")
            .to_string_lossy()
            .to_string();
        let output = run_ytdlp(
            vec![
                "-f".to_string(),
                "bestvideo[ext=mp4]+bestaudio[ext=m4a]/best[ext=mp4]/best".to_string(),
                "--merge-output-format".to_string(),
                "mp4".to_string(),
                "--no-playlist".to_string(),
                "--no-warnings".to_string(),
                "-o".to_string(),
                dl_tmpl,
                "--".to_string(),
                info.webpage_url.clone(),
            ],
            YTDLP_DOWNLOAD_TIMEOUT_SECS,
        )
        .await?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
            return Err(DbError::Validation(format!(
                "yt-dlp download failed: {}",
                stderr.lines().last().unwrap_or("unknown error")
            )));
        }

        let video_file = std::fs::read_dir(temp_dir.path())?
            .filter_map(|e| e.ok().map(|de| de.path()))
            .find(|p| {
                p.is_file()
                    && p.file_name()
                        .and_then(|n| n.to_str())
                        .map(|n| n.starts_with("video_"))
                        .unwrap_or(false)
            })
            .ok_or_else(|| {
                DbError::Validation("yt-dlp finished without producing a video file".into())
            })?;

        let vname = video_file
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("youtube.mp4")
            .to_string();
        let mut hasher = Sha256::new();
        let mut f = std::fs::File::open(&video_file)?;
        let size_bytes = std::io::copy(&mut f, &mut hasher)?;
        let sha_hex = format!("{:x}", hasher.finalize());

        let ext = Path::new(&vname)
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("mp4");
        let staged = media_store.temp_staging_path(ext);
        std::fs::copy(&video_file, &staged)?;
        let (uri, sha, _, _) =
            media_store.commit_staged_file(&vname, &staged, &sha_hex, size_bytes)?;
        managed_video_uri = Some((uri, sha));
    }

    let work_title = req
        .work_title
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&info.channel)
        .to_string();
    let subcategory = req
        .subcategory
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("YouTube")
        .to_string();
    let unit_title = info.title.clone();
    let webpage_url = info.webpage_url.clone();
    let duration_secs = info.duration_seconds.round().max(0.0) as i64;
    let existing_work_uid = req.work_uid.clone();
    let mode_owned = mode.to_string();
    let device_id = db.device_id().to_string();

    let (work_uid, unit_uid, bound_managed_uri) = db
        .write(DbPriority::High, move |conn| {
            let target_work_uid = if let Some(w_uid) = existing_work_uid {
                let _ = get_work_detail(conn, &w_uid)?;
                w_uid
            } else {
                let found: Option<String> = conn
                    .query_row(
                        "SELECT uid FROM works WHERE title = ?1 AND variant = '' AND category = 'Watching' LIMIT 1",
                        params![work_title],
                        |r| r.get(0),
                    )
                    .ok();
                if let Some(u) = found {
                    u
                } else {
                    create_work(
                        conn,
                        &device_id,
                        CreateWorkInput {
                            title: work_title.clone(),
                            variant: String::new(),
                            category: MediaCategory::Watching,
                            subcategory: subcategory.clone(),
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
                }
            };

            let detail = get_work_detail(conn, &target_work_uid)?;
            let next_idx = detail.units.len() as i64;
            let unit = upsert_unit(
                conn,
                &device_id,
                UpsertUnitInput {
                    uid: None,
                    work_uid: target_work_uid.clone(),
                    unit_kind: UnitKind::Episode,
                    sort_index: next_idx,
                    number_label: format!("#{}", next_idx + 1),
                    title: unit_title.clone(),
                    character_count: 0,
                    page_count: 0,
                    duration_seconds: duration_secs,
                    cover_blob_sha256: None,
                    tracking_status: TrackingStatus::Ongoing,
                },
            )?;

            let managed_uri_opt = if let Some((m_uri, sha)) = managed_video_uri {
                let now = chrono::Utc::now().timestamp_millis();
                conn.execute(
                    "UPDATE units
                     SET media_asset_uri = ?1,
                         media_asset_sha256 = ?2,
                         updated_at = ?3,
                         updated_by_device_id = ?4
                     WHERE uid = ?5",
                    params![m_uri, sha, now, device_id, unit.uid],
                )?;
                Some(m_uri)
            } else {
                None
            };

            Ok((target_work_uid, unit.uid, managed_uri_opt))
        })
        .await?;

    let final_media_uri = if let Some(m_uri) = bound_managed_uri {
        m_uri
    } else {
        let _ = bind_unit_stream_url(db, media_store, &unit_uid, &webpage_url).await?;
        webpage_url
    };

    let mut sub_count = 0usize;
    let mut sub_uri = None;
    if let Some((sname, sbytes)) = downloaded_sub_bytes {
        let store_clone = media_store.clone();
        let u_uid = unit_uid.clone();
        let dev_id = db.device_id().to_string();
        if let Ok(track) = db
            .write(DbPriority::High, move |conn| {
                attach_unit_subtitle_bytes(conn, &store_clone, &dev_id, &u_uid, &sname, &sbytes)
            })
            .await
        {
            sub_count = track.cues.len();
            sub_uri = track.subtitle_asset_uri;
        }
    }

    Ok(YoutubeImportResult {
        work_uid,
        unit_uid,
        title: info.title,
        mode: mode_owned,
        subtitle_count: sub_count,
        media_asset_uri: final_media_uri,
        subtitle_asset_uri: sub_uri,
    })
}

// =========================================================================
// Tests
// =========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_srt_vtt_rolling_dedupe_and_ass_subtitles() {
        let srt = "1\n00:00:01,000 --> 00:00:04,500\n十年という歳月は長い。\n\n2\n00:00:05,000 --> 00:00:08,000\n冒険の終わり。\n";
        let srt_cues = parse_subtitle_content(srt, "srt");
        assert_eq!(srt_cues.len(), 2);
        assert_eq!(srt_cues[0].text, "十年という歳月は長い。");
        assert!((srt_cues[0].start_seconds - 1.0).abs() < 0.01);

        let yt_vtt = "WEBVTT\nKind: captions\nLanguage: ja\n\n00:00:01.000 --> 00:00:03.000\n<c>これは</c><00:00:01.500><c>テストです</c>\n\n00:00:03.000 --> 00:00:05.000\nこれはテストです\n次の行が始まる\n";
        let vtt_cues = parse_subtitle_content(yt_vtt, "vtt");
        assert_eq!(vtt_cues.len(), 2);
        assert_eq!(vtt_cues[0].text, "これはテストです");
        assert_eq!(vtt_cues[1].text, "次の行が始まる");

        let ass = "[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\nDialogue: 0,0:00:02.10,0:00:06.25,Default,,0,0,0,,{\\an8}手加減なしで\\N稽古をつける。\n";
        let ass_cues = parse_subtitle_content(ass, "ass");
        assert_eq!(ass_cues.len(), 1);
        assert_eq!(ass_cues[0].text, "手加減なしで 稽古をつける。");
    }

    #[test]
    fn validates_video_urls_and_detects_youtube() {
        assert!(validate_video_url("https://www.youtube.com/watch?v=dQw4w9WgXcQ").is_ok());
        assert!(is_youtube_url("https://youtu.be/dQw4w9WgXcQ"));
        assert!(!is_youtube_url("https://example.com/video.mp4"));
        assert!(validate_video_url("--exec=bad").is_err());
        assert!(validate_video_url("file:///etc/passwd").is_err());
    }

    #[tokio::test]
    async fn watch_shelf_and_subtitle_attach_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let store = MediaAssetStore::new(dir.path().join("media")).unwrap();
        let db = DbHandle::open(dir.path().join("video_test.db")).unwrap();
        let dev_id = db.device_id().to_string();

        let unit_uid = db
            .write(DbPriority::High, move |conn| {
                let work = create_work(
                    conn,
                    &dev_id,
                    CreateWorkInput {
                        title: "葬送のフリーレン".to_string(),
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
                )?;

                let unit = upsert_unit(
                    conn,
                    &dev_id,
                    UpsertUnitInput {
                        uid: None,
                        work_uid: work.work.uid.clone(),
                        unit_kind: UnitKind::Episode,
                        sort_index: 0,
                        number_label: "Ep. 1".to_string(),
                        title: "冒険の終わり".to_string(),
                        character_count: 0,
                        page_count: 0,
                        duration_seconds: 1440,
                        cover_blob_sha256: None,
                        tracking_status: TrackingStatus::Ongoing,
                    },
                )?;
                Ok(unit.uid)
            })
            .await
            .unwrap();

        bind_unit_stream_url(
            &db,
            &store,
            &unit_uid,
            "https://www.youtube.com/watch?v=abc12345678",
        )
        .await
        .unwrap();

        let srt_bytes = b"1\n00:00:01,000 --> 00:00:03,000\n\xe5\x86\x92\xe9\x99\xba\xe3\x81\xae\xe7\xb5\x82\xe3\x82\x8f\xe3\x82\x8a\n".to_vec();
        let store_c = store.clone();
        let u_uid_c = unit_uid.clone();
        let dev_id2 = db.device_id().to_string();
        let attached = db
            .write(DbPriority::High, move |conn| {
                attach_unit_subtitle_bytes(
                    conn,
                    &store_c,
                    &dev_id2,
                    &u_uid_c,
                    "frieren_01.ja.srt",
                    &srt_bytes,
                )
            })
            .await
            .unwrap();
        assert_eq!(attached.cues.len(), 1);
        assert_eq!(attached.cues[0].text, "冒険の終わり");

        let shelf = db.read(|conn| list_watch_shelf(conn, false)).await.unwrap();
        assert_eq!(shelf.len(), 1);
        assert_eq!(shelf[0].episode_count, 1);
        assert_eq!(shelf[0].subtitled_count, 1);
        assert!(shelf[0].units[0].has_subtitles);
        assert!(shelf[0].units[0].is_youtube_stream);

        let store_r = store.clone();
        let u_uid_r = unit_uid.clone();
        let fetched = db
            .read(move |conn| get_unit_subtitles(conn, &store_r, &u_uid_r, false))
            .await
            .unwrap();
        assert_eq!(fetched.cues.len(), 1);
        assert_eq!(fetched.cues[0].text, "冒険の終わり");
    }
}

//! Watch player subtitle intelligence, SubMiner-style cue timing, persistent
//! mining/audio settings, and safe `ffmpeg` cue audio / Animated AVIF helpers.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use base64::Engine;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use tempfile::Builder as TempFileBuilder;

use crate::db::{DbError, DbHandle};
use crate::nlp::tokenizer::{JapaneseTokenizer, SpannedToken};

const MAX_AUDIO_CLIP_DURATION_SEC: f64 = 30.0;
const MAX_MEDIA_OUTPUT_BYTES: u64 = 16 * 1024 * 1024;
const FFMPEG_TIMEOUT_SECS: u64 = 25;
const MAX_ANNOTATE_CUES: usize = 5000;

// =========================================================================
// 1. Subtitle Token Annotations
// =========================================================================

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubtitleCueInput {
    pub index: usize,
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SubtitleAnnotationKind {
    LapsedAnki,
    LookupLeech,
    I1Target,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubtitleTokenAnnotation {
    pub start_utf16: usize,
    pub end_utf16: usize,
    pub surface: String,
    pub headword: String,
    pub reading: String,
    pub pos: String,
    pub kind: SubtitleAnnotationKind,
    pub lookup_count: i64,
    pub occurrence_count: i64,
    pub in_anki: bool,
    pub lapses: i64,
    pub interval_days: i64,
    pub queue: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AnnotatedSubtitleCue {
    pub index: usize,
    pub tokens: Vec<SubtitleTokenAnnotation>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AnnotateSubtitleCuesRequest {
    pub cues: Vec<SubtitleCueInput>,
    #[serde(default)]
    pub familiarity_min_occurrences: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AnnotateSubtitleCuesResponse {
    pub cues: Vec<AnnotatedSubtitleCue>,
}

#[derive(Debug, Clone, Default)]
pub struct WordLookupStats {
    pub in_anki: bool,
    pub occurrence_count: i64,
    pub lookup_count: i64,
    pub total_lapses: i64,
    pub max_interval_days: i64,
    pub has_relearning_card: bool,
    pub sample_queue: Option<i64>,
}

fn is_content_pos(pos: &str) -> bool {
    !matches!(
        pos,
        "助詞" | "助動詞" | "接続詞" | "感動詞" | "連体詞" | "記号" | "補助記号" | "フィラー"
    )
}

fn is_known_word(stats: Option<&WordLookupStats>, familiarity_min_occurrences: Option<i64>) -> bool {
    let Some(s) = stats else {
        return false;
    };
    if s.in_anki {
        return true;
    }
    if let Some(min_occ) = familiarity_min_occurrences.filter(|&n| n > 0) {
        return s.occurrence_count >= min_occ && s.lookup_count == 0;
    }
    false
}

/// Classifies tokenized subtitle cues into sparse inline annotations using
/// pre-fetched word/Anki statistics.
pub fn classify_cue_annotations(
    tokenized_cues: &[(usize, Vec<SpannedToken>)],
    stats_map: &HashMap<(String, String), WordLookupStats>,
    headword_fallback: &HashMap<String, WordLookupStats>,
    familiarity_min_occurrences: Option<i64>,
) -> Vec<AnnotatedSubtitleCue> {
    let lookup_stats = |tok: &SpannedToken| -> Option<&WordLookupStats> {
        stats_map
            .get(&(tok.headword.clone(), tok.reading.clone()))
            .or_else(|| headword_fallback.get(&tok.headword))
    };

    let mut out = Vec::new();
    for (cue_idx, tokens) in tokenized_cues {
        if tokens.is_empty() {
            continue;
        }
        // Identify unique unknown content words for i+1 detection.
        let mut unknown_content_keys: HashSet<String> = HashSet::new();
        for tok in tokens {
            if !is_content_pos(&tok.pos) {
                continue;
            }
            if !is_known_word(lookup_stats(tok), familiarity_min_occurrences) {
                unknown_content_keys.insert(tok.headword.clone());
            }
        }
        let sole_i1_headword: Option<&str> = if unknown_content_keys.len() == 1 {
            unknown_content_keys.iter().next().map(String::as_str)
        } else {
            None
        };

        let mut annotated_tokens = Vec::new();
        for tok in tokens {
            let st = lookup_stats(tok);
            let in_anki = st.is_some_and(|s| s.in_anki);
            let lapses = st.map_or(0, |s| s.total_lapses);
            let has_relearning = st.is_some_and(|s| s.has_relearning_card);
            let lookup_count = st.map_or(0, |s| s.lookup_count);
            let occurrence_count = st.map_or(0, |s| s.occurrence_count);
            let interval_days = st.map_or(0, |s| s.max_interval_days);
            let queue = st.and_then(|s| s.sample_queue);

            let kind = if in_anki && (lapses > 0 || has_relearning) {
                Some(SubtitleAnnotationKind::LapsedAnki)
            } else if !in_anki && lookup_count >= 2 {
                Some(SubtitleAnnotationKind::LookupLeech)
            } else if sole_i1_headword.is_some_and(|hw| hw == tok.headword)
                && is_content_pos(&tok.pos)
                && !is_known_word(st, familiarity_min_occurrences)
            {
                Some(SubtitleAnnotationKind::I1Target)
            } else {
                None
            };

            if let Some(kind) = kind {
                annotated_tokens.push(SubtitleTokenAnnotation {
                    start_utf16: tok.start_utf16,
                    end_utf16: tok.end_utf16,
                    surface: tok.surface.clone(),
                    headword: tok.headword.clone(),
                    reading: tok.reading.clone(),
                    pos: tok.pos.clone(),
                    kind,
                    lookup_count,
                    occurrence_count,
                    in_anki,
                    lapses,
                    interval_days,
                    queue,
                });
            }
        }

        if !annotated_tokens.is_empty() {
            out.push(AnnotatedSubtitleCue {
                index: *cue_idx,
                tokens: annotated_tokens,
            });
        }
    }
    out
}

pub type WordStatsMaps = (
    HashMap<(String, String), WordLookupStats>,
    HashMap<String, WordLookupStats>,
);

/// Fetches word stats and Anki card stats in a single read-only SQLite pass.
pub fn fetch_word_stats_for_headwords(
    conn: &Connection,
    headwords: &[String],
) -> Result<WordStatsMaps, DbError> {
    let mut exact: HashMap<(String, String), WordLookupStats> = HashMap::new();
    let mut by_headword: HashMap<String, WordLookupStats> = HashMap::new();
    if headwords.is_empty() {
        return Ok((exact, by_headword));
    }

    // Batch headwords in chunks of 400 to stay comfortably under SQLite bind limits.
    for chunk in headwords.chunks(400) {
        let placeholders = std::iter::repeat_n("?", chunk.len())
            .collect::<Vec<_>>()
            .join(",");
        let sql = format!(
            "SELECT w.headword,
                    w.reading,
                    w.in_anki,
                    COALESCE(wsc.occurrence_count, 0) AS occ_count,
                    COALESCE(wsc.lookup_count, 0) AS lookup_count,
                    COALESCE(SUM(ac.lapses), 0) AS total_lapses,
                    COALESCE(MAX(ac.interval_days), 0) AS max_interval,
                    COALESCE(MAX(CASE WHEN ac.queue = 3 THEN 1 ELSE 0 END), 0) AS has_relearn,
                    MAX(ac.queue) AS sample_queue
             FROM words w
             LEFT JOIN word_stats_cache wsc ON wsc.word_id = w.id
             LEFT JOIN word_anki_links wal ON wal.word_id = w.id
             LEFT JOIN anki_cards ac ON ac.note_id = wal.note_id
             WHERE w.headword IN ({placeholders})
             GROUP BY w.id"
        );
        let mut stmt = conn.prepare(&sql)?;
        let params_iter = rusqlite::params_from_iter(chunk.iter().map(String::as_str));
        let rows = stmt.query_map(params_iter, |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                WordLookupStats {
                    in_anki: r.get::<_, i64>(2)? != 0,
                    occurrence_count: r.get(3)?,
                    lookup_count: r.get(4)?,
                    total_lapses: r.get(5)?,
                    max_interval_days: r.get(6)?,
                    has_relearning_card: r.get::<_, i64>(7)? != 0,
                    sample_queue: r.get(8)?,
                },
            ))
        })?;
        for row in rows {
            let (hw, rd, st) = row?;
            by_headword
                .entry(hw.clone())
                .and_modify(|cur| {
                    cur.in_anki |= st.in_anki;
                    cur.occurrence_count = cur.occurrence_count.max(st.occurrence_count);
                    cur.lookup_count = cur.lookup_count.max(st.lookup_count);
                    cur.total_lapses += st.total_lapses;
                    cur.max_interval_days = cur.max_interval_days.max(st.max_interval_days);
                    cur.has_relearning_card |= st.has_relearning_card;
                    if cur.sample_queue.is_none() {
                        cur.sample_queue = st.sample_queue;
                    }
                })
                .or_insert_with(|| st.clone());
            exact.insert((hw, rd), st);
        }
    }

    Ok((exact, by_headword))
}

/// Tokenizes subtitle cues off the DB lock, then executes a single
/// `PRAGMA query_only = ON` read lookup to return sparse inline annotations.
pub async fn annotate_subtitle_cues(
    db: &DbHandle,
    req: AnnotateSubtitleCuesRequest,
) -> Result<AnnotateSubtitleCuesResponse, DbError> {
    if req.cues.is_empty() {
        return Ok(AnnotateSubtitleCuesResponse { cues: Vec::new() });
    }
    if req.cues.len() > MAX_ANNOTATE_CUES {
        return Err(DbError::Validation(format!(
            "Too many cues to annotate at once (max {MAX_ANNOTATE_CUES})"
        )));
    }

    let cues_input = req.cues;
    let tokenized: Vec<(usize, Vec<SpannedToken>)> = tokio::task::spawn_blocking(move || {
        let tok = JapaneseTokenizer::global()?;
        let mut out = Vec::with_capacity(cues_input.len());
        for cue in cues_input {
            let spans = tok.tokenize_with_spans(&cue.text)?;
            out.push((cue.index, spans));
        }
        Ok::<_, DbError>(out)
    })
    .await
    .map_err(|e| DbError::Validation(format!("Subtitle annotation task failed: {e}")))??;

    let mut unique_hw = HashSet::new();
    for (_, spans) in &tokenized {
        for sp in spans {
            unique_hw.insert(sp.headword.clone());
        }
    }
    let hw_vec: Vec<String> = unique_hw.into_iter().collect();
    let (exact, by_hw) = db
        .read(move |conn| fetch_word_stats_for_headwords(conn, &hw_vec))
        .await?;

    let cues = classify_cue_annotations(
        &tokenized,
        &exact,
        &by_hw,
        req.familiarity_min_occurrences,
    );
    Ok(AnnotateSubtitleCuesResponse { cues })
}

// =========================================================================
// 2. Persistent Watch Mining & Audio Timing Settings (no schema bump)
// =========================================================================

const KEY_AUDIO_PAD_START_MS: &str = "watch_mining.audio_pad_start_ms";
const KEY_AUDIO_PAD_END_MS: &str = "watch_mining.audio_pad_end_ms";
const KEY_AUDIO_FORMAT: &str = "watch_mining.audio_format";
const KEY_SCREENSHOT_MODE: &str = "watch_mining.screenshot_mode";
const KEY_AVIF_FPS: &str = "watch_mining.animated_avif_fps";
const KEY_AVIF_MAX_WIDTH: &str = "watch_mining.animated_avif_max_width";
const KEY_AVIF_MAX_DUR_SEC: &str = "watch_mining.animated_avif_max_duration_sec";
const KEY_PICTURE_FIELD: &str = "watch_mining.picture_field";
const KEY_AUDIO_FIELD: &str = "watch_mining.sentence_audio_field";
const KEY_SENTENCE_FIELD: &str = "watch_mining.sentence_field";
const KEY_UPDATE_OVERWRITE: &str = "watch_mining.update_last_card_overwrite";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum CueAudioFormat {
    #[default]
    Mp3,
    Opus,
}

impl CueAudioFormat {
    pub fn ext(self) -> &'static str {
        match self {
            Self::Mp3 => "mp3",
            Self::Opus => "opus",
        }
    }

    pub fn mime(self) -> &'static str {
        match self {
            Self::Mp3 => "audio/mpeg",
            Self::Opus => "audio/ogg; codecs=opus",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ScreenshotMode {
    #[default]
    Webp,
    AnimatedAvif,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WatchMiningSettings {
    pub audio_pad_start_ms: u32,
    pub audio_pad_end_ms: u32,
    pub audio_format: CueAudioFormat,
    pub screenshot_mode: ScreenshotMode,
    pub animated_avif_fps: u32,
    pub animated_avif_max_width: u32,
    pub animated_avif_max_duration_sec: u32,
    #[serde(default)]
    pub picture_field: Option<String>,
    #[serde(default)]
    pub sentence_audio_field: Option<String>,
    #[serde(default)]
    pub sentence_field: Option<String>,
    pub update_last_card_overwrite: bool,
}

impl Default for WatchMiningSettings {
    fn default() -> Self {
        Self {
            audio_pad_start_ms: 150,
            audio_pad_end_ms: 250,
            audio_format: CueAudioFormat::Mp3,
            screenshot_mode: ScreenshotMode::Webp,
            animated_avif_fps: 10,
            animated_avif_max_width: 640,
            animated_avif_max_duration_sec: 6,
            picture_field: None,
            sentence_audio_field: None,
            sentence_field: None,
            update_last_card_overwrite: false,
        }
    }
}

fn clean_opt_field(val: Option<&str>) -> Option<String> {
    val.map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
}

impl WatchMiningSettings {
    pub fn sanitized(mut self) -> Self {
        self.audio_pad_start_ms = self.audio_pad_start_ms.min(5000);
        self.audio_pad_end_ms = self.audio_pad_end_ms.min(5000);
        self.animated_avif_fps = self.animated_avif_fps.clamp(4, 24);
        self.animated_avif_max_width = self.animated_avif_max_width.clamp(240, 1280);
        self.animated_avif_max_duration_sec = self.animated_avif_max_duration_sec.clamp(1, 15);
        self.picture_field = clean_opt_field(self.picture_field.as_deref());
        self.sentence_audio_field = clean_opt_field(self.sentence_audio_field.as_deref());
        self.sentence_field = clean_opt_field(self.sentence_field.as_deref());
        self
    }

    pub fn load(conn: &Connection) -> Result<Self, DbError> {
        let mut cfg = Self::default();
        let get = |key: &str| -> Result<Option<String>, DbError> {
            Ok(conn
                .query_row(
                    "SELECT value FROM settings WHERE key = ?1",
                    params![key],
                    |r| r.get::<_, String>(0),
                )
                .optional()?)
        };

        if let Some(v) = get(KEY_AUDIO_PAD_START_MS)?.and_then(|s| s.parse().ok()) {
            cfg.audio_pad_start_ms = v;
        }
        if let Some(v) = get(KEY_AUDIO_PAD_END_MS)?.and_then(|s| s.parse().ok()) {
            cfg.audio_pad_end_ms = v;
        }
        if let Some(v) = get(KEY_AUDIO_FORMAT)? {
            cfg.audio_format = match v.trim().to_ascii_lowercase().as_str() {
                "opus" => CueAudioFormat::Opus,
                _ => CueAudioFormat::Mp3,
            };
        }
        if let Some(v) = get(KEY_SCREENSHOT_MODE)? {
            cfg.screenshot_mode = match v.trim().to_ascii_lowercase().as_str() {
                "animated_avif" => ScreenshotMode::AnimatedAvif,
                _ => ScreenshotMode::Webp,
            };
        }
        if let Some(v) = get(KEY_AVIF_FPS)?.and_then(|s| s.parse().ok()) {
            cfg.animated_avif_fps = v;
        }
        if let Some(v) = get(KEY_AVIF_MAX_WIDTH)?.and_then(|s| s.parse().ok()) {
            cfg.animated_avif_max_width = v;
        }
        if let Some(v) = get(KEY_AVIF_MAX_DUR_SEC)?.and_then(|s| s.parse().ok()) {
            cfg.animated_avif_max_duration_sec = v;
        }
        cfg.picture_field = clean_opt_field(get(KEY_PICTURE_FIELD)?.as_deref());
        cfg.sentence_audio_field = clean_opt_field(get(KEY_AUDIO_FIELD)?.as_deref());
        cfg.sentence_field = clean_opt_field(get(KEY_SENTENCE_FIELD)?.as_deref());
        if let Some(v) = get(KEY_UPDATE_OVERWRITE)? {
            cfg.update_last_card_overwrite = matches!(v.trim(), "1" | "true" | "yes");
        }
        Ok(cfg.sanitized())
    }

    pub fn save(&self, conn: &Connection, device_id: &str) -> Result<Self, DbError> {
        let cfg = self.clone().sanitized();
        let now = chrono::Utc::now().timestamp_millis();
        let upsert = |key: &str, val: &str| -> Result<(), DbError> {
            conn.execute(
                "INSERT INTO settings(key, value, updated_at, updated_by_device_id)
                 VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(key) DO UPDATE SET
                   value = excluded.value,
                   updated_at = excluded.updated_at,
                   updated_by_device_id = excluded.updated_by_device_id",
                params![key, val, now, device_id],
            )?;
            Ok(())
        };

        upsert(KEY_AUDIO_PAD_START_MS, &cfg.audio_pad_start_ms.to_string())?;
        upsert(KEY_AUDIO_PAD_END_MS, &cfg.audio_pad_end_ms.to_string())?;
        upsert(
            KEY_AUDIO_FORMAT,
            match cfg.audio_format {
                CueAudioFormat::Mp3 => "mp3",
                CueAudioFormat::Opus => "opus",
            },
        )?;
        upsert(
            KEY_SCREENSHOT_MODE,
            match cfg.screenshot_mode {
                ScreenshotMode::Webp => "webp",
                ScreenshotMode::AnimatedAvif => "animated_avif",
            },
        )?;
        upsert(KEY_AVIF_FPS, &cfg.animated_avif_fps.to_string())?;
        upsert(KEY_AVIF_MAX_WIDTH, &cfg.animated_avif_max_width.to_string())?;
        upsert(
            KEY_AVIF_MAX_DUR_SEC,
            &cfg.animated_avif_max_duration_sec.to_string(),
        )?;
        upsert(
            KEY_PICTURE_FIELD,
            cfg.picture_field.as_deref().unwrap_or(""),
        )?;
        upsert(
            KEY_AUDIO_FIELD,
            cfg.sentence_audio_field.as_deref().unwrap_or(""),
        )?;
        upsert(
            KEY_SENTENCE_FIELD,
            cfg.sentence_field.as_deref().unwrap_or(""),
        )?;
        upsert(
            KEY_UPDATE_OVERWRITE,
            if cfg.update_last_card_overwrite { "1" } else { "0" },
        )?;
        Ok(cfg)
    }
}

// =========================================================================
// 3. SubMiner-Style Cue Timing Math
// =========================================================================

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CueBounds {
    pub start_seconds: f64,
    pub end_seconds: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CueTimingInput<'a> {
    pub selected_range: Option<CueBounds>,
    pub active_cue: Option<CueBounds>,
    pub all_cues: &'a [CueBounds],
    pub live_sub_start: Option<f64>,
    pub live_sub_end: Option<f64>,
    pub sub_offset_ms: f64,
    pub pad_start_ms: u32,
    pub pad_end_ms: u32,
    pub duration_seconds: f64,
    pub fallback_position_seconds: f64,
}

/// Resolves cue audio/video slice timing using SubMiner-style priority:
/// 1. Selected multi-cue range
/// 2. Active cue bounds (compensated by `sub_offset_ms`), merged with any overlapping cues
/// 3. Live `libmpv` `sub-start`/`sub-end` bounds
/// 4. Fallback short window around `fallback_position_seconds`
///
/// Always clamps to `[0, duration_seconds]` (when `duration_seconds > 0`).
pub fn resolve_cue_timing(input: CueTimingInput<'_>) -> CueBounds {
    let offset_s = input.sub_offset_ms / 1000.0;
    let raw = if let Some(sel) = input.selected_range {
        // Subtitle cue times are in subtitle space; subtract offset to get video time.
        CueBounds {
            start_seconds: sel.start_seconds - offset_s,
            end_seconds: sel.end_seconds - offset_s,
        }
    } else if let Some(active) = input.active_cue {
        let mut s = active.start_seconds;
        let mut e = active.end_seconds;
        // Merge any cues overlapping the active cue window.
        for c in input.all_cues {
            if c.start_seconds < e && c.end_seconds > s {
                s = s.min(c.start_seconds);
                e = e.max(c.end_seconds);
            }
        }
        CueBounds {
            start_seconds: s - offset_s,
            end_seconds: e - offset_s,
        }
    } else if let (Some(ls), Some(le)) = (input.live_sub_start, input.live_sub_end) {
        CueBounds {
            start_seconds: ls,
            end_seconds: le,
        }
    } else {
        CueBounds {
            start_seconds: (input.fallback_position_seconds - 1.5).max(0.0),
            end_seconds: input.fallback_position_seconds + 1.5,
        }
    };

    let mut start = raw.start_seconds - (input.pad_start_ms as f64 / 1000.0);
    let mut end = raw.end_seconds + (input.pad_end_ms as f64 / 1000.0);
    if start < 0.0 {
        start = 0.0;
    }
    if input.duration_seconds > 0.0 {
        start = start.min(input.duration_seconds);
        end = end.min(input.duration_seconds);
    }
    if end <= start {
        end = if input.duration_seconds > 0.0 {
            (start + 0.5).min(input.duration_seconds)
        } else {
            start + 0.5
        };
    }
    CueBounds {
        start_seconds: start,
        end_seconds: end,
    }
}

// =========================================================================
// 4. Safe `ffmpeg` Subprocess Helpers (no shell interpolation)
// =========================================================================

pub fn build_audio_clip_args(
    input_path: &Path,
    start_seconds: f64,
    end_seconds: f64,
    audio_stream_index: usize,
    format: CueAudioFormat,
    output_path: &Path,
) -> Result<Vec<String>, DbError> {
    build_audio_clip_args_str(
        &input_path.to_string_lossy(),
        start_seconds,
        end_seconds,
        audio_stream_index,
        format,
        output_path,
    )
}

pub fn build_audio_clip_args_str(
    input_source: &str,
    start_seconds: f64,
    end_seconds: f64,
    audio_stream_index: usize,
    format: CueAudioFormat,
    output_path: &Path,
) -> Result<Vec<String>, DbError> {
    if !start_seconds.is_finite() || !end_seconds.is_finite() || start_seconds < 0.0 {
        return Err(DbError::Validation("Invalid cue audio timing".into()));
    }
    let duration = (end_seconds - start_seconds).clamp(0.1, MAX_AUDIO_CLIP_DURATION_SEC);
    let mut args = vec![
        "-hide_banner".to_string(),
        "-loglevel".to_string(),
        "error".to_string(),
        "-y".to_string(),
        "-ss".to_string(),
        format!("{start_seconds:.3}"),
        "-t".to_string(),
        format!("{duration:.3}"),
        "-i".to_string(),
        input_source.to_string(),
        "-map".to_string(),
        format!("0:a:{audio_stream_index}"),
        "-vn".to_string(),
    ];
    match format {
        CueAudioFormat::Mp3 => {
            args.extend([
                "-codec:a".to_string(),
                "libmp3lame".to_string(),
                "-b:a".to_string(),
                "128k".to_string(),
            ]);
        }
        CueAudioFormat::Opus => {
            args.extend([
                "-codec:a".to_string(),
                "libopus".to_string(),
                "-b:a".to_string(),
                "64k".to_string(),
            ]);
        }
    }
    args.push(output_path.to_string_lossy().to_string());
    Ok(args)
}

pub fn build_animated_avif_args(
    input_path: &Path,
    start_seconds: f64,
    end_seconds: f64,
    fps: u32,
    max_width: u32,
    max_duration_sec: u32,
    output_path: &Path,
) -> Result<Vec<String>, DbError> {
    build_animated_avif_args_str(
        &input_path.to_string_lossy(),
        start_seconds,
        end_seconds,
        fps,
        max_width,
        max_duration_sec,
        output_path,
    )
}

pub fn build_animated_avif_args_str(
    input_source: &str,
    start_seconds: f64,
    end_seconds: f64,
    fps: u32,
    max_width: u32,
    max_duration_sec: u32,
    output_path: &Path,
) -> Result<Vec<String>, DbError> {
    if !start_seconds.is_finite() || !end_seconds.is_finite() || start_seconds < 0.0 {
        return Err(DbError::Validation("Invalid animated AVIF timing".into()));
    }
    let capped_dur = (end_seconds - start_seconds).clamp(0.25, max_duration_sec.clamp(1, 15) as f64);
    let safe_fps = fps.clamp(4, 24);
    let safe_w = max_width.clamp(240, 1280);
    let vf = format!("fps={safe_fps},scale='min({safe_w},iw)':-2:flags=lanczos");
    Ok(vec![
        "-hide_banner".to_string(),
        "-loglevel".to_string(),
        "error".to_string(),
        "-y".to_string(),
        "-ss".to_string(),
        format!("{start_seconds:.3}"),
        "-t".to_string(),
        format!("{capped_dur:.3}"),
        "-i".to_string(),
        input_source.to_string(),
        "-an".to_string(),
        "-vf".to_string(),
        vf,
        "-c:v".to_string(),
        "libsvtav1".to_string(),
        "-preset".to_string(),
        "10".to_string(),
        "-crf".to_string(),
        "35".to_string(),
        "-pix_fmt".to_string(),
        "yuv420p".to_string(),
        output_path.to_string_lossy().to_string(),
    ])
}

fn run_ffmpeg_with_timeout(args: &[String], timeout: Duration) -> Result<(), DbError> {
    use std::io::Read;

    let mut child = Command::new("ffmpeg")
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| DbError::Validation(format!("ffmpeg unavailable: {e}")))?;

    // Drain stderr concurrently (capped at 64 KiB) so ffmpeg cannot deadlock on a full pipe.
    let stderr_handle = child.stderr.take().map(|stderr| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = stderr.take(64 * 1024).read_to_end(&mut buf);
            String::from_utf8_lossy(&buf).trim().to_string()
        })
    });

    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let stderr = stderr_handle
                    .and_then(|h| h.join().ok())
                    .unwrap_or_default();
                if status.success() {
                    return Ok(());
                }
                return Err(DbError::Validation(if stderr.is_empty() {
                    format!("ffmpeg exited with {status}")
                } else {
                    format!("ffmpeg error: {stderr}")
                }));
            }
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    if let Some(h) = stderr_handle {
                        let _ = h.join();
                    }
                    return Err(DbError::Validation("ffmpeg timed out".into()));
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                if let Some(h) = stderr_handle {
                    let _ = h.join();
                }
                return Err(DbError::Validation(format!("ffmpeg wait error: {e}")));
            }
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExtractedCueMedia {
    pub data_url: String,
    pub mime_type: String,
    pub ext: String,
    pub byte_len: usize,
}

fn is_loopback_stream_input(input_source: &str) -> bool {
    let trimmed = input_source.trim();
    trimmed.starts_with("http://127.0.0.1:") && !trimmed.contains(char::is_whitespace)
}

/// Extracts a cue audio clip using `ffmpeg` with RAII temp file cleanup.
pub fn extract_cue_audio_clip(
    input_path: &Path,
    start_seconds: f64,
    end_seconds: f64,
    audio_stream_index: usize,
    format: CueAudioFormat,
) -> Result<ExtractedCueMedia, DbError> {
    if !input_path.is_file() {
        return Err(DbError::NotFound("Source video file is not available locally".into()));
    }
    extract_cue_audio_clip_from_source(
        &input_path.to_string_lossy(),
        start_seconds,
        end_seconds,
        audio_stream_index,
        format,
    )
}

/// Extracts a cue audio clip from either a local file path or Kyaru's loopback stream URL.
pub fn extract_cue_audio_clip_from_source(
    input_source: &str,
    start_seconds: f64,
    end_seconds: f64,
    audio_stream_index: usize,
    format: CueAudioFormat,
) -> Result<ExtractedCueMedia, DbError> {
    if !is_loopback_stream_input(input_source) && !Path::new(input_source).is_file() {
        return Err(DbError::NotFound("Source video is not available for audio extraction".into()));
    }
    let ext = format.ext();
    let tmp = TempFileBuilder::new()
        .prefix("kyaru_audio_")
        .suffix(&format!(".{ext}"))
        .tempfile()?;
    let args = build_audio_clip_args_str(
        input_source,
        start_seconds,
        end_seconds,
        audio_stream_index,
        format,
        tmp.path(),
    )?;
    run_ffmpeg_with_timeout(&args, Duration::from_secs(FFMPEG_TIMEOUT_SECS))?;
    let meta = std::fs::metadata(tmp.path())?;
    if meta.len() == 0 {
        return Err(DbError::Validation("ffmpeg produced an empty audio clip".into()));
    }
    if meta.len() > MAX_MEDIA_OUTPUT_BYTES {
        return Err(DbError::Validation("Cue audio clip exceeds size limit".into()));
    }
    let bytes = std::fs::read(tmp.path())?;
    let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
    let mime = format.mime().to_string();
    Ok(ExtractedCueMedia {
        data_url: format!("data:{mime};base64,{b64}"),
        mime_type: mime,
        ext: ext.to_string(),
        byte_len: bytes.len(),
    })
}

/// Encodes an Animated AVIF clip using `ffmpeg` (libsvtav1) with RAII temp cleanup.
pub fn extract_animated_avif_clip(
    input_path: &Path,
    start_seconds: f64,
    end_seconds: f64,
    settings: &WatchMiningSettings,
) -> Result<ExtractedCueMedia, DbError> {
    if !input_path.is_file() {
        return Err(DbError::NotFound("Source video file is not available locally".into()));
    }
    extract_animated_avif_clip_from_source(
        &input_path.to_string_lossy(),
        start_seconds,
        end_seconds,
        settings,
    )
}

/// Encodes an Animated AVIF clip from either a local file path or Kyaru's loopback stream URL.
pub fn extract_animated_avif_clip_from_source(
    input_source: &str,
    start_seconds: f64,
    end_seconds: f64,
    settings: &WatchMiningSettings,
) -> Result<ExtractedCueMedia, DbError> {
    if !is_loopback_stream_input(input_source) && !Path::new(input_source).is_file() {
        return Err(DbError::NotFound("Source video is not available for clip capture".into()));
    }
    let tmp = TempFileBuilder::new()
        .prefix("kyaru_clip_")
        .suffix(".avif")
        .tempfile()?;
    let args = build_animated_avif_args_str(
        input_source,
        start_seconds,
        end_seconds,
        settings.animated_avif_fps,
        settings.animated_avif_max_width,
        settings.animated_avif_max_duration_sec,
        tmp.path(),
    )?;
    run_ffmpeg_with_timeout(&args, Duration::from_secs(FFMPEG_TIMEOUT_SECS))?;
    let meta = std::fs::metadata(tmp.path())?;
    if meta.len() == 0 {
        return Err(DbError::Validation("ffmpeg produced an empty AVIF clip".into()));
    }
    if meta.len() > MAX_MEDIA_OUTPUT_BYTES {
        return Err(DbError::Validation("Animated AVIF clip exceeds size limit".into()));
    }
    let bytes = std::fs::read(tmp.path())?;
    let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
    Ok(ExtractedCueMedia {
        data_url: format!("data:image/avif;base64,{b64}"),
        mime_type: "image/avif".to_string(),
        ext: "avif".to_string(),
        byte_len: bytes.len(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tok(surface: &str, headword: &str, pos: &str, s: usize, e: usize) -> SpannedToken {
        SpannedToken {
            start_utf16: s,
            end_utf16: e,
            surface: surface.into(),
            headword: headword.into(),
            reading: String::new(),
            pos: pos.into(),
        }
    }

    #[test]
    fn classifies_lapsed_leech_and_i1_annotations() {
        let cues = vec![
            (
                0,
                vec![
                    tok("猫", "猫", "名詞", 0, 1),
                    tok("を", "を", "助詞", 1, 2),
                    tok("覚える", "覚える", "動詞", 2, 5),
                ],
            ),
            (
                1,
                vec![
                    tok("寿命", "寿命", "名詞", 0, 2),
                    tok("は", "は", "助詞", 2, 3),
                    tok("短い", "短い", "形容詞", 3, 5),
                ],
            ),
        ];
        let mut by_hw = HashMap::new();
        // 猫 is in Anki and lapsed
        by_hw.insert(
            "猫".into(),
            WordLookupStats {
                in_anki: true,
                occurrence_count: 5,
                lookup_count: 1,
                total_lapses: 2,
                max_interval_days: 7,
                has_relearning_card: false,
                sample_queue: Some(2),
            },
        );
        // 寿命 is NOT in Anki and looked up 3 times -> lookup_leech
        by_hw.insert(
            "寿命".into(),
            WordLookupStats {
                in_anki: false,
                occurrence_count: 2,
                lookup_count: 3,
                total_lapses: 0,
                max_interval_days: 0,
                has_relearning_card: false,
                sample_queue: None,
            },
        );
        // 短い is familiar via occurrence threshold (>=3, 0 lookups)
        by_hw.insert(
            "短い".into(),
            WordLookupStats {
                in_anki: false,
                occurrence_count: 4,
                lookup_count: 0,
                total_lapses: 0,
                max_interval_days: 0,
                has_relearning_card: false,
                sample_queue: None,
            },
        );

        let res = classify_cue_annotations(&cues, &HashMap::new(), &by_hw, Some(3));
        assert_eq!(res.len(), 2);
        // Cue 0: 猫 is lapsed_anki, 覚える is sole unknown content word -> i1_target
        assert_eq!(res[0].tokens.len(), 2);
        assert_eq!(res[0].tokens[0].kind, SubtitleAnnotationKind::LapsedAnki);
        assert_eq!(res[0].tokens[0].lapses, 2);
        assert_eq!(res[0].tokens[1].kind, SubtitleAnnotationKind::I1Target);
        // Cue 1: 寿命 is lookup_leech (takes precedence over i1_target)
        assert_eq!(res[1].tokens.len(), 1);
        assert_eq!(res[1].tokens[0].kind, SubtitleAnnotationKind::LookupLeech);
        assert_eq!(res[1].tokens[0].lookup_count, 3);
    }

    #[test]
    fn resolves_subminer_cue_timing_with_offset_overlap_and_clamping() {
        let all = [
            CueBounds { start_seconds: 10.0, end_seconds: 13.0 },
            CueBounds { start_seconds: 12.5, end_seconds: 15.0 },
        ];
        // Active cue merges overlapping cue (10..15), compensates +500ms offset (-0.5 -> 9.5..14.5), pads (150ms/250ms)
        let merged = resolve_cue_timing(CueTimingInput {
            selected_range: None,
            active_cue: Some(all[0]),
            all_cues: &all,
            live_sub_start: None,
            live_sub_end: None,
            sub_offset_ms: 500.0,
            pad_start_ms: 150,
            pad_end_ms: 250,
            duration_seconds: 14.6,
            fallback_position_seconds: 11.0,
        });
        assert!((merged.start_seconds - 9.35).abs() < 1e-6);
        assert!((merged.end_seconds - 14.6).abs() < 1e-6);

        // Selected multi-cue range wins over active cue
        let sel = resolve_cue_timing(CueTimingInput {
            selected_range: Some(CueBounds { start_seconds: 2.0, end_seconds: 8.0 }),
            active_cue: Some(all[0]),
            all_cues: &all,
            live_sub_start: None,
            live_sub_end: None,
            sub_offset_ms: 0.0,
            pad_start_ms: 100,
            pad_end_ms: 200,
            duration_seconds: 20.0,
            fallback_position_seconds: 5.0,
        });
        assert!((sel.start_seconds - 1.9).abs() < 1e-6);
        assert!((sel.end_seconds - 8.2).abs() < 1e-6);

        // Live libmpv sub-start/sub-end fallback clamps to 0
        let live = resolve_cue_timing(CueTimingInput {
            selected_range: None,
            active_cue: None,
            all_cues: &[],
            live_sub_start: Some(0.05),
            live_sub_end: Some(2.0),
            sub_offset_ms: 0.0,
            pad_start_ms: 200,
            pad_end_ms: 300,
            duration_seconds: 10.0,
            fallback_position_seconds: 1.0,
        });
        assert_eq!(live.start_seconds, 0.0);
        assert!((live.end_seconds - 2.3).abs() < 1e-6);
    }

    #[test]
    fn builds_safe_ffmpeg_audio_and_avif_arguments() {
        let mp3 = build_audio_clip_args(
            Path::new("/anime/ep 01; rm -rf.mkv"),
            12.345,
            15.845,
            1,
            CueAudioFormat::Mp3,
            Path::new("/tmp/out.mp3"),
        )
        .unwrap();
        assert!(mp3.contains(&"-map".to_string()));
        assert!(mp3.contains(&"0:a:1".to_string()));
        assert!(mp3.contains(&"libmp3lame".to_string()));
        assert!(mp3.contains(&"/anime/ep 01; rm -rf.mkv".to_string()));

        let opus = build_audio_clip_args(
            Path::new("/anime/ep01.mkv"),
            0.0,
            40.0, // capped to 30s
            0,
            CueAudioFormat::Opus,
            Path::new("/tmp/out.opus"),
        )
        .unwrap();
        assert!(opus.contains(&"libopus".to_string()));
        assert!(opus.contains(&"30.000".to_string()));

        let avif = build_animated_avif_args(
            Path::new("/anime/ep01.mkv"),
            1.0,
            20.0, // capped to max_duration_sec=6
            10,
            640,
            6,
            Path::new("/tmp/out.avif"),
        )
        .unwrap();
        assert!(avif.contains(&"libsvtav1".to_string()));
        assert!(avif.contains(&"6.000".to_string()));
        assert!(avif.iter().any(|a| a.contains("fps=10,scale='min(640,iw)'")));
    }

    #[test]
    fn watch_mining_settings_roundtrip_in_sqlite_settings() {
        let mut conn = Connection::open_in_memory().unwrap();
        crate::db::schema::initialize_or_migrate(&mut conn).unwrap();
        let def = WatchMiningSettings::load(&conn).unwrap();
        assert_eq!(def.audio_pad_start_ms, 150);
        assert_eq!(def.audio_pad_end_ms, 250);
        assert_eq!(def.audio_format, CueAudioFormat::Mp3);
        assert_eq!(def.screenshot_mode, ScreenshotMode::Webp);

        let updated = WatchMiningSettings {
            audio_pad_start_ms: 200,
            audio_pad_end_ms: 400,
            audio_format: CueAudioFormat::Opus,
            screenshot_mode: ScreenshotMode::AnimatedAvif,
            animated_avif_fps: 12,
            animated_avif_max_width: 720,
            animated_avif_max_duration_sec: 5,
            picture_field: Some("Image".into()),
            sentence_audio_field: Some("SentenceAudio".into()),
            sentence_field: Some("Sentence".into()),
            update_last_card_overwrite: true,
        };
        updated.save(&conn, "dev-test").unwrap();
        let loaded = WatchMiningSettings::load(&conn).unwrap();
        assert_eq!(loaded, updated);
    }
}

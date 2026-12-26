use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

use rusqlite::{params, Connection, OpenFlags, OptionalExtension};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::db::library::create_work;
use crate::db::models::{CreateWorkInput, MediaCategory, TrackingStatus, WorkStatus};
use crate::db::DbError;
use crate::telemetry::config::load_telemetry_config;
use crate::telemetry::rollups::invalidate_rollup_date;
use crate::telemetry::text_cleaner::{clean_text_for_stats, sentence_normalized_hash};
use crate::telemetry::time::{logical_stats_date_str, parse_tz};

#[derive(Debug, Clone)]
pub(crate) struct GsmRawLine {
    external_id: String,
    game_name: String,
    line_text: String,
    timestamp_ms: i64,
    note_ids: Vec<i64>,
}

pub(crate) fn compute_gsm_active_seconds(sorted_timestamps_ms: &[i64]) -> f64 {
    if sorted_timestamps_ms.is_empty() {
        return 0.0;
    }
    let mut active_secs = 3.0f64;
    for pair in sorted_timestamps_ms.windows(2) {
        let delta_s = ((pair[1] - pair[0]).max(0) as f64) / 1000.0;
        // Cap single-line pause at 45s so AFK gaps inside a session don't inflate time.
        active_secs += delta_s.min(45.0);
    }
    active_secs
}

#[derive(Default)]
struct GsmGameAccum {
    line_count: usize,
    already_imported_count: usize,
    mined_line_count: usize,
    total_chars: i64,
    first_date: String,
    last_date: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GsmWorkCandidate {
    pub game_name: String,
    pub line_count: usize,
    pub already_imported_count: usize,
    pub mined_line_count: usize,
    pub total_chars: i64,
    pub first_date: String,
    pub last_date: String,
    pub matched_work_uid: Option<String>,
    pub matched_work_title: Option<String>,
    pub suggested_category: MediaCategory,
    pub suggested_subcategory: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GsmImportPreview {
    pub total_lines: usize,
    pub new_lines: usize,
    pub already_imported_lines: usize,
    pub mined_lines: usize,
    pub first_date: Option<String>,
    pub last_date: Option<String>,
    pub works: Vec<GsmWorkCandidate>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GsmWorkMappingInput {
    pub game_name: String,
    #[serde(default)]
    pub target_work_uid: Option<String>,
    #[serde(default)]
    pub create_title: Option<String>,
    #[serde(default)]
    pub category: Option<MediaCategory>,
    #[serde(default)]
    pub subcategory: Option<String>,
    #[serde(default)]
    pub skip: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GsmImportApplyRequest {
    pub db_path: Option<String>,
    #[serde(default)]
    pub db_base64: Option<String>,
    pub mappings: Vec<GsmWorkMappingInput>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GsmImportResult {
    pub works_created: usize,
    pub sessions_created: usize,
    pub sentences_imported: usize,
    pub duplicates_skipped: usize,
    pub mining_links_created: usize,
    pub invalidated_dates: Vec<String>,
}

fn parse_gsm_timestamp_ms(val: &rusqlite::types::ValueRef<'_>) -> Option<i64> {
    match val {
        rusqlite::types::ValueRef::Integer(i) => {
            if *i <= 0 {
                None
            } else if *i < 10_000_000_000 {
                Some(*i * 1000)
            } else {
                Some(*i)
            }
        }
        rusqlite::types::ValueRef::Real(f) => {
            if !f.is_finite() || *f <= 0.0 {
                None
            } else if *f < 10_000_000_000.0 {
                Some((*f * 1000.0).round() as i64)
            } else {
                Some(f.round() as i64)
            }
        }
        rusqlite::types::ValueRef::Text(bytes) => {
            let s = std::str::from_utf8(bytes).ok()?.trim();
            if s.is_empty() {
                return None;
            }
            if let Ok(num) = s.parse::<f64>() {
                if num > 0.0 {
                    return Some(if num < 10_000_000_000.0 {
                        (num * 1000.0).round() as i64
                    } else {
                        num.round() as i64
                    });
                }
            }
            if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(s) {
                return Some(dt.timestamp_millis());
            }
            if let Ok(ndt) = chrono::NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S") {
                return Some(ndt.and_utc().timestamp_millis());
            }
            if let Ok(ndt) = chrono::NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S%.f") {
                return Some(ndt.and_utc().timestamp_millis());
            }
            None
        }
        _ => None,
    }
}

fn parse_note_ids_field(raw: Option<String>) -> Vec<i64> {
    let Some(text) = raw else {
        return Vec::new();
    };
    let trimmed = text.trim();
    if trimmed.is_empty() || trimmed == "[]" || trimmed == "null" {
        return Vec::new();
    }
    if let Ok(vec_i64) = serde_json::from_str::<Vec<i64>>(trimmed) {
        return vec_i64.into_iter().filter(|&n| n > 0).collect();
    }
    if let Ok(vec_str) = serde_json::from_str::<Vec<String>>(trimmed) {
        return vec_str
            .into_iter()
            .filter_map(|s| s.trim().parse::<i64>().ok())
            .filter(|&n| n > 0)
            .collect();
    }
    trimmed
        .trim_matches(|c| c == '[' || c == ']')
        .split([',', ';', ' '])
        .filter_map(|tok| tok.trim().trim_matches('"').parse::<i64>().ok())
        .filter(|&n| n > 0)
        .collect()
}

fn read_gsm_lines_from_path(path: &Path) -> Result<Vec<GsmRawLine>, DbError> {
    if !path.exists() {
        return Err(DbError::NotFound(format!(
            "GSM database not found at '{}'",
            path.display()
        )));
    }
    let conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;

    // Inspect game_lines table columns dynamically to handle GSM schema versions gracefully.
    let mut col_stmt = conn.prepare("PRAGMA table_info(game_lines)")?;
    let cols: Vec<String> = col_stmt
        .query_map([], |r| r.get::<_, String>(1))?
        .collect::<Result<Vec<_>, _>>()?;
    if cols.is_empty() {
        return Err(DbError::Validation(
            "Selected SQLite file does not contain a 'game_lines' table".into(),
        ));
    }

    let find_col = |candidates: &[&str]| -> Option<String> {
        for cand in candidates {
            if let Some(found) = cols.iter().find(|c| c.eq_ignore_ascii_case(cand)) {
                return Some(found.clone());
            }
        }
        None
    };

    let text_col = find_col(&["line_text", "text", "sentence", "line"]).ok_or_else(|| {
        DbError::Validation("GSM game_lines table is missing a text column (line_text)".into())
    })?;
    let game_col = find_col(&["game_name", "game", "title", "media_name"])
        .unwrap_or_else(|| "'Unknown Game'".to_string());
    let id_col = find_col(&["id", "line_id", "uid"]);
    let ts_col = find_col(&["timestamp", "timestamp_ms", "created_at", "time"]);
    let note_ids_col = find_col(&["note_ids", "anki_note_ids", "note_id", "anki_note_id"]);

    let id_expr = id_col
        .map(|c| format!("CAST(\"{c}\" AS TEXT)"))
        .unwrap_or_else(|| "CAST(rowid AS TEXT)".to_string());
    let game_expr = if game_col.starts_with('\'') {
        game_col
    } else {
        format!("COALESCE(NULLIF(TRIM(\"{game_col}\"), ''), 'Unknown Game')")
    };
    let ts_expr = ts_col
        .map(|c| format!("\"{c}\""))
        .unwrap_or_else(|| "NULL".to_string());
    let notes_expr = note_ids_col
        .map(|c| format!("CAST(\"{c}\" AS TEXT)"))
        .unwrap_or_else(|| "NULL".to_string());

    let sql = format!(
        "SELECT {id_expr}, {game_expr}, \"{text_col}\", {ts_expr}, {notes_expr}
         FROM game_lines
         WHERE \"{text_col}\" IS NOT NULL AND length(trim(\"{text_col}\")) > 0"
    );

    let mut stmt = conn.prepare(&sql)?;
    let now_ms = chrono::Utc::now().timestamp_millis();
    let mut out = Vec::new();
    let rows = stmt.query_map([], |r| {
        let ext_id: String = r.get::<_, Option<String>>(0)?.unwrap_or_default();
        let game_name: String = r.get(1)?;
        let line_text: String = r.get(2)?;
        let ts_ms = r
            .get_ref(3)
            .ok()
            .and_then(|vr| parse_gsm_timestamp_ms(&vr))
            .unwrap_or(now_ms);
        let notes_raw: Option<String> = r.get(4)?;
        Ok(GsmRawLine {
            external_id: ext_id,
            game_name: game_name.trim().to_string(),
            line_text: line_text.trim().to_string(),
            timestamp_ms: ts_ms,
            note_ids: parse_note_ids_field(notes_raw),
        })
    })?;

    for row in rows {
        let mut line = row?;
        if line.line_text.is_empty() {
            continue;
        }
        if line.external_id.trim().is_empty() {
            let h = sentence_normalized_hash(&line.line_text);
            line.external_id = format!("{}:{}:{}", line.game_name, line.timestamp_ms, &h[..h.len().min(16)]);
        }
        out.push(line);
    }

    out.sort_by(|a, b| {
        a.game_name
            .cmp(&b.game_name)
            .then_with(|| a.timestamp_ms.cmp(&b.timestamp_ms))
            .then_with(|| a.external_id.cmp(&b.external_id))
    });
    Ok(out)
}

fn with_gsm_source_path<T, F>(
    db_path: Option<&str>,
    db_base64: Option<&str>,
    f: F,
) -> Result<T, DbError>
where
    F: FnOnce(&Path) -> Result<T, DbError>,
{
    if let Some(p) = db_path.map(str::trim).filter(|s| !s.is_empty()) {
        return f(Path::new(p));
    }
    if let Some(b64) = db_base64.map(str::trim).filter(|s| !s.is_empty()) {
        use base64::Engine as _;
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(b64)
            .map_err(|e| DbError::Validation(format!("Invalid GSM database upload: {e}")))?;
        if bytes.len() > 250 * 1024 * 1024 {
            return Err(DbError::Validation(
                "Uploaded GSM database exceeds 250 MB safety limit".into(),
            ));
        }
        let tmp_path = std::env::temp_dir().join(format!("kyaru-gsm-import-{}.db", Uuid::new_v4()));
        std::fs::write(&tmp_path, &bytes)?;
        let res = f(&tmp_path);
        let _ = std::fs::remove_file(&tmp_path);
        return res;
    }
    Err(DbError::Validation(
        "Either dbPath or dbBase64 must be provided to inspect a GSM database".into(),
    ))
}

fn load_existing_gsm_ids(conn: &Connection) -> Result<HashSet<String>, DbError> {
    let mut set = HashSet::new();
    let mut stmt = conn.prepare(
        "SELECT external_line_id FROM reading_events
         WHERE source = 'gsm_import' AND external_line_id IS NOT NULL",
    )?;
    let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
    for r in rows {
        set.insert(r?);
    }
    Ok(set)
}

fn match_existing_work(
    conn: &Connection,
    game_name: &str,
) -> Result<Option<(String, String)>, DbError> {
    let exact: Option<(String, String)> = conn
        .query_row(
            "SELECT uid, title FROM works WHERE LOWER(title) = LOWER(?1) ORDER BY updated_at DESC LIMIT 1",
            params![game_name],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    Ok(exact)
}

pub(crate) fn load_gsm_raw_lines(
    db_path: Option<&str>,
    db_base64: Option<&str>,
) -> Result<Vec<GsmRawLine>, DbError> {
    with_gsm_source_path(db_path, db_base64, read_gsm_lines_from_path)
}

pub fn preview_gsm_import(
    conn: &Connection,
    db_path: Option<&str>,
    db_base64: Option<&str>,
) -> Result<GsmImportPreview, DbError> {
    let lines = load_gsm_raw_lines(db_path, db_base64)?;
    preview_gsm_import_lines(conn, &lines)
}

pub(crate) fn preview_gsm_import_lines(
    conn: &Connection,
    lines: &[GsmRawLine],
) -> Result<GsmImportPreview, DbError> {
    let existing_ids = load_existing_gsm_ids(conn)?;
    let cfg = load_telemetry_config(conn)?;
    let tz = parse_tz(&cfg.timezone_id);
    let extra_re = cfg.compile_extra_regex();

    let mut total_lines = 0usize;
    let mut already_imported_lines = 0usize;
    let mut mined_lines = 0usize;
    let mut global_first: Option<String> = None;
    let mut global_last: Option<String> = None;

    let mut by_game: BTreeMap<String, GsmGameAccum> = BTreeMap::new();

    for line in lines {
        total_lines += 1;
        let is_dup = existing_ids.contains(&line.external_id);
        if is_dup {
            already_imported_lines += 1;
        }
        let is_mined = !line.note_ids.is_empty();
        if is_mined {
            mined_lines += 1;
        }
        let (_, char_count) =
            clean_text_for_stats(&line.line_text, cfg.clamp_repetitions, extra_re.as_ref());
        let ldate = logical_stats_date_str(line.timestamp_ms, tz, cfg.day_rollover_hour);
        if global_first.as_ref().is_none_or(|d| ldate < *d) {
            global_first = Some(ldate.clone());
        }
        if global_last.as_ref().is_none_or(|d| ldate > *d) {
            global_last = Some(ldate.clone());
        }

        let entry = by_game
            .entry(line.game_name.clone())
            .or_insert_with(|| GsmGameAccum {
                first_date: ldate.clone(),
                last_date: ldate.clone(),
                ..Default::default()
            });
        entry.line_count += 1;
        if is_dup {
            entry.already_imported_count += 1;
        }
        if is_mined {
            entry.mined_line_count += 1;
        }
        entry.total_chars += char_count as i64;
        if ldate < entry.first_date {
            entry.first_date = ldate.clone();
        }
        if ldate > entry.last_date {
            entry.last_date = ldate;
        }
    }

    let mut works = Vec::with_capacity(by_game.len());
    for (game_name, acc) in by_game {
        let matched = match_existing_work(conn, &game_name)?;
        works.push(GsmWorkCandidate {
            game_name,
            line_count: acc.line_count,
            already_imported_count: acc.already_imported_count,
            mined_line_count: acc.mined_line_count,
            total_chars: acc.total_chars,
            first_date: acc.first_date,
            last_date: acc.last_date,
            matched_work_uid: matched.as_ref().map(|(u, _)| u.clone()),
            matched_work_title: matched.as_ref().map(|(_, t)| t.clone()),
            suggested_category: MediaCategory::Playing,
            suggested_subcategory: "Game".to_string(),
        });
    }
    works.sort_by_key(|a| std::cmp::Reverse(a.line_count));

    Ok(GsmImportPreview {
        total_lines,
        new_lines: total_lines.saturating_sub(already_imported_lines),
        already_imported_lines,
        mined_lines,
        first_date: global_first,
        last_date: global_last,
        works,
    })
}

pub fn apply_gsm_import_conn(
    conn: &mut Connection,
    device_id: &str,
    req: &GsmImportApplyRequest,
) -> Result<(GsmImportResult, Vec<String>), DbError> {
    let lines = load_gsm_raw_lines(req.db_path.as_deref(), req.db_base64.as_deref())?;
    apply_gsm_import_lines_conn(conn, device_id, &req.mappings, &lines)
}

pub(crate) fn apply_gsm_import_lines_conn(
    conn: &mut Connection,
    device_id: &str,
    mappings: &[GsmWorkMappingInput],
    lines: &[GsmRawLine],
) -> Result<(GsmImportResult, Vec<String>), DbError> {
    let cfg = load_telemetry_config(conn)?;
    let tz = parse_tz(&cfg.timezone_id);
    let extra_re = cfg.compile_extra_regex();
    let existing_ids = load_existing_gsm_ids(conn)?;

    let mapping_by_game: HashMap<String, &GsmWorkMappingInput> = mappings
        .iter()
        .map(|m| (m.game_name.clone(), m))
        .collect();

    let mut works_created = 0usize;
    let mut resolved_works: HashMap<String, (i64, String, MediaCategory)> = HashMap::new();

    // First resolve or scaffold all mapped works cleanly.
    for m in mappings {
        if m.skip {
            continue;
        }
        if let Some(ref wuid) = m.target_work_uid {
            let trimmed = wuid.trim();
            if !trimmed.is_empty() {
                let found: (i64, String, String) = conn
                    .query_row(
                        "SELECT id, uid, category FROM works WHERE uid = ?1",
                        params![trimmed],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                    )
                    .optional()?
                    .ok_or_else(|| {
                        DbError::NotFound(format!("Mapped work '{trimmed}' not found"))
                    })?;
                let cat = MediaCategory::from_db(&found.2).unwrap_or(MediaCategory::Playing);
                resolved_works.insert(m.game_name.clone(), (found.0, found.1, cat));
                continue;
            }
        }

        let title = m
            .create_title
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(m.game_name.as_str());

        if let Some((wid, wuid, cat_str)) = conn
            .query_row(
                "SELECT id, uid, category FROM works WHERE LOWER(title) = LOWER(?1) LIMIT 1",
                params![title],
                |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)),
            )
            .optional()?
        {
            let cat = MediaCategory::from_db(&cat_str).unwrap_or(MediaCategory::Playing);
            resolved_works.insert(m.game_name.clone(), (wid, wuid, cat));
        } else {
            let subcat = m
                .subcategory
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("Game")
                .to_string();
            let cat = m.category.unwrap_or_else(|| {
                MediaCategory::infer_default_from_subcategory(&subcat)
                    .unwrap_or(MediaCategory::Playing)
            });
            let created = create_work(
                conn,
                device_id,
                CreateWorkInput {
                    title: title.to_string(),
                    variant: String::new(),
                    category: cat,
                    subcategory: subcat,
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
            works_created += 1;
            resolved_works.insert(
                m.game_name.clone(),
                (created.work.id, created.work.uid, created.work.category),
            );
        }
    }

    // Group non-duplicate lines by (game_name, logical_date, session_gap).
    let gap_ms = (cfg.session_gap_seconds.max(60.0) as i64) * 1000;
    let mut sessions_created = 0usize;
    let mut sentences_imported = 0usize;
    let mut duplicates_skipped = 0usize;
    let mut mining_links_created = 0usize;
    let mut invalidated_dates: HashSet<String> = HashSet::new();
    let mut to_tokenize: Vec<String> = Vec::new();

    // Organize lines per game so session splitting is strictly chronological within each work.
    let mut lines_by_game: HashMap<String, Vec<&GsmRawLine>> = HashMap::new();
    for line in lines {
        if let Some(m) = mapping_by_game.get(&line.game_name) {
            if m.skip {
                continue;
            }
        }
        if !resolved_works.contains_key(&line.game_name) {
            continue;
        }
        if existing_ids.contains(&line.external_id) {
            duplicates_skipped += 1;
            continue;
        }
        lines_by_game
            .entry(line.game_name.clone())
            .or_default()
            .push(line);
    }

    let now_ms = chrono::Utc::now().timestamp_millis();
    let tx = conn.transaction()?;

    for (game_name, mut game_lines) in lines_by_game {
        let Some(&(work_id, ref work_uid, work_cat)) = resolved_works.get(&game_name) else {
            continue;
        };
        game_lines.sort_by_key(|l| l.timestamp_ms);

        // Split into sessions whenever logical_date changes or gap > session_gap_seconds.
        let mut chunks: Vec<Vec<&GsmRawLine>> = Vec::new();
        for line in game_lines {
            let ldate = logical_stats_date_str(line.timestamp_ms, tz, cfg.day_rollover_hour);
            let start_new = match chunks.last().and_then(|c| c.last()) {
                None => true,
                Some(prev) => {
                    let prev_date =
                        logical_stats_date_str(prev.timestamp_ms, tz, cfg.day_rollover_hour);
                    prev_date != ldate || (line.timestamp_ms - prev.timestamp_ms) > gap_ms
                }
            };
            if start_new {
                chunks.push(vec![line]);
            } else if let Some(cur) = chunks.last_mut() {
                cur.push(line);
            }
        }

        for chunk in chunks {
            if chunk.is_empty() {
                continue;
            }
            let first_ts = chunk.first().unwrap().timestamp_ms;
            let last_ts = chunk.last().unwrap().timestamp_ms;
            let anchor_date = logical_stats_date_str(first_ts, tz, cfg.day_rollover_hour);
            let sess_uid = Uuid::new_v4().to_string();

            // Estimate active reading seconds using capped inter-line deltas (matching GSM AFK cap).
            let timestamps: Vec<i64> = chunk.iter().map(|l| l.timestamp_ms).collect();
            let active_secs = compute_gsm_active_seconds(&timestamps);
            let mut total_chars = 0i64;
            let mut mined_cnt = 0i64;

            for line in &chunk {
                let (_, cc) = clean_text_for_stats(
                    &line.line_text,
                    cfg.clamp_repetitions,
                    extra_re.as_ref(),
                );
                total_chars += cc as i64;
                if !line.note_ids.is_empty() {
                    mined_cnt += line.note_ids.len() as i64;
                }
            }

            tx.execute(
                "INSERT INTO sessions (
                    uid, work_id, work_uid, source, source_external_id, category,
                    started_at_ms, ended_at_ms, anchor_date, date_precision,
                    active_reading_seconds, lookup_seconds, raw_seconds, media_duration_seconds,
                    characters_read, pages_read, lines_count, lookups_count, cards_mined,
                    notes, is_event_backed, updated_at, updated_by_device_id
                ) VALUES (?1, ?2, ?3, 'gsm_import', '', ?4, ?5, ?6, ?7, 'day', ?8, 0.0, ?8, 0.0, ?9, 0, ?10, 0, ?11, 'Imported from GameSentenceMiner (gsm.db)', 1, ?12, ?13)",
                params![
                    sess_uid,
                    work_id,
                    work_uid,
                    work_cat.as_str(),
                    first_ts,
                    last_ts,
                    anchor_date,
                    active_secs,
                    total_chars,
                    chunk.len() as i64,
                    mined_cnt,
                    now_ms,
                    device_id,
                ],
            )?;
            sessions_created += 1;
            invalidated_dates.insert(anchor_date.clone());

            for line in chunk {
                let (_, cc) = clean_text_for_stats(
                    &line.line_text,
                    cfg.clamp_repetitions,
                    extra_re.as_ref(),
                );
                let ldate = logical_stats_date_str(line.timestamp_ms, tz, cfg.day_rollover_hour);
                let ev_uid = Uuid::new_v4().to_string();
                let norm_hash = sentence_normalized_hash(&line.line_text);
                let first_note_id = line.note_ids.first().copied();
                let tokenized_flag = if cc == 0 { 1 } else { 0 };

                let inserted = tx.execute(
                    "INSERT OR IGNORE INTO reading_events (
                        uid, session_uid, work_id, unit_id, timestamp_ms, logical_date,
                        raw_text, cleaned_char_count, pages_delta, media_position_ms, revision,
                        tokenized, source, external_line_id, normalized_hash, anki_note_id
                    ) VALUES (?1, ?2, ?3, NULL, ?4, ?5, ?6, ?7, 0, NULL, 1, ?8, 'gsm_import', ?9, ?10, ?11)",
                    params![
                        ev_uid,
                        sess_uid,
                        work_id,
                        line.timestamp_ms,
                        ldate,
                        line.line_text,
                        cc as i64,
                        tokenized_flag,
                        line.external_id,
                        norm_hash,
                        first_note_id,
                    ],
                )?;

                if inserted == 0 {
                    duplicates_skipped += 1;
                    continue;
                }
                sentences_imported += 1;
                if tokenized_flag == 0 {
                    to_tokenize.push(ev_uid.clone());
                }

                for &nid in &line.note_ids {
                    let me_uid = Uuid::new_v4().to_string();
                    tx.execute(
                        "INSERT INTO mining_events (
                            uid, session_uid, work_id, unit_id, reading_event_uid,
                            anki_note_id, headword, has_audio, has_screenshot, timestamp_ms, logical_date
                        ) VALUES (?1, ?2, ?3, NULL, ?4, ?5, '', 0, 0, ?6, ?7)",
                        params![
                            me_uid,
                            sess_uid,
                            work_id,
                            ev_uid,
                            nid,
                            line.timestamp_ms,
                            ldate,
                        ],
                    )?;
                    mining_links_created += 1;
                }
            }
        }
    }

    let mut dates_vec: Vec<String> = invalidated_dates.into_iter().collect();
    dates_vec.sort();
    for d in &dates_vec {
        invalidate_rollup_date(&tx, d)?;
    }

    tx.commit()?;

    Ok((
        GsmImportResult {
            works_created,
            sessions_created,
            sentences_imported,
            duplicates_skipped,
            mining_links_created,
            invalidated_dates: dates_vec,
        },
        to_tokenize,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::schema::initialize_or_migrate;
    use tempfile::tempdir;

    #[test]
    fn gsm_import_is_idempotent_and_preserves_anki_links() {
        let dir = tempdir().unwrap();
        let gsm_path = dir.path().join("gsm.db");
        {
            let gsm_conn = Connection::open(&gsm_path).unwrap();
            gsm_conn
                .execute_batch(
                    "CREATE TABLE game_lines (
                        id TEXT PRIMARY KEY,
                        game_name TEXT,
                        line_text TEXT,
                        timestamp REAL,
                        note_ids TEXT
                    );",
                )
                .unwrap();
            gsm_conn
                .execute(
                    "INSERT INTO game_lines (id, game_name, line_text, timestamp, note_ids)
                     VALUES
                       ('line-1', 'Persona 5 Royal', '怪盗団の予告状が届いた。', 1733990400.0, '[1733990401000]'),
                       ('line-2', 'Persona 5 Royal', '今夜、パレスに潜入するぞ！', 1733990415.0, '[]')",
                    [],
                )
                .unwrap();
        }

        let mut conn = Connection::open_in_memory().unwrap();
        conn.pragma_update(None, "foreign_keys", "ON").unwrap();
        initialize_or_migrate(&mut conn).unwrap();

        let gsm_path_str = gsm_path.to_string_lossy().to_string();
        let preview = preview_gsm_import(&conn, Some(&gsm_path_str), None).unwrap();
        assert_eq!(preview.total_lines, 2);
        assert_eq!(preview.new_lines, 2);
        assert_eq!(preview.mined_lines, 1);
        assert_eq!(preview.works.len(), 1);
        assert_eq!(preview.works[0].game_name, "Persona 5 Royal");

        let req = GsmImportApplyRequest {
            db_path: Some(gsm_path_str.clone()),
            db_base64: None,
            mappings: vec![GsmWorkMappingInput {
                game_name: "Persona 5 Royal".into(),
                target_work_uid: None,
                create_title: None,
                category: Some(MediaCategory::Playing),
                subcategory: Some("Game".into()),
                skip: false,
            }],
        };

        let (res1, to_tok1) = apply_gsm_import_conn(&mut conn, "dev", &req).unwrap();
        assert_eq!(res1.works_created, 1);
        assert_eq!(res1.sessions_created, 1);
        assert_eq!(res1.sentences_imported, 2);
        assert_eq!(res1.mining_links_created, 1);
        assert_eq!(to_tok1.len(), 2);

        // Re-importing the exact same gsm.db must skip all duplicates cleanly
        let preview2 = preview_gsm_import(&conn, Some(&gsm_path_str), None).unwrap();
        assert_eq!(preview2.new_lines, 0);
        assert_eq!(preview2.already_imported_lines, 2);

        let (res2, _) = apply_gsm_import_conn(&mut conn, "dev", &req).unwrap();
        assert_eq!(res2.sentences_imported, 0);
        assert_eq!(res2.duplicates_skipped, 2);
    }

    #[test]
    fn gsm_import_infers_category_from_subcategory_when_omitted_and_respects_explicit_override() {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.pragma_update(None, "foreign_keys", "ON").unwrap();
        initialize_or_migrate(&mut conn).unwrap();

        let lines = vec![
            GsmRawLine {
                external_id: "g1".into(),
                game_name: "VideoGameTitle".into(),
                line_text: "冒険が始まる。".into(),
                timestamp_ms: 1733990400000,
                note_ids: vec![],
            },
            GsmRawLine {
                external_id: "g2".into(),
                game_name: "AnimeTitle".into(),
                line_text: "次のエピソードへ。".into(),
                timestamp_ms: 1733990500000,
                note_ids: vec![],
            },
            GsmRawLine {
                external_id: "g3".into(),
                game_name: "OverrideVN".into(),
                line_text: "選択肢を選ぶ。".into(),
                timestamp_ms: 1733990600000,
                note_ids: vec![],
            },
        ];

        let mappings = vec![
            GsmWorkMappingInput {
                game_name: "VideoGameTitle".into(),
                target_work_uid: None,
                create_title: None,
                category: None,
                subcategory: Some("Video Game".into()),
                skip: false,
            },
            GsmWorkMappingInput {
                game_name: "AnimeTitle".into(),
                target_work_uid: None,
                create_title: None,
                category: None,
                subcategory: Some("Anime".into()),
                skip: false,
            },
            GsmWorkMappingInput {
                game_name: "OverrideVN".into(),
                target_work_uid: None,
                create_title: None,
                category: Some(MediaCategory::Reading),
                subcategory: Some("Visual Novel".into()),
                skip: false,
            },
        ];

        let (res, _) = apply_gsm_import_lines_conn(&mut conn, "dev", &mappings, &lines).unwrap();
        assert_eq!(res.works_created, 3);

        let fetch_cat = |title: &str| -> String {
            conn.query_row(
                "SELECT category FROM works WHERE title = ?1",
                params![title],
                |r| r.get(0),
            )
            .unwrap()
        };
        assert_eq!(fetch_cat("VideoGameTitle"), "Playing");
        assert_eq!(fetch_cat("AnimeTitle"), "Watching");
        assert_eq!(fetch_cat("OverrideVN"), "Reading");
    }
}

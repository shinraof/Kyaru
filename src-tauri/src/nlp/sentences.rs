use std::collections::{HashMap, HashSet};

use rusqlite::{params, types::Value, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::db::models::MediaCategory;
use crate::db::DbError;
use crate::telemetry::config::{load_telemetry_config, TelemetryConfig};
use crate::telemetry::rollups::invalidate_rollup_date;

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SentenceSearchRequest {
    #[serde(default)]
    pub query: Option<String>,
    #[serde(default)]
    pub uids: Option<Vec<String>>,
    #[serde(default)]
    pub category: Option<String>,
    #[serde(default)]
    pub subcategory: Option<String>,
    #[serde(default)]
    pub work_uid: Option<String>,
    #[serde(default)]
    pub unit_uid: Option<String>,
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default)]
    pub date_from: Option<String>,
    #[serde(default)]
    pub date_to: Option<String>,
    #[serde(default)]
    pub mined_filter: Option<String>,
    #[serde(default)]
    pub readability_bucket: Option<String>,
    #[serde(default)]
    pub kanji_char: Option<String>,
    #[serde(default)]
    pub word_headword: Option<String>,
    #[serde(default)]
    pub word_reading: Option<String>,
    #[serde(default)]
    pub familiarity_min_occurrences: Option<i64>,
    #[serde(default)]
    pub sort_by: Option<String>,
    #[serde(default)]
    pub limit: Option<usize>,
    #[serde(default)]
    pub offset: Option<usize>,
    #[serde(default)]
    pub include_summary: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SentenceWordHint {
    pub headword: String,
    pub reading: String,
    pub pos: String,
    pub lookup_count: i64,
    pub occurrence_count: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SentenceRecord {
    pub uid: String,
    pub session_uid: String,
    pub work_uid: String,
    pub work_title: String,
    pub work_category: String,
    pub work_subcategory: String,
    pub unit_uid: Option<String>,
    pub unit_label: Option<String>,
    pub timestamp_ms: i64,
    pub logical_date: String,
    pub raw_text: String,
    pub cleaned_char_count: i64,
    pub source: String,
    pub tokenized: bool,
    pub unique_word_count: i64,
    pub known_word_count: i64,
    pub unknown_word_count: i64,
    pub readability_bucket: String,
    pub is_mined: bool,
    pub anki_note_ids: Vec<i64>,
    pub unknown_words: Vec<SentenceWordHint>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SentenceSearchResponse {
    pub total_count: i64,
    pub total_chars: i64,
    pub mined_count: i64,
    pub i1_count: i64,
    pub search_mode: String,
    pub items: Vec<SentenceRecord>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SentenceContextLine {
    pub uid: String,
    pub timestamp_ms: i64,
    pub logical_date: String,
    pub raw_text: String,
    pub cleaned_char_count: i64,
    pub is_mined: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SentenceContextResponse {
    pub target: SentenceRecord,
    pub before: Vec<SentenceContextLine>,
    pub after: Vec<SentenceContextLine>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComprehensionQueryRequest {
    #[serde(default)]
    pub work_uid: Option<String>,
    #[serde(default)]
    pub familiarity_min_occurrences: Option<i64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkComprehensionRow {
    pub work_uid: String,
    pub work_title: String,
    pub subcategory: String,
    pub tokenized_sentences: i64,
    pub i0_count: i64,
    pub i1_count: i64,
    #[serde(rename = "i23Count")]
    pub i2_3_count: i64,
    pub i4_plus_count: i64,
    pub comprehensible_pct: f64,
    pub avg_unknown_words: f64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DailyComprehensionPoint {
    pub logical_date: String,
    pub tokenized_sentences: i64,
    pub i0_count: i64,
    pub i1_count: i64,
    pub comprehensible_pct: f64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ComprehensionSummary {
    pub total_sentences: i64,
    pub tokenized_sentences: i64,
    pub untokenized_sentences: i64,
    pub i0_count: i64,
    pub i1_count: i64,
    #[serde(rename = "i23Count")]
    pub i2_3_count: i64,
    pub i4_plus_count: i64,
    pub i0_pct: f64,
    pub i1_pct: f64,
    pub comprehensible_pct: f64,
    pub avg_unknown_words: f64,
    pub by_work: Vec<WorkComprehensionRow>,
    pub daily_trend: Vec<DailyComprehensionPoint>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SentenceCleanupPreviewRequest {
    pub preset: String,
    #[serde(default)]
    pub work_uid: Option<String>,
    #[serde(default)]
    pub max_chars: Option<i64>,
    #[serde(default)]
    pub window_seconds: Option<i64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SentenceCleanupSample {
    pub uid: String,
    pub work_title: String,
    pub logical_date: String,
    pub raw_text: String,
    pub cleaned_char_count: i64,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SentenceCleanupPreviewResponse {
    pub preset: String,
    pub matching_count: usize,
    pub total_chars_removed: i64,
    pub affected_sessions: usize,
    pub matching_uids: Vec<String>,
    pub samples: Vec<SentenceCleanupSample>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BulkSentenceActionRequest {
    pub action: String,
    pub sentence_uids: Vec<String>,
    #[serde(default)]
    pub target_work_uid: Option<String>,
    #[serde(default)]
    pub target_unit_uid: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BulkSentenceActionResult {
    pub affected_sentences: usize,
    pub affected_sessions: usize,
    pub invalidated_dates: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SentenceExportRequest {
    #[serde(default)]
    pub filter: SentenceSearchRequest,
    #[serde(default)]
    pub selected_uids: Option<Vec<String>>,
    pub format: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SentenceExportResponse {
    pub filename: String,
    pub mime_type: String,
    pub row_count: usize,
    pub content: String,
}

fn known_word_predicate(familiarity_min_occurrences: Option<i64>) -> String {
    match familiarity_min_occurrences.filter(|&n| n > 0) {
        Some(n) => format!(
            "(w.in_anki = 1 OR EXISTS (SELECT 1 FROM word_stats_cache wsc WHERE wsc.word_id = w.id AND wsc.occurrence_count >= {n} AND wsc.lookup_count = 0))"
        ),
        None => "w.in_anki = 1".to_string(),
    }
}

fn known_word_predicate_with_joined_wsc(familiarity_min_occurrences: Option<i64>) -> String {
    match familiarity_min_occurrences.filter(|&n| n > 0) {
        Some(n) => format!(
            "(w.in_anki = 1 OR (COALESCE(wsc.occurrence_count, 0) >= {n} AND COALESCE(wsc.lookup_count, 0) = 0))"
        ),
        None => "w.in_anki = 1".to_string(),
    }
}

pub fn classify_readability_bucket(tokenized: bool, unknown_words: i64) -> &'static str {
    if !tokenized {
        "untokenized"
    } else if unknown_words <= 0 {
        "i0"
    } else if unknown_words == 1 {
        "i1"
    } else if unknown_words <= 3 {
        "i2_3"
    } else {
        "i4_plus"
    }
}

fn escape_fts5_phrase(raw: &str) -> String {
    let escaped = raw.replace('"', "\"\"");
    format!("\"{escaped}\"")
}

fn load_anki_note_ids_for_uids(
    conn: &Connection,
    uids: &[String],
    direct_notes: &HashMap<String, Option<i64>>,
) -> Result<HashMap<String, Vec<i64>>, DbError> {
    let mut map: HashMap<String, Vec<i64>> = HashMap::new();
    for uid in uids {
        if let Some(Some(nid)) = direct_notes.get(uid) {
            map.entry(uid.clone()).or_default().push(*nid);
        }
    }
    if uids.is_empty() {
        return Ok(map);
    }

    let placeholders = (1..=uids.len())
        .map(|i| format!("?{i}"))
        .collect::<Vec<_>>()
        .join(", ");
    let sql = format!(
        "SELECT reading_event_uid, anki_note_id
         FROM mining_events
         WHERE reading_event_uid IN ({placeholders}) AND anki_note_id IS NOT NULL"
    );
    let mut stmt = conn.prepare(&sql)?;
    let vals: Vec<Value> = uids.iter().cloned().map(Value::Text).collect();
    let rows = stmt.query_map(rusqlite::params_from_iter(vals), |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
    })?;
    for r in rows {
        let (uid, nid) = r?;
        let entry = map.entry(uid).or_default();
        if !entry.contains(&nid) {
            entry.push(nid);
        }
    }
    Ok(map)
}

fn load_unknown_words_for_uids(
    conn: &Connection,
    uids: &[String],
    familiarity_min_occurrences: Option<i64>,
) -> Result<HashMap<String, Vec<SentenceWordHint>>, DbError> {
    let mut map: HashMap<String, Vec<SentenceWordHint>> = HashMap::new();
    if uids.is_empty() {
        return Ok(map);
    }
    let known_pred = known_word_predicate_with_joined_wsc(familiarity_min_occurrences);
    let placeholders = (1..=uids.len())
        .map(|i| format!("?{i}"))
        .collect::<Vec<_>>()
        .join(", ");
    let sql = format!(
        "SELECT wo.reading_event_uid, w.headword, w.reading, w.pos,
                COALESCE(wsc.lookup_count, 0), COALESCE(wsc.occurrence_count, 0)
         FROM word_occurrences wo
         JOIN words w ON w.id = wo.word_id
         LEFT JOIN word_stats_cache wsc ON wsc.word_id = w.id
         WHERE wo.reading_event_uid IN ({placeholders})
           AND NOT ({known_pred})
         ORDER BY COALESCE(wsc.lookup_count, 0) DESC, COALESCE(wsc.occurrence_count, 0) ASC, w.headword ASC"
    );
    let mut stmt = conn.prepare(&sql)?;
    let vals: Vec<Value> = uids.iter().cloned().map(Value::Text).collect();
    let rows = stmt.query_map(rusqlite::params_from_iter(vals), |r| {
        Ok((
            r.get::<_, String>(0)?,
            SentenceWordHint {
                headword: r.get(1)?,
                reading: r.get(2)?,
                pos: r.get(3)?,
                lookup_count: r.get(4)?,
                occurrence_count: r.get(5)?,
            },
        ))
    })?;
    for r in rows {
        let (uid, hint) = r?;
        let entry = map.entry(uid).or_default();
        if entry.len() < 12 {
            entry.push(hint);
        }
    }
    Ok(map)
}

pub fn search_sentences(
    conn: &Connection,
    req: &SentenceSearchRequest,
) -> Result<SentenceSearchResponse, DbError> {
    let known_pred = known_word_predicate(req.familiarity_min_occurrences);

    let mut where_clauses: Vec<String> = vec!["length(trim(re.raw_text)) > 0".to_string()];
    let mut bind_values: Vec<Value> = Vec::new();
    let mut next_param = |val: Value| -> String {
        bind_values.push(val);
        format!("?{}", bind_values.len())
    };

    if let Some(ref uids_list) = req.uids {
        let non_empty: Vec<String> = uids_list
            .iter()
            .map(|u| u.trim().to_string())
            .filter(|u| !u.is_empty())
            .collect();
        if !non_empty.is_empty() {
            let placeholders: Vec<String> = non_empty
                .into_iter()
                .map(|u| next_param(Value::Text(u)))
                .collect();
            where_clauses.push(format!("re.uid IN ({})", placeholders.join(", ")));
        }
    }

    if let Some(ref cat) = req.category {
        let trimmed = cat.trim();
        if !trimmed.is_empty() && trimmed != "all" {
            let p = next_param(Value::Text(trimmed.to_string()));
            where_clauses.push(format!("wk.category = {p}"));
        }
    }

    if let Some(ref sub) = req.subcategory {
        let trimmed = sub.trim();
        if !trimmed.is_empty() && trimmed != "all" {
            let p = next_param(Value::Text(trimmed.to_string()));
            where_clauses.push(format!("lower(wk.subcategory) = lower({p})"));
        }
    }

    if let Some(ref wuid) = req.work_uid {
        let trimmed = wuid.trim();
        if !trimmed.is_empty() {
            let p = next_param(Value::Text(trimmed.to_string()));
            where_clauses.push(format!("wk.uid = {p}"));
        }
    }

    if let Some(ref uuid) = req.unit_uid {
        let trimmed = uuid.trim();
        if !trimmed.is_empty() {
            let p = next_param(Value::Text(trimmed.to_string()));
            where_clauses.push(format!("u.uid = {p}"));
        }
    }

    if let Some(ref src) = req.source {
        let trimmed = src.trim();
        if !trimmed.is_empty() && trimmed != "all" {
            let p = next_param(Value::Text(trimmed.to_string()));
            where_clauses.push(format!("re.source = {p}"));
        }
    }

    if let Some(ref df) = req.date_from {
        let trimmed = df.trim();
        if !trimmed.is_empty() {
            let p = next_param(Value::Text(trimmed.to_string()));
            where_clauses.push(format!("re.logical_date >= {p}"));
        }
    }

    if let Some(ref dt) = req.date_to {
        let trimmed = dt.trim();
        if !trimmed.is_empty() {
            let p = next_param(Value::Text(trimmed.to_string()));
            where_clauses.push(format!("re.logical_date <= {p}"));
        }
    }

    // Hybrid multi-term Japanese full-text query:
    // - 3+ chars -> SQLite FTS5 trigram index match
    // - 1 char CJK kanji -> indexed kanji_occurrences UNION partial-indexed untokenized INSTR
    // - 1–2 chars other -> kanji-prefiltered UNION / word_occurrences lemma match / INSTR fallback
    let mut used_fts5 = false;
    let mut used_kanji = false;
    let mut used_substring = false;
    if let Some(ref q) = req.query {
        let terms: Vec<&str> = q
            .split(|c: char| c.is_whitespace() || c == '\u{3000}')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();
        for term in terms {
            let char_len = term.chars().count();
            if char_len >= 3 {
                used_fts5 = true;
                let p = next_param(Value::Text(escape_fts5_phrase(term)));
                where_clauses.push(format!(
                    "re.id IN (SELECT rowid FROM reading_events_fts WHERE reading_events_fts MATCH {p})"
                ));
            } else if char_len == 1
                && term
                    .chars()
                    .next()
                    .is_some_and(super::tokenizer::is_cjk_kanji)
            {
                used_kanji = true;
                let p1 = next_param(Value::Text(term.to_string()));
                let p2 = next_param(Value::Text(term.to_string()));
                where_clauses.push(format!(
                    "re.uid IN (SELECT ko.reading_event_uid FROM kanji k JOIN kanji_occurrences ko ON ko.kanji_id = k.id WHERE k.character = {p1} UNION SELECT re_u.uid FROM reading_events re_u WHERE re_u.tokenized = 0 AND INSTR(re_u.raw_text, {p2}) > 0)"
                ));
            } else {
                used_substring = true;
                if let Some(first_kanji) = term.chars().find(|&c| super::tokenizer::is_cjk_kanji(c))
                {
                    let pk = next_param(Value::Text(first_kanji.to_string()));
                    let p1 = next_param(Value::Text(term.to_string()));
                    let p2 = next_param(Value::Text(term.to_string()));
                    let p3 = next_param(Value::Text(term.to_string()));
                    where_clauses.push(format!(
                        "re.uid IN (SELECT ko.reading_event_uid FROM kanji k JOIN kanji_occurrences ko ON ko.kanji_id = k.id JOIN reading_events re_k ON re_k.uid = ko.reading_event_uid WHERE k.character = {pk} AND INSTR(re_k.raw_text, {p1}) > 0 UNION SELECT wo.reading_event_uid FROM words w JOIN word_occurrences wo ON wo.word_id = w.id WHERE w.headword = {p2} OR w.reading = {p2} UNION SELECT re_u.uid FROM reading_events re_u WHERE re_u.tokenized = 0 AND INSTR(re_u.raw_text, {p3}) > 0)"
                    ));
                } else {
                    let p1 = next_param(Value::Text(term.to_string()));
                    let p2 = next_param(Value::Text(term.to_string()));
                    where_clauses.push(format!(
                        "(INSTR(re.raw_text, {p1}) > 0 OR re.uid IN (SELECT wo.reading_event_uid FROM words w JOIN word_occurrences wo ON wo.word_id = w.id WHERE w.headword = {p2} OR w.reading = {p2}))"
                    ));
                }
            }
        }
    }
    let search_mode = match (used_fts5, used_kanji, used_substring) {
        (true, false, false) => "fts5_trigram",
        (false, true, false) => "kanji_index",
        (false, false, true) => "substring_word",
        (false, false, false) => "browse",
        _ => "hybrid",
    }
    .to_string();

    if let Some(ref kch) = req.kanji_char {
        let trimmed = kch.trim();
        if !trimmed.is_empty() {
            let is_single_kanji = trimmed.chars().count() == 1
                && trimmed
                    .chars()
                    .next()
                    .is_some_and(super::tokenizer::is_cjk_kanji);
            let p1 = next_param(Value::Text(trimmed.to_string()));
            let p2 = next_param(Value::Text(trimmed.to_string()));
            if is_single_kanji {
                where_clauses.push(format!(
                    "re.uid IN (SELECT ko.reading_event_uid FROM kanji k JOIN kanji_occurrences ko ON ko.kanji_id = k.id WHERE k.character = {p1} UNION SELECT re_u.uid FROM reading_events re_u WHERE re_u.tokenized = 0 AND INSTR(re_u.raw_text, {p2}) > 0)"
                ));
            } else {
                where_clauses.push(format!(
                    "(EXISTS (SELECT 1 FROM kanji_occurrences ko JOIN kanji k ON k.id = ko.kanji_id WHERE ko.reading_event_uid = re.uid AND k.character = {p1}) OR INSTR(re.raw_text, {p2}) > 0)"
                ));
            }
        }
    }

    if let Some(ref headword) = req.word_headword {
        let hw = headword.trim();
        if !hw.is_empty() {
            if let Some(ref reading) = req.word_reading {
                let rd = reading.trim();
                if !rd.is_empty() {
                    let p1 = next_param(Value::Text(hw.to_string()));
                    let p2 = next_param(Value::Text(rd.to_string()));
                    where_clauses.push(format!(
                        "EXISTS (SELECT 1 FROM word_occurrences wo JOIN words w ON w.id = wo.word_id WHERE wo.reading_event_uid = re.uid AND w.headword = {p1} AND (w.reading = {p2} OR w.reading = ''))"
                    ));
                } else {
                    let p1 = next_param(Value::Text(hw.to_string()));
                    where_clauses.push(format!(
                        "EXISTS (SELECT 1 FROM word_occurrences wo JOIN words w ON w.id = wo.word_id WHERE wo.reading_event_uid = re.uid AND w.headword = {p1})"
                    ));
                }
            } else {
                let p1 = next_param(Value::Text(hw.to_string()));
                where_clauses.push(format!(
                    "EXISTS (SELECT 1 FROM word_occurrences wo JOIN words w ON w.id = wo.word_id WHERE wo.reading_event_uid = re.uid AND w.headword = {p1})"
                ));
            }
        }
    }

    let mined_expr = "(re.anki_note_id IS NOT NULL OR EXISTS (SELECT 1 FROM mining_events me WHERE me.reading_event_uid = re.uid))";
    match req.mined_filter.as_deref() {
        Some("mined") => where_clauses.push(mined_expr.to_string()),
        Some("unmined") => where_clauses.push(format!("NOT {mined_expr}")),
        _ => {}
    }

    // Separate readability unknown-count filter from base_where so known_cnt is computed once per row.
    let readability_unknown_cond: Option<&'static str> = match req.readability_bucket.as_deref() {
        Some("i0") => {
            where_clauses.push("re.tokenized = 1".to_string());
            Some("unknown_cnt = 0")
        }
        Some("i1") => {
            where_clauses.push("re.tokenized = 1".to_string());
            Some("unknown_cnt = 1")
        }
        Some("i2_3") => {
            where_clauses.push("re.tokenized = 1".to_string());
            Some("unknown_cnt BETWEEN 2 AND 3")
        }
        Some("i4_plus") => {
            where_clauses.push("re.tokenized = 1".to_string());
            Some("unknown_cnt >= 4")
        }
        Some("untokenized") => {
            where_clauses.push("re.tokenized = 0".to_string());
            None
        }
        _ => None,
    };

    let base_where_sql = where_clauses.join(" AND ");
    let include_summary = req.include_summary.unwrap_or(true);

    let (total_count, total_chars, mined_count, i1_count): (i64, i64, i64, i64) = if include_summary
    {
        let summary_readability_where = readability_unknown_cond
            .map(|cond| format!("WHERE {cond}"))
            .unwrap_or_default();
        let summary_sql = format!(
            "WITH base_matched AS (
                SELECT re.uid, re.cleaned_char_count, re.tokenized, re.unique_word_count, re.anki_note_id
                FROM reading_events re
                JOIN works wk ON wk.id = re.work_id
                LEFT JOIN units u ON u.id = re.unit_id
                WHERE {base_where_sql}
             ),
             known_per_ev AS (
                SELECT wo.reading_event_uid AS uid, COUNT(*) AS known_cnt
                FROM word_occurrences wo
                JOIN words w ON w.id = wo.word_id
                WHERE wo.reading_event_uid IN (SELECT uid FROM base_matched WHERE tokenized = 1)
                  AND ({known_pred})
                GROUP BY wo.reading_event_uid
             ),
             scored AS (
                SELECT
                    m.uid,
                    m.cleaned_char_count,
                    m.tokenized,
                    m.anki_note_id,
                    MAX(0, m.unique_word_count - COALESCE(kpe.known_cnt, 0)) AS unknown_cnt
                FROM base_matched m
                LEFT JOIN known_per_ev kpe ON kpe.uid = m.uid
             )
             SELECT
                COUNT(*) AS total_cnt,
                COALESCE(SUM(s.cleaned_char_count), 0) AS total_chars,
                COALESCE(SUM(CASE WHEN (s.anki_note_id IS NOT NULL OR EXISTS (SELECT 1 FROM mining_events me WHERE me.reading_event_uid = s.uid)) THEN 1 ELSE 0 END), 0) AS mined_cnt,
                COALESCE(SUM(CASE WHEN s.tokenized = 1 AND s.unknown_cnt = 1 THEN 1 ELSE 0 END), 0) AS i1_cnt
             FROM scored s
             {summary_readability_where}"
        );
        conn.query_row(
            &summary_sql,
            rusqlite::params_from_iter(bind_values.clone()),
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )?
    } else {
        (0, 0, 0, 0)
    };

    let needs_unknown_for_sort = matches!(req.sort_by.as_deref(), Some("easiest") | Some("i1_first"));
    let needs_pre_limit_scoring = readability_unknown_cond.is_some() || needs_unknown_for_sort;

    let limit = req.limit.unwrap_or(100).clamp(1, 500) as i64;
    let offset = req.offset.unwrap_or(0) as i64;
    let p_limit = format!("?{}", bind_values.len() + 1);
    let p_offset = format!("?{}", bind_values.len() + 2);
    let mut page_binds = bind_values;
    page_binds.push(Value::Integer(limit));
    page_binds.push(Value::Integer(offset));

    let page_sql = if !needs_pre_limit_scoring {
        let (inner_order_sql, outer_order_sql) = match req.sort_by.as_deref() {
            Some("oldest") => ("re.timestamp_ms ASC, re.id ASC", "p.timestamp_ms ASC, p.re_id ASC"),
            Some("longest") => (
                "re.cleaned_char_count DESC, re.timestamp_ms DESC",
                "p.cleaned_char_count DESC, p.timestamp_ms DESC",
            ),
            _ => (
                "re.timestamp_ms DESC, re.id DESC",
                "p.timestamp_ms DESC, p.re_id DESC",
            ),
        };
        format!(
            "WITH page_rows AS MATERIALIZED (
                SELECT
                    re.id AS re_id,
                    re.uid,
                    re.session_uid,
                    wk.uid AS work_uid,
                    wk.title AS work_title,
                    wk.category AS work_category,
                    wk.subcategory AS work_subcategory,
                    u.uid AS unit_uid,
                    CASE WHEN u.id IS NOT NULL THEN COALESCE(NULLIF(u.number_label, ''), u.title) ELSE NULL END AS unit_label,
                    re.timestamp_ms,
                    re.logical_date,
                    re.raw_text,
                    re.cleaned_char_count,
                    re.source,
                    re.tokenized,
                    re.unique_word_count,
                    re.anki_note_id
                FROM reading_events re
                JOIN works wk ON wk.id = re.work_id
                LEFT JOIN units u ON u.id = re.unit_id
                WHERE {base_where_sql}
                ORDER BY {inner_order_sql}
                LIMIT {p_limit} OFFSET {p_offset}
             )
             SELECT
                p.uid,
                p.session_uid,
                p.work_uid,
                p.work_title,
                p.work_category,
                p.work_subcategory,
                p.unit_uid,
                p.unit_label,
                p.timestamp_ms,
                p.logical_date,
                p.raw_text,
                p.cleaned_char_count,
                p.source,
                p.tokenized,
                p.unique_word_count,
                COALESCE((SELECT COUNT(*) FROM word_occurrences wo JOIN words w ON w.id = wo.word_id WHERE wo.reading_event_uid = p.uid AND ({known_pred})), 0) AS known_cnt,
                CASE WHEN (p.anki_note_id IS NOT NULL OR EXISTS (SELECT 1 FROM mining_events me WHERE me.reading_event_uid = p.uid)) THEN 1 ELSE 0 END AS is_mined,
                p.anki_note_id
             FROM page_rows p
             ORDER BY {outer_order_sql}"
        )
    } else {
        let scored_order_sql = match req.sort_by.as_deref() {
            Some("oldest") => "s.timestamp_ms ASC, s.re_id ASC",
            Some("easiest") => "CASE WHEN s.tokenized = 1 THEN 0 ELSE 1 END ASC, s.unknown_cnt ASC, s.timestamp_ms DESC",
            Some("i1_first") => "CASE WHEN s.tokenized = 1 AND s.unknown_cnt = 1 THEN 0 WHEN s.tokenized = 1 AND s.unknown_cnt = 0 THEN 1 WHEN s.tokenized = 1 THEN 2 ELSE 3 END ASC, s.unknown_cnt ASC, s.timestamp_ms DESC",
            Some("longest") => "s.cleaned_char_count DESC, s.timestamp_ms DESC",
            _ => "s.timestamp_ms DESC, s.re_id DESC",
        };
        let readability_where = readability_unknown_cond
            .map(|cond| format!("WHERE {cond}"))
            .unwrap_or_default();
        format!(
            "WITH base AS MATERIALIZED (
                SELECT
                    re.id AS re_id,
                    re.uid,
                    re.session_uid,
                    wk.uid AS work_uid,
                    wk.title AS work_title,
                    wk.category AS work_category,
                    wk.subcategory AS work_subcategory,
                    u.uid AS unit_uid,
                    CASE WHEN u.id IS NOT NULL THEN COALESCE(NULLIF(u.number_label, ''), u.title) ELSE NULL END AS unit_label,
                    re.timestamp_ms,
                    re.logical_date,
                    re.raw_text,
                    re.cleaned_char_count,
                    re.source,
                    re.tokenized,
                    re.unique_word_count,
                    re.anki_note_id,
                    COALESCE((SELECT COUNT(*) FROM word_occurrences wo JOIN words w ON w.id = wo.word_id WHERE wo.reading_event_uid = re.uid AND ({known_pred})), 0) AS known_cnt
                FROM reading_events re
                JOIN works wk ON wk.id = re.work_id
                LEFT JOIN units u ON u.id = re.unit_id
                WHERE {base_where_sql}
             ),
             scored AS (
                SELECT b.*, MAX(0, b.unique_word_count - b.known_cnt) AS unknown_cnt
                FROM base b
             )
             SELECT
                s.uid,
                s.session_uid,
                s.work_uid,
                s.work_title,
                s.work_category,
                s.work_subcategory,
                s.unit_uid,
                s.unit_label,
                s.timestamp_ms,
                s.logical_date,
                s.raw_text,
                s.cleaned_char_count,
                s.source,
                s.tokenized,
                s.unique_word_count,
                s.known_cnt,
                CASE WHEN (s.anki_note_id IS NOT NULL OR EXISTS (SELECT 1 FROM mining_events me WHERE me.reading_event_uid = s.uid)) THEN 1 ELSE 0 END AS is_mined,
                s.anki_note_id
             FROM scored s
             {readability_where}
             ORDER BY {scored_order_sql}
             LIMIT {p_limit} OFFSET {p_offset}"
        )
    };

    let mut stmt = conn.prepare(&page_sql)?;
    let mut direct_notes: HashMap<String, Option<i64>> = HashMap::new();
    let mut items: Vec<SentenceRecord> = Vec::new();
    let rows = stmt.query_map(rusqlite::params_from_iter(page_binds), |r| {
        let uid: String = r.get(0)?;
        let tokenized = r.get::<_, i64>(13)? == 1;
        let unique_word_count: i64 = r.get(14)?;
        let known_word_count: i64 = r.get(15)?;
        let unknown_word_count = (unique_word_count - known_word_count).max(0);
        let is_mined = r.get::<_, i64>(16)? == 1;
        let direct_anki: Option<i64> = r.get(17)?;
        Ok((
            SentenceRecord {
                uid,
                session_uid: r.get(1)?,
                work_uid: r.get(2)?,
                work_title: r.get(3)?,
                work_category: r.get(4)?,
                work_subcategory: r.get(5)?,
                unit_uid: r.get(6)?,
                unit_label: r.get(7)?,
                timestamp_ms: r.get(8)?,
                logical_date: r.get(9)?,
                raw_text: r.get(10)?,
                cleaned_char_count: r.get(11)?,
                source: r.get(12)?,
                tokenized,
                unique_word_count,
                known_word_count,
                unknown_word_count,
                readability_bucket: classify_readability_bucket(tokenized, unknown_word_count)
                    .to_string(),
                is_mined,
                anki_note_ids: Vec::new(),
                unknown_words: Vec::new(),
            },
            direct_anki,
        ))
    })?;

    for row in rows {
        let (rec, direct_anki) = row?;
        direct_notes.insert(rec.uid.clone(), direct_anki);
        items.push(rec);
    }

    let uids: Vec<String> = items.iter().map(|i| i.uid.clone()).collect();
    let mut note_map = load_anki_note_ids_for_uids(conn, &uids, &direct_notes)?;
    let mut unknown_map =
        load_unknown_words_for_uids(conn, &uids, req.familiarity_min_occurrences)?;

    for item in &mut items {
        if let Some(nids) = note_map.remove(&item.uid) {
            item.anki_note_ids = nids;
        }
        if let Some(unk) = unknown_map.remove(&item.uid) {
            item.unknown_words = unk;
        }
    }

    Ok(SentenceSearchResponse {
        total_count,
        total_chars,
        mined_count,
        i1_count,
        search_mode,
        items,
    })
}

pub fn get_sentence_context(
    conn: &Connection,
    reading_event_uid: &str,
    radius: usize,
    familiarity_min_occurrences: Option<i64>,
) -> Result<SentenceContextResponse, DbError> {
    let uid = reading_event_uid.trim();
    if uid.is_empty() {
        return Err(DbError::Validation("Sentence UID is required".into()));
    }
    let rad = radius.clamp(1, 5) as i64;
    let known_pred = known_word_predicate(familiarity_min_occurrences);
    let known_count_expr = format!(
        "COALESCE((SELECT COUNT(*) FROM word_occurrences wo JOIN words w ON w.id = wo.word_id WHERE wo.reading_event_uid = re.uid AND ({known_pred})), 0)"
    );
    let mined_expr = "(re.anki_note_id IS NOT NULL OR EXISTS (SELECT 1 FROM mining_events me WHERE me.reading_event_uid = re.uid))";

    let target_sql = format!(
        "SELECT
            re.id,
            re.uid,
            re.session_uid,
            wk.uid,
            wk.title,
            wk.category,
            wk.subcategory,
            u.uid,
            CASE WHEN u.id IS NOT NULL THEN COALESCE(NULLIF(u.number_label, ''), u.title) ELSE NULL END,
            re.timestamp_ms,
            re.logical_date,
            re.raw_text,
            re.cleaned_char_count,
            re.source,
            re.tokenized,
            re.unique_word_count,
            ({known_count_expr}),
            CASE WHEN {mined_expr} THEN 1 ELSE 0 END,
            re.anki_note_id
         FROM reading_events re
         JOIN works wk ON wk.id = re.work_id
         LEFT JOIN units u ON u.id = re.unit_id
         WHERE re.uid = ?1"
    );

    let target_row: Option<(i64, SentenceRecord, Option<i64>)> = conn
        .query_row(&target_sql, params![uid], |r| {
            let tokenized = r.get::<_, i64>(14)? == 1;
            let unique_word_count: i64 = r.get(15)?;
            let known_word_count: i64 = r.get(16)?;
            let unknown_word_count = (unique_word_count - known_word_count).max(0);
            Ok((
                r.get(0)?,
                SentenceRecord {
                    uid: r.get(1)?,
                    session_uid: r.get(2)?,
                    work_uid: r.get(3)?,
                    work_title: r.get(4)?,
                    work_category: r.get(5)?,
                    work_subcategory: r.get(6)?,
                    unit_uid: r.get(7)?,
                    unit_label: r.get(8)?,
                    timestamp_ms: r.get(9)?,
                    logical_date: r.get(10)?,
                    raw_text: r.get(11)?,
                    cleaned_char_count: r.get(12)?,
                    source: r.get(13)?,
                    tokenized,
                    unique_word_count,
                    known_word_count,
                    unknown_word_count,
                    readability_bucket: classify_readability_bucket(tokenized, unknown_word_count)
                        .to_string(),
                    is_mined: r.get::<_, i64>(17)? == 1,
                    anki_note_ids: Vec::new(),
                    unknown_words: Vec::new(),
                },
                r.get(18)?,
            ))
        })
        .optional()?;

    let Some((target_id, mut target, direct_anki)) = target_row else {
        return Err(DbError::NotFound(format!("Sentence '{uid}' not found")));
    };

    let uid_vec = vec![target.uid.clone()];
    let mut direct_map = HashMap::new();
    direct_map.insert(target.uid.clone(), direct_anki);
    if let Some(nids) = load_anki_note_ids_for_uids(conn, &uid_vec, &direct_map)?.remove(&target.uid)
    {
        target.anki_note_ids = nids;
    }
    if let Some(unk) =
        load_unknown_words_for_uids(conn, &uid_vec, familiarity_min_occurrences)?
            .remove(&target.uid)
    {
        target.unknown_words = unk;
    }

    let mut before_stmt = conn.prepare(&format!(
        "SELECT re.uid, re.timestamp_ms, re.logical_date, re.raw_text, re.cleaned_char_count,
                CASE WHEN {mined_expr} THEN 1 ELSE 0 END
         FROM reading_events re
         WHERE re.session_uid = ?1
           AND (re.timestamp_ms < ?2 OR (re.timestamp_ms = ?2 AND re.id < ?3))
           AND length(trim(re.raw_text)) > 0
         ORDER BY re.timestamp_ms DESC, re.id DESC
         LIMIT ?4"
    ))?;
    let mut before: Vec<SentenceContextLine> = before_stmt
        .query_map(
            params![target.session_uid, target.timestamp_ms, target_id, rad],
            |r| {
                Ok(SentenceContextLine {
                    uid: r.get(0)?,
                    timestamp_ms: r.get(1)?,
                    logical_date: r.get(2)?,
                    raw_text: r.get(3)?,
                    cleaned_char_count: r.get(4)?,
                    is_mined: r.get::<_, i64>(5)? == 1,
                })
            },
        )?
        .collect::<Result<Vec<_>, _>>()?;
    before.reverse();

    let mut after_stmt = conn.prepare(&format!(
        "SELECT re.uid, re.timestamp_ms, re.logical_date, re.raw_text, re.cleaned_char_count,
                CASE WHEN {mined_expr} THEN 1 ELSE 0 END
         FROM reading_events re
         WHERE re.session_uid = ?1
           AND (re.timestamp_ms > ?2 OR (re.timestamp_ms = ?2 AND re.id > ?3))
           AND length(trim(re.raw_text)) > 0
         ORDER BY re.timestamp_ms ASC, re.id ASC
         LIMIT ?4"
    ))?;
    let after: Vec<SentenceContextLine> = after_stmt
        .query_map(
            params![target.session_uid, target.timestamp_ms, target_id, rad],
            |r| {
                Ok(SentenceContextLine {
                    uid: r.get(0)?,
                    timestamp_ms: r.get(1)?,
                    logical_date: r.get(2)?,
                    raw_text: r.get(3)?,
                    cleaned_char_count: r.get(4)?,
                    is_mined: r.get::<_, i64>(5)? == 1,
                })
            },
        )?
        .collect::<Result<Vec<_>, _>>()?;

    Ok(SentenceContextResponse {
        target,
        before,
        after,
    })
}

pub fn get_comprehension_summary(
    conn: &Connection,
    req: &ComprehensionQueryRequest,
) -> Result<ComprehensionSummary, DbError> {
    let work_filter_id: Option<i64> = req
        .work_uid
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .and_then(|uid| {
            conn.prepare_cached("SELECT id FROM works WHERE uid = ?1")
                .ok()
                .and_then(|mut s| s.query_row(params![uid], |r| r.get(0)).ok())
        });

    let known_pred = known_word_predicate(req.familiarity_min_occurrences);
    let pct = |num: i64, den: i64| -> f64 {
        if den > 0 {
            (num as f64 / den as f64) * 100.0
        } else {
            0.0
        }
    };

    // 1. Aggregate per-work counts & global totals directly in SQL (returns O(#works) rows).
    let (work_known_cte_sql, work_base_where) = if work_filter_id.is_some() {
        (
            format!(
                "SELECT wo.reading_event_uid AS uid, COUNT(*) AS known_cnt
                 FROM reading_events re_f
                 JOIN word_occurrences wo ON wo.reading_event_uid = re_f.uid
                 JOIN words w ON w.id = wo.word_id
                 WHERE re_f.work_id = ?1 AND re_f.tokenized = 1 AND ({known_pred})
                 GROUP BY wo.reading_event_uid"
            ),
            "re.raw_text != '' AND length(trim(re.raw_text)) > 0 AND re.work_id = ?1",
        )
    } else {
        (
            format!(
                "SELECT wo.reading_event_uid AS uid, COUNT(*) AS known_cnt
                 FROM word_occurrences wo
                 JOIN words w ON w.id = wo.word_id
                 WHERE {known_pred}
                 GROUP BY wo.reading_event_uid"
            ),
            "re.raw_text != '' AND length(trim(re.raw_text)) > 0",
        )
    };

    let by_work_sql = format!(
        "WITH known_per_ev AS (
            {work_known_cte_sql}
         ),
         scored AS (
            SELECT
                re.work_id,
                re.tokenized,
                MAX(0, re.unique_word_count - COALESCE(kpe.known_cnt, 0)) AS unk
            FROM reading_events re
            LEFT JOIN known_per_ev kpe ON kpe.uid = re.uid
            WHERE {work_base_where}
         )
         SELECT
            wk.uid,
            wk.title,
            wk.subcategory,
            COALESCE(SUM(CASE WHEN s.tokenized = 1 THEN 1 ELSE 0 END), 0) AS tok_cnt,
            COALESCE(SUM(CASE WHEN s.tokenized = 0 THEN 1 ELSE 0 END), 0) AS untok_cnt,
            COALESCE(SUM(CASE WHEN s.tokenized = 1 AND s.unk = 0 THEN 1 ELSE 0 END), 0) AS i0_cnt,
            COALESCE(SUM(CASE WHEN s.tokenized = 1 AND s.unk = 1 THEN 1 ELSE 0 END), 0) AS i1_cnt,
            COALESCE(SUM(CASE WHEN s.tokenized = 1 AND s.unk BETWEEN 2 AND 3 THEN 1 ELSE 0 END), 0) AS i2_3_cnt,
            COALESCE(SUM(CASE WHEN s.tokenized = 1 AND s.unk >= 4 THEN 1 ELSE 0 END), 0) AS i4_plus_cnt,
            COALESCE(SUM(CASE WHEN s.tokenized = 1 THEN s.unk ELSE 0 END), 0) AS sum_unk
         FROM scored s
         JOIN works wk ON wk.id = s.work_id
         GROUP BY s.work_id
         ORDER BY tok_cnt DESC, wk.title ASC"
    );

    let mut total_sentences = 0i64;
    let mut tokenized_sentences = 0i64;
    let mut untokenized_sentences = 0i64;
    let mut i0_count = 0i64;
    let mut i1_count = 0i64;
    let mut i2_3_count = 0i64;
    let mut i4_plus_count = 0i64;
    let mut sum_unknown = 0i64;
    let mut by_work: Vec<WorkComprehensionRow> = Vec::new();

    {
        let mut stmt = conn.prepare_cached(&by_work_sql)?;
        let mut process_work_row = |r: &rusqlite::Row<'_>| -> rusqlite::Result<()> {
            let work_uid: String = r.get(0)?;
            let work_title: String = r.get(1)?;
            let subcategory: String = r.get(2)?;
            let tok: i64 = r.get(3)?;
            let untok: i64 = r.get(4)?;
            let i0: i64 = r.get(5)?;
            let i1: i64 = r.get(6)?;
            let i2_3: i64 = r.get(7)?;
            let i4p: i64 = r.get(8)?;
            let sum_unk: i64 = r.get(9)?;

            total_sentences += tok + untok;
            tokenized_sentences += tok;
            untokenized_sentences += untok;
            i0_count += i0;
            i1_count += i1;
            i2_3_count += i2_3;
            i4_plus_count += i4p;
            sum_unknown += sum_unk;

            if tok > 0 {
                by_work.push(WorkComprehensionRow {
                    work_uid,
                    work_title,
                    subcategory,
                    tokenized_sentences: tok,
                    i0_count: i0,
                    i1_count: i1,
                    i2_3_count: i2_3,
                    i4_plus_count: i4p,
                    comprehensible_pct: pct(i0 + i1, tok),
                    avg_unknown_words: sum_unk as f64 / tok as f64,
                });
            }
            Ok(())
        };

        if let Some(wid) = work_filter_id {
            let rows = stmt.query_map(params![wid], &mut process_work_row)?;
            for r in rows {
                r?;
            }
        } else {
            let rows = stmt.query_map([], &mut process_work_row)?;
            for r in rows {
                r?;
            }
        }
    }

    // 2. Aggregate daily comprehension trend for the 60 most recent tokenized dates directly in SQL.
    let mut daily_trend: Vec<DailyComprehensionPoint> = Vec::new();
    if tokenized_sentences > 0 {
        let (date_work_filter, date_known_filter) = if work_filter_id.is_some() {
            ("AND re.work_id = ?1", "AND re_f.work_id = ?1")
        } else {
            ("", "")
        };
        let daily_sql = format!(
            "WITH recent_dates AS (
                SELECT DISTINCT re.logical_date AS d
                FROM reading_events re
                WHERE re.tokenized = 1
                  AND re.raw_text != ''
                  AND length(trim(re.raw_text)) > 0
                  {date_work_filter}
                ORDER BY re.logical_date DESC
                LIMIT 60
             ),
             known_per_ev AS (
                SELECT wo.reading_event_uid AS uid, COUNT(*) AS known_cnt
                FROM reading_events re_f
                JOIN word_occurrences wo ON wo.reading_event_uid = re_f.uid
                JOIN words w ON w.id = wo.word_id
                WHERE re_f.tokenized = 1
                  AND re_f.logical_date IN (SELECT d FROM recent_dates)
                  {date_known_filter}
                  AND ({known_pred})
                GROUP BY wo.reading_event_uid
             ),
             scored AS (
                SELECT
                    re.logical_date,
                    MAX(0, re.unique_word_count - COALESCE(kpe.known_cnt, 0)) AS unk
                FROM reading_events re
                LEFT JOIN known_per_ev kpe ON kpe.uid = re.uid
                WHERE re.tokenized = 1
                  AND re.raw_text != ''
                  AND length(trim(re.raw_text)) > 0
                  AND re.logical_date IN (SELECT d FROM recent_dates)
                  {date_work_filter}
             )
             SELECT
                s.logical_date,
                COUNT(*) AS tok_cnt,
                COALESCE(SUM(CASE WHEN s.unk = 0 THEN 1 ELSE 0 END), 0) AS i0_cnt,
                COALESCE(SUM(CASE WHEN s.unk = 1 THEN 1 ELSE 0 END), 0) AS i1_cnt
             FROM scored s
             GROUP BY s.logical_date
             ORDER BY s.logical_date ASC"
        );
        let mut d_stmt = conn.prepare_cached(&daily_sql)?;
        let mut process_date_row = |r: &rusqlite::Row<'_>| -> rusqlite::Result<()> {
            let logical_date: String = r.get(0)?;
            let tok: i64 = r.get(1)?;
            let i0: i64 = r.get(2)?;
            let i1: i64 = r.get(3)?;
            daily_trend.push(DailyComprehensionPoint {
                logical_date,
                tokenized_sentences: tok,
                i0_count: i0,
                i1_count: i1,
                comprehensible_pct: pct(i0 + i1, tok),
            });
            Ok(())
        };

        if let Some(wid) = work_filter_id {
            let rows = d_stmt.query_map(params![wid], &mut process_date_row)?;
            for r in rows {
                r?;
            }
        } else {
            let rows = d_stmt.query_map([], &mut process_date_row)?;
            for r in rows {
                r?;
            }
        }
    }

    Ok(ComprehensionSummary {
        total_sentences,
        tokenized_sentences,
        untokenized_sentences,
        i0_count,
        i1_count,
        i2_3_count,
        i4_plus_count,
        i0_pct: pct(i0_count, tokenized_sentences),
        i1_pct: pct(i1_count, tokenized_sentences),
        comprehensible_pct: pct(i0_count + i1_count, tokenized_sentences),
        avg_unknown_words: if tokenized_sentences > 0 {
            sum_unknown as f64 / tokenized_sentences as f64
        } else {
            0.0
        },
        by_work,
        daily_trend,
    })
}

pub fn preview_sentence_cleanup(
    conn: &Connection,
    req: &SentenceCleanupPreviewRequest,
) -> Result<SentenceCleanupPreviewResponse, DbError> {
    let work_filter_id: Option<i64> = req
        .work_uid
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .and_then(|uid| {
            conn.query_row("SELECT id FROM works WHERE uid = ?1", params![uid], |r| r.get(0))
                .ok()
        });

    let preset = req.preset.trim().to_string();
    let max_chars = req.max_chars.unwrap_or(2).clamp(0, 20);
    let window_ms = req.window_seconds.unwrap_or(60).clamp(1, 3600) * 1000;

    let sql = if work_filter_id.is_some() {
        "SELECT re.uid, re.session_uid, wk.title, re.logical_date, re.timestamp_ms,
                re.raw_text, re.cleaned_char_count, re.normalized_hash
         FROM reading_events re
         JOIN works wk ON wk.id = re.work_id
         WHERE re.work_id = ?1
         ORDER BY re.session_uid ASC, re.timestamp_ms ASC, re.id ASC"
    } else {
        "SELECT re.uid, re.session_uid, wk.title, re.logical_date, re.timestamp_ms,
                re.raw_text, re.cleaned_char_count, re.normalized_hash
         FROM reading_events re
         JOIN works wk ON wk.id = re.work_id
         ORDER BY re.session_uid ASC, re.timestamp_ms ASC, re.id ASC"
    };

    struct RowInfo {
        uid: String,
        session_uid: String,
        work_title: String,
        logical_date: String,
        timestamp_ms: i64,
        raw_text: String,
        cleaned_char_count: i64,
        normalized_hash: String,
    }

    let mut stmt = conn.prepare(sql)?;
    let mut rows_vec: Vec<RowInfo> = Vec::new();
    let mut collect_row = |r: &rusqlite::Row<'_>| -> rusqlite::Result<()> {
        rows_vec.push(RowInfo {
            uid: r.get(0)?,
            session_uid: r.get(1)?,
            work_title: r.get(2)?,
            logical_date: r.get(3)?,
            timestamp_ms: r.get(4)?,
            raw_text: r.get(5)?,
            cleaned_char_count: r.get(6)?,
            normalized_hash: r.get(7)?,
        });
        Ok(())
    };
    if let Some(wid) = work_filter_id {
        let rows = stmt.query_map(params![wid], &mut collect_row)?;
        for r in rows {
            r?;
        }
    } else {
        let rows = stmt.query_map([], &mut collect_row)?;
        for r in rows {
            r?;
        }
    }

    let mut matching_uids: Vec<String> = Vec::new();
    let mut samples: Vec<SentenceCleanupSample> = Vec::new();
    let mut affected_sessions: HashSet<String> = HashSet::new();
    let mut total_chars_removed = 0i64;

    let mut seen_hashes: HashSet<String> = HashSet::new();
    let mut prev_in_session: Option<(String, String, i64)> = None; // (session_uid, hash, ts)

    for row in rows_vec {
        let eff_hash = if !row.normalized_hash.is_empty() {
            row.normalized_hash.clone()
        } else {
            crate::telemetry::text_cleaner::sentence_normalized_hash(&row.raw_text)
        };

        let reason: Option<&'static str> = match preset.as_str() {
            "consecutive_duplicates" => {
                let is_dup = !eff_hash.is_empty()
                    && prev_in_session.as_ref().is_some_and(|(s, h, ts)| {
                        *s == row.session_uid
                            && *h == eff_hash
                            && (row.timestamp_ms - *ts).abs() <= window_ms
                    });
                prev_in_session = Some((row.session_uid.clone(), eff_hash, row.timestamp_ms));
                if is_dup {
                    Some("Consecutive duplicate within window")
                } else {
                    None
                }
            }
            "exact_duplicates" => {
                if !eff_hash.is_empty() && !seen_hashes.insert(eff_hash) {
                    Some("Duplicate sentence text")
                } else {
                    None
                }
            }
            "short_noise" => {
                if row.cleaned_char_count <= max_chars {
                    Some("Ultra-short line")
                } else {
                    None
                }
            }
            "punctuation_only" => {
                if row.cleaned_char_count == 0 {
                    Some("Punctuation / symbols only")
                } else {
                    None
                }
            }
            _ => {
                return Err(DbError::Validation(format!(
                    "Unknown cleanup preset '{preset}'"
                )));
            }
        };

        if let Some(reason_str) = reason {
            total_chars_removed += row.cleaned_char_count;
            affected_sessions.insert(row.session_uid);
            matching_uids.push(row.uid.clone());
            if samples.len() < 25 {
                samples.push(SentenceCleanupSample {
                    uid: row.uid,
                    work_title: row.work_title,
                    logical_date: row.logical_date,
                    raw_text: row.raw_text,
                    cleaned_char_count: row.cleaned_char_count,
                    reason: reason_str.to_string(),
                });
            }
        }
    }

    Ok(SentenceCleanupPreviewResponse {
        preset,
        matching_count: matching_uids.len(),
        total_chars_removed,
        affected_sessions: affected_sessions.len(),
        matching_uids,
        samples,
    })
}

fn recompute_session_after_sentence_edit(
    tx: &Connection,
    sess_uid: &str,
    cfg: &TelemetryConfig,
    device_id: &str,
    now_ms: i64,
) -> Result<(), DbError> {
    let sess_info: Option<(String, String, f64, f64, f64)> = tx
        .query_row(
            "SELECT source, category, active_reading_seconds, lookup_seconds, raw_seconds
             FROM sessions
             WHERE uid = ?1 AND is_event_backed = 1",
            params![sess_uid],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )
        .optional()?;
    let Some((source, cat_str, cur_active, cur_lookup, cur_raw)) = sess_info else {
        return Ok(());
    };
    let category = MediaCategory::from_db(&cat_str).unwrap_or(MediaCategory::Reading);

    let mut ev_stmt = tx.prepare(
        "SELECT timestamp_ms, cleaned_char_count, pages_delta
         FROM reading_events
         WHERE session_uid = ?1
         ORDER BY timestamp_ms ASC, id ASC",
    )?;
    let ev_rows: Vec<(i64, i64, i64)> = ev_stmt
        .query_map(params![sess_uid], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<Result<Vec<_>, _>>()?;

    if ev_rows.is_empty() {
        let linked_cnt: i64 = tx.query_row(
            "SELECT
                (SELECT COUNT(*) FROM lookup_events WHERE session_uid = ?1)
                + (SELECT COUNT(*) FROM mining_events WHERE session_uid = ?1)",
            params![sess_uid],
            |r| r.get(0),
        )?;
        if linked_cnt == 0 {
            tx.execute("DELETE FROM sessions WHERE uid = ?1", params![sess_uid])?;
        } else {
            tx.execute(
                "UPDATE sessions
                 SET characters_read = 0, pages_read = 0, lines_count = 0,
                     active_reading_seconds = 0.0, raw_seconds = 0.0,
                     updated_at = ?2, updated_by_device_id = ?3
                 WHERE uid = ?1",
                params![sess_uid, now_ms, device_id],
            )?;
        }
        return Ok(());
    }

    let first_ts = ev_rows.first().map(|r| r.0);
    let last_ts = ev_rows.last().map(|r| r.0);
    let chars_sum: i64 = ev_rows.iter().map(|r| r.1).sum();
    let pages_sum: i64 = ev_rows.iter().map(|r| r.2).sum();
    let lines_cnt = ev_rows.len() as i64;
    let cards_mined: i64 = tx.query_row(
        "SELECT COUNT(*) FROM mining_events WHERE session_uid = ?1",
        params![sess_uid],
        |r| r.get(0),
    )?;

    let (active_secs, lookup_secs, raw_secs) = if source == "gsm_import" {
        let timestamps: Vec<i64> = ev_rows.iter().map(|r| r.0).collect();
        let active = crate::nlp::gsm_import::compute_gsm_active_seconds(&timestamps);
        (active, 0.0, active)
    } else if !category.is_clock_paced() {
        let acc = crate::telemetry::runtime::rehydrate_accumulator_from_db(
            tx, sess_uid, category, cfg,
        )?;
        let totals = acc.compute_totals(cfg);
        (
            totals.active_reading_seconds,
            totals.lookup_seconds,
            totals.raw_seconds,
        )
    } else {
        (cur_active, cur_lookup, cur_raw)
    };

    tx.execute(
        "UPDATE sessions
         SET started_at_ms = COALESCE(?2, started_at_ms),
             ended_at_ms = COALESCE(?3, ended_at_ms),
             active_reading_seconds = ?4,
             lookup_seconds = ?5,
             raw_seconds = ?6,
             characters_read = ?7,
             pages_read = ?8,
             lines_count = ?9,
             cards_mined = ?10,
             updated_at = ?11,
             updated_by_device_id = ?12
         WHERE uid = ?1",
        params![
            sess_uid,
            first_ts,
            last_ts,
            active_secs,
            lookup_secs,
            raw_secs,
            chars_sum,
            pages_sum,
            lines_cnt,
            cards_mined,
            now_ms,
            device_id,
        ],
    )?;
    Ok(())
}

pub fn bulk_modify_sentences_conn(
    conn: &mut Connection,
    device_id: &str,
    req: &BulkSentenceActionRequest,
) -> Result<BulkSentenceActionResult, DbError> {
    if req.sentence_uids.is_empty() {
        return Ok(BulkSentenceActionResult {
            affected_sentences: 0,
            affected_sessions: 0,
            invalidated_dates: Vec::new(),
        });
    }

    let action = req.action.trim();
    if action != "delete" && action != "reassign_work" {
        return Err(DbError::Validation(format!(
            "Unsupported bulk action '{action}'"
        )));
    }

    struct TargetWorkInfo {
        id: i64,
        uid: String,
        category: MediaCategory,
        unit_id: Option<i64>,
        unit_uid: Option<String>,
    }

    let target_work: Option<TargetWorkInfo> =
        if action == "reassign_work" {
            let wuid = req
                .target_work_uid
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    DbError::Validation("targetWorkUid is required for reassign_work".into())
                })?;
            let (wid, cat_str): (i64, String) = conn
                .query_row(
                    "SELECT id, category FROM works WHERE uid = ?1",
                    params![wuid],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?
                .ok_or_else(|| DbError::NotFound(format!("Target work '{wuid}' not found")))?;
            let target_cat = MediaCategory::from_db(&cat_str).unwrap_or(MediaCategory::Reading);

            let (unit_id, unit_uid) = if let Some(ref uuid) = req.target_unit_uid {
                let u_trimmed = uuid.trim();
                if u_trimmed.is_empty() {
                    (None, None)
                } else {
                    let uid_id: i64 = conn
                        .query_row(
                            "SELECT id FROM units WHERE uid = ?1 AND work_id = ?2",
                            params![u_trimmed, wid],
                            |r| r.get(0),
                        )
                        .optional()?
                        .ok_or_else(|| {
                            DbError::NotFound(format!("Target unit '{u_trimmed}' not found"))
                        })?;
                    (Some(uid_id), Some(u_trimmed.to_string()))
                }
            } else {
                (None, None)
            };
            Some(TargetWorkInfo {
                id: wid,
                uid: wuid.to_string(),
                category: target_cat,
                unit_id,
                unit_uid,
            })
        } else {
            None
        };

    let cfg = load_telemetry_config(conn)?;
    let tx = conn.transaction()?;
    let mut affected_sentences = 0usize;
    let mut affected_sessions: HashSet<String> = HashSet::new();
    let mut invalidated_dates: HashSet<String> = HashSet::new();
    let now = chrono::Utc::now().timestamp_millis();

    if action == "delete" {
        for uid in &req.sentence_uids {
            let info: Option<(String, String)> = tx
                .query_row(
                    "SELECT session_uid, logical_date FROM reading_events WHERE uid = ?1",
                    params![uid],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            let Some((sess_uid, logical_date)) = info else {
                continue;
            };
            let deleted = tx.execute("DELETE FROM reading_events WHERE uid = ?1", params![uid])?;
            if deleted > 0 {
                affected_sentences += deleted;
                affected_sessions.insert(sess_uid);
                invalidated_dates.insert(logical_date);
            }
        }
        for sess_uid in &affected_sessions {
            recompute_session_after_sentence_edit(&tx, sess_uid, &cfg, device_id, now)?;
        }
    } else if let Some(ref tw) = target_work {
        let (target_wid, target_wuid, target_cat, unit_id, unit_uid) =
            (tw.id, &tw.uid, tw.category, tw.unit_id, &tw.unit_uid);
        // Group selected sentence UIDs by their original session so partial moves split cleanly.
        let mut by_session: HashMap<String, Vec<(String, String)>> = HashMap::new();
        let mut seen_uids: HashSet<String> = HashSet::new();
        for uid in &req.sentence_uids {
            if !seen_uids.insert(uid.clone()) {
                continue;
            }
            let info: Option<(String, String)> = tx
                .query_row(
                    "SELECT session_uid, logical_date FROM reading_events WHERE uid = ?1",
                    params![uid],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            if let Some((sess_uid, logical_date)) = info {
                invalidated_dates.insert(logical_date.clone());
                by_session
                    .entry(sess_uid)
                    .or_default()
                    .push((uid.clone(), logical_date));
            }
        }

        let mut sessions_to_recompute: HashSet<String> = HashSet::new();
        for (orig_sess_uid, moved) in by_session {
            let total_in_sess: i64 = tx.query_row(
                "SELECT COUNT(*) FROM reading_events WHERE session_uid = ?1",
                params![orig_sess_uid],
                |r| r.get(0),
            )?;
            affected_sessions.insert(orig_sess_uid.clone());
            affected_sentences += moved.len();

            if moved.len() as i64 >= total_in_sess {
                tx.execute(
                    "UPDATE reading_events SET work_id = ?2, unit_id = ?3, revision = revision + 1 WHERE session_uid = ?1",
                    params![orig_sess_uid, target_wid, unit_id],
                )?;
                tx.execute(
                    "UPDATE mining_events SET work_id = ?2, unit_id = ?3 WHERE session_uid = ?1",
                    params![orig_sess_uid, target_wid, unit_id],
                )?;
                tx.execute(
                    "UPDATE lookup_events SET work_id = ?2, unit_id = ?3 WHERE session_uid = ?1",
                    params![orig_sess_uid, target_wid, unit_id],
                )?;
                tx.execute(
                    "UPDATE sessions
                     SET work_id = ?2, work_uid = ?3, unit_id = ?4, unit_uid = ?5, category = ?6,
                         updated_at = ?7, updated_by_device_id = ?8
                     WHERE uid = ?1",
                    params![
                        orig_sess_uid,
                        target_wid,
                        target_wuid,
                        unit_id,
                        unit_uid,
                        target_cat.as_str(),
                        now,
                        device_id
                    ],
                )?;
                sessions_to_recompute.insert(orig_sess_uid);
            } else {
                struct OrigSessionMeta {
                    source: String,
                    anchor_date: String,
                    started_at_ms: Option<i64>,
                    ended_at_ms: Option<i64>,
                    notes: String,
                }
                let orig_meta: Option<OrigSessionMeta> = tx
                    .query_row(
                        "SELECT source, anchor_date, started_at_ms, ended_at_ms, notes
                         FROM sessions WHERE uid = ?1",
                        params![orig_sess_uid],
                        |r| {
                            Ok(OrigSessionMeta {
                                source: r.get(0)?,
                                anchor_date: r.get(1)?,
                                started_at_ms: r.get(2)?,
                                ended_at_ms: r.get(3)?,
                                notes: r.get(4)?,
                            })
                        },
                    )
                    .optional()?;
                let meta = orig_meta.unwrap_or_else(|| OrigSessionMeta {
                    source: "live".to_string(),
                    anchor_date: moved[0].1.clone(),
                    started_at_ms: None,
                    ended_at_ms: None,
                    notes: String::new(),
                });
                let new_anchor = moved
                    .first()
                    .map(|(_, d)| d.clone())
                    .unwrap_or(meta.anchor_date);
                let new_sess_uid = Uuid::new_v4().to_string();

                tx.execute(
                    "INSERT INTO sessions (
                        uid, work_id, work_uid, unit_id, unit_uid, source, source_external_id, category,
                        started_at_ms, ended_at_ms, anchor_date, date_precision,
                        active_reading_seconds, lookup_seconds, raw_seconds, media_duration_seconds,
                        characters_read, pages_read, lines_count, lookups_count, cards_mined,
                        notes, is_event_backed, updated_at, updated_by_device_id
                    ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, '', ?7, ?8, ?9, ?10, 'day', 0.0, 0.0, 0.0, 0.0, 0, 0, 0, 0, 0, ?11, 1, ?12, ?13)",
                    params![
                        new_sess_uid,
                        target_wid,
                        target_wuid,
                        unit_id,
                        unit_uid,
                        meta.source,
                        target_cat.as_str(),
                        meta.started_at_ms,
                        meta.ended_at_ms,
                        new_anchor,
                        meta.notes,
                        now,
                        device_id,
                    ],
                )?;

                for (ev_uid, _) in moved {
                    tx.execute(
                        "UPDATE reading_events SET session_uid = ?2, work_id = ?3, unit_id = ?4, revision = revision + 1 WHERE uid = ?1",
                        params![ev_uid, new_sess_uid, target_wid, unit_id],
                    )?;
                    tx.execute(
                        "UPDATE mining_events SET session_uid = ?2, work_id = ?3, unit_id = ?4 WHERE reading_event_uid = ?1",
                        params![ev_uid, new_sess_uid, target_wid, unit_id],
                    )?;
                    tx.execute(
                        "UPDATE lookup_events SET session_uid = ?2, work_id = ?3, unit_id = ?4 WHERE reading_event_uid = ?1",
                        params![ev_uid, new_sess_uid, target_wid, unit_id],
                    )?;
                }

                sessions_to_recompute.insert(orig_sess_uid);
                sessions_to_recompute.insert(new_sess_uid);
            }
        }

        for sess_uid in sessions_to_recompute {
            recompute_session_after_sentence_edit(&tx, &sess_uid, &cfg, device_id, now)?;
        }
    }

    let mut dates_vec: Vec<String> = invalidated_dates.into_iter().collect();
    dates_vec.sort();
    for d in &dates_vec {
        invalidate_rollup_date(&tx, d)?;
    }

    tx.commit()?;

    Ok(BulkSentenceActionResult {
        affected_sentences,
        affected_sessions: affected_sessions.len(),
        invalidated_dates: dates_vec,
    })
}

fn csv_escape(s: &str) -> String {
    if s.contains(',') || s.contains('"') || s.contains('\n') || s.contains('\r') {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

fn tsv_sanitize(s: &str) -> String {
    s.replace(['\t', '\r', '\n'], " ")
}

pub fn export_sentences(
    conn: &Connection,
    req: &SentenceExportRequest,
) -> Result<SentenceExportResponse, DbError> {
    let items: Vec<SentenceRecord> = if let Some(ref selected) = req.selected_uids {
        if selected.is_empty() {
            Vec::new()
        } else {
            let mut out = Vec::with_capacity(selected.len());
            for chunk in selected.chunks(400) {
                let page = search_sentences(
                    conn,
                    &SentenceSearchRequest {
                        uids: Some(chunk.to_vec()),
                        familiarity_min_occurrences: req.filter.familiarity_min_occurrences,
                        limit: Some(chunk.len()),
                        offset: Some(0),
                        include_summary: Some(false),
                        ..Default::default()
                    },
                )?;
                out.extend(page.items);
            }
            out
        }
    } else {
        let mut all_req = req.filter.clone();
        all_req.limit = Some(500);
        all_req.offset = Some(0);
        all_req.include_summary = Some(false);
        let mut collected = Vec::new();
        loop {
            let page = search_sentences(conn, &all_req)?;
            let count = page.items.len();
            collected.extend(page.items);
            if count < 500 || collected.len() >= 20_000 {
                break;
            }
            all_req.offset = Some(collected.len());
        }
        collected
    };

    let format = req.format.trim().to_ascii_lowercase();
    let date_stamp = chrono::Utc::now().format("%Y%m%d").to_string();

    let (filename, mime_type, content) = match format.as_str() {
        "jsonl" => {
            let mut lines = Vec::with_capacity(items.len());
            for item in &items {
                let line = serde_json::to_string(item)
                    .map_err(|e| DbError::Validation(e.to_string()))?;
                lines.push(line);
            }
            (
                format!("kyaru-sentences-{date_stamp}.jsonl"),
                "application/x-ndjson".to_string(),
                lines.join("\n"),
            )
        }
        "anki_tsv" => {
            let mut out = String::from("Sentence\tTargetWord\tWorkTitle\tDate\tReadability\n");
            for item in &items {
                let target_word = item
                    .unknown_words
                    .first()
                    .map(|w| w.headword.as_str())
                    .unwrap_or("");
                out.push_str(&format!(
                    "{}\t{}\t{}\t{}\t{}\n",
                    tsv_sanitize(&item.raw_text),
                    tsv_sanitize(target_word),
                    tsv_sanitize(&item.work_title),
                    tsv_sanitize(&item.logical_date),
                    tsv_sanitize(&item.readability_bucket),
                ));
            }
            (
                format!("kyaru-anki-sentences-{date_stamp}.tsv"),
                "text/tab-separated-values".to_string(),
                out,
            )
        }
        _ => {
            let mut out = String::from(
                "uid,logical_date,timestamp_ms,work_title,unit_label,chars,readability,unknown_words,is_mined,anki_note_ids,source,sentence\n",
            );
            for item in &items {
                let notes = item
                    .anki_note_ids
                    .iter()
                    .map(|n| n.to_string())
                    .collect::<Vec<_>>()
                    .join(";");
                out.push_str(&format!(
                    "{},{},{},{},{},{},{},{},{},{},{},{}\n",
                    csv_escape(&item.uid),
                    csv_escape(&item.logical_date),
                    item.timestamp_ms,
                    csv_escape(&item.work_title),
                    csv_escape(item.unit_label.as_deref().unwrap_or("")),
                    item.cleaned_char_count,
                    csv_escape(&item.readability_bucket),
                    item.unknown_word_count,
                    if item.is_mined { "true" } else { "false" },
                    csv_escape(&notes),
                    csv_escape(&item.source),
                    csv_escape(&item.raw_text),
                ));
            }
            (
                format!("kyaru-sentences-{date_stamp}.csv"),
                "text/csv;charset=utf-8".to_string(),
                out,
            )
        }
    };

    Ok(SentenceExportResponse {
        filename,
        mime_type,
        row_count: items.len(),
        content,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::schema::initialize_or_migrate;
    use crate::nlp::tokenizer::tokenize_reading_event_conn;

    fn setup_db() -> Connection {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.pragma_update(None, "foreign_keys", "ON").unwrap();
        initialize_or_migrate(&mut conn).unwrap();

        conn.execute(
            "INSERT INTO works (uid, title, variant, category, subcategory, status, tracking_status, language, description, created_at, updated_at, updated_by_device_id)
             VALUES ('w1', 'Steins;Gate', '', 'Playing', 'Visual Novel', 'Active', 'Ongoing', 'Japanese', '', 1, 1, 'dev')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO sessions (uid, work_id, work_uid, source, category, anchor_date, date_precision, is_event_backed, characters_read, lines_count, updated_at, updated_by_device_id)
             VALUES ('s1', 1, 'w1', 'live', 'Playing', '2026-12-12', 'day', 1, 30, 3, 1, 'dev')",
            [],
        )
        .unwrap();
        let lines = [
            ("ev1", 1000i64, "猫が走る。", 5i64),
            ("ev2", 2000, "魔法少女が異世界を冒険する。", 13),
            ("ev3", 3000, "猫が走る。", 5),
        ];
        for (uid, ts, txt, chars) in lines {
            let hash = crate::telemetry::text_cleaner::sentence_normalized_hash(txt);
            conn.execute(
                "INSERT INTO reading_events (uid, session_uid, work_id, timestamp_ms, logical_date, raw_text, cleaned_char_count, tokenized, source, normalized_hash)
                 VALUES (?1, 's1', 1, ?2, '2026-12-12', ?3, ?4, 0, 'live', ?5)",
                params![uid, ts, txt, chars, hash],
            )
            .unwrap();
            tokenize_reading_event_conn(&mut conn, uid).unwrap();
        }
        conn
    }

    #[test]
    fn hybrid_search_and_i1_comprehension_work_end_to_end() {
        let conn = setup_db();

        // Mark '猫' and 'が' as known in Anki -> '猫が走る。' has 3 tokens (猫, が, 走る) => 1 unknown (走る) => i+1!
        conn.execute(
            "UPDATE words SET in_anki = 1 WHERE headword IN ('猫', 'が')",
            [],
        )
        .unwrap();

        // 3+ char query hits FTS5 trigram and respects media category filter
        let res_fts = search_sentences(
            &conn,
            &SentenceSearchRequest {
                query: Some("異世界 魔法少女".into()),
                category: Some("Playing".into()),
                subcategory: Some("Visual Novel".into()),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(res_fts.total_count, 1);
        assert_eq!(res_fts.search_mode, "fts5_trigram");
        assert_eq!(res_fts.items[0].uid, "ev2");
        assert_eq!(res_fts.items[0].work_category, "Playing");
        assert_eq!(res_fts.items[0].work_subcategory, "Visual Novel");

        // Mismatched media category excludes rows
        let res_other_cat = search_sentences(
            &conn,
            &SentenceSearchRequest {
                query: Some("異世界".into()),
                category: Some("Reading".into()),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(res_other_cat.total_count, 0);

        // 1-char kanji query routes via kanji_occurrences index
        let res_kanji = search_sentences(
            &conn,
            &SentenceSearchRequest {
                query: Some("猫".into()),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(res_kanji.total_count, 2);
        assert_eq!(res_kanji.search_mode, "kanji_index");
        assert_eq!(res_kanji.items[0].readability_bucket, "i1");

        // Context query around ev2 returns ev1 before and ev3 after
        let ctx = get_sentence_context(&conn, "ev2", 2, None).unwrap();
        assert_eq!(ctx.before.len(), 1);
        assert_eq!(ctx.before[0].uid, "ev1");
        assert_eq!(ctx.after.len(), 1);
        assert_eq!(ctx.after[0].uid, "ev3");

        // Comprehension summary counts two i+1 sentences
        let comp = get_comprehension_summary(&conn, &ComprehensionQueryRequest::default()).unwrap();
        assert_eq!(comp.tokenized_sentences, 3);
        assert_eq!(comp.i1_count, 2);
        assert_eq!(comp.by_work.len(), 1);
    }

    #[test]
    fn cleanup_preview_and_bulk_delete_recalculate_session_totals() {
        let mut conn = setup_db();
        let preview = preview_sentence_cleanup(
            &conn,
            &SentenceCleanupPreviewRequest {
                preset: "exact_duplicates".into(),
                work_uid: None,
                max_chars: None,
                window_seconds: None,
            },
        )
        .unwrap();
        assert_eq!(preview.matching_count, 1);
        assert_eq!(preview.matching_uids, vec!["ev3".to_string()]);

        let res = bulk_modify_sentences_conn(
            &mut conn,
            "dev",
            &BulkSentenceActionRequest {
                action: "delete".into(),
                sentence_uids: preview.matching_uids,
                target_work_uid: None,
                target_unit_uid: None,
            },
        )
        .unwrap();
        assert_eq!(res.affected_sentences, 1);

        let lines_left: i64 = conn
            .query_row("SELECT lines_count FROM sessions WHERE uid = 's1'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(lines_left, 2);

        // Tombstone recorded automatically via SQLite AFTER DELETE trigger
        let tomb: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sync_tombstones WHERE entity_kind = 'reading_event' AND entity_uid = 'ev3'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(tomb, 1);
    }

    #[test]
    fn partial_reassign_splits_session_and_full_delete_removes_empty_session() {
        let mut conn = setup_db();
        conn.execute(
            "INSERT INTO works (uid, title, variant, category, subcategory, status, tracking_status, language, description, created_at, updated_at, updated_by_device_id)
             VALUES ('w2', 'Target Novel', '', 'Reading', 'Light Novel', 'Active', 'Ongoing', 'Japanese', '', 1, 1, 'dev')",
            [],
        )
        .unwrap();

        // Partially reassign ev2 -> w2; s1 (w1) keeps ev1+ev3, new session on w2 gets ev2
        let res = bulk_modify_sentences_conn(
            &mut conn,
            "dev",
            &BulkSentenceActionRequest {
                action: "reassign_work".into(),
                sentence_uids: vec!["ev2".into()],
                target_work_uid: Some("w2".into()),
                target_unit_uid: None,
            },
        )
        .unwrap();
        assert_eq!(res.affected_sentences, 1);

        let w1_chars: i64 = conn
            .query_row(
                "SELECT characters_read FROM sessions WHERE work_uid = 'w1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        let w2_chars: i64 = conn
            .query_row(
                "SELECT characters_read FROM sessions WHERE work_uid = 'w2'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(w1_chars, 10);
        assert_eq!(w2_chars, 13);

        // Deleting the sole line in w2's session removes the empty ghost session
        bulk_modify_sentences_conn(
            &mut conn,
            "dev",
            &BulkSentenceActionRequest {
                action: "delete".into(),
                sentence_uids: vec!["ev2".into()],
                target_work_uid: None,
                target_unit_uid: None,
            },
        )
        .unwrap();
        let w2_sessions: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sessions WHERE work_uid = 'w2'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(w2_sessions, 0);
    }

    #[test]
    fn search_sentences_include_summary_false_kanji_union_and_sql_comprehension() {
        let conn = setup_db();
        // Add an untokenized sentence containing 猫 and 魔法
        conn.execute(
            "INSERT INTO reading_events (uid, session_uid, work_id, timestamp_ms, logical_date, raw_text, cleaned_char_count, tokenized, source)
             VALUES ('ev4-untok', 's1', 1, 4000, '2026-12-13', '魔法の猫が眠る。', 8, 0, 'live')",
            [],
        )
        .unwrap();
        // Mark '猫' and 'が' as known in Anki so ev1 and ev3 are i+1
        conn.execute(
            "UPDATE words SET in_anki = 1 WHERE headword IN ('猫', 'が')",
            [],
        )
        .unwrap();

        // 1. include_summary: Some(false) skips summary_sql and zeroes summary fields while returning items
        let no_summary = search_sentences(
            &conn,
            &SentenceSearchRequest {
                include_summary: Some(false),
                limit: Some(2),
                offset: Some(0),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(no_summary.total_count, 0);
        assert_eq!(no_summary.total_chars, 0);
        assert_eq!(no_summary.mined_count, 0);
        assert_eq!(no_summary.i1_count, 0);
        assert_eq!(no_summary.items.len(), 2);
        assert_eq!(no_summary.items[0].uid, "ev4-untok");

        // 2. 1-char kanji query matches BOTH tokenized (kanji_occurrences) and untokenized (partial index) rows
        let kanji_res = search_sentences(
            &conn,
            &SentenceSearchRequest {
                query: Some("猫".into()),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(kanji_res.total_count, 3);
        assert_eq!(kanji_res.items.len(), 3);
        assert_eq!(kanji_res.search_mode, "kanji_index");

        // 3. 2-char kanji-containing query matches both tokenized ev2 and untokenized ev4-untok
        let two_char_kanji = search_sentences(
            &conn,
            &SentenceSearchRequest {
                query: Some("魔法".into()),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(two_char_kanji.total_count, 2);

        // 4. readability_bucket = i1 + sort_by = i1_first exercises single-evaluation scored CTE path
        let i1_only = search_sentences(
            &conn,
            &SentenceSearchRequest {
                readability_bucket: Some("i1".into()),
                sort_by: Some("i1_first".into()),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(i1_only.total_count, 2);
        assert_eq!(i1_only.i1_count, 2);
        assert_eq!(i1_only.items.len(), 2);
        assert!(i1_only.items.iter().all(|i| i.readability_bucket == "i1"));

        // 5. SQL-aggregated comprehension summary accurately separates tokenized vs untokenized and builds daily_trend
        let comp = get_comprehension_summary(&conn, &ComprehensionQueryRequest::default()).unwrap();
        assert_eq!(comp.total_sentences, 4);
        assert_eq!(comp.tokenized_sentences, 3);
        assert_eq!(comp.untokenized_sentences, 1);
        assert_eq!(comp.i1_count, 2);
        assert_eq!(comp.by_work.len(), 1);
        assert_eq!(comp.by_work[0].tokenized_sentences, 3);
        assert_eq!(comp.by_work[0].i1_count, 2);
        assert_eq!(comp.daily_trend.len(), 1);
        assert_eq!(comp.daily_trend[0].logical_date, "2026-12-12");
        assert_eq!(comp.daily_trend[0].tokenized_sentences, 3);

        // 6. Work-filtered comprehension summary + familiarity mode (uses joined wsc in load_unknown_words_for_uids)
        let comp_work = get_comprehension_summary(
            &conn,
            &ComprehensionQueryRequest {
                work_uid: Some("w1".into()),
                familiarity_min_occurrences: Some(2),
            },
        )
        .unwrap();
        assert_eq!(comp_work.tokenized_sentences, 3);
        assert_eq!(comp_work.i0_count, 2); // '走る' occurs twice (ev1 & ev3) with 0 lookups -> familiar!

        let fam_search = search_sentences(
            &conn,
            &SentenceSearchRequest {
                familiarity_min_occurrences: Some(2),
                readability_bucket: Some("i0".into()),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(fam_search.total_count, 2);
        assert!(fam_search.items.iter().all(|i| i.unknown_words.is_empty()));

        // 7. Export uses include_summary: Some(false) and still exports all rows
        let exported = export_sentences(
            &conn,
            &SentenceExportRequest {
                filter: SentenceSearchRequest::default(),
                selected_uids: None,
                format: "csv".into(),
            },
        )
        .unwrap();
        assert_eq!(exported.row_count, 4);
    }
}

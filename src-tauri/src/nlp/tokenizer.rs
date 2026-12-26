use std::collections::{BTreeMap, HashMap};
use std::sync::OnceLock;

use lindera::dictionary::load_dictionary;
use lindera::mode::Mode;
use lindera::segmenter::Segmenter;
use lindera::analysis::tokenizer::Tokenizer;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;

use crate::db::{DbError, DbHandle, DbPriority};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NormalizedToken {
    pub headword: String,
    pub reading: String,
    pub pos: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpannedToken {
    pub start_utf16: usize,
    pub end_utf16: usize,
    pub surface: String,
    pub headword: String,
    pub reading: String,
    pub pos: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NlpBackfillResult {
    pub processed_events: usize,
    pub remaining_untokenized: i64,
}

pub struct JapaneseTokenizer {
    tokenizer: Tokenizer,
}

static GLOBAL_TOKENIZER: OnceLock<Result<JapaneseTokenizer, String>> = OnceLock::new();

impl JapaneseTokenizer {
    pub fn global() -> Result<&'static Self, DbError> {
        let res = GLOBAL_TOKENIZER.get_or_init(|| {
            let dictionary = load_dictionary("embedded://ipadic")
                .map_err(|e| format!("Failed to load embedded IPADIC dictionary: {e}"))?;
            let segmenter = Segmenter::new(Mode::Normal, dictionary, None);
            Ok(Self {
                tokenizer: Tokenizer::new(segmenter),
            })
        });
        res.as_ref().map_err(|e| DbError::Validation(e.clone()))
    }

    pub fn tokenize_text(&self, text: &str) -> Result<(Vec<NormalizedToken>, Vec<char>), DbError> {
        let mut kanji_chars = Vec::new();
        for ch in text.chars() {
            if is_cjk_kanji(ch) {
                kanji_chars.push(ch);
            }
        }

        let trimmed = text.trim();
        if trimmed.is_empty() {
            return Ok((Vec::new(), kanji_chars));
        }

        let mut tokens = self
            .tokenizer
            .tokenize(trimmed)
            .map_err(|e| DbError::Validation(format!("Lindera tokenization error: {e}")))?;

        let mut out = Vec::with_capacity(tokens.len());
        for tok in tokens.iter_mut() {
            let surface = tok.surface.as_ref().trim().to_string();
            if surface.is_empty() {
                continue;
            }
            let details = tok.details();
            let pos = details.first().map(|s| s.trim()).unwrap_or("");
            if matches!(pos, "記号" | "補助記号" | "フィラー" | "UNK") {
                continue;
            }
            // Skip tokens that have no Japanese/alphanumeric content (pure punctuation/spaces).
            if surface
                .chars()
                .all(|c| !is_japanese_or_alnum(c))
            {
                continue;
            }

            let raw_lemma = details
                .get(6)
                .map(|s| s.trim())
                .filter(|s| !s.is_empty() && *s != "*")
                .unwrap_or(surface.as_str());

            let raw_reading = details
                .get(7)
                .map(|s| s.trim())
                .filter(|s| !s.is_empty() && *s != "*")
                .unwrap_or(raw_lemma);

            let reading = normalize_ipadic_lemma_reading(&surface, raw_lemma, raw_reading);
            out.push(NormalizedToken {
                headword: raw_lemma.to_string(),
                reading,
                pos: pos.to_string(),
            });
        }

        Ok((out, kanji_chars))
    }

    /// Tokenizes `text` and returns tokens with exact UTF-16 character spans
    /// relative to the original (untrimmed) `text`. Does not alter `tokenize_text`.
    pub fn tokenize_with_spans(&self, text: &str) -> Result<Vec<SpannedToken>, DbError> {
        if text.trim().is_empty() {
            return Ok(Vec::new());
        }

        let mut tokens = self
            .tokenizer
            .tokenize(text)
            .map_err(|e| DbError::Validation(format!("Lindera tokenization error: {e}")))?;

        let mut out = Vec::with_capacity(tokens.len());
        for tok in tokens.iter_mut() {
            let raw_surface = tok.surface.as_ref();
            let byte_start = tok.byte_start;
            let byte_end = tok.byte_end.min(text.len());
            if byte_start >= byte_end || byte_end > text.len() {
                continue;
            }
            if !text.is_char_boundary(byte_start) || !text.is_char_boundary(byte_end) {
                continue;
            }
            let leading_ws = raw_surface.len() - raw_surface.trim_start().len();
            let trailing_ws = raw_surface.len() - raw_surface.trim_end().len();
            let adj_start = byte_start.saturating_add(leading_ws);
            let adj_end = byte_end.saturating_sub(trailing_ws);
            if adj_start >= adj_end {
                continue;
            }
            let surface = raw_surface.trim().to_string();
            if surface.is_empty() {
                continue;
            }

            let details = tok.details();
            let pos = details.first().map(|s| s.trim()).unwrap_or("");
            if matches!(pos, "記号" | "補助記号" | "フィラー" | "UNK") {
                continue;
            }
            if surface.chars().all(|c| !is_japanese_or_alnum(c)) {
                continue;
            }

            let raw_lemma = details
                .get(6)
                .map(|s| s.trim())
                .filter(|s| !s.is_empty() && *s != "*")
                .unwrap_or(&surface);
            let raw_reading = details
                .get(7)
                .map(|s| s.trim())
                .filter(|s| !s.is_empty() && *s != "*")
                .unwrap_or(raw_lemma);
            let reading = normalize_ipadic_lemma_reading(&surface, raw_lemma, raw_reading);
            let headword = raw_lemma.to_string();

            let start_utf16 = text[..adj_start].encode_utf16().count();
            let end_utf16 = start_utf16 + text[adj_start..adj_end].encode_utf16().count();

            out.push(SpannedToken {
                start_utf16,
                end_utf16,
                surface,
                headword,
                reading,
                pos: pos.to_string(),
            });
        }

        Ok(out)
    }
}

fn is_kana_or_prolonged(c: char) -> bool {
    ('\u{3040}'..='\u{309F}').contains(&c)
        || ('\u{30A0}'..='\u{30FF}').contains(&c)
        || c == 'ー'
}

pub fn normalize_ipadic_lemma_reading(surface: &str, lemma: &str, raw_reading: &str) -> String {
    if lemma == "する" {
        return "する".to_string();
    }
    if lemma == "くる" || lemma == "来る" {
        return "くる".to_string();
    }
    if lemma.chars().all(is_kana_or_prolonged) {
        return katakana_to_hiragana(lemma);
    }
    if raw_reading.is_empty() || raw_reading == "*" {
        return katakana_to_hiragana(lemma);
    }
    let surface_hira = katakana_to_hiragana(raw_reading);
    if lemma == surface {
        return surface_hira;
    }

    let mut prefix_bytes = 0usize;
    for ((idx, sc), lc) in surface.char_indices().zip(lemma.chars()) {
        if sc != lc {
            break;
        }
        prefix_bytes = idx + sc.len_utf8();
    }
    if prefix_bytes > 0 {
        let surface_tail = katakana_to_hiragana(&surface[prefix_bytes..]);
        let lemma_tail = katakana_to_hiragana(&lemma[prefix_bytes..]);
        if lemma_tail.chars().all(is_kana_or_prolonged) && surface_hira.ends_with(&surface_tail) {
            let stem = &surface_hira[..surface_hira.len() - surface_tail.len()];
            return format!("{stem}{lemma_tail}");
        }
    }

    surface_hira
}

pub fn katakana_to_hiragana(input: &str) -> String {
    input
        .chars()
        .map(|c| {
            let code = c as u32;
            // Full-width katakana ァ (0x30A1) .. ヶ (0x30F6) -> ぁ (0x3041) .. ゖ (0x3096)
            if (0x30A1..=0x30F6).contains(&code) {
                char::from_u32(code - 0x60).unwrap_or(c)
            } else {
                c
            }
        })
        .collect()
}

pub fn is_cjk_kanji(c: char) -> bool {
    let code = c as u32;
    (0x4E00..=0x9FFF).contains(&code)
        || (0x3400..=0x4DBF).contains(&code)
        || (0xF900..=0xFAFF).contains(&code)
}

fn is_japanese_or_alnum(c: char) -> bool {
    is_cjk_kanji(c)
        || ('\u{3040}'..='\u{309F}').contains(&c)
        || ('\u{30A0}'..='\u{30FF}').contains(&c)
        || c.is_ascii_alphanumeric()
}

#[derive(Debug, Clone)]
pub struct PreparedEventTokens {
    pub event_uid: String,
    pub timestamp_ms: i64,
    pub work_id: i64,
    pub word_counts: BTreeMap<(String, String), (String, i64)>,
    pub kanji_counts: HashMap<char, i64>,
}

pub fn prepare_event_tokens(
    event_uid: String,
    raw_text: &str,
    timestamp_ms: i64,
    work_id: i64,
) -> Result<PreparedEventTokens, DbError> {
    let tokenizer = JapaneseTokenizer::global()?;
    let (tokens, kanji_chars) = tokenizer.tokenize_text(raw_text)?;

    let mut word_counts: BTreeMap<(String, String), (String, i64)> = BTreeMap::new();
    for tok in tokens {
        let entry = word_counts
            .entry((tok.headword, tok.reading))
            .or_insert((tok.pos, 0));
        entry.1 += 1;
    }

    let mut kanji_counts: HashMap<char, i64> = HashMap::new();
    for k in kanji_chars {
        *kanji_counts.entry(k).or_insert(0) += 1;
    }

    Ok(PreparedEventTokens {
        event_uid,
        timestamp_ms,
        work_id,
        word_counts,
        kanji_counts,
    })
}

pub fn persist_prepared_tokens_conn(
    conn: &mut Connection,
    prepared: &[PreparedEventTokens],
) -> Result<usize, DbError> {
    if prepared.is_empty() {
        return Ok(0);
    }
    let tx = conn.transaction()?;
    let mut done = 0usize;

    for ev in prepared {
        let tokenized_opt: Option<i64> = tx
            .query_row(
                "SELECT tokenized FROM reading_events WHERE uid = ?1",
                params![ev.event_uid],
                |r| r.get(0),
            )
            .optional()?;
        if tokenized_opt != Some(0) {
            continue;
        }

        tx.execute(
            "DELETE FROM word_occurrences WHERE reading_event_uid = ?1",
            params![ev.event_uid],
        )?;
        tx.execute(
            "DELETE FROM kanji_occurrences WHERE reading_event_uid = ?1",
            params![ev.event_uid],
        )?;

        for ((headword, reading), (pos, count)) in &ev.word_counts {
            if !reading.is_empty() {
                let has_exact: bool = tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM words WHERE headword = ?1 AND reading = ?2)",
                    params![headword, reading],
                    |r| r.get(0),
                )?;
                if !has_exact {
                    tx.execute(
                        "UPDATE words SET reading = ?2
                         WHERE id = (SELECT id FROM words WHERE headword = ?1 AND reading = '' ORDER BY in_anki DESC, id ASC LIMIT 1)",
                        params![headword, reading],
                    )?;
                }
            }

            tx.execute(
                "INSERT INTO words (headword, reading, pos, first_seen_ms, first_seen_event_uid, first_seen_work_id, last_seen_ms)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?4)
                 ON CONFLICT(headword, reading) DO UPDATE SET
                   pos = CASE WHEN words.pos = '' THEN excluded.pos ELSE words.pos END,
                   first_seen_ms = CASE
                     WHEN words.first_seen_ms IS NULL OR excluded.first_seen_ms < words.first_seen_ms
                     THEN excluded.first_seen_ms
                     ELSE words.first_seen_ms
                   END,
                   first_seen_event_uid = CASE
                     WHEN words.first_seen_ms IS NULL OR excluded.first_seen_ms < words.first_seen_ms
                     THEN excluded.first_seen_event_uid
                     ELSE words.first_seen_event_uid
                   END,
                   first_seen_work_id = CASE
                     WHEN words.first_seen_ms IS NULL OR excluded.first_seen_ms < words.first_seen_ms
                     THEN excluded.first_seen_work_id
                     ELSE words.first_seen_work_id
                   END,
                   last_seen_ms = MAX(COALESCE(words.last_seen_ms, 0), excluded.last_seen_ms)",
                params![headword, reading, pos, ev.timestamp_ms, ev.event_uid, ev.work_id],
            )?;
            let word_id: i64 = tx.query_row(
                "SELECT id FROM words WHERE headword = ?1 AND reading = ?2",
                params![headword, reading],
                |r| r.get(0),
            )?;
            tx.execute(
                "INSERT INTO word_occurrences (word_id, reading_event_uid, occurrence_count)
                 VALUES (?1, ?2, ?3)",
                params![word_id, ev.event_uid, count],
            )?;
        }

        for (ch, count) in &ev.kanji_counts {
            let ch_str = ch.to_string();
            tx.execute(
                "INSERT OR IGNORE INTO kanji (character) VALUES (?1)",
                params![ch_str],
            )?;
            let kanji_id: i64 = tx.query_row(
                "SELECT id FROM kanji WHERE character = ?1",
                params![ch_str],
                |r| r.get(0),
            )?;
            tx.execute(
                "INSERT INTO kanji_occurrences (kanji_id, reading_event_uid, occurrence_count)
                 VALUES (?1, ?2, ?3)",
                params![kanji_id, ev.event_uid, count],
            )?;
        }

        let unique_word_count = ev.word_counts.len() as i64;
        let token_count: i64 = ev.word_counts.values().map(|(_, c)| *c).sum();

        tx.execute(
            "UPDATE reading_events
             SET tokenized = 1,
                 token_count = ?2,
                 unique_word_count = ?3
             WHERE uid = ?1",
            params![ev.event_uid, token_count, unique_word_count],
        )?;
        done += 1;
    }

    tx.commit()?;
    Ok(done)
}

pub fn tokenize_reading_event_conn(
    conn: &mut Connection,
    event_uid: &str,
) -> Result<bool, DbError> {
    let row: Option<(String, i64, i64, i64)> = conn
        .query_row(
            "SELECT raw_text, timestamp_ms, work_id, tokenized FROM reading_events WHERE uid = ?1",
            params![event_uid],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()?;

    let Some((raw_text, ts, work_id, tokenized)) = row else {
        return Ok(false);
    };
    if tokenized == 1 {
        return Ok(false);
    }

    let prepared = prepare_event_tokens(event_uid.to_string(), &raw_text, ts, work_id)?;
    let done = persist_prepared_tokens_conn(conn, &[prepared])?;
    Ok(done > 0)
}

#[derive(Clone)]
pub struct NlpWorker {
    db: DbHandle,
    handle: tokio::runtime::Handle,
    tx: mpsc::Sender<String>,
    draining: std::sync::Arc<std::sync::atomic::AtomicBool>,
    app_handle: std::sync::Arc<std::sync::Mutex<Option<tauri::AppHandle>>>,
}

impl NlpWorker {
    pub fn spawn(db: DbHandle) -> Self {
        Self::spawn_on(db, tokio::runtime::Handle::current())
    }

    pub fn spawn_on(db: DbHandle, handle: tokio::runtime::Handle) -> Self {
        let (tx, mut rx) = mpsc::channel::<String>(4096);
        let db_bg = db.clone();
        handle.spawn(async move {
            while let Some(uid) = rx.recv().await {
                let uid_for_read = uid.clone();
                let row = db_bg
                    .read(move |conn| {
                        conn.query_row(
                            "SELECT raw_text, timestamp_ms, work_id, tokenized FROM reading_events WHERE uid = ?1",
                            params![uid_for_read],
                            |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?, r.get::<_, i64>(2)?, r.get::<_, i64>(3)?)),
                        )
                        .optional()
                        .map_err(DbError::Sqlite)
                    })
                    .await;
                let Ok(Some((raw_text, ts, work_id, 0))) = row else {
                    continue;
                };
                if let Ok(prepared) = prepare_event_tokens(uid, &raw_text, ts, work_id) {
                    let _ = db_bg
                        .write_internal(DbPriority::Low, move |conn| {
                            persist_prepared_tokens_conn(conn, &[prepared])
                        })
                        .await;
                }
            }
        });
        Self {
            db,
            handle,
            tx,
            draining: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            app_handle: std::sync::Arc::new(std::sync::Mutex::new(None)),
        }
    }

    pub fn set_app_handle(&self, handle: tauri::AppHandle) {
        if let Ok(mut guard) = self.app_handle.lock() {
            *guard = Some(handle);
        }
    }

    fn emit_nlp_updated(&self) {
        let handle = self.app_handle.lock().ok().and_then(|g| g.clone());
        if let Some(app) = handle {
            use tauri::Emitter;
            let _ = app.emit("kyaru://nlp-updated", ());
        }
    }

    pub fn enqueue(&self, event_uid: String) {
        let _ = self.tx.try_send(event_uid);
    }

    pub fn spawn_drain_untokenized(&self) {
        use std::sync::atomic::Ordering;
        if self
            .draining
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return;
        }
        let worker = self.clone();
        self.handle.spawn(async move {
            struct ResetGuard(std::sync::Arc<std::sync::atomic::AtomicBool>);
            impl Drop for ResetGuard {
                fn drop(&mut self) {
                    self.0.store(false, Ordering::Release);
                }
            }
            let _guard = ResetGuard(worker.draining.clone());
            let mut total_processed = 0usize;
            while let Ok(res) = worker.backfill_untokenized(500).await {
                total_processed += res.processed_events;
                if res.remaining_untokenized > 0 && res.processed_events > 0 {
                    tokio::time::sleep(std::time::Duration::from_millis(25)).await;
                } else {
                    break;
                }
            }
            if total_processed > 0 {
                worker.emit_nlp_updated();
            }
        });
    }

    pub async fn backfill_untokenized(
        &self,
        max_events: usize,
    ) -> Result<NlpBackfillResult, DbError> {
        let limit = max_events.clamp(1, 5000) as i64;
        let rows: Vec<(String, String, i64, i64)> = self
            .db
            .read(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT uid, raw_text, timestamp_ms, work_id
                     FROM reading_events
                     WHERE tokenized = 0
                     ORDER BY timestamp_ms ASC
                     LIMIT ?1",
                )?;
                let mapped = stmt.query_map(params![limit], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
                })?;
                let mut out = Vec::new();
                for r in mapped {
                    out.push(r?);
                }
                Ok(out)
            })
            .await?;

        let mut processed = 0usize;
        for chunk in rows.chunks(25) {
            let mut prepared_batch = Vec::with_capacity(chunk.len());
            for (uid, raw_text, ts, work_id) in chunk {
                prepared_batch.push(prepare_event_tokens(uid.clone(), raw_text, *ts, *work_id)?);
            }
            let count = self
                .db
                .write_internal(DbPriority::Low, move |conn| {
                    persist_prepared_tokens_conn(conn, &prepared_batch)
                })
                .await?;
            processed += count;
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }

        let remaining: i64 = self
            .db
            .read(|conn| {
                conn.query_row(
                    "SELECT COUNT(*) FROM reading_events WHERE tokenized = 0",
                    [],
                    |r| r.get(0),
                )
                .map_err(DbError::Sqlite)
            })
            .await?;

        Ok(NlpBackfillResult {
            processed_events: processed,
            remaining_untokenized: remaining,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::library::create_work;
    use crate::db::models::{CreateWorkInput, MediaCategory, TrackingStatus, WorkStatus};
    use crate::db::DbPriority;
    use std::collections::BTreeMap;
    use tempfile::tempdir;

    #[test]
    fn ipadic_tokenizer_normalizes_lemmas_and_katakana_readings() {
        let tok = JapaneseTokenizer::global().expect("load embedded ipadic");
        let (tokens, kanji) = tok.tokenize_text("本を読んだ。").expect("tokenize");
        assert!(tokens.iter().any(|t| t.headword == "本" && t.reading == "ほん"));
        assert!(tokens.iter().any(|t| t.headword == "読む"));
        assert_eq!(kanji, vec!['本', '読']);

        let (dict_tokens, _) = tok.tokenize_text("本を読む。").expect("tokenize dict form");
        assert!(dict_tokens.iter().any(|t| t.headword == "読む" && t.reading == "よむ"));

        // Inflected forms unify to dictionary reading
        assert_eq!(normalize_ipadic_lemma_reading("読ん", "読む", "ヨン"), "よむ");
        assert_eq!(normalize_ipadic_lemma_reading("読み", "読む", "ヨミ"), "よむ");
        assert_eq!(normalize_ipadic_lemma_reading("読ま", "読む", "ヨマ"), "よむ");
        assert_eq!(normalize_ipadic_lemma_reading("高かっ", "高い", "タカカッ"), "たかい");
        assert_eq!(normalize_ipadic_lemma_reading("食べ", "食べる", "タベ"), "たべる");
    }

    #[tokio::test]
    async fn tokenize_reading_event_updates_word_stats_cache_via_triggers() {
        let dir = tempdir().unwrap();
        let db = DbHandle::open(dir.path().join("kyaru.db")).unwrap();

        let work = db
            .write(DbPriority::High, |conn| {
                create_work(
                    conn,
                    "dev",
                    CreateWorkInput {
                        title: "NLP Test".into(),
                        variant: "".into(),
                        category: MediaCategory::Reading,
                        subcategory: "Novel".into(),
                        status: WorkStatus::Active,
                        tracking_status: TrackingStatus::Ongoing,
                        language: "Japanese".into(),
                        description: "".into(),
                        character_count_target: 0,
                        unit_count_target: 0,
                        cover_blob_sha256: None,
                        extra_data: BTreeMap::new(),
                        tag_uids: vec![],
                    },
                )
            })
            .await
            .unwrap();

        db.write_internal(DbPriority::Low, move |conn| {
            conn.execute(
                "INSERT INTO sessions (uid, work_id, work_uid, source, category, anchor_date, date_precision, is_event_backed, updated_at, updated_by_device_id)
                 VALUES ('sess-1', ?1, ?2, 'test', 'Reading', '2026-12-12', 'day', 1, 1000, 'dev')",
                params![work.work.id, work.work.uid],
            )?;
            conn.execute(
                "INSERT INTO reading_events (uid, session_uid, work_id, timestamp_ms, logical_date, raw_text, cleaned_char_count, tokenized)
                 VALUES ('ev-1', 'sess-1', ?1, 1000, '2026-12-12', '猫が猫を見た。', 7, 0)",
                params![work.work.id],
            )?;

            assert!(tokenize_reading_event_conn(conn, "ev-1")?);
            // Idempotent when already tokenized
            assert!(!tokenize_reading_event_conn(conn, "ev-1")?);

            let cat_occ: i64 = conn.query_row(
                "SELECT wsc.occurrence_count
                 FROM word_stats_cache wsc
                 JOIN words w ON w.id = wsc.word_id
                 WHERE w.headword = '猫'
                 LIMIT 1",
                [],
                |r| r.get(0),
            )?;
            assert_eq!(cat_occ, 2);
            Ok(())
        })
        .await
        .unwrap();
    }

    #[test]
    fn tokenize_with_spans_aligns_utf16_including_surrogates() {
        let tok = JapaneseTokenizer::global().unwrap();
        let text = "  🎵 猫を見た。";
        let utf16: Vec<u16> = text.encode_utf16().collect();
        let spans = tok.tokenize_with_spans(text).unwrap();
        assert!(!spans.is_empty());
        for sp in &spans {
            let sliced = String::from_utf16(&utf16[sp.start_utf16..sp.end_utf16]).unwrap();
            assert_eq!(sliced, sp.surface, "span mismatch for {sp:?}");
        }
        let saw = spans.iter().find(|s| s.surface == "見").unwrap();
        assert_eq!(saw.headword, "見る");
        assert_eq!(saw.reading, "みる");
        assert_eq!(saw.pos, "動詞");
    }
}

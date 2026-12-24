use std::sync::{Arc, Mutex};

use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use tokio::sync::broadcast;
use uuid::Uuid;

use crate::db::models::MediaCategory;
use crate::db::{DbError, DbHandle, DbPriority};

use super::config::{load_telemetry_config, TelemetryConfig};
use super::speed_engine::{BreakKind, SessionAccumulator};
use super::text_cleaner::{clean_text_for_stats, sentence_normalized_hash};
use super::time::{logical_stats_date_str, parse_tz};

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

fn default_revision() -> i64 {
    1
}

fn default_focused() -> bool {
    true
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReadingEventInput {
    #[serde(default)]
    pub event_uid: Option<String>,
    #[serde(default)]
    pub work_uid: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub variant: Option<String>,
    #[serde(default)]
    pub category: Option<MediaCategory>,
    #[serde(default)]
    pub subcategory: Option<String>,
    #[serde(default)]
    pub unit_uid: Option<String>,
    #[serde(default)]
    pub unit_number_label: Option<String>,
    #[serde(default)]
    pub raw_text: String,
    #[serde(default)]
    pub pages_delta: i64,
    #[serde(default)]
    pub media_position_ms: Option<i64>,
    #[serde(default = "default_revision")]
    pub revision: i64,
    #[serde(default)]
    pub timestamp_ms: Option<i64>,
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default)]
    pub external_line_id: Option<String>,
    #[serde(default)]
    pub anki_note_id: Option<i64>,
    #[serde(default)]
    pub dedupe_consecutive: Option<bool>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HeartbeatEventInput {
    #[serde(default)]
    pub work_uid: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub variant: Option<String>,
    #[serde(default)]
    pub category: Option<MediaCategory>,
    #[serde(default)]
    pub unit_uid: Option<String>,
    #[serde(default)]
    pub unit_number_label: Option<String>,
    #[serde(default)]
    pub wall_delta_ms: i64,
    #[serde(default)]
    pub media_duration_delta_ms: i64,
    #[serde(default)]
    pub playback_speed: Option<f64>,
    #[serde(default)]
    pub paused: bool,
    #[serde(default = "default_focused")]
    pub focused: bool,
    #[serde(default)]
    pub media_position_ms: Option<i64>,
    #[serde(default)]
    pub timestamp_ms: Option<i64>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BreakEventInput {
    #[serde(default)]
    pub event_uid: Option<String>,
    #[serde(default)]
    pub work_uid: Option<String>,
    pub kind: String,
    #[serde(default)]
    pub timestamp_ms: Option<i64>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LookupEventInput {
    #[serde(default)]
    pub event_uid: Option<String>,
    #[serde(default)]
    pub work_uid: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub variant: Option<String>,
    #[serde(default)]
    pub category: Option<MediaCategory>,
    #[serde(default)]
    pub unit_uid: Option<String>,
    #[serde(default)]
    pub unit_number_label: Option<String>,
    #[serde(default)]
    pub reading_event_uid: Option<String>,
    pub headword: String,
    #[serde(default)]
    pub reading: String,
    #[serde(default)]
    pub surface: String,
    #[serde(default)]
    pub context_sentence: String,
    #[serde(default)]
    pub dwell_ms: i64,
    #[serde(default)]
    pub timestamp_ms: Option<i64>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MiningEventInput {
    #[serde(default)]
    pub event_uid: Option<String>,
    #[serde(default)]
    pub work_uid: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub variant: Option<String>,
    #[serde(default)]
    pub category: Option<MediaCategory>,
    #[serde(default)]
    pub unit_uid: Option<String>,
    #[serde(default)]
    pub unit_number_label: Option<String>,
    #[serde(default)]
    pub reading_event_uid: Option<String>,
    #[serde(default)]
    pub lookup_event_uid: Option<String>,
    #[serde(default)]
    pub anki_note_id: Option<i64>,
    #[serde(default)]
    pub headword: String,
    #[serde(default)]
    pub reading: Option<String>,
    #[serde(default)]
    pub has_audio: bool,
    #[serde(default)]
    pub has_screenshot: bool,
    #[serde(default)]
    pub timestamp_ms: Option<i64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveStatsSnapshot {
    pub logical_date: String,
    pub active_session_uid: Option<String>,
    pub active_work_uid: Option<String>,
    pub active_work_title: Option<String>,
    pub active_unit_uid: Option<String>,
    pub active_unit_label: Option<String>,
    pub active_category: Option<MediaCategory>,
    pub active_work_category: Option<MediaCategory>,
    pub active_subcategory: Option<String>,
    pub active_reading_seconds: f64,
    pub lookup_seconds: f64,
    pub media_duration_seconds: f64,
    pub characters_read: i64,
    pub pages_read: i64,
    pub lookups_count: i64,
    pub cards_mined: i64,
    pub live_cph: f64,
    pub live_pph: f64,
    pub today_total_immersion_seconds: f64,
    pub today_total_characters: i64,
    pub today_cards_mined: i64,
    pub today_lookups_count: i64,
    pub updated_at_ms: i64,
}

#[derive(Debug, Clone)]
struct ActiveSessionState {
    session_uid: String,
    work_id: i64,
    work_uid: String,
    work_title: String,
    unit_id: Option<i64>,
    unit_uid: Option<String>,
    unit_label: Option<String>,
    work_category: MediaCategory,
    session_category: MediaCategory,
    subcategory: String,
    logical_date: String,
    last_activity_ms: i64,
    lookups_count: i64,
    cards_mined: i64,
    accumulator: SessionAccumulator,
}

#[derive(Clone)]
pub struct TelemetryRuntime {
    db: DbHandle,
    state: Arc<Mutex<Option<ActiveSessionState>>>,
    tx: broadcast::Sender<LiveStatsSnapshot>,
    nlp: Option<crate::nlp::NlpWorker>,
}

impl TelemetryRuntime {
    pub fn new(db: DbHandle) -> Self {
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            return Self::new_with_handle(db, handle);
        }
        let (tx, _) = broadcast::channel(128);
        Self {
            db,
            state: Arc::new(Mutex::new(None)),
            tx,
            nlp: None,
        }
    }

    pub fn new_with_handle(db: DbHandle, handle: tokio::runtime::Handle) -> Self {
        let (tx, _) = broadcast::channel(128);
        let nlp = Some(crate::nlp::NlpWorker::spawn_on(db.clone(), handle));
        Self {
            db,
            state: Arc::new(Mutex::new(None)),
            tx,
            nlp,
        }
    }

    pub fn nlp_worker(&self) -> Option<&crate::nlp::NlpWorker> {
        self.nlp.as_ref()
    }

    pub fn subscribe(&self) -> broadcast::Receiver<LiveStatsSnapshot> {
        self.tx.subscribe()
    }

    pub fn reset_cache(&self) {
        if let Ok(mut guard) = self.state.lock() {
            *guard = None;
        }
    }

    pub fn notify_session_deleted(&self, session_uid: &str) {
        if let Ok(mut guard) = self.state.lock() {
            if guard.as_ref().is_some_and(|s| s.session_uid == session_uid) {
                *guard = None;
            }
        }
    }

    pub fn notify_work_deleted(&self, work_uid: &str) {
        if let Ok(mut guard) = self.state.lock() {
            if guard.as_ref().is_some_and(|s| s.work_uid == work_uid) {
                *guard = None;
            }
        }
    }

    pub async fn get_live_stats(&self) -> Result<LiveStatsSnapshot, DbError> {
        let cached = self.state.lock().ok().and_then(|g| g.clone());
        self.db
            .read(move |conn| build_live_snapshot(conn, cached.as_ref()))
            .await
    }

    pub async fn ingest_reading_events(
        &self,
        events: Vec<ReadingEventInput>,
    ) -> Result<LiveStatsSnapshot, DbError> {
        if events.is_empty() {
            return self.get_live_stats().await;
        }
        let state_arc = self.state.clone();
        let device_id = self.db.device_id().to_string();
        let (snap, to_tokenize) = self
            .db
            .write(DbPriority::High, move |conn| {
                let cfg = load_telemetry_config(conn)?;
                let tz = parse_tz(&cfg.timezone_id);
                let extra_re = cfg.compile_extra_regex();
                let mut guard = state_arc
                    .lock()
                    .map_err(|_| DbError::Validation("Telemetry state lock poisoned".into()))?;
                let mut to_tokenize = Vec::new();

                let tx = conn.transaction()?;
                for ev in events {
                    let ts = ev.timestamp_ms.unwrap_or_else(now_ms);
                    let logical_date = logical_stats_date_str(ts, tz, cfg.day_rollover_hour);
                    let target = resolve_target_work_and_unit(
                        &tx,
                        &device_id,
                        ev.work_uid.as_deref(),
                        ev.title.as_deref(),
                        ev.variant.as_deref(),
                        ev.category,
                        ev.subcategory.as_deref(),
                        ev.unit_uid.as_deref(),
                        ev.unit_number_label.as_deref(),
                    )?;
                    let source = ev
                        .source
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .unwrap_or("http:telemetry");

                    let session = ensure_active_session(
                        &tx,
                        &mut guard,
                        &cfg,
                        &device_id,
                        &target,
                        &logical_date,
                        ts,
                        source,
                    )?;

                    let event_uid = ev
                        .event_uid
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                        .unwrap_or_else(|| Uuid::new_v4().to_string());

                    let (cleaned, char_count) =
                        clean_text_for_stats(&ev.raw_text, cfg.clamp_repetitions, extra_re.as_ref());
                    let norm_hash = sentence_normalized_hash(&ev.raw_text);
                    let ext_line_id = ev
                        .external_line_id
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string);
                    let event_source = ev
                        .source
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .unwrap_or("live");

                    // Optional consecutive-duplicate suppression for noisy OCR/texthooker frames.
                    if ev.dedupe_consecutive.unwrap_or(false) && !norm_hash.is_empty() && ev.event_uid.is_none() {
                        let recent_same: bool = tx
                            .query_row(
                                "SELECT EXISTS(
                                    SELECT 1 FROM reading_events
                                    WHERE session_uid = ?1
                                      AND normalized_hash = ?2
                                      AND ABS(timestamp_ms - ?3) <= 10000
                                )",
                                params![session.session_uid, norm_hash, ts],
                                |r| r.get(0),
                            )
                            .unwrap_or(false);
                        if recent_same {
                            continue;
                        }
                    }

                    // Idempotent deduplication by (source, external_line_id) when supplied.
                    if let Some(ref ext_id) = ext_line_id {
                        let existing_uid: Option<String> = tx
                            .query_row(
                                "SELECT uid FROM reading_events
                                 WHERE source = ?1 AND external_line_id = ?2",
                                params![event_source, ext_id],
                                |r| r.get(0),
                            )
                            .optional()?;
                        if let Some(existing) = existing_uid {
                            if ev.event_uid.as_deref() != Some(existing.as_str()) {
                                continue;
                            }
                        }
                    }

                    let revision = ev.revision.max(1);
                    let pages_delta = ev.pages_delta.max(0);

                    let (applied, is_replay) = session.accumulator.upsert_reading_event(
                        event_uid.clone(),
                        ts,
                        &cleaned,
                        char_count as i64,
                        pages_delta,
                        ev.media_position_ms,
                        revision,
                    );

                    if applied {
                        let stored_chars = if is_replay { 0 } else { char_count as i64 };
                        let tokenized_flag = if is_replay || stored_chars == 0 { 1 } else { 0 };
                        let prev_raw: Option<String> = tx
                            .query_row(
                                "SELECT raw_text FROM reading_events WHERE uid = ?1",
                                params![event_uid],
                                |r| r.get(0),
                            )
                            .optional()?;
                        if let Some(old_raw) = prev_raw {
                            if old_raw != ev.raw_text {
                                tx.execute(
                                    "DELETE FROM word_occurrences WHERE reading_event_uid = ?1",
                                    params![event_uid],
                                )?;
                                tx.execute(
                                    "DELETE FROM kanji_occurrences WHERE reading_event_uid = ?1",
                                    params![event_uid],
                                )?;
                            }
                        }
                        tx.execute(
                            "INSERT INTO reading_events (
                                uid, session_uid, work_id, unit_id, timestamp_ms, logical_date,
                                raw_text, cleaned_char_count, pages_delta, media_position_ms, revision, tokenized,
                                source, external_line_id, normalized_hash, anki_note_id
                            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)
                            ON CONFLICT(uid) DO UPDATE SET
                                timestamp_ms = excluded.timestamp_ms,
                                logical_date = excluded.logical_date,
                                raw_text = excluded.raw_text,
                                cleaned_char_count = excluded.cleaned_char_count,
                                pages_delta = excluded.pages_delta,
                                media_position_ms = excluded.media_position_ms,
                                revision = excluded.revision,
                                normalized_hash = excluded.normalized_hash,
                                anki_note_id = COALESCE(excluded.anki_note_id, reading_events.anki_note_id),
                                token_count = CASE WHEN reading_events.raw_text = excluded.raw_text THEN reading_events.token_count ELSE 0 END,
                                unique_word_count = CASE WHEN reading_events.raw_text = excluded.raw_text THEN reading_events.unique_word_count ELSE 0 END,
                                tokenized = CASE WHEN reading_events.raw_text = excluded.raw_text THEN reading_events.tokenized ELSE excluded.tokenized END",
                            params![
                                event_uid,
                                session.session_uid,
                                target.work_id,
                                target.unit_id,
                                ts,
                                logical_date,
                                ev.raw_text,
                                stored_chars,
                                pages_delta,
                                ev.media_position_ms,
                                revision,
                                tokenized_flag,
                                event_source,
                                ext_line_id,
                                norm_hash,
                                ev.anki_note_id,
                            ],
                        )?;
                        session.last_activity_ms = session.last_activity_ms.max(ts);
                        persist_session_totals(&tx, session, &cfg, &device_id)?;
                        if tokenized_flag == 0 {
                            to_tokenize.push(event_uid);
                        } else {
                            tx.execute(
                                "DELETE FROM word_occurrences WHERE reading_event_uid = ?1",
                                params![event_uid],
                            )?;
                            tx.execute(
                                "DELETE FROM kanji_occurrences WHERE reading_event_uid = ?1",
                                params![event_uid],
                            )?;
                        }
                    }
                }
                tx.commit()?;
                let snap = build_live_snapshot(conn, guard.as_ref())?;
                Ok((snap, to_tokenize))
            })
            .await?;

        if let Some(ref worker) = self.nlp {
            for uid in to_tokenize {
                worker.enqueue(uid);
            }
        }
        let _ = self.tx.send(snap.clone());
        Ok(snap)
    }

    pub async fn ingest_heartbeat(
        &self,
        hb: HeartbeatEventInput,
    ) -> Result<LiveStatsSnapshot, DbError> {
        let state_arc = self.state.clone();
        let device_id = self.db.device_id().to_string();
        let snap = self
            .db
            .write(DbPriority::High, move |conn| {
                let cfg = load_telemetry_config(conn)?;
                let tz = parse_tz(&cfg.timezone_id);
                let mut guard = state_arc
                    .lock()
                    .map_err(|_| DbError::Validation("Telemetry state lock poisoned".into()))?;
                let ts = hb.timestamp_ms.unwrap_or_else(now_ms);
                let logical_date = logical_stats_date_str(ts, tz, cfg.day_rollover_hour);

                let tx = conn.transaction()?;
                let target = resolve_target_work_and_unit(
                    &tx,
                    &device_id,
                    hb.work_uid.as_deref(),
                    hb.title.as_deref(),
                    hb.variant.as_deref(),
                    Some(hb.category.unwrap_or(MediaCategory::Watching)),
                    None,
                    hb.unit_uid.as_deref(),
                    hb.unit_number_label.as_deref(),
                )?;
                let session = ensure_active_session(
                    &tx,
                    &mut guard,
                    &cfg,
                    &device_id,
                    &target,
                    &logical_date,
                    ts,
                    "http:telemetry",
                )?;

                let media_delta = if hb.media_duration_delta_ms > 0 {
                    hb.media_duration_delta_ms
                } else if let Some(spd) = hb.playback_speed.filter(|s| s.is_finite() && *s > 0.0) {
                    ((hb.wall_delta_ms.max(0) as f64) * spd).round() as i64
                } else {
                    hb.wall_delta_ms.max(0)
                };

                session.accumulator.add_heartbeat(
                    ts,
                    hb.wall_delta_ms,
                    media_delta,
                    hb.paused,
                    hb.focused,
                    &cfg,
                );
                if !hb.paused && hb.focused {
                    session.last_activity_ms = session.last_activity_ms.max(ts);
                }
                persist_session_totals(&tx, session, &cfg, &device_id)?;
                tx.commit()?;
                build_live_snapshot(conn, guard.as_ref())
            })
            .await?;

        let _ = self.tx.send(snap.clone());
        Ok(snap)
    }

    pub async fn ingest_break(&self, br: BreakEventInput) -> Result<LiveStatsSnapshot, DbError> {
        let kind = BreakKind::from_db(br.kind.trim()).map_err(DbError::Validation)?;
        let state_arc = self.state.clone();
        let device_id = self.db.device_id().to_string();
        let snap = self
            .db
            .write(DbPriority::High, move |conn| {
                let cfg = load_telemetry_config(conn)?;
                let mut guard = state_arc
                    .lock()
                    .map_err(|_| DbError::Validation("Telemetry state lock poisoned".into()))?;
                let ts = br.timestamp_ms.unwrap_or_else(now_ms);

                if let Some(session) = guard.as_mut() {
                    if let Some(ref w_uid) = br.work_uid {
                        if !w_uid.trim().is_empty() && w_uid.trim() != session.work_uid {
                            return build_live_snapshot(conn, Some(session));
                        }
                    }
                    let uid = br
                        .event_uid
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                        .unwrap_or_else(|| Uuid::new_v4().to_string());
                    let tx = conn.transaction()?;
                    tx.execute(
                        "INSERT OR IGNORE INTO reading_breaks (uid, session_uid, timestamp_ms, kind)
                         VALUES (?1, ?2, ?3, ?4)",
                        params![uid, session.session_uid, ts, kind.as_str()],
                    )?;
                    session.accumulator.add_break(ts, kind);
                    session.last_activity_ms = session.last_activity_ms.max(ts);
                    persist_session_totals(&tx, session, &cfg, &device_id)?;
                    tx.commit()?;
                }
                build_live_snapshot(conn, guard.as_ref())
            })
            .await?;

        let _ = self.tx.send(snap.clone());
        Ok(snap)
    }

    pub async fn ingest_lookup(&self, lk: LookupEventInput) -> Result<LiveStatsSnapshot, DbError> {
        let headword = lk.headword.trim().to_string();
        if headword.is_empty() {
            return Err(DbError::Validation("Lookup headword cannot be empty".into()));
        }
        let state_arc = self.state.clone();
        let device_id = self.db.device_id().to_string();
        let snap = self
            .db
            .write(DbPriority::High, move |conn| {
                let cfg = load_telemetry_config(conn)?;
                let tz = parse_tz(&cfg.timezone_id);
                let mut guard = state_arc
                    .lock()
                    .map_err(|_| DbError::Validation("Telemetry state lock poisoned".into()))?;
                let ts = lk.timestamp_ms.unwrap_or_else(now_ms);
                let logical_date = logical_stats_date_str(ts, tz, cfg.day_rollover_hour);

                let tx = conn.transaction()?;
                let target = resolve_target_work_and_unit(
                    &tx,
                    &device_id,
                    lk.work_uid.as_deref(),
                    lk.title.as_deref(),
                    lk.variant.as_deref(),
                    lk.category,
                    None,
                    lk.unit_uid.as_deref(),
                    lk.unit_number_label.as_deref(),
                )?;
                let session = ensure_active_session(
                    &tx,
                    &mut guard,
                    &cfg,
                    &device_id,
                    &target,
                    &logical_date,
                    ts,
                    "http:telemetry",
                )?;

                let word_id = upsert_word_tx(
                    &tx,
                    &headword,
                    lk.reading.trim(),
                    ts,
                    target.work_id,
                    lk.reading_event_uid.as_deref(),
                )?;
                let uid = lk
                    .event_uid
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .unwrap_or_else(|| Uuid::new_v4().to_string());
                let dwell_ms = lk.dwell_ms.max(0);
                let valid_reading_ev = valid_reading_event_uid(&tx, lk.reading_event_uid.as_deref())?;

                let inserted = tx.execute(
                    "INSERT OR IGNORE INTO lookup_events (
                        uid, session_uid, work_id, unit_id, reading_event_uid, word_id,
                        headword, reading, surface, context_sentence, timestamp_ms, logical_date, dwell_ms
                    ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
                    params![
                        uid,
                        session.session_uid,
                        target.work_id,
                        target.unit_id,
                        valid_reading_ev,
                        word_id,
                        headword,
                        lk.reading.trim(),
                        lk.surface.trim(),
                        lk.context_sentence,
                        ts,
                        logical_date,
                        dwell_ms,
                    ],
                )?;

                if inserted > 0 {
                    session.lookups_count += 1;
                    session.accumulator.add_lookup(ts, dwell_ms);
                    session.last_activity_ms = session.last_activity_ms.max(ts);
                    persist_session_totals(&tx, session, &cfg, &device_id)?;
                }
                tx.commit()?;
                build_live_snapshot(conn, guard.as_ref())
            })
            .await?;

        let _ = self.tx.send(snap.clone());
        Ok(snap)
    }

    pub async fn ingest_mining(&self, mn: MiningEventInput) -> Result<LiveStatsSnapshot, DbError> {
        let state_arc = self.state.clone();
        let device_id = self.db.device_id().to_string();
        let snap = self
            .db
            .write(DbPriority::High, move |conn| {
                let cfg = load_telemetry_config(conn)?;
                let tz = parse_tz(&cfg.timezone_id);
                let mut guard = state_arc
                    .lock()
                    .map_err(|_| DbError::Validation("Telemetry state lock poisoned".into()))?;
                let ts = mn.timestamp_ms.unwrap_or_else(now_ms);
                let logical_date = logical_stats_date_str(ts, tz, cfg.day_rollover_hour);

                let tx = conn.transaction()?;
                let target = if mn.work_uid.is_none() && mn.title.is_none() {
                    if let Some(ref active) = *guard {
                        ResolvedTarget {
                            work_id: active.work_id,
                            work_uid: active.work_uid.clone(),
                            work_title: active.work_title.clone(),
                            work_category: active.work_category,
                            session_category: mn.category.unwrap_or(active.session_category),
                            subcategory: active.subcategory.clone(),
                            unit_id: active.unit_id,
                            unit_uid: active.unit_uid.clone(),
                            unit_label: active.unit_label.clone(),
                        }
                    } else {
                        return Err(DbError::Validation(
                            "No active session and no workUid/title provided for mining event".into(),
                        ));
                    }
                } else {
                    resolve_target_work_and_unit(
                        &tx,
                        &device_id,
                        mn.work_uid.as_deref(),
                        mn.title.as_deref(),
                        mn.variant.as_deref(),
                        mn.category,
                        None,
                        mn.unit_uid.as_deref(),
                        mn.unit_number_label.as_deref(),
                    )?
                };

                let session = ensure_active_session(
                    &tx,
                    &mut guard,
                    &cfg,
                    &device_id,
                    &target,
                    &logical_date,
                    ts,
                    "http:telemetry",
                )?;

                let valid_reading_ev = valid_reading_event_uid(&tx, mn.reading_event_uid.as_deref())?;
                let valid_lookup_ev = valid_lookup_event_uid(&tx, mn.lookup_event_uid.as_deref())?;

                let headword = mn.headword.trim();
                let reading_norm = mn.reading.as_deref().unwrap_or("").trim();
                let lookup_word_id: Option<i64> = if reading_norm.is_empty() {
                    if let Some(ref lk_uid) = valid_lookup_ev {
                        tx.query_row(
                            "SELECT word_id FROM lookup_events WHERE uid = ?1",
                            params![lk_uid],
                            |r| r.get::<_, Option<i64>>(0),
                        )
                        .optional()?
                        .flatten()
                    } else {
                        None
                    }
                } else {
                    None
                };
                let word_id = if let Some(wid) = lookup_word_id {
                    Some(wid)
                } else if !headword.is_empty() {
                    Some(upsert_word_tx(
                        &tx,
                        headword,
                        reading_norm,
                        ts,
                        target.work_id,
                        mn.reading_event_uid.as_deref(),
                    )?)
                } else {
                    None
                };

                let uid = mn
                    .event_uid
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .unwrap_or_else(|| Uuid::new_v4().to_string());

                let inserted = tx.execute(
                    "INSERT OR IGNORE INTO mining_events (
                        uid, session_uid, work_id, unit_id, reading_event_uid, lookup_event_uid,
                        word_id, anki_note_id, headword, has_audio, has_screenshot, timestamp_ms, logical_date
                    ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
                    params![
                        uid,
                        session.session_uid,
                        target.work_id,
                        target.unit_id,
                        valid_reading_ev,
                        valid_lookup_ev,
                        word_id,
                        mn.anki_note_id,
                        headword,
                        if mn.has_audio { 1 } else { 0 },
                        if mn.has_screenshot { 1 } else { 0 },
                        ts,
                        logical_date,
                    ],
                )?;

                if inserted > 0 {
                    if let Some(wid) = word_id {
                        tx.execute(
                            "UPDATE words SET in_anki = 1 WHERE id = ?1",
                            params![wid],
                        )?;
                    }
                    if let Some(ref lk_uid) = valid_lookup_ev {
                        tx.execute(
                            "UPDATE lookup_events SET mined_event_uid = ?2 WHERE uid = ?1 AND mined_event_uid IS NULL",
                            params![lk_uid, uid],
                        )?;
                    }
                    session.cards_mined += 1;
                    session.last_activity_ms = session.last_activity_ms.max(ts);
                    persist_session_totals(&tx, session, &cfg, &device_id)?;
                }
                tx.commit()?;
                build_live_snapshot(conn, guard.as_ref())
            })
            .await?;

        let _ = self.tx.send(snap.clone());
        Ok(snap)
    }
}

struct ResolvedTarget {
    work_id: i64,
    work_uid: String,
    work_title: String,
    work_category: MediaCategory,
    session_category: MediaCategory,
    subcategory: String,
    unit_id: Option<i64>,
    unit_uid: Option<String>,
    unit_label: Option<String>,
}

#[allow(clippy::too_many_arguments)]
fn resolve_target_work_and_unit(
    tx: &Connection,
    device_id: &str,
    work_uid: Option<&str>,
    title: Option<&str>,
    variant: Option<&str>,
    category_override: Option<MediaCategory>,
    fallback_subcategory: Option<&str>,
    unit_uid: Option<&str>,
    unit_number_label: Option<&str>,
) -> Result<ResolvedTarget, DbError> {
    let mut work_row: Option<(i64, String, String, String, String)> = None;
    if let Some(w_uid) = work_uid.map(str::trim).filter(|s| !s.is_empty()) {
        work_row = tx
            .query_row(
                "SELECT id, uid, title, category, subcategory FROM works WHERE uid = ?1",
                params![w_uid],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )
            .optional()?;
        if work_row.is_none() {
            return Err(DbError::NotFound(format!("Work {w_uid} not found")));
        }
    } else if let Some(t) = title.map(str::trim).filter(|s| !s.is_empty()) {
        let var = variant.map(str::trim).unwrap_or("");
        work_row = tx
            .query_row(
                "SELECT id, uid, title, category, subcategory
                 FROM works
                 WHERE title = ?1 COLLATE NOCASE AND variant = ?2 COLLATE NOCASE
                 LIMIT 1",
                params![t, var],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )
            .optional()?;
        if work_row.is_none() {
            let sub_val = fallback_subcategory
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("Unknown");
            let cat_val = category_override
                .unwrap_or_else(|| MediaCategory::infer_from_subcategory(sub_val));
            let new_uid = Uuid::new_v4().to_string();
            let now = now_ms();
            tx.execute(
                "INSERT INTO works (
                    uid, title, variant, category, subcategory,
                    status, tracking_status, language, description, created_at, updated_at, updated_by_device_id
                ) VALUES (?1, ?2, ?3, ?4, ?5, 'Active', 'Ongoing', 'Japanese', '', ?6, ?7, ?8)",
                params![
                    new_uid,
                    t,
                    var,
                    cat_val.as_str(),
                    sub_val,
                    now,
                    now,
                    device_id,
                ],
            )?;
            work_row = Some((
                tx.last_insert_rowid(),
                new_uid,
                t.to_string(),
                cat_val.as_str().to_string(),
                sub_val.to_string(),
            ));
        }
    }

    let (work_id, work_uid, work_title, cat_str, subcategory) = work_row.ok_or_else(|| {
        DbError::Validation("Either workUid or title is required for telemetry event".into())
    })?;
    let work_category = MediaCategory::from_db(&cat_str).map_err(DbError::Validation)?;
    let session_category = category_override.unwrap_or(work_category);

    let mut unit_id: Option<i64> = None;
    let mut resolved_unit_uid: Option<String> = None;
    let mut unit_label: Option<String> = None;

    if let Some(u_uid) = unit_uid.map(str::trim).filter(|s| !s.is_empty()) {
        let found: Option<(i64, String, String, String)> = tx
            .query_row(
                "SELECT id, uid, number_label, title FROM units WHERE uid = ?1 AND work_id = ?2",
                params![u_uid, work_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()?;
        if let Some((id, uid, num, utitle)) = found {
            unit_id = Some(id);
            resolved_unit_uid = Some(uid);
            unit_label = Some(format_unit_label(&num, &utitle));
        }
    } else if let Some(num_raw) = unit_number_label.map(str::trim).filter(|s| !s.is_empty()) {
        let num_norm = num_raw.trim_start_matches('0');
        let num_norm = if num_norm.is_empty() { "0" } else { num_norm };
        let found: Option<(i64, String, String, String)> = tx
            .query_row(
                "SELECT id, uid, number_label, title FROM units
                 WHERE work_id = ?1
                   AND (trim(number_label) = ?2 OR ltrim(trim(number_label), '0') = ?3)
                 ORDER BY sort_index ASC, id ASC
                 LIMIT 1",
                params![work_id, num_raw, num_norm],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()?;
        if let Some((id, uid, num, utitle)) = found {
            unit_id = Some(id);
            resolved_unit_uid = Some(uid);
            unit_label = Some(format_unit_label(&num, &utitle));
        }
    }

    Ok(ResolvedTarget {
        work_id,
        work_uid,
        work_title,
        work_category,
        session_category,
        subcategory,
        unit_id,
        unit_uid: resolved_unit_uid,
        unit_label,
    })
}

fn format_unit_label(number_label: &str, title: &str) -> String {
    let n = number_label.trim();
    let t = title.trim();
    match (n.is_empty(), t.is_empty()) {
        (false, false) => format!("#{n} · {t}"),
        (false, true) => format!("#{n}"),
        (true, false) => t.to_string(),
        (true, true) => String::new(),
    }
}

#[allow(clippy::too_many_arguments)]
fn ensure_active_session<'a>(
    tx: &Connection,
    guard: &'a mut Option<ActiveSessionState>,
    cfg: &TelemetryConfig,
    device_id: &str,
    target: &ResolvedTarget,
    logical_date: &str,
    ts: i64,
    source: &str,
) -> Result<&'a mut ActiveSessionState, DbError> {
    let gap_ms = (cfg.session_gap_seconds * 1000.0).round() as i64;
    let cached_exists = match guard.as_ref() {
        Some(cur) => {
            tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM sessions WHERE uid = ?1)",
                params![cur.session_uid],
                |r| r.get::<_, i64>(0),
            )? == 1
        }
        None => false,
    };
    let needs_new = match guard.as_ref() {
        Some(cur) => {
            !cached_exists
                || cur.work_id != target.work_id
                || cur.unit_id != target.unit_id
                || cur.session_category != target.session_category
                || cur.logical_date != logical_date
                || ts - cur.last_activity_ms > gap_ms
        }
        None => true,
    };

    if needs_new {
        // Check if a recent event-backed session for today & same work/unit/category already exists in DB.
        let existing: Option<(String, i64, i64, i64)> = tx
            .query_row(
                "SELECT uid, COALESCE(ended_at_ms, started_at_ms, updated_at), lookups_count, cards_mined
                 FROM sessions
                 WHERE is_event_backed = 1
                   AND work_id = ?1
                   AND COALESCE(unit_id, 0) = COALESCE(?2, 0)
                   AND anchor_date = ?3
                   AND category = ?4
                 ORDER BY id DESC
                 LIMIT 1",
                params![target.work_id, target.unit_id, logical_date, target.session_category.as_str()],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()?;

        if let Some((sess_uid, last_ms, lk_cnt, mn_cnt)) = existing {
            if ts - last_ms <= gap_ms {
                let acc = rehydrate_accumulator_from_db(tx, &sess_uid, target.session_category, cfg)?;
                *guard = Some(ActiveSessionState {
                    session_uid: sess_uid,
                    work_id: target.work_id,
                    work_uid: target.work_uid.clone(),
                    work_title: target.work_title.clone(),
                    unit_id: target.unit_id,
                    unit_uid: target.unit_uid.clone(),
                    unit_label: target.unit_label.clone(),
                    work_category: target.work_category,
                    session_category: target.session_category,
                    subcategory: target.subcategory.clone(),
                    logical_date: logical_date.to_string(),
                    last_activity_ms: last_ms.max(ts),
                    lookups_count: lk_cnt,
                    cards_mined: mn_cnt,
                    accumulator: acc,
                });
                return Ok(guard.as_mut().expect("just set"));
            }
        }

        let new_uid = Uuid::new_v4().to_string();
        tx.execute(
            "INSERT INTO sessions (
                uid, work_id, work_uid, unit_id, unit_uid, source, source_external_id,
                category, started_at_ms, ended_at_ms, anchor_date, date_precision,
                is_event_backed, updated_at, updated_by_device_id
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, '', ?7, ?8, ?8, ?9, 'day', 1, ?10, ?11)",
            params![
                new_uid,
                target.work_id,
                target.work_uid,
                target.unit_id,
                target.unit_uid,
                source,
                target.session_category.as_str(),
                ts,
                logical_date,
                now_ms(),
                device_id,
            ],
        )?;

        *guard = Some(ActiveSessionState {
            session_uid: new_uid,
            work_id: target.work_id,
            work_uid: target.work_uid.clone(),
            work_title: target.work_title.clone(),
            unit_id: target.unit_id,
            unit_uid: target.unit_uid.clone(),
            unit_label: target.unit_label.clone(),
            work_category: target.work_category,
            session_category: target.session_category,
            subcategory: target.subcategory.clone(),
            logical_date: logical_date.to_string(),
            last_activity_ms: ts,
            lookups_count: 0,
            cards_mined: 0,
            accumulator: SessionAccumulator::new(target.session_category),
        });
    }

    Ok(guard.as_mut().expect("active session present"))
}

pub(crate) fn rehydrate_accumulator_from_db(
    conn: &Connection,
    session_uid: &str,
    category: MediaCategory,
    cfg: &TelemetryConfig,
) -> Result<SessionAccumulator, DbError> {
    let mut acc = SessionAccumulator::new(category);
    if category.is_clock_paced() {
        let sess_totals: Option<(f64, f64, f64)> = conn
            .query_row(
                "SELECT active_reading_seconds, media_duration_seconds, raw_seconds
                 FROM sessions WHERE uid = ?1",
                params![session_uid],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        if let Some((active_sec, media_sec, raw_sec)) = sess_totals {
            acc.restore_clock_paced_state(active_sec, media_sec, raw_sec);
        }
    }

    let extra_re = cfg.compile_extra_regex();
    let mut ev_stmt = conn.prepare(
        "SELECT uid, timestamp_ms, raw_text, cleaned_char_count, pages_delta, media_position_ms, revision
         FROM reading_events
         WHERE session_uid = ?1
         ORDER BY timestamp_ms ASC, id ASC",
    )?;
    let ev_rows = ev_stmt.query_map(params![session_uid], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, i64>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, i64>(3)?,
            r.get::<_, i64>(4)?,
            r.get::<_, Option<i64>>(5)?,
            r.get::<_, i64>(6)?,
        ))
    })?;
    for row in ev_rows {
        let (uid, ts, raw_text, chars, pages, media_pos, rev) = row?;
        let (cleaned_text, _) =
            clean_text_for_stats(&raw_text, cfg.clamp_repetitions, extra_re.as_ref());
        acc.upsert_reading_event(uid, ts, &cleaned_text, chars, pages, media_pos, rev);
    }

    let mut br_stmt = conn.prepare(
        "SELECT timestamp_ms, kind FROM reading_breaks WHERE session_uid = ?1 ORDER BY timestamp_ms ASC",
    )?;
    let br_rows = br_stmt.query_map(params![session_uid], |r| {
        Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
    })?;
    for row in br_rows {
        let (ts, kind_str) = row?;
        if let Ok(kind) = BreakKind::from_db(&kind_str) {
            acc.add_break(ts, kind);
        }
    }

    let mut lk_stmt = conn.prepare(
        "SELECT timestamp_ms, dwell_ms FROM lookup_events WHERE session_uid = ?1 ORDER BY timestamp_ms ASC",
    )?;
    let lk_rows = lk_stmt.query_map(params![session_uid], |r| {
        Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?))
    })?;
    for row in lk_rows {
        let (ts, dwell) = row?;
        acc.add_lookup(ts, dwell);
    }

    Ok(acc)
}

fn persist_session_totals(
    tx: &Connection,
    session: &ActiveSessionState,
    cfg: &TelemetryConfig,
    device_id: &str,
) -> Result<(), DbError> {
    let totals = session.accumulator.compute_totals(cfg);
    tx.execute(
        "UPDATE sessions SET
            active_reading_seconds = ?2,
            lookup_seconds = ?3,
            raw_seconds = ?4,
            media_duration_seconds = ?5,
            characters_read = ?6,
            pages_read = ?7,
            lines_count = ?8,
            lookups_count = ?9,
            cards_mined = ?10,
            ended_at_ms = MAX(COALESCE(ended_at_ms, 0), ?11),
            updated_at = ?12,
            updated_by_device_id = ?13
         WHERE uid = ?1",
        params![
            session.session_uid,
            totals.active_reading_seconds,
            totals.lookup_seconds,
            totals.raw_seconds,
            totals.media_duration_seconds,
            totals.characters_read,
            totals.pages_read,
            totals.lines_count,
            session.lookups_count,
            session.cards_mined,
            session.last_activity_ms,
            now_ms(),
            device_id,
        ],
    )?;
    Ok(())
}

fn upsert_word_tx(
    tx: &Connection,
    headword: &str,
    reading: &str,
    ts: i64,
    work_id: i64,
    reading_event_uid: Option<&str>,
) -> Result<i64, DbError> {
    let valid_ev = valid_reading_event_uid(tx, reading_event_uid)?;
    let norm_reading = crate::nlp::katakana_to_hiragana(reading.trim());
    if norm_reading.is_empty() {
        if let Some(existing_id) = tx
            .query_row(
                "SELECT id FROM words WHERE headword = ?1 ORDER BY (reading != '') DESC, in_anki DESC, id ASC LIMIT 1",
                params![headword],
                |r| r.get::<_, i64>(0),
            )
            .optional()?
        {
            tx.execute(
                "UPDATE words SET last_seen_ms = MAX(COALESCE(last_seen_ms, 0), ?2) WHERE id = ?1",
                params![existing_id, ts],
            )?;
            return Ok(existing_id);
        }
    } else {
        let has_exact: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM words WHERE headword = ?1 AND reading = ?2)",
            params![headword, norm_reading],
            |r| r.get(0),
        )?;
        if !has_exact {
            tx.execute(
                "UPDATE words SET reading = ?2
                 WHERE id = (SELECT id FROM words WHERE headword = ?1 AND reading = '' ORDER BY in_anki DESC, id ASC LIMIT 1)",
                params![headword, norm_reading],
            )?;
        }
    }

    tx.execute(
        "INSERT INTO words (headword, reading, first_seen_ms, first_seen_event_uid, first_seen_work_id, last_seen_ms)
         VALUES (?1, ?2, ?3, ?4, ?5, ?3)
         ON CONFLICT(headword, reading) DO UPDATE SET
           last_seen_ms = MAX(COALESCE(words.last_seen_ms, 0), excluded.last_seen_ms)",
        params![headword, norm_reading, ts, valid_ev, work_id],
    )?;
    let id: i64 = tx.query_row(
        "SELECT id FROM words WHERE headword = ?1 AND reading = ?2",
        params![headword, norm_reading],
        |r| r.get(0),
    )?;
    Ok(id)
}

fn valid_reading_event_uid(tx: &Connection, uid: Option<&str>) -> Result<Option<String>, DbError> {
    let Some(u) = uid.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    let exists: Option<String> = tx
        .query_row(
            "SELECT uid FROM reading_events WHERE uid = ?1",
            params![u],
            |r| r.get(0),
        )
        .optional()?;
    Ok(exists)
}

fn valid_lookup_event_uid(tx: &Connection, uid: Option<&str>) -> Result<Option<String>, DbError> {
    let Some(u) = uid.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    let exists: Option<String> = tx
        .query_row(
            "SELECT uid FROM lookup_events WHERE uid = ?1",
            params![u],
            |r| r.get(0),
        )
        .optional()?;
    Ok(exists)
}

fn build_live_snapshot(
    conn: &Connection,
    cached: Option<&ActiveSessionState>,
) -> Result<LiveStatsSnapshot, DbError> {
    let cfg = load_telemetry_config(conn)?;
    let tz = parse_tz(&cfg.timezone_id);
    let now = now_ms();
    let today = logical_stats_date_str(now, tz, cfg.day_rollover_hour);

    let (today_imm, today_chars, today_mined, today_lookups): (f64, i64, i64, i64) = conn.query_row(
        "SELECT
            COALESCE(SUM(active_reading_seconds + lookup_seconds), 0.0),
            COALESCE(SUM(characters_read), 0),
            COALESCE(SUM(cards_mined), 0),
            COALESCE(SUM(lookups_count), 0)
         FROM sessions
         WHERE date_precision = 'day' AND anchor_date = ?1",
        params![today],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
    )?;

    if let Some(sess) = cached.filter(|s| s.logical_date == today) {
        let totals = sess.accumulator.compute_totals(&cfg);
        return Ok(LiveStatsSnapshot {
            logical_date: today,
            active_session_uid: Some(sess.session_uid.clone()),
            active_work_uid: Some(sess.work_uid.clone()),
            active_work_title: Some(sess.work_title.clone()),
            active_unit_uid: sess.unit_uid.clone(),
            active_unit_label: sess.unit_label.clone(),
            active_category: Some(sess.session_category),
            active_work_category: Some(sess.work_category),
            active_subcategory: Some(sess.subcategory.clone()),
            active_reading_seconds: totals.active_reading_seconds,
            lookup_seconds: totals.lookup_seconds,
            media_duration_seconds: totals.media_duration_seconds,
            characters_read: totals.characters_read,
            pages_read: totals.pages_read,
            lookups_count: sess.lookups_count,
            cards_mined: sess.cards_mined,
            live_cph: totals.live_cph,
            live_pph: totals.live_pph,
            today_total_immersion_seconds: today_imm,
            today_total_characters: today_chars,
            today_cards_mined: today_mined,
            today_lookups_count: today_lookups,
            updated_at_ms: now,
        });
    }

    Ok(LiveStatsSnapshot {
        logical_date: today,
        today_total_immersion_seconds: today_imm,
        today_total_characters: today_chars,
        today_cards_mined: today_mined,
        today_lookups_count: today_lookups,
        updated_at_ms: now,
        ..LiveStatsSnapshot::default()
    })
}

use std::collections::{BTreeMap, HashMap, HashSet};

use rusqlite::{params, Connection};

use crate::db::models::{is_manga_subcategory, MediaCategory};
use crate::db::{DbError, DbHandle, DbPriority};

use super::config::{load_telemetry_config, TelemetryConfig};
use super::runtime::rehydrate_accumulator_from_db;
use super::text_cleaner::clean_text_for_stats;
use super::time::{local_wall_hour, logical_stats_date_str, parse_tz};

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

pub async fn rebuild_stale_rollups(db: &DbHandle) -> Result<usize, DbError> {
    db.write_internal(DbPriority::Low, move |conn| {
        rebuild_stale_rollups_conn(conn, now_ms())
    })
    .await
}

pub fn invalidate_rollup_date(conn: &Connection, logical_date: &str) -> Result<(), DbError> {
    conn.execute(
        "DELETE FROM daily_rollups WHERE logical_date = ?1",
        params![logical_date],
    )?;
    conn.execute(
        "DELETE FROM work_daily_rollups WHERE logical_date = ?1",
        params![logical_date],
    )?;
    conn.execute(
        "DELETE FROM tag_daily_rollups WHERE logical_date = ?1",
        params![logical_date],
    )?;
    Ok(())
}

pub fn rebuild_stale_rollups_conn(conn: &mut Connection, now: i64) -> Result<usize, DbError> {
    let cfg = load_telemetry_config(conn)?;
    let hash = cfg.rollup_config_hash();
    let tz = parse_tz(&cfg.timezone_id);
    let today = logical_stats_date_str(now, tz, cfg.day_rollover_hour);

    let has_hash_mismatch: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM daily_rollups WHERE rollup_config_hash != ?1)",
        params![hash],
        |r| r.get(0),
    )?;

    let tx = conn.transaction()?;

    // Never persist today or future dates in historical daily_rollups.
    tx.execute(
        "DELETE FROM daily_rollups WHERE logical_date >= ?1",
        params![today],
    )?;
    tx.execute(
        "DELETE FROM work_daily_rollups WHERE logical_date >= ?1",
        params![today],
    )?;
    tx.execute(
        "DELETE FROM tag_daily_rollups WHERE logical_date >= ?1",
        params![today],
    )?;

    if has_hash_mismatch {
        reprice_event_backed_sessions_on_config_change(&tx, &cfg)?;
        tx.execute("DELETE FROM daily_rollups", [])?;
        tx.execute("DELETE FROM work_daily_rollups", [])?;
        tx.execute("DELETE FROM tag_daily_rollups", [])?;
    }

    // Find all historical day-precision session dates < today missing from daily_rollups or stale.
    let mut candidate_dates = HashSet::new();
    {
        let mut stmt = tx.prepare(
            "SELECT DISTINCT anchor_date FROM sessions
             WHERE date_precision = 'day' AND anchor_date < ?1",
        )?;
        let rows = stmt.query_map(params![today], |r| r.get::<_, String>(0))?;
        for r in rows {
            candidate_dates.insert(r?);
        }
    }

    let mut existing_fresh = HashSet::new();
    {
        let mut stmt = tx.prepare(
            "SELECT logical_date FROM daily_rollups WHERE rollup_config_hash = ?1",
        )?;
        let rows = stmt.query_map(params![hash], |r| r.get::<_, String>(0))?;
        for r in rows {
            existing_fresh.insert(r?);
        }
    }

    // Remove orphaned rollup dates that no longer have any sessions.
    for old_date in &existing_fresh {
        if !candidate_dates.contains(old_date) {
            invalidate_rollup_date(&tx, old_date)?;
        }
    }

    let stale_dates: Vec<String> = candidate_dates
        .into_iter()
        .filter(|d| !existing_fresh.contains(d))
        .collect();

    let count = stale_dates.len();
    for date in stale_dates {
        rebuild_single_date(&tx, &cfg, &hash, &date, now)?;
    }

    tx.commit()?;
    Ok(count)
}

fn reprice_event_backed_sessions_on_config_change(
    tx: &Connection,
    cfg: &TelemetryConfig,
) -> Result<(), DbError> {
    let tz = parse_tz(&cfg.timezone_id);
    let extra_re = cfg.compile_extra_regex();

    // Update logical_date on reading/lookup/mining events under new tz/rollover.
    {
        let mut stmt = tx.prepare(
            "SELECT uid, timestamp_ms, raw_text, cleaned_char_count, tokenized FROM reading_events",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, i64>(3)?,
                r.get::<_, i64>(4)?,
            ))
        })?;
        let mut updates = Vec::new();
        for r in rows {
            let (uid, ts, raw_text, existing_chars, tokenized) = r?;
            let new_date = logical_stats_date_str(ts, tz, cfg.day_rollover_hour);
            // Replay rows were deduplicated at ingest with cleaned_char_count=0 and tokenized=1.
            let chars = if existing_chars == 0 && tokenized == 1 {
                0
            } else {
                clean_text_for_stats(&raw_text, cfg.clamp_repetitions, extra_re.as_ref()).1 as i64
            };
            updates.push((uid, new_date, chars));
        }
        let mut upd = tx.prepare(
            "UPDATE reading_events SET logical_date = ?2, cleaned_char_count = ?3 WHERE uid = ?1",
        )?;
        for (uid, date, chars) in updates {
            upd.execute(params![uid, date, chars])?;
        }
    }

    for table in ["lookup_events", "mining_events"] {
        let sql = format!("SELECT uid, timestamp_ms FROM {table}");
        let mut stmt = tx.prepare(&sql)?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?;
        let mut updates = Vec::new();
        for r in rows {
            let (uid, ts) = r?;
            updates.push((uid, logical_stats_date_str(ts, tz, cfg.day_rollover_hour)));
        }
        let upd_sql = format!("UPDATE {table} SET logical_date = ?2 WHERE uid = ?1");
        let mut upd = tx.prepare(&upd_sql)?;
        for (uid, date) in updates {
            upd.execute(params![uid, date])?;
        }
    }

    // Recompute totals for all event-backed sessions.
    let mut sess_stmt = tx.prepare(
        "SELECT uid, source, category, started_at_ms FROM sessions WHERE is_event_backed = 1",
    )?;
    let sessions: Vec<(String, String, String, Option<i64>)> = sess_stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
        .collect::<Result<Vec<_>, _>>()?;

    for (uid, source, cat_str, started_ms) in sessions {
        let (active_reading_seconds, lookup_seconds, raw_seconds, characters_read, pages_read, lines_count) =
            if source == "gsm_import" {
                let mut ev_stmt = tx.prepare(
                    "SELECT timestamp_ms, cleaned_char_count, pages_delta
                     FROM reading_events
                     WHERE session_uid = ?1
                     ORDER BY timestamp_ms ASC, id ASC",
                )?;
                let rows: Vec<(i64, i64, i64)> = ev_stmt
                    .query_map(params![uid], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                    .collect::<Result<Vec<_>, _>>()?;
                let timestamps: Vec<i64> = rows.iter().map(|r| r.0).collect();
                let active = crate::nlp::gsm_import::compute_gsm_active_seconds(&timestamps);
                let chars: i64 = rows.iter().map(|r| r.1).sum();
                let pages: i64 = rows.iter().map(|r| r.2).sum();
                (active, 0.0, active, chars, pages, rows.len() as i64)
            } else {
                let category = MediaCategory::from_db(&cat_str).map_err(DbError::Validation)?;
                let acc = rehydrate_accumulator_from_db(tx, &uid, category, cfg)?;
                let totals = acc.compute_totals(cfg);
                (
                    totals.active_reading_seconds,
                    totals.lookup_seconds,
                    totals.raw_seconds,
                    totals.characters_read,
                    totals.pages_read,
                    totals.lines_count,
                )
            };
        let new_anchor = started_ms.map(|ts| logical_stats_date_str(ts, tz, cfg.day_rollover_hour));
        if let Some(anchor) = new_anchor {
            tx.execute(
                "UPDATE sessions SET
                    anchor_date = ?2,
                    active_reading_seconds = ?3,
                    lookup_seconds = ?4,
                    raw_seconds = ?5,
                    characters_read = ?6,
                    pages_read = ?7,
                    lines_count = ?8
                 WHERE uid = ?1",
                params![
                    uid,
                    anchor,
                    active_reading_seconds,
                    lookup_seconds,
                    raw_seconds,
                    characters_read,
                    pages_read,
                    lines_count,
                ],
            )?;
        } else {
            tx.execute(
                "UPDATE sessions SET
                    active_reading_seconds = ?2,
                    lookup_seconds = ?3,
                    raw_seconds = ?4,
                    characters_read = ?5,
                    pages_read = ?6,
                    lines_count = ?7
                 WHERE uid = ?1",
                params![
                    uid,
                    active_reading_seconds,
                    lookup_seconds,
                    raw_seconds,
                    characters_read,
                    pages_read,
                    lines_count,
                ],
            )?;
        }
    }

    Ok(())
}

pub(crate) struct SessionRollupRow {
    pub work_id: i64,
    pub unit_id: Option<i64>,
    pub category: MediaCategory,
    pub subcategory: String,
    pub started_at_ms: Option<i64>,
    pub active_reading_seconds: f64,
    pub lookup_seconds: f64,
    pub raw_seconds: f64,
    pub media_duration_seconds: f64,
    pub characters_read: i64,
    pub pages_read: i64,
    pub lines_count: i64,
    pub lookups_count: i64,
    pub cards_mined: i64,
}

fn rebuild_single_date(
    tx: &Connection,
    cfg: &TelemetryConfig,
    hash: &str,
    logical_date: &str,
    now: i64,
) -> Result<(), DbError> {
    invalidate_rollup_date(tx, logical_date)?;

    let mut stmt = tx.prepare(
        "SELECT s.work_id, s.unit_id, s.category, w.subcategory, s.started_at_ms,
                s.active_reading_seconds, s.lookup_seconds, s.raw_seconds, s.media_duration_seconds,
                s.characters_read, s.pages_read, s.lines_count, s.lookups_count, s.cards_mined
         FROM sessions s
         JOIN works w ON w.id = s.work_id
         WHERE s.date_precision = 'day' AND s.anchor_date = ?1",
    )?;
    let rows: Vec<SessionRollupRow> = stmt
        .query_map(params![logical_date], |r| {
            let cat_str: String = r.get(2)?;
            let category = MediaCategory::from_db(&cat_str).unwrap_or(MediaCategory::Reading);
            Ok(SessionRollupRow {
                work_id: r.get(0)?,
                unit_id: r.get(1)?,
                category,
                subcategory: r.get(3)?,
                started_at_ms: r.get(4)?,
                active_reading_seconds: r.get(5)?,
                lookup_seconds: r.get(6)?,
                raw_seconds: r.get(7)?,
                media_duration_seconds: r.get(8)?,
                characters_read: r.get(9)?,
                pages_read: r.get(10)?,
                lines_count: r.get(11)?,
                lookups_count: r.get(12)?,
                cards_mined: r.get(13)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;

    if rows.is_empty() {
        return Ok(());
    }

    let tz = parse_tz(&cfg.timezone_id);
    let mut watching_chars = 0i64;
    let mut watching_active_seconds = 0.0;
    let mut watching_lookup_seconds = 0.0;
    let mut watching_media_seconds = 0.0;
    let mut listening_chars = 0i64;
    let mut listening_active_seconds = 0.0;
    let mut listening_lookup_seconds = 0.0;
    let mut listening_media_seconds = 0.0;
    let mut reading_prose_chars = 0i64;
    let mut reading_prose_active_seconds = 0.0;
    let mut reading_prose_lookup_seconds = 0.0;
    let mut reading_manga_chars = 0i64;
    let mut reading_manga_pages = 0i64;
    let mut reading_manga_active_seconds = 0.0;
    let mut reading_manga_lookup_seconds = 0.0;
    let mut playing_vn_chars = 0i64;
    let mut playing_vn_active_seconds = 0.0;
    let mut playing_vn_lookup_seconds = 0.0;
    let mut playing_game_active_seconds = 0.0;
    let mut playing_game_lookup_seconds = 0.0;
    let mut lookup_seconds = 0.0;
    let mut raw_seconds = 0.0;
    let mut lookups_count = 0i64;
    let mut cards_mined = 0i64;
    let mut longest_session = 0.0_f64;
    let mut shortest_session = f64::MAX;
    let mut unique_works = HashSet::new();

    // Hourly activity & weighted speed buckets.
    let mut hourly_immersion: BTreeMap<u8, f64> = BTreeMap::new();
    let mut hourly_chars: BTreeMap<u8, i64> = BTreeMap::new();
    let mut hourly_active: BTreeMap<u8, f64> = BTreeMap::new();

    // Work/unit/category rollups: (work_id, unit_id_or_zero, category_str) -> totals
    #[derive(Default)]
    struct WorkAcc {
        chars: i64,
        pages: i64,
        active_s: f64,
        lookup_s: f64,
        media_s: f64,
        lines: i64,
        lookups: i64,
        mined: i64,
    }
    let mut work_map: HashMap<(i64, i64, &'static str), WorkAcc> = HashMap::new();

    for row in &rows {
        unique_works.insert(row.work_id);
        let imm = row.active_reading_seconds + row.lookup_seconds;
        if imm > 0.0 {
            longest_session = longest_session.max(imm);
            shortest_session = shortest_session.min(imm);
        }

        match row.category {
            MediaCategory::Watching => {
                watching_chars += row.characters_read;
                watching_active_seconds += row.active_reading_seconds;
                watching_lookup_seconds += row.lookup_seconds;
                watching_media_seconds += row.media_duration_seconds;
            }
            MediaCategory::Listening => {
                listening_chars += row.characters_read;
                listening_active_seconds += row.active_reading_seconds;
                listening_lookup_seconds += row.lookup_seconds;
                listening_media_seconds += row.media_duration_seconds;
            }
            MediaCategory::Reading => {
                if is_manga_subcategory(&row.subcategory)
                    || (row.pages_read > 0 && row.subcategory.eq_ignore_ascii_case("Unknown"))
                {
                    reading_manga_chars += row.characters_read;
                    reading_manga_pages += row.pages_read;
                    reading_manga_active_seconds += row.active_reading_seconds;
                    reading_manga_lookup_seconds += row.lookup_seconds;
                } else {
                    reading_prose_chars += row.characters_read;
                    reading_prose_active_seconds += row.active_reading_seconds;
                    reading_prose_lookup_seconds += row.lookup_seconds;
                }
            }
            MediaCategory::Playing => {
                if row.characters_read > 0 {
                    playing_vn_chars += row.characters_read;
                    playing_vn_active_seconds += row.active_reading_seconds;
                    playing_vn_lookup_seconds += row.lookup_seconds;
                } else {
                    playing_game_active_seconds += row.active_reading_seconds;
                    playing_game_lookup_seconds += row.lookup_seconds;
                }
            }
        }
        lookup_seconds += row.lookup_seconds;
        raw_seconds += row.raw_seconds;
        lookups_count += row.lookups_count;
        cards_mined += row.cards_mined;

        if let Some(ts) = row.started_at_ms {
            let hr = local_wall_hour(ts, tz);
            *hourly_immersion.entry(hr).or_insert(0.0) += imm;
            *hourly_chars.entry(hr).or_insert(0) += row.characters_read;
            *hourly_active.entry(hr).or_insert(0.0) += row.active_reading_seconds;
        }

        let w_entry = work_map
            .entry((row.work_id, row.unit_id.unwrap_or(0), row.category.as_str()))
            .or_default();
        w_entry.chars += row.characters_read;
        w_entry.pages += row.pages_read;
        w_entry.active_s += row.active_reading_seconds;
        w_entry.lookup_s += row.lookup_seconds;
        w_entry.media_s += row.media_duration_seconds;
        w_entry.lines += row.lines_count;
        w_entry.lookups += row.lookups_count;
        w_entry.mined += row.cards_mined;
    }

    let shortest = if shortest_session == f64::MAX {
        0.0
    } else {
        shortest_session
    };

    let hourly_activity_json = serde_json::to_string(&hourly_immersion).unwrap_or_else(|_| "{}".into());
    let mut hourly_speed_map: BTreeMap<u8, (i64, f64)> = BTreeMap::new();
    for (hr, chars) in hourly_chars {
        let act = hourly_active.get(&hr).copied().unwrap_or(0.0);
        hourly_speed_map.insert(hr, (chars, act));
    }
    let hourly_speed_json = serde_json::to_string(&hourly_speed_map).unwrap_or_else(|_| "{}".into());

    tx.execute(
        "INSERT INTO daily_rollups (
            logical_date, rollup_config_hash,
            watching_chars, watching_active_seconds, watching_lookup_seconds, watching_media_seconds,
            listening_chars, listening_active_seconds, listening_lookup_seconds, listening_media_seconds,
            reading_prose_chars, reading_prose_active_seconds, reading_prose_lookup_seconds,
            reading_manga_chars, reading_manga_pages, reading_manga_active_seconds, reading_manga_lookup_seconds,
            playing_vn_chars, playing_vn_active_seconds, playing_vn_lookup_seconds,
            playing_game_active_seconds, playing_game_lookup_seconds,
            lookup_seconds, raw_seconds, sessions_count,
            longest_session_seconds, shortest_session_seconds,
            lookups_count, cards_mined, unique_works_count,
            hourly_activity_json, hourly_speed_json, updated_at_ms
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24, ?25, ?26, ?27, ?28, ?29, ?30, ?31, ?32, ?33)",
        params![
            logical_date,
            hash,
            watching_chars,
            watching_active_seconds,
            watching_lookup_seconds,
            watching_media_seconds,
            listening_chars,
            listening_active_seconds,
            listening_lookup_seconds,
            listening_media_seconds,
            reading_prose_chars,
            reading_prose_active_seconds,
            reading_prose_lookup_seconds,
            reading_manga_chars,
            reading_manga_pages,
            reading_manga_active_seconds,
            reading_manga_lookup_seconds,
            playing_vn_chars,
            playing_vn_active_seconds,
            playing_vn_lookup_seconds,
            playing_game_active_seconds,
            playing_game_lookup_seconds,
            lookup_seconds,
            raw_seconds,
            rows.len() as i64,
            longest_session,
            shortest,
            lookups_count,
            cards_mined,
            unique_works.len() as i64,
            hourly_activity_json,
            hourly_speed_json,
            now,
        ],
    )?;

    // Persist work_daily_rollups
    {
        let mut w_stmt = tx.prepare(
            "INSERT INTO work_daily_rollups (
                logical_date, work_id, unit_id_or_zero, category,
                chars_read, pages_read, active_reading_seconds, lookup_seconds,
                media_duration_seconds, lines_count, lookups_count, cards_mined
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
        )?;
        for ((work_id, unit_or_zero, cat_str), acc) in &work_map {
            w_stmt.execute(params![
                logical_date,
                work_id,
                unit_or_zero,
                cat_str,
                acc.chars,
                acc.pages,
                acc.active_s,
                acc.lookup_s,
                acc.media_s,
                acc.lines,
                acc.lookups,
                acc.mined,
            ])?;
        }
    }

    // Persist tag_daily_rollups (aggregating across work_tags).
    tx.execute(
        "INSERT INTO tag_daily_rollups (
            logical_date, tag_id, chars_read, active_immersion_seconds, lookups_count, cards_mined
        )
        SELECT
            ?1,
            wt.tag_id,
            SUM(wdr.chars_read),
            SUM(wdr.active_reading_seconds + wdr.lookup_seconds),
            SUM(wdr.lookups_count),
            SUM(wdr.cards_mined)
        FROM work_daily_rollups wdr
        JOIN work_tags wt ON wt.work_id = wdr.work_id
        WHERE wdr.logical_date = ?1
        GROUP BY wt.tag_id",
        params![logical_date],
    )?;

    Ok(())
}

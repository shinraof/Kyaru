use std::collections::{BTreeMap, HashMap, HashSet};

use chrono::{Datelike, Duration, NaiveDate, Utc, Weekday};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::db::library::{resolve_effective_character_target, resolve_manual_reading_speed};
use crate::db::models::{is_manga_subcategory, MediaCategory};
use crate::db::DbError;

use super::config::load_telemetry_config;
use super::rollups::invalidate_rollup_date;
use super::time::{local_wall_hour, logical_stats_date, logical_stats_date_str, normalize_anchor_date, parse_tz, DatePrecision};

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManualSessionInput {
    pub work_uid: String,
    #[serde(default)]
    pub unit_uid: Option<String>,
    #[serde(default)]
    pub category: Option<MediaCategory>,
    pub date: String,
    #[serde(default)]
    pub date_precision: DatePrecision,
    #[serde(default)]
    pub duration_minutes: f64,
    #[serde(default)]
    pub characters_read: i64,
    #[serde(default)]
    pub pages_read: i64,
    #[serde(default)]
    pub cards_mined: i64,
    #[serde(default)]
    pub notes: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionSummary {
    pub uid: String,
    pub work_uid: String,
    pub work_title: String,
    pub work_variant: String,
    pub unit_uid: Option<String>,
    pub unit_label: Option<String>,
    pub source: String,
    pub category: MediaCategory,
    pub work_category: MediaCategory,
    pub subcategory: String,
    pub anchor_date: String,
    pub date_precision: DatePrecision,
    pub active_reading_seconds: f64,
    pub lookup_seconds: f64,
    pub media_duration_seconds: f64,
    pub characters_read: i64,
    pub pages_read: i64,
    pub lookups_count: i64,
    pub cards_mined: i64,
    pub notes: String,
    pub is_event_backed: bool,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TodaySummary {
    pub logical_date: String,
    pub watching_immersion_seconds: f64,
    pub watching_active_seconds: f64,
    pub watching_media_seconds: f64,
    pub watching_chars: i64,
    pub watching_study_ratio: f64,
    pub listening_immersion_seconds: f64,
    pub listening_active_seconds: f64,
    pub listening_media_seconds: f64,
    pub listening_chars: i64,
    pub listening_study_ratio: f64,
    pub reading_immersion_seconds: f64,
    pub reading_prose_chars: i64,
    pub reading_prose_active_seconds: f64,
    pub reading_prose_cph: f64,
    pub reading_manga_chars: i64,
    pub reading_manga_pages: i64,
    pub reading_manga_active_seconds: f64,
    pub reading_manga_pph: f64,
    pub reading_manga_cph: f64,
    pub playing_immersion_seconds: f64,
    pub playing_vn_chars: i64,
    pub playing_vn_active_seconds: f64,
    pub playing_vn_cph: f64,
    pub playing_game_immersion_seconds: f64,
    pub active_reading_seconds: f64,
    pub lookup_seconds: f64,
    pub total_immersion_seconds: f64,
    pub total_characters: i64,
    pub total_pages: i64,
    pub lookups_count: i64,
    pub cards_mined: i64,
    pub sessions_count: i64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StreakSummary {
    pub current_streak_days: i64,
    pub longest_streak_days: i64,
    pub active_days_total: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HeatmapCell {
    pub logical_date: String,
    pub immersion_seconds: f64,
    pub characters: i64,
    pub cards_mined: i64,
    pub lookups_count: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HourlyRhythmBin {
    pub hour: u8,
    pub immersion_seconds: f64,
    pub weighted_cph: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WeekdayRhythmBin {
    pub weekday_index: u8, // 0=Mon .. 6=Sun
    pub label: String,
    pub immersion_seconds: f64,
    pub characters: i64,
    pub active_days: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DashboardSnapshot {
    pub today: TodaySummary,
    pub all_time_immersion_seconds: f64,
    pub all_time_characters: i64,
    pub all_time_cards_mined: i64,
    pub streaks: StreakSummary,
    pub heatmap: Vec<HeatmapCell>,
    pub hourly_rhythm: Vec<HourlyRhythmBin>,
    pub weekday_rhythm: Vec<WeekdayRhythmBin>,
    pub recent_sessions: Vec<SessionSummary>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RangeBucket {
    #[default]
    Day,
    Week,
    Month,
    Year,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DashboardFilterRequest {
    #[serde(default)]
    pub category: Option<MediaCategory>,
    #[serde(default)]
    pub subcategory: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RangeGroupBy {
    #[default]
    Category,
    Subcategory,
    Tag,
    Work,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DashboardRangeRequest {
    #[serde(default)]
    pub start_date: String,
    #[serde(default)]
    pub end_date: String,
    #[serde(default)]
    pub bucket: RangeBucket,
    #[serde(default)]
    pub group_by: RangeGroupBy,
    #[serde(default)]
    pub category: Option<MediaCategory>,
    #[serde(default)]
    pub subcategory: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RangeBucketSeriesPoint {
    pub key: String,
    pub label: String,
    pub immersion_seconds: f64,
    pub characters: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DashboardRangeBucket {
    pub bucket_key: String,
    pub label: String,
    pub total_immersion_seconds: f64,
    pub total_characters: i64,
    pub series: Vec<RangeBucketSeriesPoint>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DashboardRangeResponse {
    pub buckets: Vec<DashboardRangeBucket>,
    pub series_keys: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UnitTelemetryRow {
    pub unit_uid: String,
    pub chars_read: i64,
    pub pages_read: i64,
    pub active_seconds: f64,
    pub lookup_seconds: f64,
    pub media_duration_seconds: f64,
    pub lookups_count: i64,
    pub cards_mined: i64,
    pub cph: f64,
    pub lookups_per_1k_chars: f64,
    pub lookups_per_active_hour: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkTelemetrySummary {
    pub work_uid: String,
    pub category: MediaCategory,
    pub subcategory: String,
    pub total_chars_read: i64,
    pub total_pages_read: i64,
    pub total_active_seconds: f64,
    pub total_lookup_seconds: f64,
    pub total_media_duration_seconds: f64,
    pub total_lookups: i64,
    pub total_cards_mined: i64,
    pub effective_speed_cph: f64,
    pub effective_speed_pph: f64,
    pub study_to_runtime_ratio: f64,
    pub effective_character_target: i64,
    pub estimated_hours_remaining: Option<f64>,
    pub per_unit: Vec<UnitTelemetryRow>,
}

pub fn log_manual_session(
    conn: &mut Connection,
    device_id: &str,
    input: ManualSessionInput,
) -> Result<(SessionSummary, Option<String>), DbError> {
    let cfg = load_telemetry_config(conn)?;
    let tz = parse_tz(&cfg.timezone_id);
    let now = now_ms();
    let today = logical_stats_date_str(now, tz, cfg.day_rollover_hour);
    let anchor_date = normalize_anchor_date(&input.date, input.date_precision)?;

    let (work_id, work_uid, work_title, work_variant, cat_str, subcategory): (
        i64,
        String,
        String,
        String,
        String,
        String,
    ) = conn
        .query_row(
            "SELECT id, uid, title, variant, category, subcategory FROM works WHERE uid = ?1",
            params![input.work_uid.trim()],
            |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                ))
            },
        )
        .optional()?
        .ok_or_else(|| DbError::NotFound(format!("Work {} not found", input.work_uid)))?;
    let work_category = MediaCategory::from_db(&cat_str).map_err(DbError::Validation)?;
    let session_category = input.category.unwrap_or(work_category);

    let mut unit_id: Option<i64> = None;
    let mut unit_uid: Option<String> = None;
    let mut unit_label: Option<String> = None;
    if let Some(ref u_uid) = input.unit_uid {
        let trimmed = u_uid.trim();
        if !trimmed.is_empty() {
            let (id, uid, num, utitle): (i64, String, String, String) = conn
                .query_row(
                    "SELECT id, uid, number_label, title FROM units WHERE uid = ?1 AND work_id = ?2",
                    params![trimmed, work_id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                )
                .optional()?
                .ok_or_else(|| DbError::NotFound(format!("Unit {trimmed} not found")))?;
            unit_id = Some(id);
            unit_uid = Some(uid);
            unit_label = Some(format_unit_label(&num, &utitle));
        }
    }

    let duration_seconds = if input.duration_minutes.is_finite() && input.duration_minutes > 0.0 {
        input.duration_minutes * 60.0
    } else {
        0.0
    };
    let chars = input.characters_read.max(0);
    let pages = input.pages_read.max(0);
    let mined = input.cards_mined.max(0);
    if duration_seconds <= 0.0 && chars <= 0 && pages <= 0 && mined <= 0 {
        return Err(DbError::Validation(
            "Session must log at least some duration, characters, pages, or cards mined".into(),
        ));
    }

    let uid = Uuid::new_v4().to_string();
    let media_duration = if session_category.is_clock_paced() {
        duration_seconds
    } else {
        0.0
    };
    let tx = conn.transaction()?;
    tx.execute(
        "INSERT INTO sessions (
            uid, work_id, work_uid, unit_id, unit_uid, source, source_external_id,
            category, anchor_date, date_precision,
            active_reading_seconds, lookup_seconds, raw_seconds, media_duration_seconds,
            characters_read, pages_read, lines_count, lookups_count, cards_mined, notes,
            is_event_backed, updated_at, updated_by_device_id
        ) VALUES (?1, ?2, ?3, ?4, ?5, 'manual', '', ?6, ?7, ?8, ?9, 0.0, ?9, ?10, ?11, ?12, 0, 0, ?13, ?14, 0, ?15, ?16)",
        params![
            uid,
            work_id,
            work_uid,
            unit_id,
            unit_uid,
            session_category.as_str(),
            anchor_date,
            input.date_precision.as_str(),
            duration_seconds,
            media_duration,
            chars,
            pages,
            mined,
            input.notes.trim(),
            now,
            device_id,
        ],
    )?;

    let stale_date = if input.date_precision == DatePrecision::Day && anchor_date < today {
        invalidate_rollup_date(&tx, &anchor_date)?;
        Some(anchor_date.clone())
    } else {
        None
    };
    tx.commit()?;

    Ok((
        SessionSummary {
            uid,
            work_uid,
            work_title,
            work_variant,
            unit_uid,
            unit_label,
            source: "manual".to_string(),
            category: session_category,
            work_category,
            subcategory,
            anchor_date,
            date_precision: input.date_precision,
            active_reading_seconds: duration_seconds,
            lookup_seconds: 0.0,
            media_duration_seconds: media_duration,
            characters_read: chars,
            pages_read: pages,
            lookups_count: 0,
            cards_mined: mined,
            notes: input.notes.trim().to_string(),
            is_event_backed: false,
            updated_at: now,
        },
        stale_date,
    ))
}

pub fn delete_session(conn: &mut Connection, session_uid: &str) -> Result<Option<String>, DbError> {
    let cfg = load_telemetry_config(conn)?;
    let tz = parse_tz(&cfg.timezone_id);
    let today = logical_stats_date_str(now_ms(), tz, cfg.day_rollover_hour);

    let info: Option<(i64, String, String)> = conn
        .query_row(
            "SELECT id, anchor_date, date_precision FROM sessions WHERE uid = ?1",
            params![session_uid.trim()],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;

    let Some((id, anchor_date, precision)) = info else {
        return Err(DbError::NotFound(format!("Session {session_uid} not found")));
    };

    let tx = conn.transaction()?;
    tx.execute("DELETE FROM sessions WHERE id = ?1", params![id])?;
    let stale_date = if precision == "day" && anchor_date < today {
        invalidate_rollup_date(&tx, &anchor_date)?;
        Some(anchor_date)
    } else {
        None
    };
    tx.commit()?;
    Ok(stale_date)
}

fn matches_category_subcategory_filter(
    session_category: &str,
    work_subcategory: &str,
    filter_cat: Option<MediaCategory>,
    filter_sub: Option<&str>,
) -> bool {
    if let Some(cat) = filter_cat {
        if !session_category.eq_ignore_ascii_case(cat.as_str()) {
            return false;
        }
    }
    if let Some(sub) = filter_sub.map(str::trim).filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("all")) {
        if !work_subcategory.eq_ignore_ascii_case(sub) {
            return false;
        }
    }
    true
}

pub fn get_dashboard_snapshot(
    conn: &Connection,
    now: i64,
    filter: &DashboardFilterRequest,
) -> Result<DashboardSnapshot, DbError> {
    let cfg = load_telemetry_config(conn)?;
    let tz = parse_tz(&cfg.timezone_id);
    let today_date = logical_stats_date(now, tz, cfg.day_rollover_hour);
    let today_str = today_date.format("%Y-%m-%d").to_string();
    let filter_sub = filter
        .subcategory
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("all"));
    let is_filtered = filter.category.is_some() || filter_sub.is_some();

    // 1. Live Today calculation directly from today's sessions (respecting optional filter).
    let today = compute_live_today(conn, &today_str, filter.category, filter_sub)?;

    // 2. Historical daily_rollups (< today) when unfiltered, or direct filtered session scan.
    let mut day_map: BTreeMap<String, HeatmapCell> = BTreeMap::new();
    let mut hourly_imm = [0.0_f64; 24];
    let mut hourly_chars = [0_i64; 24];
    let mut hourly_active = [0.0_f64; 24];

    let mut hist_imm = 0.0_f64;
    let mut hist_chars = 0_i64;
    let mut hist_mined = 0_i64;

    if !is_filtered {
        let mut stmt = conn.prepare(
            "SELECT logical_date,
                    watching_chars + listening_chars + reading_prose_chars + reading_manga_chars + playing_vn_chars,
                    watching_active_seconds + watching_lookup_seconds
                        + listening_active_seconds + listening_lookup_seconds
                        + reading_prose_active_seconds + reading_prose_lookup_seconds
                        + reading_manga_active_seconds + reading_manga_lookup_seconds
                        + playing_vn_active_seconds + playing_vn_lookup_seconds
                        + playing_game_active_seconds + playing_game_lookup_seconds,
                    lookups_count,
                    cards_mined,
                    hourly_activity_json,
                    hourly_speed_json
             FROM daily_rollups
             WHERE logical_date < ?1",
        )?;
        let rows = stmt.query_map(params![today_str], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, f64>(2)?,
                r.get::<_, i64>(3)?,
                r.get::<_, i64>(4)?,
                r.get::<_, String>(5)?,
                r.get::<_, String>(6)?,
            ))
        })?;

        for row in rows {
            let (date, chars, imm, lookups, mined, hr_act_json, hr_spd_json) = row?;
            hist_imm += imm;
            hist_chars += chars;
            hist_mined += mined;
            day_map.insert(
                date.clone(),
                HeatmapCell {
                    logical_date: date,
                    immersion_seconds: imm,
                    characters: chars,
                    cards_mined: mined,
                    lookups_count: lookups,
                },
            );

            if let Ok(map) = serde_json::from_str::<HashMap<u8, f64>>(&hr_act_json) {
                for (hr, sec) in map {
                    if (hr as usize) < 24 {
                        hourly_imm[hr as usize] += sec;
                    }
                }
            }
            if let Ok(map) = serde_json::from_str::<HashMap<u8, (i64, f64)>>(&hr_spd_json) {
                for (hr, (c, a)) in map {
                    if (hr as usize) < 24 {
                        hourly_chars[hr as usize] += c;
                        hourly_active[hr as usize] += a;
                    }
                }
            }
        }
    }

    // Historical day-precision sessions < today (unrolled when unfiltered, or all matching when filtered).
    {
        let sql = if is_filtered {
            "SELECT s.anchor_date, s.started_at_ms, s.category, w.subcategory,
                    s.active_reading_seconds, s.lookup_seconds, s.characters_read, s.lookups_count, s.cards_mined
             FROM sessions s
             JOIN works w ON w.id = s.work_id
             WHERE s.date_precision = 'day' AND s.anchor_date < ?1"
        } else {
            "SELECT s.anchor_date, s.started_at_ms, s.category, w.subcategory,
                    s.active_reading_seconds, s.lookup_seconds, s.characters_read, s.lookups_count, s.cards_mined
             FROM sessions s
             JOIN works w ON w.id = s.work_id
             WHERE s.date_precision = 'day'
               AND s.anchor_date < ?1
               AND NOT EXISTS (SELECT 1 FROM daily_rollups dr WHERE dr.logical_date = s.anchor_date)"
        };
        let mut stmt = conn.prepare(sql)?;
        let rows = stmt.query_map(params![today_str], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, Option<i64>>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, f64>(4)?,
                r.get::<_, f64>(5)?,
                r.get::<_, i64>(6)?,
                r.get::<_, i64>(7)?,
                r.get::<_, i64>(8)?,
            ))
        })?;
        for row in rows {
            let (date, started_ms, cat_str, sub_str, act, lk_s, chars, lk_cnt, mined) = row?;
            if !matches_category_subcategory_filter(&cat_str, &sub_str, filter.category, filter_sub) {
                continue;
            }
            let imm = act + lk_s;
            hist_imm += imm;
            hist_chars += chars;
            hist_mined += mined;
            let entry = day_map.entry(date.clone()).or_insert(HeatmapCell {
                logical_date: date,
                immersion_seconds: 0.0,
                characters: 0,
                cards_mined: 0,
                lookups_count: 0,
            });
            entry.immersion_seconds += imm;
            entry.characters += chars;
            entry.cards_mined += mined;
            entry.lookups_count += lk_cnt;
            if let Some(ts) = started_ms {
                let hr = local_wall_hour(ts, tz) as usize;
                if hr < 24 {
                    hourly_imm[hr] += imm;
                    hourly_chars[hr] += chars;
                    hourly_active[hr] += act;
                }
            }
        }
    }

    // Add today's live session stats to day_map & hourly buckets.
    if today.total_immersion_seconds > 0.0 || today.total_characters > 0 || today.cards_mined > 0 {
        day_map.insert(
            today_str.clone(),
            HeatmapCell {
                logical_date: today_str.clone(),
                immersion_seconds: today.total_immersion_seconds,
                characters: today.total_characters,
                cards_mined: today.cards_mined,
                lookups_count: today.lookups_count,
            },
        );
    }
    {
        let mut stmt = conn.prepare(
            "SELECT s.started_at_ms, s.category, w.subcategory,
                    s.active_reading_seconds, s.lookup_seconds, s.characters_read
             FROM sessions s
             JOIN works w ON w.id = s.work_id
             WHERE s.date_precision = 'day' AND s.anchor_date = ?1 AND s.started_at_ms IS NOT NULL",
        )?;
        let rows = stmt.query_map(params![today_str], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, f64>(3)?,
                r.get::<_, f64>(4)?,
                r.get::<_, i64>(5)?,
            ))
        })?;
        for row in rows {
            let (ts, cat_str, sub_str, act, lk_s, chars) = row?;
            if !matches_category_subcategory_filter(&cat_str, &sub_str, filter.category, filter_sub) {
                continue;
            }
            let hr = local_wall_hour(ts, tz) as usize;
            if hr < 24 {
                hourly_imm[hr] += act + lk_s;
                hourly_chars[hr] += chars;
                hourly_active[hr] += act;
            }
        }
    }

    // Include coarse month/year manual sessions in all-time totals.
    let (mut coarse_imm, mut coarse_chars, mut coarse_mined) = (0.0_f64, 0_i64, 0_i64);
    {
        let mut stmt = conn.prepare(
            "SELECT s.category, w.subcategory,
                    s.active_reading_seconds + s.lookup_seconds, s.characters_read, s.cards_mined
             FROM sessions s
             JOIN works w ON w.id = s.work_id
             WHERE s.date_precision != 'day'",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, f64>(2)?,
                r.get::<_, i64>(3)?,
                r.get::<_, i64>(4)?,
            ))
        })?;
        for row in rows {
            let (cat_str, sub_str, imm, chars, mined) = row?;
            if matches_category_subcategory_filter(&cat_str, &sub_str, filter.category, filter_sub) {
                coarse_imm += imm;
                coarse_chars += chars;
                coarse_mined += mined;
            }
        }
    }

    // Build 365-day heatmap ending at today_date.
    let start_365 = today_date - chrono::Duration::days(364);
    let mut heatmap = Vec::with_capacity(365);
    let mut cur = start_365;
    while cur <= today_date {
        let key = cur.format("%Y-%m-%d").to_string();
        if let Some(cell) = day_map.get(&key) {
            heatmap.push(cell.clone());
        } else {
            heatmap.push(HeatmapCell {
                logical_date: key,
                immersion_seconds: 0.0,
                characters: 0,
                cards_mined: 0,
                lookups_count: 0,
            });
        }
        cur = cur.succ_opt().unwrap_or(cur);
    }

    let streaks = compute_streaks(&day_map, today_date);
    let hourly_rhythm: Vec<HourlyRhythmBin> = (0..24)
        .map(|hr| {
            let active = hourly_active[hr];
            let weighted_cph = if active > 5.0 && hourly_chars[hr] > 0 {
                (hourly_chars[hr] as f64 * 3600.0) / active
            } else {
                0.0
            };
            HourlyRhythmBin {
                hour: hr as u8,
                immersion_seconds: hourly_imm[hr],
                weighted_cph,
            }
        })
        .collect();

    let weekday_rhythm = compute_weekday_rhythm(&day_map);
    let recent_sessions = list_recent_sessions(conn, 30, filter.category, filter_sub)?;

    Ok(DashboardSnapshot {
        all_time_immersion_seconds: hist_imm + today.total_immersion_seconds + coarse_imm,
        all_time_characters: hist_chars + today.total_characters + coarse_chars,
        all_time_cards_mined: hist_mined + today.cards_mined + coarse_mined,
        today,
        streaks,
        heatmap,
        hourly_rhythm,
        weekday_rhythm,
        recent_sessions,
    })
}

fn compute_live_today(
    conn: &Connection,
    today_str: &str,
    filter_cat: Option<MediaCategory>,
    filter_sub: Option<&str>,
) -> Result<TodaySummary, DbError> {
    let mut out = TodaySummary {
        logical_date: today_str.to_string(),
        ..TodaySummary::default()
    };

    let mut stmt = conn.prepare(
        "SELECT s.category, w.subcategory, s.active_reading_seconds, s.lookup_seconds,
                s.media_duration_seconds, s.characters_read, s.pages_read,
                s.lookups_count, s.cards_mined
         FROM sessions s
         JOIN works w ON w.id = s.work_id
         WHERE s.date_precision = 'day' AND s.anchor_date = ?1",
    )?;
    let rows = stmt.query_map(params![today_str], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, f64>(2)?,
            r.get::<_, f64>(3)?,
            r.get::<_, f64>(4)?,
            r.get::<_, i64>(5)?,
            r.get::<_, i64>(6)?,
            r.get::<_, i64>(7)?,
            r.get::<_, i64>(8)?,
        ))
    })?;

    for row in rows {
        let (cat_str, sub_str, act, lk_s, media_s, chars, pages, lk_cnt, mined) = row?;
        if !matches_category_subcategory_filter(&cat_str, &sub_str, filter_cat, filter_sub) {
            continue;
        }
        let category = MediaCategory::from_db(&cat_str).unwrap_or(MediaCategory::Reading);
        let imm = act + lk_s;
        out.sessions_count += 1;
        out.active_reading_seconds += act;
        out.lookup_seconds += lk_s;
        out.lookups_count += lk_cnt;
        out.cards_mined += mined;
        out.total_characters += chars;
        out.total_pages += pages;
        out.total_immersion_seconds += imm;

        match category {
            MediaCategory::Watching => {
                out.watching_immersion_seconds += imm;
                out.watching_active_seconds += act;
                out.watching_media_seconds += media_s;
                out.watching_chars += chars;
            }
            MediaCategory::Listening => {
                out.listening_immersion_seconds += imm;
                out.listening_active_seconds += act;
                out.listening_media_seconds += media_s;
                out.listening_chars += chars;
            }
            MediaCategory::Reading => {
                out.reading_immersion_seconds += imm;
                if is_manga_subcategory(&sub_str)
                    || (pages > 0 && sub_str.eq_ignore_ascii_case("Unknown"))
                {
                    out.reading_manga_chars += chars;
                    out.reading_manga_pages += pages;
                    out.reading_manga_active_seconds += act;
                } else {
                    out.reading_prose_chars += chars;
                    out.reading_prose_active_seconds += act;
                }
            }
            MediaCategory::Playing => {
                out.playing_immersion_seconds += imm;
                if chars > 0 {
                    out.playing_vn_chars += chars;
                    out.playing_vn_active_seconds += act;
                } else {
                    out.playing_game_immersion_seconds += imm;
                }
            }
        }
    }

    out.reading_prose_cph = weighted_rate(out.reading_prose_chars as f64, out.reading_prose_active_seconds);
    out.reading_manga_cph = weighted_rate(out.reading_manga_chars as f64, out.reading_manga_active_seconds);
    out.reading_manga_pph = weighted_rate(out.reading_manga_pages as f64, out.reading_manga_active_seconds);
    out.playing_vn_cph = weighted_rate(out.playing_vn_chars as f64, out.playing_vn_active_seconds);
    out.watching_study_ratio = if out.watching_media_seconds > 1.0 {
        out.watching_immersion_seconds / out.watching_media_seconds
    } else {
        0.0
    };
    out.listening_study_ratio = if out.listening_media_seconds > 1.0 {
        out.listening_immersion_seconds / out.listening_media_seconds
    } else {
        0.0
    };

    Ok(out)
}

fn weighted_rate(numerator: f64, active_seconds: f64) -> f64 {
    if active_seconds > 5.0 && numerator > 0.0 {
        (numerator * 3600.0) / active_seconds
    } else {
        0.0
    }
}

fn compute_streaks(day_map: &BTreeMap<String, HeatmapCell>, today: NaiveDate) -> StreakSummary {
    let active_dates: HashSet<NaiveDate> = day_map
        .iter()
        .filter(|(_, c)| c.immersion_seconds > 0.0 || c.characters > 0 || c.cards_mined > 0)
        .filter_map(|(k, _)| NaiveDate::parse_from_str(k, "%Y-%m-%d").ok())
        .collect();

    if active_dates.is_empty() {
        return StreakSummary::default();
    }

    let mut sorted: Vec<NaiveDate> = active_dates.iter().copied().collect();
    sorted.sort_unstable();

    let mut longest = 0i64;
    let mut run = 0i64;
    let mut prev: Option<NaiveDate> = None;
    for d in &sorted {
        if let Some(p) = prev {
            if p.succ_opt() == Some(*d) {
                run += 1;
            } else {
                run = 1;
            }
        } else {
            run = 1;
        }
        longest = longest.max(run);
        prev = Some(*d);
    }

    // Current streak counts back from today (or yesterday if today has no activity yet).
    let mut current = 0i64;
    let mut cursor = if active_dates.contains(&today) {
        today
    } else {
        today.pred_opt().unwrap_or(today)
    };
    while active_dates.contains(&cursor) {
        current += 1;
        let Some(p) = cursor.pred_opt() else { break };
        cursor = p;
    }

    StreakSummary {
        current_streak_days: current,
        longest_streak_days: longest,
        active_days_total: active_dates.len() as i64,
    }
}

fn compute_weekday_rhythm(day_map: &BTreeMap<String, HeatmapCell>) -> Vec<WeekdayRhythmBin> {
    let labels = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
    let mut imm = [0.0_f64; 7];
    let mut chars = [0_i64; 7];
    let mut counts = [0_i64; 7];

    for (date_str, cell) in day_map {
        if cell.immersion_seconds <= 0.0 && cell.characters <= 0 {
            continue;
        }
        if let Ok(d) = NaiveDate::parse_from_str(date_str, "%Y-%m-%d") {
            let idx = match d.weekday() {
                Weekday::Mon => 0,
                Weekday::Tue => 1,
                Weekday::Wed => 2,
                Weekday::Thu => 3,
                Weekday::Fri => 4,
                Weekday::Sat => 5,
                Weekday::Sun => 6,
            };
            imm[idx] += cell.immersion_seconds;
            chars[idx] += cell.characters;
            counts[idx] += 1;
        }
    }

    (0..7)
        .map(|i| WeekdayRhythmBin {
            weekday_index: i as u8,
            label: labels[i].to_string(),
            immersion_seconds: imm[i],
            characters: chars[i],
            active_days: counts[i],
        })
        .collect()
}

fn session_summary_from_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<SessionSummary> {
    let u_num: Option<String> = r.get(5)?;
    let u_title: Option<String> = r.get(6)?;
    let unit_label = match (u_num, u_title) {
        (Some(n), Some(t)) => Some(format_unit_label(&n, &t)),
        _ => None,
    };
    let cat_str: String = r.get(8)?;
    let w_cat_str: String = r.get(9)?;
    let sub_str: String = r.get(10)?;
    let prec_str: String = r.get(12)?;
    Ok(SessionSummary {
        uid: r.get(0)?,
        work_uid: r.get(1)?,
        work_title: r.get(2)?,
        work_variant: r.get(3)?,
        unit_uid: r.get(4)?,
        unit_label,
        source: r.get(7)?,
        category: MediaCategory::from_db(&cat_str).unwrap_or(MediaCategory::Reading),
        work_category: MediaCategory::from_db(&w_cat_str).unwrap_or(MediaCategory::Reading),
        subcategory: sub_str,
        anchor_date: r.get(11)?,
        date_precision: DatePrecision::from_db(&prec_str).unwrap_or(DatePrecision::Day),
        active_reading_seconds: r.get(13)?,
        lookup_seconds: r.get(14)?,
        media_duration_seconds: r.get(15)?,
        characters_read: r.get(16)?,
        pages_read: r.get(17)?,
        lookups_count: r.get(18)?,
        cards_mined: r.get(19)?,
        notes: r.get(20)?,
        is_event_backed: r.get::<_, i64>(21)? == 1,
        updated_at: r.get(22)?,
    })
}

pub fn list_recent_sessions(
    conn: &Connection,
    limit: usize,
    filter_cat: Option<MediaCategory>,
    filter_sub: Option<&str>,
) -> Result<Vec<SessionSummary>, DbError> {
    let fetch_limit = if filter_cat.is_some() || filter_sub.is_some() {
        (limit * 6).max(200)
    } else {
        limit
    };
    let mut stmt = conn.prepare(
        "SELECT s.uid, s.work_uid, w.title, w.variant, s.unit_uid, u.number_label, u.title,
                s.source, s.category, w.category, w.subcategory, s.anchor_date, s.date_precision,
                s.active_reading_seconds, s.lookup_seconds, s.media_duration_seconds,
                s.characters_read, s.pages_read, s.lookups_count, s.cards_mined,
                s.notes, s.is_event_backed, s.updated_at
         FROM sessions s
         JOIN works w ON w.id = s.work_id
         LEFT JOIN units u ON u.id = s.unit_id
         ORDER BY s.effective_end DESC, s.precision_key_length ASC, s.id DESC
         LIMIT ?1",
    )?;
    let rows = stmt.query_map(params![fetch_limit as i64], session_summary_from_row)?;
    let mut out = Vec::new();
    for r in rows {
        let s = r?;
        if matches_category_subcategory_filter(
            s.category.as_str(),
            &s.subcategory,
            filter_cat,
            filter_sub,
        ) {
            out.push(s);
            if out.len() >= limit {
                break;
            }
        }
    }
    Ok(out)
}

pub fn list_work_sessions(
    conn: &Connection,
    work_uid: &str,
    limit: usize,
) -> Result<Vec<SessionSummary>, DbError> {
    let clamped = limit.clamp(1, 500) as i64;
    let mut stmt = conn.prepare(
        "SELECT s.uid, s.work_uid, w.title, w.variant, s.unit_uid, u.number_label, u.title,
                s.source, s.category, w.category, w.subcategory, s.anchor_date, s.date_precision,
                s.active_reading_seconds, s.lookup_seconds, s.media_duration_seconds,
                s.characters_read, s.pages_read, s.lookups_count, s.cards_mined,
                s.notes, s.is_event_backed, s.updated_at
         FROM sessions s
         JOIN works w ON w.id = s.work_id
         LEFT JOIN units u ON u.id = s.unit_id
         WHERE w.uid = ?1
         ORDER BY s.effective_end DESC, s.precision_key_length ASC, s.id DESC
         LIMIT ?2",
    )?;
    let rows = stmt.query_map(params![work_uid.trim(), clamped], session_summary_from_row)?;
    let mut out = Vec::new();
    for r in rows {
        out.push(r?);
    }
    Ok(out)
}

pub fn get_dashboard_range(
    conn: &Connection,
    req: &DashboardRangeRequest,
) -> Result<DashboardRangeResponse, DbError> {
    let cfg = load_telemetry_config(conn)?;
    let tz = parse_tz(&cfg.timezone_id);
    let today_str = logical_stats_date_str(Utc::now().timestamp_millis(), tz, cfg.day_rollover_hour);
    let today_date = NaiveDate::parse_from_str(&today_str, "%Y-%m-%d")
        .unwrap_or_else(|_| Utc::now().date_naive());

    let end = if req.end_date.trim().is_empty() {
        today_date
    } else {
        NaiveDate::parse_from_str(req.end_date.trim(), "%Y-%m-%d").map_err(|_| {
            DbError::Validation(format!("Invalid endDate '{}'", req.end_date))
        })?
    };
    let start = if req.start_date.trim().is_empty() {
        end - Duration::days(29)
    } else {
        NaiveDate::parse_from_str(req.start_date.trim(), "%Y-%m-%d").map_err(|_| {
            DbError::Validation(format!("Invalid startDate '{}'", req.start_date))
        })?
    };
    if end < start {
        return Err(DbError::Validation("endDate must be >= startDate".into()));
    }

    let mut work_tags_map: HashMap<i64, Vec<(String, String)>> = HashMap::new();
    if req.group_by == RangeGroupBy::Tag {
        let mut t_stmt = conn.prepare(
            "SELECT wt.work_id, t.uid, t.namespace || ':' || t.name
             FROM work_tags wt
             JOIN tags t ON t.id = wt.tag_id",
        )?;
        let rows = t_stmt.query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        })?;
        for r in rows {
            let (w_id, t_uid, t_label) = r?;
            work_tags_map.entry(w_id).or_default().push((t_uid, t_label));
        }
    }

    #[derive(Default)]
    struct BucketAcc {
        label: String,
        total_imm: f64,
        total_chars: i64,
        series: BTreeMap<String, (String, f64, i64)>,
    }

    let mut buckets: BTreeMap<String, BucketAcc> = BTreeMap::new();
    let mut series_keys_set: BTreeMap<String, String> = BTreeMap::new();

    let start_str = start.format("%Y-%m-%d").to_string();
    let end_str = end.format("%Y-%m-%d").to_string();
    let include_month = i64::from(req.bucket == RangeBucket::Month);
    let include_year = i64::from(req.bucket == RangeBucket::Year);
    let start_ym = start.format("%Y-%m").to_string();
    let end_ym = end.format("%Y-%m").to_string();
    let start_y = start.format("%Y").to_string();
    let end_y = end.format("%Y").to_string();

    let filter_sub = req
        .subcategory
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("all"));
    let is_filtered = req.category.is_some() || filter_sub.is_some();

    let mut used_tag_rollups = false;
    if !is_filtered && req.group_by == RangeGroupBy::Tag && start_str < today_str {
        let hist_end = if end_str < today_str {
            end_str.clone()
        } else {
            (today_date - Duration::days(1)).format("%Y-%m-%d").to_string()
        };
        if hist_end >= start_str {
            let rollup_count: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM daily_rollups WHERE logical_date >= ?1 AND logical_date <= ?2",
                    params![start_str, hist_end],
                    |r| r.get(0),
                )
                .unwrap_or(0);
            if rollup_count > 0 {
                used_tag_rollups = true;
                let mut d_stmt = conn.prepare(
                    "SELECT logical_date,
                            watching_active_seconds + watching_lookup_seconds
                                + listening_active_seconds + listening_lookup_seconds
                                + reading_prose_active_seconds + reading_prose_lookup_seconds
                                + reading_manga_active_seconds + reading_manga_lookup_seconds
                                + playing_vn_active_seconds + playing_vn_lookup_seconds
                                + playing_game_active_seconds + playing_game_lookup_seconds,
                            watching_chars + listening_chars + reading_prose_chars + reading_manga_chars + playing_vn_chars
                     FROM daily_rollups WHERE logical_date >= ?1 AND logical_date <= ?2",
                )?;
                let d_rows = d_stmt.query_map(params![start_str, hist_end], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, f64>(1)?,
                        r.get::<_, i64>(2)?,
                    ))
                })?;
                for r in d_rows {
                    let (date_str, imm, chars) = r?;
                    let Ok(d) = NaiveDate::parse_from_str(&date_str, "%Y-%m-%d") else {
                        continue;
                    };
                    let (b_key, b_label) = bucket_key_and_label(d, req.bucket);
                    let b_entry = buckets.entry(b_key).or_insert_with(|| BucketAcc {
                        label: b_label,
                        ..BucketAcc::default()
                    });
                    b_entry.total_imm += imm;
                    b_entry.total_chars += chars;
                }

                let mut tr_stmt = conn.prepare(
                    "SELECT tr.logical_date, t.uid, t.namespace || ':' || t.name, tr.active_immersion_seconds, tr.chars_read
                     FROM tag_daily_rollups tr
                     JOIN tags t ON t.id = tr.tag_id
                     WHERE tr.logical_date >= ?1 AND tr.logical_date <= ?2",
                )?;
                let tr_rows = tr_stmt.query_map(params![start_str, hist_end], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, f64>(3)?,
                        r.get::<_, i64>(4)?,
                    ))
                })?;
                for r in tr_rows {
                    let (date_str, t_uid, t_label, imm, chars) = r?;
                    let Ok(d) = NaiveDate::parse_from_str(&date_str, "%Y-%m-%d") else {
                        continue;
                    };
                    let (b_key, b_label) = bucket_key_and_label(d, req.bucket);
                    let b_entry = buckets.entry(b_key).or_insert_with(|| BucketAcc {
                        label: b_label,
                        ..BucketAcc::default()
                    });
                    series_keys_set.insert(t_uid.clone(), t_label.clone());
                    let s = b_entry
                        .series
                        .entry(t_uid)
                        .or_insert((t_label, 0.0, 0));
                    s.1 += imm;
                    s.2 += chars;
                }
            }
        }
    }

    let day_min = if used_tag_rollups { &today_str } else { &start_str };
    let mut stmt = conn.prepare(
        "SELECT s.anchor_date, s.date_precision, s.work_id, s.work_uid, w.title, s.category, w.subcategory,
                s.active_reading_seconds + s.lookup_seconds, s.characters_read
         FROM sessions s
         JOIN works w ON w.id = s.work_id
         WHERE (
             (s.date_precision = 'day' AND s.anchor_date >= ?1 AND s.anchor_date <= ?2)
             OR (?3 = 1 AND s.date_precision = 'month' AND s.anchor_date >= ?4 AND s.anchor_date <= ?5)
             OR (?6 = 1 AND s.date_precision = 'year' AND s.anchor_date >= ?7 AND s.anchor_date <= ?8)
         )",
    )?;
    let rows = stmt.query_map(
        params![
            day_min,
            end_str,
            include_month,
            start_ym,
            end_ym,
            include_year,
            start_y,
            end_y
        ],
        |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, String>(5)?,
                r.get::<_, String>(6)?,
                r.get::<_, f64>(7)?,
                r.get::<_, i64>(8)?,
            ))
        },
    )?;

    for r in rows {
        let (date_str, precision, work_id, work_uid, work_title, category, subcategory, imm, chars) = r?;
        if !matches_category_subcategory_filter(&category, &subcategory, req.category, filter_sub) {
            continue;
        }
        let (b_key, b_label) = match precision.as_str() {
            "month" | "year" => (date_str.clone(), date_str),
            _ => {
                let Ok(d) = NaiveDate::parse_from_str(&date_str, "%Y-%m-%d") else {
                    continue;
                };
                bucket_key_and_label(d, req.bucket)
            }
        };
        let b_entry = buckets.entry(b_key).or_insert_with(|| BucketAcc {
            label: b_label,
            ..BucketAcc::default()
        });
        b_entry.total_imm += imm;
        b_entry.total_chars += chars;

        match req.group_by {
            RangeGroupBy::Category => {
                series_keys_set.insert(category.clone(), category.clone());
                let s = b_entry
                    .series
                    .entry(category.clone())
                    .or_insert((category, 0.0, 0));
                s.1 += imm;
                s.2 += chars;
            }
            RangeGroupBy::Subcategory => {
                let sub_label = if subcategory.trim().is_empty() {
                    "Unknown".to_string()
                } else {
                    subcategory.clone()
                };
                series_keys_set.insert(sub_label.clone(), sub_label.clone());
                let s = b_entry
                    .series
                    .entry(sub_label.clone())
                    .or_insert((sub_label, 0.0, 0));
                s.1 += imm;
                s.2 += chars;
            }
            RangeGroupBy::Work => {
                series_keys_set.insert(work_uid.clone(), work_title.clone());
                let s = b_entry
                    .series
                    .entry(work_uid)
                    .or_insert((work_title, 0.0, 0));
                s.1 += imm;
                s.2 += chars;
            }
            RangeGroupBy::Tag => {
                if let Some(tags) = work_tags_map.get(&work_id) {
                    for (t_uid, t_label) in tags {
                        series_keys_set.insert(t_uid.clone(), t_label.clone());
                        let s = b_entry
                            .series
                            .entry(t_uid.clone())
                            .or_insert((t_label.clone(), 0.0, 0));
                        s.1 += imm;
                        s.2 += chars;
                    }
                } else {
                    let key = "untagged".to_string();
                    series_keys_set.insert(key.clone(), "Untagged".to_string());
                    let s = b_entry
                        .series
                        .entry(key)
                        .or_insert(("Untagged".to_string(), 0.0, 0));
                    s.1 += imm;
                    s.2 += chars;
                }
            }
        }
    }

    let out_buckets = buckets
        .into_iter()
        .map(|(bucket_key, acc)| DashboardRangeBucket {
            bucket_key,
            label: acc.label,
            total_immersion_seconds: acc.total_imm,
            total_characters: acc.total_chars,
            series: acc
                .series
                .into_iter()
                .map(|(key, (label, immersion_seconds, characters))| RangeBucketSeriesPoint {
                    key,
                    label,
                    immersion_seconds,
                    characters,
                })
                .collect(),
        })
        .collect();

    Ok(DashboardRangeResponse {
        buckets: out_buckets,
        series_keys: series_keys_set.into_keys().collect(),
    })
}

fn bucket_key_and_label(d: NaiveDate, bucket: RangeBucket) -> (String, String) {
    match bucket {
        RangeBucket::Day => {
            let k = d.format("%Y-%m-%d").to_string();
            (k.clone(), k)
        }
        RangeBucket::Week => {
            let iso = d.iso_week();
            let k = format!("{:04}-W{:02}", iso.year(), iso.week());
            (k.clone(), k)
        }
        RangeBucket::Month => {
            let k = d.format("%Y-%m").to_string();
            (k.clone(), k)
        }
        RangeBucket::Year => {
            let k = d.format("%Y").to_string();
            (k.clone(), k)
        }
    }
}

pub fn get_work_telemetry(conn: &Connection, work_uid: &str) -> Result<WorkTelemetrySummary, DbError> {
    let (work_id, cat_str, subcategory, char_target, extra_json): (i64, String, String, i64, String) = conn
        .query_row(
            "SELECT id, category, subcategory, character_count_target, extra_data FROM works WHERE uid = ?1",
            params![work_uid.trim()],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )
        .optional()?
        .ok_or_else(|| DbError::NotFound(format!("Work {work_uid} not found")))?;

    let category = MediaCategory::from_db(&cat_str).map_err(DbError::Validation)?;
    let extra_data: BTreeMap<String, String> =
        serde_json::from_str(&extra_json).unwrap_or_default();
    let effective_target = resolve_effective_character_target(char_target, &extra_data);

    let (total_chars, total_pages, total_active, total_lookup, total_media, total_lookups, total_mined): (
        i64,
        i64,
        f64,
        f64,
        f64,
        i64,
        i64,
    ) = conn.query_row(
        "SELECT
            COALESCE(SUM(characters_read), 0),
            COALESCE(SUM(pages_read), 0),
            COALESCE(SUM(active_reading_seconds), 0.0),
            COALESCE(SUM(lookup_seconds), 0.0),
            COALESCE(SUM(media_duration_seconds), 0.0),
            COALESCE(SUM(lookups_count), 0),
            COALESCE(SUM(cards_mined), 0)
         FROM sessions
         WHERE work_id = ?1",
        params![work_id],
        |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
                r.get(6)?,
            ))
        },
    )?;

    let live_cph = weighted_rate(total_chars as f64, total_active);
    let effective_speed_cph = if live_cph > 0.0 {
        live_cph
    } else {
        resolve_manual_reading_speed(&extra_data).unwrap_or(0.0)
    };
    let effective_speed_pph = weighted_rate(total_pages as f64, total_active);
    let study_to_runtime_ratio = if total_media > 1.0 {
        (total_active + total_lookup) / total_media
    } else {
        0.0
    };

    let estimated_hours_remaining = if effective_target > total_chars && effective_speed_cph > 0.0 {
        Some((effective_target - total_chars) as f64 / effective_speed_cph)
    } else if effective_target > 0 && total_chars >= effective_target {
        Some(0.0)
    } else {
        None
    };

    let mut unit_stmt = conn.prepare(
        "SELECT u.uid,
                COALESCE(SUM(s.characters_read), 0),
                COALESCE(SUM(s.pages_read), 0),
                COALESCE(SUM(s.active_reading_seconds), 0.0),
                COALESCE(SUM(s.lookup_seconds), 0.0),
                COALESCE(SUM(s.media_duration_seconds), 0.0),
                COALESCE(SUM(s.lookups_count), 0),
                COALESCE(SUM(s.cards_mined), 0)
         FROM units u
         LEFT JOIN sessions s ON s.unit_id = u.id
         WHERE u.work_id = ?1
         GROUP BY u.id
         ORDER BY u.sort_index ASC, u.id ASC",
    )?;
    let unit_rows = unit_stmt.query_map(params![work_id], |r| {
        let chars: i64 = r.get(1)?;
        let pages: i64 = r.get(2)?;
        let active: f64 = r.get(3)?;
        let lookup_s: f64 = r.get(4)?;
        let media_s: f64 = r.get(5)?;
        let lookups: i64 = r.get(6)?;
        let mined: i64 = r.get(7)?;
        let cph = weighted_rate(chars as f64, active);
        let lookups_per_1k_chars = if chars > 0 {
            (lookups as f64 * 1000.0) / chars as f64
        } else {
            0.0
        };
        let lookups_per_active_hour = if active > 5.0 {
            (lookups as f64 * 3600.0) / active
        } else {
            0.0
        };
        Ok(UnitTelemetryRow {
            unit_uid: r.get(0)?,
            chars_read: chars,
            pages_read: pages,
            active_seconds: active,
            lookup_seconds: lookup_s,
            media_duration_seconds: media_s,
            lookups_count: lookups,
            cards_mined: mined,
            cph,
            lookups_per_1k_chars,
            lookups_per_active_hour,
        })
    })?;
    let mut per_unit = Vec::new();
    for r in unit_rows {
        per_unit.push(r?);
    }

    Ok(WorkTelemetrySummary {
        work_uid: work_uid.trim().to_string(),
        category,
        subcategory,
        total_chars_read: total_chars,
        total_pages_read: total_pages,
        total_active_seconds: total_active,
        total_lookup_seconds: total_lookup,
        total_media_duration_seconds: total_media,
        total_lookups,
        total_cards_mined: total_mined,
        effective_speed_cph,
        effective_speed_pph,
        study_to_runtime_ratio,
        effective_character_target: effective_target,
        estimated_hours_remaining,
        per_unit,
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::library::create_work;
    use crate::db::models::{CreateWorkInput, TrackingStatus, WorkStatus};
    use crate::db::{DbHandle, DbPriority};
    use crate::telemetry::config::save_telemetry_config;
    use crate::telemetry::rollups::rebuild_stale_rollups_conn;
    use chrono::TimeZone;
    use tempfile::tempdir;

    #[tokio::test]
    async fn rollup_rebuild_uses_write_internal_and_weighted_speed_combiner() {
        let dir = tempdir().expect("tempdir");
        let db = DbHandle::open(dir.path().join("rollups.db")).expect("open db");

        let work = db
            .write(DbPriority::High, |conn| {
                create_work(
                    conn,
                    "dev",
                    CreateWorkInput {
                        title: "Kino".into(),
                        variant: "".into(),
                        category: MediaCategory::Reading,
                        subcategory: "Novel".into(),
                        status: WorkStatus::Active,
                        tracking_status: TrackingStatus::Ongoing,
                        language: "Japanese".into(),
                        description: "".into(),
                        cover_blob_sha256: None,
                        character_count_target: 100_000,
                        unit_count_target: 0,
                        extra_data: BTreeMap::new(),
                        tag_uids: vec![],
                    },
                )
            })
            .await
            .expect("create work");

        let day1 = "2026-12-01";
        let day2 = "2026-12-02";
        let now = chrono::Utc
            .with_ymd_and_hms(2026, 12, 3, 12, 0, 0)
            .single()
            .unwrap()
            .timestamp_millis();

        db.write(DbPriority::High, {
            let w_uid = work.work.uid.clone();
            move |conn| {
                log_manual_session(
                    conn,
                    "dev",
                    ManualSessionInput {
                        work_uid: w_uid.clone(),
                        unit_uid: None,
                        category: Some(MediaCategory::Reading),
                        date: day1.into(),
                        date_precision: DatePrecision::Day,
                        duration_minutes: 60.0, // 1 hr -> 10,000 CPH
                        characters_read: 10_000,
                        pages_read: 0,
                        cards_mined: 2,
                        notes: "".into(),
                    },
                )?;
                log_manual_session(
                    conn,
                    "dev",
                    ManualSessionInput {
                        work_uid: w_uid,
                        unit_uid: None,
                        category: Some(MediaCategory::Reading),
                        date: day2.into(),
                        date_precision: DatePrecision::Day,
                        duration_minutes: 120.0, // 2 hr -> 20,000 CPH
                        characters_read: 40_000,
                        pages_read: 0,
                        cards_mined: 4,
                        notes: "".into(),
                    },
                )?;
                Ok(())
            }
        })
        .await
        .expect("log sessions");

        db.clear_sync_dirty();
        let rebuilt = db
            .write_internal(DbPriority::Low, move |conn| rebuild_stale_rollups_conn(conn, now))
            .await
            .expect("rebuild");
        assert_eq!(rebuilt, 2);
        assert!(!db.is_sync_dirty(), "rollup rebuild must not mark sync_dirty");

        let (snap, work_tel) = db
            .read({
                let w_uid = work.work.uid.clone();
                move |conn| {
                    let s = get_dashboard_snapshot(conn, now, &DashboardFilterRequest::default())?;
                    let wt = get_work_telemetry(conn, &w_uid)?;
                    Ok((s, wt))
                }
            })
            .await
            .expect("query snapshot");

        assert_eq!(snap.all_time_characters, 50_000);
        assert_eq!(snap.all_time_cards_mined, 6);
        assert!((snap.all_time_immersion_seconds - 10_800.0).abs() < 1e-6);
        // Active-time-weighted mean = 50,000 chars / 3 hours = 16,666.6667 CPH (NOT unweighted (10k+20k)/2=15k).
        assert!((work_tel.effective_speed_cph - (50_000.0 / 3.0)).abs() < 1e-4);

        // Changing day_rollover_hour invalidates rollup_config_hash and triggers full rebuild.
        db.write_internal(DbPriority::Low, move |conn| {
            let mut cfg = load_telemetry_config(conn)?;
            cfg.day_rollover_hour = 5;
            save_telemetry_config(conn, "dev", &cfg)?;
            let count = rebuild_stale_rollups_conn(conn, now)?;
            assert_eq!(count, 2);
            Ok(())
        })
        .await
        .expect("config change rebuild");
    }

    #[tokio::test]
    async fn clock_paced_rollover_repricing_preserves_watch_time_and_replay_zero() {
        let dir = tempfile::tempdir().unwrap();
        let db = DbHandle::open(dir.path().join("kyaru.db")).unwrap();
        let rt = crate::telemetry::runtime::TelemetryRuntime::new(db.clone());

        let work = db
            .write(DbPriority::High, |conn| {
                create_work(
                    conn,
                    "dev",
                    CreateWorkInput {
                        title: "Anime Test".into(),
                        variant: "".into(),
                        category: MediaCategory::Watching,
                        subcategory: "Anime".into(),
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

        let ts = Utc
            .with_ymd_and_hms(2026, 12, 11, 12, 0, 0)
            .unwrap()
            .timestamp_millis();

        rt.ingest_heartbeat(crate::telemetry::runtime::HeartbeatEventInput {
            work_uid: Some(work.work.uid.clone()),
            title: None,
            variant: None,
            category: Some(MediaCategory::Watching),
            unit_uid: None,
            unit_number_label: None,
            wall_delta_ms: 45_000,
            media_duration_delta_ms: 45_000,
            playback_speed: Some(1.0),
            paused: false,
            focused: true,
            media_position_ms: Some(0),
            timestamp_ms: Some(ts),
        })
        .await
        .unwrap();

        // Cue at 10s + replay of same cue at 10s
        for offset in [1000, 5000] {
            rt.ingest_reading_events(vec![crate::telemetry::runtime::ReadingEventInput {
                event_uid: None,
                work_uid: Some(work.work.uid.clone()),
                title: None,
                variant: None,
                unit_uid: None,
                unit_number_label: None,
                category: Some(MediaCategory::Watching),
                subcategory: Some("Anime".into()),
                raw_text: "テスト字幕".into(),
                pages_delta: 0,
                media_position_ms: Some(10_000),
                revision: 1,
                timestamp_ms: Some(ts + offset),
                source: None,
                external_line_id: None,
                anki_note_id: None,
                dedupe_consecutive: None,
            }])
            .await
            .unwrap();
        }

        // Trigger rollover repricing
        db.write_internal(DbPriority::Low, move |conn| {
            let mut cfg = load_telemetry_config(conn)?;
            cfg.day_rollover_hour = 6;
            save_telemetry_config(conn, "dev", &cfg)?;
            let _ = rebuild_stale_rollups_conn(conn, ts + 60_000)?;

            let (act, media, chars): (f64, f64, i64) = conn.query_row(
                "SELECT active_reading_seconds, media_duration_seconds, characters_read
                 FROM sessions WHERE work_uid = ?1 LIMIT 1",
                params![work.work.uid],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?;
            assert!((act - 45.0).abs() < 1e-6);
            assert!((media - 45.0).abs() < 1e-6);
            assert_eq!(chars, 5); // replay row must stay 0 chars
            Ok(())
        })
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn list_work_sessions_filters_orders_formats_unit_and_limits() {
        let dir = tempdir().unwrap();
        let db = DbHandle::open(dir.path().join("kyaru.db")).unwrap();
        let (w1, w2) = db
            .write(DbPriority::High, |conn| {
                let a = create_work(
                    conn,
                    "dev",
                    CreateWorkInput {
                        title: "Work One".into(),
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
                )?;
                let b = create_work(
                    conn,
                    "dev",
                    CreateWorkInput {
                        title: "Work Two".into(),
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
                )?;
                let u = crate::db::library::upsert_unit(
                    conn,
                    "dev",
                    crate::db::models::UpsertUnitInput {
                        uid: None,
                        work_uid: a.work.uid.clone(),
                        unit_kind: crate::db::models::UnitKind::Volume,
                        sort_index: 1,
                        number_label: "1".into(),
                        title: "First Volume".into(),
                        character_count: 10000,
                        page_count: 0,
                        duration_seconds: 0,
                        cover_blob_sha256: None,
                        tracking_status: TrackingStatus::Ongoing,
                    },
                )?;
                conn.execute(
                    "INSERT INTO sessions (uid, work_id, work_uid, unit_id, unit_uid, source, category, anchor_date, date_precision, active_reading_seconds, lookup_seconds, characters_read, updated_at, updated_by_device_id)
                     VALUES ('s1', ?1, ?2, ?3, ?4, 'manual', 'Reading', '2026-11-01', 'day', 600.0, 60.0, 2000, 1000, 'dev'),
                            ('s2', ?1, ?2, NULL, NULL, 'kyaru:epub', 'Reading', '2026-11-05', 'day', 900.0, 0.0, 3500, 2000, 'dev'),
                            ('s3', ?1, ?2, NULL, NULL, 'manual', 'Reading', '2026-11-03', 'day', 300.0, 30.0, 1000, 1500, 'dev')",
                    params![a.work.id, a.work.uid, u.id, u.uid],
                )?;
                conn.execute(
                    "INSERT INTO sessions (uid, work_id, work_uid, source, category, anchor_date, date_precision, active_reading_seconds, updated_at, updated_by_device_id)
                     VALUES ('sb', ?1, ?2, 'manual', 'Reading', '2026-11-09', 'day', 1200.0, 3000, 'dev')",
                    params![b.work.id, b.work.uid],
                )?;
                Ok((a.work.uid, b.work.uid))
            })
            .await
            .unwrap();

        db.read(move |conn| {
            let all_w1 = list_work_sessions(conn, &w1, 10)?;
            assert_eq!(all_w1.len(), 3);
            assert_eq!(
                all_w1.iter().map(|s| s.uid.as_str()).collect::<Vec<_>>(),
                vec!["s2", "s3", "s1"]
            );
            assert_eq!(all_w1[2].unit_label.as_deref(), Some("#1 · First Volume"));

            let limited = list_work_sessions(conn, &w1, 2)?;
            assert_eq!(limited.len(), 2);
            assert_eq!(limited[0].uid, "s2");
            assert_eq!(limited[1].uid, "s3");

            let all_w2 = list_work_sessions(conn, &w2, 10)?;
            assert_eq!(all_w2.len(), 1);
            assert_eq!(all_w2[0].uid, "sb");
            Ok(())
        })
        .await
        .unwrap();
    }
}

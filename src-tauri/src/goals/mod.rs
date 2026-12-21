use std::collections::HashMap;

use chrono::{Datelike, Duration, NaiveDate, TimeZone, Weekday};
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::db::DbError;
use crate::telemetry::config::load_telemetry_config;
use crate::telemetry::time::{logical_stats_date_str, parse_tz};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GoalMetricType {
    ImmersionHours,
    Characters,
    CardsMined,
    WorksCompleted,
    UnitsCompleted,
    Custom,
}

impl GoalMetricType {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ImmersionHours => "immersion_hours",
            Self::Characters => "characters",
            Self::CardsMined => "cards_mined",
            Self::WorksCompleted => "works_completed",
            Self::UnitsCompleted => "units_completed",
            Self::Custom => "custom",
        }
    }

    pub fn from_db(s: &str) -> Result<Self, DbError> {
        match s.trim() {
            "immersion_hours" => Ok(Self::ImmersionHours),
            "characters" => Ok(Self::Characters),
            "cards_mined" => Ok(Self::CardsMined),
            "works_completed" => Ok(Self::WorksCompleted),
            "units_completed" => Ok(Self::UnitsCompleted),
            "custom" => Ok(Self::Custom),
            other => Err(DbError::Validation(format!(
                "Invalid goal metric_type '{other}'"
            ))),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct EasyDays {
    pub mon: u16,
    pub tue: u16,
    pub wed: u16,
    pub thu: u16,
    pub fri: u16,
    pub sat: u16,
    pub sun: u16,
}

impl Default for EasyDays {
    fn default() -> Self {
        Self {
            mon: 100,
            tue: 100,
            wed: 100,
            thu: 100,
            fri: 100,
            sat: 100,
            sun: 100,
        }
    }
}

impl EasyDays {
    pub fn validate(&self) -> Result<(), DbError> {
        let vals = [self.mon, self.tue, self.wed, self.thu, self.fri, self.sat, self.sun];
        if vals.iter().any(|&v| v > 200) {
            return Err(DbError::Validation(
                "Easy Days weights must be between 0 and 200".into(),
            ));
        }
        if vals.iter().all(|&v| v == 0) {
            return Err(DbError::Validation(
                "At least one weekday must have an Easy Days weight > 0".into(),
            ));
        }
        Ok(())
    }

    pub fn weight_for_weekday(&self, wd: Weekday) -> u16 {
        match wd {
            Weekday::Mon => self.mon,
            Weekday::Tue => self.tue,
            Weekday::Wed => self.wed,
            Weekday::Thu => self.thu,
            Weekday::Fri => self.fri,
            Weekday::Sat => self.sat,
            Weekday::Sun => self.sun,
        }
    }

    pub fn avg_weight(&self) -> f64 {
        (self.mon as f64
            + self.tue as f64
            + self.wed as f64
            + self.thu as f64
            + self.fri as f64
            + self.sat as f64
            + self.sun as f64)
            / 7.0
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GoalCustomMeta {
    #[serde(default)]
    media_type: Option<String>,
    #[serde(default)]
    start_date_time: Option<String>,
    #[serde(default)]
    end_date_time: Option<String>,
    #[serde(default)]
    icon: Option<String>,
    #[serde(default)]
    override_icon: Option<String>,
}

const GOAL_CUSTOM_META_SETTING_KEY: &str = "goal_custom_meta_v1";

fn load_goal_custom_meta_map(conn: &Connection) -> HashMap<String, GoalCustomMeta> {
    let raw: Option<String> = conn
        .query_row(
            "SELECT value FROM settings WHERE key = ?1",
            params![GOAL_CUSTOM_META_SETTING_KEY],
            |r| r.get(0),
        )
        .ok();
    raw.and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn save_goal_custom_meta_map(
    conn: &Connection,
    device_id: &str,
    map: &HashMap<String, GoalCustomMeta>,
) -> Result<(), DbError> {
    let json = serde_json::to_string(map).unwrap_or_else(|_| "{}".to_string());
    let now = chrono::Utc::now().timestamp_millis();
    conn.execute(
        "INSERT INTO settings (key, value, updated_at, updated_by_device_id) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(key) DO UPDATE SET
            value = excluded.value,
            updated_at = excluded.updated_at,
            updated_by_device_id = excluded.updated_by_device_id",
        params![GOAL_CUSTOM_META_SETTING_KEY, json, now, device_id],
    )?;
    Ok(())
}

fn sanitize_opt_string(v: Option<&str>) -> Option<String> {
    v.map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GoalInput {
    pub name: String,
    pub metric_type: GoalMetricType,
    pub target_value: f64,
    pub start_date: String,
    #[serde(default)]
    pub end_date: Option<String>,
    #[serde(default)]
    pub easy_days: EasyDays,
    #[serde(default)]
    pub media_type: Option<String>,
    #[serde(default)]
    pub start_date_time: Option<String>,
    #[serde(default)]
    pub end_date_time: Option<String>,
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub override_icon: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GoalWithProgress {
    pub uid: String,
    pub name: String,
    pub metric_type: GoalMetricType,
    pub target_value: f64,
    pub start_date: String,
    pub end_date: Option<String>,
    pub easy_days: EasyDays,
    pub media_type: Option<String>,
    pub start_date_time: Option<String>,
    pub end_date_time: Option<String>,
    pub icon: Option<String>,
    pub override_icon: Option<String>,
    pub achieved_total: f64,
    pub achieved_today: f64,
    pub remaining: f64,
    pub percent_complete: f64,
    pub required_today: f64,
    pub pace_30d_per_day: f64,
    pub projected_completion_date: Option<String>,
    pub days_ahead_or_behind: Option<i64>,
    pub updated_at: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct GoalProjection {
    pub remaining: f64,
    pub percent_complete: f64,
    pub required_today: f64,
    pub projected_completion_date: Option<String>,
    pub days_ahead_or_behind: Option<i64>,
}

pub fn compute_goal_projection(
    target_value: f64,
    achieved_total: f64,
    pace_30d_per_day: f64,
    today: NaiveDate,
    start_date: NaiveDate,
    end_date: Option<NaiveDate>,
    easy_days: &EasyDays,
) -> GoalProjection {
    let remaining = (target_value - achieved_total).max(0.0);
    let percent_complete = if target_value > 0.0 {
        ((achieved_total / target_value) * 100.0).clamp(0.0, 100.0)
    } else {
        0.0
    };

    let today_weight = easy_days.weight_for_weekday(today.weekday()) as f64;
    let avg_weight = easy_days.avg_weight().max(1.0);

    let required_today = if remaining <= 0.0 || today < start_date {
        0.0
    } else if let Some(end) = end_date.filter(|&e| e >= today) {
        let mut total_w = 0.0;
        let mut d = today;
        while d <= end {
            total_w += easy_days.weight_for_weekday(d.weekday()) as f64;
            d += Duration::days(1);
        }
        if total_w > 0.0 {
            remaining * (today_weight / total_w)
        } else {
            remaining
        }
    } else if pace_30d_per_day > 0.0 {
        pace_30d_per_day * (today_weight / avg_weight)
    } else {
        (remaining / 30.0) * (today_weight / avg_weight)
    };

    let walk_start = if today < start_date { start_date } else { today };
    let (projected_completion_date, days_ahead_or_behind) = if remaining <= 0.0 {
        (
            Some(today.format("%Y-%m-%d").to_string()),
            end_date.map(|e| (e - today).num_days()),
        )
    } else if pace_30d_per_day > 1e-6 {
        let mut accum = 0.0;
        let mut d = walk_start;
        let mut found = None;
        for _ in 0..3650 {
            let day_factor = easy_days.weight_for_weekday(d.weekday()) as f64 / avg_weight;
            accum += pace_30d_per_day * day_factor;
            if accum >= remaining {
                found = Some(d);
                break;
            }
            d += Duration::days(1);
        }
        let proj_str = found.map(|fd| fd.format("%Y-%m-%d").to_string());
        let delta = match (end_date, found) {
            (Some(end), Some(fd)) => Some((end - fd).num_days()),
            _ => None,
        };
        (proj_str, delta)
    } else {
        (None, None)
    };

    GoalProjection {
        remaining,
        percent_complete,
        required_today,
        projected_completion_date,
        days_ahead_or_behind,
    }
}

fn validate_goal_input(input: &GoalInput) -> Result<(String, String, Option<String>, String), DbError> {
    let name = input.name.trim().to_string();
    if name.is_empty() {
        return Err(DbError::Validation("Goal name cannot be empty".into()));
    }
    if !input.target_value.is_finite() || input.target_value <= 0.0 {
        return Err(DbError::Validation(
            "Goal targetValue must be > 0".into(),
        ));
    }
    let start_str = input.start_date.trim().to_string();
    let start = NaiveDate::parse_from_str(&start_str, "%Y-%m-%d")
        .map_err(|_| DbError::Validation(format!("Invalid startDate '{start_str}'")))?;

    let end_str = match input.end_date.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(raw) => {
            let end = NaiveDate::parse_from_str(raw, "%Y-%m-%d")
                .map_err(|_| DbError::Validation(format!("Invalid endDate '{raw}'")))?;
            if end < start {
                return Err(DbError::Validation(
                    "Goal endDate must be >= startDate".into(),
                ));
            }
            Some(end.format("%Y-%m-%d").to_string())
        }
        None => None,
    };

    input.easy_days.validate()?;
    let easy_json = serde_json::to_string(&input.easy_days)
        .map_err(|e| DbError::Validation(format!("Invalid easy_days: {e}")))?;

    Ok((name, start.format("%Y-%m-%d").to_string(), end_str, easy_json))
}

pub fn create_goal(
    conn: &Connection,
    device_id: &str,
    input: &GoalInput,
) -> Result<String, DbError> {
    let (name, start_date, end_date, easy_json) = validate_goal_input(input)?;
    let uid = Uuid::new_v4().to_string();
    let now = chrono::Utc::now().timestamp_millis();

    conn.execute(
        "INSERT INTO goals (uid, name, metric_type, target_value, start_date, end_date, easy_days_json, updated_at, updated_by_device_id)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![
            uid,
            name,
            input.metric_type.as_str(),
            input.target_value,
            start_date,
            end_date,
            easy_json,
            now,
            device_id,
        ],
    )?;
    let meta = GoalCustomMeta {
        media_type: sanitize_opt_string(input.media_type.as_deref()).filter(|s| s != "all"),
        start_date_time: sanitize_opt_string(input.start_date_time.as_deref()),
        end_date_time: sanitize_opt_string(input.end_date_time.as_deref()),
        icon: sanitize_opt_string(input.icon.as_deref()),
        override_icon: sanitize_opt_string(input.override_icon.as_deref()),
    };
    let mut meta_map = load_goal_custom_meta_map(conn);
    meta_map.insert(uid.clone(), meta);
    save_goal_custom_meta_map(conn, device_id, &meta_map)?;
    Ok(uid)
}

pub fn update_goal(
    conn: &Connection,
    device_id: &str,
    uid: &str,
    input: &GoalInput,
) -> Result<(), DbError> {
    let (name, start_date, end_date, easy_json) = validate_goal_input(input)?;
    let now = chrono::Utc::now().timestamp_millis();
    let changed = conn.execute(
        "UPDATE goals SET
            name = ?2,
            metric_type = ?3,
            target_value = ?4,
            start_date = ?5,
            end_date = ?6,
            easy_days_json = ?7,
            updated_at = ?8,
            updated_by_device_id = ?9
         WHERE uid = ?1",
        params![
            uid.trim(),
            name,
            input.metric_type.as_str(),
            input.target_value,
            start_date,
            end_date,
            easy_json,
            now,
            device_id,
        ],
    )?;
    if changed == 0 {
        return Err(DbError::NotFound(format!("Goal '{uid}' not found")));
    }
    let meta = GoalCustomMeta {
        media_type: sanitize_opt_string(input.media_type.as_deref()).filter(|s| s != "all"),
        start_date_time: sanitize_opt_string(input.start_date_time.as_deref()),
        end_date_time: sanitize_opt_string(input.end_date_time.as_deref()),
        icon: sanitize_opt_string(input.icon.as_deref()),
        override_icon: sanitize_opt_string(input.override_icon.as_deref()),
    };
    let mut meta_map = load_goal_custom_meta_map(conn);
    meta_map.insert(uid.trim().to_string(), meta);
    save_goal_custom_meta_map(conn, device_id, &meta_map)?;
    Ok(())
}

pub fn delete_goal(conn: &Connection, uid: &str) -> Result<(), DbError> {
    let changed = conn.execute("DELETE FROM goals WHERE uid = ?1", params![uid.trim()])?;
    if changed == 0 {
        return Err(DbError::NotFound(format!("Goal '{uid}' not found")));
    }
    let mut meta_map = load_goal_custom_meta_map(conn);
    if meta_map.remove(uid.trim()).is_some() {
        let device_id: String = conn
            .query_row(
                "SELECT value FROM settings WHERE key = 'device_id'",
                [],
                |r| r.get(0),
            )
            .unwrap_or_else(|_| "local".to_string());
        let _ = save_goal_custom_meta_map(conn, &device_id, &meta_map);
    }
    Ok(())
}

fn logical_day_bounds_ms(date: NaiveDate, tz: chrono_tz::Tz, rollover_hour: u8) -> (i64, i64) {
    let start_local = date
        .and_hms_opt(rollover_hour as u32, 0, 0)
        .unwrap_or_else(|| date.and_hms_opt(0, 0, 0).unwrap());
    let next_local = (date + Duration::days(1))
        .and_hms_opt(rollover_hour as u32, 0, 0)
        .unwrap_or_else(|| (date + Duration::days(1)).and_hms_opt(0, 0, 0).unwrap());
    let start_ms = tz
        .from_local_datetime(&start_local)
        .earliest()
        .map(|dt| dt.timestamp_millis())
        .unwrap_or_else(|| start_local.and_utc().timestamp_millis());
    let end_ms = tz
        .from_local_datetime(&next_local)
        .earliest()
        .map(|dt| dt.timestamp_millis() - 1)
        .unwrap_or_else(|| next_local.and_utc().timestamp_millis() - 1);
    (start_ms, end_ms)
}

#[allow(clippy::too_many_arguments)]
fn query_metric_in_range(
    conn: &Connection,
    metric: GoalMetricType,
    start_date: &str,
    end_date: &str,
    start_ms: i64,
    end_ms: i64,
    day_only: bool,
    media_type: Option<&str>,
) -> Result<f64, DbError> {
    let session_filter = if day_only || start_date == end_date {
        "s.date_precision = 'day' AND s.anchor_date >= ?1 AND s.anchor_date <= ?2"
    } else {
        "s.anchor_date >= ?1 AND s.effective_end <= ?2"
    };
    let mt = media_type.map(str::trim).filter(|s| !s.is_empty() && *s != "all");
    let val = match metric {
        GoalMetricType::ImmersionHours => {
            let secs: f64 = if let Some(m) = mt {
                let sql = format!(
                    "SELECT COALESCE(SUM(s.active_reading_seconds + s.lookup_seconds), 0.0)
                     FROM sessions s
                     JOIN works w ON w.id = s.work_id
                     WHERE {session_filter}
                       AND (LOWER(w.category) = LOWER(?3) OR LOWER(w.subcategory) = LOWER(?3))"
                );
                conn.query_row(&sql, params![start_date, end_date, m], |r| r.get(0))?
            } else {
                let sql = format!(
                    "SELECT COALESCE(SUM(s.active_reading_seconds + s.lookup_seconds), 0.0)
                     FROM sessions s WHERE {session_filter}"
                );
                conn.query_row(&sql, params![start_date, end_date], |r| r.get(0))?
            };
            secs / 3600.0
        }
        GoalMetricType::Characters => {
            let chars: i64 = if let Some(m) = mt {
                let sql = format!(
                    "SELECT COALESCE(SUM(s.characters_read), 0)
                     FROM sessions s
                     JOIN works w ON w.id = s.work_id
                     WHERE {session_filter}
                       AND (LOWER(w.category) = LOWER(?3) OR LOWER(w.subcategory) = LOWER(?3))"
                );
                conn.query_row(&sql, params![start_date, end_date, m], |r| r.get(0))?
            } else {
                let sql = format!(
                    "SELECT COALESCE(SUM(s.characters_read), 0)
                     FROM sessions s WHERE {session_filter}"
                );
                conn.query_row(&sql, params![start_date, end_date], |r| r.get(0))?
            };
            chars as f64
        }
        GoalMetricType::CardsMined => {
            let cards: i64 = if let Some(m) = mt {
                let sql = format!(
                    "SELECT COALESCE(SUM(s.cards_mined), 0)
                     FROM sessions s
                     JOIN works w ON w.id = s.work_id
                     WHERE {session_filter}
                       AND (LOWER(w.category) = LOWER(?3) OR LOWER(w.subcategory) = LOWER(?3))"
                );
                conn.query_row(&sql, params![start_date, end_date, m], |r| r.get(0))?
            } else {
                let sql = format!(
                    "SELECT COALESCE(SUM(s.cards_mined), 0)
                     FROM sessions s WHERE {session_filter}"
                );
                conn.query_row(&sql, params![start_date, end_date], |r| r.get(0))?
            };
            cards as f64
        }
        GoalMetricType::WorksCompleted => {
            let cnt: i64 = if let Some(m) = mt {
                conn.query_row(
                    "SELECT COUNT(*) FROM works w
                     WHERE w.tracking_status = 'Completed'
                       AND (LOWER(w.category) = LOWER(?5) OR LOWER(w.subcategory) = LOWER(?5))
                       AND COALESCE(
                         (SELECT CASE WHEN MAX(m.date) >= ?1 AND MAX(m.date) <= ?2 THEN 1 ELSE 0 END
                          FROM milestones m WHERE m.work_id = w.id AND m.unit_uid IS NULL AND m.date IS NOT NULL),
                         CASE WHEN w.updated_at >= ?3 AND w.updated_at <= ?4 THEN 1 ELSE 0 END
                       ) = 1",
                    params![start_date, end_date, start_ms, end_ms, m],
                    |r| r.get(0),
                )?
            } else {
                conn.query_row(
                    "SELECT COUNT(*) FROM works w
                     WHERE w.tracking_status = 'Completed'
                       AND COALESCE(
                         (SELECT CASE WHEN MAX(m.date) >= ?1 AND MAX(m.date) <= ?2 THEN 1 ELSE 0 END
                          FROM milestones m WHERE m.work_id = w.id AND m.unit_uid IS NULL AND m.date IS NOT NULL),
                         CASE WHEN w.updated_at >= ?3 AND w.updated_at <= ?4 THEN 1 ELSE 0 END
                       ) = 1",
                    params![start_date, end_date, start_ms, end_ms],
                    |r| r.get(0),
                )?
            };
            cnt as f64
        }
        GoalMetricType::UnitsCompleted => {
            let cnt: i64 = if let Some(m) = mt {
                conn.query_row(
                    "SELECT COUNT(*) FROM units u
                     JOIN works w ON w.id = u.work_id
                     WHERE u.tracking_status = 'Completed'
                       AND u.updated_at >= ?1 AND u.updated_at <= ?2
                       AND (LOWER(w.category) = LOWER(?3) OR LOWER(w.subcategory) = LOWER(?3))",
                    params![start_ms, end_ms, m],
                    |r| r.get(0),
                )?
            } else {
                conn.query_row(
                    "SELECT COUNT(*) FROM units
                     WHERE tracking_status = 'Completed' AND updated_at >= ?1 AND updated_at <= ?2",
                    params![start_ms, end_ms],
                    |r| r.get(0),
                )?
            };
            cnt as f64
        }
        GoalMetricType::Custom => 0.0,
    };
    Ok(val)
}

pub fn list_goals_with_progress(
    conn: &Connection,
    now_ms: i64,
) -> Result<Vec<GoalWithProgress>, DbError> {
    let cfg = load_telemetry_config(conn)?;
    let tz = parse_tz(&cfg.timezone_id);
    let today_str = logical_stats_date_str(now_ms, tz, cfg.day_rollover_hour);
    let today = NaiveDate::parse_from_str(&today_str, "%Y-%m-%d")
        .unwrap_or_else(|_| chrono::Utc::now().date_naive());
    let pace_start_d = today - Duration::days(29);
    let pace_start_str = pace_start_d.format("%Y-%m-%d").to_string();
    let (today_start_ms, today_end_ms) = logical_day_bounds_ms(today, tz, cfg.day_rollover_hour);
    let (pace_start_ms, _) = logical_day_bounds_ms(pace_start_d, tz, cfg.day_rollover_hour);
    let custom_meta_map = load_goal_custom_meta_map(conn);

    let mut stmt = conn.prepare(
        "SELECT uid, name, metric_type, target_value, start_date, end_date, easy_days_json, updated_at
         FROM goals
         ORDER BY COALESCE(end_date, '9999-12-31') ASC, id ASC",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, f64>(3)?,
            r.get::<_, String>(4)?,
            r.get::<_, Option<String>>(5)?,
            r.get::<_, String>(6)?,
            r.get::<_, i64>(7)?,
        ))
    })?;

    let mut out = Vec::new();
    for r in rows {
        let (uid, name, metric_str, target_value, start_date, end_date, easy_json, updated_at) = r?;
        let metric_type = GoalMetricType::from_db(&metric_str).unwrap_or(GoalMetricType::Custom);
        let easy_days: EasyDays = serde_json::from_str(&easy_json).unwrap_or_default();
        let meta = custom_meta_map.get(&uid).cloned().unwrap_or_default();
        let start_d = NaiveDate::parse_from_str(&start_date, "%Y-%m-%d").unwrap_or(today);
        let end_d = end_date
            .as_deref()
            .and_then(|s| NaiveDate::parse_from_str(s, "%Y-%m-%d").ok());

        let range_end_str = end_date.as_deref().unwrap_or(&today_str);
        let range_end_d = end_d.unwrap_or(today);
        let (start_ms, _) = logical_day_bounds_ms(start_d, tz, cfg.day_rollover_hour);
        let (_, range_end_ms) = logical_day_bounds_ms(range_end_d, tz, cfg.day_rollover_hour);
        let capped_end_ms = range_end_ms.min(now_ms);

        let achieved_total = if today < start_d {
            0.0
        } else {
            query_metric_in_range(
                conn,
                metric_type,
                &start_date,
                range_end_str,
                start_ms,
                capped_end_ms,
                false,
                meta.media_type.as_deref(),
            )?
        };
        let achieved_today = query_metric_in_range(
            conn,
            metric_type,
            &today_str,
            &today_str,
            today_start_ms,
            today_end_ms.min(now_ms),
            true,
            meta.media_type.as_deref(),
        )?;
        let pace_total_30d = query_metric_in_range(
            conn,
            metric_type,
            &pace_start_str,
            &today_str,
            pace_start_ms,
            now_ms,
            true,
            meta.media_type.as_deref(),
        )?;
        let pace_30d_per_day = pace_total_30d / 30.0;

        let proj = compute_goal_projection(
            target_value,
            achieved_total,
            pace_30d_per_day,
            today,
            start_d,
            end_d,
            &easy_days,
        );

        out.push(GoalWithProgress {
            uid,
            name,
            metric_type,
            target_value,
            start_date,
            end_date,
            easy_days,
            media_type: meta.media_type,
            start_date_time: meta.start_date_time,
            end_date_time: meta.end_date_time,
            icon: meta.icon,
            override_icon: meta.override_icon,
            achieved_total,
            achieved_today,
            remaining: proj.remaining,
            percent_complete: proj.percent_complete,
            required_today: proj.required_today,
            pace_30d_per_day,
            projected_completion_date: proj.projected_completion_date,
            days_ahead_or_behind: proj.days_ahead_or_behind,
            updated_at,
        });
    }

    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn easy_days_weighted_target_and_projection_math() {
        // 2026-12-14 is Monday; 2026-12-20 is Sunday (7-day window)
        let today = NaiveDate::from_ymd_opt(2026, 12, 14).unwrap();
        let end = NaiveDate::from_ymd_opt(2026, 12, 20).unwrap();
        let easy = EasyDays {
            mon: 100,
            tue: 100,
            wed: 100,
            thu: 100,
            fri: 100,
            sat: 50,
            sun: 50,
        };
        // Total weight over 7 days = 5*100 + 2*50 = 600. Remaining = 60.0 -> Monday target = 10.0
        // With pace=10/day normalized by avg_weight (600/7), 5 weekdays + Saturday >= 60.0 -> 2026-12-19 (1d ahead)
        let proj = compute_goal_projection(100.0, 40.0, 10.0, today, today, Some(end), &easy);
        assert!((proj.remaining - 60.0).abs() < 1e-6);
        assert!((proj.percent_complete - 40.0).abs() < 1e-6);
        assert!((proj.required_today - 10.0).abs() < 1e-6);
        assert_eq!(proj.projected_completion_date.as_deref(), Some("2026-12-19"));
        assert_eq!(proj.days_ahead_or_behind, Some(1));

        // Future start_date requires 0.0 today
        let future_start = NaiveDate::from_ymd_opt(2026, 12, 16).unwrap();
        let future_proj = compute_goal_projection(100.0, 0.0, 10.0, today, future_start, Some(end), &easy);
        assert!((future_proj.required_today - 0.0).abs() < 1e-6);
    }

    #[tokio::test]
    async fn goals_include_coarse_month_sessions_within_range() {
        let dir = tempfile::tempdir().unwrap();
        let db = crate::db::DbHandle::open(dir.path().join("kyaru.db")).unwrap();

        let work = db
            .write(crate::db::DbPriority::High, |conn| {
                crate::db::library::create_work(
                    conn,
                    "dev",
                    crate::db::models::CreateWorkInput {
                        title: "Month Book".into(),
                        variant: "".into(),
                        category: crate::db::models::MediaCategory::Reading,
                        subcategory: "Novel".into(),
                        status: crate::db::models::WorkStatus::Active,
                        tracking_status: crate::db::models::TrackingStatus::Ongoing,
                        language: "Japanese".into(),
                        description: "".into(),
                        character_count_target: 0,
                        unit_count_target: 0,
                        cover_blob_sha256: None,
                        extra_data: std::collections::BTreeMap::new(),
                        tag_uids: vec![],
                    },
                )
            })
            .await
            .unwrap();

        let list = db
            .write(crate::db::DbPriority::High, move |conn| {
                conn.execute(
                    "INSERT INTO sessions (uid, work_id, work_uid, source, category, anchor_date, date_precision, characters_read, updated_at, updated_by_device_id)
                     VALUES ('sm', ?1, ?2, 'manual', 'Reading', '2026-12-01', 'month', 25000, 1000, 'dev')",
                    params![work.work.id, work.work.uid],
                )?;
                create_goal(
                    conn,
                    "dev",
                    &GoalInput {
                        name: "December Chars".into(),
                        metric_type: GoalMetricType::Characters,
                        target_value: 50_000.0,
                        start_date: "2026-12-01".into(),
                        end_date: Some("2026-12-31".into()),
                        easy_days: EasyDays::default(),
                        media_type: None,
                        start_date_time: None,
                        end_date_time: None,
                        icon: None,
                        override_icon: None,
                    },
                )?;
                let now_ms = chrono::Utc
                    .with_ymd_and_hms(2026, 12, 15, 12, 0, 0)
                    .unwrap()
                    .timestamp_millis();
                list_goals_with_progress(conn, now_ms)
            })
            .await
            .unwrap();

        assert_eq!(list.len(), 1);
        assert!((list[0].achieved_total - 25_000.0).abs() < 1e-6);
    }
}

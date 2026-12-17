use chrono::{DateTime, NaiveDate, Timelike};
use chrono_tz::Tz;
use serde::{Deserialize, Serialize};

use crate::db::DbError;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DatePrecision {
    #[default]
    Day,
    Month,
    Year,
}

impl DatePrecision {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Day => "day",
            Self::Month => "month",
            Self::Year => "year",
        }
    }

    pub fn from_db(s: &str) -> Result<Self, String> {
        match s {
            "day" => Ok(Self::Day),
            "month" => Ok(Self::Month),
            "year" => Ok(Self::Year),
            other => Err(format!("Unknown date precision: {other}")),
        }
    }
}

pub fn parse_tz(tz_id: &str) -> Tz {
    tz_id.trim().parse::<Tz>().unwrap_or(chrono_tz::UTC)
}

pub fn logical_stats_date(timestamp_ms: i64, tz: Tz, rollover_hour: u8) -> NaiveDate {
    let dt = DateTime::from_timestamp_millis(timestamp_ms)
        .unwrap_or_else(|| DateTime::from_timestamp(0, 0).expect("epoch"));
    let local = dt.with_timezone(&tz);
    let date = local.date_naive();
    if (local.hour() as u8) < rollover_hour.min(23) {
        date.pred_opt().unwrap_or(date)
    } else {
        date
    }
}

pub fn logical_stats_date_str(timestamp_ms: i64, tz: Tz, rollover_hour: u8) -> String {
    logical_stats_date(timestamp_ms, tz, rollover_hour)
        .format("%Y-%m-%d")
        .to_string()
}

pub fn local_wall_hour(timestamp_ms: i64, tz: Tz) -> u8 {
    let dt = DateTime::from_timestamp_millis(timestamp_ms)
        .unwrap_or_else(|| DateTime::from_timestamp(0, 0).expect("epoch"));
    dt.with_timezone(&tz).hour() as u8
}

pub fn normalize_anchor_date(raw: &str, precision: DatePrecision) -> Result<String, DbError> {
    let trimmed = raw.trim();
    match precision {
        DatePrecision::Day => {
            let parsed = NaiveDate::parse_from_str(trimmed, "%Y-%m-%d").map_err(|_| {
                DbError::Validation(format!("Invalid day date '{trimmed}'; expected YYYY-MM-DD"))
            })?;
            Ok(parsed.format("%Y-%m-%d").to_string())
        }
        DatePrecision::Month => {
            let candidate = if trimmed.len() == 7 {
                format!("{trimmed}-01")
            } else {
                trimmed.to_string()
            };
            let parsed = NaiveDate::parse_from_str(&candidate, "%Y-%m-%d").map_err(|_| {
                DbError::Validation(format!(
                    "Invalid month date '{trimmed}'; expected YYYY-MM or YYYY-MM-DD"
                ))
            })?;
            Ok(parsed.format("%Y-%m-01").to_string())
        }
        DatePrecision::Year => {
            let candidate = if trimmed.len() == 4 {
                format!("{trimmed}-01-01")
            } else {
                trimmed.to_string()
            };
            let parsed = NaiveDate::parse_from_str(&candidate, "%Y-%m-%d").map_err(|_| {
                DbError::Validation(format!(
                    "Invalid year date '{trimmed}'; expected YYYY or YYYY-MM-DD"
                ))
            })?;
            Ok(parsed.format("%Y-01-01").to_string())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn logical_stats_date_respects_rollover_hour_and_dst_transitions() {
        let chicago: Tz = "America/Chicago".parse().unwrap();
        // Spring forward 2026-03-08: 02:00 -> 03:00 CDT.
        // 2026-03-08 03:30 CDT (08:30 UTC) is < 04:00 rollover -> belongs to 2026-03-07.
        let before_rollover = chicago
            .with_ymd_and_hms(2026, 3, 8, 3, 30, 0)
            .single()
            .unwrap()
            .timestamp_millis();
        assert_eq!(
            logical_stats_date_str(before_rollover, chicago, 4),
            "2026-03-07"
        );

        let after_rollover = chicago
            .with_ymd_and_hms(2026, 3, 8, 4, 0, 0)
            .single()
            .unwrap()
            .timestamp_millis();
        assert_eq!(
            logical_stats_date_str(after_rollover, chicago, 4),
            "2026-03-08"
        );

        // Fall back 2026-11-01: 01:30 CST (second occurrence) -> belongs to 2026-10-31.
        let fall_back = chicago
            .with_ymd_and_hms(2026, 11, 1, 1, 30, 0)
            .latest()
            .unwrap()
            .timestamp_millis();
        assert_eq!(logical_stats_date_str(fall_back, chicago, 4), "2026-10-31");

        // Asia/Tokyo at 03:59 JST -> previous logical day.
        let tokyo: Tz = "Asia/Tokyo".parse().unwrap();
        let tokyo_359 = tokyo
            .with_ymd_and_hms(2026, 12, 7, 3, 59, 0)
            .single()
            .unwrap()
            .timestamp_millis();
        assert_eq!(logical_stats_date_str(tokyo_359, tokyo, 4), "2026-12-06");
    }

    #[test]
    fn normalize_anchor_date_canonicalizes_month_and_year() {
        assert_eq!(
            normalize_anchor_date("2026-05", DatePrecision::Month).unwrap(),
            "2026-05-01"
        );
        assert_eq!(
            normalize_anchor_date("2026", DatePrecision::Year).unwrap(),
            "2026-01-01"
        );
        assert!(normalize_anchor_date("2026-02-30", DatePrecision::Day).is_err());
    }
}

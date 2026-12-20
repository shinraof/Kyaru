use std::collections::HashMap;

use regex::Regex;
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::db::DbError;

const KEY_ROLLOVER_HOUR: &str = "day_rollover_hour";
const KEY_TIMEZONE_ID: &str = "timezone_id";
const KEY_SESSION_GAP: &str = "session_gap_seconds";
const KEY_ADAPTIVE_TOLERANCE: &str = "adaptive_tolerance";
const KEY_MAX_LOOKUP_CREDIT: &str = "max_lookup_credit_seconds";
const KEY_CLAMP_REPETITIONS: &str = "clamp_repetitions";
const KEY_EXTRA_PUNCT_REGEX: &str = "extra_punctuation_regex";
const KEY_HTTP_ENABLED: &str = "http_api_enabled";
const KEY_HTTP_PORT: &str = "http_api_port";
const KEY_HTTP_ALLOW_LAN: &str = "http_api_allow_lan";
const KEY_HTTP_SCOPE: &str = "http_api_scope";
const KEY_EPUB_STRIP_PUBLISHER_TAGS: &str = "epub_strip_publisher_tags";
const KEY_EPUB_CUSTOM_STRIP_PATTERNS: &str = "epub_custom_strip_patterns";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TelemetryConfig {
    #[serde(default = "default_rollover_hour")]
    pub day_rollover_hour: u8,
    #[serde(default = "default_timezone_id")]
    pub timezone_id: String,
    #[serde(default = "default_session_gap")]
    pub session_gap_seconds: f64,
    #[serde(default = "default_adaptive_tolerance")]
    pub adaptive_tolerance: f64,
    #[serde(default = "default_max_lookup_credit")]
    pub max_lookup_credit_seconds: f64,
    #[serde(default = "default_clamp_repetitions")]
    pub clamp_repetitions: bool,
    #[serde(default)]
    pub extra_punctuation_regex: String,
    #[serde(default)]
    pub http_api_enabled: bool,
    #[serde(default = "default_http_port")]
    pub http_api_port: u16,
    #[serde(default)]
    pub http_api_allow_lan: bool,
    #[serde(default = "default_http_scope")]
    pub http_api_scope: String,
    #[serde(default = "default_epub_strip_publisher_tags")]
    pub epub_strip_publisher_tags: bool,
    #[serde(default)]
    pub epub_custom_strip_patterns: Vec<String>,
}

fn default_rollover_hour() -> u8 {
    4
}
fn default_timezone_id() -> String {
    "UTC".to_string()
}
fn default_session_gap() -> f64 {
    1800.0
}
fn default_adaptive_tolerance() -> f64 {
    2.5
}
fn default_max_lookup_credit() -> f64 {
    120.0
}
fn default_clamp_repetitions() -> bool {
    true
}
fn default_http_port() -> u16 {
    3031
}
fn default_http_scope() -> String {
    "automation".to_string()
}

fn default_epub_strip_publisher_tags() -> bool {
    true
}

impl Default for TelemetryConfig {
    fn default() -> Self {
        Self {
            day_rollover_hour: default_rollover_hour(),
            timezone_id: default_timezone_id(),
            session_gap_seconds: default_session_gap(),
            adaptive_tolerance: default_adaptive_tolerance(),
            max_lookup_credit_seconds: default_max_lookup_credit(),
            clamp_repetitions: default_clamp_repetitions(),
            extra_punctuation_regex: String::new(),
            http_api_enabled: false,
            http_api_port: default_http_port(),
            http_api_allow_lan: false,
            http_api_scope: default_http_scope(),
            epub_strip_publisher_tags: default_epub_strip_publisher_tags(),
            epub_custom_strip_patterns: Vec::new(),
        }
    }
}

impl TelemetryConfig {
    pub fn normalized(&self) -> Result<Self, DbError> {
        let mut out = self.clone();
        out.day_rollover_hour = out.day_rollover_hour.min(23);
        let tz_trimmed = out.timezone_id.trim();
        out.timezone_id = if tz_trimmed.parse::<chrono_tz::Tz>().is_ok() {
            tz_trimmed.to_string()
        } else {
            "UTC".to_string()
        };
        if !out.session_gap_seconds.is_finite() {
            out.session_gap_seconds = default_session_gap();
        }
        out.session_gap_seconds = out.session_gap_seconds.max(30.0);

        if !out.adaptive_tolerance.is_finite() {
            out.adaptive_tolerance = default_adaptive_tolerance();
        }
        out.adaptive_tolerance = out.adaptive_tolerance.max(1.0);

        if !out.max_lookup_credit_seconds.is_finite() {
            out.max_lookup_credit_seconds = default_max_lookup_credit();
        }
        out.max_lookup_credit_seconds = out.max_lookup_credit_seconds.max(0.0);

        out.extra_punctuation_regex = out.extra_punctuation_regex.trim().to_string();
        if !out.extra_punctuation_regex.is_empty() {
            Regex::new(&out.extra_punctuation_regex).map_err(|e| {
                DbError::Validation(format!("Invalid extra punctuation regex: {e}"))
            })?;
        }

        out.http_api_port = out.http_api_port.max(1024);
        out.http_api_scope = match out.http_api_scope.trim().to_ascii_lowercase().as_str() {
            "full" => "full".to_string(),
            _ => "automation".to_string(),
        };
        let mut normalized_patterns = Vec::new();
        for raw in out.epub_custom_strip_patterns {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                continue;
            }
            if trimmed.len() > 2 && trimmed.starts_with('/') && trimmed.ends_with('/') {
                let body = &trimmed[1..trimmed.len() - 1];
                if let Err(err) = regex::RegexBuilder::new(body).size_limit(1 << 16).build() {
                    return Err(DbError::Validation(format!(
                        "invalid epub strip regex '{}': {}",
                        trimmed, err
                    )));
                }
            }
            let owned = trimmed.chars().take(200).collect::<String>();
            if !normalized_patterns.contains(&owned) {
                normalized_patterns.push(owned);
                if normalized_patterns.len() >= 64 {
                    break;
                }
            }
        }
        out.epub_custom_strip_patterns = normalized_patterns;
        Ok(out)
    }

    pub fn compile_extra_regex(&self) -> Option<Regex> {
        if self.extra_punctuation_regex.trim().is_empty() {
            None
        } else {
            Regex::new(&self.extra_punctuation_regex).ok()
        }
    }

    pub fn rollup_config_hash(&self) -> String {
        let mut hasher = Sha256::new();
        let canonical = format!(
            "v1|{}|{}|{:.3}|{:.3}|{:.3}|{}|{}",
            self.day_rollover_hour,
            self.timezone_id,
            self.session_gap_seconds,
            self.adaptive_tolerance,
            self.max_lookup_credit_seconds,
            self.clamp_repetitions,
            self.extra_punctuation_regex,
        );
        hasher.update(canonical.as_bytes());
        format!("{:x}", hasher.finalize())
    }
}

pub fn load_telemetry_config(conn: &Connection) -> Result<TelemetryConfig, DbError> {
    let mut stmt = conn.prepare(
        "SELECT key, value FROM settings WHERE key IN (
            'day_rollover_hour', 'timezone_id', 'session_gap_seconds',
            'adaptive_tolerance', 'max_lookup_credit_seconds', 'clamp_repetitions',
            'extra_punctuation_regex', 'http_api_enabled', 'http_api_port',
            'http_api_allow_lan', 'http_api_scope',
            'epub_strip_publisher_tags', 'epub_custom_strip_patterns'
        )",
    )?;
    let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
    let mut map = HashMap::new();
    for r in rows {
        let (k, v) = r?;
        map.insert(k, v);
    }

    let mut cfg = TelemetryConfig::default();
    if let Some(v) = map.get(KEY_ROLLOVER_HOUR).and_then(|s| s.parse::<u8>().ok()) {
        cfg.day_rollover_hour = v;
    }
    if let Some(v) = map.get(KEY_TIMEZONE_ID) {
        cfg.timezone_id = v.clone();
    }
    if let Some(v) = map.get(KEY_SESSION_GAP).and_then(|s| s.parse::<f64>().ok()) {
        cfg.session_gap_seconds = v;
    }
    if let Some(v) = map
        .get(KEY_ADAPTIVE_TOLERANCE)
        .and_then(|s| s.parse::<f64>().ok())
    {
        cfg.adaptive_tolerance = v;
    }
    if let Some(v) = map
        .get(KEY_MAX_LOOKUP_CREDIT)
        .and_then(|s| s.parse::<f64>().ok())
    {
        cfg.max_lookup_credit_seconds = v;
    }
    if let Some(v) = map.get(KEY_CLAMP_REPETITIONS) {
        cfg.clamp_repetitions = v == "1" || v.eq_ignore_ascii_case("true");
    }
    if let Some(v) = map.get(KEY_EXTRA_PUNCT_REGEX) {
        cfg.extra_punctuation_regex = v.clone();
    }
    if let Some(v) = map.get(KEY_HTTP_ENABLED) {
        cfg.http_api_enabled = v == "1" || v.eq_ignore_ascii_case("true");
    }
    if let Some(v) = map.get(KEY_HTTP_PORT).and_then(|s| s.parse::<u16>().ok()) {
        cfg.http_api_port = v;
    }
    if let Some(v) = map.get(KEY_HTTP_ALLOW_LAN) {
        cfg.http_api_allow_lan = v == "1" || v.eq_ignore_ascii_case("true");
    }
    if let Some(v) = map.get(KEY_HTTP_SCOPE) {
        cfg.http_api_scope = v.clone();
    }
    if let Some(v) = map.get(KEY_EPUB_STRIP_PUBLISHER_TAGS) {
        cfg.epub_strip_publisher_tags = !matches!(
            v.trim().to_ascii_lowercase().as_str(),
            "0" | "false" | "no" | "off"
        );
    }
    if let Some(v) = map.get(KEY_EPUB_CUSTOM_STRIP_PATTERNS) {
        if let Ok(parsed) = serde_json::from_str::<Vec<String>>(v) {
            cfg.epub_custom_strip_patterns = parsed;
        } else {
            cfg.epub_custom_strip_patterns = v
                .lines()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();
        }
    }

    cfg.normalized()
}

pub fn save_telemetry_config(
    conn: &mut Connection,
    device_id: &str,
    cfg: &TelemetryConfig,
) -> Result<TelemetryConfig, DbError> {
    let norm = cfg.normalized()?;
    let now = chrono::Utc::now().timestamp_millis();
    let pairs: [(&str, String); 13] = [
        (KEY_ROLLOVER_HOUR, norm.day_rollover_hour.to_string()),
        (KEY_TIMEZONE_ID, norm.timezone_id.clone()),
        (KEY_SESSION_GAP, norm.session_gap_seconds.to_string()),
        (KEY_ADAPTIVE_TOLERANCE, norm.adaptive_tolerance.to_string()),
        (
            KEY_MAX_LOOKUP_CREDIT,
            norm.max_lookup_credit_seconds.to_string(),
        ),
        (
            KEY_CLAMP_REPETITIONS,
            if norm.clamp_repetitions { "1" } else { "0" }.to_string(),
        ),
        (KEY_EXTRA_PUNCT_REGEX, norm.extra_punctuation_regex.clone()),
        (
            KEY_HTTP_ENABLED,
            if norm.http_api_enabled { "1" } else { "0" }.to_string(),
        ),
        (KEY_HTTP_PORT, norm.http_api_port.to_string()),
        (
            KEY_HTTP_ALLOW_LAN,
            if norm.http_api_allow_lan { "1" } else { "0" }.to_string(),
        ),
        (KEY_HTTP_SCOPE, norm.http_api_scope.clone()),
        (
            KEY_EPUB_STRIP_PUBLISHER_TAGS,
            norm.epub_strip_publisher_tags.to_string(),
        ),
        (
            KEY_EPUB_CUSTOM_STRIP_PATTERNS,
            serde_json::to_string(&norm.epub_custom_strip_patterns)
                .unwrap_or_else(|_| "[]".to_string()),
        ),
    ];

    let tx = conn.transaction()?;
    {
        let mut stmt = tx.prepare(
            "INSERT INTO settings(key, value, updated_at, updated_by_device_id)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(key) DO UPDATE SET
               value = excluded.value,
               updated_at = excluded.updated_at,
               updated_by_device_id = excluded.updated_by_device_id",
        )?;
        for (k, v) in &pairs {
            stmt.execute(params![k, v, now, device_id])?;
        }
    }
    tx.commit()?;
    Ok(norm)
}

use std::collections::BTreeMap;
use std::io;

use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Path, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, put};
use axum::{Json, Router};
use rusqlite::{params, Connection, OptionalExtension, Row};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

use crate::db::models::{MediaCategory, TrackingStatus, WorkStatus};
use crate::db::{DbError, DbPriority};
use crate::telemetry::rollups::{invalidate_rollup_date, rebuild_stale_rollups};
use crate::telemetry::time::{normalize_anchor_date, DatePrecision};
use crate::web_api::{ApiError, ApiScope, AppState};

const KECHIMOCHI_API_VERSION: &str = "http-0.3.2";

#[derive(Debug, Serialize)]
struct KechimochiMediaDto {
    id: i64,
    uid: String,
    title: String,
    variant: String,
    default_activity_type: String,
    content_type: String,
    status: String,
    tracking_status: String,
    language: String,
    description: String,
    cover_image: String,
    extra_data: String,
    has_cover: bool,
    updated_at: i64,
}

#[derive(Debug, Deserialize)]
struct KechimochiMediaInput {
    #[serde(default)]
    #[allow(dead_code)]
    id: Option<i64>,
    #[serde(default)]
    uid: Option<String>,
    title: String,
    #[serde(default)]
    variant: String,
    #[serde(default)]
    default_activity_type: Option<String>,
    #[serde(default = "default_content_type")]
    content_type: String,
    #[serde(default)]
    status: Option<String>,
    #[serde(default)]
    tracking_status: Option<String>,
    #[serde(default)]
    language: Option<String>,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    #[allow(dead_code)]
    cover_image: Option<String>,
    #[serde(default)]
    extra_data: Option<Value>,
}

fn default_content_type() -> String {
    "Unknown".to_string()
}

#[derive(Debug, Serialize)]
struct KechimochiLogDto {
    id: i64,
    uid: String,
    media_id: i64,
    media_uid: String,
    title: String,
    activity_type: String,
    duration_minutes: i64,
    characters: i64,
    date: String,
    date_precision: String,
    notes: String,
}

#[derive(Debug, Deserialize)]
struct KechimochiLogInput {
    #[serde(default)]
    #[allow(dead_code)]
    id: Option<i64>,
    #[serde(default)]
    media_id: Option<i64>,
    #[serde(default)]
    media_uid: Option<String>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    variant: Option<String>,
    #[serde(default)]
    activity_type: Option<String>,
    #[serde(default)]
    duration_minutes: f64,
    #[serde(default)]
    characters: i64,
    date: String,
    #[serde(default)]
    date_precision: Option<String>,
    #[serde(default)]
    notes: String,
}

struct SpacedJsonFormatter;

impl serde_json::ser::Formatter for SpacedJsonFormatter {
    fn begin_array_value<W: ?Sized + io::Write>(
        &mut self,
        writer: &mut W,
        first: bool,
    ) -> io::Result<()> {
        if !first {
            writer.write_all(b", ")?;
        }
        Ok(())
    }

    fn begin_object_key<W: ?Sized + io::Write>(
        &mut self,
        writer: &mut W,
        first: bool,
    ) -> io::Result<()> {
        self.begin_array_value(writer, first)
    }

    fn begin_object_value<W: ?Sized + io::Write>(&mut self, writer: &mut W) -> io::Result<()> {
        writer.write_all(b": ")
    }
}

fn format_spaced_json(map: &BTreeMap<String, String>) -> String {
    let mut buf = Vec::new();
    let mut ser = serde_json::Serializer::with_formatter(&mut buf, SpacedJsonFormatter);
    if map.serialize(&mut ser).is_ok() {
        String::from_utf8(buf).unwrap_or_else(|_| "{}".to_string())
    } else {
        "{}".to_string()
    }
}

fn json_value_to_string(v: Value) -> String {
    match v {
        Value::String(s) => s,
        Value::Null => String::new(),
        Value::Bool(b) => {
            if b {
                "True".to_string()
            } else {
                "False".to_string()
            }
        }
        other => other.to_string(),
    }
}

fn parse_kechimochi_extra_data(
    raw: Option<Value>,
) -> Result<Option<BTreeMap<String, String>>, DbError> {
    match raw {
        None => Ok(None),
        Some(Value::Null) => Ok(Some(BTreeMap::new())),
        Some(Value::String(s)) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                return Ok(Some(BTreeMap::new()));
            }
            let obj: serde_json::Map<String, Value> = serde_json::from_str(trimmed)
                .map_err(|e| DbError::Validation(format!("Invalid extra_data JSON string: {e}")))?;
            Ok(Some(
                obj.into_iter()
                    .map(|(k, v)| (k, json_value_to_string(v)))
                    .collect(),
            ))
        }
        Some(Value::Object(obj)) => Ok(Some(
            obj.into_iter()
                .map(|(k, v)| (k, json_value_to_string(v)))
                .collect(),
        )),
        Some(_) => Err(DbError::Validation(
            "extra_data must be a JSON string or object".into(),
        )),
    }
}

fn map_work_status_to_kechimochi(status: &str, tracking_status: &str) -> &'static str {
    if status == "Archived" {
        "Archived"
    } else {
        match tracking_status {
            "Complete" => "Complete",
            "Not Started" => "Planned",
            "Paused" => "Paused",
            "Dropped" => "Dropped",
            _ => "Active",
        }
    }
}

fn map_kechimochi_statuses(
    status: Option<&str>,
    tracking_status: Option<&str>,
) -> (Option<WorkStatus>, Option<TrackingStatus>) {
    let norm_status = status.map(|s| s.trim().to_ascii_lowercase());
    let work_status = match norm_status.as_deref() {
        Some("archived") => Some(WorkStatus::Archived),
        Some("active" | "complete" | "planned" | "paused" | "dropped") => Some(WorkStatus::Active),
        _ => None,
    };
    let tracking = tracking_status
        .and_then(|s| TrackingStatus::from_db(s.trim()).ok())
        .or(match norm_status.as_deref() {
            Some("complete") => Some(TrackingStatus::Complete),
            Some("planned") => Some(TrackingStatus::NotStarted),
            Some("paused") => Some(TrackingStatus::Paused),
            Some("dropped") => Some(TrackingStatus::Dropped),
            Some("active") => Some(TrackingStatus::Ongoing),
            _ => None,
        });
    (work_status, tracking)
}

fn infer_category_from_content_type(
    content_type: &str,
    default_activity_type: Option<&str>,
) -> MediaCategory {
    resolve_optional_category_update(content_type, default_activity_type)
        .unwrap_or(MediaCategory::Reading)
}

fn resolve_optional_category_update(
    content_type: &str,
    default_activity_type: Option<&str>,
) -> Option<MediaCategory> {
    default_activity_type
        .and_then(|s| MediaCategory::from_db(s).ok())
        .or_else(|| MediaCategory::infer_default_from_subcategory(content_type))
}

fn extract_multipart_boundary(content_type: &str) -> Option<String> {
    let mut parts = content_type.split(';');
    let media_type = parts.next()?.trim();
    if !media_type.eq_ignore_ascii_case("multipart/form-data") {
        return None;
    }
    for param in parts {
        let trimmed = param.trim();
        if let Some((k, v)) = trimmed.split_once('=') {
            if k.trim().eq_ignore_ascii_case("boundary") {
                let raw_val = v.trim();
                let boundary = raw_val
                    .strip_prefix('"')
                    .and_then(|s| s.strip_suffix('"'))
                    .unwrap_or(raw_val)
                    .trim();
                if !boundary.is_empty() {
                    return Some(boundary.to_string());
                }
            }
        }
    }
    None
}

fn find_subslice(haystack: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    if needle.is_empty() || from + needle.len() > haystack.len() {
        return None;
    }
    haystack[from..]
        .windows(needle.len())
        .position(|w| w == needle)
        .map(|pos| from + pos)
}

fn extract_cover_bytes(headers: &HeaderMap, body: &[u8]) -> Result<Vec<u8>, DbError> {
    let content_type = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    if !content_type
        .trim_start()
        .to_ascii_lowercase()
        .starts_with("multipart/form-data")
    {
        return Ok(body.to_vec());
    }

    let boundary = extract_multipart_boundary(content_type)
        .ok_or_else(|| DbError::Validation("Multipart cover upload missing boundary".into()))?;
    let delim = format!("--{boundary}").into_bytes();
    let mut cursor = find_subslice(body, &delim, 0)
        .ok_or_else(|| DbError::Validation("Malformed multipart cover upload".into()))?;

    let mut fallback: Option<Vec<u8>> = None;
    loop {
        let after_delim = cursor + delim.len();
        if body[after_delim..].starts_with(b"--") {
            break;
        }
        let part_start = if body[after_delim..].starts_with(b"\r\n") {
            after_delim + 2
        } else if body[after_delim..].starts_with(b"\n") {
            after_delim + 1
        } else {
            break;
        };
        let Some(next_delim) = find_subslice(body, &delim, part_start) else {
            break;
        };
        let part = &body[part_start..next_delim];
        let (sep_pos, sep_len) = if let Some(p) = find_subslice(part, b"\r\n\r\n", 0) {
            (p, 4)
        } else if let Some(p) = find_subslice(part, b"\n\n", 0) {
            (p, 2)
        } else {
            cursor = next_delim;
            continue;
        };
        let headers_lower = String::from_utf8_lossy(&part[..sep_pos]).to_ascii_lowercase();
        let mut payload = &part[sep_pos + sep_len..];
        if let Some(stripped) = payload.strip_suffix(b"\r\n") {
            payload = stripped;
        } else if let Some(stripped) = payload.strip_suffix(b"\n") {
            payload = stripped;
        }
        let is_file_field = headers_lower.contains("content-disposition")
            && (headers_lower.contains("name=\"file\"") || headers_lower.contains("name=file"));
        if is_file_field {
            return Ok(payload.to_vec());
        }
        if fallback.is_none() && !payload.is_empty() {
            fallback = Some(payload.to_vec());
        }
        cursor = next_delim;
    }

    fallback.ok_or_else(|| DbError::Validation("Multipart cover upload missing file payload".into()))
}

pub(crate) fn router(scope: ApiScope) -> Router<AppState> {
    let cover_route = if scope == ApiScope::Full {
        get(get_media_cover)
            .post(upload_media_cover)
            .layer(DefaultBodyLimit::max(crate::remote_fetch::MAX_BINARY_BYTES))
    } else {
        get(get_media_cover).post(upload_media_cover_forbidden)
    };
    Router::new()
        .route("/api/version", get(version))
        .route("/api/media", get(list_media).post(upsert_media))
        .route(
            "/api/media/{id}",
            get(get_media).put(update_media).delete(delete_media),
        )
        .route("/api/logs", get(list_logs).post(create_log))
        .route("/api/logs/{id}", put(update_log).delete(delete_log))
        .route("/api/covers/{media_id}", cover_route)
}

fn extract_gsm_sync_marker(notes: &str) -> String {
    if let Some(start) = notes.find("[GSM sync:") {
        let rest = &notes[start + "[GSM sync:".len()..];
        if let Some(end) = rest.find(']') {
            return rest[..end].trim().to_string();
        }
    }
    String::new()
}

fn resolve_work_id(conn: &Connection, id_or_uid: &str) -> Result<i64, DbError> {
    let trimmed = id_or_uid.trim();
    if let Ok(num_id) = trimmed.parse::<i64>() {
        let found: Option<i64> = conn
            .query_row("SELECT id FROM works WHERE id = ?1", params![num_id], |r| r.get(0))
            .optional()?;
        if let Some(id) = found {
            return Ok(id);
        }
    }
    let found: Option<i64> = conn
        .query_row("SELECT id FROM works WHERE uid = ?1", params![trimmed], |r| r.get(0))
        .optional()?;
    found.ok_or_else(|| DbError::NotFound(format!("Media {trimmed} not found")))
}

fn map_media_row(r: &Row<'_>) -> rusqlite::Result<KechimochiMediaDto> {
    let extra_raw: String = r.get(10)?;
    let extra_map: BTreeMap<String, String> =
        serde_json::from_str(&extra_raw).unwrap_or_default();
    let cover: Option<String> = r.get(11)?;
    let cover_sha = cover
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let status_raw: String = r.get(6)?;
    let tracking_raw: String = r.get(7)?;
    Ok(KechimochiMediaDto {
        id: r.get(0)?,
        uid: r.get(1)?,
        title: r.get(2)?,
        variant: r.get(3)?,
        default_activity_type: r.get(4)?,
        content_type: r.get(5)?,
        status: map_work_status_to_kechimochi(&status_raw, &tracking_raw).to_string(),
        tracking_status: tracking_raw,
        language: r.get(8)?,
        description: r.get(9)?,
        cover_image: cover_sha
            .map(|sha| format!("/api/v1/covers/{sha}"))
            .unwrap_or_default(),
        extra_data: format_spaced_json(&extra_map),
        has_cover: cover_sha.is_some(),
        updated_at: r.get(12)?,
    })
}

fn fetch_media_dto(conn: &Connection, work_id: i64) -> Result<KechimochiMediaDto, DbError> {
    conn.query_row(
        "SELECT id, uid, title, variant, category, subcategory, status, tracking_status, language,
                description, extra_data, cover_blob_sha256, updated_at
         FROM works WHERE id = ?1",
        params![work_id],
        map_media_row,
    )
    .optional()?
    .ok_or_else(|| DbError::NotFound(format!("Media {work_id} not found")))
}

async fn version() -> impl IntoResponse {
    Json(KECHIMOCHI_API_VERSION)
}

async fn list_media(State(state): State<AppState>) -> Result<impl IntoResponse, ApiError> {
    let items = state
        .db
        .read(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, uid, title, variant, category, subcategory, status, tracking_status, language,
                        description, extra_data, cover_blob_sha256, updated_at
                 FROM works ORDER BY updated_at DESC, id DESC",
            )?;
            let rows = stmt.query_map([], map_media_row)?;
            let mut out = Vec::new();
            for r in rows {
                out.push(r?);
            }
            Ok(out)
        })
        .await?;
    Ok(Json(items))
}

async fn get_media(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    let dto = state
        .db
        .read(move |conn| {
            let work_id = resolve_work_id(conn, &id)?;
            fetch_media_dto(conn, work_id)
        })
        .await?;
    Ok(Json(dto))
}

fn find_work_by_gsm_sync(
    conn: &Connection,
    needle: &str,
) -> Result<Option<(i64, String)>, DbError> {
    let needle = needle.trim();
    if needle.is_empty() {
        return Ok(None);
    }
    let mut stmt = conn.prepare(
        "SELECT id, extra_data FROM works WHERE instr(lower(extra_data), 'gsm_sync') > 0 ORDER BY id ASC",
    )?;
    let mut rows = stmt.query([])?;
    let mut alias_match: Option<(i64, String)> = None;
    while let Some(row) = rows.next()? {
        let id: i64 = row.get(0)?;
        let extra_raw: String = row.get(1)?;
        let Ok(extra_map) = serde_json::from_str::<BTreeMap<String, String>>(&extra_raw) else {
            continue;
        };
        if let Some(primary) = crate::db::library::extract_gsm_sync_primary(&extra_map) {
            if crate::db::library::gsm_sync_values_equal(&primary, needle) {
                return Ok(Some((id, extra_raw)));
            }
        }
        if alias_match.is_none()
            && crate::db::library::extra_data_matches_gsm_sync(&extra_map, needle)
        {
            alias_match = Some((id, extra_raw));
        }
    }
    Ok(alias_match)
}

async fn upsert_media(
    State(state): State<AppState>,
    Json(input): Json<KechimochiMediaInput>,
) -> Result<impl IntoResponse, ApiError> {
    let device_id = state.db.device_id().to_string();
    let incoming_extra = parse_kechimochi_extra_data(input.extra_data)?;
    let (mapped_status, mapped_tracking) =
        map_kechimochi_statuses(input.status.as_deref(), input.tracking_status.as_deref());
    let work_id = state
        .db
        .write(DbPriority::High, move |conn| {
            let title = input.title.trim();
            if title.is_empty() {
                return Err(DbError::Validation("Media title cannot be empty".into()));
            }
            let variant = input.variant.trim();
            let existing: Option<(i64, String)> = if let Some(needle) = incoming_extra
                .as_ref()
                .and_then(crate::db::library::extract_gsm_sync_primary)
            {
                match find_work_by_gsm_sync(conn, &needle)? {
                    Some(found) => Some(found),
                    None => conn
                        .query_row(
                            "SELECT id, extra_data FROM works WHERE title = ?1 AND variant = ?2",
                            params![title, variant],
                            |r| Ok((r.get(0)?, r.get(1)?)),
                        )
                        .optional()?,
                }
            } else {
                conn.query_row(
                    "SELECT id, extra_data FROM works WHERE title = ?1 AND variant = ?2",
                    params![title, variant],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?
            };

            let now = chrono::Utc::now().timestamp_millis();
            let trimmed_ct = input.content_type.trim();
            if let Some((work_id, existing_extra_json)) = existing {
                let existing_extra: BTreeMap<String, String> =
                    serde_json::from_str(&existing_extra_json).unwrap_or_default();
                let mut merged_extra = existing_extra.clone();
                let extra_json = if let Some(incoming) = incoming_extra {
                    crate::db::library::merge_extra_data_case_insensitive(
                        &mut merged_extra,
                        incoming.clone(),
                    )?;
                    crate::db::library::merge_gsm_sync_identities_into(
                        &mut merged_extra,
                        &existing_extra,
                        &incoming,
                    );
                    crate::db::library::normalize_and_serialize_extra_data(&merged_extra)?
                } else {
                    crate::db::library::normalize_and_serialize_extra_data(&merged_extra)?
                };
                let new_cat = resolve_optional_category_update(
                    trimmed_ct,
                    input.default_activity_type.as_deref(),
                )
                .map(|c| c.as_str());
                conn.execute(
                    "UPDATE works SET
                        subcategory = COALESCE(NULLIF(?2, ''), subcategory),
                        category = COALESCE(?3, category),
                        status = COALESCE(?4, status),
                        tracking_status = COALESCE(?5, tracking_status),
                        language = COALESCE(NULLIF(?6, ''), language),
                        description = COALESCE(?7, description),
                        extra_data = ?8,
                        updated_at = ?9,
                        updated_by_device_id = ?10
                     WHERE id = ?1",
                    params![
                        work_id,
                        trimmed_ct,
                        new_cat,
                        mapped_status.map(|s| s.as_str()),
                        mapped_tracking.map(|s| s.as_str()),
                        input.language.as_deref().unwrap_or("").trim(),
                        input.description,
                        extra_json,
                        now,
                        device_id,
                    ],
                )?;
                return Ok(work_id);
            }

            let category = infer_category_from_content_type(
                trimmed_ct,
                input.default_activity_type.as_deref(),
            );
            let status = mapped_status.unwrap_or(WorkStatus::Active);
            let tracking = mapped_tracking.unwrap_or(TrackingStatus::Ongoing);
            let lang = input
                .language
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("Japanese");
            let extra_map = incoming_extra.unwrap_or_default();
            let extra_json = crate::db::library::normalize_and_serialize_extra_data(&extra_map)?;
            let uid = if let Some(candidate) = input
                .uid
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                let taken: Option<i64> = conn
                    .query_row("SELECT id FROM works WHERE uid = ?1", params![candidate], |r| {
                        r.get(0)
                    })
                    .optional()?;
                if taken.is_none() {
                    candidate.to_string()
                } else {
                    Uuid::new_v4().to_string()
                }
            } else {
                Uuid::new_v4().to_string()
            };

            conn.execute(
                "INSERT INTO works (
                    uid, title, variant, category, subcategory,
                    status, tracking_status, language, description, extra_data,
                    created_at, updated_at, updated_by_device_id
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
                params![
                    uid,
                    title,
                    variant,
                    category.as_str(),
                    trimmed_ct,
                    status.as_str(),
                    tracking.as_str(),
                    lang,
                    input.description.unwrap_or_default(),
                    extra_json,
                    now,
                    now,
                    device_id,
                ],
            )?;
            Ok(conn.last_insert_rowid())
        })
        .await?;
    Ok((StatusCode::CREATED, Json(work_id)))
}

async fn update_media(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(input): Json<KechimochiMediaInput>,
) -> Result<impl IntoResponse, ApiError> {
    let device_id = state.db.device_id().to_string();
    let incoming_extra = parse_kechimochi_extra_data(input.extra_data)?;
    let (mapped_status, mapped_tracking) =
        map_kechimochi_statuses(input.status.as_deref(), input.tracking_status.as_deref());
    let dto = state
        .db
        .write(DbPriority::High, move |conn| {
            let work_id = resolve_work_id(conn, &id)?;
            let existing_extra_json: String = conn.query_row(
                "SELECT extra_data FROM works WHERE id = ?1",
                params![work_id],
                |r| r.get(0),
            )?;
            let existing_extra: BTreeMap<String, String> =
                serde_json::from_str(&existing_extra_json).unwrap_or_default();

            let extra_json = if let Some(incoming) = incoming_extra {
                let mut next = BTreeMap::new();
                crate::db::library::merge_extra_data_case_insensitive(
                    &mut next,
                    incoming.clone(),
                )?;
                crate::db::library::merge_gsm_sync_identities_into(
                    &mut next,
                    &existing_extra,
                    &incoming,
                );
                crate::db::library::normalize_and_serialize_extra_data(&next)?
            } else {
                crate::db::library::normalize_and_serialize_extra_data(&existing_extra)?
            };
            let now = chrono::Utc::now().timestamp_millis();
            let title = input.title.trim();
            let trimmed_ct = input.content_type.trim();
            let new_cat = resolve_optional_category_update(
                trimmed_ct,
                input.default_activity_type.as_deref(),
            )
            .map(|c| c.as_str());
            if !title.is_empty() {
                conn.execute(
                    "UPDATE works SET
                        title = ?2,
                        variant = ?3,
                        subcategory = COALESCE(NULLIF(?4, ''), subcategory),
                        category = COALESCE(?5, category),
                        status = COALESCE(?6, status),
                        tracking_status = COALESCE(?7, tracking_status),
                        language = COALESCE(NULLIF(?8, ''), language),
                        description = COALESCE(?9, description),
                        extra_data = ?10,
                        updated_at = ?11,
                        updated_by_device_id = ?12
                     WHERE id = ?1",
                    params![
                        work_id,
                        title,
                        input.variant.trim(),
                        trimmed_ct,
                        new_cat,
                        mapped_status.map(|s| s.as_str()),
                        mapped_tracking.map(|s| s.as_str()),
                        input.language.as_deref().unwrap_or("").trim(),
                        input.description,
                        extra_json,
                        now,
                        device_id,
                    ],
                )?;
            }
            fetch_media_dto(conn, work_id)
        })
        .await?;
    Ok((StatusCode::OK, Json(dto)))
}

async fn delete_media(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    let work_uid = state
        .db
        .write(DbPriority::High, move |conn| {
            let work_id = resolve_work_id(conn, &id)?;
            let uid: String = conn.query_row(
                "SELECT uid FROM works WHERE id = ?1",
                params![work_id],
                |r| r.get(0),
            )?;
            conn.execute("DELETE FROM works WHERE id = ?1", params![work_id])?;
            Ok(uid)
        })
        .await?;
    state.telemetry.notify_work_deleted(&work_uid);
    Ok((StatusCode::OK, Json(Value::Null)))
}

async fn list_logs(State(state): State<AppState>) -> Result<impl IntoResponse, ApiError> {
    let logs = state
        .db
        .read(|conn| {
            let mut stmt = conn.prepare(
                "SELECT s.id, s.uid, s.work_id, s.work_uid, w.title, s.category,
                        (s.active_reading_seconds + s.lookup_seconds) / 60.0,
                        s.characters_read, s.anchor_date, s.date_precision, s.notes
                 FROM sessions s
                 JOIN works w ON w.id = s.work_id
                 ORDER BY s.effective_end DESC, s.id DESC",
            )?;
            let rows = stmt.query_map([], |r| {
                let mins_f64: f64 = r.get(6)?;
                Ok(KechimochiLogDto {
                    id: r.get(0)?,
                    uid: r.get(1)?,
                    media_id: r.get(2)?,
                    media_uid: r.get(3)?,
                    title: r.get(4)?,
                    activity_type: r.get(5)?,
                    duration_minutes: mins_f64.round() as i64,
                    characters: r.get(7)?,
                    date: r.get(8)?,
                    date_precision: r.get(9)?,
                    notes: r.get(10)?,
                })
            })?;
            let mut out = Vec::new();
            for r in rows {
                out.push(r?);
            }
            Ok(out)
        })
        .await?;
    Ok(Json(logs))
}

async fn create_log(
    State(state): State<AppState>,
    Json(input): Json<KechimochiLogInput>,
) -> Result<impl IntoResponse, ApiError> {
    let device_id = state.db.device_id().to_string();
    let id = state
        .db
        .write(DbPriority::High, move |conn| {
            let (work_id, work_uid, cat_str): (i64, String, String) =
                if let Some(m_id) = input.media_id {
                    conn.query_row(
                        "SELECT id, uid, category FROM works WHERE id = ?1",
                        params![m_id],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                    )
                    .optional()?
                    .ok_or_else(|| DbError::NotFound(format!("Media {m_id} not found")))?
                } else if let Some(ref m_uid) = input.media_uid {
                    conn.query_row(
                        "SELECT id, uid, category FROM works WHERE uid = ?1",
                        params![m_uid.trim()],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                    )
                    .optional()?
                    .ok_or_else(|| DbError::NotFound(format!("Media {m_uid} not found")))?
                } else if let Some(ref t) = input.title {
                    let var = input.variant.as_deref().unwrap_or("").trim();
                    conn.query_row(
                        "SELECT id, uid, category FROM works WHERE title = ?1 AND variant = ?2",
                        params![t.trim(), var],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                    )
                    .optional()?
                    .ok_or_else(|| DbError::NotFound(format!("Media '{t}' not found")))?
                } else {
                    return Err(DbError::Validation(
                        "media_id, media_uid, or title is required".into(),
                    ));
                };

            let work_cat = MediaCategory::from_db(&cat_str).unwrap_or(MediaCategory::Reading);
            let precision = input
                .date_precision
                .as_deref()
                .and_then(|s| DatePrecision::from_db(s).ok())
                .unwrap_or(DatePrecision::Day);
            let anchor_date = normalize_anchor_date(&input.date, precision)?;
            let session_cat = input
                .activity_type
                .as_deref()
                .and_then(|s| MediaCategory::from_db(s).ok())
                .unwrap_or(work_cat);
            let duration_seconds = if input.duration_minutes.is_finite() && input.duration_minutes > 0.0 {
                input.duration_minutes * 60.0
            } else {
                0.0
            };
            let chars = input.characters.max(0);
            let ext_id = extract_gsm_sync_marker(&input.notes);
            let now = chrono::Utc::now().timestamp_millis();
            let media_secs = if session_cat.is_clock_paced() {
                duration_seconds
            } else {
                0.0
            };

            let existing_sync: Option<(i64, String)> = if !ext_id.is_empty() {
                conn.query_row(
                    "SELECT id, anchor_date FROM sessions
                     WHERE source = 'http:kechimochi' AND source_external_id = ?1
                     LIMIT 1",
                    params![ext_id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?
            } else {
                None
            };

            let id = if let Some((existing_id, old_date)) = existing_sync {
                conn.execute(
                    "UPDATE sessions SET
                        work_id = ?2,
                        work_uid = ?3,
                        category = ?4,
                        anchor_date = ?5,
                        date_precision = ?6,
                        active_reading_seconds = ?7,
                        raw_seconds = ?7,
                        media_duration_seconds = ?8,
                        characters_read = ?9,
                        notes = ?10,
                        updated_at = ?11,
                        updated_by_device_id = ?12
                     WHERE id = ?1",
                    params![
                        existing_id,
                        work_id,
                        work_uid,
                        session_cat.as_str(),
                        anchor_date,
                        precision.as_str(),
                        duration_seconds,
                        media_secs,
                        chars,
                        input.notes,
                        now,
                        device_id,
                    ],
                )?;
                invalidate_rollup_date(conn, &old_date)?;
                if precision == DatePrecision::Day {
                    invalidate_rollup_date(conn, &anchor_date)?;
                }
                existing_id
            } else {
                let new_uid = Uuid::new_v4().to_string();
                conn.execute(
                    "INSERT INTO sessions (
                        uid, work_id, work_uid, source, source_external_id, category,
                        anchor_date, date_precision, active_reading_seconds, lookup_seconds, raw_seconds,
                        media_duration_seconds, characters_read, notes, is_event_backed, updated_at, updated_by_device_id
                    ) VALUES (?1, ?2, ?3, 'http:kechimochi', ?4, ?5, ?6, ?7, ?8, 0.0, ?8, ?9, ?10, ?11, 0, ?12, ?13)",
                    params![
                        new_uid,
                        work_id,
                        work_uid,
                        ext_id,
                        session_cat.as_str(),
                        anchor_date,
                        precision.as_str(),
                        duration_seconds,
                        media_secs,
                        chars,
                        input.notes,
                        now,
                        device_id,
                    ],
                )?;
                if precision == DatePrecision::Day {
                    invalidate_rollup_date(conn, &anchor_date)?;
                }
                conn.last_insert_rowid()
            };

            Ok(id)
        })
        .await?;

    let db_bg = state.db.clone();
    tokio::spawn(async move {
        let _ = rebuild_stale_rollups(&db_bg).await;
    });

    Ok((StatusCode::CREATED, Json(id)))
}

async fn update_log(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(input): Json<KechimochiLogInput>,
) -> Result<impl IntoResponse, ApiError> {
    let device_id = state.db.device_id().to_string();
    let dto = state
        .db
        .write(DbPriority::High, move |conn| {
            let trimmed = id.trim();
            let sess_row: Option<(i64, String, i64, String, String, String, String)> =
                if let Ok(num_id) = trimmed.parse::<i64>() {
                    conn.query_row(
                        "SELECT s.id, s.uid, s.work_id, s.work_uid, w.title, s.anchor_date, s.category
                         FROM sessions s JOIN works w ON w.id = s.work_id WHERE s.id = ?1",
                        params![num_id],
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
                    )
                    .optional()?
                } else {
                    conn.query_row(
                        "SELECT s.id, s.uid, s.work_id, s.work_uid, w.title, s.anchor_date, s.category
                         FROM sessions s JOIN works w ON w.id = s.work_id WHERE s.uid = ?1",
                        params![trimmed],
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
                    )
                    .optional()?
                };

            let Some((sess_id, uid, cur_work_id, cur_work_uid, cur_work_title, old_date, old_cat)) =
                sess_row
            else {
                return Err(DbError::NotFound(format!("Log {trimmed} not found")));
            };

            let (work_id, work_uid, work_title) = match input.media_id {
                Some(m_id) if m_id != cur_work_id => conn
                    .query_row(
                        "SELECT id, uid, title FROM works WHERE id = ?1",
                        params![m_id],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                    )
                    .optional()?
                    .ok_or_else(|| DbError::NotFound(format!("Media {m_id} not found")))?,
                _ => (cur_work_id, cur_work_uid, cur_work_title),
            };

            let precision = input
                .date_precision
                .as_deref()
                .and_then(|s| DatePrecision::from_db(s).ok())
                .unwrap_or(DatePrecision::Day);
            let anchor_date = normalize_anchor_date(&input.date, precision)?;
            let existing_cat = MediaCategory::from_db(&old_cat).unwrap_or(MediaCategory::Reading);
            let session_cat = input
                .activity_type
                .as_deref()
                .and_then(|s| MediaCategory::from_db(s).ok())
                .unwrap_or(existing_cat);
            let duration_seconds = if input.duration_minutes.is_finite() && input.duration_minutes > 0.0 {
                input.duration_minutes * 60.0
            } else {
                0.0
            };
            let media_secs = if session_cat.is_clock_paced() {
                duration_seconds
            } else {
                0.0
            };
            let chars = input.characters.max(0);
            let ext_id = extract_gsm_sync_marker(&input.notes);
            let now = chrono::Utc::now().timestamp_millis();

            conn.execute(
                "UPDATE sessions SET
                    work_id = ?2,
                    work_uid = ?3,
                    category = ?4,
                    anchor_date = ?5,
                    date_precision = ?6,
                    active_reading_seconds = ?7,
                    raw_seconds = ?7,
                    media_duration_seconds = ?8,
                    characters_read = ?9,
                    notes = ?10,
                    source_external_id = CASE WHEN ?11 != '' THEN ?11 ELSE source_external_id END,
                    updated_at = ?12,
                    updated_by_device_id = ?13
                 WHERE id = ?1",
                params![
                    sess_id,
                    work_id,
                    work_uid,
                    session_cat.as_str(),
                    anchor_date,
                    precision.as_str(),
                    duration_seconds,
                    media_secs,
                    chars,
                    input.notes,
                    ext_id,
                    now,
                    device_id,
                ],
            )?;
            invalidate_rollup_date(conn, &old_date)?;
            invalidate_rollup_date(conn, &anchor_date)?;

            Ok(KechimochiLogDto {
                id: sess_id,
                uid,
                media_id: work_id,
                media_uid: work_uid,
                title: work_title,
                activity_type: session_cat.as_str().to_string(),
                duration_minutes: (duration_seconds / 60.0).round() as i64,
                characters: chars,
                date: anchor_date,
                date_precision: precision.as_str().to_string(),
                notes: input.notes,
            })
        })
        .await?;
    Ok((StatusCode::OK, Json(dto)))
}

async fn delete_log(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    let sess_uid = state
        .db
        .write(DbPriority::High, move |conn| {
            let trimmed = id.trim();
            let found: Option<(i64, String, String)> = if let Ok(num_id) = trimmed.parse::<i64>() {
                conn.query_row(
                    "SELECT id, uid, anchor_date FROM sessions WHERE id = ?1",
                    params![num_id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .optional()?
            } else {
                conn.query_row(
                    "SELECT id, uid, anchor_date FROM sessions WHERE uid = ?1",
                    params![trimmed],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .optional()?
            };
            let Some((sess_id, uid, anchor_date)) = found else {
                return Err(DbError::NotFound(format!("Log {trimmed} not found")));
            };
            conn.execute("DELETE FROM sessions WHERE id = ?1", params![sess_id])?;
            invalidate_rollup_date(conn, &anchor_date)?;
            Ok(uid)
        })
        .await?;
    state.telemetry.notify_session_deleted(&sess_uid);
    Ok((StatusCode::OK, Json(Value::Null)))
}

async fn get_media_cover(
    State(state): State<AppState>,
    Path(media_id): Path<String>,
) -> Result<Response, ApiError> {
    let sha_opt = state
        .db
        .read(move |conn| {
            let work_id = resolve_work_id(conn, &media_id)?;
            let sha: Option<String> = conn.query_row(
                "SELECT cover_blob_sha256 FROM works WHERE id = ?1",
                params![work_id],
                |r| r.get(0),
            )?;
            Ok(sha)
        })
        .await?;

    let Some(sha) = sha_opt.filter(|s| !s.trim().is_empty()) else {
        return Ok((StatusCode::NOT_FOUND, "Cover not found").into_response());
    };
    let covers = state.covers.clone();
    let found = tokio::task::spawn_blocking(move || covers.read_cover(&sha))
        .await
        .map_err(|e| DbError::Validation(e.to_string()))?
        .map_err(|e| DbError::Validation(e.to_string()))?;

    match found {
        Some((bytes, mime)) => Ok((
            StatusCode::OK,
            [(header::CONTENT_TYPE, mime)],
            bytes,
        )
            .into_response()),
        None => Ok((StatusCode::NOT_FOUND, "Cover not found").into_response()),
    }
}

async fn upload_media_cover_forbidden() -> impl IntoResponse {
    (
        StatusCode::FORBIDDEN,
        Json(serde_json::json!({
            "error": "Enable Full HTTP API scope to upload covers"
        })),
    )
}

async fn upload_media_cover(
    State(state): State<AppState>,
    Path(media_id): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<impl IntoResponse, ApiError> {
    let raw = extract_cover_bytes(&headers, &body)?;
    let covers = state.covers.clone();
    let sha = tokio::task::spawn_blocking(move || covers.store_bytes(&raw))
        .await
        .map_err(|e| DbError::Validation(e.to_string()))?
        .map_err(|e| DbError::Validation(e.to_string()))?;

    let device_id = state.db.device_id().to_string();
    let sha_ret = sha.clone();
    state
        .db
        .write(DbPriority::High, move |conn| {
            let work_id = resolve_work_id(conn, &media_id)?;
            conn.execute(
                "UPDATE works SET cover_blob_sha256 = ?2, updated_at = ?3, updated_by_device_id = ?4 WHERE id = ?1",
                params![work_id, sha, chrono::Utc::now().timestamp_millis(), device_id],
            )?;
            Ok(())
        })
        .await?;

    Ok(Json(serde_json::json!({
        "path": format!("/api/v1/covers/{sha_ret}"),
        "sha256": sha_ret,
    })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kechimochi_category_inference_respects_explicit_override_and_subcategory_defaults() {
        // Explicit default_activity_type always wins over inferred subcategory default.
        assert_eq!(
            infer_category_from_content_type("Visual Novel", Some("Reading")),
            MediaCategory::Reading
        );
        assert_eq!(
            resolve_optional_category_update("Video Game", Some("Watching")),
            Some(MediaCategory::Watching)
        );

        // When default_activity_type is omitted, infer accurately from content_type.
        assert_eq!(
            infer_category_from_content_type("Video Game", None),
            MediaCategory::Playing
        );
        assert_eq!(
            infer_category_from_content_type("Visual Novel", None),
            MediaCategory::Playing
        );
        assert_eq!(
            infer_category_from_content_type("Audiobook", None),
            MediaCategory::Listening
        );
        assert_eq!(
            infer_category_from_content_type("Livestream", None),
            MediaCategory::Watching
        );

        // Unknown / unrecognized custom labels return None on update so existing category is preserved,
        // while defaulting new works to Reading.
        assert_eq!(resolve_optional_category_update("Unknown", None), None);
        assert_eq!(resolve_optional_category_update("Nova", None), None);
        assert_eq!(infer_category_from_content_type("Unknown", None), MediaCategory::Reading);
    }
}

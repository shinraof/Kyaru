use std::collections::BTreeMap;

use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, put};
use axum::{Json, Router};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::db::models::{MediaCategory, TrackingStatus, WorkStatus};
use crate::db::{DbError, DbPriority};
use crate::telemetry::rollups::{invalidate_rollup_date, rebuild_stale_rollups};
use crate::telemetry::time::{normalize_anchor_date, DatePrecision};
use crate::web_api::{ApiError, ApiScope, AppState};

#[derive(Debug, Serialize)]
struct KechimochiMediaDto {
    id: i64,
    uid: String,
    title: String,
    variant: String,
    content_type: String,
    status: String,
    tracking_status: String,
    language: String,
    description: String,
    extra_data: BTreeMap<String, String>,
    has_cover: bool,
    updated_at: i64,
}

#[derive(Debug, Deserialize)]
struct KechimochiMediaInput {
    title: String,
    #[serde(default)]
    variant: String,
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
    extra_data: Option<BTreeMap<String, String>>,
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
    duration_minutes: f64,
    characters: i64,
    date: String,
    date_precision: String,
    notes: String,
}

#[derive(Debug, Deserialize)]
struct KechimochiLogInput {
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

pub(crate) fn router(scope: ApiScope) -> Router<AppState> {
    let cover_route = if scope == ApiScope::Full {
        get(get_media_cover).post(upload_media_cover)
    } else {
        get(get_media_cover)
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

fn infer_category_from_content_type(content_type: &str) -> MediaCategory {
    MediaCategory::infer_from_subcategory(content_type)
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

fn fetch_media_dto(conn: &Connection, work_id: i64) -> Result<KechimochiMediaDto, DbError> {
    conn.query_row(
        "SELECT id, uid, title, variant, subcategory, status, tracking_status, language,
                description, extra_data, cover_blob_sha256, updated_at
         FROM works WHERE id = ?1",
        params![work_id],
        |r| {
            let extra_raw: String = r.get(9)?;
            let extra_data: BTreeMap<String, String> =
                serde_json::from_str(&extra_raw).unwrap_or_default();
            let cover: Option<String> = r.get(10)?;
            Ok(KechimochiMediaDto {
                id: r.get(0)?,
                uid: r.get(1)?,
                title: r.get(2)?,
                variant: r.get(3)?,
                content_type: r.get(4)?,
                status: r.get(5)?,
                tracking_status: r.get(6)?,
                language: r.get(7)?,
                description: r.get(8)?,
                extra_data,
                has_cover: cover.as_deref().is_some_and(|s| !s.trim().is_empty()),
                updated_at: r.get(11)?,
            })
        },
    )
    .optional()?
    .ok_or_else(|| DbError::NotFound(format!("Media {work_id} not found")))
}

async fn version() -> impl IntoResponse {
    Json(serde_json::json!({
        "version": "1.0.0",
        "apiVersion": 1,
        "app": "kyaru",
    }))
}

async fn list_media(State(state): State<AppState>) -> Result<impl IntoResponse, ApiError> {
    let items = state
        .db
        .read(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, uid, title, variant, subcategory, status, tracking_status, language,
                        description, extra_data, cover_blob_sha256, updated_at
                 FROM works ORDER BY updated_at DESC, id DESC",
            )?;
            let rows = stmt.query_map([], |r| {
                let extra_raw: String = r.get(9)?;
                let extra_data: BTreeMap<String, String> =
                    serde_json::from_str(&extra_raw).unwrap_or_default();
                let cover: Option<String> = r.get(10)?;
                Ok(KechimochiMediaDto {
                    id: r.get(0)?,
                    uid: r.get(1)?,
                    title: r.get(2)?,
                    variant: r.get(3)?,
                    content_type: r.get(4)?,
                    status: r.get(5)?,
                    tracking_status: r.get(6)?,
                    language: r.get(7)?,
                    description: r.get(8)?,
                    extra_data,
                    has_cover: cover.as_deref().is_some_and(|s| !s.trim().is_empty()),
                    updated_at: r.get(11)?,
                })
            })?;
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

async fn upsert_media(
    State(state): State<AppState>,
    Json(input): Json<KechimochiMediaInput>,
) -> Result<impl IntoResponse, ApiError> {
    let device_id = state.db.device_id().to_string();
    let dto = state
        .db
        .write(DbPriority::High, move |conn| {
            let title = input.title.trim();
            if title.is_empty() {
                return Err(DbError::Validation("Media title cannot be empty".into()));
            }
            let variant = input.variant.trim();
            let existing: Option<(i64, String)> = conn
                .query_row(
                    "SELECT id, extra_data FROM works WHERE title = ?1 AND variant = ?2",
                    params![title, variant],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;

            let now = chrono::Utc::now().timestamp_millis();
            if let Some((work_id, existing_extra_json)) = existing {
                let mut merged_extra: BTreeMap<String, String> =
                    serde_json::from_str(&existing_extra_json).unwrap_or_default();
                let extra_json = if let Some(incoming) = input.extra_data {
                    crate::db::library::merge_extra_data_case_insensitive(
                        &mut merged_extra,
                        incoming,
                    )?
                } else {
                    crate::db::library::normalize_and_serialize_extra_data(&merged_extra)?
                };
                let trimmed_ct = input.content_type.trim();
                let new_cat =
                    if !trimmed_ct.is_empty() && !trimmed_ct.eq_ignore_ascii_case("Unknown") {
                        Some(infer_category_from_content_type(trimmed_ct).as_str())
                    } else {
                        None
                    };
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
                        input.status.as_deref().and_then(|s| WorkStatus::from_db(s).ok()).map(|s| s.as_str()),
                        input.tracking_status.as_deref().and_then(|s| TrackingStatus::from_db(s).ok()).map(|s| s.as_str()),
                        input.language.as_deref().unwrap_or("").trim(),
                        input.description,
                        extra_json,
                        now,
                        device_id,
                    ],
                )?;
                return fetch_media_dto(conn, work_id);
            }

            let category = infer_category_from_content_type(&input.content_type);
            let status = input
                .status
                .as_deref()
                .and_then(|s| WorkStatus::from_db(s).ok())
                .unwrap_or(WorkStatus::Active);
            let tracking = input
                .tracking_status
                .as_deref()
                .and_then(|s| TrackingStatus::from_db(s).ok())
                .unwrap_or(TrackingStatus::Ongoing);
            let lang = input
                .language
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("Japanese");
            let extra_map = input.extra_data.unwrap_or_default();
            let extra_json = crate::db::library::normalize_and_serialize_extra_data(&extra_map)?;
            let uid = Uuid::new_v4().to_string();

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
                    input.content_type.trim(),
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
            let work_id = conn.last_insert_rowid();
            fetch_media_dto(conn, work_id)
        })
        .await?;
    Ok((StatusCode::CREATED, Json(dto)))
}

async fn update_media(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(input): Json<KechimochiMediaInput>,
) -> Result<impl IntoResponse, ApiError> {
    let device_id = state.db.device_id().to_string();
    let dto = state
        .db
        .write(DbPriority::High, move |conn| {
            let work_id = resolve_work_id(conn, &id)?;
            let existing_extra_json: String = conn.query_row(
                "SELECT extra_data FROM works WHERE id = ?1",
                params![work_id],
                |r| r.get(0),
            )?;
            let merged_extra: BTreeMap<String, String> =
                serde_json::from_str(&existing_extra_json).unwrap_or_default();
            let preserved_gsm = merged_extra.get("gsm_sync").cloned();

            let extra_json = if let Some(incoming) = input.extra_data {
                let mut next = BTreeMap::new();
                crate::db::library::merge_extra_data_case_insensitive(&mut next, incoming)?;
                if !next.keys().any(|k| k.eq_ignore_ascii_case("gsm_sync")) {
                    if let Some(gsm) = preserved_gsm {
                        next.insert("gsm_sync".to_string(), gsm);
                    }
                }
                crate::db::library::normalize_and_serialize_extra_data(&next)?
            } else {
                crate::db::library::normalize_and_serialize_extra_data(&merged_extra)?
            };
            let now = chrono::Utc::now().timestamp_millis();
            let title = input.title.trim();
            let trimmed_ct = input.content_type.trim();
            let new_cat =
                if !trimmed_ct.is_empty() && !trimmed_ct.eq_ignore_ascii_case("Unknown") {
                    Some(infer_category_from_content_type(trimmed_ct).as_str())
                } else {
                    None
                };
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
                        input.status.as_deref().and_then(|s| WorkStatus::from_db(s).ok()).map(|s| s.as_str()),
                        input.tracking_status.as_deref().and_then(|s| TrackingStatus::from_db(s).ok()).map(|s| s.as_str()),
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
    Ok(Json(dto))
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
    Ok(StatusCode::NO_CONTENT)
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
                 ORDER BY s.effective_end DESC, s.id DESC
                 LIMIT 1000",
            )?;
            let rows = stmt.query_map([], |r| {
                Ok(KechimochiLogDto {
                    id: r.get(0)?,
                    uid: r.get(1)?,
                    media_id: r.get(2)?,
                    media_uid: r.get(3)?,
                    title: r.get(4)?,
                    activity_type: r.get(5)?,
                    duration_minutes: r.get(6)?,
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
    let dto = state
        .db
        .write(DbPriority::High, move |conn| {
            let (work_id, work_uid, work_title, cat_str): (i64, String, String, String) =
                if let Some(m_id) = input.media_id {
                    conn.query_row(
                        "SELECT id, uid, title, category FROM works WHERE id = ?1",
                        params![m_id],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                    )
                    .optional()?
                    .ok_or_else(|| DbError::NotFound(format!("Media {m_id} not found")))?
                } else if let Some(ref m_uid) = input.media_uid {
                    conn.query_row(
                        "SELECT id, uid, title, category FROM works WHERE uid = ?1",
                        params![m_uid.trim()],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                    )
                    .optional()?
                    .ok_or_else(|| DbError::NotFound(format!("Media {m_uid} not found")))?
                } else if let Some(ref t) = input.title {
                    let var = input.variant.as_deref().unwrap_or("").trim();
                    conn.query_row(
                        "SELECT id, uid, title, category FROM works WHERE title = ?1 AND variant = ?2",
                        params![t.trim(), var],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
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

            let existing_sync: Option<(i64, String, String)> = if !ext_id.is_empty() {
                conn.query_row(
                    "SELECT id, uid, anchor_date FROM sessions
                     WHERE source = 'http:kechimochi' AND source_external_id = ?1
                     LIMIT 1",
                    params![ext_id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .optional()?
            } else {
                None
            };

            let (id, uid) = if let Some((existing_id, existing_uid, old_date)) = existing_sync {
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
                (existing_id, existing_uid)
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
                (conn.last_insert_rowid(), new_uid)
            };

            Ok(KechimochiLogDto {
                id,
                uid,
                media_id: work_id,
                media_uid: work_uid,
                title: work_title,
                activity_type: session_cat.as_str().to_string(),
                duration_minutes: duration_seconds / 60.0,
                characters: chars,
                date: anchor_date,
                date_precision: precision.as_str().to_string(),
                notes: input.notes,
            })
        })
        .await?;

    let db_bg = state.db.clone();
    tokio::spawn(async move {
        let _ = rebuild_stale_rollups(&db_bg).await;
    });

    Ok((StatusCode::CREATED, Json(dto)))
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
            let sess_row: Option<(i64, String, i64, String, String, String)> =
                if let Ok(num_id) = trimmed.parse::<i64>() {
                    conn.query_row(
                        "SELECT s.id, s.uid, s.work_id, s.work_uid, w.title, s.anchor_date
                         FROM sessions s JOIN works w ON w.id = s.work_id WHERE s.id = ?1",
                        params![num_id],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)),
                    )
                    .optional()?
                } else {
                    conn.query_row(
                        "SELECT s.id, s.uid, s.work_id, s.work_uid, w.title, s.anchor_date
                         FROM sessions s JOIN works w ON w.id = s.work_id WHERE s.uid = ?1",
                        params![trimmed],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)),
                    )
                    .optional()?
                };

            let Some((sess_id, uid, work_id, work_uid, work_title, old_date)) = sess_row else {
                return Err(DbError::NotFound(format!("Log {trimmed} not found")));
            };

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
                .unwrap_or(MediaCategory::Reading);
            let duration_seconds = if input.duration_minutes.is_finite() && input.duration_minutes > 0.0 {
                input.duration_minutes * 60.0
            } else {
                0.0
            };
            let chars = input.characters.max(0);
            let ext_id = extract_gsm_sync_marker(&input.notes);
            let now = chrono::Utc::now().timestamp_millis();

            conn.execute(
                "UPDATE sessions SET
                    category = ?2,
                    anchor_date = ?3,
                    date_precision = ?4,
                    active_reading_seconds = ?5,
                    raw_seconds = ?5,
                    characters_read = ?6,
                    notes = ?7,
                    source_external_id = CASE WHEN ?8 != '' THEN ?8 ELSE source_external_id END,
                    updated_at = ?9,
                    updated_by_device_id = ?10
                 WHERE id = ?1",
                params![
                    sess_id,
                    session_cat.as_str(),
                    anchor_date,
                    precision.as_str(),
                    duration_seconds,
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
                duration_minutes: duration_seconds / 60.0,
                characters: chars,
                date: anchor_date,
                date_precision: precision.as_str().to_string(),
                notes: input.notes,
            })
        })
        .await?;
    Ok(Json(dto))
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
    Ok(StatusCode::NO_CONTENT)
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

async fn upload_media_cover(
    State(state): State<AppState>,
    Path(media_id): Path<String>,
    body: Bytes,
) -> Result<impl IntoResponse, ApiError> {
    let covers = state.covers.clone();
    let raw = body.to_vec();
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

    Ok(Json(serde_json::json!({ "sha256": sha_ret })))
}

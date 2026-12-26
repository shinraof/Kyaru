use std::collections::{BTreeMap, HashMap, HashSet};

use rusqlite::ffi::{
    SQLITE_CONSTRAINT_CHECK, SQLITE_CONSTRAINT_FOREIGNKEY, SQLITE_CONSTRAINT_NOTNULL,
    SQLITE_CONSTRAINT_PRIMARYKEY, SQLITE_CONSTRAINT_UNIQUE,
};
use rusqlite::{params, Connection, ErrorCode, OptionalExtension, Row};
use uuid::Uuid;

use super::error::DbError;
use super::models::{
    ApplyMetadataImportInput, CreateTagInput, CreateWorkInput, LibrarySnapshot,
    LibrarySnapshotRequest, LibraryUiPreferences, MediaCategory, MergeWorksInput, MergeWorksResult,
    Tag, TagNamespace, TrackingStatus, Unit, UnitKind, UpdateWorkInput, UpsertUnitInput, Work,
    WorkDetail, WorkStatus, WorkSummary,
};

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

fn map_sqlite_err(err: rusqlite::Error, unique_context: &str) -> DbError {
    if let rusqlite::Error::SqliteFailure(sqlite_err, detail) = &err {
        if sqlite_err.code == ErrorCode::ConstraintViolation {
            return match sqlite_err.extended_code {
                SQLITE_CONSTRAINT_UNIQUE | SQLITE_CONSTRAINT_PRIMARYKEY => {
                    DbError::DuplicateIdentity(unique_context.to_string())
                }
                SQLITE_CONSTRAINT_FOREIGNKEY
                | SQLITE_CONSTRAINT_CHECK
                | SQLITE_CONSTRAINT_NOTNULL => DbError::Validation(
                    detail
                        .as_deref()
                        .unwrap_or("Constraint validation failed")
                        .to_string(),
                ),
                _ => DbError::Sqlite(err),
            };
        }
    }
    DbError::Sqlite(err)
}

pub(crate) fn normalize_and_serialize_extra_data(
    map: &BTreeMap<String, String>,
) -> Result<String, DbError> {
    let mut normalized = BTreeMap::new();
    let mut seen_lower = HashSet::with_capacity(map.len());

    for (raw_key, val) in map {
        let key = raw_key.trim();
        if key.is_empty() {
            return Err(DbError::Validation(
                "extra_data keys cannot be empty".to_string(),
            ));
        }
        let lower = key.to_lowercase();
        if !seen_lower.insert(lower) {
            return Err(DbError::Validation(format!(
                "Duplicate case-insensitive extra_data key '{key}'"
            )));
        }
        normalized.insert(key.to_string(), val.clone());
    }

    serde_json::to_string(&normalized)
        .map_err(|e| DbError::Validation(format!("Failed to serialize extra_data: {e}")))
}

pub(crate) fn merge_extra_data_case_insensitive(
    existing: &mut BTreeMap<String, String>,
    incoming: BTreeMap<String, String>,
) -> Result<String, DbError> {
    for (raw_key, val) in incoming {
        let key = raw_key.trim();
        if key.is_empty() {
            continue;
        }
        let lower = key.to_lowercase();
        existing.retain(|k, _| k.to_lowercase() != lower);
        existing.insert(key.to_string(), val);
    }
    normalize_and_serialize_extra_data(existing)
}

pub(crate) const GSM_SYNC_KEY: &str = "gsm_sync";
pub(crate) const GSM_SYNC_ALIASES_KEY: &str = "gsm_sync_aliases";

pub(crate) fn gsm_sync_values_equal(a: &str, b: &str) -> bool {
    let a = a.trim();
    let b = b.trim();
    if a == b {
        return true;
    }
    match (
        serde_json::from_str::<serde_json::Value>(a),
        serde_json::from_str::<serde_json::Value>(b),
    ) {
        (Ok(va), Ok(vb)) => va == vb,
        _ => false,
    }
}

pub(crate) fn parse_gsm_sync_aliases(raw: &str) -> Vec<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    let Ok(serde_json::Value::Array(items)) = serde_json::from_str::<serde_json::Value>(trimmed)
    else {
        return Vec::new();
    };
    let mut out: Vec<String> = Vec::new();
    for item in items {
        let candidate = match item {
            serde_json::Value::String(s) => s.trim().to_string(),
            serde_json::Value::Null => continue,
            other => other.to_string(),
        };
        if candidate.is_empty() {
            continue;
        }
        if !out
            .iter()
            .any(|existing| gsm_sync_values_equal(existing, &candidate))
        {
            out.push(candidate);
        }
    }
    out
}

pub(crate) fn serialize_gsm_sync_aliases(aliases: &[String]) -> Option<String> {
    let mut deduped: Vec<&str> = Vec::new();
    for raw in aliases {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        if !deduped
            .iter()
            .any(|existing| gsm_sync_values_equal(existing, trimmed))
        {
            deduped.push(trimmed);
        }
    }
    if deduped.is_empty() {
        None
    } else {
        serde_json::to_string(&deduped).ok()
    }
}

pub(crate) fn extract_gsm_sync_primary(map: &BTreeMap<String, String>) -> Option<String> {
    map.iter()
        .find(|(k, _)| k.trim().eq_ignore_ascii_case(GSM_SYNC_KEY))
        .map(|(_, v)| v.trim())
        .filter(|v| !v.is_empty())
        .map(str::to_string)
}

pub(crate) fn extract_gsm_sync_aliases(map: &BTreeMap<String, String>) -> Vec<String> {
    map.iter()
        .find(|(k, _)| k.trim().eq_ignore_ascii_case(GSM_SYNC_ALIASES_KEY))
        .map(|(_, v)| parse_gsm_sync_aliases(v))
        .unwrap_or_default()
}

pub(crate) fn extra_data_matches_gsm_sync(map: &BTreeMap<String, String>, needle: &str) -> bool {
    let needle = needle.trim();
    if needle.is_empty() {
        return false;
    }
    if let Some(primary) = extract_gsm_sync_primary(map) {
        if gsm_sync_values_equal(&primary, needle) {
            return true;
        }
    }
    extract_gsm_sync_aliases(map)
        .iter()
        .any(|alias| gsm_sync_values_equal(alias, needle))
}

/// Merge GSM sync identities from `target` (preferred primary) and `source`
/// (secondary) into `dest`, preserving target's primary `gsm_sync` (or adopting
/// source's if target has none) and deduplicating all remaining identities into
/// compact JSON under `gsm_sync_aliases` (removing any empty alias key).
pub(crate) fn merge_gsm_sync_identities_into(
    dest: &mut BTreeMap<String, String>,
    target: &BTreeMap<String, String>,
    source: &BTreeMap<String, String>,
) {
    let target_primary = extract_gsm_sync_primary(target);
    let source_primary = extract_gsm_sync_primary(source);
    let target_aliases = extract_gsm_sync_aliases(target);
    let source_aliases = extract_gsm_sync_aliases(source);

    let surviving_primary = target_primary.or_else(|| source_primary.clone());

    let mut secondary: Vec<String> = Vec::new();
    for candidate in target_aliases
        .into_iter()
        .chain(source_primary)
        .chain(source_aliases)
    {
        let trimmed = candidate.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(ref primary) = surviving_primary {
            if gsm_sync_values_equal(primary, trimmed) {
                continue;
            }
        }
        if !secondary
            .iter()
            .any(|existing| gsm_sync_values_equal(existing, trimmed))
        {
            secondary.push(trimmed.to_string());
        }
    }

    dest.retain(|k, _| {
        let trimmed = k.trim();
        !trimmed.eq_ignore_ascii_case(GSM_SYNC_KEY)
            && !trimmed.eq_ignore_ascii_case(GSM_SYNC_ALIASES_KEY)
    });

    if let Some(primary) = surviving_primary {
        dest.insert(GSM_SYNC_KEY.to_string(), primary);
    }
    if let Some(aliases_json) = serialize_gsm_sync_aliases(&secondary) {
        dest.insert(GSM_SYNC_ALIASES_KEY.to_string(), aliases_json);
    }
}

fn resolve_tag_ids(conn: &Connection, tag_uids: &[String]) -> Result<Vec<i64>, DbError> {
    let mut ids = Vec::with_capacity(tag_uids.len());
    let mut seen = HashSet::with_capacity(tag_uids.len());
    let mut stmt = conn.prepare_cached("SELECT id FROM tags WHERE uid = ?1")?;

    for raw_uid in tag_uids {
        let uid = raw_uid.trim();
        if uid.is_empty() || !seen.insert(uid.to_string()) {
            continue;
        }
        let tag_id: i64 = stmt
            .query_row(params![uid], |r| r.get(0))
            .optional()?
            .ok_or_else(|| DbError::Validation(format!("Unknown tag uid '{uid}'")))?;
        ids.push(tag_id);
    }
    Ok(ids)
}

fn replace_work_tags_tx(
    conn: &Connection,
    work_id: i64,
    tag_ids: &[i64],
    now: i64,
) -> Result<(), DbError> {
    conn.execute("DELETE FROM work_tags WHERE work_id = ?1", params![work_id])?;
    let mut ins = conn.prepare_cached(
        "INSERT OR IGNORE INTO work_tags (work_id, tag_id, updated_at) VALUES (?1, ?2, ?3)",
    )?;
    for tag_id in tag_ids {
        ins.execute(params![work_id, tag_id, now])?;
    }
    Ok(())
}

struct ParsedWorkFields {
    category: MediaCategory,
    status: WorkStatus,
    tracking_status: TrackingStatus,
    extra_data: BTreeMap<String, String>,
}

fn parse_work_enums(row: &Row<'_>) -> rusqlite::Result<ParsedWorkFields> {
    let category_s: String = row.get("category")?;
    let status_s: String = row.get("status")?;
    let tracking_s: String = row.get("tracking_status")?;
    let extra_raw: String = row.get("extra_data")?;

    let category = MediaCategory::from_db(&category_s).map_err(|msg| {
        rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, msg.into())
    })?;
    let status = WorkStatus::from_db(&status_s).map_err(|msg| {
        rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, msg.into())
    })?;
    let tracking_status = TrackingStatus::from_db(&tracking_s).map_err(|msg| {
        rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, msg.into())
    })?;
    let extra_data: BTreeMap<String, String> = serde_json::from_str(&extra_raw).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, Box::new(e))
    })?;

    Ok(ParsedWorkFields {
        category,
        status,
        tracking_status,
        extra_data,
    })
}

fn work_from_row(row: &Row<'_>) -> rusqlite::Result<Work> {
    let parsed = parse_work_enums(row)?;

    Ok(Work {
        id: row.get("id")?,
        uid: row.get("uid")?,
        title: row.get("title")?,
        variant: row.get("variant")?,
        category: parsed.category,
        subcategory: row.get("subcategory")?,
        status: parsed.status,
        tracking_status: parsed.tracking_status,
        language: row.get("language")?,
        description: row.get("description")?,
        cover_blob_sha256: row.get("cover_blob_sha256")?,
        character_count_target: row.get("character_count_target")?,
        unit_count_target: row.get("unit_count_target")?,
        extra_data: parsed.extra_data,
        created_at: row.get("created_at")?,
        updated_at: row.get("updated_at")?,
        updated_by_device_id: row.get("updated_by_device_id")?,
    })
}

pub(crate) fn unit_from_row(row: &Row<'_>) -> rusqlite::Result<Unit> {
    let kind_s: String = row.get("unit_kind")?;
    let tracking_s: String = row.get("tracking_status")?;
    let unit_kind = UnitKind::from_db(&kind_s).map_err(|msg| {
        rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, msg.into())
    })?;
    let tracking_status = TrackingStatus::from_db(&tracking_s).map_err(|msg| {
        rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, msg.into())
    })?;

    Ok(Unit {
        id: row.get("id")?,
        uid: row.get("uid")?,
        work_id: row.get("work_id")?,
        work_uid: row.get("work_uid")?,
        unit_kind,
        sort_index: row.get("sort_index")?,
        number_label: row.get("number_label")?,
        title: row.get("title")?,
        character_count: row.get("character_count")?,
        page_count: row.get("page_count")?,
        duration_seconds: row.get("duration_seconds")?,
        cover_blob_sha256: row.get("cover_blob_sha256")?,
        tracking_status,
        media_asset_uri: row.get("media_asset_uri")?,
        media_asset_sha256: row.get("media_asset_sha256")?,
        reader_progress_json: row.get("reader_progress_json")?,
        created_at: row.get("created_at")?,
        updated_at: row.get("updated_at")?,
        updated_by_device_id: row.get("updated_by_device_id")?,
    })
}

fn tag_from_row(row: &Row<'_>) -> rusqlite::Result<Tag> {
    let ns_s: String = row.get("namespace")?;
    let namespace = TagNamespace::from_db(&ns_s).map_err(|msg| {
        rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, msg.into())
    })?;
    Ok(Tag {
        id: row.get("id")?,
        uid: row.get("uid")?,
        namespace,
        name: row.get("name")?,
        color: row.get("color")?,
        updated_at: row.get("updated_at")?,
        updated_by_device_id: row.get("updated_by_device_id")?,
    })
}

pub fn list_tags(conn: &Connection) -> Result<Vec<Tag>, DbError> {
    let mut stmt = conn.prepare_cached(
        "SELECT id, uid, namespace, name, color, updated_at, updated_by_device_id
         FROM tags
         ORDER BY namespace ASC, name COLLATE NOCASE ASC",
    )?;
    let rows = stmt.query_map([], tag_from_row)?;
    let mut tags = Vec::new();
    for row in rows {
        tags.push(row?);
    }
    Ok(tags)
}

pub fn get_library_snapshot(
    conn: &Connection,
    req: &LibrarySnapshotRequest,
) -> Result<LibrarySnapshot, DbError> {
    let include_archived = req.include_archived.unwrap_or(true);
    let tags = list_tags(conn)?;

    let mut tag_map: HashMap<i64, Vec<String>> = HashMap::new();
    {
        let mut wt_stmt = conn.prepare_cached(
            "SELECT wt.work_id, t.uid
             FROM work_tags wt
             INNER JOIN tags t ON t.id = wt.tag_id
             ORDER BY t.namespace ASC, t.name COLLATE NOCASE ASC",
        )?;
        let wt_rows = wt_stmt.query_map([], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
        })?;
        for pair in wt_rows {
            let (work_id, tag_uid) = pair?;
            tag_map.entry(work_id).or_default().push(tag_uid);
        }
    }

    // Omit `w.description` so collection snapshots stay lightweight even with multi-KB synopses.
    let sql = "SELECT
            w.id, w.uid, w.title, w.variant, w.category, w.subcategory,
            w.status, w.tracking_status, w.language,
            w.cover_blob_sha256, w.character_count_target, w.unit_count_target,
            w.extra_data, w.created_at, w.updated_at, w.updated_by_device_id,
            COALESCE(u.unit_count, 0) AS unit_count,
            COALESCE(u.completed_unit_count, 0) AS completed_unit_count,
            COALESCE(u.total_unit_chars, 0) AS total_unit_chars,
            s.first_activity_date AS first_activity_date,
            s.last_activity_date AS last_activity_date,
            COALESCE(s.logged_seconds, 0.0) AS logged_seconds,
            COALESCE(s.logged_characters, 0) AS logged_characters,
            COALESCE(s.session_count, 0) AS session_count
         FROM works w
         LEFT JOIN (
             SELECT work_id,
                    COUNT(*) AS unit_count,
                    SUM(CASE WHEN tracking_status = 'Complete' THEN 1 ELSE 0 END) AS completed_unit_count,
                    SUM(character_count) AS total_unit_chars
             FROM units
             GROUP BY work_id
         ) u ON u.work_id = w.id
         LEFT JOIN (
             SELECT work_id,
                    MIN(anchor_date) AS first_activity_date,
                    MAX(effective_end) AS last_activity_date,
                    COALESCE(SUM(active_reading_seconds + lookup_seconds), 0.0) AS logged_seconds,
                    COALESCE(SUM(characters_read), 0) AS logged_characters,
                    COUNT(*) AS session_count
             FROM sessions
             GROUP BY work_id
         ) s ON s.work_id = w.id
         WHERE (?1 = 1 OR w.status != 'Archived')
         ORDER BY w.updated_at DESC, w.id DESC";

    let mut stmt = conn.prepare_cached(sql)?;
    let work_rows = stmt.query_map(params![i32::from(include_archived)], |row| {
        let parsed = parse_work_enums(row)?;
        let id: i64 = row.get("id")?;
        Ok((
            id,
            WorkSummary {
                uid: row.get("uid")?,
                title: row.get("title")?,
                variant: row.get("variant")?,
                category: parsed.category,
                subcategory: row.get("subcategory")?,
                status: parsed.status,
                tracking_status: parsed.tracking_status,
                language: row.get("language")?,
                cover_blob_sha256: row.get("cover_blob_sha256")?,
                character_count_target: row.get("character_count_target")?,
                unit_count_target: row.get("unit_count_target")?,
                extra_data: parsed.extra_data,
                created_at: row.get("created_at")?,
                updated_at: row.get("updated_at")?,
                updated_by_device_id: row.get("updated_by_device_id")?,
                tag_uids: Vec::new(),
                unit_count: row.get("unit_count")?,
                completed_unit_count: row.get("completed_unit_count")?,
                total_unit_chars: row.get("total_unit_chars")?,
                first_activity_date: row.get("first_activity_date")?,
                last_activity_date: row.get("last_activity_date")?,
                logged_seconds: row.get("logged_seconds")?,
                logged_characters: row.get("logged_characters")?,
                session_count: row.get("session_count")?,
            },
        ))
    })?;

    let mut works = Vec::new();
    for item in work_rows {
        let (work_id, mut summary) = item?;
        summary.tag_uids = tag_map.remove(&work_id).unwrap_or_default();
        works.push(summary);
    }

    Ok(LibrarySnapshot { works, tags })
}

const KEY_LIBRARY_UI_PREFS: &str = "library_ui_prefs";

pub fn load_library_ui_prefs(conn: &Connection) -> Result<LibraryUiPreferences, DbError> {
    let raw: Option<String> = conn
        .query_row(
            "SELECT value FROM settings WHERE key = ?1",
            params![KEY_LIBRARY_UI_PREFS],
            |r| r.get(0),
        )
        .optional()?;
    let Some(json_str) = raw else {
        return Ok(LibraryUiPreferences::default());
    };
    let parsed = serde_json::from_str::<LibraryUiPreferences>(&json_str).unwrap_or_default();
    Ok(parsed.normalized())
}

pub fn save_library_ui_prefs(
    conn: &Connection,
    device_id: &str,
    prefs: &LibraryUiPreferences,
) -> Result<LibraryUiPreferences, DbError> {
    let normalized = prefs.normalized();
    let serialized = serde_json::to_string(&normalized)
        .map_err(|e| DbError::Validation(format!("Failed to serialize library prefs: {e}")))?;
    let now = now_ms();
    conn.execute(
        "INSERT OR REPLACE INTO settings (key, value, updated_at, updated_by_device_id)
         VALUES (?1, ?2, ?3, ?4)",
        params![KEY_LIBRARY_UI_PREFS, serialized, now, device_id],
    )?;
    Ok(normalized)
}

pub const KEY_PORTABLE_UI_PREFS: &str = "ui_portable_prefs_v1";

pub fn load_portable_ui_prefs(
    conn: &Connection,
) -> Result<BTreeMap<String, serde_json::Value>, DbError> {
    let raw: Option<String> = conn
        .query_row(
            "SELECT value FROM settings WHERE key = ?1",
            params![KEY_PORTABLE_UI_PREFS],
            |r| r.get(0),
        )
        .optional()?;
    let Some(json_str) = raw else {
        return Ok(BTreeMap::new());
    };
    Ok(
        serde_json::from_str::<BTreeMap<String, serde_json::Value>>(&json_str)
            .unwrap_or_default(),
    )
}

pub fn save_portable_ui_prefs(
    conn: &Connection,
    device_id: &str,
    prefs: &BTreeMap<String, serde_json::Value>,
) -> Result<BTreeMap<String, serde_json::Value>, DbError> {
    let mut merged = load_portable_ui_prefs(conn)?;
    for (key, value) in prefs {
        let trimmed = key.trim();
        if !trimmed.is_empty() {
            merged.insert(trimmed.to_string(), value.clone());
        }
    }
    let serialized = serde_json::to_string(&merged)
        .map_err(|e| DbError::Validation(format!("Failed to serialize portable UI prefs: {e}")))?;
    let now = now_ms();
    conn.execute(
        "INSERT OR REPLACE INTO settings (key, value, updated_at, updated_by_device_id)
         VALUES (?1, ?2, ?3, ?4)",
        params![KEY_PORTABLE_UI_PREFS, serialized, now, device_id],
    )?;
    Ok(merged)
}

pub fn get_work_detail(conn: &Connection, work_uid: &str) -> Result<WorkDetail, DbError> {
    let mut work_stmt = conn.prepare_cached("SELECT * FROM works WHERE uid = ?1")?;
    let work = work_stmt
        .query_row(params![work_uid], work_from_row)
        .optional()?
        .ok_or_else(|| DbError::NotFound(format!("Work {work_uid} not found")))?;

    let mut tag_stmt = conn.prepare_cached(
        "SELECT t.id, t.uid, t.namespace, t.name, t.color, t.updated_at, t.updated_by_device_id
         FROM tags t
         INNER JOIN work_tags wt ON wt.tag_id = t.id
         WHERE wt.work_id = ?1
         ORDER BY t.namespace ASC, t.name COLLATE NOCASE ASC",
    )?;
    let tags = tag_stmt
        .query_map(params![work.id], tag_from_row)?
        .collect::<Result<Vec<_>, _>>()?;

    let mut unit_stmt = conn.prepare_cached(
        "SELECT * FROM units WHERE work_id = ?1 ORDER BY sort_index ASC, id ASC",
    )?;
    let units = unit_stmt
        .query_map(params![work.id], unit_from_row)?
        .collect::<Result<Vec<_>, _>>()?;

    Ok(WorkDetail { work, tags, units })
}

pub fn create_work(
    conn: &mut Connection,
    device_id: &str,
    input: CreateWorkInput,
) -> Result<WorkDetail, DbError> {
    let title = input.title.trim().to_string();
    if title.is_empty() {
        return Err(DbError::Validation("Work title cannot be empty".to_string()));
    }
    let variant = input.variant.trim().to_string();
    if input.character_count_target < 0 || input.unit_count_target < 0 {
        return Err(DbError::Validation(
            "Target counts cannot be negative".to_string(),
        ));
    }

    let uid = Uuid::new_v4().to_string();
    let now = now_ms();
    let extra_json = normalize_and_serialize_extra_data(&input.extra_data)?;

    let tx = conn.transaction()?;
    let tag_ids = resolve_tag_ids(&tx, &input.tag_uids)?;

    tx.execute(
        "INSERT INTO works (
            uid, title, variant, category, subcategory,
            status, tracking_status, language, description, cover_blob_sha256,
            character_count_target, unit_count_target, extra_data,
            created_at, updated_at, updated_by_device_id
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)",
        params![
            uid,
            title,
            variant,
            input.category.as_str(),
            input.subcategory.trim(),
            input.status.as_str(),
            input.tracking_status.as_str(),
            input.language.trim(),
            input.description,
            input.cover_blob_sha256,
            input.character_count_target,
            input.unit_count_target,
            extra_json,
            now,
            now,
            device_id,
        ],
    )
    .map_err(|e| {
        map_sqlite_err(
            e,
            &format!("Work with title '{title}' and variant '{variant}' already exists"),
        )
    })?;

    let work_id = tx.last_insert_rowid();
    if !tag_ids.is_empty() {
        replace_work_tags_tx(&tx, work_id, &tag_ids, now)?;
    }
    let detail = get_work_detail(&tx, &uid)?;
    tx.commit()?;
    Ok(detail)
}

pub fn update_work(
    conn: &mut Connection,
    device_id: &str,
    input: UpdateWorkInput,
) -> Result<WorkDetail, DbError> {
    let title = input.title.trim().to_string();
    if title.is_empty() {
        return Err(DbError::Validation("Work title cannot be empty".to_string()));
    }
    let variant = input.variant.trim().to_string();
    if input.character_count_target < 0 || input.unit_count_target < 0 {
        return Err(DbError::Validation(
            "Target counts cannot be negative".to_string(),
        ));
    }

    let now = now_ms();
    let extra_json = normalize_and_serialize_extra_data(&input.extra_data)?;

    let tx = conn.transaction()?;
    let (work_id, current_updated_at): (i64, i64) = tx
        .query_row(
            "SELECT id, updated_at FROM works WHERE uid = ?1",
            params![input.uid],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?
        .ok_or_else(|| DbError::NotFound(format!("Work {} not found", input.uid)))?;

    if let Some(expected) = input.expected_updated_at {
        if current_updated_at != expected {
            return Err(DbError::Conflict(format!(
                "Work '{}' was modified concurrently; reload before saving",
                input.uid
            )));
        }
    }

    let resolved_tags = match &input.tag_uids {
        Some(uids) => Some(resolve_tag_ids(&tx, uids)?),
        None => None,
    };

    tx.execute(
        "UPDATE works SET
            title = ?2,
            variant = ?3,
            category = ?4,
            subcategory = ?5,
            status = ?6,
            tracking_status = ?7,
            language = ?8,
            description = ?9,
            cover_blob_sha256 = ?10,
            character_count_target = ?11,
            unit_count_target = ?12,
            extra_data = ?13,
            updated_at = ?14,
            updated_by_device_id = ?15
         WHERE id = ?1",
        params![
            work_id,
            title,
            variant,
            input.category.as_str(),
            input.subcategory.trim(),
            input.status.as_str(),
            input.tracking_status.as_str(),
            input.language.trim(),
            input.description,
            input.cover_blob_sha256,
            input.character_count_target,
            input.unit_count_target,
            extra_json,
            now,
            device_id,
        ],
    )
    .map_err(|e| {
        map_sqlite_err(
            e,
            &format!("Work with title '{title}' and variant '{variant}' already exists"),
        )
    })?;

    if let Some(tag_ids) = resolved_tags {
        replace_work_tags_tx(&tx, work_id, &tag_ids, now)?;
    }

    invalidate_work_rollup_dates(&tx, work_id)?;
    let detail = get_work_detail(&tx, &input.uid)?;
    tx.commit()?;
    Ok(detail)
}

pub fn delete_work(conn: &mut Connection, work_uid: &str) -> Result<(), DbError> {
    let tx = conn.transaction()?;
    let work_id: i64 = tx
        .query_row(
            "SELECT id FROM works WHERE uid = ?1",
            params![work_uid],
            |r| r.get(0),
        )
        .optional()?
        .ok_or_else(|| DbError::NotFound(format!("Work {work_uid} not found")))?;
    invalidate_work_rollup_dates(&tx, work_id)?;
    tx.execute("DELETE FROM works WHERE id = ?1", params![work_id])?;
    tx.commit()?;
    Ok(())
}

fn has_meaningful_reader_progress(p: &crate::media_assets::UnitReaderProgress) -> bool {
    p.updated_at > 0
        || p.percent_complete > 0.0
        || p.last_opened_at.is_some()
        || p.epub.is_some()
        || p.manga.is_some()
        || p.playback.is_some()
        || !p.extra.is_empty()
}

fn pick_richer_reader_progress_json(target_raw: &str, source_raw: &str) -> String {
    let tgt_trim = target_raw.trim();
    let src_trim = source_raw.trim();
    let tgt_empty = tgt_trim.is_empty() || tgt_trim == "{}";
    let src_empty = src_trim.is_empty() || src_trim == "{}";

    if src_empty {
        return if tgt_empty {
            "{}".to_string()
        } else {
            target_raw.to_string()
        };
    }
    if tgt_empty {
        return source_raw.to_string();
    }

    let tgt = crate::media_assets::parse_unit_progress(tgt_trim);
    let src = crate::media_assets::parse_unit_progress(src_trim);

    let tgt_has = has_meaningful_reader_progress(&tgt);
    let src_has = has_meaningful_reader_progress(&src);
    if !tgt_has && src_has {
        return source_raw.to_string();
    }
    if tgt_has && !src_has {
        return target_raw.to_string();
    }

    if src.updated_at > tgt.updated_at {
        return source_raw.to_string();
    }
    if tgt.updated_at > src.updated_at {
        return target_raw.to_string();
    }
    if src.percent_complete > tgt.percent_complete {
        return source_raw.to_string();
    }
    target_raw.to_string()
}

fn non_empty_trimmed(opt: Option<&str>) -> Option<&str> {
    opt.map(str::trim).filter(|s| !s.is_empty())
}

fn unit_has_bound_media(unit: &Unit) -> bool {
    non_empty_trimmed(unit.media_asset_sha256.as_deref()).is_some()
        || non_empty_trimmed(unit.media_asset_uri.as_deref()).is_some()
}

fn units_have_distinct_bound_media(tgt: &Unit, src: &Unit) -> bool {
    let tgt_sha = non_empty_trimmed(tgt.media_asset_sha256.as_deref());
    let src_sha = non_empty_trimmed(src.media_asset_sha256.as_deref());
    let tgt_uri = non_empty_trimmed(tgt.media_asset_uri.as_deref());
    let src_uri = non_empty_trimmed(src.media_asset_uri.as_deref());

    let tgt_has_media = tgt_sha.is_some() || tgt_uri.is_some();
    let src_has_media = src_sha.is_some() || src_uri.is_some();
    if !tgt_has_media || !src_has_media {
        return false;
    }

    match (tgt_sha, src_sha) {
        (Some(t), Some(s)) => !t.eq_ignore_ascii_case(s),
        _ => match (tgt_uri, src_uri) {
            (Some(t), Some(s)) => t != s,
            _ => true,
        },
    }
}

fn next_non_colliding_number_label(existing_labels: &HashSet<String>, src_label: &str) -> String {
    let trimmed = src_label.trim();
    let lower = trimmed.to_lowercase();
    if !trimmed.is_empty() && !existing_labels.contains(&lower) {
        return trimmed.to_string();
    }

    let uses_vol_prefix = lower.starts_with("vol.") || lower.starts_with("vol ");
    let mut n = 1usize;
    loop {
        let candidate = if uses_vol_prefix {
            format!("Vol. {n}")
        } else {
            n.to_string()
        };
        let key = candidate.to_lowercase();
        let alt_vol_dot = format!("vol. {n}");
        let alt_vol_sp = format!("vol {n}");
        let plain_num = n.to_string();
        if !existing_labels.contains(&key)
            && !existing_labels.contains(&alt_vol_dot)
            && !existing_labels.contains(&alt_vol_sp)
            && !existing_labels.contains(&plain_num)
        {
            return candidate;
        }
        n += 1;
    }
}

pub fn merge_works(
    conn: &mut Connection,
    device_id: &str,
    input: MergeWorksInput,
) -> Result<MergeWorksResult, DbError> {
    let source_uid = input.source_work_uid.trim().to_string();
    let target_uid = input.target_work_uid.trim().to_string();
    if source_uid.is_empty() || target_uid.is_empty() {
        return Err(DbError::Validation(
            "Both sourceWorkUid and targetWorkUid are required".to_string(),
        ));
    }
    if source_uid == target_uid {
        return Err(DbError::Validation(
            "Cannot merge a work into itself".to_string(),
        ));
    }

    let now = now_ms();
    let tx = conn.transaction()?;

    let source: Work = tx
        .query_row(
            "SELECT * FROM works WHERE uid = ?1",
            params![source_uid],
            work_from_row,
        )
        .optional()?
        .ok_or_else(|| DbError::NotFound(format!("Source work {source_uid} not found")))?;

    let target: Work = tx
        .query_row(
            "SELECT * FROM works WHERE uid = ?1",
            params![target_uid],
            work_from_row,
        )
        .optional()?
        .ok_or_else(|| DbError::NotFound(format!("Target work {target_uid} not found")))?;

    // Invalidate rollups for both works before mutating any rows.
    invalidate_work_rollup_dates(&tx, source.id)?;
    invalidate_work_rollup_dates(&tx, target.id)?;
    let extra_dates: Vec<String> = {
        let mut stmt = tx.prepare(
            "SELECT DISTINCT logical_date FROM reading_events WHERE work_id = ?1
             UNION
             SELECT DISTINCT logical_date FROM lookup_events WHERE work_id = ?1
             UNION
             SELECT DISTINCT logical_date FROM mining_events WHERE work_id = ?1
             UNION
             SELECT DISTINCT logical_date FROM work_daily_rollups WHERE work_id = ?1",
        )?;
        let rows = stmt.query_map(params![source.id], |r| r.get::<_, String>(0))?;
        rows.collect::<Result<Vec<_>, _>>()?
    };
    for d in extra_dates {
        crate::telemetry::rollups::invalidate_rollup_date(&tx, &d)?;
    }

    // Merge work metadata onto target (non-destructive: target wins when non-empty).
    let next_description = if target.description.trim().is_empty() {
        source.description.clone()
    } else {
        target.description.clone()
    };
    let next_cover = target
        .cover_blob_sha256
        .as_ref()
        .filter(|s| !s.trim().is_empty())
        .cloned()
        .or_else(|| {
            source
                .cover_blob_sha256
                .as_ref()
                .filter(|s| !s.trim().is_empty())
                .cloned()
        });
    let next_char_target = if target.character_count_target == 0 {
        source.character_count_target.max(0)
    } else {
        target.character_count_target
    };
    let next_unit_target = if target.unit_count_target == 0 {
        source.unit_count_target.max(0)
    } else {
        target.unit_count_target
    };
    let target_sub_blank = target.subcategory.trim().is_empty()
        || target.subcategory.trim().eq_ignore_ascii_case("Unknown");
    let source_sub_valid = !source.subcategory.trim().is_empty()
        && !source.subcategory.trim().eq_ignore_ascii_case("Unknown");
    let next_subcategory = if target_sub_blank && source_sub_valid {
        source.subcategory.trim().to_string()
    } else {
        target.subcategory.clone()
    };

    let mut merged_extra = target.extra_data.clone();
    for (raw_k, src_val) in &source.extra_data {
        let k = raw_k.trim();
        if k.is_empty() {
            continue;
        }
        let lower = k.to_lowercase();
        if let Some(existing_key) = merged_extra
            .keys()
            .find(|ek| ek.trim().to_lowercase() == lower)
            .cloned()
        {
            let target_empty = merged_extra
                .get(&existing_key)
                .map(|v| v.trim().is_empty())
                .unwrap_or(true);
            if target_empty && !src_val.trim().is_empty() {
                merged_extra.insert(existing_key, src_val.clone());
            }
        } else {
            merged_extra.insert(k.to_string(), src_val.clone());
        }
    }
    merge_gsm_sync_identities_into(&mut merged_extra, &target.extra_data, &source.extra_data);
    let extra_json = normalize_and_serialize_extra_data(&merged_extra)?;
    let next_created_at = target.created_at.min(source.created_at);

    tx.execute(
        "UPDATE works SET
            description = ?2,
            cover_blob_sha256 = ?3,
            character_count_target = ?4,
            unit_count_target = ?5,
            subcategory = ?6,
            extra_data = ?7,
            created_at = ?8,
            updated_at = ?9,
            updated_by_device_id = ?10
         WHERE id = ?1",
        params![
            target.id,
            next_description,
            next_cover,
            next_char_target,
            next_unit_target,
            next_subcategory,
            extra_json,
            next_created_at,
            now,
            device_id,
        ],
    )?;

    // Union work_tags onto target.
    let added_tags = tx.execute(
        "INSERT OR IGNORE INTO work_tags (work_id, tag_id, updated_at)
         SELECT ?1, tag_id, ?2 FROM work_tags WHERE work_id = ?3",
        params![target.id, now, source.id],
    )?;

    // Merge or move source units onto target.
    let target_initial_units: Vec<Unit> = {
        let mut stmt = tx.prepare(
            "SELECT * FROM units WHERE work_id = ?1 ORDER BY sort_index ASC, id ASC",
        )?;
        let rows = stmt.query_map(params![target.id], unit_from_row)?;
        rows.collect::<Result<Vec<_>, _>>()?
    };
    let target_initial_unit_count = target_initial_units.len();
    let mut target_single_unit_title_filled = false;
    let mut labels_by_kind: HashMap<String, HashSet<String>> = HashMap::new();
    for tu in &target_initial_units {
        let lbl = tu.number_label.trim().to_lowercase();
        if !lbl.is_empty() {
            labels_by_kind
                .entry(tu.unit_kind.as_str().to_string())
                .or_default()
                .insert(lbl);
        }
    }

    let max_sort: i64 = tx.query_row(
        "SELECT COALESCE(MAX(sort_index), -1) FROM units WHERE work_id = ?1",
        params![target.id],
        |r| r.get(0),
    )?;
    let mut next_sort_index = max_sort + 1;

    let source_units: Vec<Unit> = {
        let mut stmt = tx.prepare(
            "SELECT * FROM units WHERE work_id = ?1 ORDER BY sort_index ASC, id ASC",
        )?;
        let rows = stmt.query_map(params![source.id], unit_from_row)?;
        rows.collect::<Result<Vec<_>, _>>()?
    };
    let source_unit_count = source_units.len();

    let mut moved_units = 0usize;
    let mut merged_units = 0usize;

    for src_unit in source_units {
        let matching_target: Option<Unit> = tx
            .query_row(
                "SELECT * FROM units
                 WHERE work_id = ?1 AND unit_kind = ?2 AND number_label = ?3 AND title = ?4",
                params![
                    target.id,
                    src_unit.unit_kind.as_str(),
                    src_unit.number_label,
                    src_unit.title,
                ],
                unit_from_row,
            )
            .optional()?;

        let can_coalesce = matching_target
            .as_ref()
            .map(|tgt_unit| !units_have_distinct_bound_media(tgt_unit, &src_unit))
            .unwrap_or(false);

        if can_coalesce {
            let tgt_unit = matching_target.expect("can_coalesce implies matching_target");
            let next_chars = tgt_unit.character_count.max(src_unit.character_count);
            let next_pages = tgt_unit.page_count.max(src_unit.page_count);
            let next_dur = tgt_unit.duration_seconds.max(src_unit.duration_seconds);
            let next_unit_cover = tgt_unit
                .cover_blob_sha256
                .as_ref()
                .filter(|s| !s.trim().is_empty())
                .cloned()
                .or_else(|| {
                    src_unit
                        .cover_blob_sha256
                        .as_ref()
                        .filter(|s| !s.trim().is_empty())
                        .cloned()
                });
            let next_media_uri = tgt_unit
                .media_asset_uri
                .as_ref()
                .filter(|s| !s.trim().is_empty())
                .cloned()
                .or_else(|| {
                    src_unit
                        .media_asset_uri
                        .as_ref()
                        .filter(|s| !s.trim().is_empty())
                        .cloned()
                });
            let next_media_sha = tgt_unit
                .media_asset_sha256
                .as_ref()
                .filter(|s| !s.trim().is_empty())
                .cloned()
                .or_else(|| {
                    src_unit
                        .media_asset_sha256
                        .as_ref()
                        .filter(|s| !s.trim().is_empty())
                        .cloned()
                });
            let next_progress = pick_richer_reader_progress_json(
                &tgt_unit.reader_progress_json,
                &src_unit.reader_progress_json,
            );

            tx.execute(
                "UPDATE units SET
                    character_count = ?2,
                    page_count = ?3,
                    duration_seconds = ?4,
                    cover_blob_sha256 = ?5,
                    media_asset_uri = ?6,
                    media_asset_sha256 = ?7,
                    reader_progress_json = ?8,
                    updated_at = ?9,
                    updated_by_device_id = ?10
                 WHERE id = ?1",
                params![
                    tgt_unit.id,
                    next_chars,
                    next_pages,
                    next_dur,
                    next_unit_cover,
                    next_media_uri,
                    next_media_sha,
                    next_progress,
                    now,
                    device_id,
                ],
            )?;

            tx.execute(
                "UPDATE sessions
                 SET unit_id = ?1, unit_uid = ?2, updated_at = ?3, updated_by_device_id = ?4
                 WHERE unit_id = ?5 OR unit_uid = ?6",
                params![
                    tgt_unit.id,
                    tgt_unit.uid,
                    now,
                    device_id,
                    src_unit.id,
                    src_unit.uid,
                ],
            )?;
            tx.execute(
                "UPDATE reading_events SET unit_id = ?1 WHERE unit_id = ?2",
                params![tgt_unit.id, src_unit.id],
            )?;
            tx.execute(
                "UPDATE lookup_events SET unit_id = ?1 WHERE unit_id = ?2",
                params![tgt_unit.id, src_unit.id],
            )?;
            tx.execute(
                "UPDATE mining_events SET unit_id = ?1 WHERE unit_id = ?2",
                params![tgt_unit.id, src_unit.id],
            )?;
            tx.execute(
                "UPDATE milestones
                 SET unit_uid = ?1, updated_at = ?2, updated_by_device_id = ?3
                 WHERE unit_uid = ?4",
                params![tgt_unit.uid, now, device_id, src_unit.uid],
            )?;

            tx.execute("DELETE FROM units WHERE id = ?1", params![src_unit.id])?;
            merged_units += 1;
        } else {
            // If target originally had a single untitled unit and we're adding distinct media
            // volumes into it, preserve target's readable title on that unit without clobbering
            // any existing non-empty title.
            if !target_single_unit_title_filled
                && target_initial_unit_count == 1
                && !target.title.trim().is_empty()
                && (matching_target.is_some() || unit_has_bound_media(&src_unit))
            {
                if let Some(only_tgt) = target_initial_units.first() {
                    if only_tgt.title.trim().is_empty() {
                        tx.execute(
                            "UPDATE units
                             SET title = ?2, updated_at = ?3, updated_by_device_id = ?4
                             WHERE id = ?1",
                            params![only_tgt.id, target.title.trim(), now, device_id],
                        )?;
                        target_single_unit_title_filled = true;
                    }
                }
            }

            let moved_title = if src_unit.title.trim().is_empty()
                && !source.title.trim().is_empty()
                && source.title.trim() != target.title.trim()
            {
                source.title.trim().to_string()
            } else {
                src_unit.title.clone()
            };

            let kind_labels = labels_by_kind
                .entry(src_unit.unit_kind.as_str().to_string())
                .or_default();
            let src_label_trimmed = src_unit.number_label.trim();
            let src_label_lower = src_label_trimmed.to_lowercase();
            let label_collides =
                !src_label_trimmed.is_empty() && kind_labels.contains(&src_label_lower);
            let tuple_exists: bool = tx
                .query_row(
                    "SELECT 1 FROM units
                     WHERE work_id = ?1 AND unit_kind = ?2 AND number_label = ?3 AND title = ?4",
                    params![
                        target.id,
                        src_unit.unit_kind.as_str(),
                        src_unit.number_label,
                        moved_title,
                    ],
                    |_| Ok(true),
                )
                .optional()?
                .unwrap_or(false);

            let moved_number_label = if (label_collides
                && (matching_target.is_some() || unit_has_bound_media(&src_unit)))
                || tuple_exists
            {
                next_non_colliding_number_label(kind_labels, &src_unit.number_label)
            } else {
                src_unit.number_label.clone()
            };
            if !moved_number_label.trim().is_empty() {
                kind_labels.insert(moved_number_label.trim().to_lowercase());
            }

            let moved_cover = src_unit
                .cover_blob_sha256
                .as_ref()
                .filter(|s| !s.trim().is_empty())
                .cloned()
                .or_else(|| {
                    if source_unit_count == 1 {
                        source
                            .cover_blob_sha256
                            .as_ref()
                            .filter(|s| !s.trim().is_empty())
                            .cloned()
                    } else {
                        None
                    }
                });

            tx.execute(
                "UPDATE units
                 SET work_id = ?1,
                     work_uid = ?2,
                     sort_index = ?3,
                     number_label = ?4,
                     title = ?5,
                     cover_blob_sha256 = ?6,
                     updated_at = ?7,
                     updated_by_device_id = ?8
                 WHERE id = ?9",
                params![
                    target.id,
                    target.uid,
                    next_sort_index,
                    moved_number_label,
                    moved_title,
                    moved_cover,
                    now,
                    device_id,
                    src_unit.id,
                ],
            )?;
            next_sort_index += 1;
            moved_units += 1;
        }
    }

    // Repoint remaining work-level references from source to target.
    let moved_milestones = tx.execute(
        "UPDATE milestones
         SET work_id = ?1, work_uid = ?2, updated_at = ?3, updated_by_device_id = ?4
         WHERE work_id = ?5",
        params![target.id, target.uid, now, device_id, source.id],
    )?;
    let moved_sessions = tx.execute(
        "UPDATE sessions
         SET work_id = ?1, work_uid = ?2, updated_at = ?3, updated_by_device_id = ?4
         WHERE work_id = ?5",
        params![target.id, target.uid, now, device_id, source.id],
    )?;
    let moved_reading_events = tx.execute(
        "UPDATE reading_events SET work_id = ?1 WHERE work_id = ?2",
        params![target.id, source.id],
    )?;
    let moved_lookup_events = tx.execute(
        "UPDATE lookup_events SET work_id = ?1 WHERE work_id = ?2",
        params![target.id, source.id],
    )?;
    let moved_mining_events = tx.execute(
        "UPDATE mining_events SET work_id = ?1 WHERE work_id = ?2",
        params![target.id, source.id],
    )?;
    let moved_events = moved_reading_events + moved_lookup_events + moved_mining_events;

    tx.execute(
        "UPDATE words SET first_seen_work_id = ?1 WHERE first_seen_work_id = ?2",
        params![target.id, source.id],
    )?;

    // Delete source work so trg_tombstone_works fires and leftover tags/rollups cascade-delete.
    tx.execute("DELETE FROM works WHERE id = ?1", params![source.id])?;

    let target_work = get_work_detail(&tx, &target.uid)?;
    tx.commit()?;

    Ok(MergeWorksResult {
        target_work,
        merged_source_work_uid: source.uid,
        moved_units,
        merged_units,
        moved_sessions,
        moved_milestones,
        moved_events,
        added_tags,
    })
}

pub fn upsert_unit(
    conn: &mut Connection,
    device_id: &str,
    input: UpsertUnitInput,
) -> Result<Unit, DbError> {
    if input.character_count < 0 || input.page_count < 0 || input.duration_seconds < 0 {
        return Err(DbError::Validation(
            "Unit counts and duration cannot be negative".to_string(),
        ));
    }

    let work_id: i64 = conn
        .query_row(
            "SELECT id FROM works WHERE uid = ?1",
            params![input.work_uid],
            |row| row.get(0),
        )
        .optional()?
        .ok_or_else(|| DbError::NotFound(format!("Parent work {} not found", input.work_uid)))?;

    let now = now_ms();
    let number_label = input.number_label.trim().to_string();
    let title = input.title.trim().to_string();

    let uid = match input.uid {
        Some(existing_uid) if !existing_uid.trim().is_empty() => {
            let changed = conn
                .execute(
                    "UPDATE units SET
                        unit_kind = ?2,
                        sort_index = ?3,
                        number_label = ?4,
                        title = ?5,
                        character_count = ?6,
                        page_count = ?7,
                        duration_seconds = ?8,
                        cover_blob_sha256 = COALESCE(?9, cover_blob_sha256),
                        tracking_status = ?10,
                        updated_at = ?11,
                        updated_by_device_id = ?12
                     WHERE uid = ?1 AND work_id = ?13",
                    params![
                        existing_uid,
                        input.unit_kind.as_str(),
                        input.sort_index,
                        number_label,
                        title,
                        input.character_count,
                        input.page_count,
                        input.duration_seconds,
                        input.cover_blob_sha256,
                        input.tracking_status.as_str(),
                        now,
                        device_id,
                        work_id,
                    ],
                )
                .map_err(|e| map_sqlite_err(e, "Duplicate unit in this work"))?;

            if changed == 0 {
                return Err(DbError::NotFound(format!("Unit {existing_uid} not found")));
            }
            existing_uid
        }
        _ => {
            let new_uid = Uuid::new_v4().to_string();
            conn.execute(
                "INSERT INTO units (
                    uid, work_id, work_uid, unit_kind, sort_index, number_label, title,
                    character_count, page_count, duration_seconds, cover_blob_sha256,
                    tracking_status, created_at, updated_at, updated_by_device_id
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
                params![
                    new_uid,
                    work_id,
                    input.work_uid,
                    input.unit_kind.as_str(),
                    input.sort_index,
                    number_label,
                    title,
                    input.character_count,
                    input.page_count,
                    input.duration_seconds,
                    input.cover_blob_sha256,
                    input.tracking_status.as_str(),
                    now,
                    now,
                    device_id,
                ],
            )
            .map_err(|e| map_sqlite_err(e, "Duplicate unit in this work"))?;
            new_uid
        }
    };

    let unit = conn.query_row("SELECT * FROM units WHERE uid = ?1", params![uid], unit_from_row)?;
    Ok(unit)
}

pub fn delete_unit(conn: &mut Connection, unit_uid: &str) -> Result<(), DbError> {
    let deleted = conn.execute("DELETE FROM units WHERE uid = ?1", params![unit_uid])?;
    if deleted == 0 {
        return Err(DbError::NotFound(format!("Unit {unit_uid} not found")));
    }
    Ok(())
}

pub(crate) fn get_unit_by_uid(conn: &Connection, unit_uid: &str) -> Result<Unit, DbError> {
    conn.query_row(
        "SELECT * FROM units WHERE uid = ?1",
        params![unit_uid],
        unit_from_row,
    )
    .optional()?
    .ok_or_else(|| DbError::NotFound(format!("Unit {unit_uid} not found")))
}

pub fn create_tag(
    conn: &mut Connection,
    device_id: &str,
    input: CreateTagInput,
) -> Result<Tag, DbError> {
    let name = input.name.trim().to_string();
    if name.is_empty() {
        return Err(DbError::Validation("Tag name cannot be empty".to_string()));
    }

    let uid = Uuid::new_v4().to_string();
    let now = now_ms();
    conn.execute(
        "INSERT INTO tags (uid, namespace, name, color, updated_at, updated_by_device_id)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![uid, input.namespace.as_str(), name, input.color.trim(), now, device_id],
    )
    .map_err(|e| {
        map_sqlite_err(
            e,
            &format!(
                "Tag '{name}' in namespace '{}' already exists",
                input.namespace.as_str()
            ),
        )
    })?;

    let tag = conn.query_row("SELECT * FROM tags WHERE uid = ?1", params![uid], tag_from_row)?;
    Ok(tag)
}

pub fn delete_tag(conn: &mut Connection, tag_uid: &str) -> Result<(), DbError> {
    let tx = conn.transaction()?;
    let tag_id: i64 = tx
        .query_row(
            "SELECT id FROM tags WHERE uid = ?1",
            params![tag_uid],
            |r| r.get(0),
        )
        .optional()?
        .ok_or_else(|| DbError::NotFound(format!("Tag {tag_uid} not found")))?;

    let dates: Vec<String> = {
        let mut stmt = tx.prepare(
            "SELECT DISTINCT logical_date FROM tag_daily_rollups WHERE tag_id = ?1
             UNION
             SELECT DISTINCT s.anchor_date
             FROM work_tags wt
             JOIN sessions s ON s.work_id = wt.work_id
             WHERE wt.tag_id = ?1 AND s.date_precision = 'day'",
        )?;
        let rows = stmt.query_map(params![tag_id], |r| r.get::<_, String>(0))?;
        rows.collect::<Result<Vec<_>, _>>()?
    };

    tx.execute("DELETE FROM tags WHERE id = ?1", params![tag_id])?;
    for d in dates {
        crate::telemetry::rollups::invalidate_rollup_date(&tx, &d)?;
    }
    tx.commit()?;
    Ok(())
}

pub fn set_work_tags(
    conn: &mut Connection,
    device_id: &str,
    work_uid: &str,
    tag_uids: &[String],
) -> Result<(), DbError> {
    let tx = conn.transaction()?;
    let work_id: i64 = tx
        .query_row(
            "SELECT id FROM works WHERE uid = ?1",
            params![work_uid],
            |row| row.get(0),
        )
        .optional()?
        .ok_or_else(|| DbError::NotFound(format!("Work {work_uid} not found")))?;

    let tag_ids = resolve_tag_ids(&tx, tag_uids)?;
    let now = now_ms();
    replace_work_tags_tx(&tx, work_id, &tag_ids, now)?;
    tx.execute(
        "UPDATE works SET updated_at = ?2, updated_by_device_id = ?3 WHERE id = ?1",
        params![work_id, now, device_id],
    )?;
    invalidate_work_rollup_dates(&tx, work_id)?;
    tx.commit()?;
    Ok(())
}

pub fn invalidate_work_rollup_dates(conn: &Connection, work_id: i64) -> Result<(), DbError> {
    let dates: Vec<String> = {
        let mut stmt = conn.prepare(
            "SELECT DISTINCT anchor_date FROM sessions
             WHERE work_id = ?1 AND date_precision = 'day'",
        )?;
        let rows = stmt.query_map(params![work_id], |r| r.get::<_, String>(0))?;
        rows.collect::<Result<Vec<_>, _>>()?
    };
    for d in dates {
        crate::telemetry::rollups::invalidate_rollup_date(conn, &d)?;
    }
    Ok(())
}

pub fn referenced_cover_hashes(conn: &Connection) -> Result<HashSet<String>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT cover_blob_sha256 FROM works WHERE cover_blob_sha256 IS NOT NULL AND trim(cover_blob_sha256) != ''
         UNION
         SELECT cover_blob_sha256 FROM units WHERE cover_blob_sha256 IS NOT NULL AND trim(cover_blob_sha256) != ''",
    )?;
    let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
    let mut out = HashSet::new();
    for r in rows {
        out.insert(r?);
    }
    Ok(out)
}

pub fn parse_leading_number(raw: &str) -> Option<f64> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    let mut chars = s.char_indices().peekable();
    let mut end = 0usize;
    if let Some(&(_, c)) = chars.peek() {
        if c == '+' || c == '-' {
            end += c.len_utf8();
            chars.next();
        }
    }
    let mut saw_digit = false;
    let mut saw_dot = false;
    while let Some(&(idx, c)) = chars.peek() {
        if c.is_ascii_digit() {
            saw_digit = true;
            end = idx + 1;
            chars.next();
        } else if c == ',' && saw_digit && !saw_dot {
            end = idx + 1;
            chars.next();
        } else if c == '.' && saw_digit && !saw_dot {
            saw_dot = true;
            end = idx + 1;
            chars.next();
        } else {
            break;
        }
    }
    if !saw_digit {
        return None;
    }
    let cleaned = s[..end].trim_end_matches(',').replace(',', "");
    cleaned.parse::<f64>().ok().filter(|n| n.is_finite())
}

fn extra_data_value_ci<'a>(extra_data: &'a BTreeMap<String, String>, key: &str) -> Option<&'a str> {
    if let Some(v) = extra_data.get(key) {
        return Some(v.as_str());
    }
    extra_data
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(key))
        .map(|(_, v)| v.as_str())
}

pub fn resolve_effective_character_target(
    character_count_target: i64,
    extra_data: &BTreeMap<String, String>,
) -> i64 {
    if character_count_target > 0 {
        return character_count_target;
    }
    extra_data_value_ci(extra_data, "Character count")
        .and_then(parse_leading_number)
        .filter(|n| *n > 0.0)
        .map(|n| n.round() as i64)
        .unwrap_or(0)
}

pub fn resolve_manual_reading_speed(extra_data: &BTreeMap<String, String>) -> Option<f64> {
    extra_data_value_ci(extra_data, "Reading speed")
        .and_then(parse_leading_number)
        .filter(|n| *n > 0.0)
}

pub fn apply_metadata_import(
    conn: &mut Connection,
    device_id: &str,
    input: ApplyMetadataImportInput,
) -> Result<WorkDetail, DbError> {
    let now = now_ms();
    let tx = conn.transaction()?;

    let (work_id, work_uid) = match input.work_uid {
        Some(ref existing_uid) if !existing_uid.trim().is_empty() => {
            let current: Work = tx
                .query_row(
                    "SELECT * FROM works WHERE uid = ?1",
                    params![existing_uid],
                    work_from_row,
                )
                .optional()?
                .ok_or_else(|| DbError::NotFound(format!("Work {existing_uid} not found")))?;

            if let Some(expected) = input.expected_updated_at {
                if current.updated_at != expected {
                    return Err(DbError::Conflict(format!(
                        "Work '{}' was modified concurrently; reload before importing",
                        current.uid
                    )));
                }
            }

            let next_title = input
                .title
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(&current.title)
                .to_string();
            let next_variant = input
                .variant
                .as_deref()
                .map(str::trim)
                .unwrap_or(&current.variant)
                .to_string();
            let next_category = input.category.unwrap_or(current.category);
            let next_subcategory = input
                .subcategory
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(&current.subcategory)
                .to_string();
            let next_language = input
                .language
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(&current.language)
                .to_string();
            let next_description = input.description.unwrap_or_else(|| current.description.clone());
            let next_cover = input
                .cover_blob_sha256
                .or_else(|| current.cover_blob_sha256.clone());
            let next_char_target = input
                .character_count_target
                .unwrap_or(current.character_count_target)
                .max(0);
            let next_unit_target = input
                .unit_count_target
                .unwrap_or(current.unit_count_target)
                .max(0);

            let mut merged_extra = current.extra_data.clone();
            for (raw_k, v) in input.extra_data_patch {
                let k = raw_k.trim();
                if k.is_empty() {
                    continue;
                }
                if let Some(existing_key) = merged_extra
                    .keys()
                    .find(|ek| ek.eq_ignore_ascii_case(k))
                    .cloned()
                {
                    merged_extra.insert(existing_key, v);
                } else {
                    merged_extra.insert(k.to_string(), v);
                }
            }
            let extra_json = normalize_and_serialize_extra_data(&merged_extra)?;

            let work_changed = next_title != current.title
                || next_variant != current.variant
                || next_category != current.category
                || next_subcategory != current.subcategory
                || next_language != current.language
                || next_description != current.description
                || next_cover != current.cover_blob_sha256
                || next_char_target != current.character_count_target
                || next_unit_target != current.unit_count_target
                || merged_extra != current.extra_data;

            if work_changed {
                tx.execute(
                    "UPDATE works SET
                        title = ?2,
                        variant = ?3,
                        category = ?4,
                        subcategory = ?5,
                        language = ?6,
                        description = ?7,
                        cover_blob_sha256 = ?8,
                        character_count_target = ?9,
                        unit_count_target = ?10,
                        extra_data = ?11,
                        updated_at = ?12,
                        updated_by_device_id = ?13
                     WHERE id = ?1",
                    params![
                        current.id,
                        next_title,
                        next_variant,
                        next_category.as_str(),
                        next_subcategory,
                        next_language,
                        next_description,
                        next_cover,
                        next_char_target,
                        next_unit_target,
                        extra_json,
                        now,
                        device_id,
                    ],
                )
                .map_err(|e| {
                    map_sqlite_err(
                        e,
                        &format!(
                            "Work with title '{next_title}' and variant '{next_variant}' already exists"
                        ),
                    )
                })?;
            }

            (current.id, current.uid)
        }
        _ => {
            let title = input
                .title
                .as_deref()
                .map(str::trim)
                .unwrap_or("")
                .to_string();
            if title.is_empty() {
                return Err(DbError::Validation(
                    "Work title is required when importing a new work".to_string(),
                ));
            }
            let variant = input.variant.as_deref().unwrap_or("").trim().to_string();
            let subcategory = input
                .subcategory
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("Unknown")
                .to_string();
            let category = input
                .category
                .unwrap_or_else(|| MediaCategory::infer_from_subcategory(&subcategory));
            let language = input
                .language
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("Japanese")
                .to_string();
            let description = input.description.unwrap_or_default();
            let char_target = input.character_count_target.unwrap_or(0).max(0);
            let unit_target = input.unit_count_target.unwrap_or(0).max(0);
            let extra_json = normalize_and_serialize_extra_data(&input.extra_data_patch)?;
            let new_uid = Uuid::new_v4().to_string();

            tx.execute(
                "INSERT INTO works (
                    uid, title, variant, category, subcategory,
                    status, tracking_status, language, description, cover_blob_sha256,
                    character_count_target, unit_count_target, extra_data,
                    created_at, updated_at, updated_by_device_id
                ) VALUES (?1, ?2, ?3, ?4, ?5, 'Active', 'Ongoing', ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
                params![
                    new_uid,
                    title,
                    variant,
                    category.as_str(),
                    subcategory,
                    language,
                    description,
                    input.cover_blob_sha256,
                    char_target,
                    unit_target,
                    extra_json,
                    now,
                    now,
                    device_id,
                ],
            )
            .map_err(|e| {
                map_sqlite_err(
                    e,
                    &format!("Work with title '{title}' and variant '{variant}' already exists"),
                )
            })?;

            (tx.last_insert_rowid(), new_uid)
        }
    };

    for tag_in in input.add_tags {
        let name = tag_in.name.trim();
        if name.is_empty() {
            continue;
        }
        let existing_tag_id: Option<i64> = tx
            .query_row(
                "SELECT id FROM tags WHERE namespace = ?1 AND name = ?2 COLLATE NOCASE",
                params![tag_in.namespace.as_str(), name],
                |r| r.get(0),
            )
            .optional()?;

        let tag_id = match existing_tag_id {
            Some(id) => id,
            None => {
                let t_uid = Uuid::new_v4().to_string();
                tx.execute(
                    "INSERT INTO tags (uid, namespace, name, color, updated_at, updated_by_device_id)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    params![
                        t_uid,
                        tag_in.namespace.as_str(),
                        name,
                        tag_in.color.trim(),
                        now,
                        device_id
                    ],
                )?;
                tx.last_insert_rowid()
            }
        };

        tx.execute(
            "INSERT OR IGNORE INTO work_tags (work_id, tag_id, updated_at) VALUES (?1, ?2, ?3)",
            params![work_id, tag_id, now],
        )?;
    }

    let mut seen_unit_keys = HashSet::new();
    for unit_in in input.scaffold_units {
        let number_label = unit_in.number_label.trim();
        let unit_title = unit_in.title.trim();
        let dedup_key = if !number_label.is_empty() {
            format!("{}:{}", unit_in.unit_kind.as_str(), number_label)
        } else {
            format!("{}::{}", unit_in.unit_kind.as_str(), unit_title)
        };
        if !seen_unit_keys.insert(dedup_key) {
            continue;
        }
        let char_count = unit_in.character_count.max(0);
        let page_count = unit_in.page_count.max(0);
        let duration_seconds = unit_in.duration_seconds.max(0);

        struct ExistingUnitSnapshot {
            id: i64,
            sort_index: i64,
            title: String,
            character_count: i64,
            page_count: i64,
            duration_seconds: i64,
            cover_blob_sha256: Option<String>,
        }

        let map_unit_snapshot = |r: &Row<'_>| -> rusqlite::Result<ExistingUnitSnapshot> {
            Ok(ExistingUnitSnapshot {
                id: r.get(0)?,
                sort_index: r.get(1)?,
                title: r.get(2)?,
                character_count: r.get(3)?,
                page_count: r.get(4)?,
                duration_seconds: r.get(5)?,
                cover_blob_sha256: r.get(6)?,
            })
        };

        let existing_unit: Option<ExistingUnitSnapshot> = if !number_label.is_empty() {
            tx.query_row(
                "SELECT id, sort_index, title, character_count, page_count, duration_seconds, cover_blob_sha256
                 FROM units
                 WHERE work_id = ?1 AND unit_kind = ?2 AND number_label = ?3
                 ORDER BY sort_index ASC, id ASC
                 LIMIT 1",
                params![work_id, unit_in.unit_kind.as_str(), number_label],
                map_unit_snapshot,
            )
            .optional()?
        } else {
            tx.query_row(
                "SELECT id, sort_index, title, character_count, page_count, duration_seconds, cover_blob_sha256
                 FROM units
                 WHERE work_id = ?1 AND unit_kind = ?2 AND number_label = '' AND title = ?3
                 ORDER BY sort_index ASC, id ASC
                 LIMIT 1",
                params![work_id, unit_in.unit_kind.as_str(), unit_title],
                map_unit_snapshot,
            )
            .optional()?
        };

        if let Some(cur) = existing_unit {
            let next_title = if cur.title.trim().is_empty() {
                unit_title.to_string()
            } else {
                cur.title.clone()
            };
            let next_chars = if char_count > 0 { char_count } else { cur.character_count };
            let next_pages = if page_count > 0 { page_count } else { cur.page_count };
            let next_dur = if duration_seconds > 0 {
                duration_seconds
            } else {
                cur.duration_seconds
            };
            let next_cover = unit_in
                .cover_blob_sha256
                .or_else(|| cur.cover_blob_sha256.clone());

            let unit_changed = unit_in.sort_index != cur.sort_index
                || next_title != cur.title
                || next_chars != cur.character_count
                || next_pages != cur.page_count
                || next_dur != cur.duration_seconds
                || next_cover != cur.cover_blob_sha256;

            if unit_changed {
                tx.execute(
                    "UPDATE units SET
                        sort_index = ?2,
                        title = ?3,
                        character_count = ?4,
                        page_count = ?5,
                        duration_seconds = ?6,
                        cover_blob_sha256 = ?7,
                        updated_at = ?8,
                        updated_by_device_id = ?9
                     WHERE id = ?1",
                    params![
                        cur.id,
                        unit_in.sort_index,
                        next_title,
                        next_chars,
                        next_pages,
                        next_dur,
                        next_cover,
                        now,
                        device_id,
                    ],
                )?;
            }
        } else {
            let u_uid = Uuid::new_v4().to_string();
            tx.execute(
                "INSERT INTO units (
                    uid, work_id, work_uid, unit_kind, sort_index, number_label, title,
                    character_count, page_count, duration_seconds, cover_blob_sha256,
                    tracking_status, created_at, updated_at, updated_by_device_id
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, 'Not Started', ?12, ?13, ?14)",
                params![
                    u_uid,
                    work_id,
                    work_uid,
                    unit_in.unit_kind.as_str(),
                    unit_in.sort_index,
                    number_label,
                    unit_title,
                    char_count,
                    page_count,
                    duration_seconds,
                    unit_in.cover_blob_sha256,
                    now,
                    now,
                    device_id,
                ],
            )?;
        }
    }

    invalidate_work_rollup_dates(&tx, work_id)?;
    let detail = get_work_detail(&tx, &work_uid)?;
    tx.commit()?;
    Ok(detail)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{DbHandle, DbPriority};
    use tempfile::tempdir;

    fn sample_work(title: &str, variant: &str) -> CreateWorkInput {
        let mut extra = BTreeMap::new();
        extra.insert("Z_Key".to_string(), "val".to_string());
        extra.insert("NSFW".to_string(), "".to_string());
        extra.insert("Difficulty".to_string(), "7/10".to_string());

        CreateWorkInput {
            title: title.to_string(),
            variant: variant.to_string(),
            category: MediaCategory::Reading,
            subcategory: "Novel".to_string(),
            status: WorkStatus::Active,
            tracking_status: TrackingStatus::Ongoing,
            language: "Japanese".to_string(),
            description: "Test description".to_string(),
            cover_blob_sha256: None,
            character_count_target: 120_000,
            unit_count_target: 3,
            extra_data: extra,
            tag_uids: vec![],
        }
    }

    #[tokio::test]
    async fn work_crud_variant_uniqueness_occ_and_extra_data_validation() {
        let dir = tempdir().expect("tempdir");
        let db = DbHandle::open(dir.path().join("kyaru.db")).expect("open db");
        let dev = db.device_id().to_string();

        let d1 = db
            .write(DbPriority::High, {
                let dev = dev.clone();
                move |conn| create_work(conn, &dev, sample_work("Re:Zero", "LN"))
            })
            .await
            .expect("create w1");

        let d2 = db
            .write(DbPriority::High, {
                let dev = dev.clone();
                move |conn| create_work(conn, &dev, sample_work("Re:Zero", "WN"))
            })
            .await
            .expect("create w2");
        assert_ne!(d1.work.uid, d2.work.uid);

        let dup = db
            .write(DbPriority::High, {
                let dev = dev.clone();
                move |conn| create_work(conn, &dev, sample_work("Re:Zero", "LN"))
            })
            .await;
        assert!(matches!(dup, Err(DbError::DuplicateIdentity(_))));

        assert_eq!(d1.work.extra_data.get("NSFW").map(String::as_str), Some(""));
        let keys: Vec<&String> = d1.work.extra_data.keys().collect();
        assert_eq!(keys, vec!["Difficulty", "NSFW", "Z_Key"]);

        // Case-colliding extra_data keys fail with Validation.
        let mut bad_input = sample_work("Another", "");
        bad_input.extra_data.insert("nsfw".into(), "1".into());
        let bad_extra = db
            .write(DbPriority::High, {
                let dev = dev.clone();
                move |conn| create_work(conn, &dev, bad_input)
            })
            .await;
        assert!(matches!(bad_extra, Err(DbError::Validation(_))));

        // Unknown tag_uid fails with Validation (not DuplicateIdentity or raw 500).
        let mut bad_tag = sample_work("BadTagWork", "");
        bad_tag.tag_uids = vec!["missing-tag-uid".into()];
        let bad_tag_res = db
            .write(DbPriority::High, {
                let dev = dev.clone();
                move |conn| create_work(conn, &dev, bad_tag)
            })
            .await;
        assert!(matches!(bad_tag_res, Err(DbError::Validation(_))));

        // Optimistic concurrency conflict when expected_updated_at is stale.
        let stale_update = db
            .write(DbPriority::High, {
                let dev = dev.clone();
                let w = d1.work.clone();
                move |conn| {
                    update_work(
                        conn,
                        &dev,
                        UpdateWorkInput {
                            uid: w.uid,
                            title: w.title,
                            variant: w.variant,
                            category: w.category,
                            subcategory: w.subcategory,
                            status: w.status,
                            tracking_status: w.tracking_status,
                            language: w.language,
                            description: w.description,
                            cover_blob_sha256: w.cover_blob_sha256,
                            character_count_target: w.character_count_target,
                            unit_count_target: w.unit_count_target,
                            extra_data: w.extra_data,
                            tag_uids: None,
                            expected_updated_at: Some(w.updated_at - 1),
                        },
                    )
                }
            })
            .await;
        assert!(matches!(stale_update, Err(DbError::Conflict(_))));
    }

    #[tokio::test]
    async fn cascade_delete_triggers_record_all_child_tombstones_and_word_stats_stay_exact() {
        let dir = tempdir().expect("tempdir");
        let db = DbHandle::open(dir.path().join("kyaru.db")).expect("open db");
        let dev = db.device_id().to_string();

        let tag = db
            .write(DbPriority::High, {
                let dev = dev.clone();
                move |conn| {
                    create_tag(
                        conn,
                        &dev,
                        CreateTagInput {
                            namespace: TagNamespace::Genre,
                            name: "Fantasy".to_string(),
                            color: "#7c3aed".to_string(),
                        },
                    )
                }
            })
            .await
            .expect("create tag");

        let mut input = sample_work("Ascendance of a Bookworm", "");
        input.tag_uids = vec![tag.uid.clone()];
        let detail = db
            .write(DbPriority::High, {
                let dev = dev.clone();
                move |conn| create_work(conn, &dev, input)
            })
            .await
            .expect("create work");

        let u1 = db
            .write(DbPriority::High, {
                let dev = dev.clone();
                let w_uid = detail.work.uid.clone();
                move |conn| {
                    upsert_unit(
                        conn,
                        &dev,
                        UpsertUnitInput {
                            uid: None,
                            work_uid: w_uid,
                            unit_kind: UnitKind::Volume,
                            sort_index: 1,
                            number_label: "1".to_string(),
                            title: "Part 1 Vol 1".to_string(),
                            character_count: 85_000,
                            page_count: 320,
                            duration_seconds: 0,
                            cover_blob_sha256: None,
                            tracking_status: TrackingStatus::Complete,
                        },
                    )
                }
            })
            .await
            .expect("create u1");

        // Seed child session + reading/lookup/mining events + word_stats_cache updates.
        let (occ_count, lookup_count, mined_count) = db
            .write(DbPriority::High, {
                let w_uid = detail.work.uid.clone();
                move |conn| {
                    let w_id: i64 = conn.query_row(
                        "SELECT id FROM works WHERE uid = ?1",
                        params![w_uid],
                        |r| r.get(0),
                    )?;
                    conn.execute(
                        "INSERT INTO words (headword, reading) VALUES ('本', 'ほん')",
                        [],
                    )?;
                    let word_id = conn.last_insert_rowid();

                    conn.execute(
                        "INSERT INTO sessions (uid, work_id, work_uid, category, anchor_date, updated_at, updated_by_device_id)
                         VALUES ('sess-1', ?1, ?2, 'Reading', '2026-12-07', 100, 'dev')",
                        params![w_id, w_uid],
                    )?;
                    conn.execute(
                        "INSERT INTO reading_events (uid, session_uid, work_id, timestamp_ms, logical_date)
                         VALUES ('rev-1', 'sess-1', ?1, 100, '2026-12-07')",
                        params![w_id],
                    )?;
                    conn.execute(
                        "INSERT INTO word_occurrences (word_id, reading_event_uid, occurrence_count)
                         VALUES (?1, 'rev-1', 2)",
                        params![word_id],
                    )?;
                    // Revision update increases occurrence_count from 2 -> 5.
                    conn.execute(
                        "UPDATE word_occurrences SET occurrence_count = 5 WHERE word_id = ?1 AND reading_event_uid = 'rev-1'",
                        params![word_id],
                    )?;

                    // Lookup inserted with NULL word_id, then resolved via UPDATE.
                    conn.execute(
                        "INSERT INTO lookup_events (uid, session_uid, work_id, reading_event_uid, word_id, headword, timestamp_ms, logical_date)
                         VALUES ('lkp-1', 'sess-1', ?1, 'rev-1', NULL, '本', 101, '2026-12-07')",
                        params![w_id],
                    )?;
                    conn.execute(
                        "UPDATE lookup_events SET word_id = ?1 WHERE uid = 'lkp-1'",
                        params![word_id],
                    )?;

                    conn.execute(
                        "INSERT INTO mining_events (uid, session_uid, work_id, reading_event_uid, lookup_event_uid, word_id, headword, timestamp_ms, logical_date)
                         VALUES ('min-1', 'sess-1', ?1, 'rev-1', 'lkp-1', ?2, '本', 102, '2026-12-07')",
                        params![w_id, word_id],
                    )?;

                    let stats: (i64, i64, i64) = conn.query_row(
                        "SELECT occurrence_count, lookup_count, mined_count FROM word_stats_cache WHERE word_id = ?1",
                        params![word_id],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                    )?;
                    Ok(stats)
                }
            })
            .await
            .expect("seed telemetry and word stats");

        assert_eq!((occ_count, lookup_count, mined_count), (5, 1, 1));

        let snap = db
            .read(|conn| get_library_snapshot(conn, &LibrarySnapshotRequest::default()))
            .await
            .expect("snapshot");
        assert_eq!(snap.works.len(), 1);
        assert_eq!(snap.works[0].tag_uids, vec![tag.uid]);

        // Deleting the work cascades units, session, and events — triggers record every tombstone!
        db.write(DbPriority::High, {
            let w_uid = detail.work.uid.clone();
            move |conn| delete_work(conn, &w_uid)
        })
        .await
        .expect("delete work");

        let (tombstones, stats_after_cascade): (Vec<(String, String)>, (i64, i64, i64)) = db
            .read(|conn| {
                let mut stmt = conn.prepare(
                    "SELECT entity_kind, entity_uid FROM sync_tombstones ORDER BY entity_kind, entity_uid",
                )?;
                let rows = stmt
                    .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                    .collect::<Result<Vec<_>, _>>()?;
                let stats: (i64, i64, i64) = conn.query_row(
                    "SELECT occurrence_count, lookup_count, mined_count FROM word_stats_cache LIMIT 1",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )?;
                Ok((rows, stats))
            })
            .await
            .expect("read tombstones and stats");

        assert!(tombstones.contains(&("work".into(), detail.work.uid)));
        assert!(tombstones.contains(&("unit".into(), u1.uid)));
        assert!(tombstones.contains(&("session".into(), "sess-1".into())));
        assert!(tombstones.contains(&("reading_event".into(), "rev-1".into())));
        assert!(tombstones.contains(&("lookup_event".into(), "lkp-1".into())));
        assert!(tombstones.contains(&("mining_event".into(), "min-1".into())));
        assert_eq!(stats_after_cascade, (0, 0, 0));
    }

    #[tokio::test]
    async fn apply_metadata_import_preserves_gsm_sync_unit_status_and_deduplicates_tags() {
        use super::super::models::ScaffoldUnitInput;

        let dir = tempdir().expect("tempdir");
        let db = DbHandle::open(dir.path().join("import.db")).expect("open db");
        let dev = db.device_id().to_string();

        let mut initial_work = sample_work("Kino no Tabi", "LN");
        initial_work
            .extra_data
            .insert("gsm_sync".into(), "scene-42".into());

        let created = db
            .write(DbPriority::High, {
                let dev = dev.clone();
                move |conn| create_work(conn, &dev, initial_work)
            })
            .await
            .expect("create work");

        let vol1 = db
            .write(DbPriority::High, {
                let dev = dev.clone();
                let w_uid = created.work.uid.clone();
                move |conn| {
                    upsert_unit(
                        conn,
                        &dev,
                        UpsertUnitInput {
                            uid: None,
                            work_uid: w_uid,
                            unit_kind: UnitKind::Volume,
                            sort_index: 1,
                            number_label: "1".into(),
                            title: "".into(),
                            character_count: 50_000,
                            page_count: 0,
                            duration_seconds: 0,
                            cover_blob_sha256: None,
                            tracking_status: TrackingStatus::Complete,
                        },
                    )
                }
            })
            .await
            .expect("create vol1");

        let mut patch = BTreeMap::new();
        patch.insert("Source (Jiten)".into(), "https://jiten.moe/decks/media/100".into());
        patch.insert("difficulty".into(), "5/10".into()); // case-insensitive update of existing "Difficulty"

        let enriched = db
            .write(DbPriority::Normal, {
                let dev = dev.clone();
                let w_uid = created.work.uid.clone();
                move |conn| {
                    apply_metadata_import(
                        conn,
                        &dev,
                        ApplyMetadataImportInput {
                            work_uid: Some(w_uid),
                            expected_updated_at: Some(created.work.updated_at),
                            title: None,
                            variant: None,
                            category: None,
                            subcategory: None,
                            language: None,
                            description: Some("Updated Jiten synopsis".into()),
                            cover_blob_sha256: Some("a".repeat(64)),
                            character_count_target: Some(180_000),
                            unit_count_target: Some(2),
                            extra_data_patch: patch,
                            add_tags: vec![
                                CreateTagInput {
                                    namespace: TagNamespace::Genre,
                                    name: "Adventure".into(),
                                    color: "".into(),
                                },
                                CreateTagInput {
                                    namespace: TagNamespace::Genre,
                                    name: "adventure".into(), // case-insensitive duplicate
                                    color: "".into(),
                                },
                            ],
                            scaffold_units: vec![
                                ScaffoldUnitInput {
                                    unit_kind: UnitKind::Volume,
                                    sort_index: 1,
                                    number_label: "1".into(),
                                    title: "Kino Vol 1".into(),
                                    character_count: 85_000,
                                    page_count: 0,
                                    duration_seconds: 0,
                                    cover_blob_sha256: None,
                                },
                                ScaffoldUnitInput {
                                    unit_kind: UnitKind::Volume,
                                    sort_index: 2,
                                    number_label: "2".into(),
                                    title: "Kino Vol 2".into(),
                                    character_count: 95_000,
                                    page_count: 0,
                                    duration_seconds: 0,
                                    cover_blob_sha256: None,
                                },
                            ],
                        },
                    )
                }
            })
            .await
            .expect("apply metadata import");

        assert_eq!(enriched.work.description, "Updated Jiten synopsis");
        assert_eq!(enriched.work.cover_blob_sha256.as_deref(), Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"));
        assert_eq!(enriched.work.extra_data.get("gsm_sync").map(String::as_str), Some("scene-42"));
        assert_eq!(enriched.work.extra_data.get("Difficulty").map(String::as_str), Some("5/10"));
        assert_eq!(enriched.tags.len(), 1);
        assert_eq!(enriched.units.len(), 2);

        let updated_vol1 = enriched.units.iter().find(|u| u.uid == vol1.uid).unwrap();
        assert_eq!(updated_vol1.tracking_status, TrackingStatus::Complete, "existing unit status must not be reset");
        assert_eq!(updated_vol1.title, "Kino Vol 1");
        assert_eq!(updated_vol1.character_count, 85_000);
        assert_eq!(enriched.units[1].tracking_status, TrackingStatus::NotStarted);

        // Re-applying identical import must NOT bump updated_at on unchanged work or units.
        let noop_patch = BTreeMap::from([
            ("Source (Jiten)".to_string(), "https://jiten.moe/decks/media/100".to_string()),
            ("Difficulty".to_string(), "5/10".to_string()),
        ]);
        let work_uid_again = enriched.work.uid.clone();
        let noop = db
            .write(DbPriority::Normal, move |conn| {
                apply_metadata_import(
                    conn,
                    "dev1",
                    ApplyMetadataImportInput {
                        work_uid: Some(work_uid_again),
                        expected_updated_at: Some(enriched.work.updated_at),
                        title: Some("Kino no Tabi".into()),
                        variant: None,
                        category: Some(MediaCategory::Reading),
                        subcategory: None,
                        language: None,
                        description: Some("Updated Jiten synopsis".into()),
                        cover_blob_sha256: Some("a".repeat(64)),
                        character_count_target: Some(180_000),
                        unit_count_target: Some(2),
                        extra_data_patch: noop_patch,
                        add_tags: vec![],
                        scaffold_units: vec![ScaffoldUnitInput {
                            unit_kind: UnitKind::Volume,
                            sort_index: 1,
                            number_label: "1".into(),
                            title: "Kino Vol 1".into(),
                            character_count: 85_000,
                            page_count: 0,
                            duration_seconds: 0,
                            cover_blob_sha256: None,
                        }],
                    },
                )
            })
            .await
            .expect("noop re-import");
        assert_eq!(noop.work.updated_at, enriched.work.updated_at);
        assert_eq!(
            noop.units.iter().find(|u| u.uid == vol1.uid).unwrap().updated_at,
            updated_vol1.updated_at
        );
    }

    #[test]
    fn reserved_extra_data_override_resolvers_match_frontend() {
        let extra = BTreeMap::from([
            ("character count".to_string(), "120,500 chars".to_string()),
            ("Reading Speed".to_string(), "18,250 cph".to_string()),
        ]);
        assert_eq!(resolve_effective_character_target(0, &extra), 120_500);
        assert_eq!(resolve_effective_character_target(90_000, &extra), 90_000);
        assert_eq!(resolve_manual_reading_speed(&extra), Some(18_250.0));
    }

    #[tokio::test]
    async fn library_snapshot_aggregates_session_activity_metrics() {
        let dir = tempdir().expect("tempdir");
        let db = DbHandle::open(dir.path().join("kyaru.db")).expect("open db");

        let (logged_uid, unlogged_uid) = db
            .write(DbPriority::High, |conn| {
                let logged = create_work(
                    conn,
                    "dev",
                    CreateWorkInput {
                        title: "Logged Work".into(),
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
                let unlogged = create_work(
                    conn,
                    "dev",
                    CreateWorkInput {
                        title: "Unlogged Work".into(),
                        variant: "".into(),
                        category: MediaCategory::Watching,
                        subcategory: "Anime".into(),
                        status: WorkStatus::Active,
                        tracking_status: TrackingStatus::NotStarted,
                        language: "Japanese".into(),
                        description: "".into(),
                        character_count_target: 0,
                        unit_count_target: 0,
                        cover_blob_sha256: None,
                        extra_data: BTreeMap::new(),
                        tag_uids: vec![],
                    },
                )?;
                conn.execute(
                    "INSERT INTO sessions (uid, work_id, work_uid, source, category, anchor_date, date_precision, active_reading_seconds, lookup_seconds, characters_read, updated_at, updated_by_device_id)
                     VALUES ('s1', ?1, ?2, 'manual', 'Reading', '2026-10-01', 'day', 600.0, 120.0, 2500, 1000, 'dev'),
                            ('s2', ?1, ?2, 'kyaru:epub', 'Reading', '2026-11-01', 'month', 900.0, 60.0, 4000, 2000, 'dev')",
                    params![logged.work.id, logged.work.uid],
                )?;
                Ok((logged.work.uid, unlogged.work.uid))
            })
            .await
            .unwrap();

        let snap = db
            .read(|conn| {
                get_library_snapshot(
                    conn,
                    &LibrarySnapshotRequest {
                        include_archived: Some(true),
                    },
                )
            })
            .await
            .unwrap();

        let logged = snap.works.iter().find(|w| w.uid == logged_uid).unwrap();
        assert_eq!(logged.first_activity_date.as_deref(), Some("2026-10-01"));
        assert_eq!(logged.last_activity_date.as_deref(), Some("2026-11-30"));
        assert!((logged.logged_seconds - 1680.0).abs() < 1e-6);
        assert_eq!(logged.logged_characters, 6500);
        assert_eq!(logged.session_count, 2);

        let unlogged = snap.works.iter().find(|w| w.uid == unlogged_uid).unwrap();
        assert_eq!(unlogged.first_activity_date, None);
        assert_eq!(unlogged.last_activity_date, None);
        assert!((unlogged.logged_seconds - 0.0).abs() < 1e-6);
        assert_eq!(unlogged.logged_characters, 0);
        assert_eq!(unlogged.session_count, 0);
    }

    #[tokio::test]
    async fn library_ui_prefs_default_normalize_and_do_not_dirty_sync() {
        let dir = tempdir().expect("tempdir");
        let db = DbHandle::open(dir.path().join("kyaru.db")).expect("open db");

        let initial = db.read(load_library_ui_prefs).await.unwrap();
        assert_eq!(initial, LibraryUiPreferences::default());

        let sort_json = serde_json::json!({
            "keepArchivedLast": true,
            "keepOngoingFirst": false,
            "stages": [{ "id": "s1", "field": { "kind": "builtin", "field": "lastActivity" }, "direction": "desc" }]
        });
        let saved = db
            .write_internal(DbPriority::Normal, move |conn| {
                save_library_ui_prefs(
                    conn,
                    "dev",
                    &LibraryUiPreferences {
                        view_mode: "invalid".into(),
                        grid_zoom: 240,
                        include_archived: true,
                        group_by_category: true,
                        sort_config: Some(sort_json),
                    },
                )
            })
            .await
            .unwrap();
        assert_eq!(saved.view_mode, "grid");
        assert_eq!(saved.grid_zoom, 150);
        assert!(saved.include_archived);
        assert!(saved.group_by_category);

        let reloaded = db.read(load_library_ui_prefs).await.unwrap();
        assert_eq!(reloaded, saved);
        assert!(!db.is_sync_dirty());

        let clamped_low = db
            .write_internal(DbPriority::Normal, |conn| {
                save_library_ui_prefs(
                    conn,
                    "dev",
                    &LibraryUiPreferences {
                        view_mode: "list".into(),
                        grid_zoom: 20,
                        include_archived: false,
                        group_by_category: false,
                        sort_config: None,
                    },
                )
            })
            .await
            .unwrap();
        assert_eq!(clamped_low.view_mode, "list");
        assert_eq!(clamped_low.grid_zoom, 75);
    }

    #[tokio::test]
    async fn merge_works_merges_metadata_units_tags_history_and_tombstones_source() {
        let dir = tempdir().expect("tempdir");
        let db = DbHandle::open(dir.path().join("kyaru.db")).expect("open db");
        let dev = db.device_id().to_string();

        let (source_uid, target_uid, tgt_u1_uid, src_u1_uid, src_u2_uid, tag_shared_uid, tag_tgt_uid, tag_src_uid, early_created_at) = db
            .write(DbPriority::High, {
                let dev = dev.clone();
                move |conn| {
                    let tag_shared = create_tag(
                        conn,
                        &dev,
                        CreateTagInput {
                            namespace: TagNamespace::Genre,
                            name: "Fantasy".into(),
                            color: "#7c3aed".into(),
                        },
                    )?;
                    let tag_tgt = create_tag(
                        conn,
                        &dev,
                        CreateTagInput {
                            namespace: TagNamespace::Tag,
                            name: "Isekai".into(),
                            color: "#2563eb".into(),
                        },
                    )?;
                    let tag_src = create_tag(
                        conn,
                        &dev,
                        CreateTagInput {
                            namespace: TagNamespace::Tag,
                            name: "Drama".into(),
                            color: "#dc2626".into(),
                        },
                    )?;

                    let mut target_extra = BTreeMap::new();
                    target_extra.insert("Difficulty".into(), "6/10".into());
                    target_extra.insert("EmptyKey".into(), "".into());

                    let target = create_work(
                        conn,
                        &dev,
                        CreateWorkInput {
                            title: "Re:Zero".into(),
                            variant: "LN".into(),
                            category: MediaCategory::Reading,
                            subcategory: "Unknown".into(),
                            status: WorkStatus::Active,
                            tracking_status: TrackingStatus::Ongoing,
                            language: "Japanese".into(),
                            description: "   ".into(),
                            cover_blob_sha256: None,
                            character_count_target: 0,
                            unit_count_target: 0,
                            extra_data: target_extra,
                            tag_uids: vec![tag_shared.uid.clone(), tag_tgt.uid.clone()],
                        },
                    )?;

                    let mut source_extra = BTreeMap::new();
                    source_extra.insert("difficulty".into(), "9/10".into());
                    source_extra.insert("emptykey".into(), "filled-from-source".into());
                    source_extra.insert("Author".into(), "Nagatsuki".into());

                    let source = create_work(
                        conn,
                        &dev,
                        CreateWorkInput {
                            title: "Re:Zero (Dup)".into(),
                            variant: "".into(),
                            category: MediaCategory::Reading,
                            subcategory: "Light Novel".into(),
                            status: WorkStatus::Active,
                            tracking_status: TrackingStatus::Ongoing,
                            language: "Japanese".into(),
                            description: "Filled synopsis".into(),
                            cover_blob_sha256: Some("b".repeat(64)),
                            character_count_target: 240_000,
                            unit_count_target: 12,
                            extra_data: source_extra,
                            tag_uids: vec![tag_shared.uid.clone(), tag_src.uid.clone()],
                        },
                    )?;

                    let early_ts = target.work.created_at - 86_400_000;
                    conn.execute(
                        "UPDATE works SET created_at = ?1 WHERE id = ?2",
                        params![early_ts, source.work.id],
                    )?;

                    // Overlapping Vol 1 on both target and source; distinct Vol 2 only on source.
                    let tgt_u1 = upsert_unit(
                        conn,
                        &dev,
                        UpsertUnitInput {
                            uid: None,
                            work_uid: target.work.uid.clone(),
                            unit_kind: UnitKind::Volume,
                            sort_index: 3,
                            number_label: "1".into(),
                            title: "Vol 1".into(),
                            character_count: 50_000,
                            page_count: 100,
                            duration_seconds: 0,
                            cover_blob_sha256: None,
                            tracking_status: TrackingStatus::Ongoing,
                        },
                    )?;
                    let src_u1 = upsert_unit(
                        conn,
                        &dev,
                        UpsertUnitInput {
                            uid: None,
                            work_uid: source.work.uid.clone(),
                            unit_kind: UnitKind::Volume,
                            sort_index: 0,
                            number_label: "1".into(),
                            title: "Vol 1".into(),
                            character_count: 85_000,
                            page_count: 250,
                            duration_seconds: 120,
                            cover_blob_sha256: Some("c".repeat(64)),
                            tracking_status: TrackingStatus::Complete,
                        },
                    )?;
                    let src_u2 = upsert_unit(
                        conn,
                        &dev,
                        UpsertUnitInput {
                            uid: None,
                            work_uid: source.work.uid.clone(),
                            unit_kind: UnitKind::Volume,
                            sort_index: 1,
                            number_label: "2".into(),
                            title: "Vol 2".into(),
                            character_count: 90_000,
                            page_count: 280,
                            duration_seconds: 0,
                            cover_blob_sha256: None,
                            tracking_status: TrackingStatus::NotStarted,
                        },
                    )?;

                    conn.execute(
                        "UPDATE units SET reader_progress_json = ?1 WHERE id = ?2",
                        params![
                            r#"{"schemaVersion":1,"percentComplete":0.2,"updatedAt":1000}"#,
                            tgt_u1.id
                        ],
                    )?;
                    conn.execute(
                        "UPDATE units SET media_asset_uri = ?1, media_asset_sha256 = ?2, reader_progress_json = ?3 WHERE id = ?4",
                        params![
                            "/books/rezero_v1.epub",
                            "d".repeat(64),
                            r#"{"schemaVersion":1,"percentComplete":0.75,"updatedAt":5000}"#,
                            src_u1.id
                        ],
                    )?;

                    // Milestones on source (one on overlapping unit, one on distinct unit).
                    conn.execute(
                        "INSERT INTO milestones (uid, work_id, work_uid, unit_uid, name, duration_minutes, characters, date, updated_at, updated_by_device_id)
                         VALUES ('ms-1', ?1, ?2, ?3, 'Finished Vol 1', 120, 85000, '2026-11-10', 100, 'dev'),
                                ('ms-2', ?1, ?2, ?4, 'Started Vol 2', 30, 10000, '2026-11-11', 101, 'dev')",
                        params![source.work.id, source.work.uid, src_u1.uid, src_u2.uid],
                    )?;

                    // Sessions on source (one on overlapping unit, one on distinct unit).
                    conn.execute(
                        "INSERT INTO sessions (uid, work_id, work_uid, unit_id, unit_uid, source, category, anchor_date, date_precision, active_reading_seconds, characters_read, updated_at, updated_by_device_id)
                         VALUES ('sess-src-1', ?1, ?2, ?3, ?4, 'kyaru:epub', 'Reading', '2026-11-10', 'day', 1800.0, 5000, 100, 'dev'),
                                ('sess-src-2', ?1, ?2, ?5, ?6, 'kyaru:epub', 'Reading', '2026-11-11', 'day', 900.0, 2500, 101, 'dev')",
                        params![
                            source.work.id,
                            source.work.uid,
                            src_u1.id,
                            src_u1.uid,
                            src_u2.id,
                            src_u2.uid
                        ],
                    )?;

                    // Word + reading/lookup/mining events on source.
                    conn.execute(
                        "INSERT INTO words (headword, reading, first_seen_work_id) VALUES ('異世界', 'いせかい', ?1)",
                        params![source.work.id],
                    )?;
                    let word_id = conn.last_insert_rowid();

                    conn.execute(
                        "INSERT INTO reading_events (uid, session_uid, work_id, unit_id, timestamp_ms, logical_date, raw_text, cleaned_char_count)
                         VALUES ('rev-src-1', 'sess-src-1', ?1, ?2, 1000, '2026-11-10', '異世界転生', 5)",
                        params![source.work.id, src_u1.id],
                    )?;
                    conn.execute(
                        "INSERT INTO word_occurrences (word_id, reading_event_uid, occurrence_count)
                         VALUES (?1, 'rev-src-1', 3)",
                        params![word_id],
                    )?;
                    conn.execute(
                        "INSERT INTO lookup_events (uid, session_uid, work_id, unit_id, reading_event_uid, word_id, headword, timestamp_ms, logical_date)
                         VALUES ('lkp-src-1', 'sess-src-1', ?1, ?2, 'rev-src-1', ?3, '異世界', 1001, '2026-11-10')",
                        params![source.work.id, src_u1.id, word_id],
                    )?;
                    conn.execute(
                        "INSERT INTO mining_events (uid, session_uid, work_id, unit_id, reading_event_uid, lookup_event_uid, word_id, headword, timestamp_ms, logical_date)
                         VALUES ('min-src-1', 'sess-src-2', ?1, ?2, 'rev-src-1', 'lkp-src-1', ?3, '異世界', 1002, '2026-11-12')",
                        params![source.work.id, src_u2.id, word_id],
                    )?;

                    // Pre-existing rollups for source dates to verify invalidation.
                    conn.execute(
                        "INSERT INTO daily_rollups (logical_date, rollup_config_hash, updated_at_ms)
                         VALUES ('2026-11-10', 'h', 1), ('2026-11-12', 'h', 1)",
                        [],
                    )?;
                    conn.execute(
                        "INSERT INTO work_daily_rollups (logical_date, work_id, unit_id_or_zero, category, chars_read)
                         VALUES ('2026-11-10', ?1, 0, 'Reading', 5000)",
                        params![source.work.id],
                    )?;

                    Ok((
                        source.work.uid,
                        target.work.uid,
                        tgt_u1.uid,
                        src_u1.uid,
                        src_u2.uid,
                        tag_shared.uid,
                        tag_tgt.uid,
                        tag_src.uid,
                        early_ts,
                    ))
                }
            })
            .await
            .expect("seed works for merge");

        // Self-merge must fail with Validation.
        let self_err = db
            .write(DbPriority::High, {
                let dev = dev.clone();
                let uid = target_uid.clone();
                move |conn| {
                    merge_works(
                        conn,
                        &dev,
                        MergeWorksInput {
                            source_work_uid: uid.clone(),
                            target_work_uid: uid,
                        },
                    )
                }
            })
            .await;
        assert!(matches!(self_err, Err(DbError::Validation(_))));

        // Merge source into target (with surrounding whitespace to verify trimming).
        let res = db
            .write(DbPriority::High, {
                let dev = dev.clone();
                let s_uid = source_uid.clone();
                let t_uid = target_uid.clone();
                move |conn| {
                    merge_works(
                        conn,
                        &dev,
                        MergeWorksInput {
                            source_work_uid: format!("  {s_uid}  "),
                            target_work_uid: format!(" {t_uid} "),
                        },
                    )
                }
            })
            .await
            .expect("merge works");

        assert_eq!(res.merged_source_work_uid, source_uid);
        assert_eq!(res.moved_units, 1);
        assert_eq!(res.merged_units, 1);
        assert_eq!(res.moved_sessions, 2);
        assert_eq!(res.moved_milestones, 2);
        assert_eq!(res.moved_events, 3);
        assert_eq!(res.added_tags, 1);

        // Metadata merged non-destructively onto target.
        let w = &res.target_work.work;
        assert_eq!(w.uid, target_uid);
        assert_eq!(w.description, "Filled synopsis");
        assert_eq!(w.cover_blob_sha256.as_deref(), Some("b".repeat(64).as_str()));
        assert_eq!(w.character_count_target, 240_000);
        assert_eq!(w.unit_count_target, 12);
        assert_eq!(w.subcategory, "Light Novel");
        assert_eq!(w.created_at, early_created_at);
        assert_eq!(w.extra_data.get("Difficulty").map(String::as_str), Some("6/10"));
        assert_eq!(
            w.extra_data.get("EmptyKey").map(String::as_str),
            Some("filled-from-source")
        );
        assert_eq!(w.extra_data.get("Author").map(String::as_str), Some("Nagatsuki"));
        assert_eq!(w.extra_data.len(), 3);

        // Tags unioned cleanly.
        let tag_uids: HashSet<&str> = res.target_work.tags.iter().map(|t| t.uid.as_str()).collect();
        assert_eq!(tag_uids.len(), 3);
        assert!(tag_uids.contains(tag_shared_uid.as_str()));
        assert!(tag_uids.contains(tag_tgt_uid.as_str()));
        assert!(tag_uids.contains(tag_src_uid.as_str()));

        // Units: merged Vol 1 + moved Vol 2 appended after target's sort_index.
        assert_eq!(res.target_work.units.len(), 2);
        let merged_v1 = res
            .target_work
            .units
            .iter()
            .find(|u| u.uid == tgt_u1_uid)
            .expect("merged vol 1");
        assert_eq!(merged_v1.character_count, 85_000);
        assert_eq!(merged_v1.page_count, 250);
        assert_eq!(merged_v1.duration_seconds, 120);
        assert_eq!(
            merged_v1.cover_blob_sha256.as_deref(),
            Some("c".repeat(64).as_str())
        );
        assert_eq!(
            merged_v1.media_asset_uri.as_deref(),
            Some("/books/rezero_v1.epub")
        );
        assert_eq!(
            merged_v1.media_asset_sha256.as_deref(),
            Some("d".repeat(64).as_str())
        );
        let merged_prog = crate::media_assets::parse_unit_progress(&merged_v1.reader_progress_json);
        assert_eq!(merged_prog.updated_at, 5000);
        assert!((merged_prog.percent_complete - 0.75).abs() < 1e-6);

        let moved_v2 = res
            .target_work
            .units
            .iter()
            .find(|u| u.uid == src_u2_uid)
            .expect("moved vol 2");
        assert_eq!(moved_v2.work_uid, target_uid);
        assert_eq!(moved_v2.sort_index, 4);

        // Source work is deleted & tombstoned, child telemetry & words repointed, rollups invalidated.
        let source_lookup = db
            .read({
                let s_uid = source_uid.clone();
                move |conn| get_work_detail(conn, &s_uid)
            })
            .await;
        assert!(matches!(source_lookup, Err(DbError::NotFound(_))));

        let target_id = res.target_work.work.id;
        let tgt_u1_id = merged_v1.id;
        let moved_v2_id = moved_v2.id;
        db.read(move |conn| {
            let tombstones: Vec<(String, String)> = {
                let mut stmt = conn.prepare(
                    "SELECT entity_kind, entity_uid FROM sync_tombstones",
                )?;
                let rows = stmt
                    .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                    .collect::<Result<Vec<_>, _>>()?;
                rows
            };
            assert!(tombstones.contains(&("work".into(), source_uid.clone())));
            assert!(tombstones.contains(&("unit".into(), src_u1_uid.clone())));
            assert!(!tombstones.contains(&("unit".into(), src_u2_uid.clone())));
            assert!(!tombstones.iter().any(|(k, _)| k == "session" || k == "reading_event"));

            let s1: (i64, String, Option<i64>, Option<String>) = conn.query_row(
                "SELECT work_id, work_uid, unit_id, unit_uid FROM sessions WHERE uid = 'sess-src-1'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )?;
            assert_eq!(s1, (target_id, target_uid.clone(), Some(tgt_u1_id), Some(tgt_u1_uid.clone())));

            let s2: (i64, String, Option<i64>, Option<String>) = conn.query_row(
                "SELECT work_id, work_uid, unit_id, unit_uid FROM sessions WHERE uid = 'sess-src-2'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )?;
            assert_eq!(s2, (target_id, target_uid.clone(), Some(moved_v2_id), Some(src_u2_uid.clone())));

            let ms1: (i64, String, Option<String>) = conn.query_row(
                "SELECT work_id, work_uid, unit_uid FROM milestones WHERE uid = 'ms-1'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?;
            assert_eq!(ms1, (target_id, target_uid.clone(), Some(tgt_u1_uid.clone())));

            let ms2: (i64, String, Option<String>) = conn.query_row(
                "SELECT work_id, work_uid, unit_uid FROM milestones WHERE uid = 'ms-2'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?;
            assert_eq!(ms2, (target_id, target_uid.clone(), Some(src_u2_uid.clone())));

            let rev: (i64, Option<i64>) = conn.query_row(
                "SELECT work_id, unit_id FROM reading_events WHERE uid = 'rev-src-1'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            assert_eq!(rev, (target_id, Some(tgt_u1_id)));

            let lkp: (i64, Option<i64>) = conn.query_row(
                "SELECT work_id, unit_id FROM lookup_events WHERE uid = 'lkp-src-1'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            assert_eq!(lkp, (target_id, Some(tgt_u1_id)));

            let min_ev: (i64, Option<i64>) = conn.query_row(
                "SELECT work_id, unit_id FROM mining_events WHERE uid = 'min-src-1'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            assert_eq!(min_ev, (target_id, Some(moved_v2_id)));

            let first_seen_work: Option<i64> = conn.query_row(
                "SELECT first_seen_work_id FROM words WHERE headword = '異世界'",
                [],
                |r| r.get(0),
            )?;
            assert_eq!(first_seen_work, Some(target_id));

            let stats: (i64, i64, i64) = conn.query_row(
                "SELECT occurrence_count, lookup_count, mined_count FROM word_stats_cache LIMIT 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?;
            assert_eq!(stats, (3, 1, 1));

            let remaining_rollups: i64 = conn.query_row(
                "SELECT COUNT(*) FROM daily_rollups WHERE logical_date IN ('2026-11-10', '2026-11-12')",
                [],
                |r| r.get(0),
            )?;
            assert_eq!(remaining_rollups, 0);
            Ok(())
        })
        .await
        .expect("verify merged db rows");
    }

    #[tokio::test]
    async fn merge_works_preserves_gsm_sync_aliases_transitively_and_canonically() {
        let dir = tempdir().expect("tempdir");
        let db = DbHandle::open(dir.path().join("kyaru.db")).expect("open db");
        let dev = db.device_id().to_string();

        let (w1_uid, w2_uid, w3_uid, w4_uid, w5_uid, w6_uid) = db
            .write(DbPriority::High, {
                let dev = dev.clone();
                move |conn| {
                    let make = |title: &str, extra: BTreeMap<String, String>| CreateWorkInput {
                        title: title.into(),
                        variant: "".into(),
                        category: MediaCategory::Playing,
                        subcategory: "Visual Novel".into(),
                        status: WorkStatus::Active,
                        tracking_status: TrackingStatus::Ongoing,
                        language: "Japanese".into(),
                        description: "".into(),
                        cover_blob_sha256: None,
                        character_count_target: 0,
                        unit_count_target: 0,
                        extra_data: extra,
                        tag_uids: vec![],
                    };

                    let w1 = create_work(
                        conn,
                        &dev,
                        make(
                            "VN Primary",
                            BTreeMap::from([(
                                "gsm_sync".into(),
                                r#"{"key":"k1","source":"s1"}"#.into(),
                            )]),
                        ),
                    )?;
                    let w2 = create_work(
                        conn,
                        &dev,
                        make(
                            "VN Dup Two",
                            BTreeMap::from([(
                                "GSM_Sync".into(),
                                r#"{"key":"k2","source":"s2"}"#.into(),
                            )]),
                        ),
                    )?;
                    let w3 = create_work(
                        conn,
                        &dev,
                        make(
                            "VN Dup Three",
                            BTreeMap::from([
                                ("gsm_sync".into(), r#"{"key":"k3","source":"s3"}"#.into()),
                                (
                                    "GSM_SYNC_ALIASES".into(),
                                    serde_json::to_string(&vec![
                                        r#"{"source": "s2", "key": "k2"}"#,
                                        r#"{"key":"k4","source":"s4"}"#,
                                    ])
                                    .unwrap(),
                                ),
                            ]),
                        ),
                    )?;
                    // Canonical duplicate of w1's primary + empty aliases
                    let w4 = create_work(
                        conn,
                        &dev,
                        make(
                            "VN Canonical Dup",
                            BTreeMap::from([
                                (
                                    "gsm_sync".into(),
                                    r#" { "source" : "s1" , "key" : "k1" } "#.into(),
                                ),
                                ("gsm_sync_aliases".into(), "[]".into()),
                            ]),
                        ),
                    )?;
                    // Target without gsm_sync adopting source's primary & stripping empty alias list
                    let w5 = create_work(
                        conn,
                        &dev,
                        make(
                            "VN No GSM Yet",
                            BTreeMap::from([("gsm_sync_aliases".into(), "[]".into())]),
                        ),
                    )?;
                    let w6 = create_work(
                        conn,
                        &dev,
                        make(
                            "VN Adoptee",
                            BTreeMap::from([(
                                "gsm_sync".into(),
                                r#"{"key":"k6","source":"s6"}"#.into(),
                            )]),
                        ),
                    )?;

                    Ok((
                        w1.work.uid,
                        w2.work.uid,
                        w3.work.uid,
                        w4.work.uid,
                        w5.work.uid,
                        w6.work.uid,
                    ))
                }
            })
            .await
            .expect("seed works");

        // 1. Merge w2 into w1: keeps w1 primary, stores w2 primary in gsm_sync_aliases.
        let m1 = db
            .write(DbPriority::High, {
                let dev = dev.clone();
                let s = w2_uid.clone();
                let t = w1_uid.clone();
                move |conn| {
                    merge_works(
                        conn,
                        &dev,
                        MergeWorksInput {
                            source_work_uid: s,
                            target_work_uid: t,
                        },
                    )
                }
            })
            .await
            .expect("merge w2 -> w1");
        assert_eq!(
            m1.target_work.work.extra_data.get(GSM_SYNC_KEY).map(String::as_str),
            Some(r#"{"key":"k1","source":"s1"}"#)
        );
        let aliases_1 = extract_gsm_sync_aliases(&m1.target_work.work.extra_data);
        assert_eq!(aliases_1, vec![r#"{"key":"k2","source":"s2"}"#]);

        // 2. Transitive 3-way merge (w3 -> w1): keeps k1 primary, deduplicates canonical k2, adds k3 & k4.
        let m2 = db
            .write(DbPriority::High, {
                let dev = dev.clone();
                let s = w3_uid.clone();
                let t = w1_uid.clone();
                move |conn| {
                    merge_works(
                        conn,
                        &dev,
                        MergeWorksInput {
                            source_work_uid: s,
                            target_work_uid: t,
                        },
                    )
                }
            })
            .await
            .expect("merge w3 -> w1");
        assert_eq!(
            m2.target_work.work.extra_data.get(GSM_SYNC_KEY).map(String::as_str),
            Some(r#"{"key":"k1","source":"s1"}"#)
        );
        let aliases_2 = extract_gsm_sync_aliases(&m2.target_work.work.extra_data);
        assert_eq!(
            aliases_2,
            vec![
                r#"{"key":"k2","source":"s2"}"#,
                r#"{"key":"k3","source":"s3"}"#,
                r#"{"key":"k4","source":"s4"}"#,
            ]
        );

        // 3. Canonical JSON duplicate of primary (w4 -> w1): no duplicate alias added.
        let m3 = db
            .write(DbPriority::High, {
                let dev = dev.clone();
                let s = w4_uid.clone();
                let t = w1_uid.clone();
                move |conn| {
                    merge_works(
                        conn,
                        &dev,
                        MergeWorksInput {
                            source_work_uid: s,
                            target_work_uid: t,
                        },
                    )
                }
            })
            .await
            .expect("merge w4 -> w1");
        assert_eq!(
            m3.target_work.work.extra_data.get(GSM_SYNC_KEY).map(String::as_str),
            Some(r#"{"key":"k1","source":"s1"}"#)
        );
        assert_eq!(
            extract_gsm_sync_aliases(&m3.target_work.work.extra_data),
            aliases_2
        );

        // 4. Target without primary adopts source's primary and removes empty gsm_sync_aliases.
        let m4 = db
            .write(DbPriority::High, {
                let dev = dev.clone();
                let s = w6_uid.clone();
                let t = w5_uid.clone();
                move |conn| {
                    merge_works(
                        conn,
                        &dev,
                        MergeWorksInput {
                            source_work_uid: s,
                            target_work_uid: t,
                        },
                    )
                }
            })
            .await
            .expect("merge w6 -> w5");
        assert_eq!(
            m4.target_work.work.extra_data.get(GSM_SYNC_KEY).map(String::as_str),
            Some(r#"{"key":"k6","source":"s6"}"#)
        );
        assert!(!m4.target_work.work.extra_data.contains_key(GSM_SYNC_ALIASES_KEY));
    }

    #[tokio::test]
    async fn merge_works_preserves_all_distinct_epub_books_when_linking_into_series() {
        let dir = tempdir().expect("tempdir");
        let db = DbHandle::open(dir.path().join("kyaru.db")).expect("open db");
        let dev = db.device_id().to_string();

        let prog1 = r#"{"schemaVersion":1,"activeSurface":"epub","percentComplete":100,"updatedAt":1000,"epub":{"bookmark":{"chapterIndex":12,"progress":1.0,"characterCount":95000},"highlights":[{"id":"h1","text":"異世界転生","color":"yellow","note":"vol1 note"}]}}"#;
        let prog2 = r#"{"schemaVersion":1,"activeSurface":"epub","percentComplete":45,"updatedAt":2000,"epub":{"bookmark":{"chapterIndex":5,"progress":0.45,"characterCount":41000},"highlights":[{"id":"h2","text":"魔術の修行","color":"blue","note":"vol2 note"}]}}"#;
        let prog3 = r#"{"schemaVersion":1,"activeSurface":"epub","percentComplete":10,"updatedAt":3000,"epub":{"bookmark":{"chapterIndex":1,"progress":0.1,"characterCount":9000},"highlights":[{"id":"h3","text":"旅立ち","color":"green","note":"vol3 note"}]}}"#;

        let (w1_uid, w2_uid, w3_uid, u1_uid, u2_uid, u3_uid) = db
            .write(DbPriority::High, {
                let dev = dev.clone();
                move |conn| {
                    let seed_book = |conn: &mut Connection,
                                     title: &str,
                                     cover_char: &str,
                                     uri: &str,
                                     sha_char: &str,
                                     prog: &str,
                                     gsm_key: &str|
                     -> Result<(String, String), DbError> {
                        let work = create_work(
                            conn,
                            &dev,
                            CreateWorkInput {
                                title: title.into(),
                                variant: "".into(),
                                category: MediaCategory::Reading,
                                subcategory: "Light Novel".into(),
                                status: WorkStatus::Active,
                                tracking_status: TrackingStatus::Ongoing,
                                language: "Japanese".into(),
                                description: "".into(),
                                cover_blob_sha256: Some(cover_char.repeat(64)),
                                character_count_target: 95_000,
                                unit_count_target: 1,
                                extra_data: BTreeMap::from([(
                                    "gsm_sync".into(),
                                    format!(r#"{{"key":"{gsm_key}","source":"epub"}}"#),
                                )]),
                                tag_uids: vec![],
                            },
                        )?;
                        let unit = upsert_unit(
                            conn,
                            &dev,
                            UpsertUnitInput {
                                uid: None,
                                work_uid: work.work.uid.clone(),
                                unit_kind: UnitKind::Volume,
                                sort_index: 0,
                                number_label: "Vol. 1".into(),
                                title: "".into(),
                                character_count: 95_000,
                                page_count: 0,
                                duration_seconds: 0,
                                cover_blob_sha256: None,
                                tracking_status: TrackingStatus::Ongoing,
                            },
                        )?;
                        conn.execute(
                            "UPDATE units
                             SET media_asset_uri = ?1, media_asset_sha256 = ?2, reader_progress_json = ?3
                             WHERE id = ?4",
                            params![uri, sha_char.repeat(64), prog, unit.id],
                        )?;
                        Ok((work.work.uid, unit.uid))
                    };

                    let (w1, u1) = seed_book(
                        conn,
                        "無職転生 1",
                        "1",
                        "managed://mushoku_1.epub",
                        "a",
                        prog1,
                        "mushoku-1",
                    )?;
                    let (w2, u2) = seed_book(
                        conn,
                        "無職転生 2",
                        "2",
                        "managed://mushoku_2.epub",
                        "b",
                        prog2,
                        "mushoku-2",
                    )?;
                    let (w3, u3) = seed_book(
                        conn,
                        "無職転生 3",
                        "3",
                        "managed://mushoku_3.epub",
                        "c",
                        prog3,
                        "mushoku-3",
                    )?;
                    Ok((w1, w2, w3, u1, u2, u3))
                }
            })
            .await
            .expect("seed 3 separately imported EPUB books");

        // Merge Book 2 into Book 1
        let m1 = db
            .write(DbPriority::High, {
                let dev = dev.clone();
                let s = w2_uid.clone();
                let t = w1_uid.clone();
                move |conn| {
                    merge_works(
                        conn,
                        &dev,
                        MergeWorksInput {
                            source_work_uid: s,
                            target_work_uid: t,
                        },
                    )
                }
            })
            .await
            .expect("merge book 2 into book 1");
        assert_eq!(m1.moved_units, 1);
        assert_eq!(m1.merged_units, 0);
        assert_eq!(m1.target_work.units.len(), 2);

        // Merge Book 3 into Book 1
        let m2 = db
            .write(DbPriority::High, {
                let dev = dev.clone();
                let s = w3_uid.clone();
                let t = w1_uid.clone();
                move |conn| {
                    merge_works(
                        conn,
                        &dev,
                        MergeWorksInput {
                            source_work_uid: s,
                            target_work_uid: t,
                        },
                    )
                }
            })
            .await
            .expect("merge book 3 into book 1");
        assert_eq!(m2.moved_units, 1);
        assert_eq!(m2.merged_units, 0);

        let units = &m2.target_work.units;
        assert_eq!(units.len(), 3, "all 3 distinct EPUB books must be preserved");

        let by_uid = |uid: &str| {
            units
                .iter()
                .find(|u| u.uid == uid)
                .unwrap_or_else(|| panic!("missing unit {uid}"))
        };

        let unit1 = by_uid(&u1_uid);
        let unit2 = by_uid(&u2_uid);
        let unit3 = by_uid(&u3_uid);

        // All 3 media files, hashes, and progress/highlights preserved verbatim
        assert_eq!(unit1.media_asset_uri.as_deref(), Some("managed://mushoku_1.epub"));
        assert_eq!(unit2.media_asset_uri.as_deref(), Some("managed://mushoku_2.epub"));
        assert_eq!(unit3.media_asset_uri.as_deref(), Some("managed://mushoku_3.epub"));
        assert_eq!(unit1.media_asset_sha256.as_deref(), Some("a".repeat(64).as_str()));
        assert_eq!(unit2.media_asset_sha256.as_deref(), Some("b".repeat(64).as_str()));
        assert_eq!(unit3.media_asset_sha256.as_deref(), Some("c".repeat(64).as_str()));
        assert_eq!(unit1.reader_progress_json, prog1);
        assert_eq!(unit2.reader_progress_json, prog2);
        assert_eq!(unit3.reader_progress_json, prog3);

        // Readable unit titles preserved and non-colliding volume labels assigned
        assert_eq!(unit1.title, "無職転生 1");
        assert_eq!(unit2.title, "無職転生 2");
        assert_eq!(unit3.title, "無職転生 3");
        assert_eq!(unit1.number_label, "Vol. 1");
        assert_eq!(unit2.number_label, "Vol. 2");
        assert_eq!(unit3.number_label, "Vol. 3");
        assert!(unit1.sort_index < unit2.sort_index && unit2.sort_index < unit3.sort_index);

        // Single-unit covers preserved on moved volumes & series keeps target cover
        assert_eq!(
            m2.target_work.work.cover_blob_sha256.as_deref(),
            Some("1".repeat(64).as_str())
        );
        assert_eq!(unit2.cover_blob_sha256.as_deref(), Some("2".repeat(64).as_str()));
        assert_eq!(unit3.cover_blob_sha256.as_deref(), Some("3".repeat(64).as_str()));

        // GSM sync primary + aliases preserved across all 3 books
        assert_eq!(
            m2.target_work.work.extra_data.get(GSM_SYNC_KEY).map(String::as_str),
            Some(r#"{"key":"mushoku-1","source":"epub"}"#)
        );
        let aliases = extract_gsm_sync_aliases(&m2.target_work.work.extra_data);
        assert_eq!(
            aliases,
            vec![
                r#"{"key":"mushoku-2","source":"epub"}"#,
                r#"{"key":"mushoku-3","source":"epub"}"#,
            ]
        );
    }

    #[tokio::test]
    async fn merge_works_preserves_distinct_uri_without_sha_and_coalesces_same_sha() {
        let dir = tempdir().expect("tempdir");
        let db = DbHandle::open(dir.path().join("kyaru.db")).expect("open db");
        let dev = db.device_id().to_string();

        let (wa_uid, wb_uid, wc_uid, wd_uid) = db
            .write(DbPriority::High, {
                let dev = dev.clone();
                move |conn| {
                    let make = |conn: &mut Connection,
                                title: &str,
                                uri: &str,
                                sha: Option<String>,
                                prog: &str|
                     -> Result<String, DbError> {
                        let w = create_work(
                            conn,
                            &dev,
                            CreateWorkInput {
                                title: title.into(),
                                variant: "".into(),
                                category: MediaCategory::Reading,
                                subcategory: "Manga".into(),
                                status: WorkStatus::Active,
                                tracking_status: TrackingStatus::Ongoing,
                                language: "Japanese".into(),
                                description: "".into(),
                                cover_blob_sha256: None,
                                character_count_target: 0,
                                unit_count_target: 1,
                                extra_data: BTreeMap::new(),
                                tag_uids: vec![],
                            },
                        )?;
                        let u = upsert_unit(
                            conn,
                            &dev,
                            UpsertUnitInput {
                                uid: None,
                                work_uid: w.work.uid.clone(),
                                unit_kind: UnitKind::Volume,
                                sort_index: 0,
                                number_label: "1".into(),
                                title: "Same Generic Title".into(),
                                character_count: 0,
                                page_count: 180,
                                duration_seconds: 0,
                                cover_blob_sha256: None,
                                tracking_status: TrackingStatus::Ongoing,
                            },
                        )?;
                        conn.execute(
                            "UPDATE units
                             SET media_asset_uri = ?1, media_asset_sha256 = ?2, reader_progress_json = ?3
                             WHERE id = ?4",
                            params![uri, sha, prog, u.id],
                        )?;
                        Ok(w.work.uid)
                    };

                    let wa = make(conn, "Manga A", "/manga/vol1.cbz", None, r#"{"schemaVersion":1,"percentComplete":20,"updatedAt":100}"#)?;
                    let wb = make(conn, "Manga B", "/manga/vol2.cbz", None, r#"{"schemaVersion":1,"percentComplete":60,"updatedAt":200}"#)?;
                    let same_sha = "f".repeat(64);
                    let wc = make(conn, "Same Copy A", "/manga/copy1.cbz", Some(same_sha.clone()), r#"{"schemaVersion":1,"percentComplete":15,"updatedAt":100}"#)?;
                    let wd = make(conn, "Same Copy B", "/manga/copy2.cbz", Some(same_sha), r#"{"schemaVersion":1,"percentComplete":85,"updatedAt":500}"#)?;
                    Ok((wa, wb, wc, wd))
                }
            })
            .await
            .expect("seed works");

        // Distinct URIs without SHA -> MUST NOT coalesce
        let res_distinct = db
            .write(DbPriority::High, {
                let dev = dev.clone();
                move |conn| {
                    merge_works(
                        conn,
                        &dev,
                        MergeWorksInput {
                            source_work_uid: wb_uid,
                            target_work_uid: wa_uid,
                        },
                    )
                }
            })
            .await
            .expect("merge distinct uri works");
        assert_eq!(res_distinct.moved_units, 1);
        assert_eq!(res_distinct.merged_units, 0);
        assert_eq!(res_distinct.target_work.units.len(), 2);
        let uris: HashSet<_> = res_distinct
            .target_work
            .units
            .iter()
            .filter_map(|u| u.media_asset_uri.as_deref())
            .collect();
        assert!(uris.contains("/manga/vol1.cbz"));
        assert!(uris.contains("/manga/vol2.cbz"));
        let labels: Vec<_> = res_distinct
            .target_work
            .units
            .iter()
            .map(|u| u.number_label.as_str())
            .collect();
        assert_eq!(labels, vec!["1", "2"]);

        // Identical SHA -> coalesces into 1 unit and keeps richer progress
        let res_same = db
            .write(DbPriority::High, {
                let dev = dev.clone();
                move |conn| {
                    merge_works(
                        conn,
                        &dev,
                        MergeWorksInput {
                            source_work_uid: wd_uid,
                            target_work_uid: wc_uid,
                        },
                    )
                }
            })
            .await
            .expect("merge identical sha works");
        assert_eq!(res_same.moved_units, 0);
        assert_eq!(res_same.merged_units, 1);
        assert_eq!(res_same.target_work.units.len(), 1);
        let prog = crate::media_assets::parse_unit_progress(
            &res_same.target_work.units[0].reader_progress_json,
        );
        assert_eq!(prog.updated_at, 500);
        assert!((prog.percent_complete - 85.0).abs() < 1e-6);
    }
}

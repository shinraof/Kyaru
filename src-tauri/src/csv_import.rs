use std::collections::{BTreeMap, HashMap, HashSet};

use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::db::library::normalize_and_serialize_extra_data;
use crate::db::models::{MediaCategory, TagNamespace, TrackingStatus, WorkStatus};
use crate::db::DbError;

const CSV_HEADERS: [&str; 12] = [
    "title",
    "variant",
    "category",
    "subcategory",
    "status",
    "tracking_status",
    "language",
    "description",
    "character_count_target",
    "unit_count_target",
    "tags",
    "extra_data",
];

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CsvExportResponse {
    pub filename: String,
    pub mime_type: String,
    pub row_count: usize,
    pub content: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct MediaCsvWorkFields {
    pub category: MediaCategory,
    pub subcategory: String,
    pub status: WorkStatus,
    pub tracking_status: TrackingStatus,
    pub language: String,
    pub description: String,
    pub character_count_target: i64,
    pub unit_count_target: i64,
    pub tags: Vec<String>,
    pub extra_data: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaCsvNewRow {
    pub row_index: usize,
    pub title: String,
    pub variant: String,
    pub review_token: String,
    pub incoming: MediaCsvWorkFields,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaCsvConflict {
    pub row_index: usize,
    pub title: String,
    pub variant: String,
    pub review_token: String,
    pub existing: MediaCsvWorkFields,
    pub incoming: MediaCsvWorkFields,
    pub differing_fields: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaCsvAnalysis {
    pub total_rows: usize,
    pub unchanged_count: usize,
    pub new_rows: Vec<MediaCsvNewRow>,
    pub conflicts: Vec<MediaCsvConflict>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MediaCsvAction {
    Create,
    Overwrite,
    MergeNonEmpty,
    KeepExisting,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaCsvImportSelection {
    pub title: String,
    #[serde(default)]
    pub variant: String,
    pub review_token: String,
    pub action: MediaCsvAction,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaCsvApplyRequest {
    pub csv_content: String,
    pub selections: Vec<MediaCsvImportSelection>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaCsvApplyResult {
    pub created_count: usize,
    pub overwritten_count: usize,
    pub merged_count: usize,
    pub kept_count: usize,
}

#[derive(Debug, Clone)]
struct ParsedCsvRow {
    row_index: usize,
    title: String,
    variant: String,
    fields: MediaCsvWorkFields,
}

#[derive(Debug, Clone)]
struct ExistingWorkSnapshot {
    id: i64,
    title: String,
    variant: String,
    fields: MediaCsvWorkFields,
    updated_at: i64,
}

fn normalize_language_label(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return "Japanese".to_string();
    }
    if trimmed.len() > 1
        && trimmed
            .chars()
            .all(|c| !c.is_ascii_alphabetic() || c.is_ascii_uppercase())
    {
        let mut chars = trimmed.chars();
        if let Some(first) = chars.next() {
            let mut out = String::with_capacity(trimmed.len());
            out.push(first.to_ascii_uppercase());
            for ch in chars {
                out.push(ch.to_ascii_lowercase());
            }
            return out;
        }
    }
    trimmed.to_string()
}

fn parse_tracking_status_ci(raw: &str) -> Result<TrackingStatus, DbError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(TrackingStatus::Ongoing);
    }
    match trimmed.to_ascii_lowercase().as_str() {
        "ongoing" | "active" | "in progress" | "in_progress" => Ok(TrackingStatus::Ongoing),
        "complete" | "completed" => Ok(TrackingStatus::Complete),
        "paused" => Ok(TrackingStatus::Paused),
        "dropped" => Ok(TrackingStatus::Dropped),
        "not started" | "not_started" | "planned" => Ok(TrackingStatus::NotStarted),
        "untracked" => Ok(TrackingStatus::Untracked),
        _ => Err(DbError::Validation(format!(
            "Unknown tracking status '{trimmed}'"
        ))),
    }
}

/// Maps the CSV `status` (and optional `tracking_status`) column.
/// Supports both Kyaru native values (`active`/`archived`) and Kechimochi/GSM
/// tracking statuses (`Ongoing`, `Complete`, `Planned`, `Paused`, `Dropped`, etc.).
fn parse_status_and_tracking(
    raw_status: &str,
    raw_tracking: &str,
) -> Result<(WorkStatus, TrackingStatus), DbError> {
    let trimmed = raw_status.trim();
    let lower = trimmed.to_ascii_lowercase();
    let explicit_tracking = !raw_tracking.trim().is_empty();

    let (work_status, inferred_tracking) = if trimmed.is_empty() {
        (WorkStatus::Active, None)
    } else {
        match lower.as_str() {
            "active" => (WorkStatus::Active, None),
            "archived" => (WorkStatus::Archived, None),
            "ongoing" | "in progress" | "in_progress" => {
                (WorkStatus::Active, Some(TrackingStatus::Ongoing))
            }
            "complete" | "completed" => (WorkStatus::Active, Some(TrackingStatus::Complete)),
            "paused" => (WorkStatus::Active, Some(TrackingStatus::Paused)),
            "dropped" => (WorkStatus::Active, Some(TrackingStatus::Dropped)),
            "not started" | "not_started" | "planned" => {
                (WorkStatus::Active, Some(TrackingStatus::NotStarted))
            }
            "untracked" => (WorkStatus::Active, Some(TrackingStatus::Untracked)),
            _ => {
                return Err(DbError::Validation(format!(
                    "Unknown work status '{trimmed}'"
                )));
            }
        }
    };

    let tracking_status = if explicit_tracking {
        parse_tracking_status_ci(raw_tracking)?
    } else {
        inferred_tracking.unwrap_or(TrackingStatus::Ongoing)
    };

    Ok((work_status, tracking_status))
}

fn parse_tags_cell(raw: &str) -> Result<Vec<String>, DbError> {
    let mut dedup: BTreeMap<(String, String), String> = BTreeMap::new();
    for part in raw.split(';') {
        let token = part.trim();
        if token.is_empty() {
            continue;
        }
        let (ns, name) = if let Some((left, right)) = token.split_once(':') {
            let l_trimmed = left.trim().to_ascii_lowercase();
            let r_trimmed = right.trim();
            match l_trimmed.as_str() {
                "genre" => (TagNamespace::Genre, r_trimmed),
                "tag" => (TagNamespace::Tag, r_trimmed),
                "custom" => (TagNamespace::Custom, r_trimmed),
                _ => (TagNamespace::Tag, token),
            }
        } else {
            (TagNamespace::Tag, token)
        };
        if name.is_empty() {
            return Err(DbError::Validation(format!(
                "Empty tag name in token '{token}'"
            )));
        }
        let canonical = format!("{}:{}", ns.as_str(), name);
        dedup
            .entry((ns.as_str().to_string(), name.to_lowercase()))
            .or_insert(canonical);
    }
    let mut tags: Vec<String> = dedup.into_values().collect();
    tags.sort();
    Ok(tags)
}

fn split_canonical_tag(token: &str) -> (TagNamespace, &str) {
    if let Some((ns_s, name)) = token.split_once(':') {
        let ns = TagNamespace::from_db(ns_s).unwrap_or(TagNamespace::Tag);
        (ns, name)
    } else {
        (TagNamespace::Tag, token)
    }
}

/// Parses `extra_data` JSON accepting both flat string maps (Kyaru native) and
/// richer Kechimochi/GSM JSON objects containing numbers, booleans, and arrays
/// (`genres` / `tags` arrays are extracted into relational tags).
fn parse_extra_data_and_tags(raw: &str) -> Result<(BTreeMap<String, String>, Vec<String>), DbError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok((BTreeMap::new(), Vec::new()));
    }
    let value: serde_json::Value = serde_json::from_str(trimmed)
        .map_err(|e| DbError::Validation(format!("Invalid extra_data JSON in CSV: {e}")))?;
    let obj = value.as_object().ok_or_else(|| {
        DbError::Validation("Invalid extra_data JSON in CSV: expected an object".into())
    })?;

    let mut raw_map: BTreeMap<String, String> = BTreeMap::new();
    let mut extracted_tags: Vec<String> = Vec::new();

    for (k, v) in obj {
        let key_lower = k.trim().to_ascii_lowercase();
        if (key_lower == "genres" || key_lower == "tags") && v.is_array() {
            let ns = if key_lower == "genres" { "genre" } else { "tag" };
            if let Some(arr) = v.as_array() {
                for item in arr {
                    if let Some(s) = item.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                        extracted_tags.push(format!("{ns}:{s}"));
                    }
                }
            }
            continue;
        }
        let str_val = match v {
            serde_json::Value::Null => String::new(),
            serde_json::Value::String(s) => s.clone(),
            serde_json::Value::Number(n) => n.to_string(),
            serde_json::Value::Bool(b) => b.to_string(),
            serde_json::Value::Array(arr) => {
                let parts: Vec<String> = arr
                    .iter()
                    .filter_map(|item| match item {
                        serde_json::Value::String(s) => {
                            let t = s.trim();
                            if t.is_empty() { None } else { Some(t.to_string()) }
                        }
                        serde_json::Value::Number(n) => Some(n.to_string()),
                        serde_json::Value::Bool(b) => Some(b.to_string()),
                        _ => None,
                    })
                    .collect();
                parts.join(", ")
            }
            serde_json::Value::Object(_) => v.to_string(),
        };
        raw_map.insert(k.clone(), str_val);
    }

    let serialized = normalize_and_serialize_extra_data(&raw_map)?;
    let normalized = serde_json::from_str(&serialized)
        .map_err(|e| DbError::Validation(format!("Invalid normalized extra_data: {e}")))?;
    Ok((normalized, extracted_tags))
}

fn get_first_cell(
    col_idx: &HashMap<String, usize>,
    rec: &csv::StringRecord,
    aliases: &[&str],
) -> String {
    for name in aliases {
        if let Some(&i) = col_idx.get(*name) {
            if let Some(val) = rec.get(i) {
                return val.to_string();
            }
        }
    }
    String::new()
}

fn merge_canonical_tags(mut base: Vec<String>, extra: Vec<String>) -> Vec<String> {
    let mut dedup: BTreeMap<(String, String), String> = BTreeMap::new();
    for token in base.drain(..).chain(extra) {
        let (ns, name) = split_canonical_tag(&token);
        let trimmed = name.trim();
        if trimmed.is_empty() {
            continue;
        }
        let key = (ns.as_str().to_string(), trimmed.to_lowercase());
        dedup
            .entry(key)
            .or_insert_with(|| format!("{}:{}", ns.as_str(), trimmed));
    }
    let mut tags: Vec<String> = dedup.into_values().collect();
    tags.sort();
    tags
}

fn parse_media_csv(csv_content: &str) -> Result<Vec<ParsedCsvRow>, DbError> {
    let stripped = csv_content.strip_prefix('\u{feff}').unwrap_or(csv_content);
    let mut reader = csv::ReaderBuilder::new()
        .has_headers(true)
        .trim(csv::Trim::Headers)
        .from_reader(stripped.as_bytes());

    let headers = reader
        .headers()
        .map_err(|e| DbError::Validation(format!("Failed to parse CSV headers: {e}")))?
        .clone();

    let mut col_idx: HashMap<String, usize> = HashMap::new();
    for (idx, h) in headers.iter().enumerate() {
        col_idx.insert(h.trim().to_ascii_lowercase(), idx);
    }
    let title_aliases = ["title", "media name", "name"];
    if !title_aliases.iter().any(|a| col_idx.contains_key(*a)) {
        return Err(DbError::Validation(
            "CSV is missing required 'title' column".into(),
        ));
    }

    let mut seen_identities: HashSet<(String, String)> = HashSet::new();
    let mut rows = Vec::new();

    for (zero_idx, rec_res) in reader.records().enumerate() {
        let row_index = zero_idx + 1;
        let rec = rec_res
            .map_err(|e| DbError::Validation(format!("CSV parse error at row {row_index}: {e}")))?;

        let title = get_first_cell(&col_idx, &rec, &title_aliases)
            .trim()
            .to_string();
        if title.is_empty() {
            return Err(DbError::Validation(format!(
                "Row {row_index}: work title cannot be empty"
            )));
        }
        let variant = get_first_cell(&col_idx, &rec, &["variant", "media variant"])
            .trim()
            .to_string();
        if !seen_identities.insert(identity_key(&title, &variant)) {
            return Err(DbError::Validation(format!(
                "Duplicate work identity ('{title}', '{variant}') in CSV at row {row_index}"
            )));
        }

        let subcategory_raw =
            get_first_cell(&col_idx, &rec, &["subcategory", "content type", "content_type", "type"])
                .trim()
                .to_string();
        let subcategory = if subcategory_raw.is_empty() {
            "Unknown".to_string()
        } else {
            subcategory_raw
        };

        let category_raw = get_first_cell(
            &col_idx,
            &rec,
            &["category", "default activity type", "default_activity_type", "activity type"],
        );
        let category = if category_raw.trim().is_empty() {
            MediaCategory::infer_from_subcategory(&subcategory)
        } else {
            MediaCategory::from_db(&category_raw).map_err(DbError::Validation)?
        };

        let raw_status = get_first_cell(&col_idx, &rec, &["status"]);
        let raw_tracking =
            get_first_cell(&col_idx, &rec, &["tracking_status", "tracking status"]);
        let (status, tracking_status) = parse_status_and_tracking(&raw_status, &raw_tracking)?;
        let language = normalize_language_label(&get_first_cell(&col_idx, &rec, &["language"]));
        let description = get_first_cell(&col_idx, &rec, &["description"]);

        let char_raw = get_first_cell(&col_idx, &rec, &["character_count_target"])
            .trim()
            .to_string();
        let character_count_target = if char_raw.is_empty() {
            0
        } else {
            let v: i64 = char_raw.parse().map_err(|_| {
                DbError::Validation(format!(
                    "Row {row_index}: invalid character_count_target '{char_raw}'"
                ))
            })?;
            if v < 0 {
                return Err(DbError::Validation(format!(
                    "Row {row_index}: character_count_target cannot be negative"
                )));
            }
            v
        };

        let unit_raw = get_first_cell(&col_idx, &rec, &["unit_count_target"])
            .trim()
            .to_string();
        let unit_count_target = if unit_raw.is_empty() {
            0
        } else {
            let v: i64 = unit_raw.parse().map_err(|_| {
                DbError::Validation(format!(
                    "Row {row_index}: invalid unit_count_target '{unit_raw}'"
                ))
            })?;
            if v < 0 {
                return Err(DbError::Validation(format!(
                    "Row {row_index}: unit_count_target cannot be negative"
                )));
            }
            v
        };

        let explicit_tags = parse_tags_cell(&get_first_cell(&col_idx, &rec, &["tags"]))?;
        let (extra_data, json_tags) = parse_extra_data_and_tags(&get_first_cell(
            &col_idx,
            &rec,
            &["extra_data", "extra data"],
        ))?;
        let tags = merge_canonical_tags(explicit_tags, json_tags);

        rows.push(ParsedCsvRow {
            row_index,
            title,
            variant,
            fields: MediaCsvWorkFields {
                category,
                subcategory,
                status,
                tracking_status,
                language,
                description,
                character_count_target,
                unit_count_target,
                tags,
                extra_data,
            },
        });
    }

    Ok(rows)
}

fn identity_key(title: &str, variant: &str) -> (String, String) {
    (title.trim().to_lowercase(), variant.trim().to_lowercase())
}

fn load_all_works_snapshot_map(
    conn: &Connection,
) -> Result<HashMap<(String, String), ExistingWorkSnapshot>, DbError> {
    let mut tag_map: HashMap<i64, Vec<String>> = HashMap::new();
    {
        let mut wt_stmt = conn.prepare(
            "SELECT wt.work_id, t.namespace || ':' || t.name
             FROM work_tags wt
             JOIN tags t ON t.id = wt.tag_id",
        )?;
        let rows = wt_stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?;
        for r in rows {
            let (wid, tag) = r?;
            tag_map.entry(wid).or_default().push(tag);
        }
    }
    for tags in tag_map.values_mut() {
        tags.sort();
    }

    let mut stmt = conn.prepare(
        "SELECT id, title, variant, category, subcategory, status, tracking_status,
                language, description, character_count_target, unit_count_target, extra_data, updated_at
         FROM works
         ORDER BY title COLLATE NOCASE ASC, variant COLLATE NOCASE ASC",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, String>(3)?,
            r.get::<_, String>(4)?,
            r.get::<_, String>(5)?,
            r.get::<_, String>(6)?,
            r.get::<_, String>(7)?,
            r.get::<_, String>(8)?,
            r.get::<_, i64>(9)?,
            r.get::<_, i64>(10)?,
            r.get::<_, String>(11)?,
            r.get::<_, i64>(12)?,
        ))
    })?;

    let mut map = HashMap::new();
    for r in rows {
        let (
            id,
            title,
            variant,
            cat_s,
            subcategory,
            status_s,
            tracking_s,
            language,
            description,
            character_count_target,
            unit_count_target,
            extra_raw,
            updated_at,
        ) = r?;
        let extra_data: BTreeMap<String, String> =
            serde_json::from_str(&extra_raw).unwrap_or_default();
        let tags = tag_map.remove(&id).unwrap_or_default();
        let key = identity_key(&title, &variant);
        map.insert(
            key,
            ExistingWorkSnapshot {
                id,
                title,
                variant,
                fields: MediaCsvWorkFields {
                    category: MediaCategory::from_db(&cat_s).map_err(DbError::Validation)?,
                    subcategory,
                    status: WorkStatus::from_db(&status_s).map_err(DbError::Validation)?,
                    tracking_status: TrackingStatus::from_db(&tracking_s)
                        .map_err(DbError::Validation)?,
                    language,
                    description,
                    character_count_target,
                    unit_count_target,
                    tags,
                    extra_data,
                },
                updated_at,
            },
        );
    }
    Ok(map)
}

fn compute_review_token(
    title: &str,
    variant: &str,
    existing: Option<(&MediaCsvWorkFields, i64)>,
    incoming: &MediaCsvWorkFields,
) -> String {
    let (norm_title, norm_variant) = identity_key(title, variant);
    let mut hasher = Sha256::new();
    hasher.update(b"kyaru-csv-occ-v1|");
    hasher.update(norm_title.as_bytes());
    hasher.update(b"|");
    hasher.update(norm_variant.as_bytes());
    hasher.update(b"|");
    match existing {
        None => hasher.update(b"ABSENT"),
        Some((fields, updated_at)) => {
            hasher.update(updated_at.to_string().as_bytes());
            hasher.update(b"|");
            let json = serde_json::to_vec(fields).unwrap_or_default();
            hasher.update(&json);
        }
    }
    hasher.update(b"|");
    let inc_json = serde_json::to_vec(incoming).unwrap_or_default();
    hasher.update(&inc_json);
    hex::encode(hasher.finalize())
}

fn diff_fields(existing: &MediaCsvWorkFields, incoming: &MediaCsvWorkFields) -> Vec<String> {
    let mut diffs = Vec::new();
    if existing.category != incoming.category {
        diffs.push("category".to_string());
    }
    if existing.subcategory != incoming.subcategory {
        diffs.push("subcategory".to_string());
    }
    if existing.status != incoming.status {
        diffs.push("status".to_string());
    }
    if existing.tracking_status != incoming.tracking_status {
        diffs.push("trackingStatus".to_string());
    }
    if existing.language != incoming.language {
        diffs.push("language".to_string());
    }
    if existing.description != incoming.description {
        diffs.push("description".to_string());
    }
    if existing.character_count_target != incoming.character_count_target {
        diffs.push("characterCountTarget".to_string());
    }
    if existing.unit_count_target != incoming.unit_count_target {
        diffs.push("unitCountTarget".to_string());
    }
    if existing.tags != incoming.tags {
        diffs.push("tags".to_string());
    }
    if existing.extra_data != incoming.extra_data {
        diffs.push("extraData".to_string());
    }
    diffs
}

pub fn export_media_csv(conn: &Connection) -> Result<CsvExportResponse, DbError> {
    let map = load_all_works_snapshot_map(conn)?;
    let mut ordered: Vec<((String, String), ExistingWorkSnapshot)> = map.into_iter().collect();
    ordered.sort_by(|a, b| {
        a.0 .0
            .cmp(&b.0 .0)
            .then_with(|| a.1.title.cmp(&b.1.title))
            .then_with(|| a.0 .1.cmp(&b.0 .1))
            .then_with(|| a.1.variant.cmp(&b.1.variant))
    });

    let mut wtr = csv::WriterBuilder::new().from_writer(Vec::new());
    wtr.write_record(CSV_HEADERS)
        .map_err(|e| DbError::Validation(format!("CSV write error: {e}")))?;

    for (_, snap) in &ordered {
        let f = &snap.fields;
        let tags_joined = f.tags.join(";");
        let extra_json = serde_json::to_string(&f.extra_data).unwrap_or_else(|_| "{}".into());
        wtr.write_record([
            snap.title.as_str(),
            snap.variant.as_str(),
            f.category.as_str(),
            f.subcategory.as_str(),
            f.status.as_str(),
            f.tracking_status.as_str(),
            f.language.as_str(),
            f.description.as_str(),
            &f.character_count_target.to_string(),
            &f.unit_count_target.to_string(),
            tags_joined.as_str(),
            extra_json.as_str(),
        ])
        .map_err(|e| DbError::Validation(format!("CSV row write error: {e}")))?;
    }

    let bytes = wtr
        .into_inner()
        .map_err(|e| DbError::Validation(format!("CSV flush error: {e}")))?;
    let content = String::from_utf8(bytes)
        .map_err(|e| DbError::Validation(format!("CSV UTF-8 error: {e}")))?;
    let stamp = chrono::Utc::now().format("%Y%m%d");

    Ok(CsvExportResponse {
        filename: format!("kyaru-media-{stamp}.csv"),
        mime_type: "text/csv;charset=utf-8".to_string(),
        row_count: ordered.len(),
        content,
    })
}

pub fn analyze_media_csv(conn: &Connection, csv_content: &str) -> Result<MediaCsvAnalysis, DbError> {
    let parsed_rows = parse_media_csv(csv_content)?;
    let existing_map = load_all_works_snapshot_map(conn)?;

    let mut new_rows = Vec::new();
    let mut conflicts = Vec::new();
    let mut unchanged_count = 0usize;

    for row in &parsed_rows {
        let key = identity_key(&row.title, &row.variant);
        match existing_map.get(&key) {
            None => {
                let token = compute_review_token(&row.title, &row.variant, None, &row.fields);
                new_rows.push(MediaCsvNewRow {
                    row_index: row.row_index,
                    title: row.title.clone(),
                    variant: row.variant.clone(),
                    review_token: token,
                    incoming: row.fields.clone(),
                });
            }
            Some(existing) => {
                let diffs = diff_fields(&existing.fields, &row.fields);
                if diffs.is_empty() {
                    unchanged_count += 1;
                } else {
                    let token = compute_review_token(
                        &row.title,
                        &row.variant,
                        Some((&existing.fields, existing.updated_at)),
                        &row.fields,
                    );
                    conflicts.push(MediaCsvConflict {
                        row_index: row.row_index,
                        title: row.title.clone(),
                        variant: row.variant.clone(),
                        review_token: token,
                        existing: existing.fields.clone(),
                        incoming: row.fields.clone(),
                        differing_fields: diffs,
                    });
                }
            }
        }
    }

    Ok(MediaCsvAnalysis {
        total_rows: parsed_rows.len(),
        unchanged_count,
        new_rows,
        conflicts,
    })
}

fn ensure_and_resolve_tags(
    tx: &Connection,
    device_id: &str,
    tag_tokens: &[String],
    now: i64,
) -> Result<Vec<i64>, DbError> {
    let mut ids = Vec::with_capacity(tag_tokens.len());
    let mut seen = HashSet::new();
    for token in tag_tokens {
        let (ns, raw_name) = split_canonical_tag(token);
        let name = raw_name.trim();
        if name.is_empty() {
            continue;
        }
        let existing_id: Option<i64> = tx
            .query_row(
                "SELECT id FROM tags WHERE namespace = ?1 AND name = ?2 COLLATE NOCASE LIMIT 1",
                params![ns.as_str(), name],
                |r| r.get(0),
            )
            .optional()?;
        let tag_id = match existing_id {
            Some(id) => id,
            None => {
                let uid = Uuid::new_v4().to_string();
                tx.execute(
                    "INSERT INTO tags (uid, namespace, name, color, updated_at, updated_by_device_id)
                     VALUES (?1, ?2, ?3, '', ?4, ?5)",
                    params![uid, ns.as_str(), name, now, device_id],
                )?;
                tx.last_insert_rowid()
            }
        };
        if seen.insert(tag_id) {
            ids.push(tag_id);
        }
    }
    Ok(ids)
}

fn has_key_ci(map: &BTreeMap<String, String>, target: &str) -> bool {
    map.keys().any(|k| k.eq_ignore_ascii_case(target))
}

fn get_entry_ci<'a>(map: &'a BTreeMap<String, String>, target: &str) -> Option<(&'a String, &'a String)> {
    map.iter().find(|(k, _)| k.eq_ignore_ascii_case(target))
}

pub fn apply_media_csv(
    conn: &mut Connection,
    device_id: &str,
    req: &MediaCsvApplyRequest,
) -> Result<MediaCsvApplyResult, DbError> {
    let parsed_rows = parse_media_csv(&req.csv_content)?;
    let row_by_key: HashMap<(String, String), ParsedCsvRow> = parsed_rows
        .into_iter()
        .map(|r| (identity_key(&r.title, &r.variant), r))
        .collect();

    let now = chrono::Utc::now().timestamp_millis();
    let tx = conn.transaction()?;
    let live_map = load_all_works_snapshot_map(&tx)?;

    let mut seen_selections = HashSet::new();
    let mut created_count = 0usize;
    let mut overwritten_count = 0usize;
    let mut merged_count = 0usize;
    let mut kept_count = 0usize;

    for sel in &req.selections {
        let title = sel.title.trim().to_string();
        let variant = sel.variant.trim().to_string();
        let key = identity_key(&title, &variant);
        if !seen_selections.insert(key.clone()) {
            return Err(DbError::Validation(format!(
                "Duplicate selection for ('{title}', '{variant}')"
            )));
        }
        let csv_row = row_by_key.get(&key).ok_or_else(|| {
            DbError::Validation(format!(
                "Selection ('{title}', '{variant}') was not found in CSV payload"
            ))
        })?;

        let live = live_map.get(&key);
        let expected_token = compute_review_token(
            &csv_row.title,
            &csv_row.variant,
            live.map(|s| (&s.fields, s.updated_at)),
            &csv_row.fields,
        );
        if expected_token != sel.review_token {
            return Err(DbError::Conflict(format!(
                "Stale OCC review_token for ('{title}', '{variant}'); re-analyze CSV before applying"
            )));
        }

        match sel.action {
            MediaCsvAction::KeepExisting => {
                kept_count += 1;
            }
            MediaCsvAction::Create => {
                if live.is_some() {
                    return Err(DbError::Conflict(format!(
                        "Work ('{title}', '{variant}') already exists; re-analyze CSV"
                    )));
                }
                let uid = Uuid::new_v4().to_string();
                let f = &csv_row.fields;
                let extra_json = normalize_and_serialize_extra_data(&f.extra_data)?;
                tx.execute(
                    "INSERT INTO works (
                        uid, title, variant, category, subcategory, status, tracking_status,
                        language, description, cover_blob_sha256,
                        character_count_target, unit_count_target, extra_data,
                        created_at, updated_at, updated_by_device_id
                    ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, NULL, ?10, ?11, ?12, ?13, ?14, ?15)",
                    params![
                        uid,
                        csv_row.title,
                        csv_row.variant,
                        f.category.as_str(),
                        f.subcategory,
                        f.status.as_str(),
                        f.tracking_status.as_str(),
                        f.language,
                        f.description,
                        f.character_count_target,
                        f.unit_count_target,
                        extra_json,
                        now,
                        now,
                        device_id,
                    ],
                )?;
                let work_id = tx.last_insert_rowid();
                let tag_ids = ensure_and_resolve_tags(&tx, device_id, &f.tags, now)?;
                let mut wt_ins = tx.prepare_cached(
                    "INSERT OR IGNORE INTO work_tags (work_id, tag_id, updated_at) VALUES (?1, ?2, ?3)",
                )?;
                for tid in tag_ids {
                    wt_ins.execute(params![work_id, tid, now])?;
                }
                created_count += 1;
            }
            MediaCsvAction::Overwrite => {
                let Some(existing) = live else {
                    return Err(DbError::Conflict(format!(
                        "Work ('{title}', '{variant}') no longer exists; re-analyze CSV"
                    )));
                };
                let f = &csv_row.fields;
                let mut next_extra = f.extra_data.clone();
                if let Some((gsm_k, gsm_v)) = get_entry_ci(&existing.fields.extra_data, "gsm_sync")
                {
                    if !has_key_ci(&next_extra, "gsm_sync") {
                        next_extra.insert(gsm_k.clone(), gsm_v.clone());
                    }
                }
                let extra_json = normalize_and_serialize_extra_data(&next_extra)?;

                tx.execute(
                    "UPDATE works SET
                        category = ?2,
                        subcategory = ?3,
                        status = ?4,
                        tracking_status = ?5,
                        language = ?6,
                        description = ?7,
                        character_count_target = ?8,
                        unit_count_target = ?9,
                        extra_data = ?10,
                        updated_at = ?11,
                        updated_by_device_id = ?12
                     WHERE id = ?1",
                    params![
                        existing.id,
                        f.category.as_str(),
                        f.subcategory,
                        f.status.as_str(),
                        f.tracking_status.as_str(),
                        f.language,
                        f.description,
                        f.character_count_target,
                        f.unit_count_target,
                        extra_json,
                        now,
                        device_id,
                    ],
                )?;

                tx.execute(
                    "DELETE FROM work_tags WHERE work_id = ?1",
                    params![existing.id],
                )?;
                let tag_ids = ensure_and_resolve_tags(&tx, device_id, &f.tags, now)?;
                let mut wt_ins = tx.prepare_cached(
                    "INSERT OR IGNORE INTO work_tags (work_id, tag_id, updated_at) VALUES (?1, ?2, ?3)",
                )?;
                for tid in tag_ids {
                    wt_ins.execute(params![existing.id, tid, now])?;
                }
                crate::db::library::invalidate_work_rollup_dates(&tx, existing.id)?;
                overwritten_count += 1;
            }
            MediaCsvAction::MergeNonEmpty => {
                let Some(existing) = live else {
                    return Err(DbError::Conflict(format!(
                        "Work ('{title}', '{variant}') no longer exists; re-analyze CSV"
                    )));
                };
                let cur = &existing.fields;
                let inc = &csv_row.fields;

                let next_subcategory = if cur.subcategory.trim().is_empty()
                    || cur.subcategory.eq_ignore_ascii_case("Unknown")
                {
                    if !inc.subcategory.trim().is_empty() {
                        inc.subcategory.clone()
                    } else {
                        cur.subcategory.clone()
                    }
                } else {
                    cur.subcategory.clone()
                };
                let next_category = cur.category;
                let next_status = cur.status;
                let next_tracking = cur.tracking_status;
                let next_language = if cur.language.trim().is_empty() {
                    inc.language.clone()
                } else {
                    cur.language.clone()
                };
                let next_description = if cur.description.trim().is_empty() {
                    inc.description.clone()
                } else {
                    cur.description.clone()
                };
                let next_char_target =
                    if cur.character_count_target == 0 && inc.character_count_target > 0 {
                        inc.character_count_target
                    } else {
                        cur.character_count_target
                    };
                let next_unit_target =
                    if cur.unit_count_target == 0 && inc.unit_count_target > 0 {
                        inc.unit_count_target
                    } else {
                        cur.unit_count_target
                    };

                let mut merged_extra = cur.extra_data.clone();
                for (k, v) in &inc.extra_data {
                    if let Some(existing_key) = merged_extra
                        .keys()
                        .find(|ek| ek.eq_ignore_ascii_case(k))
                        .cloned()
                    {
                        if !v.trim().is_empty()
                            && merged_extra
                                .get(&existing_key)
                                .is_none_or(|ev| ev.trim().is_empty())
                        {
                            merged_extra.insert(existing_key, v.clone());
                        }
                    } else {
                        merged_extra.insert(k.clone(), v.clone());
                    }
                }
                let extra_json = normalize_and_serialize_extra_data(&merged_extra)?;

                tx.execute(
                    "UPDATE works SET
                        category = ?2,
                        subcategory = ?3,
                        status = ?4,
                        tracking_status = ?5,
                        language = ?6,
                        description = ?7,
                        character_count_target = ?8,
                        unit_count_target = ?9,
                        extra_data = ?10,
                        updated_at = ?11,
                        updated_by_device_id = ?12
                     WHERE id = ?1",
                    params![
                        existing.id,
                        next_category.as_str(),
                        next_subcategory,
                        next_status.as_str(),
                        next_tracking.as_str(),
                        next_language,
                        next_description,
                        next_char_target,
                        next_unit_target,
                        extra_json,
                        now,
                        device_id,
                    ],
                )?;

                let mut union_tags = cur.tags.clone();
                union_tags.extend(inc.tags.clone());
                let tag_ids = ensure_and_resolve_tags(&tx, device_id, &union_tags, now)?;
                let mut wt_ins = tx.prepare_cached(
                    "INSERT OR IGNORE INTO work_tags (work_id, tag_id, updated_at) VALUES (?1, ?2, ?3)",
                )?;
                for tid in tag_ids {
                    wt_ins.execute(params![existing.id, tid, now])?;
                }
                crate::db::library::invalidate_work_rollup_dates(&tx, existing.id)?;
                merged_count += 1;
            }
        }
    }

    tx.commit()?;
    Ok(MediaCsvApplyResult {
        created_count,
        overwritten_count,
        merged_count,
        kept_count,
    })
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ActivityCsvRowPreview {
    pub row_index: usize,
    pub date: String,
    pub title: String,
    pub variant: String,
    pub category: MediaCategory,
    pub duration_minutes: f64,
    pub characters: i64,
    pub language: String,
    pub notes: String,
    pub work_exists: bool,
    pub is_duplicate: bool,
    pub has_gsm_sync_marker: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ActivityCsvAnalysis {
    pub total_rows: usize,
    pub importable_count: usize,
    pub duplicate_count: usize,
    pub missing_works_count: usize,
    pub missing_works: Vec<String>,
    pub rows: Vec<ActivityCsvRowPreview>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActivityCsvApplyRequest {
    pub csv_content: String,
    #[serde(default = "default_true")]
    pub create_missing_works: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ActivityCsvApplyResult {
    pub imported_count: usize,
    pub skipped_duplicates: usize,
    pub skipped_missing_works: usize,
    pub created_works_count: usize,
}

#[derive(Debug, Clone)]
struct ParsedActivityCsvRow {
    row_index: usize,
    date: String,
    title: String,
    variant: String,
    category: MediaCategory,
    duration_minutes: f64,
    characters: i64,
    language: String,
    notes: String,
    gsm_marker: String,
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

fn validate_iso_date(raw: &str, row_index: usize) -> Result<String, DbError> {
    let trimmed = raw.trim();
    chrono::NaiveDate::parse_from_str(trimmed, "%Y-%m-%d").map_err(|_| {
        DbError::Validation(format!(
            "Row {row_index}: invalid Date '{trimmed}' (expected YYYY-MM-DD)"
        ))
    })?;
    Ok(trimmed.to_string())
}

fn parse_activity_csv(csv_content: &str) -> Result<Vec<ParsedActivityCsvRow>, DbError> {
    let stripped = csv_content.strip_prefix('\u{feff}').unwrap_or(csv_content);
    let mut reader = csv::ReaderBuilder::new()
        .has_headers(true)
        .trim(csv::Trim::Headers)
        .from_reader(stripped.as_bytes());

    let headers = reader
        .headers()
        .map_err(|e| DbError::Validation(format!("Failed to parse CSV headers: {e}")))?
        .clone();

    let mut col_idx: HashMap<String, usize> = HashMap::new();
    for (idx, h) in headers.iter().enumerate() {
        col_idx.insert(h.trim().to_ascii_lowercase(), idx);
    }
    if !col_idx.contains_key("date") || !col_idx.contains_key("log name") {
        return Err(DbError::Validation(
            "Activity log CSV must include 'Date' and 'Log Name' columns".into(),
        ));
    }

    let mut rows = Vec::new();
    for (zero_idx, rec_res) in reader.records().enumerate() {
        let row_index = zero_idx + 1;
        let rec = rec_res
            .map_err(|e| DbError::Validation(format!("CSV parse error at row {row_index}: {e}")))?;

        let date = validate_iso_date(&get_first_cell(&col_idx, &rec, &["date"]), row_index)?;
        let title = get_first_cell(&col_idx, &rec, &["log name", "title", "media name"])
            .trim()
            .to_string();
        if title.is_empty() {
            return Err(DbError::Validation(format!(
                "Row {row_index}: Log Name cannot be empty"
            )));
        }
        let variant = get_first_cell(&col_idx, &rec, &["media variant", "variant"])
            .trim()
            .to_string();

        let activity_raw = get_first_cell(&col_idx, &rec, &["activity type"]);
        let default_activity_raw = get_first_cell(&col_idx, &rec, &["default activity type"]);
        let chosen_activity = if !activity_raw.trim().is_empty() {
            activity_raw
        } else {
            default_activity_raw
        };
        let category = if chosen_activity.trim().is_empty() {
            let subcat_hint = get_first_cell(
                &col_idx,
                &rec,
                &["subcategory", "content type", "content_type", "type"],
            );
            MediaCategory::infer_from_subcategory(&subcat_hint)
        } else {
            MediaCategory::from_db(chosen_activity.trim()).map_err(DbError::Validation)?
        };

        let dur_raw = get_first_cell(&col_idx, &rec, &["duration"])
            .trim()
            .to_string();
        let duration_minutes: f64 = if dur_raw.is_empty() {
            0.0
        } else {
            let v: f64 = dur_raw.parse().map_err(|_| {
                DbError::Validation(format!("Row {row_index}: invalid Duration '{dur_raw}'"))
            })?;
            if !v.is_finite() || v < 0.0 {
                return Err(DbError::Validation(format!(
                    "Row {row_index}: Duration cannot be negative"
                )));
            }
            v
        };

        let chars_raw = get_first_cell(&col_idx, &rec, &["characters"])
            .trim()
            .to_string();
        let characters: i64 = if chars_raw.is_empty() {
            0
        } else {
            let v: i64 = chars_raw.parse().map_err(|_| {
                DbError::Validation(format!("Row {row_index}: invalid Characters '{chars_raw}'"))
            })?;
            if v < 0 {
                return Err(DbError::Validation(format!(
                    "Row {row_index}: Characters cannot be negative"
                )));
            }
            v
        };

        let language = normalize_language_label(&get_first_cell(&col_idx, &rec, &["language"]));
        let notes = get_first_cell(&col_idx, &rec, &["notes"]).trim().to_string();
        let gsm_marker = extract_gsm_sync_marker(&notes);

        rows.push(ParsedActivityCsvRow {
            row_index,
            date,
            title,
            variant,
            category,
            duration_minutes,
            characters,
            language,
            notes,
            gsm_marker,
        });
    }

    Ok(rows)
}

fn activity_row_is_duplicate(
    conn: &Connection,
    work_id: Option<i64>,
    row: &ParsedActivityCsvRow,
) -> Result<bool, DbError> {
    if !row.gsm_marker.is_empty() {
        let found: Option<i64> = conn
            .query_row(
                "SELECT id FROM sessions
                 WHERE source_external_id = ?1
                   AND source IN ('http:kechimochi', 'csv:kechimochi')
                 LIMIT 1",
                params![row.gsm_marker],
                |r| r.get(0),
            )
            .optional()?;
        if found.is_some() {
            return Ok(true);
        }
    }

    if let Some(wid) = work_id {
        let secs = row.duration_minutes * 60.0;
        let found: Option<i64> = conn
            .query_row(
                "SELECT id FROM sessions
                 WHERE work_id = ?1
                   AND anchor_date = ?2
                   AND ABS(active_reading_seconds - ?3) < 0.01
                   AND characters_read = ?4
                   AND category = ?5
                   AND notes = ?6
                 LIMIT 1",
                params![
                    wid,
                    row.date,
                    secs,
                    row.characters,
                    row.category.as_str(),
                    row.notes,
                ],
                |r| r.get(0),
            )
            .optional()?;
        return Ok(found.is_some());
    }

    Ok(false)
}

pub fn analyze_activity_csv(
    conn: &Connection,
    csv_content: &str,
) -> Result<ActivityCsvAnalysis, DbError> {
    let parsed_rows = parse_activity_csv(csv_content)?;
    let existing_map = load_all_works_snapshot_map(conn)?;

    let mut previews = Vec::with_capacity(parsed_rows.len());
    let mut duplicate_count = 0usize;
    let mut missing_set: BTreeMap<(String, String), String> = BTreeMap::new();
    let mut seen_markers: HashSet<String> = HashSet::new();

    for row in &parsed_rows {
        let key = identity_key(&row.title, &row.variant);
        let existing_id = existing_map.get(&key).map(|w| w.id);
        let work_exists = existing_id.is_some();
        if !work_exists {
            let display = if row.variant.is_empty() {
                row.title.clone()
            } else {
                format!("{} ({})", row.title, row.variant)
            };
            missing_set.entry(key).or_insert(display);
        }

        let in_file_dup = !row.gsm_marker.is_empty() && !seen_markers.insert(row.gsm_marker.clone());
        let is_duplicate = in_file_dup || activity_row_is_duplicate(conn, existing_id, row)?;
        if is_duplicate {
            duplicate_count += 1;
        }

        previews.push(ActivityCsvRowPreview {
            row_index: row.row_index,
            date: row.date.clone(),
            title: row.title.clone(),
            variant: row.variant.clone(),
            category: row.category,
            duration_minutes: row.duration_minutes,
            characters: row.characters,
            language: row.language.clone(),
            notes: row.notes.clone(),
            work_exists,
            is_duplicate,
            has_gsm_sync_marker: !row.gsm_marker.is_empty(),
        });
    }

    let missing_works: Vec<String> = missing_set.into_values().collect();
    let total_rows = previews.len();
    let importable_count = total_rows.saturating_sub(duplicate_count);

    Ok(ActivityCsvAnalysis {
        total_rows,
        importable_count,
        duplicate_count,
        missing_works_count: missing_works.len(),
        missing_works,
        rows: previews,
    })
}

pub fn apply_activity_csv(
    conn: &mut Connection,
    device_id: &str,
    req: &ActivityCsvApplyRequest,
) -> Result<ActivityCsvApplyResult, DbError> {
    let parsed_rows = parse_activity_csv(&req.csv_content)?;
    let tx = conn.transaction()?;
    let now = chrono::Utc::now().timestamp_millis();

    let mut work_lookup: HashMap<(String, String), (i64, String)> = HashMap::new();
    {
        let mut stmt = tx.prepare("SELECT id, uid, title, variant FROM works")?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
            ))
        })?;
        for r in rows {
            let (id, uid, title, variant) = r?;
            work_lookup.insert(identity_key(&title, &variant), (id, uid));
        }
    }

    let mut imported_count = 0usize;
    let mut skipped_duplicates = 0usize;
    let mut skipped_missing_works = 0usize;
    let mut created_works_count = 0usize;
    let mut affected_dates: HashSet<String> = HashSet::new();

    for row in &parsed_rows {
        let key = identity_key(&row.title, &row.variant);
        let existing_id = work_lookup.get(&key).map(|(id, _)| *id);

        if activity_row_is_duplicate(&tx, existing_id, row)? {
            skipped_duplicates += 1;
            continue;
        }

        let (work_id, work_uid) = match work_lookup.get(&key).cloned() {
            Some(pair) => pair,
            None => {
                if !req.create_missing_works {
                    skipped_missing_works += 1;
                    continue;
                }
                let new_uid = Uuid::new_v4().to_string();
                tx.execute(
                    "INSERT INTO works (
                        uid, title, variant, category, subcategory, status, tracking_status,
                        language, description, character_count_target, unit_count_target,
                        extra_data, created_at, updated_at, updated_by_device_id
                    ) VALUES (?1, ?2, ?3, ?4, 'Unknown', 'Active', 'Ongoing', ?5, '', 0, 0, '{}', ?6, ?6, ?7)",
                    params![
                        new_uid,
                        row.title,
                        row.variant,
                        row.category.as_str(),
                        row.language,
                        now,
                        device_id,
                    ],
                )?;
                let wid = tx.last_insert_rowid();
                work_lookup.insert(key, (wid, new_uid.clone()));
                created_works_count += 1;
                (wid, new_uid)
            }
        };

        let secs = row.duration_minutes * 60.0;
        let media_secs = match row.category {
            MediaCategory::Watching | MediaCategory::Listening => secs,
            MediaCategory::Reading | MediaCategory::Playing => 0.0,
        };
        let session_uid = Uuid::new_v4().to_string();
        tx.execute(
            "INSERT INTO sessions (
                uid, work_id, work_uid, source, source_external_id, category,
                anchor_date, date_precision, active_reading_seconds, lookup_seconds, raw_seconds,
                media_duration_seconds, characters_read, notes, is_event_backed, updated_at, updated_by_device_id
            ) VALUES (?1, ?2, ?3, 'csv:kechimochi', ?4, ?5, ?6, 'day', ?7, 0.0, ?7, ?8, ?9, ?10, 0, ?11, ?12)",
            params![
                session_uid,
                work_id,
                work_uid,
                row.gsm_marker,
                row.category.as_str(),
                row.date,
                secs,
                media_secs,
                row.characters,
                row.notes,
                now,
                device_id,
            ],
        )?;
        affected_dates.insert(row.date.clone());
        imported_count += 1;
    }

    for date in &affected_dates {
        crate::telemetry::rollups::invalidate_rollup_date(&tx, date)?;
    }

    tx.commit()?;
    Ok(ActivityCsvApplyResult {
        imported_count,
        skipped_duplicates,
        skipped_missing_works,
        created_works_count,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::library::{create_tag, create_work, get_library_snapshot, update_work};
    use crate::db::models::{CreateTagInput, CreateWorkInput, LibrarySnapshotRequest, UpdateWorkInput};
    use crate::db::{DbHandle, DbPriority};
    use tempfile::tempdir;

    #[tokio::test]
    async fn csv_export_round_trip_omits_internal_ids_and_analyzes_zero_conflicts() {
        let dir = tempdir().unwrap();
        let db = DbHandle::open(dir.path().join("csv.db")).unwrap();

        db.write(DbPriority::High, |conn| {
            let tag = create_tag(
                conn,
                "dev",
                CreateTagInput {
                    namespace: TagNamespace::Genre,
                    name: "Mystery".into(),
                    color: "".into(),
                },
            )?;
            create_work(
                conn,
                "dev",
                CreateWorkInput {
                    title: "Hyouka".into(),
                    variant: "Vol 1".into(),
                    category: MediaCategory::Reading,
                    subcategory: "Novel".into(),
                    status: WorkStatus::Active,
                    tracking_status: TrackingStatus::Complete,
                    language: "Japanese".into(),
                    description: "Classic mystery novel".into(),
                    cover_blob_sha256: None,
                    character_count_target: 95_000,
                    unit_count_target: 1,
                    extra_data: BTreeMap::from([
                        ("Author".into(), "Yonezawa".into()),
                        ("gsm_sync".into(), "hyouka-id".into()),
                    ]),
                    tag_uids: vec![tag.uid],
                },
            )?;
            Ok(())
        })
        .await
        .unwrap();

        let exported = db.read(export_media_csv).await.unwrap();
        let header_line = exported.content.lines().next().unwrap();
        assert!(!header_line.split(',').any(|col| col == "id" || col == "uid"));
        assert!(!exported.content.contains("work_id"));

        let analysis = db
            .read({
                let csv_str = exported.content.clone();
                move |conn| analyze_media_csv(conn, &csv_str)
            })
            .await
            .unwrap();
        assert_eq!(analysis.total_rows, 1);
        assert_eq!(analysis.unchanged_count, 1);
        assert!(analysis.new_rows.is_empty());
        assert!(analysis.conflicts.is_empty());
    }

    #[tokio::test]
    async fn occ_review_token_detects_concurrent_edit_and_rolls_back_entire_apply() {
        let dir = tempdir().unwrap();
        let db = DbHandle::open(dir.path().join("occ.db")).unwrap();

        let w1 = db
            .write(DbPriority::High, |conn| {
                create_work(
                    conn,
                    "dev",
                    CreateWorkInput {
                        title: "Existing Work".into(),
                        variant: "".into(),
                        category: MediaCategory::Reading,
                        subcategory: "Novel".into(),
                        status: WorkStatus::Active,
                        tracking_status: TrackingStatus::Ongoing,
                        language: "Japanese".into(),
                        description: "Original description".into(),
                        cover_blob_sha256: None,
                        character_count_target: 50_000,
                        unit_count_target: 1,
                        extra_data: BTreeMap::from([("gsm_sync".into(), "keep-me".into())]),
                        tag_uids: vec![],
                    },
                )
            })
            .await
            .unwrap();

        let csv_content = "\
title,variant,category,subcategory,status,tracking_status,language,description,character_count_target,unit_count_target,tags,extra_data
Existing Work,,Reading,Novel,Active,Complete,Japanese,Updated via CSV,60000,1,genre:Drama,\"{\"\"Author\"\":\"\"New\"\"}\"
Brand New Work,,Watching,Anime,Active,Ongoing,Japanese,Fresh anime,0,12,genre:Action,{}
";
        let analysis = db
            .read({
                let c = csv_content.to_string();
                move |conn| analyze_media_csv(conn, &c)
            })
            .await
            .unwrap();
        assert_eq!(analysis.new_rows.len(), 1);
        assert_eq!(analysis.conflicts.len(), 1);

        // Concurrent modification of Existing Work after analyze!
        db.write(DbPriority::High, {
            let work = w1.work.clone();
            move |conn| {
                update_work(
                    conn,
                    "dev",
                    UpdateWorkInput {
                        uid: work.uid,
                        title: work.title,
                        variant: work.variant,
                        category: work.category,
                        subcategory: work.subcategory,
                        status: work.status,
                        tracking_status: work.tracking_status,
                        language: work.language,
                        description: "Concurrent UI edit".into(),
                        cover_blob_sha256: work.cover_blob_sha256,
                        character_count_target: work.character_count_target,
                        unit_count_target: work.unit_count_target,
                        extra_data: work.extra_data,
                        tag_uids: None,
                        expected_updated_at: None,
                    },
                )
            }
        })
        .await
        .unwrap();

        let stale_req = MediaCsvApplyRequest {
            csv_content: csv_content.to_string(),
            selections: vec![
                MediaCsvImportSelection {
                    title: analysis.new_rows[0].title.clone(),
                    variant: analysis.new_rows[0].variant.clone(),
                    review_token: analysis.new_rows[0].review_token.clone(),
                    action: MediaCsvAction::Create,
                },
                MediaCsvImportSelection {
                    title: analysis.conflicts[0].title.clone(),
                    variant: analysis.conflicts[0].variant.clone(),
                    review_token: analysis.conflicts[0].review_token.clone(),
                    action: MediaCsvAction::Overwrite,
                },
            ],
        };
        let err = db
            .write(DbPriority::Normal, move |conn| apply_media_csv(conn, "dev", &stale_req))
            .await;
        assert!(matches!(err, Err(DbError::Conflict(_))));

        // Atomicity check: Brand New Work was rolled back too!
        let snap = db
            .read(|conn| get_library_snapshot(conn, &LibrarySnapshotRequest::default()))
            .await
            .unwrap();
        assert_eq!(snap.works.len(), 1);

        // Re-analyze and apply Overwrite (verifying gsm_sync preservation) + Create.
        let fresh = db
            .read({
                let c = csv_content.to_string();
                move |conn| analyze_media_csv(conn, &c)
            })
            .await
            .unwrap();
        let fresh_req = MediaCsvApplyRequest {
            csv_content: csv_content.to_string(),
            selections: vec![
                MediaCsvImportSelection {
                    title: fresh.new_rows[0].title.clone(),
                    variant: fresh.new_rows[0].variant.clone(),
                    review_token: fresh.new_rows[0].review_token.clone(),
                    action: MediaCsvAction::Create,
                },
                MediaCsvImportSelection {
                    title: fresh.conflicts[0].title.clone(),
                    variant: fresh.conflicts[0].variant.clone(),
                    review_token: fresh.conflicts[0].review_token.clone(),
                    action: MediaCsvAction::Overwrite,
                },
            ],
        };
        let applied = db
            .write(DbPriority::Normal, move |conn| apply_media_csv(conn, "dev", &fresh_req))
            .await
            .unwrap();
        assert_eq!(applied.created_count, 1);
        assert_eq!(applied.overwritten_count, 1);

        let snap2 = db
            .read(|conn| get_library_snapshot(conn, &LibrarySnapshotRequest::default()))
            .await
            .unwrap();
        assert_eq!(snap2.works.len(), 2);
        let existing_after = snap2
            .works
            .iter()
            .find(|w| w.title == "Existing Work")
            .unwrap();
        assert_eq!(
            existing_after.extra_data.get("gsm_sync").map(String::as_str),
            Some("keep-me")
        );
        assert_eq!(
            existing_after.extra_data.get("Author").map(String::as_str),
            Some("New")
        );
    }

    #[tokio::test]
    async fn csv_case_insensitive_identity_preserves_casing_and_invalidates_rollups() {
        let dir = tempdir().unwrap();
        let db = DbHandle::open(dir.path().join("csv_ci.db")).unwrap();

        db.write(DbPriority::High, |conn| {
            let work = create_work(
                conn,
                "dev",
                CreateWorkInput {
                    title: "Steins;Gate".into(),
                    variant: "VN".into(),
                    category: MediaCategory::Playing,
                    subcategory: "Visual Novel".into(),
                    status: WorkStatus::Active,
                    tracking_status: TrackingStatus::Ongoing,
                    language: "Japanese".into(),
                    description: "Original".into(),
                    cover_blob_sha256: None,
                    character_count_target: 500_000,
                    unit_count_target: 1,
                    extra_data: BTreeMap::new(),
                    tag_uids: Vec::new(),
                },
            )?;
            conn.execute(
                "INSERT INTO sessions (
                    uid, work_id, work_uid, unit_id, unit_uid, source, source_external_id,
                    category, started_at_ms, ended_at_ms, anchor_date, date_precision,
                    active_reading_seconds, lookup_seconds, raw_seconds, media_duration_seconds,
                    characters_read, pages_read, lines_count, lookups_count, cards_mined,
                    notes, is_event_backed, updated_at, updated_by_device_id
                 ) VALUES (
                    ?1, ?2, ?3, NULL, NULL, 'manual', '', 'Playing',
                    1768000000000, 1768000600000, '2026-01-10', 'day',
                    600.0, 0.0, 600.0, 0.0, 3000, 0, 1, 0, 0, '', 0, 1768000600000, 'dev'
                 )",
                params![Uuid::new_v4().to_string(), work.work.id, work.work.uid],
            )?;
            crate::telemetry::rollups::rebuild_stale_rollups_conn(conn, 1_770_000_000_000)?;
            Ok(())
        })
        .await
        .unwrap();

        let (exported, rollups_before) = db
            .read(|conn| {
                let csv_res = export_media_csv(conn)?;
                let cnt: i64 = conn.query_row(
                    "SELECT COUNT(*) FROM work_daily_rollups WHERE logical_date = '2026-01-10'",
                    [],
                    |r| r.get(0),
                )?;
                Ok((csv_res, cnt))
            })
            .await
            .unwrap();
        assert!(exported.content.contains("Steins;Gate,VN,"));
        assert_eq!(rollups_before, 1);

        let ci_csv = format!(
            "{}\nsteins;gate,vn,Playing,Visual Novel,Active,Complete,Japanese,Updated CI,500000,1,,\"{{}}\"\n",
            CSV_HEADERS.join(",")
        );
        let analysis = db
            .read({
                let c = ci_csv.clone();
                move |conn| analyze_media_csv(conn, &c)
            })
            .await
            .unwrap();
        assert!(analysis.new_rows.is_empty());
        assert_eq!(analysis.conflicts.len(), 1);
        assert_eq!(analysis.conflicts[0].title, "steins;gate");

        let dup_csv = format!(
            "{}\nSteins;Gate,VN,Playing,Visual Novel,Active,Ongoing,Japanese,A,1,1,,\"{{}}\"\nsteins;gate,vn,Playing,Visual Novel,Active,Ongoing,Japanese,B,1,1,,\"{{}}\"\n",
            CSV_HEADERS.join(",")
        );
        let dup_err = db
            .read(move |conn| analyze_media_csv(conn, &dup_csv))
            .await;
        assert!(matches!(dup_err, Err(DbError::Validation(_))));

        let req = MediaCsvApplyRequest {
            csv_content: ci_csv,
            selections: vec![MediaCsvImportSelection {
                title: analysis.conflicts[0].title.clone(),
                variant: analysis.conflicts[0].variant.clone(),
                review_token: analysis.conflicts[0].review_token.clone(),
                action: MediaCsvAction::Overwrite,
            }],
        };
        let applied = db
            .write(DbPriority::Normal, move |conn| apply_media_csv(conn, "dev", &req))
            .await
            .unwrap();
        assert_eq!(applied.overwritten_count, 1);

        let (snap, rollups_after) = db
            .read(|conn| {
                let s = get_library_snapshot(conn, &LibrarySnapshotRequest::default())?;
                let cnt: i64 = conn.query_row(
                    "SELECT COUNT(*) FROM work_daily_rollups WHERE logical_date = '2026-01-10'",
                    [],
                    |r| r.get(0),
                )?;
                Ok((s, cnt))
            })
            .await
            .unwrap();
        assert_eq!(snap.works.len(), 1);
        assert_eq!(snap.works[0].title, "Steins;Gate");
        assert_eq!(rollups_after, 0);
    }

    #[tokio::test]
    async fn kechimochi_media_csv_parses_tracking_status_and_rich_extra_data() {
        let dir = tempdir().unwrap();
        let db = DbHandle::open(dir.path().join("kyaru.db")).unwrap();
        let csv_data = concat!(
            "Title,Category,Status,Language,Description,Content Type,Extra Data,Cover\n",
            "\"ChuSinGura 46+1\",Playing,Complete,JAPANESE,\"Edo period samurai\",Visual Novel,",
            "\"{\"\"vNDB_ID\"\": \"\"v12260\"\", \"\"deck_id\"\": 113284, \"\"genres\"\": [\"\"Drama\"\", \"\"Romance\"\"], \"\"tags\"\": [\"\"Samurai\"\", \"\"Isekai\"\"], \"\"links\"\": [\"\"https://vndb.org/v12260\"\"]}\",",
            "/9j/4AAQSkZJRgABAQ==\n",
            "\"Example Ongoing\",Reading,Ongoing,JAPANESE,\"Desc\",Light Novel,{},\n",
        );

        let c = csv_data.to_string();
        let analysis = db
            .read(move |conn| analyze_media_csv(conn, &c))
            .await
            .unwrap();
        assert_eq!(analysis.total_rows, 2);
        assert_eq!(analysis.new_rows.len(), 2);

        let first = &analysis.new_rows[0];
        assert_eq!(first.title, "ChuSinGura 46+1");
        assert_eq!(first.incoming.category, MediaCategory::Playing);
        assert_eq!(first.incoming.status, WorkStatus::Active);
        assert_eq!(first.incoming.tracking_status, TrackingStatus::Complete);
        assert_eq!(first.incoming.language, "Japanese");
        assert_eq!(first.incoming.subcategory, "Visual Novel");
        assert_eq!(first.incoming.extra_data.get("vNDB_ID").map(String::as_str), Some("v12260"));
        assert_eq!(first.incoming.extra_data.get("deck_id").map(String::as_str), Some("113284"));
        assert_eq!(
            first.incoming.extra_data.get("links").map(String::as_str),
            Some("https://vndb.org/v12260")
        );
        assert!(first.incoming.tags.contains(&"genre:Drama".to_string()));
        assert!(first.incoming.tags.contains(&"tag:Samurai".to_string()));

        let second = &analysis.new_rows[1];
        assert_eq!(second.incoming.status, WorkStatus::Active);
        assert_eq!(second.incoming.tracking_status, TrackingStatus::Ongoing);
    }

    #[tokio::test]
    async fn kechimochi_activity_csv_roundtrip_and_dedup() {
        let dir = tempdir().unwrap();
        let db = DbHandle::open(dir.path().join("kyaru.db")).unwrap();
        let csv_data = concat!(
            "Date,Log Name,Default Activity Type,Duration,Language,Characters,Activity Type,Notes,Media Variant\n",
            "2026-12-20,ソフィア・ヴァレンタイン,Watching,240,Japanese,0,Watching,,V-Tuber\n",
            "2026-12-20,俺たちに翼はない ～Prelude～,Playing,26,JAPANESE,6381,Playing,[GSM sync:abc:123],\n",
            "2026-12-12,俺たちに翼はない ～Prelude～,Playing,0,JAPANESE,81,Playing,[GSM sync:abc:456],\n",
        );

        let c1 = csv_data.to_string();
        let analysis1 = db
            .read(move |conn| analyze_activity_csv(conn, &c1))
            .await
            .unwrap();
        assert_eq!(analysis1.total_rows, 3);
        assert_eq!(analysis1.importable_count, 3);
        assert_eq!(analysis1.duplicate_count, 0);
        assert_eq!(analysis1.missing_works_count, 2);

        let req = ActivityCsvApplyRequest {
            csv_content: csv_data.to_string(),
            create_missing_works: true,
        };
        let applied1 = db
            .write(DbPriority::Normal, move |conn| {
                apply_activity_csv(conn, "dev", &req)
            })
            .await
            .unwrap();
        assert_eq!(applied1.imported_count, 3);
        assert_eq!(applied1.created_works_count, 2);
        assert_eq!(applied1.skipped_duplicates, 0);

        // Re-importing the exact same file skips all 3 rows as duplicates.
        let c2 = csv_data.to_string();
        let analysis2 = db
            .read(move |conn| analyze_activity_csv(conn, &c2))
            .await
            .unwrap();
        assert_eq!(analysis2.duplicate_count, 3);
        assert_eq!(analysis2.importable_count, 0);

        let req2 = ActivityCsvApplyRequest {
            csv_content: csv_data.to_string(),
            create_missing_works: true,
        };
        let applied2 = db
            .write(DbPriority::Normal, move |conn| {
                apply_activity_csv(conn, "dev", &req2)
            })
            .await
            .unwrap();
        assert_eq!(applied2.imported_count, 0);
        assert_eq!(applied2.skipped_duplicates, 3);

        // Verify GSM marker preserved and zero-duration row stored.
        let (session_count, zero_dur_chars, marker_notes): (i64, i64, String) = db
            .read(|conn| {
                let cnt: i64 =
                    conn.query_row("SELECT COUNT(*) FROM sessions", [], |r| r.get(0))?;
                let (chars, notes): (i64, String) = conn.query_row(
                    "SELECT characters_read, notes FROM sessions WHERE source_external_id = 'abc:456'",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )?;
                Ok((cnt, chars, notes))
            })
            .await
            .unwrap();
        assert_eq!(session_count, 3);
        assert_eq!(zero_dur_chars, 81);
        assert_eq!(marker_notes, "[GSM sync:abc:456]");
    }

    #[tokio::test]
    async fn media_csv_infers_default_category_from_subcategory_and_respects_explicit_override() {
        let dir = tempdir().unwrap();
        let db = DbHandle::open(dir.path().join("csv_cat.db")).unwrap();
        let csv_data = concat!(
            "Title,Category,Content Type\n",
            "\"Persona 5 Royal\",,Video Game\n",
            "\"Kiki Audiobook\",,Audiobook\n",
            "\"Umineko\",Reading,Visual Novel\n",
        );

        let c = csv_data.to_string();
        let analysis = db
            .read(move |conn| analyze_media_csv(conn, &c))
            .await
            .unwrap();
        assert_eq!(analysis.new_rows.len(), 3);
        assert_eq!(analysis.new_rows[0].incoming.category, MediaCategory::Playing);
        assert_eq!(analysis.new_rows[1].incoming.category, MediaCategory::Listening);
        assert_eq!(analysis.new_rows[2].incoming.category, MediaCategory::Reading);
    }
}

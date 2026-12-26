use std::collections::HashMap;
use std::io::{Cursor, Read};

use chrono::Utc;
use flate2::read::GzDecoder;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use url::Url;

use crate::db::error::DbError;
use crate::db::{DbHandle, DbPriority};
use crate::media_assets::MediaAssetStore;
use crate::remote_fetch::{fetch_public_bytes, fetch_public_text, FetchError, FetchMethod};
use crate::video::{attach_unit_subtitle_bytes, VideoSubtitleTrack};

/// Local-only SQLite `settings` key for the user's Jimaku API key.
/// Intentionally excluded from `WHITELISTED_SYNC_SETTINGS` so credentials never leave this device.
pub const JIMAKU_CONFIG_SETTING_KEY: &str = "jimaku_config_v1";

const JIMAKU_API_BASE: &str = "https://jimaku.cc/api";
const MAX_JIMAKU_DOWNLOAD_BYTES: usize = 20 * 1024 * 1024;
const MAX_ARCHIVE_ENTRIES: usize = 256;
const MAX_EXTRACTED_SUBTITLE_BYTES: usize = 20 * 1024 * 1024;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredJimakuConfig {
    #[serde(default)]
    api_key: String,
    #[serde(default)]
    updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JimakuConfigSummary {
    pub has_api_key: bool,
    pub api_key_hint: Option<String>,
    pub updated_at: Option<i64>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveJimakuConfigInput {
    #[serde(default)]
    pub api_key: Option<String>,
    #[serde(default)]
    pub clear_api_key: bool,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TestJimakuConnectionInput {
    #[serde(default)]
    pub api_key: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JimakuTestResult {
    pub ok: bool,
    pub message: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JimakuSearchInput {
    #[serde(default)]
    pub query: Option<String>,
    #[serde(default)]
    pub anilist_id: Option<u64>,
    #[serde(default = "default_true")]
    pub anime: bool,
    #[serde(default)]
    pub movies: bool,
    #[serde(default)]
    pub tv: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JimakuEntryFlags {
    #[serde(default)]
    pub anime: bool,
    #[serde(default)]
    pub movie: bool,
    #[serde(default)]
    pub unverified: bool,
    #[serde(default)]
    pub external: bool,
    #[serde(default)]
    pub adult: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JimakuEntry {
    pub id: u64,
    pub name: String,
    pub english_name: Option<String>,
    pub japanese_name: Option<String>,
    pub anilist_id: Option<u64>,
    pub flags: JimakuEntryFlags,
    pub last_modified: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JimakuFile {
    pub url: String,
    pub name: String,
    pub size: u64,
    pub last_modified: Option<String>,
    pub extension: String,
    pub is_archive: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JimakuArchiveEntry {
    pub member_path: String,
    pub display_name: String,
    pub extension: String,
    pub size: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JimakuArchivePreview {
    pub archive_name: String,
    pub entries: Vec<JimakuArchiveEntry>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JimakuInspectArchiveInput {
    pub file_url: String,
    pub file_name: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JimakuDownloadSubtitleInput {
    pub unit_uid: String,
    pub file_url: String,
    pub file_name: String,
    #[serde(default)]
    pub archive_member: Option<String>,
}

fn mask_api_key_hint(key: &str) -> Option<String> {
    let trimmed = key.trim();
    if trimmed.is_empty() {
        return None;
    }
    let chars: Vec<char> = trimmed.chars().collect();
    if chars.len() <= 6 {
        Some("••••••".to_string())
    } else {
        let tail: String = chars[chars.len() - 4..].iter().collect();
        Some(format!("••••{tail}"))
    }
}

fn load_stored_config(conn: &Connection) -> Result<StoredJimakuConfig, DbError> {
    let raw: Option<String> = conn
        .query_row(
            "SELECT value FROM settings WHERE key = ?1",
            params![JIMAKU_CONFIG_SETTING_KEY],
            |row| row.get(0),
        )
        .optional()?;
    let Some(raw) = raw else {
        return Ok(StoredJimakuConfig::default());
    };
    serde_json::from_str::<StoredJimakuConfig>(&raw)
        .map_err(|e| DbError::Validation(format!("Invalid stored Jimaku config: {e}")))
}

fn save_stored_config(
    conn: &Connection,
    device_id: &str,
    cfg: &StoredJimakuConfig,
) -> Result<(), DbError> {
    let payload = serde_json::to_string(cfg)
        .map_err(|e| DbError::Validation(format!("Failed to serialize Jimaku config: {e}")))?;
    let now = Utc::now().timestamp_millis();
    conn.execute(
        "INSERT INTO settings (key, value, updated_at, updated_by_device_id)
         VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(key) DO UPDATE SET
           value = excluded.value,
           updated_at = excluded.updated_at,
           updated_by_device_id = excluded.updated_by_device_id",
        params![JIMAKU_CONFIG_SETTING_KEY, payload, now, device_id],
    )?;
    Ok(())
}

fn to_summary(cfg: &StoredJimakuConfig) -> JimakuConfigSummary {
    let has_key = !cfg.api_key.trim().is_empty();
    JimakuConfigSummary {
        has_api_key: has_key,
        api_key_hint: mask_api_key_hint(&cfg.api_key),
        updated_at: if has_key && cfg.updated_at > 0 {
            Some(cfg.updated_at)
        } else {
            None
        },
    }
}

pub async fn get_config(db: &DbHandle) -> Result<JimakuConfigSummary, DbError> {
    let cfg = db.read(load_stored_config).await?;
    Ok(to_summary(&cfg))
}

pub async fn save_config(
    db: &DbHandle,
    input: SaveJimakuConfigInput,
) -> Result<JimakuConfigSummary, DbError> {
    let dev = db.device_id().to_string();
    db.write_internal(DbPriority::High, move |conn| {
        let mut cfg = load_stored_config(conn)?;
        if input.clear_api_key {
            cfg.api_key.clear();
            cfg.updated_at = Utc::now().timestamp_millis();
        } else if let Some(raw_key) = input.api_key {
            let trimmed = raw_key.trim();
            if trimmed.is_empty() {
                cfg.api_key.clear();
            } else {
                if trimmed.contains('\r') || trimmed.contains('\n') {
                    return Err(DbError::Validation(
                        "Jimaku API key cannot contain newline characters".into(),
                    ));
                }
                cfg.api_key = trimmed.to_string();
            }
            cfg.updated_at = Utc::now().timestamp_millis();
        }
        save_stored_config(conn, &dev, &cfg)?;
        Ok(to_summary(&cfg))
    })
    .await
}

async fn resolve_api_key(db: &DbHandle, override_key: Option<&str>) -> Result<String, DbError> {
    if let Some(k) = override_key.map(str::trim).filter(|s| !s.is_empty()) {
        if k.contains('\r') || k.contains('\n') {
            return Err(DbError::Validation(
                "Jimaku API key cannot contain newline characters".into(),
            ));
        }
        return Ok(k.to_string());
    }
    let cfg = db.read(load_stored_config).await?;
    let trimmed = cfg.api_key.trim();
    if trimmed.is_empty() {
        return Err(DbError::Validation(
            "Jimaku API key is not configured. Add your API key from jimaku.cc/account in Settings → Jimaku.".into(),
        ));
    }
    Ok(trimmed.to_string())
}

fn jimaku_api_headers(api_key: &str) -> HashMap<String, String> {
    let mut headers = HashMap::new();
    // Jimaku.cc expects the raw API key directly in the Authorization header.
    headers.insert("Authorization".to_string(), api_key.to_string());
    headers.insert("Accept".to_string(), "application/json".to_string());
    headers
}

fn map_fetch_error(err: FetchError) -> DbError {
    match err {
        FetchError::HttpStatus { status: 401 | 403, .. } => DbError::Validation(
            "Jimaku rejected your API key (HTTP 401/403). Check your key at jimaku.cc/account."
                .into(),
        ),
        FetchError::HttpStatus { status: 429, .. } => DbError::Validation(
            "Jimaku rate limit reached (HTTP 429). Wait a moment and try again.".into(),
        ),
        FetchError::HttpStatus { status: 404, .. } => {
            DbError::NotFound("Jimaku entry or file was not found (HTTP 404).".into())
        }
        FetchError::HttpStatus { status, .. } => {
            DbError::Validation(format!("Jimaku returned HTTP {status}."))
        }
        other => DbError::Validation(format!("Jimaku request failed: {other}")),
    }
}

/// Validates that a Jimaku subtitle download URL uses HTTPS and targets `jimaku.cc`
/// or a `*.jimaku.cc` subdomain so arbitrary third-party URLs cannot be proxied.
pub fn validate_jimaku_download_url(raw_url: &str) -> Result<String, DbError> {
    let trimmed = raw_url.trim();
    let parsed = Url::parse(trimmed)
        .map_err(|_| DbError::Validation("Invalid Jimaku download URL".into()))?;
    if parsed.scheme() != "https" {
        return Err(DbError::Validation(
            "Jimaku download URL must use https://".into(),
        ));
    }
    if !parsed.username().is_empty() || parsed.password().is_some() || parsed.port().is_some() {
        return Err(DbError::Validation(
            "Jimaku download URL must not contain credentials or custom ports".into(),
        ));
    }
    let host = parsed
        .host_str()
        .map(|h| h.to_ascii_lowercase())
        .unwrap_or_default();
    if host != "jimaku.cc" && !host.ends_with(".jimaku.cc") {
        return Err(DbError::Validation(
            "Jimaku download URL must point to jimaku.cc".into(),
        ));
    }
    Ok(parsed.to_string())
}

fn file_extension_lower(name: &str) -> String {
    let lower = name.trim().to_ascii_lowercase();
    if lower.ends_with(".srt.gz") {
        return "srt.gz".to_string();
    }
    if lower.ends_with(".ass.gz") {
        return "ass.gz".to_string();
    }
    if lower.ends_with(".ssa.gz") {
        return "ssa.gz".to_string();
    }
    if lower.ends_with(".vtt.gz") {
        return "vtt.gz".to_string();
    }
    lower
        .rsplit('.')
        .next()
        .filter(|ext| *ext != lower && ext.len() <= 8)
        .unwrap_or("")
        .to_string()
}

fn is_supported_subtitle_ext(ext: &str) -> bool {
    matches!(ext, "srt" | "ass" | "ssa" | "vtt")
}

fn is_supported_gzip_subtitle_ext(ext: &str) -> bool {
    matches!(ext, "srt.gz" | "ass.gz" | "ssa.gz" | "vtt.gz")
}

fn sanitize_archive_member(name: &str) -> Option<String> {
    let normalized = name.replace('\\', "/");
    if normalized.is_empty()
        || normalized.ends_with('/')
        || normalized.starts_with('/')
        || normalized.contains('\0')
    {
        return None;
    }
    for segment in normalized.split('/') {
        if segment.is_empty() || segment == "." || segment == ".." {
            return None;
        }
    }
    if normalized.starts_with("__MACOSX/") {
        return None;
    }
    Some(normalized)
}

#[derive(Debug, Deserialize)]
struct RawJimakuFlags {
    #[serde(default)]
    anime: bool,
    #[serde(default)]
    movie: bool,
    #[serde(default)]
    unverified: bool,
    #[serde(default)]
    external: bool,
    #[serde(default)]
    adult: bool,
}

#[derive(Debug, Deserialize)]
struct RawJimakuEntry {
    id: u64,
    #[serde(default)]
    name: String,
    #[serde(default)]
    english_name: Option<String>,
    #[serde(default)]
    japanese_name: Option<String>,
    #[serde(default)]
    anilist_id: Option<u64>,
    #[serde(default)]
    flags: Option<RawJimakuFlags>,
    #[serde(default)]
    last_modified: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RawJimakuFile {
    url: String,
    name: String,
    #[serde(default)]
    size: u64,
    #[serde(default)]
    last_modified: Option<String>,
}

pub fn parse_entries_json(body: &str) -> Result<Vec<JimakuEntry>, DbError> {
    let raw: Vec<RawJimakuEntry> = serde_json::from_str(body)
        .map_err(|e| DbError::Validation(format!("Failed to parse Jimaku search results: {e}")))?;
    Ok(raw
        .into_iter()
        .map(|item| {
            let flags = item
                .flags
                .map(|f| JimakuEntryFlags {
                    anime: f.anime,
                    movie: f.movie,
                    unverified: f.unverified,
                    external: f.external,
                    adult: f.adult,
                })
                .unwrap_or_default();
            JimakuEntry {
                id: item.id,
                name: item.name,
                english_name: item.english_name.filter(|s| !s.trim().is_empty()),
                japanese_name: item.japanese_name.filter(|s| !s.trim().is_empty()),
                anilist_id: item.anilist_id,
                flags,
                last_modified: item.last_modified,
            }
        })
        .collect())
}

pub fn parse_files_json(body: &str) -> Result<Vec<JimakuFile>, DbError> {
    let raw: Vec<RawJimakuFile> = serde_json::from_str(body)
        .map_err(|e| DbError::Validation(format!("Failed to parse Jimaku files list: {e}")))?;
    Ok(raw
        .into_iter()
        .filter_map(|item| {
            let validated_url = validate_jimaku_download_url(&item.url).ok()?;
            let ext = file_extension_lower(&item.name);
            let is_archive = ext == "zip";
            if !is_supported_subtitle_ext(&ext)
                && !is_supported_gzip_subtitle_ext(&ext)
                && !is_archive
            {
                return None;
            }
            Some(JimakuFile {
                url: validated_url,
                name: item.name,
                size: item.size,
                last_modified: item.last_modified,
                extension: ext,
                is_archive,
            })
        })
        .collect())
}

pub async fn test_connection(
    db: &DbHandle,
    override_key: Option<String>,
) -> Result<JimakuTestResult, DbError> {
    let api_key = match resolve_api_key(db, override_key.as_deref()).await {
        Ok(k) => k,
        Err(e) => {
            return Ok(JimakuTestResult {
                ok: false,
                message: e.to_string(),
            });
        }
    };
    let mut url = Url::parse(&format!("{JIMAKU_API_BASE}/entries/search"))
        .map_err(|e| DbError::Validation(format!("Invalid Jimaku URL: {e}")))?;
    url.query_pairs_mut()
        .append_pair("query", "frieren")
        .append_pair("anime", "true");

    match fetch_public_text(
        url.as_str(),
        FetchMethod::Get,
        None,
        Some(jimaku_api_headers(&api_key)),
    )
    .await
    {
        Ok(body) => match parse_entries_json(&body) {
            Ok(_) => Ok(JimakuTestResult {
                ok: true,
                message: "Connected to Jimaku API successfully.".to_string(),
            }),
            Err(e) => Ok(JimakuTestResult {
                ok: false,
                message: e.to_string(),
            }),
        },
        Err(err) => Ok(JimakuTestResult {
            ok: false,
            message: map_fetch_error(err).to_string(),
        }),
    }
}

pub async fn search_entries(
    db: &DbHandle,
    input: JimakuSearchInput,
) -> Result<Vec<JimakuEntry>, DbError> {
    let api_key = resolve_api_key(db, None).await?;
    let query = input.query.as_deref().map(str::trim).filter(|s| !s.is_empty());
    if query.is_none() && input.anilist_id.is_none() {
        return Err(DbError::Validation(
            "Enter a show title or AniList ID to search Jimaku.".into(),
        ));
    }

    let mut url = Url::parse(&format!("{JIMAKU_API_BASE}/entries/search"))
        .map_err(|e| DbError::Validation(format!("Invalid Jimaku search URL: {e}")))?;
    {
        let mut qp = url.query_pairs_mut();
        if let Some(q) = query {
            qp.append_pair("query", q);
        }
        if let Some(aid) = input.anilist_id {
            qp.append_pair("anilist_id", &aid.to_string());
        }
        qp.append_pair("anime", if input.anime { "true" } else { "false" });
        qp.append_pair("movies", if input.movies { "true" } else { "false" });
        qp.append_pair("tv", if input.tv { "true" } else { "false" });
    }

    let body = fetch_public_text(
        url.as_str(),
        FetchMethod::Get,
        None,
        Some(jimaku_api_headers(&api_key)),
    )
    .await
    .map_err(map_fetch_error)?;

    parse_entries_json(&body)
}

pub async fn list_entry_files(
    db: &DbHandle,
    entry_id: u64,
    episode: Option<u32>,
    name_filter: Option<&str>,
) -> Result<Vec<JimakuFile>, DbError> {
    let api_key = resolve_api_key(db, None).await?;
    let mut url = Url::parse(&format!("{JIMAKU_API_BASE}/entries/{entry_id}/files"))
        .map_err(|e| DbError::Validation(format!("Invalid Jimaku files URL: {e}")))?;
    {
        let mut qp = url.query_pairs_mut();
        if let Some(ep) = episode {
            qp.append_pair("episode", &ep.to_string());
        }
        if let Some(nf) = name_filter.map(str::trim).filter(|s| !s.is_empty()) {
            qp.append_pair("name", nf);
        }
    }

    let body = fetch_public_text(
        url.as_str(),
        FetchMethod::Get,
        None,
        Some(jimaku_api_headers(&api_key)),
    )
    .await
    .map_err(map_fetch_error)?;

    parse_files_json(&body)
}

fn list_zip_subtitle_entries(zip_bytes: &[u8]) -> Result<Vec<JimakuArchiveEntry>, DbError> {
    let reader = Cursor::new(zip_bytes);
    let mut archive = zip::ZipArchive::new(reader)
        .map_err(|e| DbError::Validation(format!("Could not read ZIP subtitle pack: {e}")))?;
    let count = archive.len().min(MAX_ARCHIVE_ENTRIES);
    let mut entries = Vec::new();
    for idx in 0..count {
        let Ok(file) = archive.by_index(idx) else {
            continue;
        };
        if file.is_dir() || file.is_symlink() || file.enclosed_name().is_none() {
            continue;
        }
        let Ok(raw_name) = file.name() else {
            continue;
        };
        let Some(safe_path) = sanitize_archive_member(&raw_name) else {
            continue;
        };
        let ext = file_extension_lower(&safe_path);
        if !is_supported_subtitle_ext(&ext) {
            continue;
        }
        let display_name = safe_path
            .rsplit('/')
            .next()
            .unwrap_or(&safe_path)
            .to_string();
        entries.push(JimakuArchiveEntry {
            member_path: safe_path,
            display_name,
            extension: ext,
            size: file.size(),
        });
    }
    entries.sort_by(|a, b| a.member_path.cmp(&b.member_path));
    Ok(entries)
}

fn extract_zip_subtitle_member(
    zip_bytes: &[u8],
    requested_member: Option<&str>,
) -> Result<(String, Vec<u8>), DbError> {
    let entries = list_zip_subtitle_entries(zip_bytes)?;
    if entries.is_empty() {
        return Err(DbError::Validation(
            "No supported subtitle files (.srt, .ass, .ssa, .vtt) were found inside this ZIP pack."
                .into(),
        ));
    }
    let chosen = if let Some(req) = requested_member.map(str::trim).filter(|s| !s.is_empty()) {
        let safe_req = sanitize_archive_member(req)
            .ok_or_else(|| DbError::Validation("Invalid archive member path".into()))?;
        entries
            .into_iter()
            .find(|e| e.member_path == safe_req)
            .ok_or_else(|| {
                DbError::NotFound("Selected subtitle file was not found in the ZIP pack.".into())
            })?
    } else if entries.len() == 1 {
        entries.into_iter().next().unwrap()
    } else {
        return Err(DbError::Validation(
            "This ZIP pack contains multiple subtitle files; pick a specific episode file to attach."
                .into(),
        ));
    };

    let reader = Cursor::new(zip_bytes);
    let mut archive = zip::ZipArchive::new(reader)
        .map_err(|e| DbError::Validation(format!("Could not read ZIP subtitle pack: {e}")))?;
    let count = archive.len().min(MAX_ARCHIVE_ENTRIES);
    let mut found_idx = None;
    for idx in 0..count {
        let Ok(file) = archive.by_index(idx) else {
            continue;
        };
        if file.is_dir() || file.is_symlink() || file.enclosed_name().is_none() {
            continue;
        }
        let Ok(raw_name) = file.name() else {
            continue;
        };
        if sanitize_archive_member(&raw_name).as_deref() == Some(chosen.member_path.as_str()) {
            found_idx = Some(idx);
            break;
        }
    }
    let member_idx = found_idx.ok_or_else(|| {
        DbError::NotFound("Selected subtitle file was not found in the ZIP pack.".into())
    })?;
    let mut member = archive.by_index(member_idx).map_err(|e| {
        DbError::Validation(format!("Could not open subtitle file in ZIP pack: {e}"))
    })?;
    let mut buf = Vec::new();
    let limit = (MAX_EXTRACTED_SUBTITLE_BYTES + 1) as u64;
    member
        .by_ref()
        .take(limit)
        .read_to_end(&mut buf)
        .map_err(|e| DbError::Validation(format!("Failed reading subtitle from ZIP: {e}")))?;
    if buf.len() > MAX_EXTRACTED_SUBTITLE_BYTES {
        return Err(DbError::Validation(
            "Extracted subtitle exceeds 20 MiB safety limit.".into(),
        ));
    }
    Ok((chosen.display_name, buf))
}

fn decompress_gzip_subtitle(bytes: &[u8]) -> Result<Vec<u8>, DbError> {
    let decoder = GzDecoder::new(Cursor::new(bytes));
    let mut out = Vec::new();
    let limit = (MAX_EXTRACTED_SUBTITLE_BYTES + 1) as u64;
    decoder
        .take(limit)
        .read_to_end(&mut out)
        .map_err(|e| DbError::Validation(format!("Failed to decompress gzip subtitle: {e}")))?;
    if out.len() > MAX_EXTRACTED_SUBTITLE_BYTES {
        return Err(DbError::Validation(
            "Decompressed subtitle exceeds 20 MiB safety limit.".into(),
        ));
    }
    Ok(out)
}

pub async fn inspect_archive_file(
    input: JimakuInspectArchiveInput,
) -> Result<JimakuArchivePreview, DbError> {
    let url = validate_jimaku_download_url(&input.file_url)?;
    // Download without Authorization header so API key is never sent to CDN/file downloads.
    let bytes = fetch_public_bytes(&url, FetchMethod::Get, None, None, MAX_JIMAKU_DOWNLOAD_BYTES)
        .await
        .map_err(map_fetch_error)?;
    let entries = list_zip_subtitle_entries(&bytes)?;
    Ok(JimakuArchivePreview {
        archive_name: input.file_name,
        entries,
    })
}

pub async fn download_and_attach_subtitle(
    db: &DbHandle,
    media_assets: &MediaAssetStore,
    input: JimakuDownloadSubtitleInput,
) -> Result<VideoSubtitleTrack, DbError> {
    let url = validate_jimaku_download_url(&input.file_url)?;
    let raw_bytes =
        fetch_public_bytes(&url, FetchMethod::Get, None, None, MAX_JIMAKU_DOWNLOAD_BYTES)
            .await
            .map_err(map_fetch_error)?;

    let ext = file_extension_lower(&input.file_name);
    let (final_name, final_bytes) = if ext == "zip" {
        extract_zip_subtitle_member(&raw_bytes, input.archive_member.as_deref())?
    } else if is_supported_gzip_subtitle_ext(&ext) {
        let stripped = input
            .file_name
            .trim()
            .strip_suffix(".gz")
            .or_else(|| input.file_name.trim().strip_suffix(".GZ"))
            .unwrap_or(&input.file_name)
            .to_string();
        let decompressed = decompress_gzip_subtitle(&raw_bytes)?;
        (stripped, decompressed)
    } else if is_supported_subtitle_ext(&ext) {
        (input.file_name.trim().to_string(), raw_bytes)
    } else {
        return Err(DbError::Validation(format!(
            "Unsupported Jimaku subtitle format: .{ext}"
        )));
    };

    let uid = input.unit_uid.clone();
    let store = media_assets.clone();
    let dev = db.device_id().to_string();
    db.write(DbPriority::High, move |conn| {
        let mut track =
            attach_unit_subtitle_bytes(conn, &store, &dev, &uid, &final_name, &final_bytes)?;
        track.source = Some("jimaku".to_string());
        Ok(track)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sync::snapshot::WHITELISTED_SYNC_SETTINGS;

    #[test]
    fn jimaku_config_key_is_never_synced() {
        assert!(!WHITELISTED_SYNC_SETTINGS.contains(&JIMAKU_CONFIG_SETTING_KEY));
    }

    #[test]
    fn masks_api_key_without_leaking_secret() {
        assert_eq!(mask_api_key_hint(""), None);
        assert_eq!(mask_api_key_hint("short"), Some("••••••".to_string()));
        assert_eq!(
            mask_api_key_hint("jmk_1234567890abcd"),
            Some("••••abcd".to_string())
        );
    }

    #[test]
    fn validates_jimaku_download_url_host_and_scheme() {
        assert!(validate_jimaku_download_url("https://jimaku.cc/entry/1/download/ep1.ass").is_ok());
        assert!(
            validate_jimaku_download_url("https://cdn.jimaku.cc/subtitles/ep1.srt").is_ok()
        );
        assert!(validate_jimaku_download_url("http://jimaku.cc/sub.srt").is_err());
        assert!(validate_jimaku_download_url("https://evil.example.com/sub.srt").is_err());
        assert!(validate_jimaku_download_url("https://jimaku.cc.evil.com/sub.srt").is_err());
        assert!(validate_jimaku_download_url("http://127.0.0.1:8080/sub.srt").is_err());
    }

    #[test]
    fn sanitizes_zip_member_paths_against_traversal() {
        assert_eq!(
            sanitize_archive_member("Season 1/Ep01.ass"),
            Some("Season 1/Ep01.ass".to_string())
        );
        assert_eq!(sanitize_archive_member("../escape.srt"), None);
        assert_eq!(sanitize_archive_member("/etc/passwd"), None);
        assert_eq!(sanitize_archive_member("__MACOSX/._ep01.srt"), None);
    }

    #[test]
    fn parses_jimaku_entries_and_filters_supported_files() {
        let entries_json = r#"[{
            "id": 42,
            "name": "Sousou no Frieren",
            "english_name": "Frieren: Beyond Journey's End",
            "japanese_name": "葬送のフリーレン",
            "anilist_id": 154587,
            "flags": { "anime": true, "movie": false },
            "last_modified": "2025-01-15T12:00:00Z"
        }]"#;
        let entries = parse_entries_json(entries_json).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].id, 42);
        assert_eq!(entries[0].anilist_id, Some(154587));
        assert!(entries[0].flags.anime);

        let files_json = r#"[
            {
                "url": "https://jimaku.cc/entry/42/download/ep01.ass",
                "name": "Frieren.S01E01.ja.ass",
                "size": 45120,
                "last_modified": "2025-01-15T12:00:00Z"
            },
            {
                "url": "https://jimaku.cc/entry/42/download/season1.zip",
                "name": "Frieren.S01.zip",
                "size": 240000
            },
            {
                "url": "https://evil.example.com/bad.srt",
                "name": "bad.srt",
                "size": 100
            }
        ]"#;
        let files = parse_files_json(files_json).unwrap();
        assert_eq!(files.len(), 2);
        assert_eq!(files[0].extension, "ass");
        assert!(!files[0].is_archive);
        assert!(files[1].is_archive);
    }
}

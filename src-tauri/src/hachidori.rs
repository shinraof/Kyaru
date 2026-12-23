//! Zero-fork embedded Hachidori (`hoshidicts` Wasm + OPFS/IDBFS) runtime store,
//! safe archive installer, loopback host controller, and dynamic HTTP shim proxy.
//!
//! Extracted Hachidori files under `<app_data_dir>/hachidori/ext/` are never
//! modified on disk; all `chrome.*` polyfill and fetch-relay shims are injected
//! purely into HTTP responses at serve time.

use std::io::{Read, Write};
use std::net::SocketAddr;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::Body;
use axum::extract::{DefaultBodyLimit, Path as AxumPath, Query, Request, State};
use axum::http::{header, HeaderValue, Method, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::sync::oneshot;
use uuid::Uuid;
use zip::ZipArchive;

use crate::anki::{strip_anki_html_headword, validate_anki_endpoint, AnkiSyncConfig};
use crate::db::{DbError, DbHandle};
use crate::dictionary::DEFAULT_EMBEDDED_HACHIDORI_PORT;
use crate::remote_fetch::{self, MAX_DICTIONARY_ARCHIVE_BYTES};
use crate::telemetry::runtime::{MiningEventInput, TelemetryRuntime};

pub const HACHIDORI_VERSION: &str = "0.6.0";
pub const HACHIDORI_RELEASE_URL: &str =
    "https://github.com/bee-san/hachidori/releases/download/0.6.0/hachidori-0.6.0-6dc503963305-chrome.zip";
pub const HACHIDORI_RELEASE_SHA256: &str =
    "be74aa0b7855b5bbebe5205363ef29eeb1129754b8536ca0415b81a3dabb3c5d";

pub const MAX_HACHIDORI_ZIP_BYTES: u64 = 40 * 1024 * 1024;
const MAX_UNPACKED_ENTRIES: usize = 2048;
const MAX_UNPACKED_FILE_BYTES: u64 = 32 * 1024 * 1024;
const MAX_UNPACKED_TOTAL_BYTES: u64 = 96 * 1024 * 1024;
const MAX_REMOTE_PROXY_BYTES: u64 = MAX_DICTIONARY_ARCHIVE_BYTES;
const MAX_ANKI_PROXY_BODY_BYTES: usize = 24 * 1024 * 1024;

const SHIM_JS_TEMPLATE: &str = include_str!("hachidori_shims/kyaru_shim.js");
const WORKER_SHIM_JS_TEMPLATE: &str = include_str!("hachidori_shims/kyaru_worker_shim.js");
const HOST_BRIDGE_JS: &str = include_str!("hachidori_shims/kyaru_host_bridge.js");

const REQUIRED_EXT_FILES: &[&str] = &[
    "manifest.json",
    "background.js",
    "offscreen.html",
    "vendor/hoshidicts.wasm",
    "vendor/hoshidicts.mjs",
];

const WORKER_ENTRYPOINTS: &[&str] = &[
    "engine-worker.js",
    "engine-worker-idbfs.js",
    "engine-worker-local.js",
    "import-worker.js",
];

const SAFE_HACHIDORI_ANKI_ACTIONS: &[&str] = &[
    "version",
    "deckNames",
    "modelNames",
    "modelFieldNames",
    "findNotes",
    "notesInfo",
    "cardsInfo",
    "canAddNotes",
    "canAddNotesWithErrorDetail",
    "addNote",
    "storeMediaFile",
    "updateNoteFields",
    "guiBrowse",
];

pub fn is_safe_anki_action_payload(body: &Value) -> bool {
    let action = body.get("action").and_then(Value::as_str).unwrap_or("");
    if SAFE_HACHIDORI_ANKI_ACTIONS.contains(&action) {
        return true;
    }
    if action == "multi" {
        let Some(actions) = body.pointer("/params/actions").and_then(Value::as_array) else {
            return false;
        };
        if actions.is_empty() || actions.len() > 64 {
            return false;
        }
        return actions.iter().all(|sub| {
            sub.get("action")
                .and_then(Value::as_str)
                .is_some_and(|name| SAFE_HACHIDORI_ANKI_ACTIONS.contains(&name))
        });
    }
    false
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct EmbeddedHachidoriStatus {
    pub installed: bool,
    pub version: Option<String>,
    pub pinned_version: String,
    pub running: bool,
    pub origin: Option<String>,
    pub host_url: Option<String>,
    pub settings_url: Option<String>,
    pub port: u16,
    pub ext_dir: Option<String>,
    pub last_error: Option<String>,
}

pub fn new_session_token() -> String {
    format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple())
}

pub fn ext_dir_for(hachidori_root: &Path) -> PathBuf {
    hachidori_root.join("ext")
}

pub fn installed_extension_version(hachidori_root: &Path) -> Option<String> {
    let manifest_path = ext_dir_for(hachidori_root).join("manifest.json");
    let text = std::fs::read_to_string(manifest_path).ok()?;
    let val: Value = serde_json::from_str(&text).ok()?;
    val.get("version")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
}

fn validate_rel_archive_path(raw: &str) -> Result<PathBuf, DbError> {
    if raw.contains('\0') {
        return Err(DbError::Validation("Archive entry contains NUL byte".into()));
    }
    let normalized = raw.replace('\\', "/");
    let p = Path::new(&normalized);
    if p.is_absolute() {
        return Err(DbError::Validation(format!(
            "Archive entry uses absolute path: {raw}"
        )));
    }
    let mut clean = PathBuf::new();
    for comp in p.components() {
        match comp {
            Component::Normal(part) => clean.push(part),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(DbError::Validation(format!(
                    "Archive entry attempts path traversal: {raw}"
                )));
            }
        }
    }
    Ok(clean)
}

/// Safely unpacks a Hachidori Chrome extension `.zip` archive into
/// `<hachidori_root>/ext` without mutating any extracted file.
///
/// Supports either archive-root `manifest.json` or a single top-level wrapper
/// directory containing `manifest.json`.
pub fn unpack_hachidori_zip(zip_path: &Path, hachidori_root: &Path) -> Result<String, DbError> {
    let file = std::fs::File::open(zip_path)?;
    let mut archive = ZipArchive::new(file)
        .map_err(|e| DbError::Validation(format!("Invalid Hachidori ZIP archive: {e}")))?;

    if archive.is_empty() || archive.len() > MAX_UNPACKED_ENTRIES {
        return Err(DbError::Validation(format!(
            "Hachidori ZIP entry count {} out of allowed range (1..={MAX_UNPACKED_ENTRIES})",
            archive.len()
        )));
    }

    // First pass: validate entries and detect optional single top-level wrapper dir.
    let mut has_root_manifest = false;
    let mut single_wrapper: Option<String> = None;
    let mut wrapper_conflict = false;
    for i in 0..archive.len() {
        let entry = archive
            .by_index(i)
            .map_err(|e| DbError::Validation(format!("ZIP read error: {e}")))?;
        let is_unix_symlink = entry
            .unix_mode()
            .is_some_and(|m| (m & 0o170000) == 0o120000);
        let entry_name = entry
            .name()
            .map_err(|e| DbError::Validation(format!("Invalid archive entry name: {e}")))?
            .to_string();
        if entry.is_symlink() || is_unix_symlink {
            return Err(DbError::Validation(format!(
                "Archive contains disallowed symlink entry: {entry_name}"
            )));
        }
        let rel = validate_rel_archive_path(&entry_name)?;
        if rel.as_os_str().is_empty() {
            continue;
        }
        let comps: Vec<_> = rel.components().collect();
        if comps.len() == 1 && rel == Path::new("manifest.json") {
            has_root_manifest = true;
        } else if let Some(Component::Normal(first)) = comps.first() {
            let first_str = first.to_string_lossy().to_string();
            match &single_wrapper {
                None => single_wrapper = Some(first_str),
                Some(prev) if prev != &first_str => wrapper_conflict = true,
                _ => {}
            }
        }
    }

    let strip_prefix = if has_root_manifest || wrapper_conflict {
        None
    } else {
        single_wrapper
    };

    std::fs::create_dir_all(hachidori_root)?;
    let staging_dir = tempfile::Builder::new()
        .prefix(".ext-staging-")
        .tempdir_in(hachidori_root)?;

    let mut total_bytes: u64 = 0;
    for i in 0..archive.len() {
        let entry = archive
            .by_index(i)
            .map_err(|e| DbError::Validation(format!("ZIP read error: {e}")))?;
        if entry.is_dir() {
            continue;
        }
        let entry_name = entry
            .name()
            .map_err(|e| DbError::Validation(format!("Invalid archive entry name: {e}")))?
            .to_string();
        let rel = validate_rel_archive_path(&entry_name)?;
        let target_rel = if let Some(ref prefix) = strip_prefix {
            match rel.strip_prefix(prefix) {
                Ok(r) if !r.as_os_str().is_empty() => r.to_path_buf(),
                _ => continue,
            }
        } else {
            rel
        };
        if target_rel.as_os_str().is_empty() {
            continue;
        }

        let dest = staging_dir.path().join(&target_rel);
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent)?;
        }

        let mut reader = entry.take(MAX_UNPACKED_FILE_BYTES + 1);
        let mut out_file = std::fs::File::create(&dest)?;
        let mut buf = [0u8; 64 * 1024];
        let mut file_bytes: u64 = 0;
        loop {
            let n = reader.read(&mut buf)?;
            if n == 0 {
                break;
            }
            file_bytes += n as u64;
            if file_bytes > MAX_UNPACKED_FILE_BYTES {
                return Err(DbError::Validation(format!(
                    "Archive file exceeds {MAX_UNPACKED_FILE_BYTES} byte limit: {}",
                    target_rel.display()
                )));
            }
            total_bytes += n as u64;
            if total_bytes > MAX_UNPACKED_TOTAL_BYTES {
                return Err(DbError::Validation(format!(
                    "Archive total unpacked size exceeds {MAX_UNPACKED_TOTAL_BYTES} bytes"
                )));
            }
            out_file.write_all(&buf[..n])?;
        }
    }

    for required in REQUIRED_EXT_FILES {
        if !staging_dir.path().join(required).is_file() {
            return Err(DbError::Validation(format!(
                "Archive is missing required Hachidori file: {required}"
            )));
        }
    }

    let manifest_text = std::fs::read_to_string(staging_dir.path().join("manifest.json"))?;
    let manifest_json: Value = serde_json::from_str(&manifest_text)
        .map_err(|e| DbError::Validation(format!("Invalid Hachidori manifest.json: {e}")))?;
    let version = manifest_json
        .get("version")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| DbError::Validation("Hachidori manifest.json missing version".into()))?
        .to_string();

    let ext_dir = ext_dir_for(hachidori_root);
    let backup_dir = hachidori_root.join(format!(".ext-old-{}", Uuid::new_v4().simple()));
    let staging_path = staging_dir.keep();

    let had_existing = ext_dir.exists();
    if had_existing {
        std::fs::rename(&ext_dir, &backup_dir)?;
    }
    if let Err(err) = std::fs::rename(&staging_path, &ext_dir) {
        if had_existing {
            let _ = std::fs::rename(&backup_dir, &ext_dir);
        }
        let _ = std::fs::remove_dir_all(&staging_path);
        return Err(DbError::Io(err));
    }
    if backup_dir.exists() {
        let _ = std::fs::remove_dir_all(&backup_dir);
    }

    Ok(version)
}

/// Downloads the pinned official Hachidori Chrome release ZIP over SSRF-hardened
/// HTTPS, verifies its SHA-256 digest, and unpacks it atomically.
pub async fn install_from_official_release(hachidori_root: &Path) -> Result<String, DbError> {
    std::fs::create_dir_all(hachidori_root)?;
    let tmp = tempfile::Builder::new()
        .prefix("hachidori-dl-")
        .suffix(".zip")
        .tempfile_in(hachidori_root)?;
    let dl = remote_fetch::fetch_public_to_file(
        HACHIDORI_RELEASE_URL,
        tmp.path(),
        None,
        MAX_HACHIDORI_ZIP_BYTES,
    )
    .await
    .map_err(|e| DbError::Validation(format!("Failed to download Hachidori release: {e}")))?;

    if !dl.sha256.eq_ignore_ascii_case(HACHIDORI_RELEASE_SHA256) {
        return Err(DbError::Validation(format!(
            "Hachidori release SHA-256 mismatch (expected {HACHIDORI_RELEASE_SHA256}, got {})",
            dl.sha256
        )));
    }

    let root = hachidori_root.to_path_buf();
    let zip_path = tmp.path().to_path_buf();
    let version = tokio::task::spawn_blocking(move || unpack_hachidori_zip(&zip_path, &root))
        .await
        .map_err(|e| DbError::Validation(format!("Hachidori unpack task failed: {e}")))??;
    Ok(version)
}

/// Installs an embedded Hachidori runtime from caller-supplied `.zip` bytes.
pub async fn install_from_zip_bytes(
    hachidori_root: &Path,
    bytes: &[u8],
) -> Result<String, DbError> {
    if bytes.is_empty() {
        return Err(DbError::Validation("Hachidori ZIP archive is empty".into()));
    }
    if bytes.len() as u64 > MAX_HACHIDORI_ZIP_BYTES {
        return Err(DbError::Validation(format!(
            "Hachidori ZIP archive exceeds {MAX_HACHIDORI_ZIP_BYTES} byte limit"
        )));
    }
    std::fs::create_dir_all(hachidori_root)?;
    let mut tmp = tempfile::Builder::new()
        .prefix("hachidori-import-")
        .suffix(".zip")
        .tempfile_in(hachidori_root)?;
    tmp.write_all(bytes)?;
    tmp.flush()?;

    let root = hachidori_root.to_path_buf();
    let zip_path = tmp.path().to_path_buf();
    tokio::task::spawn_blocking(move || unpack_hachidori_zip(&zip_path, &root))
        .await
        .map_err(|e| DbError::Validation(format!("Hachidori unpack task failed: {e}")))?
}

pub fn uninstall_extension(hachidori_root: &Path) -> Result<(), DbError> {
    let ext_dir = ext_dir_for(hachidori_root);
    if ext_dir.exists() {
        std::fs::remove_dir_all(&ext_dir)?;
    }
    Ok(())
}

// =========================================================================
// HTTP Shim Injection & Router
// =========================================================================

fn normalize_base_prefix(raw: &str) -> String {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.is_empty() || trimmed == "/" {
        String::new()
    } else if trimmed.starts_with('/') {
        trimmed.to_string()
    } else {
        format!("/{trimmed}")
    }
}

fn dynamic_base_url_js_expr(base_prefix: &str) -> String {
    if base_prefix.is_empty() {
        "location.origin".to_string()
    } else {
        let escaped = serde_json::to_string(base_prefix).unwrap_or_else(|_| "\"\"".to_string());
        format!("(location.origin + {escaped})")
    }
}

/// Injects `<script src="{prefix}/__kyaru_shim.js"></script>` immediately after
/// the opening `<head...>` tag (case-insensitive) in HTTP response bytes only.
pub fn inject_html_shim(html_bytes: &[u8], base_prefix: &str) -> Vec<u8> {
    let prefix = normalize_base_prefix(base_prefix);
    let script_tag = format!(r#"<script src="{prefix}/__kyaru_shim.js"></script>"#);
    let lower: Vec<u8> = html_bytes.iter().map(u8::to_ascii_lowercase).collect();

    if let Some(pos) = find_head_open_end(&lower) {
        let mut out = Vec::with_capacity(html_bytes.len() + script_tag.len() + 2);
        out.extend_from_slice(&html_bytes[..pos]);
        out.extend_from_slice(b"\n    ");
        out.extend_from_slice(script_tag.as_bytes());
        out.extend_from_slice(&html_bytes[pos..]);
        return out;
    }

    let mut out = Vec::with_capacity(html_bytes.len() + script_tag.len() + 1);
    out.extend_from_slice(script_tag.as_bytes());
    out.push(b'\n');
    out.extend_from_slice(html_bytes);
    out
}

fn find_head_open_end(lower_html: &[u8]) -> Option<usize> {
    let needle = b"<head";
    let mut i = 0;
    while i + needle.len() <= lower_html.len() {
        if &lower_html[i..i + needle.len()] == needle {
            let next_byte = lower_html.get(i + needle.len()).copied();
            if matches!(next_byte, Some(b'>' | b' ' | b'\t' | b'\r' | b'\n' | b'/')) {
                if let Some(rel_gt) = lower_html[i + needle.len()..].iter().position(|&b| b == b'>')
                {
                    return Some(i + needle.len() + rel_gt + 1);
                }
            }
        }
        i += 1;
    }
    None
}

/// Prepends `import "{prefix}/__kyaru_worker_shim.js";\n` in HTTP response bytes only.
pub fn inject_worker_shim(js_bytes: &[u8], base_prefix: &str) -> Vec<u8> {
    let prefix = normalize_base_prefix(base_prefix);
    let line = format!(r#"import "{prefix}/__kyaru_worker_shim.js";"#);
    let mut out = Vec::with_capacity(js_bytes.len() + line.len() + 1);
    out.extend_from_slice(line.as_bytes());
    out.push(b'\n');
    out.extend_from_slice(js_bytes);
    out
}

fn mime_for_ext_path(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .as_deref()
    {
        Some("html" | "htm") => "text/html; charset=utf-8",
        Some("js" | "mjs" | "cjs") => "application/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("wasm") => "application/wasm",
        Some("json") => "application/json; charset=utf-8",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("webp") => "image/webp",
        Some("avif") => "image/avif",
        Some("gif") => "image/gif",
        Some("ico") => "image/x-icon",
        Some("woff2") => "font/woff2",
        Some("woff") => "font/woff",
        Some("ttf") => "font/ttf",
        Some("txt" | "md") => "text/plain; charset=utf-8",
        Some("map") => "application/json; charset=utf-8",
        _ => "application/octet-stream",
    }
}

#[derive(Clone)]
struct HachidoriRouterState {
    ext_dir: PathBuf,
    db: DbHandle,
    telemetry: TelemetryRuntime,
    session_token: String,
    base_prefix: String,
    anki_client: reqwest::Client,
}

fn verify_session_token(headers: &axum::http::HeaderMap, expected: &str) -> bool {
    headers
        .get("x-kyaru-hachidori-token")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|got| got == expected)
}

fn with_corp_header(mut resp: Response) -> Response {
    resp.headers_mut().insert(
        "Cross-Origin-Resource-Policy",
        HeaderValue::from_static("cross-origin"),
    );
    resp
}

async fn host_html_handler(State(state): State<HachidoriRouterState>) -> Response {
    let p = &state.base_prefix;
    let html = format!(
        r#"<!doctype html>
<html lang="en">
  <head>
    <meta charset="utf-8" />
    <title>Kyaru Hachidori Host</title>
    <script src="{p}/__kyaru_shim.js" data-role="background"></script>
    <script type="module" src="{p}/background.js"></script>
  </head>
  <body>
    <iframe src="{p}/offscreen.html" title="Dictionary engine"></iframe>
    <script type="module" src="{p}/__kyaru_host_bridge.js"></script>
  </body>
</html>
"#
    );
    with_corp_header(
        (
            StatusCode::OK,
            [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
            html,
        )
            .into_response(),
    )
}

async fn shim_js_handler(State(state): State<HachidoriRouterState>) -> Response {
    let manifest_raw = std::fs::read_to_string(state.ext_dir.join("manifest.json"))
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .and_then(|v| serde_json::to_string(&v).ok())
        .unwrap_or_else(|| "{}".to_string());
    let anki_endpoint = state
        .db
        .read(|conn| Ok(AnkiSyncConfig::load(conn)?.endpoint))
        .await
        .unwrap_or_else(|_| "http://127.0.0.1:8765".to_string());

    let base_expr = dynamic_base_url_js_expr(&state.base_prefix);
    let token_json =
        serde_json::to_string(&state.session_token).unwrap_or_else(|_| "\"\"".to_string());
    let anki_json = serde_json::to_string(&anki_endpoint)
        .unwrap_or_else(|_| "\"http://127.0.0.1:8765\"".to_string());

    let rendered = SHIM_JS_TEMPLATE
        .replace("__KYARU_BASE_URL__", &base_expr)
        .replace("__KYARU_SESSION_TOKEN__", &token_json)
        .replace("__KYARU_MANIFEST_JSON__", &manifest_raw)
        .replace("__KYARU_ANKI_ENDPOINT__", &anki_json);

    with_corp_header(
        (
            StatusCode::OK,
            [
                (
                    header::CONTENT_TYPE,
                    "application/javascript; charset=utf-8",
                ),
                (header::CACHE_CONTROL, "no-store"),
            ],
            rendered,
        )
            .into_response(),
    )
}

async fn worker_shim_js_handler(State(state): State<HachidoriRouterState>) -> Response {
    let anki_endpoint = state
        .db
        .read(|conn| Ok(AnkiSyncConfig::load(conn)?.endpoint))
        .await
        .unwrap_or_else(|_| "http://127.0.0.1:8765".to_string());

    let base_expr = dynamic_base_url_js_expr(&state.base_prefix);
    let token_json =
        serde_json::to_string(&state.session_token).unwrap_or_else(|_| "\"\"".to_string());
    let anki_json = serde_json::to_string(&anki_endpoint)
        .unwrap_or_else(|_| "\"http://127.0.0.1:8765\"".to_string());

    let rendered = WORKER_SHIM_JS_TEMPLATE
        .replace("__KYARU_BASE_URL__", &base_expr)
        .replace("__KYARU_SESSION_TOKEN__", &token_json)
        .replace("__KYARU_ANKI_ENDPOINT__", &anki_json);

    with_corp_header(
        (
            StatusCode::OK,
            [
                (
                    header::CONTENT_TYPE,
                    "application/javascript; charset=utf-8",
                ),
                (header::CACHE_CONTROL, "no-store"),
            ],
            rendered,
        )
            .into_response(),
    )
}

async fn host_bridge_js_handler() -> Response {
    with_corp_header(
        (
            StatusCode::OK,
            [
                (
                    header::CONTENT_TYPE,
                    "application/javascript; charset=utf-8",
                ),
                (header::CACHE_CONTROL, "no-store"),
            ],
            HOST_BRIDGE_JS,
        )
            .into_response(),
    )
}

#[derive(Debug, Deserialize)]
struct RemoteProxyQuery {
    url: String,
}

async fn remote_proxy_handler(
    State(state): State<HachidoriRouterState>,
    headers: axum::http::HeaderMap,
    Query(query): Query<RemoteProxyQuery>,
) -> Response {
    if !verify_session_token(&headers, &state.session_token) {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({ "error": "Invalid Hachidori session token" })),
        )
            .into_response();
    }

    let (upstream, final_url) = match remote_fetch::fetch_public_stream_https(&query.url).await {
        Ok(res) => res,
        Err(remote_fetch::FetchError::BlockedAddress(msg)) => {
            return (StatusCode::FORBIDDEN, Json(json!({ "error": msg }))).into_response();
        }
        Err(remote_fetch::FetchError::InvalidUrl(msg)) => {
            return (StatusCode::BAD_REQUEST, Json(json!({ "error": msg }))).into_response();
        }
        Err(err) => {
            return (
                StatusCode::BAD_GATEWAY,
                Json(json!({ "error": err.to_string() })),
            )
                .into_response();
        }
    };

    if let Some(len) = upstream.content_length() {
        if len > MAX_REMOTE_PROXY_BYTES {
            return (
                StatusCode::PAYLOAD_TOO_LARGE,
                Json(json!({ "error": "Remote dictionary payload exceeds limit" })),
            )
                .into_response();
        }
    }

    let content_type = upstream
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("application/octet-stream")
        .to_string();
    let content_len = upstream.content_length();

    let byte_stream = upstream.bytes_stream();
    let capped_stream = futures_util::stream::unfold(
        (byte_stream, 0u64),
        |(mut stream, mut total)| async move {
            let chunk = stream.next().await?;
            match chunk {
                Ok(bytes) => {
                    total = total.saturating_add(bytes.len() as u64);
                    if total > MAX_REMOTE_PROXY_BYTES {
                        return Some((
                            Err(std::io::Error::other("Remote dictionary exceeded byte cap")),
                            (stream, total),
                        ));
                    }
                    Some((Ok(bytes), (stream, total)))
                }
                Err(err) => Some((Err(std::io::Error::other(err.to_string())), (stream, total))),
            }
        },
    );

    let mut builder = Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, content_type)
        .header("Cross-Origin-Resource-Policy", "cross-origin");
    if let Ok(hv) = HeaderValue::from_str(&final_url) {
        builder = builder.header("X-Kyaru-Final-Url", hv);
    }
    if let Some(len) = content_len {
        builder = builder.header(header::CONTENT_LENGTH, len.to_string());
    }
    builder
        .body(Body::from_stream(capped_stream))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

async fn anki_proxy_handler(
    State(state): State<HachidoriRouterState>,
    headers: axum::http::HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    if !verify_session_token(&headers, &state.session_token) {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({ "error": "Invalid Hachidori session token" })),
        )
            .into_response();
    }
    if !is_safe_anki_action_payload(&body) {
        let action = body.get("action").and_then(Value::as_str).unwrap_or("");
        return (
            StatusCode::FORBIDDEN,
            Json(json!({
                "result": null,
                "error": format!("AnkiConnect action '{action}' is not permitted via embedded Hachidori")
            })),
        )
            .into_response();
    }

    let endpoint = match state
        .db
        .read(|conn| Ok(AnkiSyncConfig::load(conn)?.endpoint))
        .await
        .and_then(|raw| validate_anki_endpoint(&raw))
    {
        Ok(ep) => ep,
        Err(err) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "result": null, "error": err.to_string() })),
            )
                .into_response();
        }
    };

    let payload_str = match serde_json::to_string(&body) {
        Ok(s) => s,
        Err(err) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "result": null, "error": err.to_string() })),
            )
                .into_response();
        }
    };

    let resp = match state
        .anki_client
        .post(&endpoint)
        .header(header::CONTENT_TYPE, "application/json")
        .body(payload_str)
        .send()
        .await
    {
        Ok(r) => r,
        Err(err) => {
            return (
                StatusCode::BAD_GATEWAY,
                Json(json!({ "result": null, "error": format!("AnkiConnect unreachable: {err}") })),
            )
                .into_response();
        }
    };

    let status = resp.status();
    let val: Value = match resp.bytes().await {
        Ok(bytes) => match serde_json::from_slice(&bytes) {
            Ok(v) => v,
            Err(err) => {
                return (
                    StatusCode::BAD_GATEWAY,
                    Json(json!({ "result": null, "error": format!("Invalid AnkiConnect JSON: {err}") })),
                )
                    .into_response();
            }
        },
        Err(err) => {
            return (
                StatusCode::BAD_GATEWAY,
                Json(json!({ "result": null, "error": format!("AnkiConnect read error: {err}") })),
            )
                .into_response();
        }
    };

    let action = body.get("action").and_then(Value::as_str).unwrap_or("");
    if status.is_success() && action == "addNote" {
        if let Some(note_id) = val.get("result").and_then(Value::as_i64) {
            let raw_headword = body
                .pointer("/params/note/fields")
                .and_then(Value::as_object)
                .and_then(|m| {
                    m.get("Word")
                        .or_else(|| m.get("Expression"))
                        .or_else(|| m.get("TargetWord"))
                        .or_else(|| m.values().next())
                })
                .and_then(Value::as_str)
                .unwrap_or("");
            let headword = strip_anki_html_headword(raw_headword);
            let has_audio = body
                .pointer("/params/note/audio")
                .and_then(Value::as_array)
                .is_some_and(|a| !a.is_empty());
            let has_screenshot = body
                .pointer("/params/note/picture")
                .and_then(Value::as_array)
                .is_some_and(|a| !a.is_empty());
            let _ = state
                .telemetry
                .ingest_mining(MiningEventInput {
                    event_uid: None,
                    work_uid: None,
                    title: None,
                    variant: None,
                    category: None,
                    unit_uid: None,
                    unit_number_label: None,
                    reading_event_uid: None,
                    lookup_event_uid: None,
                    anki_note_id: Some(note_id),
                    headword,
                    reading: None,
                    has_audio,
                    has_screenshot,
                    timestamp_ms: None,
                })
                .await;
        }
    }

    with_corp_header((status, Json(val)).into_response())
}

async fn static_ext_handler(
    State(state): State<HachidoriRouterState>,
    AxumPath(raw_path): AxumPath<String>,
) -> Response {
    let rel = match validate_rel_archive_path(&raw_path) {
        Ok(r) if !r.as_os_str().is_empty() => r,
        _ => return StatusCode::BAD_REQUEST.into_response(),
    };
    let canon_root = match std::fs::canonicalize(&state.ext_dir) {
        Ok(r) => r,
        Err(_) => {
            return (
                StatusCode::NOT_FOUND,
                Json(json!({ "error": "Embedded Hachidori is not installed" })),
            )
                .into_response();
        }
    };
    let full = canon_root.join(&rel);
    let canon_file = match std::fs::canonicalize(&full) {
        Ok(f) if f.starts_with(&canon_root) && f.is_file() => f,
        _ => return StatusCode::NOT_FOUND.into_response(),
    };
    let bytes = match std::fs::read(&canon_file) {
        Ok(b) => b,
        Err(_) => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    };

    let rel_str = rel.to_string_lossy().replace('\\', "/");
    let ext = canon_file
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    let (body, cache_control) = if ext == "html" || ext == "htm" {
        (inject_html_shim(&bytes, &state.base_prefix), "no-store")
    } else if WORKER_ENTRYPOINTS.contains(&rel_str.as_str()) {
        (inject_worker_shim(&bytes, &state.base_prefix), "no-store")
    } else {
        (bytes, "public, max-age=3600")
    };

    let mime = mime_for_ext_path(&canon_file);
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, mime)
        .header(header::CACHE_CONTROL, cache_control)
        .header("Cross-Origin-Resource-Policy", "cross-origin")
        .body(Body::from(body))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

pub fn build_hachidori_router(
    ext_dir: PathBuf,
    db: DbHandle,
    telemetry: TelemetryRuntime,
    session_token: String,
    base_prefix: String,
) -> Router {
    let anki_client = reqwest::Client::builder()
        .no_proxy()
        .connect_timeout(Duration::from_secs(3))
        .timeout(Duration::from_secs(12))
        .build()
        .unwrap_or_default();
    let state = HachidoriRouterState {
        ext_dir,
        db,
        telemetry,
        session_token,
        base_prefix: normalize_base_prefix(&base_prefix),
        anki_client,
    };

    Router::new()
        .route("/__kyaru_host.html", get(host_html_handler))
        .route("/__kyaru_shim.js", get(shim_js_handler))
        .route("/__kyaru_worker_shim.js", get(worker_shim_js_handler))
        .route("/__kyaru_host_bridge.js", get(host_bridge_js_handler))
        .route("/__kyaru_remote_proxy", get(remote_proxy_handler))
        .route(
            "/__kyaru_anki_proxy",
            post(anki_proxy_handler).layer(DefaultBodyLimit::max(MAX_ANKI_PROXY_BODY_BYTES)),
        )
        .route("/{*path}", get(static_ext_handler))
        .with_state(state)
}

// =========================================================================
// Desktop Loopback Host Controller
// =========================================================================

fn is_loopback_host_header(raw_host: &str) -> bool {
    let trimmed = raw_host.trim();
    if trimmed.is_empty() {
        return false;
    }
    let host_only = if trimmed.starts_with('[') {
        trimmed
            .split(']')
            .next()
            .map(|s| s.trim_start_matches('['))
            .unwrap_or("")
    } else {
        trimmed.split(':').next().unwrap_or("")
    };
    host_only.eq_ignore_ascii_case("localhost")
        || host_only == "127.0.0.1"
        || host_only == "::1"
}

async fn guard_loopback_host(req: Request, next: Next) -> Response {
    if let Some(host_val) = req.headers().get(header::HOST) {
        let Ok(host_str) = host_val.to_str() else {
            return StatusCode::FORBIDDEN.into_response();
        };
        if !is_loopback_host_header(host_str) {
            return StatusCode::FORBIDDEN.into_response();
        }
    }
    if req.method() == Method::OPTIONS {
        return StatusCode::NO_CONTENT.into_response();
    }
    next.run(req).await
}

struct RunningHost {
    port: u16,
    shutdown_tx: oneshot::Sender<()>,
    join_handle: tokio::task::JoinHandle<()>,
}

#[derive(Clone)]
pub struct HachidoriHostController {
    hachidori_root: PathBuf,
    db: DbHandle,
    telemetry: TelemetryRuntime,
    session_token: String,
    inner: Arc<Mutex<Option<RunningHost>>>,
    last_error: Arc<Mutex<Option<String>>>,
}

impl HachidoriHostController {
    pub fn new(hachidori_root: PathBuf, db: DbHandle, telemetry: TelemetryRuntime) -> Self {
        Self {
            hachidori_root,
            db,
            telemetry,
            session_token: new_session_token(),
            inner: Arc::new(Mutex::new(None)),
            last_error: Arc::new(Mutex::new(None)),
        }
    }

    pub fn root_dir(&self) -> &Path {
        &self.hachidori_root
    }

    pub fn session_token(&self) -> &str {
        &self.session_token
    }

    pub async fn start_or_restart(&self, requested_port: u16) {
        let port = if requested_port == 0 {
            DEFAULT_EMBEDDED_HACHIDORI_PORT
        } else {
            requested_port.clamp(1024, 65535)
        };

        // Keep running if already bound to the exact requested port.
        let already_running = self
            .inner
            .lock()
            .ok()
            .and_then(|g| g.as_ref().map(|h| h.port == port))
            .unwrap_or(false);
        if already_running {
            return;
        }

        self.stop().await;

        if let Ok(mut err) = self.last_error.lock() {
            *err = None;
        }

        if installed_extension_version(&self.hachidori_root).is_none() {
            return;
        }

        let addr: SocketAddr = ([127, 0, 0, 1], port).into();
        let listener = match tokio::net::TcpListener::bind(addr).await {
            Ok(l) => l,
            Err(e) => {
                if let Ok(mut err) = self.last_error.lock() {
                    *err = Some(format!("Failed to bind Hachidori host on {addr}: {e}"));
                }
                return;
            }
        };

        let router = build_hachidori_router(
            ext_dir_for(&self.hachidori_root),
            self.db.clone(),
            self.telemetry.clone(),
            self.session_token.clone(),
            String::new(),
        )
        .layer(middleware::from_fn(guard_loopback_host));

        let (shutdown_tx, shutdown_rx) = oneshot::channel::<()>();
        let join_handle = tokio::spawn(async move {
            let _ = axum::serve(listener, router)
                .with_graceful_shutdown(async move {
                    let _ = shutdown_rx.await;
                })
                .await;
        });

        if let Ok(mut guard) = self.inner.lock() {
            *guard = Some(RunningHost {
                port,
                shutdown_tx,
                join_handle,
            });
        }
    }

    pub async fn stop(&self) {
        let prev = self.inner.lock().ok().and_then(|mut g| g.take());
        if let Some(old) = prev {
            let _ = old.shutdown_tx.send(());
            let _ = old.join_handle.await;
        }
    }

    pub fn status(&self, configured_port: u16, redact_paths: bool) -> EmbeddedHachidoriStatus {
        let version = installed_extension_version(&self.hachidori_root);
        let installed = version.is_some();
        let running_port = self
            .inner
            .lock()
            .ok()
            .and_then(|g| g.as_ref().map(|h| h.port));
        let running = running_port.is_some();
        let port = running_port.unwrap_or(if configured_port == 0 {
            DEFAULT_EMBEDDED_HACHIDORI_PORT
        } else {
            configured_port.clamp(1024, 65535)
        });
        let origin = running.then(|| format!("http://127.0.0.1:{port}"));
        let host_url = origin.as_ref().map(|o| format!("{o}/__kyaru_host.html"));
        let settings_url = origin.as_ref().map(|o| format!("{o}/settings.html"));
        let last_error = self.last_error.lock().ok().and_then(|g| g.clone());
        let ext_dir = if redact_paths || !installed {
            None
        } else {
            Some(ext_dir_for(&self.hachidori_root).to_string_lossy().to_string())
        };

        EmbeddedHachidoriStatus {
            installed,
            version,
            pinned_version: HACHIDORI_VERSION.to_string(),
            running,
            origin,
            host_url,
            settings_url,
            port,
            ext_dir,
            last_error,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::Request as HttpRequest;
    use http_body_util::BodyExt;
    use tower::ServiceExt;
    use zip::write::SimpleFileOptions;
    use zip::ZipWriter;

    fn build_zip(entries: &[(&str, &[u8], Option<u32>)]) -> tempfile::NamedTempFile {
        let file = tempfile::NamedTempFile::new().unwrap();
        {
            let mut zw = ZipWriter::new(file.reopen().unwrap());
            for (name, bytes, mode) in entries {
                let mut opts = SimpleFileOptions::default();
                if let Some(m) = mode {
                    opts = opts.unix_permissions(*m);
                }
                zw.start_file(*name, opts).unwrap();
                zw.write_all(bytes).unwrap();
            }
            zw.finish().unwrap();
        }
        file
    }

    #[test]
    fn unpack_hachidori_zip_supports_wrapper_and_rejects_bad_entries() {
        let root = tempfile::tempdir().unwrap();
        let manifest = br#"{"name":"Hachidori","version":"0.6.0"}"#;
        let good_zip = build_zip(&[
            ("hachidori-0.6.0/manifest.json", manifest, None),
            ("hachidori-0.6.0/background.js", b"console.log(1);", None),
            (
                "hachidori-0.6.0/offscreen.html",
                b"<!doctype html><html><head><title>Off</title></head><body></body></html>",
                None,
            ),
            ("hachidori-0.6.0/engine-worker.js", b"import './x.js';", None),
            ("hachidori-0.6.0/vendor/hoshidicts.wasm", b"\0asm\x01\0\0\0", None),
            ("hachidori-0.6.0/vendor/hoshidicts.mjs", b"export default {};", None),
        ]);

        let ver = unpack_hachidori_zip(good_zip.path(), root.path()).unwrap();
        assert_eq!(ver, "0.6.0");
        assert_eq!(installed_extension_version(root.path()).as_deref(), Some("0.6.0"));

        // Path traversal rejected
        let trav = build_zip(&[("../evil.js", b"bad", None)]);
        assert!(unpack_hachidori_zip(trav.path(), root.path()).is_err());

        // Symlink rejected
        let sym = build_zip(&[("manifest.json", b"target", Some(0o120777))]);
        assert!(unpack_hachidori_zip(sym.path(), root.path()).is_err());

        // Missing required files rejected
        let missing = build_zip(&[("manifest.json", manifest, None)]);
        assert!(unpack_hachidori_zip(missing.path(), root.path()).is_err());
    }

    #[tokio::test]
    async fn router_injects_shims_in_response_without_mutating_disk_and_guards_proxies() {
        let dir = tempfile::tempdir().unwrap();
        let db = DbHandle::open(dir.path().join("kyaru.db")).unwrap();
        let telemetry = TelemetryRuntime::new(db.clone());
        let h_root = dir.path().join("hachidori");
        let manifest = br#"{"name":"Hachidori","version":"0.6.0"}"#;
        let html_orig = b"<!doctype html><html><HEAD><title>Settings</title></HEAD><body></body></html>";
        let worker_orig = b"import './engine-worker-runtime.js';";

        let zip = build_zip(&[
            ("manifest.json", manifest, None),
            ("background.js", b"// bg", None),
            ("offscreen.html", html_orig, None),
            ("engine-worker.js", worker_orig, None),
            ("vendor/hoshidicts.wasm", b"\0asm\x01\0\0\0", None),
            ("vendor/hoshidicts.mjs", b"export default {};", None),
        ]);
        unpack_hachidori_zip(zip.path(), &h_root).unwrap();

        let ext_dir = ext_dir_for(&h_root);
        let token = "secret-test-token".to_string();
        let app = build_hachidori_router(
            ext_dir.clone(),
            db,
            telemetry,
            token.clone(),
            "/hachidori".to_string(),
        );

        // HTML shim injected in response only
        let html_resp = app
            .clone()
            .oneshot(
                HttpRequest::builder()
                    .uri("/offscreen.html")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(html_resp.status(), StatusCode::OK);
        let html_body = String::from_utf8(
            html_resp.into_body().collect().await.unwrap().to_bytes().to_vec(),
        )
        .unwrap();
        assert!(html_body.contains(r#"<script src="/hachidori/__kyaru_shim.js"></script>"#));
        assert_eq!(
            std::fs::read(ext_dir.join("offscreen.html")).unwrap(),
            html_orig
        );

        // Worker shim injected in response only
        let wk_resp = app
            .clone()
            .oneshot(
                HttpRequest::builder()
                    .uri("/engine-worker.js")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(wk_resp.status(), StatusCode::OK);
        let wk_body = String::from_utf8(
            wk_resp.into_body().collect().await.unwrap().to_bytes().to_vec(),
        )
        .unwrap();
        assert!(wk_body.starts_with(r#"import "/hachidori/__kyaru_worker_shim.js";"#));
        assert_eq!(
            std::fs::read(ext_dir.join("engine-worker.js")).unwrap(),
            worker_orig
        );

        // WASM served with application/wasm
        let wasm_resp = app
            .clone()
            .oneshot(
                HttpRequest::builder()
                    .uri("/vendor/hoshidicts.wasm")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(
            wasm_resp
                .headers()
                .get(header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok()),
            Some("application/wasm")
        );

        // Missing token rejected on remote proxy & anki proxy
        let bad_remote = app
            .clone()
            .oneshot(
                HttpRequest::builder()
                    .uri("/__kyaru_remote_proxy?url=https%3A%2F%2Fexample.com%2Fa.zip")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(bad_remote.status(), StatusCode::FORBIDDEN);

        let bad_anki = app
            .clone()
            .oneshot(
                HttpRequest::builder()
                    .method(Method::POST)
                    .uri("/__kyaru_anki_proxy")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(r#"{"action":"version","version":6}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(bad_anki.status(), StatusCode::FORBIDDEN);

        // Valid token with non-HTTPS URL rejected by SSRF guard
        let non_https = app
            .clone()
            .oneshot(
                HttpRequest::builder()
                    .uri("/__kyaru_remote_proxy?url=http%3A%2F%2Fexample.com%2Fa.zip")
                    .header("x-kyaru-hachidori-token", &token)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(non_https.status(), StatusCode::BAD_REQUEST);

        // Valid token with loopback HTTPS URL rejected by SSRF guard
        let loopback = app
            .clone()
            .oneshot(
                HttpRequest::builder()
                    .uri("/__kyaru_remote_proxy?url=https%3A%2F%2F127.0.0.1%2Fa.zip")
                    .header("x-kyaru-hachidori-token", &token)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(loopback.status(), StatusCode::FORBIDDEN);

        // Destructive Anki actions blocked even with valid token (including inside `multi`)
        let delete_resp = app
            .clone()
            .oneshot(
                HttpRequest::builder()
                    .method(Method::POST)
                    .uri("/__kyaru_anki_proxy")
                    .header(header::CONTENT_TYPE, "application/json")
                    .header("x-kyaru-hachidori-token", &token)
                    .body(Body::from(r#"{"action":"deleteNotes","params":{"notes":[1]}}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(delete_resp.status(), StatusCode::FORBIDDEN);

        assert!(is_safe_anki_action_payload(&json!({
            "action": "multi",
            "params": { "actions": [{ "action": "version" }, { "action": "deckNames" }] }
        })));
        assert!(!is_safe_anki_action_payload(&json!({
            "action": "multi",
            "params": { "actions": [{ "action": "version" }, { "action": "deleteNotes" }] }
        })));
    }
}

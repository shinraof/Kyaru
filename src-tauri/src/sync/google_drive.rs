use std::collections::HashMap;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::Html;
use axum::routing::get;
use axum::Router;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use chrono::Utc;
use reqwest::header::{AUTHORIZATION, CONTENT_RANGE, CONTENT_TYPE, LOCATION};
use reqwest::{Client, RequestBuilder, Response as ReqwestResponse, StatusCode as ReqwestStatus};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::{oneshot, Mutex};
use url::{form_urlencoded, Url};
use uuid::Uuid;

use super::transport::{
    legacy_flat_key, normalize_etag, normalize_legacy_flat_name, validate_object_key,
    ProgressCallback, RemoteFileMeta, SyncError, SyncFuture, SyncNamespace, SyncTransport,
};

pub const DRIVE_APPDATA_SCOPE: &str = "https://www.googleapis.com/auth/drive.appdata";
pub const DRIVE_FILE_SCOPE: &str = "https://www.googleapis.com/auth/drive.file";
pub const DRIVE_SYNC_SCOPES: &str =
    "https://www.googleapis.com/auth/drive.file openid email profile";
pub const DRIVE_COMBINED_SCOPES: &str =
    "https://www.googleapis.com/auth/drive.appdata https://www.googleapis.com/auth/drive.file";
const KYARU_SYNC_ROOT_FOLDER: &str = "Kyaru Sync";
const DEFAULT_AUTH_BASE_URL: &str = "https://accounts.google.com/o/oauth2/v2/auth";
const DEFAULT_TOKEN_URL: &str = "https://oauth2.googleapis.com/token";
const DEFAULT_REVOKE_URL: &str = "https://oauth2.googleapis.com/revoke";
const DEFAULT_DRIVE_API_BASE: &str = "https://www.googleapis.com/drive/v3";
const DEFAULT_DRIVE_UPLOAD_BASE: &str = "https://www.googleapis.com/upload/drive/v3";
const DRIVE_FILE_FIELDS: &str =
    "id,name,mimeType,size,version,md5Checksum,headRevisionId,createdTime,modifiedTime";
const DRIVE_LIST_FIELDS: &str =
    "nextPageToken,files(id,name,mimeType,size,version,md5Checksum,headRevisionId,createdTime,modifiedTime)";
const DRIVE_ITEM_FIELDS: &str = "id,name,mimeType,md5Checksum,modifiedTime";
const DRIVE_ITEM_LIST_FIELDS: &str =
    "nextPageToken,files(id,name,mimeType,md5Checksum,modifiedTime)";
const RESUMABLE_THRESHOLD_BYTES: usize = 4 * 1024 * 1024;
const STREAM_UPLOAD_CHUNK_BYTES: usize = 2 * 1024 * 1024;
const OAUTH_TIMEOUT_SECS: u64 = 300;
const TOKEN_REFRESH_MARGIN_MS: i64 = 60_000;
const MAX_LIST_PAGES: usize = 50;
const TRANSIENT_BACKOFF_MS: [u64; 3] = [200, 500, 1000];

#[derive(Debug, Clone)]
pub struct GoogleDriveEndpoints {
    pub auth_base_url: String,
    pub token_url: String,
    pub revoke_url: String,
    pub drive_api_base: String,
    pub drive_upload_base: String,
}

impl Default for GoogleDriveEndpoints {
    fn default() -> Self {
        Self {
            auth_base_url: DEFAULT_AUTH_BASE_URL.to_string(),
            token_url: DEFAULT_TOKEN_URL.to_string(),
            revoke_url: DEFAULT_REVOKE_URL.to_string(),
            drive_api_base: DEFAULT_DRIVE_API_BASE.to_string(),
            drive_upload_base: DEFAULT_DRIVE_UPLOAD_BASE.to_string(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum GoogleDriveCredentialSource {
    #[default]
    None,
    Custom,
    Env,
    Bundled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum GoogleDriveAuthFlowState {
    #[default]
    Idle,
    Pending,
    Succeeded,
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GoogleDriveAuthStatus {
    pub connected: bool,
    pub account_email: Option<String>,
    pub account_name: Option<String>,
    pub token_expires_at_ms: Option<i64>,
    pub oauth_configured: bool,
    #[serde(default)]
    pub oauth_project_id: Option<String>,
    pub credential_source: GoogleDriveCredentialSource,
    pub custom_client_id: String,
    pub has_custom_client_secret: bool,
    pub hoshi_drive_scope_granted: bool,
    pub auth_flow_state: GoogleDriveAuthFlowState,
    pub auth_flow_error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GoogleDriveOAuthConfigUpdate {
    pub client_id: String,
    #[serde(default)]
    pub client_secret: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GoogleDriveAuthStartResult {
    pub auth_url: String,
    pub redirect_uri: String,
    pub expires_at_ms: i64,
    pub opened_browser: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredGoogleDriveAuth {
    #[serde(default)]
    pub access_token: String,
    #[serde(default)]
    pub refresh_token: String,
    #[serde(default)]
    pub expires_at_ms: i64,
    #[serde(default)]
    pub account_email: Option<String>,
    #[serde(default)]
    pub account_name: Option<String>,
    #[serde(default)]
    pub custom_client_id: String,
    #[serde(default)]
    pub custom_client_secret: String,
    #[serde(default)]
    pub granted_scopes: Vec<String>,
}

impl StoredGoogleDriveAuth {
    pub fn is_connected(&self) -> bool {
        !self.refresh_token.trim().is_empty() || !self.access_token.trim().is_empty()
    }

    pub fn has_custom_credentials(&self) -> bool {
        !self.custom_client_id.trim().is_empty() || !self.custom_client_secret.trim().is_empty()
    }

    pub fn has_hoshi_drive_scope(&self) -> bool {
        self.granted_scopes.iter().any(|s| s == DRIVE_FILE_SCOPE)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DriveItemMeta {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub mime_type: String,
    #[serde(default)]
    pub md5_checksum: Option<String>,
    #[serde(default)]
    pub modified_time: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DriveItemListResponse {
    #[serde(default)]
    next_page_token: Option<String>,
    #[serde(default)]
    files: Vec<DriveItemMeta>,
}

#[derive(Default)]
pub struct GoogleDriveAuthRuntime {
    pub flow_state: GoogleDriveAuthFlowState,
    pub flow_error: Option<String>,
    pub cancel_tx: Option<oneshot::Sender<()>>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DriveFileResource {
    id: String,
    name: String,
    #[serde(default)]
    mime_type: Option<String>,
    #[serde(default)]
    size: Option<String>,
    #[serde(default)]
    version: Option<String>,
    #[serde(default)]
    md5_checksum: Option<String>,
    #[serde(default)]
    head_revision_id: Option<String>,
    #[serde(default)]
    created_time: Option<String>,
    #[serde(default)]
    modified_time: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DriveFileListResponse {
    #[serde(default)]
    next_page_token: Option<String>,
    #[serde(default)]
    files: Vec<DriveFileResource>,
}

#[derive(Debug, Deserialize)]
struct DriveAboutResponse {
    #[serde(default)]
    user: Option<DriveAboutUser>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DriveAboutUser {
    #[serde(default)]
    email_address: Option<String>,
    #[serde(default)]
    display_name: Option<String>,
}

#[derive(Debug, Deserialize)]
struct OAuthTokenResponse {
    access_token: String,
    #[serde(default)]
    refresh_token: Option<String>,
    #[serde(default)]
    expires_in: Option<i64>,
    #[serde(default)]
    scope: Option<String>,
}

#[derive(Debug, Deserialize)]
struct OAuthErrorResponse {
    #[serde(default)]
    error: Option<String>,
    #[serde(default)]
    error_description: Option<String>,
}

fn is_loopback_url(raw: &str) -> bool {
    Url::parse(raw)
        .ok()
        .and_then(|u| u.host_str().map(|h| h.to_ascii_lowercase()))
        .is_some_and(|h| matches!(h.as_str(), "127.0.0.1" | "localhost" | "::1" | "[::1]"))
}

fn build_http_client(endpoints: &GoogleDriveEndpoints) -> Result<Client, SyncError> {
    let mut builder = Client::builder()
        .timeout(Duration::from_secs(60))
        .connect_timeout(Duration::from_secs(15));
    if is_loopback_url(&endpoints.drive_api_base)
        || is_loopback_url(&endpoints.token_url)
        || is_loopback_url(&endpoints.drive_upload_base)
    {
        builder = builder.no_proxy();
    }
    builder
        .build()
        .map_err(|e| SyncError::Transport(format!("Failed to build Google Drive HTTP client: {e}")))
}

pub fn load_stored_auth(path: &Path) -> StoredGoogleDriveAuth {
    let Ok(bytes) = fs::read(path) else {
        return StoredGoogleDriveAuth::default();
    };
    serde_json::from_slice(&bytes).unwrap_or_default()
}

pub fn save_stored_auth(path: &Path, auth: &StoredGoogleDriveAuth) -> Result<(), SyncError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let json = serde_json::to_vec_pretty(auth)
        .map_err(|e| SyncError::Transport(format!("Failed to serialize Drive auth state: {e}")))?;
    let tmp = path.with_extension(format!("tmp-{}", Uuid::new_v4().simple()));
    {
        let mut f = File::create(&tmp)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = f.set_permissions(fs::Permissions::from_mode(0o600));
        }
        f.write_all(&json)?;
        f.sync_all()?;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600));
    }
    fs::rename(&tmp, path)?;
    Ok(())
}

pub fn delete_stored_auth_file(path: &Path) {
    if path.exists() {
        let _ = fs::remove_file(path);
    }
}

fn non_empty_trimmed(opt: Option<String>) -> Option<String> {
    opt.map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

pub fn resolve_oauth_credentials_with_env<F>(
    stored: &StoredGoogleDriveAuth,
    env_lookup: F,
    bundled_id: Option<&str>,
    bundled_secret: Option<&str>,
) -> (Option<(String, String)>, GoogleDriveCredentialSource)
where
    F: Fn(&str) -> Option<String>,
{
    let custom_id = stored.custom_client_id.trim();
    if !custom_id.is_empty() {
        return (
            Some((
                custom_id.to_string(),
                stored.custom_client_secret.trim().to_string(),
            )),
            GoogleDriveCredentialSource::Custom,
        );
    }

    if let Some(id) = non_empty_trimmed(env_lookup("KYARU_GOOGLE_CLIENT_ID")) {
        let secret = non_empty_trimmed(env_lookup("KYARU_GOOGLE_CLIENT_SECRET")).unwrap_or_default();
        return (Some((id, secret)), GoogleDriveCredentialSource::Env);
    }

    if let Some(id) = non_empty_trimmed(env_lookup("HOSHI_GOOGLE_CLIENT_ID")) {
        let secret = non_empty_trimmed(env_lookup("HOSHI_GOOGLE_CLIENT_SECRET")).unwrap_or_default();
        return (Some((id, secret)), GoogleDriveCredentialSource::Env);
    }

    if let Some(id) = bundled_id.map(str::trim).filter(|s| !s.is_empty()) {
        let secret = bundled_secret.map(str::trim).unwrap_or_default().to_string();
        return (
            Some((id.to_string(), secret)),
            GoogleDriveCredentialSource::Bundled,
        );
    }

    (None, GoogleDriveCredentialSource::None)
}

pub fn extract_oauth_project_id(client_id: &str) -> Option<String> {
    let trimmed = client_id.trim();
    if trimmed.is_empty() {
        return None;
    }
    let prefix = trimmed.split('-').next()?.trim();
    if prefix.is_empty() {
        None
    } else {
        Some(prefix.to_string())
    }
}

fn bundled_oauth_credentials() -> (Option<&'static str>, Option<&'static str>) {
    let kyaru_id = option_env!("KYARU_GOOGLE_CLIENT_ID")
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if kyaru_id.is_some() {
        return (kyaru_id, option_env!("KYARU_GOOGLE_CLIENT_SECRET"));
    }
    let hoshi_id = option_env!("HOSHI_GOOGLE_CLIENT_ID")
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if hoshi_id.is_some() {
        return (hoshi_id, option_env!("HOSHI_GOOGLE_CLIENT_SECRET"));
    }
    (None, None)
}

pub fn resolve_oauth_credentials(
    stored: &StoredGoogleDriveAuth,
) -> (Option<(String, String)>, GoogleDriveCredentialSource) {
    let (bundled_id, bundled_secret) = bundled_oauth_credentials();
    resolve_oauth_credentials_with_env(
        stored,
        |key| std::env::var(key).ok(),
        bundled_id,
        bundled_secret,
    )
}

pub fn is_connected(auth_path: &Path) -> bool {
    load_stored_auth(auth_path).is_connected()
}

pub fn build_auth_status(
    auth_path: &Path,
    runtime: &GoogleDriveAuthRuntime,
) -> GoogleDriveAuthStatus {
    let stored = load_stored_auth(auth_path);
    let (creds, credential_source) = resolve_oauth_credentials(&stored);
    let oauth_project_id = creds
        .as_ref()
        .and_then(|(id, _)| extract_oauth_project_id(id));
    let connected = stored.is_connected();
    GoogleDriveAuthStatus {
        connected,
        account_email: if connected {
            stored.account_email.clone()
        } else {
            None
        },
        account_name: if connected {
            stored.account_name.clone()
        } else {
            None
        },
        token_expires_at_ms: if connected && stored.expires_at_ms > 0 {
            Some(stored.expires_at_ms)
        } else {
            None
        },
        oauth_configured: creds.is_some(),
        oauth_project_id,
        credential_source,
        custom_client_id: stored.custom_client_id.clone(),
        has_custom_client_secret: !stored.custom_client_secret.trim().is_empty(),
        hoshi_drive_scope_granted: connected && stored.has_hoshi_drive_scope(),
        auth_flow_state: runtime.flow_state,
        auth_flow_error: runtime.flow_error.clone(),
    }
}

pub fn update_oauth_config(
    auth_path: &Path,
    update: &GoogleDriveOAuthConfigUpdate,
) -> Result<StoredGoogleDriveAuth, SyncError> {
    let mut stored = load_stored_auth(auth_path);
    stored.custom_client_id = update.client_id.trim().to_string();
    if let Some(secret) = &update.client_secret {
        stored.custom_client_secret = secret.trim().to_string();
    }
    if !stored.is_connected() && !stored.has_custom_credentials() {
        delete_stored_auth_file(auth_path);
    } else {
        save_stored_auth(auth_path, &stored)?;
    }
    Ok(stored)
}

fn random_url_safe_token() -> String {
    let mut raw = [0u8; 32];
    raw[..16].copy_from_slice(Uuid::new_v4().as_bytes());
    raw[16..].copy_from_slice(Uuid::new_v4().as_bytes());
    URL_SAFE_NO_PAD.encode(raw)
}

fn pkce_code_challenge(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

fn html_escape(input: &str) -> String {
    input
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

fn callback_html(title: &str, message: &str, ok: bool) -> String {
    let accent = if ok { "#1e7e57" } else { "#b3261e" };
    format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><title>{t}</title>\
        <style>body{{font-family:system-ui,-apple-system,sans-serif;background:#141218;color:#e6e1e5;\
        display:flex;align-items:center;justify-content:center;min-height:100vh;margin:0;padding:24px}}\
        .card{{max-width:460px;background:#211f26;border:1px solid #3c3844;border-radius:20px;padding:28px;\
        box-shadow:0 16px 40px rgba(0,0,0,.35)}}h1{{margin:0 0 10px;font-size:20px;color:{accent}}}\
        p{{margin:0;font-size:14px;line-height:1.5;color:#cac4d0}}</style></head>\
        <body><div class=\"card\"><h1>{t}</h1><p>{m}</p></div></body></html>",
        t = html_escape(title),
        m = html_escape(message),
    )
}

fn format_oauth_error(status: ReqwestStatus, body: &[u8]) -> String {
    if let Ok(parsed) = serde_json::from_slice::<OAuthErrorResponse>(body) {
        let code = parsed.error.unwrap_or_default();
        if code == "invalid_grant" {
            return "Google sign-in session expired or was revoked. Please sign in again.".to_string();
        }
        if let Some(desc) = parsed.error_description.filter(|s| !s.trim().is_empty()) {
            return if code.is_empty() {
                desc
            } else {
                format!("{code}: {desc}")
            };
        }
        if !code.is_empty() {
            return code;
        }
    }
    let text = String::from_utf8_lossy(body);
    let snippet = text.trim();
    if snippet.is_empty() {
        format!("Google OAuth HTTP {status}")
    } else {
        let truncated: String = snippet.chars().take(240).collect();
        format!("Google OAuth HTTP {status}: {truncated}")
    }
}

async fn exchange_authorization_code(
    client: &Client,
    endpoints: &GoogleDriveEndpoints,
    client_id: &str,
    client_secret: &str,
    redirect_uri: &str,
    code: &str,
    code_verifier: &str,
) -> Result<OAuthTokenResponse, SyncError> {
    let form_body = {
        let mut serializer = form_urlencoded::Serializer::new(String::new());
        serializer
            .append_pair("code", code)
            .append_pair("client_id", client_id)
            .append_pair("redirect_uri", redirect_uri)
            .append_pair("grant_type", "authorization_code")
            .append_pair("code_verifier", code_verifier);
        if !client_secret.is_empty() {
            serializer.append_pair("client_secret", client_secret);
        }
        serializer.finish()
    };

    let resp = client
        .post(&endpoints.token_url)
        .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(form_body)
        .send()
        .await
        .map_err(|e| SyncError::Transport(format!("Token exchange request failed: {e}")))?;
    let status = resp.status();
    let bytes = resp
        .bytes()
        .await
        .map_err(|e| SyncError::Transport(format!("Failed reading token response: {e}")))?;
    if !status.is_success() {
        return Err(SyncError::Transport(format_oauth_error(status, &bytes)));
    }
    serde_json::from_slice::<OAuthTokenResponse>(&bytes)
        .map_err(|e| SyncError::CorruptPayload(format!("Invalid Google token response JSON: {e}")))
}

async fn fetch_account_profile(
    client: &Client,
    endpoints: &GoogleDriveEndpoints,
    access_token: &str,
) -> (Option<String>, Option<String>) {
    let url = format!(
        "{}/about?fields=user(emailAddress,displayName)",
        endpoints.drive_api_base.trim_end_matches('/')
    );
    let Ok(resp) = client
        .get(&url)
        .header(AUTHORIZATION, format!("Bearer {access_token}"))
        .send()
        .await
    else {
        return (None, None);
    };
    if !resp.status().is_success() {
        return (None, None);
    }
    let Ok(bytes) = resp.bytes().await else {
        return (None, None);
    };
    let Ok(about) = serde_json::from_slice::<DriveAboutResponse>(&bytes) else {
        return (None, None);
    };
    match about.user {
        Some(u) => (u.email_address, u.display_name),
        None => (None, None),
    }
}

pub type OnConnectedCallback = Arc<
    dyn Fn() -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>> + Send + Sync,
>;

struct CallbackState {
    expected_state: String,
    client_id: String,
    client_secret: String,
    redirect_uri: String,
    code_verifier: String,
    auth_path: PathBuf,
    endpoints: GoogleDriveEndpoints,
    runtime: Arc<Mutex<GoogleDriveAuthRuntime>>,
    done_tx: Mutex<Option<oneshot::Sender<()>>>,
    on_connected: Option<OnConnectedCallback>,
}

async fn oauth_callback_handler(
    State(state): State<Arc<CallbackState>>,
    Query(params): Query<HashMap<String, String>>,
) -> (StatusCode, Html<String>) {
    let finish = |st: Arc<CallbackState>| async move {
        if let Some(tx) = st.done_tx.lock().await.take() {
            let _ = tx.send(());
        }
    };

    if let Some(err) = params.get("error").map(String::as_str) {
        let msg = params
            .get("error_description")
            .filter(|s| !s.trim().is_empty())
            .map(|d| format!("Google sign-in declined ({err}): {d}"))
            .unwrap_or_else(|| format!("Google sign-in declined: {err}"));
        {
            let mut rt = state.runtime.lock().await;
            rt.flow_state = GoogleDriveAuthFlowState::Error;
            rt.flow_error = Some(msg.clone());
            rt.cancel_tx = None;
        }
        finish(state).await;
        return (
            StatusCode::OK,
            Html(callback_html("Sign-in cancelled", &msg, false)),
        );
    }

    let got_state = params.get("state").map(String::as_str).unwrap_or("");
    if got_state != state.expected_state {
        let msg = "OAuth state mismatch".to_string();
        {
            let mut rt = state.runtime.lock().await;
            rt.flow_state = GoogleDriveAuthFlowState::Error;
            rt.flow_error = Some(msg.clone());
            rt.cancel_tx = None;
        }
        finish(state).await;
        return (
            StatusCode::BAD_REQUEST,
            Html(callback_html("Sign-in failed", &msg, false)),
        );
    }

    let Some(code) = params
        .get("code")
        .map(String::as_str)
        .filter(|s| !s.trim().is_empty())
    else {
        let msg = "Google callback did not include an authorization code.".to_string();
        {
            let mut rt = state.runtime.lock().await;
            rt.flow_state = GoogleDriveAuthFlowState::Error;
            rt.flow_error = Some(msg.clone());
            rt.cancel_tx = None;
        }
        finish(state).await;
        return (
            StatusCode::BAD_REQUEST,
            Html(callback_html("Sign-in failed", &msg, false)),
        );
    };

    let client = match build_http_client(&state.endpoints) {
        Ok(c) => c,
        Err(e) => {
            let msg = e.to_string();
            {
                let mut rt = state.runtime.lock().await;
                rt.flow_state = GoogleDriveAuthFlowState::Error;
                rt.flow_error = Some(msg.clone());
                rt.cancel_tx = None;
            }
            finish(state).await;
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Html(callback_html("Sign-in failed", &msg, false)),
            );
        }
    };

    let token_resp = match exchange_authorization_code(
        &client,
        &state.endpoints,
        &state.client_id,
        &state.client_secret,
        &state.redirect_uri,
        code,
        &state.code_verifier,
    )
    .await
    {
        Ok(t) => t,
        Err(e) => {
            let msg = e.to_string();
            {
                let mut rt = state.runtime.lock().await;
                rt.flow_state = GoogleDriveAuthFlowState::Error;
                rt.flow_error = Some(msg.clone());
                rt.cancel_tx = None;
            }
            finish(state).await;
            return (
                StatusCode::BAD_GATEWAY,
                Html(callback_html("Sign-in failed", &msg, false)),
            );
        }
    };

    let mut stored = load_stored_auth(&state.auth_path);
    let refresh_token = non_empty_trimmed(token_resp.refresh_token)
        .or_else(|| non_empty_trimmed(Some(stored.refresh_token.clone())))
        .unwrap_or_default();
    if refresh_token.is_empty() {
        let msg = "Google did not return a refresh token. Remove Kyaru from your Google Account permissions and sign in again.".to_string();
        {
            let mut rt = state.runtime.lock().await;
            rt.flow_state = GoogleDriveAuthFlowState::Error;
            rt.flow_error = Some(msg.clone());
            rt.cancel_tx = None;
        }
        finish(state).await;
        return (
            StatusCode::BAD_GATEWAY,
            Html(callback_html("Sign-in failed", &msg, false)),
        );
    }

    let (email, name) = fetch_account_profile(&client, &state.endpoints, &token_resp.access_token).await;
    let expires_in_secs = token_resp.expires_in.unwrap_or(3600).max(60);
    stored.access_token = token_resp.access_token;
    stored.refresh_token = refresh_token;
    stored.expires_at_ms = Utc::now().timestamp_millis() + expires_in_secs * 1000;
    stored.account_email = email.or(stored.account_email);
    stored.account_name = name.or(stored.account_name);
    if let Some(scope_str) = token_resp.scope.as_deref() {
        let parsed: Vec<String> = scope_str
            .split_whitespace()
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .collect();
        if !parsed.is_empty() {
            stored.granted_scopes = parsed;
        }
    }

    if let Err(e) = save_stored_auth(&state.auth_path, &stored) {
        let msg = format!("Failed to persist Google Drive credentials: {e}");
        {
            let mut rt = state.runtime.lock().await;
            rt.flow_state = GoogleDriveAuthFlowState::Error;
            rt.flow_error = Some(msg.clone());
            rt.cancel_tx = None;
        }
        finish(state).await;
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Html(callback_html("Sign-in failed", &msg, false)),
        );
    }

    if let Some(ref on_connected) = state.on_connected {
        on_connected().await;
    }

    {
        let mut rt = state.runtime.lock().await;
        rt.flow_state = GoogleDriveAuthFlowState::Succeeded;
        rt.flow_error = None;
        rt.cancel_tx = None;
    }
    finish(state).await;
    (
        StatusCode::OK,
        Html(callback_html(
            "Signed in to Kyaru",
            "Signed in to Kyaru — you can close this tab and return to Kyaru.",
            true,
        )),
    )
}

fn open_system_browser(url: &str, app_handle: Option<&tauri::AppHandle>) -> bool {
    crate::commands::open_external_url_with_app(app_handle, url).is_ok()
}

pub async fn start_auth_flow(
    auth_path: PathBuf,
    runtime: Arc<Mutex<GoogleDriveAuthRuntime>>,
    endpoints: GoogleDriveEndpoints,
    open_browser: bool,
) -> Result<GoogleDriveAuthStartResult, SyncError> {
    start_auth_flow_with_hooks(auth_path, runtime, endpoints, open_browser, None, None).await
}

pub async fn start_auth_flow_with_hooks(
    auth_path: PathBuf,
    runtime: Arc<Mutex<GoogleDriveAuthRuntime>>,
    endpoints: GoogleDriveEndpoints,
    open_browser: bool,
    app_handle: Option<tauri::AppHandle>,
    on_connected: Option<OnConnectedCallback>,
) -> Result<GoogleDriveAuthStartResult, SyncError> {
    let stored = load_stored_auth(&auth_path);
    let (creds, _) = resolve_oauth_credentials(&stored);
    let Some((client_id, client_secret)) = creds else {
        return Err(SyncError::Validation(
            "Google OAuth credentials are not configured. Set KYARU_GOOGLE_CLIENT_ID (or HOSHI_GOOGLE_CLIENT_ID) or enter a custom OAuth Client ID.".into(),
        ));
    };

    let state_token = random_url_safe_token();
    let code_verifier = random_url_safe_token();
    let code_challenge = pkce_code_challenge(&code_verifier);

    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .map_err(|e| SyncError::Transport(format!("Failed to bind local OAuth callback listener: {e}")))?;
    let port = listener
        .local_addr()
        .map_err(|e| SyncError::Transport(format!("Failed to read OAuth callback port: {e}")))?
        .port();
    let redirect_uri = format!("http://127.0.0.1:{port}/oauth2/callback");

    let mut auth_url = Url::parse(&endpoints.auth_base_url)
        .map_err(|e| SyncError::Validation(format!("Invalid Google OAuth auth URL: {e}")))?;
    auth_url
        .query_pairs_mut()
        .append_pair("client_id", &client_id)
        .append_pair("redirect_uri", &redirect_uri)
        .append_pair("response_type", "code")
        .append_pair("scope", DRIVE_SYNC_SCOPES)
        .append_pair("access_type", "offline")
        .append_pair("prompt", "consent")
        .append_pair("state", &state_token)
        .append_pair("code_challenge", &code_challenge)
        .append_pair("code_challenge_method", "S256");
    let auth_url_str = auth_url.to_string();

    let (cancel_tx, mut cancel_rx) = oneshot::channel::<()>();
    let (done_tx, mut done_rx) = oneshot::channel::<()>();

    {
        let mut rt = runtime.lock().await;
        if let Some(prev) = rt.cancel_tx.take() {
            let _ = prev.send(());
        }
        rt.flow_state = GoogleDriveAuthFlowState::Pending;
        rt.flow_error = None;
        rt.cancel_tx = Some(cancel_tx);
    }

    let callback_state = Arc::new(CallbackState {
        expected_state: state_token,
        client_id,
        client_secret,
        redirect_uri: redirect_uri.clone(),
        code_verifier,
        auth_path,
        endpoints,
        runtime: runtime.clone(),
        done_tx: Mutex::new(Some(done_tx)),
        on_connected,
    });
    let router = Router::new()
        .route("/oauth2/callback", get(oauth_callback_handler))
        .with_state(callback_state);

    let runtime_for_timeout = runtime.clone();
    let shutdown = async move {
        tokio::select! {
            _ = &mut done_rx => {}
            _ = &mut cancel_rx => {}
            _ = tokio::time::sleep(Duration::from_secs(OAUTH_TIMEOUT_SECS)) => {
                let mut rt = runtime_for_timeout.lock().await;
                if rt.flow_state == GoogleDriveAuthFlowState::Pending {
                    rt.flow_state = GoogleDriveAuthFlowState::Error;
                    rt.flow_error = Some("Google sign-in timed out after 5 minutes".to_string());
                    rt.cancel_tx = None;
                }
            }
        }
    };

    tokio::spawn(async move {
        let _ = axum::serve(listener, router)
            .with_graceful_shutdown(shutdown)
            .await;
    });

    let opened_browser = if open_browser {
        open_system_browser(&auth_url_str, app_handle.as_ref())
    } else {
        false
    };
    let expires_at_ms = Utc::now().timestamp_millis() + (OAUTH_TIMEOUT_SECS as i64) * 1000;

    Ok(GoogleDriveAuthStartResult {
        auth_url: auth_url_str,
        redirect_uri,
        expires_at_ms,
        opened_browser,
    })
}

pub async fn cancel_auth_flow(runtime: &Arc<Mutex<GoogleDriveAuthRuntime>>) {
    let mut rt = runtime.lock().await;
    if let Some(tx) = rt.cancel_tx.take() {
        let _ = tx.send(());
    }
    rt.flow_state = GoogleDriveAuthFlowState::Idle;
    rt.flow_error = None;
}

pub async fn disconnect(
    auth_path: &Path,
    runtime: &Arc<Mutex<GoogleDriveAuthRuntime>>,
    endpoints: &GoogleDriveEndpoints,
) -> Result<(), SyncError> {
    cancel_auth_flow(runtime).await;
    let mut stored = load_stored_auth(auth_path);

    let revoke_token = non_empty_trimmed(Some(stored.refresh_token.clone()))
        .or_else(|| non_empty_trimmed(Some(stored.access_token.clone())));
    if let Some(tok) = revoke_token {
        if let Ok(client) = build_http_client(endpoints) {
            let body = form_urlencoded::Serializer::new(String::new())
                .append_pair("token", &tok)
                .finish();
            let _ = client
                .post(&endpoints.revoke_url)
                .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
                .body(body)
                .timeout(Duration::from_secs(10))
                .send()
                .await;
        }
    }

    stored.access_token.clear();
    stored.refresh_token.clear();
    stored.expires_at_ms = 0;
    stored.account_email = None;
    stored.account_name = None;
    stored.granted_scopes.clear();

    if stored.has_custom_credentials() {
        save_stored_auth(auth_path, &stored)?;
    } else {
        delete_stored_auth_file(auth_path);
    }
    Ok(())
}

fn escape_drive_query_literal(value: &str) -> String {
    value.replace('\\', "\\\\").replace('\'', "\\'")
}

fn parse_drive_version(meta: &DriveFileResource) -> u64 {
    meta.version
        .as_deref()
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(0)
}

fn parse_drive_size(meta: &DriveFileResource) -> u64 {
    meta.size
        .as_deref()
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(0)
}

fn drive_file_etag(meta: &DriveFileResource) -> String {
    let ver = meta.version.as_deref().unwrap_or("0");
    if let Some(rev) = meta
        .head_revision_id
        .as_deref()
        .filter(|s| !s.is_empty())
        .or_else(|| meta.md5_checksum.as_deref().filter(|s| !s.is_empty()))
    {
        format!("{}:v{ver}:{rev}", meta.id)
    } else {
        format!("{}:v{ver}", meta.id)
    }
}

fn pick_canonical_file(mut files: Vec<DriveFileResource>) -> Option<DriveFileResource> {
    if files.is_empty() {
        return None;
    }
    files.sort_by(|a, b| {
        parse_drive_version(b)
            .cmp(&parse_drive_version(a))
            .then_with(|| b.modified_time.cmp(&a.modified_time))
            .then_with(|| a.id.cmp(&b.id))
    });
    files.into_iter().next()
}

pub struct GoogleDriveTransport {
    auth_path: PathBuf,
    auth_state: Arc<Mutex<StoredGoogleDriveAuth>>,
    endpoints: GoogleDriveEndpoints,
    client: Client,
    profile_id: String,
    folder_cache: Arc<Mutex<HashMap<String, String>>>,
    resumable_threshold_bytes: usize,
    stream_chunk_bytes: usize,
}

impl GoogleDriveTransport {
    pub fn from_auth_path(
        auth_path: PathBuf,
        endpoints: GoogleDriveEndpoints,
    ) -> Result<Self, SyncError> {
        Self::from_auth_path_for_profile(auth_path, endpoints, "default")
    }

    pub fn from_auth_path_for_profile(
        auth_path: PathBuf,
        endpoints: GoogleDriveEndpoints,
        profile_id: &str,
    ) -> Result<Self, SyncError> {
        Self::from_auth_path_with_options(
            auth_path,
            endpoints,
            profile_id,
            RESUMABLE_THRESHOLD_BYTES,
            STREAM_UPLOAD_CHUNK_BYTES,
        )
    }

    pub(crate) fn from_auth_path_with_options(
        auth_path: PathBuf,
        endpoints: GoogleDriveEndpoints,
        profile_id: &str,
        resumable_threshold_bytes: usize,
        stream_chunk_bytes: usize,
    ) -> Result<Self, SyncError> {
        let stored = load_stored_auth(&auth_path);
        if !stored.is_connected() {
            return Err(SyncError::Validation(
                "Google Drive is not connected. Sign in with Google in Sync settings first.".into(),
            ));
        }
        let pid = profile_id.trim();
        let pid = if pid.is_empty() { "default" } else { pid };
        let client = build_http_client(&endpoints)?;
        Ok(Self {
            auth_path,
            auth_state: Arc::new(Mutex::new(stored)),
            endpoints,
            client,
            profile_id: pid.to_string(),
            folder_cache: Arc::new(Mutex::new(HashMap::new())),
            resumable_threshold_bytes,
            stream_chunk_bytes: stream_chunk_bytes.max(1),
        })
    }

    async fn ensure_access_token(&self, force_refresh: bool) -> Result<String, SyncError> {
        let mut guard = self.auth_state.lock().await;
        let now_ms = Utc::now().timestamp_millis();
        if !force_refresh
            && !guard.access_token.trim().is_empty()
            && guard.expires_at_ms > now_ms + TOKEN_REFRESH_MARGIN_MS
        {
            return Ok(guard.access_token.clone());
        }

        if guard.refresh_token.trim().is_empty() {
            if !guard.access_token.trim().is_empty() && !force_refresh {
                return Ok(guard.access_token.clone());
            }
            return Err(SyncError::Validation(
                "Google Drive session expired and no refresh token is stored. Please sign in again.".into(),
            ));
        }

        let (creds, _) = resolve_oauth_credentials(&guard);
        let Some((client_id, client_secret)) = creds else {
            return Err(SyncError::Validation(
                "Google OAuth credentials are not configured for token refresh.".into(),
            ));
        };

        let form_body = {
            let mut serializer = form_urlencoded::Serializer::new(String::new());
            serializer
                .append_pair("client_id", &client_id)
                .append_pair("refresh_token", &guard.refresh_token)
                .append_pair("grant_type", "refresh_token");
            if !client_secret.is_empty() {
                serializer.append_pair("client_secret", &client_secret);
            }
            serializer.finish()
        };

        let resp = self
            .client
            .post(&self.endpoints.token_url)
            .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
            .body(form_body)
            .send()
            .await
            .map_err(|e| SyncError::Transport(format!("Token refresh request failed: {e}")))?;
        let status = resp.status();
        let bytes = resp
            .bytes()
            .await
            .map_err(|e| SyncError::Transport(format!("Failed reading refresh response: {e}")))?;
        if !status.is_success() {
            return Err(SyncError::Transport(format_oauth_error(status, &bytes)));
        }
        let token_resp: OAuthTokenResponse = serde_json::from_slice(&bytes).map_err(|e| {
            SyncError::CorruptPayload(format!("Invalid Google token refresh JSON: {e}"))
        })?;
        let expires_in_secs = token_resp.expires_in.unwrap_or(3600).max(60);
        guard.access_token = token_resp.access_token;
        if let Some(rotated) = non_empty_trimmed(token_resp.refresh_token) {
            guard.refresh_token = rotated;
        }
        if let Some(scope_str) = token_resp.scope.as_deref() {
            let parsed: Vec<String> = scope_str
                .split_whitespace()
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
                .collect();
            if !parsed.is_empty() {
                guard.granted_scopes = parsed;
            }
        }
        guard.expires_at_ms = Utc::now().timestamp_millis() + expires_in_secs * 1000;
        save_stored_auth(&self.auth_path, &guard)?;
        Ok(guard.access_token.clone())
    }

    async fn send_authed<F>(
        &self,
        build: F,
    ) -> Result<(ReqwestStatus, reqwest::header::HeaderMap, Vec<u8>), SyncError>
    where
        F: Fn(&Client, &str) -> RequestBuilder,
    {
        let mut refreshed_after_401 = false;
        let mut transient_attempts = 0usize;

        loop {
            let token = self.ensure_access_token(false).await?;
            let resp = build(&self.client, &token)
                .send()
                .await
                .map_err(|e| SyncError::Transport(format!("Google Drive request failed: {e}")))?;
            let status = resp.status();
            let headers = resp.headers().clone();
            let bytes = resp
                .bytes()
                .await
                .map_err(|e| SyncError::Transport(format!("Failed reading Drive response: {e}")))?
                .to_vec();

            if status == ReqwestStatus::UNAUTHORIZED && !refreshed_after_401 {
                refreshed_after_401 = true;
                let _ = self.ensure_access_token(true).await?;
                continue;
            }

            if matches!(
                status,
                ReqwestStatus::TOO_MANY_REQUESTS
                    | ReqwestStatus::INTERNAL_SERVER_ERROR
                    | ReqwestStatus::BAD_GATEWAY
                    | ReqwestStatus::SERVICE_UNAVAILABLE
                    | ReqwestStatus::GATEWAY_TIMEOUT
            ) && transient_attempts < TRANSIENT_BACKOFF_MS.len()
            {
                let delay = TRANSIENT_BACKOFF_MS[transient_attempts];
                transient_attempts += 1;
                tokio::time::sleep(Duration::from_millis(delay)).await;
                continue;
            }

            return Ok((status, headers, bytes));
        }
    }

    async fn send_authed_stream<F>(&self, build: F) -> Result<ReqwestResponse, SyncError>
    where
        F: Fn(&Client, &str) -> RequestBuilder,
    {
        let mut refreshed_after_401 = false;
        let mut transient_attempts = 0usize;

        loop {
            let token = self.ensure_access_token(false).await?;
            let resp = build(&self.client, &token)
                .send()
                .await
                .map_err(|e| SyncError::Transport(format!("Google Drive stream request failed: {e}")))?;
            let status = resp.status();

            if status == ReqwestStatus::UNAUTHORIZED && !refreshed_after_401 {
                refreshed_after_401 = true;
                let _ = self.ensure_access_token(true).await?;
                continue;
            }

            if matches!(
                status,
                ReqwestStatus::TOO_MANY_REQUESTS
                    | ReqwestStatus::INTERNAL_SERVER_ERROR
                    | ReqwestStatus::BAD_GATEWAY
                    | ReqwestStatus::SERVICE_UNAVAILABLE
                    | ReqwestStatus::GATEWAY_TIMEOUT
            ) && transient_attempts < TRANSIENT_BACKOFF_MS.len()
            {
                let delay = TRANSIENT_BACKOFF_MS[transient_attempts];
                transient_attempts += 1;
                tokio::time::sleep(Duration::from_millis(delay)).await;
                continue;
            }

            return Ok(resp);
        }
    }

    async fn query_files_in_space(
        &self,
        space: &str,
        query: &str,
        ignore_403: bool,
    ) -> Result<Vec<DriveFileResource>, SyncError> {
        let base = self.endpoints.drive_api_base.trim_end_matches('/');
        let mut all = Vec::new();
        let mut page_token: Option<String> = None;

        for _ in 0..MAX_LIST_PAGES {
            let mut url = Url::parse(&format!("{base}/files"))
                .map_err(|e| SyncError::Validation(format!("Invalid Drive files URL: {e}")))?;
            {
                let mut pairs = url.query_pairs_mut();
                pairs
                    .append_pair("spaces", space)
                    .append_pair("pageSize", "1000")
                    .append_pair("fields", DRIVE_LIST_FIELDS)
                    .append_pair("q", query);
                if let Some(tok) = page_token.as_deref() {
                    pairs.append_pair("pageToken", tok);
                }
            }
            let url_str = url.to_string();
            let (status, _, bytes) = self
                .send_authed(|c, tok| c.get(&url_str).header(AUTHORIZATION, format!("Bearer {tok}")))
                .await?;
            if ignore_403 && status == ReqwestStatus::FORBIDDEN {
                return Ok(Vec::new());
            }
            if !status.is_success() {
                return Err(Self::map_drive_api_error(
                    status,
                    &bytes,
                    "Google Drive list failed",
                ));
            }
            let parsed: DriveFileListResponse = serde_json::from_slice(&bytes).map_err(|e| {
                SyncError::CorruptPayload(format!("Invalid Drive list response JSON: {e}"))
            })?;
            all.extend(parsed.files);
            match parsed.next_page_token.filter(|s| !s.is_empty()) {
                Some(tok) => page_token = Some(tok),
                None => break,
            }
        }

        Ok(all)
    }

    async fn resolve_cached_folder(
        &self,
        parent_id: &str,
        name: &str,
        cache_key: &str,
        create: bool,
    ) -> Result<Option<String>, SyncError> {
        if let Some(cached) = self.folder_cache.lock().await.get(cache_key).cloned() {
            return Ok(Some(cached));
        }
        let Some(folder_id) = self
            .drive_find_or_create_folder(parent_id, name, create)
            .await?
        else {
            return Ok(None);
        };
        self.folder_cache
            .lock()
            .await
            .insert(cache_key.to_string(), folder_id.clone());
        Ok(Some(folder_id))
    }

    async fn resolve_namespace_folder_id(
        &self,
        ns: SyncNamespace,
        create: bool,
    ) -> Result<Option<String>, SyncError> {
        let ns_name = ns.as_dir_name();
        let full_key = format!("{KYARU_SYNC_ROOT_FOLDER}/{}/{ns_name}", self.profile_id);
        if let Some(cached) = self.folder_cache.lock().await.get(&full_key).cloned() {
            return Ok(Some(cached));
        }
        let Some(root_sync_id) = self
            .resolve_cached_folder("root", KYARU_SYNC_ROOT_FOLDER, KYARU_SYNC_ROOT_FOLDER, create)
            .await?
        else {
            return Ok(None);
        };
        let profile_key = format!("{KYARU_SYNC_ROOT_FOLDER}/{}", self.profile_id);
        let Some(profile_folder_id) = self
            .resolve_cached_folder(&root_sync_id, &self.profile_id, &profile_key, create)
            .await?
        else {
            return Ok(None);
        };
        self.resolve_cached_folder(&profile_folder_id, ns_name, &full_key, create)
            .await
    }

    async fn find_drive_files_in_folder(
        &self,
        folder_id: &str,
        key: &str,
    ) -> Result<Vec<DriveFileResource>, SyncError> {
        let escaped_parent = escape_drive_query_literal(folder_id);
        let escaped_name = escape_drive_query_literal(key);
        let q = format!(
            "trashed = false and '{escaped_parent}' in parents and name = '{escaped_name}' and mimeType != 'application/vnd.google-apps.folder'"
        );
        let files = self.query_files_in_space("drive", &q, false).await?;
        Ok(files
            .into_iter()
            .filter(|f| {
                f.name == key
                    && f.mime_type.as_deref() != Some("application/vnd.google-apps.folder")
            })
            .collect())
    }

    async fn find_legacy_appdata_files(
        &self,
        ns: SyncNamespace,
        key: &str,
    ) -> Result<Vec<DriveFileResource>, SyncError> {
        if ns == SyncNamespace::Media {
            return Ok(Vec::new());
        }
        let mut candidate_names = Vec::new();
        if let Some(legacy) = legacy_flat_key(&self.profile_id, ns, key) {
            candidate_names.push(legacy);
        }
        candidate_names.push(key.to_string());

        for name in candidate_names {
            let escaped = escape_drive_query_literal(&name);
            let q = format!("trashed = false and name = '{escaped}'");
            let files = self.query_files_in_space("appDataFolder", &q, true).await?;
            let matched: Vec<DriveFileResource> =
                files.into_iter().filter(|f| f.name == name).collect();
            if !matched.is_empty() {
                return Ok(matched);
            }
        }
        Ok(Vec::new())
    }

    async fn get_file_metadata(&self, file_id: &str) -> Result<Option<DriveFileResource>, SyncError> {
        let base = self.endpoints.drive_api_base.trim_end_matches('/');
        let mut url = Url::parse(&format!("{base}/files/{file_id}"))
            .map_err(|e| SyncError::Validation(format!("Invalid Drive file URL: {e}")))?;
        url.query_pairs_mut().append_pair("fields", DRIVE_FILE_FIELDS);
        let url_str = url.to_string();
        let (status, _, bytes) = self
            .send_authed(|c, tok| c.get(&url_str).header(AUTHORIZATION, format!("Bearer {tok}")))
            .await?;
        if status == ReqwestStatus::NOT_FOUND {
            return Ok(None);
        }
        if !status.is_success() {
            return Err(SyncError::Transport(format!(
                "Google Drive metadata GET failed (HTTP {status})"
            )));
        }
        let meta = serde_json::from_slice::<DriveFileResource>(&bytes).map_err(|e| {
            SyncError::CorruptPayload(format!("Invalid Drive file metadata JSON: {e}"))
        })?;
        Ok(Some(meta))
    }

    async fn delete_by_id(&self, file_id: &str) -> Result<(), SyncError> {
        let base = self.endpoints.drive_api_base.trim_end_matches('/');
        let url = format!("{base}/files/{file_id}");
        let (status, _, bytes) = self
            .send_authed(|c, tok| c.delete(&url).header(AUTHORIZATION, format!("Bearer {tok}")))
            .await?;
        if status == ReqwestStatus::NOT_FOUND || status.is_success() {
            return Ok(());
        }
        Err(SyncError::Transport(format!(
            "Google Drive delete failed (HTTP {status}): {}",
            String::from_utf8_lossy(&bytes).chars().take(240).collect::<String>()
        )))
    }

    async fn create_file_multipart_in_parent(
        &self,
        parent_id: &str,
        key: &str,
        data: &[u8],
    ) -> Result<DriveFileResource, SyncError> {
        let base = self.endpoints.drive_upload_base.trim_end_matches('/');
        let mut url = Url::parse(&format!("{base}/files"))
            .map_err(|e| SyncError::Validation(format!("Invalid Drive upload URL: {e}")))?;
        url.query_pairs_mut()
            .append_pair("uploadType", "multipart")
            .append_pair("fields", DRIVE_FILE_FIELDS);
        let url_str = url.to_string();

        let boundary = format!("kyaru-boundary-{}", Uuid::new_v4().simple());
        let meta_json = serde_json::json!({
            "name": key,
            "parents": [parent_id],
        })
        .to_string();

        let mut body = Vec::with_capacity(meta_json.len() + data.len() + 256);
        body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
        body.extend_from_slice(b"Content-Type: application/json; charset=UTF-8\r\n\r\n");
        body.extend_from_slice(meta_json.as_bytes());
        body.extend_from_slice(format!("\r\n--{boundary}\r\n").as_bytes());
        body.extend_from_slice(b"Content-Type: application/octet-stream\r\n\r\n");
        body.extend_from_slice(data);
        body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());

        let content_type = format!("multipart/related; boundary={boundary}");
        let (status, _, bytes) = self
            .send_authed(|c, tok| {
                c.post(&url_str)
                    .header(AUTHORIZATION, format!("Bearer {tok}"))
                    .header(CONTENT_TYPE, &content_type)
                    .body(body.clone())
            })
            .await?;
        if !status.is_success() {
            return Err(SyncError::Transport(format!(
                "Google Drive multipart create failed (HTTP {status}): {}",
                String::from_utf8_lossy(&bytes).chars().take(240).collect::<String>()
            )));
        }
        serde_json::from_slice::<DriveFileResource>(&bytes).map_err(|e| {
            SyncError::CorruptPayload(format!("Invalid Drive create response JSON: {e}"))
        })
    }

    async fn update_file_media(
        &self,
        file_id: &str,
        data: &[u8],
    ) -> Result<DriveFileResource, SyncError> {
        let base = self.endpoints.drive_upload_base.trim_end_matches('/');
        let mut url = Url::parse(&format!("{base}/files/{file_id}"))
            .map_err(|e| SyncError::Validation(format!("Invalid Drive update URL: {e}")))?;
        url.query_pairs_mut()
            .append_pair("uploadType", "media")
            .append_pair("fields", DRIVE_FILE_FIELDS);
        let url_str = url.to_string();

        let (status, _, bytes) = self
            .send_authed(|c, tok| {
                c.patch(&url_str)
                    .header(AUTHORIZATION, format!("Bearer {tok}"))
                    .header(CONTENT_TYPE, "application/octet-stream")
                    .body(data.to_vec())
            })
            .await?;
        if status == ReqwestStatus::NOT_FOUND {
            return Err(SyncError::LostRace);
        }
        if !status.is_success() {
            return Err(SyncError::Transport(format!(
                "Google Drive update failed (HTTP {status}): {}",
                String::from_utf8_lossy(&bytes).chars().take(240).collect::<String>()
            )));
        }
        serde_json::from_slice::<DriveFileResource>(&bytes).map_err(|e| {
            SyncError::CorruptPayload(format!("Invalid Drive update response JSON: {e}"))
        })
    }

    async fn init_resumable_session(
        &self,
        parent_id: &str,
        existing_id: Option<&str>,
        key: &str,
        total_bytes: u64,
    ) -> Result<String, SyncError> {
        let base = self.endpoints.drive_upload_base.trim_end_matches('/');
        let init_path = match existing_id {
            Some(id) => format!("{base}/files/{id}"),
            None => format!("{base}/files"),
        };
        let mut init_url = Url::parse(&init_path)
            .map_err(|e| SyncError::Validation(format!("Invalid Drive resumable URL: {e}")))?;
        init_url
            .query_pairs_mut()
            .append_pair("uploadType", "resumable")
            .append_pair("fields", DRIVE_FILE_FIELDS);
        let init_url_str = init_url.to_string();
        let meta_bytes = if existing_id.is_some() {
            b"{}".to_vec()
        } else {
            serde_json::to_vec(&serde_json::json!({
                "name": key,
                "parents": [parent_id],
            }))
            .map_err(|e| SyncError::Transport(format!("Failed to serialize Drive metadata: {e}")))?
        };
        let is_patch = existing_id.is_some();

        let (init_status, init_headers, init_body) = self
            .send_authed(|c, tok| {
                let req = if is_patch {
                    c.patch(&init_url_str)
                } else {
                    c.post(&init_url_str)
                };
                req.header(AUTHORIZATION, format!("Bearer {tok}"))
                    .header(CONTENT_TYPE, "application/json; charset=UTF-8")
                    .header("X-Upload-Content-Type", "application/octet-stream")
                    .header("X-Upload-Content-Length", total_bytes.to_string())
                    .body(meta_bytes.clone())
            })
            .await?;
        if init_status == ReqwestStatus::NOT_FOUND && is_patch {
            return Err(SyncError::LostRace);
        }
        if !init_status.is_success() {
            return Err(SyncError::Transport(format!(
                "Google Drive resumable init failed (HTTP {init_status}): {}",
                String::from_utf8_lossy(&init_body)
                    .chars()
                    .take(240)
                    .collect::<String>()
            )));
        }
        init_headers
            .get(LOCATION)
            .and_then(|v| v.to_str().ok())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .ok_or_else(|| {
                SyncError::CorruptPayload(
                    "Google Drive resumable init missing Location header".into(),
                )
            })
    }

    async fn upload_bytes_resumable_in_parent(
        &self,
        parent_id: &str,
        existing_id: Option<&str>,
        key: &str,
        data: &[u8],
    ) -> Result<DriveFileResource, SyncError> {
        let session_url = self
            .init_resumable_session(parent_id, existing_id, key, data.len() as u64)
            .await?;
        let (put_status, _, put_body) = self
            .send_authed(|c, tok| {
                c.put(&session_url)
                    .header(AUTHORIZATION, format!("Bearer {tok}"))
                    .header(CONTENT_TYPE, "application/octet-stream")
                    .body(data.to_vec())
            })
            .await?;
        if !put_status.is_success() {
            return Err(SyncError::Transport(format!(
                "Google Drive resumable upload failed (HTTP {put_status}): {}",
                String::from_utf8_lossy(&put_body)
                    .chars()
                    .take(240)
                    .collect::<String>()
            )));
        }
        serde_json::from_slice::<DriveFileResource>(&put_body).map_err(|e| {
            SyncError::CorruptPayload(format!("Invalid Drive resumable upload response JSON: {e}"))
        })
    }

    fn map_drive_api_error(status: ReqwestStatus, bytes: &[u8], context: &str) -> SyncError {
        let body_text = String::from_utf8_lossy(bytes);
        if status == ReqwestStatus::FORBIDDEN
            && (body_text.contains("insufficientPermissions")
                || body_text.contains("ACCESS_TOKEN_SCOPE_INSUFFICIENT"))
        {
            return SyncError::Validation(
                "Google Drive token lacks drive.file permission. Click 'Sign in with Google' in Multi-Device Sync to re-authorize."
                    .into(),
            );
        }
        let snippet: String = body_text.chars().take(240).collect();
        SyncError::Transport(format!("{context} (HTTP {status}): {snippet}"))
    }

    /// Lists non-trashed children inside a Drive folder under `spaces=drive`.
    pub async fn drive_list_folder_children(
        &self,
        parent_id: &str,
        name_filter: Option<&str>,
    ) -> Result<Vec<DriveItemMeta>, SyncError> {
        let base = self.endpoints.drive_api_base.trim_end_matches('/');
        let escaped_parent = escape_drive_query_literal(parent_id);
        let mut query = format!("trashed = false and '{escaped_parent}' in parents");
        if let Some(name) = name_filter {
            let escaped_name = escape_drive_query_literal(name);
            query.push_str(&format!(" and name = '{escaped_name}'"));
        }

        let mut all = Vec::new();
        let mut page_token: Option<String> = None;

        for _ in 0..MAX_LIST_PAGES {
            let mut url = Url::parse(&format!("{base}/files"))
                .map_err(|e| SyncError::Validation(format!("Invalid Drive files URL: {e}")))?;
            {
                let mut pairs = url.query_pairs_mut();
                pairs
                    .append_pair("spaces", "drive")
                    .append_pair("pageSize", "1000")
                    .append_pair("fields", DRIVE_ITEM_LIST_FIELDS)
                    .append_pair("q", &query);
                if let Some(tok) = page_token.as_deref() {
                    pairs.append_pair("pageToken", tok);
                }
            }
            let url_str = url.to_string();
            let (status, _, bytes) = self
                .send_authed(|c, tok| c.get(&url_str).header(AUTHORIZATION, format!("Bearer {tok}")))
                .await?;
            if !status.is_success() {
                return Err(Self::map_drive_api_error(
                    status,
                    &bytes,
                    "Google Drive folder list failed",
                ));
            }
            let parsed: DriveItemListResponse = serde_json::from_slice(&bytes).map_err(|e| {
                SyncError::CorruptPayload(format!("Invalid Drive folder list JSON: {e}"))
            })?;
            all.extend(parsed.files);
            match parsed.next_page_token.filter(|s| !s.is_empty()) {
                Some(tok) => page_token = Some(tok),
                None => break,
            }
        }

        all.sort_by(|a, b| a.id.cmp(&b.id));
        Ok(all)
    }

    /// Finds an existing child folder by name under `parent_id`, optionally creating it.
    pub async fn drive_find_or_create_folder(
        &self,
        parent_id: &str,
        name: &str,
        create: bool,
    ) -> Result<Option<String>, SyncError> {
        let children = self.drive_list_folder_children(parent_id, Some(name)).await?;
        if let Some(folder) = children
            .into_iter()
            .find(|f| f.name == name && f.mime_type == "application/vnd.google-apps.folder")
        {
            return Ok(Some(folder.id));
        }
        if !create {
            return Ok(None);
        }

        let base = self.endpoints.drive_api_base.trim_end_matches('/');
        let mut url = Url::parse(&format!("{base}/files"))
            .map_err(|e| SyncError::Validation(format!("Invalid Drive folder create URL: {e}")))?;
        url.query_pairs_mut().append_pair("fields", DRIVE_ITEM_FIELDS);
        let url_str = url.to_string();
        let body = serde_json::json!({
            "name": name,
            "parents": [parent_id],
            "mimeType": "application/vnd.google-apps.folder",
        })
        .to_string();

        let (status, _, bytes) = self
            .send_authed(|c, tok| {
                c.post(&url_str)
                    .header(AUTHORIZATION, format!("Bearer {tok}"))
                    .header(CONTENT_TYPE, "application/json")
                    .body(body.clone())
            })
            .await?;
        if !status.is_success() {
            return Err(Self::map_drive_api_error(
                status,
                &bytes,
                "Google Drive folder create failed",
            ));
        }
        let created: DriveItemMeta = serde_json::from_slice(&bytes).map_err(|e| {
            SyncError::CorruptPayload(format!("Invalid Drive folder create JSON: {e}"))
        })?;
        Ok(Some(created.id))
    }

    /// Downloads raw media bytes for a file ID under `spaces=drive`.
    pub async fn drive_download_media(&self, file_id: &str) -> Result<Vec<u8>, SyncError> {
        let base = self.endpoints.drive_api_base.trim_end_matches('/');
        let mut url = Url::parse(&format!("{base}/files/{file_id}"))
            .map_err(|e| SyncError::Validation(format!("Invalid Drive download URL: {e}")))?;
        url.query_pairs_mut().append_pair("alt", "media");
        let url_str = url.to_string();

        let (status, _, bytes) = self
            .send_authed(|c, tok| c.get(&url_str).header(AUTHORIZATION, format!("Bearer {tok}")))
            .await?;
        if !status.is_success() {
            return Err(Self::map_drive_api_error(
                status,
                &bytes,
                "Google Drive file download failed",
            ));
        }
        Ok(bytes)
    }

    /// Creates or updates a JSON file inside `parent_id` via multipart/related upload.
    pub async fn drive_upsert_json(
        &self,
        parent_id: &str,
        name: &str,
        existing_file_id: Option<&str>,
        json_bytes: &[u8],
    ) -> Result<DriveItemMeta, SyncError> {
        let base = self.endpoints.drive_upload_base.trim_end_matches('/');
        let path = match existing_file_id {
            Some(id) => format!("{base}/files/{id}"),
            None => format!("{base}/files"),
        };
        let mut url = Url::parse(&path)
            .map_err(|e| SyncError::Validation(format!("Invalid Drive upload URL: {e}")))?;
        url.query_pairs_mut()
            .append_pair("uploadType", "multipart")
            .append_pair("fields", DRIVE_ITEM_FIELDS);
        let url_str = url.to_string();

        let meta_json = match existing_file_id {
            Some(_) => serde_json::json!({ "name": name }).to_string(),
            None => serde_json::json!({
                "name": name,
                "parents": [parent_id],
            })
            .to_string(),
        };

        let boundary = format!("kyaru-hoshi-{}", Uuid::new_v4().simple());
        let mut body = Vec::with_capacity(meta_json.len() + json_bytes.len() + 256);
        body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
        body.extend_from_slice(b"Content-Type: application/json; charset=UTF-8\r\n\r\n");
        body.extend_from_slice(meta_json.as_bytes());
        body.extend_from_slice(format!("\r\n--{boundary}\r\n").as_bytes());
        body.extend_from_slice(b"Content-Type: application/json; charset=UTF-8\r\n\r\n");
        body.extend_from_slice(json_bytes);
        body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());

        let content_type = format!("multipart/related; boundary={boundary}");
        let is_patch = existing_file_id.is_some();
        let (status, _, bytes) = self
            .send_authed(|c, tok| {
                let req = if is_patch {
                    c.patch(&url_str)
                } else {
                    c.post(&url_str)
                };
                req.header(AUTHORIZATION, format!("Bearer {tok}"))
                    .header(CONTENT_TYPE, &content_type)
                    .body(body.clone())
            })
            .await?;
        if !status.is_success() {
            return Err(Self::map_drive_api_error(
                status,
                &bytes,
                "Google Drive JSON upsert failed",
            ));
        }
        serde_json::from_slice::<DriveItemMeta>(&bytes).map_err(|e| {
            SyncError::CorruptPayload(format!("Invalid Drive JSON upsert response: {e}"))
        })
    }
}

async fn read_chunk_exact_or_eof(
    file: &mut tokio::fs::File,
    buf: &mut [u8],
) -> Result<usize, SyncError> {
    let mut filled = 0usize;
    while filled < buf.len() {
        let n = file.read(&mut buf[filled..]).await?;
        if n == 0 {
            break;
        }
        filled += n;
    }
    Ok(filled)
}

impl SyncTransport for GoogleDriveTransport {
    fn list_objects<'a>(&'a self, ns: SyncNamespace) -> SyncFuture<'a, Vec<RemoteFileMeta>> {
        Box::pin(async move {
            let mut by_name: HashMap<String, Vec<DriveFileResource>> = HashMap::new();

            if let Some(folder_id) = self.resolve_namespace_folder_id(ns, false).await? {
                let escaped_parent = escape_drive_query_literal(&folder_id);
                let q = format!(
                    "trashed = false and '{escaped_parent}' in parents and mimeType != 'application/vnd.google-apps.folder'"
                );
                let raw_files = self.query_files_in_space("drive", &q, false).await?;
                for f in raw_files {
                    if f.mime_type.as_deref() == Some("application/vnd.google-apps.folder") {
                        continue;
                    }
                    if validate_object_key(&f.name).is_err() {
                        continue;
                    }
                    by_name.entry(f.name.clone()).or_default().push(f);
                }
            }

            // Transparent best-effort read fallback to legacy `spaces=appDataFolder` for
            // non-Media namespaces (ignoring 403 when token only grants `drive.file`).
            if ns != SyncNamespace::Media {
                let legacy_files = self
                    .query_files_in_space("appDataFolder", "trashed = false", true)
                    .await?;
                for mut f in legacy_files {
                    let Some(norm_key) = normalize_legacy_flat_name(&self.profile_id, ns, &f.name)
                    else {
                        continue;
                    };
                    if validate_object_key(&norm_key).is_err() {
                        continue;
                    }
                    if !by_name.contains_key(&norm_key) {
                        f.name = norm_key.clone();
                        by_name.entry(norm_key).or_default().push(f);
                    }
                }
            }

            let mut out = Vec::with_capacity(by_name.len());
            for (_, group) in by_name {
                if let Some(canonical) = pick_canonical_file(group) {
                    out.push(RemoteFileMeta {
                        key: canonical.name.clone(),
                        size_bytes: parse_drive_size(&canonical),
                        etag: Some(drive_file_etag(&canonical)),
                    });
                }
            }
            out.sort_by(|a, b| a.key.cmp(&b.key));
            Ok(out)
        })
    }

    fn get_bytes<'a>(
        &'a self,
        ns: SyncNamespace,
        key: &'a str,
    ) -> SyncFuture<'a, Option<(Vec<u8>, String)>> {
        Box::pin(async move {
            let key = validate_object_key(key)?.to_string();
            let mut canonical = if let Some(folder_id) =
                self.resolve_namespace_folder_id(ns, false).await?
            {
                let matches = self.find_drive_files_in_folder(&folder_id, &key).await?;
                pick_canonical_file(matches)
            } else {
                None
            };

            if canonical.is_none() && ns != SyncNamespace::Media {
                let legacy = self.find_legacy_appdata_files(ns, &key).await?;
                canonical = pick_canonical_file(legacy);
            }

            let Some(canonical) = canonical else {
                return Ok(None);
            };

            let base = self.endpoints.drive_api_base.trim_end_matches('/');
            let mut url = Url::parse(&format!("{base}/files/{}", canonical.id))
                .map_err(|e| SyncError::Validation(format!("Invalid Drive media URL: {e}")))?;
            url.query_pairs_mut().append_pair("alt", "media");
            let url_str = url.to_string();

            let (status, _, bytes) = self
                .send_authed(|c, tok| c.get(&url_str).header(AUTHORIZATION, format!("Bearer {tok}")))
                .await?;
            if status == ReqwestStatus::NOT_FOUND {
                return Ok(None);
            }
            if !status.is_success() {
                return Err(SyncError::Transport(format!(
                    "Google Drive media download failed (HTTP {status})"
                )));
            }
            Ok(Some((bytes, drive_file_etag(&canonical))))
        })
    }

    fn put_bytes_cas<'a>(
        &'a self,
        ns: SyncNamespace,
        key: &'a str,
        bytes: &'a [u8],
        expected_version: Option<&'a str>,
    ) -> SyncFuture<'a, String> {
        Box::pin(async move {
            let key = validate_object_key(key)?.to_string();
            let expected = expected_version.map(normalize_etag);
            let data = bytes.to_vec();
            let folder_id = self
                .resolve_namespace_folder_id(ns, true)
                .await?
                .ok_or_else(|| {
                    SyncError::Transport("Failed to create Google Drive sync folder".into())
                })?;
            let matches = self.find_drive_files_in_folder(&folder_id, &key).await?;
            let is_manifest = ns == SyncNamespace::State && key == "manifest.json";

            match expected {
                None => {
                    if !matches.is_empty() {
                        return Err(SyncError::LostRace);
                    }
                    let created = if data.len() > self.resumable_threshold_bytes {
                        self.upload_bytes_resumable_in_parent(&folder_id, None, &key, &data)
                            .await?
                    } else {
                        self.create_file_multipart_in_parent(&folder_id, &key, &data)
                            .await?
                    };
                    if is_manifest {
                        let mut after = self.find_drive_files_in_folder(&folder_id, &key).await?;
                        if after.len() > 1 {
                            after.sort_by(|a, b| {
                                a.created_time
                                    .cmp(&b.created_time)
                                    .then_with(|| a.id.cmp(&b.id))
                            });
                            if after.first().is_some_and(|winner| winner.id != created.id) {
                                let _ = self.delete_by_id(&created.id).await;
                                return Err(SyncError::LostRace);
                            }
                        }
                    }
                    Ok(drive_file_etag(&created))
                }
                Some(exp) => {
                    if let Some(canonical) = pick_canonical_file(matches) {
                        if drive_file_etag(&canonical) != exp {
                            return Err(SyncError::LostRace);
                        }
                        let updated = if data.len() > self.resumable_threshold_bytes {
                            self.upload_bytes_resumable_in_parent(
                                &folder_id,
                                Some(&canonical.id),
                                &key,
                                &data,
                            )
                            .await?
                        } else {
                            self.update_file_media(&canonical.id, &data).await?
                        };
                        if is_manifest {
                            if let Some(latest) = self.get_file_metadata(&updated.id).await? {
                                if latest.version != updated.version {
                                    return Err(SyncError::LostRace);
                                }
                            }
                        }
                        Ok(drive_file_etag(&updated))
                    } else if ns != SyncNamespace::Media {
                        // Transparent migration from legacy `spaces=appDataFolder` to visible
                        // `Kyaru Sync/<profile_id>/<ns>/`: verify legacy etag matches `exp`,
                        // then create the new file in `Kyaru Sync/`.
                        let legacy = self.find_legacy_appdata_files(ns, &key).await?;
                        let Some(legacy_canonical) = pick_canonical_file(legacy) else {
                            return Err(SyncError::LostRace);
                        };
                        if drive_file_etag(&legacy_canonical) != exp {
                            return Err(SyncError::LostRace);
                        }
                        let created = if data.len() > self.resumable_threshold_bytes {
                            self.upload_bytes_resumable_in_parent(&folder_id, None, &key, &data)
                                .await?
                        } else {
                            self.create_file_multipart_in_parent(&folder_id, &key, &data)
                                .await?
                        };
                        Ok(drive_file_etag(&created))
                    } else {
                        Err(SyncError::LostRace)
                    }
                }
            }
        })
    }

    fn delete_object<'a>(&'a self, ns: SyncNamespace, key: &'a str) -> SyncFuture<'a, ()> {
        Box::pin(async move {
            let key = validate_object_key(key)?.to_string();
            if let Some(folder_id) = self.resolve_namespace_folder_id(ns, false).await? {
                let matches = self.find_drive_files_in_folder(&folder_id, &key).await?;
                for f in matches {
                    self.delete_by_id(&f.id).await?;
                }
            }
            if ns != SyncNamespace::Media {
                let legacy = self.find_legacy_appdata_files(ns, &key).await?;
                for f in legacy {
                    let _ = self.delete_by_id(&f.id).await;
                }
            }
            Ok(())
        })
    }

    fn upload_file<'a>(
        &'a self,
        ns: SyncNamespace,
        key: &'a str,
        local_path: &'a Path,
        progress_cb: Option<ProgressCallback>,
    ) -> SyncFuture<'a, String> {
        Box::pin(async move {
            let key = validate_object_key(key)?.to_string();
            let mut file = tokio::fs::File::open(local_path).await.map_err(|e| {
                SyncError::Transport(format!(
                    "Failed to open '{}' for Google Drive streaming upload: {e}",
                    local_path.display()
                ))
            })?;
            let total_bytes = file.metadata().await?.len();

            let folder_id = self
                .resolve_namespace_folder_id(ns, true)
                .await?
                .ok_or_else(|| {
                    SyncError::Transport("Failed to create Google Drive sync folder".into())
                })?;
            let existing = pick_canonical_file(
                self.find_drive_files_in_folder(&folder_id, &key).await?,
            );
            let session_url = self
                .init_resumable_session(
                    &folder_id,
                    existing.as_ref().map(|f| f.id.as_str()),
                    &key,
                    total_bytes,
                )
                .await?;

            if let Some(ref cb) = progress_cb {
                cb(0, total_bytes);
            }

            if total_bytes == 0 {
                let (put_status, _, put_body) = self
                    .send_authed(|c, tok| {
                        c.put(&session_url)
                            .header(AUTHORIZATION, format!("Bearer {tok}"))
                            .header(CONTENT_TYPE, "application/octet-stream")
                            .body(Vec::new())
                    })
                    .await?;
                if !put_status.is_success() {
                    return Err(SyncError::Transport(format!(
                        "Google Drive empty resumable upload failed (HTTP {put_status})"
                    )));
                }
                let created: DriveFileResource = serde_json::from_slice(&put_body).map_err(|e| {
                    SyncError::CorruptPayload(format!(
                        "Invalid Drive resumable upload response JSON: {e}"
                    ))
                })?;
                return Ok(drive_file_etag(&created));
            }

            let mut buf = vec![0u8; self.stream_chunk_bytes];
            let mut offset = 0u64;
            while offset < total_bytes {
                let n = read_chunk_exact_or_eof(&mut file, &mut buf).await?;
                if n == 0 {
                    return Err(SyncError::Transport(
                        "Unexpected EOF while streaming upload to Google Drive".into(),
                    ));
                }
                let start = offset;
                let end = offset + (n as u64) - 1;
                let content_range = format!("bytes {start}-{end}/{total_bytes}");
                let chunk_vec = buf[..n].to_vec();

                let (status, _, body) = self
                    .send_authed(|c, tok| {
                        c.put(&session_url)
                            .header(AUTHORIZATION, format!("Bearer {tok}"))
                            .header(CONTENT_TYPE, "application/octet-stream")
                            .header(CONTENT_RANGE, &content_range)
                            .body(chunk_vec.clone())
                    })
                    .await?;

                offset = end + 1;
                if let Some(ref cb) = progress_cb {
                    cb(offset, total_bytes);
                }

                if offset < total_bytes {
                    if status != ReqwestStatus::PERMANENT_REDIRECT && !status.is_success() {
                        return Err(SyncError::Transport(format!(
                            "Google Drive resumable chunk upload failed (HTTP {status}): {}",
                            String::from_utf8_lossy(&body)
                                .chars()
                                .take(240)
                                .collect::<String>()
                        )));
                    }
                } else {
                    if !status.is_success() {
                        return Err(SyncError::Transport(format!(
                            "Google Drive resumable final chunk failed (HTTP {status}): {}",
                            String::from_utf8_lossy(&body)
                                .chars()
                                .take(240)
                                .collect::<String>()
                        )));
                    }
                    let uploaded: DriveFileResource =
                        serde_json::from_slice(&body).map_err(|e| {
                            SyncError::CorruptPayload(format!(
                                "Invalid Drive resumable final response JSON: {e}"
                            ))
                        })?;
                    return Ok(drive_file_etag(&uploaded));
                }
            }

            Err(SyncError::Transport(
                "Google Drive resumable upload terminated without final response".into(),
            ))
        })
    }

    fn download_file<'a>(
        &'a self,
        ns: SyncNamespace,
        key: &'a str,
        dest_path: &'a Path,
        expected_sha256: Option<&'a str>,
        progress_cb: Option<ProgressCallback>,
    ) -> SyncFuture<'a, u64> {
        Box::pin(async move {
            let key = validate_object_key(key)?.to_string();
            let mut canonical = if let Some(folder_id) =
                self.resolve_namespace_folder_id(ns, false).await?
            {
                let matches = self.find_drive_files_in_folder(&folder_id, &key).await?;
                pick_canonical_file(matches)
            } else {
                None
            };

            if canonical.is_none() && ns != SyncNamespace::Media {
                let legacy = self.find_legacy_appdata_files(ns, &key).await?;
                canonical = pick_canonical_file(legacy);
            }

            let Some(canonical) = canonical else {
                return Err(SyncError::Transport(format!(
                    "Remote Google Drive object '{key}' not found in '{}'",
                    ns.as_dir_name()
                )));
            };

            let base = self.endpoints.drive_api_base.trim_end_matches('/');
            let mut url = Url::parse(&format!("{base}/files/{}", canonical.id))
                .map_err(|e| SyncError::Validation(format!("Invalid Drive media URL: {e}")))?;
            url.query_pairs_mut().append_pair("alt", "media");
            let url_str = url.to_string();

            let mut resp = self
                .send_authed_stream(|c, tok| {
                    c.get(&url_str).header(AUTHORIZATION, format!("Bearer {tok}"))
                })
                .await?;
            let status = resp.status();
            if !status.is_success() {
                let err_bytes = resp.bytes().await.unwrap_or_default();
                return Err(Self::map_drive_api_error(
                    status,
                    &err_bytes,
                    "Google Drive streaming download failed",
                ));
            }

            let total_bytes = resp
                .content_length()
                .filter(|&len| len > 0)
                .unwrap_or_else(|| parse_drive_size(&canonical));

            if let Some(parent) = dest_path.parent() {
                tokio::fs::create_dir_all(parent).await?;
            }
            let tmp_path = dest_path
                .parent()
                .unwrap_or_else(|| Path::new("."))
                .join(format!(".tmp-dl-{}", Uuid::new_v4().simple()));

            let stream_res: Result<(u64, String), SyncError> = async {
                let mut out_file = tokio::fs::File::create(&tmp_path).await?;
                let mut hasher = Sha256::new();
                let mut transferred = 0u64;
                if let Some(ref cb) = progress_cb {
                    cb(0, total_bytes);
                }
                while let Some(chunk) = resp.chunk().await.map_err(|e| {
                    SyncError::Transport(format!("Google Drive stream chunk error: {e}"))
                })? {
                    out_file.write_all(&chunk).await?;
                    hasher.update(&chunk);
                    transferred += chunk.len() as u64;
                    if let Some(ref cb) = progress_cb {
                        cb(transferred, total_bytes.max(transferred));
                    }
                }
                out_file.flush().await?;
                out_file.sync_all().await?;
                Ok((transferred, hex::encode(hasher.finalize())))
            }
            .await;

            match stream_res {
                Ok((bytes_downloaded, actual_sha)) => {
                    if let Some(exp) = expected_sha256 {
                        if !actual_sha.eq_ignore_ascii_case(exp) {
                            let _ = tokio::fs::remove_file(&tmp_path).await;
                            return Err(SyncError::CorruptPayload(format!(
                                "Google Drive download '{key}' SHA-256 mismatch: expected {exp}, got {actual_sha}"
                            )));
                        }
                    }
                    tokio::fs::rename(&tmp_path, dest_path).await?;
                    Ok(bytes_downloaded)
                }
                Err(e) => {
                    let _ = tokio::fs::remove_file(&tmp_path).await;
                    Err(e)
                }
            }
        })
    }
}

#[cfg(test)]
pub(crate) mod test_support {
    use super::*;
    use axum::body::Bytes;
    use axum::extract::Path as AxumPath;
    use axum::http::HeaderMap;
    use axum::response::{IntoResponse, Response};
    use axum::routing::{patch, post};
    use axum::Json;

    #[derive(Clone)]
    struct StoredDriveObj {
        meta: DriveFileResource,
        bytes: Vec<u8>,
        parent_id: String,
        space: String,
    }

    struct PendingResumable {
        existing_id: Option<String>,
        name: String,
        parent_id: String,
        space: String,
        buffer: Vec<u8>,
    }

    struct FakeDriveInner {
        files: HashMap<String, StoredDriveObj>,
        next_id: u64,
        next_rev: u64,
        valid_access_token: String,
        valid_refresh_token: String,
        token_refresh_count: u64,
        revoked_tokens: Vec<String>,
        resumable_uploads: u64,
        resumable_chunks: u64,
        force_next_401: bool,
        reject_appdata_403: bool,
        page_size_override: Option<usize>,
        resumable_pending: HashMap<String, PendingResumable>,
    }

    #[derive(Clone)]
    pub(crate) struct FakeDriveServer {
        pub endpoints: GoogleDriveEndpoints,
        inner: Arc<Mutex<FakeDriveInner>>,
    }

    impl FakeDriveServer {
        pub async fn start() -> Self {
            let inner = Arc::new(Mutex::new(FakeDriveInner {
                files: HashMap::new(),
                next_id: 1,
                next_rev: 1,
                valid_access_token: "initial-access-tok".to_string(),
                valid_refresh_token: "initial-refresh-tok".to_string(),
                token_refresh_count: 0,
                revoked_tokens: Vec::new(),
                resumable_uploads: 0,
                resumable_chunks: 0,
                force_next_401: false,
                reject_appdata_403: false,
                page_size_override: None,
                resumable_pending: HashMap::new(),
            }));
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let port = listener.local_addr().unwrap().port();
            let base = format!("http://127.0.0.1:{port}");
            let endpoints = GoogleDriveEndpoints {
                auth_base_url: format!("{base}/oauth2/auth"),
                token_url: format!("{base}/oauth2/token"),
                revoke_url: format!("{base}/oauth2/revoke"),
                drive_api_base: format!("{base}/drive/v3"),
                drive_upload_base: format!("{base}/upload/drive/v3"),
            };
            let state = FakeAppState {
                inner: inner.clone(),
                base_url: base,
            };
            let router = Router::new()
                .route("/oauth2/token", post(fake_token))
                .route("/oauth2/revoke", post(fake_revoke))
                .route("/drive/v3/about", get(fake_about))
                .route(
                    "/drive/v3/files",
                    get(fake_list_files).post(fake_create_folder),
                )
                .route(
                    "/drive/v3/files/{id}",
                    get(fake_get_file).delete(fake_delete_file),
                )
                .route("/upload/drive/v3/files", post(fake_upload_create))
                .route("/upload/drive/v3/files/{id}", patch(fake_upload_update))
                .route(
                    "/upload/resumable/{session_id}",
                    axum::routing::put(fake_resumable_put),
                )
                .with_state(state);
            tokio::spawn(async move {
                let _ = axum::serve(listener, router).await;
            });
            Self { endpoints, inner }
        }

        pub async fn seed_auth_file(&self, auth_path: &Path, expires_at_ms: i64) {
            let st = StoredGoogleDriveAuth {
                access_token: "initial-access-tok".to_string(),
                refresh_token: "initial-refresh-tok".to_string(),
                expires_at_ms,
                account_email: Some("reader@example.com".to_string()),
                account_name: Some("Kyaru Tester".to_string()),
                custom_client_id: "fake-client-id".to_string(),
                custom_client_secret: "fake-client-secret".to_string(),
                granted_scopes: vec![DRIVE_FILE_SCOPE.to_string()],
            };
            save_stored_auth(auth_path, &st).unwrap();
        }

        pub async fn seed_legacy_appdata_file(&self, name: &str, bytes: &[u8]) -> String {
            let mut inner = self.inner.lock().await;
            let id = format!("legacy-{}", inner.next_id);
            inner.next_id += 1;
            let rev = inner.next_rev;
            inner.next_rev += 1;
            let meta = make_meta(
                id.clone(),
                name.to_string(),
                Some("application/octet-stream".to_string()),
                1,
                rev,
                bytes,
            );
            let etag = drive_file_etag(&meta);
            inner.files.insert(
                id,
                StoredDriveObj {
                    meta,
                    bytes: bytes.to_vec(),
                    parent_id: "appDataFolder".to_string(),
                    space: "appDataFolder".to_string(),
                },
            );
            etag
        }

        pub async fn set_reject_appdata_403(&self, reject: bool) {
            self.inner.lock().await.reject_appdata_403 = reject;
        }

        pub async fn set_page_size_override(&self, size: usize) {
            self.inner.lock().await.page_size_override = Some(size);
        }

        pub async fn force_next_401(&self) {
            self.inner.lock().await.force_next_401 = true;
        }

        pub async fn token_refresh_count(&self) -> u64 {
            self.inner.lock().await.token_refresh_count
        }

        pub async fn revoked_tokens(&self) -> Vec<String> {
            self.inner.lock().await.revoked_tokens.clone()
        }

        pub async fn resumable_uploads(&self) -> u64 {
            self.inner.lock().await.resumable_uploads
        }

        pub async fn resumable_chunks(&self) -> u64 {
            self.inner.lock().await.resumable_chunks
        }

        pub async fn list_folder_names(&self) -> Vec<String> {
            let mut names: Vec<String> = self
                .inner
                .lock()
                .await
                .files
                .values()
                .filter(|o| o.meta.mime_type.as_deref() == Some("application/vnd.google-apps.folder"))
                .map(|o| o.meta.name.clone())
                .collect();
            names.sort();
            names
        }
    }

    #[derive(Clone)]
    struct FakeAppState {
        inner: Arc<Mutex<FakeDriveInner>>,
        base_url: String,
    }

    fn json_response(status: StatusCode, value: serde_json::Value) -> Response {
        Response::builder()
            .status(status)
            .header("content-type", "application/json")
            .body(axum::body::Body::from(value.to_string()))
            .unwrap()
    }

    async fn check_bearer(state: &FakeAppState, headers: &HeaderMap) -> Result<(), Response> {
        let auth = headers
            .get("authorization")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        let mut inner = state.inner.lock().await;
        if inner.force_next_401 {
            inner.force_next_401 = false;
            return Err(json_response(
                StatusCode::UNAUTHORIZED,
                serde_json::json!({ "error": "invalid_token" }),
            ));
        }
        let expected = format!("Bearer {}", inner.valid_access_token);
        if auth != expected {
            return Err(json_response(
                StatusCode::UNAUTHORIZED,
                serde_json::json!({ "error": "unauthorized" }),
            ));
        }
        Ok(())
    }

    fn make_meta(
        id: String,
        name: String,
        mime_type: Option<String>,
        version: u64,
        rev: u64,
        bytes: &[u8],
    ) -> DriveFileResource {
        let now = format!("2026-12-20T15:00:{:02}Z", version % 60);
        DriveFileResource {
            id,
            name,
            mime_type,
            size: Some(bytes.len().to_string()),
            version: Some(version.to_string()),
            md5_checksum: Some(hex::encode(Sha256::digest(bytes))[..32].to_string()),
            head_revision_id: Some(format!("rev-{rev}")),
            created_time: Some(now.clone()),
            modified_time: Some(now),
        }
    }

    fn meta_to_json(m: &DriveFileResource) -> serde_json::Value {
        serde_json::json!({
            "id": m.id,
            "name": m.name,
            "mimeType": m.mime_type.as_deref().unwrap_or("application/octet-stream"),
            "size": m.size,
            "version": m.version,
            "md5Checksum": m.md5_checksum,
            "headRevisionId": m.head_revision_id,
            "createdTime": m.created_time,
            "modifiedTime": m.modified_time,
        })
    }

    async fn fake_token(State(state): State<FakeAppState>, body: Bytes) -> Response {
        let params: HashMap<String, String> = form_urlencoded::parse(&body)
            .into_owned()
            .collect();
        let grant = params.get("grant_type").map(String::as_str).unwrap_or("");
        let mut inner = state.inner.lock().await;
        match grant {
            "authorization_code" => {
                if params.get("code").is_none_or(|s| s.is_empty()) {
                    return json_response(
                        StatusCode::BAD_REQUEST,
                        serde_json::json!({ "error": "invalid_request" }),
                    );
                }
                inner.valid_access_token = "oauth-access-1".to_string();
                inner.valid_refresh_token = "oauth-refresh-1".to_string();
                json_response(
                    StatusCode::OK,
                    serde_json::json!({
                        "access_token": inner.valid_access_token,
                        "refresh_token": inner.valid_refresh_token,
                        "expires_in": 3600,
                        "scope": DRIVE_SYNC_SCOPES,
                    }),
                )
            }
            "refresh_token" => {
                let got = params.get("refresh_token").map(String::as_str).unwrap_or("");
                if got != inner.valid_refresh_token {
                    return json_response(
                        StatusCode::BAD_REQUEST,
                        serde_json::json!({ "error": "invalid_grant" }),
                    );
                }
                inner.token_refresh_count += 1;
                inner.valid_access_token = format!("refreshed-access-{}", inner.token_refresh_count);
                json_response(
                    StatusCode::OK,
                    serde_json::json!({
                        "access_token": inner.valid_access_token,
                        "expires_in": 3600,
                    }),
                )
            }
            _ => json_response(
                StatusCode::BAD_REQUEST,
                serde_json::json!({ "error": "unsupported_grant_type" }),
            ),
        }
    }

    async fn fake_revoke(State(state): State<FakeAppState>, body: Bytes) -> StatusCode {
        let params: HashMap<String, String> = form_urlencoded::parse(&body)
            .into_owned()
            .collect();
        if let Some(tok) = params.get("token") {
            state.inner.lock().await.revoked_tokens.push(tok.clone());
        }
        StatusCode::OK
    }

    async fn fake_about(State(state): State<FakeAppState>, headers: HeaderMap) -> Response {
        if let Err(resp) = check_bearer(&state, &headers).await {
            return resp;
        }
        json_response(
            StatusCode::OK,
            serde_json::json!({
                "user": {
                    "emailAddress": "kyaru.user@gmail.com",
                    "displayName": "Kyaru User"
                }
            }),
        )
    }

    async fn fake_create_folder(
        State(state): State<FakeAppState>,
        headers: HeaderMap,
        body: Bytes,
    ) -> Response {
        if let Err(resp) = check_bearer(&state, &headers).await {
            return resp;
        }
        let payload: serde_json::Value = serde_json::from_slice(&body).unwrap();
        let name = payload["name"].as_str().unwrap().to_string();
        let parent_id = payload["parents"]
            .as_array()
            .and_then(|arr| arr.first())
            .and_then(|v| v.as_str())
            .unwrap_or("root")
            .to_string();
        let mime_type = payload["mimeType"]
            .as_str()
            .unwrap_or("application/vnd.google-apps.folder")
            .to_string();
        let mut inner = state.inner.lock().await;
        let id = format!("dir-{}", inner.next_id);
        inner.next_id += 1;
        let rev = inner.next_rev;
        inner.next_rev += 1;
        let meta = make_meta(id.clone(), name, Some(mime_type), 1, rev, &[]);
        inner.files.insert(
            id,
            StoredDriveObj {
                meta: meta.clone(),
                bytes: Vec::new(),
                parent_id,
                space: "drive".to_string(),
            },
        );
        json_response(StatusCode::OK, meta_to_json(&meta))
    }

    async fn fake_list_files(
        State(state): State<FakeAppState>,
        headers: HeaderMap,
        Query(params): Query<HashMap<String, String>>,
    ) -> Response {
        if let Err(resp) = check_bearer(&state, &headers).await {
            return resp;
        }
        let space = params
            .get("spaces")
            .map(String::as_str)
            .unwrap_or("drive");
        let inner = state.inner.lock().await;
        if space == "appDataFolder" && inner.reject_appdata_403 {
            return json_response(
                StatusCode::FORBIDDEN,
                serde_json::json!({ "error": { "message": "insufficientPermissions" } }),
            );
        }

        let q = params.get("q").map(String::as_str).unwrap_or("");
        let exact_name = q
            .split("name = '")
            .nth(1)
            .and_then(|rest| rest.split('\'').next())
            .map(str::to_string);
        let contains_name = q
            .split("name contains '")
            .nth(1)
            .and_then(|rest| rest.split('\'').next())
            .map(str::to_string);
        let parent_filter = q
            .split("' in parents")
            .next()
            .filter(|_| q.contains("' in parents"))
            .and_then(|prefix| prefix.rsplit('\'').next())
            .map(str::to_string);
        let exclude_folders = q.contains("mimeType != 'application/vnd.google-apps.folder'");

        let mut items: Vec<DriveFileResource> = inner
            .files
            .values()
            .filter(|o| o.space == space)
            .filter(|o| {
                if let Some(ref pid) = parent_filter {
                    if o.parent_id != *pid {
                        return false;
                    }
                }
                if exclude_folders
                    && o.meta.mime_type.as_deref() == Some("application/vnd.google-apps.folder")
                {
                    return false;
                }
                if let Some(exact) = &exact_name {
                    o.meta.name == *exact
                } else if let Some(sub) = &contains_name {
                    o.meta.name.contains(sub.as_str())
                } else {
                    true
                }
            })
            .map(|o| o.meta.clone())
            .collect();
        items.sort_by(|a, b| a.id.cmp(&b.id));

        let page_size = inner.page_size_override.unwrap_or(1000);
        let start = params
            .get("pageToken")
            .and_then(|s| s.parse::<usize>().ok())
            .unwrap_or(0);
        let slice_end = (start + page_size).min(items.len());
        let page: Vec<serde_json::Value> = items[start..slice_end].iter().map(meta_to_json).collect();
        let next = if slice_end < items.len() {
            Some(slice_end.to_string())
        } else {
            None
        };
        json_response(
            StatusCode::OK,
            serde_json::json!({
                "files": page,
                "nextPageToken": next,
            }),
        )
    }

    async fn fake_get_file(
        State(state): State<FakeAppState>,
        headers: HeaderMap,
        AxumPath(id): AxumPath<String>,
        Query(params): Query<HashMap<String, String>>,
    ) -> Response {
        if let Err(resp) = check_bearer(&state, &headers).await {
            return resp;
        }
        let inner = state.inner.lock().await;
        let Some(obj) = inner.files.get(&id) else {
            return json_response(StatusCode::NOT_FOUND, serde_json::json!({ "error": "not_found" }));
        };
        if params.get("alt").map(String::as_str) == Some("media") {
            return Response::builder()
                .status(StatusCode::OK)
                .header("content-type", "application/octet-stream")
                .header("content-length", obj.bytes.len().to_string())
                .body(axum::body::Body::from(obj.bytes.clone()))
                .unwrap();
        }
        json_response(StatusCode::OK, meta_to_json(&obj.meta))
    }

    async fn fake_delete_file(
        State(state): State<FakeAppState>,
        headers: HeaderMap,
        AxumPath(id): AxumPath<String>,
    ) -> Response {
        if let Err(resp) = check_bearer(&state, &headers).await {
            return resp;
        }
        state.inner.lock().await.files.remove(&id);
        Response::builder()
            .status(StatusCode::NO_CONTENT)
            .body(axum::body::Body::empty())
            .unwrap()
    }

    fn parse_multipart_related(content_type: &str, body: &[u8]) -> (String, String, Vec<u8>) {
        let boundary = content_type
            .split("boundary=")
            .nth(1)
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .trim();
        let delim = format!("--{boundary}").into_bytes();
        let mut parts = Vec::new();
        let mut pos = 0;
        while let Some(rel) = body[pos..]
            .windows(delim.len())
            .position(|w| w == delim.as_slice())
        {
            let start = pos + rel + delim.len();
            if body[start..].starts_with(b"--") {
                break;
            }
            let after_crlf = if body[start..].starts_with(b"\r\n") {
                start + 2
            } else {
                start
            };
            let next_rel = body[after_crlf..]
                .windows(delim.len())
                .position(|w| w == delim.as_slice())
                .unwrap();
            let part = &body[after_crlf..after_crlf + next_rel];
            let trimmed = part.strip_suffix(b"\r\n").unwrap_or(part);
            parts.push(trimmed);
            pos = after_crlf + next_rel;
        }
        let meta_part = parts[0];
        let meta_body_idx = meta_part.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
        let meta_json: serde_json::Value = serde_json::from_slice(&meta_part[meta_body_idx..]).unwrap();
        let name = meta_json["name"].as_str().unwrap().to_string();
        let parent = meta_json["parents"]
            .as_array()
            .and_then(|arr| arr.first())
            .and_then(|v| v.as_str())
            .unwrap_or("root")
            .to_string();

        let data_part = parts[1];
        let data_body_idx = data_part.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
        (name, parent, data_part[data_body_idx..].to_vec())
    }

    async fn fake_upload_create(
        State(state): State<FakeAppState>,
        headers: HeaderMap,
        Query(params): Query<HashMap<String, String>>,
        body: Bytes,
    ) -> Response {
        if let Err(resp) = check_bearer(&state, &headers).await {
            return resp;
        }
        let upload_type = params.get("uploadType").map(String::as_str).unwrap_or("");
        if upload_type == "resumable" {
            let meta_json: serde_json::Value = serde_json::from_slice(&body).unwrap();
            let name = meta_json["name"].as_str().unwrap().to_string();
            let parent_id = meta_json["parents"]
                .as_array()
                .and_then(|arr| arr.first())
                .and_then(|v| v.as_str())
                .unwrap_or("root")
                .to_string();
            let space = if parent_id == "appDataFolder" {
                "appDataFolder"
            } else {
                "drive"
            }
            .to_string();
            let sid = Uuid::new_v4().simple().to_string();
            state.inner.lock().await.resumable_pending.insert(
                sid.clone(),
                PendingResumable {
                    existing_id: None,
                    name,
                    parent_id,
                    space,
                    buffer: Vec::new(),
                },
            );
            let loc = format!("{}/upload/resumable/{sid}", state.base_url);
            return Response::builder()
                .status(StatusCode::OK)
                .header("location", loc)
                .body(axum::body::Body::empty())
                .unwrap();
        }
        let ct = headers
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        let (name, parent_id, data) = parse_multipart_related(ct, &body);
        let space = if parent_id == "appDataFolder" {
            "appDataFolder"
        } else {
            "drive"
        }
        .to_string();
        let mut inner = state.inner.lock().await;
        let id = format!("f-{}", inner.next_id);
        inner.next_id += 1;
        let rev = inner.next_rev;
        inner.next_rev += 1;
        let meta = make_meta(
            id.clone(),
            name,
            Some("application/octet-stream".to_string()),
            1,
            rev,
            &data,
        );
        inner.files.insert(
            id,
            StoredDriveObj {
                meta: meta.clone(),
                bytes: data,
                parent_id,
                space,
            },
        );
        json_response(StatusCode::OK, meta_to_json(&meta))
    }

    async fn fake_upload_update(
        State(state): State<FakeAppState>,
        headers: HeaderMap,
        AxumPath(id): AxumPath<String>,
        Query(params): Query<HashMap<String, String>>,
        body: Bytes,
    ) -> Response {
        if let Err(resp) = check_bearer(&state, &headers).await {
            return resp;
        }
        let upload_type = params.get("uploadType").map(String::as_str).unwrap_or("");
        if upload_type == "resumable" {
            let mut inner = state.inner.lock().await;
            let Some(existing) = inner.files.get(&id) else {
                return json_response(StatusCode::NOT_FOUND, serde_json::json!({ "error": "not_found" }));
            };
            let name = existing.meta.name.clone();
            let parent_id = existing.parent_id.clone();
            let space = existing.space.clone();
            let sid = Uuid::new_v4().simple().to_string();
            inner.resumable_pending.insert(
                sid.clone(),
                PendingResumable {
                    existing_id: Some(id),
                    name,
                    parent_id,
                    space,
                    buffer: Vec::new(),
                },
            );
            let loc = format!("{}/upload/resumable/{sid}", state.base_url);
            return Response::builder()
                .status(StatusCode::OK)
                .header("location", loc)
                .body(axum::body::Body::empty())
                .unwrap();
        }
        let mut inner = state.inner.lock().await;
        let Some(existing) = inner.files.get(&id) else {
            return json_response(StatusCode::NOT_FOUND, serde_json::json!({ "error": "not_found" }));
        };
        let next_ver = parse_drive_version(&existing.meta) + 1;
        let name = existing.meta.name.clone();
        let parent_id = existing.parent_id.clone();
        let space = existing.space.clone();
        let rev = inner.next_rev;
        inner.next_rev += 1;
        let meta = make_meta(
            id.clone(),
            name,
            Some("application/octet-stream".to_string()),
            next_ver,
            rev,
            &body,
        );
        inner.files.insert(
            id,
            StoredDriveObj {
                meta: meta.clone(),
                bytes: body.to_vec(),
                parent_id,
                space,
            },
        );
        json_response(StatusCode::OK, meta_to_json(&meta))
    }

    async fn fake_resumable_put(
        State(state): State<FakeAppState>,
        headers: HeaderMap,
        AxumPath(sid): AxumPath<String>,
        body: Bytes,
    ) -> Response {
        if let Err(resp) = check_bearer(&state, &headers).await {
            return resp;
        }
        let mut inner = state.inner.lock().await;
        inner.resumable_chunks += 1;

        if let Some(range_raw) = headers.get("content-range").and_then(|v| v.to_str().ok()) {
            // Format: "bytes start-end/total"
            let rest = range_raw.trim().strip_prefix("bytes ").unwrap_or("");
            let (span, total_str) = rest.split_once('/').unwrap_or(("0-0", "0"));
            let (start_str, end_str) = span.split_once('-').unwrap_or(("0", "0"));
            let start: usize = start_str.parse().unwrap_or(0);
            let end: usize = end_str.parse().unwrap_or(0);
            let total: usize = total_str.parse().unwrap_or(0);

            let Some(pending) = inner.resumable_pending.get_mut(&sid) else {
                return json_response(StatusCode::NOT_FOUND, serde_json::json!({ "error": "not_found" }));
            };
            if pending.buffer.len() < start {
                pending.buffer.resize(start, 0);
            }
            if pending.buffer.len() == start {
                pending.buffer.extend_from_slice(&body);
            } else {
                let end_idx = start + body.len();
                if pending.buffer.len() < end_idx {
                    pending.buffer.resize(end_idx, 0);
                }
                pending.buffer[start..end_idx].copy_from_slice(&body);
            }

            if end + 1 < total {
                return Response::builder()
                    .status(StatusCode::PERMANENT_REDIRECT)
                    .body(axum::body::Body::empty())
                    .unwrap();
            }
        } else if let Some(pending) = inner.resumable_pending.get_mut(&sid) {
            pending.buffer = body.to_vec();
        }

        let Some(pending) = inner.resumable_pending.remove(&sid) else {
            return json_response(StatusCode::NOT_FOUND, serde_json::json!({ "error": "not_found" }));
        };
        inner.resumable_uploads += 1;
        let (id, next_ver) = match pending.existing_id {
            Some(eid) => {
                let v = inner
                    .files
                    .get(&eid)
                    .map(|o| parse_drive_version(&o.meta) + 1)
                    .unwrap_or(1);
                (eid, v)
            }
            None => {
                let nid = format!("f-{}", inner.next_id);
                inner.next_id += 1;
                (nid, 1)
            }
        };
        let rev = inner.next_rev;
        inner.next_rev += 1;
        let meta = make_meta(
            id.clone(),
            pending.name,
            Some("application/octet-stream".to_string()),
            next_ver,
            rev,
            &pending.buffer,
        );
        inner.files.insert(
            id,
            StoredDriveObj {
                meta: meta.clone(),
                bytes: pending.buffer,
                parent_id: pending.parent_id,
                space: pending.space,
            },
        );
        Json(meta_to_json(&meta)).into_response()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::test_support::FakeDriveServer;
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn credential_resolution_prefers_custom_then_kyaru_env_then_hoshi_env_then_bundled() {
        let mut stored = StoredGoogleDriveAuth::default();
        let (c0, s0) = resolve_oauth_credentials_with_env(&stored, |_| None, None, None);
        assert!(c0.is_none());
        assert_eq!(s0, GoogleDriveCredentialSource::None);

        let (c1, s1) = resolve_oauth_credentials_with_env(
            &stored,
            |_| None,
            Some("bundled-id"),
            Some("bundled-sec"),
        );
        assert_eq!(c1.unwrap(), ("bundled-id".into(), "bundled-sec".into()));
        assert_eq!(s1, GoogleDriveCredentialSource::Bundled);

        let (c2, s2) = resolve_oauth_credentials_with_env(
            &stored,
            |k| match k {
                "HOSHI_GOOGLE_CLIENT_ID" => Some("hoshi-id".into()),
                "HOSHI_GOOGLE_CLIENT_SECRET" => Some("hoshi-sec".into()),
                _ => None,
            },
            Some("bundled-id"),
            Some("bundled-sec"),
        );
        assert_eq!(c2.unwrap(), ("hoshi-id".into(), "hoshi-sec".into()));
        assert_eq!(s2, GoogleDriveCredentialSource::Env);

        let (c3, s3) = resolve_oauth_credentials_with_env(
            &stored,
            |k| match k {
                "KYARU_GOOGLE_CLIENT_ID" => Some("kyaru-id".into()),
                "KYARU_GOOGLE_CLIENT_SECRET" => Some("kyaru-sec".into()),
                "HOSHI_GOOGLE_CLIENT_ID" => Some("hoshi-id".into()),
                _ => None,
            },
            Some("bundled-id"),
            Some("bundled-sec"),
        );
        assert_eq!(c3.unwrap(), ("kyaru-id".into(), "kyaru-sec".into()));
        assert_eq!(s3, GoogleDriveCredentialSource::Env);

        stored.custom_client_id = "custom-id".into();
        stored.custom_client_secret = "custom-sec".into();
        let (c4, s4) = resolve_oauth_credentials_with_env(
            &stored,
            |k| match k {
                "KYARU_GOOGLE_CLIENT_ID" => Some("kyaru-id".into()),
                _ => None,
            },
            Some("bundled-id"),
            Some("bundled-sec"),
        );
        assert_eq!(c4.unwrap(), ("custom-id".into(), "custom-sec".into()));
        assert_eq!(s4, GoogleDriveCredentialSource::Custom);
    }

    #[tokio::test]
    async fn loopback_oauth_pkce_flow_requests_drive_file_scope_persists_0600_and_disconnect_revokes() {
        let server = FakeDriveServer::start().await;
        let dir = tempdir().unwrap();
        let auth_path = dir.path().join("sync").join("google_drive_auth.json");
        update_oauth_config(
            &auth_path,
            &GoogleDriveOAuthConfigUpdate {
                client_id: "test-client".into(),
                client_secret: Some("test-secret".into()),
            },
        )
        .unwrap();

        let runtime = Arc::new(Mutex::new(GoogleDriveAuthRuntime::default()));
        let cb_client = Client::builder().no_proxy().build().unwrap();

        // 1. Bad state fails cleanly and scope is narrow drive.file + openid email profile.
        let started1 = start_auth_flow(
            auth_path.clone(),
            runtime.clone(),
            server.endpoints.clone(),
            false,
        )
        .await
        .unwrap();
        let parsed1 = Url::parse(&started1.auth_url).unwrap();
        let params1: HashMap<String, String> = parsed1.query_pairs().into_owned().collect();
        assert_eq!(params1.get("scope").map(String::as_str), Some(DRIVE_SYNC_SCOPES));
        assert_eq!(
            params1.get("code_challenge_method").map(String::as_str),
            Some("S256")
        );
        let bad_resp = cb_client
            .get(format!("{}?code=abc&state=wrong-state", started1.redirect_uri))
            .send()
            .await
            .unwrap();
        assert_eq!(bad_resp.status(), ReqwestStatus::BAD_REQUEST);
        {
            let rt = runtime.lock().await;
            assert_eq!(rt.flow_state, GoogleDriveAuthFlowState::Error);
            assert!(rt.flow_error.as_deref().unwrap_or("").contains("mismatch"));
        }

        // 2. Valid callback exchanges tokens, fetches user email, writes 0600 file.
        let started2 = start_auth_flow(
            auth_path.clone(),
            runtime.clone(),
            server.endpoints.clone(),
            false,
        )
        .await
        .unwrap();
        let parsed2 = Url::parse(&started2.auth_url).unwrap();
        let valid_state = parsed2
            .query_pairs()
            .find(|(k, _)| k == "state")
            .unwrap()
            .1
            .to_string();
        let ok_resp = cb_client
            .get(format!(
                "{}?code=auth-code-123&state={valid_state}",
                started2.redirect_uri
            ))
            .send()
            .await
            .unwrap();
        assert_eq!(ok_resp.status(), ReqwestStatus::OK);

        let rt = runtime.lock().await;
        let status = build_auth_status(&auth_path, &rt);
        drop(rt);
        assert!(status.connected);
        assert!(status.hoshi_drive_scope_granted);
        assert_eq!(status.auth_flow_state, GoogleDriveAuthFlowState::Succeeded);
        assert_eq!(status.account_email.as_deref(), Some("kyaru.user@gmail.com"));
        assert_eq!(status.account_name.as_deref(), Some("Kyaru User"));
        assert!(status.has_custom_client_secret);

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&auth_path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }

        // 3. Disconnect revokes token and clears session while preserving custom client creds.
        disconnect(&auth_path, &runtime, &server.endpoints)
            .await
            .unwrap();
        assert_eq!(server.revoked_tokens().await, vec!["oauth-refresh-1".to_string()]);
        let after = build_auth_status(&auth_path, &*runtime.lock().await);
        assert!(!after.connected);
        assert!(!after.hoshi_drive_scope_granted);
        assert_eq!(after.custom_client_id, "test-client");
        assert!(after.has_custom_client_secret);
    }

    #[tokio::test]
    async fn google_drive_transport_creates_kyaru_sync_folders_and_enforces_cas_resumable_and_streaming() {
        let server = FakeDriveServer::start().await;
        server.set_page_size_override(1).await;
        server.set_reject_appdata_403(true).await; // Simulate drive.file-only token
        let dir = tempdir().unwrap();
        let auth_path = dir.path().join("google_drive_auth.json");
        let future_exp = Utc::now().timestamp_millis() + 3_600_000;
        server.seed_auth_file(&auth_path, future_exp).await;

        let transport = GoogleDriveTransport::from_auth_path_with_options(
            auth_path,
            server.endpoints.clone(),
            "default",
            16, // exercise resumable bytes upload
            12, // exercise multi-chunk streaming upload
        )
        .unwrap();

        let etag1 = transport
            .put_bytes_cas(SyncNamespace::State, "manifest.json", br#"{"gen":1}"#, None)
            .await
            .unwrap();
        let folders = server.list_folder_names().await;
        assert!(folders.contains(&"Kyaru Sync".to_string()));
        assert!(folders.contains(&"default".to_string()));
        assert!(folders.contains(&"state".to_string()));

        assert!(matches!(
            transport
                .put_bytes_cas(SyncNamespace::State, "manifest.json", br#"{"gen":2}"#, None)
                .await,
            Err(SyncError::LostRace)
        ));
        assert!(matches!(
            transport
                .put_bytes_cas(
                    SyncNamespace::State,
                    "manifest.json",
                    br#"{"gen":2}"#,
                    Some("wrong-etag")
                )
                .await,
            Err(SyncError::LostRace)
        ));

        let etag2 = transport
            .put_bytes_cas(
                SyncNamespace::State,
                "manifest.json",
                br#"{"gen":2}"#,
                Some(&etag1),
            )
            .await
            .unwrap();
        assert_ne!(etag1, etag2);

        // Payload > 16 bytes triggers resumable upload path.
        let large = b"0123456789abcdefghijklmnopqrstuvwxyz";
        transport
            .put_bytes_cas(
                SyncNamespace::State,
                "snapshot-abc.json.gz",
                large,
                None,
            )
            .await
            .unwrap();
        assert_eq!(server.resumable_uploads().await, 1);

        // Paginated list returns both keys cleanly even when appDataFolder returns 403.
        let files = transport.list_objects(SyncNamespace::State).await.unwrap();
        assert_eq!(files.len(), 2);
        assert_eq!(files[0].key, "manifest.json");
        assert_eq!(files[1].key, "snapshot-abc.json.gz");

        let (got, got_etag) = transport
            .get_bytes(SyncNamespace::State, "manifest.json")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(got, br#"{"gen":2}"#);
        assert_eq!(got_etag, etag2);

        // Multi-chunk resumable streaming upload & streaming SHA-256 download in Media namespace.
        let media_payload = b"EPUB-STREAMING-PAYLOAD-WITH-MULTIPLE-CHUNKS-1234567890";
        let media_sha = hex::encode(Sha256::digest(media_payload));
        let src_file = dir.path().join("book.epub");
        fs::write(&src_file, media_payload).unwrap();

        let up_prog = Arc::new(AtomicU64::new(0));
        let up_prog_cb = up_prog.clone();
        transport
            .upload_file(
                SyncNamespace::Media,
                &format!("{media_sha}.epub"),
                &src_file,
                Some(Arc::new(move |done, _| {
                    up_prog_cb.store(done, Ordering::SeqCst);
                })),
            )
            .await
            .unwrap();
        assert_eq!(up_prog.load(Ordering::SeqCst), media_payload.len() as u64);
        assert!(server.resumable_chunks().await >= 5);

        // Corrupt expected SHA must be rejected and leave no destination file.
        let bad_dst = dir.path().join("corrupt.epub");
        let bad_res = transport
            .download_file(
                SyncNamespace::Media,
                &format!("{media_sha}.epub"),
                &bad_dst,
                Some("0000000000000000000000000000000000000000000000000000000000000000"),
                None,
            )
            .await;
        assert!(matches!(bad_res, Err(SyncError::CorruptPayload(_))));
        assert!(!bad_dst.exists());

        // Valid download streams and atomically commits file.
        let good_dst = dir.path().join("downloaded.epub");
        let dl_prog = Arc::new(AtomicU64::new(0));
        let dl_prog_cb = dl_prog.clone();
        let n = transport
            .download_file(
                SyncNamespace::Media,
                &format!("{media_sha}.epub"),
                &good_dst,
                Some(&media_sha),
                Some(Arc::new(move |done, _| {
                    dl_prog_cb.store(done, Ordering::SeqCst);
                })),
            )
            .await
            .unwrap();
        assert_eq!(n, media_payload.len() as u64);
        assert_eq!(dl_prog.load(Ordering::SeqCst), media_payload.len() as u64);
        assert_eq!(fs::read(&good_dst).unwrap(), media_payload);

        transport
            .delete_object(SyncNamespace::State, "manifest.json")
            .await
            .unwrap();
        assert!(transport
            .get_bytes(SyncNamespace::State, "manifest.json")
            .await
            .unwrap()
            .is_none());
    }

    #[tokio::test]
    async fn google_drive_transport_reads_legacy_appdata_and_migrates_to_kyaru_sync_on_push() {
        let server = FakeDriveServer::start().await;
        let dir = tempdir().unwrap();
        let auth_path = dir.path().join("google_drive_auth.json");
        let future_exp = Utc::now().timestamp_millis() + 3_600_000;
        server.seed_auth_file(&auth_path, future_exp).await;

        let legacy_etag = server
            .seed_legacy_appdata_file("kyaru-manifest-default.json", br#"{"gen":1}"#)
            .await;
        server
            .seed_legacy_appdata_file("kyaru-blob-deadbeef", b"cover-bytes")
            .await;

        let transport =
            GoogleDriveTransport::from_auth_path(auth_path, server.endpoints.clone()).unwrap();

        // Reads seamlessly from legacy appDataFolder before Kyaru Sync/ exists.
        let (manifest_bytes, got_etag) = transport
            .get_bytes(SyncNamespace::State, "manifest.json")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(manifest_bytes, br#"{"gen":1}"#);
        assert_eq!(got_etag, legacy_etag);

        let (cover_bytes, _) = transport
            .get_bytes(SyncNamespace::Covers, "deadbeef")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(cover_bytes, b"cover-bytes");

        // Next CAS push migrates manifest cleanly into visible `Kyaru Sync/default/state/manifest.json`.
        let next_etag = transport
            .put_bytes_cas(
                SyncNamespace::State,
                "manifest.json",
                br#"{"gen":2}"#,
                Some(&legacy_etag),
            )
            .await
            .unwrap();
        assert_ne!(next_etag, legacy_etag);
        assert!(server.list_folder_names().await.contains(&"Kyaru Sync".to_string()));

        // Subsequent reads return migrated Kyaru Sync/ file even if appDataFolder is now 403.
        server.set_reject_appdata_403(true).await;
        let (migrated, _) = transport
            .get_bytes(SyncNamespace::State, "manifest.json")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(migrated, br#"{"gen":2}"#);
    }

    #[tokio::test]
    async fn google_drive_transport_refreshes_expired_token_and_retries_401() {
        let server = FakeDriveServer::start().await;
        let dir = tempdir().unwrap();
        let auth_path = dir.path().join("google_drive_auth.json");
        // Expired token triggers proactive refresh before first Drive request.
        server
            .seed_auth_file(&auth_path, Utc::now().timestamp_millis() - 5_000)
            .await;

        let transport =
            GoogleDriveTransport::from_auth_path(auth_path.clone(), server.endpoints.clone())
                .unwrap();
        assert!(transport
            .list_objects(SyncNamespace::State)
            .await
            .unwrap()
            .is_empty());
        assert_eq!(server.token_refresh_count().await, 1);
        assert_eq!(
            load_stored_auth(&auth_path).access_token,
            "refreshed-access-1"
        );

        // Forced 401 triggers transparent refresh + retry.
        server.force_next_401().await;
        assert!(transport
            .list_objects(SyncNamespace::State)
            .await
            .unwrap()
            .is_empty());
        assert_eq!(server.token_refresh_count().await, 2);
        assert_eq!(
            load_stored_auth(&auth_path).access_token,
            "refreshed-access-2"
        );
    }

    #[test]
    fn extracts_oauth_project_id_prefix_from_google_client_id() {
        assert_eq!(
            extract_oauth_project_id("123456789012-abcxyz.apps.googleusercontent.com"),
            Some("123456789012".to_string())
        );
        assert_eq!(
            extract_oauth_project_id("  9876543210-def.apps.googleusercontent.com  "),
            Some("9876543210".to_string())
        );
        assert_eq!(extract_oauth_project_id(""), None);
        assert_eq!(extract_oauth_project_id("   "), None);
        assert_eq!(extract_oauth_project_id("-missing-prefix"), None);

        let dir = tempdir().unwrap();
        let auth_path = dir.path().join("google_drive_auth.json");
        update_oauth_config(
            &auth_path,
            &GoogleDriveOAuthConfigUpdate {
                client_id: "123456789012-abc.apps.googleusercontent.com".into(),
                client_secret: None,
            },
        )
        .unwrap();
        let rt = GoogleDriveAuthRuntime::default();
        let status = build_auth_status(&auth_path, &rt);
        assert_eq!(status.oauth_project_id.as_deref(), Some("123456789012"));
    }
}

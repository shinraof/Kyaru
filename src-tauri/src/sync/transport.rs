use futures_util::future::BoxFuture;
use serde::Serialize;

use crate::db::DbError;

pub type SyncFuture<'a, T> = BoxFuture<'a, Result<T, SyncError>>;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteFileMeta {
    pub key: String,
    pub size_bytes: u64,
    pub etag: Option<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum SyncError {
    #[error("Remote state changed concurrently (CAS race lost)")]
    LostRace,

    #[error(
        "Remote sync protocol v{found} is newer than supported v{supported}; upgrade Kyaru"
    )]
    IncompatibleVersion { found: u32, supported: u32 },

    #[error(
        "Remote database schema v{found} is newer than supported v{supported}; upgrade Kyaru"
    )]
    IncompatibleDbSchema { found: u32, supported: u32 },

    #[error("Transport error: {0}")]
    Transport(String),

    #[error("Validation error: {0}")]
    Validation(String),

    #[error("Corrupt remote payload: {0}")]
    CorruptPayload(String),

    #[error("Database error: {0}")]
    Db(#[from] DbError),
}

impl Serialize for SyncError {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        serializer.serialize_str(&self.to_string())
    }
}

impl From<std::io::Error> for SyncError {
    fn from(err: std::io::Error) -> Self {
        Self::Transport(err.to_string())
    }
}

pub trait SyncTransport: Send + Sync {
    fn list_files<'a>(&'a self, prefix: &'a str) -> SyncFuture<'a, Vec<RemoteFileMeta>>;

    fn get_bytes<'a>(&'a self, key: &'a str) -> SyncFuture<'a, Option<(Vec<u8>, String)>>;

    fn put_bytes_cas<'a>(
        &'a self,
        key: &'a str,
        bytes: &'a [u8],
        expected_etag: Option<&'a str>,
    ) -> SyncFuture<'a, String>;

    fn delete_file<'a>(&'a self, key: &'a str) -> SyncFuture<'a, ()>;
}

pub fn validate_object_key(key: &str) -> Result<&str, SyncError> {
    let trimmed = key.trim();
    if trimmed.is_empty() || trimmed.len() > 200 {
        return Err(SyncError::Validation(format!(
            "Invalid sync object key '{key}'"
        )));
    }
    if trimmed.starts_with('.') || trimmed.contains("..") {
        return Err(SyncError::Validation(format!(
            "Unsafe sync object key '{key}'"
        )));
    }
    if !trimmed
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
    {
        return Err(SyncError::Validation(format!(
            "Sync object key '{key}' must be a single safe filename segment"
        )));
    }
    Ok(trimmed)
}

pub fn validate_list_prefix(prefix: &str) -> Result<&str, SyncError> {
    let trimmed = prefix.trim();
    if trimmed.is_empty() {
        return Ok("");
    }
    if trimmed.len() > 128
        || trimmed.starts_with('.')
        || trimmed.contains("..")
        || !trimmed
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
    {
        return Err(SyncError::Validation(format!(
            "Invalid sync list prefix '{prefix}'"
        )));
    }
    Ok(trimmed)
}

pub fn normalize_etag(raw: &str) -> String {
    let mut s = raw.trim();
    if let Some(rest) = s.strip_prefix("W/").or_else(|| s.strip_prefix("w/")) {
        s = rest.trim();
    }
    s.trim_matches('"').to_string()
}

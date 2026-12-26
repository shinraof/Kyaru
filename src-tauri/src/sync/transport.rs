use std::path::Path;
use std::sync::Arc;

use futures_util::future::BoxFuture;
use serde::{Deserialize, Serialize};

use crate::db::DbError;

pub type SyncFuture<'a, T> = BoxFuture<'a, Result<T, SyncError>>;
pub type ProgressCallback = Arc<dyn Fn(u64, u64) + Send + Sync>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SyncNamespace {
    State,
    Events,
    Covers,
    Media,
}

impl SyncNamespace {
    pub fn as_dir_name(self) -> &'static str {
        match self {
            Self::State => "state",
            Self::Events => "events",
            Self::Covers => "covers",
            Self::Media => "media",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SyncProviderKind {
    #[default]
    Disabled,
    LocalFolder,
    GoogleDrive,
}

pub type SyncTransportKind = SyncProviderKind;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncTransferProgress {
    pub unit_uid: Option<String>,
    pub sha256: String,
    pub bytes_transferred: u64,
    pub total_bytes: u64,
}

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
    fn list_objects<'a>(&'a self, ns: SyncNamespace) -> SyncFuture<'a, Vec<RemoteFileMeta>>;

    fn get_bytes<'a>(
        &'a self,
        ns: SyncNamespace,
        key: &'a str,
    ) -> SyncFuture<'a, Option<(Vec<u8>, String)>>;

    fn put_bytes_cas<'a>(
        &'a self,
        ns: SyncNamespace,
        key: &'a str,
        bytes: &'a [u8],
        expected_version: Option<&'a str>,
    ) -> SyncFuture<'a, String>;

    fn delete_object<'a>(&'a self, ns: SyncNamespace, key: &'a str) -> SyncFuture<'a, ()>;

    fn upload_file<'a>(
        &'a self,
        ns: SyncNamespace,
        key: &'a str,
        local_path: &'a Path,
        progress_cb: Option<ProgressCallback>,
    ) -> SyncFuture<'a, String>;

    fn download_file<'a>(
        &'a self,
        ns: SyncNamespace,
        key: &'a str,
        dest_path: &'a Path,
        expected_sha256: Option<&'a str>,
        progress_cb: Option<ProgressCallback>,
    ) -> SyncFuture<'a, u64>;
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

pub fn normalize_etag(raw: &str) -> String {
    let mut s = raw.trim();
    if let Some(rest) = s.strip_prefix("W/").or_else(|| s.strip_prefix("w/")) {
        s = rest.trim();
    }
    s.trim_matches('"').to_string()
}

/// Maps a namespaced `(ns, key)` pair to its pre-refactor flat filename (for read/migration fallback).
pub fn legacy_flat_key(profile_id: &str, ns: SyncNamespace, key: &str) -> Option<String> {
    match ns {
        SyncNamespace::State => {
            if key == "manifest.json" {
                Some(format!("kyaru-manifest-{profile_id}.json"))
            } else if key.starts_with("snapshot-") {
                Some(format!("kyaru-{key}"))
            } else {
                None
            }
        }
        SyncNamespace::Events => {
            if key.ends_with(".json.gz") && !key.starts_with("kyaru-events-") {
                Some(format!("kyaru-events-{key}"))
            } else {
                None
            }
        }
        SyncNamespace::Covers => {
            if !key.starts_with("kyaru-blob-") {
                Some(format!("kyaru-blob-{key}"))
            } else {
                None
            }
        }
        SyncNamespace::Media => None,
    }
}

/// Normalizes a pre-refactor flat filename back into a namespaced key for `ns`, if it belongs to `ns`.
pub fn normalize_legacy_flat_name(
    profile_id: &str,
    ns: SyncNamespace,
    file_name: &str,
) -> Option<String> {
    match ns {
        SyncNamespace::State => {
            let expected_manifest = format!("kyaru-manifest-{profile_id}.json");
            if file_name == expected_manifest || file_name == "manifest.json" {
                Some("manifest.json".to_string())
            } else if let Some(rest) = file_name.strip_prefix("kyaru-snapshot-") {
                Some(format!("snapshot-{rest}"))
            } else if file_name.starts_with("snapshot-") {
                Some(file_name.to_string())
            } else {
                None
            }
        }
        SyncNamespace::Events => {
            if let Some(rest) = file_name.strip_prefix("kyaru-events-") {
                Some(rest.to_string())
            } else if file_name.ends_with(".json.gz")
                && !file_name.starts_with("snapshot-")
                && !file_name.starts_with("kyaru-")
            {
                Some(file_name.to_string())
            } else {
                None
            }
        }
        SyncNamespace::Covers => file_name
            .strip_prefix("kyaru-blob-")
            .map(ToString::to_string),
        SyncNamespace::Media => None,
    }
}

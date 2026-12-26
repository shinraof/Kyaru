use std::path::Path;
use std::time::Duration;

use futures_util::stream::StreamExt;
use reqwest::header::{AUTHORIZATION, CONTENT_LENGTH, CONTENT_TYPE, ETAG, IF_MATCH};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use uuid::Uuid;

use crate::sync::transport::{
    normalize_etag, validate_object_key, ProgressCallback, RemoteFileMeta, SyncError, SyncFuture,
    SyncNamespace, SyncTransport,
};

use super::tls::{build_pinned_http_client, build_pinned_streaming_client};

/// `SyncTransport` implementation backed by a paired Kyaru Connect Host over cert-pinned HTTPS.
/// Reuses 100% of `SyncController`'s 3-way merge, chunking, cover staging, and media reconciliation.
#[derive(Clone)]
pub struct PeerSyncTransport {
    base_url: String,
    bearer_token: String,
    api_client: reqwest::Client,
    stream_client: reqwest::Client,
}

impl PeerSyncTransport {
    pub fn new(
        base_url: impl Into<String>,
        cert_fingerprint: &str,
        bearer_token: impl Into<String>,
    ) -> Result<Self, SyncError> {
        let base_url = base_url.into().trim_end_matches('/').to_string();
        let api_client = build_pinned_http_client(cert_fingerprint, Duration::from_secs(60))
            .map_err(SyncError::Transport)?;
        let stream_client =
            build_pinned_streaming_client(cert_fingerprint).map_err(SyncError::Transport)?;
        Ok(Self {
            base_url,
            bearer_token: bearer_token.into(),
            api_client,
            stream_client,
        })
    }

    fn auth_header(&self) -> String {
        format!("Bearer {}", self.bearer_token)
    }

    fn ns_url(&self, ns: SyncNamespace) -> String {
        format!("{}/connect/v1/sync/{}", self.base_url, ns.as_dir_name())
    }

    fn object_url(&self, ns: SyncNamespace, key: &str) -> String {
        format!(
            "{}/connect/v1/sync/{}/{}",
            self.base_url,
            ns.as_dir_name(),
            key
        )
    }
}

#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct WireRemoteFileMeta {
    key: String,
    size_bytes: u64,
    etag: Option<String>,
}

impl SyncTransport for PeerSyncTransport {
    fn list_objects<'a>(&'a self, ns: SyncNamespace) -> SyncFuture<'a, Vec<RemoteFileMeta>> {
        Box::pin(async move {
            let resp = self
                .api_client
                .get(self.ns_url(ns))
                .header(AUTHORIZATION, self.auth_header())
                .send()
                .await
                .map_err(|e| SyncError::Transport(format!("Connect list failed: {e}")))?;

            if resp.status() == reqwest::StatusCode::UNAUTHORIZED {
                return Err(SyncError::Transport(
                    "Kyaru Connect authorization rejected (device may have been revoked)".into(),
                ));
            }
            if !resp.status().is_success() {
                let status = resp.status();
                let txt = resp.text().await.unwrap_or_default();
                return Err(SyncError::Transport(format!(
                    "Connect list failed with HTTP {status}: {txt}"
                )));
            }
            let bytes = resp
                .bytes()
                .await
                .map_err(|e| SyncError::Transport(format!("Read list body: {e}")))?;
            let items: Vec<WireRemoteFileMeta> = serde_json::from_slice(&bytes)
                .map_err(|e| SyncError::CorruptPayload(format!("Invalid list JSON: {e}")))?;
            Ok(items
                .into_iter()
                .map(|m| RemoteFileMeta {
                    key: m.key,
                    size_bytes: m.size_bytes,
                    etag: m.etag,
                })
                .collect())
        })
    }

    fn get_bytes<'a>(
        &'a self,
        ns: SyncNamespace,
        key: &'a str,
    ) -> SyncFuture<'a, Option<(Vec<u8>, String)>> {
        Box::pin(async move {
            let safe_key = validate_object_key(key)?;
            let resp = self
                .api_client
                .get(self.object_url(ns, safe_key))
                .header(AUTHORIZATION, self.auth_header())
                .send()
                .await
                .map_err(|e| SyncError::Transport(format!("Connect GET failed: {e}")))?;

            if resp.status() == reqwest::StatusCode::NOT_FOUND {
                return Ok(None);
            }
            if resp.status() == reqwest::StatusCode::UNAUTHORIZED {
                return Err(SyncError::Transport(
                    "Kyaru Connect authorization rejected (device may have been revoked)".into(),
                ));
            }
            if !resp.status().is_success() {
                let status = resp.status();
                let txt = resp.text().await.unwrap_or_default();
                return Err(SyncError::Transport(format!(
                    "Connect GET '{safe_key}' failed with HTTP {status}: {txt}"
                )));
            }
            let etag = resp
                .headers()
                .get(ETAG)
                .and_then(|v| v.to_str().ok())
                .map(normalize_etag)
                .unwrap_or_default();
            let bytes = resp
                .bytes()
                .await
                .map_err(|e| SyncError::Transport(format!("Read body failed: {e}")))?
                .to_vec();
            let final_etag = if etag.is_empty() {
                hex::encode(Sha256::digest(&bytes))
            } else {
                etag
            };
            Ok(Some((bytes, final_etag)))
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
            let safe_key = validate_object_key(key)?;
            let mut req = self
                .api_client
                .put(self.object_url(ns, safe_key))
                .header(AUTHORIZATION, self.auth_header())
                .header(CONTENT_TYPE, "application/octet-stream");
            if let Some(exp) = expected_version {
                req = req.header(IF_MATCH, format!("\"{}\"", normalize_etag(exp)));
            }
            let resp = req
                .body(bytes.to_vec())
                .send()
                .await
                .map_err(|e| SyncError::Transport(format!("Connect PUT failed: {e}")))?;

            if resp.status() == reqwest::StatusCode::PRECONDITION_FAILED {
                return Err(SyncError::LostRace);
            }
            if resp.status() == reqwest::StatusCode::UNAUTHORIZED {
                return Err(SyncError::Transport(
                    "Kyaru Connect authorization rejected (device may have been revoked)".into(),
                ));
            }
            if !resp.status().is_success() {
                let status = resp.status();
                let txt = resp.text().await.unwrap_or_default();
                return Err(SyncError::Transport(format!(
                    "Connect PUT '{safe_key}' failed with HTTP {status}: {txt}"
                )));
            }
            let etag = resp
                .headers()
                .get(ETAG)
                .and_then(|v| v.to_str().ok())
                .map(normalize_etag)
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| hex::encode(Sha256::digest(bytes)));
            Ok(etag)
        })
    }

    fn delete_object<'a>(&'a self, ns: SyncNamespace, key: &'a str) -> SyncFuture<'a, ()> {
        Box::pin(async move {
            let safe_key = validate_object_key(key)?;
            let resp = self
                .api_client
                .delete(self.object_url(ns, safe_key))
                .header(AUTHORIZATION, self.auth_header())
                .send()
                .await
                .map_err(|e| SyncError::Transport(format!("Connect DELETE failed: {e}")))?;
            if resp.status() == reqwest::StatusCode::NOT_FOUND || resp.status().is_success() {
                return Ok(());
            }
            Err(SyncError::Transport(format!(
                "Connect DELETE '{safe_key}' failed with HTTP {}",
                resp.status()
            )))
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
            let safe_key = validate_object_key(key)?;
            let file = tokio::fs::File::open(local_path).await?;
            let total_bytes = file.metadata().await?.len();

            let cb_clone = progress_cb.clone();
            let stream = futures_util::stream::try_unfold(
                (file, 0u64, cb_clone),
                move |(mut f, mut sent, cb)| async move {
                    let mut buf = vec![0u8; 64 * 1024];
                    let n = f.read(&mut buf).await?;
                    if n == 0 {
                        Ok::<_, std::io::Error>(None)
                    } else {
                        buf.truncate(n);
                        sent = sent.saturating_add(n as u64);
                        if let Some(ref callback) = cb {
                            callback(sent, total_bytes);
                        }
                        Ok(Some((axum::body::Bytes::from(buf), (f, sent, cb))))
                    }
                },
            );

            let resp = self
                .stream_client
                .put(self.object_url(ns, safe_key))
                .header(AUTHORIZATION, self.auth_header())
                .header(CONTENT_TYPE, "application/octet-stream")
                .header(CONTENT_LENGTH, total_bytes)
                .body(reqwest::Body::wrap_stream(stream))
                .send()
                .await
                .map_err(|e| SyncError::Transport(format!("Connect upload_file failed: {e}")))?;

            if !resp.status().is_success() {
                let status = resp.status();
                let txt = resp.text().await.unwrap_or_default();
                return Err(SyncError::Transport(format!(
                    "Connect upload_file '{safe_key}' failed with HTTP {status}: {txt}"
                )));
            }
            let etag = resp
                .headers()
                .get(ETAG)
                .and_then(|v| v.to_str().ok())
                .map(normalize_etag)
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| safe_key.to_string());
            Ok(etag)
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
            let safe_key = validate_object_key(key)?;
            let resp = self
                .stream_client
                .get(self.object_url(ns, safe_key))
                .header(AUTHORIZATION, self.auth_header())
                .send()
                .await
                .map_err(|e| SyncError::Transport(format!("Connect download_file failed: {e}")))?;

            if !resp.status().is_success() {
                let status = resp.status();
                let txt = resp.text().await.unwrap_or_default();
                return Err(SyncError::Transport(format!(
                    "Connect download_file '{safe_key}' failed with HTTP {status}: {txt}"
                )));
            }

            let total_bytes = resp.content_length().unwrap_or(0);
            if let Some(parent) = dest_path.parent() {
                tokio::fs::create_dir_all(parent).await?;
            }
            let tmp_path = dest_path.with_extension(format!("tmp-{}", Uuid::new_v4().simple()));
            let mut out = tokio::fs::File::create(&tmp_path).await?;
            let mut hasher = Sha256::new();
            let mut transferred = 0u64;
            let mut stream = resp.bytes_stream();

            while let Some(chunk_res) = stream.next().await {
                let chunk = match chunk_res {
                    Ok(c) => c,
                    Err(e) => {
                        let _ = tokio::fs::remove_file(&tmp_path).await;
                        return Err(SyncError::Transport(format!(
                            "Connect download stream failed: {e}"
                        )));
                    }
                };
                hasher.update(&chunk);
                if let Err(e) = out.write_all(&chunk).await {
                    let _ = tokio::fs::remove_file(&tmp_path).await;
                    return Err(SyncError::from(e));
                }
                transferred = transferred.saturating_add(chunk.len() as u64);
                if let Some(ref cb) = progress_cb {
                    cb(transferred, total_bytes.max(transferred));
                }
            }
            out.flush().await?;
            drop(out);

            let actual_sha = hex::encode(hasher.finalize());
            if let Some(expected) = expected_sha256 {
                if actual_sha != expected {
                    let _ = tokio::fs::remove_file(&tmp_path).await;
                    return Err(SyncError::CorruptPayload(format!(
                        "Downloaded Connect media '{safe_key}' SHA-256 mismatch (expected {expected}, got {actual_sha})"
                    )));
                }
            }

            tokio::fs::rename(&tmp_path, dest_path).await?;
            Ok(transferred)
        })
    }
}

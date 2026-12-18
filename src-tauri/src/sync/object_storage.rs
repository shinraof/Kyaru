use std::collections::BTreeMap;
use std::error::Error as StdError;
use std::fmt;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use quick_xml::events::Event;
use quick_xml::Reader;
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use reqwest::header::{AUTHORIZATION, CONTENT_TYPE, ETAG, IF_MATCH, IF_NONE_MATCH};
use reqwest::{Client, Method, StatusCode};
use sha2::{Digest, Sha256};
use url::{Host, Url};

use super::transport::{
    normalize_etag, validate_list_prefix, validate_object_key, RemoteFileMeta, SyncError,
    SyncFuture, SyncTransport,
};

fn is_forbidden_sync_ipv4(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    // 0.0.0.0/8 (unspecified), 169.254.0.0/16 (link-local / cloud IMDS), >=224.0.0.0 (multicast/reserved)
    o[0] == 0 || (o[0] == 169 && o[1] == 254) || o[0] >= 224
}

fn is_forbidden_sync_ipv6(ip: Ipv6Addr) -> bool {
    if ip.is_loopback() {
        return false;
    }
    if ip.is_unspecified() || ip.is_multicast() {
        return true;
    }
    let seg = ip.segments();
    // fe80::/10 (link-local unicast)
    if (seg[0] & 0xffc0) == 0xfe80 {
        return true;
    }
    // 64:ff9b::/96 and 64:ff9b:1::/48 (NAT64)
    if seg[0] == 0x0064 && seg[1] == 0xff9b {
        return true;
    }
    // 2002::/16 (6to4 embedding IPv4)
    if seg[0] == 0x2002 {
        let embedded = Ipv4Addr::new(
            (seg[1] >> 8) as u8,
            (seg[1] & 0xff) as u8,
            (seg[2] >> 8) as u8,
            (seg[2] & 0xff) as u8,
        );
        return is_forbidden_sync_ipv4(embedded);
    }
    // ::ffff:0:0/96 (IPv4-mapped) or ::/96 (IPv4-compatible)
    if seg[0] == 0
        && seg[1] == 0
        && seg[2] == 0
        && seg[3] == 0
        && seg[4] == 0
        && (seg[5] == 0xffff || seg[5] == 0)
    {
        let embedded = Ipv4Addr::new(
            (seg[6] >> 8) as u8,
            (seg[6] & 0xff) as u8,
            (seg[7] >> 8) as u8,
            (seg[7] & 0xff) as u8,
        );
        return is_forbidden_sync_ipv4(embedded);
    }
    false
}

pub fn is_forbidden_sync_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_forbidden_sync_ipv4(v4),
        IpAddr::V6(v6) => is_forbidden_sync_ipv6(v6),
    }
}

#[derive(Debug)]
struct BlockedSyncIpError(String);

impl fmt::Display for BlockedSyncIpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl StdError for BlockedSyncIpError {}

struct SafeSyncDnsResolver;

impl Resolve for SafeSyncDnsResolver {
    fn resolve(&self, name: Name) -> Resolving {
        let host = name.as_str().to_string();
        Box::pin(async move {
            let addrs: Vec<SocketAddr> = tokio::net::lookup_host((host.as_str(), 0))
                .await?
                .collect();
            if addrs.is_empty() {
                return Err(Box::new(std::io::Error::new(
                    std::io::ErrorKind::NotFound,
                    format!("{host}: no addresses returned"),
                )) as Box<dyn StdError + Send + Sync>);
            }
            for addr in &addrs {
                if is_forbidden_sync_ip(addr.ip()) {
                    return Err(Box::new(BlockedSyncIpError(format!(
                        "{host} resolved to forbidden IP {}",
                        addr.ip()
                    ))) as Box<dyn StdError + Send + Sync>);
                }
            }
            Ok(Box::new(addrs.into_iter()) as Addrs)
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ObjectStorageMode {
    WebDav,
    S3,
}

#[derive(Debug, Clone)]
pub struct ObjectStorageConfig {
    pub mode: ObjectStorageMode,
    pub endpoint_url: String,
    pub bucket: String,
    pub region: String,
    pub prefix: String,
    pub username: String,
    pub secret: String,
    pub force_path_style: bool,
}

pub struct ObjectStorageTransport {
    cfg: ObjectStorageConfig,
    base_url: Url,
    normalized_prefix: String,
    client: Client,
    webdav_prefix_ready: AtomicBool,
}

impl ObjectStorageTransport {
    pub fn new(cfg: ObjectStorageConfig) -> Result<Self, SyncError> {
        let raw_url = cfg.endpoint_url.trim();
        if raw_url.is_empty() {
            return Err(SyncError::Validation(
                "Remote endpoint URL cannot be empty".into(),
            ));
        }
        let parsed = Url::parse(raw_url)
            .map_err(|e| SyncError::Validation(format!("Invalid endpoint URL: {e}")))?;
        if !matches!(parsed.scheme(), "http" | "https") {
            return Err(SyncError::Validation(
                "Endpoint URL must use http:// or https://".into(),
            ));
        }
        if !parsed.username().is_empty() || parsed.password().is_some() {
            return Err(SyncError::Validation(
                "Endpoint URL must not embed credentials; enter them in the username/secret fields".into(),
            ));
        }
        if parsed.query().is_some() || parsed.fragment().is_some() {
            return Err(SyncError::Validation(
                "Endpoint URL must not contain a query string or fragment".into(),
            ));
        }
        match parsed.host() {
            Some(Host::Ipv4(v4)) if is_forbidden_sync_ip(IpAddr::V4(v4)) => {
                return Err(SyncError::Validation(
                    "Endpoint URL uses a forbidden link-local, unspecified, or multicast IP address".into(),
                ));
            }
            Some(Host::Ipv6(v6)) if is_forbidden_sync_ip(IpAddr::V6(v6)) => {
                return Err(SyncError::Validation(
                    "Endpoint URL uses a forbidden link-local, unspecified, or multicast IP address".into(),
                ));
            }
            None => {
                return Err(SyncError::Validation(
                    "Endpoint URL must include a host".into(),
                ));
            }
            _ => {}
        }
        if cfg.mode == ObjectStorageMode::S3 {
            if cfg.bucket.trim().is_empty() {
                return Err(SyncError::Validation(
                    "S3 bucket name cannot be empty".into(),
                ));
            }
            if cfg.username.trim().is_empty() || cfg.secret.trim().is_empty() {
                return Err(SyncError::Validation(
                    "S3 access key and secret key are required".into(),
                ));
            }
        }

        let normalized_prefix = normalize_remote_prefix(&cfg.prefix)?;
        let webdav_prefix_ready = AtomicBool::new(normalized_prefix.is_empty());
        let client = Client::builder()
            .no_proxy()
            .dns_resolver(Arc::new(SafeSyncDnsResolver))
            .timeout(Duration::from_secs(30))
            .build()
            .map_err(|e| SyncError::Transport(format!("HTTP client error: {e}")))?;

        Ok(Self {
            cfg,
            base_url: parsed,
            normalized_prefix,
            client,
            webdav_prefix_ready,
        })
    }

    fn remote_object_key(&self, key: &str) -> String {
        if self.normalized_prefix.is_empty() {
            key.to_string()
        } else {
            format!("{}{key}", self.normalized_prefix)
        }
    }

    fn webdav_url(&self, object_key_or_empty: &str) -> Result<Url, SyncError> {
        let mut u = self.base_url.clone();
        let base_path = u.path().trim_end_matches('/');
        let joined = if object_key_or_empty.is_empty() {
            if self.normalized_prefix.is_empty() {
                format!("{base_path}/")
            } else {
                format!("{base_path}/{}", self.normalized_prefix)
            }
        } else {
            format!("{base_path}/{}", self.remote_object_key(object_key_or_empty))
        };
        let clean = if joined.starts_with('/') {
            joined
        } else {
            format!("/{joined}")
        };
        u.set_path(&clean);
        Ok(u)
    }

    fn s3_url_and_host(&self, key_or_empty: Option<&str>) -> Result<(Url, String), SyncError> {
        let bucket = self.cfg.bucket.trim();
        let mut u = self.base_url.clone();
        let base_path = u.path().trim_end_matches('/').to_string();

        let path = if self.cfg.force_path_style {
            match key_or_empty {
                Some(k) if !k.is_empty() => format!("{base_path}/{bucket}/{}", self.remote_object_key(k)),
                _ => format!("{base_path}/{bucket}/"),
            }
        } else {
            let host = u.host_str().ok_or_else(|| {
                SyncError::Validation("S3 endpoint URL must include a hostname".into())
            })?;
            let new_host = format!("{bucket}.{host}");
            u.set_host(Some(&new_host))
                .map_err(|e| SyncError::Validation(format!("Invalid S3 bucket host: {e}")))?;
            match key_or_empty {
                Some(k) if !k.is_empty() => format!("{base_path}/{}", self.remote_object_key(k)),
                _ => format!("{base_path}/"),
            }
        };
        let clean_path = if path.starts_with('/') {
            path
        } else {
            format!("/{path}")
        };
        u.set_path(&clean_path);

        let host_header = match u.port() {
            Some(p) => format!(
                "{}:{p}",
                u.host_str().unwrap_or_default()
            ),
            None => u.host_str().unwrap_or_default().to_string(),
        };
        Ok((u, host_header))
    }

    async fn send_s3_signed(
        &self,
        method: Method,
        key_or_empty: Option<&str>,
        query_params: &[(&str, &str)],
        extra_headers: &[(&str, &str)],
        body: Vec<u8>,
    ) -> Result<reqwest::Response, SyncError> {
        let (mut url, host_header) = self.s3_url_and_host(key_or_empty)?;
        if !query_params.is_empty() {
            let mut pairs = url.query_pairs_mut();
            for (k, v) in query_params {
                pairs.append_pair(k, v);
            }
        }

        let now = chrono::Utc::now();
        let amz_date = now.format("%Y%m%dT%H%M%SZ").to_string();
        let region = if self.cfg.region.trim().is_empty() {
            "us-east-1"
        } else {
            self.cfg.region.trim()
        };

        let signed = build_sigv4_headers(
            method.as_str(),
            url.path(),
            query_params,
            &host_header,
            &amz_date,
            region,
            self.cfg.username.trim(),
            self.cfg.secret.trim(),
            extra_headers,
            &body,
        );

        let mut req = self.client.request(method, url).body(body);
        for (k, v) in signed {
            req = req.header(k, v);
        }
        req.send()
            .await
            .map_err(|e| SyncError::Transport(format!("S3 request failed: {e}")))
    }

    async fn webdav_list(&self, prefix: &str) -> Result<Vec<RemoteFileMeta>, SyncError> {
        let url = self.webdav_url("")?;
        let method = Method::from_bytes(b"PROPFIND")
            .map_err(|e| SyncError::Transport(format!("Invalid method: {e}")))?;
        let propfind_body = r#"<?xml version="1.0" encoding="utf-8"?><d:propfind xmlns:d="DAV:"><d:prop><d:getcontentlength/><d:getetag/></d:prop></d:propfind>"#;

        let mut req = self
            .client
            .request(method, url.clone())
            .header("Depth", "1")
            .header(CONTENT_TYPE, "application/xml; charset=utf-8")
            .body(propfind_body);
        if !self.cfg.username.trim().is_empty() {
            req = req.basic_auth(self.cfg.username.trim(), Some(self.cfg.secret.as_str()));
        }

        let resp = req
            .send()
            .await
            .map_err(|e| SyncError::Transport(format!("WebDAV PROPFIND failed: {e}")))?;
        if resp.status() == StatusCode::NOT_FOUND {
            return Ok(Vec::new());
        }
        if !resp.status().is_success() && resp.status().as_u16() != 207 {
            return Err(SyncError::Transport(format!(
                "WebDAV PROPFIND HTTP {}",
                resp.status()
            )));
        }
        let xml = resp
            .text()
            .await
            .map_err(|e| SyncError::Transport(format!("WebDAV PROPFIND body error: {e}")))?;
        parse_webdav_multistatus(&xml, url.path(), prefix)
    }

    async fn s3_list(&self, prefix: &str) -> Result<Vec<RemoteFileMeta>, SyncError> {
        let full_prefix = self.remote_object_key(prefix);
        let mut out = Vec::new();
        let mut continuation: Option<String> = None;

        loop {
            let mut query: Vec<(&str, &str)> =
                vec![("list-type", "2"), ("prefix", full_prefix.as_str())];
            if let Some(ref token) = continuation {
                query.push(("continuation-token", token.as_str()));
            }
            let resp = self
                .send_s3_signed(Method::GET, None, &query, &[], Vec::new())
                .await?;
            if resp.status() == StatusCode::NOT_FOUND {
                return Ok(Vec::new());
            }
            if !resp.status().is_success() {
                return Err(SyncError::Transport(format!(
                    "S3 ListObjectsV2 HTTP {}",
                    resp.status()
                )));
            }
            let xml = resp
                .text()
                .await
                .map_err(|e| SyncError::Transport(format!("S3 list body error: {e}")))?;
            let (mut batch, next_token) =
                parse_s3_list_xml(&xml, &self.normalized_prefix, prefix)?;
            out.append(&mut batch);
            if next_token.is_none() {
                break;
            }
            continuation = next_token;
        }

        out.sort_by(|a, b| a.key.cmp(&b.key));
        Ok(out)
    }

    async fn ensure_webdav_prefix_collections(&self) -> Result<(), SyncError> {
        if self.normalized_prefix.is_empty() {
            self.webdav_prefix_ready.store(true, Ordering::Release);
            return Ok(());
        }
        let mkcol_method = Method::from_bytes(b"MKCOL")
            .map_err(|e| SyncError::Transport(format!("Invalid MKCOL method: {e}")))?;
        let base_path = self.base_url.path().trim_end_matches('/');
        let mut cumulative = String::new();
        for seg in self.normalized_prefix.trim_matches('/').split('/') {
            if seg.is_empty() {
                continue;
            }
            if !cumulative.is_empty() {
                cumulative.push('/');
            }
            cumulative.push_str(seg);
            let mut u = self.base_url.clone();
            let joined = format!("{base_path}/{cumulative}/");
            let clean = if joined.starts_with('/') {
                joined
            } else {
                format!("/{joined}")
            };
            u.set_path(&clean);

            let mut req = self.client.request(mkcol_method.clone(), u.clone());
            if !self.cfg.username.trim().is_empty() {
                req = req.basic_auth(self.cfg.username.trim(), Some(self.cfg.secret.as_str()));
            }
            let resp = req.send().await.map_err(|e| {
                SyncError::Transport(format!("WebDAV MKCOL '{}' failed: {e}", u.path()))
            })?;
            let status = resp.status();
            if !(status == StatusCode::CREATED
                || status == StatusCode::OK
                || status == StatusCode::NO_CONTENT
                || status == StatusCode::METHOD_NOT_ALLOWED
                || status == StatusCode::MOVED_PERMANENTLY
                || status == StatusCode::FOUND)
            {
                return Err(SyncError::Transport(format!(
                    "WebDAV MKCOL '{}' returned HTTP {}",
                    u.path(),
                    status
                )));
            }
        }
        self.webdav_prefix_ready.store(true, Ordering::Release);
        Ok(())
    }

    async fn send_webdav_put(
        &self,
        key: &str,
        data: Vec<u8>,
        expected: Option<&str>,
    ) -> Result<reqwest::Response, SyncError> {
        let url = self.webdav_url(key)?;
        let mut req = self.client.put(url).body(data);
        if !self.cfg.username.trim().is_empty() {
            req = req.basic_auth(self.cfg.username.trim(), Some(self.cfg.secret.as_str()));
        }
        match expected {
            Some(exp) => {
                req = req.header(IF_MATCH, format!("\"{exp}\""));
            }
            None => {
                req = req.header(IF_NONE_MATCH, "*");
            }
        }
        req.send()
            .await
            .map_err(|e| SyncError::Transport(format!("WebDAV PUT '{key}' failed: {e}")))
    }
}

impl SyncTransport for ObjectStorageTransport {
    fn list_files<'a>(&'a self, prefix: &'a str) -> SyncFuture<'a, Vec<RemoteFileMeta>> {
        Box::pin(async move {
            let prefix = validate_list_prefix(prefix)?;
            match self.cfg.mode {
                ObjectStorageMode::WebDav => self.webdav_list(prefix).await,
                ObjectStorageMode::S3 => self.s3_list(prefix).await,
            }
        })
    }

    fn get_bytes<'a>(&'a self, key: &'a str) -> SyncFuture<'a, Option<(Vec<u8>, String)>> {
        Box::pin(async move {
            let key = validate_object_key(key)?;
            let resp = match self.cfg.mode {
                ObjectStorageMode::WebDav => {
                    let url = self.webdav_url(key)?;
                    let mut req = self.client.get(url);
                    if !self.cfg.username.trim().is_empty() {
                        req = req.basic_auth(self.cfg.username.trim(), Some(self.cfg.secret.as_str()));
                    }
                    req.send()
                        .await
                        .map_err(|e| SyncError::Transport(format!("WebDAV GET '{key}' failed: {e}")))?
                }
                ObjectStorageMode::S3 => {
                    self.send_s3_signed(Method::GET, Some(key), &[], &[], Vec::new())
                        .await?
                }
            };

            if resp.status() == StatusCode::NOT_FOUND {
                return Ok(None);
            }
            if !resp.status().is_success() {
                return Err(SyncError::Transport(format!(
                    "Remote GET '{key}' returned HTTP {}",
                    resp.status()
                )));
            }
            let header_etag = resp
                .headers()
                .get(ETAG)
                .and_then(|v| v.to_str().ok())
                .map(normalize_etag)
                .filter(|s| !s.is_empty());
            let bytes = resp
                .bytes()
                .await
                .map_err(|e| SyncError::Transport(format!("Failed reading body for '{key}': {e}")))?
                .to_vec();
            let etag = header_etag.unwrap_or_else(|| hex::encode(Sha256::digest(&bytes)));
            Ok(Some((bytes, etag)))
        })
    }

    fn put_bytes_cas<'a>(
        &'a self,
        key: &'a str,
        bytes: &'a [u8],
        expected_etag: Option<&'a str>,
    ) -> SyncFuture<'a, String> {
        Box::pin(async move {
            let key = validate_object_key(key)?;
            let expected = expected_etag.map(normalize_etag);
            let data = bytes.to_vec();
            let fallback_etag = hex::encode(Sha256::digest(&data));

            let resp = match self.cfg.mode {
                ObjectStorageMode::WebDav => {
                    if !self.webdav_prefix_ready.load(Ordering::Acquire) {
                        self.ensure_webdav_prefix_collections().await?;
                    }
                    let first = self
                        .send_webdav_put(key, data, expected.as_deref())
                        .await?;
                    if (first.status() == StatusCode::CONFLICT
                        || first.status() == StatusCode::NOT_FOUND)
                        && !self.normalized_prefix.is_empty()
                    {
                        self.ensure_webdav_prefix_collections().await?;
                        self.send_webdav_put(key, bytes.to_vec(), expected.as_deref())
                            .await?
                    } else {
                        first
                    }
                }
                ObjectStorageMode::S3 => {
                    let quoted_exp = expected.as_ref().map(|e| format!("\"{e}\""));
                    let cond_header = match quoted_exp.as_deref() {
                        Some(q) => ("if-match", q),
                        None => ("if-none-match", "*"),
                    };
                    self.send_s3_signed(Method::PUT, Some(key), &[], &[cond_header], data)
                        .await?
                }
            };

            let status = resp.status();
            let lost_race_status = match self.cfg.mode {
                ObjectStorageMode::WebDav => status == StatusCode::PRECONDITION_FAILED,
                ObjectStorageMode::S3 => {
                    status == StatusCode::PRECONDITION_FAILED || status == StatusCode::CONFLICT
                }
            };
            if lost_race_status {
                return Err(SyncError::LostRace);
            }
            if !status.is_success() {
                let err_body = resp.text().await.unwrap_or_default();
                if err_body.contains("PreconditionFailed")
                    || err_body.contains("ConditionalRequestConflict")
                {
                    return Err(SyncError::LostRace);
                }
                return Err(SyncError::Transport(format!(
                    "Remote PUT '{key}' failed with HTTP {status}: {err_body}"
                )));
            }

            let etag = resp
                .headers()
                .get(ETAG)
                .and_then(|v| v.to_str().ok())
                .map(normalize_etag)
                .filter(|s| !s.is_empty())
                .unwrap_or(fallback_etag);
            Ok(etag)
        })
    }

    fn delete_file<'a>(&'a self, key: &'a str) -> SyncFuture<'a, ()> {
        Box::pin(async move {
            let key = validate_object_key(key)?;
            let resp = match self.cfg.mode {
                ObjectStorageMode::WebDav => {
                    let url = self.webdav_url(key)?;
                    let mut req = self.client.delete(url);
                    if !self.cfg.username.trim().is_empty() {
                        req = req.basic_auth(self.cfg.username.trim(), Some(self.cfg.secret.as_str()));
                    }
                    req.send()
                        .await
                        .map_err(|e| SyncError::Transport(format!("WebDAV DELETE '{key}' failed: {e}")))?
                }
                ObjectStorageMode::S3 => {
                    self.send_s3_signed(Method::DELETE, Some(key), &[], &[], Vec::new())
                        .await?
                }
            };
            if resp.status() == StatusCode::NOT_FOUND || resp.status().is_success() {
                Ok(())
            } else {
                Err(SyncError::Transport(format!(
                    "Remote DELETE '{key}' returned HTTP {}",
                    resp.status()
                )))
            }
        })
    }
}

fn normalize_remote_prefix(raw: &str) -> Result<String, SyncError> {
    let trimmed = raw.trim().trim_matches('/');
    if trimmed.is_empty() {
        return Ok(String::new());
    }
    for seg in trimmed.split('/') {
        if seg.is_empty()
            || seg == "."
            || seg == ".."
            || !seg
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
        {
            return Err(SyncError::Validation(format!(
                "Invalid remote prefix '{raw}'"
            )));
        }
    }
    Ok(format!("{trimmed}/"))
}

fn hmac_sha256(key: &[u8], data: &[u8]) -> [u8; 32] {
    const BLOCK_SIZE: usize = 64;
    let mut key_block = [0u8; BLOCK_SIZE];
    if key.len() > BLOCK_SIZE {
        let hashed = Sha256::digest(key);
        key_block[..32].copy_from_slice(&hashed);
    } else {
        key_block[..key.len()].copy_from_slice(key);
    }

    let mut ipad = [0x36u8; BLOCK_SIZE];
    let mut opad = [0x5cu8; BLOCK_SIZE];
    for i in 0..BLOCK_SIZE {
        ipad[i] ^= key_block[i];
        opad[i] ^= key_block[i];
    }

    let mut inner = Sha256::new();
    inner.update(ipad);
    inner.update(data);
    let inner_digest = inner.finalize();

    let mut outer = Sha256::new();
    outer.update(opad);
    outer.update(inner_digest);
    let out = outer.finalize();
    let mut arr = [0u8; 32];
    arr.copy_from_slice(&out);
    arr
}

fn aws_urlencode(input: &str, encode_slash: bool) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.as_bytes() {
        let is_unreserved = matches!(
            *byte,
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~'
        );
        if is_unreserved || (!encode_slash && *byte == b'/') {
            out.push(*byte as char);
        } else {
            out.push('%');
            out.push_str(&format!("{byte:02X}"));
        }
    }
    out
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn build_sigv4_headers(
    method: &str,
    raw_path: &str,
    query_params: &[(&str, &str)],
    host: &str,
    amz_date: &str,
    region: &str,
    access_key: &str,
    secret_key: &str,
    extra_headers: &[(&str, &str)],
    payload: &[u8],
) -> Vec<(String, String)> {
    let date_stamp = &amz_date[..8];
    let payload_hash = hex::encode(Sha256::digest(payload));

    let canonical_uri = if raw_path.is_empty() {
        "/".to_string()
    } else {
        aws_urlencode(raw_path, false)
    };

    let mut encoded_query: Vec<(String, String)> = query_params
        .iter()
        .map(|(k, v)| (aws_urlencode(k, true), aws_urlencode(v, true)))
        .collect();
    encoded_query.sort();
    let canonical_querystring = encoded_query
        .into_iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join("&");

    let mut hdrs: BTreeMap<String, String> = BTreeMap::new();
    hdrs.insert("host".to_string(), host.trim().to_string());
    hdrs.insert("x-amz-content-sha256".to_string(), payload_hash.clone());
    hdrs.insert("x-amz-date".to_string(), amz_date.to_string());
    for (k, v) in extra_headers {
        hdrs.insert(k.to_ascii_lowercase(), v.trim().to_string());
    }

    let mut canonical_headers = String::new();
    let mut signed_headers_list = Vec::with_capacity(hdrs.len());
    for (k, v) in &hdrs {
        canonical_headers.push_str(k);
        canonical_headers.push(':');
        canonical_headers.push_str(v);
        canonical_headers.push('\n');
        signed_headers_list.push(k.as_str());
    }
    let signed_headers = signed_headers_list.join(";");

    let canonical_request = format!(
        "{method}\n{canonical_uri}\n{canonical_querystring}\n{canonical_headers}\n{signed_headers}\n{payload_hash}"
    );
    let canonical_request_hash = hex::encode(Sha256::digest(canonical_request.as_bytes()));
    let credential_scope = format!("{date_stamp}/{region}/s3/aws4_request");
    let string_to_sign = format!(
        "AWS4-HMAC-SHA256\n{amz_date}\n{credential_scope}\n{canonical_request_hash}"
    );

    let k_secret = format!("AWS4{secret_key}");
    let k_date = hmac_sha256(k_secret.as_bytes(), date_stamp.as_bytes());
    let k_region = hmac_sha256(&k_date, region.as_bytes());
    let k_service = hmac_sha256(&k_region, b"s3");
    let k_signing = hmac_sha256(&k_service, b"aws4_request");
    let signature = hex::encode(hmac_sha256(&k_signing, string_to_sign.as_bytes()));

    let authorization = format!(
        "AWS4-HMAC-SHA256 Credential={access_key}/{credential_scope}, SignedHeaders={signed_headers}, Signature={signature}"
    );

    let mut out = vec![
        ("x-amz-date".to_string(), amz_date.to_string()),
        ("x-amz-content-sha256".to_string(), payload_hash),
        (AUTHORIZATION.as_str().to_string(), authorization),
    ];
    for (k, v) in extra_headers {
        out.push((k.to_string(), v.to_string()));
    }
    out
}

fn local_xml_name(raw: &[u8]) -> &[u8] {
    raw.rsplit(|b| *b == b':').next().unwrap_or(raw)
}

fn parse_webdav_multistatus(
    xml: &str,
    collection_path: &str,
    filter_prefix: &str,
) -> Result<Vec<RemoteFileMeta>, SyncError> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(true);

    let mut out = Vec::new();
    let mut buf = Vec::new();
    let mut in_response = false;
    let mut cur_tag = Vec::<u8>::new();
    let mut href = String::new();
    let mut size: u64 = 0;
    let mut etag: Option<String> = None;

    let norm_collection = collection_path.trim_end_matches('/');

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let name = local_xml_name(e.name().into_inner().as_bytes()).to_ascii_lowercase();
                if name == b"response" {
                    in_response = true;
                    href.clear();
                    size = 0;
                    etag = None;
                } else if in_response {
                    cur_tag = name;
                }
            }
            Ok(Event::Text(t)) => {
                if in_response && !cur_tag.is_empty() {
                    let raw_text = t.xml10_content();
                    let text = quick_xml::escape::unescape(&raw_text).map_err(|e| {
                        SyncError::CorruptPayload(format!("WebDAV XML text error: {e}"))
                    })?;
                    match cur_tag.as_slice() {
                        b"href" => href.push_str(&text),
                        b"getcontentlength" => {
                            if let Ok(v) = text.trim().parse::<u64>() {
                                size = v;
                            }
                        }
                        b"getetag" => {
                            let n = normalize_etag(&text);
                            if !n.is_empty() {
                                etag = Some(n);
                            }
                        }
                        _ => {}
                    }
                }
            }
            Ok(Event::End(e)) => {
                let name = local_xml_name(e.name().into_inner().as_bytes()).to_ascii_lowercase();
                if name == b"response" && in_response {
                    in_response = false;
                    let trimmed_href = href.trim();
                    let parsed_path = if let Ok(u) = Url::parse(trimmed_href) {
                        u.path().to_string()
                    } else {
                        trimmed_href.to_string()
                    };
                    let no_slash = parsed_path.trim_end_matches('/');
                    if !trimmed_href.ends_with('/') && no_slash != norm_collection {
                        if let Some(seg) = no_slash.rsplit('/').next() {
                            if seg.starts_with(filter_prefix) && validate_object_key(seg).is_ok() {
                                out.push(RemoteFileMeta {
                                    key: seg.to_string(),
                                    size_bytes: size,
                                    etag: etag.clone(),
                                });
                            }
                        }
                    }
                }
                cur_tag.clear();
            }
            Ok(Event::Eof) => break,
            Err(e) => {
                return Err(SyncError::CorruptPayload(format!(
                    "Invalid WebDAV XML response: {e}"
                )));
            }
            _ => {}
        }
        buf.clear();
    }

    out.sort_by(|a, b| a.key.cmp(&b.key));
    Ok(out)
}

fn parse_s3_list_xml(
    xml: &str,
    s3_prefix: &str,
    filter_prefix: &str,
) -> Result<(Vec<RemoteFileMeta>, Option<String>), SyncError> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(true);

    let mut out = Vec::new();
    let mut buf = Vec::new();
    let mut in_contents = false;
    let mut cur_tag = Vec::<u8>::new();
    let mut obj_key = String::new();
    let mut obj_size: u64 = 0;
    let mut obj_etag: Option<String> = None;
    let mut is_truncated = false;
    let mut next_token: Option<String> = None;

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let name = local_xml_name(e.name().into_inner().as_bytes()).to_ascii_lowercase();
                if name == b"contents" {
                    in_contents = true;
                    obj_key.clear();
                    obj_size = 0;
                    obj_etag = None;
                } else {
                    cur_tag = name;
                }
            }
            Ok(Event::Text(t)) => {
                let raw_text = t.xml10_content();
                let text = quick_xml::escape::unescape(&raw_text).map_err(|e| {
                    SyncError::CorruptPayload(format!("S3 XML text error: {e}"))
                })?;
                if in_contents {
                    match cur_tag.as_slice() {
                        b"key" => obj_key.push_str(&text),
                        b"size" => {
                            if let Ok(v) = text.trim().parse::<u64>() {
                                obj_size = v;
                            }
                        }
                        b"etag" => {
                            let n = normalize_etag(&text);
                            if !n.is_empty() {
                                obj_etag = Some(n);
                            }
                        }
                        _ => {}
                    }
                } else {
                    match cur_tag.as_slice() {
                        b"istruncated" => is_truncated = text.trim().eq_ignore_ascii_case("true"),
                        b"nextcontinuationtoken" => {
                            let tok = text.trim();
                            if !tok.is_empty() {
                                next_token = Some(tok.to_string());
                            }
                        }
                        _ => {}
                    }
                }
            }
            Ok(Event::End(e)) => {
                let name = local_xml_name(e.name().into_inner().as_bytes()).to_ascii_lowercase();
                if name == b"contents" && in_contents {
                    in_contents = false;
                    let stripped = obj_key
                        .strip_prefix(s3_prefix)
                        .unwrap_or(obj_key.as_str());
                    if stripped.starts_with(filter_prefix) && validate_object_key(stripped).is_ok() {
                        out.push(RemoteFileMeta {
                            key: stripped.to_string(),
                            size_bytes: obj_size,
                            etag: obj_etag.clone(),
                        });
                    }
                }
                cur_tag.clear();
            }
            Ok(Event::Eof) => break,
            Err(e) => {
                return Err(SyncError::CorruptPayload(format!(
                    "Invalid S3 ListObjectsV2 XML: {e}"
                )));
            }
            _ => {}
        }
        buf.clear();
    }

    if !is_truncated {
        next_token = None;
    }
    Ok((out, next_token))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};

    use axum::body::Bytes;
    use axum::extract::{Query, State};
    use axum::http::{HeaderMap, Method as AxumMethod, StatusCode, Uri};
    use axum::response::IntoResponse;
    use axum::routing::any;
    use axum::Router;
    use tokio::net::TcpListener;

    #[test]
    fn sigv4_signer_produces_deterministic_aws_hmac_signature() {
        let headers = build_sigv4_headers(
            "PUT",
            "/kyaru-bucket/sync/kyaru-manifest-default.json",
            &[],
            "s3.us-east-1.amazonaws.com",
            "20261215T040000Z",
            "us-east-1",
            "AKIAIOSFODNN7EXAMPLE",
            "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY",
            &[("if-none-match", "*")],
            b"{\"gen\":1}",
        );
        let auth = headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case("authorization"))
            .map(|(_, v)| v.as_str())
            .unwrap();
        assert!(auth.starts_with(
            "AWS4-HMAC-SHA256 Credential=AKIAIOSFODNN7EXAMPLE/20261215/us-east-1/s3/aws4_request, SignedHeaders=host;if-none-match;x-amz-content-sha256;x-amz-date, Signature="
        ));
        let sig_hex = auth.rsplit("Signature=").next().unwrap();
        assert_eq!(sig_hex.len(), 64);

        // Re-running with identical inputs produces identical signature.
        let headers_again = build_sigv4_headers(
            "PUT",
            "/kyaru-bucket/sync/kyaru-manifest-default.json",
            &[],
            "s3.us-east-1.amazonaws.com",
            "20261215T040000Z",
            "us-east-1",
            "AKIAIOSFODNN7EXAMPLE",
            "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY",
            &[("if-none-match", "*")],
            b"{\"gen\":1}",
        );
        assert_eq!(headers, headers_again);
    }

    type SharedMockObjects = Arc<Mutex<HashMap<String, (Vec<u8>, String)>>>;

    #[derive(Clone, Default)]
    struct MockStore {
        objects: SharedMockObjects,
        last_auth: Arc<Mutex<Option<String>>>,
    }

    async fn mock_webdav_handler(
        State(store): State<MockStore>,
        method: AxumMethod,
        uri: Uri,
        headers: HeaderMap,
        body: Bytes,
    ) -> impl IntoResponse {
        let key = uri
            .path()
            .strip_prefix("/dav/")
            .unwrap_or("")
            .trim_start_matches('/')
            .to_string();
        if method.as_str() == "PROPFIND" {
            let map = store.objects.lock().unwrap();
            let mut items = String::from(
                r#"<?xml version="1.0" encoding="utf-8"?><D:multistatus xmlns:D="DAV:"><D:response><D:href>/dav/</D:href><D:propstat><D:prop></D:prop></D:propstat></D:response>"#,
            );
            for (k, (bytes, etag)) in map.iter() {
                items.push_str(&format!(
                    "<D:response><D:href>/dav/{k}</D:href><D:propstat><D:prop><D:getcontentlength>{}</D:getcontentlength><D:getetag>\"{etag}\"</D:getetag></D:prop></D:propstat></D:response>",
                    bytes.len()
                ));
            }
            items.push_str("</D:multistatus>");
            return (StatusCode::from_u16(207).unwrap(), HeaderMap::new(), items).into_response();
        }
        if method == AxumMethod::GET {
            let map = store.objects.lock().unwrap();
            if let Some((bytes, etag)) = map.get(&key) {
                let mut h = HeaderMap::new();
                h.insert(ETAG, format!("\"{etag}\"").parse().unwrap());
                return (StatusCode::OK, h, bytes.clone()).into_response();
            }
            return StatusCode::NOT_FOUND.into_response();
        }
        if method == AxumMethod::PUT {
            let mut map = store.objects.lock().unwrap();
            if headers.contains_key(IF_NONE_MATCH) && map.contains_key(&key) {
                return StatusCode::PRECONDITION_FAILED.into_response();
            }
            if let Some(if_match) = headers.get(IF_MATCH).and_then(|v| v.to_str().ok()) {
                let exp = normalize_etag(if_match);
                match map.get(&key) {
                    Some((_, cur_etag)) if cur_etag == &exp => {}
                    _ => return StatusCode::PRECONDITION_FAILED.into_response(),
                }
            }
            let new_etag = hex::encode(Sha256::digest(&body));
            map.insert(key, (body.to_vec(), new_etag.clone()));
            let mut h = HeaderMap::new();
            h.insert(ETAG, format!("\"{new_etag}\"").parse().unwrap());
            return (StatusCode::CREATED, h, Vec::<u8>::new()).into_response();
        }
        if method == AxumMethod::DELETE {
            let mut map = store.objects.lock().unwrap();
            map.remove(&key);
            return StatusCode::NO_CONTENT.into_response();
        }
        StatusCode::METHOD_NOT_ALLOWED.into_response()
    }

    async fn mock_s3_handler(
        State(store): State<MockStore>,
        method: AxumMethod,
        uri: Uri,
        Query(q): Query<HashMap<String, String>>,
        headers: HeaderMap,
        body: Bytes,
    ) -> impl IntoResponse {
        if let Some(auth) = headers.get(AUTHORIZATION).and_then(|v| v.to_str().ok()) {
            *store.last_auth.lock().unwrap() = Some(auth.to_string());
        }
        let trimmed = uri.path().trim_start_matches('/');
        let (_, raw_key) = trimmed.split_once('/').unwrap_or((trimmed, ""));
        let key = raw_key.trim_start_matches('/').to_string();
        if method == AxumMethod::GET && q.get("list-type").map(String::as_str) == Some("2") {
            let prefix = q.get("prefix").map(String::as_str).unwrap_or("");
            let map = store.objects.lock().unwrap();
            let mut xml = String::from(
                r#"<?xml version="1.0" encoding="UTF-8"?><ListBucketResult><IsTruncated>false</IsTruncated>"#,
            );
            for (k, (bytes, etag)) in map.iter() {
                if k.starts_with(prefix) {
                    xml.push_str(&format!(
                        "<Contents><Key>{k}</Key><Size>{}</Size><ETag>\"{etag}\"</ETag></Contents>",
                        bytes.len()
                    ));
                }
            }
            xml.push_str("</ListBucketResult>");
            return (StatusCode::OK, HeaderMap::new(), xml).into_response();
        }
        if method == AxumMethod::GET {
            let map = store.objects.lock().unwrap();
            if let Some((bytes, etag)) = map.get(&key) {
                let mut h = HeaderMap::new();
                h.insert(ETAG, format!("\"{etag}\"").parse().unwrap());
                return (StatusCode::OK, h, bytes.clone()).into_response();
            }
            return StatusCode::NOT_FOUND.into_response();
        }
        if method == AxumMethod::PUT {
            let mut map = store.objects.lock().unwrap();
            if headers.contains_key(IF_NONE_MATCH) && map.contains_key(&key) {
                return StatusCode::PRECONDITION_FAILED.into_response();
            }
            if let Some(if_match) = headers.get(IF_MATCH).and_then(|v| v.to_str().ok()) {
                let exp = normalize_etag(if_match);
                match map.get(&key) {
                    Some((_, cur)) if cur == &exp => {}
                    _ => return StatusCode::PRECONDITION_FAILED.into_response(),
                }
            }
            let new_etag = hex::encode(Sha256::digest(&body));
            map.insert(key, (body.to_vec(), new_etag.clone()));
            let mut h = HeaderMap::new();
            h.insert(ETAG, format!("\"{new_etag}\"").parse().unwrap());
            return (StatusCode::OK, h, Vec::<u8>::new()).into_response();
        }
        if method == AxumMethod::DELETE {
            store.objects.lock().unwrap().remove(&key);
            return StatusCode::NO_CONTENT.into_response();
        }
        StatusCode::METHOD_NOT_ALLOWED.into_response()
    }

    #[tokio::test]
    async fn webdav_and_s3_transports_handle_list_get_cas_put_and_delete() {
        // WebDAV mock
        let dav_store = MockStore::default();
        let dav_app = Router::new()
            .route("/dav/", any(mock_webdav_handler))
            .route("/dav/{*rest}", any(mock_webdav_handler))
            .with_state(dav_store);
        let dav_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let dav_addr = dav_listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(dav_listener, dav_app).await.unwrap();
        });

        let dav = ObjectStorageTransport::new(ObjectStorageConfig {
            mode: ObjectStorageMode::WebDav,
            endpoint_url: format!("http://{dav_addr}/dav"),
            bucket: String::new(),
            region: String::new(),
            prefix: String::new(),
            username: "alice".into(),
            secret: "secret".into(),
            force_path_style: true,
        })
        .unwrap();

        let et1 = dav
            .put_bytes_cas("kyaru-manifest-default.json", b"v1", None)
            .await
            .unwrap();
        assert!(matches!(
            dav.put_bytes_cas("kyaru-manifest-default.json", b"v2", None).await,
            Err(SyncError::LostRace)
        ));
        let et2 = dav
            .put_bytes_cas("kyaru-manifest-default.json", b"v2", Some(&et1))
            .await
            .unwrap();
        let list = dav.list_files("kyaru-").await.unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].etag.as_deref(), Some(et2.as_str()));
        let (got, _) = dav.get_bytes("kyaru-manifest-default.json").await.unwrap().unwrap();
        assert_eq!(got, b"v2");
        dav.delete_file("kyaru-manifest-default.json").await.unwrap();
        assert!(dav.get_bytes("kyaru-manifest-default.json").await.unwrap().is_none());

        // S3 mock
        let s3_store = MockStore::default();
        let s3_store_check = s3_store.clone();
        let s3_app = Router::new()
            .route("/{bucket}/", any(mock_s3_handler))
            .route("/{bucket}/{*rest}", any(mock_s3_handler))
            .with_state(s3_store);
        let s3_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let s3_addr = s3_listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(s3_listener, s3_app).await.unwrap();
        });

        let s3 = ObjectStorageTransport::new(ObjectStorageConfig {
            mode: ObjectStorageMode::S3,
            endpoint_url: format!("http://{s3_addr}"),
            bucket: "kyaru-bucket".into(),
            region: "us-east-1".into(),
            prefix: "profile-a".into(),
            username: "AKIA_TEST".into(),
            secret: "SECRET_TEST".into(),
            force_path_style: true,
        })
        .unwrap();

        let s3_et1 = s3
            .put_bytes_cas("kyaru-manifest-default.json", b"s3v1", None)
            .await
            .unwrap();
        assert!(s3_store_check
            .last_auth
            .lock()
            .unwrap()
            .as_deref()
            .unwrap_or("")
            .starts_with("AWS4-HMAC-SHA256 "));
        assert!(matches!(
            s3.put_bytes_cas("kyaru-manifest-default.json", b"s3v2", Some("stale"))
                .await,
            Err(SyncError::LostRace)
        ));
        let _s3_et2 = s3
            .put_bytes_cas("kyaru-manifest-default.json", b"s3v2", Some(&s3_et1))
            .await
            .unwrap();
        let s3_list = s3.list_files("kyaru-").await.unwrap();
        assert_eq!(s3_list.len(), 1);
        assert_eq!(s3_list[0].key, "kyaru-manifest-default.json");
        let (s3_got, _) = s3.get_bytes("kyaru-manifest-default.json").await.unwrap().unwrap();
        assert_eq!(s3_got, b"s3v2");
        s3.delete_file("kyaru-manifest-default.json").await.unwrap();
        assert!(s3.get_bytes("kyaru-manifest-default.json").await.unwrap().is_none());
    }

    #[tokio::test]
    async fn webdav_nested_prefix_creates_mkcol_collections_and_rejects_forbidden_ips() {
        for bad_url in [
            "http://169.254.169.254/latest",
            "http://0.0.0.0:9000",
            "http://[fe80::1]:9000",
        ] {
            let err = ObjectStorageTransport::new(ObjectStorageConfig {
                mode: ObjectStorageMode::WebDav,
                endpoint_url: bad_url.into(),
                bucket: String::new(),
                region: String::new(),
                prefix: String::new(),
                username: String::new(),
                secret: String::new(),
                force_path_style: false,
            });
            assert!(
                matches!(err, Err(SyncError::Validation(_))),
                "expected Validation error blocking {bad_url}"
            );
        }

        #[derive(Clone, Default)]
        struct StrictDavState {
            dirs: Arc<Mutex<std::collections::HashSet<String>>>,
            mkcol_calls: Arc<Mutex<Vec<String>>>,
            objects: SharedMockObjects,
        }

        async fn strict_dav_handler(
            State(st): State<StrictDavState>,
            method: AxumMethod,
            uri: Uri,
            headers: HeaderMap,
            body: Bytes,
        ) -> impl IntoResponse {
            let rel = uri
                .path()
                .strip_prefix("/dav/")
                .unwrap_or("")
                .trim_matches('/')
                .to_string();
            if method.as_str() == "MKCOL" {
                st.mkcol_calls.lock().unwrap().push(rel.clone());
                let mut dirs = st.dirs.lock().unwrap();
                if dirs.contains(&rel) {
                    return StatusCode::METHOD_NOT_ALLOWED.into_response();
                }
                if let Some((parent, _)) = rel.rsplit_once('/') {
                    if !dirs.contains(parent) {
                        return StatusCode::CONFLICT.into_response();
                    }
                }
                dirs.insert(rel);
                return StatusCode::CREATED.into_response();
            }
            if method.as_str() == "PROPFIND" {
                let dirs = st.dirs.lock().unwrap();
                if !rel.is_empty() && !dirs.contains(&rel) {
                    return StatusCode::NOT_FOUND.into_response();
                }
                let prefix = if rel.is_empty() {
                    String::new()
                } else {
                    format!("{rel}/")
                };
                let map = st.objects.lock().unwrap();
                let mut xml = format!(
                    r#"<?xml version="1.0" encoding="utf-8"?><D:multistatus xmlns:D="DAV:"><D:response><D:href>/dav/{prefix}</D:href><D:propstat><D:prop></D:prop></D:propstat></D:response>"#
                );
                for (k, (bytes, etag)) in map.iter() {
                    if k.starts_with(&prefix) {
                        xml.push_str(&format!(
                            "<D:response><D:href>/dav/{k}</D:href><D:propstat><D:prop><D:getcontentlength>{}</D:getcontentlength><D:getetag>\"{etag}\"</D:getetag></D:prop></D:propstat></D:response>",
                            bytes.len()
                        ));
                    }
                }
                xml.push_str("</D:multistatus>");
                return (StatusCode::from_u16(207).unwrap(), HeaderMap::new(), xml).into_response();
            }
            if method == AxumMethod::PUT {
                if let Some((parent, _)) = rel.rsplit_once('/') {
                    if !st.dirs.lock().unwrap().contains(parent) {
                        return StatusCode::CONFLICT.into_response();
                    }
                }
                let mut map = st.objects.lock().unwrap();
                if headers.contains_key(IF_NONE_MATCH) && map.contains_key(&rel) {
                    return StatusCode::PRECONDITION_FAILED.into_response();
                }
                let etag = hex::encode(Sha256::digest(&body));
                map.insert(rel, (body.to_vec(), etag.clone()));
                let mut h = HeaderMap::new();
                h.insert(ETAG, format!("\"{etag}\"").parse().unwrap());
                return (StatusCode::CREATED, h, Vec::<u8>::new()).into_response();
            }
            StatusCode::METHOD_NOT_ALLOWED.into_response()
        }

        let state = StrictDavState::default();
        let app = Router::new()
            .route("/dav/", any(strict_dav_handler))
            .route("/dav/{*rest}", any(strict_dav_handler))
            .with_state(state.clone());
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });

        let dav = ObjectStorageTransport::new(ObjectStorageConfig {
            mode: ObjectStorageMode::WebDav,
            endpoint_url: format!("http://{addr}/dav"),
            bucket: String::new(),
            region: String::new(),
            prefix: "team/kyaru".into(),
            username: "alice".into(),
            secret: "secret".into(),
            force_path_style: false,
        })
        .unwrap();

        // PROPFIND on missing collection yields empty list cleanly; first PUT auto-creates MKCOL hierarchy.
        assert!(dav.list_files("kyaru-").await.unwrap().is_empty());
        let etag = dav
            .put_bytes_cas("kyaru-manifest-default.json", b"{\"gen\":1}", None)
            .await
            .unwrap();
        assert!(!etag.is_empty());
        assert_eq!(
            state.mkcol_calls.lock().unwrap().clone(),
            vec!["team".to_string(), "team/kyaru".to_string()]
        );
        let listed = dav.list_files("kyaru-").await.unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].key, "kyaru-manifest-default.json");
    }
}
